//! Native String algorithms use immutable UTF-16 GC strings and whole completions.
use super::super::*;
use crate::gc_types::*;
use crate::operations::PropertyKeyLocals;
use scriptw_ir::NativeErrorKind;

mod concat;
mod constructor;
mod regexp_exec;
mod regexp_legacy;
pub(in crate::builtins) use regexp_legacy::RegExpLegacyAccessorKind;
mod regexp_protocol;
mod regexp_substitution;
mod replacement_pieces;
mod string_code_unit_range;
mod string_literal_replacement_scope;
mod string_well_formed_operation;
mod symbol_method;
mod unicode_operations;
pub(in crate::builtins) use unicode_operations::{StringCaseOperation, StringHtmlOperation};

pub(crate) enum StringNormalizationForm {
    Nfc,
    Nfd,
    Nfkc,
    Nfkd,
}
impl StringNormalizationForm {
    pub(crate) const ALL: [Self; 4] = [Self::Nfc, Self::Nfd, Self::Nfkc, Self::Nfkd];
    pub(crate) const fn spelling(&self) -> &'static str {
        match self {
            Self::Nfc => "NFC",
            Self::Nfd => "NFD",
            Self::Nfkc => "NFKC",
            Self::Nfkd => "NFKD",
        }
    }
    fn decomposition_table(&self, strings: &StringPool) -> (u32, u32) {
        match self {
            Self::Nfc | Self::Nfd => (
                strings.canonical_decomposition_table_ptr,
                strings.canonical_decomposition_count,
            ),
            Self::Nfkc | Self::Nfkd => (
                strings.compatibility_decomposition_table_ptr,
                strings.compatibility_decomposition_count,
            ),
        }
    }
    const fn composes(self) -> bool {
        match self {
            Self::Nfc | Self::Nfkc => true,
            Self::Nfd | Self::Nfkd => false,
        }
    }
}

enum StringCharacterOperation {
    CharAt,
    At,
    CharCodeAt,
    CodePointAt,
}
enum StringSearchOperation {
    IndexOf,
    LastIndexOf,
    StartsWith,
    EndsWith,
    Includes,
}
use crate::operations::EcmaTrimMode as StringTrimOperation;

