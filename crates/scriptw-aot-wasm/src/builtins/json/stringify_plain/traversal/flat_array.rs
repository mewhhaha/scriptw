use super::*;

impl FunctionBuilder<'_> {
    /// Short packed leaf arrays can finish under the live cursor without
    /// saving a continuation. Capture has already proved toJSON absent.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn emit_json_flat_value_array_or_branch(
        &mut self,
        candidate: &JsonContainerSnapshot,
        owner: &GcLocal<StringAccumulator>,
        output: &StringAccumulatorCursor,
        compact: ControlTarget,
        descend: ControlTarget,
        overflow: crate::LabelDepth,
        f: &mut Function,
    ) -> Result<(), EmitError> {
        let s = self.runtime_schema();
        candidate.shape.load(s, f).is_null(f);
        f.instruction(&Instruction::I32Eqz);
        self.emit_branch_if_to_target(compact, f);

        let done = self.open_frame(ControlFrameKind::Block, f);
        candidate.extent.load(f);
        f.instruction(&Instruction::I32Eqz);
        self.open_frame(ControlFrameKind::If, f);
        output.push_literal(owner, "[]", overflow, s, f);
        self.emit_branch_to_target(done, f);
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);
        candidate.extent.load(f);
        f.instruction(&Instruction::I32Const(4));
        f.instruction(&Instruction::I32GtU);
        self.emit_branch_if_to_target(descend, f);
        let values = s.reserve_gc_local(f).initialize(
            candidate
                .array_values
                .non_null_or_branch(self.local_branch_label(descend), f),
            f,
        );
        candidate.extent.load(f);
        s.array_type::<PackedValueTable>().length(&values, s, f);
        f.instruction(&Instruction::I32GtU);
        self.emit_branch_if_to_target(descend, f);

        // A missing or observable element restarts only this array. Until
        // then the primitive writer cannot invoke JavaScript, and truncating
        // the cursor restores the parent's already-written member prefix.
        let slot = s.reserve_i32_local(f);
        let mark = s.reserve_i32_local(f);
        output.length().load(f);
        mark.store(f);
        let retry = self.open_frame(ControlFrameKind::Block, f);
        let retry_label = self.local_branch_label(retry);
        let value = s.reserve_value_local(f);
        slot.set_constant(0, f);
        output.push_literal(owner, "[", retry_label, s, f);
        let next = self.open_frame(ControlFrameKind::Loop, f);
        self.emit_json_array_separator(slot, owner, output, retry_label, f);
        let element = s.reserve_gc_local(f).initialize(
            s.array_type::<PackedValueTable>()
                .read(&values, slot, s, f)
                .reference()
                .non_null_or_branch(self.local_branch_label(retry), f),
            f,
        );
        s.struct_type::<StoredValue>()
            .read_into(&element, &value, s, f);
        element.clear(f);
        self.emit_json_serializable_primitive_i32(&value, f);
        f.instruction(&Instruction::I32Eqz);
        self.emit_branch_if_to_target(retry, f);
        self.emit_json_serialize_primitive_into_cursor(&value, owner, output, retry_label, f)?;
        Self::emit_json_next_i32(slot, slot, f);
        slot.load(f);
        candidate.extent.load(f);
        f.instruction(&Instruction::I32LtU);
        self.emit_branch_if_to_target(next, f);
        self.pop_control(ControlFrameKind::Loop);
        f.instruction(&Instruction::End);
        output.push_literal(owner, "]", retry_label, s, f);
        self.emit_branch_to_target(done, f);
        self.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);
        output.truncate(mark, f);
        self.emit_branch_to_target(descend, f);
        s.release_i32_local(mark, f);
        value.clear(f);
        s.release_i32_local(slot, f);
        values.clear(f);
        self.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);
        Ok(())
    }
}
