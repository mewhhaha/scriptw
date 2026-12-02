//! Single-argument continuing calls carry their already-evaluated operands into R.
use super::*;
use crate::function_entry::{LocalArgumentCallInputs, LocalArgumentsCallableRole};
use crate::gc_types::*;
use crate::intrinsics::IntrinsicPropertyLayoutId;
use crate::runtime_helpers::{
    HelperParameters, JsonParseGuarded1Parameters, JsonStringifyGuarded1Parameters,
    LocalCall1Arguments, StringCoerceGuarded1Parameters,
};

pub(super) enum GuardedBuiltinCall1 {
    JsonStringify,
    JsonParse,
    StringCoerce,
}

macro_rules! guarded_builtin_helper {
    ($method:ident, $params:ident, $builtin:ident) => {
        pub(crate) fn $method(&mut self) -> Result<Function, EmitError> {
            let s = self.runtime_schema();
            let mut f = self.begin_helper_body($params::ID);
            let p = self.helper_parameters::<$params>(&mut f);
            let miss = self.open_frame(ControlFrameKind::Block, &mut f);
            let result = s.reserve_completion(&mut f);
            p.callee.tag().load(&mut f);
            f.instruction(&Instruction::I32Const(WasmRuntimeValueTag::Function.tag()));
            f.instruction(&Instruction::I32Ne);
            self.emit_branch_if_to_target(miss, &mut f);
            match GuardedBuiltinCall1::$builtin {
                GuardedBuiltinCall1::JsonStringify => self
                    .emit_guarded_json_call::<WideLocalArgumentsCallable>(
                        StandardBuiltinId::JsonStringify,
                        "stringify",
                        &p.callee,
                        &p.this_value,
                        &p.first,
                        &p.caller_execution_realm,
                        &result,
                        miss,
                        &mut f,
                    )?,
                GuardedBuiltinCall1::JsonParse => self
                    .emit_guarded_json_call::<LocalArgumentsCallable>(
                        StandardBuiltinId::JsonParse,
                        "parse",
                        &p.callee,
                        &p.this_value,
                        &p.first,
                        &p.caller_execution_realm,
                        &result,
                        miss,
                        &mut f,
                    )?,
                GuardedBuiltinCall1::StringCoerce => self.emit_guarded_string_coercion(
                    &p.callee,
                    &p.first,
                    &p.caller_execution_realm,
                    &result,
                    miss,
                    &mut f,
                )?,
            }
            result.emit(&mut f);
            result.clear(&mut f);
            f.instruction(&Instruction::Return);
            self.pop_control(ControlFrameKind::Block);
            f.instruction(&Instruction::End);
            s.return_call_helper(
                LocalCall1Arguments::new(
                    &p.callee,
                    &p.this_value,
                    &p.first,
                    &p.caller_execution_realm,
                    &p.caller_environment,
                    self.current_program(),
                ),
                self.runtime_helper_base()?,
                &mut f,
            );
            self.clear_helper_execution_realm(&mut f);
            p.release(&mut f);
            f.instruction(&Instruction::End);
            Ok(self.finish_function(f))
        }
    };
}