impl FunctionBuilder<'_> {
    pub(crate) fn emit_guarded_string_index_of_1(
        &mut self,
        receiver: &GcLocal<StringValue>,
        search: &ValueLocals,
        output: &CompletionLocals,
        miss: ControlTarget,
        f: &mut Function,
    ) -> Result<(), EmitError> {
        let s = self.runtime_schema();
        search.tag().load(f);
        f.instruction(&Instruction::I32Const(WasmRuntimeValueTag::String.tag()));
        f.instruction(&Instruction::I32Ne);
        self.emit_branch_if_to_target(miss, f);
        let needle = s
            .reserve_gc_local(f)
            .initialize(search.cast_reference::<StringValue>(s, f), f);
        let needle_length = s.reserve_i32_local(f);
        let found = s.reserve_i64_local(f);
        found.set_constant(0, f);
        self.emit_string_length_i32(&needle, f);
        needle_length.store(f);
        let done = self.open_frame(ControlFrameKind::Block, f);
        needle_length.load(f);
        f.instruction(&Instruction::I32Eqz);
        self.emit_branch_if_to_target(done, f);
        let length = s.reserve_i32_local(f);
        self.emit_string_length_i32(receiver, f);
        length.store(f);
        needle_length.load(f);
        f.instruction(&Instruction::I32Const(1));
        f.instruction(&Instruction::I32Eq);
        self.open_frame(ControlFrameKind::If, f);
        let first = s.reserve_i32_local(f);
        let offset = s.reserve_i32_local(f);
        let end = s.reserve_i32_local(f);
        let index = s.reserve_i32_local(f);
        self.emit_string_code_unit_at_i32(&needle, GcIndex::Constant(0), f);
        first.store(f);
        let helper_base = self.runtime_helper_base()?;
        receiver.if_subtype_else::<Latin1String, _>(
            s,
            &mut (),
            f,
            |l_ref, _, f| {
                // Latin-1 receiver: non-Latin-1 needle cannot match; otherwise 16B SIMD Latin1Find.
                let l = s.reserve_gc_local(f).initialize(l_ref, f);
                first.load(f);
                f.instruction(&Instruction::I32Const(0xFF));
                f.instruction(&Instruction::I32GtU);
                f.instruction(&Instruction::If(BlockType::Empty));
                f.instruction(&Instruction::I64Const(-1));
                found.store(f);
                f.instruction(&Instruction::Else);
                let bytes = s.reserve_gc_local(f).initialize(
                    s.field(Latin1StringSchema::BYTES)
                        .read(&l, s, f)
                        .reference(),
                    f,
                );
                s.field(Latin1StringSchema::OFFSET)
                    .read(&l, s, f)
                    .store(offset, f);
                offset.load(f);
                length.load(f);
                f.instruction(&Instruction::I32Add);
                end.store(f);
                s.call_helper(
                    crate::runtime_helpers::Latin1FindArguments::new(&bytes, offset, end, first),
                    helper_base,
                    f,
                )
                .store(index, f);
                bytes.clear(f);
                index.load(f);
                offset.load(f);
                f.instruction(&Instruction::I32Sub);
                f.instruction(&Instruction::I32Const(-1));
                index.load(f);
                end.load(f);
                f.instruction(&Instruction::I32LtU);
                f.instruction(&Instruction::Select);
                f.instruction(&Instruction::I64ExtendI32S);
                found.store(f);
                f.instruction(&Instruction::End);
                l.clear(f);
            },
            |_, f| {
                // UTF-16 receiver: search UNITS[OFFSET..OFFSET+LENGTH] directly with CodeUnitFind.
                let u = s
                    .reserve_gc_local(f)
                    .initialize(receiver.load(s, f).cast_subtype::<Utf16String>(s, f), f);
                let units = s.reserve_gc_local(f).initialize(
                    s.field(Utf16StringSchema::UNITS)
                        .read(&u, s, f)
                        .reference(),
                    f,
                );
                s.field(Utf16StringSchema::OFFSET)
                    .read(&u, s, f)
                    .store(offset, f);
                u.clear(f);
                offset.load(f);
                length.load(f);
                f.instruction(&Instruction::I32Add);
                end.store(f);
                s.call_helper(
                    crate::runtime_helpers::CodeUnitFindArguments::new(&units, offset, end, first),
                    helper_base,
                    f,
                )
                .store(index, f);
                units.clear(f);
                index.load(f);
                offset.load(f);
                f.instruction(&Instruction::I32Sub);
                f.instruction(&Instruction::I32Const(-1));
                index.load(f);
                end.load(f);
                f.instruction(&Instruction::I32LtU);
                f.instruction(&Instruction::Select);
                f.instruction(&Instruction::I64ExtendI32S);
                found.store(f);
            },
        );
        s.release_i32_local(index, f);
        s.release_i32_local(end, f);
        s.release_i32_local(offset, f);
        s.release_i32_local(first, f);
        f.instruction(&Instruction::Else);
        let start = s.reserve_i64_local(f);
        start.set_constant(0, f);
        let input_length = s.reserve_i64_local(f);
        let search_length = s.reserve_i64_local(f);
        length.load(f);
        f.instruction(&Instruction::I64ExtendI32U);
        input_length.store(f);
        needle_length.load(f);
        f.instruction(&Instruction::I64ExtendI32U);
        search_length.store(f);
        self.emit_native_string_index_of(
            receiver,
            &needle,
            input_length,
            search_length,
            start,
            found,
            f,
        );
        s.release_i64_local(search_length, f);
        s.release_i64_local(input_length, f);
        s.release_i64_local(start, f);
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);
        s.release_i32_local(length, f);
        self.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);
        found.load(f);
        f.instruction(&Instruction::F64ConvertI64S);
        f.instruction(&Instruction::I64ReinterpretF64);
        found.store(f);
        output.value().set_number(found, f);
        output.set_kind(CompletionKind::Normal, f);
        s.release_i64_local(found, f);
        s.release_i32_local(needle_length, f);
        needle.clear(f);
        Ok(())
    }

    pub(crate) fn emit_guarded_string_trim_0(
        &mut self,
        receiver: &GcLocal<StringValue>,
        output: &CompletionLocals,
        miss: ControlTarget,
        f: &mut Function,
    ) -> Result<(), EmitError> {
        let s = self.runtime_schema();
        let latin1 = s.reserve_gc_local(f).initialize(
            receiver.sealed_subtype_or_branch::<Latin1String>(s, self.local_branch_label(miss), f),
            f,
        );
        let bytes = s.reserve_gc_local(f).initialize(
            s.field(Latin1StringSchema::BYTES)
                .read(&latin1, s, f)
                .reference(),
            f,
        );
        let offset = s.reserve_i32_local(f);
        let length = s.reserve_i32_local(f);
        s.field(Latin1StringSchema::OFFSET)
            .read(&latin1, s, f)
            .store(offset, f);
        s.field(Latin1StringSchema::LENGTH)
            .read(&latin1, s, f)
            .store(length, f);
        latin1.clear(f);
        let start = s.reserve_i32_local(f);
        let end = s.reserve_i32_local(f);
        let cursor = s.reserve_i32_local(f);
        let read_idx = s.reserve_i32_local(f);
        let unit = s.reserve_i32_local(f);
        let byte_array = s.array_type::<ByteArray>();
        length.load(f);
        end.store(f);
        start.set_constant(0, f);
        let trimmed = self.open_frame(ControlFrameKind::Block, f);
        let scan = self.open_frame(ControlFrameKind::Block, f);
        length.load(f);
        self.open_frame(ControlFrameKind::If, f);
        length.load(f);
        f.instruction(&Instruction::I32Const(1));
        f.instruction(&Instruction::I32Sub);
        cursor.store(f);
        for index in [start, cursor] {
            offset.load(f);
            index.load(f);
            f.instruction(&Instruction::I32Add);
            read_idx.store(f);
            let _ = byte_array.read(&bytes, read_idx, s, f);
            f.instruction(&Instruction::I32Const(0x21));
            f.instruction(&Instruction::I32Sub);
            f.instruction(&Instruction::I32Const(0x7E - 0x21));
            f.instruction(&Instruction::I32GtU);
            self.emit_branch_if_to_target(scan, f);
        }
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);
        output.value().set_reference(receiver, s, f);
        output.set_kind(CompletionKind::Normal, f);
        self.emit_branch_to_target(trimmed, f);
        self.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);
        for leading in [true, false] {
            let done = self.open_frame(ControlFrameKind::Block, f);
            let next = self.open_frame(ControlFrameKind::Loop, f);
            start.load(f);
            end.load(f);
            f.instruction(&Instruction::I32GeU);
            self.emit_branch_if_to_target(done, f);
            let index = if leading {
                start
            } else {
                end.load(f);
                f.instruction(&Instruction::I32Const(1));
                f.instruction(&Instruction::I32Sub);
                cursor.store(f);
                cursor
            };
            offset.load(f);
            index.load(f);
            f.instruction(&Instruction::I32Add);
            read_idx.store(f);
            byte_array.read(&bytes, read_idx, s, f).store(unit, f);
            // ECMAScript whitespace in Latin-1: 0x09..=0x0D, 0x20, 0xA0 (NBSP).
            unit.load(f);
            f.instruction(&Instruction::I32Const(0x20));
            f.instruction(&Instruction::I32Eq);
            unit.load(f);
            f.instruction(&Instruction::I32Const(9));
            f.instruction(&Instruction::I32Sub);
            f.instruction(&Instruction::I32Const(4));
            f.instruction(&Instruction::I32LeU);
            f.instruction(&Instruction::I32Or);
            unit.load(f);
            f.instruction(&Instruction::I32Const(0xA0));
            f.instruction(&Instruction::I32Eq);
            f.instruction(&Instruction::I32Or);
            f.instruction(&Instruction::I32Eqz);
            self.emit_branch_if_to_target(done, f);
            if leading {
                start.load(f);
                f.instruction(&Instruction::I32Const(1));
                f.instruction(&Instruction::I32Add);
                start.store(f);
            } else {
                cursor.load(f);
                end.store(f);
            }
            self.emit_branch_to_target(next, f);
            self.pop_control(ControlFrameKind::Loop);
            f.instruction(&Instruction::End);
            self.pop_control(ControlFrameKind::Block);
            f.instruction(&Instruction::End);
        }
        self.emit_primitive_string_range(receiver, start, end, length, output, f)?;
        self.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);
        bytes.clear(f);
        for local in [unit, read_idx, cursor, end, start, length, offset] {
            s.release_i32_local(local, f);
        }
        Ok(())
    }

    pub(crate) fn emit_latin1_to_lower_case(
        &mut self,
        receiver: &GcLocal<StringValue>,
        output: &CompletionLocals,
        fallback: ControlTarget,
        f: &mut Function,
    ) -> Result<(), EmitError> {
        let s = self.runtime_schema();
        let latin1 = s.reserve_gc_local(f).initialize(
            receiver.sealed_subtype_or_branch::<Latin1String>(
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
        let offset = s.reserve_i32_local(f);
        let length = s.reserve_i32_local(f);
        s.field(Latin1StringSchema::OFFSET)
            .read(&latin1, s, f)
            .store(offset, f);
        s.field(Latin1StringSchema::LENGTH)
            .read(&latin1, s, f)
            .store(length, f);
        latin1.clear(f);
        let index = s.reserve_i32_local(f);
        let src_index = s.reserve_i32_local(f);
        let unit = s.reserve_i32_local(f);
        let first_uppercase = s.reserve_i32_local(f);
        let byte_array = s.array_type::<ByteArray>();
        length.load(f);
        first_uppercase.store(f);
        index.set_constant(0, f);
        let done = self.open_frame(ControlFrameKind::Block, f);
        let found_upper = self.open_frame(ControlFrameKind::Block, f);
        let simd_scan_done = self.open_frame(ControlFrameKind::Block, f);
        length.load(f);
        f.instruction(&Instruction::I32Const(SIMD_BYTE_THRESHOLD));
        f.instruction(&Instruction::I32LtU);
        self.emit_branch_if_to_target(simd_scan_done, f);
        let vector = f.reserve_typed_local(ValType::V128);
        let lane_index = s.reserve_i32_local(f);
        let simd_scan = self.open_frame(ControlFrameKind::Loop, f);
        length.load(f);
        index.load(f);
        f.instruction(&Instruction::I32Sub);
        f.instruction(&Instruction::I32Const(SIMD_BYTE_LANES));
        f.instruction(&Instruction::I32LtU);
        self.emit_branch_if_to_target(simd_scan_done, f);
        offset.load(f);
        index.load(f);
        f.instruction(&Instruction::I32Add);
        src_index.store(f);
        emit_load_byte_x16(&bytes, src_index, lane_index, vector, s, f);
        emit_latin1_uppercase_mask_i8x16(vector, f);
        f.instruction(&Instruction::I8x16Bitmask);
        unit.store(f);
        unit.load(f);
        self.open_frame(ControlFrameKind::If, f);
        index.load(f);
        unit.load(f);
        f.instruction(&Instruction::I32Ctz);
        f.instruction(&Instruction::I32Add);
        first_uppercase.store(f);
        self.emit_branch_to_target(found_upper, f);
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);
        index.load(f);
        f.instruction(&Instruction::I32Const(SIMD_BYTE_LANES));
        f.instruction(&Instruction::I32Add);
        index.store(f);
        self.emit_branch_to_target(simd_scan, f);
        self.pop_control(ControlFrameKind::Loop);
        f.instruction(&Instruction::End);
        s.release_i32_local(lane_index, f);
        f.release_typed_local(vector);
        self.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);
        let scan = self.open_frame(ControlFrameKind::Loop, f);
        index.load(f);
        length.load(f);
        f.instruction(&Instruction::I32GeU);
        self.emit_branch_if_to_target(found_upper, f);
        offset.load(f);
        index.load(f);
        f.instruction(&Instruction::I32Add);
        src_index.store(f);
        byte_array.read(&bytes, src_index, s, f).store(unit, f);
        emit_latin1_uppercase_test(unit, f);
        self.open_frame(ControlFrameKind::If, f);
        index.load(f);
        first_uppercase.store(f);
        self.emit_branch_to_target(found_upper, f);
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);
        emit_string_index_increment(index, f);
        self.emit_branch_to_target(scan, f);
        self.pop_control(ControlFrameKind::Loop);
        f.instruction(&Instruction::End);
        self.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);

        first_uppercase.load(f);
        length.load(f);
        f.instruction(&Instruction::I32Eq);
        self.open_frame(ControlFrameKind::If, f);
        output.value().set_reference(receiver, s, f);
        self.emit_branch_to_target(done, f);
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);

        // Copy the unchanged prefix once, then lowercase remaining bytes into Latin1String.
        let construction =
            Latin1StringConstruction::allocate(s, s.reserve_gc_local(f), length, f);
        index.set_constant(0, f);
        construction.copy_bytes_range_from(index, &bytes, offset, first_uppercase, s, f);
        first_uppercase.load(f);
        index.store(f);
        let simd_fill_done = self.open_frame(ControlFrameKind::Block, f);
        length.load(f);
        index.load(f);
        f.instruction(&Instruction::I32Sub);
        f.instruction(&Instruction::I32Const(SIMD_BYTE_THRESHOLD));
        f.instruction(&Instruction::I32LtU);
        self.emit_branch_if_to_target(simd_fill_done, f);
        let vector = f.reserve_typed_local(ValType::V128);
        let lane_index = s.reserve_i32_local(f);
        let simd_fill = self.open_frame(ControlFrameKind::Loop, f);
        length.load(f);
        index.load(f);
        f.instruction(&Instruction::I32Sub);
        f.instruction(&Instruction::I32Const(SIMD_BYTE_LANES));
        f.instruction(&Instruction::I32LtU);
        self.emit_branch_if_to_target(simd_fill_done, f);
        offset.load(f);
        index.load(f);
        f.instruction(&Instruction::I32Add);
        src_index.store(f);
        emit_load_byte_x16(&bytes, src_index, lane_index, vector, s, f);
        emit_latin1_uppercase_mask_i8x16(vector, f);
        f.instruction(&Instruction::V128Const(splat_u8(0x20)));
        f.instruction(&Instruction::V128And);
        f.instruction(&Instruction::LocalGet(vector));
        f.instruction(&Instruction::V128Or);
        f.instruction(&Instruction::LocalSet(vector));
        emit_store_byte_x16(&construction, index, lane_index, unit, vector, s, f);
        index.load(f);
        f.instruction(&Instruction::I32Const(SIMD_BYTE_LANES));
        f.instruction(&Instruction::I32Add);
        index.store(f);
        self.emit_branch_to_target(simd_fill, f);
        self.pop_control(ControlFrameKind::Loop);
        f.instruction(&Instruction::End);
        s.release_i32_local(lane_index, f);
        f.release_typed_local(vector);
        self.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);
        let complete = self.open_frame(ControlFrameKind::Block, f);
        let fill = self.open_frame(ControlFrameKind::Loop, f);
        index.load(f);
        length.load(f);
        f.instruction(&Instruction::I32GeU);
        self.emit_branch_if_to_target(complete, f);
        offset.load(f);
        index.load(f);
        f.instruction(&Instruction::I32Add);
        src_index.store(f);
        byte_array.read(&bytes, src_index, s, f).store(unit, f);
        unit.load(f);
        emit_latin1_uppercase_test(unit, f);
        f.instruction(&Instruction::I32Const(5));
        f.instruction(&Instruction::I32Shl);
        f.instruction(&Instruction::I32Add);
        unit.store(f);
        construction.write(index, unit, s, f);
        emit_string_index_increment(index, f);
        self.emit_branch_to_target(fill, f);
        self.pop_control(ControlFrameKind::Loop);
        f.instruction(&Instruction::End);
        self.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);
        let result = s
            .reserve_gc_local(f)
            .initialize(construction.publish(s, f), f);
        output.value().set_reference(&result, s, f);
        result.clear(f);
        self.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);
        output.set_kind(CompletionKind::Normal, f);
        for local in [first_uppercase, unit, src_index, index, length, offset] {
            s.release_i32_local(local, f);
        }
        bytes.clear(f);
        Ok(())
    }

    fn emit_native_string_abrupt_exit(
        &mut self,
        pending: &CompletionLocals,
        output: &CompletionLocals,
        exit: ControlTarget,
        f: &mut Function,
    ) {
        pending.kind().load(f);
        f.instruction(&Instruction::I32Const(CompletionKind::Throw.code() as i32));
        f.instruction(&Instruction::I32Eq);
        self.open_frame(ControlFrameKind::If, f);
        output.copy_from(pending, f);
        self.emit_branch_to_target(exit, f);
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);
    }

    fn emit_native_string_error_if(
        &mut self,
        message: RuntimeErrorMessage,
        kind: NativeErrorKind,
        output: &CompletionLocals,
        exit: ControlTarget,
        f: &mut Function,
    ) -> Result<(), EmitError> {
        self.open_frame(ControlFrameKind::If, f);
        self.emit_throw_current_function_realm_error(kind, message, output, f)?;
        self.emit_branch_to_target(exit, f);
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);
        Ok(())
    }

    fn emit_native_string_require_coercible(
        &mut self,
        value: &ValueLocals,
        output: &CompletionLocals,
        exit: ControlTarget,
        f: &mut Function,
    ) -> Result<(), EmitError> {
        self.compile_nullish_tagged_i32(value.tag(), f)?;
        self.emit_native_string_error_if(
            RuntimeErrorMessage::STRING_PROTOTYPE_METHOD_RECEIVER_IS_NULL_OR_UNDEFINED,
            NativeErrorKind::TypeError,
            output,
            exit,
            f,
        )
    }

    fn emit_with_native_string_receiver(
        &mut self,
        f: &mut Function,
        consume: impl FnOnce(
            &mut Self,
            &GcLocal<StringValue>,
            &CompletionLocals,
            ControlTarget,
            &mut Function,
        ) -> Result<(), EmitError>,
    ) -> Result<(), EmitError> {
        let s = self.runtime_schema();
        let receiver = s.reserve_value_local(f);
        let output = s.reserve_completion(f);
        let pending = s.reserve_completion(f);
        self.compile_this_to_locals(&receiver, f)?;
        output.initialize(f);
        let exit = self.open_frame(ControlFrameKind::Block, f);
        self.emit_native_string_require_coercible(&receiver, &output, exit, f)?;
        self.emit_value_to_string_payload(&receiver, &pending, f)?;
        self.emit_native_string_abrupt_exit(&pending, &output, exit, f);
        let string = s
            .reserve_gc_local(f)
            .initialize(pending.value().cast_reference::<StringValue>(s, f), f);
        consume(self, &string, &output, exit, f)?;
        string.clear(f);
        self.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);
        self.completion().copy_from(&output, f);
        pending.clear(f);
        output.clear(f);
        receiver.clear(f);
        Ok(())
    }

    pub(crate) fn emit_native_gc_string_length(
        &self,
        string: &GcLocal<StringValue>,
        length: I64Local,
        f: &mut Function,
    ) {
        self.emit_string_length_i32(string, f);
        f.instruction(&Instruction::I64ExtendI32U);
        length.store(f);
    }

    fn emit_native_string_static(
        &self,
        text: &str,
        f: &mut Function,
    ) -> GcStackReference<StringValue> {
        let s = self.runtime_schema();
        let units: Vec<u16> = text.encode_utf16().collect();
        let length = s.reserve_i32_local(f);
        let index = s.reserve_i32_local(f);
        let unit = s.reserve_i32_local(f);
        f.instruction(&Instruction::I32Const(
            i32::try_from(units.len()).expect("literal fits GC String"),
        ));
        length.store(f);
        let result = if units.iter().all(|&u| u <= 0xFF) {
            let construction =
                Latin1StringConstruction::allocate(s, s.reserve_gc_local(f), length, f);
            for (ordinal, code) in units.into_iter().enumerate() {
                f.instruction(&Instruction::I32Const(
                    i32::try_from(ordinal).expect("literal unit fits GC String"),
                ));
                index.store(f);
                f.instruction(&Instruction::I32Const(i32::from(code)));
                unit.store(f);
                construction.write(index, unit, s, f);
            }
            construction.publish(s, f)
        } else {
            let construction = StringConstruction::allocate(s, s.reserve_gc_local(f), length, f);
            for (ordinal, code) in units.into_iter().enumerate() {
                f.instruction(&Instruction::I32Const(
                    i32::try_from(ordinal).expect("literal unit fits GC String"),
                ));
                index.store(f);
                f.instruction(&Instruction::I32Const(i32::from(code)));
                unit.store(f);
                construction.write(index, unit, s, f);
            }
            construction.publish(s, f)
        };
        s.release_i32_local(unit, f);
        s.release_i32_local(index, f);
        s.release_i32_local(length, f);
        result
    }

    fn emit_native_string_normal_reference(
        &self,
        string: &GcLocal<StringValue>,
        output: &CompletionLocals,
        f: &mut Function,
    ) {
        let value = self.runtime_schema().reserve_value_local(f);
        value.set_reference(string, self.runtime_schema(), f);
        output.set_normal(&value, f);
        value.clear(f);
    }

    pub(crate) fn emit_string_prototype_value_of_builtin(
        &mut self,
        f: &mut Function,
    ) -> Result<(), EmitError> {
        let s = self.runtime_schema();
        let receiver = s.reserve_value_local(f);
        let value = s.reserve_value_local(f);
        let output = s.reserve_completion(f);
        self.compile_this_to_locals(&receiver, f)?;
        value.copy_from(&receiver, f);
        receiver.reference().load(f);
        f.instruction(&Instruction::RefTestNonNull(
            s.reference_type::<PrimitiveBox>(GcNullability::NonNullable)
                .heap_type,
        ));
        self.open_frame(ControlFrameKind::If, f);
        let boxed = s
            .reserve_gc_local(f)
            .initialize(receiver.cast_reference::<PrimitiveBox>(s, f), f);
        let stored = s.reserve_gc_local(f).initialize(
            s.struct_type::<PrimitiveBox>()
                .field(PrimitiveBoxSchema::PRIMITIVE)
                .read(&boxed, s, f)
                .reference(),
            f,
        );
        s.struct_type::<StoredValue>()
            .read_into(&stored, &value, s, f);
        stored.clear(f);
        boxed.clear(f);
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);
        value.tag().load(f);
        f.instruction(&Instruction::I32Const(WasmRuntimeValueTag::String.tag()));
        f.instruction(&Instruction::I32Ne);
        self.open_frame(ControlFrameKind::If, f);
        self.emit_throw_current_function_realm_error(
            NativeErrorKind::TypeError,
            RuntimeErrorMessage::STRING_PROTOTYPE_METHOD_REQUIRES_A_STRING_RECEIVER,
            &output,
            f,
        )?;
        f.instruction(&Instruction::Else);
        output.set_normal(&value, f);
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);
        self.completion().copy_from(&output, f);
        output.clear(f);
        value.clear(f);
        receiver.clear(f);
        Ok(())
    }

    pub(crate) fn emit_string_prototype_char_at_builtin(
        &mut self,
        f: &mut Function,
    ) -> Result<(), EmitError> {
        self.emit_native_string_character(StringCharacterOperation::CharAt, f)
    }
    pub(crate) fn emit_string_prototype_at_builtin(
        &mut self,
        f: &mut Function,
    ) -> Result<(), EmitError> {
        self.emit_native_string_character(StringCharacterOperation::At, f)
    }
    pub(crate) fn emit_string_prototype_char_code_at_builtin(
        &mut self,
        f: &mut Function,
    ) -> Result<(), EmitError> {
        self.emit_native_string_character(StringCharacterOperation::CharCodeAt, f)
    }
    pub(crate) fn emit_string_prototype_code_point_at_builtin(
        &mut self,
        f: &mut Function,
    ) -> Result<(), EmitError> {
        self.emit_native_string_character(StringCharacterOperation::CodePointAt, f)
    }

    fn emit_native_string_character(
        &mut self,
        operation: StringCharacterOperation,
        f: &mut Function,
    ) -> Result<(), EmitError> {
        self.emit_with_native_string_receiver(f, |b, string, output, exit, f| {
            let s = b.runtime_schema();
            let argument = s.reserve_value_local(f);
            let pending = s.reserve_completion(f);
            let length = s.reserve_i64_local(f);
            let integer_bits = s.reserve_i64_local(f);
            let index = s.reserve_i64_local(f);
            let end = s.reserve_i64_local(f);
            let code = s.reserve_i32_local(f);
            let next_code = s.reserve_i32_local(f);
            let bits = s.reserve_i64_local(f);
            let result = s.reserve_value_local(f);
            b.emit_native_gc_string_length(string, length, f);
            b.emit_builtin_arg_to_value(0, &argument, f);
            b.emit_value_to_number_payload(&argument, &pending, f)?;
            b.emit_native_string_abrupt_exit(&pending, output, exit, f);
            b.emit_to_integer_or_infinity_number_payload_from_number_payload(
                pending.value().scalar(),
                integer_bits,
                f,
            );
            integer_bits.load(f);
            f.instruction(&Instruction::F64ReinterpretI64);
            f.instruction(&Instruction::I64TruncSatF64S);
            index.store(f);
            if matches!(&operation, StringCharacterOperation::At) {
                index.load(f);
                f.instruction(&Instruction::I64Const(0));
                f.instruction(&Instruction::I64LtS);
                b.open_frame(ControlFrameKind::If, f);
                index.load(f);
                length.load(f);
                f.instruction(&Instruction::I64Add);
                index.store(f);
                b.pop_control(ControlFrameKind::If);
                f.instruction(&Instruction::End);
            }
            index.load(f);
            f.instruction(&Instruction::I64Const(0));
            f.instruction(&Instruction::I64LtS);
            index.load(f);
            length.load(f);
            f.instruction(&Instruction::I64GeU);
            f.instruction(&Instruction::I32Or);
            b.open_frame(ControlFrameKind::If, f);
            match &operation {
                StringCharacterOperation::CharAt => {
                    let empty = s
                        .reserve_gc_local(f)
                        .initialize(b.emit_native_string_static("", f), f);
                    result.set_reference(&empty, s, f);
                    empty.clear(f);
                }
                StringCharacterOperation::CharCodeAt => {
                    f.instruction(&Instruction::I64Const(f64::NAN.to_bits() as i64));
                    bits.store(f);
                    result.set_number(bits, f);
                }
                StringCharacterOperation::At | StringCharacterOperation::CodePointAt => {
                    result.set_undefined(f)
                }
            }
            output.set_normal(&result, f);
            f.instruction(&Instruction::Else);
            b.emit_gc_string_code_unit_i32(string, index, f);
            code.store(f);
            match &operation {
                StringCharacterOperation::CharAt | StringCharacterOperation::At => {
                    let one = s.reserve_gc_local(f).initialize(string.load(s, f), f);
                    // The validated index selects one UTF-16 unit, including
                    // lone surrogates. Keep full-span immutable value reuse.
                    length.load(f);
                    f.instruction(&Instruction::I64Const(1));
                    f.instruction(&Instruction::I64Ne);
                    b.open_frame(ControlFrameKind::If, f);
                    one.replace(emit_single_code_unit_string(code, s, f), f);
                    b.pop_control(ControlFrameKind::If);
                    f.instruction(&Instruction::End);
                    result.set_reference(&one, s, f);
                    one.clear(f);
                }
                StringCharacterOperation::CharCodeAt => {
                    code.load(f);
                    f.instruction(&Instruction::F64ConvertI32U);
                    f.instruction(&Instruction::I64ReinterpretF64);
                    bits.store(f);
                    result.set_number(bits, f);
                }
                StringCharacterOperation::CodePointAt => {
                    code.load(f);
                    f.instruction(&Instruction::I32Const(0xd800));
                    f.instruction(&Instruction::I32GeU);
                    code.load(f);
                    f.instruction(&Instruction::I32Const(0xdbff));
                    f.instruction(&Instruction::I32LeU);
                    f.instruction(&Instruction::I32And);
                    index.load(f);
                    f.instruction(&Instruction::I64Const(1));
                    f.instruction(&Instruction::I64Add);
                    end.store(f);
                    end.load(f);
                    length.load(f);
                    f.instruction(&Instruction::I64LtU);
                    f.instruction(&Instruction::I32And);
                    b.open_frame(ControlFrameKind::If, f);
                    b.emit_gc_string_code_unit_i32(string, end, f);
                    next_code.store(f);
                    next_code.load(f);
                    f.instruction(&Instruction::I32Const(0xdc00));
                    f.instruction(&Instruction::I32GeU);
                    next_code.load(f);
                    f.instruction(&Instruction::I32Const(0xdfff));
                    f.instruction(&Instruction::I32LeU);
                    f.instruction(&Instruction::I32And);
                    b.open_frame(ControlFrameKind::If, f);
                    code.load(f);
                    f.instruction(&Instruction::I32Const(0xd800));
                    f.instruction(&Instruction::I32Sub);
                    f.instruction(&Instruction::I32Const(10));
                    f.instruction(&Instruction::I32Shl);
                    next_code.load(f);
                    f.instruction(&Instruction::I32Const(0xdc00));
                    f.instruction(&Instruction::I32Sub);
                    f.instruction(&Instruction::I32Add);
                    f.instruction(&Instruction::I32Const(0x10000));
                    f.instruction(&Instruction::I32Add);
                    code.store(f);
                    b.pop_control(ControlFrameKind::If);
                    f.instruction(&Instruction::End);
                    b.pop_control(ControlFrameKind::If);
                    f.instruction(&Instruction::End);
                    code.load(f);
                    f.instruction(&Instruction::F64ConvertI32U);
                    f.instruction(&Instruction::I64ReinterpretF64);
                    bits.store(f);
                    result.set_number(bits, f);
                }
            }
            output.set_normal(&result, f);
            b.pop_control(ControlFrameKind::If);
            f.instruction(&Instruction::End);
            result.clear(f);
            s.release_i64_local(bits, f);
            s.release_i32_local(next_code, f);
            s.release_i32_local(code, f);
            s.release_i64_local(end, f);
            s.release_i64_local(index, f);
            s.release_i64_local(integer_bits, f);
            s.release_i64_local(length, f);
            pending.clear(f);
            argument.clear(f);
            Ok(())
        })
    }

    pub(crate) fn compile_string_concat_builtin(
        &mut self,
        f: &mut Function,
    ) -> Result<(), EmitError> {
        self.emit_with_native_string_receiver(f, |b, string, output, exit, f| {
            let s = b.runtime_schema();
            let arguments = s.reserve_gc_local(f).initialize(
                b.body_entry_locals()
                    .expect("native String entry")
                    .arguments()
                    .load(s, f),
                f,
            );
            let count = s.reserve_i32_local(f);
            s.array_type::<ValueArray>().length(&arguments, s, f);
            count.store(f);
            // Keep the existing allocation path for small argument lists.
            count.load(f);
            f.instruction(&Instruction::I32Const(4));
            f.instruction(&Instruction::I32LeU);
            b.open_frame(ControlFrameKind::If, f);
            let index = s.reserve_i32_local(f);
            let argument = s.reserve_value_local(f);
            let pending = s.reserve_completion(f);
            let current = s.reserve_gc_local(f).initialize(string.load(s, f), f);
            f.instruction(&Instruction::I32Const(0));
            index.store(f);
            let done = b.open_frame(ControlFrameKind::Block, f);
            let next = b.open_frame(ControlFrameKind::Loop, f);
            index.load(f);
            count.load(f);
            f.instruction(&Instruction::I32GeU);
            b.emit_branch_if_to_target(done, f);
            b.emit_argument_vector_entry_to_value(&arguments, index, &argument, f);
            b.emit_value_to_string_payload(&argument, &pending, f)?;
            b.emit_native_string_abrupt_exit(&pending, output, exit, f);
            let part = s
                .reserve_gc_local(f)
                .initialize(pending.value().cast_reference::<StringValue>(s, f), f);
            // R + nextString past `MAX_STRING_LENGTH` is a RangeError before
            // a later argument's ToString runs, as in the batched path.
            let total = s.reserve_i64_local(f);
            let length = s.reserve_i64_local(f);
            b.emit_native_gc_string_length(&current, total, f);
            b.emit_native_gc_string_length(&part, length, f);
            total.load(f);
            length.load(f);
            f.instruction(&Instruction::I64Add);
            f.instruction(&Instruction::I64Const(crate::gc_types::MAX_STRING_LENGTH));
            f.instruction(&Instruction::I64GtU);
            s.release_i64_local(length, f);
            s.release_i64_local(total, f);
            b.emit_native_string_error_if(
                RuntimeErrorMessage::STRING_LENGTH_EXCEEDS_IMPLEMENTATION_LIMIT,
                NativeErrorKind::RangeError,
                output,
                exit,
                f,
            )?;
            current.replace(b.emit_concat_gc_strings(&current, &part, f), f);
            part.clear(f);
            index.load(f);
            f.instruction(&Instruction::I32Const(1));
            f.instruction(&Instruction::I32Add);
            index.store(f);
            argument.set_undefined(f);
            b.emit_branch_to_target(next, f);
            b.pop_control(ControlFrameKind::Loop);
            f.instruction(&Instruction::End);
            b.pop_control(ControlFrameKind::Block);
            f.instruction(&Instruction::End);
            b.emit_native_string_normal_reference(&current, output, f);
            current.clear(f);
            pending.clear(f);
            argument.clear(f);
            s.release_i32_local(index, f);
            f.instruction(&Instruction::Else);
            b.emit_batched_string_concat(string, &arguments, count, output, exit, f)?;
            b.pop_control(ControlFrameKind::If);
            f.instruction(&Instruction::End);
            s.release_i32_local(count, f);
            arguments.clear(f);
            Ok(())
        })
    }

    pub(crate) fn emit_string_prototype_iterator_builtin(
        &mut self,
        f: &mut Function,
    ) -> Result<(), EmitError> {
        self.emit_with_native_string_receiver(f, |b, string, output, _, f| {
            let s = b.runtime_schema();
            let iterator = s
                .reserve_gc_local(f)
                .initialize(b.emit_string_iterator_create_from_local(string, f)?, f);
            let value = s.reserve_value_local(f);
            value.set_reference(&iterator, s, f);
            output.set_normal(&value, f);
            value.clear(f);
            iterator.clear(f);
            Ok(())
        })
    }

    pub(crate) fn emit_string_prototype_locale_compare_builtin(
        &mut self,
        f: &mut Function,
    ) -> Result<(), EmitError> {
        self.emit_with_native_string_receiver(f, |b, string, output, _, f| {
            let s = b.runtime_schema();
            let comparison = s.reserve_value_local(f);
            let locales = s.reserve_value_local(f);
            let options = s.reserve_value_local(f);
            b.emit_builtin_arg_to_value(0, &comparison, f);
            b.emit_builtin_arg_to_value(1, &locales, f);
            b.emit_builtin_arg_to_value(2, &options, f);
            b.emit_intrinsic_string_locale_compare(
                string,
                &comparison,
                &locales,
                &options,
                output,
                f,
            )?;
            options.clear(f);
            locales.clear(f);
            comparison.clear(f);
            Ok(())
        })
    }

    pub(crate) fn emit_string_prototype_trim_builtin(
        &mut self,
        f: &mut Function,
    ) -> Result<(), EmitError> {
        self.emit_native_string_trim(StringTrimOperation::Both, f)
    }
    pub(crate) fn emit_string_prototype_trim_start_builtin(
        &mut self,
        f: &mut Function,
    ) -> Result<(), EmitError> {
        self.emit_native_string_trim(StringTrimOperation::Start, f)
    }
    pub(crate) fn emit_string_prototype_trim_end_builtin(
        &mut self,
        f: &mut Function,
    ) -> Result<(), EmitError> {
        self.emit_native_string_trim(StringTrimOperation::End, f)
    }
    fn emit_native_string_trim(
        &mut self,
        operation: StringTrimOperation,
        f: &mut Function,
    ) -> Result<(), EmitError> {
        self.emit_with_native_string_receiver(f, |b, string, output, _, f| {
            let s = b.runtime_schema();
            let start = s.reserve_i64_local(f);
            let end = s.reserve_i64_local(f);
            b.emit_gc_string_trim_range_mode(string, start, end, operation, f);
            let selected = s
                .reserve_gc_local(f)
                .initialize(b.emit_gc_string_slice(string, start, end, f), f);
            b.emit_native_string_normal_reference(&selected, output, f);
            selected.clear(f);
            s.release_i64_local(end, f);
            s.release_i64_local(start, f);
            Ok(())
        })
    }
}

