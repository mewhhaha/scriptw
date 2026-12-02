//! Keep the ABI prefix and every type index stable. A dead, standalone
//! function signature after the runtime recursion group can occupy its slot
//! as a two-byte empty struct, as in the native-template signature pass.
use super::{invalid, parser, user, EmitError};
use std::collections::BTreeSet;
use wasm_encoder::{
    reencode::{self, Reencode},
    Encode, Module, RawSection,
};
use wasmparser::{CompositeInnerType, Payload};

#[derive(Default)]
struct TypeUses(BTreeSet<u32>);

impl Reencode for TypeUses {
    type Error = String;

    fn type_index(&mut self, index: u32) -> Result<u32, reencode::Error<String>> {
        self.0.insert(index);
        Ok(index)
    }

    fn parse_function_body(
        &mut self,
        _: &mut wasm_encoder::CodeSection,
        body: wasmparser::FunctionBody<'_>,
    ) -> Result<(), reencode::Error<String>> {
        // Visit concrete references in locals, block signatures and every
        // typed instruction through the encoder's exhaustive operand adapters.
        // No second copy of the encoded code section is needed.
        for local in body.get_locals_reader()? {
            self.val_type(local?.1)?;
        }
        for op in body.get_operators_reader()? {
            self.instruction(op?)?;
        }
        Ok(())
    }

    fn parse_custom_section(
        &mut self,
        module: &mut Module,
        section: wasmparser::CustomSectionReader<'_>,
    ) -> Result<(), reencode::Error<String>> {
        super::check_custom(&section).map_err(user)?;
        if section.name() == crate::native_program_contexts::SECTION_NAME {
            for row in crate::native_program_contexts::read(section.data()).map_err(user)? {
                let schema = row.context.schema();
                self.0.extend([schema.program_type, schema.payload_type]);
            }
        }
        // Includes type/field names where present.
        reencode::utils::parse_custom_section(self, module, section)
    }

    fn parse_unknown_section(
        &mut self,
        _: &mut Module,
        id: u8,
        _: &[u8],
    ) -> Result<(), reencode::Error<String>> {
        Err(user(format!("unknown type dependencies in section {id}")))
    }
}

pub(super) fn compact(bytes: Vec<u8>) -> Result<Vec<u8>, EmitError> {
    use crate::runtime_helpers::{HelperTypeRegion, RuntimeHelperId};
    // Ordinary R helpers have standalone signatures *after* the recursion
    // group. The linked-module contract compares this entire prefix to R.
    let first_program_type = RuntimeHelperId::ALL
        .iter()
        .find(|helper| helper.type_region() == HelperTypeRegion::Program)
        .expect("the program helper region has registered signatures")
        .type_index();
    compact_after(bytes, first_program_type)
}

fn compact_after(bytes: Vec<u8>, first_program_type: u32) -> Result<Vec<u8>, EmitError> {
    Ok(compact_after_slice(&bytes, first_program_type)?.unwrap_or(bytes))
}

fn compact_after_slice(
    bytes: &[u8],
    first_program_type: u32,
) -> Result<Option<Vec<u8>>, EmitError> {
    let mut declared = BTreeSet::new();
    for payload in parser().parse_all(bytes) {
        match payload.map_err(invalid)? {
            Payload::FunctionSection(functions) => {
                for ty in functions {
                    declared.insert(ty.map_err(invalid)?);
                }
                break;
            }
            Payload::CodeSectionStart { .. } => break,
            _ => {}
        }
    }
    let mut module = Module::new();
    let mut saw_retired = false;
    for payload in parser().parse_all(bytes) {
        let payload = payload.map_err(invalid)?;
        if let Payload::TypeSection(types) = payload {
            let count = types.count();
            let end = types.range().end;
            let groups = types
                .into_iter_with_offsets()
                .collect::<Result<Vec<_>, _>>()
                .map_err(invalid)?;
            let Some(last_rec) = groups
                .iter()
                .rposition(|(_, group)| group.is_explicit_rec_group())
            else {
                return Ok(None);
            };
            let type_count = groups
                .iter()
                .map(|(_, group)| group.types().len() as u32)
                .sum();
            // The common dense P declares a body for every suffix signature.
            // Avoid an instruction walk unless a signature can be retired.
            if (first_program_type..type_count).all(|index| declared.contains(&index)) {
                return Ok(None);
            }
            let mut uses = TypeUses::default();
            uses.parse_core_module(&mut Module::new(), parser(), bytes)
                .map_err(invalid)?;
            let mut data = Vec::new();
            count.encode(&mut data);
            let mut index = 0;
            let mut retired = false;
            for (ordinal, (start, group)) in groups.iter().enumerate() {
                let next = groups.get(ordinal + 1).map_or(end, |(offset, _)| *offset);
                let simple_signature = group.types().next().is_some_and(|ty| {
                    ty.is_final
                        && ty.supertype_idx.is_none()
                        && !ty.composite_type.shared
                        && ty.composite_type.descriptor_idx.is_none()
                        && ty.composite_type.describes_idx.is_none()
                        && matches!(ty.composite_type.inner, CompositeInnerType::Func(_))
                });
                if index >= first_program_type
                    && ordinal > last_rec
                    && simple_signature
                    && !uses.0.contains(&index)
                {
                    data.extend_from_slice(&[0x5f, 0]);
                    retired = true;
                } else {
                    data.extend_from_slice(&bytes[*start..next]);
                }
                index += group.types().len() as u32;
            }
            if !retired {
                return Ok(None);
            }
            saw_retired = true;
            module.section(&RawSection { id: 1, data: &data });
        } else if let Some((id, range)) = payload.as_section() {
            module.section(&RawSection {
                id,
                data: &bytes[range],
            });
        }
    }
    Ok(saw_retired.then(|| module.finish()))
}

#[cfg(test)]
mod tests;
