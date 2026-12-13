//! JSON token scanners read one loaded Latin-1 or UTF-16 backing through a
//! 32-bit cursor.
use super::*;

const ZERO_COPY_SLICE_SMALL_PARENT_LIMIT: i32 = 64;

/// The immutable source backing of a JSON text and its current code-unit
/// position (`origin <= at <= end`). Exactly one of `bytes` (Latin-1) or
/// `units` (UTF-16) is non-null.
pub(super) struct JsonCursor<'a> {
    pub(super) source: &'a GcLocal<StringValue>,
    pub(super) bytes: GcLocal<ByteArray, Nullable>,
    pub(super) units: GcLocal<CodeUnitArray, Nullable>,
    pub(super) origin: I32Local,
    pub(super) at: I32Local,
    pub(super) end: I32Local,
    pub(super) pruned_utf16_only: bool,
}

impl<'a> JsonCursor<'a> {
    pub(super) fn open(
        text: &'a GcLocal<StringValue>,
        builder: &FunctionBuilder<'_>,
        f: &mut Function,
    ) -> Self {
        let s = builder.runtime_schema();
        let pruned_utf16_only = builder.is_pruned_for_size();
        let bytes = s
            .reserve_gc_local::<ByteArray, Nullable>(f)
            .initialize_null(s, f);
        let units = s
            .reserve_gc_local::<CodeUnitArray, Nullable>(f)
            .initialize_null(s, f);
        let origin = s.reserve_i32_local(f);
        let at = s.reserve_i32_local(f);
        let end = s.reserve_i32_local(f);

        if pruned_utf16_only {
            units.replace(builder.emit_string_code_units(text, f).nullable(), f);
            origin.set_constant(0, f);
        } else {
            text.if_subtype_else::<Latin1String, _>(
                s,
                &mut (),
                f,
                |latin1_ref, _, f| {
                    // Latin-1 source
                    let l = s.reserve_gc_local(f).initialize(latin1_ref, f);
                    bytes.replace(
                        s.field(Latin1StringSchema::BYTES)
                            .read(&l, s, f)
                            .reference()
                            .nullable(),
                        f,
                    );
                    s.field(Latin1StringSchema::OFFSET)
                        .read(&l, s, f)
                        .store(origin, f);
                    l.clear(f);
                },
                |_, f| {
                    // UTF-16 source
                    let u = s
                        .reserve_gc_local(f)
                        .initialize(text.cast_subtype::<Utf16String>(s, f), f);
                    units.replace(
                        s.field(Utf16StringSchema::UNITS)
                            .read(&u, s, f)
                            .reference()
                            .nullable(),
                        f,
                    );
                    s.field(Utf16StringSchema::OFFSET)
                        .read(&u, s, f)
                        .store(origin, f);
                    u.clear(f);
                },
            );
        }

        origin.load(f);
        at.store(f);
        origin.load(f);
        emit_string_length_i32(text, s, f);
        f.instruction(&Instruction::I32Add);
        end.store(f);
        Self {
            source: text,
            bytes,
            units,
            origin,
            at,
            end,
            pruned_utf16_only,
        }
    }

    /// Pushes the code unit at `pos` (`origin <= pos < end`) onto the stack.
    pub(super) fn read_at(&self, pos: I32Local, s: &RuntimeSchema, f: &mut Function) {
        if self.pruned_utf16_only {
            let _ = s.array_type::<CodeUnitArray>().read(&self.units, pos, s, f);
            return;
        }
        self.bytes.load(s, f).is_null(f);
        f.unlikely(&Instruction::If(BlockType::Result(ValType::I32)));
        let _ = s.array_type::<CodeUnitArray>().read(&self.units, pos, s, f);
        f.instruction(&Instruction::Else);
        let _ = s.array_type::<ByteArray>().read(&self.bytes, pos, s, f);
        f.instruction(&Instruction::End);
    }

    /// `source[at]`, or -1 at the end of the text.
    pub(super) fn peek(&self, out: I32Local, s: &RuntimeSchema, f: &mut Function) {
        self.at.load(f);
        self.end.load(f);
        f.instruction(&Instruction::I32LtU);
        f.instruction(&Instruction::If(BlockType::Empty));
        self.read_at(self.at, s, f);
        out.store(f);
        f.instruction(&Instruction::Else);
        out.set_constant(-1, f);
        f.instruction(&Instruction::End);
    }

    pub(super) fn advance(&self, f: &mut Function) {
        self.advance_by(1, f);
    }

    pub(super) fn advance_by(&self, delta: i32, f: &mut Function) {
        self.at.load(f);
        f.instruction(&Instruction::I32Const(delta));
        f.instruction(&Instruction::I32Add);
        self.at.store(f);
    }