const SIMD_CODE_UNIT_LANES: i32 = 8;
const SIMD_CODE_UNIT_THRESHOLD: i32 = 2 * SIMD_CODE_UNIT_LANES;
const SIMD_BYTE_LANES: i32 = 16;
const SIMD_BYTE_THRESHOLD: i32 = 2 * SIMD_BYTE_LANES;

const fn splat_u8(byte: u8) -> i128 {
    u128::from_ne_bytes([byte; 16]) as i128
}

const fn splat_u16(unit: u16) -> i128 {
    let lane = unit as u128;
    (lane
        | (lane << 16)
        | (lane << 32)
        | (lane << 48)
        | (lane << 64)
        | (lane << 80)
        | (lane << 96)
        | (lane << 112)) as i128
}

fn emit_load_byte_x16(
    bytes: &GcLocal<ByteArray>,
    base: I32Local,
    lane_index: I32Local,
    vector: u32,
    schema: &RuntimeSchema,
    function: &mut Function,
) {
    let byte_array = schema.array_type::<ByteArray>();
    function.instruction(&Instruction::V128Const(0));
    for lane in 0..SIMD_BYTE_LANES as u8 {
        let index = if lane == 0 {
            base
        } else {
            base.load(function);
            function.instruction(&Instruction::I32Const(i32::from(lane)));
            function.instruction(&Instruction::I32Add);
            lane_index.store(function);
            lane_index
        };
        let _ = byte_array.read(bytes, index, schema, function);
        function.instruction(&Instruction::I8x16ReplaceLane(lane));
    }
    function.instruction(&Instruction::LocalSet(vector));
}

