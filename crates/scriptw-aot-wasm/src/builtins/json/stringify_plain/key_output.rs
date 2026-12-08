//! Append a cached member prefix to an unpublished Latin-1 or UTF-16 output.
use super::key_cache::JsonKeyFragment;
use super::*;

pub(super) enum KeyOutput<'a> {
    Exact(&'a StringConstruction),
    ExactLatin1(&'a Latin1StringConstruction),
    Growable(&'a StringAccumulatorCursor),
}

impl KeyOutput<'_> {
    /// The caller reserves at least two more units than the fragment: the
    /// exact path always has a value and a delimiter left to write. A final
    /// partial word may initialize those two units, which the caller overwrites.
    pub(super) fn write(
        &self,
        b: &mut FunctionBuilder<'_>,
        cache: &GcLocal<CompactScalarArray>,
        fragment: &JsonKeyFragment,
        offset: I32Local,
        f: &mut Function,
    ) {
        let s = b.runtime_schema();
        let end = s.reserve_i32_local(f);
        offset.load(f);
        fragment.length().load(f);
        f.instruction(&Instruction::I32Add);
        end.store(f);
        let word = s.reserve_i64_local(f);
        let unit = s.reserve_i32_local(f);
        let source = fragment.start();

        let emit_loop =
            |b: &mut FunctionBuilder<'_>,
             f: &mut Function,
             emit_one: &dyn Fn(I32Local, I32Local, &RuntimeSchema, &mut Function)| {
                let done = b.open_frame(ControlFrameKind::Block, f);
                let next = b.open_frame(ControlFrameKind::Loop, f);
                s.array_type::<CompactScalarArray>()
                    .read(cache, source, s, f)
                    .store_i64(word, f);
                for lane in 0..4 {
                    if lane == 3 {
                        // Three stores are safe even with a single unit remaining.
                        offset.load(f);
                        end.load(f);
                        f.instruction(&Instruction::I32GeU);
                        b.emit_branch_if_to_target(done, f);
                    }
                    word.load(f);
                    if lane != 0 {
                        f.instruction(&Instruction::I64Const(16 * lane));
                        f.instruction(&Instruction::I64ShrU);
                    }
                    f.instruction(&Instruction::I32WrapI64);
                    unit.store(f);
                    emit_one(offset, unit, s, f);
                }
                FunctionBuilder::emit_json_advance_member(source, f);
                offset.load(f);
                end.load(f);
                f.instruction(&Instruction::I32LtU);
                b.emit_branch_if_to_target(next, f);
                b.pop_control(ControlFrameKind::Loop);
                f.instruction(&Instruction::End);
                b.pop_control(ControlFrameKind::Block);
                f.instruction(&Instruction::End);
            };

        match self {
            Self::Exact(text) => emit_loop(b, f, &|offset, unit, s, f| {
                text.write(offset, unit, s, f);
                FunctionBuilder::emit_json_advance_member(offset, f);
            }),
            Self::ExactLatin1(text) => emit_loop(b, f, &|offset, unit, s, f| {
                text.write(offset, unit, s, f);
                FunctionBuilder::emit_json_advance_member(offset, f);
            }),
            Self::Growable(cursor) => {
                // Stay in Latin-1 mode when both the cached keys and cursor are
                // Latin-1; otherwise widen once up front and emit UTF-16 directly.
                s.array_type::<CompactScalarArray>()
                    .read(cache, GcIndex::Constant(0), s, f);
                f.instruction(&Instruction::I32WrapI64);
                f.instruction(&Instruction::I32Const(31));
                f.instruction(&Instruction::I32ShrU);
                cursor.is_latin1_i32(s, f);
                f.instruction(&Instruction::I32And);
                b.open_frame(ControlFrameKind::If, f);
                emit_loop(b, f, &|_offset, unit, s, f| {
                    cursor.push_latin1_unchecked(unit, s, f);
                });
                f.instruction(&Instruction::Else);
                cursor.widen_to_utf16(b.runtime_helper_base, s, f);
                emit_loop(b, f, &|_offset, unit, s, f| {
                    cursor.push_utf16_unchecked(unit, s, f);
                });
                b.pop_control(ControlFrameKind::If);
                f.instruction(&Instruction::End);
            }
        }

        end.load(f);
        offset.store(f);
        s.release_i32_local(unit, f);
        s.release_i64_local(word, f);
        s.release_i32_local(end, f);
    }
}
