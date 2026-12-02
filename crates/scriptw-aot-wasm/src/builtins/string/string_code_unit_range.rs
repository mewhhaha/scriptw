use super::*;

enum StringRangeOperation {
    Slice,
    Substring,
    Substr,
}

/// Only the normalizer below can construct the completed interval; publishing
/// consumes it so no caller can mutate one bound after selecting its length.
#[must_use]
struct NormalizedStringRange {
    start: I64Local,
    end: I64Local,
}
impl NormalizedStringRange {
    fn materialize(
        self,
        b: &FunctionBuilder<'_>,
        string: &GcLocal<StringValue>,
        f: &mut Function,
    ) -> GcStackReference<StringValue> {
        let result = b.emit_gc_string_slice(string, self.start, self.end, f);
        b.runtime_schema().release_i64_local(self.end, f);
        b.runtime_schema().release_i64_local(self.start, f);
        result
    }
}

impl FunctionBuilder<'_> {
    pub(crate) fn emit_guarded_string_slice(
        &mut self,
        receiver: &GcLocal<StringValue>,
        start: &ValueLocals,
        end: Option<&ValueLocals>,
        output: &CompletionLocals,
        miss: ControlTarget,
        f: &mut Function,
    ) -> Result<(), EmitError> {
        let s = self.runtime_schema();
        let length = s.reserve_i32_local(f);
        let from = s.reserve_i32_local(f);
        let to = s.reserve_i32_local(f);
        let units = s
            .field(StringValueSchema::CODE_UNITS)
            .read(receiver, s, f)
            .reference();
        s.array_type::<CodeUnitArray>().length_top(units, f);
        length.store(f);
        self.emit_integral_slice_bound(start, length, from, miss, f);
        length.load(f);
        to.store(f);
        if let Some(end) = end {
            end.tag().load(f);
            f.instruction(&Instruction::I32Const(WasmRuntimeValueTag::Undefined.tag()));
            f.instruction(&Instruction::I32Ne);
            self.open_frame(ControlFrameKind::If, f);
            self.emit_integral_slice_bound(end, length, to, miss, f);
            self.pop_control(ControlFrameKind::If);
            f.instruction(&Instruction::End);
        }
        self.emit_primitive_string_range(receiver, from, to, length, output, f)?;
        for local in [to, from, length] {
            s.release_i32_local(local, f);
        }
        Ok(())
    }

    fn emit_integral_slice_bound(
        &mut self,
        value: &ValueLocals,
        length: I32Local,
        bound: I32Local,
        miss: ControlTarget,
        f: &mut Function,
    ) {
        let s = self.runtime_schema();
        value.tag().load(f);
        f.instruction(&Instruction::I32Const(WasmRuntimeValueTag::Number.tag()));
        f.instruction(&Instruction::I32Ne);
        self.emit_branch_if_to_target(miss, f);
        let number = s.reserve_f64_local(f);
        value.scalar().load(f);
        f.instruction(&Instruction::F64ReinterpretI64);
        number.store(f);
        number.load(f);
        f.instruction(&Instruction::F64Trunc);
        number.load(f);
        f.instruction(&Instruction::F64Ne);
        number.load(f);
        f.instruction(&Instruction::F64Abs);
        f.instruction(&Instruction::F64Const(f64::INFINITY.into()));
        f.instruction(&Instruction::F64Eq);
        f.instruction(&Instruction::I32Or);
        self.emit_branch_if_to_target(miss, f);

        // The entire String length domain fits in i32. Saturation preserves
        // exactly which end is selected by a larger integral argument.
        number.load(f);
        f.instruction(&Instruction::I32TruncSatF64S);
        bound.store(f);
        s.release_f64_local(number, f);
        bound.load(f);
        f.instruction(&Instruction::I32Const(0));
        f.instruction(&Instruction::I32LtS);
        f.instruction(&Instruction::If(BlockType::Result(ValType::I32)));
        bound.load(f);
        length.load(f);
        f.instruction(&Instruction::I32Add);
        bound.store(f);
        bound.load(f);
        f.instruction(&Instruction::I32Const(0));
        bound.load(f);
        f.instruction(&Instruction::I32Const(0));
        f.instruction(&Instruction::I32GtS);
        f.instruction(&Instruction::Select);
        f.instruction(&Instruction::Else);
        bound.load(f);
        length.load(f);
        bound.load(f);
        length.load(f);
        f.instruction(&Instruction::I32LtU);
        f.instruction(&Instruction::Select);
        f.instruction(&Instruction::End);
        bound.store(f);
    }

    pub(super) fn emit_primitive_string_range(
        &mut self,
        receiver: &GcLocal<StringValue>,
        from: I32Local,
        to: I32Local,
        length: I32Local,
        output: &CompletionLocals,
        f: &mut Function,
    ) -> Result<(), EmitError> {
        let s = self.runtime_schema();
        let done = self.open_frame(ControlFrameKind::Block, f);
        from.load(f);
        f.instruction(&Instruction::I32Eqz);
        to.load(f);
        length.load(f);
        f.instruction(&Instruction::I32Eq);
        f.instruction(&Instruction::I32And);
        self.open_frame(ControlFrameKind::If, f);
        output.value().set_reference(receiver, s, f);
        self.emit_branch_to_target(done, f);
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);
        // These bounds already use the backing's index type. Copy a partial
        // range directly without rechecking the full-span case or converting
        // the indices to i64 and back in the general slicing emitter.
        let units = s.reserve_gc_local(f).initialize(
            s.field(StringValueSchema::CODE_UNITS)
                .read(receiver, s, f)
                .reference(),
            f,
        );
        self.emit_code_units_slice_to_value(&units, from, to, output.value(), f)?;
        units.clear(f);
        self.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);
        output.set_kind(CompletionKind::Normal, f);
        Ok(())
    }

    /// Copies a bounded interval directly into an exact-size String.
    /// An empty or reversed interval reuses the interned empty String.
    pub(super) fn emit_code_units_slice_to_value(
        &mut self,
        units: &GcLocal<CodeUnitArray>,
        start: I32Local,
        end: I32Local,
        destination: &ValueLocals,
        f: &mut Function,
    ) -> Result<(), EmitError> {
        let s = self.runtime_schema();
        start.load(f);
        end.load(f);
        f.instruction(&Instruction::I32GeU);
        self.open_frame(ControlFrameKind::If, f);
        let empty = s
            .reserve_gc_local(f)
            .initialize(self.emit_interned_string_reference("", f)?, f);
        destination.set_reference(&empty, s, f);
        empty.clear(f);
        f.instruction(&Instruction::Else);
        let span = s.reserve_i32_local(f);
        end.load(f);
        start.load(f);
        f.instruction(&Instruction::I32Sub);
        span.store(f);
        let zero = s.reserve_i32_local(f);
        zero.set_constant(0, f);
        let construction = StringConstruction::allocate(s, s.reserve_gc_local(f), span, f);
        construction.copy_units_range_from(zero, units, start, span, s, f);
        s.release_i32_local(zero, f);
        let part = s
            .reserve_gc_local(f)
            .initialize(construction.publish(s, f), f);
        destination.set_reference(&part, s, f);
        part.clear(f);
        s.release_i32_local(span, f);
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);
        Ok(())
    }

    pub(crate) fn compile_string_slice_range_builtin(
        &mut self,
        f: &mut Function,
    ) -> Result<(), EmitError> {
        self.emit_native_string_range(StringRangeOperation::Slice, f)
    }
    pub(crate) fn compile_string_substring_range_builtin(
        &mut self,
        f: &mut Function,
    ) -> Result<(), EmitError> {
        self.emit_native_string_range(StringRangeOperation::Substring, f)
    }
    pub(crate) fn emit_string_prototype_substr_builtin(
        &mut self,
        f: &mut Function,
    ) -> Result<(), EmitError> {
        self.emit_native_string_range(StringRangeOperation::Substr, f)
    }

    fn emit_native_string_range(
        &mut self,
        operation: StringRangeOperation,
        f: &mut Function,
    ) -> Result<(), EmitError> {
        self.emit_with_native_string_receiver(f, |b, string, output, exit, f| {
            let s = b.runtime_schema();
            let first = s.reserve_value_local(f);
            let second = s.reserve_value_local(f);
            let pending = s.reserve_completion(f);
            let length = s.reserve_i64_local(f);
            let start = s.reserve_i64_local(f);
            let end = s.reserve_i64_local(f);
            let temporary = s.reserve_i64_local(f);
            b.emit_native_gc_string_length(string, length, f);
            b.emit_builtin_arg_to_value(0, &first, f);
            b.emit_builtin_arg_to_value(1, &second, f);
            b.emit_value_to_number_payload(&first, &pending, f)?;
            b.emit_native_string_abrupt_exit(&pending, output, exit, f);
            match &operation {
                StringRangeOperation::Slice | StringRangeOperation::Substr => b
                    .emit_to_slice_index_clamped_to_string_len(
                        pending.value().scalar(),
                        length,
                        start,
                        f,
                    ),
                StringRangeOperation::Substring => b.emit_to_integer_clamped_to_string_len(
                    pending.value().scalar(),
                    length,
                    start,
                    f,
                ),
            }
            second.tag().load(f);
            f.instruction(&Instruction::I32Const(WasmRuntimeValueTag::Undefined.tag()));
            f.instruction(&Instruction::I32Eq);
            b.open_frame(ControlFrameKind::If, f);
            length.load(f);
            end.store(f);
            f.instruction(&Instruction::Else);
            b.emit_value_to_number_payload(&second, &pending, f)?;
            b.emit_native_string_abrupt_exit(&pending, output, exit, f);
            match &operation {
                StringRangeOperation::Slice => b.emit_to_slice_index_clamped_to_string_len(
                    pending.value().scalar(),
                    length,
                    end,
                    f,
                ),
                StringRangeOperation::Substring => b.emit_to_integer_clamped_to_string_len(
                    pending.value().scalar(),
                    length,
                    end,
                    f,
                ),
                StringRangeOperation::Substr => {
                    b.emit_to_integer_clamped_to_string_len(
                        pending.value().scalar(),
                        length,
                        temporary,
                        f,
                    );
                    start.load(f);
                    temporary.load(f);
                    f.instruction(&Instruction::I64Add);
                    end.store(f);
                    end.load(f);
                    length.load(f);
                    f.instruction(&Instruction::I64GtU);
                    b.open_frame(ControlFrameKind::If, f);
                    length.load(f);
                    end.store(f);
                    b.pop_control(ControlFrameKind::If);
                    f.instruction(&Instruction::End);
                }
            }
            b.pop_control(ControlFrameKind::If);
            f.instruction(&Instruction::End);
            match operation {
                StringRangeOperation::Slice | StringRangeOperation::Substr => {
                    end.load(f);
                    start.load(f);
                    f.instruction(&Instruction::I64LtU);
                    b.open_frame(ControlFrameKind::If, f);
                    start.load(f);
                    end.store(f);
                    b.pop_control(ControlFrameKind::If);
                    f.instruction(&Instruction::End);
                }
                StringRangeOperation::Substring => {
                    end.load(f);
                    start.load(f);
                    f.instruction(&Instruction::I64LtU);
                    b.open_frame(ControlFrameKind::If, f);
                    end.load(f);
                    temporary.store(f);
                    start.load(f);
                    end.store(f);
                    temporary.load(f);
                    start.store(f);
                    b.pop_control(ControlFrameKind::If);
                    f.instruction(&Instruction::End);
                }
            }
            let range = NormalizedStringRange { start, end };
            let selected = s
                .reserve_gc_local(f)
                .initialize(range.materialize(b, string, f), f);
            b.emit_native_string_normal_reference(&selected, output, f);
            selected.clear(f);
            s.release_i64_local(temporary, f);
            s.release_i64_local(length, f);
            pending.clear(f);
            second.clear(f);
            first.clear(f);
            Ok(())
        })
    }
}