fn emit_store_byte_x16(
    construction: &Latin1StringConstruction,
    base: I32Local,
    lane_index: I32Local,
    byte: I32Local,
    vector: u32,
    schema: &RuntimeSchema,
    function: &mut Function,
) {
    for lane in 0..SIMD_BYTE_LANES as u8 {
        let write_index = if lane == 0 {
            base
        } else {
            base.load(function);
            function.instruction(&Instruction::I32Const(i32::from(lane)));
            function.instruction(&Instruction::I32Add);
            lane_index.store(function);
            lane_index
        };
        function.instruction(&Instruction::LocalGet(vector));
        function.instruction(&Instruction::I8x16ExtractLaneU(lane));
        byte.store(function);
        construction.write(write_index, byte, schema, function);
    }
}

/// Pushes an `i8x16` mask with `0xFF` in each Latin-1 uppercase lane
/// (`'A'..='Z'`, `0xC0..=0xD6`, `0xD8..=0xDE`) and `0x00` elsewhere.
fn emit_latin1_uppercase_mask_i8x16(vector: u32, f: &mut Function) {
    f.instruction(&Instruction::LocalGet(vector));
    f.instruction(&Instruction::V128Const(splat_u8(0x41)));
    f.instruction(&Instruction::I8x16Sub);
    f.instruction(&Instruction::V128Const(splat_u8(26)));
    f.instruction(&Instruction::I8x16LtU);
    f.instruction(&Instruction::LocalGet(vector));
    f.instruction(&Instruction::V128Const(splat_u8(0xC0)));
    f.instruction(&Instruction::I8x16Sub);
    f.instruction(&Instruction::V128Const(splat_u8(31)));
    f.instruction(&Instruction::I8x16LtU);
    f.instruction(&Instruction::LocalGet(vector));
    f.instruction(&Instruction::V128Const(splat_u8(0xD7)));
    f.instruction(&Instruction::I8x16Ne);
    f.instruction(&Instruction::V128And);
    f.instruction(&Instruction::V128Or);
}

