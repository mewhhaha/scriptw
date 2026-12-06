//! A growable UTF-16 buffer owned by one serialization. Its code units are
//! writable only through this cursor; publication always copies the used
//! prefix, so no published String ever aliases still-writable storage.
use super::*;

/// The live units and used length of one accumulator, held in locals between
/// two calls that may append to the same accumulator. `close` writes the
/// length back; growth writes the replacement backing immediately.
#[must_use = "an accumulator cursor must write its length back"]
pub(crate) struct StringAccumulatorCursor {
    units: GcLocal<CodeUnitArray>,
    length: I32Local,
}

impl StringAccumulatorCursor {
    /// A fresh empty accumulator with `capacity` spare code units.
    pub(crate) fn allocate(
        schema: &RuntimeSchema,
        capacity: i32,
        function: &mut Function,
    ) -> GcStackReference<StringAccumulator> {
        assert!(
            capacity >= 0 && i64::from(capacity) <= MAX_STRING_LENGTH,
            "accumulator capacity is nonnegative and within MAX_STRING_LENGTH"
        );
        function.instruction(&Instruction::I32Const(0));
        function.instruction(&Instruction::I32Const(capacity));
        function.instruction(&Instruction::ArrayNew(
            schema.array_type::<CodeUnitArray>().type_index().raw(),
        ));
        function.instruction(&Instruction::I32Const(0));
        schema.struct_type::<StringAccumulator>().emit_new(function);
        GcStackReference::new()
    }

    pub(crate) fn open(
        owner: &GcLocal<StringAccumulator>,
        schema: &RuntimeSchema,
        function: &mut Function,
    ) -> Self {
        let units = schema.reserve_gc_local(function).initialize(
            schema
                .field(StringAccumulatorSchema::UNITS)
                .read(owner, schema, function)
                .reference(),
            function,
        );
        let length = schema.reserve_i32_local(function);
        schema
            .field(StringAccumulatorSchema::LENGTH)
            .read(owner, schema, function)
            .store(length, function);
        Self { units, length }
    }

    /// The live backing, for the sibling kernel that appends a plain run.
    pub(super) fn units(&self) -> &GcLocal<CodeUnitArray> {
        &self.units
    }

    /// The used length, usable as a later `truncate` mark.
    pub(crate) fn length(&self) -> I32Local {
        self.length
    }

    /// Forget units appended after `mark`, an earlier `length` of this buffer.
    pub(crate) fn truncate(&self, mark: I32Local, function: &mut Function) {
        mark.load(function);
        self.length.load(function);
        function.instruction(&Instruction::I32GtU);
        function.instruction(&Instruction::If(BlockType::Empty));
        function.instruction(&Instruction::Unreachable);
        function.instruction(&Instruction::End);
        mark.load(function);
        self.length.store(function);
    }

    /// Guarantee room for `extra` more units after the used length.
    ///
    /// `extra` must be a nonnegative `i32` (`<= i32::MAX`). Because
    /// `self.length <= capacity <= MAX_STRING_LENGTH` is an invariant,
    /// `u32(length) + u32(extra)` cannot wrap around `2^32`, so the fast path
    /// (`needed <= capacity`) proves `needed <= MAX_STRING_LENGTH` with no
    /// extra check. Branches to `overflow` without mutating the accumulator
    /// whenever `needed` overflows `i32` or exceeds `MAX_STRING_LENGTH`.
    pub(crate) fn reserve(
        &self,
        owner: &GcLocal<StringAccumulator>,
        extra: I32Local,
        overflow: crate::LabelDepth,
        schema: &RuntimeSchema,
        function: &mut Function,
    ) {
        let max_length =
            i32::try_from(MAX_STRING_LENGTH).expect("MAX_STRING_LENGTH fits the i32 domain");
        let array = schema.array_type::<CodeUnitArray>();
        let needed = schema.reserve_i32_local(function);
        let capacity = schema.reserve_i32_local(function);
        self.length.load(function);
        extra.load(function);
        function.instruction(&Instruction::I32Add);
        needed.store(function);
        array.length(&self.units, schema, function);
        capacity.store(function);
        needed.load(function);
        capacity.load(function);
        function.instruction(&Instruction::I32GtU);
        function.unlikely(&Instruction::If(BlockType::Empty));
        // Unsigned comparison catches both signed i32 overflow and > MAX_STRING_LENGTH.
        needed.load(function);
        function.instruction(&Instruction::I32Const(max_length));
        function.instruction(&Instruction::I32GtU);
        function.branch_if_to_label(overflow);
        // Double, grow to at least `needed + 16` (leaving headroom for
        // trailing punctuation or short keys/indents so a large element does
        // not immediately trigger another full-buffer copy), and clamp to
        // `MAX_STRING_LENGTH` so growth preserves the capacity invariant and
        // never OOM-traps past the representable String limit.
        capacity.load(function);
        function.instruction(&Instruction::I32Const(1));
        function.instruction(&Instruction::I32Shl);
        capacity.store(function);
        capacity.load(function);
        needed.load(function);
        function.instruction(&Instruction::I32LtU);
        function.instruction(&Instruction::If(BlockType::Empty));
        needed.load(function);
        function.instruction(&Instruction::I32Const(16));
        function.instruction(&Instruction::I32Add);
        capacity.store(function);
        function.instruction(&Instruction::End);
        capacity.load(function);
        function.instruction(&Instruction::I32Const(max_length));
        function.instruction(&Instruction::I32GtU);
        function.instruction(&Instruction::If(BlockType::Empty));
        capacity.set_constant(max_length, function);
        function.instruction(&Instruction::End);
        let grown = schema.reserve_gc_local(function).initialize(
            array.filled(GcOperand::i32(0), capacity, function),
            function,
        );
        emit_code_unit_copy(
            &grown,
            None,
            &self.units,
            None,
            self.length,
            INLINE_CODE_UNIT_COPY_LIMIT,
            schema,
            function,
        );
        self.units.replace(grown.load(schema, function), function);
        grown.clear(function);
        schema.field(StringAccumulatorSchema::UNITS).write(
            owner,
            GcOperand::reference(&self.units, schema),
            schema,
            function,
        );
        function.instruction(&Instruction::End);
        schema.release_i32_local(capacity, function);
        schema.release_i32_local(needed, function);
    }

