//! One defining-Realm owner constructs the complete Error graph.
//! Allocation and intrinsic installation call no JavaScript or host code.

use super::*;
use crate::heap::{ErrorInitializationState, ErrorIntrinsicConstructor};
use crate::runtime_helpers::{HelperParameters, RealmEnsureErrorsParameters};

/// Only this module can authorize reads of completed Error slots while
/// Building. Ordinary consumers always cross the defining-Realm ensure boundary.
pub(crate) struct ErrorIntrinsicBuild<'a>(&'a GcLocal<RealmRecord>);

impl ErrorIntrinsicBuild<'_> {
    pub(crate) fn realm(&self) -> &GcLocal<RealmRecord> {
        self.0
    }
}

impl FunctionBuilder<'_> {
    pub(crate) fn compile_realm_ensure_errors_helper(&mut self) -> Result<Function, EmitError> {
        let mut function = self.begin_helper_body(RuntimeHelperId::RealmEnsureErrors);
        let parameters = self.helper_parameters::<RealmEnsureErrorsParameters>(&mut function);
        let schema = self.runtime_schema();
        let state = GcI32DomainLocal::new(schema, ErrorInitializationState::Dormant, &mut function);
        schema
            .field(RealmRecordSchema::ERROR_STATE)
            .read(&parameters.realm, schema, &mut function)
            .store_domain(&state, &mut function);
        state.load(&mut function);
        function.instruction(&Instruction::I32Const(
            ErrorInitializationState::Ready.word() as i32,
        ));
        function.instruction(&Instruction::I32Eq);
        self.open_frame(ControlFrameKind::If, &mut function);
        function.instruction(&Instruction::Return);
        self.pop_control(ControlFrameKind::If);
        function.instruction(&Instruction::End);

        // Reentry is a compiler invariant failure; never retry a partial graph.
        state.load(&mut function);
        function.instruction(&Instruction::I32Const(
            ErrorInitializationState::Dormant.word() as i32,
        ));
        function.instruction(&Instruction::I32Ne);
        self.open_frame(ControlFrameKind::If, &mut function);
        function.instruction(&Instruction::Unreachable);
        self.pop_control(ControlFrameKind::If);
        function.instruction(&Instruction::End);
        schema.field(RealmRecordSchema::ERROR_STATE).write(
            &parameters.realm,
            GcOperand::constant(ErrorInitializationState::Building),
            schema,
            &mut function,
        );
        self.emit_build_error_family(&ErrorIntrinsicBuild(&parameters.realm), &mut function)?;
        // The 20 canonical slots are the strong roots, even when every public
        // global was deleted or replaced before private first use.
        schema.field(RealmRecordSchema::ERROR_STATE).write(
            &parameters.realm,
            GcOperand::constant(ErrorInitializationState::Ready),
            schema,
            &mut function,
        );
        state.clear(schema, &mut function);
        parameters.release(&mut function);
        function.instruction(&Instruction::End);
        Ok(self.finish_function(function))
    }

    pub(crate) fn compile_init_native_error_intrinsic_helper(
        &mut self,
    ) -> Result<Function, EmitError> {
        use crate::runtime_helpers::{
            HelperParameters, InitNativeErrorIntrinsicParameters, RuntimeHelperId,
        };
        let mut function = self.begin_helper_body(RuntimeHelperId::InitNativeErrorIntrinsic);
        let parameters =
            self.helper_parameters::<InitNativeErrorIntrinsicParameters>(&mut function);
        let schema = self.runtime_schema();
        let prototype = self.emit_bootstrap_namespace(&parameters.parent_proto, &mut function)?;
        let name_val = schema.reserve_value_local(&mut function);
        name_val.set_reference(&parameters.name, schema, &mut function);
        self.emit_install_intrinsic_data(
            &prototype,
            IntrinsicKey::Name("name"),
            &name_val,
            true,
            false,
            true,
            &mut function,
        )?;
        name_val.clear(&mut function);
        self.emit_install_intrinsic_string(
            &prototype,
            IntrinsicKey::Name("message"),
            "",
            true,
            false,
            true,
            &mut function,
        )?;
        self.emit_store_realm_intrinsic_at_gc_index(
            &parameters.realm,
            parameters.proto_slot,
            &prototype,
            &mut function,
        );
        let constructor_value = schema.reserve_value_local(&mut function);
        constructor_value.set_reference(&parameters.constructor, schema, &mut function);
        let header = schema
            .reserve_gc_local::<OrdinaryObject, NonNullable>(&mut function)
            .initialize(
                self.emit_object_header_projection(&constructor_value, &mut function),
                &mut function,
            );
        parameters.ctor_parent.tag().load(&mut function);
        function.instruction(&Instruction::I32Const(
            WasmRuntimeValueTag::Undefined as i32,
        ));
        function.instruction(&Instruction::I32Ne);
        self.open_frame(ControlFrameKind::If, &mut function);
        let stored_parent = schema.reserve_gc_local(&mut function).initialize(
            schema.prototype_reference(&parameters.ctor_parent, &mut function),
            &mut function,
        );
        schema
            .struct_type::<OrdinaryObject>()
            .field(OrdinaryObjectSchema::PROTOTYPE)
            .write(
                &header,
                GcOperand::reference(&stored_parent, schema),
                schema,
                &mut function,
            );
        stored_parent.clear(&mut function);
        self.pop_control(ControlFrameKind::If);
        function.instruction(&Instruction::End);
        header.clear(&mut function);
        self.emit_install_intrinsic_data(
            &constructor_value,
            IntrinsicKey::Name("prototype"),
            &prototype,
            false,
            false,
            false,
            &mut function,
        )?;
        let stored_proto = schema
            .reserve_gc_local::<StoredValue, NonNullable>(&mut function)
            .initialize(
                schema
                    .struct_type::<StoredValue>()
                    .from_value(&prototype, &mut function),
                &mut function,
            );
        schema
            .struct_type::<FunctionObject>()
            .field(FunctionObjectSchema::PUBLIC_PROTOTYPE_CACHE)
            .write(
                &parameters.constructor,
                GcOperand::reference(&stored_proto, schema),
                schema,
                &mut function,
            );
        stored_proto.clear(&mut function);
        self.emit_install_intrinsic_data(
            &prototype,
            IntrinsicKey::Name("constructor"),
            &constructor_value,
            true,
            false,
            true,
            &mut function,
        )?;
        self.emit_store_realm_intrinsic_at_gc_index(
            &parameters.realm,
            parameters.ctor_slot,
            &constructor_value,
            &mut function,
        );
        self.emit_mark_intrinsic_dictionary_watched(&prototype, &mut function);
        self.emit_mark_intrinsic_dictionary_watched(&constructor_value, &mut function);
        constructor_value.clear(&mut function);
        prototype.clear(&mut function);
        parameters.release(&mut function);
        function.instruction(&Instruction::End);
        Ok(self.finish_function(function))
    }

    fn emit_build_error_family(
        &mut self,
        building: &ErrorIntrinsicBuild<'_>,
        function: &mut Function,
    ) -> Result<(), EmitError> {
        let schema = self.runtime_schema();
        let realm = building.realm();
        let context = self.emit_realm_function_materialization_context_from_realm(realm, function);
        let parent = schema.reserve_value_local(function);
        let constructor_parent = schema.reserve_value_local(function);
        self.emit_load_non_array_realm_intrinsic(
            realm,
            NonArrayRealmIntrinsicSlot::ObjectPrototype,
            &parent,
            function,
        );
        // Build Error first (inheriting Object.prototype / Function.prototype),
        // then each derived NativeError (inheriting Error.prototype / Error).
        // Each preserves own-property order: name, message, constructor, then Error methods.
        for identity in ErrorIntrinsicConstructor::NATIVE_ERRORS {
            let Some(meta) = self
                .functions
                .get(&identity.builtin().function_id())
                .cloned()
            else {
                continue;
            };
            if identity == ErrorIntrinsicConstructor::Error {
                constructor_parent.set_undefined(function);
            } else {
                self.emit_load_building_error_intrinsic(
                    building,
                    NonArrayRealmIntrinsicSlot::ErrorPrototype,
                    &parent,
                    function,
                );
                self.emit_load_building_error_intrinsic(
                    building,
                    NonArrayRealmIntrinsicSlot::ErrorConstructor,
                    &constructor_parent,
                    function,
                );
            }
            let constructor = schema
                .reserve_gc_local::<FunctionObject, NonNullable>(function)
                .initialize(
                    self.emit_realm_constructor_function_record(&meta, &context, function)?,
                    function,
                );
            let name = schema.reserve_gc_local(function).initialize(
                self.emit_interned_string_reference(identity.name(), function)?,
                function,
            );
            schema.call_helper(
                crate::runtime_helpers::InitNativeErrorIntrinsicArguments::new(
                    realm,
                    &parent,
                    &constructor_parent,
                    &constructor,
                    &name,
                    crate::gc_types::GcIndex::Constant(identity.prototype_slot().gc_index()),
                    crate::gc_types::GcIndex::Constant(identity.slot().gc_index()),
                ),
                self.runtime_helper_base()?,
                function,
            );
            name.clear(function);
            if identity == ErrorIntrinsicConstructor::Error {
                let prototype = schema.reserve_value_local(function);
                let constructor_value = schema.reserve_value_local(function);
                self.emit_load_building_error_intrinsic(
                    building,
                    NonArrayRealmIntrinsicSlot::ErrorPrototype,
                    &prototype,
                    function,
                );
                constructor_value.set_reference(&constructor, schema, function);
                let intrinsic_context = crate::intrinsics::IntrinsicInstall {
                    builtin: identity.builtin(),
                    realm: &context,
                    constructor: &constructor_value,
                    prototype: &prototype,
                };
                self.install_error_constructor_intrinsics(&intrinsic_context, function)?;
                self.emit_mark_intrinsic_dictionary_watched(&prototype, function);
                self.emit_mark_intrinsic_dictionary_watched(&constructor_value, function);
                constructor_value.clear(function);
                prototype.clear(function);
            }
            constructor.clear(function);
        }
        constructor_parent.clear(function);
        // DOMException.prototype is an ordinary layout object inheriting the
        // completed Error.prototype; its constructor inherits Function.prototype.
        if !self.is_pruned_runtime()
            || self
                .runtime_bootstrap_plan
                .should_initialize_standard_builtin(StandardBuiltinId::DOMExceptionConstructor)
        {
            self.emit_load_building_error_intrinsic(
                building,
                NonArrayRealmIntrinsicSlot::ErrorPrototype,
                &parent,
                function,
            );
            self.emit_bootstrap_plain_prototype(
                &context,
                NonArrayRealmIntrinsicSlot::DOMExceptionPrototype,
                &parent,
                function,
            )?;
            if self
                .runtime_bootstrap_plan
                .should_initialize_standard_builtin(StandardBuiltinId::DOMExceptionConstructor)
            {
                let prototype = schema.reserve_value_local(function);
                self.emit_load_building_error_intrinsic(
                    building,
                    NonArrayRealmIntrinsicSlot::DOMExceptionPrototype,
                    &prototype,
                    function,
                );
                let constructor = self.init_builtin_constructor_object_with_parent(
                    StandardBuiltinId::DOMExceptionConstructor,
                    &context,
                    &prototype,
                    None,
                    function,
                )?;
                constructor.clear(function);
                prototype.clear(function);
            }
        }
        parent.clear(function);
        self.release_realm_function_materialization_context(context, function);
        Ok(())
    }

    pub(super) fn emit_deferred_error_constructor_value(
        &mut self,
        constructor: ErrorIntrinsicConstructor,
        realm: &RealmFunctionMaterializationContext,
        function: &mut Function,
    ) -> Result<GcLocal<PropertyValue>, EmitError> {
        let builtin = constructor.builtin();
        let meta = self.functions.get(&builtin.function_id()).ok_or_else(|| {
            EmitError::unsupported("deferred Error constructor lacks planned native entry")
        })?;
        if meta.standard_builtin != Some(builtin)
            || !builtin.constructable()
            || standard_builtin_constructor_realm_slot(builtin)
                .map(NonArrayRealmIntrinsicSlot::gc_index)
                != Some(constructor.slot().gc_index())
        {
            return Err(EmitError::unsupported(
                "invalid deferred Error constructor identity",
            ));
        }
        let schema = self.runtime_schema();
        let recipe = schema.reserve_gc_local(function).initialize(
            schema.struct_type::<DeferredErrorConstructor>().construct(
                (
                    GcOperand::reference(realm.realm(), schema),
                    GcOperand::constant(constructor),
                ),
                function,
            ),
            function,
        );
        let deferred = schema
            .reserve_gc_local(function)
            .initialize(recipe.load(schema, function).upcast(), function);
        recipe.clear(function);
        Ok(deferred)
    }
}