fn emit_load_code_unit_x8(
    units: &GcLocal<CodeUnitArray>,
    base: I32Local,
    lane_index: I32Local,
    vector: u32,
    schema: &RuntimeSchema,
    function: &mut Function,
) {
    let code_units = schema.array_type::<CodeUnitArray>();
    function.instruction(&Instruction::V128Const(0));
    for lane in 0..SIMD_CODE_UNIT_LANES as u8 {
        let index = if lane == 0 {
            base
        } else {
            base.load(function);
            function.instruction(&Instruction::I32Const(i32::from(lane)));
            function.instruction(&Instruction::I32Add);
            lane_index.store(function);
            lane_index
        };
        let _ = code_units.read(units, index, schema, function);
        function.instruction(&Instruction::I16x8ReplaceLane(lane));
    }
    function.instruction(&Instruction::LocalSet(vector));
}

fn emit_store_code_unit_x8(
    construction: &StringConstruction,
    base: I32Local,
    lane_index: I32Local,
    unit: I32Local,
    vector: u32,
    schema: &RuntimeSchema,
    function: &mut Function,
) {
    for lane in 0..SIMD_CODE_UNIT_LANES as u8 {
        let write_index = if lane == 0 {
            base
        } else {
            base.load(function);
            function.instruction(&Instruction::I32Const(i32::from(lane)));
            function.instruction(&Instruction::I32Add);
            lane_index.store(function);
            lane_index
        };
        function.instruction(&Instruction::LocalGet(vector));
        function.instruction(&Instruction::I16x8ExtractLaneU(lane));
        unit.store(function);
        construction.write(write_index, unit, schema, function);
    }
}

fn emit_latin1_uppercase_test(unit: I32Local, f: &mut Function) {
    for (index, (first, last)) in [(0x41, 0x5a), (0xc0, 0xd6), (0xd8, 0xde)]
        .into_iter()
        .enumerate()
    {
        unit.load(f);
        f.instruction(&Instruction::I32Const(first));
        f.instruction(&Instruction::I32Sub);
        f.instruction(&Instruction::I32Const(last - first));
        f.instruction(&Instruction::I32LeU);
        if index != 0 {
            f.instruction(&Instruction::I32Or);
        }
    }
}

fn emit_string_index_increment(index: I32Local, f: &mut Function) {
    index.load(f);
    f.instruction(&Instruction::I32Const(1));
    f.instruction(&Instruction::I32Add);
    index.store(f);
}

