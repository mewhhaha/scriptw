//! The sole physical projection from the exhaustive actual GC layout owner.

use super::*;
use crate::emit::FunctionBuilder;
use crate::runtime_helpers::{HelperParameters, RuntimeHelperId};
use crate::EmitError;

/// Tested first: the layouts that most object operations actually meet.
const FREQUENT_OBJECT_LAYOUTS: [GcLayout; 3] = [
    GcLayout::OrdinaryObject,
    GcLayout::ArrayObject,
    GcLayout::FunctionObject,
];

impl RuntimeSchema {
    /// An ordinary header is its own projection. Every other layout takes
    /// `registered`, which must leave the projected header on the stack.
    pub(crate) fn emit_ordinary_header_or_registered_projection(
        &self,
        value: &ValueLocals,
        function: &mut Function,
        registered: impl FnOnce(&mut Function),
    ) -> GcStackReference<OrdinaryObject> {
        let output = self.reference_type::<OrdinaryObject>(GcNullability::NonNullable);
        // One inline test both proves and casts an actual OrdinaryObject;
        // every other value drops its reference and takes the projection.
        function.instruction(&Instruction::Block(BlockType::Result(ValType::Ref(output))));
        value.reference.load(function);
        function.instruction(&Instruction::BrOnCast {
            relative_depth: 0,
            from_ref_type: RefType::EQREF,
            to_ref_type: output,
        });
        function.instruction(&Instruction::Drop);
        registered(function);
        function.instruction(&Instruction::End);
        GcStackReference::new()
    }

    /// Composite records share their declared OBJECT field, never a guessed
    /// cast. Only this module's registered body may emit the complete dispatch.
    fn emit_object_header_projection_kernel(
        &self,
        value: &ValueLocals,
        function: &mut Function,
    ) -> GcStackReference<OrdinaryObject> {
        let output = self.reference_type::<OrdinaryObject>(GcNullability::NonNullable);
        let ordered = FREQUENT_OBJECT_LAYOUTS.iter().chain(
            GcLayout::ALL
                .iter()
                .filter(|layout| !FREQUENT_OBJECT_LAYOUTS.contains(layout)),
        );
        let mut cases = Vec::new();
        for layout in ordered {
            let Some(projection) = layout.object_projection() else {
                continue;
            };
            cases.push((*layout, projection));
        }
        function.instruction(&Instruction::Block(BlockType::Result(ValType::Ref(output))));
        let done = function.label_depth();
        let mut labels = Vec::with_capacity(cases.len());
        for &(layout, ref projection) in cases.iter().rev() {
            let target = self
                .types
                .layouts
                .reference(layout, GcNullability::NonNullable);
            let label = match projection {
                ObjectHeaderProjection::Own => done,
                ObjectHeaderProjection::Field(_) => {
                    function.instruction(&Instruction::Block(BlockType::Result(ValType::Ref(
                        target,
                    ))));
                    function.label_depth()
                }
            };
            labels.push((target, label));
        }
        labels.reverse();
        value.reference.load(function);
        for &(target, label) in &labels {
            function.branch_on_cast_to_label(label, RefType::EQREF, target);
        }
        function.instruction(&Instruction::Unreachable);
        let mut remaining = cases
            .iter()
            .filter(|(_, projection)| matches!(projection, ObjectHeaderProjection::Field(_)))
            .count();
        for (layout, projection) in cases {
            match projection {
                ObjectHeaderProjection::Own => {}
                ObjectHeaderProjection::Field(field) => {
                    function.instruction(&Instruction::End);
                    function.instruction(&Instruction::StructGet {
                        struct_type_index: self.types.layouts.layout_index(layout),
                        field_index: field.raw(),
                    });
                    remaining -= 1;
                    if remaining > 0 {
                        function.branch_to_label(done);
                    }
                }
            }
        }
        function.instruction(&Instruction::End);
        GcStackReference::new()
    }
}

impl FunctionBuilder<'_> {
    pub(crate) fn compile_object_header_projection_helper(
        &mut self,
    ) -> Result<Function, EmitError> {
        let mut function = self.begin_helper_body(RuntimeHelperId::ObjectHeaderProjection);
        let parameters = self
            .helper_parameters::<crate::runtime_helpers::ObjectHeaderProjectionParameters>(
                &mut function,
            );
        let schema = self.runtime_schema();
        // Unknown/non-object references retain the original invariant trap.
        let header = schema.reserve_gc_local(&mut function).initialize(
            schema.emit_object_header_projection_kernel(&parameters.value, &mut function),
            &mut function,
        );
        let _ = header.load(schema, &mut function);
        header.clear(&mut function);
        parameters.release(&mut function);
        function.instruction(&Instruction::End);
        Ok(self.finish_function(function))
    }
}
