//! The observable Array map/filter/every/some loop. The length is captured
//! once; each subsequent HasProperty and Get uses the live receiver.
use super::*;
use crate::gc_types::{
    unpack_eqref_into_value, ArrayIndexedStorageMode, EqRefLocal, Nullable, NumberBitsI64Array,
    NumberPresenceU64Array, PackedValueTable,
};
#[derive(Clone, Copy)]
pub(super) enum ArrayCallbackIterationKind {
    Map,
    Filter,
    Every,
    Some,
}
impl ArrayCallbackIterationKind {
    const fn callback_error(self) -> RuntimeErrorMessage {
        match self {
            Self::Map => RuntimeErrorMessage::ARRAY_PROTOTYPE_MAP_MAPPER_IS_NOT_CALLABLE,
            Self::Filter => RuntimeErrorMessage::ARRAY_PROTOTYPE_FILTER_CALLBACK_IS_NOT_CALLABLE,
            Self::Every => RuntimeErrorMessage::ARRAY_PROTOTYPE_EVERY_CALLBACK_IS_NOT_CALLABLE,
            Self::Some => RuntimeErrorMessage::ARRAY_PROTOTYPE_SOME_CALLBACK_IS_NOT_CALLABLE,
        }
    }
}
impl FunctionBuilder<'_> {
    pub(super) fn compile_array_callback_iteration(
        &mut self,
        f: &mut Function,
        kind: ArrayCallbackIterationKind,
    ) -> Result<(), EmitError> {
        let s = self.runtime_schema();
        let receiver = s.reserve_value_local(f);
        let callback = s.reserve_value_local(f);
        let this_arg = s.reserve_value_local(f);
        let element = s.reserve_value_local(f);
        let index_value = s.reserve_value_local(f);
        let target = s.reserve_value_local(f);
        let answer = s.reserve_value_local(f);
        let pending = s.reserve_completion(f);
        let length = s.reserve_i64_local(f);
        let index = s.reserve_i64_local(f);
        let target_index = s.reserve_i64_local(f);
        let present = s.reserve_i32_local(f);
        let selected = s.reserve_i32_local(f);
        self.compile_this_to_locals(&receiver, f)?;
        let source =
            self.emit_array_callback_receiver_and_length(&receiver, length, &pending, f)?;
        self.emit_builtin_arg_to_value(0, &callback, f);
        self.emit_is_callable_i32(&callback, f)?;
        f.instruction(&Instruction::I32Eqz);
        self.open_frame(ControlFrameKind::If, f);
        self.emit_throw_current_function_realm_type_error(kind.callback_error(), &pending, f)?;
        self.emit_array_native_propagate(&pending, f);
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);
        self.emit_builtin_arg_to_value(1, &this_arg, f);
        f.instruction(&Instruction::I64Const(0));
        target_index.store(f);
        let fresh = s
            .reserve_gc_local::<ArrayObject, Nullable>(f)
            .initialize_null(s, f);
        let species_length = match kind {
            ArrayCallbackIterationKind::Map => Some(length),
            ArrayCallbackIterationKind::Filter => Some(target_index),
            ArrayCallbackIterationKind::Every | ArrayCallbackIterationKind::Some => None,
        };
        if let Some(species_length) = species_length {
            let default_species = s.reserve_i32_local(f);
            self.emit_array_species_create_with_default_flag(
                &receiver,
                species_length,
                &target,
                Some(default_species),
                f,
            )?;
            default_species.load(f);
            self.open_frame(ControlFrameKind::If, f);
            // The protector selected an intrinsic ArrayCreate result. Only
            // this result is private for the duration of the callback loop.
            fresh.replace(target.cast_reference::<ArrayObject>(s, f).nullable(), f);
            self.pop_control(ControlFrameKind::If);
            f.instruction(&Instruction::End);
            s.release_i32_local(default_species, f);
        }
        let prepared = self.emit_prepare_array_callback(&callback, f);
        let packed_edge =
            matches!(kind, ArrayCallbackIterationKind::Filter).then(|| s.reserve_eqref_local(f));
        f.instruction(&Instruction::I64Const(0));
        index.store(f);
        let exit = self.open_frame(ControlFrameKind::Block, f);
        let exhausted = self.open_frame(ControlFrameKind::Block, f);
        let next = self.open_frame(ControlFrameKind::Loop, f);
        index.load(f);
        length.load(f);
        f.instruction(&Instruction::I64GeU);
        self.emit_branch_if_to_target(exhausted, f);
        self.emit_array_callback_read_index_with_edge(
            &receiver,
            &source,
            index,
            &element,
            Some(present),
            packed_edge.as_ref(),
            &pending,
            f,
        )?;
        present.load(f);
        self.open_frame(ControlFrameKind::If, f);
        self.emit_array_native_number(index, &index_value, f);
        self.emit_invoke_prepared_array_callback(
            &prepared,
            &this_arg,
            &[&element, &index_value, &receiver],
            &pending,
            f,
        )?;
        self.emit_propagate_pending_throw(&pending, &[], f);
        match kind {
            ArrayCallbackIterationKind::Map => {
                self.emit_array_callback_result_write(
                    &fresh,
                    &target,
                    length,
                    index,
                    pending.value(),
                    false,
                    None,
                    f,
                )?;
            }
            ArrayCallbackIterationKind::Filter => {
                self.compile_truthy_tagged_i32(pending.value(), f)?;
                self.open_frame(ControlFrameKind::If, f);
                self.emit_array_callback_result_write(
                    &fresh,
                    &target,
                    length,
                    target_index,
                    &element,
                    true,
                    packed_edge.as_ref(),
                    f,
                )?;
                self.pop_control(ControlFrameKind::If);
                f.instruction(&Instruction::End);
            }
            ArrayCallbackIterationKind::Every | ArrayCallbackIterationKind::Some => {
                self.compile_truthy_tagged_i32(pending.value(), f)?;
                selected.store(f);
                selected.load(f);
                if matches!(kind, ArrayCallbackIterationKind::Every) {
                    f.instruction(&Instruction::I32Eqz);
                }
                self.open_frame(ControlFrameKind::If, f);
                answer.set_boolean(selected, f);
                self.completion().set_normal(&answer, f);
                self.emit_branch_to_target(exit, f);
                self.pop_control(ControlFrameKind::If);
                f.instruction(&Instruction::End);
            }
        }
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);
        index.load(f);
        f.instruction(&Instruction::I64Const(1));
        f.instruction(&Instruction::I64Add);
        index.store(f);
        self.emit_branch_to_target(next, f);
        self.pop_control(ControlFrameKind::Loop);
        f.instruction(&Instruction::End);
        self.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);
        match kind {
            ArrayCallbackIterationKind::Map | ArrayCallbackIterationKind::Filter => {
                self.completion().set_normal(&target, f)
            }
            ArrayCallbackIterationKind::Every => {
                answer.set_scalar(crate::gc_types::ScalarValue::Boolean(true), f);
                self.completion().set_normal(&answer, f);
            }
            ArrayCallbackIterationKind::Some => {
                answer.set_scalar(crate::gc_types::ScalarValue::Boolean(false), f);
                self.completion().set_normal(&answer, f);
            }
        }
        self.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);
        fresh.clear(f);
        s.release_i32_local(selected, f);
        s.release_i32_local(present, f);
        s.release_i64_local(target_index, f);
        s.release_i64_local(index, f);
        s.release_i64_local(length, f);
        source.clear(f);
        if let Some(edge) = packed_edge {
            edge.release(f);
        }
        prepared.clear(s, f);
        pending.clear(f);
        answer.clear(f);
        target.clear(f);
        index_value.clear(f);
        element.clear(f);
        this_arg.clear(f);
        callback.clear(f);
        receiver.clear(f);
        Ok(())
    }
}

