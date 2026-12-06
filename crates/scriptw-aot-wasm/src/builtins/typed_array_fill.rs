//! Native Fill retains one converted primitive through both bounds witnesses.
use super::super::*;
use crate::gc_types::{
    BigIntLimbArray, BigIntValue, BigIntValueSchema, ByteArray, GcI32Constant, GcLocal, GcOperand,
    I32Local, I64Local, TypedArrayObject, TypedArrayObjectSchema, ValueLocals,
};
use crate::operations::BigIntNumberPolicy;

impl FunctionBuilder<'_> {
    pub(super) fn compile_typed_array_prototype_fill_builtin(
        &mut self,
        f: &mut Function,
    ) -> Result<(), EmitError> {
        let s = self.runtime_schema();
        let receiver = s.reserve_value_local(f);
        let value = s.reserve_value_local(f);
        let argument = s.reserve_value_local(f);
        let pending = s.reserve_completion(f);
        let initial = s.reserve_i64_local(f);
        let current = s.reserve_i64_local(f);
        let relative = s.reserve_i64_local(f);
        let start = s.reserve_i64_local(f);
        let end = s.reserve_i64_local(f);
        let index = s.reserve_i64_local(f);
        self.compile_this_to_locals(&receiver, f)?;
        let array = self.emit_array_native_typed_brand(
            &receiver,
            RuntimeErrorMessage::TYPEDARRAY_PROTOTYPE_FILL_REQUIRES_TYPEDARRAY,
            &pending,
            f,
        )?;
        self.emit_validate_typed_array_write_view(&array, initial, &pending, f)?;
        self.emit_array_native_propagate(&pending, f);
        let kind = s.reserve_i32_local(f);
        s.field(TypedArrayObjectSchema::ELEMENT_KIND)
            .read(&array, s, f)
            .store(kind, f);
        self.emit_builtin_arg_to_value(0, &value, f);
        crate::gc_types::emit_i32_in(
            kind,
            TypedArrayElementKind::ALL
                .iter()
                .copied()
                .filter(|k| k.content_type() == TypedArrayContentType::BigInt)
                .map(|k| k.encode()),
            f,
        );
        self.open_frame(ControlFrameKind::If, f);
        self.emit_value_to_bigint_locals(&value, BigIntNumberPolicy::RejectNumber, &pending, f)?;
        f.instruction(&Instruction::Else);
        self.emit_value_to_number_payload(&value, &pending, f)?;
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);
        self.emit_array_native_propagate(&pending, f);
        value.copy_from(pending.value(), f);
        self.emit_builtin_arg_to_value(1, &argument, f);
        self.emit_value_to_number_payload(&argument, &pending, f)?;
        self.emit_array_native_propagate(&pending, f);
        self.emit_to_integer_or_infinity_number_payload_from_number_payload(
            pending.value().scalar(),
            relative,
            f,
        );
        self.emit_array_slice_clamped_index(relative, initial, start, f);
        initial.load(f);
        end.store(f);
        self.emit_builtin_arg_to_value(2, &argument, f);
        argument.tag().load(f);
        f.instruction(&Instruction::I32Const(WasmRuntimeValueTag::Undefined.tag()));
        f.instruction(&Instruction::I32Ne);
        self.open_frame(ControlFrameKind::If, f);
        self.emit_value_to_number_payload(&argument, &pending, f)?;
        self.emit_array_native_propagate(&pending, f);
        self.emit_to_integer_or_infinity_number_payload_from_number_payload(
            pending.value().scalar(),
            relative,
            f,
        );
        self.emit_array_slice_clamped_index(relative, initial, end, f);
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);
        // Coercions may detach or shrink even when no writes will follow.
        self.emit_validate_typed_array_view(&array, current, &pending, f)?;
        self.emit_array_native_propagate(&pending, f);
        current.load(f);
        end.load(f);
        f.instruction(&Instruction::I64LtU);
        self.open_frame(ControlFrameKind::If, f);
        current.load(f);
        end.store(f);
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);
        let exit = self.open_frame(ControlFrameKind::Block, f);
        start.load(f);
        end.load(f);
        f.instruction(&Instruction::I64GeU);
        self.emit_branch_if_to_target(exit, f);
        // All coercions and late bounds checks have completed. Non-shared
        // views whose encoded element bytes are all identical fill in one
        // `array.fill $ByteArray`.
        self.emit_typed_array_bulk_fill_if_uniform(&array, kind, &value, start, end, exit, f);
        start.load(f);
        index.store(f);
        let next = self.open_frame(ControlFrameKind::Loop, f);
        index.load(f);
        end.load(f);
        f.instruction(&Instruction::I64GeU);
        self.emit_branch_if_to_target(exit, f);
        // Only the retained primitive reaches the shared element writer. No
        // source object is converted again during this loop.
        self.emit_typed_array_element_write_from_locals(&array, index, &value, &pending, f)?;
        self.emit_array_native_propagate(&pending, f);
        index.load(f);
        f.instruction(&Instruction::I64Const(1));
        f.instruction(&Instruction::I64Add);
        index.store(f);
        self.emit_branch_to_target(next, f);
        self.pop_control(ControlFrameKind::Loop);
        f.instruction(&Instruction::End);
        self.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);
        self.completion().set_normal(&receiver, f);
        s.release_i32_local(kind, f);
        array.clear(f);
        for local in [index, end, start, relative, current, initial] {
            s.release_i64_local(local, f);
        }
        pending.clear(f);
        argument.clear(f);
        value.clear(f);
        receiver.clear(f);
        Ok(())
    }

    /// Bulk-fills `array[start..end]` with a single `array.fill $ByteArray`
    /// when `array` is backed by a non-shared GC `ByteArray` and every byte
    /// of the encoded element value is identical (always true for 1-byte
    /// views, and true for uniform multi-byte patterns such as `+0.0`, `0n`,
    /// `-1`, `0xFF..FF`, etc.; never true for `-0.0` or non-uniform floats).
    /// Branches to `done` on success or falls through without mutating on
    /// fallback.
    #[allow(clippy::too_many_arguments)]
    fn emit_typed_array_bulk_fill_if_uniform(
        &mut self,
        array: &GcLocal<TypedArrayObject>,
        kind: I32Local,
        value: &ValueLocals,
        start: I64Local,
        end: I64Local,
        done: crate::emit::ControlTarget,
        f: &mut Function,
    ) {
        let s = self.runtime_schema();
        let fallback = self.open_frame(ControlFrameKind::Block, f);
        let offset = s.reserve_i64_local(f);
        let width = s.reserve_i64_local(f);
        f.instruction(&Instruction::I64Const(0));
        width.store(f);
        let access_kind = s.reserve_i32_local(f);
        let access = self.emit_native_typed_array_byte_access(array, offset, width, access_kind, f);
        s.release_i32_local(access_kind, f);
        // Shared linear-memory views keep their atomic / ordered host-memory
        // element writes (and avoid non-atomic bulk fills on shared memory).
        access.linear.load(f);
        self.emit_branch_if_to_target(fallback, f);
        access.valid.load(f);
        f.instruction(&Instruction::I32Eqz);
        self.emit_branch_if_to_target(fallback, f);
        access.bytes.load(s, f).is_null(f);
        self.emit_branch_if_to_target(fallback, f);
        width.load(f);
        f.instruction(&Instruction::I64Eqz);
        self.emit_branch_if_to_target(fallback, f);

        let word = s.reserve_i64_local(f);
        let encoded = s.reserve_i32_local(f);
        f.instruction(&Instruction::I64Const(0));
        word.store(f);
        encoded.set_constant(0, f);
        self.emit_typed_array_encode_converted_word(kind, value, word, encoded, f);
        encoded.load(f);
        f.instruction(&Instruction::I32Eqz);
        s.release_i32_local(encoded, f);
        self.emit_branch_if_to_target(fallback, f);

        // The low `width` bytes of `word` are all identical iff
        // `((word ^ (word >> 8)) & ((1 << ((width - 1) * 8)) - 1)) == 0`.
        // For `width == 1` the mask is `0`, admitting every byte value; for
        // `-0.0` in Float16/Float32/Float64 the top byte `0x80` differs from
        // the `0x00` low bytes so it falls through to the scalar writer.
        word.load(f);
        word.load(f);
        f.instruction(&Instruction::I64Const(8));
        f.instruction(&Instruction::I64ShrU);
        f.instruction(&Instruction::I64Xor);
        f.instruction(&Instruction::I64Const(1));
        width.load(f);
        f.instruction(&Instruction::I64Const(1));
        f.instruction(&Instruction::I64Sub);
        f.instruction(&Instruction::I64Const(8));
        f.instruction(&Instruction::I64Mul);
        f.instruction(&Instruction::I64Shl);
        f.instruction(&Instruction::I64Const(1));
        f.instruction(&Instruction::I64Sub);
        f.instruction(&Instruction::I64And);
        f.instruction(&Instruction::I64Eqz);
        f.instruction(&Instruction::I32Eqz);
        self.emit_branch_if_to_target(fallback, f);

        let byte_start = s.reserve_i32_local(f);
        let byte_len = s.reserve_i32_local(f);
        let fill_byte = s.reserve_i32_local(f);
        offset.load(f);
        start.load(f);
        width.load(f);
        f.instruction(&Instruction::I64Mul);
        f.instruction(&Instruction::I64Add);
        f.instruction(&Instruction::I32WrapI64);
        byte_start.store(f);
        end.load(f);
        start.load(f);
        f.instruction(&Instruction::I64Sub);
        width.load(f);
        f.instruction(&Instruction::I64Mul);
        f.instruction(&Instruction::I32WrapI64);
        byte_len.store(f);
        word.load(f);
        f.instruction(&Instruction::I32WrapI64);
        fill_byte.store(f);
        let destination = s
            .reserve_gc_local(f)
            .initialize(access.bytes.load(s, f).require_non_null(f), f);
        s.array_type::<ByteArray>().fill_range(
            &destination,
            byte_start,
            GcOperand::i32_local(fill_byte),
            byte_len,
            s,
            f,
        );
        destination.clear(f);
        s.release_i32_local(fill_byte, f);
        s.release_i32_local(byte_len, f);
        s.release_i32_local(byte_start, f);
        s.release_i64_local(word, f);
        access.clear(s, f);
        s.release_i64_local(width, f);
        s.release_i64_local(offset, f);
        self.emit_branch_to_target(done, f);
        self.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);
    }

    /// Encodes an already-converted primitive `value` (`BigInt` for BigInt
    /// kinds, `Number` for numeric kinds) into its little-endian element bit
    /// pattern in `word`, setting `encoded = 1` when `kind` is matched.
    fn emit_typed_array_encode_converted_word(
        &mut self,
        kind: I32Local,
        value: &ValueLocals,
        word: I64Local,
        encoded: I32Local,
        f: &mut Function,
    ) {
        let s = self.runtime_schema();
        let compiled_kinds = self.compiled_typed_array_kinds();
        let bigint_kinds: Vec<i32> = compiled_kinds
            .iter()
            .copied()
            .filter(|k| k.content_type() == TypedArrayContentType::BigInt)
            .map(|k| k.encode())
            .collect();
        if !bigint_kinds.is_empty() {
            crate::gc_types::emit_i32_in(kind, bigint_kinds.into_iter(), f);
            self.open_frame(ControlFrameKind::If, f);
            let bigint = s
                .reserve_gc_local(f)
                .initialize(value.cast_reference::<BigIntValue>(s, f), f);
            let limbs = s.reserve_gc_local(f).initialize(
                s.field(BigIntValueSchema::LIMBS)
                    .read(&bigint, s, f)
                    .reference(),
                f,
            );
            let limb_index = s.reserve_i32_local(f);
            f.instruction(&Instruction::I64Const(0));
            word.store(f);
            limb_index.set_constant(0, f);
            s.array_type::<BigIntLimbArray>().length(&limbs, s, f);
            self.open_frame(ControlFrameKind::If, f);
            s.array_type::<BigIntLimbArray>()
                .read(&limbs, limb_index, s, f)
                .store_i64(word, f);
            self.pop_control(ControlFrameKind::If);
            f.instruction(&Instruction::End);
            let negative = s.reserve_i32_local(f);
            s.field(BigIntValueSchema::NEGATIVE)
                .read(&bigint, s, f)
                .store(negative, f);
            negative.load(f);
            self.open_frame(ControlFrameKind::If, f);
            f.instruction(&Instruction::I64Const(0));
            word.load(f);
            f.instruction(&Instruction::I64Sub);
            word.store(f);
            self.pop_control(ControlFrameKind::If);
            f.instruction(&Instruction::End);
            encoded.set_constant(1, f);
            s.release_i32_local(negative, f);
            s.release_i32_local(limb_index, f);
            limbs.clear(f);
            bigint.clear(f);
            self.pop_control(ControlFrameKind::If);
            f.instruction(&Instruction::End);
        }
        let integer_kinds: Vec<i32> = compiled_kinds
            .iter()
            .copied()
            .filter(|k| {
                matches!(
                    k,
                    TypedArrayElementKind::Int8
                        | TypedArrayElementKind::Uint8
                        | TypedArrayElementKind::Int16
                        | TypedArrayElementKind::Uint16
                        | TypedArrayElementKind::Int32
                        | TypedArrayElementKind::Uint32
                )
            })
            .map(|k| k.encode())
            .collect();
        if !integer_kinds.is_empty() {
            crate::gc_types::emit_i32_in(kind, integer_kinds.into_iter(), f);
            self.open_frame(ControlFrameKind::If, f);
            self.emit_to_uint32_i64_from_number_payload(value.scalar(), word, f);
            encoded.set_constant(1, f);
            self.pop_control(ControlFrameKind::If);
            f.instruction(&Instruction::End);
        }
        if compiled_kinds.contains(&TypedArrayElementKind::Uint8Clamped) {
            kind.load(f);
            f.instruction(&Instruction::I32Const(
                TypedArrayElementKind::Uint8Clamped.encode(),
            ));
            f.instruction(&Instruction::I32Eq);
            self.open_frame(ControlFrameKind::If, f);
            value.scalar().load(f);
            f.instruction(&Instruction::F64ReinterpretI64);
            f.instruction(&Instruction::F64Const(Ieee64::from(0.0)));
            f.instruction(&Instruction::F64Max);
            f.instruction(&Instruction::F64Const(Ieee64::from(255.0)));
            f.instruction(&Instruction::F64Min);
            f.instruction(&Instruction::F64Nearest);
            f.instruction(&Instruction::I64TruncSatF64U);
            word.store(f);
            encoded.set_constant(1, f);
            self.pop_control(ControlFrameKind::If);
            f.instruction(&Instruction::End);
        }
        if compiled_kinds.contains(&TypedArrayElementKind::Float16) {
            kind.load(f);
            f.instruction(&Instruction::I32Const(
                TypedArrayElementKind::Float16.encode(),
            ));
            f.instruction(&Instruction::I32Eq);
            self.open_frame(ControlFrameKind::If, f);
            let sign = s.reserve_i64_local(f);
            let exponent = s.reserve_i64_local(f);
            let fraction = s.reserve_i64_local(f);
            let rounded = s.reserve_i64_local(f);
            let remainder = s.reserve_i64_local(f);
            let significand = s.reserve_i64_local(f);
            self.emit_f64_payload_to_half_bits_local(
                value.scalar(),
                word,
                sign,
                exponent,
                fraction,
                rounded,
                remainder,
                significand,
                f,
            );
            for local in [significand, remainder, rounded, fraction, exponent, sign] {
                s.release_i64_local(local, f);
            }
            encoded.set_constant(1, f);
            self.pop_control(ControlFrameKind::If);
            f.instruction(&Instruction::End);
        }
        if compiled_kinds.contains(&TypedArrayElementKind::Float32) {
            kind.load(f);
            f.instruction(&Instruction::I32Const(
                TypedArrayElementKind::Float32.encode(),
            ));
            f.instruction(&Instruction::I32Eq);
            self.open_frame(ControlFrameKind::If, f);
            value.scalar().load(f);
            f.instruction(&Instruction::F64ReinterpretI64);
            f.instruction(&Instruction::F32DemoteF64);
            f.instruction(&Instruction::I32ReinterpretF32);
            f.instruction(&Instruction::I64ExtendI32U);
            word.store(f);
            encoded.set_constant(1, f);
            self.pop_control(ControlFrameKind::If);
            f.instruction(&Instruction::End);
        }
        if compiled_kinds.contains(&TypedArrayElementKind::Float64) {
            kind.load(f);
            f.instruction(&Instruction::I32Const(
                TypedArrayElementKind::Float64.encode(),
            ));
            f.instruction(&Instruction::I32Eq);
            self.open_frame(ControlFrameKind::If, f);
            value.scalar().load(f);
            word.store(f);
            encoded.set_constant(1, f);
            self.pop_control(ControlFrameKind::If);
            f.instruction(&Instruction::End);
        }
    }
}
