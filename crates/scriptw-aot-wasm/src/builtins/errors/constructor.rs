use super::*;

/// Only the complete result of GetPrototypeFromConstructor can allocate an
/// Error header. The original semantic prototype retains its actual GC kind.
#[must_use]
pub(super) struct ErrorConstructorPrototypeLocals(ValueLocals);

/// An unpublished Error header. Publication installs the NativeErrorObject
/// brand once, after constructor-specific own properties have been prepared.
#[must_use]
pub(super) struct PreparedNativeErrorInstance(GcLocal<OrdinaryObject>, GcLocal<StringValue>);

impl PreparedNativeErrorInstance {
    pub(super) fn header(&self) -> &GcLocal<OrdinaryObject> {
        &self.0
    }

    pub(super) fn publish(
        self,
        builder: &FunctionBuilder<'_>,
        result: &CompletionLocals,
        function: &mut Function,
    ) {
        let schema = builder.runtime_schema();
        let error = schema.reserve_gc_local(function).initialize(
            schema.struct_type::<NativeErrorObject>().construct(
                (
                    GcOperand::reference(&self.0, schema),
                    GcOperand::reference(&self.1, schema),
                ),
                function,
            ),
            function,
        );
        result.value().set_reference(&error, schema, function);
        result.set_kind(CompletionKind::Normal, function);
        function.instruction(&Instruction::I32Const(0));
        result.target().store(function);
        error.clear(function);
        self.0.clear(function);
        self.1.clear(function);
    }
}

impl ErrorConstructorPrototypeLocals {
    pub(super) fn value(&self) -> &ValueLocals {
        &self.0
    }
    pub(super) fn clear(self, function: &mut Function) {
        self.0.clear(function);
    }
}

