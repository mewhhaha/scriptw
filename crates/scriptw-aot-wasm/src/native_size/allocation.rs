//! Outline repeated, typed GC allocations in validated modules for native and WASI deployment.
//! Existing type indices, function indices and recursive groups remain intact.
use std::collections::{BTreeMap, VecDeque};
use std::ops::Range;
use wasm_encoder::reencode::{Reencode, RoundtripReencoder};
use wasm_encoder::{
    CodeSection, Encode, Function, HeapType, Instruction, Module, RawSection, RefType, ValType,
};
use wasmparser::{BinaryReader, CompositeInnerType, FunctionBody, Operator, Payload, TypeRef};

const MAX_FIELDS: usize = 16;
const MIN_SITES: usize = 8;
const MAX_FACTORIES: usize = 256;

fn err(error: impl std::fmt::Display) -> String {
    error.to_string()
}

#[derive(Clone, PartialEq, Eq, PartialOrd, Ord)]
struct Shape<'a> {
    ty: u32,
    default: bool,
    // None passes the original operand on the stack. Some repeats a pure
    // constant from the input instruction stream inside the allocating helper.
    fields: Vec<Option<&'a [u8]>>,
}

struct Plan<'a> {
    types: Vec<Option<Vec<ValType>>>,
    bodies: Vec<FunctionBody<'a>>,
    imports: u32,
}

impl<'a> Plan<'a> {
    fn read(bytes: &'a [u8]) -> Result<Self, String> {
        let mut plan = Self {
            types: Vec::new(),
            bodies: Vec::new(),
            imports: 0,
        };
        for payload in crate::runtime_identity::wasm_parser_with_compact_imports().parse_all(bytes)
        {
            match payload.map_err(err)? {
                Payload::TypeSection(reader) => {
                    for group in reader {
                        for ty in group.map_err(err)?.into_types() {
                            let ty = ty.composite_type;
                            let fields = match ty.inner {
                                CompositeInnerType::Struct(st)
                                    if !ty.shared
                                        && ty.descriptor_idx.is_none()
                                        && ty.describes_idx.is_none()
                                        && st.fields.len() <= MAX_FIELDS =>
                                {
                                    // The binary reader returns module indices even inside
                                    // explicit rec groups. The reencoder rejects canonical
                                    // validator-only references which cannot be serialized.
                                    Some(
                                        st.fields
                                            .iter()
                                            .map(|field| {
                                                RoundtripReencoder
                                                    .val_type(field.element_type.unpack())
                                            })
                                            .collect::<Result<Vec<_>, _>>()
                                            .map_err(err)?,
                                    )
                                }
                                _ => None,
                            };
                            plan.types.push(fields);
                        }
                    }
                }
                Payload::ImportSection(reader) => {
                    for import in reader.into_imports() {
                        if matches!(
                            import.map_err(err)?.ty,
                            TypeRef::Func(_) | TypeRef::FuncExact(_)
                        ) {
                            plan.imports += 1;
                        }
                    }
                }
                Payload::CodeSectionEntry(body) => plan.bodies.push(body),
                _ => {}
            }
        }
        Ok(plan)
    }
}

struct Leaf {
    range: Range<usize>,
    constant: bool,
}

fn visit<'a>(
    bytes: &'a [u8],
    body: &FunctionBody<'a>,
    plan: &Plan<'a>,
    mut site: impl FnMut(Shape<'a>, &VecDeque<Leaf>, Range<usize>),
) -> Result<(), String> {
    let mut suffix = VecDeque::with_capacity(MAX_FIELDS);
    let mut ops = body.get_operators_reader().map_err(err)?;
    while !ops.eof() {
        let start = ops.original_position();
        let op = ops.read().map_err(err)?;
        let range = start..ops.original_position();
        let (ty, default) = match op {
            Operator::StructNew { struct_type_index } => (struct_type_index, false),
            Operator::StructNewDefault { struct_type_index } => (struct_type_index, true),
            _ => {
                let constant = match op {
                    Operator::RefNull { .. }
                    | Operator::I32Const { value: -1..=1 }
                    | Operator::I64Const { value: -1..=1 } => true,
                    Operator::LocalGet { .. }
                    | Operator::GlobalGet { .. }
                    | Operator::RefFunc { .. }
                    | Operator::F64Const { .. }
                    | Operator::I32Const { .. }
                    | Operator::I64Const { .. } => false,
                    // A branch target, call, trapping operation or any unknown
                    // stack effect ends our proof of one value per instruction.
                    _ => {
                        suffix.clear();
                        continue;
                    }
                };
                if suffix.len() == MAX_FIELDS {
                    suffix.pop_front();
                }
                suffix.push_back(Leaf { range, constant });
                continue;
            }
        };
        if let Some(Some(fields)) = plan.types.get(ty as usize) {
            let arity = if default { 0 } else { fields.len() };
            while suffix.len() > arity {
                suffix.pop_front();
            }
            let mut pattern = vec![None; arity - suffix.len()];
            pattern.extend(
                suffix
                    .iter()
                    .map(|leaf| leaf.constant.then(|| &bytes[leaf.range.clone()])),
            );
            site(
                Shape {
                    ty,
                    default,
                    fields: pattern,
                },
                &suffix,
                range,
            );
        }
        suffix.clear();
    }
    Ok(())
}

