//! Preserve the original actuals before mapped parameter initialization.

use super::*;
use crate::arguments_protocol::DeferredLegacyArgumentsPlan;
use crate::function_entry::BodyEntryLocals;
use crate::gc_types::{
    DeferredLegacyArguments, Environment, GcIndex, GcOperand, GcStackReference, PropertyValue,
    RuntimeSchema, StoredValue, ValueArray, ValueLocals,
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
                let array = schema.array_type::<ValueArray>();
                let undefined = schema
                    .reserve_gc_local(f)
                    .initialize(schema.stored_undefined(f), f);
                let packed = schema.reserve_gc_local(f).initialize(
                    array.filled(GcOperand::reference(&undefined, schema), count, f),
                    f,
                );
                undefined.clear(f);
                for (index, lane) in lanes.iter().enumerate() {
                    if index >= 3 {
                        count.load(f);
                        f.instruction(&Instruction::I32Const(index as i32));
                        f.instruction(&Instruction::I32GtU);
                        f.instruction(&Instruction::If(BlockType::Empty));
                    }
                    let stored = schema
                        .reserve_gc_local(f)
                        .initialize(schema.struct_type::<StoredValue>().from_value(lane, f), f);
                    array.write(
                        &packed,
                        GcIndex::Constant(index as u32),
                        GcOperand::reference(&stored, schema),
                        schema,
                        f,
                    );
                    stored.clear(f);
                    if index >= 3 {
                        f.instruction(&Instruction::End);
                    }
                }
                vector.replace(packed.load(schema, f).nullable(), f);
                packed.clear(f);
                f.instruction(&Instruction::End);
                (
                    vector,
                    GcOperand::i32_local(count),
                    Some(&lanes[0]),
                    Some(&lanes[1]),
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
