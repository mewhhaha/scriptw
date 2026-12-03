use super::*;

impl BoundedOutput {
    pub(super) fn replay(
        &self,
        b: &mut FunctionBuilder<'_>,
        source: I32Local,
        length: I32Local,
        decline: ControlTarget,
        f: &mut Function,
    ) {
        let s = b.runtime_schema();
        self.offset.load(f);
        length.load(f);
        f.instruction(&Instruction::I32Add);
        self.unit.store(f);
        self.unit.load(f);
        self.limit.load(f);
        f.instruction(&Instruction::I32GtU);
        b.emit_branch_if_to_target(decline, f);
        let from = s.reserve_i32_local(f);
        let to = s.reserve_i32_local(f);
        self.address(source, f);
        from.store(f);
        self.address(self.offset, f);
        to.store(f);
        let bytes = s.reserve_i32_local(f);
        length.load(f);
        f.instruction(&Instruction::I32Const(1));
        f.instruction(&Instruction::I32Shl);
        bytes.store(f);
        let at = s.reserve_i32_local(f);
        at.set_constant(0, f);
        let copy_at = |wide: bool, f: &mut Function| {
            to.load(f);
            at.load(f);
            f.instruction(&Instruction::I32Add);
            from.load(f);
            at.load(f);
            f.instruction(&Instruction::I32Add);
            if wide {
                f.instruction(&Instruction::I64Load(Self::halfword()));
                f.instruction(&Instruction::I64Store(Self::halfword()));
            } else {
                f.instruction(&Instruction::I32Load(Self::halfword()));
                f.instruction(&Instruction::I32Store(Self::halfword()));
            }
        };
        let done = b.open_frame(ControlFrameKind::Block, f);
        bytes.load(f);
        f.instruction(&Instruction::I32Const(256));
        f.instruction(&Instruction::I32GtU);
        b.open_frame(ControlFrameKind::If, f);
        to.load(f);
        from.load(f);
        bytes.load(f);
        f.instruction(&Instruction::MemoryCopy {
            src_mem: 0,
            dst_mem: 0,
        });
        b.emit_branch_to_target(done, f);
        b.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);

        // A completed object or array includes both delimiters (>=4 bytes).
        // Source and destination are disjoint. The last load/store may overlap
        // the previous word within each span but never crosses either end.
        bytes.load(f);
        f.instruction(&Instruction::I32Const(8));
        f.instruction(&Instruction::I32LtU);
        b.open_frame(ControlFrameKind::If, f);
        copy_at(false, f);
        bytes.load(f);
        f.instruction(&Instruction::I32Const(4));
        f.instruction(&Instruction::I32Sub);
        at.store(f);
        copy_at(false, f);
        b.emit_branch_to_target(done, f);
        b.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);

        let last = s.reserve_i32_local(f);
        bytes.load(f);
        f.instruction(&Instruction::I32Const(8));
        f.instruction(&Instruction::I32Sub);
        last.store(f);
        let tail = b.open_frame(ControlFrameKind::Block, f);
        let next = b.open_frame(ControlFrameKind::Loop, f);
        at.load(f);
        last.load(f);
        f.instruction(&Instruction::I32GeU);
        b.emit_branch_if_to_target(tail, f);
        copy_at(true, f);
        at.load(f);
        f.instruction(&Instruction::I32Const(8));
        f.instruction(&Instruction::I32Add);
        at.store(f);
        b.emit_branch_to_target(next, f);
        b.pop_control(ControlFrameKind::Loop);
        f.instruction(&Instruction::End);
        b.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);
        last.load(f);
        at.store(f);
        copy_at(true, f);
        b.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);
        self.unit.load(f);
        self.offset.store(f);
        for local in [from, to, bytes, at, last] {
            s.release_i32_local(local, f);
        }
    }
}