impl FunctionBuilder<'_> {
    /// Reuse the sealed Array proof from LengthOfArrayLike for every indexed
    /// read. The generic ToObject branch cannot produce an Array.
    pub(super) fn emit_array_callback_receiver_and_length(
        &mut self,
        receiver: &ValueLocals,
        length: I64Local,
        pending: &CompletionLocals,
        f: &mut Function,
    ) -> Result<GcLocal<ArrayObject, Nullable>, EmitError> {
        let s = self.runtime_schema();
        let receiver_array = s.reserve_gc_local(f).initialize_null(s, f);
        let done = self.open_frame(ControlFrameKind::Block, f);
        let generic = self.open_frame(ControlFrameKind::Block, f);
        let array = s.reserve_gc_local(f).initialize(
            receiver.sealed_reference_or_branch::<ArrayObject>(
                s,
                self.local_branch_label(generic),
                f,
            ),
            f,
        );
        s.field(ArrayObjectSchema::LENGTH)
            .read(&array, s, f)
            .store_i64(length, f);
        receiver_array.replace(array.load(s, f).nullable(), f);
        array.clear(f);
        self.emit_branch_to_target(done, f);
        self.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);
        self.emit_array_like_length_snapshot_generic(receiver, length, pending, f)?;
        self.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);
        Ok(receiver_array)
    }

    /// The receiver's identity survives a callback. Its length, storage
    /// mode, backing and occupancy do not.
    pub(super) fn emit_prepare_array_callback_receiver(
        &mut self,
        receiver: &ValueLocals,
        f: &mut Function,
    ) -> GcLocal<ArrayObject, Nullable> {
        let s = self.runtime_schema();
        let array = s.reserve_gc_local(f).initialize_null(s, f);
        let done = self.open_frame(ControlFrameKind::Block, f);
        array.replace(
            receiver
                .sealed_reference_or_branch::<ArrayObject>(s, self.local_branch_label(done), f)
                .nullable(),
            f,
        );
        self.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);
        array
    }

    /// A present packed slot answers both HasProperty and Get. A miss can
    /// still name an inherited index, accessor or Proxy trap.
    pub(super) fn emit_array_callback_read_index(
        &mut self,
        receiver: &ValueLocals,
        array: &GcLocal<ArrayObject, Nullable>,
        index: I64Local,
        output: &ValueLocals,
        present: Option<I32Local>,
        pending: &CompletionLocals,
        f: &mut Function,
    ) -> Result<(), EmitError> {
        self.emit_array_callback_read_index_with_edge(
            receiver, array, index, output, present, None, pending, f,
        )
    }

    fn emit_array_callback_read_index_with_edge(
        &mut self,
        receiver: &ValueLocals,
        array: &GcLocal<ArrayObject, Nullable>,
        index: I64Local,
        output: &ValueLocals,
        present: Option<I32Local>,
        packed_edge: Option<&EqRefLocal>,
        pending: &CompletionLocals,
        f: &mut Function,
    ) -> Result<(), EmitError> {
        if self.is_pruned_for_size() {
            if let Some(edge) = packed_edge {
                edge.clear(f);
            }
            if let Some(present) = present {
                self.emit_array_native_has_and_get_index(
                    receiver, index, output, present, pending, f,
                )?;
            } else {
                self.emit_typed_array_or_object_index_read_from_locals(
                    receiver, index, pending, f,
                )?;
                self.emit_array_native_propagate(pending, f);
                output.copy_from(pending.value(), f);
            }
            return Ok(());
        }
        let done = self.open_frame(ControlFrameKind::Block, f);
        let generic = self.open_frame(ControlFrameKind::Block, f);
        self.rarely_taken(generic, f);
        self.emit_read_packed_callback_index(array, index, output, packed_edge, generic, f);
        if let Some(present) = present {
            present.set_constant(1, f);
        }
        self.emit_branch_to_target(done, f);
        self.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);
        if let Some(edge) = packed_edge {
            edge.clear(f);
        }
        if let Some(present) = present {
            self.emit_array_native_has_and_get_index(receiver, index, output, present, pending, f)?;
        } else {
            self.emit_typed_array_or_object_index_read_from_locals(receiver, index, pending, f)?;
            self.emit_array_native_propagate(pending, f);
            output.copy_from(pending.value(), f);
        }
        self.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);
        Ok(())
    }

    fn emit_read_packed_callback_index(
        &mut self,
        array: &GcLocal<ArrayObject, Nullable>,
        index: I64Local,
        output: &ValueLocals,
        packed_edge: Option<&EqRefLocal>,
        generic: crate::ControlTarget,
        f: &mut Function,
    ) {
        let s = self.runtime_schema();
        let array = s.reserve_gc_local(f).initialize(
            array.non_null_or_branch(self.local_branch_label(generic), f),
            f,
        );
        let slot = s.reserve_i32_local(f);
        index.load(f);
        f.instruction(&Instruction::I32WrapI64);
        slot.store(f);

        // Only PackedValues has a values backing. A callback can replace it,
        // delete entries, or shrink the Array, which clears the removed slots.
        // Reading the live backing and checking occupancy therefore also
        // covers length changes, including inherited properties after shrink.
        let done = self.open_frame(ControlFrameKind::Block, f);
        let other_storage = self.open_frame(ControlFrameKind::Block, f);
        let values = s.reserve_gc_local(f).initialize(
            s.field(ArrayObjectSchema::VALUES)
                .read(&array, s, f)
                .reference()
                .non_null_or_branch(self.local_branch_label(other_storage), f),
            f,
        );
        index.load(f);
        s.array_type::<PackedValueTable>().length(&values, s, f);
        f.instruction(&Instruction::I64ExtendI32U);
        f.instruction(&Instruction::I64GeU);
        self.emit_branch_if_to_target(generic, f);
        let packed = s.reserve_eqref_local(f);
        s.array_type::<PackedValueTable>()
            .read(&values, slot, s, f)
            .store_eq(&packed, f);
        packed.non_null_or_branch(self.local_branch_label(generic), f);
        self.emit_unpack_eqref_fast_into_value(&packed, output, f);
        if let Some(edge) = packed_edge {
            edge.copy_from(&packed, f);
        }
        packed.release(f);
        values.clear(f);
        self.emit_branch_to_target(done, f);
        self.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);

        // Descriptor storage has empty number and presence tables. Checking
        // the live numeric capacity also routes descriptors to generic Get.
        if let Some(edge) = packed_edge {
            edge.clear(f);
        }
        let numbers = s.reserve_gc_local(f).initialize(
            s.field(ArrayObjectSchema::NUMBERS)
                .read(&array, s, f)
                .reference(),
            f,
        );
        index.load(f);
        s.array_type::<NumberBitsI64Array>().length(&numbers, s, f);
        f.instruction(&Instruction::I64ExtendI32U);
        f.instruction(&Instruction::I64GeU);
        self.emit_branch_if_to_target(generic, f);

        let presence = s
            .field(ArrayObjectSchema::NUMBER_PRESENT)
            .read(&array, s, f);
        let word = s.reserve_i32_local(f);
        slot.load(f);
        f.instruction(&Instruction::I32Const(6));
        f.instruction(&Instruction::I32ShrU);
        word.store(f);
        let bits = s.reserve_i64_local(f);
        s.array_type::<NumberPresenceU64Array>()
            .read_top(presence.reference(), word, f)
            .store_i64(bits, f);
        bits.load(f);
        index.load(f);
        f.instruction(&Instruction::I64ShrU);
        f.instruction(&Instruction::I64Const(1));
        f.instruction(&Instruction::I64And);
        f.instruction(&Instruction::I64Eqz);
        self.emit_branch_if_to_target(generic, f);
        s.array_type::<NumberBitsI64Array>()
            .read(&numbers, slot, s, f)
            .store_i64(bits, f);
        output.set_number(bits, f);
        s.release_i64_local(bits, f);
        s.release_i32_local(word, f);
        numbers.clear(f);
        self.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);
        s.release_i32_local(slot, f);
        array.clear(f);
    }

    fn emit_array_callback_result_write(
        &mut self,
        fresh: &GcLocal<ArrayObject, Nullable>,
        target: &ValueLocals,
        source_length: I64Local,
        index: I64Local,
        value: &ValueLocals,
        append: bool,
        packed_edge: Option<&EqRefLocal>,
        f: &mut Function,
    ) -> Result<(), EmitError> {
        let s = self.runtime_schema();
        if self.is_pruned_for_size() {
            let pending = s.reserve_completion(f);
            let key = self.emit_array_native_index_key(index, f)?;
            self.emit_create_data_property_or_throw(target, &key, value, &pending, f)?;
            key.clear(f);
            self.emit_array_native_propagate(&pending, f);
            pending.clear(f);
            if append {
                self.emit_increment_local(index, 1, f);
            }
            return Ok(());
        }
        let written = self.open_frame(ControlFrameKind::Block, f);
        let generic = self.open_frame(ControlFrameKind::Block, f);
        let array = s.reserve_gc_local(f).initialize(
            fresh.non_null_or_branch(self.local_branch_label(generic), f),
            f,
        );
        // A first definition at zero starts with empty packed storage. Size it
        // once for a small input and choose its representation from the first
        // result. A filter that never matches allocates no element storage.
        index.load(f);
        f.instruction(&Instruction::I64Eqz);
        source_length.load(f);
        f.instruction(&Instruction::I64Const(64));
        f.instruction(&Instruction::I64LeU);
        f.instruction(&Instruction::I32And);
        self.open_frame(ControlFrameKind::If, f);
        self.emit_array_from_reserve_packed(target, source_length, value, f);
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);
        self.emit_fresh_callback_result_write(&array, index, value, packed_edge, f)?;
        if append {
            self.emit_increment_local(index, 1, f);
            s.field(ArrayObjectSchema::LENGTH)
                .write(&array, GcOperand::i64_local(index), s, f);
        }
        array.clear(f);
        self.emit_branch_to_target(written, f);
        self.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);

        let pending = s.reserve_completion(f);
        let key = self.emit_array_native_index_key(index, f)?;
        self.emit_create_data_property_or_throw(target, &key, value, &pending, f)?;
        key.clear(f);
        self.emit_array_native_propagate(&pending, f);
        pending.clear(f);
        if append {
            self.emit_increment_local(index, 1, f);
        }
        self.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);
        Ok(())
    }

    fn emit_fresh_callback_result_write(
        &mut self,
        target: &GcLocal<ArrayObject>,
        index: I64Local,
        value: &ValueLocals,
        packed_edge: Option<&EqRefLocal>,
        f: &mut Function,
    ) -> Result<(), EmitError> {
        let done = self.open_frame(ControlFrameKind::Block, f);
        let grow_or_fill = self.open_frame(ControlFrameKind::Block, f);
        self.rarely_taken(grow_or_fill, f);
        let s = self.runtime_schema();
        s.array_storage_mode_is(target, ArrayIndexedStorageMode::PackedNumbers, f);
        self.open_frame(ControlFrameKind::If, f);
        self.emit_fresh_callback_number_append(target, index, value, grow_or_fill, f);
        f.instruction(&Instruction::Else);
        if let Some(edge) = packed_edge {
            edge.is_null(f);
            f.instruction(&Instruction::I32Eqz);
            self.open_frame(ControlFrameKind::If, f);
            self.emit_reuse_packed_filter_value(target, index, edge, grow_or_fill, f);
            self.emit_branch_to_target(done, f);
            self.pop_control(ControlFrameKind::If);
            f.instruction(&Instruction::End);
        }
        self.emit_dense_packed_value_append_or_branch(target, index, value, grow_or_fill, f);
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);
        self.emit_branch_to_target(done, f);
        self.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);
        // Map can preserve holes. Filter can outgrow its initial backing.
        self.emit_array_indexed_publish_default_data(target, index, value, f)?;
        self.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);
        Ok(())
    }

    /// A private filter result is dense. An immutable slot captured before
    /// calling the predicate keeps the element even if the source changes.
    fn emit_reuse_packed_filter_value(
        &mut self,
        target: &GcLocal<ArrayObject>,
        index: I64Local,
        packed: &EqRefLocal,
        grow: crate::ControlTarget,
        f: &mut Function,
    ) {
        let s = self.runtime_schema();
        s.array_storage_mode_is(target, ArrayIndexedStorageMode::PackedValues, f);
        f.instruction(&Instruction::I32Eqz);
        self.emit_branch_if_to_target(grow, f);
        let table = s.array_type::<PackedValueTable>();
        let values = s.reserve_gc_local(f).initialize(
            s.field(ArrayObjectSchema::VALUES)
                .read(target, s, f)
                .reference()
                .require_non_null(f),
            f,
        );
        let slot = s.reserve_i32_local(f);
        index.load(f);
        f.instruction(&Instruction::I32WrapI64);
        slot.store(f);
        slot.load(f);
        table.length(&values, s, f);
        f.instruction(&Instruction::I32GeU);
        self.emit_branch_if_to_target(grow, f);
        table.write(&values, slot, GcOperand::eq_reference(packed), s, f);
        values.clear(f);
        s.release_i32_local(slot, f);
        let count = s.reserve_i64_local(f);
        index.load(f);
        f.instruction(&Instruction::I64Const(1));
        f.instruction(&Instruction::I64Add);
        count.store(f);
        s.field(ArrayObjectSchema::COUNT)
            .write(target, GcOperand::i64_local(count), s, f);
        s.release_i64_local(count, f);
    }

    /// Private result, numeric mode. A gap from a skipped map index or
    /// growth/promotion goes to the general packed store.
    fn emit_fresh_callback_number_append(
        &mut self,
        target: &GcLocal<ArrayObject>,
        index: I64Local,
        value: &ValueLocals,
        fallback: crate::ControlTarget,
        f: &mut Function,
    ) {
        let s = self.runtime_schema();
        index.load(f);
        s.field(ArrayObjectSchema::COUNT).read(target, s, f);
        f.instruction(&Instruction::I64Ne);
        self.emit_branch_if_to_target(fallback, f);
        value.tag().load(f);
        f.instruction(&Instruction::I32Const(WasmRuntimeValueTag::Number.tag()));
        f.instruction(&Instruction::I32Ne);
        self.emit_branch_if_to_target(fallback, f);
        let numbers = s.reserve_gc_local(f).initialize(
            s.field(ArrayObjectSchema::NUMBERS)
                .read(target, s, f)
                .reference(),
            f,
        );
        let slot = s.reserve_i32_local(f);
        index.load(f);
        f.instruction(&Instruction::I32WrapI64);
        slot.store(f);
        slot.load(f);
        s.array_type::<NumberBitsI64Array>().length(&numbers, s, f);
        f.instruction(&Instruction::I32GeU);
        self.emit_branch_if_to_target(fallback, f);
        s.array_type::<NumberBitsI64Array>().write(
            &numbers,
            slot,
            GcOperand::i64_local(value.scalar()),
            s,
            f,
        );
        let presence = s.reserve_gc_local(f).initialize(
            s.field(ArrayObjectSchema::NUMBER_PRESENT)
                .read(target, s, f)
                .reference(),
            f,
        );
        let word = s.reserve_i32_local(f);
        slot.load(f);
        f.instruction(&Instruction::I32Const(6));
        f.instruction(&Instruction::I32ShrU);
        word.store(f);
        let bits = s.reserve_i64_local(f);
        let bitmap = s.array_type::<NumberPresenceU64Array>();
        bitmap.read(&presence, word, s, f);
        f.instruction(&Instruction::I64Const(1));
        index.load(f);
        f.instruction(&Instruction::I64Shl);
        f.instruction(&Instruction::I64Or);
        bits.store(f);
        bitmap.write(&presence, word, GcOperand::i64_local(bits), s, f);
        index.load(f);
        f.instruction(&Instruction::I64Const(1));
        f.instruction(&Instruction::I64Add);
        bits.store(f);
        s.field(ArrayObjectSchema::COUNT)
            .write(target, GcOperand::i64_local(bits), s, f);
        s.release_i64_local(bits, f);
        s.release_i32_local(word, f);
        s.release_i32_local(slot, f);
        presence.clear(f);
        numbers.clear(f);
    }
}
