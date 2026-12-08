//! Exact construction for short compact records. The sizing pass reads only
//! lengths and primitive payloads. Both passes run without calling JavaScript,
//! so the immutable keys and their data slots still agree when writing.
use super::*;

mod single_string;

pub(crate) enum JsonIntegerPass<W> {
    Measure,
    WriteMeasured(W),
    WriteChecked(W),
}

#[derive(Clone, Copy)]
enum CompactJsonTarget<'a> {
    Measure,
    Latin1(&'a Latin1StringConstruction),
    Utf16(&'a StringConstruction),
}

struct CompactJsonCursor<'a> {
    target: CompactJsonTarget<'a>,
    offset: I32Local,
}

impl CompactJsonCursor<'_> {
    fn advance(&self, count: i32, f: &mut Function) {
        self.offset.load(f);
        f.instruction(&Instruction::I32Const(count));
        f.instruction(&Instruction::I32Add);
        self.offset.store(f);
    }

    fn literal(&self, literal: &[u8], s: &RuntimeSchema, f: &mut Function) {
        match self.target {
            CompactJsonTarget::Measure => self.advance(literal.len() as i32, f),
            CompactJsonTarget::Latin1(text) => {
                let unit = s.reserve_i32_local(f);
                for &byte in literal {
                    unit.set_constant(i32::from(byte), f);
                    text.write(self.offset, unit, s, f);
                    self.advance(1, f);
                }
                s.release_i32_local(unit, f);
            }
            CompactJsonTarget::Utf16(text) => {
                let unit = s.reserve_i32_local(f);
                for &byte in literal {
                    unit.set_constant(i32::from(byte), f);
                    text.write(self.offset, unit, s, f);
                    self.advance(1, f);
                }
                s.release_i32_local(unit, f);
            }
        }
    }
}

