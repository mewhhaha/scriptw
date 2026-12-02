//! QuoteJSONString keeps surrogate pairs and escapes lone UTF-16 surrogates.
use super::*;
impl FunctionBuilder<'_> {
    /// Appends QuoteJSONString(string) to the accumulator. Room for the
    /// quotes and every unit copied verbatim is reserved up front; each
    /// escape reserves its own extra units.
    pub(super) fn emit_json_quote_into(
        &mut self,
        accumulator: &GcLocal<StringAccumulator>,
        string: &GcLocal<StringValue>,
        overflow: crate::LabelDepth,
        f: &mut Function,
    ) -> Result<(), EmitError> {
        let s = self.runtime_schema();
        let output = StringAccumulatorCursor::open(accumulator, s, f);
        self.emit_json_quote_into_cursor(accumulator, &output, string, None, overflow, f);
        output.close(accumulator, s, f);
        Ok(())
    }

    /// Appends an object member's separator, indentation, quoted key and colon
    /// when `member` is nonzero (`1` = first member, `2` = subsequent member).
    /// Deferred until after `toJSON` and `replacer` confirm the member is kept.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn emit_json_append_object_member_prefix(
        &mut self,
        key: &ValueLocals,
        member: I32Local,
        context: &GcLocal<JsonStringifyContext>,
        accumulator: &GcLocal<StringAccumulator>,
        indent: I64Local,
        overflow: crate::LabelDepth,
        f: &mut Function,
    ) {
        let s = self.runtime_schema();
        member.load(f);
        self.open_frame(ControlFrameKind::If, f);
        let has_comma = s.reserve_i32_local(f);
        member.load(f);
        f.instruction(&Instruction::I32Const(1));
        f.instruction(&Instruction::I32Sub);
        has_comma.store(f);
        let gap = s.reserve_gc_local(f).initialize(
            s.struct_type::<JsonStringifyContext>()
                .field(JsonStringifyContextSchema::GAP)
                .read(context, s, f)
                .reference(),
            f,
        );
        let gap_length = s.reserve_i64_local(f);
        self.emit_native_gc_string_length(&gap, gap_length, f);
        let name = s
            .reserve_gc_local(f)
            .initialize(key.cast_reference::<StringValue>(s, f), f);
        let output = StringAccumulatorCursor::open(accumulator, s, f);
        gap_length.load(f);
        f.instruction(&Instruction::I64Eqz);
        self.open_frame(ControlFrameKind::If, f);
        self.emit_json_quote_into_cursor(accumulator, &output, &name, Some(has_comma), overflow, f);
        f.instruction(&Instruction::Else);
        has_comma.load(f);
        self.open_frame(ControlFrameKind::If, f);
        output.push_literal(accumulator, ",", overflow, s, f);
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);
        output.push_literal(accumulator, "\n", overflow, s, f);
        output.append_repeated_string(accumulator, &gap, indent, overflow, s, f);
        self.emit_json_quote_into_cursor(accumulator, &output, &name, None, overflow, f);
        output.push_literal(accumulator, ": ", overflow, s, f);
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);
        output.close(accumulator, s, f);
        name.clear(f);
        s.release_i64_local(gap_length, f);
        gap.clear(f);
        s.release_i32_local(has_comma, f);
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);
    }

    /// Plain-context (empty-gap) member prefix: optional `,`, quoted key, `:`.
    pub(super) fn emit_json_append_plain_member_prefix(
        &mut self,
        key: &ValueLocals,
        member: I32Local,
        accumulator: &GcLocal<StringAccumulator>,
        overflow: crate::LabelDepth,
        f: &mut Function,
    ) {
        let s = self.runtime_schema();
        member.load(f);
        self.open_frame(ControlFrameKind::If, f);
        let has_comma = s.reserve_i32_local(f);
        member.load(f);
        f.instruction(&Instruction::I32Const(1));
        f.instruction(&Instruction::I32Sub);
        has_comma.store(f);
        let name = s
            .reserve_gc_local(f)
            .initialize(key.cast_reference::<StringValue>(s, f), f);
        let output = StringAccumulatorCursor::open(accumulator, s, f);
        self.emit_json_quote_into_cursor(accumulator, &output, &name, Some(has_comma), overflow, f);
        output.close(accumulator, s, f);
        name.clear(f);
        s.release_i32_local(has_comma, f);
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);
    }

    pub(super) fn emit_json_append_i32_decimal(
        &mut self,
        accumulator: &GcLocal<StringAccumulator>,
        output: &StringAccumulatorCursor,
        integer: I32Local,
        overflow: crate::LabelDepth,
        f: &mut Function,
    ) {
        let s = self.runtime_schema();
        integer.load(f);
        f.instruction(&Instruction::I32Const(10_000));
        f.instruction(&Instruction::I32LtU);
        self.open_frame(ControlFrameKind::If, f);
        let unit = s.reserve_i32_local(f);
        f.instruction(&Instruction::I32Const(1));
        for threshold in [10, 100, 1000] {
            integer.load(f);
            f.instruction(&Instruction::I32Const(threshold));
            f.instruction(&Instruction::I32GeU);
            f.instruction(&Instruction::I32Add);
        }
        unit.store(f);
        output.reserve(accumulator, unit, overflow, s, f);
        for divisor in [1000, 100, 10] {
            integer.load(f);
            f.instruction(&Instruction::I32Const(divisor));
            f.instruction(&Instruction::I32GeU);
            self.open_frame(ControlFrameKind::If, f);
            integer.load(f);
            f.instruction(&Instruction::I32Const(divisor));
            f.instruction(&Instruction::I32DivU);
            if divisor != 1000 {
                f.instruction(&Instruction::I32Const(10));
                f.instruction(&Instruction::I32RemU);
            }
            f.instruction(&Instruction::I32Const(i32::from(b'0')));
            f.instruction(&Instruction::I32Add);
            unit.store(f);
            output.push(unit, s, f);
            self.pop_control(ControlFrameKind::If);
            f.instruction(&Instruction::End);
        }
        integer.load(f);
        f.instruction(&Instruction::I32Const(10));
        f.instruction(&Instruction::I32RemU);
        f.instruction(&Instruction::I32Const(i32::from(b'0')));
        f.instruction(&Instruction::I32Add);
        unit.store(f);
        output.push(unit, s, f);
        s.release_i32_local(unit, f);
        f.instruction(&Instruction::Else);
        integer.load(f);
        f.instruction(&Instruction::I32Const(0));
        f.instruction(&Instruction::I32LtS);
        self.open_frame(ControlFrameKind::If, f);
        output.push_literal(accumulator, "-", overflow, s, f);
        // The decimal writer treats this magnitude as unsigned, including
        // the 0x80000000 magnitude of i32::MIN.
        f.instruction(&Instruction::I32Const(0));
        integer.load(f);
        f.instruction(&Instruction::I32Sub);
        integer.store(f);
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);
        output.push_decimal(accumulator, integer, overflow, s, f);
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);
    }

    pub(super) fn emit_json_append_literal(
        &mut self,
        accumulator: &GcLocal<StringAccumulator>,
        text: &str,
        overflow: crate::LabelDepth,
        f: &mut Function,
    ) {
        let s = self.runtime_schema();
        let output = StringAccumulatorCursor::open(accumulator, s, f);
        output.push_literal(accumulator, text, overflow, s, f);
        output.close(accumulator, s, f);
    }

    /// "\n" followed by `depth` copies of the gap; only for a nonempty gap.
    pub(super) fn emit_json_append_indent(
        &mut self,
        accumulator: &GcLocal<StringAccumulator>,
        gap: &GcLocal<StringValue>,
        depth: I64Local,
        overflow: crate::LabelDepth,
        f: &mut Function,
    ) {
        let s = self.runtime_schema();
        let output = StringAccumulatorCursor::open(accumulator, s, f);
        output.push_literal(accumulator, "\n", overflow, s, f);
        output.append_repeated_string(accumulator, gap, depth, overflow, s, f);
        output.close(accumulator, s, f);
    }

    /// With a member separator, writes the optional comma and trailing colon
    /// under the same reservation as QuoteJSONString.
    pub(super) fn emit_json_quote_into_cursor(
        &mut self,
        accumulator: &GcLocal<StringAccumulator>,
        output: &StringAccumulatorCursor,
        string: &GcLocal<StringValue>,
        member: Option<I32Local>,
        overflow: crate::LabelDepth,
        f: &mut Function,
    ) {
        let s = self.runtime_schema();
        let units = s.reserve_gc_local(f).initialize(
            s.struct_type::<StringValue>()
                .field(StringValueSchema::CODE_UNITS)
                .read(string, s, f)
                .reference(),
            f,
        );
        let length = s.reserve_i32_local(f);
        let index = s.reserve_i32_local(f);
        let unit = s.reserve_i32_local(f);
        let next_unit = s.reserve_i32_local(f);
        let escape = s.reserve_i32_local(f);
        let hex = s.reserve_i32_local(f);
        let extra = s.reserve_i32_local(f);
        let spare = s.reserve_i32_local(f);
        s.array_type::<CodeUnitArray>().length(&units, s, f);
        length.store(f);
        // Optional leading comma, both quotes, optional trailing colon, and one
        // output unit per remaining input unit.
        let fixed_padding = 2 + i32::from(member.is_some());
        let trailing_padding = 1 + i32::from(member.is_some());
        length.load(f);
        f.instruction(&Instruction::I32Const(fixed_padding));
        f.instruction(&Instruction::I32Add);
        if let Some(emitted) = member {
            emitted.load(f);
            f.instruction(&Instruction::I32Const(0));
            f.instruction(&Instruction::I32Ne);
            f.instruction(&Instruction::I32Add);
        }
        extra.store(f);
        output.reserve(accumulator, extra, overflow, s, f);
        if let Some(emitted) = member {
            emitted.load(f);
            self.open_frame(ControlFrameKind::If, f);
            json_i32(unit, 44, f);
            output.push(unit, s, f);
            self.pop_control(ControlFrameKind::If);
            f.instruction(&Instruction::End);
        }
        json_i32(unit, 34, f);
        output.push(unit, s, f);
        json_i32(index, 0, f);
        let done = self.open_frame(ControlFrameKind::Block, f);
        self.emit_json_copy_clean_string(
            accumulator,
            output,
            string,
            &units,
            length,
            overflow,
            done,
            f,
        );
        json_i32(spare, 0, f);
        let next = self.open_frame(ControlFrameKind::Loop, f);
        self.emit_json_quote_plain_prefix(output, &units, length, index, unit, f);
        index.load(f);
        length.load(f);
        f.instruction(&Instruction::I32GeU);
        self.emit_branch_if_to_target(done, f);
        s.array_type::<CodeUnitArray>()
            .read(&units, index, s, f)
            .store(unit, f);
        index.load(f);
        f.instruction(&Instruction::I32Const(1));
        f.instruction(&Instruction::I32Add);
        index.store(f);
        // Fast path for common verbatim units (0x20..=0xD7FF excluding '"' and '\\').
        unit.load(f);
        f.instruction(&Instruction::I32Const(0x20));
        f.instruction(&Instruction::I32Sub);
        f.instruction(&Instruction::I32Const(0xd800 - 0x20));
        f.instruction(&Instruction::I32LtU);
        self.open_frame(ControlFrameKind::If, f);
        unit.load(f);
        f.instruction(&Instruction::I32Const(34));
        f.instruction(&Instruction::I32Eq);
        unit.load(f);
        f.instruction(&Instruction::I32Const(92));
        f.instruction(&Instruction::I32Eq);
        f.instruction(&Instruction::I32Or);
        self.open_frame(ControlFrameKind::If, f);
        // Fast batched escape for '"' and '\\': reserve 15 extra escape slots
        // once so strings with embedded JSON (many quotes) never re-check
        // accumulator capacity on each quote.
        spare.load(f);
        f.instruction(&Instruction::I32Eqz);
        self.open_frame(ControlFrameKind::If, f);
        length.load(f);
        index.load(f);
        f.instruction(&Instruction::I32Sub);
        f.instruction(&Instruction::I32Const(trailing_padding + 17));
        f.instruction(&Instruction::I32Add);
        extra.store(f);
        json_i32(spare, 15, f);
        // Speculative batching must not trip MAX_STRING_LENGTH when the exact
        // remaining requirement still fits within the limit.
        output.length().load(f);
        extra.load(f);
        f.instruction(&Instruction::I32Add);
        f.instruction(&Instruction::I32Const(
            i32::try_from(MAX_STRING_LENGTH).expect("MAX_STRING_LENGTH fits the i32 domain"),
        ));
        f.instruction(&Instruction::I32GtU);
        self.open_frame(ControlFrameKind::If, f);
        extra.load(f);
        f.instruction(&Instruction::I32Const(15));
        f.instruction(&Instruction::I32Sub);
        extra.store(f);
        json_i32(spare, 0, f);
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);
        output.reserve(accumulator, extra, overflow, s, f);
        f.instruction(&Instruction::Else);
        spare.load(f);
        f.instruction(&Instruction::I32Const(1));
        f.instruction(&Instruction::I32Sub);
        spare.store(f);
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);
        json_i32(hex, 92, f);
        output.push(hex, s, f);
        output.push(unit, s, f);
        self.emit_branch_to_target(next, f);
        f.instruction(&Instruction::Else);
        output.push(unit, s, f);
        self.emit_branch_to_target(next, f);
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);
        // Plain BMP units at or above U+E000 also copy verbatim.
        unit.load(f);
        f.instruction(&Instruction::I32Const(0xe000));
        f.instruction(&Instruction::I32GeU);
        self.open_frame(ControlFrameKind::If, f);
        output.push(unit, s, f);
        self.emit_branch_to_target(next, f);
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);
        // A well-formed surrogate pair is copied as two units.
        unit.load(f);
        f.instruction(&Instruction::I32Const(0xd800));
        f.instruction(&Instruction::I32Sub);
        f.instruction(&Instruction::I32Const(0x3ff));
        f.instruction(&Instruction::I32LeU);
        index.load(f);
        length.load(f);
        f.instruction(&Instruction::I32LtU);
        f.instruction(&Instruction::I32And);
        self.open_frame(ControlFrameKind::If, f);
        s.array_type::<CodeUnitArray>()
            .read(&units, index, s, f)
            .store(next_unit, f);
        next_unit.load(f);
        f.instruction(&Instruction::I32Const(0xdc00));
        f.instruction(&Instruction::I32Sub);
        f.instruction(&Instruction::I32Const(0x3ff));
        f.instruction(&Instruction::I32LeU);
        self.open_frame(ControlFrameKind::If, f);
        output.push(unit, s, f);
        output.push(next_unit, s, f);
        index.load(f);
        f.instruction(&Instruction::I32Const(1));
        f.instruction(&Instruction::I32Add);
        index.store(f);
        self.emit_branch_to_target(next, f);
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);
        // Every remaining unit is escaped: a two-unit short escape or a
        // six-unit \uXXXX escape (control units and lone surrogates).
        json_i32(escape, 0, f);
        for (code, escaped) in [(8, 98), (9, 116), (10, 110), (12, 102), (13, 114)] {
            unit.load(f);
            f.instruction(&Instruction::I32Const(code));
            f.instruction(&Instruction::I32Eq);
            self.open_frame(ControlFrameKind::If, f);
            json_i32(escape, escaped, f);
            self.pop_control(ControlFrameKind::If);
            f.instruction(&Instruction::End);
        }
        // Room for this escape, one unit for every unread input unit, the
        // closing quote, and any trailing colon, all relative to current length.
        json_i32(extra, 6, f);
        escape.load(f);
        self.open_frame(ControlFrameKind::If, f);
        json_i32(extra, 2, f);
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);
        length.load(f);
        index.load(f);
        f.instruction(&Instruction::I32Sub);
        f.instruction(&Instruction::I32Const(trailing_padding));
        f.instruction(&Instruction::I32Add);
        extra.load(f);
        f.instruction(&Instruction::I32Add);
        extra.store(f);
        output.reserve(accumulator, extra, overflow, s, f);
        json_i32(spare, 0, f);
        json_i32(hex, 92, f);
        output.push(hex, s, f);
        escape.load(f);
        self.open_frame(ControlFrameKind::If, f);
        output.push(escape, s, f);
        f.instruction(&Instruction::Else);
        json_i32(hex, 117, f);
        output.push(hex, s, f);
        for shift in [12, 8, 4, 0] {
            unit.load(f);
            f.instruction(&Instruction::I32Const(shift));
            f.instruction(&Instruction::I32ShrU);
            f.instruction(&Instruction::I32Const(15));
            f.instruction(&Instruction::I32And);
            hex.store(f);
            hex.load(f);
            f.instruction(&Instruction::I32Const(10));
            f.instruction(&Instruction::I32LtU);
            self.open_frame(ControlFrameKind::If, f);
            hex.load(f);
            f.instruction(&Instruction::I32Const(48));
            f.instruction(&Instruction::I32Add);
            hex.store(f);
            f.instruction(&Instruction::Else);
            hex.load(f);
            f.instruction(&Instruction::I32Const(87));
            f.instruction(&Instruction::I32Add);
            hex.store(f);
            self.pop_control(ControlFrameKind::If);
            f.instruction(&Instruction::End);
            output.push(hex, s, f);
        }
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);
        self.emit_branch_to_target(next, f);
        self.pop_control(ControlFrameKind::Loop);
        f.instruction(&Instruction::End);
        self.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);
        json_i32(unit, 34, f);
        output.push(unit, s, f);
        if member.is_some() {
            json_i32(unit, 58, f);
            output.push(unit, s, f);
        }
        for local in [spare, extra, hex, escape, next_unit, unit, index, length] {
            s.release_i32_local(local, f);
        }
        units.clear(f);
    }

    /// A complete clean Latin-1 string can use the typed bulk append.
    /// On a miss the existing cursor writes and escapes the original input.
    #[allow(clippy::too_many_arguments)]
    fn emit_json_copy_clean_string(
        &mut self,
        accumulator: &GcLocal<StringAccumulator>,
        output: &StringAccumulatorCursor,
        string: &GcLocal<StringValue>,
        units: &GcLocal<CodeUnitArray>,
        length: I32Local,
        overflow: crate::LabelDepth,
        done: ControlTarget,
        f: &mut Function,
    ) {
        let s = self.runtime_schema();
        let other = self.open_frame(ControlFrameKind::Block, f);
        length.load(f);
        f.instruction(&Instruction::I32Const(8));
        f.instruction(&Instruction::I32LtU);
        self.emit_branch_if_to_target(other, f);
        let at = s.reserve_i32_local(f);
        let unit = s.reserve_i32_local(f);
        at.set_constant(0, f);
        let scan = self.open_frame(ControlFrameKind::Loop, f);
        s.array_type::<CodeUnitArray>()
            .read(units, at, s, f)
            .store(unit, f);
        self.emit_json_quote_stop_latin1(unit, other, f);
        at.load(f);
        f.instruction(&Instruction::I32Const(1));
        f.instruction(&Instruction::I32Add);
        at.store(f);
        at.load(f);
        length.load(f);
        f.instruction(&Instruction::I32LtU);
        self.emit_branch_if_to_target(scan, f);
        self.pop_control(ControlFrameKind::Loop);
        f.instruction(&Instruction::End);
        output.append_string(accumulator, string, overflow, s, f);
        self.emit_branch_to_target(done, f);
        self.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);
        s.release_i32_local(unit, f);
        s.release_i32_local(at, f);
    }

    /// Append the next plain span to the room already reserved for it.
    /// Its first special unit remains for the escape loop.
    fn emit_json_quote_plain_prefix(
        &mut self,
        output: &StringAccumulatorCursor,
        units: &GcLocal<CodeUnitArray>,
        length: I32Local,
        index: I32Local,
        unit: I32Local,
        f: &mut Function,
    ) {
        let s = self.runtime_schema();
        let done = self.open_frame(ControlFrameKind::Block, f);
        index.load(f);
        length.load(f);
        f.instruction(&Instruction::I32GeU);
        self.emit_branch_if_to_target(done, f);
        if let Some(base) = self.runtime_helper_base {
            length.load(f);
            index.load(f);
            f.instruction(&Instruction::I32Sub);
            f.instruction(&Instruction::I32Const(8));
            f.instruction(&Instruction::I32GeU);
            self.open_frame(ControlFrameKind::If, f);
            output.append_json_plain_run(units, index, length, base, s, f);
            self.emit_branch_to_target(done, f);
            self.pop_control(ControlFrameKind::If);
            f.instruction(&Instruction::End);
        }
        let short = self.open_frame(ControlFrameKind::Loop, f);
        s.array_type::<CodeUnitArray>()
            .read(units, index, s, f)
            .store(unit, f);
        self.emit_json_quote_stop_latin1(unit, done, f);
        output.push(unit, s, f);
        index.load(f);
        f.instruction(&Instruction::I32Const(1));
        f.instruction(&Instruction::I32Add);
        index.store(f);
        index.load(f);
        length.load(f);
        f.instruction(&Instruction::I32LtU);
        self.emit_branch_if_to_target(short, f);
        self.pop_control(ControlFrameKind::Loop);
        f.instruction(&Instruction::End);
        self.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);
    }

    fn emit_json_quote_stop_latin1(
        &mut self,
        unit: I32Local,
        stop: ControlTarget,
        f: &mut Function,
    ) {
        unit.load(f);
        f.instruction(&Instruction::I32Const(0x20));
        f.instruction(&Instruction::I32Sub);
        f.instruction(&Instruction::I32Const(0x100 - 0x20));
        f.instruction(&Instruction::I32GeU);
        self.emit_branch_if_to_target(stop, f);
        for escaped in [b'"', b'\\'] {
            unit.load(f);
            f.instruction(&Instruction::I32Const(i32::from(escaped)));
            f.instruction(&Instruction::I32Eq);
            self.emit_branch_if_to_target(stop, f);
        }
    }
}
