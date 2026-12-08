//! Six global codecs own one immutable UTF-16 input and a whole completion.
use super::super::*;
use crate::gc_types::*;

mod decode;

// The scope is private to the complete native family. Both directions consume
// it exhaustively; there is no public raw codec or string-payload adapter.
enum UriCodecKind {
    Uri,
    Component,
}
enum UriBuiltin {
    Transform(UriTransform),
    Decode(UriCodecKind),
}
enum UriTransform {
    Escape,
    Unescape,
    Encode(UriCodecKind),
}

/// Count and fill traverse the same immutable input. The first pass validates
/// every malformed URI route before the exact-length result is allocated.
struct UriSink<'a> {
    position: I64Local,
    construction: Option<&'a StringConstruction>,
}
impl UriSink<'_> {
    fn unit(&self, unit: I64Local, s: &RuntimeSchema, f: &mut Function) {
        if let Some(construction) = self.construction {
            let index = s.reserve_i32_local(f);
            let value = s.reserve_i32_local(f);
            self.position.load(f);
            f.instruction(&Instruction::I32WrapI64);
            index.store(f);
            unit.load(f);
            f.instruction(&Instruction::I32WrapI64);
            value.store(f);
            construction.write(index, value, s, f);
            s.release_i32_local(value, f);
            s.release_i32_local(index, f);
        }
        self.position.load(f);
        f.instruction(&Instruction::I64Const(1));
        f.instruction(&Instruction::I64Add);
        self.position.store(f);
    }
    fn literal(&self, text: &str, s: &RuntimeSchema, f: &mut Function) {
        let unit = s.reserve_i64_local(f);
        for c in text.encode_utf16() {
            f.instruction(&Instruction::I64Const(i64::from(c)));
            unit.store(f);
            self.unit(unit, s, f);
        }
        s.release_i64_local(unit, f);
    }
    fn hex(&self, value: I64Local, digits: u32, s: &RuntimeSchema, f: &mut Function) {
        let digit = s.reserve_i64_local(f);
        for shift in (0..digits).rev().map(|n| n * 4) {
            value.load(f);
            f.instruction(&Instruction::I64Const(i64::from(shift)));
            f.instruction(&Instruction::I64ShrU);
            f.instruction(&Instruction::I64Const(15));
            f.instruction(&Instruction::I64And);
            digit.store(f);
            digit.load(f);
            f.instruction(&Instruction::I64Const(10));
            f.instruction(&Instruction::I64LtU);
            f.instruction(&Instruction::If(BlockType::Result(ValType::I64)));
            digit.load(f);
            f.instruction(&Instruction::I64Const(48));
            f.instruction(&Instruction::I64Add);
            f.instruction(&Instruction::Else);
            digit.load(f);
            f.instruction(&Instruction::I64Const(55));
            f.instruction(&Instruction::I64Add);
            f.instruction(&Instruction::End);
            digit.store(f);
            self.unit(digit, s, f);
        }
        s.release_i64_local(digit, f);
    }
    fn octet(&self, octet: I64Local, s: &RuntimeSchema, f: &mut Function) {
        self.literal("%", s, f);
        self.hex(octet, 2, s, f);
    }
}

