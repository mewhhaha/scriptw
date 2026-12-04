use super::super::super::key_cache::JsonKeyFragment;
use super::*;

impl BoundedOutput {
    /// Each descriptor locates the padded words of one already quoted key
    /// and gives its exact UTF-16 length, including the following colon.
    pub(super) fn cached_key(
        &self,
        b: &mut FunctionBuilder<'_>,
        cache: &GcLocal<CompactScalarArray, Nullable>,
        index: I32Local,
        miss: ControlTarget,
        f: &mut Function,
    ) {
        let s = b.runtime_schema();
        let words = s
            .reserve_gc_local(f)
            .initialize(cache.non_null_or_branch(b.local_branch_label(miss), f), f);
        let table = s.array_type::<CompactScalarArray>();
        let fragment = JsonKeyFragment::read(&words, index, s, f);
        let source = fragment.start();
        let end = s.reserve_i32_local(f);
        self.offset.load(f);
        fragment.length().load(f);
        f.instruction(&Instruction::I32Add);
        end.store(f);
        // A final whole-word store may initialize up to three spare units.
        // Subsequent members overwrite them; publication ends at the exact
        // offset. Near the end of the lease the scalar quoter checks each unit.
        end.load(f);
        f.instruction(&Instruction::I32Const(3));
        f.instruction(&Instruction::I32Add);
        self.limit.load(f);
        f.instruction(&Instruction::I32GtU);
        b.emit_branch_if_to_target(miss, f);

        let copy_word = |f: &mut Function| {
            self.address(self.offset, f);
            table.read(&words, source, s, f);
            f.instruction(&Instruction::I64Store(Self::halfword()));
            self.offset.load(f);
            f.instruction(&Instruction::I32Const(4));
            f.instruction(&Instruction::I32Add);
            self.offset.store(f);
            FunctionBuilder::emit_json_advance_member(source, f);
        };
        let done = b.open_frame(ControlFrameKind::Block, f);
        // The common one- and two-word keys need no loop entry.
        for _ in 0..2 {
            copy_word(f);
            self.offset.load(f);
            end.load(f);
            f.instruction(&Instruction::I32GeU);
            b.emit_branch_if_to_target(done, f);
        }
        let next = b.open_frame(ControlFrameKind::Loop, f);
        copy_word(f);
        self.offset.load(f);
        end.load(f);
        f.instruction(&Instruction::I32LtU);
        b.emit_branch_if_to_target(next, f);
        b.pop_control(ControlFrameKind::Loop);
        f.instruction(&Instruction::End);
        b.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);
        end.load(f);
        self.offset.store(f);
        s.release_i32_local(end, f);
        fragment.clear(s, f);
        words.clear(f);
    }
}
