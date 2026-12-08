//! One private numeric projection for a complete repeated masked-row domain.
use super::*;

pub(super) struct RowProjection {
    values: GcLocal<NumberBitsI64Array, Nullable>,
    period: u32,
    row_mask: u32,
    keys: Vec<Option<CyclicKeyBorrow>>,
    width: u32,
    integers: Option<I32Local>,
}

impl RowProjection {
    pub(super) fn new(
        period: Option<u32>,
        paths: &[CompactReadPath],
        integer_rows: bool,
        builder: &FunctionBuilder<'_>,
        function: &mut Function,
    ) -> Option<Self> {
        let row_period = period?;
        let period = paths
            .iter()
            .filter_map(CompactReadPath::cyclic_key)
            .map(CyclicReadKey::period)
            .fold(row_period, u32::max);
        if !period.is_power_of_two()
            || paths.is_empty()
            || paths
                .iter()
                .any(|path| matches!(path, CompactReadPath::ArrayNumber(..)))
        {
            return None;
        }
        let width = u32::try_from(paths.len()).ok()?;
        let entries = period.checked_mul(width)?;
        i32::try_from(entries.checked_mul(if integer_rows { 2 } else { 1 })?).ok()?;
        Some(Self {
            values: builder
                .runtime_schema()
                .reserve_gc_local(function)
                .initialize_null(builder.runtime_schema(), function),
            period,
            row_mask: row_period - 1,
            keys: paths
                .iter()
                .map(|path| {
                    path.cyclic_key()
                        .map(|key| CyclicKeyBorrow::new(key, builder, function))
                })
                .collect(),
            width,
            integers: integer_rows.then(|| builder.runtime_schema().reserve_i32_local(function)),
        })
    }

    pub(super) fn guard_reuse(
        &self,
        slot: I32Local,
        length: I64Local,
        done: ControlTarget,
        builder: &mut FunctionBuilder<'_>,
        function: &mut Function,
    ) {
        // Admission already bounds 0 <= slot <= length <= 2^20. More than
        // one complete low-bit period makes every preflight row addressable.
        length.load(function);
        slot.load(function);
        function.instruction(&Instruction::I64ExtendI32U);
        function.instruction(&Instruction::I64Sub);
        function.instruction(&Instruction::I64Const(i64::from(self.period)));
        function.instruction(&Instruction::I64LeU);
        builder.emit_branch_if_to_target(done, function);
    }

