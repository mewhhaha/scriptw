use super::*;

/// Decode emits at most one UTF-16 code unit per input unit. Cap speculative
/// storage at 512 bytes of code units so long inputs still size before allocating.
const SHORT_URI_DECODE_UNITS: i32 = 256;

struct UriDecodeSink<'a> {
    written: I64Local,
    capacity: I32Local,
    construction: &'a StringConstruction,
}

impl UriDecodeSink<'_> {
    fn unit(&self, unit: I64Local, s: &RuntimeSchema, f: &mut Function) {
        self.capacity.load(f);
        f.instruction(&Instruction::If(BlockType::Empty));
        let index = s.reserve_i32_local(f);
        let value = s.reserve_i32_local(f);
        self.written.load(f);
        f.instruction(&Instruction::I32WrapI64);
        index.store(f);
        unit.load(f);
        f.instruction(&Instruction::I32WrapI64);
        value.store(f);
        self.construction.write(index, value, s, f);
        s.release_i32_local(value, f);
        s.release_i32_local(index, f);
        f.instruction(&Instruction::End);
        self.written.load(f);
        f.instruction(&Instruction::I64Const(1));
        f.instruction(&Instruction::I64Add);
        self.written.store(f);
    }
}

impl FunctionBuilder<'_> {
    pub(super) fn emit_uri_decode(
        &mut self,
        kind: UriCodecKind,
        input: &GcLocal<StringValue>,
        units: &GcLocal<CodeUnitArray>,
        length: I64Local,
        output: &CompletionLocals,
        exit: ControlTarget,
        f: &mut Function,
    ) -> Result<(), EmitError> {
        let s = self.runtime_schema();
        let zero = s.reserve_i32_local(f);
        let extent = s.reserve_i32_local(f);
        let percent = s.reserve_i32_local(f);
        let first_escape = s.reserve_i32_local(f);
        zero.set_constant(0, f);
        length.load(f);
        f.instruction(&Instruction::I32WrapI64);
        extent.store(f);
        percent.set_constant(i32::from(b'%'), f);
        s.call_helper(
            crate::runtime_helpers::CodeUnitFindArguments::new(units, zero, extent, percent),
            self.runtime_helper_base()?,
            f,
        )
        .store(first_escape, f);
        s.release_i32_local(percent, f);

        // Only escapes can change the input or throw. Keep the existing
        // percent-free shortcut and start the decoder at the first escape.
        first_escape.load(f);
        extent.load(f);
        f.instruction(&Instruction::I32GeU);
        self.open_frame(ControlFrameKind::If, f);
        output.value().set_reference(input, s, f);
        output.set_kind(CompletionKind::Normal, f);
        self.emit_branch_to_target(exit, f);
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);

        let capacity = s.reserve_i32_local(f);
        extent.load(f);
        zero.load(f);
        extent.load(f);
        f.instruction(&Instruction::I32Const(SHORT_URI_DECODE_UNITS));
        f.instruction(&Instruction::I32LeU);
        f.instruction(&Instruction::Select);
        capacity.store(f);

        let index = s.reserve_i64_local(f);
        let written = s.reserve_i64_local(f);
        let slot = s.reserve_gc_local(f);
        slot.hold_null_until_initialized(s, f);
        let complete = self.open_frame(ControlFrameKind::Block, f);
        let pass = self.open_frame(ControlFrameKind::Loop, f);
        // Capacity zero means count only. A percent-bearing string cannot
        // decode to zero units. On long inputs, the second pass uses exactly
        // the size counted by the first pass through this same scanner.
        capacity.load(f);
        self.open_frame(ControlFrameKind::If, f);
        let construction = StringConstruction::allocate(s, slot, capacity, f);
        first_escape.load(f);
        self.open_frame(ControlFrameKind::If, f);
        construction.copy_units_from(zero, units, first_escape, s, f);
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);

        first_escape.load(f);
        f.instruction(&Instruction::I64ExtendI32U);
        index.store(f);
        index.load(f);
        written.store(f);
        self.emit_uri_decode_pass(
            kind,
            units,
            length,
            index,
            &UriDecodeSink {
                written,
                capacity,
                construction: &construction,
            },
            output,
            exit,
            f,
        )?;
        capacity.load(f);
        self.emit_branch_if_to_target(complete, f);
        written.load(f);
        f.instruction(&Instruction::I64Const(crate::gc_types::MAX_STRING_LENGTH));
        f.instruction(&Instruction::I64GtU);
        self.open_frame(ControlFrameKind::If, f);
        self.emit_throw_current_function_realm_range_error(
            RuntimeErrorMessage::STRING_LENGTH_EXCEEDS_IMPLEMENTATION_LIMIT,
            output,
            f,
        )?;
        self.emit_branch_to_target(exit, f);
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);
        written.load(f);
        f.instruction(&Instruction::I32WrapI64);
        capacity.store(f);
        self.emit_branch_to_target(pass, f);
        self.pop_control(ControlFrameKind::Loop);
        f.instruction(&Instruction::End);
        self.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);

        // The long result is already exact. A short buffer can have unused
        // capacity when an escape contracted.
        written.load(f);
        f.instruction(&Instruction::I32WrapI64);
        extent.store(f);
        let result = s
            .reserve_gc_local(f)
            .initialize(construction.publish_prefix(extent, s, f), f);
        output.value().set_reference(&result, s, f);
        output.set_kind(CompletionKind::Normal, f);
        result.clear(f);
        s.release_i64_local(written, f);
        s.release_i64_local(index, f);
        s.release_i32_local(capacity, f);
        s.release_i32_local(first_escape, f);
        s.release_i32_local(extent, f);
        s.release_i32_local(zero, f);
        Ok(())
    }

    fn emit_uri_decode_pass(
        &mut self,
        kind: UriCodecKind,
        units: &GcLocal<CodeUnitArray>,
        length: I64Local,
        index: I64Local,
        sink: &UriDecodeSink<'_>,
        output: &CompletionLocals,
        exit: ControlTarget,
        f: &mut Function,
    ) -> Result<(), EmitError> {
        let s = self.runtime_schema();
        let unit = s.reserve_i64_local(f);
        let first = s.reserve_i64_local(f);
        let cp = s.reserve_i64_local(f);
        let finished = self.open_frame(ControlFrameKind::Block, f);
        let traversal = self.open_frame(ControlFrameKind::Loop, f);
        index.load(f);
        length.load(f);
        f.instruction(&Instruction::I64GeU);
        self.emit_branch_if_to_target(finished, f);
        self.emit_uri_unit(units, index, unit, f);
        unit.load(f);
        f.instruction(&Instruction::I64Const(i64::from(b'%')));
        f.instruction(&Instruction::I64Eq);
        f.instruction(&Instruction::If(BlockType::Empty));
        self.emit_uri_parse_octet(units, length, index, first, output, exit, f)?;
        first.load(f);
        f.instruction(&Instruction::I64Const(0x80));
        f.instruction(&Instruction::I64LtU);
        f.instruction(&Instruction::If(BlockType::Empty));
        if matches!(kind, UriCodecKind::Uri) {
            // A reserved escape's two validated hex digits will be copied as
            // literal units by the next two iterations, preserving their case.
            emit_uri_reserved(first, f);
            f.instruction(&Instruction::I32Eqz);
            f.instruction(&Instruction::If(BlockType::Empty));
        }
        first.load(f);
        unit.store(f);
        self.emit_increment_local(index, 2, f);
        if matches!(kind, UriCodecKind::Uri) {
            f.instruction(&Instruction::End);
        }
        f.instruction(&Instruction::Else);
        self.emit_uri_decode_utf8(units, length, index, first, cp, output, exit, f)?;
        self.emit_increment_local(index, -1, f);
        cp.load(f);
        f.instruction(&Instruction::I64Const(0xffff));
        f.instruction(&Instruction::I64GtU);
        f.instruction(&Instruction::If(BlockType::Empty));
        cp.load(f);
        f.instruction(&Instruction::I64Const(0x10000));
        f.instruction(&Instruction::I64Sub);
        f.instruction(&Instruction::I64Const(10));
        f.instruction(&Instruction::I64ShrU);
        f.instruction(&Instruction::I64Const(0xd800));
        f.instruction(&Instruction::I64Add);
        unit.store(f);
        sink.unit(unit, s, f);
        cp.load(f);
        f.instruction(&Instruction::I64Const(0x3ff));
        f.instruction(&Instruction::I64And);
        f.instruction(&Instruction::I64Const(0xdc00));
        f.instruction(&Instruction::I64Add);
        cp.store(f);
        f.instruction(&Instruction::End);
        cp.load(f);
        unit.store(f);
        f.instruction(&Instruction::End);
        f.instruction(&Instruction::End);
        sink.unit(unit, s, f);
        self.emit_increment_local(index, 1, f);
        self.emit_branch_to_target(traversal, f);
        self.pop_control(ControlFrameKind::Loop);
        f.instruction(&Instruction::End);
        self.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);
        s.release_i64_local(cp, f);
        s.release_i64_local(first, f);
        s.release_i64_local(unit, f);
        Ok(())
    }

    fn emit_uri_parse_octet(
        &mut self,
        units: &GcLocal<CodeUnitArray>,
        length: I64Local,
        index: I64Local,
        octet: I64Local,
        output: &CompletionLocals,
        exit: ControlTarget,
        f: &mut Function,
    ) -> Result<(), EmitError> {
        let s = self.runtime_schema();
        let next = s.reserve_i64_local(f);
        let unit = s.reserve_i64_local(f);
        let first = s.reserve_i64_local(f);
        let last = s.reserve_i64_local(f);
        index.load(f);
        f.instruction(&Instruction::I64Const(3));
        f.instruction(&Instruction::I64Add);
        length.load(f);
        f.instruction(&Instruction::I64GtU);
        self.emit_uri_error_if(
            RuntimeErrorMessage::URI_CONTAINS_AN_INCOMPLETE_PERCENT_ESCAPE,
            output,
            exit,
            f,
        )?;
        for (delta, digit) in [(1, first), (2, last)] {
            index.load(f);
            f.instruction(&Instruction::I64Const(delta));
            f.instruction(&Instruction::I64Add);
            next.store(f);
            self.emit_uri_unit(units, next, unit, f);
            self.emit_uri_hex_digit(unit, digit, f);
        }
        first.load(f);
        f.instruction(&Instruction::I64Const(0));
        f.instruction(&Instruction::I64LtS);
        last.load(f);
        f.instruction(&Instruction::I64Const(0));
        f.instruction(&Instruction::I64LtS);
        f.instruction(&Instruction::I32Or);
        self.emit_uri_error_if(
            RuntimeErrorMessage::URI_PERCENT_ESCAPE_CONTAINS_A_NON_HEX_DIGIT,
            output,
            exit,
            f,
        )?;
        first.load(f);
        f.instruction(&Instruction::I64Const(4));
        f.instruction(&Instruction::I64Shl);
        last.load(f);
        f.instruction(&Instruction::I64Or);
        octet.store(f);
        for local in [last, first, unit, next] {
            s.release_i64_local(local, f);
        }
        Ok(())
    }

    fn emit_uri_decode_utf8(
        &mut self,
        units: &GcLocal<CodeUnitArray>,
        length: I64Local,
        index: I64Local,
        first: I64Local,
        cp: I64Local,
        output: &CompletionLocals,
        exit: ControlTarget,
        f: &mut Function,
    ) -> Result<(), EmitError> {
        let s = self.runtime_schema();
        let width = s.reserve_i64_local(f);
        let minimum = s.reserve_i64_local(f);
        let part = s.reserve_i64_local(f);
        let j = s.reserve_i64_local(f);
        f.instruction(&Instruction::I64Const(0));
        width.store(f);
        for (lo, hi, n, mask, min) in [
            (0xc2, 0xdf, 2, 0x1f, 0x80),
            (0xe0, 0xef, 3, 0x0f, 0x800),
            (0xf0, 0xf4, 4, 0x07, 0x10000),
        ] {
            first.load(f);
            f.instruction(&Instruction::I64Const(lo));
            f.instruction(&Instruction::I64GeU);
            first.load(f);
            f.instruction(&Instruction::I64Const(hi));
            f.instruction(&Instruction::I64LeU);
            f.instruction(&Instruction::I32And);
            f.instruction(&Instruction::If(BlockType::Empty));
            f.instruction(&Instruction::I64Const(n));
            width.store(f);
            f.instruction(&Instruction::I64Const(min));
            minimum.store(f);
            first.load(f);
            f.instruction(&Instruction::I64Const(mask));
            f.instruction(&Instruction::I64And);
            cp.store(f);
            f.instruction(&Instruction::End);
        }
        width.load(f);
        f.instruction(&Instruction::I64Eqz);
        self.emit_uri_error_if(
            RuntimeErrorMessage::URI_PERCENT_ENCODING_STARTS_WITH_AN_INVALID_UTF_8_BYTE,
            output,
            exit,
            f,
        )?;
        self.emit_increment_local(index, 3, f);
        f.instruction(&Instruction::I64Const(1));
        j.store(f);
        let complete = self.open_frame(ControlFrameKind::Block, f);
        let continuation = self.open_frame(ControlFrameKind::Loop, f);
        j.load(f);
        width.load(f);
        f.instruction(&Instruction::I64GeU);
        self.emit_branch_if_to_target(complete, f);
        index.load(f);
        length.load(f);
        f.instruction(&Instruction::I64GeU);
        self.emit_uri_error_if(
            RuntimeErrorMessage::URI_CONTAINS_AN_INCOMPLETE_PERCENT_ESCAPE,
            output,
            exit,
            f,
        )?;
        self.emit_uri_unit(units, index, part, f);
        part.load(f);
        f.instruction(&Instruction::I64Const(37));
        f.instruction(&Instruction::I64Ne);
        self.emit_uri_error_if(
            RuntimeErrorMessage::URI_UTF_8_CONTINUATION_BYTE_IS_NOT_PERCENT_ESCAPED,
            output,
            exit,
            f,
        )?;
        self.emit_uri_parse_octet(units, length, index, part, output, exit, f)?;
        part.load(f);
        f.instruction(&Instruction::I64Const(0x80));
        f.instruction(&Instruction::I64LtU);
        part.load(f);
        f.instruction(&Instruction::I64Const(0xbf));
        f.instruction(&Instruction::I64GtU);
        f.instruction(&Instruction::I32Or);
        self.emit_uri_error_if(
            RuntimeErrorMessage::URI_PERCENT_ENCODING_CONTAINS_AN_INVALID_UTF_8_CONTINUATION_BYTE,
            output,
            exit,
            f,
        )?;
        cp.load(f);
        f.instruction(&Instruction::I64Const(6));
        f.instruction(&Instruction::I64Shl);
        part.load(f);
        f.instruction(&Instruction::I64Const(0x3f));
        f.instruction(&Instruction::I64And);
        f.instruction(&Instruction::I64Or);
        cp.store(f);
        self.emit_increment_local(index, 3, f);
        self.emit_increment_local(j, 1, f);
        self.emit_branch_to_target(continuation, f);
        self.pop_control(ControlFrameKind::Loop);
        f.instruction(&Instruction::End);
        self.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);
        cp.load(f);
        minimum.load(f);
        f.instruction(&Instruction::I64LtU);
        cp.load(f);
        f.instruction(&Instruction::I64Const(0x10ffff));
        f.instruction(&Instruction::I64GtU);
        f.instruction(&Instruction::I32Or);
        cp.load(f);
        f.instruction(&Instruction::I64Const(0xd800));
        f.instruction(&Instruction::I64GeU);
        cp.load(f);
        f.instruction(&Instruction::I64Const(0xdfff));
        f.instruction(&Instruction::I64LeU);
        f.instruction(&Instruction::I32And);
        f.instruction(&Instruction::I32Or);
        self.emit_uri_error_if(
            RuntimeErrorMessage::URI_PERCENT_ENCODING_IS_NOT_A_SHORTEST_FORM_UNICODE_SCALAR,
            output,
            exit,
            f,
        )?;
        for local in [j, part, minimum, width] {
            s.release_i64_local(local, f);
        }
        Ok(())
    }
}

fn emit_uri_reserved(octet: I64Local, f: &mut Function) {
    const FIRST: u8 = b'#';
    const LAST: u8 = b'@';
    const RESERVED: &[u8] = b";/?:@&=+$,#";
    const MASK: i64 = {
        let mut mask = 0;
        let mut index = 0;
        while index < RESERVED.len() {
            mask |= 1_i64 << (RESERVED[index] - FIRST);
            index += 1;
        }
        mask
    };
    f.instruction(&Instruction::I64Const(MASK));
    octet.load(f);
    f.instruction(&Instruction::I64Const(i64::from(FIRST)));
    f.instruction(&Instruction::I64Sub);
    f.instruction(&Instruction::I64ShrU);
    f.instruction(&Instruction::I32WrapI64);
    f.instruction(&Instruction::I32Const(1));
    f.instruction(&Instruction::I32And);
    octet.load(f);
    f.instruction(&Instruction::I64Const(i64::from(FIRST)));
    f.instruction(&Instruction::I64Sub);
    f.instruction(&Instruction::I64Const(i64::from(LAST - FIRST)));
    f.instruction(&Instruction::I64LeU);
    f.instruction(&Instruction::I32And);
}
