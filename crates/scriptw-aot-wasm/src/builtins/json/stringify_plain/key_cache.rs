//! Packed UTF-16 JSON member prefixes derived from one shape's immutable keys.
//! Word zero holds the slot count and total width of keys, commas and braces.
//! Each following descriptor holds the fragment's starting word in its high
//! half and exact UTF-16 length in its low half. Fragments include the quotes
//! and colon, each ending on a word boundary with its unused high lanes zero.
use super::*;

const MAX_CACHED_KEYS: i32 = 64;
const MAX_KEY_UNITS: i32 = 256;
const MAX_CACHE_UNITS: i32 = 4096;

pub(in crate::builtins::json) struct JsonKeyFragment {
    start: I32Local,
    length: I32Local,
}

impl JsonKeyFragment {
    pub(in crate::builtins::json) fn read(
        cache: &GcLocal<CompactScalarArray>,
        ordinal: I32Local,
        s: &RuntimeSchema,
        f: &mut Function,
    ) -> Self {
        let start = s.reserve_i32_local(f);
        let length = s.reserve_i32_local(f);
        let index = s.reserve_i32_local(f);
        let descriptor = s.reserve_i64_local(f);
        ordinal.load(f);
        f.instruction(&Instruction::I32Const(1));
        f.instruction(&Instruction::I32Add);
        index.store(f);
        s.array_type::<CompactScalarArray>()
            .read(cache, index, s, f)
            .store_i64(descriptor, f);
        descriptor.load(f);
        f.instruction(&Instruction::I32WrapI64);
        length.store(f);
        descriptor.load(f);
        f.instruction(&Instruction::I64Const(32));
        f.instruction(&Instruction::I64ShrU);
        f.instruction(&Instruction::I32WrapI64);
        start.store(f);
        s.release_i64_local(descriptor, f);
        s.release_i32_local(index, f);
        Self { start, length }
    }

    pub(in crate::builtins::json) fn for_single(
        prefix: I64Local,
        s: &RuntimeSchema,
        f: &mut Function,
    ) -> Self {
        let start = s.reserve_i32_local(f);
        start.set_constant(2, f);
        let length = s.reserve_i32_local(f);
        Self::prefix_units(prefix, f);
        f.instruction(&Instruction::I32Const(2));
        f.instruction(&Instruction::I32Sub);
        length.store(f);
        Self { start, length }
    }

    /// Pushes the exact cached prefix unit count (low 31 bits of word 0).
    pub(in crate::builtins::json) fn prefix_units(prefix: I64Local, f: &mut Function) {
        prefix.load(f);
        f.instruction(&Instruction::I32WrapI64);
        f.instruction(&Instruction::I32Const(0x7FFF_FFFF));
        f.instruction(&Instruction::I32And);
    }

    /// Pushes `1` if every cached key fragment in this shape is pure Latin-1
    /// (`<= 0xFF`), `0` otherwise (bit 31 of word 0).
    pub(in crate::builtins::json) fn prefix_all_latin1(prefix: I64Local, f: &mut Function) {
        prefix.load(f);
        f.instruction(&Instruction::I32WrapI64);
        f.instruction(&Instruction::I32Const(31));
        f.instruction(&Instruction::I32ShrU);
    }

    pub(in crate::builtins::json) fn start(&self) -> I32Local {
        self.start
    }

    pub(in crate::builtins::json) fn length(&self) -> I32Local {
        self.length
    }

    pub(in crate::builtins::json) fn clear(self, s: &RuntimeSchema, f: &mut Function) {
        s.release_i32_local(self.length, f);
        s.release_i32_local(self.start, f);
    }
}

