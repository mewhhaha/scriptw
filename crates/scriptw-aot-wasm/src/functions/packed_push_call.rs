//! A saved actual native push consumes one to three rooted operands directly.
//! Argument storage and ordinary JS dispatch exist only on the decline arm.
use super::*;
use crate::gc_types::{
    pack_value_to_eqref, ArrayIndexedStorageMode, ArrayObject, ArrayObjectSchema, EqRefLocal,
    GcOperand, I32Local, NumberBitsI64Array, NumberPresenceU64Array, OrdinaryObjectSchema,
    PackedValueTable, ProgramInstanceLocals, ValueLocals,
};
use crate::runtime_helpers::{
    ArrayGuardedPush1Arguments, ArrayGuardedPush1Parameters, ArrayPackedPush1Arguments,
    ArrayPackedPush2Arguments, ArrayPackedPush3Arguments, HelperParameters, LocalCall1Arguments,
};

impl FunctionBuilder<'_> {
    #[allow(clippy::too_many_arguments)]
    pub(super) fn try_emit_packed_array_push_call(
        &mut self,
        callee: &ValueLocals,
        receiver: &ValueLocals,
        arguments: &[TypedExpr],
        proven_push: Option<I32Local>,
        continuation: &CallContinuation,
        output: &ValueLocals,
        function: &mut Function,
    ) -> Result<bool, EmitError> {
        // A tail continuation admits the same route: the guarded native push
        // runs no user code, so only the caller's earlier retirement (stack
        // depth) distinguishes it from the proper tail call its miss keeps.
        if self.is_pruned_for_size()
            || !(1..=8).contains(&arguments.len())
            || arguments.iter().any(|argument| {
                matches!(
                    argument.expr,
                    ExprIr::SpreadArgument(_) | ExprIr::CapturedArgumentList(_)
                )
            })
        {
            return Ok(false);
        }
        let s = self.runtime_schema();
        if let ([argument], CallContinuation::Continue) = (arguments, continuation) {
            if self.compact_source_operations() {
                let first_eq = s.reserve_eqref_local(function);
                self.emit_compile_expr_to_packed_eq(argument, &first_eq, function)?;
                let callee_eq = s.reserve_eqref_local(function);
                self.emit_pack_ref_value_to_eqref(callee, &callee_eq, function);
                let receiver_eq = s.reserve_eqref_local(function);
                self.emit_pack_ref_value_to_eqref(receiver, &receiver_eq, function);
                let realm = self.load_current_realm(function);
                self.emit_call_eq_helper_expected_value_or_propagate(
                    crate::gc_types::ExpectedEqKind::I31,
                    ArrayGuardedPush1Arguments::new(
                        &callee_eq,
                        &receiver_eq,
                        &first_eq,
                        &realm,
                        self.current_environment(),
                        self.current_program(),
                    ),
                    output,
                    function,
                )?;
                realm.clear(function);
                receiver_eq.release(function);
                callee_eq.release(function);
                first_eq.release(function);
                return Ok(true);
            }
        }
        let mut saved = Vec::with_capacity(arguments.len());
        for argument in arguments {
            let value = s.reserve_value_local(function);
            self.compile_expr_to_value(argument, &value, function)?;
            self.emit_propagate_current_throw_if_needed(function);
            saved.push(value);
        }
        if let ([first], CallContinuation::Continue) = (saved.as_slice(), continuation) {
            let done = self.open_frame(ControlFrameKind::Block, function);
            let fallback = self.open_frame(ControlFrameKind::Block, function);
            self.rarely_taken(fallback, function);
            if let Some(proven) = proven_push {
                let proved = self.open_frame(ControlFrameKind::Block, function);
                proven.load(function);
                self.emit_branch_if_to_target(proved, function);
                self.emit_current_native_builtin_or_branch(
                    callee,
                    StandardBuiltinId::ArrayPrototypePush,
                    fallback,
                    function,
                );
                self.pop_control(ControlFrameKind::Block);
                function.instruction(&Instruction::End);
            } else {
                self.emit_current_native_builtin_or_branch(
                    callee,
                    StandardBuiltinId::ArrayPrototypePush,
                    fallback,
                    function,
                );
            }
            self.emit_single_packed_push_within_capacity(
                receiver, first, output, fallback, fallback, function,
            );
            self.emit_branch_to_target(done, function);
            self.pop_control(ControlFrameKind::Block);
            function.instruction(&Instruction::End);
            function.rarely_reached();
            let callee_eq = s.reserve_eqref_local(function);
            self.emit_pack_ref_value_to_eqref(callee, &callee_eq, function);
            let receiver_eq = s.reserve_eqref_local(function);
            self.emit_pack_ref_value_to_eqref(receiver, &receiver_eq, function);
            let first_eq = s.reserve_eqref_local(function);
            self.emit_pack_value_to_eqref(first, &first_eq, function);
            let realm = self.load_current_realm(function);
            self.emit_call_eq_helper_expected_value_or_propagate(
                crate::gc_types::ExpectedEqKind::I31,
                ArrayGuardedPush1Arguments::new(
                    &callee_eq,
                    &receiver_eq,
                    &first_eq,
                    &realm,
                    self.current_environment(),
                    self.current_program(),
                ),
                output,
                function,
            )?;
            realm.clear(function);
            first_eq.release(function);
            receiver_eq.release(function);
            callee_eq.release(function);
            self.pop_control(ControlFrameKind::Block);
            function.instruction(&Instruction::End);
            for value in saved {
                value.clear(function);
            }
            return Ok(true);
        }
        let pending = s.reserve_completion(function);
        let done = self.open_frame(ControlFrameKind::Block, function);
        let fallback = self.open_frame(ControlFrameKind::Block, function);
        self.rarely_taken(fallback, function);
        if let Some(proven) = proven_push {
            let proved = self.open_frame(ControlFrameKind::Block, function);
            proven.load(function);
            self.emit_branch_if_to_target(proved, function);
            self.emit_current_native_builtin_or_branch(
                callee,
                StandardBuiltinId::ArrayPrototypePush,
                fallback,
                function,
            );
            self.pop_control(ControlFrameKind::Block);
            function.instruction(&Instruction::End);
        } else {
            self.emit_current_native_builtin_or_branch(
                callee,
                StandardBuiltinId::ArrayPrototypePush,
                fallback,
                function,
            );
        }
        {
            let base = self.runtime_helper_base()?;
            let emit_chunk = |chunk: &[ValueLocals], function: &mut Function| match chunk {
                [first] => s
                    .call_helper(
                        ArrayPackedPush1Arguments::new(receiver, first),
                        base,
                        function,
                    )
                    .store(&pending, function),
                [first, second] => s
                    .call_helper(
                        ArrayPackedPush2Arguments::new(receiver, first, second),
                        base,
                        function,
                    )
                    .store(&pending, function),
                [first, second, third] => s
                    .call_helper(
                        ArrayPackedPush3Arguments::new(receiver, first, second, third),
                        base,
                        function,
                    )
                    .store(&pending, function),
                _ => unreachable!("packed push chunks have arity 1..=3"),
            };
            if saved.len() <= 3 {
                if let [first] = saved.as_slice() {
                    let inline_miss = self.open_frame(ControlFrameKind::Block, function);
                    self.emit_single_packed_push_within_capacity(
                        receiver,
                        first,
                        output,
                        inline_miss,
                        inline_miss,
                        function,
                    );
                    self.emit_branch_to_target(done, function);
                    self.pop_control(ControlFrameKind::Block);
                    function.instruction(&Instruction::End);
                }
                emit_chunk(&saved, function);
                pending.kind().load(function);
                function.instruction(&Instruction::I32Const(CompletionKind::Throw.code() as i32));
                function.instruction(&Instruction::I32Eq);
                self.open_frame(ControlFrameKind::If, function);
                self.completion().copy_from(&pending, function);
                self.emit_propagate_current_throw(function);
                self.pop_control(ControlFrameKind::If);
                function.instruction(&Instruction::End);
                // A completed Number is the helper's publication capability;
                // Undefined means a pure miss before any mutation or user code.
                pending.value().tag().load(function);
                function.instruction(&Instruction::I32Const(ValueKind::Number.tag() as i32));
                function.instruction(&Instruction::I32Eq);
                self.open_frame(ControlFrameKind::If, function);
                output.copy_from(pending.value(), function);
                self.emit_branch_to_target(done, function);
                self.pop_control(ControlFrameKind::If);
                function.instruction(&Instruction::End);
            } else {
                // For 4..=8 arguments, require an actual ArrayObject whose
                // post-push length stays strictly within PACKED_INDEX_LIMIT
                // and whose prototype chain is the untouched %Array.prototype%
                // -> %Object.prototype% -> null (zero indexed descriptors at
                // any index), so once chunk 1 validates storage/extensibility/
                // length-writability and commits, all remaining chunks are
                // guaranteed to succeed without partial commits.
                let arr = s.reserve_non_null_gc_local(function).initialize(
                    receiver.sealed_reference_or_branch::<crate::gc_types::ArrayObject>(
                        s,
                        self.local_branch_label(fallback),
                        function,
                    ),
                    function,
                );
                s.field(crate::gc_types::ArrayObjectSchema::LENGTH)
                    .read(&arr, s, function);
                function.instruction(&Instruction::I64Const((1i64 << 20) - 8));
                function.instruction(&Instruction::I64GtU);
                self.emit_branch_if_to_target(fallback, function);
                let header = s.reserve_non_null_gc_local(function).initialize(
                    s.field(crate::gc_types::ArrayObjectSchema::OBJECT)
                        .read(&arr, s, function)
                        .reference(),
                    function,
                );
                arr.clear(function);
                let prototype = s.reserve_gc_local(function).initialize(
                    s.field(crate::gc_types::OrdinaryObjectSchema::PROTOTYPE)
                        .read(&header, s, function)
                        .reference(),
                    function,
                );
                header.clear(function);
                self.emit_array_prototype_chain_without_indices_or_branch(
                    &prototype, fallback, function,
                );
                prototype.clear(function);
                emit_chunk(&saved[..3], function);
                pending.value().tag().load(function);
                function.instruction(&Instruction::I32Const(ValueKind::Number.tag() as i32));
                function.instruction(&Instruction::I32Ne);
                self.emit_branch_if_to_target(fallback, function);
                for chunk in saved[3..].chunks(3) {
                    emit_chunk(chunk, function);
                }
                output.copy_from(pending.value(), function);
                self.emit_branch_to_target(done, function);
            }
        }
        self.pop_control(ControlFrameKind::Block);
        function.instruction(&Instruction::End);
        function.rarely_reached();
        let references = saved.iter().collect::<Vec<_>>();
        let list = self.emit_pre_evaluated_arg_vector(&references, function);
        self.emit_indirect_call_with_argv_to_value(
            callee,
            receiver,
            &list,
            continuation,
            output,
            function,
        )?;
        list.clear(function);
        self.pop_control(ControlFrameKind::Block);
        function.instruction(&Instruction::End);
        pending.clear(function);
        for value in saved.into_iter().rev() {
            value.clear(function);
        }
        Ok(true)
    }

    /// Append to a dense packed array with room and the protected prototype
    /// chain. Both branch targets leave the array unchanged. A packed append
    /// may still succeed through the grow or promotion path on `repack`.
    fn emit_single_packed_push_within_capacity(
        &mut self,
        receiver: &ValueLocals,
        first: &ValueLocals,
        output: &ValueLocals,
        miss: ControlTarget,
        repack: ControlTarget,
        function: &mut Function,
    ) {
        let s = self.runtime_schema();
        let array = s.reserve_gc_local(function).initialize(
            receiver.sealed_reference_or_branch::<ArrayObject>(
                s,
                self.local_branch_label(miss),
                function,
            ),
            function,
        );
        let captured_length = s.reserve_i64_local(function);
        s.field(ArrayObjectSchema::LENGTH)
            .read(&array, s, function)
            .store_i64(captured_length, function);
        captured_length.load(function);
        function.instruction(&Instruction::I64Const(u32::MAX as i64));
        function.instruction(&Instruction::I64GeU);
        self.emit_branch_if_to_target(miss, function);
        s.field(ArrayObjectSchema::LENGTH_WRITABLE)
            .read(&array, s, function);
        function.instruction(&Instruction::I32Eqz);
        self.emit_branch_if_to_target(miss, function);
        s.field(ArrayObjectSchema::COUNT).read(&array, s, function);
        captured_length.load(function);
        function.instruction(&Instruction::I64Ne);
        self.emit_branch_if_to_target(miss, function);
        let header = s.reserve_gc_local(function).initialize(
            s.field(ArrayObjectSchema::OBJECT)
                .read(&array, s, function)
                .reference(),
            function,
        );
        s.field(OrdinaryObjectSchema::EXTENSIBLE)
            .read(&header, s, function);
        function.instruction(&Instruction::I32Eqz);
        self.emit_branch_if_to_target(miss, function);
        let prototype = s.reserve_gc_local(function).initialize(
            s.field(OrdinaryObjectSchema::PROTOTYPE)
                .read(&header, s, function)
                .reference(),
            function,
        );
        header.clear(function);
        self.emit_array_prototype_chain_without_indices_or_branch(&prototype, miss, function);
        prototype.clear(function);
        let new_length = s.reserve_i64_local(function);
        captured_length.load(function);
        function.instruction(&Instruction::I64Const(1));
        function.instruction(&Instruction::I64Add);
        new_length.store(function);
        let slot = s.reserve_i32_local(function);
        captured_length.load(function);
        function.instruction(&Instruction::I32WrapI64);
        slot.store(function);
        s.array_storage_mode_is(&array, ArrayIndexedStorageMode::PackedValues, function);
        self.open_frame(ControlFrameKind::If, function);
        let values = s.reserve_gc_local(function).initialize(
            s.field(ArrayObjectSchema::VALUES)
                .read(&array, s, function)
                .reference()
                .require_non_null(function),
            function,
        );
        new_length.load(function);
        s.array_type::<PackedValueTable>()
            .length(&values, s, function);
        function.instruction(&Instruction::I64ExtendI32U);
        function.instruction(&Instruction::I64GtU);
        self.emit_branch_if_to_target(repack, function);
        let packed = s.reserve_eqref_local(function);
        if self.compact_source_operations() {
            self.emit_pack_value_to_eqref(first, &packed, function);
        } else {
            pack_value_to_eqref(first, &packed, s, function);
        }
        s.array_type::<PackedValueTable>().write(
            &values,
            slot,
            GcOperand::eq_reference(&packed),
            s,
            function,
        );
        packed.release(function);
        values.clear(function);
        function.instruction(&Instruction::Else);
        s.array_storage_mode_is(&array, ArrayIndexedStorageMode::PackedNumbers, function);
        function.instruction(&Instruction::I32Eqz);
        self.emit_branch_if_to_target(miss, function);
        first.tag().load(function);
        function.instruction(&Instruction::I32Const(ValueKind::Number.tag() as i32));
        function.instruction(&Instruction::I32Ne);
        self.emit_branch_if_to_target(repack, function);
        let numbers = s.reserve_gc_local(function).initialize(
            s.field(ArrayObjectSchema::NUMBERS)
                .read(&array, s, function)
                .reference(),
            function,
        );
        new_length.load(function);
        s.array_type::<NumberBitsI64Array>()
            .length(&numbers, s, function);
        function.instruction(&Instruction::I64ExtendI32U);
        function.instruction(&Instruction::I64GtU);
        self.emit_branch_if_to_target(repack, function);
        let presence = s.reserve_gc_local(function).initialize(
            s.field(ArrayObjectSchema::NUMBER_PRESENT)
                .read(&array, s, function)
                .reference(),
            function,
        );
        s.array_type::<NumberBitsI64Array>().write(
            &numbers,
            slot,
            GcOperand::i64_local(first.scalar()),
            s,
            function,
        );
        let word = s.reserve_i32_local(function);
        let bits = s.reserve_i64_local(function);
        slot.load(function);
        function.instruction(&Instruction::I32Const(6));
        function.instruction(&Instruction::I32ShrU);
        word.store(function);
        s.array_type::<NumberPresenceU64Array>()
            .read(&presence, word, s, function)
            .store_i64(bits, function);
        bits.load(function);
        function.instruction(&Instruction::I64Const(1));
        slot.load(function);
        function.instruction(&Instruction::I64ExtendI32U);
        function.instruction(&Instruction::I64Shl);
        function.instruction(&Instruction::I64Or);
        bits.store(function);
        s.array_type::<NumberPresenceU64Array>().write(
            &presence,
            word,
            GcOperand::i64_local(bits),
            s,
            function,
        );
        s.release_i64_local(bits, function);
        s.release_i32_local(word, function);
        presence.clear(function);
        numbers.clear(function);
        self.pop_control(ControlFrameKind::If);
        function.instruction(&Instruction::End);
        s.field(ArrayObjectSchema::COUNT).write(
            &array,
            GcOperand::i64_local(new_length),
            s,
            function,
        );
        s.field(ArrayObjectSchema::LENGTH).write(
            &array,
            GcOperand::i64_local(new_length),
            s,
            function,
        );
        new_length.load(function);
        function.instruction(&Instruction::F64ConvertI64U);
        function.instruction(&Instruction::I64ReinterpretF64);
        new_length.store(function);
        output.set_number(new_length, function);
        s.release_i32_local(slot, function);
        s.release_i64_local(new_length, function);
        s.release_i64_local(captured_length, function);
        array.clear(function);
    }

    /// Packed `EqRefLocal` counterpart of [`Self::emit_single_packed_push_within_capacity`]:
    /// stores `first` directly into `PackedValueTable` with zero repack, or extracts
    /// IEEE-754 bits directly for `PackedNumbers`, and returns the new length as `EqRef`.
    fn emit_single_packed_push_within_capacity_eq(
        &mut self,
        receiver: &EqRefLocal,
        first: &EqRefLocal,
        output: &EqRefLocal,
        miss: ControlTarget,
        repack: ControlTarget,
        function: &mut Function,
    ) {
        let s = self.runtime_schema();
        let array = s.reserve_gc_local(function).initialize(
            receiver.sealed_reference_or_branch::<ArrayObject>(
                s,
                self.local_branch_label(miss),
                function,
            ),
            function,
        );
        let captured_length = s.reserve_i64_local(function);
        s.field(ArrayObjectSchema::LENGTH)
            .read(&array, s, function)
            .store_i64(captured_length, function);
        captured_length.load(function);
        function.instruction(&Instruction::I64Const(u32::MAX as i64));
        function.instruction(&Instruction::I64GeU);
        self.emit_branch_if_to_target(miss, function);
        s.field(ArrayObjectSchema::LENGTH_WRITABLE)
            .read(&array, s, function);
        function.instruction(&Instruction::I32Eqz);
        self.emit_branch_if_to_target(miss, function);
        s.field(ArrayObjectSchema::COUNT).read(&array, s, function);
        captured_length.load(function);
        function.instruction(&Instruction::I64Ne);
        self.emit_branch_if_to_target(miss, function);
        let header = s.reserve_gc_local(function).initialize(
            s.field(ArrayObjectSchema::OBJECT)
                .read(&array, s, function)
                .reference(),
            function,
        );
        s.field(OrdinaryObjectSchema::EXTENSIBLE)
            .read(&header, s, function);
        function.instruction(&Instruction::I32Eqz);
        self.emit_branch_if_to_target(miss, function);
        let prototype = s.reserve_gc_local(function).initialize(
            s.field(OrdinaryObjectSchema::PROTOTYPE)
                .read(&header, s, function)
                .reference(),
            function,
        );
        header.clear(function);
        self.emit_array_prototype_chain_without_indices_or_branch(&prototype, miss, function);
        prototype.clear(function);
        let new_length = s.reserve_i64_local(function);
        captured_length.load(function);
        function.instruction(&Instruction::I64Const(1));
        function.instruction(&Instruction::I64Add);
        new_length.store(function);
        let slot = s.reserve_i32_local(function);
        captured_length.load(function);
        function.instruction(&Instruction::I32WrapI64);
        slot.store(function);
        s.array_storage_mode_is(&array, ArrayIndexedStorageMode::PackedValues, function);
        self.open_frame(ControlFrameKind::If, function);
        let values = s.reserve_gc_local(function).initialize(
            s.field(ArrayObjectSchema::VALUES)
                .read(&array, s, function)
                .reference()
                .require_non_null(function),
            function,
        );
        new_length.load(function);
        s.array_type::<PackedValueTable>()
            .length(&values, s, function);
        function.instruction(&Instruction::I64ExtendI32U);
        function.instruction(&Instruction::I64GtU);
        self.emit_branch_if_to_target(repack, function);
        s.array_type::<PackedValueTable>().write(
            &values,
            slot,
            GcOperand::eq_reference(first),
            s,
            function,
        );
        values.clear(function);
        function.instruction(&Instruction::Else);
        s.array_storage_mode_is(&array, ArrayIndexedStorageMode::PackedNumbers, function);
        function.instruction(&Instruction::I32Eqz);
        self.emit_branch_if_to_target(miss, function);
        let num_bits = s.reserve_i64_local(function);
        self.emit_unpack_eqref_number_bits_or_branch(
            first,
            num_bits,
            self.local_branch_label(repack),
            function,
        );
        let numbers = s.reserve_gc_local(function).initialize(
            s.field(ArrayObjectSchema::NUMBERS)
                .read(&array, s, function)
                .reference(),
            function,
        );
        new_length.load(function);
        s.array_type::<NumberBitsI64Array>()
            .length(&numbers, s, function);
        function.instruction(&Instruction::I64ExtendI32U);
        function.instruction(&Instruction::I64GtU);
        self.emit_branch_if_to_target(repack, function);
        let presence = s.reserve_gc_local(function).initialize(
            s.field(ArrayObjectSchema::NUMBER_PRESENT)
                .read(&array, s, function)
                .reference(),
            function,
        );
        s.array_type::<NumberBitsI64Array>().write(
            &numbers,
            slot,
            GcOperand::i64_local(num_bits),
            s,
            function,
        );
        s.release_i64_local(num_bits, function);
        let word = s.reserve_i32_local(function);
        let bits = s.reserve_i64_local(function);
        slot.load(function);
        function.instruction(&Instruction::I32Const(6));
        function.instruction(&Instruction::I32ShrU);
        word.store(function);
        s.array_type::<NumberPresenceU64Array>()
            .read(&presence, word, s, function)
            .store_i64(bits, function);
        bits.load(function);
        function.instruction(&Instruction::I64Const(1));
        slot.load(function);
        function.instruction(&Instruction::I64ExtendI32U);
        function.instruction(&Instruction::I64Shl);
        function.instruction(&Instruction::I64Or);
        bits.store(function);
        s.array_type::<NumberPresenceU64Array>().write(
            &presence,
            word,
            GcOperand::i64_local(bits),
            s,
            function,
        );
        s.release_i64_local(bits, function);
        s.release_i32_local(word, function);
        presence.clear(function);
        numbers.clear(function);
        self.pop_control(ControlFrameKind::If);
        function.instruction(&Instruction::End);
        s.field(ArrayObjectSchema::COUNT).write(
            &array,
            GcOperand::i64_local(new_length),
            s,
            function,
        );
        s.field(ArrayObjectSchema::LENGTH).write(
            &array,
            GcOperand::i64_local(new_length),
            s,
            function,
        );
        new_length.load(function);
        function.instruction(&Instruction::F64ConvertI64U);
        function.instruction(&Instruction::I64ReinterpretF64);
        new_length.store(function);
        self.emit_pack_number_bits_to_eqref(new_length, output, function);
        s.release_i32_local(slot, function);
        s.release_i64_local(new_length, function);
        s.release_i64_local(captured_length, function);
        array.clear(function);
    }

    pub(crate) fn compile_array_guarded_push1_helper(&mut self) -> Result<Function, EmitError> {
        let s = self.runtime_schema();
        let mut f = self.begin_helper_body(ArrayGuardedPush1Parameters::ID);
        let params = s.helper_parameters::<ArrayGuardedPush1Parameters>(&mut f);
        let base = self.runtime_helper_base()?;
        let miss = self.open_frame(ControlFrameKind::Block, &mut f);
        self.rarely_taken(miss, &mut f);
        self.emit_realm_standard_builtin_eq_or_branch(
            &params.callee,
            StandardBuiltinId::ArrayPrototypePush,
            &params.caller_execution_realm,
            miss,
            &mut f,
        );
        let repack = self.open_frame(ControlFrameKind::Block, &mut f);
        self.rarely_taken(repack, &mut f);
        let out_eq = s.reserve_eqref_local(&mut f);
        self.emit_single_packed_push_within_capacity_eq(
            &params.this_value,
            &params.first,
            &out_eq,
            miss,
            repack,
            &mut f,
        );
        out_eq.load(&mut f);
        out_eq.release(&mut f);
        f.instruction(&Instruction::Return);
        self.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);
        let recv_val = s.reserve_value_local(&mut f);
        self.emit_unpack_eqref_into_value(&params.this_value, &recv_val, &mut f);
        let first_val = s.reserve_value_local(&mut f);
        self.emit_unpack_eqref_into_value(&params.first, &first_val, &mut f);
        let result = s.reserve_completion(&mut f);
        s.call_helper(
            ArrayPackedPush1Arguments::new(&recv_val, &first_val),
            base,
            &mut f,
        )
        .store(&result, &mut f);
        first_val.clear(&mut f);
        recv_val.clear(&mut f);
        // Only Normal(Undefined) is a pure packed decline.
        result.kind().load(&mut f);
        f.instruction(&Instruction::I32Const(CompletionKind::Normal.code() as i32));
        f.instruction(&Instruction::I32Ne);
        result.value().tag().load(&mut f);
        f.instruction(&Instruction::I32Const(ValueKind::Undefined.tag() as i32));
        f.instruction(&Instruction::I32Ne);
        f.instruction(&Instruction::I32Or);
        self.open_frame(ControlFrameKind::If, &mut f);
        self.emit_completion_return_values(&result, &mut f);
        f.instruction(&Instruction::Return);
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);
        result.clear(&mut f);
        self.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);
        f.rarely_reached();
        let program = ProgramInstanceLocals::bind(s, params.caller_program.load(s, &mut f), &mut f);
        s.return_call_eq_helper(
            LocalCall1Arguments::new(
                &params.callee,
                &params.this_value,
                &params.first,
                &params.caller_execution_realm,
                &params.caller_environment,
                &program,
            ),
            base,
            &mut f,
        );
        program.clear(&mut f);
        params.release(&mut f);
        f.instruction(&Instruction::End);
        Ok(self.finish_function(f))
    }
}
