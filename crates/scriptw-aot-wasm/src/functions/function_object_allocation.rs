//! Completed defining captures are installed before a callable is published.

use super::*;
use crate::gc_types::{
    BuiltinClosureCapture, Environment, ExecutableCode, FunctionContext, FunctionContextSchema,
    FunctionObject, FunctionProgramOwner, GcLocal, GcOperand, GcStackReference, NonNullable,
    Nullable, PrivateElementTable, PrivateEnvironment, RealmRecord, StoredValue, StringValue,
    TemplateSource, ValueArray, ValueLocals,
};
use crate::operations::PropertyKeyLocals;

mod constructor_allocation;
mod metadata_publication;

/// This is consumed by the actual allocation producer. Captures cannot be
/// installed after another operation has obtained the FunctionObject.
pub(super) struct FunctionAllocationInputs<'a> {
    pub(super) program: FunctionProgramOwner<'a>,
    pub(super) realm: &'a GcLocal<RealmRecord>,
    pub(super) lexical_environment: &'a GcLocal<Environment, Nullable>,
    pub(super) private_environment: &'a GcLocal<PrivateEnvironment, Nullable>,
    pub(super) home_object: &'a ValueLocals,
    pub(super) field_keys: &'a GcLocal<ValueArray, Nullable>,
    pub(super) instance_private_methods: &'a GcLocal<PrivateElementTable, Nullable>,
    pub(super) template_source: &'a GcLocal<TemplateSource, Nullable>,
    pub(super) builtin_capture: &'a GcLocal<BuiltinClosureCapture, Nullable>,
    pub(super) internal_prototype: &'a ValueLocals,
    pub(super) typed_array_element_kind: Option<TypedArrayElementKind>,
}

