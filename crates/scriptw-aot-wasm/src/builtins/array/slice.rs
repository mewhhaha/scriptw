use super::*;
use crate::gc_types::{
    ArrayIndexedStorageMode, GcIndex, NumberBitsI64Array, NumberPresenceU64Array, PackedValueTable,
};

impl FunctionBuilder<'_> {
    /// ToIntegerOrInfinity followed by clamping to [0, length]. Array-like
    /// lengths fit in 53 bits, so saturating to i64 before clamping keeps
    /// infinities and out-of-range numbers on the correct side of each bound.
    pub(super) fn emit_array_slice_bound(
        &mut self,
        argument: &ValueLocals,
        pending: &CompletionLocals,
        length: I64Local,
        index: I64Local,
        f: &mut Function,
    ) -> Result<(), EmitError> {
        argument.tag().load(f);
        f.instruction(&Instruction::I32Const(WasmRuntimeValueTag::Number.tag()));
        f.instruction(&Instruction::I32Ne);
        self.open_frame(ControlFrameKind::If, f);
        self.emit_value_to_number_payload(argument, pending, f)?;
        self.emit_array_native_propagate(pending, f);
        pending.value().scalar().load(f);
        index.store(f);
        f.instruction(&Instruction::Else);
        argument.scalar().load(f);
        index.store(f);
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);

        index.load(f);
        f.instruction(&Instruction::F64ReinterpretI64);
        f.instruction(&Instruction::I64TruncSatF64S);
        index.store(f);
        // An unsigned comparison accepts every already-clamped index and
        // sends both negative offsets and indices beyond length here.
        index.load(f);
        length.load(f);
        f.instruction(&Instruction::I64GtU);
        self.open_frame(ControlFrameKind::If, f);
        index.load(f);
        f.instruction(&Instruction::I64Const(0));
        f.instruction(&Instruction::I64LtS);
        self.open_frame(ControlFrameKind::If, f);
        length.load(f);
        index.load(f);
        f.instruction(&Instruction::I64Add);
        index.store(f);
        index.load(f);
        f.instruction(&Instruction::I64Const(0));
        index.load(f);
        f.instruction(&Instruction::I64Const(0));
        f.instruction(&Instruction::I64GeS);
        f.instruction(&Instruction::Select);
        index.store(f);
        f.instruction(&Instruction::Else);
        length.load(f);
        index.store(f);
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);
        Ok(())
    }

    /// Once the coercions and the species proof have run, no JavaScript can
    /// intervene between reading the live backing and publishing the copy.
    pub(super) fn emit_packed_array_slice(
        &mut self,
        receiver: &ValueLocals,
        target: &ValueLocals,
        start: I64Local,
        end: I64Local,
        count: I64Local,
        default_species: I32Local,
        finished: crate::emit::ControlTarget,
        f: &mut Function,
    ) {
        if self.is_pruned_for_size() {
            return;
        }
        let s = self.runtime_schema();
        let generic = self.open_frame(ControlFrameKind::Block, f);
        default_species.load(f);
        f.instruction(&Instruction::I32Eqz);
        self.emit_branch_if_to_target(generic, f);
        count.load(f);
        f.instruction(&Instruction::I64Eqz);
        self.emit_branch_if_to_target(finished, f);

        // The flag proves a concrete source Array and a fresh intrinsic
        // result of length count. Dense packed source slots shadow every
        // inherited index. Publishing own data to the fresh result also
        // bypasses its prototype, like CreateDataProperty.
        let source = s
            .reserve_gc_local(f)
            .initialize(receiver.cast_reference::<ArrayObject>(s, f), f);
        let live_length = s.reserve_i64_local(f);
        s.field(ArrayObjectSchema::LENGTH)
            .read(&source, s, f)
            .store_i64(live_length, f);
        live_length.load(f);
        s.field(ArrayObjectSchema::COUNT).read(&source, s, f);
        f.instruction(&Instruction::I64Ne);
        self.emit_branch_if_to_target(generic, f);
        end.load(f);
        live_length.load(f);
        f.instruction(&Instruction::I64GtU);
        self.emit_branch_if_to_target(generic, f);
        s.release_i64_local(live_length, f);
        s.array_storage_is_packed(&source, f);
        f.instruction(&Instruction::I32Eqz);
        self.emit_branch_if_to_target(generic, f);

        let fresh = s
            .reserve_gc_local(f)
            .initialize(target.cast_reference::<ArrayObject>(s, f), f);
        let first = s.reserve_i32_local(f);
        let extent = s.reserve_i32_local(f);
        let capacity = s.reserve_i32_local(f);
        let zero = s.reserve_i32_local(f);
        zero.set_constant(0, f);
        start.load(f);
        f.instruction(&Instruction::I32WrapI64);
        first.store(f);
        count.load(f);
        f.instruction(&Instruction::I32WrapI64);
        extent.store(f);
        // A nonempty range of fully occupied packed storage fits its source
        // backing. Keep the existing power-of-two capacity invariant.
        f.instruction(&Instruction::I32Const(1));
        f.instruction(&Instruction::I32Const(32));
        extent.load(f);
        f.instruction(&Instruction::I32Const(1));
        f.instruction(&Instruction::I32Sub);
        f.instruction(&Instruction::I32Clz);
        f.instruction(&Instruction::I32Sub);
        f.instruction(&Instruction::I32Shl);
        capacity.store(f);

        s.array_storage_mode_is(&source, ArrayIndexedStorageMode::PackedValues, f);
        self.open_frame(ControlFrameKind::If, f);
        let values = s.reserve_gc_local(f).initialize(
            s.field(ArrayObjectSchema::VALUES)
                .read(&source, s, f)
                .reference(),
            f,
        );
        let copy = s.reserve_gc_local(f).initialize(
            s.array_type::<PackedValueTable>()
                .filled(GcOperand::null_eq(), capacity, f),
            f,
        );
        // PackedEqValue slots are immutable values. Reuse them while keeping
        // every mutable slot separate from its source.
        s.array_type::<PackedValueTable>()
            .copy_range_from(&copy, zero, &values, first, extent, s, f);
        s.field(ArrayObjectSchema::VALUES).write(
            &fresh,
            GcOperand::nullable_reference(&copy, s),
            s,
            f,
        );
        s.set_array_storage_mode(&fresh, ArrayIndexedStorageMode::PackedValues, f);
        copy.clear(f);
        values.clear(f);
        f.instruction(&Instruction::Else);
        self.emit_packed_number_slice(&source, &fresh, first, extent, capacity, zero, f);
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);
        s.field(ArrayObjectSchema::COUNT)
            .write(&fresh, GcOperand::i64_local(count), s, f);

        for local in [zero, capacity, extent, first] {
            s.release_i32_local(local, f);
        }
        fresh.clear(f);
        source.clear(f);
        self.emit_branch_to_target(finished, f);
        self.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);
    }

    fn emit_packed_number_slice(
        &mut self,
        source: &GcLocal<ArrayObject>,
        target: &GcLocal<ArrayObject>,
        first: I32Local,
        extent: I32Local,
        capacity: I32Local,
        zero: I32Local,
        f: &mut Function,
    ) {
        let s = self.runtime_schema();
        let numbers = s.reserve_gc_local(f).initialize(
            s.field(ArrayObjectSchema::NUMBERS)
                .read(source, s, f)
                .reference(),
            f,
        );
        let copy = s.reserve_gc_local(f).initialize(
            s.array_type::<NumberBitsI64Array>()
                .filled(GcOperand::i64(0), capacity, f),
            f,
        );
        s.array_type::<NumberBitsI64Array>()
            .copy_range_from(&copy, zero, &numbers, first, extent, s, f);
        numbers.clear(f);

        let words = s.reserve_i32_local(f);
        capacity.load(f);
        f.instruction(&Instruction::I32Const(63));
        f.instruction(&Instruction::I32Add);
        f.instruction(&Instruction::I32Const(6));
        f.instruction(&Instruction::I32ShrU);
        words.store(f);
        let bits = s.reserve_gc_local(f).initialize(
            s.array_type::<NumberPresenceU64Array>()
                .filled(GcOperand::i64(0), words, f),
            f,
        );
        s.release_i32_local(words, f);

        // Every complete prefix word of the dense result is all ones.
        // Partial words and backing padding must still mark only the
        // destination's own indices as present.
        let whole_words = s.reserve_i32_local(f);
        extent.load(f);
        f.instruction(&Instruction::I32Const(6));
        f.instruction(&Instruction::I32ShrU);
        whole_words.store(f);
        whole_words.load(f);
        self.open_frame(ControlFrameKind::If, f);
        s.array_type::<NumberPresenceU64Array>().fill_range(
            &bits,
            GcIndex::Constant(0),
            GcOperand::i64(-1),
            whole_words,
            s,
            f,
        );
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);

        extent.load(f);
        f.instruction(&Instruction::I32Const(63));
        f.instruction(&Instruction::I32And);
        self.open_frame(ControlFrameKind::If, f);
        let tail = s.reserve_i64_local(f);
        f.instruction(&Instruction::I64Const(1));
        extent.load(f);
        f.instruction(&Instruction::I64ExtendI32U);
        f.instruction(&Instruction::I64Shl);
        f.instruction(&Instruction::I64Const(1));
        f.instruction(&Instruction::I64Sub);
        tail.store(f);
        s.array_type::<NumberPresenceU64Array>().write(
            &bits,
            whole_words,
            GcOperand::i64_local(tail),
            s,
            f,
        );
        s.release_i64_local(tail, f);
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);
        s.release_i32_local(whole_words, f);

        // ArrayCreate starts in PackedNumbers mode.
        s.field(ArrayObjectSchema::NUMBERS)
            .write(target, GcOperand::reference(&copy, s), s, f);
        s.field(ArrayObjectSchema::NUMBER_PRESENT).write(
            target,
            GcOperand::reference(&bits, s),
            s,
            f,
        );
        bits.clear(f);
        copy.clear(f);
    }
}