impl FunctionBuilder<'_> {
    pub(in crate::builtins::json) fn emit_json_key_cache_or_branch<N: GcFieldNullability>(
        &mut self,
        shape: &GcLocal<CompactDataShape, N>,
        decline: ControlTarget,
        f: &mut Function,
    ) -> GcLocal<CompactScalarArray> {
        let s = self.runtime_schema();
        if N::NULLABLE {
            shape.load(s, f);
            f.instruction(&Instruction::RefIsNull);
            self.emit_branch_if_to_target(decline, f);
        }
        let field = s.field(CompactDataShapeSchema::JSON_KEY_CACHE);
        let cached = s
            .reserve_gc_local(f)
            .initialize(field.read(shape, s, f).reference(), f);
        cached.load(s, f).is_null(f);
        self.open_frame(ControlFrameKind::If, f);
        let commit = self.open_frame(ControlFrameKind::Block, f);
        let rejected = self.open_frame(ControlFrameKind::Block, f);
        let built = self.emit_json_build_key_cache(shape, rejected, f);
        cached.replace(built.load(s, f).nullable(), f);
        built.clear(f);
        self.emit_branch_to_target(commit, f);
        self.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);
        // Keep oversized shapes on the ordinary path without retrying a
        // partial construction on each later serialization.
        cached.replace(
            s.array_type::<CompactScalarArray>().fixed([], f).nullable(),
            f,
        );
        self.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);
        field.write(shape, GcOperand::reference(&cached, s), s, f);
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);
        let slab = s
            .reserve_gc_local(f)
            .initialize(cached.load(s, f).require_non_null(f), f);
        cached.clear(f);
        s.array_type::<CompactScalarArray>().length(&slab, s, f);
        f.instruction(&Instruction::I32Eqz);
        self.emit_branch_if_to_target(decline, f);
        slab
    }

    /// Only immutable shape keys are read. The slab is private until every
    /// offset and fragment has been written, even when a key exceeds a cap.
    fn emit_json_build_key_cache<N: GcFieldNullability>(
        &mut self,
        shape: &GcLocal<CompactDataShape, N>,
        reject: ControlTarget,
        f: &mut Function,
    ) -> GcLocal<CompactScalarArray> {
        let s = self.runtime_schema();
        let keys = s.reserve_gc_local(f).initialize(
            s.field(CompactDataShapeSchema::KEYS)
                .read(shape, s, f)
                .reference(),
            f,
        );
        let count = s.reserve_i32_local(f);
        s.array_type::<CompactShapeKeys>().length(&keys, s, f);
        count.store(f);
        count.load(f);
        f.instruction(&Instruction::I32Const(MAX_CACHED_KEYS));
        f.instruction(&Instruction::I32GtU);
        self.emit_branch_if_to_target(reject, f);

        let header_length = s.reserve_i32_local(f);
        count.load(f);
        f.instruction(&Instruction::I32Const(1));
        f.instruction(&Instruction::I32Add);
        header_length.store(f);
        let header = StringConstruction::allocate(s, s.reserve_gc_local(f), header_length, f);
        let accumulator = s
            .reserve_gc_local(f)
            .initialize(StringAccumulatorCursor::allocate(s, 64, f), f);
        let cursor = StringAccumulatorCursor::open(&accumulator, s, f);
        let zero = s.reserve_i32_local(f);
        zero.set_constant(0, f);
        let i = s.reserve_i32_local(f);
        i.set_constant(0, f);
        let words_needed = s.reserve_i32_local(f);
        header_length.load(f);
        words_needed.store(f);
        let before = s.reserve_i32_local(f);
        let end = s.reserve_i32_local(f);
        let complete = self.open_frame(ControlFrameKind::Block, f);
        let next = self.open_frame(ControlFrameKind::Loop, f);
        cursor.length().load(f);
        header_length.load(f);
        f.instruction(&Instruction::I32Add);
        end.store(f);
        end.load(f);
        f.instruction(&Instruction::I32Const(MAX_CACHE_UNITS));
        f.instruction(&Instruction::I32GtU);
        self.emit_branch_if_to_target(reject, f);
        header.write(i, cursor.length(), s, f);
        i.load(f);
        count.load(f);
        f.instruction(&Instruction::I32Eq);
        self.emit_branch_if_to_target(complete, f);

        let key = s.reserve_gc_local(f).initialize(
            s.array_type::<CompactShapeKeys>()
                .read(&keys, i, s, f)
                .reference(),
            f,
        );
        self.emit_string_length_i32(&key, f);
        f.instruction(&Instruction::I32Const(MAX_KEY_UNITS));
        f.instruction(&Instruction::I32GtU);
        self.emit_branch_if_to_target(reject, f);
        // Existing QuoteJSONString emits the colon for a member. Its
        // comma flag is zero because the caller supplies the separator.
        cursor.length().load(f);
        before.store(f);
        self.emit_json_quote_into_cursor(
            &accumulator,
            &cursor,
            &key,
            Some(zero),
            self.local_branch_label(reject),
            f,
        );
        key.clear(f);
        // Round each fragment's unit count up to a whole four-lane word.
        words_needed.load(f);
        cursor.length().load(f);
        before.load(f);
        f.instruction(&Instruction::I32Sub);
        f.instruction(&Instruction::I32Const(3));
        f.instruction(&Instruction::I32Add);
        f.instruction(&Instruction::I32Const(2));
        f.instruction(&Instruction::I32ShrU);
        f.instruction(&Instruction::I32Add);
        words_needed.store(f);
        Self::emit_json_advance_member(i, f);
        self.emit_branch_to_target(next, f);
        self.pop_control(ControlFrameKind::Loop);
        f.instruction(&Instruction::End);
        self.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);

        let offsets = s
            .reserve_gc_local(f)
            .initialize(header.publish_units(s, f), f);
        let all_latin1 = s.reserve_i32_local(f);
        cursor.is_latin1_i32(s, f);
        all_latin1.store(f);
        cursor.close(&accumulator, s, f);
        let body = s.reserve_gc_local(f).initialize(
            StringAccumulatorCursor::publish_code_units(
                &accumulator,
                self.runtime_helper_base,
                s,
                f,
            ),
            f,
        );
        accumulator.clear(f);
        keys.clear(f);
        // For n > 0, braces and commas occupy exactly n+1 units. For an
        // empty object the one offset counts only the first brace.
        end.load(f);
        count.load(f);
        f.instruction(&Instruction::I32Eqz);
        f.instruction(&Instruction::I32Add);
        end.store(f);
        let words = self.emit_json_pack_key_words(
            &body,
            &offsets,
            count,
            words_needed,
            end,
            all_latin1,
            f,
        );
        s.release_i32_local(all_latin1, f);
        body.clear(f);
        offsets.clear(f);
        for local in [end, before, words_needed, i, zero, header_length, count] {
            s.release_i32_local(local, f);
        }
        words
    }

    /// Each descriptor packs the starting word index in the high 32 bits and
    /// the exact UTF-16 length in the low 32 bits. The final word of each
    /// fragment is zero-padded. All positions are bounded by MAX_CACHE_UNITS.
    /// Word 0 packs `(count << 32) | (all_latin1 << 31) | prefix_units`.
    #[allow(clippy::too_many_arguments)]
    fn emit_json_pack_key_words(
        &mut self,
        units: &GcLocal<CodeUnitArray>,
        offsets: &GcLocal<CodeUnitArray>,
        count: I32Local,
        word_count: I32Local,
        prefix_units: I32Local,
        all_latin1: I32Local,
        f: &mut Function,
    ) -> GcLocal<CompactScalarArray> {
        let s = self.runtime_schema();
        let array = s.array_type::<CompactScalarArray>();
        let words = s
            .reserve_gc_local(f)
            .initialize(array.filled(GcOperand::i64(0), word_count, f), f);
        let slot = s.reserve_i32_local(f);
        let at = s.reserve_i32_local(f);
        let remaining = s.reserve_i32_local(f);
        let word_at = s.reserve_i32_local(f);
        let shift = s.reserve_i32_local(f);
        let word = s.reserve_i64_local(f);
        let descriptor_at = s.reserve_i32_local(f);
        count.load(f);
        f.instruction(&Instruction::I64ExtendI32U);
        f.instruction(&Instruction::I64Const(32));
        f.instruction(&Instruction::I64Shl);
        prefix_units.load(f);
        all_latin1.load(f);
        f.instruction(&Instruction::I32Const(31));
        f.instruction(&Instruction::I32Shl);
        f.instruction(&Instruction::I32Or);
        f.instruction(&Instruction::I64ExtendI32U);
        f.instruction(&Instruction::I64Or);
        word.store(f);
        array.write(
            &words,
            GcIndex::Constant(0),
            GcOperand::i64_local(word),
            s,
            f,
        );
        slot.set_constant(0, f);
        count.load(f);
        f.instruction(&Instruction::I32Const(1));
        f.instruction(&Instruction::I32Add);
        word_at.store(f);
        let done = self.open_frame(ControlFrameKind::Block, f);
        let member = self.open_frame(ControlFrameKind::Loop, f);
        slot.load(f);
        count.load(f);
        f.instruction(&Instruction::I32Eq);
        self.emit_branch_if_to_target(done, f);
        slot.load(f);
        f.instruction(&Instruction::I32Const(1));
        f.instruction(&Instruction::I32Add);
        descriptor_at.store(f);
        let bounds = s.array_type::<CodeUnitArray>();
        bounds.read(offsets, slot, s, f).store(at, f);
        bounds.read(offsets, descriptor_at, s, f);
        at.load(f);
        f.instruction(&Instruction::I32Sub);
        remaining.store(f);
        word_at.load(f);
        f.instruction(&Instruction::I64ExtendI32U);
        f.instruction(&Instruction::I64Const(32));
        f.instruction(&Instruction::I64Shl);
        remaining.load(f);
        f.instruction(&Instruction::I64ExtendI32U);
        f.instruction(&Instruction::I64Or);
        word.store(f);
        array.write(&words, descriptor_at, GcOperand::i64_local(word), s, f);
        let next_word = self.open_frame(ControlFrameKind::Loop, f);
        shift.set_constant(0, f);
        word.set_constant(0, f);
        let next_unit = self.open_frame(ControlFrameKind::Loop, f);
        word.load(f);
        s.array_type::<CodeUnitArray>().read(units, at, s, f);
        f.instruction(&Instruction::I64ExtendI32U);
        shift.load(f);
        f.instruction(&Instruction::I64ExtendI32U);
        f.instruction(&Instruction::I64Shl);
        f.instruction(&Instruction::I64Or);
        word.store(f);
        Self::emit_json_advance_member(at, f);
        remaining.load(f);
        f.instruction(&Instruction::I32Const(1));
        f.instruction(&Instruction::I32Sub);
        remaining.store(f);
        shift.load(f);
        f.instruction(&Instruction::I32Const(16));
        f.instruction(&Instruction::I32Add);
        shift.store(f);
        shift.load(f);
        f.instruction(&Instruction::I32Const(64));
        f.instruction(&Instruction::I32LtU);
        remaining.load(f);
        f.instruction(&Instruction::I32Eqz);
        f.instruction(&Instruction::I32Eqz);
        f.instruction(&Instruction::I32And);
        self.emit_branch_if_to_target(next_unit, f);
        self.pop_control(ControlFrameKind::Loop);
        f.instruction(&Instruction::End);
        array.write(&words, word_at, GcOperand::i64_local(word), s, f);
        Self::emit_json_advance_member(word_at, f);
        remaining.load(f);
        self.emit_branch_if_to_target(next_word, f);
        self.pop_control(ControlFrameKind::Loop);
        f.instruction(&Instruction::End);
        Self::emit_json_advance_member(slot, f);
        self.emit_branch_to_target(member, f);
        self.pop_control(ControlFrameKind::Loop);
        f.instruction(&Instruction::End);
        self.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);
        s.release_i64_local(word, f);
        for local in [descriptor_at, shift, word_at, remaining, at, slot] {
            s.release_i32_local(local, f);
        }
        words
    }
}