    pub(super) fn prepare(
        &self,
        rows: &CompactPathBorrow<'_>,
        first_slot: I32Local,
        done: ControlTarget,
        builder: &mut FunctionBuilder<'_>,
        function: &mut Function,
    ) -> Result<(), EmitError> {
        let s = builder.runtime_schema();
        for ((path, name), key) in rows.paths.iter().zip(&rows.names).zip(&self.keys) {
            if let (Some(plan), Some(key)) = (path.cyclic_key(), key) {
                key.prepare(plan, builder, done, function);
            } else if let Some(text) = path.name() {
                let cached = text.cached(builder, function);
                name.replace(cached.load(s, function), function);
                cached.clear(function);
                name.load(s, function).is_null(function);
                builder.emit_branch_if_to_target(done, function);
            }
        }
        // The preallocation gate uses the same current own-data decoder as
        // every preflight row; no streaming shape/slot admission precedes it.
        let first = s.reserve_i32_local(function);
        first_slot.load(function);
        function.instruction(&Instruction::I32Const((self.period - 1) as i32));
        function.instruction(&Instruction::I32And);
        first.store(function);
        let accepted = self.try_prepare_row(rows, first, builder, function)?;
        s.release_i32_local(first, function);
        accepted.load(function);
        s.release_i32_local(accepted, function);
        function.instruction(&Instruction::I32Eqz);
        builder.emit_branch_if_to_target(done, function);
        let index = s.reserve_i32_local(function);
        let cursor = s.reserve_i32_local(function);
        let bits = s.reserve_i64_local(function);
        let entries = (self.period * self.width) as i32;
        index.set_constant(
            entries * if self.integers.is_some() { 2 } else { 1 },
            function,
        );
        self.values.replace(
            s.array_type::<NumberBitsI64Array>()
                .filled(GcOperand::i64(0), index, function)
                .nullable(),
            function,
        );
        cursor.set_constant(0, function);
        index.set_constant(0, function);
        let integer_index = self.integers.map(|all| {
            all.set_constant(1, function);
            let index = s.reserve_i32_local(function);
            index.set_constant(entries, function);
            index
        });
        let finished = builder.open_frame(ControlFrameKind::Block, function);
        let next = builder.open_frame(ControlFrameKind::Loop, function);
        cursor.load(function);
        function.instruction(&Instruction::I32Const(self.period as i32));
        function.instruction(&Instruction::I32GeU);
        builder.emit_branch_if_to_target(finished, function);
        // Canonical own-data decoding may allocate/normalize internal recipes,
        // but invokes no source/provider callback and writes no source local.
        let accepted = self.try_prepare_row(rows, cursor, builder, function)?;
        accepted.load(function);
        s.release_i32_local(accepted, function);
        function.instruction(&Instruction::I32Eqz);
        builder.emit_branch_if_to_target(done, function);
        for number in &rows.numbers {
            number.load(function);
            function.instruction(&Instruction::I64ReinterpretF64);
            bits.store(function);
            s.array_type::<NumberBitsI64Array>().write(
                &self.values,
                index,
                GcOperand::i64_local(bits),
                s,
                function,
            );
            if let (Some(all), Some(integer_index)) = (self.integers, integer_index) {
                // Preserve the full payload for ordered Number execution.
                // Only an identical signed-int32 roundtrip enables the
                // parallel integer columns, including for the sign of zero.
                number.load(function);
                function.instruction(&Instruction::I32TruncSatF64S);
                function.instruction(&Instruction::I64ExtendI32S);
                let integer = s.reserve_i64_local(function);
                integer.store(function);
                all.load(function);
                integer.load(function);
                function.instruction(&Instruction::F64ConvertI64S);
                function.instruction(&Instruction::I64ReinterpretF64);
                bits.load(function);
                function.instruction(&Instruction::I64Eq);
                function.instruction(&Instruction::I32And);
                all.store(function);
                s.array_type::<NumberBitsI64Array>().write(
                    &self.values,
                    integer_index,
                    GcOperand::i64_local(integer),
                    s,
                    function,
                );
                integer_index.load(function);
                function.instruction(&Instruction::I32Const(1));
                function.instruction(&Instruction::I32Add);
                integer_index.store(function);
                s.release_i64_local(integer, function);
            }
            index.load(function);
            function.instruction(&Instruction::I32Const(1));
            function.instruction(&Instruction::I32Add);
            index.store(function);
        }
        cursor.load(function);
        function.instruction(&Instruction::I32Const(1));
        function.instruction(&Instruction::I32Add);
        cursor.store(function);
        builder.emit_branch_to_target(next, function);
        builder.pop_control(ControlFrameKind::Loop);
        function.instruction(&Instruction::End);
        builder.pop_control(ControlFrameKind::Block);
        function.instruction(&Instruction::End);
        s.release_i64_local(bits, function);
        if let Some(index) = integer_index {
            s.release_i32_local(index, function);
        }
        s.release_i32_local(cursor, function);
        s.release_i32_local(index, function);
        Ok(())
    }

