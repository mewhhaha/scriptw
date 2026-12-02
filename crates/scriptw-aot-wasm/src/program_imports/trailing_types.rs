//! Keep every type index stable while retiring unused standalone signatures.
use super::{invalid, parser, user, EmitError};
use std::collections::BTreeSet;
use wasm_encoder::{
    reencode::{self, Reencode},
    Module, RawSection,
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

    fn parse_type_section(
        &mut self,
        _: &mut wasm_encoder::TypeSection,
        _: wasmparser::TypeSectionReader<'_>,
    ) -> Result<(), reencode::Error<String>> {
        // Definitions contribute edges only once we know they will survive.
        Ok(())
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
    let mut uses = TypeUses::default();
    uses.parse_core_module(&mut Module::new(), parser(), &bytes)
        .map_err(invalid)?;
    let mut module = Module::new();
    let mut changed = false;
    for payload in parser().parse_all(&bytes) {
        let payload = payload.map_err(invalid)?;
        if let Payload::TypeSection(types) = payload {
            let range = types.range();
            let groups = types
                .into_iter_with_offsets()
                .collect::<Result<Vec<_>, _>>()
                .map_err(invalid)?;
            let mut end_index: usize = groups.iter().map(|(_, g)| g.types().len()).sum();
            let mut end = range.end;
            let mut retired = Vec::new();
            // A valid group may refer only to itself and earlier groups.
            // Walking backwards closes the live set in one pass, including
            // all type references from the GC group and remaining definitions.
            for (start, group) in groups.into_iter().rev() {
                end_index -= group.types().len();
                let standalone_signature = !group.is_explicit_rec_group()
                    && group.types().next().is_some_and(|ty| {
                        ty.is_final
                            && ty.supertype_idx.is_none()
                            && !ty.composite_type.shared
                            && ty.composite_type.descriptor_idx.is_none()
                            && ty.composite_type.describes_idx.is_none()
                            && matches!(ty.composite_type.inner, CompositeInnerType::Func(_))
                    });
                if standalone_signature && !uses.0.contains(&(end_index as u32)) {
                    retired.push(start..end);
                } else {
                    for ty in group.into_types() {
                        uses.sub_type(ty).map_err(invalid)?;
                    }
                }
                end = start;
            }
            if retired.is_empty() {
                break;
            }
            let mut data = Vec::with_capacity(range.len());
            let mut from = range.start;
            for slot in retired.into_iter().rev() {
                data.extend_from_slice(&bytes[from..slot.start]);
                data.extend_from_slice(&[0x5f, 0]);
                from = slot.end;
            }
            data.extend_from_slice(&bytes[from..range.end]);
            module.section(&RawSection { id: 1, data: &data });
            changed = true;
        } else if let Some((id, range)) = payload.as_section() {
            module.section(&RawSection {
                id,
                data: &bytes[range],
            });
        }
    }
    Ok(if changed { module.finish() } else { bytes })
}

#[cfg(test)]
mod tests;