impl FunctionBuilder<'_> {
    pub(crate) fn emit_string_prototype_index_of_builtin(
        &mut self,
        f: &mut Function,
    ) -> Result<(), EmitError> {
        self.emit_native_string_search(StringSearchOperation::IndexOf, f)
    }
    pub(crate) fn emit_string_prototype_last_index_of_builtin(
        &mut self,
        f: &mut Function,
    ) -> Result<(), EmitError> {
        self.emit_native_string_search(StringSearchOperation::LastIndexOf, f)
    }
    pub(crate) fn emit_string_prototype_starts_with_builtin(
        &mut self,
        f: &mut Function,
    ) -> Result<(), EmitError> {
        self.emit_native_string_search(StringSearchOperation::StartsWith, f)
    }
    pub(crate) fn emit_string_prototype_ends_with_builtin(
        &mut self,
        f: &mut Function,
    ) -> Result<(), EmitError> {
        self.emit_native_string_search(StringSearchOperation::EndsWith, f)
    }
    pub(crate) fn emit_string_prototype_includes_builtin(
        &mut self,
        f: &mut Function,
    ) -> Result<(), EmitError> {
        self.emit_native_string_search(StringSearchOperation::Includes, f)
    }

    fn emit_native_string_search(
        &mut self,
        operation: StringSearchOperation,
        f: &mut Function,
    ) -> Result<(), EmitError> {
        self.emit_with_native_string_receiver(f,|b,string,output,exit,f| {
            let s=b.runtime_schema();
            let argument=s.reserve_value_local(f); let position_argument=s.reserve_value_local(f);
            let pending=s.reserve_completion(f); let result=s.reserve_value_local(f);
            let length=s.reserve_i64_local(f); let needle_length=s.reserve_i64_local(f); let position=s.reserve_i64_local(f); let cursor=s.reserve_i64_local(f); let offset=s.reserve_i64_local(f); let source_index=s.reserve_i64_local(f); let found_index=s.reserve_i64_local(f); let bits=s.reserve_i64_local(f);
            let is_regexp=s.reserve_i32_local(f); let equal=s.reserve_i32_local(f); let found=s.reserve_i32_local(f); let unit=s.reserve_i32_local(f);
            b.emit_native_gc_string_length(string,length,f);
            b.emit_builtin_arg_to_value(0,&argument,f); b.emit_builtin_arg_to_value(1,&position_argument,f);
            let reject=match &operation {
                StringSearchOperation::StartsWith=>Some(RuntimeErrorMessage::FIRST_ARGUMENT_TO_STRING_PROTOTYPE_STARTSWITH_MUST_NOT_BE_A_REGEXP),
                StringSearchOperation::EndsWith=>Some(RuntimeErrorMessage::FIRST_ARGUMENT_TO_STRING_PROTOTYPE_ENDSWITH_MUST_NOT_BE_A_REGEXP),
                StringSearchOperation::Includes=>Some(RuntimeErrorMessage::FIRST_ARGUMENT_TO_STRING_PROTOTYPE_INCLUDES_MUST_NOT_BE_A_REGEXP),
                StringSearchOperation::IndexOf|StringSearchOperation::LastIndexOf=>None,
            };
            if let Some(message)=reject {
                b.emit_string_search_argument_is_regexp_to_local(&argument,is_regexp,&pending,f)?;
                b.emit_native_string_abrupt_exit(&pending,output,exit,f); is_regexp.load(f);
                b.emit_native_string_error_if(message,NativeErrorKind::TypeError,output,exit,f)?;
            }
            b.emit_value_to_string_payload(&argument,&pending,f)?;
            b.emit_native_string_abrupt_exit(&pending,output,exit,f);
            let needle=s.reserve_gc_local(f).initialize(pending.value().cast_reference::<StringValue>(s,f),f);
            b.emit_native_gc_string_length(&needle,needle_length,f);
            if matches!(&operation,StringSearchOperation::EndsWith) {
                position_argument.tag().load(f); f.instruction(&Instruction::I32Const(WasmRuntimeValueTag::Undefined.tag())); f.instruction(&Instruction::I32Eq);
                b.open_frame(ControlFrameKind::If,f); length.load(f); position.store(f);
                f.instruction(&Instruction::Else);
            }
            b.emit_value_to_number_payload(&position_argument,&pending,f)?;
            b.emit_native_string_abrupt_exit(&pending,output,exit,f); pending.value().scalar().load(f); bits.store(f);
            if matches!(&operation,StringSearchOperation::LastIndexOf) {
                bits.load(f); f.instruction(&Instruction::F64ReinterpretI64); bits.load(f); f.instruction(&Instruction::F64ReinterpretI64); f.instruction(&Instruction::F64Ne);
                b.open_frame(ControlFrameKind::If,f);
                f.instruction(&Instruction::I64Const(f64::INFINITY.to_bits() as i64)); bits.store(f);
                b.pop_control(ControlFrameKind::If); f.instruction(&Instruction::End);
            }
            b.emit_to_integer_clamped_to_string_len(bits,length,position,f);
            if matches!(&operation,StringSearchOperation::EndsWith) {
                b.pop_control(ControlFrameKind::If); f.instruction(&Instruction::End);
            }
            f.instruction(&Instruction::I32Const(0)); found.store(f);
            f.instruction(&Instruction::I64Const(-1)); found_index.store(f);
            let searched=b.open_frame(ControlFrameKind::Block,f);
            needle_length.load(f); length.load(f); f.instruction(&Instruction::I64GtU); b.emit_branch_if_to_target(searched,f);
            position.load(f); cursor.store(f);
            match &operation {
                StringSearchOperation::EndsWith=>{
                    needle_length.load(f); position.load(f); f.instruction(&Instruction::I64GtU); b.emit_branch_if_to_target(searched,f);
                    position.load(f); needle_length.load(f); f.instruction(&Instruction::I64Sub); cursor.store(f);
                }
                StringSearchOperation::LastIndexOf=>{
                    length.load(f); needle_length.load(f); f.instruction(&Instruction::I64Sub); source_index.store(f);
                    cursor.load(f); source_index.load(f); f.instruction(&Instruction::I64GtU);
                    b.open_frame(ControlFrameKind::If,f); source_index.load(f); cursor.store(f); b.pop_control(ControlFrameKind::If); f.instruction(&Instruction::End);
                }
                StringSearchOperation::IndexOf|StringSearchOperation::StartsWith|StringSearchOperation::Includes=>{}
            }
            let at=s.reserve_i32_local(f);
            b.emit_string_is_latin1_i32(string,f);
            b.emit_string_is_latin1_i32(&needle,f);
            f.instruction(&Instruction::I32And);
            b.open_frame(ControlFrameKind::If,f);
            {
                let byte_array=s.array_type::<ByteArray>();
                let s_l1=s.reserve_gc_local(f).initialize(string.load(s,f).cast_subtype::<Latin1String>(s,f),f);
                let string_bytes=s.reserve_gc_local(f).initialize(s.field(Latin1StringSchema::BYTES).read(&s_l1,s,f).reference(),f);
                let string_offset=s.reserve_i32_local(f);
                s.field(Latin1StringSchema::OFFSET).read(&s_l1,s,f).store(string_offset,f);
                s_l1.clear(f);
                let n_l1=s.reserve_gc_local(f).initialize(needle.load(s,f).cast_subtype::<Latin1String>(s,f),f);
                let needle_bytes=s.reserve_gc_local(f).initialize(s.field(Latin1StringSchema::BYTES).read(&n_l1,s,f).reference(),f);
                let needle_offset=s.reserve_i32_local(f);
                s.field(Latin1StringSchema::OFFSET).read(&n_l1,s,f).store(needle_offset,f);
                n_l1.clear(f);
                let next=b.open_frame(ControlFrameKind::Loop,f);
                cursor.load(f); length.load(f); needle_length.load(f); f.instruction(&Instruction::I64Sub); f.instruction(&Instruction::I64GtU); b.emit_branch_if_to_target(searched,f);
                if matches!(&operation,StringSearchOperation::IndexOf|StringSearchOperation::Includes) {
                    needle_length.load(f); f.instruction(&Instruction::I64Eqz); f.instruction(&Instruction::I32Eqz);
                    b.open_frame(ControlFrameKind::If,f);
                    let first=s.reserve_i32_local(f); let last=s.reserve_i32_local(f);
                    byte_array.read(&needle_bytes,needle_offset,s,f).store(first,f);
                    string_offset.load(f); length.load(f); needle_length.load(f); f.instruction(&Instruction::I64Sub); f.instruction(&Instruction::I64Const(1)); f.instruction(&Instruction::I64Add); f.instruction(&Instruction::I32WrapI64); f.instruction(&Instruction::I32Add); last.store(f);
                    string_offset.load(f); cursor.load(f); f.instruction(&Instruction::I32WrapI64); f.instruction(&Instruction::I32Add); at.store(f);
                    s.call_helper(crate::runtime_helpers::Latin1FindArguments::new(&string_bytes,at,last,first),b.runtime_helper_base()?,f).store(at,f);
                    at.load(f); last.load(f); f.instruction(&Instruction::I32GeU); b.emit_branch_if_to_target(searched,f);
                    at.load(f); string_offset.load(f); f.instruction(&Instruction::I32Sub); f.instruction(&Instruction::I64ExtendI32U); cursor.store(f);
                    needle_length.load(f); f.instruction(&Instruction::I64Const(1)); f.instruction(&Instruction::I64Eq);
                    b.open_frame(ControlFrameKind::If,f);
                    f.instruction(&Instruction::I32Const(1)); found.store(f); cursor.load(f); found_index.store(f); b.emit_branch_to_target(searched,f);
                    b.pop_control(ControlFrameKind::If); f.instruction(&Instruction::End);
                    s.release_i32_local(last,f); s.release_i32_local(first,f);
                    b.pop_control(ControlFrameKind::If); f.instruction(&Instruction::End);
                }
                f.instruction(&Instruction::I32Const(1)); equal.store(f);
                f.instruction(&Instruction::I64Const(0)); offset.store(f);
                let compared=b.open_frame(ControlFrameKind::Block,f); let compare=b.open_frame(ControlFrameKind::Loop,f);
                offset.load(f); needle_length.load(f); f.instruction(&Instruction::I64GeU); b.emit_branch_if_to_target(compared,f);
                cursor.load(f); offset.load(f); f.instruction(&Instruction::I64Add); source_index.store(f);
                string_offset.load(f); source_index.load(f); f.instruction(&Instruction::I32WrapI64); f.instruction(&Instruction::I32Add); at.store(f);
                byte_array.read(&string_bytes,at,s,f).store(unit,f);
                needle_offset.load(f); offset.load(f); f.instruction(&Instruction::I32WrapI64); f.instruction(&Instruction::I32Add); at.store(f);
                byte_array.read(&needle_bytes,at,s,f); unit.load(f); f.instruction(&Instruction::I32Ne);
                b.open_frame(ControlFrameKind::If,f); f.instruction(&Instruction::I32Const(0)); equal.store(f); b.emit_branch_to_target(compared,f); b.pop_control(ControlFrameKind::If); f.instruction(&Instruction::End);
                offset.load(f); f.instruction(&Instruction::I64Const(1)); f.instruction(&Instruction::I64Add); offset.store(f); b.emit_branch_to_target(compare,f);
                b.pop_control(ControlFrameKind::Loop); f.instruction(&Instruction::End); b.pop_control(ControlFrameKind::Block); f.instruction(&Instruction::End);
                equal.load(f);
                b.open_frame(ControlFrameKind::If,f);
                f.instruction(&Instruction::I32Const(1)); found.store(f); cursor.load(f); found_index.store(f); b.emit_branch_to_target(searched,f);
                b.pop_control(ControlFrameKind::If); f.instruction(&Instruction::End);
                match &operation {
                    StringSearchOperation::StartsWith|StringSearchOperation::EndsWith=>b.emit_branch_to_target(searched,f),
                    StringSearchOperation::LastIndexOf=>{
                        cursor.load(f); f.instruction(&Instruction::I64Eqz); b.emit_branch_if_to_target(searched,f);
                        cursor.load(f); f.instruction(&Instruction::I64Const(1)); f.instruction(&Instruction::I64Sub); cursor.store(f); b.emit_branch_to_target(next,f);
                    }
                    StringSearchOperation::IndexOf|StringSearchOperation::Includes=>{
                        cursor.load(f); f.instruction(&Instruction::I64Const(1)); f.instruction(&Instruction::I64Add); cursor.store(f); b.emit_branch_to_target(next,f);
                    }
                }
                b.pop_control(ControlFrameKind::Loop); f.instruction(&Instruction::End);
                s.release_i32_local(needle_offset,f); needle_bytes.clear(f);
                s.release_i32_local(string_offset,f); string_bytes.clear(f);
            }
            f.instruction(&Instruction::Else);
            {
                let string_units=s.reserve_gc_local(f).initialize(b.emit_string_code_units(string,f),f);
                let needle_units=s.reserve_gc_local(f).initialize(b.emit_string_code_units(&needle,f),f);
                let next=b.open_frame(ControlFrameKind::Loop,f);
                cursor.load(f); length.load(f); needle_length.load(f); f.instruction(&Instruction::I64Sub); f.instruction(&Instruction::I64GtU); b.emit_branch_if_to_target(searched,f);
                if matches!(&operation,StringSearchOperation::IndexOf|StringSearchOperation::Includes) {
                    needle_length.load(f); f.instruction(&Instruction::I64Eqz); f.instruction(&Instruction::I32Eqz);
                    b.open_frame(ControlFrameKind::If,f);
                    let first=s.reserve_i32_local(f); let last=s.reserve_i32_local(f);
                    f.instruction(&Instruction::I32Const(0)); at.store(f);
                    s.array_type::<CodeUnitArray>().read(&needle_units,at,s,f).store(first,f);
                    length.load(f); needle_length.load(f); f.instruction(&Instruction::I64Sub); f.instruction(&Instruction::I64Const(1)); f.instruction(&Instruction::I64Add); f.instruction(&Instruction::I32WrapI64); last.store(f);
                    cursor.load(f); f.instruction(&Instruction::I32WrapI64); at.store(f);
                    s.call_helper(crate::runtime_helpers::CodeUnitFindArguments::new(&string_units,at,last,first),b.runtime_helper_base()?,f).store(at,f);
                    at.load(f); f.instruction(&Instruction::I64ExtendI32U); cursor.store(f);
                    at.load(f); last.load(f); f.instruction(&Instruction::I32GeU); b.emit_branch_if_to_target(searched,f);
                    needle_length.load(f); f.instruction(&Instruction::I64Const(1)); f.instruction(&Instruction::I64Eq);
                    b.open_frame(ControlFrameKind::If,f);
                    f.instruction(&Instruction::I32Const(1)); found.store(f); cursor.load(f); found_index.store(f); b.emit_branch_to_target(searched,f);
                    b.pop_control(ControlFrameKind::If); f.instruction(&Instruction::End);
                    s.release_i32_local(last,f); s.release_i32_local(first,f);
                    b.pop_control(ControlFrameKind::If); f.instruction(&Instruction::End);
                }
                f.instruction(&Instruction::I32Const(1)); equal.store(f);
                f.instruction(&Instruction::I64Const(0)); offset.store(f);
                let compared=b.open_frame(ControlFrameKind::Block,f); let compare=b.open_frame(ControlFrameKind::Loop,f);
                offset.load(f); needle_length.load(f); f.instruction(&Instruction::I64GeU); b.emit_branch_if_to_target(compared,f);
                cursor.load(f); offset.load(f); f.instruction(&Instruction::I64Add); source_index.store(f);
                source_index.load(f); f.instruction(&Instruction::I32WrapI64); at.store(f);
                s.array_type::<CodeUnitArray>().read(&string_units,at,s,f).store(unit,f);
                offset.load(f); f.instruction(&Instruction::I32WrapI64); at.store(f);
                s.array_type::<CodeUnitArray>().read(&needle_units,at,s,f); unit.load(f); f.instruction(&Instruction::I32Ne);
                b.open_frame(ControlFrameKind::If,f); f.instruction(&Instruction::I32Const(0)); equal.store(f); b.emit_branch_to_target(compared,f); b.pop_control(ControlFrameKind::If); f.instruction(&Instruction::End);
                offset.load(f); f.instruction(&Instruction::I64Const(1)); f.instruction(&Instruction::I64Add); offset.store(f); b.emit_branch_to_target(compare,f);
                b.pop_control(ControlFrameKind::Loop); f.instruction(&Instruction::End); b.pop_control(ControlFrameKind::Block); f.instruction(&Instruction::End);
                equal.load(f);
                b.open_frame(ControlFrameKind::If,f);
                f.instruction(&Instruction::I32Const(1)); found.store(f); cursor.load(f); found_index.store(f); b.emit_branch_to_target(searched,f);
                b.pop_control(ControlFrameKind::If); f.instruction(&Instruction::End);
                match &operation {
                    StringSearchOperation::StartsWith|StringSearchOperation::EndsWith=>b.emit_branch_to_target(searched,f),
                    StringSearchOperation::LastIndexOf=>{
                        cursor.load(f); f.instruction(&Instruction::I64Eqz); b.emit_branch_if_to_target(searched,f);
                        cursor.load(f); f.instruction(&Instruction::I64Const(1)); f.instruction(&Instruction::I64Sub); cursor.store(f); b.emit_branch_to_target(next,f);
                    }
                    StringSearchOperation::IndexOf|StringSearchOperation::Includes=>{
                        cursor.load(f); f.instruction(&Instruction::I64Const(1)); f.instruction(&Instruction::I64Add); cursor.store(f); b.emit_branch_to_target(next,f);
                    }
                }
                b.pop_control(ControlFrameKind::Loop); f.instruction(&Instruction::End);
                needle_units.clear(f); string_units.clear(f);
            }
            b.pop_control(ControlFrameKind::If); f.instruction(&Instruction::End);
            s.release_i32_local(at,f);
            b.pop_control(ControlFrameKind::Block); f.instruction(&Instruction::End);
            match operation {
                StringSearchOperation::IndexOf|StringSearchOperation::LastIndexOf=>{
                    found_index.load(f); f.instruction(&Instruction::F64ConvertI64S); f.instruction(&Instruction::I64ReinterpretF64); bits.store(f); result.set_number(bits,f);
                }
                StringSearchOperation::StartsWith|StringSearchOperation::EndsWith|StringSearchOperation::Includes=>result.set_boolean(found,f),
            }
            output.set_normal(&result,f);
            s.release_i32_local(unit,f); s.release_i32_local(found,f); s.release_i32_local(equal,f); s.release_i32_local(is_regexp,f);
            s.release_i64_local(bits,f); s.release_i64_local(found_index,f); s.release_i64_local(source_index,f); s.release_i64_local(offset,f); s.release_i64_local(cursor,f); s.release_i64_local(position,f); s.release_i64_local(needle_length,f); s.release_i64_local(length,f);
            needle.clear(f); result.clear(f); pending.clear(f); position_argument.clear(f); argument.clear(f); Ok(())
        })
    }

    pub(crate) fn emit_string_prototype_repeat_builtin(
        &mut self,
        f: &mut Function,
    ) -> Result<(), EmitError> {
        self.emit_with_native_string_receiver(f, |b, string, output, exit, f| {
            let s = b.runtime_schema();
            let argument = s.reserve_value_local(f);
            let pending = s.reserve_completion(f);
            let bits = s.reserve_i64_local(f);
            let count = s.reserve_i64_local(f);
            let length = s.reserve_i64_local(f);
            let target = s.reserve_i64_local(f);
            let allocated = s.reserve_i32_local(f);
            b.emit_builtin_arg_to_value(0, &argument, f);
            b.emit_value_to_number_payload(&argument, &pending, f)?;
            b.emit_native_string_abrupt_exit(&pending, output, exit, f);
            b.emit_to_integer_or_infinity_number_payload_from_number_payload(
                pending.value().scalar(),
                bits,
                f,
            );
            bits.load(f);
            f.instruction(&Instruction::F64ReinterpretI64);
            f.instruction(&Instruction::F64Const(Ieee64::from(0.0)));
            f.instruction(&Instruction::F64Lt);
            bits.load(f);
            f.instruction(&Instruction::F64ReinterpretI64);
            f.instruction(&Instruction::F64Abs);
            f.instruction(&Instruction::F64Const(Ieee64::from(f64::INFINITY)));
            f.instruction(&Instruction::F64Eq);
            f.instruction(&Instruction::I32Or);
            b.emit_native_string_error_if(
                RuntimeErrorMessage::REPEAT_COUNT_MUST_BE_NON_NEGATIVE_AND_FINITE,
                NativeErrorKind::RangeError,
                output,
                exit,
                f,
            )?;
            bits.load(f);
            f.instruction(&Instruction::F64ReinterpretI64);
            f.instruction(&Instruction::I64TruncSatF64U);
            count.store(f);
            b.emit_native_gc_string_length(string, length, f);
            length.load(f);
            f.instruction(&Instruction::I64Eqz);
            f.instruction(&Instruction::I32Eqz);
            b.open_frame(ControlFrameKind::If, f);
            count.load(f);
            f.instruction(&Instruction::I64Const(crate::gc_types::MAX_STRING_LENGTH));
            length.load(f);
            f.instruction(&Instruction::I64DivU);
            f.instruction(&Instruction::I64GtU);
            b.emit_native_string_error_if(
                RuntimeErrorMessage::STRING_LENGTH_EXCEEDS_IMPLEMENTATION_LIMIT,
                NativeErrorKind::RangeError,
                output,
                exit,
                f,
            )?;
            b.pop_control(ControlFrameKind::If);
            f.instruction(&Instruction::End);
            count.load(f);
            length.load(f);
            f.instruction(&Instruction::I64Mul);
            target.store(f);
            target.load(f);
            f.instruction(&Instruction::I32WrapI64);
            allocated.store(f);
            let zero = s.reserve_i32_local(f);
            zero.set_constant(0, f);
            b.emit_string_is_latin1_i32(string, f);
            f.likely(&Instruction::If(BlockType::Empty));
            {
                let l = s
                    .reserve_gc_local(f)
                    .initialize(string.load(s, f).cast_subtype::<Latin1String>(s, f), f);
                let source_bytes = s.reserve_gc_local(f).initialize(
                    s.field(Latin1StringSchema::BYTES)
                        .read(&l, s, f)
                        .reference(),
                    f,
                );
                let source_offset = s.reserve_i32_local(f);
                let pattern_length = s.reserve_i32_local(f);
                s.field(Latin1StringSchema::OFFSET)
                    .read(&l, s, f)
                    .store(source_offset, f);
                s.field(Latin1StringSchema::LENGTH)
                    .read(&l, s, f)
                    .store(pattern_length, f);
                l.clear(f);
                let construction =
                    Latin1StringConstruction::allocate(s, s.reserve_gc_local(f), allocated, f);
                construction.copy_repeated_bytes_from(
                    zero,
                    &source_bytes,
                    source_offset,
                    pattern_length,
                    allocated,
                    s,
                    f,
                );
                s.release_i32_local(pattern_length, f);
                s.release_i32_local(source_offset, f);
                source_bytes.clear(f);
                let repeated = s
                    .reserve_gc_local(f)
                    .initialize(construction.publish(s, f), f);
                b.emit_native_string_normal_reference(&repeated, output, f);
                repeated.clear(f);
            }
            f.instruction(&Instruction::Else);
            {
                let construction =
                    StringConstruction::allocate(s, s.reserve_gc_local(f), allocated, f);
                let source_units = s
                    .reserve_gc_local(f)
                    .initialize(b.emit_string_code_units(string, f), f);
                construction.copy_repeated_units_from(zero, &source_units, allocated, s, f);
                source_units.clear(f);
                let repeated = s
                    .reserve_gc_local(f)
                    .initialize(construction.publish(s, f), f);
                b.emit_native_string_normal_reference(&repeated, output, f);
                repeated.clear(f);
            }
            f.instruction(&Instruction::End);
            s.release_i32_local(zero, f);
            s.release_i32_local(allocated, f);
            s.release_i64_local(target, f);
            s.release_i64_local(length, f);
            s.release_i64_local(count, f);
            s.release_i64_local(bits, f);
            pending.clear(f);
            argument.clear(f);
            Ok(())
        })
    }
}