    /// Append one unit to room already secured by `reserve`.
    pub(crate) fn push(&self, unit: I32Local, schema: &RuntimeSchema, function: &mut Function) {
        self.units.load(schema, function);
        self.length.load(function);
        unit.load(function);
        schema.array_type::<CodeUnitArray>().emit_set(function);
        self.length.load(function);
        function.instruction(&Instruction::I32Const(1));
        function.instruction(&Instruction::I32Add);
        self.length.store(function);
    }

    /// Append `count` UTF-16 units from `source` at `start`. The caller
    /// establishes the source bounds and reserves room for `count` units
    /// before copying, as for `push`.
    pub(crate) fn append_reserved_span(
        &self,
        source: &GcLocal<CodeUnitArray>,
        start: I32Local,
        count: I32Local,
        schema: &RuntimeSchema,
        function: &mut Function,
    ) {
        self.copy_reserved_units(source, Some(start), count, schema, function);
    }

    /// Append compiler punctuation such as JSON brackets without a String.
    pub(crate) fn push_literal(
        &self,
        owner: &GcLocal<StringAccumulator>,
        text: &str,
        overflow: crate::LabelDepth,
        schema: &RuntimeSchema,
        function: &mut Function,
    ) {
        let units: Vec<u16> = text.encode_utf16().collect();
        let extra = schema.reserve_i32_local(function);
        extra.set_constant(
            i32::try_from(units.len()).expect("compiler literal fits the Wasm string domain"),
            function,
        );
        self.reserve(owner, extra, overflow, schema, function);
        schema.release_i32_local(extra, function);
        let array = schema.array_type::<CodeUnitArray>();
        for (offset, unit) in units.iter().enumerate() {
            self.units.load(schema, function);
            self.length.load(function);
            if offset != 0 {
                function.instruction(&Instruction::I32Const(
                    i32::try_from(offset).expect("compiler literal offset fits"),
                ));
                function.instruction(&Instruction::I32Add);
            }
            function.instruction(&Instruction::I32Const(i32::from(*unit)));
            array.emit_set(function);
        }
        self.length.load(function);
        function.instruction(&Instruction::I32Const(
            i32::try_from(units.len()).expect("compiler literal fits the Wasm string domain"),
        ));
        function.instruction(&Instruction::I32Add);
        self.length.store(function);
    }

