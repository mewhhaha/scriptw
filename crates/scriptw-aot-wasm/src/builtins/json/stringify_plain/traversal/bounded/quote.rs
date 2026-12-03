//! Append a bounded JSON string to the reserved private UTF-16 scratch.
use super::*;

impl BoundedOutput {
    pub(super) fn quote(
        &self,
        b: &mut FunctionBuilder<'_>,
        string: &GcLocal<StringValue>,
        trailing: i32,
        decline: ControlTarget,
        f: &mut Function,
    ) {
        let s = b.runtime_schema();
        let units = s.reserve_gc_local(f).initialize(
            s.field(StringValueSchema::CODE_UNITS)
                .read(string, s, f)
                .reference(),
            f,
        );
        let length = s.reserve_i32_local(f);
        s.array_type::<CodeUnitArray>().length(&units, s, f);
        length.store(f);
        // A key reserves one unit for its following colon.
        let limit = s.reserve_i32_local(f);
        self.limit.load(f);
        if trailing != 0 {
            f.instruction(&Instruction::I32Const(trailing));
            f.instruction(&Instruction::I32Sub);
        }
        limit.store(f);
        let end = s.reserve_i32_local(f);
        self.offset.load(f);
        length.load(f);
        f.instruction(&Instruction::I32Add);
        f.instruction(&Instruction::I32Const(2));
        f.instruction(&Instruction::I32Add);
        end.store(f);
        end.load(f);
        limit.load(f);
        f.instruction(&Instruction::I32GtU);
        b.emit_branch_if_to_target(decline, f);
        // The entire unescaped span and both quotes fit. Each escape below
        // separately proves space for its one additional backslash.
        let complete = b.open_frame(ControlFrameKind::Block, f);
        self.quote_short(b, &units, length, end, trailing, complete, f);
        self.literal(b"\"", f);
        let i = s.reserve_i32_local(f);
        i.set_constant(0, f);
        self.plain_groups(b, &units, length, i, f);
        let done = b.open_frame(ControlFrameKind::Block, f);
        length.load(f);
        i.load(f);
        f.instruction(&Instruction::I32Eq);
        b.emit_branch_if_to_target(done, f);
        let next = b.open_frame(ControlFrameKind::Loop, f);
        // Common lowercase letters and BMP text need one range check.
        let clean = b.open_frame(ControlFrameKind::Block, f);
        s.array_type::<CodeUnitArray>()
            .read(&units, i, s, f)
            .store(self.unit, f);
        self.unit.load(f);
        f.instruction(&Instruction::I32Const(0x5d));
        f.instruction(&Instruction::I32Sub);
        f.instruction(&Instruction::I32Const(0xd800 - 0x5d));
        f.instruction(&Instruction::I32LtU);
        b.emit_branch_if_to_target(clean, f);
        self.unit.load(f);
        f.instruction(&Instruction::I32Const(32));
        f.instruction(&Instruction::I32LtU);
        self.unit.load(f);
        f.instruction(&Instruction::I32Const(0xd800));
        f.instruction(&Instruction::I32Sub);
        f.instruction(&Instruction::I32Const(0x800));
        f.instruction(&Instruction::I32LtU);
        f.instruction(&Instruction::I32Or);
        b.emit_branch_if_to_target(decline, f);
        self.unit.load(f);
        f.instruction(&Instruction::I32Const(34));
        f.instruction(&Instruction::I32Ne);
        self.unit.load(f);
        f.instruction(&Instruction::I32Const(92));
        f.instruction(&Instruction::I32Ne);
        f.instruction(&Instruction::I32And);
        b.emit_branch_if_to_target(clean, f);
        end.load(f);
        limit.load(f);
        f.instruction(&Instruction::I32Eq);
        b.emit_branch_if_to_target(decline, f);
        FunctionBuilder::emit_json_advance_member(end, f);
        self.address(self.offset, f);
        f.instruction(&Instruction::I32Const(92));
        f.instruction(&Instruction::I32Store16(Self::halfword()));
        FunctionBuilder::emit_json_advance_member(self.offset, f);
        b.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);
        self.address(self.offset, f);
        self.unit.load(f);
        f.instruction(&Instruction::I32Store16(Self::halfword()));
        FunctionBuilder::emit_json_advance_member(self.offset, f);
        FunctionBuilder::emit_json_advance_member(i, f);
        i.load(f);
        length.load(f);
        f.instruction(&Instruction::I32LtU);
        b.emit_branch_if_to_target(next, f);
        b.pop_control(ControlFrameKind::Loop);
        f.instruction(&Instruction::End);
        b.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);
        if trailing == 0 {
            self.literal(b"\"", f);
        } else {
            // The reservation covers both the closing quote and the colon.
            self.address(self.offset, f);
            f.instruction(&Instruction::I32Const(34 | (58 << 16)));
            f.instruction(&Instruction::I32Store(Self::halfword()));
            end.load(f);
            f.instruction(&Instruction::I32Const(1));
            f.instruction(&Instruction::I32Add);
            self.offset.store(f);
        }
        b.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);
        units.clear(f);
        for l in [limit, length, end, i] {
            s.release_i32_local(l, f);
        }
    }

    /// Write groups of four plain units with one memory store. When a group
    /// contains an escape, the scalar loop resumes at that group’s first unit.
    fn plain_groups(
        &self,
        b: &mut FunctionBuilder<'_>,
        units: &GcLocal<CodeUnitArray>,
        length: I32Local,
        index: I32Local,
        f: &mut Function,
    ) {
        let s = b.runtime_schema();
        let done = b.open_frame(ControlFrameKind::Block, f);
        let limit = s.reserve_i32_local(f);
        length.load(f);
        f.instruction(&Instruction::I32Const(-4));
        f.instruction(&Instruction::I32And);
        limit.store(f);
        limit.load(f);
        f.instruction(&Instruction::I32Eqz);
        b.emit_branch_if_to_target(done, f);
        let word = s.reserve_i64_local(f);
        let next = b.open_frame(ControlFrameKind::Loop, f);
        for lane in 0..4 {
            index.load(f);
            if lane != 0 {
                f.instruction(&Instruction::I32Const(lane));
                f.instruction(&Instruction::I32Add);
            }
            self.unit.store(f);
            s.array_type::<CodeUnitArray>().read(units, self.unit, s, f);
            f.instruction(&Instruction::I64ExtendI32U);
            if lane != 0 {
                f.instruction(&Instruction::I64Const(16 * i64::from(lane)));
                f.instruction(&Instruction::I64Shl);
                f.instruction(&Instruction::I64Or);
            }
        }
        word.store(f);
        // Reject high-bit lanes and units below U+0020. For a lower-half
        // lane, subtracting one after XOR tests whether it equals an escape.
        // An inter-lane borrow already implies the preceding lane failed.
        const ONES: i64 = 0x0001_0001_0001_0001;
        word.load(f);
        word.load(f);
        f.instruction(&Instruction::I64Const(0x20 * ONES));
        f.instruction(&Instruction::I64Sub);
        f.instruction(&Instruction::I64Or);
        for escaped in [34, 92] {
            word.load(f);
            f.instruction(&Instruction::I64Const(escaped * ONES));
            f.instruction(&Instruction::I64Xor);
            f.instruction(&Instruction::I64Const(ONES));
            f.instruction(&Instruction::I64Sub);
            f.instruction(&Instruction::I64Or);
        }
        f.instruction(&Instruction::I64Const(0x8000_8000_8000_8000u64 as i64));
        f.instruction(&Instruction::I64And);
        f.instruction(&Instruction::I64Const(0));
        f.instruction(&Instruction::I64Ne);
        b.emit_branch_if_to_target(done, f);
        self.address(self.offset, f);
        word.load(f);
        f.instruction(&Instruction::I64Store(Self::halfword()));
        for cursor in [index, self.offset] {
            cursor.load(f);
            f.instruction(&Instruction::I32Const(4));
            f.instruction(&Instruction::I32Add);
            cursor.store(f);
        }
        index.load(f);
        limit.load(f);
        f.instruction(&Instruction::I32LtU);
        b.emit_branch_if_to_target(next, f);
        b.pop_control(ControlFrameKind::Loop);
        f.instruction(&Instruction::End);
        b.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);
        s.release_i64_local(word, f);
        s.release_i32_local(limit, f);
    }

    /// Two clean UTF-16 units and their quotes fit in one packed store.
    #[allow(clippy::too_many_arguments)]
    fn quote_short(
        &self,
        b: &mut FunctionBuilder<'_>,
        units: &GcLocal<CodeUnitArray>,
        length: I32Local,
        end: I32Local,
        trailing: i32,
        complete: ControlTarget,
        f: &mut Function,
    ) {
        let s = b.runtime_schema();
        let other = b.open_frame(ControlFrameKind::Block, f);
        length.load(f);
        f.instruction(&Instruction::I32Const(2));
        f.instruction(&Instruction::I32Ne);
        b.emit_branch_if_to_target(other, f);
        self.address(self.offset, f);
        // Emit both quotes and their two UTF-16 units with one packed write.
        f.instruction(&Instruction::I64Const(0x0022_0000_0000_0022));
        for i in [0, 1] {
            s.array_type::<CodeUnitArray>()
                .read(units, GcIndex::Constant(i), s, f)
                .store(self.unit, f);
            // ['0', U+D7FF] contains neither controls, quotes nor surrogates.
            self.unit.load(f);
            f.instruction(&Instruction::I32Const(48));
            f.instruction(&Instruction::I32Sub);
            f.instruction(&Instruction::I32Const(0xd800 - 48));
            f.instruction(&Instruction::I32GeU);
            self.unit.load(f);
            f.instruction(&Instruction::I32Const(92));
            f.instruction(&Instruction::I32Eq);
            f.instruction(&Instruction::I32Or);
            b.emit_branch_if_to_target(other, f);
            self.unit.load(f);
            f.instruction(&Instruction::I64ExtendI32U);
            f.instruction(&Instruction::I64Const(16 * (i64::from(i) + 1)));
            f.instruction(&Instruction::I64Shl);
            f.instruction(&Instruction::I64Or);
        }
        f.instruction(&Instruction::I64Store(Self::halfword()));
        end.load(f);
        self.offset.store(f);
        if trailing != 0 {
            self.literal(b":", f);
        }
        b.emit_branch_to_target(complete, f);
        b.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);
    }
}