enum StringPadOperation {
    Start,
    End,
}
impl FunctionBuilder<'_> {
    pub(crate) fn emit_string_prototype_pad_start_builtin(
        &mut self,
        f: &mut Function,
    ) -> Result<(), EmitError> {
        self.emit_native_string_pad(StringPadOperation::Start, f)
    }
    pub(crate) fn emit_string_prototype_pad_end_builtin(
        &mut self,
        f: &mut Function,
    ) -> Result<(), EmitError> {
        self.emit_native_string_pad(StringPadOperation::End, f)
    }

    fn emit_native_string_pad(
        &mut self,
        operation: StringPadOperation,
        f: &mut Function,
    ) -> Result<(), EmitError> {
        self.emit_with_native_string_receiver(f, |b, string, output, exit, f| {
            let s = b.runtime_schema();
            let target_argument = s.reserve_value_local(f);
            let filler_argument = s.reserve_value_local(f);
            let pending = s.reserve_completion(f);
            let length = s.reserve_i64_local(f);
            let target = s.reserve_i64_local(f);
            let fill_length = s.reserve_i64_local(f);
            let fill_count = s.reserve_i64_local(f);
            let allocated = s.reserve_i32_local(f);
            b.emit_native_gc_string_length(string, length, f);
            b.emit_builtin_arg_to_value(0, &target_argument, f);
            b.emit_builtin_arg_to_value(1, &filler_argument, f);
            b.emit_to_length_i64_from_value_locals(&target_argument, target, &pending, f)?;
            b.emit_native_string_abrupt_exit(&pending, output, exit, f);
            b.emit_native_string_normal_reference(string, output, f);
            target.load(f);
            length.load(f);
            f.instruction(&Instruction::I64LeU);
            b.emit_branch_if_to_target(exit, f);
            filler_argument.tag().load(f);
            f.instruction(&Instruction::I32Const(WasmRuntimeValueTag::Undefined.tag()));
            f.instruction(&Instruction::I32Eq);
            b.open_frame(ControlFrameKind::If, f);
            let space = s
                .reserve_gc_local(f)
                .initialize(b.emit_native_string_static(" ", f), f);
            pending.value().set_reference(&space, s, f);
            pending.set_normal(pending.value(), f);
            space.clear(f);
            f.instruction(&Instruction::Else);
            b.emit_value_to_string_payload(&filler_argument, &pending, f)?;
            b.emit_native_string_abrupt_exit(&pending, output, exit, f);
            b.pop_control(ControlFrameKind::If);
            f.instruction(&Instruction::End);
            let filler = s
                .reserve_gc_local(f)
                .initialize(pending.value().cast_reference::<StringValue>(s, f), f);
            b.emit_native_gc_string_length(&filler, fill_length, f);
            fill_length.load(f);
            f.instruction(&Instruction::I64Eqz);
            b.emit_branch_if_to_target(exit, f);
            // The empty filler returns before enforcing the engine's GC extent.
            target.load(f);
            f.instruction(&Instruction::I64Const(crate::gc_types::MAX_STRING_LENGTH));
            f.instruction(&Instruction::I64GtU);
            b.emit_native_string_error_if(
                RuntimeErrorMessage::STRING_LENGTH_EXCEEDS_IMPLEMENTATION_LIMIT,
                NativeErrorKind::RangeError,
                output,
                exit,
                f,
            )?;
            target.load(f);
            length.load(f);
            f.instruction(&Instruction::I64Sub);
            fill_count.store(f);
            target.load(f);
            f.instruction(&Instruction::I32WrapI64);
            allocated.store(f);
            let source_count = s.reserve_i32_local(f);
            let fill_extent = s.reserve_i32_local(f);
            let zero = s.reserve_i32_local(f);
            length.load(f);
            f.instruction(&Instruction::I32WrapI64);
            source_count.store(f);
            fill_count.load(f);
            f.instruction(&Instruction::I32WrapI64);
            fill_extent.store(f);
            zero.set_constant(0, f);
            b.emit_string_is_latin1_i32(string, f);
            b.emit_string_is_latin1_i32(&filler, f);
            f.instruction(&Instruction::I32And);
            f.likely(&Instruction::If(BlockType::Empty));
            {
                let s_l1 = s
                    .reserve_gc_local(f)
                    .initialize(string.load(s, f).cast_subtype::<Latin1String>(s, f), f);
                let source_bytes = s.reserve_gc_local(f).initialize(
                    s.field(Latin1StringSchema::BYTES)
                        .read(&s_l1, s, f)
                        .reference(),
                    f,
                );
                let source_offset = s.reserve_i32_local(f);
                s.field(Latin1StringSchema::OFFSET)
                    .read(&s_l1, s, f)
                    .store(source_offset, f);
                s_l1.clear(f);

                let f_l1 = s
                    .reserve_gc_local(f)
                    .initialize(filler.load(s, f).cast_subtype::<Latin1String>(s, f), f);
                let fill_bytes = s.reserve_gc_local(f).initialize(
                    s.field(Latin1StringSchema::BYTES)
                        .read(&f_l1, s, f)
                        .reference(),
                    f,
                );
                let fill_offset = s.reserve_i32_local(f);
                let fill_pat_len = s.reserve_i32_local(f);
                s.field(Latin1StringSchema::OFFSET)
                    .read(&f_l1, s, f)
                    .store(fill_offset, f);
                s.field(Latin1StringSchema::LENGTH)
                    .read(&f_l1, s, f)
                    .store(fill_pat_len, f);
                f_l1.clear(f);

                let construction =
                    Latin1StringConstruction::allocate(s, s.reserve_gc_local(f), allocated, f);
                match &operation {
                    StringPadOperation::Start => {
                        construction.copy_repeated_bytes_from(
                            zero,
                            &fill_bytes,
                            fill_offset,
                            fill_pat_len,
                            fill_extent,
                            s,
                            f,
                        );
                        construction.copy_bytes_range_from(
                            fill_extent,
                            &source_bytes,
                            source_offset,
                            source_count,
                            s,
                            f,
                        );
                    }
                    StringPadOperation::End => {
                        construction.copy_bytes_range_from(
                            zero,
                            &source_bytes,
                            source_offset,
                            source_count,
                            s,
                            f,
                        );
                        construction.copy_repeated_bytes_from(
                            source_count,
                            &fill_bytes,
                            fill_offset,
                            fill_pat_len,
                            fill_extent,
                            s,
                            f,
                        );
                    }
                }
                s.release_i32_local(fill_pat_len, f);
                s.release_i32_local(fill_offset, f);
                fill_bytes.clear(f);
                s.release_i32_local(source_offset, f);
                source_bytes.clear(f);
                let padded = s
                    .reserve_gc_local(f)
                    .initialize(construction.publish(s, f), f);
                b.emit_native_string_normal_reference(&padded, output, f);
                padded.clear(f);
            }
            f.instruction(&Instruction::Else);
            {
                let construction =
                    StringConstruction::allocate(s, s.reserve_gc_local(f), allocated, f);
                let source_units = s
                    .reserve_gc_local(f)
                    .initialize(b.emit_string_code_units(string, f), f);
                let fill_units = s
                    .reserve_gc_local(f)
                    .initialize(b.emit_string_code_units(&filler, f), f);
                match &operation {
                    StringPadOperation::Start => {
                        construction.copy_repeated_units_from(zero, &fill_units, fill_extent, s, f);
                        construction.copy_units_from(
                            fill_extent,
                            &source_units,
                            source_count,
                            s,
                            f,
                        );
                    }
                    StringPadOperation::End => {
                        construction.copy_units_from(zero, &source_units, source_count, s, f);
                        construction.copy_repeated_units_from(
                            source_count,
                            &fill_units,
                            fill_extent,
                            s,
                            f,
                        );
                    }
                }
                fill_units.clear(f);
                source_units.clear(f);
                let padded = s
                    .reserve_gc_local(f)
                    .initialize(construction.publish(s, f), f);
                b.emit_native_string_normal_reference(&padded, output, f);
                padded.clear(f);
            }
            f.instruction(&Instruction::End);
            s.release_i32_local(zero, f);
            s.release_i32_local(fill_extent, f);
            s.release_i32_local(source_count, f);
            filler.clear(f);
            s.release_i32_local(allocated, f);
            s.release_i64_local(fill_count, f);
            s.release_i64_local(fill_length, f);
            s.release_i64_local(target, f);
            s.release_i64_local(length, f);
            pending.clear(f);
            filler_argument.clear(f);
            target_argument.clear(f);
            Ok(())
        })
    }
}