    /// Advances over JSONWhiteSpace and returns the next code unit, or -1.
    /// Every JSON token starts above U+0020, so compact JSON exits on one check.
    pub(super) fn peek_non_whitespace(&self, unit: I32Local, s: &RuntimeSchema, f: &mut Function) {
        let emit_loop = |is_utf16: bool, f: &mut Function| {
            f.instruction(&Instruction::Block(BlockType::Empty));
            f.instruction(&Instruction::Loop(BlockType::Empty));
            self.at.load(f);
            self.end.load(f);
            f.instruction(&Instruction::I32GeU);
            f.instruction(&Instruction::If(BlockType::Empty));
            unit.set_constant(-1, f);
            f.instruction(&Instruction::Br(2));
            f.instruction(&Instruction::End);
            if is_utf16 {
                s.array_type::<CodeUnitArray>()
                    .read(&self.units, self.at, s, f)
                    .store(unit, f);
            } else {
                s.array_type::<ByteArray>()
                    .read(&self.bytes, self.at, s, f)
                    .store(unit, f);
            }
            unit.load(f);
            f.instruction(&Instruction::I32Const(0x20));
            f.instruction(&Instruction::I32GtU);
            f.instruction(&Instruction::BrIf(1));
            unit.load(f);
            f.instruction(&Instruction::I32Const(0x20));
            f.instruction(&Instruction::I32Eq);
            unit.load(f);
            f.instruction(&Instruction::I32Const(0x09));
            f.instruction(&Instruction::I32Eq);
            f.instruction(&Instruction::I32Or);
            unit.load(f);
            f.instruction(&Instruction::I32Const(0x0a));
            f.instruction(&Instruction::I32Eq);
            f.instruction(&Instruction::I32Or);
            unit.load(f);
            f.instruction(&Instruction::I32Const(0x0d));
            f.instruction(&Instruction::I32Eq);
            f.instruction(&Instruction::I32Or);
            f.instruction(&Instruction::I32Eqz);
            f.instruction(&Instruction::BrIf(1));
            self.advance(f);
            f.instruction(&Instruction::Br(0));
            f.instruction(&Instruction::End);
            f.instruction(&Instruction::End);
        };
        if self.pruned_utf16_only {
            emit_loop(true, f);
            return;
        }
        self.bytes.load(s, f).is_null(f);
        f.unlikely(&Instruction::If(BlockType::Empty));
        emit_loop(true, f);
        f.instruction(&Instruction::Else);
        emit_loop(false, f);
        f.instruction(&Instruction::End);
    }