impl FunctionBuilder<'_> {
    fn emit_uri_error_if(
        &mut self,
        message: RuntimeErrorMessage,
        output: &CompletionLocals,
        exit: ControlTarget,
        f: &mut Function,
    ) -> Result<(), EmitError> {
        self.open_frame(ControlFrameKind::If, f);
        self.emit_throw_current_function_realm_uri_error(message, output, f)?;
        self.emit_branch_to_target(exit, f);
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);
        Ok(())
    }
    fn emit_uri_unit(
        &self,
        units: &GcLocal<CodeUnitArray>,
        index: I64Local,
        out: I64Local,
        f: &mut Function,
    ) {
        let s = self.runtime_schema();
        let i = s.reserve_i32_local(f);
        let u = s.reserve_i32_local(f);
        index.load(f);
        f.instruction(&Instruction::I32WrapI64);
        i.store(f);
        s.array_type::<CodeUnitArray>()
            .read(units, i, s, f)
            .store(u, f);
        u.load(f);
        f.instruction(&Instruction::I64ExtendI32U);
        out.store(f);
        s.release_i32_local(u, f);
        s.release_i32_local(i, f);
    }
    fn emit_uri_membership(
        &self,
        unit: I64Local,
        punctuation: &[u8],
        ascii_word: bool,
        f: &mut Function,
    ) {
        f.instruction(&Instruction::I32Const(0));
        if ascii_word {
            for (lo, hi) in [(b'A', b'Z'), (b'a', b'z'), (b'0', b'9')] {
                unit.load(f);
                f.instruction(&Instruction::I64Const(i64::from(lo)));
                f.instruction(&Instruction::I64GeU);
                unit.load(f);
                f.instruction(&Instruction::I64Const(i64::from(hi)));
                f.instruction(&Instruction::I64LeU);
                f.instruction(&Instruction::I32And);
                f.instruction(&Instruction::I32Or);
            }
            unit.load(f);
            f.instruction(&Instruction::I64Const(95));
            f.instruction(&Instruction::I64Eq);
            f.instruction(&Instruction::I32Or);
        }
        for c in punctuation {
            unit.load(f);
            f.instruction(&Instruction::I64Const(i64::from(*c)));
            f.instruction(&Instruction::I64Eq);
            f.instruction(&Instruction::I32Or);
        }
    }
    fn emit_uri_hex_digit(&self, unit: I64Local, digit: I64Local, f: &mut Function) {
        unit.load(f);
        f.instruction(&Instruction::I64Const(i64::from(b'0')));
        f.instruction(&Instruction::I64Sub);
        digit.store(f);
        digit.load(f);
        f.instruction(&Instruction::I64Const(9));
        f.instruction(&Instruction::I64GtU);
        f.instruction(&Instruction::If(BlockType::Empty));
        // After folding the ASCII case bit, only A–F and a–f map into a–f.
        unit.load(f);
        f.instruction(&Instruction::I64Const(0x20));
        f.instruction(&Instruction::I64Or);
        f.instruction(&Instruction::I64Const(i64::from(b'a')));
        f.instruction(&Instruction::I64Sub);
        digit.store(f);
        digit.load(f);
        f.instruction(&Instruction::I64Const(10));
        f.instruction(&Instruction::I64Add);
        f.instruction(&Instruction::I64Const(-1));
        digit.load(f);
        f.instruction(&Instruction::I64Const(5));
        f.instruction(&Instruction::I64LeU);
        f.instruction(&Instruction::Select);
        digit.store(f);
        f.instruction(&Instruction::End);
    }
    fn emit_uri_encode_units(
        &mut self,
        kind: &UriCodecKind,
        units: &GcLocal<CodeUnitArray>,
        length: I64Local,
        index: I64Local,
        unit: I64Local,
        sink: &UriSink<'_>,
        output: &CompletionLocals,
        exit: ControlTarget,
        f: &mut Function,
    ) -> Result<(), EmitError> {
        let s = self.runtime_schema();
        let next = s.reserve_i64_local(f);
        let low = s.reserve_i64_local(f);
        let cp = s.reserve_i64_local(f);
        let octet = s.reserve_i64_local(f);
        let punctuation = match kind {
            UriCodecKind::Uri => b"-.!~*'();/?:@&=+$,#".as_slice(),
            UriCodecKind::Component => b"-.!~*'()".as_slice(),
        };
        self.emit_uri_membership(unit, punctuation, true, f);
        f.instruction(&Instruction::If(BlockType::Empty));
        sink.unit(unit, s, f);
        self.emit_increment_local(index, 1, f);
        f.instruction(&Instruction::Else);
        unit.load(f);
        cp.store(f);
        unit.load(f);
        f.instruction(&Instruction::I64Const(0xd800));
        f.instruction(&Instruction::I64GeU);
        unit.load(f);
        f.instruction(&Instruction::I64Const(0xdbff));
        f.instruction(&Instruction::I64LeU);
        f.instruction(&Instruction::I32And);
        f.instruction(&Instruction::If(BlockType::Empty));
        index.load(f);
        f.instruction(&Instruction::I64Const(1));
        f.instruction(&Instruction::I64Add);
        next.store(f);
        next.load(f);
        length.load(f);
        f.instruction(&Instruction::I64GeU);
        self.emit_uri_error_if(
            RuntimeErrorMessage::URI_CONTAINS_A_TRAILING_HIGH_SURROGATE,
            output,
            exit,
            f,
        )?;
        self.emit_uri_unit(units, next, low, f);
        low.load(f);
        f.instruction(&Instruction::I64Const(0xdc00));
        f.instruction(&Instruction::I64LtU);
        low.load(f);
        f.instruction(&Instruction::I64Const(0xdfff));
        f.instruction(&Instruction::I64GtU);
        f.instruction(&Instruction::I32Or);
        self.emit_uri_error_if(
            RuntimeErrorMessage::URI_CONTAINS_A_HIGH_SURROGATE_WITHOUT_A_FOLLOWING_LOW_SURROGATE,
            output,
            exit,
            f,
        )?;
        unit.load(f);
        f.instruction(&Instruction::I64Const(0xd800));
        f.instruction(&Instruction::I64Sub);
        f.instruction(&Instruction::I64Const(10));
        f.instruction(&Instruction::I64Shl);
        low.load(f);
        f.instruction(&Instruction::I64Const(0xdc00));
        f.instruction(&Instruction::I64Sub);
        f.instruction(&Instruction::I64Add);
        f.instruction(&Instruction::I64Const(0x10000));
        f.instruction(&Instruction::I64Add);
        cp.store(f);
        self.emit_increment_local(index, 1, f);
        f.instruction(&Instruction::Else);
        unit.load(f);
        f.instruction(&Instruction::I64Const(0xdc00));
        f.instruction(&Instruction::I64GeU);
        unit.load(f);
        f.instruction(&Instruction::I64Const(0xdfff));
        f.instruction(&Instruction::I64LeU);
        f.instruction(&Instruction::I32And);
        self.emit_uri_error_if(
            RuntimeErrorMessage::URI_CONTAINS_AN_UNPAIRED_LOW_SURROGATE,
            output,
            exit,
            f,
        )?;
        f.instruction(&Instruction::End);
        // A valid scalar selects one of the four exact UTF-8 widths.
        for (limit, bytes, leading) in [(0x80, 1, 0), (0x800, 2, 0xc0), (0x10000, 3, 0xe0)] {
            cp.load(f);
            f.instruction(&Instruction::I64Const(limit));
            f.instruction(&Instruction::I64LtU);
            f.instruction(&Instruction::If(BlockType::Empty));
            self.emit_uri_scalar_octets(cp, bytes, leading, octet, sink, f);
            f.instruction(&Instruction::Else);
        }
        self.emit_uri_scalar_octets(cp, 4, 0xf0, octet, sink, f);
        for _ in 0..3 {
            f.instruction(&Instruction::End);
        }
        self.emit_increment_local(index, 1, f);
        f.instruction(&Instruction::End);
        for local in [octet, cp, low, next] {
            s.release_i64_local(local, f);
        }
        Ok(())
    }
    fn emit_uri_scalar_octets(
        &self,
        cp: I64Local,
        width: u32,
        leading: i64,
        octet: I64Local,
        sink: &UriSink<'_>,
        f: &mut Function,
    ) {
        let s = self.runtime_schema();
        cp.load(f);
        if width > 1 {
            f.instruction(&Instruction::I64Const(i64::from(6 * (width - 1))));
            f.instruction(&Instruction::I64ShrU);
            f.instruction(&Instruction::I64Const(leading));
            f.instruction(&Instruction::I64Or);
        }
        octet.store(f);
        sink.octet(octet, s, f);
        for remainder in (0..width.saturating_sub(1)).rev() {
            cp.load(f);
            f.instruction(&Instruction::I64Const(i64::from(6 * remainder)));
            f.instruction(&Instruction::I64ShrU);
            f.instruction(&Instruction::I64Const(0x3f));
            f.instruction(&Instruction::I64And);
            f.instruction(&Instruction::I64Const(0x80));
            f.instruction(&Instruction::I64Or);
            octet.store(f);
            sink.octet(octet, s, f);
        }
    }

    fn emit_uri_annexb_unescape_units(
        &mut self,
        units: &GcLocal<CodeUnitArray>,
        length: I64Local,
        index: I64Local,
        unit: I64Local,
        sink: &UriSink<'_>,
        f: &mut Function,
    ) {
        let s = self.runtime_schema();
        let start = s.reserve_i64_local(f);
        let digits = s.reserve_i64_local(f);
        let advance = s.reserve_i64_local(f);
        let j = s.reserve_i64_local(f);
        let position = s.reserve_i64_local(f);
        let value = s.reserve_i64_local(f);
        let digit = s.reserve_i64_local(f);
        let raw = s.reserve_i64_local(f);
        let valid = s.reserve_i32_local(f);
        f.instruction(&Instruction::I64Const(0));
        advance.store(f);
        unit.load(f);
        f.instruction(&Instruction::I64Const(37));
        f.instruction(&Instruction::I64Eq);
        f.instruction(&Instruction::If(BlockType::Empty));
        index.load(f);
        f.instruction(&Instruction::I64Const(3));
        f.instruction(&Instruction::I64Add);
        length.load(f);
        f.instruction(&Instruction::I64LeU);
        f.instruction(&Instruction::If(BlockType::Empty));
        index.load(f);
        f.instruction(&Instruction::I64Const(1));
        f.instruction(&Instruction::I64Add);
        start.store(f);
        f.instruction(&Instruction::I64Const(2));
        digits.store(f);
        self.emit_uri_unit(units, start, raw, f);
        index.load(f);
        f.instruction(&Instruction::I64Const(6));
        f.instruction(&Instruction::I64Add);
        length.load(f);
        f.instruction(&Instruction::I64LeU);
        raw.load(f);
        f.instruction(&Instruction::I64Const(117));
        f.instruction(&Instruction::I64Eq);
        f.instruction(&Instruction::I32And);
        f.instruction(&Instruction::If(BlockType::Empty));
        self.emit_increment_local(start, 1, f);
        f.instruction(&Instruction::I64Const(4));
        digits.store(f);
        f.instruction(&Instruction::End);
        f.instruction(&Instruction::I64Const(0));
        j.store(f);
        f.instruction(&Instruction::I64Const(0));
        value.store(f);
        f.instruction(&Instruction::I32Const(1));
        valid.store(f);
        let done = self.open_frame(ControlFrameKind::Block, f);
        let scan = self.open_frame(ControlFrameKind::Loop, f);
        j.load(f);
        digits.load(f);
        f.instruction(&Instruction::I64GeU);
        self.emit_branch_if_to_target(done, f);
        start.load(f);
        j.load(f);
        f.instruction(&Instruction::I64Add);
        position.store(f);
        self.emit_uri_unit(units, position, raw, f);
        self.emit_uri_hex_digit(raw, digit, f);
        valid.load(f);
        digit.load(f);
        f.instruction(&Instruction::I64Const(0));
        f.instruction(&Instruction::I64GeS);
        f.instruction(&Instruction::I32And);
        valid.store(f);
        value.load(f);
        f.instruction(&Instruction::I64Const(4));
        f.instruction(&Instruction::I64Shl);
        digit.load(f);
        f.instruction(&Instruction::I64Or);
        value.store(f);
        self.emit_increment_local(j, 1, f);
        self.emit_branch_to_target(scan, f);
        self.pop_control(ControlFrameKind::Loop);
        f.instruction(&Instruction::End);
        self.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);
        valid.load(f);
        f.instruction(&Instruction::If(BlockType::Empty));
        value.load(f);
        unit.store(f);
        start.load(f);
        digits.load(f);
        f.instruction(&Instruction::I64Add);
        index.load(f);
        f.instruction(&Instruction::I64Sub);
        advance.store(f);
        f.instruction(&Instruction::End);
        f.instruction(&Instruction::End);
        f.instruction(&Instruction::End);
        sink.unit(unit, s, f);
        advance.load(f);
        f.instruction(&Instruction::I64Eqz);
        f.instruction(&Instruction::If(BlockType::Empty));
        self.emit_increment_local(index, 1, f);
        f.instruction(&Instruction::Else);
        index.load(f);
        advance.load(f);
        f.instruction(&Instruction::I64Add);
        index.store(f);
        f.instruction(&Instruction::End);
        s.release_i32_local(valid, f);
        for local in [raw, digit, value, position, j, advance, digits, start] {
            s.release_i64_local(local, f);
        }
    }

    fn emit_uri_traverse(
        &mut self,
        builtin: &UriTransform,
        units: &GcLocal<CodeUnitArray>,
        length: I64Local,
        sink: &UriSink<'_>,
        output: &CompletionLocals,
        exit: ControlTarget,
        f: &mut Function,
    ) -> Result<(), EmitError> {
        let s = self.runtime_schema();
        let index = s.reserve_i64_local(f);
        let unit = s.reserve_i64_local(f);
        f.instruction(&Instruction::I64Const(0));
        index.store(f);
        let finished = self.open_frame(ControlFrameKind::Block, f);
        let traversal = self.open_frame(ControlFrameKind::Loop, f);
        index.load(f);
        length.load(f);
        f.instruction(&Instruction::I64GeU);
        self.emit_branch_if_to_target(finished, f);
        self.emit_uri_unit(units, index, unit, f);
        match builtin {
            UriTransform::Escape => {
                self.emit_uri_membership(unit, b"@*+-./", true, f);
                f.instruction(&Instruction::If(BlockType::Empty));
                sink.unit(unit, s, f);
                f.instruction(&Instruction::Else);
                unit.load(f);
                f.instruction(&Instruction::I64Const(256));
                f.instruction(&Instruction::I64LtU);
                f.instruction(&Instruction::If(BlockType::Empty));
                sink.literal("%", s, f);
                sink.hex(unit, 2, s, f);
                f.instruction(&Instruction::Else);
                sink.literal("%u", s, f);
                sink.hex(unit, 4, s, f);
                f.instruction(&Instruction::End);
                f.instruction(&Instruction::End);
                self.emit_increment_local(index, 1, f);
            }
            UriTransform::Unescape => {
                self.emit_uri_annexb_unescape_units(units, length, index, unit, sink, f)
            }
            UriTransform::Encode(kind) => {
                self.emit_uri_encode_units(kind, units, length, index, unit, sink, output, exit, f)?
            }
        }
        self.emit_branch_to_target(traversal, f);
        self.pop_control(ControlFrameKind::Loop);
        f.instruction(&Instruction::End);
        self.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);
        s.release_i64_local(unit, f);
        s.release_i64_local(index, f);
        Ok(())
    }

    fn emit_uri_builtin(&mut self, builtin: UriBuiltin, f: &mut Function) -> Result<(), EmitError> {
        let s = self.runtime_schema();
        let argument = s.reserve_value_local(f);
        let pending = s.reserve_completion(f);
        let output = s.reserve_completion(f);
        self.emit_builtin_arg_to_value(0, &argument, f);
        output.initialize(f);
        let exit = self.open_frame(ControlFrameKind::Block, f);
        self.emit_value_to_string_payload(&argument, &pending, f)?;
        pending.kind().load(f);
        f.instruction(&Instruction::I32Const(CompletionKind::Throw.code() as i32));
        f.instruction(&Instruction::I32Eq);
        self.open_frame(ControlFrameKind::If, f);
        output.copy_from(&pending, f);
        self.emit_branch_to_target(exit, f);
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);
        let input = s
            .reserve_gc_local::<StringValue, NonNullable>(f)
            .initialize(pending.value().cast_reference::<StringValue>(s, f), f);
        if matches!(builtin, UriBuiltin::Decode(UriCodecKind::Component)) {
            self.emit_uri_decode_component_fast_latin1(&input, &output, exit, f)?;
        }
        let units = s
            .reserve_gc_local(f)
            .initialize(self.emit_string_code_units(&input, f), f);
        let length = s.reserve_i64_local(f);
        s.array_type::<CodeUnitArray>().length(&units, s, f);
        f.instruction(&Instruction::I64ExtendI32U);
        length.store(f);
        match builtin {
            UriBuiltin::Transform(transform) => {
                self.emit_uri_transform(&transform, &units, length, &output, exit, f)?;
            }
            UriBuiltin::Decode(kind) => {
                self.emit_uri_decode(kind, &input, &units, length, &output, exit, f)?;
            }
        }
        s.release_i64_local(length, f);
        units.clear(f);
        input.clear(f);
        self.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);
        self.completion().copy_from(&output, f);
        output.clear(f);
        pending.clear(f);
        argument.clear(f);
        Ok(())
    }

    fn emit_uri_transform(
        &mut self,
        builtin: &UriTransform,
        units: &GcLocal<CodeUnitArray>,
        length: I64Local,
        output: &CompletionLocals,
        exit: ControlTarget,
        f: &mut Function,
    ) -> Result<(), EmitError> {
        let s = self.runtime_schema();
        let count = s.reserve_i64_local(f);
        let extent = s.reserve_i32_local(f);
        f.instruction(&Instruction::I64Const(0));
        count.store(f);
        self.emit_uri_traverse(
            builtin,
            units,
            length,
            &UriSink {
                position: count,
                construction: None,
            },
            output,
            exit,
            f,
        )?;
        count.load(f);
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
        count.load(f);
        f.instruction(&Instruction::I32WrapI64);
        extent.store(f);
        let construction = StringConstruction::allocate(s, s.reserve_gc_local(f), extent, f);
        f.instruction(&Instruction::I64Const(0));
        count.store(f);
        self.emit_uri_traverse(
            builtin,
            units,
            length,
            &UriSink {
                position: count,
                construction: Some(&construction),
            },
            output,
            exit,
            f,
        )?;
        let result = s
            .reserve_gc_local(f)
            .initialize(construction.publish(s, f), f);
        output.value().set_reference(&result, s, f);
        output.set_kind(CompletionKind::Normal, f);
        result.clear(f);
        s.release_i32_local(extent, f);
        s.release_i64_local(count, f);
        Ok(())
    }

    pub(super) fn emit_escape_builtin(&mut self, f: &mut Function) -> Result<(), EmitError> {
        self.emit_uri_builtin(UriBuiltin::Transform(UriTransform::Escape), f)
    }
    pub(super) fn emit_unescape_builtin(&mut self, f: &mut Function) -> Result<(), EmitError> {
        self.emit_uri_builtin(UriBuiltin::Transform(UriTransform::Unescape), f)
    }
    pub(super) fn emit_encode_uri_builtin(&mut self, f: &mut Function) -> Result<(), EmitError> {
        self.emit_uri_builtin(
            UriBuiltin::Transform(UriTransform::Encode(UriCodecKind::Uri)),
            f,
        )
    }
    pub(super) fn emit_encode_uri_component_builtin(
        &mut self,
        f: &mut Function,
    ) -> Result<(), EmitError> {
        self.emit_uri_builtin(
            UriBuiltin::Transform(UriTransform::Encode(UriCodecKind::Component)),
            f,
        )
    }
    pub(super) fn emit_decode_uri_builtin(&mut self, f: &mut Function) -> Result<(), EmitError> {
        self.emit_uri_builtin(UriBuiltin::Decode(UriCodecKind::Uri), f)
    }
    pub(super) fn emit_decode_uri_component_builtin(
        &mut self,
        f: &mut Function,
    ) -> Result<(), EmitError> {
        self.emit_uri_builtin(UriBuiltin::Decode(UriCodecKind::Component), f)
    }
}
