//! Exact construction for short compact records. The sizing pass reads only
//! lengths and primitive payloads. Both passes run without calling JavaScript,
//! so the immutable keys and their data slots still agree when writing.
use super::*;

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
        storage: &GcLocal<CompactDataStorage>,
        keys: &GcLocal<CompactShapeKeys>,
        count: I32Local,
        result: &ValueLocals,
        growable: ControlTarget,
        general: ControlTarget,
        f: &mut Function,
    ) {
        let s = self.runtime_schema();
        let offset = s.reserve_i32_local(f);
        let mut construction = None;
        for writing in [false, true] {
            if writing {
                construction = Some(StringConstruction::allocate(
                    s,
                    s.reserve_gc_local(f),
                    offset,
                    f,
                ));
            }
            offset.set_constant(0, f);
            let cursor = CompactJsonCursor {
                text: construction.as_ref(),
                offset,
            };
            cursor.literal(b"{", s, f);
            let index = s.reserve_i32_local(f);
            index.set_constant(0, f);
            let done = self.open_frame(ControlFrameKind::Block, f);
            let next = self.open_frame(ControlFrameKind::Loop, f);
            index.load(f);
            count.load(f);
            f.instruction(&Instruction::I32GeU);
            self.emit_branch_if_to_target(done, f);
            index.load(f);
            self.open_frame(ControlFrameKind::If, f);
            cursor.literal(b",", s, f);
            self.pop_control(ControlFrameKind::If);
            f.instruction(&Instruction::End);
            let key = s.reserve_gc_local(f).initialize(
                s.array_type::<CompactShapeKeys>()
                    .read(keys, index, s, f)
                    .reference(),
                f,
            );
            self.emit_json_exact_string(&cursor, &key, growable, f);
            key.clear(f);
            cursor.literal(b":", s, f);
            let member = s.reserve_value_local(f);
            s.emit_compact_recorded_value_at(storage, index, &member, f);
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
            self.emit_json_exact_integer(&cursor, &member, growable, f);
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
            // Arrays may still be admitted by the compact leaf writer. Null
            // and omitted primitives likewise use that existing writer.
            for tag in [
                WasmRuntimeValueTag::Array,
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
            cursor.literal(b"}", s, f);
        }
        let text = s.reserve_gc_local(f).initialize(
            construction
                .expect("writing pass owns exact output")
                .publish(s, f),
            f,
        );
        result.set_reference(&text, s, f);
        text.clear(f);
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
                .read(&units, index, s, f)
                .store(unit, f);
            self.emit_json_quote_stop_latin1(unit, growable, f);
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

    fn emit_json_exact_integer(
        &mut self,
        cursor: &CompactJsonCursor<'_>,
        value: &ValueLocals,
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
        if cursor.text.is_none() {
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
        cursor.literal(b"-", s, f);
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);
        cursor.offset.load(f);
        f.instruction(&Instruction::I32Const(1));
        f.instruction(&Instruction::I32Add);
        for power in 1..=15 {
            magnitude.load(f);
            f.instruction(&Instruction::I64Const(10_i64.pow(power)));
            f.instruction(&Instruction::I64GeU);
            f.instruction(&Instruction::I32Add);
        }
        cursor.offset.store(f);
        if let Some(text) = cursor.text {
            let at = s.reserve_i32_local(f);
            cursor.offset.load(f);
            at.store(f);
            let unit = s.reserve_i32_local(f);
            let next = self.open_frame(ControlFrameKind::Loop, f);
            at.load(f);
            f.instruction(&Instruction::I32Const(1));
            f.instruction(&Instruction::I32Sub);
            at.store(f);
            magnitude.load(f);
            f.instruction(&Instruction::I64Const(10));
            f.instruction(&Instruction::I64RemU);
            f.instruction(&Instruction::I32WrapI64);
            f.instruction(&Instruction::I32Const(i32::from(b'0')));
            f.instruction(&Instruction::I32Add);
            unit.store(f);
            text.write(at, unit, s, f);
            magnitude.load(f);
            f.instruction(&Instruction::I64Const(10));
            f.instruction(&Instruction::I64DivU);
            magnitude.store(f);
            magnitude.load(f);
            f.instruction(&Instruction::I64Eqz);
            f.instruction(&Instruction::I32Eqz);
            self.emit_branch_if_to_target(next, f);
            self.pop_control(ControlFrameKind::Loop);
            f.instruction(&Instruction::End);
            s.release_i32_local(unit, f);
            s.release_i32_local(at, f);
        }
        s.release_i64_local(magnitude, f);
    }
}