    pub(super) fn expect_unit(
        &self,
        actual: I32Local,
        expected: i32,
        realm: &GcLocal<RealmRecord>,
        message: RuntimeErrorMessage,
        builder: &mut FunctionBuilder<'_>,
        f: &mut Function,
    ) -> Result<(), EmitError> {
        actual.load(f);
        f.instruction(&Instruction::I32Const(expected));
        f.instruction(&Instruction::I32Ne);
        builder.open_frame(ControlFrameKind::If, f);
        builder.emit_json_bad_text(realm, message, f)?;
        builder.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);
        self.advance(f);
        Ok(())
    }

    /// Reuses the source when the validated slice spans the entire input.
    pub(super) fn slice_string(
        &self,
        start: I32Local,
        end: I32Local,
        builder: &FunctionBuilder<'_>,
        f: &mut Function,
    ) -> Result<GcStackReference<StringValue>, EmitError> {
        let s = builder.runtime_schema();
        let result = s
            .reserve_gc_local::<StringValue, Nullable>(f)
            .initialize_null(s, f);
        end.load(f);
        start.load(f);
        f.instruction(&Instruction::I32Sub);
        self.end.load(f);
        self.origin.load(f);
        f.instruction(&Instruction::I32Sub);
        f.instruction(&Instruction::I32Eq);
        f.instruction(&Instruction::If(BlockType::Empty));
        result.replace(self.source.load(s, f).nullable(), f);
        f.instruction(&Instruction::Else);
        result.replace(
            self.copy_string_slice(start, end, builder, f)?.nullable(),
            f,
        );
        f.instruction(&Instruction::End);
        let selected = result.load(s, f).require_non_null(f);
        result.clear(f);
        Ok(selected)
    }

    /// Slices or copies a validated span into `Latin1String` (when source is
    /// Latin-1) or `Utf16String`. Short 1- and 2-unit tokens allocate exact
    /// inline arrays; longer spans zero-copy slice when the parent buffer is
    /// small or the span covers at least a quarter of it.
    pub(super) fn copy_string_slice(
        &self,
        start: I32Local,
        end: I32Local,
        builder: &FunctionBuilder<'_>,
        f: &mut Function,
    ) -> Result<GcStackReference<StringValue>, EmitError> {
        let s = builder.runtime_schema();
        let len = s.reserve_i32_local(f);
        end.load(f);
        start.load(f);
        f.instruction(&Instruction::I32Sub);
        len.store(f);
        let result = s
            .reserve_gc_local::<StringValue, Nullable>(f)
            .initialize_null(s, f);
        len.load(f);
        f.instruction(&Instruction::I32Eqz);
        f.instruction(&Instruction::If(BlockType::Empty));
        result.replace(builder.emit_interned_string_reference("", f)?.nullable(), f);
        f.instruction(&Instruction::Else);
        if self.pruned_utf16_only {
            let src_units = s
                .reserve_gc_local(f)
                .initialize(self.units.load(s, f).require_non_null(f), f);
            result.replace(
                s.struct_type::<Utf16String>()
                    .publish_units(
                        GcOperand::i64(0),
                        GcOperand::i32_local(len),
                        GcOperand::i32(-1),
                        GcOperand::reference(&src_units, s),
                        GcOperand::i32_local(start),
                        f,
                    )
                    .nullable(),
                f,
            );
            src_units.clear(f);
            f.instruction(&Instruction::End);
            let selected = result.load(s, f).require_non_null(f);
            result.clear(f);
            s.release_i32_local(len, f);
            return Ok(selected);
        }
        self.bytes.load(s, f).is_null(f);
        f.unlikely(&Instruction::If(BlockType::Empty));
        {
            // UTF-16 source arm
            let src_units = s
                .reserve_gc_local(f)
                .initialize(self.units.load(s, f).require_non_null(f), f);
            let units_ty = s.array_type::<CodeUnitArray>();
            len.load(f);
            f.instruction(&Instruction::I32Const(2));
            f.instruction(&Instruction::I32LeU);
            f.instruction(&Instruction::If(BlockType::Empty));
            let first = s.reserve_i32_local(f);
            units_ty.read(&src_units, start, s, f).store(first, f);
            len.load(f);
            f.instruction(&Instruction::I32Const(1));
            f.instruction(&Instruction::I32Eq);
            f.instruction(&Instruction::If(BlockType::Empty));
            result.replace(emit_single_code_unit_string(first, s, f).nullable(), f);
            f.instruction(&Instruction::Else);
            let next = s.reserve_i32_local(f);
            start.load(f);
            f.instruction(&Instruction::I32Const(1));
            f.instruction(&Instruction::I32Add);
            next.store(f);
            units_ty.read(&src_units, next, s, f).store(next, f);
            first.load(f);
            next.load(f);
            f.instruction(&Instruction::I32Or);
            f.instruction(&Instruction::I32Const(0xFF));
            f.instruction(&Instruction::I32LeU);
            f.instruction(&Instruction::If(BlockType::Empty));
            let construction =
                Latin1StringConstruction::from_byte_pair(s, s.reserve_gc_local(f), first, next, f);
            result.replace(construction.publish(s, f).nullable(), f);
            f.instruction(&Instruction::Else);
            let construction =
                StringConstruction::from_code_unit_pair(s, s.reserve_gc_local(f), first, next, f);
            result.replace(construction.publish(s, f).nullable(), f);
            f.instruction(&Instruction::End);
            s.release_i32_local(next, f);
            f.instruction(&Instruction::End);
            s.release_i32_local(first, f);
            f.instruction(&Instruction::Else);
            let backing_len = s.reserve_i32_local(f);
            units_ty.length(&src_units, s, f);
            backing_len.store(f);
            backing_len.load(f);
            f.instruction(&Instruction::I32Const(ZERO_COPY_SLICE_SMALL_PARENT_LIMIT));
            f.instruction(&Instruction::I32LeU);
            backing_len.load(f);
            f.instruction(&Instruction::I32Const(2));
            f.instruction(&Instruction::I32ShrU);
            len.load(f);
            f.instruction(&Instruction::I32LeU);
            f.instruction(&Instruction::I32Or);
            f.instruction(&Instruction::If(BlockType::Empty));
            result.replace(
                s.struct_type::<Utf16String>()
                    .publish_units(
                        GcOperand::i64(0),
                        GcOperand::i32_local(len),
                        GcOperand::i32(-1),
                        GcOperand::reference(&src_units, s),
                        GcOperand::i32_local(start),
                        f,
                    )
                    .nullable(),
                f,
            );
            f.instruction(&Instruction::Else);
            let construction = StringConstruction::allocate(s, s.reserve_gc_local(f), len, f);
            let zero = s.reserve_i32_local(f);
            zero.set_constant(0, f);
            construction.copy_units_range_from(zero, &src_units, start, len, s, f);
            s.release_i32_local(zero, f);
            result.replace(construction.publish(s, f).nullable(), f);
            f.instruction(&Instruction::End);
            s.release_i32_local(backing_len, f);
            f.instruction(&Instruction::End);
            src_units.clear(f);
        }
        f.instruction(&Instruction::Else);
        {
            // Latin-1 source arm
            let src_bytes = s
                .reserve_gc_local(f)
                .initialize(self.bytes.load(s, f).require_non_null(f), f);
            let bytes_ty = s.array_type::<ByteArray>();
            len.load(f);
            f.instruction(&Instruction::I32Const(2));
            f.instruction(&Instruction::I32LeU);
            f.instruction(&Instruction::If(BlockType::Empty));
            let first = s.reserve_i32_local(f);
            bytes_ty.read(&src_bytes, start, s, f).store(first, f);
            len.load(f);
            f.instruction(&Instruction::I32Const(1));
            f.instruction(&Instruction::I32Eq);
            f.instruction(&Instruction::If(BlockType::Empty));
            let construction =
                Latin1StringConstruction::from_byte(s, s.reserve_gc_local(f), first, f);
            result.replace(construction.publish(s, f).nullable(), f);
            f.instruction(&Instruction::Else);
            let next = s.reserve_i32_local(f);
            start.load(f);
            f.instruction(&Instruction::I32Const(1));
            f.instruction(&Instruction::I32Add);
            next.store(f);
            bytes_ty.read(&src_bytes, next, s, f).store(next, f);
            let construction =
                Latin1StringConstruction::from_byte_pair(s, s.reserve_gc_local(f), first, next, f);
            result.replace(construction.publish(s, f).nullable(), f);
            s.release_i32_local(next, f);
            f.instruction(&Instruction::End);
            s.release_i32_local(first, f);
            f.instruction(&Instruction::Else);
            let backing_len = s.reserve_i32_local(f);
            bytes_ty.length(&src_bytes, s, f);
            backing_len.store(f);
            backing_len.load(f);
            f.instruction(&Instruction::I32Const(ZERO_COPY_SLICE_SMALL_PARENT_LIMIT));
            f.instruction(&Instruction::I32LeU);
            backing_len.load(f);
            f.instruction(&Instruction::I32Const(2));
            f.instruction(&Instruction::I32ShrU);
            len.load(f);
            f.instruction(&Instruction::I32LeU);
            f.instruction(&Instruction::I32Or);
            f.instruction(&Instruction::If(BlockType::Empty));
            result.replace(
                s.struct_type::<Latin1String>()
                    .publish_bytes(
                        GcOperand::i64(0),
                        GcOperand::i32_local(len),
                        GcOperand::i32(-1),
                        GcOperand::reference(&src_bytes, s),
                        GcOperand::i32_local(start),
                        f,
                    )
                    .nullable(),
                f,
            );
            f.instruction(&Instruction::Else);
            let construction = Latin1StringConstruction::allocate(s, s.reserve_gc_local(f), len, f);
            let zero = s.reserve_i32_local(f);
            zero.set_constant(0, f);
            construction.copy_bytes_range_from(zero, &src_bytes, start, len, s, f);
            s.release_i32_local(zero, f);
            result.replace(construction.publish(s, f).nullable(), f);
            f.instruction(&Instruction::End);
            s.release_i32_local(backing_len, f);
            f.instruction(&Instruction::End);
            src_bytes.clear(f);
        }
        f.instruction(&Instruction::End);
        f.instruction(&Instruction::End);
        let selected = result.load(s, f).require_non_null(f);
        result.clear(f);
        s.release_i32_local(len, f);
        Ok(selected)
    }

    /// Releases the cursor's locals and backing roots.
    pub(super) fn close(self, s: &RuntimeSchema, f: &mut Function) {
        s.release_i32_local(self.end, f);
        s.release_i32_local(self.at, f);
        s.release_i32_local(self.origin, f);
        self.units.clear(f);
        self.bytes.clear(f);
    }
}

/// `unit - '0'` is at most 9 exactly for an ASCII decimal digit; -1 is none.
pub(super) fn json_cursor_digit(unit: I32Local, f: &mut Function) {
    unit.load(f);
    f.instruction(&Instruction::I32Const(48));
    f.instruction(&Instruction::I32Sub);
    f.instruction(&Instruction::I32Const(9));
    f.instruction(&Instruction::I32LeU);
}
