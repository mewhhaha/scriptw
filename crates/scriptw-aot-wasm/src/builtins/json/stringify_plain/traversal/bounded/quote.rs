//! Append a bounded JSON string to the reserved private UTF-16 scratch.
use super::*;

#[derive(Clone, Copy)]
enum QuoteSource<'a> {
    Latin1(&'a GcLocal<ByteArray>, I32Local),
    Utf16(&'a GcLocal<CodeUnitArray>, I32Local),
}

impl QuoteSource<'_> {
    fn base_offset(self) -> I32Local {
        match self {
            Self::Latin1(_, offset) | Self::Utf16(_, offset) => offset,
        }
    }

    fn is_latin1(self) -> bool {
        matches!(self, Self::Latin1(_, _))
    }

    fn read(self, index: I32Local, s: &RuntimeSchema, f: &mut Function) {
        match self {
            Self::Latin1(bytes, _) => {
                let _ = s.array_type::<ByteArray>().read(bytes, index, s, f);
            }
            Self::Utf16(units, _) => {
                let _ = s.array_type::<CodeUnitArray>().read(units, index, s, f);
            }
        }
    }
}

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
        let length = s.reserve_i32_local(f);
        b.emit_string_length_i32(string, f);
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

        let src_offset = s.reserve_i32_local(f);
        b.emit_string_is_latin1_i32(string, f);
        b.open_frame(ControlFrameKind::If, f);
        {
            let l = s
                .reserve_gc_local(f)
                .initialize(string.load(s, f).cast_subtype::<Latin1String>(s, f), f);
            let bytes = s.reserve_gc_local(f).initialize(
                s.field(Latin1StringSchema::BYTES)
                    .read(&l, s, f)
                    .reference(),
                f,
            );
            s.field(Latin1StringSchema::OFFSET)
                .read(&l, s, f)
                .store(src_offset, f);
            l.clear(f);
            self.quote_from_source(
                b,
                QuoteSource::Latin1(&bytes, src_offset),
                length,
                limit,
                end,
                trailing,
                decline,
                f,
            );
            bytes.clear(f);
        }
        f.instruction(&Instruction::Else);
        {
            self.has_utf16.set_constant(1, f);
            let u = s
                .reserve_gc_local(f)
                .initialize(string.load(s, f).cast_subtype::<Utf16String>(s, f), f);
            let units = s.reserve_gc_local(f).initialize(
                s.field(Utf16StringSchema::UNITS)
                    .read(&u, s, f)
                    .reference(),
                f,
            );
            s.field(Utf16StringSchema::OFFSET)
                .read(&u, s, f)
                .store(src_offset, f);
            u.clear(f);
            self.quote_from_source(
                b,
                QuoteSource::Utf16(&units, src_offset),
                length,
                limit,
                end,
                trailing,
                decline,
                f,
            );
            units.clear(f);
        }
        b.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);

        for l in [src_offset, limit, length, end] {
            s.release_i32_local(l, f);
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn quote_from_source(
        &self,
        b: &mut FunctionBuilder<'_>,
        source: QuoteSource<'_>,
        length: I32Local,
        limit: I32Local,
        end: I32Local,
        trailing: i32,
        decline: ControlTarget,
        f: &mut Function,
    ) {
        let s = b.runtime_schema();
        // The entire unescaped span and both quotes fit. Each escape below
        // separately proves space for its one additional backslash.
        let complete = b.open_frame(ControlFrameKind::Block, f);
        self.quote_short(b, source, length, end, trailing, complete, f);
        self.literal(b"\"", f);
        let i = s.reserve_i32_local(f);
        let src_end = s.reserve_i32_local(f);
        source.base_offset().load(f);
        i.store(f);
        source.base_offset().load(f);
        length.load(f);
        f.instruction(&Instruction::I32Add);
        src_end.store(f);
        self.plain_groups(b, source, length, i, f);
        let done = b.open_frame(ControlFrameKind::Block, f);
        src_end.load(f);
        i.load(f);
        f.instruction(&Instruction::I32Eq);
        b.emit_branch_if_to_target(done, f);
        let next = b.open_frame(ControlFrameKind::Loop, f);
        // Common lowercase letters and BMP text need one range check.
        let clean = b.open_frame(ControlFrameKind::Block, f);
        source.read(i, s, f);
        self.unit.store(f);
        if source.is_latin1() {
            self.unit.load(f);
            f.instruction(&Instruction::I32Const(0x5d));
            f.instruction(&Instruction::I32GeU);
            b.emit_branch_if_to_target(clean, f);
            self.unit.load(f);
            f.instruction(&Instruction::I32Const(32));
            f.instruction(&Instruction::I32LtU);
            b.emit_branch_if_to_target(decline, f);
        } else {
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
        }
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
        src_end.load(f);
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
        s.release_i32_local(src_end, f);
        s.release_i32_local(i, f);
    }

    /// Write groups of four plain units with one memory store. When a group
    /// contains an escape, the scalar loop resumes at that group's first unit.
    fn plain_groups(
        &self,
        b: &mut FunctionBuilder<'_>,
        source: QuoteSource<'_>,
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
        source.base_offset().load(f);
        limit.load(f);
        f.instruction(&Instruction::I32Add);
        limit.store(f);
        let word = s.reserve_i64_local(f);
        let next = b.open_frame(ControlFrameKind::Loop, f);
        for lane in 0..4 {
            index.load(f);
            if lane != 0 {
                f.instruction(&Instruction::I32Const(lane));
                f.instruction(&Instruction::I32Add);
            }
            self.unit.store(f);
            source.read(self.unit, s, f);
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

    /// Two clean units and their quotes fit in one packed store.
    #[allow(clippy::too_many_arguments)]
    fn quote_short(
        &self,
        b: &mut FunctionBuilder<'_>,
        source: QuoteSource<'_>,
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
            source.base_offset().load(f);
            if i != 0 {
                f.instruction(&Instruction::I32Const(i));
                f.instruction(&Instruction::I32Add);
            }
            self.unit.store(f);
            source.read(self.unit, s, f);
            self.unit.store(f);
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
