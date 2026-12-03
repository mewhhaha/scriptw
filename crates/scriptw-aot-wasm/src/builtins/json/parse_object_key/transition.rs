//! Follow the canonical shape while scanning a compact JSON object.
use super::*;

impl FunctionBuilder<'_> {
    /// Follow the next default-data transition without allocating a key string.
    /// Each child extends its parent by one unique non-index key. A mismatch
    /// leaves the raw token untouched, including escapes and duplicate keys.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn emit_json_match_transition_key(
        &mut self,
        cursor: &JsonCursor<'_>,
        scratch: &JsonParseObjectScratch,
        ordinal: I32Local,
        result: &GcLocal<StringValue, Nullable>,
        ready: ControlTarget,
        fallback: ControlTarget,
        f: &mut Function,
    ) {
        let s = self.runtime_schema();
        ordinal.load(f);
        f.instruction(&Instruction::I32Eqz);
        self.open_frame(ControlFrameKind::If, f);
        let empty = s
            .reserve_gc_local(f)
            .initialize(s.empty_compact_storage(f), f);
        scratch.prefix_shape.replace(
            s.field(ArrayCompactDataStorageSchema::SHAPE)
                .read(&empty, s, f)
                .reference()
                .nullable(),
            f,
        );
        empty.clear(f);
        f.instruction(&Instruction::Else);
        scratch.prefix_shape.load(s, f).is_null(f);
        self.emit_branch_if_to_target(fallback, f);
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);
        let prefix = s
            .reserve_gc_local(f)
            .initialize(scratch.prefix_shape.load(s, f).require_non_null(f), f);
        let children = s.reserve_gc_local(f).initialize(
            s.field(CompactDataShapeSchema::TRANSITIONS)
                .read(&prefix, s, f)
                .reference(),
            f,
        );
        prefix.clear(f);
        children.load(s, f).is_null(f);
        self.emit_branch_if_to_target(fallback, f);
        let table = s
            .reserve_gc_local(f)
            .initialize(children.load(s, f).require_non_null(f), f);
        children.clear(f);
        let index = s.reserve_i32_local(f);
        index.set_constant(0, f);
        let next = self.open_frame(ControlFrameKind::Loop, f);
        index.load(f);
        s.array_type::<CompactShapeTable>().length(&table, s, f);
        f.instruction(&Instruction::I32GeU);
        self.emit_branch_if_to_target(fallback, f);
        let slot = s.reserve_gc_local(f).initialize(
            s.array_type::<CompactShapeTable>()
                .read(&table, index, s, f)
                .reference(),
            f,
        );
        slot.load(s, f).is_null(f);
        self.emit_branch_if_to_target(fallback, f);
        let child = s
            .reserve_gc_local(f)
            .initialize(slot.load(s, f).require_non_null(f), f);
        slot.clear(f);
        let keys = s.reserve_gc_local(f).initialize(
            s.field(CompactDataShapeSchema::KEYS)
                .read(&child, s, f)
                .reference(),
            f,
        );
        let key = s.reserve_gc_local(f).initialize(
            s.array_type::<CompactShapeKeys>()
                .read(&keys, ordinal, s, f)
                .reference(),
            f,
        );
        keys.clear(f);
        let mismatch = self.open_frame(ControlFrameKind::Block, f);
        self.emit_json_match_plain_key(cursor, &key, mismatch, f);
        result.replace(key.load(s, f).nullable(), f);
        scratch.prefix_shape.replace(child.load(s, f).nullable(), f);
        self.emit_branch_to_target(ready, f);
        self.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);
        key.clear(f);
        child.clear(f);
        self.emit_json_next_key_index(index, f);
        self.emit_branch_to_target(next, f);
        self.pop_control(ControlFrameKind::Loop);
        f.instruction(&Instruction::End);
        s.release_i32_local(index, f);
        table.clear(f);
    }
}