    /// Append the decimal digits of a nonnegative I32, which is how
    /// Number::toString spells an integral Number of that range.
    pub(crate) fn push_decimal(
        &self,
        owner: &GcLocal<StringAccumulator>,
        value: I32Local,
        overflow: crate::LabelDepth,
        schema: &RuntimeSchema,
        function: &mut Function,
    ) {
        let array = schema.array_type::<CodeUnitArray>();
        let digits = schema.reserve_i32_local(function);
        let rest = schema.reserve_i32_local(function);
        let quot = schema.reserve_i32_local(function);
        let at = schema.reserve_i32_local(function);
        // Branchless digit count avoids a first division loop; reserving the
        // exact digit count also keeps the MAX_STRING_LENGTH boundary exact.
        function.instruction(&Instruction::I32Const(1));
        for threshold in [
            10u32,
            100,
            1_000,
            10_000,
            100_000,
            1_000_000,
            10_000_000,
            100_000_000,
            1_000_000_000,
        ] {
            value.load(function);
            function.instruction(&Instruction::I32Const(threshold as i32));
            function.instruction(&Instruction::I32GeU);
            function.instruction(&Instruction::I32Add);
        }
        digits.store(function);
        self.reserve(owner, digits, overflow, schema, function);
        self.length.load(function);
        digits.load(function);
        function.instruction(&Instruction::I32Add);
        self.length.store(function);
        // The digits are written from the last one back.
        self.length.load(function);
        at.store(function);
        value.load(function);
        rest.store(function);
        function.instruction(&Instruction::Loop(BlockType::Empty));
        at.load(function);
        function.instruction(&Instruction::I32Const(1));
        function.instruction(&Instruction::I32Sub);
        at.store(function);
        rest.load(function);
        function.instruction(&Instruction::I32Const(10));
        function.instruction(&Instruction::I32DivU);
        quot.store(function);
        self.units.access(function);
        at.load(function);
        rest.load(function);
        quot.load(function);
        function.instruction(&Instruction::I32Const(10));
        function.instruction(&Instruction::I32Mul);
        function.instruction(&Instruction::I32Sub);
        function.instruction(&Instruction::I32Const(i32::from(b'0')));
        function.instruction(&Instruction::I32Add);
        array.emit_set(function);
        quot.load(function);
        rest.store(function);
        rest.load(function);
        function.instruction(&Instruction::BrIf(0));
        function.instruction(&Instruction::End);
        schema.release_i32_local(at, function);
        schema.release_i32_local(quot, function);
        schema.release_i32_local(rest, function);
        schema.release_i32_local(digits, function);
    }

    /// Append every unit of a published String.
    pub(crate) fn append_string(
        &self,
        owner: &GcLocal<StringAccumulator>,
        string: &GcLocal<StringValue>,
        overflow: crate::LabelDepth,
        schema: &RuntimeSchema,
        function: &mut Function,
    ) {
        let source = schema.reserve_gc_local(function).initialize(
            schema
                .field(StringValueSchema::CODE_UNITS)
                .read(string, schema, function)
                .reference(),
            function,
        );
        let count = schema.reserve_i32_local(function);
        schema
            .array_type::<CodeUnitArray>()
            .length(&source, schema, function);
        count.store(function);
        self.reserve(owner, count, overflow, schema, function);
        self.copy_reserved_units(&source, None, count, schema, function);
        schema.release_i32_local(count, function);
        source.clear(function);
    }

    fn copy_reserved_units(
        &self,
        source: &GcLocal<CodeUnitArray>,
        start: Option<I32Local>,
        count: I32Local,
        schema: &RuntimeSchema,
        function: &mut Function,
    ) {
        emit_code_unit_copy(
            &self.units,
            Some(self.length),
            source,
            start,
            count,
            INLINE_CONCATENATION_COPY_LIMIT,
            schema,
            function,
        );
        self.length.load(function);
        count.load(function);
        function.instruction(&Instruction::I32Add);
        self.length.store(function);
    }

