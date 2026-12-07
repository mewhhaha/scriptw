//! Continuing builtin calls carry their already-evaluated operands into R.
use super::*;
use crate::function_entry::{LocalArgumentCallInputs, LocalArgumentsCallableRole};
use crate::gc_types::*;
use crate::operations::PropertyKeyLocals;
use crate::runtime_helpers::{
    HelperParameters, JsonParseGuarded1Parameters, JsonStringifyGuarded1Parameters,
    LocalCall1Arguments, LocalCall2Arguments, NumberIsFiniteGuarded1Parameters,
    NumberIsIntegerGuarded1Parameters, ObjectHasOwnGuarded2Parameters,
    StringCoerceGuarded1Parameters,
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
            self.rarely_taken(miss, &mut f);
            let result = s.reserve_completion(&mut f);
            match GuardedBuiltinCall1::$builtin {
                GuardedBuiltinCall1::JsonStringify => self
                    .emit_guarded_json_call::<WideLocalArgumentsCallable>(
                        StandardBuiltinId::JsonStringify,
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
            f.rarely_reached();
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

// These predicates can answer without invoking user code. Dispatch misses with the
// saved operands so getters and argument side effects occur exactly once.
macro_rules! guarded_predicate_helper {
    ($method:ident, $params:ident, $builtin:ident, $fallback:ident,
     [$($arg:ident),+], $kernel:ident) => {
        pub(crate) fn $method(&mut self) -> Result<Function, EmitError> {
            let s = self.runtime_schema();
            let mut f = self.begin_helper_body($params::ID);
            let p = self.helper_parameters::<$params>(&mut f);
            let miss = self.open_frame(ControlFrameKind::Block, &mut f);
            self.rarely_taken(miss, &mut f);
            self.emit_standard_builtin_or_branch(&p.callee, StandardBuiltinId::$builtin, miss, &mut f);
            let answer = s.reserve_i32_local(&mut f);
            self.$kernel($(&p.$arg,)+ answer, miss, &mut f)?;
            let result = s.reserve_completion(&mut f);
            result.value().set_boolean(answer, &mut f);
            result.set_normal(result.value(), &mut f);
            result.emit(&mut f);
            result.clear(&mut f);
            s.release_i32_local(answer, &mut f);
            f.instruction(&Instruction::Return);
            self.pop_control(ControlFrameKind::Block);
            f.instruction(&Instruction::End);
            f.rarely_reached();
            s.return_call_helper(
                $fallback::new(
                    &p.callee, &p.this_value, $(&p.$arg,)+ &p.caller_execution_realm,
                    &p.caller_environment, self.current_program(),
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
    guarded_predicate_helper!(
        compile_object_has_own_guarded2_helper,
        ObjectHasOwnGuarded2Parameters,
        ObjectHasOwn,
        LocalCall2Arguments,
        [first, second],
        emit_guarded_has_own
    );
    guarded_predicate_helper!(
        compile_number_is_integer_guarded1_helper,
        NumberIsIntegerGuarded1Parameters,
        NumberIsInteger,
        LocalCall1Arguments,
        [first],
        emit_guarded_is_integer
    );
    guarded_predicate_helper!(
        compile_number_is_finite_guarded1_helper,
        NumberIsFiniteGuarded1Parameters,
        NumberIsFinite,
        LocalCall1Arguments,
        [first],
        emit_guarded_is_finite
    );

    fn emit_guarded_has_own(
        &mut self,
        object: &ValueLocals,
        key: &ValueLocals,
        answer: I32Local,
        miss: ControlTarget,
        f: &mut Function,
    ) -> Result<(), EmitError> {
        let s = self.runtime_schema();
        let label = self.local_branch_label(miss);
        let object = s.reserve_non_null_gc_local(f).initialize(
            object.sealed_reference_or_branch::<OrdinaryObject>(s, label, f),
            f,
        );
        let string = s.reserve_non_null_gc_local(f).initialize(
            key.sealed_reference_or_branch::<StringValue>(s, label, f),
            f,
        );
        let done = self.open_frame(ControlFrameKind::Block, f);

        // Fast path 1: inline-compact OrdinaryObject (0..=4 own keys,
        // INLINE_SHAPE != null). OrdinaryObject stores every own property
        // (including array-index string keys) in inline slots or PROPERTIES,
        // so a scan miss proves absence without hashing, open base checks,
        // or enumerability checks.
        let not_inline = self.open_frame(ControlFrameKind::Block, f);
        let shape = s.reserve_non_null_gc_local(f).initialize(
            s.field(OrdinaryObjectSchema::INLINE_SHAPE)
                .read(&object, s, f)
                .reference()
                .non_null_or_branch(self.local_branch_label(not_inline), f),
            f,
        );
        let slot = s.reserve_i32_local(f);
        self.emit_inline_compact_string_key_scan(&shape, &string, slot, answer, f);
        s.release_i32_local(slot, f);
        shape.clear(f);
        self.emit_branch_to_target(done, f);
        self.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);

        // Fast path 2: sealed ArrayCompactDataStorage (5..=64 own keys).
        let base = s
            .reserve_gc_local::<ObjectPropertyStorage, Nullable>(f)
            .initialize(
                s.field(OrdinaryObjectSchema::PROPERTIES)
                    .read(&object, s, f)
                    .reference(),
                f,
            );
        base.is_subtype::<ArrayCompactDataStorage>(s, f);
        self.open_frame(ControlFrameKind::If, f);
        let array = s.reserve_non_null_gc_local(f).initialize(
            base.load(s, f)
                .cast_subtype::<ArrayCompactDataStorage>(s, f),
            f,
        );
        let slot = s.reserve_i32_local(f);
        self.emit_array_compact_string_key_probe(&array, &string, slot, answer, f);
        s.release_i32_local(slot, f);
        array.clear(f);
        f.instruction(&Instruction::Else);
        // Fallback: dictionaries, intrinsics, global builtins, inline symbols.
        let key = PropertyKeyLocals::from_string(s, &string, f);
        let enumerable = s.reserve_i32_local(f);
        self.emit_ordinary_own_property_enumerability(&object, &key, answer, enumerable, f)?;
        s.release_i32_local(enumerable, f);
        key.clear(f);
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);
        base.clear(f);
        self.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);
        string.clear(f);
        object.clear(f);
        Ok(())
    }

    fn emit_number_is_finite(&self, value: &ValueLocals, f: &mut Function) {
        value.tag().load(f);
        f.instruction(&Instruction::I32Const(WasmRuntimeValueTag::Number.tag()));
        f.instruction(&Instruction::I32Eq);
        value.scalar().load(f);
        f.instruction(&Instruction::F64ReinterpretI64);
        f.instruction(&Instruction::F64Abs);
        f.instruction(&Instruction::F64Const(Ieee64::from(f64::INFINITY)));
        f.instruction(&Instruction::F64Lt);
        f.instruction(&Instruction::I32And);
    }

    fn emit_guarded_is_finite(
        &self,
        value: &ValueLocals,
        answer: I32Local,
        _: ControlTarget,
        f: &mut Function,
    ) -> Result<(), EmitError> {
        self.emit_number_is_finite(value, f);
        answer.store(f);
        Ok(())
    }

    fn emit_guarded_is_integer(
        &self,
        value: &ValueLocals,
        answer: I32Local,
        _: ControlTarget,
        f: &mut Function,
    ) -> Result<(), EmitError> {
        self.emit_number_is_finite(value, f);
        value.scalar().load(f);
        f.instruction(&Instruction::F64ReinterpretI64);
        f.instruction(&Instruction::F64Trunc);
        value.scalar().load(f);
        f.instruction(&Instruction::F64ReinterpretI64);
        f.instruction(&Instruction::F64Eq);
        f.instruction(&Instruction::I32And);
        answer.store(f);
        Ok(())
    }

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
        callee: &ValueLocals,
        receiver: &ValueLocals,
        first: &ValueLocals,
        realm: &GcLocal<RealmRecord>,
        result: &CompletionLocals,
        miss: ControlTarget,
        f: &mut Function,
    ) -> Result<(), EmitError> {
        let Some(entry) = self
            .functions
            .get(&builtin.function_id())
            .and_then(|meta| meta.entry.local_arguments())
            .cloned()
        else {
            // A pruned runtime can omit the native entry.
            self.emit_branch_to_target(miss, f);
            return Ok(());
        };
        let s = self.runtime_schema();
        let callable =
            self.emit_realm_standard_builtin_callable_or_branch(callee, builtin, realm, miss, f);
        let helper_base = self.runtime_helper_base()?;
        match builtin {
            StandardBuiltinId::JsonStringify => {
                // Fast path: flat plain compact objects (<= 6 primitive / short
                // primitive-array fields) serialize inline with zero JS calls,
                // zero `active_source_function` traffic, and no second call.
                let done = self.open_frame(ControlFrameKind::Block, f);
                let general = self.open_frame(ControlFrameKind::Block, f);
                self.emit_json_stringify_compact_fast_or_branch(first, result.value(), general, f)?;
                result.set_normal(result.value(), f);
                self.emit_branch_to_target(done, f);
                self.pop_control(ControlFrameKind::Block);
                f.instruction(&Instruction::End);
                // JS invoked by ToString, Get, or toJSON observes an opaque native caller.
                let previous = s
                    .reserve_gc_local(f)
                    .initialize(s.load_active_source_function(f), f);
                s.replace_active_source_function(&callable, f);
                f.instruction(&Instruction::Block(BlockType::Empty));
                let unwind_done = f.label_depth();
                f.instruction(&Instruction::Block(BlockType::Result(ValType::Ref(
                    wasm_encoder::RefType::EXNREF,
                ))));
                f.instruction(&Instruction::TryTable(
                    BlockType::Empty,
                    std::borrow::Cow::Borrowed(&[wasm_encoder::Catch::AllRef { label: 0 }]),
                ));
                LocalArgumentCallInputs::<R>::call(
                    receiver,
                    &[first],
                    realm,
                    self.current_program(),
                )
                .emit_planned_call_catching(&callable, &entry, result, s, helper_base, f);
                f.instruction(&Instruction::End);
                f.branch_to_label(unwind_done);
                f.instruction(&Instruction::End);
                f.rarely_reached();
                s.replace_active_source_function(&previous, f);
                self.replace_current_realm(realm, f);
                f.instruction(&Instruction::ThrowRef);
                f.instruction(&Instruction::End);
                s.replace_active_source_function(&previous, f);
                self.replace_current_realm(realm, f);
                previous.clear(f);
                self.pop_control(ControlFrameKind::Block);
                f.instruction(&Instruction::End);
            }
            StandardBuiltinId::JsonParse => {
                // With a primitive String and no reviver (1-arg call), JSON.parse
                // never invokes user JS or mutates current_realm: call directly
                // without active_source_function bookkeeping.
                first.tag().load(f);
                f.instruction(&Instruction::I32Const(WasmRuntimeValueTag::String.tag()));
                f.instruction(&Instruction::I32Eq);
                self.open_frame(ControlFrameKind::If, f);
                LocalArgumentCallInputs::<R>::call(
                    receiver,
                    &[first],
                    realm,
                    self.current_program(),
                )
                .emit_planned_call_catching(&callable, &entry, result, s, helper_base, f);
                f.instruction(&Instruction::Else);
                f.rarely_reached();
                // Non-String input: ToString may invoke user JS.
                let previous = s
                    .reserve_gc_local(f)
                    .initialize(s.load_active_source_function(f), f);
                s.replace_active_source_function(&callable, f);
                f.instruction(&Instruction::Block(BlockType::Empty));
                let unwind_done = f.label_depth();
                f.instruction(&Instruction::Block(BlockType::Result(ValType::Ref(
                    wasm_encoder::RefType::EXNREF,
                ))));
                f.instruction(&Instruction::TryTable(
                    BlockType::Empty,
                    std::borrow::Cow::Borrowed(&[wasm_encoder::Catch::AllRef { label: 0 }]),
                ));
                LocalArgumentCallInputs::<R>::call(
                    receiver,
                    &[first],
                    realm,
                    self.current_program(),
                )
                .emit_planned_call_catching(&callable, &entry, result, s, helper_base, f);
                f.instruction(&Instruction::End);
                f.branch_to_label(unwind_done);
                f.instruction(&Instruction::End);
                f.rarely_reached();
                s.replace_active_source_function(&previous, f);
                self.replace_current_realm(realm, f);
                f.instruction(&Instruction::ThrowRef);
                f.instruction(&Instruction::End);
                s.replace_active_source_function(&previous, f);
                self.replace_current_realm(realm, f);
                previous.clear(f);
                self.pop_control(ControlFrameKind::If);
                f.instruction(&Instruction::End);
            }
            _ => unreachable!("emit_guarded_json_call handles only JsonStringify and JsonParse"),
        }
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
        callee.tag().load(f);
        f.instruction(&Instruction::I32Const(WasmRuntimeValueTag::Function.tag()));
        f.instruction(&Instruction::I32Ne);
        self.emit_branch_if_to_target(miss, f);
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
