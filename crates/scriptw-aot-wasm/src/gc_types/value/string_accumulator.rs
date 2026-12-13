//! A growable dual-width (Latin-1-first, lazily UTF-16) buffer owned by one
//! serialization. Its backing is writable only through this cursor; publication
//! always copies the used prefix, so no published String ever aliases
//! still-writable storage.
use super::*;

/// The live backing (`bytes` in Latin-1 mode, `units` in UTF-16 mode) and used
/// length of one accumulator, held in locals between two calls that may append
/// to the same accumulator. `close` writes the length back; growth and widening
/// write the replacement backing immediately.
///
/// Invariant: exactly one of `bytes` or `units` is non-null.
#[must_use = "an accumulator cursor must write its length back"]
pub(crate) struct StringAccumulatorCursor {
    owner: GcLocal<StringAccumulator>,
    bytes: GcLocal<ByteArray, Nullable>,
    units: GcLocal<CodeUnitArray, Nullable>,
    length: I32Local,
    base: Option<crate::runtime_helpers::RuntimeHelperFunctionBase>,
    utf16_only: bool,
}

impl StringAccumulatorCursor {
    /// A fresh empty accumulator starting in 1-byte Latin-1 mode with
    /// `capacity` spare bytes.
    pub(crate) fn allocate(
        schema: &RuntimeSchema,
        capacity: i32,
        function: &mut Function,
    ) -> GcStackReference<StringAccumulator> {
        Self::allocate_with_mode(schema, capacity, false, function)
    }

    pub(crate) fn allocate_with_mode(
        schema: &RuntimeSchema,
        capacity: i32,
        utf16_only: bool,
        function: &mut Function,
    ) -> GcStackReference<StringAccumulator> {
        assert!(
            capacity >= 0 && i64::from(capacity) <= MAX_STRING_LENGTH,
            "accumulator capacity is nonnegative and within MAX_STRING_LENGTH"
        );
        if utf16_only {
            function.instruction(&Instruction::RefNull(
                schema
                    .reference_type::<ByteArray>(GcNullability::Nullable)
                    .heap_type,
            ));
            function.instruction(&Instruction::I32Const(0));
            function.instruction(&Instruction::I32Const(capacity));
            function.instruction(&Instruction::ArrayNew(
                schema.array_type::<CodeUnitArray>().type_index().raw(),
            ));
        } else {
            function.instruction(&Instruction::I32Const(0));
            function.instruction(&Instruction::I32Const(capacity));
            function.instruction(&Instruction::ArrayNew(
                schema.array_type::<ByteArray>().type_index().raw(),
            ));
            function.instruction(&Instruction::RefNull(
                schema
                    .reference_type::<CodeUnitArray>(GcNullability::Nullable)
                    .heap_type,
            ));
        }
        function.instruction(&Instruction::I32Const(0));
        schema.struct_type::<StringAccumulator>().emit_new(function);
        GcStackReference::new()
    }

    pub(crate) fn open(
        owner: &GcLocal<StringAccumulator>,
        base: Option<crate::runtime_helpers::RuntimeHelperFunctionBase>,
        schema: &RuntimeSchema,
        function: &mut Function,
    ) -> Self {
        Self::open_with_mode(owner, base, false, schema, function)
    }

    pub(crate) fn open_with_mode(
        owner: &GcLocal<StringAccumulator>,
        base: Option<crate::runtime_helpers::RuntimeHelperFunctionBase>,
        utf16_only: bool,
        schema: &RuntimeSchema,
        function: &mut Function,
    ) -> Self {
        let owner_local = schema
            .reserve_gc_local(function)
            .initialize(owner.load(schema, function), function);
        let bytes = if utf16_only {
            schema
                .reserve_gc_local::<ByteArray, Nullable>(function)
                .initialize_null(schema, function)
        } else {
            schema.reserve_gc_local(function).initialize(
                schema
                    .field(StringAccumulatorSchema::BYTES)
                    .read(owner, schema, function)
                    .reference(),
                function,
            )
        };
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
        Self {
            owner: owner_local,
            bytes,
            units,
            length,
            base,
            utf16_only,
        }
    }

    /// The live Latin-1 backing (`null` once widened to UTF-16).
    pub(crate) fn bytes(&self) -> &GcLocal<ByteArray, Nullable> {
        &self.bytes
    }

    /// The live UTF-16 backing (`null` while still Latin-1).
    pub(crate) fn units(&self) -> &GcLocal<CodeUnitArray, Nullable> {
        &self.units
    }

