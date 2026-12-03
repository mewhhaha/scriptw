use super::*;

impl BoundedOutput {
    pub(super) fn publish(
        &self,
        b: &mut FunctionBuilder<'_>,
        result: &ValueLocals,
        f: &mut Function,
    ) {
        let s = b.runtime_schema();
        let text = StringConstruction::allocate(s, s.reserve_gc_local(f), self.offset, f);
        let i = s.reserve_i32_local(f);
        i.set_constant(0, f);
        let grouped = s.reserve_i32_local(f);
        self.offset.load(f);
        f.instruction(&Instruction::I32Const(-4));
        f.instruction(&Instruction::I32And);
        grouped.store(f);
        let word = s.reserve_i64_local(f);
        let done = b.open_frame(ControlFrameKind::Block, f);
        grouped.load(f);
        f.instruction(&Instruction::I32Eqz);
        b.emit_branch_if_to_target(done, f);
        let next = b.open_frame(ControlFrameKind::Loop, f);
        // Wasm linear memory is little-endian. One load checks the entire
        // four-unit source span before populating the exact GC backing.
        self.address(i, f);
        f.instruction(&Instruction::I64Load(Self::halfword()));
        word.store(f);
        for lane in 0..4 {
            word.load(f);
            if lane != 0 {
                f.instruction(&Instruction::I64Const(16 * lane));
                f.instruction(&Instruction::I64ShrU);
            }
            // The GC element is packed i16 and discards higher bits.
            f.instruction(&Instruction::I32WrapI64);
            self.unit.store(f);
            text.write(i, self.unit, s, f);
            FunctionBuilder::emit_json_advance_member(i, f);
        }
        i.load(f);
        grouped.load(f);
        f.instruction(&Instruction::I32LtU);
        b.emit_branch_if_to_target(next, f);
        b.pop_control(ControlFrameKind::Loop);
        f.instruction(&Instruction::End);
        b.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);
        let done = b.open_frame(ControlFrameKind::Block, f);
        let next = b.open_frame(ControlFrameKind::Loop, f);
        i.load(f);
        self.offset.load(f);
        f.instruction(&Instruction::I32Eq);
        b.emit_branch_if_to_target(done, f);
        self.address(i, f);
        f.instruction(&Instruction::I32Load16U(Self::halfword()));
        self.unit.store(f);
        text.write(i, self.unit, s, f);
        FunctionBuilder::emit_json_advance_member(i, f);
        b.emit_branch_to_target(next, f);
        b.pop_control(ControlFrameKind::Loop);
        f.instruction(&Instruction::End);
        b.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);
        let value = s.reserve_gc_local(f).initialize(text.publish(s, f), f);
        result.set_reference(&value, s, f);
        value.clear(f);
        s.release_i64_local(word, f);
        s.release_i32_local(grouped, f);
        s.release_i32_local(i, f);
    }
}
