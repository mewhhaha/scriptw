//! Raw call inputs belong to the admitted depth slot until observation or exit.

use super::*;
use crate::arguments_protocol::DeferredLegacyArgumentsPlan;
use crate::gc_types::I32Local;
use crate::gc_types::{
    BindingCell, BindingCellTable, DeclarativeEnvironmentSchema, DeferredLegacyArguments,
    Environment, EnvironmentSchema, GcIndex, GcStackReference, I64Local, StoredValue, ValueArray,
    ValueLocals,
};
use LegacyActivationFrameSchema as Frame;

// The frame and the counted entry share the six-lane packed EqRef ABI.
const LANES: usize = 6;
macro_rules! each_lane {
    ($emit:ident) => {
        $emit!(0, ARG0);
        $emit!(1, ARG1);
        $emit!(2, ARG2);
        $emit!(3, ARG3);
        $emit!(4, ARG4);
        $emit!(5, ARG5);
    };
}

impl FunctionBuilder<'_> {
    pub(crate) fn emit_publish_deferred_source_activation_arguments(
        &self,
        plan: DeferredLegacyArgumentsPlan,
        f: &mut Function,
    ) {
        let Some((owner, frame)) = self
            .source_activation
            .as_ref()
            .and_then(|owner| owner.reflection.as_ref().map(|frame| (owner, frame)))
        else {
            return;
        };
        let s = self.runtime_schema();
        let entry = self
            .body_entry_locals()
            .expect("legacy activation owns an entry");
        s.field(Frame::HAS_RECIPE)
            .write(frame, GcOperand::boolean(true), s, f);
        if owner.reusable_parameters.is_none() && plan.packed_slots() != 0 {
            s.field(Frame::ENVIRONMENT).write(
                frame,
                GcOperand::reference(self.current_environment(), s),
                s,
                f,
            );
        }
        s.field(Frame::MAPPED_PACKED)
            .write(frame, GcOperand::i64(plan.packed_slots()), s, f);

        if let Some(actuals) = entry.counted_local_arguments() {
            let count = actuals.count();
            let lanes = actuals.lanes();
            assert!(
                lanes.len() <= LANES,
                "counted arguments fit the legacy frame"
            );
            actuals.vector().load(s, f).is_null(f);
            f.instruction(&Instruction::If(BlockType::Empty));
            s.field(Frame::ARGC)
                .write(frame, GcOperand::i32_local(count), s, f);
            f.instruction(&Instruction::Block(BlockType::Empty));
            let done = f.label_depth();
            macro_rules! store {
                ($index:literal, $arg:ident) => {{
                    // The live parameter cell already owns the value for a
                    // mapped index. Save original lanes only for unmapped ones.
                    if let Some(lane) = lanes
                        .get($index)
                        .filter(|_| (plan.packed_slots() >> ($index * 8)) & 0xff == 0)
                    {
                        count.load(f);
                        f.instruction(&Instruction::I32Const($index));
                        f.instruction(&Instruction::I32LeU);
                        f.branch_if_to_label(done);
                        s.field(Frame::$arg)
                            .write(frame, GcOperand::eq_reference(lane), s, f);
                    }
                }};
            }
            each_lane!(store);
            f.instruction(&Instruction::End);
            f.instruction(&Instruction::Else);
            s.field(Frame::VECTOR)
                .write(frame, GcOperand::reference(actuals.vector(), s), s, f);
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

    pub(super) fn emit_retire_deferred_legacy_arguments(
        &self,
        owner: &SourceActivation,
        frame: &GcLocal<LegacyActivationFrame>,
        plan: DeferredLegacyArgumentsPlan,
        f: &mut Function,
    ) {
        let s = self.runtime_schema();
        s.field(Frame::MATERIALIZED)
            .read(frame, s, f)
            .reference()
            .is_null(f);
        f.likely(&Instruction::If(BlockType::Empty));
        s.field(Frame::HAS_RECIPE)
            .write(frame, GcOperand::boolean(false), s, f);
        if let Some(slots) = owner.reusable_parameters {
            self.emit_return_mapped_parameter_environment(frame, slots, f);
        } else if plan.packed_slots() != 0 {
            s.field(Frame::ENVIRONMENT)
                .write(frame, GcOperand::null(s), s, f);
        }
        if let Some(actuals) = self
            .body_entry_locals()
            .and_then(|entry| entry.counted_local_arguments())
        {
            actuals.vector().load(s, f).is_null(f);
            f.instruction(&Instruction::If(BlockType::Empty));
            self.emit_clear_legacy_lanes(
                frame,
                plan.packed_slots(),
                actuals.count(),
                actuals.lanes().len(),
                f,
            );
            f.instruction(&Instruction::Else);
            s.field(Frame::VECTOR)
                .write(frame, GcOperand::null(s), s, f);
            f.instruction(&Instruction::End);
        } else {
            s.field(Frame::VECTOR)
                .write(frame, GcOperand::null(s), s, f);
        }
        f.instruction(&Instruction::Else);
        f.rarely_reached();
        // The resolver already cleared the recipe and replaced any borrowed
        // parameter record with an empty spare before exposing its old cells.
        s.field(Frame::MATERIALIZED)
            .write(frame, GcOperand::null(s), s, f);
        f.instruction(&Instruction::End);
    }

    fn emit_clear_legacy_recipe(&self, frame: &GcLocal<LegacyActivationFrame>, f: &mut Function) {
        let s = self.runtime_schema();
        s.field(Frame::HAS_RECIPE)
            .write(frame, GcOperand::boolean(false), s, f);
        s.field(Frame::ENVIRONMENT)
            .write(frame, GcOperand::null(s), s, f);
        s.field(Frame::VECTOR)
            .read(frame, s, f)
            .reference()
            .is_null(f);
        f.instruction(&Instruction::If(BlockType::Empty));
        let count = s.reserve_i32_local(f);
        s.field(Frame::ARGC).read(frame, s, f).store(count, f);
        self.emit_clear_legacy_lanes(frame, 0, count, LANES, f);
        s.release_i32_local(count, f);
        f.instruction(&Instruction::Else);
        s.field(Frame::VECTOR)
            .write(frame, GcOperand::null(s), s, f);
        f.instruction(&Instruction::End);
    }

    fn emit_clear_legacy_lanes(
        &self,
        frame: &GcLocal<LegacyActivationFrame>,
        mapped: i64,
        count: I32Local,
        lane_count: usize,
        f: &mut Function,
    ) {
        let s = self.runtime_schema();
        let fields = [
            Frame::ARG0,
            Frame::ARG1,
            Frame::ARG2,
            Frame::ARG3,
            Frame::ARG4,
            Frame::ARG5,
        ];
        let mut unmapped = fields
            .into_iter()
            .take(lane_count)
            .enumerate()
            .filter(|(index, _)| (mapped >> (index * 8)) & 0xff == 0);
        let Some((first, field)) = unmapped.next() else {
            return;
        };
        // If every actual belongs to a mapped lane, this call could not
        // write a raw reference. One bound covers all remaining raw lanes.
        count.load(f);
        f.instruction(&Instruction::I32Const(first as i32));
        f.instruction(&Instruction::I32GtU);
        f.instruction(&Instruction::If(BlockType::Empty));
        s.field(field).write(frame, GcOperand::null_eq(), s, f);
        for (_, field) in unmapped {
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
        let mapped = s.reserve_i64_local(f);
        let mapped_count = s.reserve_i32_local(f);
        s.field(Frame::MAPPED_PACKED)
            .read(frame, s, f)
            .store_i64(mapped, f);
        // The materializer only visits nonzero mapping bytes. Count the
        // bytes through the last occupied lane, including any holes before it.
        f.instruction(&Instruction::I32Const(i64::BITS as i32 + 7));
        mapped.load(f);
        f.instruction(&Instruction::I64Clz);
        f.instruction(&Instruction::I32WrapI64);
        f.instruction(&Instruction::I32Sub);
        f.instruction(&Instruction::I32Const(3));
        f.instruction(&Instruction::I32ShrU);
        mapped_count.store(f);
        let environment = self.emit_take_legacy_parameter_environment(frame, mapped, f)?;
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
        let packed_lane = s.reserve_eqref_local(f);
        f.instruction(&Instruction::Block(BlockType::Empty));
        let done = f.label_depth();
        macro_rules! load {
            ($index:literal, $arg:ident) => {{
                count.load(f);
                f.instruction(&Instruction::I32Const($index));
                f.instruction(&Instruction::I32LeU);
                f.branch_if_to_label(done);
                let slot = s.reserve_i32_local(f);
                Self::emit_mapped_legacy_slot(mapped, $index, f);
                slot.store(f);
                slot.load(f);
                f.instruction(&Instruction::If(BlockType::Empty));
                self.emit_read_mapped_legacy_slot(&environment, slot, &lane, f);
                f.instruction(&Instruction::Else);
                s.field(Frame::$arg)
                    .read(frame, s, f)
                    .store_eq(&packed_lane, f);
                self.emit_unpack_eqref_into_value(&packed_lane, &lane, f);
                f.instruction(&Instruction::End);
                s.release_i32_local(slot, f);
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
        packed_lane.release(f);
        lane.clear(f);
        vector.replace(packed.load(s, f).nullable(), f);
        packed.clear(f);
        s.release_i32_local(count, f);
        f.instruction(&Instruction::End);

        let recipe = s.reserve_gc_local(f).initialize(
            s.struct_type::<DeferredLegacyArguments>().construct(
                (
                    GcOperand::i32(0),
                    GcOperand::nullable_reference(callee, s),
                    GcOperand::reference(&vector, s),
                    GcOperand::reference(&environment, s),
                    GcOperand::i64_local(mapped),
                    GcOperand::i32_local(mapped_count),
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
        s.release_i32_local(mapped_count, f);
        s.release_i64_local(mapped, f);
        environment.clear(f);
        vector.clear(f);
        let arguments = self.emit_materialize_deferred_legacy_arguments(&recipe, f)?;
        recipe.clear(f);
        Ok(arguments)
    }
    fn emit_mapped_legacy_slot(mapped: I64Local, index: i64, f: &mut Function) {
        mapped.load(f);
        f.instruction(&Instruction::I64Const(index * 8));
        f.instruction(&Instruction::I64ShrU);
        f.instruction(&Instruction::I32WrapI64);
        f.instruction(&Instruction::I32Const(0xff));
        f.instruction(&Instruction::I32And);
    }

    fn emit_read_mapped_legacy_slot(
        &self,
        environment: &GcLocal<Environment, Nullable>,
        slot: I32Local,
        value: &ValueLocals,
        f: &mut Function,
    ) {
        let s = self.runtime_schema();
        let declarative = s.reserve_gc_local(f).initialize(
            s.field(EnvironmentSchema::DECLARATIVE)
                .read(environment, s, f)
                .reference(),
            f,
        );
        let cells = s.reserve_gc_local(f).initialize(
            s.field(DeclarativeEnvironmentSchema::CELLS)
                .read(&declarative, s, f)
                .reference(),
            f,
        );
        slot.load(f);
        f.instruction(&Instruction::I32Const(1));
        f.instruction(&Instruction::I32Sub);
        slot.store(f);
        let cell = s.reserve_gc_local(f).initialize(
            s.array_type::<BindingCellTable>()
                .read(&cells, slot, s, f)
                .reference(),
            f,
        );
        s.struct_type::<BindingCell>()
            .read_value(&cell, value, s, self.runtime_helper_base, f);
        cell.clear(f);
        cells.clear(f);
        declarative.clear(f);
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