    /// Keep the complete current row rooted across canonical recipe resolution.
    /// Every miss clears private scratch before the original whole-loop path.
    fn try_prepare_row(
        &self,
        rows: &CompactPathBorrow<'_>,
        slot: I32Local,
        builder: &mut FunctionBuilder<'_>,
        function: &mut Function,
    ) -> Result<I32Local, EmitError> {
        let s = builder.runtime_schema();
        let accepted = s.reserve_i32_local(function);
        accepted.set_constant(0, function);
        let row_slot = if self.row_mask + 1 == self.period {
            None
        } else {
            let row_slot = s.reserve_i32_local(function);
            slot.load(function);
            function.instruction(&Instruction::I32Const(self.row_mask as i32));
            function.instruction(&Instruction::I32And);
            row_slot.store(function);
            Some(row_slot)
        };
        let packed = s.reserve_eqref_local(function);
        s.array_type::<PackedValueTable>()
            .read(&rows.values, row_slot.unwrap_or(slot), s, function)
            .store_eq(&packed, function);
        if let Some(row_slot) = row_slot {
            s.release_i32_local(row_slot, function);
        }
        let row = s.reserve_value_local(function);
        row.set_undefined(function);
        let key = s.reserve_value_local(function);
        key.set_undefined(function);
        let result = s.reserve_completion(function);
        result.initialize(function);
        let declined = builder.open_frame(ControlFrameKind::Block, function);
        packed.non_null_or_branch(builder.local_branch_label(declined), function);
        builder.emit_unpack_eqref_fast_into_value(&packed, &row, function);
        for (((path, name), number), cyclic) in rows
            .paths
            .iter()
            .zip(&rows.names)
            .zip(&rows.numbers)
            .zip(&self.keys)
        {
            if let Some(cyclic) = cyclic {
                cyclic.read(slot, &key, builder, declined, function);
            } else {
                let text = s
                    .reserve_gc_local(function)
                    .initialize(name.load(s, function).require_non_null(function), function);
                key.set_reference(&text, s, function);
                text.clear(function);
            }
            let found = builder.emit_raw_string_own_data_read(&row, &key, &result, function)?;
            found.load(function);
            s.release_i32_local(found, function);
            function.instruction(&Instruction::I32Eqz);
            builder.emit_branch_if_to_target(declined, function);
            result.value().tag().load(function);
            function.instruction(&Instruction::I32Const(path.tag().tag()));
            function.instruction(&Instruction::I32Ne);
            builder.emit_branch_if_to_target(declined, function);
            if matches!(path, CompactReadPath::StringLength(_)) {
                result.value().reference().load(function);
                function.instruction(&Instruction::RefTestNonNull(
                    s.reference_type::<StringValue>(crate::gc_types::GcNullability::NonNullable)
                        .heap_type,
                ));
                function.instruction(&Instruction::I32Eqz);
                builder.emit_branch_if_to_target(declined, function);
                let text = s.reserve_gc_local(function).initialize(
                    result.value().cast_reference::<StringValue>(s, function),
                    function,
                );
                let length = s.reserve_i64_local(function);
                builder.emit_native_gc_string_length(&text, length, function);
                length.load(function);
                function.instruction(&Instruction::F64ConvertI64U);
                s.release_i64_local(length, function);
                text.clear(function);
            } else {
                // Construction excludes ArrayNumber paths.
                result.value().scalar().load(function);
                function.instruction(&Instruction::F64ReinterpretI64);
            }
            number.store(function);
        }
        accepted.set_constant(1, function);
        builder.pop_control(ControlFrameKind::Block);
        function.instruction(&Instruction::End);
        result.clear(function);
        key.clear(function);
        row.clear(function);
        packed.release(function);
        Ok(accepted)
    }

    pub(super) fn read_row(
        &self,
        rows: &CompactPathBorrow<'_>,
        slot: I32Local,
        integer: bool,
        builder: &FunctionBuilder<'_>,
        function: &mut Function,
    ) {
        let s = builder.runtime_schema();
        let index = s.reserve_i32_local(function);
        slot.load(function);
        function.instruction(&Instruction::I32Const((self.period - 1) as i32));
        function.instruction(&Instruction::I32And);
        function.instruction(&Instruction::I32Const(self.width as i32));
        function.instruction(&Instruction::I32Mul);
        if integer {
            function.instruction(&Instruction::I32Const((self.period * self.width) as i32));
            function.instruction(&Instruction::I32Add);
        }
        index.store(function);
        for (at, number) in rows.numbers.iter().enumerate() {
            if at != 0 {
                index.load(function);
                function.instruction(&Instruction::I32Const(1));
                function.instruction(&Instruction::I32Add);
                index.store(function);
            }
            s.array_type::<NumberBitsI64Array>()
                .read(&self.values, index, s, function);
            if integer {
                function.instruction(&Instruction::I32WrapI64);
                rows.int32s[at].store(function);
            } else {
                function.instruction(&Instruction::F64ReinterpretI64);
                number.store(function);
            }
        }
        s.release_i32_local(index, function);
    }

    pub(super) fn require_integers(
        &self,
        decline: ControlTarget,
        builder: &FunctionBuilder<'_>,
        function: &mut Function,
    ) {
        self.integers
            .expect("integer projection planned")
            .load(function);
        function.instruction(&Instruction::I32Eqz);
        builder.emit_branch_if_to_target(decline, function);
    }

    pub(super) fn clear_roots(&self, builder: &FunctionBuilder<'_>, function: &mut Function) {
        self.values.set_null(builder.runtime_schema(), function);
        for key in self.keys.iter().flatten() {
            key.clear_roots(builder, function);
        }
    }

    pub(super) fn release(self, schema: &RuntimeSchema, function: &mut Function) {
        if let Some(integers) = self.integers {
            schema.release_i32_local(integers, function);
        }
        self.values.clear(function);
        for key in self.keys.into_iter().flatten() {
            key.release(function);
        }
    }
}
