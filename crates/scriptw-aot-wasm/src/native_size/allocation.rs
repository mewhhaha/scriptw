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

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum AllocKind {
    StructNew,
    StructNewDefault,
    ArrayNew,
    ArrayNewDefault,
    ArrayNewFixed(u32),
}

#[derive(Clone, PartialEq, Eq, PartialOrd, Ord)]
struct Shape<'a> {
    ty: u32,
    kind: AllocKind,
    // None passes the original operand on the stack. Some repeats a pure
    // constant from the input instruction stream inside the allocating helper.
    fields: Vec<Option<&'a [u8]>>,
}

enum AllocType {
    Struct(Vec<ValType>),
    Array(ValType),
}

struct Plan<'a> {
    types: Vec<Option<AllocType>>,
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
                            let alloc_ty = match ty.inner {
                                CompositeInnerType::Struct(st)
                                    if !ty.shared
                                        && ty.descriptor_idx.is_none()
                                        && ty.describes_idx.is_none()
                                        && st.fields.len() <= MAX_FIELDS =>
                                {
                                    // The binary reader returns module indices even inside
                                    // explicit rec groups. The reencoder rejects canonical
                                    // validator-only references which cannot be serialized.
                                    Some(AllocType::Struct(
                                        st.fields
                                            .iter()
                                            .map(|field| {
                                                RoundtripReencoder
                                                    .val_type(field.element_type.unpack())
                                            })
                                            .collect::<Result<Vec<_>, _>>()
                                            .map_err(err)?,
                                    ))
                                }
                                CompositeInnerType::Array(at)
                                    if !ty.shared
                                        && ty.descriptor_idx.is_none()
                                        && ty.describes_idx.is_none() =>
                                {
                                    Some(AllocType::Array(
                                        RoundtripReencoder
                                            .val_type(at.0.element_type.unpack())
                                            .map_err(err)?,
                                    ))
                                }
                                _ => None,
                            };
                            plan.types.push(alloc_ty);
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
        let (ty, kind) = match op {
            Operator::StructNew { struct_type_index } => (struct_type_index, AllocKind::StructNew),
            Operator::StructNewDefault { struct_type_index } => {
                (struct_type_index, AllocKind::StructNewDefault)
            }
            Operator::ArrayNew { array_type_index } => (array_type_index, AllocKind::ArrayNew),
            Operator::ArrayNewDefault { array_type_index } => {
                (array_type_index, AllocKind::ArrayNewDefault)
            }
            Operator::ArrayNewFixed {
                array_type_index,
                array_size,
            } if (array_size as usize) <= MAX_FIELDS => {
                (array_type_index, AllocKind::ArrayNewFixed(array_size))
            }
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
        let arity = match (plan.types.get(ty as usize), kind) {
            (Some(Some(AllocType::Struct(fields))), AllocKind::StructNew) => Some(fields.len()),
            (Some(Some(AllocType::Struct(_))), AllocKind::StructNewDefault) => Some(0),
            (Some(Some(AllocType::Array(_))), AllocKind::ArrayNew) => Some(2),
            (Some(Some(AllocType::Array(_))), AllocKind::ArrayNewDefault) => Some(1),
            (Some(Some(AllocType::Array(_))), AllocKind::ArrayNewFixed(n)) => Some(n as usize),
            _ => None,
        };
        if let Some(arity) = arity {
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
                    kind,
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
    outline_with_options(bytes, MIN_SITES, false)
}

pub(crate) fn outline_with_min_sites(
    bytes: &[u8],
    min_sites: usize,
) -> Result<Option<Vec<u8>>, String> {
    outline_with_options(bytes, min_sites, true)
}

fn outline_with_options(
    bytes: &[u8],
    min_sites: usize,
    generic_only: bool,
) -> Result<Option<Vec<u8>>, String> {
    let plan = Plan::read(bytes)?;
    let mut counts = BTreeMap::new();
    for body in &plan.bodies {
        visit(bytes, body, &plan, |shape, _, _| {
            let key = if generic_only {
                Shape {
                    ty: shape.ty,
                    kind: shape.kind,
                    fields: vec![None; shape.fields.len()],
                }
            } else {
                shape
            };
            *counts.entry(key).or_insert(0usize) += 1
        })?;
    }
    let mut helpers = BTreeMap::new();
    let mut generic_helpers = BTreeMap::new();
    let mut signatures = Vec::new();
    let mut functions = Vec::new();
    let mut factories = Vec::new();
    let mut selected: Vec<_> = counts
        .into_iter()
        .filter(|(_, count)| *count >= min_sites)
        .collect();
    // Keep rare shapes from crowding out more heavily reused constructors.
    // BTreeMap order breaks frequency ties deterministically.
    if selected.len() > MAX_FACTORIES {
        selected.sort_by_key(|(_, count)| std::cmp::Reverse(*count));
        selected.truncate(MAX_FACTORIES);
    }
    for (shape, _) in selected {
        let ordinal = helpers.len() as u32;
        let operand_types: Vec<ValType> =
            match (plan.types[shape.ty as usize].as_ref().unwrap(), shape.kind) {
                (AllocType::Struct(fields), AllocKind::StructNew) => fields.clone(),
                (AllocType::Struct(_), AllocKind::StructNewDefault) => Vec::new(),
                (AllocType::Array(elem), AllocKind::ArrayNew) => vec![*elem, ValType::I32],
                (AllocType::Array(_), AllocKind::ArrayNewDefault) => vec![ValType::I32],
                (AllocType::Array(elem), AllocKind::ArrayNewFixed(n)) => vec![*elem; n as usize],
                _ => unreachable!("visited shape matches its allocation type"),
            };
        let params: Vec<_> = shape
            .fields
            .iter()
            .zip(&operand_types)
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
        factory.instruction(&match shape.kind {
            AllocKind::StructNew => Instruction::StructNew(shape.ty),
            AllocKind::StructNewDefault => Instruction::StructNewDefault(shape.ty),
            AllocKind::ArrayNew => Instruction::ArrayNew(shape.ty),
            AllocKind::ArrayNewDefault => Instruction::ArrayNewDefault(shape.ty),
            AllocKind::ArrayNewFixed(n) => Instruction::ArrayNewFixed {
                array_type_index: shape.ty,
                array_size: n,
            },
        });
        factory.instruction(&Instruction::End);
        factories.push(factory);
        let func_index = plan.imports + plan.bodies.len() as u32 + ordinal;
        if generic_only {
            generic_helpers.insert((shape.ty, shape.kind), func_index);
        }
        helpers.insert(shape, func_index);
    }
    if helpers.is_empty() {
        return Ok(None);
    }
    let mut code = CodeSection::new();
    for body in &plan.bodies {
        let mut rewritten = Vec::new();
        let mut cursor = body.range().start;
        visit(bytes, body, &plan, |shape, suffix, allocation| {
            let (index, strip_constants) = if generic_only {
                let Some(index) = generic_helpers.get(&(shape.ty, shape.kind)) else {
                    return;
                };
                (*index, false)
            } else if let Some(index) = helpers.get(&shape) {
                (*index, true)
            } else {
                return;
            };
            if strip_constants {
                for leaf in suffix.iter().filter(|leaf| leaf.constant) {
                    rewritten.extend_from_slice(&bytes[cursor..leaf.range.start]);
                    cursor = leaf.range.end;
                }
            }
            rewritten.extend_from_slice(&bytes[cursor..allocation.start]);
            Instruction::Call(index).encode(&mut rewritten);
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
