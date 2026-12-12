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
            let output = s.reserve_eqref_local(&mut f);
            match GuardedBuiltinCall1::$builtin {
                GuardedBuiltinCall1::JsonStringify => self
                    .emit_guarded_json_call::<WideLocalArgumentsCallable>(
                        StandardBuiltinId::JsonStringify,
                        &p.callee,
                        &p.this_value,
                        &p.first,
                        &p.caller_execution_realm,
                        &output,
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
                        &output,
                        miss,
                        &mut f,
                    )?,
                GuardedBuiltinCall1::StringCoerce => self.emit_guarded_string_coercion(
                    &p.callee,
                    &p.first,
                    &p.caller_execution_realm,
                    &output,
                    miss,
                    &mut f,
                )?,
            }
            output.load(&mut f);
            output.release(&mut f);
            f.instruction(&Instruction::Return);
            self.pop_control(ControlFrameKind::Block);
            f.instruction(&Instruction::End);
            f.rarely_reached();
            s.return_call_eq_helper(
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
            self.emit_standard_builtin_eq_or_branch(&p.callee, StandardBuiltinId::$builtin, miss, &mut f);
            let answer = s.reserve_i32_local(&mut f);
            self.$kernel($(&p.$arg,)+ answer, miss, &mut f)?;
            answer.load(&mut f);
            s.release_i32_local(answer, &mut f);
            f.instruction(&Instruction::If(BlockType::Result(ValType::Ref(
                wasm_encoder::RefType::EQREF,
            ))));
            let _ = s.packed_true(&mut f);
            f.instruction(&Instruction::Else);
            let _ = s.packed_false(&mut f);
            f.instruction(&Instruction::End);
            f.instruction(&Instruction::Return);
            self.pop_control(ControlFrameKind::Block);
            f.instruction(&Instruction::End);
            f.rarely_reached();
            s.return_call_eq_helper(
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
    /// Packed `EqRefLocal` counterpart of `emit_standard_builtin_or_branch`.
    pub(super) fn emit_standard_builtin_eq_or_branch(
        &self,
        value: &EqRefLocal,
        builtin: StandardBuiltinId,
        miss: ControlTarget,
        function: &mut Function,
    ) {
        let schema = self.runtime_schema();
        let callable = schema.reserve_non_null_gc_local(function).initialize(
            value.sealed_reference_or_branch::<FunctionObject>(
                schema,
                self.local_branch_label(miss),
                function,
            ),
            function,
        );
        let code = schema.reserve_non_null_gc_local(function).initialize(
            schema
                .field(FunctionObjectSchema::CODE)
                .read(&callable, schema, function)
                .reference(),
            function,
        );
        callable.clear(function);
        schema
            .field(ExecutableCodeSchema::KIND)
            .read(&code, schema, function);
        function.instruction(&Instruction::I32Const(
            ExecutableCodeKind::StandardBuiltin.encode(),
        ));
        function.instruction(&Instruction::I32Ne);
        self.emit_branch_if_to_target(miss, function);
        schema
            .field(ExecutableCodeSchema::STANDARD_BUILTIN)
            .read(&code, schema, function);
        function.instruction(&Instruction::I32Const(builtin.encode()));
        function.instruction(&Instruction::I32Ne);
        self.emit_branch_if_to_target(miss, function);
        code.clear(function);
    }

    /// Packed `EqRefLocal` counterpart of `emit_realm_standard_builtin_callable_or_branch`.
    pub(super) fn emit_realm_standard_builtin_callable_eq_or_branch(
        &self,
        value: &EqRefLocal,
        builtin: StandardBuiltinId,
        realm: &GcLocal<RealmRecord>,
        miss: ControlTarget,
        function: &mut Function,
    ) -> GcLocal<FunctionObject> {
        let schema = self.runtime_schema();
        let callable = schema.reserve_non_null_gc_local(function).initialize(
            value.sealed_reference_or_branch::<FunctionObject>(
                schema,
                self.local_branch_label(miss),
                function,
            ),
            function,
        );
        let code = schema.reserve_non_null_gc_local(function).initialize(
            schema
                .field(FunctionObjectSchema::CODE)
                .read(&callable, schema, function)
                .reference(),
            function,
        );
        schema
            .field(ExecutableCodeSchema::KIND)
            .read(&code, schema, function);
        function.instruction(&Instruction::I32Const(
            ExecutableCodeKind::StandardBuiltin.encode(),
        ));
        function.instruction(&Instruction::I32Ne);
        self.emit_branch_if_to_target(miss, function);
        schema
            .field(ExecutableCodeSchema::STANDARD_BUILTIN)
            .read(&code, schema, function);
        function.instruction(&Instruction::I32Const(builtin.encode()));
        function.instruction(&Instruction::I32Ne);
        self.emit_branch_if_to_target(miss, function);
        code.clear(function);
        let context = schema
            .field(FunctionObjectSchema::CONTEXT)
            .read(&callable, schema, function)
            .reference();
        schema
            .field(FunctionContextSchema::REALM)
            .read_top(context, function);
        let _ = realm.load(schema, function);
        function.instruction(&Instruction::RefEq);
        function.instruction(&Instruction::I32Eqz);
        self.emit_branch_if_to_target(miss, function);
        callable
    }

    /// Packed `EqRefLocal` counterpart of `emit_realm_standard_builtin_or_branch`.
    pub(super) fn emit_realm_standard_builtin_eq_or_branch(
        &self,
        value: &EqRefLocal,
        builtin: StandardBuiltinId,
        realm: &GcLocal<RealmRecord>,
        miss: ControlTarget,
        function: &mut Function,
    ) {
        let callable = self.emit_realm_standard_builtin_callable_eq_or_branch(
            value, builtin, realm, miss, function,
        );
        callable.clear(function);
    }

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
        object: &EqRefLocal,
        key: &EqRefLocal,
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

    fn emit_guarded_is_finite(
        &mut self,
        value: &EqRefLocal,
        answer: I32Local,
        _: ControlTarget,
        f: &mut Function,
    ) -> Result<(), EmitError> {
        let s = self.runtime_schema();
        answer.set_constant(0, f);
        let done = self.open_frame(ControlFrameKind::Block, f);
        // Every i31ref is a finite signed 31-bit integer.
        value.load(f);
        f.instruction(&Instruction::RefTestNonNull(
            wasm_encoder::HeapType::Abstract {
                shared: false,
                ty: wasm_encoder::AbstractHeapType::I31,
            },
        ));
        self.open_frame(ControlFrameKind::If, f);
        answer.set_constant(1, f);
        self.emit_branch_to_target(done, f);
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);
        let boxed = value.cast_or_branch::<BoxedNumber>(s, self.local_branch_label(done), f);
        s.field(BoxedNumberSchema::BITS).read_top(boxed, f);
        f.instruction(&Instruction::F64ReinterpretI64);
        f.instruction(&Instruction::F64Abs);
        f.instruction(&Instruction::F64Const(Ieee64::from(f64::INFINITY)));
        f.instruction(&Instruction::F64Lt);
        answer.store(f);
        self.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);
        Ok(())
    }

    fn emit_guarded_is_integer(
        &mut self,
        value: &EqRefLocal,
        answer: I32Local,
        _: ControlTarget,
        f: &mut Function,
    ) -> Result<(), EmitError> {
        let s = self.runtime_schema();
        answer.set_constant(0, f);
        let done = self.open_frame(ControlFrameKind::Block, f);
        // Every i31ref is a finite signed 31-bit integer.
        value.load(f);
        f.instruction(&Instruction::RefTestNonNull(
            wasm_encoder::HeapType::Abstract {
                shared: false,
                ty: wasm_encoder::AbstractHeapType::I31,
            },
        ));
        self.open_frame(ControlFrameKind::If, f);
        answer.set_constant(1, f);
        self.emit_branch_to_target(done, f);
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);
        let boxed = value.cast_or_branch::<BoxedNumber>(s, self.local_branch_label(done), f);
        let num = s.reserve_f64_local(f);
        s.field(BoxedNumberSchema::BITS).read_top(boxed, f);
        f.instruction(&Instruction::F64ReinterpretI64);
        num.store(f);
        num.load(f);
        f.instruction(&Instruction::F64Abs);
        f.instruction(&Instruction::F64Const(Ieee64::from(f64::INFINITY)));
        f.instruction(&Instruction::F64Lt);
        num.load(f);
        f.instruction(&Instruction::F64Trunc);
        num.load(f);
        f.instruction(&Instruction::F64Eq);
        f.instruction(&Instruction::I32And);
        answer.store(f);
        s.release_f64_local(num, f);
        self.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);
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
        callee: &EqRefLocal,
        receiver: &EqRefLocal,
        first: &EqRefLocal,
        realm: &GcLocal<RealmRecord>,
        output: &EqRefLocal,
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
            self.emit_realm_standard_builtin_callable_eq_or_branch(callee, builtin, realm, miss, f);
        match builtin {
            StandardBuiltinId::JsonStringify => {
                let done = self.open_frame(ControlFrameKind::Block, f);
                // The pruned command already carries the same compact fast path
                // in the builtin entry. Keep the inline copy only when the
                // full runtime can amortize it across programs.
                if self.runtime_bootstrap_plan.full_standard_globals {
                    let general = self.open_frame(ControlFrameKind::Block, f);
                    let obj = s.reserve_non_null_gc_local(f).initialize(
                        first.sealed_reference_or_branch::<OrdinaryObject>(
                            s,
                            self.local_branch_label(general),
                            f,
                        ),
                        f,
                    );
                    let first_val = s.reserve_value_local(f);
                    first_val.set_reference(&obj, s, f);
                    obj.clear(f);
                    let fast_val = s.reserve_value_local(f);
                    self.emit_json_stringify_compact_fast_or_branch(
                        &first_val, &fast_val, general, f,
                    )?;
                    output.copy_from(fast_val.reference(), f);
                    fast_val.clear(f);
                    first_val.clear(f);
                    self.emit_branch_to_target(done, f);
                    self.pop_control(ControlFrameKind::Block);
                    f.instruction(&Instruction::End);
                }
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
                    &callable,
                    receiver,
                    &[first],
                    realm,
                    self.current_program(),
                )
                .call_planned_eq(&entry, s, output, f);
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
                // never invokes user JS or mutates current_realm: tail-call directly
                // without active_source_function bookkeeping.
                first.test_reference::<StringValue>(s, f);
                self.open_frame(ControlFrameKind::If, f);
                LocalArgumentCallInputs::<R>::call(
                    &callable,
                    receiver,
                    &[first],
                    realm,
                    self.current_program(),
                )
                .return_call_planned(&entry, s, f);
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
                    &callable,
                    receiver,
                    &[first],
                    realm,
                    self.current_program(),
                )
                .call_planned_eq(&entry, s, output, f);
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
        callee: &EqRefLocal,
        first: &EqRefLocal,
        realm: &GcLocal<RealmRecord>,
        output: &EqRefLocal,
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
        callee.load(f);
        f.instruction(&Instruction::RefEq);
        f.instruction(&Instruction::I32Eqz);
        self.emit_branch_if_to_target(miss, f);

        let done = self.open_frame(ControlFrameKind::Block, f);
        first.test_reference::<StringValue>(s, f);
        self.open_frame(ControlFrameKind::If, f);
        output.copy_from(first, f);
        self.emit_branch_to_target(done, f);
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);

        let not_number = self.open_frame(ControlFrameKind::Block, f);
        let bits = s.reserve_i64_local(f);
        self.emit_unpack_eqref_number_bits_or_branch(
            first,
            bits,
            self.local_branch_label(not_number),
            f,
        );
        // NumberToString already caches exact small-integer spellings, including both zeros.
        let decimal = s
            .reserve_gc_local(f)
            .initialize(self.emit_number_to_string_payload(bits, f)?, f);
        output.set_reference(&decimal, s, f);
        decimal.clear(f);
        s.release_i64_local(bits, f);
        self.emit_branch_to_target(done, f);
        self.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);

        first.test_reference::<SymbolValue>(s, f);
        self.open_frame(ControlFrameKind::If, f);
        let symbol = s
            .reserve_gc_local(f)
            .initialize(first.cast_reference::<SymbolValue>(s, f), f);
        let text = s
            .reserve_gc_local(f)
            .initialize(self.emit_symbol_descriptive_string(&symbol, f)?, f);
        output.set_reference(&text, s, f);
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
