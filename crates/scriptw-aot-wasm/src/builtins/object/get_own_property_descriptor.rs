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
        let input = schema.reserve_value_local(function);
        let key_value = schema.reserve_value_local(function);
        let pending = schema.reserve_completion(function);
        let output = schema.reserve_completion(function);
        self.emit_builtin_arg_to_value(0, &input, function);
        self.emit_builtin_arg_to_value(1, &key_value, function);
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