    /// Repeat a published String `count` times (JSON indentation).
    /// Single-unit strings fill directly with `array.fill`; multi-unit strings
    /// reserve once, seed one copy, and double with `array.copy`.
    pub(crate) fn append_repeated_string(
        &self,
        owner: &GcLocal<StringAccumulator>,
        string: &GcLocal<StringValue>,
        count: I64Local,
        overflow: crate::LabelDepth,
        schema: &RuntimeSchema,
        function: &mut Function,
    ) {
        count.load(function);
        function.instruction(&Instruction::I64Eqz);
        function.instruction(&Instruction::I32Eqz);
        function.instruction(&Instruction::If(BlockType::Empty));
        let source = schema.reserve_gc_local(function).initialize(
            schema
                .field(StringValueSchema::CODE_UNITS)
                .read(string, schema, function)
                .reference(),
            function,
        );
        let unit_count = schema.reserve_i32_local(function);
        let array = schema.array_type::<CodeUnitArray>();
        array.length(&source, schema, function);
        unit_count.store(function);
        unit_count.load(function);
        function.instruction(&Instruction::If(BlockType::Empty));
        // Both paths require `count <= MAX_STRING_LENGTH`, preventing u64
        // overflow in `count * unit_count` and keeping `extra` within `i32`.
        count.load(function);
        function.instruction(&Instruction::I64Const(MAX_STRING_LENGTH));
        function.instruction(&Instruction::I64GtU);
        function.branch_if_to_label(overflow);
        let extra = schema.reserve_i32_local(function);
        unit_count.load(function);
        function.instruction(&Instruction::I32Const(1));
        function.instruction(&Instruction::I32Eq);
        function.instruction(&Instruction::If(BlockType::Empty));
        count.load(function);
        function.instruction(&Instruction::I32WrapI64);
        extra.store(function);
        self.reserve(owner, extra, overflow, schema, function);
        self.units.access(function);
        self.length.load(function);
        source.access(function);
        function.instruction(&Instruction::I32Const(0));
        array.emit_get(function);
        extra.load(function);
        function.instruction(&Instruction::ArrayFill(array.type_index().raw()));
        self.length.load(function);
        extra.load(function);
        function.instruction(&Instruction::I32Add);
        self.length.store(function);
        function.instruction(&Instruction::Else);
        let total = schema.reserve_i64_local(function);
        count.load(function);
        unit_count.load(function);
        function.instruction(&Instruction::I64ExtendI32U);
        function.instruction(&Instruction::I64Mul);
        total.store(function);
        total.load(function);
        function.instruction(&Instruction::I64Const(MAX_STRING_LENGTH));
        function.instruction(&Instruction::I64GtU);
        function.branch_if_to_label(overflow);
        total.load(function);
        function.instruction(&Instruction::I32WrapI64);
        extra.store(function);
        schema.release_i64_local(total, function);
        self.reserve(owner, extra, overflow, schema, function);
        let start = schema.reserve_i32_local(function);
        let copied = schema.reserve_i32_local(function);
        let chunk = schema.reserve_i32_local(function);
        let position = schema.reserve_i32_local(function);
        self.length.load(function);
        start.store(function);
        emit_code_unit_copy(
            &self.units,
            Some(start),
            &source,
            None,
            unit_count,
            INLINE_CONCATENATION_COPY_LIMIT,
            schema,
            function,
        );
        unit_count.load(function);
        copied.store(function);
        function.instruction(&Instruction::Block(BlockType::Empty));
        function.instruction(&Instruction::Loop(BlockType::Empty));
        copied.load(function);
        extra.load(function);
        function.instruction(&Instruction::I32GeU);
        function.instruction(&Instruction::BrIf(1));
        extra.load(function);
        copied.load(function);
        function.instruction(&Instruction::I32Sub);
        chunk.store(function);
        chunk.load(function);
        copied.load(function);
        chunk.load(function);
        copied.load(function);
        function.instruction(&Instruction::I32LtU);
        function.instruction(&Instruction::Select);
        chunk.store(function);
        start.load(function);
        copied.load(function);
        function.instruction(&Instruction::I32Add);
        position.store(function);
        emit_code_unit_copy(
            &self.units,
            Some(position),
            &self.units,
            Some(start),
            chunk,
            INLINE_CONCATENATION_COPY_LIMIT,
            schema,
            function,
        );
        copied.load(function);
        chunk.load(function);
        function.instruction(&Instruction::I32Add);
        copied.store(function);
        function.instruction(&Instruction::Br(0));
        function.instruction(&Instruction::End);
        function.instruction(&Instruction::End);
        start.load(function);
        extra.load(function);
        function.instruction(&Instruction::I32Add);
        self.length.store(function);
        schema.release_i32_local(position, function);
        schema.release_i32_local(chunk, function);
        schema.release_i32_local(copied, function);
        schema.release_i32_local(start, function);
        function.instruction(&Instruction::End);
        schema.release_i32_local(extra, function);
        function.instruction(&Instruction::End);
        schema.release_i32_local(unit_count, function);
        source.clear(function);
        function.instruction(&Instruction::End);
    }

    /// Write the used length back; the cursor's locals are released.
    pub(crate) fn close(
        self,
        owner: &GcLocal<StringAccumulator>,
        schema: &RuntimeSchema,
        function: &mut Function,
    ) {
        schema.field(StringAccumulatorSchema::LENGTH).write(
            owner,
            GcOperand::i32_local(self.length),
            schema,
            function,
        );
        schema.release_i32_local(self.length, function);
        self.units.clear(function);
    }

    /// Copy the used prefix into a new immutable String. The accumulator
    /// keeps its own backing, which is never published.
    pub(crate) fn publish(
        owner: &GcLocal<StringAccumulator>,
        schema: &RuntimeSchema,
        function: &mut Function,
    ) -> GcStackReference<StringValue> {
        let cursor = Self::open(owner, schema, function);
        let exact = StringConstruction::allocate(
            schema,
            schema.reserve_gc_local(function),
            cursor.length,
            function,
        );
        emit_code_unit_copy(
            &exact.units,
            None,
            &cursor.units,
            None,
            cursor.length,
            INLINE_CONCATENATION_COPY_LIMIT,
            schema,
            function,
        );
        let result = schema
            .reserve_gc_local(function)
            .initialize(exact.publish(schema, function), function);
        schema.release_i32_local(cursor.length, function);
        cursor.units.clear(function);
        let published = result.load(schema, function);
        result.clear(function);
        published
    }
}
