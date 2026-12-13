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
        let output = StringAccumulatorCursor::open_with_mode(
            accumulator,
            self.runtime_helper_base,
            self.is_pruned_for_size(),
            s,
            f,
        );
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
        if let Some(base) = self.runtime_helper_base {
            member.load(f);
            self.open_frame(ControlFrameKind::If, f);
            let failed = s.reserve_i32_local(f);
            let args = crate::runtime_helpers::JsonAppendMemberPrefixArguments::new(
                key, member, context, indent,
            );
            s.call_helper(args, base, f).store(failed, f);
            failed.load(f);
            f.branch_if_to_label(overflow);
            s.release_i32_local(failed, f);
            self.pop_control(ControlFrameKind::If);
            f.instruction(&Instruction::End);
            return;
        }
        member.load(f);
        self.open_frame(ControlFrameKind::If, f);
        self.emit_json_append_object_member_prefix_body(
            key,
            member,
            context,
            accumulator,
            indent,
            overflow,
            f,
        );
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);
    }

    pub(crate) fn compile_json_append_member_prefix_helper(
        &mut self,
    ) -> Result<Function, EmitError> {
        use crate::runtime_helpers::{HelperParameters, JsonAppendMemberPrefixParameters};
        let mut f = self.begin_helper_body(RuntimeHelperId::JsonAppendMemberPrefix);
        let p = self.helper_parameters::<JsonAppendMemberPrefixParameters>(&mut f);
        let s = self.runtime_schema();
        let accumulator = s.reserve_gc_local(&mut f).initialize(
            s.struct_type::<JsonStringifyContext>()
                .field(JsonStringifyContextSchema::OUTPUT)
                .read(&p.context, s, &mut f)
                .reference(),
            &mut f,
        );
        let overflow = self.open_frame(ControlFrameKind::Block, &mut f);
        self.emit_json_append_object_member_prefix_body(
            &p.key,
            p.member,
            &p.context,
            &accumulator,
            p.indent,
            self.local_branch_label(overflow),
            &mut f,
        );
        accumulator.clear(&mut f);
        f.instruction(&Instruction::I32Const(0));
        f.instruction(&Instruction::Return);
        self.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);
        f.instruction(&Instruction::I32Const(1));
        p.release(&mut f);
        f.instruction(&Instruction::End);
        Ok(self.finish_function(f))
    }

    #[allow(clippy::too_many_arguments)]
    fn emit_json_append_object_member_prefix_body(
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
        gap_length.load(f);
        f.instruction(&Instruction::I64Eqz);
        self.open_frame(ControlFrameKind::If, f);
        let output = StringAccumulatorCursor::open_with_mode(
            accumulator,
            self.runtime_helper_base,
            self.is_pruned_for_size(),
            s,
            f,
        );
        self.emit_json_quote_into_cursor(accumulator, &output, &name, Some(has_comma), overflow, f);
        output.close(accumulator, s, f);
        f.instruction(&Instruction::Else);
        has_comma.load(f);
        self.open_frame(ControlFrameKind::If, f);
        self.emit_json_append_literal(accumulator, ",", overflow, f);
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);
        self.emit_json_append_indent(accumulator, &gap, indent, overflow, f);
        let output = StringAccumulatorCursor::open_with_mode(
            accumulator,
            self.runtime_helper_base,
            self.is_pruned_for_size(),
            s,
            f,
        );
        self.emit_json_quote_into_cursor(accumulator, &output, &name, None, overflow, f);
        output.push_literal(accumulator, ": ", overflow, s, f);
        output.close(accumulator, s, f);
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);
        name.clear(f);
        s.release_i64_local(gap_length, f);
        gap.clear(f);
        s.release_i32_local(has_comma, f);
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
        let output = StringAccumulatorCursor::open_with_mode(
            accumulator,
            self.runtime_helper_base,
            self.is_pruned_for_size(),
            s,
            f,
        );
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
            output.push_ascii(unit, s, f);
            self.pop_control(ControlFrameKind::If);
            f.instruction(&Instruction::End);
        }
        integer.load(f);
        f.instruction(&Instruction::I32Const(10));
        f.instruction(&Instruction::I32RemU);
        f.instruction(&Instruction::I32Const(i32::from(b'0')));
        f.instruction(&Instruction::I32Add);
        unit.store(f);
        output.push_ascii(unit, s, f);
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
        let output = StringAccumulatorCursor::open_with_mode(
            accumulator,
            self.runtime_helper_base,
            self.is_pruned_for_size(),
            s,
            f,
        );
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
        if let Some(base) = self.runtime_helper_base {
            let s = self.runtime_schema();
            let failed = s.reserve_i32_local(f);
            let args =
                crate::runtime_helpers::JsonAppendIndentArguments::new(accumulator, gap, depth);
            s.call_helper(args, base, f).store(failed, f);
            failed.load(f);
            f.branch_if_to_label(overflow);
            s.release_i32_local(failed, f);
            return;
        }
        self.emit_json_append_indent_body(accumulator, gap, depth, overflow, f);
    }

    pub(crate) fn compile_json_append_indent_helper(&mut self) -> Result<Function, EmitError> {
        use crate::runtime_helpers::{HelperParameters, JsonAppendIndentParameters};
        let mut f = self.begin_helper_body(RuntimeHelperId::JsonAppendIndent);
        let p = self.helper_parameters::<JsonAppendIndentParameters>(&mut f);
        let overflow = self.open_frame(ControlFrameKind::Block, &mut f);
        self.emit_json_append_indent_body(
            &p.accumulator,
            &p.gap,
            p.depth,
            self.local_branch_label(overflow),
            &mut f,
        );
        f.instruction(&Instruction::I32Const(0));
        f.instruction(&Instruction::Return);
        self.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);
        f.instruction(&Instruction::I32Const(1));
        p.release(&mut f);
        f.instruction(&Instruction::End);
        Ok(self.finish_function(f))
    }

    fn emit_json_append_indent_body(
        &mut self,
        accumulator: &GcLocal<StringAccumulator>,
        gap: &GcLocal<StringValue>,
        depth: I64Local,
        overflow: crate::LabelDepth,
        f: &mut Function,
    ) {
        let s = self.runtime_schema();
        let output = StringAccumulatorCursor::open_with_mode(
            accumulator,
            self.runtime_helper_base,
            self.is_pruned_for_size(),
            s,
            f,
        );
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
        let mode = s.reserve_i32_local(f);
        if let Some(emitted) = member {
            // 1 for the first key, 2 when the preceding comma is needed.
            f.instruction(&Instruction::I32Const(2));
            emitted.load(f);
            f.instruction(&Instruction::I32Eqz);
            f.instruction(&Instruction::I32Sub);
            mode.store(f);
        } else {
            mode.set_constant(0, f);
        }
        if let Some(base) = self.runtime_helper_base {
            let value = s.reserve_value_local(f);
            value.set_reference(string, s, f);
            self.emit_json_append_primitive_call(&value, output, mode, base, overflow, f);
            value.clear(f);
        } else {
            self.emit_json_quote_body(accumulator, output, string, mode, overflow, f);
        }
        s.release_i32_local(mode, f);
    }

    /// The member mode is also the number of punctuation units outside the
    /// quotes: zero for a value, one for a first key, two for a later key.
    pub(super) fn emit_json_quote_body(
        &mut self,
        accumulator: &GcLocal<StringAccumulator>,
        output: &StringAccumulatorCursor,
        string: &GcLocal<StringValue>,
        member: I32Local,
        overflow: crate::LabelDepth,
        f: &mut Function,
    ) {
        let s = self.runtime_schema();
        let length = s.reserve_i32_local(f);
        let unit = s.reserve_i32_local(f);
        let next_unit = s.reserve_i32_local(f);
        let escape = s.reserve_i32_local(f);
        let hex = s.reserve_i32_local(f);
        let extra = s.reserve_i32_local(f);
        let spare = s.reserve_i32_local(f);
        self.emit_string_length_i32(string, f);
        length.store(f);
        // Optional leading comma, both quotes, optional trailing colon, and one
        // output unit per remaining input unit.
        length.load(f);
        f.instruction(&Instruction::I32Const(2));
        f.instruction(&Instruction::I32Add);
        member.load(f);
        f.instruction(&Instruction::I32Add);
        extra.store(f);
        output.reserve(accumulator, extra, overflow, s, f);
        member.load(f);
        f.instruction(&Instruction::I32Const(2));
        f.instruction(&Instruction::I32Eq);
        self.open_frame(ControlFrameKind::If, f);
        json_i32(unit, 44, f);
        output.push_ascii(unit, s, f);
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);
        let trailing_padding = s.reserve_i32_local(f);
        f.instruction(&Instruction::I32Const(1));
        member.load(f);
        f.instruction(&Instruction::I32Const(0));
        f.instruction(&Instruction::I32Ne);
        f.instruction(&Instruction::I32Add);
        trailing_padding.store(f);
        json_i32(unit, 34, f);
        output.push_ascii(unit, s, f);

        let quoted = self.open_frame(ControlFrameKind::Block, f);

        // Fast Latin-1 input path. Pruned builds omit the duplicate Latin-1
        // escape loop and reuse the single UTF-16 loop via `EnsureStringCodeUnits`.
        let pruned = self.is_pruned_for_size();
        if !pruned {
            self.emit_string_is_latin1_i32(string, f);
            self.open_frame(ControlFrameKind::If, f);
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
                let index = s.reserve_i32_local(f);
                let end = s.reserve_i32_local(f);
                s.field(Latin1StringSchema::OFFSET)
                    .read(&l, s, f)
                    .store(index, f);
                l.clear(f);
                index.load(f);
                length.load(f);
                f.instruction(&Instruction::I32Add);
                end.store(f);

                output.is_latin1_i32(s, f);
                self.open_frame(ControlFrameKind::If, f);
                self.emit_json_quote_latin1_loop(
                    accumulator,
                    output,
                    &bytes,
                    index,
                    end,
                    trailing_padding,
                    unit,
                    escape,
                    hex,
                    extra,
                    spare,
                    overflow,
                    false,
                    f,
                );
                f.instruction(&Instruction::Else);
                self.emit_json_quote_latin1_loop(
                    accumulator,
                    output,
                    &bytes,
                    index,
                    end,
                    trailing_padding,
                    unit,
                    escape,
                    hex,
                    extra,
                    spare,
                    overflow,
                    true,
                    f,
                );
                self.pop_control(ControlFrameKind::If);
                f.instruction(&Instruction::End);

                s.release_i32_local(end, f);
                s.release_i32_local(index, f);
                bytes.clear(f);
                self.emit_branch_to_target(quoted, f);
            }
            self.pop_control(ControlFrameKind::If);
            f.instruction(&Instruction::End);
        }

        // UTF-16 input path (plus widened Latin-1 input in pruned builds).
        output.widen_to_utf16(self.runtime_helper_base, s, f);
        let index = s.reserve_i32_local(f);
        let end = s.reserve_i32_local(f);
        let units = if pruned {
            index.set_constant(0, f);
            length.load(f);
            end.store(f);
            s.reserve_gc_local(f).initialize(
                crate::gc_types::emit_ensure_string_code_units(
                    string,
                    self.runtime_helper_base,
                    s,
                    f,
                ),
                f,
            )
        } else {
            let u = s
                .reserve_gc_local(f)
                .initialize(string.load(s, f).cast_subtype::<Utf16String>(s, f), f);
            let units = s.reserve_gc_local(f).initialize(
                s.field(Utf16StringSchema::UNITS).read(&u, s, f).reference(),
                f,
            );
            s.field(Utf16StringSchema::OFFSET)
                .read(&u, s, f)
                .store(index, f);
            u.clear(f);
            index.load(f);
            length.load(f);
            f.instruction(&Instruction::I32Add);
            end.store(f);
            units
        };

        let done = self.open_frame(ControlFrameKind::Block, f);
        json_i32(spare, 0, f);
        let next = self.open_frame(ControlFrameKind::Loop, f);
        self.emit_json_quote_plain_prefix(output, &units, end, index, unit, done, f);
        index.load(f);
        f.instruction(&Instruction::I32Const(1));
        f.instruction(&Instruction::I32Add);
        index.store(f);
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
        // accumulator capacity on each quote. Pruned builds reserve directly.
        if pruned {
            end.load(f);
            index.load(f);
            f.instruction(&Instruction::I32Sub);
            trailing_padding.load(f);
            f.instruction(&Instruction::I32Const(2));
            f.instruction(&Instruction::I32Add);
            f.instruction(&Instruction::I32Add);
            extra.store(f);
            output.reserve(accumulator, extra, overflow, s, f);
        } else {
            spare.load(f);
            f.instruction(&Instruction::I32Eqz);
            self.open_frame(ControlFrameKind::If, f);
            end.load(f);
            index.load(f);
            f.instruction(&Instruction::I32Sub);
            trailing_padding.load(f);
            f.instruction(&Instruction::I32Const(17));
            f.instruction(&Instruction::I32Add);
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
        }
        json_i32(hex, 92, f);
        output.push_utf16_unchecked(hex, s, f);
        output.push_utf16_unchecked(unit, s, f);
        self.emit_branch_to_target(next, f);
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);
        // The slow scan can also leave a verbatim BMP unit here.
        unit.load(f);
        f.instruction(&Instruction::I32Const(0x20));
        f.instruction(&Instruction::I32Sub);
        f.instruction(&Instruction::I32Const(0xd800 - 0x20));
        f.instruction(&Instruction::I32LtU);
        unit.load(f);
        f.instruction(&Instruction::I32Const(0xe000));
        f.instruction(&Instruction::I32GeU);
        f.instruction(&Instruction::I32Or);
        self.open_frame(ControlFrameKind::If, f);
        output.push_utf16_unchecked(unit, s, f);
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
        end.load(f);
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
        output.push_utf16_unchecked(unit, s, f);
        output.push_utf16_unchecked(next_unit, s, f);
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
        end.load(f);
        index.load(f);
        f.instruction(&Instruction::I32Sub);
        trailing_padding.load(f);
        f.instruction(&Instruction::I32Add);
        extra.load(f);
        f.instruction(&Instruction::I32Add);
        extra.store(f);
        output.reserve(accumulator, extra, overflow, s, f);
        json_i32(spare, 0, f);
        json_i32(hex, 92, f);
        output.push_utf16_unchecked(hex, s, f);
        escape.load(f);
        self.open_frame(ControlFrameKind::If, f);
        output.push_utf16_unchecked(escape, s, f);
        f.instruction(&Instruction::Else);
        json_i32(hex, 117, f);
        output.push_utf16_unchecked(hex, s, f);
        if pruned {
            let shift = s.reserve_i32_local(f);
            json_i32(shift, 12, f);
            let hex_loop = self.open_frame(ControlFrameKind::Loop, f);
            unit.load(f);
            shift.load(f);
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
            output.push_utf16_unchecked(hex, s, f);
            shift.load(f);
            f.instruction(&Instruction::I32Const(4));
            f.instruction(&Instruction::I32Sub);
            shift.store(f);
            shift.load(f);
            f.instruction(&Instruction::I32Const(0));
            f.instruction(&Instruction::I32GeS);
            self.emit_branch_if_to_target(hex_loop, f);
            self.pop_control(ControlFrameKind::Loop);
            f.instruction(&Instruction::End);
            s.release_i32_local(shift, f);
        } else {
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
                output.push_utf16_unchecked(hex, s, f);
            }
        }
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);
        self.emit_branch_to_target(next, f);
        self.pop_control(ControlFrameKind::Loop);
        f.instruction(&Instruction::End);
        self.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);
        s.release_i32_local(end, f);
        s.release_i32_local(index, f);
        units.clear(f);

        self.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);

        json_i32(unit, 34, f);
        output.push_ascii(unit, s, f);
        member.load(f);
        self.open_frame(ControlFrameKind::If, f);
        json_i32(unit, 58, f);
        output.push_ascii(unit, s, f);
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);
        s.release_i32_local(trailing_padding, f);
        for local in [spare, extra, hex, escape, next_unit, unit, length] {
            s.release_i32_local(local, f);
        }
    }

    /// Latin-1 variant: appends the next plain byte run directly into the
    /// Latin-1 accumulator (`bytes != null`) using 16B SIMD `JsonPlainRunLatin1`,
    /// leaving the first control byte / `"` / `\` in `unit` or branching to `done`.
    /// Quotes `bytes[index..end]` directly into `output`, either in Latin-1 mode
    /// (`dst_utf16 == false`) or directly widening into an already-UTF-16
    /// accumulator (`dst_utf16 == true`) with zero temporary `CodeUnitArray`.
    #[allow(clippy::too_many_arguments)]
    fn emit_json_quote_latin1_loop(
        &mut self,
        accumulator: &GcLocal<StringAccumulator>,
        output: &StringAccumulatorCursor,
        bytes: &GcLocal<ByteArray>,
        index: I32Local,
        end: I32Local,
        trailing_padding: I32Local,
        unit: I32Local,
        escape: I32Local,
        hex: I32Local,
        extra: I32Local,
        spare: I32Local,
        overflow: crate::LabelDepth,
        dst_utf16: bool,
        f: &mut Function,
    ) {
        let s = self.runtime_schema();
        let push = |v: I32Local, f: &mut Function| {
            if dst_utf16 {
                output.push_utf16_unchecked(v, s, f);
            } else {
                output.push_latin1_unchecked(v, s, f);
            }
        };
        let done = self.open_frame(ControlFrameKind::Block, f);
        json_i32(spare, 0, f);
        let next = self.open_frame(ControlFrameKind::Loop, f);
        self.emit_json_quote_plain_prefix_latin1_mode(
            output, bytes, end, index, unit, done, dst_utf16, f,
        );
        index.load(f);
        f.instruction(&Instruction::I32Const(1));
        f.instruction(&Instruction::I32Add);
        index.store(f);
        unit.load(f);
        f.instruction(&Instruction::I32Const(34));
        f.instruction(&Instruction::I32Eq);
        unit.load(f);
        f.instruction(&Instruction::I32Const(92));
        f.instruction(&Instruction::I32Eq);
        f.instruction(&Instruction::I32Or);
        self.open_frame(ControlFrameKind::If, f);
        spare.load(f);
        f.instruction(&Instruction::I32Eqz);
        self.open_frame(ControlFrameKind::If, f);
        end.load(f);
        index.load(f);
        f.instruction(&Instruction::I32Sub);
        trailing_padding.load(f);
        f.instruction(&Instruction::I32Const(17));
        f.instruction(&Instruction::I32Add);
        f.instruction(&Instruction::I32Add);
        extra.store(f);
        json_i32(spare, 15, f);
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
        push(hex, f);
        push(unit, f);
        self.emit_branch_to_target(next, f);
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);

        // Remaining stop bytes for Latin-1 are strictly control bytes `< 0x20`.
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
        json_i32(extra, 6, f);
        escape.load(f);
        self.open_frame(ControlFrameKind::If, f);
        json_i32(extra, 2, f);
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);
        end.load(f);
        index.load(f);
        f.instruction(&Instruction::I32Sub);
        trailing_padding.load(f);
        f.instruction(&Instruction::I32Add);
        extra.load(f);
        f.instruction(&Instruction::I32Add);
        extra.store(f);
        output.reserve(accumulator, extra, overflow, s, f);
        json_i32(spare, 0, f);
        json_i32(hex, 92, f);
        push(hex, f);
        escape.load(f);
        self.open_frame(ControlFrameKind::If, f);
        push(escape, f);
        f.instruction(&Instruction::Else);
        json_i32(hex, 117, f);
        push(hex, f);
        json_i32(hex, 48, f);
        push(hex, f);
        push(hex, f);
        unit.load(f);
        f.instruction(&Instruction::I32Const(4));
        f.instruction(&Instruction::I32ShrU);
        f.instruction(&Instruction::I32Const(48));
        f.instruction(&Instruction::I32Add);
        hex.store(f);
        push(hex, f);
        unit.load(f);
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
        push(hex, f);
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);
        self.emit_branch_to_target(next, f);
        self.pop_control(ControlFrameKind::Loop);
        f.instruction(&Instruction::End);
        self.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);
    }

    #[allow(clippy::too_many_arguments)]
    fn emit_json_quote_plain_prefix_latin1_mode(
        &mut self,
        output: &StringAccumulatorCursor,
        bytes: &GcLocal<ByteArray>,
        end: I32Local,
        index: I32Local,
        unit: I32Local,
        done: ControlTarget,
        dst_utf16: bool,
        f: &mut Function,
    ) {
        let s = self.runtime_schema();
        index.load(f);
        end.load(f);
        f.instruction(&Instruction::I32GeU);
        self.emit_branch_if_to_target(done, f);
        let finished = self.open_frame(ControlFrameKind::Block, f);
        let special = self.open_frame(ControlFrameKind::Block, f);
        for _ in 0..6 {
            s.array_type::<ByteArray>()
                .read(bytes, index, s, f)
                .store(unit, f);
            self.emit_json_quote_stop_byte(unit, special, f);
            if dst_utf16 {
                output.push_utf16_unchecked(unit, s, f);
            } else {
                output.push_latin1_unchecked(unit, s, f);
            }
            index.load(f);
            f.instruction(&Instruction::I32Const(1));
            f.instruction(&Instruction::I32Add);
            index.store(f);
            index.load(f);
            end.load(f);
            f.instruction(&Instruction::I32GeU);
            self.emit_branch_if_to_target(done, f);
        }
        if let Some(base) = self.runtime_helper_base {
            end.load(f);
            index.load(f);
            f.instruction(&Instruction::I32Sub);
            f.instruction(&Instruction::I32Const(16));
            f.instruction(&Instruction::I32GeU);
            self.open_frame(ControlFrameKind::If, f);
            if dst_utf16 {
                let stop_at = s.reserve_i32_local(f);
                let run_len = s.reserve_i32_local(f);
                s.call_helper(
                    crate::runtime_helpers::JsonParsePlainRunLatin1Arguments::new(
                        bytes, index, end,
                    ),
                    base,
                    f,
                )
                .store(stop_at, f);
                stop_at.load(f);
                index.load(f);
                f.instruction(&Instruction::I32Sub);
                run_len.store(f);
                run_len.load(f);
                self.open_frame(ControlFrameKind::If, f);
                output.append_reserved_bytes_as_utf16(bytes, index, run_len, Some(base), s, f);
                self.pop_control(ControlFrameKind::If);
                f.instruction(&Instruction::End);
                stop_at.load(f);
                index.store(f);
                s.release_i32_local(run_len, f);
                s.release_i32_local(stop_at, f);
            } else {
                output.append_json_plain_run_latin1(bytes, index, end, base, s, f);
            }
            index.load(f);
            end.load(f);
            f.instruction(&Instruction::I32GeU);
            self.emit_branch_if_to_target(done, f);
            s.array_type::<ByteArray>()
                .read(bytes, index, s, f)
                .store(unit, f);
            self.emit_branch_to_target(finished, f);
            self.pop_control(ControlFrameKind::If);
            f.instruction(&Instruction::End);
        }
        let start = s.reserve_i32_local(f);
        let count = s.reserve_i32_local(f);
        index.load(f);
        start.store(f);
        let scanned = self.open_frame(ControlFrameKind::Block, f);
        let scan = self.open_frame(ControlFrameKind::Loop, f);
        s.array_type::<ByteArray>()
            .read(bytes, index, s, f)
            .store(unit, f);
        self.emit_json_quote_stop_byte(unit, scanned, f);
        index.load(f);
        f.instruction(&Instruction::I32Const(1));
        f.instruction(&Instruction::I32Add);
        index.store(f);
        index.load(f);
        end.load(f);
        f.instruction(&Instruction::I32LtU);
        self.emit_branch_if_to_target(scan, f);
        self.pop_control(ControlFrameKind::Loop);
        f.instruction(&Instruction::End);
        self.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);
        index.load(f);
        start.load(f);
        f.instruction(&Instruction::I32Sub);
        count.store(f);
        count.load(f);
        self.open_frame(ControlFrameKind::If, f);
        if dst_utf16 {
            output.append_reserved_bytes_as_utf16(
                bytes,
                start,
                count,
                self.runtime_helper_base,
                s,
                f,
            );
        } else {
            output.append_reserved_bytes(bytes, start, count, s, f);
        }
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);
        s.release_i32_local(count, f);
        s.release_i32_local(start, f);
        index.load(f);
        end.load(f);
        f.instruction(&Instruction::I32GeU);
        self.emit_branch_if_to_target(done, f);
        self.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);
        self.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);
    }

    pub(crate) fn emit_json_quote_stop_byte(
        &mut self,
        byte: I32Local,
        stop: ControlTarget,
        f: &mut Function,
    ) {
        byte.load(f);
        f.instruction(&Instruction::I32Const(0x20));
        f.instruction(&Instruction::I32LtU);
        self.emit_branch_if_to_target(stop, f);
        for escaped in [b'"', b'\\'] {
            byte.load(f);
            f.instruction(&Instruction::I32Const(i32::from(escaped)));
            f.instruction(&Instruction::I32Eq);
            self.emit_branch_if_to_target(stop, f);
        }
    }

    /// Append the next plain run, then leave its first special unit in `unit`
    /// or branch to `done` at the end of the string.
    #[allow(clippy::too_many_arguments)]
    fn emit_json_quote_plain_prefix(
        &mut self,
        output: &StringAccumulatorCursor,
        units: &GcLocal<CodeUnitArray>,
        length: I32Local,
        index: I32Local,
        unit: I32Local,
        done: ControlTarget,
        f: &mut Function,
    ) {
        let s = self.runtime_schema();
        index.load(f);
        length.load(f);
        f.instruction(&Instruction::I32GeU);
        self.emit_branch_if_to_target(done, f);
        if self.is_pruned_for_size() {
            if let Some(base) = self.runtime_helper_base {
                output.append_json_plain_run(units, index, length, base, s, f);
                index.load(f);
                length.load(f);
                f.instruction(&Instruction::I32GeU);
                self.emit_branch_if_to_target(done, f);
                s.array_type::<CodeUnitArray>()
                    .read(units, index, s, f)
                    .store(unit, f);
                return;
            }
        }
        let finished = self.open_frame(ControlFrameKind::Block, f);
        // Short runs between escapes are common in JSON embedded in strings.
        // Store their units as they are read, avoiding a second pass over them.
        let special = self.open_frame(ControlFrameKind::Block, f);
        for _ in 0..6 {
            s.array_type::<CodeUnitArray>()
                .read(units, index, s, f)
                .store(unit, f);
            self.emit_json_quote_stop_latin1(unit, special, f);
            output.push_utf16_unchecked(unit, s, f);
            index.load(f);
            f.instruction(&Instruction::I32Const(1));
            f.instruction(&Instruction::I32Add);
            index.store(f);
            index.load(f);
            length.load(f);
            f.instruction(&Instruction::I32GeU);
            self.emit_branch_if_to_target(done, f);
        }
        if let Some(base) = self.runtime_helper_base {
            // Once a plain run clears the 6-unit inline prefix with at least
            // 16 units remaining, delegate to the SIMD-accelerated JsonPlainRun
            // helper, which scans ASCII, Latin-1 and non-surrogate BMP in
            // 8-unit chunks and bulk-copies the plain span into the accumulator.
            length.load(f);
            index.load(f);
            f.instruction(&Instruction::I32Sub);
            f.instruction(&Instruction::I32Const(16));
            f.instruction(&Instruction::I32GeU);
            self.open_frame(ControlFrameKind::If, f);
            output.append_json_plain_run(units, index, length, base, s, f);
            index.load(f);
            length.load(f);
            f.instruction(&Instruction::I32GeU);
            self.emit_branch_if_to_target(done, f);
            s.array_type::<CodeUnitArray>()
                .read(units, index, s, f)
                .store(unit, f);
            self.emit_branch_to_target(finished, f);
            self.pop_control(ControlFrameKind::If);
            f.instruction(&Instruction::End);
        }
        let start = s.reserve_i32_local(f);
        let count = s.reserve_i32_local(f);
        index.load(f);
        start.store(f);
        let scanned = self.open_frame(ControlFrameKind::Block, f);
        let scan = self.open_frame(ControlFrameKind::Loop, f);
        s.array_type::<CodeUnitArray>()
            .read(units, index, s, f)
            .store(unit, f);
        self.emit_json_quote_stop_latin1(unit, scanned, f);
        index.load(f);
        f.instruction(&Instruction::I32Const(1));
        f.instruction(&Instruction::I32Add);
        index.store(f);
        index.load(f);
        length.load(f);
        f.instruction(&Instruction::I32LtU);
        self.emit_branch_if_to_target(scan, f);
        self.pop_control(ControlFrameKind::Loop);
        f.instruction(&Instruction::End);
        self.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);
        index.load(f);
        start.load(f);
        f.instruction(&Instruction::I32Sub);
        count.store(f);
        count.load(f);
        self.open_frame(ControlFrameKind::If, f);
        output.append_reserved_span(units, start, count, s, f);
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);
        s.release_i32_local(count, f);
        s.release_i32_local(start, f);
        index.load(f);
        length.load(f);
        f.instruction(&Instruction::I32GeU);
        self.emit_branch_if_to_target(done, f);
        self.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);
        if let Some(base) = self.runtime_helper_base {
            // The helper handles non-Latin-1 runs and stops before a surrogate
            // so the escape loop can distinguish pairs from lone surrogates.
            unit.load(f);
            f.instruction(&Instruction::I32Const(0x100));
            f.instruction(&Instruction::I32GeU);
            self.open_frame(ControlFrameKind::If, f);
            output.append_json_plain_run(units, index, length, base, s, f);
            index.load(f);
            length.load(f);
            f.instruction(&Instruction::I32GeU);
            self.emit_branch_if_to_target(done, f);
            s.array_type::<CodeUnitArray>()
                .read(units, index, s, f)
                .store(unit, f);
            self.pop_control(ControlFrameKind::If);
            f.instruction(&Instruction::End);
        }
        self.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);
    }

    pub(crate) fn emit_json_quote_stop_latin1(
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
