//! Raw call inputs belong to the admitted depth slot until observation or exit.

use super::*;
use crate::arguments_protocol::DeferredLegacyArgumentsPlan;
use crate::gc_types::{
    DeferredLegacyArguments, GcIndex, GcStackReference, StoredValue, ValueArray, ValueLocals,
};
use LegacyActivationFrameSchema as Frame;

// The frame and the counted entry share the six-lane ABI. Keep the three
// representations of each JS value together on both store and reload.
const LANES: usize = 6;
macro_rules! each_lane {
    ($emit:ident) => {
        $emit!(0, ARG0_TAG, ARG0_SCALAR, ARG0_REF);
        $emit!(1, ARG1_TAG, ARG1_SCALAR, ARG1_REF);
        $emit!(2, ARG2_TAG, ARG2_SCALAR, ARG2_REF);
        $emit!(3, ARG3_TAG, ARG3_SCALAR, ARG3_REF);
        $emit!(4, ARG4_TAG, ARG4_SCALAR, ARG4_REF);
        $emit!(5, ARG5_TAG, ARG5_SCALAR, ARG5_REF);
    };
}

impl FunctionBuilder<'_> {
    pub(crate) fn emit_publish_deferred_source_activation_arguments(
        &self,
        plan: DeferredLegacyArgumentsPlan,
        f: &mut Function,
    ) {
        let Some(frame) = self
            .source_activation
            .as_ref()
            .and_then(|owner| owner.reflection.as_ref())
        else {
            return;
        };
        let s = self.runtime_schema();
        let entry = self
            .body_entry_locals()
            .expect("legacy activation owns an entry");
        s.field(Frame::HAS_RECIPE)
            .write(frame, GcOperand::boolean(true), s, f);
        s.field(Frame::ENVIRONMENT).write(
            frame,
            GcOperand::reference(self.current_environment(), s),
            s,
            f,
        );
        s.field(Frame::MAPPED_PACKED)
            .write(frame, GcOperand::i64(plan.packed_slots()), s, f);
        s.field(Frame::MAPPED_COUNT)
            .write(frame, GcOperand::i32(plan.param_count()), s, f);

        if let Some(actuals) = entry.counted_local_arguments() {
            let count = actuals.count();
            let lanes: &[ValueLocals; LANES] = actuals
                .lanes()
                .try_into()
                .expect("deferred legacy arguments use the wide counted entry");
            s.field(Frame::VECTOR)
                .write(frame, GcOperand::reference(actuals.vector(), s), s, f);
            s.field(Frame::ARGC)
                .write(frame, GcOperand::i32_local(count), s, f);
            f.instruction(&Instruction::Block(BlockType::Empty));
            let done = f.label_depth();
            actuals.vector().load(s, f).is_null(f);
            f.instruction(&Instruction::I32Eqz);
            f.branch_if_to_label(done);
            macro_rules! store {
                ($index:literal, $tag:ident, $scalar:ident, $reference:ident) => {{
                    count.load(f);
                    f.instruction(&Instruction::I32Const($index));
                    f.instruction(&Instruction::I32LeU);
                    f.branch_if_to_label(done);
                    let lane = &lanes[$index];
                    s.field(Frame::$tag)
                        .write(frame, GcOperand::i32_local(lane.tag()), s, f);
                    s.field(Frame::$scalar)
                        .write(frame, GcOperand::i64_local(lane.scalar()), s, f);
                    s.field(Frame::$reference).write(
                        frame,
                        GcOperand::eq_reference(lane.reference()),
                        s,
                        f,
                    );
                }};
            }
            each_lane!(store);
            f.instruction(&Instruction::End);
        } else {
            let vector = s
                .reserve_gc_local(f)
                .initialize(entry.arguments().load(s, f), f);
            s.field(Frame::VECTOR)
                .write(frame, GcOperand::nullable_reference(&vector, s), s, f);
            vector.clear(f);
        }
    }

    pub(super) fn emit_clear_legacy_recipe(
        &self,
        frame: &GcLocal<LegacyActivationFrame>,
        f: &mut Function,
    ) {
        let s = self.runtime_schema();
        s.field(Frame::HAS_RECIPE)
            .write(frame, GcOperand::boolean(false), s, f);
        s.field(Frame::ENVIRONMENT)
            .write(frame, GcOperand::null(s), s, f);
        s.field(Frame::VECTOR)
            .write(frame, GcOperand::null(s), s, f);
    }

    pub(super) fn emit_clear_legacy_lanes(
        &self,
        frame: &GcLocal<LegacyActivationFrame>,
        f: &mut Function,
    ) {
        let s = self.runtime_schema();
        s.field(Frame::ARG0_REF)
            .write(frame, GcOperand::null_eq(), s, f);
        s.field(Frame::ARG1_REF)
            .write(frame, GcOperand::null_eq(), s, f);
        let count = s.reserve_i32_local(f);
        s.field(Frame::ARGC).read(frame, s, f).store(count, f);
        count.load(f);
        s.release_i32_local(count, f);
        f.instruction(&Instruction::I32Const(2));
        f.instruction(&Instruction::I32GtU);
        f.instruction(&Instruction::If(BlockType::Empty));
        f.rarely_reached();
        for field in [
            Frame::ARG2_REF,
            Frame::ARG3_REF,
            Frame::ARG4_REF,
            Frame::ARG5_REF,
        ] {
            s.field(field).write(frame, GcOperand::null_eq(), s, f);
        }
        f.instruction(&Instruction::End);
    }

    /// The existing mapped materializer consumes a vector and the activation's
    /// parameter environment. Build its input only for an observing operation.
    pub(super) fn emit_materialize_legacy_frame_arguments(
        &mut self,
        frame: &GcLocal<LegacyActivationFrame>,
        callee: &GcLocal<FunctionObject>,
        f: &mut Function,
    ) -> Result<GcStackReference<ArgumentsObject>, EmitError> {
        let s = self.runtime_schema();
        let vector = s
            .reserve_gc_local::<ValueArray, Nullable>(f)
            .initialize(s.field(Frame::VECTOR).read(frame, s, f).reference(), f);
        vector.load(s, f).is_null(f);
        f.instruction(&Instruction::If(BlockType::Empty));
        let count = s.reserve_i32_local(f);
        s.field(Frame::ARGC).read(frame, s, f).store(count, f);
        let undefined = s.reserve_gc_local(f).initialize(s.stored_undefined(f), f);
        let array = s.array_type::<ValueArray>();
        let packed = s.reserve_gc_local(f).initialize(
            array.filled(GcOperand::reference(&undefined, s), count, f),
            f,
        );
        undefined.clear(f);
        let lane = s.reserve_value_local(f);
        f.instruction(&Instruction::Block(BlockType::Empty));
        let done = f.label_depth();
        macro_rules! load {
            ($index:literal, $tag:ident, $scalar:ident, $reference:ident) => {{
                count.load(f);
                f.instruction(&Instruction::I32Const($index));
                f.instruction(&Instruction::I32LeU);
                f.branch_if_to_label(done);
                s.field(Frame::$tag).read(frame, s, f).store(lane.tag(), f);
                s.field(Frame::$scalar)
                    .read(frame, s, f)
                    .store_i64(lane.scalar(), f);
                s.field(Frame::$reference)
                    .read(frame, s, f)
                    .store_eq(lane.reference(), f);
                let stored = s
                    .reserve_gc_local(f)
                    .initialize(s.struct_type::<StoredValue>().from_value(&lane, f), f);
                array.write(
                    &packed,
                    GcIndex::Constant($index),
                    GcOperand::reference(&stored, s),
                    s,
                    f,
                );
                stored.clear(f);
            }};
        }
        each_lane!(load);
        f.instruction(&Instruction::End);
        lane.clear(f);
        vector.replace(packed.load(s, f).nullable(), f);
        packed.clear(f);
        s.release_i32_local(count, f);
        f.instruction(&Instruction::End);

        let environment = s
            .reserve_gc_local(f)
            .initialize(s.field(Frame::ENVIRONMENT).read(frame, s, f).reference(), f);
        let mapped = s.reserve_i64_local(f);
        let count = s.reserve_i32_local(f);
        s.field(Frame::MAPPED_PACKED)
            .read(frame, s, f)
            .store_i64(mapped, f);
        s.field(Frame::MAPPED_COUNT)
            .read(frame, s, f)
            .store(count, f);
        let recipe = s.reserve_gc_local(f).initialize(
            s.struct_type::<DeferredLegacyArguments>().construct(
                (
                    GcOperand::i32(0),
                    GcOperand::nullable_reference(callee, s),
                    GcOperand::reference(&vector, s),
                    GcOperand::reference(&environment, s),
                    GcOperand::i64_local(mapped),
                    GcOperand::i32_local(count),
                    GcOperand::null(s),
                    GcOperand::i32(0),
                    GcOperand::i32(0),
                    GcOperand::i64(0),
                    GcOperand::null_eq(),
                    GcOperand::i32(0),
                    GcOperand::i64(0),
                    GcOperand::null_eq(),
                ),
                f,
            ),
            f,
        );
        s.release_i32_local(count, f);
        s.release_i64_local(mapped, f);
        environment.clear(f);
        vector.clear(f);
        let arguments = self.emit_materialize_deferred_legacy_arguments(&recipe, f)?;
        recipe.clear(f);
        Ok(arguments)
    }
    pub(super) fn emit_legacy_arguments_value(
        &mut self,
        frame: &GcLocal<LegacyActivationFrame>,
        callee: &GcLocal<FunctionObject>,
        value: &ValueLocals,
        f: &mut Function,
    ) -> Result<(), EmitError> {
        let s = self.runtime_schema();
        let cached = s
            .reserve_gc_local::<ArgumentsObject, Nullable>(f)
            .initialize(
                s.field(LegacyActivationFrameSchema::MATERIALIZED)
                    .read(frame, s, f)
                    .reference(),
                f,
            );
        f.instruction(&Instruction::Block(BlockType::Empty));
        let done = f.label_depth();
        cached.load(s, f).is_null(f);
        f.instruction(&Instruction::If(BlockType::Empty));
        let pending = s.reserve_i32_local(f);
        s.field(LegacyActivationFrameSchema::HAS_RECIPE)
            .read(frame, s, f)
            .store(pending, f);
        pending.load(f);
        s.release_i32_local(pending, f);
        f.instruction(&Instruction::I32Eqz);
        f.branch_if_to_label(done);
        let arguments = self.emit_materialize_legacy_frame_arguments(frame, callee, f)?;
        cached.replace(arguments.nullable(), f);
        self.emit_clear_legacy_recipe(frame, f);
        self.emit_clear_legacy_lanes(frame, f);
        s.field(LegacyActivationFrameSchema::MATERIALIZED).write(
            frame,
            GcOperand::reference(&cached, s),
            s,
            f,
        );
        f.instruction(&Instruction::End);
        let observed = s
            .reserve_gc_local(f)
            .initialize(cached.load(s, f).require_non_null(f), f);
        value.set_reference(&observed, s, f);
        observed.clear(f);
        f.instruction(&Instruction::End);
        cached.clear(f);
        Ok(())
    }
}
