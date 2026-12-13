//! Exact-size join for a stable packed snapshot of present primitive strings,
//! null and undefined. Stays 100% 1-byte Latin-1 when separator and all element
//! strings are Latin-1; unsupported values return to the ordered generic loop.
use super::*;
use crate::gc_types::{
    emit_packed_eq_is_nullish, ByteArray, EqRefLocal, GcIndex, Latin1String,
    Latin1StringConstruction, Latin1StringSchema, Nullable, PackedValueTable, StringConstruction,
    StringValue,
};
use crate::runtime_helpers::{
    ArrayPackedJoinArguments, ArrayPackedJoinParameters, HelperParameters,
};

impl FunctionBuilder<'_> {
    pub(super) fn emit_try_packed_array_join(
        &mut self,
        receiver: &ValueLocals,
        length: I64Local,
        separator: &GcLocal<StringValue>,
        result: &ValueLocals,
        f: &mut Function,
    ) -> Result<I32Local, EmitError> {
        let s = self.runtime_schema();
        if self.is_pruned_for_size() {
            let handled = s.reserve_i32_local(f);
            handled.set_constant(0, f);
            return Ok(handled);
        }
        let text = s
            .call_helper(
                ArrayPackedJoinArguments::new(receiver, length, separator),
                self.runtime_helper_base()?,
                f,
            )
            .bind(s, s.reserve_gc_local(f), f);
        let handled = s.reserve_i32_local(f);
        text.load(s, f).is_null(f);
        f.instruction(&Instruction::I32Eqz);
        handled.store(f);
        handled.load(f);
        self.open_frame(ControlFrameKind::If, f);
        let present = s
            .reserve_gc_local(f)
            .initialize(text.load(s, f).require_non_null(f), f);
        result.set_reference(&present, s, f);
        present.clear(f);
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);
        text.clear(f);
        Ok(handled)
    }

    /// Null declines without observable reads/coercions; a String is the real
    /// completed result. Both builtin entry and guarded source calls use this
    /// sole String-producing kernel and its original resource checks.
    pub(crate) fn compile_array_packed_join_helper(&mut self) -> Result<Function, EmitError> {
        let mut f = self.begin_helper_body(RuntimeHelperId::ArrayPackedJoin);
        let p = self.helper_parameters::<ArrayPackedJoinParameters>(&mut f);
        let s = self.runtime_schema();
        let text = s
            .reserve_gc_local::<StringValue, Nullable>(&mut f)
            .initialize_null(s, &mut f);
        p.length.load(&mut f);
        f.instruction(&Instruction::I64Eqz);
        self.open_frame(ControlFrameKind::If, &mut f);
        // Length was captured before separator conversion in the builtin.
        // Zero still needs no indexed reads if that conversion changed it.
        text.replace(
            self.emit_interned_string_reference("", &mut f)?.nullable(),
            &mut f,
        );
        f.instruction(&Instruction::Else);
        let result = s.reserve_value_local(&mut f);
        let handled = self.emit_packed_array_join_kernel(
            &p.receiver,
            p.length,
            &p.separator,
            &result,
            &mut f,
        )?;
        handled.load(&mut f);
        self.open_frame(ControlFrameKind::If, &mut f);
        text.replace(
            result.cast_reference::<StringValue>(s, &mut f).nullable(),
            &mut f,
        );
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);
        s.release_i32_local(handled, &mut f);
        result.clear(&mut f);
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);
        text.load(s, &mut f);
        text.clear(&mut f);
        p.release(&mut f);
        f.instruction(&Instruction::End);
        Ok(self.finish_function(f))
    }

    fn emit_packed_array_join_kernel(
        &mut self,
        receiver: &ValueLocals,
        length: I64Local,
        separator: &GcLocal<StringValue>,
        result: &ValueLocals,
        f: &mut Function,
    ) -> Result<I32Local, EmitError> {
        let s = self.runtime_schema();
        let handled = s.reserve_i32_local(f);
        handled.set_constant(0, f);
        let packed_slot = s.reserve_eqref_local(f);
        let index = s.reserve_i64_local(f);
        let total = s.reserve_i64_local(f);
        let part_length = s.reserve_i32_local(f);
        let separator_length = s.reserve_i32_local(f);
        let offset = s.reserve_i32_local(f);
        let all_latin1 = s.reserve_i32_local(f);
        self.emit_string_length_i32(separator, f);
        separator_length.store(f);
        separator_length.load(f);
        f.instruction(&Instruction::I32Eqz);
        self.emit_string_is_latin1_i32(separator, f);
        f.instruction(&Instruction::I32Or);
        all_latin1.store(f);
        let first_string = s
            .reserve_gc_local::<StringValue, Nullable>(f)
            .initialize_null(s, f);
        self.emit_with_packed_array_snapshot(
            receiver,
            length,
            f,
            |builder, packed, decline, f| {
                // Only PackedValues can hold strings, null or undefined when
                // length > 0; hoist the backing table and capacity check once.
                s.array_storage_mode_is(packed.storage(), ArrayIndexedStorageMode::PackedValues, f);
                f.instruction(&Instruction::I32Eqz);
                builder.emit_branch_if_to_target(decline, f);
                let values = s.reserve_gc_local(f).initialize(
                    s.field(ArrayObjectSchema::VALUES)
                        .read(packed.storage(), s, f)
                        .reference()
                        .require_non_null(f),
                    f,
                );
                length.load(f);
                s.array_type::<PackedValueTable>().length(&values, s, f);
                f.instruction(&Instruction::I64ExtendI32U);
                f.instruction(&Instruction::I64GtU);
                builder.emit_branch_if_to_target(decline, f);
                let slot = s.reserve_i32_local(f);
                // Precompute total separator length once: length <= u32::MAX
                // and separator_length <= u32::MAX, so their product never
                // overflows u64.
                length.load(f);
                f.instruction(&Instruction::I64Const(1));
                f.instruction(&Instruction::I64Sub);
                separator_length.load(f);
                f.instruction(&Instruction::I64ExtendI32U);
                f.instruction(&Instruction::I64Mul);
                total.store(f);
                // An oversized separator sum can decline before reading
                // any values. The ordered fallback still owns any throws.
                total.load(f);
                f.instruction(&Instruction::I64Const(crate::gc_types::MAX_STRING_LENGTH));
                f.instruction(&Instruction::I64GtU);
                builder.emit_branch_if_to_target(decline, f);
                let all_strings = s.reserve_i32_local(f);
                all_strings.set_constant(1, f);
                let count32 = s.reserve_i32_local(f);
                length.load(f);
                f.instruction(&Instruction::I32WrapI64);
                count32.store(f);
                let uniform = builder.emit_packed_join_uniform_prefix(
                    &values,
                    count32,
                    slot,
                    &first_string,
                    part_length,
                    f,
                );
                slot.load(f);
                builder.open_frame(ControlFrameKind::If, f);
                let first_str = s
                    .reserve_gc_local(f)
                    .initialize(first_string.load(s, f).require_non_null(f), f);
                all_latin1.load(f);
                builder.emit_string_is_latin1_i32(&first_str, f);
                f.instruction(&Instruction::I32And);
                all_latin1.store(f);
                first_str.clear(f);
                builder.pop_control(ControlFrameKind::If);
                f.instruction(&Instruction::End);
                // The validated prefix contributes one length times its count.
                // With at most u32::MAX elements of at most u32::MAX units,
                // that product plus the checked separator sum fits in u64.
                total.load(f);
                slot.load(f);
                f.instruction(&Instruction::I64ExtendI32U);
                part_length.load(f);
                f.instruction(&Instruction::I64ExtendI32U);
                f.instruction(&Instruction::I64Mul);
                f.instruction(&Instruction::I64Add);
                total.store(f);
                let validated = builder.open_frame(ControlFrameKind::Block, f);
                let validate = builder.open_frame(ControlFrameKind::Loop, f);
                slot.load(f);
                count32.load(f);
                f.instruction(&Instruction::I32GeU);
                builder.emit_branch_if_to_target(validated, f);
                s.array_type::<PackedValueTable>()
                    .read(&values, slot, s, f)
                    .store_eq(&packed_slot, f);
                packed_slot.non_null_or_branch(builder.local_branch_label(decline), f);
                let element_checked = builder.open_frame(ControlFrameKind::Block, f);
                // Hot 1-cast path: Latin1String needs no second cast or all_latin1 update.
                let not_latin1 = builder.open_frame(ControlFrameKind::Block, f);
                let l = packed_slot.sealed_reference_or_branch::<Latin1String>(
                    s,
                    builder.local_branch_label(not_latin1),
                    f,
                );
                s.field(Latin1StringSchema::LENGTH).read_top(l, f);
                f.instruction(&Instruction::I64ExtendI32U);
                total.load(f);
                f.instruction(&Instruction::I64Add);
                total.store(f);
                builder.emit_branch_to_target(element_checked, f);
                builder.pop_control(ControlFrameKind::Block);
                f.instruction(&Instruction::End);
                let not_utf16 = builder.open_frame(ControlFrameKind::Block, f);
                let u = packed_slot.sealed_reference_or_branch::<crate::gc_types::Utf16String>(
                    s,
                    builder.local_branch_label(not_utf16),
                    f,
                );
                s.field(crate::gc_types::Utf16StringSchema::LENGTH)
                    .read_top(u, f);
                f.instruction(&Instruction::I64ExtendI32U);
                total.load(f);
                f.instruction(&Instruction::I64Add);
                total.store(f);
                all_latin1.set_constant(0, f);
                builder.emit_branch_to_target(element_checked, f);
                builder.pop_control(ControlFrameKind::Block);
                f.instruction(&Instruction::End);
                all_strings.set_constant(0, f);
                emit_packed_eq_is_nullish(&packed_slot, s, f);
                f.instruction(&Instruction::I32Eqz);
                builder.emit_branch_if_to_target(decline, f);
                builder.pop_control(ControlFrameKind::Block);
                f.instruction(&Instruction::End);
                slot.load(f);
                f.instruction(&Instruction::I32Const(1));
                f.instruction(&Instruction::I32Add);
                slot.store(f);
                builder.emit_branch_to_target(validate, f);
                builder.pop_control(ControlFrameKind::Loop);
                f.instruction(&Instruction::End);
                builder.pop_control(ControlFrameKind::Block);
                f.instruction(&Instruction::End);
                // Too long a result is the general join's RangeError, at the
                // separator or element that crosses the limit; every value
                // here is a String or nullish, so declining repeats no effect.
                total.load(f);
                f.instruction(&Instruction::I64Const(crate::gc_types::MAX_STRING_LENGTH));
                f.instruction(&Instruction::I64GtU);
                builder.emit_branch_if_to_target(decline, f);
                total.load(f);
                f.instruction(&Instruction::I64Eqz);
                builder.open_frame(ControlFrameKind::If, f);
                let empty = s
                    .reserve_gc_local(f)
                    .initialize(builder.emit_interned_string_reference("", f)?, f);
                result.set_reference(&empty, s, f);
                empty.clear(f);
                f.instruction(&Instruction::Else);
                length.load(f);
                f.instruction(&Instruction::I64Const(1));
                f.instruction(&Instruction::I64Eq);
                builder.open_frame(ControlFrameKind::If, f);
                // Nonempty singleton can only be the validated immutable String.
                slot.set_constant(0, f);
                let text = s.reserve_gc_local(f).initialize(
                    s.array_type::<PackedValueTable>()
                        .read(&values, slot, s, f)
                        .cast_reference::<StringValue>(s, f),
                    f,
                );
                result.set_reference(&text, s, f);
                text.clear(f);
                f.instruction(&Instruction::Else);
                uniform.load(f);
                builder.open_frame(ControlFrameKind::If, f);
                let first_str = s
                    .reserve_gc_local(f)
                    .initialize(first_string.load(s, f).require_non_null(f), f);
                let output_length = s.reserve_i32_local(f);
                total.load(f);
                f.instruction(&Instruction::I32WrapI64);
                output_length.store(f);
                builder.emit_uniform_packed_join(
                    &first_str,
                    part_length,
                    separator,
                    separator_length,
                    output_length,
                    all_latin1,
                    result,
                    f,
                );
                s.release_i32_local(output_length, f);
                first_str.clear(f);
                f.instruction(&Instruction::Else);
                all_latin1.load(f);
                builder.open_frame(ControlFrameKind::If, f);
                // Fast Latin-1 output path: separator (when non-empty) and every
                // String element are proven `Latin1String`.
                {
                    total.load(f);
                    f.instruction(&Instruction::I32WrapI64);
                    part_length.store(f);
                    let construction = Latin1StringConstruction::allocate(
                        s,
                        s.reserve_gc_local(f),
                        part_length,
                        f,
                    );
                    let copy_complete = builder.open_frame(ControlFrameKind::Block, f);
                    all_strings.load(f);
                    separator_length.load(f);
                    f.instruction(&Instruction::I32Eqz);
                    f.instruction(&Instruction::I32And);
                    builder.open_frame(ControlFrameKind::If, f);
                    slot.set_constant(0, f);
                    offset.set_constant(0, f);
                    builder.emit_copy_packed_join_strings_latin1(
                        &construction,
                        &values,
                        count32,
                        slot,
                        offset,
                        part_length,
                        None,
                        f,
                    );
                    builder.emit_branch_to_target(copy_complete, f);
                    builder.pop_control(ControlFrameKind::If);
                    f.instruction(&Instruction::End);
                    let single_sep = s.reserve_i32_local(f);
                    let sep_byte = s.reserve_i32_local(f);
                    separator_length.load(f);
                    f.instruction(&Instruction::I32Const(1));
                    f.instruction(&Instruction::I32Eq);
                    single_sep.store(f);
                    single_sep.load(f);
                    builder.open_frame(ControlFrameKind::If, f);
                    let sep_l = s
                        .reserve_gc_local(f)
                        .initialize(separator.load(s, f).cast_subtype::<Latin1String>(s, f), f);
                    let sep_b = s.reserve_gc_local(f).initialize(
                        s.field(Latin1StringSchema::BYTES)
                            .read(&sep_l, s, f)
                            .reference(),
                        f,
                    );
                    s.field(Latin1StringSchema::OFFSET)
                        .read(&sep_l, s, f)
                        .store(slot, f);
                    sep_l.clear(f);
                    s.array_type::<ByteArray>()
                        .read(&sep_b, slot, s, f)
                        .store(sep_byte, f);
                    sep_b.clear(f);
                    builder.pop_control(ControlFrameKind::If);
                    f.instruction(&Instruction::End);
                    offset.set_constant(0, f);
                    all_strings.load(f);
                    single_sep.load(f);
                    f.instruction(&Instruction::I32And);
                    builder.open_frame(ControlFrameKind::If, f);
                    slot.set_constant(0, f);
                    builder.emit_copy_packed_join_string_latin1(
                        &construction,
                        &values,
                        slot,
                        offset,
                        part_length,
                        f,
                    );
                    slot.set_constant(1, f);
                    builder.emit_copy_packed_join_strings_latin1(
                        &construction,
                        &values,
                        count32,
                        slot,
                        offset,
                        part_length,
                        Some(sep_byte),
                        f,
                    );
                    f.instruction(&Instruction::Else);
                    single_sep.load(f);
                    builder.open_frame(ControlFrameKind::If, f);
                    slot.set_constant(0, f);
                    builder.emit_copy_packed_join_maybe_string_latin1(
                        &construction,
                        &values,
                        slot,
                        offset,
                        part_length,
                        &packed_slot,
                        f,
                    );
                    slot.set_constant(1, f);
                    let mixed_done = builder.open_frame(ControlFrameKind::Block, f);
                    let mixed_loop = builder.open_frame(ControlFrameKind::Loop, f);
                    slot.load(f);
                    count32.load(f);
                    f.instruction(&Instruction::I32GeU);
                    builder.emit_branch_if_to_target(mixed_done, f);
                    construction.write(offset, sep_byte, s, f);
                    offset.load(f);
                    f.instruction(&Instruction::I32Const(1));
                    f.instruction(&Instruction::I32Add);
                    offset.store(f);
                    builder.emit_copy_packed_join_maybe_string_latin1(
                        &construction,
                        &values,
                        slot,
                        offset,
                        part_length,
                        &packed_slot,
                        f,
                    );
                    slot.load(f);
                    f.instruction(&Instruction::I32Const(1));
                    f.instruction(&Instruction::I32Add);
                    slot.store(f);
                    builder.emit_branch_to_target(mixed_loop, f);
                    builder.pop_control(ControlFrameKind::Loop);
                    f.instruction(&Instruction::End);
                    builder.pop_control(ControlFrameKind::Block);
                    f.instruction(&Instruction::End);
                    f.instruction(&Instruction::Else);
                    let sep_bytes = s
                        .reserve_gc_local::<ByteArray, Nullable>(f)
                        .initialize_null(s, f);
                    let sep_offset = s.reserve_i32_local(f);
                    sep_offset.set_constant(0, f);
                    separator_length.load(f);
                    builder.open_frame(ControlFrameKind::If, f);
                    let sep_l = s
                        .reserve_gc_local(f)
                        .initialize(separator.load(s, f).cast_subtype::<Latin1String>(s, f), f);
                    sep_bytes.replace(
                        s.field(Latin1StringSchema::BYTES)
                            .read(&sep_l, s, f)
                            .reference()
                            .nullable(),
                        f,
                    );
                    s.field(Latin1StringSchema::OFFSET)
                        .read(&sep_l, s, f)
                        .store(sep_offset, f);
                    sep_l.clear(f);
                    builder.pop_control(ControlFrameKind::If);
                    f.instruction(&Instruction::End);
                    index.set_constant(0, f);
                    let copied = builder.open_frame(ControlFrameKind::Block, f);
                    let copy = builder.open_frame(ControlFrameKind::Loop, f);
                    index.load(f);
                    length.load(f);
                    f.instruction(&Instruction::I64GeU);
                    builder.emit_branch_if_to_target(copied, f);
                    separator_length.load(f);
                    f.instruction(&Instruction::I32Const(0));
                    f.instruction(&Instruction::I32Ne);
                    index.load(f);
                    f.instruction(&Instruction::I64Eqz);
                    f.instruction(&Instruction::I32Eqz);
                    f.instruction(&Instruction::I32And);
                    builder.open_frame(ControlFrameKind::If, f);
                    let sep_b = s
                        .reserve_gc_local(f)
                        .initialize(sep_bytes.load(s, f).require_non_null(f), f);
                    construction.copy_concatenated_bytes_from(
                        offset,
                        &sep_b,
                        sep_offset,
                        separator_length,
                        s,
                        f,
                    );
                    sep_b.clear(f);
                    offset.load(f);
                    separator_length.load(f);
                    f.instruction(&Instruction::I32Add);
                    offset.store(f);
                    builder.pop_control(ControlFrameKind::If);
                    f.instruction(&Instruction::End);
                    index.load(f);
                    f.instruction(&Instruction::I32WrapI64);
                    slot.store(f);
                    builder.emit_copy_packed_join_maybe_string_latin1(
                        &construction,
                        &values,
                        slot,
                        offset,
                        part_length,
                        &packed_slot,
                        f,
                    );
                    builder.emit_increment_local(index, 1, f);
                    builder.emit_branch_to_target(copy, f);
                    builder.pop_control(ControlFrameKind::Loop);
                    f.instruction(&Instruction::End);
                    builder.pop_control(ControlFrameKind::Block);
                    f.instruction(&Instruction::End);
                    s.release_i32_local(sep_offset, f);
                    sep_bytes.clear(f);
                    builder.pop_control(ControlFrameKind::If);
                    f.instruction(&Instruction::End);
                    builder.pop_control(ControlFrameKind::If);
                    f.instruction(&Instruction::End);
                    s.release_i32_local(sep_byte, f);
                    s.release_i32_local(single_sep, f);
                    builder.pop_control(ControlFrameKind::Block);
                    f.instruction(&Instruction::End);
                    let text = s
                        .reserve_gc_local(f)
                        .initialize(construction.publish(s, f), f);
                    result.set_reference(&text, s, f);
                    text.clear(f);
                }
                f.instruction(&Instruction::Else);
                // UTF-16 output path: handles mixed Latin-1 + UTF-16 elements.
                {
                    total.load(f);
                    f.instruction(&Instruction::I32WrapI64);
                    part_length.store(f);
                    let construction =
                        StringConstruction::allocate(s, s.reserve_gc_local(f), part_length, f);
                    let copy_complete = builder.open_frame(ControlFrameKind::Block, f);
                    all_strings.load(f);
                    separator_length.load(f);
                    f.instruction(&Instruction::I32Eqz);
                    f.instruction(&Instruction::I32And);
                    builder.open_frame(ControlFrameKind::If, f);
                    slot.set_constant(0, f);
                    offset.set_constant(0, f);
                    builder.emit_copy_packed_join_strings(
                        &construction,
                        &values,
                        count32,
                        slot,
                        offset,
                        part_length,
                        None,
                        f,
                    );
                    builder.emit_branch_to_target(copy_complete, f);
                    builder.pop_control(ControlFrameKind::If);
                    f.instruction(&Instruction::End);
                    let single_sep = s.reserve_i32_local(f);
                    let sep_unit = s.reserve_i32_local(f);
                    separator_length.load(f);
                    f.instruction(&Instruction::I32Const(1));
                    f.instruction(&Instruction::I32Eq);
                    single_sep.store(f);
                    single_sep.load(f);
                    builder.open_frame(ControlFrameKind::If, f);
                    builder.emit_string_code_unit_at_i32(separator, GcIndex::Constant(0), f);
                    sep_unit.store(f);
                    builder.pop_control(ControlFrameKind::If);
                    f.instruction(&Instruction::End);
                    offset.set_constant(0, f);
                    all_strings.load(f);
                    single_sep.load(f);
                    f.instruction(&Instruction::I32And);
                    builder.open_frame(ControlFrameKind::If, f);
                    slot.set_constant(0, f);
                    builder.emit_copy_packed_join_string(
                        &construction,
                        &values,
                        slot,
                        offset,
                        part_length,
                        f,
                    );
                    slot.set_constant(1, f);
                    builder.emit_copy_packed_join_strings(
                        &construction,
                        &values,
                        count32,
                        slot,
                        offset,
                        part_length,
                        Some(sep_unit),
                        f,
                    );
                    f.instruction(&Instruction::Else);
                    single_sep.load(f);
                    builder.open_frame(ControlFrameKind::If, f);
                    slot.set_constant(0, f);
                    builder.emit_copy_packed_join_maybe_string(
                        &construction,
                        &values,
                        slot,
                        offset,
                        part_length,
                        &packed_slot,
                        f,
                    );
                    slot.set_constant(1, f);
                    let mixed_done = builder.open_frame(ControlFrameKind::Block, f);
                    let mixed_loop = builder.open_frame(ControlFrameKind::Loop, f);
                    slot.load(f);
                    count32.load(f);
                    f.instruction(&Instruction::I32GeU);
                    builder.emit_branch_if_to_target(mixed_done, f);
                    construction.write(offset, sep_unit, s, f);
                    offset.load(f);
                    f.instruction(&Instruction::I32Const(1));
                    f.instruction(&Instruction::I32Add);
                    offset.store(f);
                    builder.emit_copy_packed_join_maybe_string(
                        &construction,
                        &values,
                        slot,
                        offset,
                        part_length,
                        &packed_slot,
                        f,
                    );
                    slot.load(f);
                    f.instruction(&Instruction::I32Const(1));
                    f.instruction(&Instruction::I32Add);
                    slot.store(f);
                    builder.emit_branch_to_target(mixed_loop, f);
                    builder.pop_control(ControlFrameKind::Loop);
                    f.instruction(&Instruction::End);
                    builder.pop_control(ControlFrameKind::Block);
                    f.instruction(&Instruction::End);
                    f.instruction(&Instruction::Else);
                    index.set_constant(0, f);
                    let copied = builder.open_frame(ControlFrameKind::Block, f);
                    let copy = builder.open_frame(ControlFrameKind::Loop, f);
                    index.load(f);
                    length.load(f);
                    f.instruction(&Instruction::I64GeU);
                    builder.emit_branch_if_to_target(copied, f);
                    separator_length.load(f);
                    f.instruction(&Instruction::I32Const(0));
                    f.instruction(&Instruction::I32Ne);
                    index.load(f);
                    f.instruction(&Instruction::I64Eqz);
                    f.instruction(&Instruction::I32Eqz);
                    f.instruction(&Instruction::I32And);
                    builder.open_frame(ControlFrameKind::If, f);
                    construction.copy_string_from(
                        offset,
                        separator,
                        builder.runtime_helper_base,
                        s,
                        f,
                    );
                    offset.load(f);
                    separator_length.load(f);
                    f.instruction(&Instruction::I32Add);
                    offset.store(f);
                    builder.pop_control(ControlFrameKind::If);
                    f.instruction(&Instruction::End);
                    index.load(f);
                    f.instruction(&Instruction::I32WrapI64);
                    slot.store(f);
                    builder.emit_copy_packed_join_maybe_string(
                        &construction,
                        &values,
                        slot,
                        offset,
                        part_length,
                        &packed_slot,
                        f,
                    );
                    builder.emit_increment_local(index, 1, f);
                    builder.emit_branch_to_target(copy, f);
                    builder.pop_control(ControlFrameKind::Loop);
                    f.instruction(&Instruction::End);
                    builder.pop_control(ControlFrameKind::Block);
                    f.instruction(&Instruction::End);
                    builder.pop_control(ControlFrameKind::If);
                    f.instruction(&Instruction::End);
                    builder.pop_control(ControlFrameKind::If);
                    f.instruction(&Instruction::End);
                    s.release_i32_local(sep_unit, f);
                    s.release_i32_local(single_sep, f);
                    builder.pop_control(ControlFrameKind::Block);
                    f.instruction(&Instruction::End);
                    let text = s
                        .reserve_gc_local(f)
                        .initialize(construction.publish(s, f), f);
                    result.set_reference(&text, s, f);
                    text.clear(f);
                }
                builder.pop_control(ControlFrameKind::If);
                f.instruction(&Instruction::End);
                builder.pop_control(ControlFrameKind::If);
                f.instruction(&Instruction::End);
                builder.pop_control(ControlFrameKind::If);
                f.instruction(&Instruction::End);
                builder.pop_control(ControlFrameKind::If);
                f.instruction(&Instruction::End);
                s.release_i32_local(count32, f);
                s.release_i32_local(uniform, f);
                s.release_i32_local(all_strings, f);
                s.release_i32_local(slot, f);
                values.clear(f);
                handled.set_constant(1, f);
                Ok(())
            },
        )?;
        first_string.clear(f);
        s.release_i32_local(all_latin1, f);
        packed_slot.release(f);
        s.release_i32_local(offset, f);
        s.release_i32_local(separator_length, f);
        s.release_i32_local(part_length, f);
        s.release_i64_local(total, f);
        s.release_i64_local(index, f);
        Ok(handled)
    }

    #[allow(clippy::too_many_arguments)]
    fn emit_copy_packed_join_strings_latin1(
        &mut self,
        construction: &Latin1StringConstruction,
        values: &GcLocal<PackedValueTable>,
        count: I32Local,
        slot: I32Local,
        offset: I32Local,
        part_length: I32Local,
        separator: Option<I32Local>,
        f: &mut Function,
    ) {
        let s = self.runtime_schema();
        let done = self.open_frame(ControlFrameKind::Block, f);
        let next = self.open_frame(ControlFrameKind::Loop, f);
        slot.load(f);
        count.load(f);
        f.instruction(&Instruction::I32GeU);
        self.emit_branch_if_to_target(done, f);
        if let Some(byte) = separator {
            construction.write(offset, byte, s, f);
            offset.load(f);
            f.instruction(&Instruction::I32Const(1));
            f.instruction(&Instruction::I32Add);
            offset.store(f);
        }
        self.emit_copy_packed_join_string_latin1(
            construction,
            values,
            slot,
            offset,
            part_length,
            f,
        );
        slot.load(f);
        f.instruction(&Instruction::I32Const(1));
        f.instruction(&Instruction::I32Add);
        slot.store(f);
        self.emit_branch_to_target(next, f);
        self.pop_control(ControlFrameKind::Loop);
        f.instruction(&Instruction::End);
        self.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);
    }

    #[allow(clippy::too_many_arguments)]
    fn emit_copy_packed_join_string_latin1(
        &self,
        construction: &Latin1StringConstruction,
        values: &GcLocal<PackedValueTable>,
        slot: I32Local,
        offset: I32Local,
        part_length: I32Local,
        f: &mut Function,
    ) {
        let s = self.runtime_schema();
        let text = s.reserve_gc_local(f).initialize(
            s.array_type::<PackedValueTable>()
                .read(values, slot, s, f)
                .cast_reference::<Latin1String>(s, f),
            f,
        );
        let bytes = s.reserve_gc_local(f).initialize(
            s.field(Latin1StringSchema::BYTES)
                .read(&text, s, f)
                .reference(),
            f,
        );
        let src_offset = s.reserve_i32_local(f);
        s.field(Latin1StringSchema::OFFSET)
            .read(&text, s, f)
            .store(src_offset, f);
        s.field(Latin1StringSchema::LENGTH)
            .read(&text, s, f)
            .store(part_length, f);
        construction.copy_concatenated_bytes_from(offset, &bytes, src_offset, part_length, s, f);
        offset.load(f);
        part_length.load(f);
        f.instruction(&Instruction::I32Add);
        offset.store(f);
        s.release_i32_local(src_offset, f);
        bytes.clear(f);
        text.clear(f);
    }

    #[allow(clippy::too_many_arguments)]
    fn emit_copy_packed_join_maybe_string_latin1(
        &mut self,
        construction: &Latin1StringConstruction,
        values: &GcLocal<PackedValueTable>,
        slot: I32Local,
        offset: I32Local,
        part_length: I32Local,
        packed_slot: &EqRefLocal,
        f: &mut Function,
    ) {
        let s = self.runtime_schema();
        s.array_type::<PackedValueTable>()
            .read(values, slot, s, f)
            .store_eq(packed_slot, f);
        let skip = self.open_frame(ControlFrameKind::Block, f);
        let text = s.reserve_gc_local(f).initialize(
            packed_slot.sealed_reference_or_branch::<Latin1String>(
                s,
                self.local_branch_label(skip),
                f,
            ),
            f,
        );
        let bytes = s.reserve_gc_local(f).initialize(
            s.field(Latin1StringSchema::BYTES)
                .read(&text, s, f)
                .reference(),
            f,
        );
        let src_offset = s.reserve_i32_local(f);
        s.field(Latin1StringSchema::OFFSET)
            .read(&text, s, f)
            .store(src_offset, f);
        s.field(Latin1StringSchema::LENGTH)
            .read(&text, s, f)
            .store(part_length, f);
        construction.copy_concatenated_bytes_from(offset, &bytes, src_offset, part_length, s, f);
        offset.load(f);
        part_length.load(f);
        f.instruction(&Instruction::I32Add);
        offset.store(f);
        s.release_i32_local(src_offset, f);
        bytes.clear(f);
        text.clear(f);
        self.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);
    }

    #[allow(clippy::too_many_arguments)]
    fn emit_copy_packed_join_strings(
        &mut self,
        construction: &StringConstruction,
        values: &GcLocal<PackedValueTable>,
        count: I32Local,
        slot: I32Local,
        offset: I32Local,
        part_length: I32Local,
        separator: Option<I32Local>,
        f: &mut Function,
    ) {
        let s = self.runtime_schema();
        let done = self.open_frame(ControlFrameKind::Block, f);
        let next = self.open_frame(ControlFrameKind::Loop, f);
        slot.load(f);
        count.load(f);
        f.instruction(&Instruction::I32GeU);
        self.emit_branch_if_to_target(done, f);
        if let Some(unit) = separator {
            construction.write(offset, unit, s, f);
            offset.load(f);
            f.instruction(&Instruction::I32Const(1));
            f.instruction(&Instruction::I32Add);
            offset.store(f);
        }
        self.emit_copy_packed_join_string(construction, values, slot, offset, part_length, f);
        slot.load(f);
        f.instruction(&Instruction::I32Const(1));
        f.instruction(&Instruction::I32Add);
        slot.store(f);
        self.emit_branch_to_target(next, f);
        self.pop_control(ControlFrameKind::Loop);
        f.instruction(&Instruction::End);
        self.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);
    }

    #[allow(clippy::too_many_arguments)]
    fn emit_copy_packed_join_string(
        &mut self,
        construction: &StringConstruction,
        values: &GcLocal<PackedValueTable>,
        slot: I32Local,
        offset: I32Local,
        part_length: I32Local,
        f: &mut Function,
    ) {
        let s = self.runtime_schema();
        let src_offset = s.reserve_i32_local(f);
        let packed_slot = s.reserve_eqref_local(f);
        s.array_type::<PackedValueTable>()
            .read(values, slot, s, f)
            .store_eq(&packed_slot, f);
        let done = self.open_frame(ControlFrameKind::Block, f);
        let not_latin1 = self.open_frame(ControlFrameKind::Block, f);
        let l = s.reserve_gc_local(f).initialize(
            packed_slot.sealed_reference_or_branch::<Latin1String>(
                s,
                self.local_branch_label(not_latin1),
                f,
            ),
            f,
        );
        let bytes = s.reserve_gc_local(f).initialize(
            s.field(Latin1StringSchema::BYTES)
                .read(&l, s, f)
                .reference(),
            f,
        );
        s.field(Latin1StringSchema::OFFSET)
            .read(&l, s, f)
            .store(src_offset, f);
        s.field(Latin1StringSchema::LENGTH)
            .read(&l, s, f)
            .store(part_length, f);
        l.clear(f);
        crate::gc_types::emit_latin1_widen_range(
            construction.units_local(),
            offset,
            &bytes,
            src_offset,
            part_length,
            self.runtime_helper_base,
            s,
            f,
        );
        bytes.clear(f);
        self.emit_branch_to_target(done, f);
        self.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);
        let u = s.reserve_gc_local(f).initialize(
            packed_slot.cast_reference::<crate::gc_types::Utf16String>(s, f),
            f,
        );
        let units = s.reserve_gc_local(f).initialize(
            s.field(crate::gc_types::Utf16StringSchema::UNITS)
                .read(&u, s, f)
                .reference(),
            f,
        );
        s.field(crate::gc_types::Utf16StringSchema::OFFSET)
            .read(&u, s, f)
            .store(src_offset, f);
        s.field(crate::gc_types::Utf16StringSchema::LENGTH)
            .read(&u, s, f)
            .store(part_length, f);
        u.clear(f);
        construction.copy_units_range_from(offset, &units, src_offset, part_length, s, f);
        units.clear(f);
        self.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);
        packed_slot.release(f);
        offset.load(f);
        part_length.load(f);
        f.instruction(&Instruction::I32Add);
        offset.store(f);
        s.release_i32_local(src_offset, f);
    }

    #[allow(clippy::too_many_arguments)]
    fn emit_copy_packed_join_maybe_string(
        &mut self,
        construction: &StringConstruction,
        values: &GcLocal<PackedValueTable>,
        slot: I32Local,
        offset: I32Local,
        part_length: I32Local,
        packed_slot: &EqRefLocal,
        f: &mut Function,
    ) {
        let s = self.runtime_schema();
        s.array_type::<PackedValueTable>()
            .read(values, slot, s, f)
            .store_eq(packed_slot, f);
        let skip = self.open_frame(ControlFrameKind::Block, f);
        let text = s.reserve_gc_local(f).initialize(
            packed_slot.sealed_reference_or_branch::<StringValue>(
                s,
                self.local_branch_label(skip),
                f,
            ),
            f,
        );
        self.emit_string_length_i32(&text, f);
        part_length.store(f);
        construction.copy_string_from(offset, &text, self.runtime_helper_base, s, f);
        offset.load(f);
        part_length.load(f);
        f.instruction(&Instruction::I32Add);
        offset.store(f);
        text.clear(f);
        self.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);
    }

    /// Leave the first unmatched slot for the normal validation loop.
    fn emit_packed_join_uniform_prefix(
        &mut self,
        values: &GcLocal<PackedValueTable>,
        count: I32Local,
        slot: I32Local,
        first_string: &GcLocal<StringValue, Nullable>,
        part_length: I32Local,
        f: &mut Function,
    ) -> I32Local {
        let s = self.runtime_schema();
        let first = s.reserve_eqref_local(f);
        slot.set_constant(0, f);
        part_length.set_constant(0, f);
        let complete = self.open_frame(ControlFrameKind::Block, f);
        s.array_type::<PackedValueTable>()
            .read(values, slot, s, f)
            .store_eq(&first, f);
        let first_str = s.reserve_gc_local(f).initialize(
            first.sealed_reference_or_branch::<StringValue>(
                s,
                self.local_branch_label(complete),
                f,
            ),
            f,
        );
        self.emit_string_length_i32(&first_str, f);
        part_length.store(f);
        first_string.replace(first_str.load(s, f).nullable(), f);
        first_str.clear(f);
        slot.set_constant(1, f);
        let next = self.open_frame(ControlFrameKind::Loop, f);
        slot.load(f);
        count.load(f);
        f.instruction(&Instruction::I32GeU);
        self.emit_branch_if_to_target(complete, f);
        let _ = s.array_type::<PackedValueTable>().read(values, slot, s, f);
        first.load(f);
        // Only the exact same StringValue reference passes ref.eq against `first`.
        f.instruction(&Instruction::RefEq);
        f.instruction(&Instruction::I32Eqz);
        self.emit_branch_if_to_target(complete, f);
        slot.load(f);
        f.instruction(&Instruction::I32Const(1));
        f.instruction(&Instruction::I32Add);
        slot.store(f);
        self.emit_branch_to_target(next, f);
        self.pop_control(ControlFrameKind::Loop);
        f.instruction(&Instruction::End);
        self.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);
        first.release(f);
        let uniform = s.reserve_i32_local(f);
        slot.load(f);
        count.load(f);
        f.instruction(&Instruction::I32Eq);
        uniform.store(f);
        uniform
    }

    /// Seed the private result with the first element, then fill its
    /// remaining span by doubling copies of `separator + element`.
    #[allow(clippy::too_many_arguments)]
    fn emit_uniform_packed_join(
        &mut self,
        first_str: &GcLocal<StringValue>,
        part_length: I32Local,
        separator: &GcLocal<StringValue>,
        separator_length: I32Local,
        length: I32Local,
        all_latin1: I32Local,
        result: &ValueLocals,
        f: &mut Function,
    ) {
        let s = self.runtime_schema();
        let zero = s.reserve_i32_local(f);
        zero.set_constant(0, f);
        let extent = s.reserve_i32_local(f);
        length.load(f);
        part_length.load(f);
        f.instruction(&Instruction::I32Sub);
        extent.store(f);

        all_latin1.load(f);
        self.open_frame(ControlFrameKind::If, f);
        {
            let first_l = s
                .reserve_gc_local(f)
                .initialize(first_str.load(s, f).cast_subtype::<Latin1String>(s, f), f);
            let first_bytes = s.reserve_gc_local(f).initialize(
                s.field(Latin1StringSchema::BYTES)
                    .read(&first_l, s, f)
                    .reference(),
                f,
            );
            let first_offset = s.reserve_i32_local(f);
            s.field(Latin1StringSchema::OFFSET)
                .read(&first_l, s, f)
                .store(first_offset, f);
            first_l.clear(f);
            let output = Latin1StringConstruction::allocate(s, s.reserve_gc_local(f), length, f);
            output.copy_bytes_range_from(zero, &first_bytes, first_offset, part_length, s, f);
            let pattern = s.reserve_gc_local(f).initialize(first_bytes.load(s, f), f);
            let pattern_offset = s.reserve_i32_local(f);
            let pattern_len = s.reserve_i32_local(f);
            first_offset.load(f);
            pattern_offset.store(f);
            part_length.load(f);
            pattern_len.store(f);
            separator_length.load(f);
            self.open_frame(ControlFrameKind::If, f);
            let sep_l = s
                .reserve_gc_local(f)
                .initialize(separator.load(s, f).cast_subtype::<Latin1String>(s, f), f);
            let sep_bytes = s.reserve_gc_local(f).initialize(
                s.field(Latin1StringSchema::BYTES)
                    .read(&sep_l, s, f)
                    .reference(),
                f,
            );
            let sep_offset = s.reserve_i32_local(f);
            s.field(Latin1StringSchema::OFFSET)
                .read(&sep_l, s, f)
                .store(sep_offset, f);
            sep_l.clear(f);
            part_length.load(f);
            self.open_frame(ControlFrameKind::If, f);
            separator_length.load(f);
            part_length.load(f);
            f.instruction(&Instruction::I32Add);
            pattern_len.store(f);
            let seed = Latin1StringConstruction::allocate(s, s.reserve_gc_local(f), pattern_len, f);
            seed.copy_bytes_range_from(zero, &sep_bytes, sep_offset, separator_length, s, f);
            seed.copy_bytes_range_from(
                separator_length,
                &first_bytes,
                first_offset,
                part_length,
                s,
                f,
            );
            pattern.replace(seed.publish_bytes(s, f), f);
            pattern_offset.set_constant(0, f);
            f.instruction(&Instruction::Else);
            pattern.replace(sep_bytes.load(s, f), f);
            sep_offset.load(f);
            pattern_offset.store(f);
            separator_length.load(f);
            pattern_len.store(f);
            self.pop_control(ControlFrameKind::If);
            f.instruction(&Instruction::End);
            s.release_i32_local(sep_offset, f);
            sep_bytes.clear(f);
            self.pop_control(ControlFrameKind::If);
            f.instruction(&Instruction::End);
            output.copy_repeated_bytes_from(
                part_length,
                &pattern,
                pattern_offset,
                pattern_len,
                extent,
                s,
                f,
            );
            s.release_i32_local(pattern_len, f);
            s.release_i32_local(pattern_offset, f);
            pattern.clear(f);
            s.release_i32_local(first_offset, f);
            first_bytes.clear(f);
            let text = s.reserve_gc_local(f).initialize(output.publish(s, f), f);
            result.set_reference(&text, s, f);
            text.clear(f);
        }
        f.instruction(&Instruction::Else);
        {
            let output = StringConstruction::allocate(s, s.reserve_gc_local(f), length, f);
            output.copy_string_from(zero, first_str, self.runtime_helper_base, s, f);
            let pattern = s
                .reserve_gc_local(f)
                .initialize(self.emit_string_code_units(first_str, f), f);
            separator_length.load(f);
            self.open_frame(ControlFrameKind::If, f);
            part_length.load(f);
            self.open_frame(ControlFrameKind::If, f);
            let period = s.reserve_i32_local(f);
            separator_length.load(f);
            part_length.load(f);
            f.instruction(&Instruction::I32Add);
            period.store(f);
            let seed = StringConstruction::allocate(s, s.reserve_gc_local(f), period, f);
            seed.copy_string_from(zero, separator, self.runtime_helper_base, s, f);
            seed.copy_string_from(separator_length, first_str, self.runtime_helper_base, s, f);
            pattern.replace(seed.publish_units(s, f), f);
            s.release_i32_local(period, f);
            f.instruction(&Instruction::Else);
            pattern.replace(self.emit_string_code_units(separator, f), f);
            self.pop_control(ControlFrameKind::If);
            f.instruction(&Instruction::End);
            self.pop_control(ControlFrameKind::If);
            f.instruction(&Instruction::End);
            output.copy_repeated_units_from(part_length, &pattern, extent, s, f);
            pattern.clear(f);
            let text = s.reserve_gc_local(f).initialize(output.publish(s, f), f);
            result.set_reference(&text, s, f);
            text.clear(f);
        }
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);
        s.release_i32_local(extent, f);
        s.release_i32_local(zero, f);
    }
}
