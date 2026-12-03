//! Preserve the original actuals before mapped parameter initialization.

use super::*;
use crate::arguments_protocol::DeferredLegacyArgumentsPlan;
use crate::function_entry::BodyEntryLocals;
use crate::gc_types::{
    DeferredLegacyArguments, Environment, GcIndex, GcOperand, GcStackReference, PropertyValue,
    RuntimeSchema, StoredValue, ValueArray, ValueLocals,
};
use crate::runtime_helpers::{
    DeferredLegacyWidePackArguments, DeferredLegacyWidePackParameters, HelperParameters,
    RuntimeHelperFunctionBase, RuntimeHelperId,
};

#[derive(Clone, Copy)]
pub(super) struct DeferredRecipe<'a> {
    pub(super) entry: &'a BodyEntryLocals,
    pub(super) environment: &'a GcLocal<Environment, Nullable>,
    pub(super) plan: DeferredLegacyArgumentsPlan,
}

impl DeferredRecipe<'_> {
    pub(super) fn emit(
        self,
        base: RuntimeHelperFunctionBase,
        schema: &RuntimeSchema,
        f: &mut Function,
    ) -> GcStackReference<PropertyValue> {
        let callable = self
            .entry
            .function_object()
            .expect("legacy activation owns a callable");
        let vector = schema.reserve_gc_local::<ValueArray, Nullable>(f);
        let (vector, argc, first, second) =
            if let Some(actuals) = self.entry.counted_local_arguments() {
                let count = actuals.count();
                let lanes = actuals.lanes();
                let vector = vector.initialize(actuals.vector().load(schema, f), f);
                vector.load(schema, f).is_null(f);
                count.load(f);
                f.instruction(&Instruction::I32Const(2));
                f.instruction(&Instruction::I32GtU);
                f.instruction(&Instruction::I32And);
                f.instruction(&Instruction::If(BlockType::Empty));
                f.rarely_reached();
                let [first, second, third, fourth, fifth, sixth] = lanes else {
                    unreachable!("only the wide entry carries counted argument lanes");
                };
                let packed = schema.call_helper(
                    DeferredLegacyWidePackArguments::new(
                        count, first, second, third, fourth, fifth, sixth,
                    ),
                    base,
                    f,
                );
                vector.replace(schema.helper_reference_on_stack(packed).nullable(), f);
                f.instruction(&Instruction::End);
                (
                    vector,
                    GcOperand::i32_local(count),
                    Some(first),
                    Some(second),
                )
            } else {
                (
                    vector.initialize(self.entry.arguments().load(schema, f).nullable(), f),
                    GcOperand::i32(0),
                    None,
                    None,
                )
            };
        let tag = |lane: Option<&ValueLocals>| {
            lane.map_or_else(
                || GcOperand::i32(ValueKind::Undefined.tag() as i32),
                |lane| GcOperand::i32_local(lane.tag()),
            )
        };
        let scalar = |lane: Option<&ValueLocals>| {
            lane.map_or_else(
                || GcOperand::i64(0),
                |lane| GcOperand::i64_local(lane.scalar()),
            )
        };
        let result = schema.struct_type::<DeferredLegacyArguments>().construct(
            (
                GcOperand::nullable_reference(callable, schema),
                GcOperand::reference(&vector, schema),
                GcOperand::reference(self.environment, schema),
                GcOperand::i64(self.plan.packed_slots()),
                GcOperand::i32(self.plan.param_count()),
                GcOperand::null(schema),
                argc,
                tag(first),
                scalar(first),
                first.map_or_else(GcOperand::null_eq, |lane| {
                    GcOperand::eq_reference(lane.reference())
                }),
                tag(second),
                scalar(second),
                second.map_or_else(GcOperand::null_eq, |lane| {
                    GcOperand::eq_reference(lane.reference())
                }),
            ),
            f,
        );
        vector.clear(f);
        result.upcast::<PropertyValue>()
    }
}

impl FunctionBuilder<'_> {
    /// A local call with three to six actuals needs a vector only when the
    /// active reflection property accepts this recipe and no original argv exists.
    pub(crate) fn compile_deferred_legacy_wide_pack_helper(
        &mut self,
    ) -> Result<Function, EmitError> {
        let mut f = self.begin_helper_body(RuntimeHelperId::DeferredLegacyWidePack);
        let inputs = self.helper_parameters::<DeferredLegacyWidePackParameters>(&mut f);
        let schema = self.runtime_schema();
        let count = inputs.count;
        let array = schema.array_type::<ValueArray>();
        let undefined = schema
            .reserve_gc_local(&mut f)
            .initialize(schema.stored_undefined(&mut f), &mut f);
        let packed = schema.reserve_gc_local(&mut f).initialize(
            array.filled(GcOperand::reference(&undefined, schema), count, &mut f),
            &mut f,
        );
        undefined.clear(&mut f);
        let lanes = [
            &inputs.first,
            &inputs.second,
            &inputs.third,
            &inputs.fourth,
            &inputs.fifth,
            &inputs.sixth,
        ];
        f.instruction(&Instruction::Block(BlockType::Empty));
        let done = f.label_depth();
        for (index, lane) in lanes.into_iter().enumerate() {
            if index >= 3 {
                count.load(&mut f);
                f.instruction(&Instruction::I32Const(index as i32));
                f.instruction(&Instruction::I32Eq);
                f.branch_if_to_label(done);
            }
            let stored = schema.reserve_gc_local(&mut f).initialize(
                schema.struct_type::<StoredValue>().from_value(lane, &mut f),
                &mut f,
            );
            array.write(
                &packed,
                GcIndex::Constant(index as u32),
                GcOperand::reference(&stored, schema),
                schema,
                &mut f,
            );
            stored.clear(&mut f);
        }
        f.instruction(&Instruction::End);
        packed.load(schema, &mut f);
        packed.clear(&mut f);
        inputs.release(&mut f);
        f.instruction(&Instruction::End);
        Ok(self.finish_function(f))
    }
}
