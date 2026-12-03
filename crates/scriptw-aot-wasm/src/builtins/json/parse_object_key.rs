//! Match raw JSON keys against existing compact object shapes.
use super::parse_cursor::JsonCursor;
use super::parse_frame_state::{JsonParseObjectScratch, JSON_OBJECT_FRAME_STRIDE};
use super::parse_string::emit_json_string_run_stop;
use super::*;

mod transition;

impl FunctionBuilder<'_> {
    pub(super) fn emit_json_parse_object_key(
        &mut self,
        cursor: &JsonCursor<'_>,
        first: I32Local,
        scratch: &JsonParseObjectScratch,
        frame: &GcLocal<JsonParseFrame>,
        realm: &GcLocal<RealmRecord>,
        f: &mut Function,
    ) -> Result<GcLocal<StringValue>, EmitError> {
        let s = self.runtime_schema();
        let result = s
            .reserve_gc_local::<StringValue, Nullable>(f)
            .initialize_null(s, f);
        let ready = self.open_frame(ControlFrameKind::Block, f);
        let fallback = self.open_frame(ControlFrameKind::Block, f);
        first.load(f);
        f.instruction(&Instruction::I32Const(34));
        f.instruction(&Instruction::I32Ne);
        self.emit_branch_if_to_target(fallback, f);

        let index = s.reserve_i64_local(f);
        s.field(JsonParseFrameSchema::INDEX)
            .read(frame, s, f)
            .store_i64(index, f);
        index.load(f);
        f.instruction(&Instruction::I64Const(0));
        f.instruction(&Instruction::I64LtS);
        self.emit_branch_if_to_target(fallback, f);
        let ordinal = s.reserve_i32_local(f);
        index.load(f);
        f.instruction(&Instruction::I32WrapI64);
        f.instruction(&Instruction::I32Const(JSON_OBJECT_FRAME_STRIDE - 1));
        f.instruction(&Instruction::I32And);
        ordinal.store(f);
        s.release_i64_local(index, f);
        // Prefer the previous complete shape for siblings in a homogeneous array.
        scratch.previous_shape.load(s, f).is_null(f);
        self.open_frame(ControlFrameKind::If, f);
        self.emit_json_match_transition_key(cursor, scratch, ordinal, &result, ready, fallback, f);
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);
        let prior = s
            .reserve_gc_local(f)
            .initialize(scratch.previous_shape.load(s, f).require_non_null(f), f);
        let keys = s.reserve_gc_local(f).initialize(
            s.field(CompactDataShapeSchema::KEYS)
                .read(&prior, s, f)
                .reference(),
            f,
        );
        prior.clear(f);
        ordinal.load(f);
        s.array_type::<CompactShapeKeys>().length(&keys, s, f);
        f.instruction(&Instruction::I32GeU);
        self.emit_branch_if_to_target(fallback, f);
        let key = s.reserve_gc_local(f).initialize(
            s.array_type::<CompactShapeKeys>()
                .read(&keys, ordinal, s, f)
                .reference(),
            f,
        );
        keys.clear(f);
        s.release_i32_local(ordinal, f);
        self.emit_json_match_plain_key(cursor, &key, fallback, f);
        result.replace(key.load(s, f).nullable(), f);
        key.clear(f);
        self.emit_branch_to_target(ready, f);
        self.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);
        scratch.prefix_shape.set_null(s, f);
        let message = RuntimeErrorMessage::INVALID_JSON_PARSE_TEXT;
        cursor.expect_unit(first, 34, realm, message, self, f)?;
        let key = self.emit_json_parse_string_contents(cursor, realm, message, f)?;
        result.replace(key.load(s, f).nullable(), f);
        key.clear(f);
        self.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);
        let key = s
            .reserve_gc_local(f)
            .initialize(result.load(s, f).require_non_null(f), f);
        result.clear(f);
        Ok(key)
    }

    /// The caller has checked the opening quote. A miss leaves the cursor
    /// there so the full string parser validates escapes and error cases.
    fn emit_json_match_plain_key(
        &mut self,
        cursor: &JsonCursor<'_>,
        key: &GcLocal<StringValue>,
        fallback: ControlTarget,
        f: &mut Function,
    ) {
        let s = self.runtime_schema();
        let units = s.reserve_gc_local(f).initialize(
            s.field(StringValueSchema::CODE_UNITS)
                .read(key, s, f)
                .reference(),
            f,
        );
        let start = s.reserve_i32_local(f);
        cursor.at.load(f);
        f.instruction(&Instruction::I32Const(1));
        f.instruction(&Instruction::I32Add);
        start.store(f);
        let length = s.reserve_i32_local(f);
        s.array_type::<CodeUnitArray>().length(&units, s, f);
        length.store(f);
        // Require space for the closing quote before calculating its position.
        length.load(f);
        cursor.end.load(f);
        start.load(f);
        f.instruction(&Instruction::I32Sub);
        f.instruction(&Instruction::I32GeU);
        self.emit_branch_if_to_target(fallback, f);
        let end = s.reserve_i32_local(f);
        start.load(f);
        length.load(f);
        f.instruction(&Instruction::I32Add);
        end.store(f);
        let actual = s.reserve_i32_local(f);
        s.array_type::<CodeUnitArray>()
            .read(&cursor.units, end, s, f)
            .store(actual, f);
        actual.load(f);
        f.instruction(&Instruction::I32Const(34));
        f.instruction(&Instruction::I32Ne);
        self.emit_branch_if_to_target(fallback, f);
        let offset = s.reserve_i32_local(f);
        let input = s.reserve_i32_local(f);
        offset.set_constant(0, f);
        let done = self.open_frame(ControlFrameKind::Block, f);
        let next = self.open_frame(ControlFrameKind::Loop, f);
        offset.load(f);
        length.load(f);
        f.instruction(&Instruction::I32GeU);
        self.emit_branch_if_to_target(done, f);
        start.load(f);
        offset.load(f);
        f.instruction(&Instruction::I32Add);
        input.store(f);
        s.array_type::<CodeUnitArray>()
            .read(&cursor.units, input, s, f)
            .store(actual, f);
        // A shape key itself can contain a decoded escape. An equal raw
        // control unit, quote, or backslash is still not a plain key token.
        emit_json_string_run_stop(actual, f);
        s.array_type::<CodeUnitArray>().read(&units, offset, s, f);
        actual.load(f);
        f.instruction(&Instruction::I32Ne);
        f.instruction(&Instruction::I32Or);
        self.emit_branch_if_to_target(fallback, f);
        self.emit_json_next_key_index(offset, f);
        self.emit_branch_to_target(next, f);
        self.pop_control(ControlFrameKind::Loop);
        f.instruction(&Instruction::End);
        self.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);
        end.load(f);
        f.instruction(&Instruction::I32Const(1));
        f.instruction(&Instruction::I32Add);
        cursor.at.store(f);
        for local in [input, offset, actual, end, length, start] {
            s.release_i32_local(local, f);
        }
        units.clear(f);
    }

    pub(super) fn emit_json_next_key_index(&self, index: I32Local, f: &mut Function) {
        index.load(f);
        f.instruction(&Instruction::I32Const(1));
        f.instruction(&Instruction::I32Add);
        index.store(f);
    }
}
