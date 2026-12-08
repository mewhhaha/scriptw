//! Public FromPropertyDescriptor materialization over private [[GetOwnProperty]].
use super::*;
use crate::gc_types::{
    CompletionLocals, GcLocal, PropertyDescriptor, PropertyDescriptorSchema, StoredValue,
    ValueLocals,
};
use crate::objects::{
    DescriptorFlag, DescriptorObjectFields, DescriptorObjectPrototype, PropertyKeyLocals,
};

impl FunctionBuilder<'_> {
    pub(in crate::builtins) fn compile_object_get_own_property_descriptor_builtin(
        &mut self,
        function: &mut Function,
    ) -> Result<(), EmitError> {
        let schema = self.runtime_schema();
        let input_eq = schema.reserve_eqref_local(function);
        let key_eq = schema.reserve_eqref_local(function);
        self.emit_builtin_arg_to_packed_eq(0, &input_eq, function);
        self.emit_builtin_arg_to_packed_eq(1, &key_eq, function);

        // Zero-unpack fast path for `Object.getOwnPropertyDescriptor(packedArray, smiIndex)`:
        // checks ArrayObject + non-negative i31 Smi + packed storage directly on
        // `EqRef`, constructs `{ value, writable: true, enumerable: true, configurable: true }`
        // with zero pack/unpack calls, and returns immediately when in EqRef ABI.
        if self.is_eq_return_abi() && self.source_activation.is_none() {
            let fast_miss = self.open_frame(ControlFrameKind::Block, function);
            let array = schema.reserve_non_null_gc_local(function).initialize(
                input_eq.sealed_reference_or_branch::<crate::gc_types::ArrayObject>(
                    schema,
                    self.local_branch_label(fast_miss),
                    function,
                ),
                function,
            );
            let slot = schema.reserve_i32_local(function);
            {
                let got_smi = self.open_frame(ControlFrameKind::Block, function);
                function.instruction(&Instruction::Block(BlockType::Result(ValType::Ref(
                    wasm_encoder::RefType::EQREF,
                ))));
                let not_smi = function.label_depth();
                key_eq.load(function);
                function.branch_on_cast_fail_to_label(
                    not_smi,
                    wasm_encoder::RefType::EQREF,
                    wasm_encoder::RefType {
                        nullable: false,
                        heap_type: wasm_encoder::HeapType::Abstract {
                            shared: false,
                            ty: wasm_encoder::AbstractHeapType::I31,
                        },
                    },
                );
                function.instruction(&Instruction::I31GetS);
                slot.store(function);
                self.emit_branch_to_target(got_smi, function);
                function.instruction(&Instruction::End);
                function.instruction(&Instruction::Drop);
                self.emit_branch_to_target(fast_miss, function);
                self.pop_control(ControlFrameKind::Block);
                function.instruction(&Instruction::End);
            }
            slot.load(function);
            function.instruction(&Instruction::I32Const(0));
            function.instruction(&Instruction::I32LtS);
            self.emit_branch_if_to_target(fast_miss, function);

            let storage = self.emit_array_index_storage(&array, function);
            schema.array_storage_is_packed(&storage, function);
            function.instruction(&Instruction::I32Eqz);
            self.emit_branch_if_to_target(fast_miss, function);

            let value_eq = schema.reserve_eqref_local(function);
            value_eq.clear(function);
            let present = schema.reserve_i32_local(function);
            present.set_constant(0, function);

            schema.array_storage_mode_is(
                &storage,
                crate::gc_types::ArrayIndexedStorageMode::PackedValues,
                function,
            );
            self.open_frame(ControlFrameKind::If, function);
            let values = schema.reserve_gc_local(function).initialize(
                schema
                    .field(crate::gc_types::ArrayObjectSchema::VALUES)
                    .read(&storage, schema, function)
                    .reference()
                    .require_non_null(function),
                function,
            );
            slot.load(function);
            schema
                .array_type::<crate::gc_types::PackedValueTable>()
                .length(&values, schema, function);
            function.instruction(&Instruction::I32LtU);
            self.open_frame(ControlFrameKind::If, function);
            schema
                .array_type::<crate::gc_types::PackedValueTable>()
                .read(&values, slot, schema, function)
                .store_eq(&value_eq, function);
            value_eq.is_null(function);
            function.instruction(&Instruction::I32Eqz);
            present.store(function);
            self.pop_control(ControlFrameKind::If);
            function.instruction(&Instruction::End);
            values.clear(function);
            function.instruction(&Instruction::Else);
            let numbers = schema.reserve_gc_local(function).initialize(
                schema
                    .field(crate::gc_types::ArrayObjectSchema::NUMBERS)
                    .read(&storage, schema, function)
                    .reference(),
                function,
            );
            let presence = schema.reserve_gc_local(function).initialize(
                schema
                    .field(crate::gc_types::ArrayObjectSchema::NUMBER_PRESENT)
                    .read(&storage, schema, function)
                    .reference(),
                function,
            );
            slot.load(function);
            schema
                .array_type::<crate::gc_types::NumberBitsI64Array>()
                .length(&numbers, schema, function);
            function.instruction(&Instruction::I32LtU);
            self.open_frame(ControlFrameKind::If, function);
            let word = schema.reserve_i32_local(function);
            slot.load(function);
            function.instruction(&Instruction::I32Const(6));
            function.instruction(&Instruction::I32ShrU);
            word.store(function);
            let bits = schema.reserve_i64_local(function);
            schema
                .array_type::<crate::gc_types::NumberPresenceU64Array>()
                .read(&presence, word, schema, function)
                .store_i64(bits, function);
            bits.load(function);
            function.instruction(&Instruction::I64Const(1));
            slot.load(function);
            function.instruction(&Instruction::I64ExtendI32U);
            function.instruction(&Instruction::I64Shl);
            function.instruction(&Instruction::I64And);
            function.instruction(&Instruction::I64Eqz);
            function.instruction(&Instruction::I32Eqz);
            self.open_frame(ControlFrameKind::If, function);
            schema
                .array_type::<crate::gc_types::NumberBitsI64Array>()
                .read(&numbers, slot, schema, function)
                .store_i64(bits, function);
            crate::gc_types::pack_number_bits_to_eqref(bits, &value_eq, schema, function);
            present.set_constant(1, function);
            self.pop_control(ControlFrameKind::If);
            function.instruction(&Instruction::End);
            schema.release_i64_local(bits, function);
            schema.release_i32_local(word, function);
            self.pop_control(ControlFrameKind::If);
            function.instruction(&Instruction::End);
            presence.clear(function);
            numbers.clear(function);
            self.pop_control(ControlFrameKind::If);
            function.instruction(&Instruction::End);

            present.load(function);
            self.open_frame(ControlFrameKind::If, function);
            let realm = self.emit_execution_realm(function);
            let prototype = schema.reserve_value_local(function);
            self.emit_load_non_array_realm_intrinsic(
                &realm,
                crate::functions::NonArrayRealmIntrinsicSlot::ObjectPrototype,
                &prototype,
                function,
            );
            let _descriptor = self.emit_alloc_compact_data_descriptor_object_packed(
                Some(&prototype),
                &value_eq,
                DescriptorFlag::Known(true),
                DescriptorFlag::Known(true),
                DescriptorFlag::Known(true),
                function,
            )?;
            prototype.clear(function);
            realm.clear(function);
            function.instruction(&Instruction::Return);
            function.instruction(&Instruction::Else);
            let _ = schema.packed_undefined(function);
            function.instruction(&Instruction::Return);
            self.pop_control(ControlFrameKind::If);
            function.instruction(&Instruction::End);

            schema.release_i32_local(present, function);
            value_eq.release(function);
            storage.clear(function);
            schema.release_i32_local(slot, function);
            array.clear(function);
            self.pop_control(ControlFrameKind::Block);
            function.instruction(&Instruction::End);
        }

        let input = schema.reserve_value_local(function);
        let key_value = schema.reserve_value_local(function);
        let pending = schema.reserve_completion(function);
        let output = schema.reserve_completion(function);
        self.emit_unpack_eqref_fast_into_value(&input_eq, &input, function);
        self.emit_unpack_eqref_fast_into_value(&key_eq, &key_value, function);
        key_eq.release(function);
        input_eq.release(function);
        let done = self.open_frame(ControlFrameKind::Block, function);
        let fallback = self.open_frame(ControlFrameKind::Block, function);
        let value = schema.reserve_value_local(function);
        let found = schema.reserve_i32_local(function);
        self.emit_packed_numeric_descriptor_value_or_branch(
            &input, &key_value, &value, found, fallback, function,
        );
        output.initialize(function);
        found.load(function);
        self.open_frame(ControlFrameKind::If, function);
        self.emit_native_descriptor_object(
            &DescriptorObjectFields {
                value: Presence::Present(&value),
                writable: Presence::Present(DescriptorFlag::Known(true)),
                get: Presence::Absent,
                set: Presence::Absent,
                enumerable: Presence::Present(DescriptorFlag::Known(true)),
                configurable: Presence::Present(DescriptorFlag::Known(true)),
            },
            &output,
            function,
        )?;
        self.pop_control(ControlFrameKind::If);
        function.instruction(&Instruction::End);
        value.clear(function);
        schema.release_i32_local(found, function);
        self.emit_branch_to_target(done, function);
        self.pop_control(ControlFrameKind::Block);
        function.instruction(&Instruction::End);

        // Direct fast path for sealed OrdinaryObjects with compact data storage
        // (inline or ArrayCompactDataStorage) and an already-String key: avoids
        // ToObject, PropertyKeyLocals, PropertyDescriptor allocation, and the
        // ObjectGetOwnProperty helper.
        let compact_fallback = self.open_frame(ControlFrameKind::Block, function);
        let value = schema.reserve_value_local(function);
        let attributes = schema.reserve_i32_local(function);
        let found = schema.reserve_i32_local(function);
        self.emit_compact_ordinary_own_data_descriptor_or_branch(
            &input,
            &key_value,
            &value,
            attributes,
            found,
            compact_fallback,
            function,
        );
        output.initialize(function);
        found.load(function);
        self.open_frame(ControlFrameKind::If, function);
        let writable = schema.reserve_i32_local(function);
        let enumerable = schema.reserve_i32_local(function);
        let configurable = schema.reserve_i32_local(function);
        for (mask, destination) in [
            (DescriptorMask::WRITABLE, writable),
            (DescriptorMask::ENUMERABLE, enumerable),
            (DescriptorMask::CONFIGURABLE, configurable),
        ] {
            attributes.load(function);
            function.instruction(&Instruction::I32Const(mask.as_i32()));
            function.instruction(&Instruction::I32And);
            destination.store(function);
        }
        self.emit_native_descriptor_object(
            &DescriptorObjectFields {
                value: Presence::Present(&value),
                writable: Presence::Present(DescriptorFlag::BooleanPayload(writable)),
                get: Presence::Absent,
                set: Presence::Absent,
                enumerable: Presence::Present(DescriptorFlag::BooleanPayload(enumerable)),
                configurable: Presence::Present(DescriptorFlag::BooleanPayload(configurable)),
            },
            &output,
            function,
        )?;
        for local in [configurable, enumerable, writable] {
            schema.release_i32_local(local, function);
        }
        self.pop_control(ControlFrameKind::If);
        function.instruction(&Instruction::End);
        schema.release_i32_local(found, function);
        schema.release_i32_local(attributes, function);
        value.clear(function);
        self.emit_branch_to_target(done, function);
        self.pop_control(ControlFrameKind::Block);
        function.instruction(&Instruction::End);

        // ToObject precedes ToPropertyKey, including the null/undefined throw.
        self.emit_value_to_object_locals(&input, &pending, function)?;
        output.copy_from(&pending, function);
        pending.kind().load(function);
        function.instruction(&Instruction::I32Const(CompletionKind::Normal.code() as i32));
        function.instruction(&Instruction::I32Eq);
        self.open_frame(ControlFrameKind::If, function);
        let key = self.emit_value_to_property_key_locals(&key_value, function)?;
        self.emit_get_own_property_descriptor_object(pending.value(), &key, &output, function)?;
        key.clear(function);
        self.pop_control(ControlFrameKind::If);
        function.instruction(&Instruction::End);
        self.pop_control(ControlFrameKind::Block);
        function.instruction(&Instruction::End);
        self.completion().copy_from(&output, function);
        output.clear(function);
        pending.clear(function);
        key_value.clear(function);
        input.clear(function);
        Ok(())
    }

    /// Only public descriptor results materialize an observable ordinary object.
    /// Its prototype belongs to this native method's executing Realm.
    pub(in crate::builtins) fn emit_get_own_property_descriptor_object(
        &mut self,
        target: &ValueLocals,
        key: &PropertyKeyLocals,
        output: &CompletionLocals,
        function: &mut Function,
    ) -> Result<(), EmitError> {
        let schema = self.runtime_schema();
        let descriptor = self.emit_object_get_own_property(target, key, output, function)?;
        output.kind().load(function);
        function.instruction(&Instruction::I32Const(CompletionKind::Normal.code() as i32));
        function.instruction(&Instruction::I32Eq);
        self.open_frame(ControlFrameKind::If, function);
        descriptor.load(schema, function);
        function.instruction(&Instruction::RefIsNull);
        self.open_frame(ControlFrameKind::If, function);
        output.initialize(function);
        function.instruction(&Instruction::Else);
        let record = schema.reserve_gc_local(function).initialize(
            descriptor.load(schema, function).require_non_null(function),
            function,
        );
        self.emit_native_stored_descriptor_object(&record, output, function)?;
        record.clear(function);
        self.pop_control(ControlFrameKind::If);
        function.instruction(&Instruction::End);
        self.pop_control(ControlFrameKind::If);
        function.instruction(&Instruction::End);
        descriptor.clear(function);
        Ok(())
    }

    fn emit_native_descriptor_object(
        &mut self,
        fields: &DescriptorObjectFields<'_>,
        output: &CompletionLocals,
        function: &mut Function,
    ) -> Result<(), EmitError> {
        let schema = self.runtime_schema();
        let realm = self.emit_execution_realm(function);
        let prototype = schema.reserve_value_local(function);
        self.emit_load_non_array_realm_intrinsic(
            &realm,
            crate::functions::NonArrayRealmIntrinsicSlot::ObjectPrototype,
            &prototype,
            function,
        );
        let object = schema.reserve_gc_local(function).initialize(
            self.emit_from_property_descriptor(
                DescriptorObjectPrototype::ObjectPrototypeLocal(&prototype),
                fields,
                function,
            )?,
            function,
        );
        let value = schema.reserve_value_local(function);
        value.set_reference(&object, schema, function);
        output.set_normal(&value, function);
        value.clear(function);
        object.clear(function);
        prototype.clear(function);
        realm.clear(function);
        Ok(())
    }

    fn emit_native_stored_descriptor_object(
        &mut self,
        record: &GcLocal<PropertyDescriptor>,
        output: &CompletionLocals,
        function: &mut Function,
    ) -> Result<(), EmitError> {
        let schema = self.runtime_schema();
        let flags = schema.reserve_i32_local(function);
        schema
            .struct_type::<PropertyDescriptor>()
            .field(PropertyDescriptorSchema::FLAGS)
            .read(record, schema, function)
            .store(flags, function);
        let accessor = schema.reserve_i32_local(function);
        let writable = schema.reserve_i32_local(function);
        let enumerable = schema.reserve_i32_local(function);
        let configurable = schema.reserve_i32_local(function);
        for (mask, destination) in [
            (DescriptorMask::ACCESSOR, accessor),
            (DescriptorMask::WRITABLE, writable),
            (DescriptorMask::ENUMERABLE, enumerable),
            (DescriptorMask::CONFIGURABLE, configurable),
        ] {
            flags.load(function);
            function.instruction(&Instruction::I32Const(mask.as_i32()));
            function.instruction(&Instruction::I32And);
            destination.store(function);
        }
        accessor.load(function);
        self.open_frame(ControlFrameKind::If, function);
        let getter = schema.reserve_value_local(function);
        let setter = schema.reserve_value_local(function);
        for (field, destination) in [
            (PropertyDescriptorSchema::GETTER, &getter),
            (PropertyDescriptorSchema::SETTER, &setter),
        ] {
            let stored = schema.reserve_gc_local(function).initialize(
                schema
                    .struct_type::<PropertyDescriptor>()
                    .field(field)
                    .read(record, schema, function)
                    .reference(),
                function,
            );
            schema
                .struct_type::<StoredValue>()
                .read_into(&stored, destination, schema, function);
            stored.clear(function);
        }
        self.emit_native_descriptor_object(
            &DescriptorObjectFields {
                value: Presence::Absent,
                writable: Presence::Absent,
                get: Presence::Present(&getter),
                set: Presence::Present(&setter),
                enumerable: Presence::Present(DescriptorFlag::BooleanPayload(enumerable)),
                configurable: Presence::Present(DescriptorFlag::BooleanPayload(configurable)),
            },
            output,
            function,
        )?;
        setter.clear(function);
        getter.clear(function);
        function.instruction(&Instruction::Else);
        let value = schema.reserve_value_local(function);
        let property_value = schema.reserve_gc_local(function).initialize(
            schema
                .field(PropertyDescriptorSchema::VALUE)
                .read(record, schema, function)
                .reference(),
            function,
        );
        self.emit_property_value_into(&property_value, &value, function);
        property_value.clear(function);
        self.emit_native_descriptor_object(
            &DescriptorObjectFields {
                value: Presence::Present(&value),
                writable: Presence::Present(DescriptorFlag::BooleanPayload(writable)),
                get: Presence::Absent,
                set: Presence::Absent,
                enumerable: Presence::Present(DescriptorFlag::BooleanPayload(enumerable)),
                configurable: Presence::Present(DescriptorFlag::BooleanPayload(configurable)),
            },
            output,
            function,
        )?;
        value.clear(function);
        self.pop_control(ControlFrameKind::If);
        function.instruction(&Instruction::End);
        for local in [configurable, enumerable, writable, accessor] {
            schema.release_i32_local(local, function);
        }
        schema.release_i32_local(flags, function);
        Ok(())
    }
}