fn append_entries(input: &[u8], count: u32, extra: &[u8]) -> Result<Vec<u8>, String> {
    let mut reader = BinaryReader::new(input, 0);
    let original = reader.read_var_u32().map_err(err)?;
    let mut section = Vec::with_capacity(input.len() + extra.len() + 5);
    original
        .checked_add(count)
        .ok_or("too many section entries")?
        .encode(&mut section);
    section.extend_from_slice(&input[reader.original_position()..]);
    section.extend_from_slice(extra);
    Ok(section)
}

pub(crate) fn outline(bytes: &[u8]) -> Result<Option<Vec<u8>>, String> {
    let plan = Plan::read(bytes)?;
    let mut counts = BTreeMap::new();
    for body in &plan.bodies {
        visit(bytes, body, &plan, |shape, _, _| {
            *counts.entry(shape).or_insert(0usize) += 1
        })?;
    }
    let mut helpers = BTreeMap::new();
    let mut signatures = Vec::new();
    let mut functions = Vec::new();
    let mut factories = Vec::new();
    let mut selected: Vec<_> = counts
        .into_iter()
        .filter(|(_, count)| *count >= MIN_SITES)
        .collect();
    // Keep rare shapes from crowding out more heavily reused constructors.
    // BTreeMap order breaks frequency ties deterministically.
    if selected.len() > MAX_FACTORIES {
        selected.sort_by_key(|(_, count)| std::cmp::Reverse(*count));
        selected.truncate(MAX_FACTORIES);
    }
    for (shape, _) in selected {
        let ordinal = helpers.len() as u32;
        let fields = plan.types[shape.ty as usize].as_ref().unwrap();
        let params: Vec<_> = shape
            .fields
            .iter()
            .zip(fields)
            .filter_map(|(c, ty)| c.is_none().then_some(*ty))
            .collect();
        let result = ValType::Ref(RefType {
            nullable: false,
            heap_type: HeapType::Concrete(shape.ty),
        });
        // A final, standalone function signature follows the last original group.
        signatures.push(0x60);
        params.as_slice().encode(&mut signatures);
        [result].as_slice().encode(&mut signatures);
        (plan.types.len() as u32 + ordinal).encode(&mut functions);
        let mut factory = Function::new([]);
        let mut parameter = 0;
        for constant in &shape.fields {
            if let Some(constant) = constant {
                factory.raw(constant.iter().copied());
            } else {
                factory.instruction(&Instruction::LocalGet(parameter));
                parameter += 1;
            }
        }
        factory.instruction(&if shape.default {
            Instruction::StructNewDefault(shape.ty)
        } else {
            Instruction::StructNew(shape.ty)
        });
        factory.instruction(&Instruction::End);
        factories.push(factory);
        helpers.insert(shape, plan.imports + plan.bodies.len() as u32 + ordinal);
    }
    if helpers.is_empty() {
        return Ok(None);
    }
    let mut code = CodeSection::new();
    for body in &plan.bodies {
        let mut rewritten = Vec::new();
        let mut cursor = body.range().start;
        visit(bytes, body, &plan, |shape, suffix, allocation| {
            let Some(index) = helpers.get(&shape) else {
                return;
            };
            for leaf in suffix.iter().filter(|leaf| leaf.constant) {
                rewritten.extend_from_slice(&bytes[cursor..leaf.range.start]);
                cursor = leaf.range.end;
            }
            rewritten.extend_from_slice(&bytes[cursor..allocation.start]);
            Instruction::Call(*index).encode(&mut rewritten);
            cursor = allocation.end;
        })?;
        rewritten.extend_from_slice(&bytes[cursor..body.range().end]);
        code.raw(&rewritten);
    }
    for factory in &factories {
        code.function(factory);
    }
    let mut module = Module::new();
    for payload in crate::runtime_identity::wasm_parser_with_compact_imports().parse_all(bytes) {
        if let Some((id, range)) = payload.map_err(err)?.as_section() {
            let section = &bytes[range];
            match id {
                1 | 3 => {
                    let entries = if id == 1 { &signatures } else { &functions };
                    let data = append_entries(section, helpers.len() as u32, entries)?;
                    module.section(&RawSection { id, data: &data });
                }
                10 => {
                    module.section(&code);
                }
                _ => {
                    module.section(&RawSection { id, data: section });
                }
            }
        }
    }
    Ok(Some(module.finish()))
}

#[cfg(test)]
#[path = "allocation_tests.rs"]
mod tests;
