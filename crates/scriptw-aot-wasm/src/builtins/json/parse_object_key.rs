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
        scratch: Option<&JsonParseObjectScratch>,
        frame: &GcLocal<JsonParseFrame>,
        realm: &GcLocal<RealmRecord>,
        f: &mut Function,
    ) -> Result<GcLocal<StringValue>, EmitError> {
        let s = self.runtime_schema();
        let Some(scratch) = scratch else {
            let message = RuntimeErrorMessage::INVALID_JSON_PARSE_TEXT;
            cursor.expect_unit(first, 34, realm, message, self, f)?;
            return self.emit_json_parse_string_contents(cursor, realm, message, f);
        };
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
        let transitions = self.open_frame(ControlFrameKind::Block, f);
        scratch.previous_shape.load(s, f).is_null(f);
        self.emit_branch_if_to_target(transitions, f);
        let changed = self.open_frame(ControlFrameKind::Block, f);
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
        self.emit_branch_if_to_target(changed, f);
        let key = s.reserve_gc_local(f).initialize(
            s.array_type::<CompactShapeKeys>()
                .read(&keys, ordinal, s, f)
                .reference(),
            f,
        );
        keys.clear(f);
        self.emit_json_match_plain_key(cursor, &key, changed, f);
        result.replace(key.load(s, f).nullable(), f);
        key.clear(f);
        self.emit_branch_to_target(ready, f);
        self.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);
        // If the very first key changed, we can still follow transitions
        // from the empty shape. Later mismatches have no proven prefix.
        ordinal.load(f);
        self.emit_branch_if_to_target(fallback, f);
        scratch.previous_shape.set_null(s, f);
        self.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);
        self.emit_json_match_transition_key(cursor, scratch, ordinal, &result, ready, fallback, f);
        s.release_i32_local(ordinal, f);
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
    pub(super) fn emit_json_match_plain_key(
        &mut self,
        cursor: &JsonCursor<'_>,
        key: &GcLocal<StringValue>,
        fallback: ControlTarget,
        f: &mut Function,
    ) {
        let s = self.runtime_schema();
        let start = s.reserve_i32_local(f);
        cursor.at.load(f);
        f.instruction(&Instruction::I32Const(1));
        f.instruction(&Instruction::I32Add);
        start.store(f);
        let length = s.reserve_i32_local(f);
        self.emit_string_length_i32(key, f);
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
        cursor.read_at(end, s, f);
        actual.store(f);
        actual.load(f);
        f.instruction(&Instruction::I32Const(34));
        f.instruction(&Instruction::I32Ne);
        self.emit_branch_if_to_target(fallback, f);

        let offset = s.reserve_i32_local(f);
        let input = s.reserve_i32_local(f);
        let key_offset = s.reserve_i32_local(f);
        let key_index = s.reserve_i32_local(f);

        // Hot fast path: Latin-1 JSON input against a Latin-1 shape key.
        cursor.bytes.load(s, f).is_null(f);
        f.instruction(&Instruction::I32Eqz);
        self.emit_string_is_latin1_i32(key, f);
        f.instruction(&Instruction::I32And);
        self.open_frame(ControlFrameKind::If, f);
        {
            let l = s
                .reserve_gc_local(f)
                .initialize(key.load(s, f).cast_subtype::<Latin1String>(s, f), f);
            let key_bytes = s.reserve_gc_local(f).initialize(
                s.field(Latin1StringSchema::BYTES)
                    .read(&l, s, f)
                    .reference(),
                f,
            );
            s.field(Latin1StringSchema::OFFSET)
                .read(&l, s, f)
                .store(key_offset, f);
            l.clear(f);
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
            s.array_type::<ByteArray>()
                .read(&cursor.bytes, input, s, f)
                .store(actual, f);
            emit_json_string_run_stop(actual, f);
            key_offset.load(f);
            offset.load(f);
            f.instruction(&Instruction::I32Add);
            key_index.store(f);
            s.array_type::<ByteArray>()
                .read(&key_bytes, key_index, s, f);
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
            key_bytes.clear(f);
        }
        f.instruction(&Instruction::Else);
        {
            // General path covering UTF-16 input and/or UTF-16 shape key.
            self.emit_string_is_latin1_i32(key, f);
            self.open_frame(ControlFrameKind::If, f);
            {
                let l = s
                    .reserve_gc_local(f)
                    .initialize(key.load(s, f).cast_subtype::<Latin1String>(s, f), f);
                let key_bytes = s.reserve_gc_local(f).initialize(
                    s.field(Latin1StringSchema::BYTES)
                        .read(&l, s, f)
                        .reference(),
                    f,
                );
                s.field(Latin1StringSchema::OFFSET)
                    .read(&l, s, f)
                    .store(key_offset, f);
                l.clear(f);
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
                cursor.read_at(input, s, f);
                actual.store(f);
                emit_json_string_run_stop(actual, f);
                key_offset.load(f);
                offset.load(f);
                f.instruction(&Instruction::I32Add);
                key_index.store(f);
                s.array_type::<ByteArray>()
                    .read(&key_bytes, key_index, s, f);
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
                key_bytes.clear(f);
            }
            f.instruction(&Instruction::Else);
            {
                let u = s
                    .reserve_gc_local(f)
                    .initialize(key.load(s, f).cast_subtype::<Utf16String>(s, f), f);
                let key_units = s.reserve_gc_local(f).initialize(
                    s.field(Utf16StringSchema::UNITS).read(&u, s, f).reference(),
                    f,
                );
                s.field(Utf16StringSchema::OFFSET)
                    .read(&u, s, f)
                    .store(key_offset, f);
                u.clear(f);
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
                cursor.read_at(input, s, f);
                actual.store(f);
                // A shape key itself can contain a decoded escape. An equal raw
                // control unit, quote, or backslash is still not a plain key token.
                emit_json_string_run_stop(actual, f);
                key_offset.load(f);
                offset.load(f);
                f.instruction(&Instruction::I32Add);
                key_index.store(f);
                s.array_type::<CodeUnitArray>()
                    .read(&key_units, key_index, s, f);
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
                key_units.clear(f);
            }
            self.pop_control(ControlFrameKind::If);
            f.instruction(&Instruction::End);
        }
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);

        end.load(f);
        f.instruction(&Instruction::I32Const(1));
        f.instruction(&Instruction::I32Add);
        cursor.at.store(f);
        for local in [
            key_index, key_offset, input, offset, actual, end, length, start,
        ] {
            s.release_i32_local(local, f);
        }
    }

    pub(super) fn emit_json_next_key_index(&self, index: I32Local, f: &mut Function) {
        index.load(f);
        f.instruction(&Instruction::I32Const(1));
        f.instruction(&Instruction::I32Add);
        index.store(f);
    }
}