    /// Pushes `1` if the accumulator is still in Latin-1 mode, `0` if UTF-16.
    pub(crate) fn is_latin1_i32(&self, schema: &RuntimeSchema, function: &mut Function) {
        self.bytes.load(schema, function).is_null(function);
        function.instruction(&Instruction::I32Eqz);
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

    /// Lazily widens a Latin-1 accumulator to UTF-16, preserving its exact
    /// capacity so every prior `reserve` remains valid. No-op if already UTF-16.
    pub(crate) fn widen_to_utf16(
        &self,
        base: Option<crate::runtime_helpers::RuntimeHelperFunctionBase>,
        schema: &RuntimeSchema,
        function: &mut Function,
    ) {
        if self.utf16_only {
            return;
        }
        self.bytes.load(schema, function).is_null(function);
        function.instruction(&Instruction::I32Eqz);
        function.instruction(&Instruction::If(BlockType::Empty));
        let src_bytes = schema.reserve_gc_local(function).initialize(
            self.bytes.load(schema, function).require_non_null(function),
            function,
        );
        let cap = schema.reserve_i32_local(function);
        schema
            .array_type::<ByteArray>()
            .length(&src_bytes, schema, function);
        cap.store(function);
        let new_units = schema.reserve_gc_local(function).initialize(
            schema
                .array_type::<CodeUnitArray>()
                .filled(GcOperand::i32(0), cap, function),
            function,
        );
        let zero = schema.reserve_i32_local(function);
        zero.set_constant(0, function);
        emit_latin1_widen_range(
            &new_units,
            zero,
            &src_bytes,
            zero,
            self.length,
            base,
            schema,
            function,
        );
        schema.release_i32_local(zero, function);
        schema.release_i32_local(cap, function);
        src_bytes.clear(function);
        self.bytes.set_null(schema, function);
        self.units
            .replace(new_units.load(schema, function).nullable(), function);
        new_units.clear(function);
        schema.field(StringAccumulatorSchema::BYTES).write(
            &self.owner,
            GcOperand::null(schema),
            schema,
            function,
        );
        schema.field(StringAccumulatorSchema::UNITS).write(
            &self.owner,
            GcOperand::reference(&self.units, schema),
            schema,
            function,
        );
        function.instruction(&Instruction::End);
    }

    fn emit_grow_capacity(
        needed: I32Local,
        capacity: I32Local,
        max_length: i32,
        overflow: crate::LabelDepth,
        function: &mut Function,
    ) {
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
        let needed = schema.reserve_i32_local(function);
        let capacity = schema.reserve_i32_local(function);
        self.length.load(function);
        extra.load(function);
        function.instruction(&Instruction::I32Add);
        needed.store(function);

        if let Some(base) = self.base {
            if self.utf16_only {
                schema
                    .array_type::<CodeUnitArray>()
                    .length(&self.units, schema, function);
            } else {
                self.bytes.load(schema, function).is_null(function);
                function.unlikely(&Instruction::If(BlockType::Result(ValType::I32)));
                schema
                    .array_type::<CodeUnitArray>()
                    .length(&self.units, schema, function);
                function.instruction(&Instruction::Else);
                schema
                    .array_type::<ByteArray>()
                    .length(&self.bytes, schema, function);
                function.instruction(&Instruction::End);
            }
            capacity.store(function);
            needed.load(function);
            capacity.load(function);
            function.instruction(&Instruction::I32GtU);
            function.unlikely(&Instruction::If(BlockType::Empty));
            let failed = schema.reserve_i32_local(function);
            schema
                .call_helper(
                    crate::runtime_helpers::StringAccumulatorReserveArguments::new(
                        owner,
                        self.length,
                        needed,
                    ),
                    base,
                    function,
                )
                .store(failed, function);
            failed.load(function);
            function.branch_if_to_label(overflow);
            schema.release_i32_local(failed, function);
            if !self.utf16_only {
                self.bytes.replace(
                    schema
                        .field(StringAccumulatorSchema::BYTES)
                        .read(owner, schema, function)
                        .reference(),
                    function,
                );
            }
            self.units.replace(
                schema
                    .field(StringAccumulatorSchema::UNITS)
                    .read(owner, schema, function)
                    .reference(),
                function,
            );
            function.instruction(&Instruction::End);
            schema.release_i32_local(capacity, function);
            schema.release_i32_local(needed, function);
            return;
        }

        if !self.utf16_only {
            self.bytes.load(schema, function).is_null(function);
            function.unlikely(&Instruction::If(BlockType::Empty));
        }
        // UTF-16 backing
        let unit_array = schema.array_type::<CodeUnitArray>();
        unit_array.length(&self.units, schema, function);
        capacity.store(function);
        needed.load(function);
        capacity.load(function);
        function.instruction(&Instruction::I32GtU);
        function.unlikely(&Instruction::If(BlockType::Empty));
        Self::emit_grow_capacity(needed, capacity, max_length, overflow, function);
        let grown = schema.reserve_gc_local(function).initialize(
            unit_array.filled(GcOperand::i32(0), capacity, function),
            function,
        );
        let src = schema.reserve_gc_local(function).initialize(
            self.units.load(schema, function).require_non_null(function),
            function,
        );
        emit_code_unit_copy(
            &grown,
            None,
            &src,
            None,
            self.length,
            INLINE_CODE_UNIT_COPY_LIMIT,
            schema,
            function,
        );
        src.clear(function);
        self.units
            .replace(grown.load(schema, function).nullable(), function);
        grown.clear(function);
        schema.field(StringAccumulatorSchema::UNITS).write(
            owner,
            GcOperand::reference(&self.units, schema),
            schema,
            function,
        );
        function.instruction(&Instruction::End);
        if !self.utf16_only {
            function.instruction(&Instruction::Else);
            // Latin-1 backing
            let byte_array = schema.array_type::<ByteArray>();
            byte_array.length(&self.bytes, schema, function);
            capacity.store(function);
            needed.load(function);
            capacity.load(function);
            function.instruction(&Instruction::I32GtU);
            function.unlikely(&Instruction::If(BlockType::Empty));
            Self::emit_grow_capacity(needed, capacity, max_length, overflow, function);
            let grown = schema.reserve_gc_local(function).initialize(
                byte_array.filled(GcOperand::i32(0), capacity, function),
                function,
            );
            let src = schema.reserve_gc_local(function).initialize(
                self.bytes.load(schema, function).require_non_null(function),
                function,
            );
            emit_byte_copy(
                &grown,
                None,
                &src,
                None,
                self.length,
                INLINE_CONCATENATION_COPY_LIMIT,
                schema,
                function,
            );
            src.clear(function);
            self.bytes
                .replace(grown.load(schema, function).nullable(), function);
            grown.clear(function);
            schema.field(StringAccumulatorSchema::BYTES).write(
                owner,
                GcOperand::reference(&self.bytes, schema),
                schema,
                function,
            );
            function.instruction(&Instruction::End);
            function.instruction(&Instruction::End);
        }

        schema.release_i32_local(capacity, function);
        schema.release_i32_local(needed, function);
    }

    /// Append one arbitrary UTF-16 unit (`0..=0xFFFF`) to room already secured
    /// by `reserve`, widening lazily from Latin-1 if `unit > 0xFF`.
    pub(crate) fn push(&self, unit: I32Local, schema: &RuntimeSchema, function: &mut Function) {
        if self.utf16_only {
            self.push_utf16_unchecked(unit, schema, function);
            return;
        }
        self.bytes.load(schema, function).is_null(function);
        function.unlikely(&Instruction::If(BlockType::Empty));
        self.units.access(function);
        self.length.load(function);
        unit.load(function);
        schema.array_type::<CodeUnitArray>().emit_set(function);
        function.instruction(&Instruction::Else);
        unit.load(function);
        function.instruction(&Instruction::I32Const(0xFF));
        function.instruction(&Instruction::I32GtU);
        function.unlikely(&Instruction::If(BlockType::Empty));
        self.widen_to_utf16(None, schema, function);
        self.units.access(function);
        self.length.load(function);
        unit.load(function);
        schema.array_type::<CodeUnitArray>().emit_set(function);
        function.instruction(&Instruction::Else);
        self.bytes.access(function);
        self.length.load(function);
        unit.load(function);
        schema.array_type::<ByteArray>().emit_set(function);
        function.instruction(&Instruction::End);
        function.instruction(&Instruction::End);
        self.length.load(function);
        function.instruction(&Instruction::I32Const(1));
        function.instruction(&Instruction::I32Add);
        self.length.store(function);
    }

    /// Append one guaranteed Latin-1 byte (`<= 0xFF`) to room already secured
    /// by `reserve`, without any widening check.
    pub(crate) fn push_ascii(
        &self,
        byte: I32Local,
        schema: &RuntimeSchema,
        function: &mut Function,
    ) {
        if self.utf16_only {
            self.push_utf16_unchecked(byte, schema, function);
            return;
        }
        self.bytes.load(schema, function).is_null(function);
        function.unlikely(&Instruction::If(BlockType::Empty));
        self.units.access(function);
        self.length.load(function);
        byte.load(function);
        schema.array_type::<CodeUnitArray>().emit_set(function);
        function.instruction(&Instruction::Else);
        self.bytes.access(function);
        self.length.load(function);
        byte.load(function);
        schema.array_type::<ByteArray>().emit_set(function);
        function.instruction(&Instruction::End);
        self.length.load(function);
        function.instruction(&Instruction::I32Const(1));
        function.instruction(&Instruction::I32Add);
        self.length.store(function);
    }

    /// Append one byte to a cursor already proved to be in Latin-1 mode.
    pub(crate) fn push_latin1_unchecked(
        &self,
        byte: I32Local,
        schema: &RuntimeSchema,
        function: &mut Function,
    ) {
        self.bytes.access(function);
        self.length.load(function);
        byte.load(function);
        schema.array_type::<ByteArray>().emit_set(function);
        self.length.load(function);
        function.instruction(&Instruction::I32Const(1));
        function.instruction(&Instruction::I32Add);
        self.length.store(function);
    }

    /// Append one unit to a cursor already proved to be in UTF-16 mode.
    pub(crate) fn push_utf16_unchecked(
        &self,
        unit: I32Local,
        schema: &RuntimeSchema,
        function: &mut Function,
    ) {
        self.units.access(function);
        self.length.load(function);
        unit.load(function);
        schema.array_type::<CodeUnitArray>().emit_set(function);
        self.length.load(function);
        function.instruction(&Instruction::I32Const(1));
        function.instruction(&Instruction::I32Add);
        self.length.store(function);
    }

    /// Append `count` UTF-16 units from `source` at `start`. Caller must have
    /// already widened the cursor to UTF-16 and reserved `count` units.
    pub(crate) fn append_reserved_span(
        &self,
        source: &GcLocal<CodeUnitArray>,
        start: I32Local,
        count: I32Local,
        schema: &RuntimeSchema,
        function: &mut Function,
    ) {
        let dst = schema.reserve_gc_local(function).initialize(
            self.units.load(schema, function).require_non_null(function),
            function,
        );
        emit_code_unit_copy(
            &dst,
            Some(self.length),
            source,
            Some(start),
            count,
            INLINE_CONCATENATION_COPY_LIMIT,
            schema,
            function,
        );
        dst.clear(function);
        self.length.load(function);
        count.load(function);
        function.instruction(&Instruction::I32Add);
        self.length.store(function);
    }

    /// Append `count` Latin-1 bytes from `source` at `start`. Caller must have
    /// proved Latin-1 mode (`bytes != null`) and reserved `count` bytes.
    pub(crate) fn append_reserved_bytes(
        &self,
        source: &GcLocal<ByteArray>,
        start: I32Local,
        count: I32Local,
        schema: &RuntimeSchema,
        function: &mut Function,
    ) {
        let dst = schema.reserve_gc_local(function).initialize(
            self.bytes.load(schema, function).require_non_null(function),
            function,
        );
        emit_byte_copy(
            &dst,
            Some(self.length),
            source,
            Some(start),
            count,
            INLINE_CONCATENATION_COPY_LIMIT,
            schema,
            function,
        );
        dst.clear(function);
        self.length.load(function);
        count.load(function);
        function.instruction(&Instruction::I32Add);
        self.length.store(function);
    }

    /// Widen `count` Latin-1 bytes from `source[start..start+count]` directly
    /// into this already-widened UTF-16 accumulator without allocating a
    /// temporary `CodeUnitArray`. Caller must have proved UTF-16 mode and
    /// reserved `count` units.
    pub(crate) fn append_reserved_bytes_as_utf16(
        &self,
        source: &GcLocal<ByteArray>,
        start: I32Local,
        count: I32Local,
        base: Option<crate::runtime_helpers::RuntimeHelperFunctionBase>,
        schema: &RuntimeSchema,
        function: &mut Function,
    ) {
        let dst = schema.reserve_gc_local(function).initialize(
            self.units.load(schema, function).require_non_null(function),
            function,
        );
        emit_latin1_widen_range(
            &dst,
            self.length,
            source,
            start,
            count,
            base,
            schema,
            function,
        );
        dst.clear(function);
        self.length.load(function);
        count.load(function);
        function.instruction(&Instruction::I32Add);
        self.length.store(function);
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
        let all_latin1 = units.iter().all(|&u| u <= 0xFF);
        let extra = schema.reserve_i32_local(function);
        extra.set_constant(
            i32::try_from(units.len()).expect("compiler literal fits the Wasm string domain"),
            function,
        );
        if !self.utf16_only && !all_latin1 {
            Self::emit_check_overflow(self.length, extra, overflow, function);
            self.widen_to_utf16(None, schema, function);
        }
        self.reserve(owner, extra, overflow, schema, function);
        schema.release_i32_local(extra, function);
        let unit_array = schema.array_type::<CodeUnitArray>();
        if !self.utf16_only && all_latin1 {
            let byte_array = schema.array_type::<ByteArray>();
            self.bytes.load(schema, function).is_null(function);
            function.unlikely(&Instruction::If(BlockType::Empty));
            for (offset, unit) in units.iter().enumerate() {
                self.units.access(function);
                self.length.load(function);
                if offset != 0 {
                    function.instruction(&Instruction::I32Const(
                        i32::try_from(offset).expect("compiler literal offset fits"),
                    ));
                    function.instruction(&Instruction::I32Add);
                }
                function.instruction(&Instruction::I32Const(i32::from(*unit)));
                unit_array.emit_set(function);
            }
            function.instruction(&Instruction::Else);
            for (offset, unit) in units.iter().enumerate() {
                self.bytes.access(function);
                self.length.load(function);
                if offset != 0 {
                    function.instruction(&Instruction::I32Const(
                        i32::try_from(offset).expect("compiler literal offset fits"),
                    ));
                    function.instruction(&Instruction::I32Add);
                }
                function.instruction(&Instruction::I32Const(i32::from(*unit)));
                byte_array.emit_set(function);
            }
            function.instruction(&Instruction::End);
        } else {
            for (offset, unit) in units.iter().enumerate() {
                self.units.access(function);
                self.length.load(function);
                if offset != 0 {
                    function.instruction(&Instruction::I32Const(
                        i32::try_from(offset).expect("compiler literal offset fits"),
                    ));
                    function.instruction(&Instruction::I32Add);
                }
                function.instruction(&Instruction::I32Const(i32::from(*unit)));
                unit_array.emit_set(function);
            }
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
        let unit_array = schema.array_type::<CodeUnitArray>();
        let byte_array = schema.array_type::<ByteArray>();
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

        let emit_loop = |is_utf16: bool, function: &mut Function| {
            function.instruction(&Instruction::Loop(BlockType::Empty));
            at.load(function);
            function.instruction(&Instruction::I32Const(1));
            function.instruction(&Instruction::I32Sub);
            at.store(function);
            rest.load(function);
            function.instruction(&Instruction::I32Const(10));
            function.instruction(&Instruction::I32DivU);
            quot.store(function);
            if is_utf16 {
                self.units.access(function);
            } else {
                self.bytes.access(function);
            }
            at.load(function);
            rest.load(function);
            quot.load(function);
            function.instruction(&Instruction::I32Const(10));
            function.instruction(&Instruction::I32Mul);
            function.instruction(&Instruction::I32Sub);
            function.instruction(&Instruction::I32Const(i32::from(b'0')));
            function.instruction(&Instruction::I32Add);
            if is_utf16 {
                unit_array.emit_set(function);
            } else {
                byte_array.emit_set(function);
            }
            quot.load(function);
            rest.store(function);
            rest.load(function);
            function.instruction(&Instruction::BrIf(0));
            function.instruction(&Instruction::End);
        };

        if self.utf16_only {
            emit_loop(true, function);
        } else {
            self.bytes.load(schema, function).is_null(function);
            function.unlikely(&Instruction::If(BlockType::Empty));
            emit_loop(true, function);
            function.instruction(&Instruction::Else);
            emit_loop(false, function);
            function.instruction(&Instruction::End);
        }

        schema.release_i32_local(at, function);
        schema.release_i32_local(quot, function);
        schema.release_i32_local(rest, function);
        schema.release_i32_local(digits, function);
    }

    fn emit_check_overflow(
        length: I32Local,
        extra: I32Local,
        overflow: crate::LabelDepth,
        function: &mut Function,
    ) {
        let max_length =
            i32::try_from(MAX_STRING_LENGTH).expect("MAX_STRING_LENGTH fits the i32 domain");
        length.load(function);
        extra.load(function);
        function.instruction(&Instruction::I32Add);
        function.instruction(&Instruction::I32Const(max_length));
        function.instruction(&Instruction::I32GtU);
        function.branch_if_to_label(overflow);
    }

    /// Append every unit of a published String, staying Latin-1 when both the
    /// accumulator and `string` are Latin-1.
    pub(crate) fn append_string(
        &self,
        owner: &GcLocal<StringAccumulator>,
        string: &GcLocal<StringValue>,
        overflow: crate::LabelDepth,
        schema: &RuntimeSchema,
        function: &mut Function,
    ) {
        let count = schema.reserve_i32_local(function);
        schema
            .field(StringValueSchema::LENGTH)
            .read(string, schema, function)
            .store(count, function);
        count.load(function);
        function.instruction(&Instruction::If(BlockType::Empty));

        if self.utf16_only {
            self.reserve(owner, count, overflow, schema, function);
            let src_units = schema.reserve_gc_local(function).initialize(
                emit_ensure_string_code_units(string, self.base, schema, function),
                function,
            );
            let dst_units = schema.reserve_gc_local(function).initialize(
                self.units.load(schema, function).require_non_null(function),
                function,
            );
            emit_code_unit_copy(
                &dst_units,
                Some(self.length),
                &src_units,
                None,
                count,
                INLINE_CONCATENATION_COPY_LIMIT,
                schema,
                function,
            );
            dst_units.clear(function);
            src_units.clear(function);
            self.length.load(function);
            count.load(function);
            function.instruction(&Instruction::I32Add);
            self.length.store(function);
            function.instruction(&Instruction::End);
            schema.release_i32_local(count, function);
            return;
        }

        let string_ty = schema.reference_type::<StringValue>(GcNullability::NonNullable);
        let latin1_ty = schema.reference_type::<Latin1String>(GcNullability::NonNullable);
        let utf16_ty = schema.reference_type::<Utf16String>(GcNullability::NonNullable);
        let src_offset = schema.reserve_i32_local(function);

        function.instruction(&Instruction::Block(BlockType::Empty));
        function.instruction(&Instruction::Block(BlockType::Result(ValType::Ref(
            latin1_ty,
        ))));
        let _ = string.load(schema, function);
        function.likely(&Instruction::BrOnCast {
            relative_depth: 0,
            from_ref_type: string_ty,
            to_ref_type: latin1_ty,
        });
        // UTF-16 source arm: widen accumulator if needed, reserve, copy units.
        function.instruction(&Instruction::RefCastNonNull(utf16_ty.heap_type));
        let u = schema
            .reserve_gc_local::<Utf16String, NonNullable>(function)
            .initialize(GcStackReference::new(), function);
        let src_units = schema.reserve_gc_local(function).initialize(
            schema
                .field(Utf16StringSchema::UNITS)
                .read(&u, schema, function)
                .reference(),
            function,
        );
        schema
            .field(Utf16StringSchema::OFFSET)
            .read(&u, schema, function)
            .store(src_offset, function);
        u.clear(function);
        Self::emit_check_overflow(self.length, count, overflow, function);
        self.widen_to_utf16(None, schema, function);
        self.reserve(owner, count, overflow, schema, function);
        let dst_units = schema.reserve_gc_local(function).initialize(
            self.units.load(schema, function).require_non_null(function),
            function,
        );
        emit_code_unit_copy(
            &dst_units,
            Some(self.length),
            &src_units,
            Some(src_offset),
            count,
            INLINE_CONCATENATION_COPY_LIMIT,
            schema,
            function,
        );
        dst_units.clear(function);
        src_units.clear(function);
        function.instruction(&Instruction::Br(1));
        function.instruction(&Instruction::End);

        // Latin-1 source arm: stay Latin-1 if accumulator is Latin-1, else widen-copy.
        let l = schema
            .reserve_gc_local::<Latin1String, NonNullable>(function)
            .initialize(GcStackReference::new(), function);
        let src_bytes = schema.reserve_gc_local(function).initialize(
            schema
                .field(Latin1StringSchema::BYTES)
                .read(&l, schema, function)
                .reference(),
            function,
        );
        schema
            .field(Latin1StringSchema::OFFSET)
            .read(&l, schema, function)
            .store(src_offset, function);
        l.clear(function);
        self.reserve(owner, count, overflow, schema, function);
        self.bytes.load(schema, function).is_null(function);
        function.unlikely(&Instruction::If(BlockType::Empty));
        let dst_units = schema.reserve_gc_local(function).initialize(
            self.units.load(schema, function).require_non_null(function),
            function,
        );
        emit_latin1_widen_range(
            &dst_units,
            self.length,
            &src_bytes,
            src_offset,
            count,
            None,
            schema,
            function,
        );
        dst_units.clear(function);
        function.instruction(&Instruction::Else);
        let dst_bytes = schema.reserve_gc_local(function).initialize(
            self.bytes.load(schema, function).require_non_null(function),
            function,
        );
        emit_byte_copy(
            &dst_bytes,
            Some(self.length),
            &src_bytes,
            Some(src_offset),
            count,
            INLINE_CONCATENATION_COPY_LIMIT,
            schema,
            function,
        );
        dst_bytes.clear(function);
        function.instruction(&Instruction::End);
        src_bytes.clear(function);
        function.instruction(&Instruction::End);

        self.length.load(function);
        count.load(function);
        function.instruction(&Instruction::I32Add);
        self.length.store(function);
        schema.release_i32_local(src_offset, function);
        function.instruction(&Instruction::End);
        schema.release_i32_local(count, function);
    }

    fn emit_doubling_copy_bytes(
        dst: &GcLocal<ByteArray>,
        start: I32Local,
        unit_count: I32Local,
        extra: I32Local,
        schema: &RuntimeSchema,
        function: &mut Function,
    ) {
        let copied = schema.reserve_i32_local(function);
        let chunk = schema.reserve_i32_local(function);
        let position = schema.reserve_i32_local(function);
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
        emit_byte_copy(
            dst,
            Some(position),
            dst,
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
        schema.release_i32_local(position, function);
        schema.release_i32_local(chunk, function);
        schema.release_i32_local(copied, function);
    }

    fn emit_doubling_copy_units(
        dst: &GcLocal<CodeUnitArray>,
        start: I32Local,
        unit_count: I32Local,
        extra: I32Local,
        schema: &RuntimeSchema,
        function: &mut Function,
    ) {
        let copied = schema.reserve_i32_local(function);
        let chunk = schema.reserve_i32_local(function);
        let position = schema.reserve_i32_local(function);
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
            dst,
            Some(position),
            dst,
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
        schema.release_i32_local(position, function);
        schema.release_i32_local(chunk, function);
        schema.release_i32_local(copied, function);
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
        let unit_count = schema.reserve_i32_local(function);
        schema
            .field(StringValueSchema::LENGTH)
            .read(string, schema, function)
            .store(unit_count, function);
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
        function.instruction(&Instruction::End);

        Self::emit_check_overflow(self.length, extra, overflow, function);

        let string_ty = schema.reference_type::<StringValue>(GcNullability::NonNullable);
        let latin1_ty = schema.reference_type::<Latin1String>(GcNullability::NonNullable);
        let utf16_ty = schema.reference_type::<Utf16String>(GcNullability::NonNullable);
        let byte_array = schema.array_type::<ByteArray>();
        let unit_array = schema.array_type::<CodeUnitArray>();
        let src_offset = schema.reserve_i32_local(function);
        let start = schema.reserve_i32_local(function);
        self.length.load(function);
        start.store(function);

        if self.utf16_only {
            self.reserve(owner, extra, overflow, schema, function);
            let src_units = schema.reserve_gc_local(function).initialize(
                emit_ensure_string_code_units(string, self.base, schema, function),
                function,
            );
            unit_count.load(function);
            function.instruction(&Instruction::I32Const(1));
            function.instruction(&Instruction::I32Eq);
            function.instruction(&Instruction::If(BlockType::Empty));
            self.units.access(function);
            start.load(function);
            src_units.access(function);
            function.instruction(&Instruction::I32Const(0));
            unit_array.emit_get(function);
            extra.load(function);
            function.instruction(&Instruction::ArrayFill(unit_array.type_index().raw()));
            function.instruction(&Instruction::Else);
            let dst_units = schema.reserve_gc_local(function).initialize(
                self.units.load(schema, function).require_non_null(function),
                function,
            );
            emit_code_unit_copy(
                &dst_units,
                Some(start),
                &src_units,
                None,
                unit_count,
                INLINE_CONCATENATION_COPY_LIMIT,
                schema,
                function,
            );
            Self::emit_doubling_copy_units(&dst_units, start, unit_count, extra, schema, function);
            dst_units.clear(function);
            function.instruction(&Instruction::End);
            src_units.clear(function);
            start.load(function);
            extra.load(function);
            function.instruction(&Instruction::I32Add);
            self.length.store(function);
            schema.release_i32_local(start, function);
            schema.release_i32_local(src_offset, function);
            schema.release_i32_local(extra, function);
            function.instruction(&Instruction::End);
            schema.release_i32_local(unit_count, function);
            function.instruction(&Instruction::End);
            return;
        }

        function.instruction(&Instruction::Block(BlockType::Empty));
        function.instruction(&Instruction::Block(BlockType::Result(ValType::Ref(
            latin1_ty,
        ))));
        let _ = string.load(schema, function);
        function.likely(&Instruction::BrOnCast {
            relative_depth: 0,
            from_ref_type: string_ty,
            to_ref_type: latin1_ty,
        });
        // UTF-16 source arm
        function.instruction(&Instruction::RefCastNonNull(utf16_ty.heap_type));
        let u = schema
            .reserve_gc_local::<Utf16String, NonNullable>(function)
            .initialize(GcStackReference::new(), function);
        let src_units = schema.reserve_gc_local(function).initialize(
            schema
                .field(Utf16StringSchema::UNITS)
                .read(&u, schema, function)
                .reference(),
            function,
        );
        schema
            .field(Utf16StringSchema::OFFSET)
            .read(&u, schema, function)
            .store(src_offset, function);
        u.clear(function);
        self.widen_to_utf16(None, schema, function);
        self.reserve(owner, extra, overflow, schema, function);
        unit_count.load(function);
        function.instruction(&Instruction::I32Const(1));
        function.instruction(&Instruction::I32Eq);
        function.instruction(&Instruction::If(BlockType::Empty));
        self.units.access(function);
        start.load(function);
        src_units.access(function);
        src_offset.load(function);
        unit_array.emit_get(function);
        extra.load(function);
        function.instruction(&Instruction::ArrayFill(unit_array.type_index().raw()));
        function.instruction(&Instruction::Else);
        let dst_units = schema.reserve_gc_local(function).initialize(
            self.units.load(schema, function).require_non_null(function),
            function,
        );
        emit_code_unit_copy(
            &dst_units,
            Some(start),
            &src_units,
            Some(src_offset),
            unit_count,
            INLINE_CONCATENATION_COPY_LIMIT,
            schema,
            function,
        );
        Self::emit_doubling_copy_units(&dst_units, start, unit_count, extra, schema, function);
        dst_units.clear(function);
        function.instruction(&Instruction::End);
        src_units.clear(function);
        function.instruction(&Instruction::Br(1));
        function.instruction(&Instruction::End);

        // Latin-1 source arm
        let l = schema
            .reserve_gc_local::<Latin1String, NonNullable>(function)
            .initialize(GcStackReference::new(), function);
        let src_bytes = schema.reserve_gc_local(function).initialize(
            schema
                .field(Latin1StringSchema::BYTES)
                .read(&l, schema, function)
                .reference(),
            function,
        );
        schema
            .field(Latin1StringSchema::OFFSET)
            .read(&l, schema, function)
            .store(src_offset, function);
        l.clear(function);
        self.reserve(owner, extra, overflow, schema, function);
        self.bytes.load(schema, function).is_null(function);
        function.unlikely(&Instruction::If(BlockType::Empty));
        // Accumulator is UTF-16, source is Latin-1
        unit_count.load(function);
        function.instruction(&Instruction::I32Const(1));
        function.instruction(&Instruction::I32Eq);
        function.instruction(&Instruction::If(BlockType::Empty));
        self.units.access(function);
        start.load(function);
        src_bytes.access(function);
        src_offset.load(function);
        byte_array.emit_get(function);
        extra.load(function);
        function.instruction(&Instruction::ArrayFill(unit_array.type_index().raw()));
        function.instruction(&Instruction::Else);
        let dst_units = schema.reserve_gc_local(function).initialize(
            self.units.load(schema, function).require_non_null(function),
            function,
        );
        emit_latin1_widen_range(
            &dst_units, start, &src_bytes, src_offset, unit_count, None, schema, function,
        );
        Self::emit_doubling_copy_units(&dst_units, start, unit_count, extra, schema, function);
        dst_units.clear(function);
        function.instruction(&Instruction::End);
        function.instruction(&Instruction::Else);
        // Both accumulator and source are Latin-1
        unit_count.load(function);
        function.instruction(&Instruction::I32Const(1));
        function.instruction(&Instruction::I32Eq);
        function.instruction(&Instruction::If(BlockType::Empty));
        self.bytes.access(function);
        start.load(function);
        src_bytes.access(function);
        src_offset.load(function);
        byte_array.emit_get(function);
        extra.load(function);
        function.instruction(&Instruction::ArrayFill(byte_array.type_index().raw()));
        function.instruction(&Instruction::Else);
        let dst_bytes = schema.reserve_gc_local(function).initialize(
            self.bytes.load(schema, function).require_non_null(function),
            function,
        );
        emit_byte_copy(
            &dst_bytes,
            Some(start),
            &src_bytes,
            Some(src_offset),
            unit_count,
            INLINE_CONCATENATION_COPY_LIMIT,
            schema,
            function,
        );
        Self::emit_doubling_copy_bytes(&dst_bytes, start, unit_count, extra, schema, function);
        dst_bytes.clear(function);
        function.instruction(&Instruction::End);
        function.instruction(&Instruction::End);
        src_bytes.clear(function);
        function.instruction(&Instruction::End);

        start.load(function);
        extra.load(function);
        function.instruction(&Instruction::I32Add);
        self.length.store(function);

        schema.release_i32_local(start, function);
        schema.release_i32_local(src_offset, function);
        schema.release_i32_local(extra, function);
        function.instruction(&Instruction::End);
        schema.release_i32_local(unit_count, function);
        function.instruction(&Instruction::End);
    }

    /// Hand off the live prefix to another writer and recover its cursor.
    /// Even a failed append may have grown or widened the backing before
    /// overflow. Refresh both arrays before the caller can retry.
    pub(crate) fn with_external_append(
        &self,
        schema: &RuntimeSchema,
        function: &mut Function,
        append: impl FnOnce(&GcLocal<StringAccumulator>, &mut Function),
    ) {
        schema.field(StringAccumulatorSchema::LENGTH).write(
            &self.owner,
            GcOperand::i32_local(self.length),
            schema,
            function,
        );
        append(&self.owner, function);
        if !self.utf16_only {
            self.bytes.replace(
                schema
                    .field(StringAccumulatorSchema::BYTES)
                    .read(&self.owner, schema, function)
                    .reference(),
                function,
            );
        }
        self.units.replace(
            schema
                .field(StringAccumulatorSchema::UNITS)
                .read(&self.owner, schema, function)
                .reference(),
            function,
        );
        schema
            .field(StringAccumulatorSchema::LENGTH)
            .read(&self.owner, schema, function)
            .store(self.length, function);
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
        self.bytes.clear(function);
        self.owner.clear(function);
    }

    /// Copy the used prefix into a new immutable String (`Latin1String` when
    /// the accumulator never widened, `Utf16String` otherwise). The accumulator
    /// keeps its own backing, which is never published.
    pub(crate) fn publish(
        owner: &GcLocal<StringAccumulator>,
        schema: &RuntimeSchema,
        function: &mut Function,
    ) -> GcStackReference<StringValue> {
        Self::publish_with_mode(owner, false, schema, function)
    }

    pub(crate) fn publish_with_mode(
        owner: &GcLocal<StringAccumulator>,
        utf16_only: bool,
        schema: &RuntimeSchema,
        function: &mut Function,
    ) -> GcStackReference<StringValue> {
        let cursor = Self::open_with_mode(owner, None, utf16_only, schema, function);
        if utf16_only {
            let src_units = schema.reserve_gc_local(function).initialize(
                cursor
                    .units
                    .load(schema, function)
                    .require_non_null(function),
                function,
            );
            let exact = StringConstruction::allocate(
                schema,
                schema.reserve_gc_local(function),
                cursor.length,
                function,
            );
            emit_code_unit_copy(
                &exact.units,
                None,
                &src_units,
                None,
                cursor.length,
                INLINE_CONCATENATION_COPY_LIMIT,
                schema,
                function,
            );
            src_units.clear(function);
            let result = schema
                .reserve_gc_local::<StringValue, NonNullable>(function)
                .initialize(exact.publish(schema, function), function);
            schema.release_i32_local(cursor.length, function);
            cursor.units.clear(function);
            cursor.bytes.clear(function);
            cursor.owner.clear(function);
            let published = result.load(schema, function);
            result.clear(function);
            return published;
        }
        let string_ty = schema.reference_type::<StringValue>(GcNullability::NonNullable);
        cursor.bytes.load(schema, function).is_null(function);
        function.unlikely(&Instruction::If(BlockType::Result(ValType::Ref(string_ty))));
        let src_units = schema.reserve_gc_local(function).initialize(
            cursor
                .units
                .load(schema, function)
                .require_non_null(function),
            function,
        );
        let exact = StringConstruction::allocate(
            schema,
            schema.reserve_gc_local(function),
            cursor.length,
            function,
        );
        emit_code_unit_copy(
            &exact.units,
            None,
            &src_units,
            None,
            cursor.length,
            INLINE_CONCATENATION_COPY_LIMIT,
            schema,
            function,
        );
        src_units.clear(function);
        let _ = exact.publish(schema, function);
        function.instruction(&Instruction::Else);
        let src_bytes = schema.reserve_gc_local(function).initialize(
            cursor
                .bytes
                .load(schema, function)
                .require_non_null(function),
            function,
        );
        let exact = Latin1StringConstruction::allocate(
            schema,
            schema.reserve_gc_local(function),
            cursor.length,
            function,
        );
        emit_byte_copy(
            &exact.bytes,
            None,
            &src_bytes,
            None,
            cursor.length,
            INLINE_CONCATENATION_COPY_LIMIT,
            schema,
            function,
        );
        src_bytes.clear(function);
        let _ = exact.publish(schema, function);
        function.instruction(&Instruction::End);
        let result = schema
            .reserve_gc_local::<StringValue, NonNullable>(function)
            .initialize(GcStackReference::new(), function);
        schema.release_i32_local(cursor.length, function);
        cursor.units.clear(function);
        cursor.bytes.clear(function);
        cursor.owner.clear(function);
        let published = result.load(schema, function);
        result.clear(function);
        published
    }

    /// Returns a `CodeUnitArray` holding the accumulator's `0..length` units,
    /// widening from Latin-1 if needed (used by `key_cache` packing).
    pub(crate) fn publish_code_units(
        owner: &GcLocal<StringAccumulator>,
        base: Option<crate::runtime_helpers::RuntimeHelperFunctionBase>,
        schema: &RuntimeSchema,
        function: &mut Function,
    ) -> GcStackReference<CodeUnitArray> {
        let cursor = Self::open(owner, None, schema, function);
        let code_units_ty = schema.reference_type::<CodeUnitArray>(GcNullability::NonNullable);
        cursor.bytes.load(schema, function).is_null(function);
        function.unlikely(&Instruction::If(BlockType::Result(ValType::Ref(
            code_units_ty,
        ))));
        let _ = cursor
            .units
            .load(schema, function)
            .require_non_null(function);
        function.instruction(&Instruction::Else);
        let src_bytes = schema.reserve_gc_local(function).initialize(
            cursor
                .bytes
                .load(schema, function)
                .require_non_null(function),
            function,
        );
        let exact = StringConstruction::allocate(
            schema,
            schema.reserve_gc_local(function),
            cursor.length,
            function,
        );
        let dst = schema
            .reserve_gc_local(function)
            .initialize(exact.publish_units(schema, function), function);
        let zero = schema.reserve_i32_local(function);
        zero.set_constant(0, function);
        emit_latin1_widen_range(
            &dst,
            zero,
            &src_bytes,
            zero,
            cursor.length,
            base,
            schema,
            function,
        );
        schema.release_i32_local(zero, function);
        src_bytes.clear(function);
        let _ = dst.load(schema, function);
        dst.clear(function);
        function.instruction(&Instruction::End);
        let result = schema
            .reserve_gc_local::<CodeUnitArray, NonNullable>(function)
            .initialize(GcStackReference::new(), function);
        schema.release_i32_local(cursor.length, function);
        cursor.units.clear(function);
        cursor.bytes.clear(function);
        cursor.owner.clear(function);
        let out = result.load(schema, function);
        result.clear(function);
        out
    }
}

impl crate::emit::FunctionBuilder<'_> {
    /// Outlined slow-path backing growth for `StringAccumulatorCursor::reserve`.
    /// Returns `0` on success and `1` on overflow without mutating the accumulator.
    pub(crate) fn compile_string_accumulator_reserve_helper(
        &mut self,
    ) -> Result<Function, crate::EmitError> {
        use crate::runtime_helpers::{
            HelperParameters, RuntimeHelperId, StringAccumulatorReserveParameters,
        };
        let mut f = self.begin_helper_body(RuntimeHelperId::StringAccumulatorReserve);
        let p = self.helper_parameters::<StringAccumulatorReserveParameters>(&mut f);
        let s = self.runtime_schema();
        let max_length =
            i32::try_from(MAX_STRING_LENGTH).expect("MAX_STRING_LENGTH fits the i32 domain");
        let overflow = self.open_frame(crate::emit::ControlFrameKind::Block, &mut f);
        let overflow_label = self.local_branch_label(overflow);
        let capacity = s.reserve_i32_local(&mut f);
        if self.is_pruned_for_size() {
            let unit_array = s.array_type::<CodeUnitArray>();
            let src_units = s.reserve_gc_local(&mut f).initialize(
                s.field(StringAccumulatorSchema::UNITS)
                    .read(&p.accumulator, s, &mut f)
                    .reference()
                    .require_non_null(&mut f),
                &mut f,
            );
            unit_array.length(&src_units, s, &mut f);
            capacity.store(&mut f);
            StringAccumulatorCursor::emit_grow_capacity(
                p.needed,
                capacity,
                max_length,
                overflow_label,
                &mut f,
            );
            let grown = s.reserve_gc_local(&mut f).initialize(
                unit_array.filled(GcOperand::i32(0), capacity, &mut f),
                &mut f,
            );
            emit_code_unit_copy(
                &grown,
                None,
                &src_units,
                None,
                p.length,
                INLINE_CODE_UNIT_COPY_LIMIT,
                s,
                &mut f,
            );
            s.field(StringAccumulatorSchema::UNITS).write(
                &p.accumulator,
                GcOperand::nullable_reference(&grown, s),
                s,
                &mut f,
            );
            grown.clear(&mut f);
            src_units.clear(&mut f);
        } else {
            let bytes = s.reserve_gc_local(&mut f).initialize(
                s.field(StringAccumulatorSchema::BYTES)
                    .read(&p.accumulator, s, &mut f)
                    .reference(),
                &mut f,
            );
            bytes.load(s, &mut f).is_null(&mut f);
            f.instruction(&Instruction::If(BlockType::Empty));
            let unit_array = s.array_type::<CodeUnitArray>();
            let src_units = s.reserve_gc_local(&mut f).initialize(
                s.field(StringAccumulatorSchema::UNITS)
                    .read(&p.accumulator, s, &mut f)
                    .reference()
                    .require_non_null(&mut f),
                &mut f,
            );
            unit_array.length(&src_units, s, &mut f);
            capacity.store(&mut f);
            StringAccumulatorCursor::emit_grow_capacity(
                p.needed,
                capacity,
                max_length,
                overflow_label,
                &mut f,
            );
            let grown = s.reserve_gc_local(&mut f).initialize(
                unit_array.filled(GcOperand::i32(0), capacity, &mut f),
                &mut f,
            );
            emit_code_unit_copy(
                &grown,
                None,
                &src_units,
                None,
                p.length,
                INLINE_CODE_UNIT_COPY_LIMIT,
                s,
                &mut f,
            );
            s.field(StringAccumulatorSchema::UNITS).write(
                &p.accumulator,
                GcOperand::nullable_reference(&grown, s),
                s,
                &mut f,
            );
            grown.clear(&mut f);
            src_units.clear(&mut f);
            f.instruction(&Instruction::Else);
            let byte_array = s.array_type::<ByteArray>();
            let src_bytes = s
                .reserve_gc_local(&mut f)
                .initialize(bytes.load(s, &mut f).require_non_null(&mut f), &mut f);
            byte_array.length(&src_bytes, s, &mut f);
            capacity.store(&mut f);
            StringAccumulatorCursor::emit_grow_capacity(
                p.needed,
                capacity,
                max_length,
                overflow_label,
                &mut f,
            );
            let grown = s.reserve_gc_local(&mut f).initialize(
                byte_array.filled(GcOperand::i32(0), capacity, &mut f),
                &mut f,
            );
            emit_byte_copy(
                &grown,
                None,
                &src_bytes,
                None,
                p.length,
                INLINE_CONCATENATION_COPY_LIMIT,
                s,
                &mut f,
            );
            s.field(StringAccumulatorSchema::BYTES).write(
                &p.accumulator,
                GcOperand::nullable_reference(&grown, s),
                s,
                &mut f,
            );
            grown.clear(&mut f);
            src_bytes.clear(&mut f);
            f.instruction(&Instruction::End);
            bytes.clear(&mut f);
        }
        s.release_i32_local(capacity, &mut f);
        f.instruction(&Instruction::I32Const(0));
        f.instruction(&Instruction::Return);
        self.pop_control(crate::emit::ControlFrameKind::Block);
        f.instruction(&Instruction::End);
        f.instruction(&Instruction::I32Const(1));
        p.release(&mut f);
        f.instruction(&Instruction::End);
        Ok(self.finish_function(f))
    }
}