impl FunctionBuilder<'_> {
    /// The checked eager-accessor domain has no caller/program captures. Its
    /// source ordinal stays unresolved until the shared tail has made Context.
    pub(crate) fn emit_validated_intrinsic_accessor_record(
        &mut self,
        plan: &crate::intrinsics::eager_accessors::AccessorPlan,
        realm: &RealmFunctionMaterializationContext,
        function: &mut Function,
    ) -> Result<GcStackReference<FunctionObject>, EmitError> {
        let schema = self.runtime_schema();
        let meta = plan.metadata();
        let prototype = schema.reserve_value_local(function);
        prototype.set_reference(realm.function_prototype(), schema, function);
        let header = schema.reserve_gc_local(function).initialize(
            self.emit_alloc_native_function_header(meta, &prototype, function)?,
            function,
        );
        let code = schema.reserve_gc_local(function).initialize(
            meta.entry
                .emit_executable_code(meta.class_element_execution_kind, schema, function)?,
            function,
        );
        let source_ordinal = schema.reserve_i32_local(function);
        source_ordinal.set_constant(plan.source().ordinal() as i32, function);
        let callable = schema.reserve_gc_local(function).initialize(
            schema.helper_reference_on_stack(schema.call_helper(
                crate::runtime_helpers::IntrinsicAccessorAllocateArguments::new(
                    &header,
                    &code,
                    realm.realm(),
                    source_ordinal,
                ),
                self.runtime_helper_base()?,
                function,
            )),
            function,
        );
        schema.release_i32_local(source_ordinal, function);
        self.emit_publish_function_metadata(
            meta,
            realm.realm(),
            &callable,
            FunctionPrototypeMaterialization::Automatic,
            function,
        )?;
        code.clear(function);
        header.clear(function);
        prototype.clear(function);
        let result = callable.load(schema, function);
        callable.clear(function);
        Ok(result)
    }

    pub(super) fn emit_ordinary_function_entry_tail_call(
        &mut self,
        entry: &crate::function_entry::RuntimeOrdinaryBodyEntry,
        this_value: &ValueLocals,
        arguments: &GcLocal<ValueArray>,
        result: &crate::gc_types::CompletionLocals,
        function: &mut Function,
    ) -> Result<(), EmitError> {
        use crate::gc_types::{ExecutableCodeSchema, FunctionObjectSchema, FunctionProtocolCode};
        let schema = self.runtime_schema();
        let callable = entry.function_object();
        let context = schema.reserve_gc_local(function).initialize(
            schema
                .struct_type::<FunctionObject>()
                .field(FunctionObjectSchema::CONTEXT)
                .read(callable, schema, function)
                .reference(),
            function,
        );
        let realm = schema.reserve_gc_local(function).initialize(
            schema
                .struct_type::<FunctionContext>()
                .field(FunctionContextSchema::REALM)
                .read(&context, schema, function)
                .reference(),
            function,
        );
        let caller_realm = self.load_current_realm(function);
        self.replace_current_realm(&realm, function);
        let code = schema.reserve_gc_local(function).initialize(
            schema
                .struct_type::<FunctionObject>()
                .field(FunctionObjectSchema::CODE)
                .read(callable, schema, function)
                .reference(),
            function,
        );
        let protocol = schema.reserve_i32_local(function);
        let native = schema.reserve_i32_local(function);
        let strict = schema.reserve_i32_local(function);
        schema
            .struct_type::<ExecutableCode>()
            .field(ExecutableCodeSchema::PROTOCOL)
            .read(&code, schema, function)
            .store(protocol, function);
        schema
            .struct_type::<ExecutableCode>()
            .field(ExecutableCodeSchema::KIND)
            .read(&code, schema, function)
            .store(native, function);
        native.load(function);
        function.instruction(&Instruction::I32Const(
            crate::gc_types::GcI32Constant::encode(crate::gc_types::ExecutableCodeKind::JavaScript),
        ));
        function.instruction(&Instruction::I32Ne);
        native.store(function);
        schema
            .struct_type::<FunctionObject>()
            .field(FunctionObjectSchema::STRICT)
            .read(callable, schema, function)
            .store(strict, function);
        let call_this = schema.reserve_value_local(function);
        let binding = schema.reserve_completion(function);
        call_this.copy_from(this_value, function);
        let exit = self.open_frame(ControlFrameKind::Block, function);
        protocol.load(function);
        function.instruction(&Instruction::I32Const(
            FunctionProtocolCode::ClassConstructor.encoding(),
        ));
        function.instruction(&Instruction::I32Eq);
        self.open_frame(ControlFrameKind::If, function);
        let error_prototype = schema.reserve_value_local(function);
        self.emit_load_non_array_realm_intrinsic(
            &realm,
            NonArrayRealmIntrinsicSlot::TypeErrorPrototype,
            &error_prototype,
            function,
        );
        self.emit_throw_runtime_error_with_prototype(
            NativeErrorKind::TypeError,
            RuntimeErrorMessage::CLASS_CONSTRUCTOR_CANNOT_BE_INVOKED_WITHOUT_NEW,
            &error_prototype,
            result,
            function,
        )?;
        error_prototype.clear(function);
        self.emit_branch_to_target(exit, function);
        self.pop_control(ControlFrameKind::If);
        function.instruction(&Instruction::End);
        native.load(function);
        function.instruction(&Instruction::I32Eqz);
        strict.load(function);
        function.instruction(&Instruction::I32Eqz);
        function.instruction(&Instruction::I32And);
        protocol.load(function);
        function.instruction(&Instruction::I32Const(
            FunctionProtocolCode::Arrow.encoding(),
        ));
        function.instruction(&Instruction::I32Ne);
        function.instruction(&Instruction::I32And);
        self.open_frame(ControlFrameKind::If, function);
        self.compile_nullish_tagged_i32(this_value.tag(), function)?;
        self.open_frame(ControlFrameKind::If, function);
        let global_this = schema.reserve_gc_local(function).initialize(
            schema
                .struct_type::<RealmRecord>()
                .field(crate::gc_types::RealmRecordSchema::GLOBAL_THIS)
                .read(&realm, schema, function)
                .reference()
                .require_non_null(function),
            function,
        );
        schema
            .struct_type::<StoredValue>()
            .read_into(&global_this, &call_this, schema, function);
        global_this.clear(function);
        function.instruction(&Instruction::Else);
        self.emit_value_to_object_locals(this_value, &binding, function)?;
        self.emit_bind_metadata_abrupt_exit(&binding, result, exit, function);
        call_this.copy_from(binding.value(), function);
        self.pop_control(ControlFrameKind::If);
        function.instruction(&Instruction::End);
        self.pop_control(ControlFrameKind::If);
        function.instruction(&Instruction::End);
        // The normal Call boundary owns Return normalization and Realm
        // restoration. Forward the EqRef-ABI body result without a frame.
        let call_this_eq = schema.reserve_eqref_local(function);
        self.emit_pack_value_to_eqref(&call_this, &call_this_eq, function);
        entry.emit_return_call(
            crate::function_entry::OrdinaryBodyInputs::call(
                &call_this_eq,
                crate::function_entry::EntryArguments::new(arguments),
                &caller_realm,
                self.current_program(),
            ),
            schema,
            function,
        );
        call_this_eq.release(function);
        self.pop_control(ControlFrameKind::Block);
        function.instruction(&Instruction::End);
        self.replace_current_realm(&caller_realm, function);
        binding.clear(function);
        call_this.clear(function);
        schema.release_i32_local(strict, function);
        schema.release_i32_local(native, function);
        schema.release_i32_local(protocol, function);
        code.clear(function);
        caller_realm.clear(function);
        realm.clear(function);
        context.clear(function);
        Ok(())
    }

    pub(super) fn emit_bootstrap_function_prototype_record(
        &mut self,
        meta: &WasmFunctionMeta,
        realm: &GcLocal<RealmRecord>,
        object_prototype: &ValueLocals,
        function: &mut Function,
    ) -> Result<GcStackReference<FunctionObject>, EmitError> {
        let schema = self.runtime_schema();
        let capture = schema
            .reserve_gc_local::<BuiltinClosureCapture, Nullable>(function)
            .initialize_null(schema, function);
        let result = self.emit_native_function_record(
            meta,
            realm,
            object_prototype,
            &capture,
            FunctionPrototypeMaterialization::BootstrapSupplied,
            function,
        );
        capture.clear(function);
        result
    }

    pub(super) fn emit_realm_builtin_function_record(
        &mut self,
        meta: &WasmFunctionMeta,
        context: &RealmFunctionMaterializationContext,
        prototype_materialization: FunctionPrototypeMaterialization,
        function: &mut Function,
    ) -> Result<GcStackReference<FunctionObject>, EmitError> {
        let schema = self.runtime_schema();
        let capture = schema
            .reserve_gc_local::<BuiltinClosureCapture, Nullable>(function)
            .initialize_null(schema, function);
        let result = self.emit_realm_builtin_function_record_with_capture(
            meta,
            context,
            prototype_materialization,
            &capture,
            function,
        );
        capture.clear(function);
        result
    }

    pub(super) fn emit_realm_builtin_function_record_with_capture(
        &mut self,
        meta: &WasmFunctionMeta,
        context: &RealmFunctionMaterializationContext,
        prototype_materialization: FunctionPrototypeMaterialization,
        builtin_capture: &GcLocal<BuiltinClosureCapture, Nullable>,
        function: &mut Function,
    ) -> Result<GcStackReference<FunctionObject>, EmitError> {
        if meta.standard_builtin.is_none() && meta.host_builtin.is_none() {
            return Err(EmitError::unsupported(
                "native Realm allocation requires planned native metadata",
            ));
        }
        let schema = self.runtime_schema();
        let prototype = schema.reserve_value_local(function);
        match meta.protocol().execution_kind() {
            FunctionExecutionKind::Ordinary => {
                prototype.set_reference(&context.function_prototype, schema, function)
            }
            FunctionExecutionKind::Generator => self.emit_load_non_array_realm_intrinsic(
                &context.realm,
                NonArrayRealmIntrinsicSlot::GeneratorFunctionPrototype,
                &prototype,
                function,
            ),
            FunctionExecutionKind::Async => self.emit_load_non_array_realm_intrinsic(
                &context.realm,
                NonArrayRealmIntrinsicSlot::AsyncFunctionPrototype,
                &prototype,
                function,
            ),
            FunctionExecutionKind::AsyncGenerator => self.emit_load_non_array_realm_intrinsic(
                &context.realm,
                NonArrayRealmIntrinsicSlot::AsyncGeneratorFunctionPrototype,
                &prototype,
                function,
            ),
        }
        let result = self.emit_native_function_record(
            meta,
            &context.realm,
            &prototype,
            builtin_capture,
            prototype_materialization,
            function,
        )?;
        prototype.clear(function);
        Ok(result)
    }

    pub(super) fn emit_native_function_record(
        &mut self,
        meta: &WasmFunctionMeta,
        realm: &GcLocal<RealmRecord>,
        internal_prototype: &ValueLocals,
        builtin_capture: &GcLocal<BuiltinClosureCapture, Nullable>,
        prototype_materialization: FunctionPrototypeMaterialization,
        function: &mut Function,
    ) -> Result<GcStackReference<FunctionObject>, EmitError> {
        let schema = self.runtime_schema();
        let lexical_environment = schema
            .reserve_gc_local::<Environment, Nullable>(function)
            .initialize_null(schema, function);
        let private_environment = schema
            .reserve_gc_local::<PrivateEnvironment, Nullable>(function)
            .initialize_null(schema, function);
        let home_object = schema.reserve_value_local(function);
        home_object.set_undefined(function);
        let field_keys = schema
            .reserve_gc_local::<ValueArray, Nullable>(function)
            .initialize_null(schema, function);
        let instance_private_methods = schema
            .reserve_gc_local::<PrivateElementTable, Nullable>(function)
            .initialize_null(schema, function);
        let template_source = schema
            .reserve_gc_local::<TemplateSource, Nullable>(function)
            .initialize_null(schema, function);
        let result = self.emit_complete_function_record(
            meta,
            FunctionAllocationInputs {
                program: FunctionProgramOwner::InheritCaller,
                realm,
                lexical_environment: &lexical_environment,
                private_environment: &private_environment,
                home_object: &home_object,
                field_keys: &field_keys,
                instance_private_methods: &instance_private_methods,
                template_source: &template_source,
                builtin_capture,
                internal_prototype,
                typed_array_element_kind: meta
                    .standard_builtin
                    .and_then(TypedArrayElementKind::from_constructor),
            },
            prototype_materialization,
            function,
        )?;
        template_source.clear(function);
        instance_private_methods.clear(function);
        field_keys.clear(function);
        home_object.clear(function);
        private_environment.clear(function);
        lexical_environment.clear(function);
        Ok(result)
    }

    /// Capture an ordinary source expression before allocation. Class and
    /// object methods supply their complete captures to the same producer.
    pub(super) fn emit_source_function_record(
        &mut self,
        meta: &WasmFunctionMeta,
        realm: &GcLocal<RealmRecord>,
        template_source: &GcLocal<TemplateSource, Nullable>,
        prototype_materialization: FunctionPrototypeMaterialization,
        function: &mut Function,
    ) -> Result<GcStackReference<FunctionObject>, EmitError> {
        let schema = self.runtime_schema();
        let is_source = meta.standard_builtin.is_none() && meta.host_builtin.is_none();
        // Simple source functions without class, private, home-object or named-
        // self captures share the generalized R allocator across all simple
        // protocols; P still owns executable references and literal operands.
        if self.uses_heap
            && is_source
            && matches!(
                meta.protocol(),
                FunctionProtocolIr::OrdinaryCallAndConstruct
                    | FunctionProtocolIr::OrdinaryCallOnly
                    | FunctionProtocolIr::Arrow
                    | FunctionProtocolIr::Generator
                    | FunctionProtocolIr::Async
                    | FunctionProtocolIr::AsyncArrow
                    | FunctionProtocolIr::AsyncGenerator
            )
            && !meta.is_named_expression
            && !meta.captures_private_environment
            && !meta.has_home_object_execution_context()
            && meta.class_instance_element_plan.is_none()
            && meta.class_heritage_kind == ClassHeritageKind::None
            && !meta.is_derived_constructor
            && !meta.is_synthetic_default_derived_constructor
            && !meta.uses_super
            && !meta.this_before_super
            && meta.length_name_configurable
            && matches!(
                prototype_materialization,
                FunctionPrototypeMaterialization::Automatic
            )
        {
            let index = self.strings.pooled_string_index(&meta.to_string_value)?;
            if let crate::data::PooledLiteralDomain::Program(literal) =
                self.strings.pooled_string_domain(index)?
            {
                let code = schema.reserve_gc_local(function).initialize(
                    self.emit_function_executable_code(meta, function)?,
                    function,
                );
                let name = schema.reserve_gc_local(function).initialize(
                    self.emit_interned_string_reference(meta.runtime_name(), function)?,
                    function,
                );
                let length = schema.reserve_i64_local(function);
                length.set_constant((meta.length as f64).to_bits() as i64, function);
                let result = schema.helper_reference_on_stack(schema.call_helper(
                    crate::runtime_helpers::MainFunctionAllocateArguments::new(
                        &code,
                        realm,
                        self.current_environment(),
                        template_source,
                        crate::gc_types::GcIndex::Literal(literal),
                        crate::gc_types::GcIndex::Constant(u32::from(meta.strict)),
                        &name,
                        length,
                        self.current_program(),
                    ),
                    self.runtime_helper_base()?,
                    function,
                ));
                schema.release_i64_local(length, function);
                name.clear(function);
                code.clear(function);
                return Ok(result);
            }
        }
        let defining_program = is_source.then(|| self.capture_current_program(function));
        let lexical_environment = if is_source {
            schema
                .reserve_gc_local::<Environment, Nullable>(function)
                .initialize(self.current_environment().load(schema, function), function)
        } else {
            schema
                .reserve_gc_local::<Environment, Nullable>(function)
                .initialize_null(schema, function)
        };
        let private_environment = if is_source && meta.captures_private_environment {
            schema
                .reserve_gc_local::<PrivateEnvironment, Nullable>(function)
                .initialize(
                    self.current_private_environment().load(schema, function),
                    function,
                )
        } else {
            schema
                .reserve_gc_local::<PrivateEnvironment, Nullable>(function)
                .initialize_null(schema, function)
        };
        let home_object = schema.reserve_value_local(function);
        home_object.set_undefined(function);
        let field_keys = schema
            .reserve_gc_local::<ValueArray, Nullable>(function)
            .initialize_null(schema, function);
        let instance_private_methods = schema
            .reserve_gc_local::<PrivateElementTable, Nullable>(function)
            .initialize_null(schema, function);
        let builtin_capture = schema
            .reserve_gc_local::<BuiltinClosureCapture, Nullable>(function)
            .initialize_null(schema, function);
        let internal_prototype = schema.reserve_value_local(function);
        let slot = match meta.protocol().execution_kind() {
            FunctionExecutionKind::Ordinary => NonArrayRealmIntrinsicSlot::FunctionPrototype,
            FunctionExecutionKind::Generator => {
                NonArrayRealmIntrinsicSlot::GeneratorFunctionPrototype
            }
            FunctionExecutionKind::Async => NonArrayRealmIntrinsicSlot::AsyncFunctionPrototype,
            FunctionExecutionKind::AsyncGenerator => {
                NonArrayRealmIntrinsicSlot::AsyncGeneratorFunctionPrototype
            }
        };
        self.emit_load_non_array_realm_intrinsic(realm, slot, &internal_prototype, function);
        let result = self.emit_source_function_record_from_captures(
            meta,
            FunctionAllocationInputs {
                program: match &defining_program {
                    Some(program) => FunctionProgramOwner::Defining(program),
                    None => FunctionProgramOwner::InheritCaller,
                },
                realm,
                lexical_environment: &lexical_environment,
                private_environment: &private_environment,
                home_object: &home_object,
                field_keys: &field_keys,
                instance_private_methods: &instance_private_methods,
                template_source,
                builtin_capture: &builtin_capture,
                internal_prototype: &internal_prototype,
                typed_array_element_kind: meta
                    .standard_builtin
                    .and_then(TypedArrayElementKind::from_constructor),
            },
            prototype_materialization,
            function,
        )?;
        internal_prototype.clear(function);
        builtin_capture.clear(function);
        instance_private_methods.clear(function);
        field_keys.clear(function);
        home_object.clear(function);
        private_environment.clear(function);
        lexical_environment.clear(function);
        if let Some(program) = defining_program {
            program.clear(function);
        }
        Ok(result)
    }

    pub(crate) fn compile_main_function_allocate_helper(&mut self) -> Result<Function, EmitError> {
        use crate::gc_types::{
            ExecutableCodeSchema, FunctionProtocolCode, GcIndex, OrdinaryObject,
        };
        use crate::runtime_helpers::{
            FunctionMetadataPublishArguments, HelperParameters, MainFunctionAllocateParameters,
            NativeFunctionAllocateArguments, RuntimeHelperId,
        };

        let mut body = self.begin_helper_body(RuntimeHelperId::MainFunctionAllocate);
        let f = &mut body;
        let p = self.helper_parameters::<MainFunctionAllocateParameters>(f);
        let s = self.runtime_schema();
        let protocol = s.reserve_i32_local(f);
        s.field(ExecutableCodeSchema::PROTOCOL)
            .read(&p.code, s, f)
            .store(protocol, f);
        let prototype = s.reserve_value_local(f);
        let create_prototype = s.reserve_i32_local(f);
        create_prototype.set_constant(0, f);
        let has_caller = s.reserve_i32_local(f);
        has_caller.set_constant(0, f);
        let constructor_back_reference = s.reserve_i32_local(f);
        constructor_back_reference.set_constant(0, f);

        protocol.load(f);
        f.instruction(&Instruction::I32Const(
            FunctionProtocolCode::Generator.encoding(),
        ));
        f.instruction(&Instruction::I32Eq);
        self.open_frame(ControlFrameKind::If, f);
        self.emit_load_non_array_realm_intrinsic(
            &p.realm,
            NonArrayRealmIntrinsicSlot::GeneratorFunctionPrototype,
            &prototype,
            f,
        );
        create_prototype.set_constant(1, f);
        f.instruction(&Instruction::Else);
        protocol.load(f);
        f.instruction(&Instruction::I32Const(
            FunctionProtocolCode::AsyncGenerator.encoding(),
        ));
        f.instruction(&Instruction::I32Eq);
        self.open_frame(ControlFrameKind::If, f);
        self.emit_load_non_array_realm_intrinsic(
            &p.realm,
            NonArrayRealmIntrinsicSlot::AsyncGeneratorFunctionPrototype,
            &prototype,
            f,
        );
        create_prototype.set_constant(1, f);
        f.instruction(&Instruction::Else);
        protocol.load(f);
        f.instruction(&Instruction::I32Const(
            FunctionProtocolCode::Async.encoding(),
        ));
        f.instruction(&Instruction::I32Eq);
        protocol.load(f);
        f.instruction(&Instruction::I32Const(
            FunctionProtocolCode::AsyncArrow.encoding(),
        ));
        f.instruction(&Instruction::I32Eq);
        f.instruction(&Instruction::I32Or);
        self.open_frame(ControlFrameKind::If, f);
        self.emit_load_non_array_realm_intrinsic(
            &p.realm,
            NonArrayRealmIntrinsicSlot::AsyncFunctionPrototype,
            &prototype,
            f,
        );
        f.instruction(&Instruction::Else);
        self.emit_load_non_array_realm_intrinsic(
            &p.realm,
            NonArrayRealmIntrinsicSlot::FunctionPrototype,
            &prototype,
            f,
        );
        protocol.load(f);
        f.instruction(&Instruction::I32Const(
            FunctionProtocolCode::OrdinaryCallAndConstruct.encoding(),
        ));
        f.instruction(&Instruction::I32Eq);
        self.open_frame(ControlFrameKind::If, f);
        create_prototype.set_constant(1, f);
        constructor_back_reference.set_constant(1, f);
        p.strict.load(f);
        f.instruction(&Instruction::I32Eqz);
        has_caller.store(f);
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);

        // Non-prototype simple functions (`Arrow`, `AsyncArrow`, `Async`,
        // `OrdinaryCallOnly`) have no legacy caller fields and configurable
        // `length`/`name`, so they share the compact metadata header directly.
        let header_slot = s
            .reserve_gc_local::<OrdinaryObject, Nullable>(f)
            .initialize_null(s, f);
        create_prototype.load(f);
        self.open_frame(ControlFrameKind::If, f);
        header_slot.replace(
            self.emit_alloc_plain_object_with_prototype(Some(&prototype), f)?
                .nullable(),
            f,
        );
        f.instruction(&Instruction::Else);
        header_slot.replace(
            s.helper_reference_on_stack(s.call_helper(
                NativeFunctionAllocateArguments::new(
                    &prototype,
                    &p.name,
                    p.length_bits,
                    GcIndex::Constant(1),
                ),
                self.runtime_helper_base()?,
                f,
            ))
            .nullable(),
            f,
        );
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);
        let header = s
            .reserve_gc_local::<OrdinaryObject, NonNullable>(f)
            .initialize(header_slot.load(s, f).require_non_null(f), f);
        header_slot.clear(f);

        let undefined = s.reserve_gc_local(f).initialize(s.stored_undefined(f), f);
        let context = s.reserve_gc_local(f).initialize(
            s.struct_type::<FunctionContext>().construct(
                (
                    GcOperand::reference(&p.realm, s),
                    GcOperand::reference(&p.env, s),
                    GcOperand::null(s),
                    GcOperand::null(s),
                    GcOperand::reference(&undefined, s),
                    GcOperand::null(s),
                    GcOperand::reference(&p.template, s),
                    GcOperand::null(s),
                    GcOperand::null(s),
                    GcOperand::nullable_reference(&p.program, s),
                    GcOperand::null_function(),
                ),
                f,
            ),
            f,
        );
        let callable = s.reserve_gc_local(f).initialize(
            s.struct_type::<FunctionObject>().construct(
                (
                    GcOperand::reference(&header, s),
                    GcOperand::reference(&p.code, s),
                    GcOperand::reference(&context, s),
                    GcOperand::null(s),
                    GcOperand::i32_local(p.source_ordinal),
                    GcOperand::reference(&undefined, s),
                    GcOperand::boolean_local(p.strict),
                    GcOperand::constant(scriptw_ir::ClassHeritageKind::None),
                    GcOperand::boolean(false),
                    GcOperand::boolean(false),
                    GcOperand::boolean(false),
                    GcOperand::boolean(false),
                    GcOperand::boolean(false),
                    GcOperand::constant(None::<TypedArrayElementKind>),
                    GcOperand::null(s),
                    GcOperand::null(s),
                ),
                f,
            ),
            f,
        );
        s.field(FunctionContextSchema::ACTIVE_FUNCTION).write(
            &context,
            GcOperand::nullable_reference(&callable, s),
            s,
            f,
        );

        create_prototype.load(f);
        self.open_frame(ControlFrameKind::If, f);
        protocol.load(f);
        f.instruction(&Instruction::I32Const(
            FunctionProtocolCode::Generator.encoding(),
        ));
        f.instruction(&Instruction::I32Eq);
        self.open_frame(ControlFrameKind::If, f);
        self.emit_load_non_array_realm_intrinsic(
            &p.realm,
            NonArrayRealmIntrinsicSlot::GeneratorPrototype,
            &prototype,
            f,
        );
        f.instruction(&Instruction::Else);
        protocol.load(f);
        f.instruction(&Instruction::I32Const(
            FunctionProtocolCode::AsyncGenerator.encoding(),
        ));
        f.instruction(&Instruction::I32Eq);
        self.open_frame(ControlFrameKind::If, f);
        self.emit_load_non_array_realm_intrinsic(
            &p.realm,
            NonArrayRealmIntrinsicSlot::AsyncGeneratorPrototype,
            &prototype,
            f,
        );
        f.instruction(&Instruction::Else);
        self.emit_load_non_array_realm_intrinsic(
            &p.realm,
            NonArrayRealmIntrinsicSlot::ObjectPrototype,
            &prototype,
            f,
        );
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);
        s.call_helper(
            FunctionMetadataPublishArguments::new(
                &callable,
                p.length_bits,
                &p.name,
                GcIndex::Constant(1),
                has_caller,
                GcIndex::Constant(1),
                constructor_back_reference,
                &prototype,
            ),
            self.runtime_helper_base()?,
            f,
        );
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);

        s.release_i32_local(constructor_back_reference, f);
        s.release_i32_local(has_caller, f);
        s.release_i32_local(create_prototype, f);
        s.release_i32_local(protocol, f);
        prototype.clear(f);
        header.clear(f);
        undefined.clear(f);
        context.clear(f);
        callable.load(s, f);
        callable.clear(f);
        p.release(f);
        f.instruction(&Instruction::End);
        Ok(self.finish_function(body))
    }

    /// The actual allocation consumes every capture. Named expressions add
    /// their self cell before publication; no immutable capture is repaired.
    pub(super) fn emit_source_function_record_from_captures(
        &mut self,
        meta: &WasmFunctionMeta,
        inputs: FunctionAllocationInputs<'_>,
        prototype_materialization: FunctionPrototypeMaterialization,
        function: &mut Function,
    ) -> Result<GcStackReference<FunctionObject>, EmitError> {
        if !meta.is_named_expression {
            return self.emit_complete_function_record(
                meta,
                inputs,
                prototype_materialization,
                function,
            );
        }
        let schema = self.runtime_schema();
        let lexical_environment = schema
            .reserve_gc_local::<Environment, Nullable>(function)
            .initialize(inputs.lexical_environment.load(schema, function), function);
        let bindings = [scriptw_ir::OwnedEnvBindingIr {
            mutability: scriptw_ir::EnvironmentBindingMutabilityIr::Immutable { strict: false },
            name: meta.name.clone(),
            slot: 0,
        }];
        let role = scriptw_ir::EvalEnvironmentRoleIr::Declarative {
            kind: scriptw_ir::EvalDeclarativeEnvironmentKindIr::Lexical,
            bindings: vec![scriptw_ir::EvalVisibleBindingIr {
                source_name: meta.name.clone(),
                slot: 0,
                mode: BindingMode::Const,
                declaration: scriptw_ir::EvalBindingDeclarationIr::NamedFunctionExpression,
            }],
        };
        let cells = self.emit_allocate_environment_cells(&bindings, function);
        let named_environment = self.emit_initialize_named_environment_header(
            &lexical_environment,
            &cells,
            Some(&role),
            function,
        )?;
        let cell = self.emit_environment_cell_local(&named_environment, 0, function);
        lexical_environment.replace(
            named_environment.load(schema, function).nullable(),
            function,
        );
        named_environment.clear(function);
        cells.clear(function);
        let callable = schema
            .reserve_gc_local::<FunctionObject, NonNullable>(function)
            .initialize(
                self.emit_complete_function_record(
                    meta,
                    FunctionAllocationInputs {
                        program: inputs.program,
                        realm: inputs.realm,
                        lexical_environment: &lexical_environment,
                        private_environment: inputs.private_environment,
                        home_object: inputs.home_object,
                        field_keys: inputs.field_keys,
                        instance_private_methods: inputs.instance_private_methods,
                        template_source: inputs.template_source,
                        builtin_capture: inputs.builtin_capture,
                        internal_prototype: inputs.internal_prototype,
                        typed_array_element_kind: inputs.typed_array_element_kind,
                    },
                    prototype_materialization,
                    function,
                )?,
                function,
            );
        let value = schema.reserve_value_local(function);
        value.set_reference(&callable, schema, function);
        self.emit_initialize_environment_cell(&cell, &value, function);
        value.clear(function);
        cell.clear(function);
        lexical_environment.clear(function);
        let result = callable.load(schema, function);
        callable.clear(function);
        Ok(result)
    }

    fn emit_function_executable_code(
        &mut self,
        meta: &WasmFunctionMeta,
        function: &mut Function,
    ) -> Result<GcStackReference<ExecutableCode>, EmitError> {
        let schema = self.runtime_schema();
        if let Some(cached_global) = self.cached_executable_code_global(meta)? {
            let slot = schema
                .reserve_gc_local::<ExecutableCode, Nullable>(function)
                .initialize(cached_global.load(schema, function), function);
            slot.load(schema, function).is_null(function);
            self.open_frame(ControlFrameKind::If, function);
            let built = schema
                .reserve_gc_local::<ExecutableCode, NonNullable>(function)
                .initialize(
                    meta.entry.emit_executable_code(
                        meta.class_element_execution_kind,
                        schema,
                        function,
                    )?,
                    function,
                );
            cached_global.store(built.load(schema, function), function);
            slot.replace(built.load(schema, function).nullable(), function);
            built.clear(function);
            self.pop_control(ControlFrameKind::If);
            function.instruction(&Instruction::End);
            let resolved = slot.load(schema, function).require_non_null(function);
            slot.clear(function);
            Ok(resolved)
        } else {
            meta.entry
                .emit_executable_code(meta.class_element_execution_kind, schema, function)
        }
    }

    pub(super) fn emit_complete_function_record(
        &mut self,
        meta: &WasmFunctionMeta,
        inputs: FunctionAllocationInputs<'_>,
        prototype_materialization: FunctionPrototypeMaterialization,
        function: &mut Function,
    ) -> Result<GcStackReference<FunctionObject>, EmitError> {
        let schema = self.runtime_schema();
        let executable_kind = meta.entry.executable_kind()?;
        let program_operand = inputs.program.capture_operand(executable_kind, schema)?;
        let compact_arrow_metadata = executable_kind
            == crate::gc_types::ExecutableCodeKind::JavaScript
            && matches!(
                meta.protocol(),
                FunctionProtocolIr::Arrow | FunctionProtocolIr::AsyncArrow
            )
            && meta.length_name_configurable;
        let object = schema.reserve_gc_local(function).initialize(
            match executable_kind {
                crate::gc_types::ExecutableCodeKind::JavaScript if compact_arrow_metadata => {
                    // The compact metadata allocator only builds the ordinary
                    // header with the final descriptors and supplied prototype.
                    self.emit_alloc_native_function_header(
                        meta,
                        inputs.internal_prototype,
                        function,
                    )?
                }
                crate::gc_types::ExecutableCodeKind::JavaScript => self
                    .emit_alloc_plain_object_with_prototype(
                        Some(inputs.internal_prototype),
                        function,
                    )?,
                crate::gc_types::ExecutableCodeKind::StandardBuiltin
                | crate::gc_types::ExecutableCodeKind::HostBuiltin => {
                    if meta.standard_builtin == Some(StandardBuiltinId::FunctionPrototype) {
                        let layout =
                            crate::intrinsics::IntrinsicPropertyLayoutId::FunctionPrototype;
                        layout.validate_native_metadata(meta)?;
                        self.emit_alloc_intrinsic_layout_header(
                            inputs.internal_prototype,
                            layout,
                            inputs.realm,
                            function,
                        )?
                    } else {
                        self.emit_alloc_native_function_header(
                            meta,
                            inputs.internal_prototype,
                            function,
                        )?
                    }
                }
            },
            function,
        );
        let code = schema
            .reserve_gc_local::<ExecutableCode, NonNullable>(function)
            .initialize(
                self.emit_function_executable_code(meta, function)?,
                function,
            );
        let stored_home = schema.reserve_gc_local(function).initialize(
            match executable_kind {
                crate::gc_types::ExecutableCodeKind::JavaScript
                    if !matches!(
                        meta.protocol(),
                        FunctionProtocolIr::Arrow | FunctionProtocolIr::AsyncArrow
                    ) =>
                {
                    schema
                        .struct_type::<StoredValue>()
                        .from_value(inputs.home_object, function)
                }
                // Native entries and arrow functions have no ECMAScript
                // [[HomeObject]]: reuse the shared undefined snapshot.
                crate::gc_types::ExecutableCodeKind::JavaScript
                | crate::gc_types::ExecutableCodeKind::StandardBuiltin
                | crate::gc_types::ExecutableCodeKind::HostBuiltin => {
                    schema.stored_undefined(function)
                }
            },
            function,
        );
        let initializer = self.emit_instance_elements_initializer_capture(meta, function)?;
        let context = schema.reserve_gc_local(function).initialize(
            schema.struct_type::<FunctionContext>().construct(
                (
                    GcOperand::reference(inputs.realm, schema),
                    GcOperand::reference(inputs.lexical_environment, schema),
                    GcOperand::reference(inputs.private_environment, schema),
                    GcOperand::null(schema),
                    GcOperand::reference(&stored_home, schema),
                    GcOperand::reference(inputs.field_keys, schema),
                    GcOperand::reference(inputs.template_source, schema),
                    GcOperand::reference(inputs.builtin_capture, schema),
                    GcOperand::reference(inputs.instance_private_methods, schema),
                    program_operand,
                    GcOperand::nullable_function_reference(&initializer),
                ),
                function,
            ),
            function,
        );
        initializer.clear(function);
        // A source function's text that is one of its defining P's literals
        // stays that literal's ordinal until toString first asks for it. The
        // defining P is this frame's current P, which owns the ordinal.
        let lazy_source_text = match executable_kind {
            crate::gc_types::ExecutableCodeKind::JavaScript if self.uses_heap => {
                let index = self.strings.pooled_string_index(&meta.to_string_value)?;
                match self.strings.pooled_string_domain(index)? {
                    crate::data::PooledLiteralDomain::Program(literal) => Some(literal),
                    crate::data::PooledLiteralDomain::Runtime(_) => None,
                }
            }
            crate::gc_types::ExecutableCodeKind::JavaScript
            | crate::gc_types::ExecutableCodeKind::StandardBuiltin
            | crate::gc_types::ExecutableCodeKind::HostBuiltin => None,
        };
        let source_text = schema
            .reserve_gc_local::<StringValue, Nullable>(function)
            .initialize_null(schema, function);
        if lazy_source_text.is_none() {
            source_text.replace(
                self.emit_interned_string_reference(&meta.to_string_value, function)?
                    .nullable(),
                function,
            );
        }
        // Publication replaces this field's edge when it creates a prototype;
        // the immutable undefined snapshot never acquires object identity.
        let stored_public_prototype = schema
            .reserve_gc_local(function)
            .initialize(schema.stored_undefined(function), function);
        let callable = schema.reserve_gc_local(function).initialize(
            schema.struct_type::<FunctionObject>().construct(
                (
                    GcOperand::reference(&object, schema),
                    GcOperand::reference(&code, schema),
                    GcOperand::reference(&context, schema),
                    GcOperand::reference(&source_text, schema),
                    match lazy_source_text {
                        Some(literal) => GcOperand::program_literal_index(literal),
                        None => GcOperand::i32(-1),
                    },
                    GcOperand::reference(&stored_public_prototype, schema),
                    GcOperand::boolean(meta.strict),
                    GcOperand::constant(meta.class_heritage_kind),
                    GcOperand::boolean(meta.is_derived_constructor),
                    GcOperand::boolean(meta.is_synthetic_default_derived_constructor),
                    GcOperand::boolean(meta.uses_super),
                    GcOperand::boolean(meta.this_before_super),
                    GcOperand::boolean(meta.host_builtin == Some(HostBuiltinId::HTMLDDA)),
                    GcOperand::constant(inputs.typed_array_element_kind),
                    GcOperand::null(schema),
                    GcOperand::null(schema),
                ),
                function,
            ),
            function,
        );
        // This is the sole allocation cycle: all other context fields are
        // immutable, and no source operation can observe the unclosed record.
        schema
            .struct_type::<FunctionContext>()
            .field(FunctionContextSchema::ACTIVE_FUNCTION)
            .write(
                &context,
                GcOperand::nullable_reference(&callable, schema),
                schema,
                function,
            );

        if !compact_arrow_metadata {
            self.emit_publish_function_metadata(
                meta,
                inputs.realm,
                &callable,
                prototype_materialization,
                function,
            )?;
        }
        stored_public_prototype.clear(function);
        source_text.clear(function);
        stored_home.clear(function);
        context.clear(function);
        code.clear(function);
        object.clear(function);
        let published = callable.load(schema, function);
        callable.clear(function);
        Ok(published)
    }

    pub(crate) fn emit_function_string_key(
        &mut self,
        name: &str,
        function: &mut Function,
    ) -> Result<PropertyKeyLocals, EmitError> {
        let schema = self.runtime_schema();
        let string = schema
            .reserve_gc_local::<StringValue, NonNullable>(function)
            .initialize(
                self.emit_interned_string_reference(name, function)?,
                function,
            );
        let key = PropertyKeyLocals::from_string(schema, &string, function);
        string.clear(function);
        Ok(key)
    }
}
