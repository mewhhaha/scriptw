use super::*;
use crate::runtime_helpers::{DecodeUriComponentPlusToSpaceParameters, HelperParameters};

/// Decode emits at most one UTF-16 code unit per input unit. Cap speculative
/// storage at 512 bytes of code units so long inputs still size before allocating.
const SHORT_URI_DECODE_UNITS: i32 = 256;

#[derive(Clone, Copy)]
enum DecodeMode {
    Uri,
    Component,
    FormComponent,
}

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
    pub(crate) fn compile_decode_uri_component_plus_to_space_helper(
        &mut self,
    ) -> Result<Function, EmitError> {
        let mut f = self.begin_helper_body(DecodeUriComponentPlusToSpaceParameters::ID);
        let parameters = self.helper_parameters::<DecodeUriComponentPlusToSpaceParameters>(&mut f);
        let s = self.runtime_schema();
        let output = s.reserve_completion(&mut f);
        // The helper either returns a string or throws. Undefined requests
        // ordinary evaluation with the already-read callee and split receiver.
        output.initialize(&mut f);
        let exit = self.open_frame(ControlFrameKind::Block, &mut f);
        parameters.input.tag().load(&mut f);
        f.instruction(&Instruction::I32Const(ValueKind::String.tag() as i32));
        f.instruction(&Instruction::I32Ne);
        self.emit_branch_if_to_target(exit, &mut f);
        self.emit_with_current_native_builtin(
            &parameters.callee,
            StandardBuiltinId::DecodeUriComponent,
            &mut f,
            |b, f| {
                b.emit_string_split_join_protectors_or_branch(exit, f);
                let input = s
                    .reserve_gc_local(f)
                    .initialize(parameters.input.cast_reference::<StringValue>(s, f), f);
                let length = s.reserve_i64_local(f);
                b.emit_string_length_i32(&input, f);
                f.instruction(&Instruction::I64ExtendI32U);
                length.store(f);
                // Join enforces its implementation limit before decode can
                // observe an escape, even when no plus sign was present.
                length.load(f);
                f.instruction(&Instruction::I64Const(MAX_STRING_LENGTH));
                f.instruction(&Instruction::I64GtU);
                b.emit_branch_if_to_target(exit, f);
                b.emit_uri_decode_fast_latin1(
                    DecodeMode::FormComponent,
                    &input,
                    &output,
                    exit,
                    f,
                )?;
                let units = s
                    .reserve_gc_local(f)
                    .initialize(b.emit_string_code_units(&input, f), f);
                b.emit_uri_decode_input(
                    DecodeMode::FormComponent,
                    &input,
                    &units,
                    length,
                    &output,
                    exit,
                    f,
                )?;
                units.clear(f);
                s.release_i64_local(length, f);
                input.clear(f);
                Ok(())
            },
        )?;
        self.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);
        output.emit(&mut f);
        output.clear(&mut f);
        self.clear_helper_execution_realm(&mut f);
        parameters.release(&mut f);
        f.instruction(&Instruction::End);
        Ok(self.finish_function(f))
    }

    /// Fast native `Latin1String` path for `decodeURIComponent` and
    /// `DecodeUriComponentPlusToSpace`: returns `input` unchanged with zero
    /// allocation when no `%` or `+` is present, and decodes `+` and ASCII
    /// `%00..%7F` escapes directly into a `Latin1String`. Falls through to the
    /// general UTF-16 decoder on non-Latin-1 input, non-ASCII `%80..%FF`,
    /// malformed `%`, or inputs longer than `SHORT_URI_DECODE_UNITS`.
    fn emit_uri_decode_fast_latin1(
        &mut self,
        mode: DecodeMode,
        input: &GcLocal<StringValue>,
        output: &CompletionLocals,
        exit: ControlTarget,
        f: &mut Function,
    ) -> Result<(), EmitError> {
        use crate::gc_types::{
            ByteArray, Latin1String, Latin1StringConstruction, Latin1StringSchema,
        };
        if matches!(mode, DecodeMode::Uri) {
            return Ok(());
        }
        let s = self.runtime_schema();
        let fallback = self.open_frame(ControlFrameKind::Block, f);
        let latin1 = s.reserve_gc_local(f).initialize(
            input.sealed_subtype_or_branch::<Latin1String>(
                s,
                self.local_branch_label(fallback),
                f,
            ),
            f,
        );
        let bytes = s.reserve_gc_local(f).initialize(
            s.field(Latin1StringSchema::BYTES)
                .read(&latin1, s, f)
                .reference(),
            f,
        );
        let off = s.reserve_i32_local(f);
        let len = s.reserve_i32_local(f);
        let end = s.reserve_i32_local(f);
        s.field(Latin1StringSchema::OFFSET)
            .read(&latin1, s, f)
            .store(off, f);
        s.field(Latin1StringSchema::LENGTH)
            .read(&latin1, s, f)
            .store(len, f);
        latin1.clear(f);
        off.load(f);
        len.load(f);
        f.instruction(&Instruction::I32Add);
        end.store(f);

        let pos = s.reserve_i32_local(f);
        let unit = s.reserve_i32_local(f);
        let byte_array = s.array_type::<ByteArray>();
        off.load(f);
        pos.store(f);
        let scanned = self.open_frame(ControlFrameKind::Block, f);
        let scan = self.open_frame(ControlFrameKind::Loop, f);
        pos.load(f);
        end.load(f);
        f.instruction(&Instruction::I32GeU);
        self.emit_branch_if_to_target(scanned, f);
        byte_array.read(&bytes, pos, s, f).store(unit, f);
        unit.load(f);
        f.instruction(&Instruction::I32Const(i32::from(b'%')));
        f.instruction(&Instruction::I32Eq);
        if matches!(mode, DecodeMode::FormComponent) {
            unit.load(f);
            f.instruction(&Instruction::I32Const(i32::from(b'+')));
            f.instruction(&Instruction::I32Eq);
            f.instruction(&Instruction::I32Or);
        }
        self.emit_branch_if_to_target(scanned, f);
        increment_i32(pos, f);
        self.emit_branch_to_target(scan, f);
        self.pop_control(ControlFrameKind::Loop);
        f.instruction(&Instruction::End);
        self.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);

        // No `%` (or `+` in form mode): reuse `input` directly with zero allocation.
        pos.load(f);
        end.load(f);
        f.instruction(&Instruction::I32GeU);
        self.open_frame(ControlFrameKind::If, f);
        output.value().set_reference(input, s, f);
        output.set_kind(CompletionKind::Normal, f);
        self.emit_branch_to_target(exit, f);
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);

        // Bound speculative Latin-1 buffer to SHORT_URI_DECODE_UNITS (256 B).
        len.load(f);
        f.instruction(&Instruction::I32Const(SHORT_URI_DECODE_UNITS));
        f.instruction(&Instruction::I32GtU);
        self.emit_branch_if_to_target(fallback, f);

        let prefix_len = s.reserve_i32_local(f);
        let written = s.reserve_i32_local(f);
        let zero = s.reserve_i32_local(f);
        let hi = s.reserve_i32_local(f);
        let lo = s.reserve_i32_local(f);
        let tmp = s.reserve_i32_local(f);
        zero.set_constant(0, f);
        pos.load(f);
        off.load(f);
        f.instruction(&Instruction::I32Sub);
        prefix_len.store(f);

        let construction = Latin1StringConstruction::allocate(s, s.reserve_gc_local(f), len, f);
        prefix_len.load(f);
        self.open_frame(ControlFrameKind::If, f);
        construction.copy_bytes_range_from(zero, &bytes, off, prefix_len, s, f);
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);
        prefix_len.load(f);
        written.store(f);

        let emit_hex_nibble = |b: &mut FunctionBuilder<'_>,
                               idx: I32Local,
                               dst: I32Local,
                               bail: ControlTarget,
                               f: &mut Function| {
            byte_array.read(&bytes, idx, s, f).store(dst, f);
            // '0'..'9' -> 0..9; 'A'..'F'/'a'..'f' -> 10..15; else bail.
            let ok = b.open_frame(ControlFrameKind::Block, f);
            dst.load(f);
            f.instruction(&Instruction::I32Const(i32::from(b'0')));
            f.instruction(&Instruction::I32Sub);
            tmp.store(f);
            tmp.load(f);
            f.instruction(&Instruction::I32Const(10));
            f.instruction(&Instruction::I32LtU);
            b.open_frame(ControlFrameKind::If, f);
            tmp.load(f);
            dst.store(f);
            b.emit_branch_to_target(ok, f);
            b.pop_control(ControlFrameKind::If);
            f.instruction(&Instruction::End);
            dst.load(f);
            f.instruction(&Instruction::I32Const(0x20));
            f.instruction(&Instruction::I32Or);
            f.instruction(&Instruction::I32Const(i32::from(b'a')));
            f.instruction(&Instruction::I32Sub);
            tmp.store(f);
            tmp.load(f);
            f.instruction(&Instruction::I32Const(6));
            f.instruction(&Instruction::I32GeU);
            b.emit_branch_if_to_target(bail, f);
            tmp.load(f);
            f.instruction(&Instruction::I32Const(10));
            f.instruction(&Instruction::I32Add);
            dst.store(f);
            b.pop_control(ControlFrameKind::Block);
            f.instruction(&Instruction::End);
        };

        let decoded = self.open_frame(ControlFrameKind::Block, f);
        let decode_loop = self.open_frame(ControlFrameKind::Loop, f);
        pos.load(f);
        end.load(f);
        f.instruction(&Instruction::I32GeU);
        self.emit_branch_if_to_target(decoded, f);
        byte_array.read(&bytes, pos, s, f).store(unit, f);
        unit.load(f);
        f.instruction(&Instruction::I32Const(i32::from(b'%')));
        f.instruction(&Instruction::I32Eq);
        self.open_frame(ControlFrameKind::If, f);
        // Require `%XX` with two hex digits and decoded octet `< 0x80` (ASCII).
        pos.load(f);
        f.instruction(&Instruction::I32Const(2));
        f.instruction(&Instruction::I32Add);
        tmp.store(f);
        tmp.load(f);
        end.load(f);
        f.instruction(&Instruction::I32GeU);
        self.emit_branch_if_to_target(fallback, f);
        pos.load(f);
        f.instruction(&Instruction::I32Const(1));
        f.instruction(&Instruction::I32Add);
        lo.store(f);
        emit_hex_nibble(self, lo, hi, fallback, f);
        // Non-ASCII UTF-8 lead byte (`hi >= 8` => octet `>= 0x80`): delegate to UTF-16 decoder.
        hi.load(f);
        f.instruction(&Instruction::I32Const(8));
        f.instruction(&Instruction::I32GeU);
        self.emit_branch_if_to_target(fallback, f);
        pos.load(f);
        f.instruction(&Instruction::I32Const(2));
        f.instruction(&Instruction::I32Add);
        tmp.store(f);
        emit_hex_nibble(self, tmp, lo, fallback, f);
        hi.load(f);
        f.instruction(&Instruction::I32Const(4));
        f.instruction(&Instruction::I32Shl);
        lo.load(f);
        f.instruction(&Instruction::I32Or);
        unit.store(f);
        construction.write(written, unit, s, f);
        increment_i32(written, f);
        pos.load(f);
        f.instruction(&Instruction::I32Const(3));
        f.instruction(&Instruction::I32Add);
        pos.store(f);
        f.instruction(&Instruction::Else);
        if matches!(mode, DecodeMode::FormComponent) {
            unit.load(f);
            f.instruction(&Instruction::I32Const(i32::from(b'+')));
            f.instruction(&Instruction::I32Eq);
            self.open_frame(ControlFrameKind::If, f);
            unit.set_constant(i32::from(b' '), f);
            self.pop_control(ControlFrameKind::If);
            f.instruction(&Instruction::End);
        }
        construction.write(written, unit, s, f);
        increment_i32(written, f);
        increment_i32(pos, f);
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);
        self.emit_branch_to_target(decode_loop, f);
        self.pop_control(ControlFrameKind::Loop);
        f.instruction(&Instruction::End);
        self.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);

        let result = s
            .reserve_gc_local(f)
            .initialize(construction.publish_prefix(written, s, f), f);
        output.value().set_reference(&result, s, f);
        output.set_kind(CompletionKind::Normal, f);
        result.clear(f);
        self.emit_branch_to_target(exit, f);

        self.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);
        for l in [tmp, lo, hi, zero, written, prefix_len, unit, pos, end, len, off] {
            s.release_i32_local(l, f);
        }
        bytes.clear(f);
        Ok(())
    }

    pub(super) fn emit_uri_decode_component_fast_latin1(
        &mut self,
        input: &GcLocal<StringValue>,
        output: &CompletionLocals,
        exit: ControlTarget,
        f: &mut Function,
    ) -> Result<(), EmitError> {
        self.emit_uri_decode_fast_latin1(DecodeMode::Component, input, output, exit, f)
    }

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
        let mode = match kind {
            UriCodecKind::Uri => DecodeMode::Uri,
            UriCodecKind::Component => DecodeMode::Component,
        };
        self.emit_uri_decode_input(mode, input, units, length, output, exit, f)
    }

    fn emit_uri_decode_input(
        &mut self,
        mode: DecodeMode,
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
        let first_change = s.reserve_i32_local(f);
        zero.set_constant(0, f);
        length.load(f);
        f.instruction(&Instruction::I32WrapI64);
        extent.store(f);
        if matches!(mode, DecodeMode::FormComponent) {
            self.emit_uri_form_prefix(units, zero, extent, first_change, output, exit, f)?;
        } else {
            let percent = s.reserve_i32_local(f);
            percent.set_constant(i32::from(b'%'), f);
            s.call_helper(
                crate::runtime_helpers::CodeUnitFindArguments::new(units, zero, extent, percent),
                self.runtime_helper_base()?,
                f,
            )
            .store(first_change, f);
            s.release_i32_local(percent, f);
        }

        // The prefix scan also handles the form input with plus signs only.
        // No changes means we can reuse the original String.
        first_change.load(f);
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
        if !matches!(mode, DecodeMode::Uri) {
            // A complete component escape consumes at least three input units
            // and produces at most one per octet. Reserve two fewer units so
            // a single ASCII escape publishes its backing without a copy.
            // Keep the full capacity for a late malformed '%' or a form '+'
            // prefix, since those can be copied right up to the input end.
            extent.load(f);
            first_change.load(f);
            f.instruction(&Instruction::I32Sub);
            f.instruction(&Instruction::I32Const(3));
            f.instruction(&Instruction::I32GeU);
            if matches!(mode, DecodeMode::FormComponent) {
                let _ = s
                    .array_type::<CodeUnitArray>()
                    .read(units, first_change, s, f);
                f.instruction(&Instruction::I32Const(i32::from(b'%')));
                f.instruction(&Instruction::I32Eq);
                f.instruction(&Instruction::I32And);
            }
            f.instruction(&Instruction::I32Const(1));
            f.instruction(&Instruction::I32Shl);
            f.instruction(&Instruction::I32Sub);
        }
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
        first_change.load(f);
        self.open_frame(ControlFrameKind::If, f);
        construction.copy_units_from(zero, units, first_change, s, f);
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);

        first_change.load(f);
        f.instruction(&Instruction::I64ExtendI32U);
        index.store(f);
        index.load(f);
        written.store(f);
        self.emit_uri_decode_pass(
            mode,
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
        self.emit_throw_runtime_error(
            NativeErrorKind::RangeError,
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
        s.release_i32_local(first_change, f);
        s.release_i32_local(extent, f);
        s.release_i32_local(zero, f);
        Ok(())
    }

    /// Find the first change and determine whether the decoder is needed.
    /// Percent-free form input only needs a same-length copy and replacement.
    fn emit_uri_form_prefix(
        &mut self,
        units: &GcLocal<CodeUnitArray>,
        zero: I32Local,
        extent: I32Local,
        first_change: I32Local,
        output: &CompletionLocals,
        exit: ControlTarget,
        f: &mut Function,
    ) -> Result<(), EmitError> {
        let s = self.runtime_schema();
        let index = s.reserve_i32_local(f);
        let unit = s.reserve_i32_local(f);
        zero.load(f);
        first_change.store(f);
        let escape = self.open_frame(ControlFrameKind::Block, f);
        let scanned = self.open_frame(ControlFrameKind::Block, f);
        let scan = self.open_frame(ControlFrameKind::Loop, f);
        first_change.load(f);
        extent.load(f);
        f.instruction(&Instruction::I32GeU);
        self.emit_branch_if_to_target(scanned, f);
        s.array_type::<CodeUnitArray>()
            .read(units, first_change, s, f)
            .store(unit, f);
        unit.load(f);
        f.instruction(&Instruction::I32Const(i32::from(b'+')));
        f.instruction(&Instruction::I32Eq);
        unit.load(f);
        f.instruction(&Instruction::I32Const(i32::from(b'%')));
        f.instruction(&Instruction::I32Eq);
        f.instruction(&Instruction::I32Or);
        self.emit_branch_if_to_target(scanned, f);
        increment_i32(first_change, f);
        self.emit_branch_to_target(scan, f);
        self.pop_control(ControlFrameKind::Loop);
        f.instruction(&Instruction::End);
        self.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);
        first_change.load(f);
        extent.load(f);
        f.instruction(&Instruction::I32LtU);
        self.open_frame(ControlFrameKind::If, f);
        let percent = s.reserve_i32_local(f);
        percent.set_constant(i32::from(b'%'), f);
        unit.load(f);
        percent.load(f);
        f.instruction(&Instruction::I32Eq);
        self.emit_branch_if_to_target(escape, f);
        // The first change was a plus. Look for an escape only in its suffix.
        first_change.load(f);
        index.store(f);
        increment_i32(index, f);
        s.call_helper(
            crate::runtime_helpers::CodeUnitFindArguments::new(units, index, extent, percent),
            self.runtime_helper_base()?,
            f,
        )
        .store(index, f);
        index.load(f);
        extent.load(f);
        f.instruction(&Instruction::I32LtU);
        self.emit_branch_if_to_target(escape, f);
        s.release_i32_local(percent, f);
        let construction = StringConstruction::allocate(s, s.reserve_gc_local(f), extent, f);
        construction.copy_units_from(zero, units, first_change, s, f);
        first_change.load(f);
        index.store(f);
        let filled = self.open_frame(ControlFrameKind::Block, f);
        let fill = self.open_frame(ControlFrameKind::Loop, f);
        index.load(f);
        extent.load(f);
        f.instruction(&Instruction::I32GeU);
        self.emit_branch_if_to_target(filled, f);
        s.array_type::<CodeUnitArray>()
            .read(units, index, s, f)
            .store(unit, f);
        f.instruction(&Instruction::I32Const(i32::from(b' ')));
        unit.load(f);
        unit.load(f);
        f.instruction(&Instruction::I32Const(i32::from(b'+')));
        f.instruction(&Instruction::I32Eq);
        f.instruction(&Instruction::Select);
        unit.store(f);
        construction.write(index, unit, s, f);
        increment_i32(index, f);
        self.emit_branch_to_target(fill, f);
        self.pop_control(ControlFrameKind::Loop);
        f.instruction(&Instruction::End);
        self.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);
        let result = s
            .reserve_gc_local(f)
            .initialize(construction.publish(s, f), f);
        output.value().set_reference(&result, s, f);
        output.set_kind(CompletionKind::Normal, f);
        result.clear(f);
        self.emit_branch_to_target(exit, f);
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);
        self.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);
        s.release_i32_local(unit, f);
        s.release_i32_local(index, f);
        Ok(())
    }

    fn emit_uri_decode_error_if(
        &mut self,
        message: RuntimeErrorMessage,
        output: &CompletionLocals,
        exit: ControlTarget,
        f: &mut Function,
    ) -> Result<(), EmitError> {
        self.open_frame(ControlFrameKind::If, f);
        // The normal builtin binds its defining FunctionContext; the fused
        // helper has proved that its explicit caller Realm is the defining one.
        self.emit_throw_runtime_error(NativeErrorKind::URIError, message, output, f)?;
        self.emit_branch_to_target(exit, f);
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);
        Ok(())
    }

    fn emit_uri_decode_pass(
        &mut self,
        mode: DecodeMode,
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
        if matches!(mode, DecodeMode::Uri) {
            // A reserved escape's two validated hex digits will be copied as
            // literal units by the next two iterations, preserving their case.
            emit_uri_reserved(first, f);
            f.instruction(&Instruction::I32Eqz);
            f.instruction(&Instruction::If(BlockType::Empty));
        }
        first.load(f);
        unit.store(f);
        self.emit_increment_local(index, 2, f);
        if matches!(mode, DecodeMode::Uri) {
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
        if matches!(mode, DecodeMode::FormComponent) {
            f.instruction(&Instruction::Else);
            f.instruction(&Instruction::I64Const(i64::from(b' ')));
            unit.load(f);
            unit.load(f);
            f.instruction(&Instruction::I64Const(i64::from(b'+')));
            f.instruction(&Instruction::I64Eq);
            f.instruction(&Instruction::Select);
            unit.store(f);
        }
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
        self.emit_uri_decode_error_if(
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
        self.emit_uri_decode_error_if(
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
        self.emit_uri_decode_error_if(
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
        self.emit_uri_decode_error_if(
            RuntimeErrorMessage::URI_CONTAINS_AN_INCOMPLETE_PERCENT_ESCAPE,
            output,
            exit,
            f,
        )?;
        self.emit_uri_unit(units, index, part, f);
        part.load(f);
        f.instruction(&Instruction::I64Const(37));
        f.instruction(&Instruction::I64Ne);
        self.emit_uri_decode_error_if(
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
        self.emit_uri_decode_error_if(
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
        self.emit_uri_decode_error_if(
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

fn increment_i32(index: I32Local, f: &mut Function) {
    index.load(f);
    f.instruction(&Instruction::I32Const(1));
    f.instruction(&Instruction::I32Add);
    index.store(f);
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
