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

struct CompactJsonCursor<'a> {
    text: Option<&'a StringConstruction>,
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
        if let Some(text) = self.text {
            let unit = s.reserve_i32_local(f);
            for &byte in literal {
                unit.set_constant(i32::from(byte), f);
                text.write(self.offset, unit, s, f);
                self.advance(1, f);
            }
            s.release_i32_local(unit, f);
        } else {
            self.advance(literal.len() as i32, f);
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
        let mut construction = None;
        for writing in [false, true] {
            if writing {
                construction = Some(StringConstruction::allocate(
                    s,
                    s.reserve_gc_local(f),
                    offset,
                    f,
                ));
                offset.set_constant(0, f);
            } else {
                prefix.load(f);
                f.instruction(&Instruction::I32WrapI64);
                offset.store(f);
            }
            let cursor = CompactJsonCursor {
                text: construction.as_ref(),
                offset,
            };
            if writing {
                cursor.literal(b"{", s, f);
            }
            let index = s.reserve_i32_local(f);
            index.set_constant(0, f);
            let done = self.open_frame(ControlFrameKind::Block, f);
            let next = self.open_frame(ControlFrameKind::Loop, f);
            index.load(f);
            count.load(f);
            f.instruction(&Instruction::I32GeU);
            self.emit_branch_if_to_target(done, f);
            if let Some(text) = cursor.text {
                index.load(f);
                self.open_frame(ControlFrameKind::If, f);
                cursor.literal(b",", s, f);
                self.pop_control(ControlFrameKind::If);
                f.instruction(&Instruction::End);
                let fragment = super::key_cache::JsonKeyFragment::read(key_cache, index, s, f);
                super::key_output::KeyOutput::Exact(text)
                    .write(self, key_cache, &fragment, offset, f);
                fragment.clear(s, f);
            }
            let member = s.reserve_value_local(f);
            self.emit_json_compact_value_at(header, array_values, index, &member, f);
            let appended = self.open_frame(ControlFrameKind::Block, f);
            self.emit_json_tag_test(&member, WasmRuntimeValueTag::String, f);
            self.open_frame(ControlFrameKind::If, f);
            let value = s
                .reserve_gc_local(f)
                .initialize(member.cast_reference::<StringValue>(s, f), f);
            self.emit_json_exact_string(&cursor, &value, growable, f);
            value.clear(f);
            self.emit_branch_to_target(appended, f);
            self.pop_control(ControlFrameKind::If);
            f.instruction(&Instruction::End);

            self.emit_json_tag_test(&member, WasmRuntimeValueTag::Number, f);
            self.open_frame(ControlFrameKind::If, f);
            let pass = match cursor.text {
                Some(text) => JsonIntegerPass::WriteMeasured(|at, unit, f: &mut Function| {
                    text.write(at, unit, s, f);
                }),
                None => JsonIntegerPass::Measure,
            };
            self.emit_json_integer_decimal(offset, &member, pass, growable, f);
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
            if writing {
                cursor.literal(b"}", s, f);
            }
        }
        let text = s.reserve_gc_local(f).initialize(
            construction
                .expect("writing pass owns exact output")
                .publish(s, f),
            f,
        );
        result.set_reference(&text, s, f);
        text.clear(f);
        self.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);
        s.release_i32_local(offset, f);
    }

    fn emit_json_exact_string(
        &mut self,
        cursor: &CompactJsonCursor<'_>,
        value: &GcLocal<StringValue>,
        growable: ControlTarget,
        f: &mut Function,
    ) {
        let s = self.runtime_schema();
        let units = s.reserve_gc_local(f).initialize(
            s.field(StringValueSchema::CODE_UNITS)
                .read(value, s, f)
                .reference(),
            f,
        );
        let length = s.reserve_i32_local(f);
        s.array_type::<CodeUnitArray>().length(&units, s, f);
        length.store(f);
        if let Some(text) = cursor.text {
            self.emit_json_write_exact_string(cursor, text, &units, length, growable, f);
        } else {
            // Bound speculative allocations and keep the sum for six fields
            // in the i32 domain. Long and escaped strings use the full quoter.
            length.load(f);
            f.instruction(&Instruction::I32Const(64));
            f.instruction(&Instruction::I32GtU);
            self.emit_branch_if_to_target(growable, f);
            cursor.offset.load(f);
            length.load(f);
            f.instruction(&Instruction::I32Add);
            f.instruction(&Instruction::I32Const(2));
            f.instruction(&Instruction::I32Add);
            cursor.offset.store(f);
        }
        s.release_i32_local(length, f);
        units.clear(f);
    }

    fn emit_json_write_exact_string(
        &mut self,
        cursor: &CompactJsonCursor<'_>,
        text: &StringConstruction,
        units: &GcLocal<CodeUnitArray>,
        length: I32Local,
        growable: ControlTarget,
        f: &mut Function,
    ) {
        let s = self.runtime_schema();
        cursor.literal(b"\"", s, f);
        let index = s.reserve_i32_local(f);
        index.set_constant(0, f);
        let unit = s.reserve_i32_local(f);
        let done = self.open_frame(ControlFrameKind::Block, f);
        let next = self.open_frame(ControlFrameKind::Loop, f);
        index.load(f);
        length.load(f);
        f.instruction(&Instruction::I32GeU);
        self.emit_branch_if_to_target(done, f);
        s.array_type::<CodeUnitArray>()
            .read(units, index, s, f)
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
        Self::emit_json_advance_member(index, f);
        self.emit_branch_to_target(next, f);
        self.pop_control(ControlFrameKind::Loop);
        f.instruction(&Instruction::End);
        self.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);
        s.release_i32_local(unit, f);
        s.release_i32_local(index, f);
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