impl FunctionBuilder<'_> {
    pub(super) fn emit_error_message_constructor(
        &mut self,
        kind: ErrorMessageConstructorKind,
        result: &CompletionLocals,
        function: &mut Function,
    ) -> Result<(), EmitError> {
        let schema = self.runtime_schema();
        let argument = schema.reserve_value_local(function);
        let options = schema.reserve_value_local(function);
        let constructor = schema.reserve_value_local(function);
        self.emit_builtin_arg_to_value(0, &argument, function);
        self.emit_builtin_arg_to_value(
            ErrorCauseOptionsArgument::MessageError.index(),
            &options,
            function,
        );
        let base = self.runtime_helper_base;
        let entry = self
            .body_entry_locals()
            .expect("native Error constructor owns its callable entry");
        entry.copy_new_target_into_value(&constructor, schema, base, function);
        constructor.tag().load(function);
        function.instruction(&Instruction::I32Const(
            WasmRuntimeValueTag::Undefined as i32,
        ));
        function.instruction(&Instruction::I32Eq);
        self.open_frame(ControlFrameKind::If, function);
        constructor.set_reference(
            self.body_entry_locals()
                .and_then(|entry| entry.function_object())
                .expect("native Error Call owns the active constructor"),
            schema,
            function,
        );
        self.pop_control(ControlFrameKind::If);
        function.instruction(&Instruction::End);
        let stack_name = schema.reserve_gc_local(function).initialize(
            self.emit_interned_string_reference(kind.native_error_kind().as_str(), function)?,
            function,
        );
        let realm = self.emit_execution_realm(function);
        schema
            .call_helper(
                crate::runtime_helpers::NativeErrorMessageConstructArguments::new(
                    &constructor,
                    &argument,
                    &options,
                    crate::gc_types::GcIndex::Constant(kind.prototype_slot().gc_index()),
                    &stack_name,
                    &realm,
                    self.current_environment(),
                    self.current_program(),
                ),
                self.runtime_helper_base()?,
                function,
            )
            .store(result, function);
        realm.clear(function);
        stack_name.clear(function);
        constructor.clear(function);
        options.clear(function);
        argument.clear(function);
        Ok(())
    }

    pub(crate) fn compile_native_error_message_construct_helper(
        &mut self,
    ) -> Result<Function, EmitError> {
        use crate::functions::FunctionRealmRevokedRoute;
        use crate::runtime_helpers::{
            HelperParameters, NativeErrorMessageConstructParameters, RuntimeHelperId,
        };
        let mut function = self.begin_helper_body(RuntimeHelperId::NativeErrorMessageConstruct);
        let parameters =
            self.helper_parameters::<NativeErrorMessageConstructParameters>(&mut function);
        let schema = self.runtime_schema();
        self.completion().initialize(&mut function);
        let output = schema.reserve_completion(&mut function);
        output.initialize(&mut function);
        let exit = self.open_frame(ControlFrameKind::Block, &mut function);
        self.throw_handler_stack.push(exit);

        let pending = schema.reserve_completion(&mut function);
        let key = self.emit_error_property_key("prototype", &mut function)?;
        self.emit_object_read_with_throw_routing(
            &parameters.constructor,
            &parameters.constructor,
            &key,
            &pending,
            AccessorThrowRouting::LeaveInCompletion,
            &mut function,
        )?;
        key.clear(&mut function);
        self.completion().copy_from(&pending, &mut function);
        self.emit_propagate_current_throw_if_needed(&mut function);
        let prototype = schema.reserve_value_local(&mut function);
        prototype.copy_from(pending.value(), &mut function);
        self.emit_is_heap_object_like_tag_i32(prototype.tag(), &mut function);
        function.instruction(&Instruction::I32Eqz);
        self.open_frame(ControlFrameKind::If, &mut function);
        let realm_done = self.open_frame(ControlFrameKind::Block, &mut function);
        pending.initialize(&mut function);
        let realm_result = self.emit_get_function_realm(&parameters.constructor, &mut function);
        let realm = self.emit_route_function_realm_result(
            realm_result,
            FunctionRealmRevokedRoute::ThrowTypeErrorAndBranch {
                result: &pending,
                target: realm_done,
            },
            &mut function,
        )?;
        self.emit_load_error_realm_intrinsic_dynamic(
            realm.realm(),
            parameters.prototype_slot,
            &prototype,
            &mut function,
        );
        self.release_resolved_function_realm_local(realm, &mut function);
        self.pop_control(ControlFrameKind::Block);
        function.instruction(&Instruction::End);
        self.completion().copy_from(&pending, &mut function);
        self.emit_propagate_current_throw_if_needed(&mut function);
        self.pop_control(ControlFrameKind::If);
        function.instruction(&Instruction::End);
        pending.clear(&mut function);

        let header = schema.reserve_gc_local(&mut function).initialize(
            self.emit_alloc_plain_object_with_prototype(Some(&prototype), &mut function)?,
            &mut function,
        );
        let stack = schema.reserve_gc_local(&mut function).initialize(
            parameters.stack_name.load(schema, &mut function),
            &mut function,
        );
        let instance = PreparedNativeErrorInstance(header, stack);
        let message = self.emit_install_optional_error_message(
            instance.header(),
            &parameters.message,
            &mut function,
        )?;
        self.emit_install_error_cause_from_value(
            instance.header(),
            &parameters.options,
            &mut function,
        )?;
        self.emit_capture_error_stack_from_message(&instance, &message, &mut function)?;
        message.clear(&mut function);
        instance.publish(self, &output, &mut function);
        prototype.clear(&mut function);
        self.completion().copy_from(&output, &mut function);

        self.throw_handler_stack.pop();
        self.pop_control(ControlFrameKind::Block);
        function.instruction(&Instruction::End);
        output.clear(&mut function);
        self.completion().emit(&mut function);
        self.clear_helper_execution_realm(&mut function);
        parameters.release(&mut function);
        function.instruction(&Instruction::End);
        Ok(self.finish_function(function))
    }

    pub(super) fn emit_error_constructor_prototype(
        &mut self,
        intrinsic: OrdinaryDefaultPrototype,
        function: &mut Function,
    ) -> Result<ErrorConstructorPrototypeLocals, EmitError> {
        let schema = self.runtime_schema();
        let constructor = schema.reserve_value_local(function);
        let base = self.runtime_helper_base;
        let entry = self
            .body_entry_locals()
            .expect("native Error constructor owns its callable entry");
        entry.copy_new_target_into_value(&constructor, schema, base, function);
        constructor.tag().load(function);
        function.instruction(&Instruction::I32Const(
            WasmRuntimeValueTag::Undefined as i32,
        ));
        function.instruction(&Instruction::I32Eq);
        self.open_frame(ControlFrameKind::If, function);
        constructor.set_reference(
            self.body_entry_locals()
                .and_then(|entry| entry.function_object())
                .expect("native Error Call owns the active constructor"),
            schema,
            function,
        );
        self.pop_control(ControlFrameKind::If);
        function.instruction(&Instruction::End);
        let pending = schema.reserve_completion(function);
        self.emit_get_prototype_from_constructor(&constructor, intrinsic, &pending, function)?;
        self.completion().copy_from(&pending, function);
        self.emit_propagate_current_throw_if_needed(function);
        let prototype = schema.reserve_value_local(function);
        prototype.copy_from(pending.value(), function);
        pending.clear(function);
        constructor.clear(function);
        Ok(ErrorConstructorPrototypeLocals(prototype))
    }

    pub(super) fn emit_prepare_native_error_instance(
        &mut self,
        prototype: &ValueLocals,
        kind: NativeErrorKind,
        function: &mut Function,
    ) -> Result<PreparedNativeErrorInstance, EmitError> {
        let schema = self.runtime_schema();
        let header = schema.reserve_gc_local(function).initialize(
            self.emit_alloc_plain_object_with_prototype(Some(prototype), function)?,
            function,
        );
        let stack = schema.reserve_gc_local(function).initialize(
            self.emit_interned_string_reference(kind.as_str(), function)?,
            function,
        );
        Ok(PreparedNativeErrorInstance(header, stack))
    }

    /// Undefined omits the own message. All other values are converted once,
    /// before cause access and before constructor-specific trailing work.
    pub(super) fn emit_install_optional_error_message(
        &mut self,
        header: &GcLocal<OrdinaryObject>,
        argument: &ValueLocals,
        function: &mut Function,
    ) -> Result<GcLocal<StringValue>, EmitError> {
        let schema = self.runtime_schema();
        let message = schema
            .reserve_gc_local(function)
            .initialize(self.emit_interned_string_reference("", function)?, function);
        argument.tag().load(function);
        function.instruction(&Instruction::I32Const(
            WasmRuntimeValueTag::Undefined as i32,
        ));
        function.instruction(&Instruction::I32Ne);
        self.open_frame(ControlFrameKind::If, function);
        let pending = schema.reserve_completion(function);
        self.emit_value_to_string_payload(argument, &pending, function)?;
        self.completion().copy_from(&pending, function);
        self.emit_propagate_current_throw_if_needed(function);
        message.replace(
            pending
                .value()
                .cast_reference::<StringValue>(schema, function),
            function,
        );
        self.emit_append_error_data(header, "message", pending.value(), function)?;
        pending.clear(function);
        self.pop_control(ControlFrameKind::If);
        function.instruction(&Instruction::End);
        Ok(message)
    }

    /// The implementation-defined stack is the native name plus the already
    /// converted message. It performs no observable name/message Gets.
    pub(super) fn emit_capture_error_stack_from_message(
        &mut self,
        instance: &PreparedNativeErrorInstance,
        message: &GcLocal<StringValue>,
        function: &mut Function,
    ) -> Result<(), EmitError> {
        let schema = self.runtime_schema();
        let empty = schema
            .reserve_gc_local(function)
            .initialize(self.emit_interned_string_reference("", function)?, function);
        self.emit_string_payload_equality_i32(message, &empty, function);
        function.instruction(&Instruction::I32Eqz);
        self.open_frame(ControlFrameKind::If, function);
        let separator = schema.reserve_gc_local(function).initialize(
            self.emit_interned_string_reference(": ", function)?,
            function,
        );
        let prefix = schema.reserve_gc_local(function).initialize(
            self.emit_concat_gc_strings(&instance.1, &separator, function),
            function,
        );
        let joined = schema.reserve_gc_local(function).initialize(
            self.emit_concat_gc_strings(&prefix, message, function),
            function,
        );
        instance.1.replace(joined.load(schema, function), function);
        joined.clear(function);
        prefix.clear(function);
        separator.clear(function);
        self.pop_control(ControlFrameKind::If);
        function.instruction(&Instruction::End);
        empty.clear(function);
        Ok(())
    }
}