impl FunctionBuilder<'_> {
    guarded_builtin_helper!(
        compile_json_stringify_guarded1_helper,
        JsonStringifyGuarded1Parameters,
        JsonStringify
    );
    guarded_builtin_helper!(
        compile_json_parse_guarded1_helper,
        JsonParseGuarded1Parameters,
        JsonParse
    );
    guarded_builtin_helper!(
        compile_string_coerce_guarded1_helper,
        StringCoerceGuarded1Parameters,
        StringCoerce
    );

    #[allow(clippy::too_many_arguments)]
    fn emit_guarded_json_call<R: LocalArgumentsCallableRole>(
        &mut self,
        builtin: StandardBuiltinId,
        name: &str,
        callee: &ValueLocals,
        receiver: &ValueLocals,
        first: &ValueLocals,
        realm: &GcLocal<RealmRecord>,
        result: &CompletionLocals,
        miss: ControlTarget,
        f: &mut Function,
    ) -> Result<(), EmitError> {
        let Some((property, entry)) = self
            .strings
            .intrinsic_named_data_property(IntrinsicPropertyLayoutId::Json, name)
            .zip(
                self.functions
                    .get(&builtin.function_id())
                    .and_then(|meta| meta.entry.local_arguments()),
            )
        else {
            // A pruned runtime can omit the native entry or the complete JSON layout.
            self.emit_branch_to_target(miss, f);
            return Ok(());
        };
        let entry = entry.clone();
        let s = self.runtime_schema();
        let label = self.local_branch_label(miss);
        let namespace = s.reserve_value_local(f);
        self.emit_try_load_ready_non_array_realm_intrinsic_or_branch(
            realm,
            NonArrayRealmIntrinsicSlot::JsonObject,
            &namespace,
            miss,
            f,
        );
        let object = s.reserve_gc_local(f).initialize(
            namespace.sealed_reference_or_branch::<OrdinaryObject>(s, label, f),
            f,
        );
        namespace.clear(f);
        let base = s.reserve_gc_local(f).initialize(
            s.field(OrdinaryObjectSchema::PROPERTIES)
                .read(&object, s, f)
                .reference(),
            f,
        );
        object.clear(f);
        // Mutations convert complete recipe rows to ordinary storage. Only the original
        // immutable layout's resolved identity group can witness the intrinsic here.
        let storage = s.reserve_gc_local(f).initialize(
            base.sealed_subtype_or_branch::<IntrinsicPropertyStorage>(s, label, f),
            f,
        );
        base.clear(f);
        s.field(IntrinsicPropertyStorageSchema::ADDRESS)
            .read(&storage, s, f);
        f.instruction(&Instruction::I32Const(property.span().address() as i32));
        f.instruction(&Instruction::I32Ne);
        self.emit_branch_if_to_target(miss, f);
        let cache = s.reserve_gc_local(f).initialize(
            s.field(IntrinsicPropertyStorageSchema::CACHE)
                .read(&storage, s, f)
                .reference(),
            f,
        );
        storage.clear(f);
        let groups = s
            .reserve_gc_local(f)
            .initialize(cache.non_null_or_branch(label, f), f);
        cache.clear(f);
        let value = s.reserve_gc_local(f).initialize(
            s.array_type::<IntrinsicPropertyValueCache>()
                .read(&groups, GcIndex::Constant(property.group().index()), s, f)
                .reference(),
            f,
        );
        groups.clear(f);
        let stored = s.reserve_gc_local(f).initialize(
            value.sealed_subtype_or_branch::<StoredValue>(s, label, f),
            f,
        );
        value.clear(f);
        s.field(StoredValueSchema::REFERENCE).read(&stored, s, f);
        stored.clear(f);
        callee.reference().load(f);
        f.instruction(&Instruction::RefEq);
        f.instruction(&Instruction::I32Eqz);
        self.emit_branch_if_to_target(miss, f);
        let callable = s
            .reserve_gc_local(f)
            .initialize(callee.cast_reference::<FunctionObject>(s, f), f);
        // JS invoked by ToString, Get, or toJSON observes an opaque native caller.
        let previous = s
            .reserve_gc_local(f)
            .initialize(s.load_active_source_function(f), f);
        s.replace_active_source_function(&callable, f);
        result.store_call(
            LocalArgumentCallInputs::<R>::call(receiver, &[first], realm, self.current_program())
                .emit_planned_call(&callable, &entry, s, f),
            f,
        );
        s.replace_active_source_function(&previous, f);
        self.replace_current_realm(realm, f);
        previous.clear(f);
        callable.clear(f);
        Ok(())
    }

    fn emit_guarded_string_coercion(
        &mut self,
        callee: &ValueLocals,
        first: &ValueLocals,
        realm: &GcLocal<RealmRecord>,
        result: &CompletionLocals,
        miss: ControlTarget,
        f: &mut Function,
    ) -> Result<(), EmitError> {
        let s = self.runtime_schema();
        let intrinsic = s.reserve_value_local(f);
        self.emit_try_load_ready_non_array_realm_intrinsic_or_branch(
            realm,
            NonArrayRealmIntrinsicSlot::StringConstructor,
            &intrinsic,
            miss,
            f,
        );
        intrinsic.reference().load(f);
        intrinsic.clear(f);
        callee.reference().load(f);
        f.instruction(&Instruction::RefEq);
        f.instruction(&Instruction::I32Eqz);
        self.emit_branch_if_to_target(miss, f);

        let done = self.open_frame(ControlFrameKind::Block, f);
        first.tag().load(f);
        f.instruction(&Instruction::I32Const(WasmRuntimeValueTag::String.tag()));
        f.instruction(&Instruction::I32Eq);
        self.open_frame(ControlFrameKind::If, f);
        result.set_normal(first, f);
        self.emit_branch_to_target(done, f);
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);

        first.tag().load(f);
        f.instruction(&Instruction::I32Const(WasmRuntimeValueTag::Number.tag()));
        f.instruction(&Instruction::I32Eq);
        self.open_frame(ControlFrameKind::If, f);
        // NumberToString already caches exact small-integer spellings, including both zeros.
        let decimal = s
            .reserve_gc_local(f)
            .initialize(self.emit_number_to_string_payload(first.scalar(), f)?, f);
        result.value().set_reference(&decimal, s, f);
        result.set_normal(result.value(), f);
        decimal.clear(f);
        self.emit_branch_to_target(done, f);
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);

        first.tag().load(f);
        f.instruction(&Instruction::I32Const(WasmRuntimeValueTag::Symbol.tag()));
        f.instruction(&Instruction::I32Eq);
        self.open_frame(ControlFrameKind::If, f);
        let symbol = s
            .reserve_gc_local(f)
            .initialize(first.cast_reference::<SymbolValue>(s, f), f);
        let text = s
            .reserve_gc_local(f)
            .initialize(self.emit_symbol_descriptive_string(&symbol, f)?, f);
        result.value().set_reference(&text, s, f);
        result.set_normal(result.value(), f);
        text.clear(f);
        symbol.clear(f);
        self.emit_branch_to_target(done, f);
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);

        // A general String conversion can enter user code. Dispatch the saved intrinsic
        // normally so its defining environment, program and opaque caller are installed.
        self.emit_branch_to_target(miss, f);
        self.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);
        Ok(())
    }
}