impl FunctionBuilder<'_> {
    #[allow(clippy::too_many_arguments)]
    pub(super) fn emit_json_exact_compact_root(
        &mut self,
        header: &GcLocal<OrdinaryObject>,
        array_values: &GcLocal<PackedValueTable, Nullable>,
        key_cache: &GcLocal<CompactScalarArray>,
        count: I32Local,
        prefix: I64Local,
        result: &ValueLocals,
        growable: ControlTarget,
        general: ControlTarget,
        f: &mut Function,
    ) {
        let s = self.runtime_schema();
        let offset = s.reserve_i32_local(f);
        let finished = self.open_frame(ControlFrameKind::Block, f);
        self.emit_json_single_string_root(
            header,
            array_values,
            key_cache,
            count,
            prefix,
            result,
            growable,
            finished,
            f,
        );

        // Pass 1 (Measure): compute exact length and whether keys + values are
        // all Latin-1, with zero allocations.
        let all_latin1 = s.reserve_i32_local(f);
        super::key_cache::JsonKeyFragment::prefix_units(prefix, f);
        offset.store(f);
        super::key_cache::JsonKeyFragment::prefix_all_latin1(prefix, f);
        all_latin1.store(f);
        let measure_cursor = CompactJsonCursor {
            target: CompactJsonTarget::Measure,
            offset,
        };
        self.emit_json_compact_root_pass(
            header,
            array_values,
            key_cache,
            count,
            &measure_cursor,
            Some(all_latin1),
            growable,
            general,
            f,
        );

        // Pass 2 (Write): emit directly into Latin1StringConstruction when all
        // keys and string values are Latin-1, else StringConstruction.
        all_latin1.load(f);
        self.open_frame(ControlFrameKind::If, f);
        {
            let construction =
                Latin1StringConstruction::allocate(s, s.reserve_gc_local(f), offset, f);
            offset.set_constant(0, f);
            let cursor = CompactJsonCursor {
                target: CompactJsonTarget::Latin1(&construction),
                offset,
            };
            cursor.literal(b"{", s, f);
            self.emit_json_compact_root_pass(
                header,
                array_values,
                key_cache,
                count,
                &cursor,
                None,
                growable,
                general,
                f,
            );
            cursor.literal(b"}", s, f);
            let text = s
                .reserve_gc_local(f)
                .initialize(construction.publish(s, f), f);
            result.set_reference(&text, s, f);
            text.clear(f);
        }
        f.instruction(&Instruction::Else);
        {
            let construction = StringConstruction::allocate(s, s.reserve_gc_local(f), offset, f);
            offset.set_constant(0, f);
            let cursor = CompactJsonCursor {
                target: CompactJsonTarget::Utf16(&construction),
                offset,
            };
            cursor.literal(b"{", s, f);
            self.emit_json_compact_root_pass(
                header,
                array_values,
                key_cache,
                count,
                &cursor,
                None,
                growable,
                general,
                f,
            );
            cursor.literal(b"}", s, f);
            let text = s
                .reserve_gc_local(f)
                .initialize(construction.publish(s, f), f);
            result.set_reference(&text, s, f);
            text.clear(f);
        }
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);

        s.release_i32_local(all_latin1, f);
        self.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);
        s.release_i32_local(offset, f);
    }

    #[allow(clippy::too_many_arguments)]
    fn emit_json_compact_root_pass(
        &mut self,
        header: &GcLocal<OrdinaryObject>,
        array_values: &GcLocal<PackedValueTable, Nullable>,
        key_cache: &GcLocal<CompactScalarArray>,
        count: I32Local,
        cursor: &CompactJsonCursor<'_>,
        all_latin1: Option<I32Local>,
        growable: ControlTarget,
        general: ControlTarget,
        f: &mut Function,
    ) {
        let s = self.runtime_schema();
        let index = s.reserve_i32_local(f);
        index.set_constant(0, f);
        let done = self.open_frame(ControlFrameKind::Block, f);
        let next = self.open_frame(ControlFrameKind::Loop, f);
        index.load(f);
        count.load(f);
        f.instruction(&Instruction::I32GeU);
        self.emit_branch_if_to_target(done, f);
        match cursor.target {
            CompactJsonTarget::Measure => {}
            CompactJsonTarget::Latin1(text) => {
                index.load(f);
                self.open_frame(ControlFrameKind::If, f);
                cursor.literal(b",", s, f);
                self.pop_control(ControlFrameKind::If);
                f.instruction(&Instruction::End);
                let fragment = super::key_cache::JsonKeyFragment::read(key_cache, index, s, f);
                super::key_output::KeyOutput::ExactLatin1(text).write(
                    self,
                    key_cache,
                    &fragment,
                    cursor.offset,
                    f,
                );
                fragment.clear(s, f);
            }
            CompactJsonTarget::Utf16(text) => {
                index.load(f);
                self.open_frame(ControlFrameKind::If, f);
                cursor.literal(b",", s, f);
                self.pop_control(ControlFrameKind::If);
                f.instruction(&Instruction::End);
                let fragment = super::key_cache::JsonKeyFragment::read(key_cache, index, s, f);
                super::key_output::KeyOutput::Exact(text).write(
                    self,
                    key_cache,
                    &fragment,
                    cursor.offset,
                    f,
                );
                fragment.clear(s, f);
            }
        }
        let member = s.reserve_value_local(f);
        self.emit_json_compact_value_at(header, array_values, index, &member, f);
        let appended = self.open_frame(ControlFrameKind::Block, f);
        self.emit_json_tag_test(&member, WasmRuntimeValueTag::String, f);
        self.open_frame(ControlFrameKind::If, f);
        let value = s
            .reserve_gc_local(f)
            .initialize(member.cast_reference::<StringValue>(s, f), f);
        self.emit_json_exact_string(cursor, &value, all_latin1, growable, f);
        value.clear(f);
        self.emit_branch_to_target(appended, f);
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);

        self.emit_json_tag_test(&member, WasmRuntimeValueTag::Number, f);
        self.open_frame(ControlFrameKind::If, f);
        match cursor.target {
            CompactJsonTarget::Measure => {
                self.emit_json_integer_decimal(
                    cursor.offset,
                    &member,
                    JsonIntegerPass::<fn(I32Local, I32Local, &mut Function)>::Measure,
                    growable,
                    f,
                );
            }
            CompactJsonTarget::Latin1(text) => {
                self.emit_json_integer_decimal(
                    cursor.offset,
                    &member,
                    JsonIntegerPass::WriteMeasured(|at, unit, f: &mut Function| {
                        text.write(at, unit, s, f);
                    }),
                    growable,
                    f,
                );
            }
            CompactJsonTarget::Utf16(text) => {
                self.emit_json_integer_decimal(
                    cursor.offset,
                    &member,
                    JsonIntegerPass::WriteMeasured(|at, unit, f: &mut Function| {
                        text.write(at, unit, s, f);
                    }),
                    growable,
                    f,
                );
            }
        }
        self.emit_branch_to_target(appended, f);
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);

        self.emit_json_tag_test(&member, WasmRuntimeValueTag::Boolean, f);
        self.open_frame(ControlFrameKind::If, f);
        member.scalar().load(f);
        f.instruction(&Instruction::I64Eqz);
        self.open_frame(ControlFrameKind::If, f);
        cursor.literal(b"false", s, f);
        f.instruction(&Instruction::Else);
        cursor.literal(b"true", s, f);
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);
        self.emit_branch_to_target(appended, f);
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);
        // A nested container goes directly to the bounded tree writer.
        // Omitted primitives and null still use the shallow growable writer.
        for tag in [
            WasmRuntimeValueTag::Undefined,
            WasmRuntimeValueTag::Symbol,
            WasmRuntimeValueTag::Null,
        ] {
            self.emit_json_tag_test(&member, tag, f);
            self.emit_branch_if_to_target(growable, f);
        }
        self.emit_branch_to_target(general, f);
        self.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);
        member.clear(f);
        Self::emit_json_advance_member(index, f);
        self.emit_branch_to_target(next, f);
        self.pop_control(ControlFrameKind::Loop);
        f.instruction(&Instruction::End);
        self.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);
        s.release_i32_local(index, f);
    }

    fn emit_json_exact_string(
        &mut self,
        cursor: &CompactJsonCursor<'_>,
        value: &GcLocal<StringValue>,
        all_latin1: Option<I32Local>,
        growable: ControlTarget,
        f: &mut Function,
    ) {
        let s = self.runtime_schema();
        let length = s.reserve_i32_local(f);
        self.emit_string_length_i32(value, f);
        length.store(f);
        match cursor.target {
            CompactJsonTarget::Measure => {
                // Bound speculative allocations and keep the sum for six fields
                // in the i32 domain. Long and escaped strings use the full quoter.
                length.load(f);
                f.instruction(&Instruction::I32Const(64));
                f.instruction(&Instruction::I32GtU);
                self.emit_branch_if_to_target(growable, f);
                if let Some(flag) = all_latin1 {
                    flag.load(f);
                    self.emit_string_is_latin1_i32(value, f);
                    f.instruction(&Instruction::I32And);
                    flag.store(f);
                }
                cursor.offset.load(f);
                length.load(f);
                f.instruction(&Instruction::I32Add);
                f.instruction(&Instruction::I32Const(2));
                f.instruction(&Instruction::I32Add);
                cursor.offset.store(f);
            }
            CompactJsonTarget::Latin1(text) => {
                self.emit_json_write_exact_latin1_string(cursor, text, value, length, growable, f);
            }
            CompactJsonTarget::Utf16(text) => {
                self.emit_json_write_exact_utf16_string(cursor, text, value, length, growable, f);
            }
        }
        s.release_i32_local(length, f);
    }

    /// Writes a quoted `Latin1String` value directly into `Latin1StringConstruction`,
    /// using 16B SIMD `JsonPlainRunLatin1` for spans >= 16 bytes and declining to
    /// `growable` on any control byte, `"` or `\`.
    fn emit_json_write_exact_latin1_string(
        &mut self,
        cursor: &CompactJsonCursor<'_>,
        text: &Latin1StringConstruction,
        value: &GcLocal<StringValue>,
        length: I32Local,
        growable: ControlTarget,
        f: &mut Function,
    ) {
        let s = self.runtime_schema();
        let l = s
            .reserve_gc_local(f)
            .initialize(value.load(s, f).cast_subtype::<Latin1String>(s, f), f);
        let bytes = s.reserve_gc_local(f).initialize(
            s.field(Latin1StringSchema::BYTES)
                .read(&l, s, f)
                .reference(),
            f,
        );
        let src_offset = s.reserve_i32_local(f);
        s.field(Latin1StringSchema::OFFSET)
            .read(&l, s, f)
            .store(src_offset, f);
        l.clear(f);
        cursor.literal(b"\"", s, f);

        let copied = self.open_frame(ControlFrameKind::Block, f);
        if let Some(base) = self.runtime_helper_base {
            length.load(f);
            f.instruction(&Instruction::I32Const(16));
            f.instruction(&Instruction::I32GeU);
            self.open_frame(ControlFrameKind::If, f);
            let stopped = text.copy_json_plain_run_range(
                cursor.offset,
                &bytes,
                src_offset,
                length,
                base,
                s,
                f,
            );
            stopped.load(f);
            src_offset.load(f);
            length.load(f);
            f.instruction(&Instruction::I32Add);
            f.instruction(&Instruction::I32Ne);
            s.release_i32_local(stopped, f);
            self.emit_branch_if_to_target(growable, f);
            cursor.offset.load(f);
            length.load(f);
            f.instruction(&Instruction::I32Add);
            cursor.offset.store(f);
            self.emit_branch_to_target(copied, f);
            self.pop_control(ControlFrameKind::If);
            f.instruction(&Instruction::End);
        }

        let end = s.reserve_i32_local(f);
        src_offset.load(f);
        length.load(f);
        f.instruction(&Instruction::I32Add);
        end.store(f);
        let unit = s.reserve_i32_local(f);
        let done = self.open_frame(ControlFrameKind::Block, f);
        let next = self.open_frame(ControlFrameKind::Loop, f);
        src_offset.load(f);
        end.load(f);
        f.instruction(&Instruction::I32GeU);
        self.emit_branch_if_to_target(done, f);
        s.array_type::<ByteArray>()
            .read(&bytes, src_offset, s, f)
            .store(unit, f);
        let clean = self.open_frame(ControlFrameKind::Block, f);
        unit.load(f);
        f.instruction(&Instruction::I32Const(0x5d));
        f.instruction(&Instruction::I32GeU);
        self.emit_branch_if_to_target(clean, f);
        self.emit_json_quote_stop_byte(unit, growable, f);
        self.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);
        text.write(cursor.offset, unit, s, f);
        cursor.advance(1, f);
        Self::emit_json_advance_member(src_offset, f);
        self.emit_branch_to_target(next, f);
        self.pop_control(ControlFrameKind::Loop);
        f.instruction(&Instruction::End);
        self.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);
        s.release_i32_local(unit, f);
        s.release_i32_local(end, f);

        self.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);
        s.release_i32_local(src_offset, f);
        bytes.clear(f);
        cursor.literal(b"\"", s, f);
    }

    /// Writes any quoted `StringValue` (`Latin1String` or `Utf16String`) into
    /// `StringConstruction` without allocating an intermediate `CodeUnitArray`,
    /// declining to `growable` on any escaped unit or surrogate.
    fn emit_json_write_exact_utf16_string(
        &mut self,
        cursor: &CompactJsonCursor<'_>,
        text: &StringConstruction,
        value: &GcLocal<StringValue>,
        length: I32Local,
        growable: ControlTarget,
        f: &mut Function,
    ) {
        let s = self.runtime_schema();
        cursor.literal(b"\"", s, f);
        let src_offset = s.reserve_i32_local(f);
        let end = s.reserve_i32_local(f);
        let unit = s.reserve_i32_local(f);

        self.emit_string_is_latin1_i32(value, f);
        self.open_frame(ControlFrameKind::If, f);
        {
            let l = s
                .reserve_gc_local(f)
                .initialize(value.load(s, f).cast_subtype::<Latin1String>(s, f), f);
            let bytes = s.reserve_gc_local(f).initialize(
                s.field(Latin1StringSchema::BYTES)
                    .read(&l, s, f)
                    .reference(),
                f,
            );
            s.field(Latin1StringSchema::OFFSET)
                .read(&l, s, f)
                .store(src_offset, f);
            l.clear(f);
            src_offset.load(f);
            length.load(f);
            f.instruction(&Instruction::I32Add);
            end.store(f);
            let done = self.open_frame(ControlFrameKind::Block, f);
            let next = self.open_frame(ControlFrameKind::Loop, f);
            src_offset.load(f);
            end.load(f);
            f.instruction(&Instruction::I32GeU);
            self.emit_branch_if_to_target(done, f);
            s.array_type::<ByteArray>()
                .read(&bytes, src_offset, s, f)
                .store(unit, f);
            let clean = self.open_frame(ControlFrameKind::Block, f);
            unit.load(f);
            f.instruction(&Instruction::I32Const(0x5d));
            f.instruction(&Instruction::I32GeU);
            self.emit_branch_if_to_target(clean, f);
            self.emit_json_quote_stop_byte(unit, growable, f);
            self.pop_control(ControlFrameKind::Block);
            f.instruction(&Instruction::End);
            text.write(cursor.offset, unit, s, f);
            cursor.advance(1, f);
            Self::emit_json_advance_member(src_offset, f);
            self.emit_branch_to_target(next, f);
            self.pop_control(ControlFrameKind::Loop);
            f.instruction(&Instruction::End);
            self.pop_control(ControlFrameKind::Block);
            f.instruction(&Instruction::End);
            bytes.clear(f);
        }
        f.instruction(&Instruction::Else);
        {
            let u = s
                .reserve_gc_local(f)
                .initialize(value.load(s, f).cast_subtype::<Utf16String>(s, f), f);
            let units = s.reserve_gc_local(f).initialize(
                s.field(Utf16StringSchema::UNITS).read(&u, s, f).reference(),
                f,
            );
            s.field(Utf16StringSchema::OFFSET)
                .read(&u, s, f)
                .store(src_offset, f);
            u.clear(f);
            src_offset.load(f);
            length.load(f);
            f.instruction(&Instruction::I32Add);
            end.store(f);
            let copied = self.open_frame(ControlFrameKind::Block, f);
            if let Some(base) = self.runtime_helper_base {
                length.load(f);
                f.instruction(&Instruction::I32Const(16));
                f.instruction(&Instruction::I32GeU);
                self.open_frame(ControlFrameKind::If, f);
                let stopped = text.copy_json_plain_run_range(
                    cursor.offset,
                    &units,
                    src_offset,
                    length,
                    base,
                    s,
                    f,
                );
                stopped.load(f);
                end.load(f);
                f.instruction(&Instruction::I32Ne);
                s.release_i32_local(stopped, f);
                self.emit_branch_if_to_target(growable, f);
                cursor.offset.load(f);
                length.load(f);
                f.instruction(&Instruction::I32Add);
                cursor.offset.store(f);
                self.emit_branch_to_target(copied, f);
                self.pop_control(ControlFrameKind::If);
                f.instruction(&Instruction::End);
            }
            let done = self.open_frame(ControlFrameKind::Block, f);
            let next = self.open_frame(ControlFrameKind::Loop, f);
            src_offset.load(f);
            end.load(f);
            f.instruction(&Instruction::I32GeU);
            self.emit_branch_if_to_target(done, f);
            s.array_type::<CodeUnitArray>()
                .read(&units, src_offset, s, f)
                .store(unit, f);
            // A lowercase letter or a BMP unit through U+D7FF cannot need escaping.
            let clean = self.open_frame(ControlFrameKind::Block, f);
            unit.load(f);
            f.instruction(&Instruction::I32Const(0x5d));
            f.instruction(&Instruction::I32Sub);
            f.instruction(&Instruction::I32Const(0xd800 - 0x5d));
            f.instruction(&Instruction::I32LtU);
            self.emit_branch_if_to_target(clean, f);
            self.emit_json_quote_stop_latin1(unit, growable, f);
            self.pop_control(ControlFrameKind::Block);
            f.instruction(&Instruction::End);
            text.write(cursor.offset, unit, s, f);
            cursor.advance(1, f);
            Self::emit_json_advance_member(src_offset, f);
            self.emit_branch_to_target(next, f);
            self.pop_control(ControlFrameKind::Loop);
            f.instruction(&Instruction::End);
            self.pop_control(ControlFrameKind::Block);
            f.instruction(&Instruction::End);
            self.pop_control(ControlFrameKind::Block);
            f.instruction(&Instruction::End);
            units.clear(f);
        }
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);

        s.release_i32_local(unit, f);
        s.release_i32_local(end, f);
        s.release_i32_local(src_offset, f);
        cursor.literal(b"\"", s, f);
    }

    pub(crate) fn emit_json_integer_decimal(
        &mut self,
        offset: I32Local,
        value: &ValueLocals,
        pass: JsonIntegerPass<impl Fn(I32Local, I32Local, &mut Function)>,
        growable: ControlTarget,
        f: &mut Function,
    ) {
        let s = self.runtime_schema();
        let magnitude = s.reserve_i64_local(f);
        value.scalar().load(f);
        f.instruction(&Instruction::F64ReinterpretI64);
        f.instruction(&Instruction::F64Abs);
        f.instruction(&Instruction::I64TruncSatF64U);
        magnitude.store(f);
        if !matches!(&pass, JsonIntegerPass::WriteMeasured(_)) {
            magnitude.load(f);
            f.instruction(&Instruction::I64Const(9_007_199_254_740_991));
            f.instruction(&Instruction::I64GtU);
            self.emit_branch_if_to_target(growable, f);
            magnitude.load(f);
            f.instruction(&Instruction::F64ConvertI64U);
            value.scalar().load(f);
            f.instruction(&Instruction::F64ReinterpretI64);
            f.instruction(&Instruction::F64Abs);
            f.instruction(&Instruction::F64Ne);
            self.emit_branch_if_to_target(growable, f);
        }
        value.scalar().load(f);
        f.instruction(&Instruction::F64ReinterpretI64);
        f.instruction(&Instruction::F64Const(0.0.into()));
        f.instruction(&Instruction::F64Lt);
        self.open_frame(ControlFrameKind::If, f);
        let write = match pass {
            JsonIntegerPass::Measure => None,
            JsonIntegerPass::WriteMeasured(emit) | JsonIntegerPass::WriteChecked(emit) => {
                Some(emit)
            }
        };
        if let Some(emit) = &write {
            let sign = s.reserve_i32_local(f);
            sign.set_constant(i32::from(b'-'), f);
            emit(offset, sign, f);
            s.release_i32_local(sign, f);
        }
        Self::emit_json_advance_member(offset, f);
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);
        offset.load(f);
        Self::emit_json_decimal_width(magnitude, 1, 16, f);
        f.instruction(&Instruction::I32Add);
        offset.store(f);
        if let Some(emit) = write {
            let at = s.reserve_i32_local(f);
            offset.load(f);
            at.store(f);
            let quotient = s.reserve_i64_local(f);
            let pair = s.reserve_i32_local(f);
            let tens = s.reserve_i32_local(f);
            let unit = s.reserve_i32_local(f);
            let next = self.open_frame(ControlFrameKind::Loop, f);
            magnitude.load(f);
            f.instruction(&Instruction::I64Const(100));
            f.instruction(&Instruction::I64DivU);
            quotient.store(f);
            magnitude.load(f);
            quotient.load(f);
            f.instruction(&Instruction::I64Const(100));
            f.instruction(&Instruction::I64Mul);
            f.instruction(&Instruction::I64Sub);
            f.instruction(&Instruction::I32WrapI64);
            pair.store(f);
            // For a pair in 0..=99, floor(pair * 205 / 2048) is pair / 10.
            pair.load(f);
            f.instruction(&Instruction::I32Const(205));
            f.instruction(&Instruction::I32Mul);
            f.instruction(&Instruction::I32Const(11));
            f.instruction(&Instruction::I32ShrU);
            tens.store(f);
            let put = |f: &mut Function| {
                f.instruction(&Instruction::I32Const(i32::from(b'0')));
                f.instruction(&Instruction::I32Add);
                unit.store(f);
                at.load(f);
                f.instruction(&Instruction::I32Const(1));
                f.instruction(&Instruction::I32Sub);
                at.store(f);
                emit(at, unit, f);
            };
            pair.load(f);
            tens.load(f);
            f.instruction(&Instruction::I32Const(10));
            f.instruction(&Instruction::I32Mul);
            f.instruction(&Instruction::I32Sub);
            put(f);
            // Only the most significant pair can omit its leading zero.
            tens.load(f);
            quotient.load(f);
            f.instruction(&Instruction::I64Eqz);
            f.instruction(&Instruction::I32Eqz);
            f.instruction(&Instruction::I32Or);
            self.open_frame(ControlFrameKind::If, f);
            tens.load(f);
            put(f);
            self.pop_control(ControlFrameKind::If);
            f.instruction(&Instruction::End);
            quotient.load(f);
            magnitude.store(f);
            magnitude.load(f);
            f.instruction(&Instruction::I64Eqz);
            f.instruction(&Instruction::I32Eqz);
            self.emit_branch_if_to_target(next, f);
            self.pop_control(ControlFrameKind::Loop);
            f.instruction(&Instruction::End);
            for local in [unit, tens, pair, at] {
                s.release_i32_local(local, f);
            }
            s.release_i64_local(quotient, f);
        }
        s.release_i64_local(magnitude, f);
    }

    /// Safe integers have one through sixteen decimal digits. A binary
    /// search over constant powers of ten visits four comparisons.
    fn emit_json_decimal_width(magnitude: I64Local, low: u32, high: u32, f: &mut Function) {
        if low == high {
            f.instruction(&Instruction::I32Const(low as i32));
            return;
        }
        let mid = (low + high) / 2;
        magnitude.load(f);
        f.instruction(&Instruction::I64Const(10_i64.pow(mid)));
        f.instruction(&Instruction::I64LtU);
        f.instruction(&Instruction::If(BlockType::Result(ValType::I32)));
        Self::emit_json_decimal_width(magnitude, low, mid, f);
        f.instruction(&Instruction::Else);
        Self::emit_json_decimal_width(magnitude, mid + 1, high, f);
        f.instruction(&Instruction::End);
    }
}
