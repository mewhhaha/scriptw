//! The actual callable's published typed entry is the guard, including across P.
//! A planned source target's code identity proves its entry without reading it.
use super::bound_function_allocation::BoundFastCallKind;
use super::*;
use crate::function_entry::{
    LocalArgumentCallInputs, LocalArgumentsArity, LocalArgumentsCallableRole,
    PlannedLocalArgumentsEntry,
};
use crate::gc_types::{
    BoundFunction, BoundFunctionSchema, CompletionLocals, CountedNarrowCallable, ExecutableCode,
    ExecutableCodeSchema, ExtendedLocalArgumentsCallable, FunctionContextSchema, FunctionLocal,
    FunctionObject, FunctionObjectSchema, GcI32Constant, GcLocal, I32Local,
    LocalArgumentsCallable, StoredValue, ValueLocals, WideLocalArgumentsCallable,
};

#[derive(Clone, Copy)]
enum LocalCallThrowMode {
    /// Catch any `$t0` throw into `result: &CompletionLocals` so the caller can
    /// inspect `result.kind()` and run cleanup (e.g. `Array.from` IteratorClose
    /// or `Symbol.hasInstance`).
    CatchIntoCompletion,
    /// Allow `$t0` to propagate directly when `can_emit_throwing_js_call()` is
    /// true (zero per-call `try_table` on JS source call sites).
    PropagateIfAllowed,
}

impl FunctionBuilder<'_> {
    pub(super) fn try_emit_local_argument_call(
        &mut self,
        callee: &ValueLocals,
        receiver: &ValueLocals,
        arguments: &[TypedExpr],
        known_target: Option<&WasmFunctionMeta>,
        continuation: &CallContinuation,
        output: &ValueLocals,
        function: &mut Function,
    ) -> Result<bool, EmitError> {
        // An ineligible source hint does not justify another inline guard.
        // Full dispatch still handles an eligible replacement correctly.
        let known_entry = known_target.and_then(|meta| meta.entry.local_arguments());
        if known_target.is_some() && known_entry.is_none() {
            return Ok(false);
        }
        if known_entry.is_some_and(|entry| {
            if let Some(formals) = entry.counted_narrow_formals() {
                arguments.len() > formals
            } else {
                entry.arity() == LocalArgumentsArity::Wide && arguments.len() > entry.slot_count()
            }
        }) {
            // Its projected reads may observe surplus indexed arguments.
            return Ok(false);
        }
        if arguments.iter().any(|argument| {
            matches!(
                argument.expr,
                ExprIr::SpreadArgument(_) | ExprIr::CapturedArgumentList(_)
            )
        }) {
            return Ok(false);
        }
        if LocalArgumentsArity::for_actuals(arguments.len()).is_none() {
            return Ok(false);
        }

        let schema = self.runtime_schema();
        let mut values = Vec::with_capacity(arguments.len());
        for argument in arguments {
            let value = schema.reserve_value_local(function);
            self.compile_expr_to_value(argument, &value, function)?;
            self.emit_propagate_current_throw_if_needed(function);
            // A later operand can call, allocate, or replace the source binding.
            // Keep both the actual callee and all preceding arguments rooted.
            values.push(value);
        }
        let result = schema.reserve_completion(function);
        let references: Vec<_> = values.iter().collect();
        if let Some((meta, planned)) =
            known_target.zip(known_entry.filter(|entry| entry.is_source()))
        {
            self.emit_planned_local_argument_call(
                callee,
                receiver,
                &references,
                meta,
                planned,
                continuation,
                &result,
                function,
            )?;
        } else if known_target.is_some()
            || !self.compact_source_operations()
            || !self.try_emit_shared_local_call(
                callee,
                receiver,
                &references,
                continuation,
                &result,
                function,
            )?
        {
            self.emit_unplanned_local_call(
                callee,
                receiver,
                &references,
                continuation,
                &result,
                function,
            )?;
        }

        if matches!(continuation, CallContinuation::Continue) {
            self.emit_propagate_pending_throw(&result, &[], function);
            output.copy_from(result.value(), function);
        } else {
            // Both the typed entry and the argv fallback tail-call.
            function.instruction(&Instruction::Unreachable);
        }
        result.clear(function);
        for value in values.into_iter().rev() {
            value.clear(function);
        }
        Ok(true)
    }

    /// Extended body entries are ordinary source functions whose arguments
    /// cannot escape. A constructible one can use the same body with a real
    /// newTarget, once the standard prototype lookup has created its receiver.
    pub(crate) fn try_emit_extended_argument_construct(
        &mut self,
        callee: &ValueLocals,
        arguments: &[TypedExpr],
        result: &CompletionLocals,
        function: &mut Function,
    ) -> Result<bool, EmitError> {
        if LocalArgumentsArity::for_actuals(arguments.len()) != Some(LocalArgumentsArity::Extended)
            || arguments.iter().any(|arg| {
                matches!(
                    arg.expr,
                    ExprIr::SpreadArgument(_) | ExprIr::CapturedArgumentList(_)
                )
            })
        {
            return Ok(false);
        }
        let schema = self.runtime_schema();
        let mut values = Vec::with_capacity(arguments.len());
        for argument in arguments {
            let value = schema.reserve_value_local(function);
            self.compile_expr_to_value(argument, &value, function)?;
            self.emit_propagate_current_throw_if_needed(function);
            values.push(value);
        }
        let arguments = values.iter().collect::<Vec<_>>();
        let done = self.open_frame(ControlFrameKind::Block, function);
        let fallback = self.open_frame(ControlFrameKind::Block, function);
        let callable = self.emit_local_argument_callable_or_branch(callee, fallback, function);
        let code = schema.reserve_gc_local(function).initialize(
            schema
                .field(FunctionObjectSchema::CODE)
                .read(&callable, schema, function)
                .reference(),
            function,
        );
        let optional = ExtendedLocalArgumentsCallable::load_optional_entry(&code, schema, function);
        optional.load(function).is_null(function);
        self.emit_branch_if_to_target(fallback, function);
        let protocol = schema.reserve_i32_local(function);
        schema
            .field(crate::gc_types::ExecutableCodeSchema::PROTOCOL)
            .read(&code, schema, function)
            .store(protocol, function);
        protocol.load(function);
        schema.release_i32_local(protocol, function);
        function.instruction(&Instruction::I32Const(
            FunctionProtocolIr::OrdinaryCallAndConstruct.encode(),
        ));
        function.instruction(&Instruction::I32Ne);
        self.emit_branch_if_to_target(fallback, function);
        let entry = schema
            .reserve_function_local::<ExtendedLocalArgumentsCallable, _>(function)
            .initialize(optional.load(function).require_non_null(function), function);
        let caller_realm = self.load_current_realm(function);
        let receiver = schema.reserve_value_local(function);
        self.emit_prepare_base_source_constructor_receiver(
            callee, &receiver, result, done, function,
        )?;
        let realm = schema.reserve_gc_local(function).initialize(
            schema
                .field(FunctionContextSchema::REALM)
                .read_top(
                    schema
                        .field(FunctionObjectSchema::CONTEXT)
                        .read(&callable, schema, function)
                        .reference(),
                    function,
                )
                .reference(),
            function,
        );
        self.replace_current_realm(&realm, function);
        let inputs = LocalArgumentCallInputs::<ExtendedLocalArgumentsCallable>::construct(
            &receiver,
            callee,
            &arguments,
            &caller_realm,
            self.current_program(),
        );
        let helper_base = self.runtime_helper_base()?;
        function.instruction(&Instruction::Block(BlockType::Empty));
        let unwind_done = function.label_depth();
        function.instruction(&Instruction::Block(BlockType::Result(ValType::Ref(
            wasm_encoder::RefType::EXNREF,
        ))));
        function.instruction(&Instruction::TryTable(
            BlockType::Empty,
            std::borrow::Cow::Borrowed(&[wasm_encoder::Catch::AllRef { label: 0 }]),
        ));
        inputs.emit_call_with_code_catching(
            &callable,
            &code,
            &entry,
            result,
            schema,
            helper_base,
            function,
        );
        function.instruction(&Instruction::End);
        function.branch_to_label(unwind_done);
        function.instruction(&Instruction::End);
        function.rarely_reached();
        self.replace_current_realm(&caller_realm, function);
        function.instruction(&Instruction::ThrowRef);
        function.instruction(&Instruction::End);
        self.replace_current_realm(&caller_realm, function);
        result.kind().load(function);
        function.instruction(&Instruction::I32Const(CompletionKind::Throw as i32));
        function.instruction(&Instruction::I32Eq);
        self.emit_branch_if_to_target(done, function);
        self.emit_object_value_i32(result.value(), function);
        function.instruction(&Instruction::I32Eqz);
        self.open_frame(ControlFrameKind::If, function);
        result.set_normal(&receiver, function);
        function.instruction(&Instruction::Else);
        result.set_normal(result.value(), function);
        self.pop_control(ControlFrameKind::If);
        function.instruction(&Instruction::End);
        realm.clear(function);
        receiver.clear(function);
        caller_realm.clear(function);
        entry.clear(function);
        optional.clear(function);
        code.clear(function);
        callable.clear(function);
        self.emit_branch_to_target(done, function);
        self.pop_control(ControlFrameKind::Block);
        function.instruction(&Instruction::End);
        function.rarely_reached();
        let vector = self.emit_pre_evaluated_arg_vector(&arguments, function);
        self.emit_function_or_proxy_construct_with_argv(callee, callee, &vector, result, function)?;
        vector.clear(function);
        self.pop_control(ControlFrameKind::Block);
        function.instruction(&Instruction::End);
        for value in values.into_iter().rev() {
            value.clear(function);
        }
        Ok(true)
    }

    /// Tries the published fast entries before constructing the general argument vector.
    fn emit_unplanned_local_call(
        &mut self,
        callee: &ValueLocals,
        receiver: &ValueLocals,
        arguments: &[&ValueLocals],
        continuation: &CallContinuation,
        result: &CompletionLocals,
        function: &mut Function,
    ) -> Result<(), EmitError> {
        let done = self.open_frame(ControlFrameKind::Block, function);
        self.emit_local_argument_probe(
            callee,
            receiver,
            arguments,
            LocalCallSuccess::Branch(done),
            LocalCallThrowMode::PropagateIfAllowed,
            continuation,
            result,
            function,
        );
        self.emit_local_argument_call_fallback(
            callee,
            receiver,
            arguments,
            continuation,
            result,
            function,
        )?;
        self.pop_control(ControlFrameKind::Block);
        function.instruction(&Instruction::End);
        Ok(())
    }

    /// Share ordinary dispatch at these fixed arities for compact sites and
    /// cold misses of planned calls. Proper-tail transfers retain their own path.
    fn try_emit_shared_local_call(
        &mut self,
        callee: &ValueLocals,
        receiver: &ValueLocals,
        arguments: &[&ValueLocals],
        continuation: &CallContinuation,
        result: &CompletionLocals,
        function: &mut Function,
    ) -> Result<bool, EmitError> {
        use crate::runtime_helpers::{
            LocalCall0Arguments, LocalCall1Arguments, LocalCall2Arguments, LocalCall3Arguments,
        };

        if !matches!(continuation, CallContinuation::Continue) {
            return Ok(false);
        }

        macro_rules! call {
            ($row:ident $(, $arg:ident)*) => {{
                let realm = self.load_current_realm(function);
                self.runtime_schema().call_helper(
                    $row::new(callee, receiver, $($arg,)* &realm, self.current_environment(), self.current_program()),
                    self.runtime_helper_base()?,
                    function,
                ).store(result, function);
                realm.clear(function);
            }};
        }
        match arguments {
            [] => call!(LocalCall0Arguments),
            [first] => call!(LocalCall1Arguments, first),
            [first, second] => call!(LocalCall2Arguments, first, second),
            [first, second, third] => call!(LocalCall3Arguments, first, second, third),
            _ => return Ok(false),
        }
        Ok(true)
    }

    fn emit_planned_local_argument_call(
        &mut self,
        callee: &ValueLocals,
        receiver: &ValueLocals,
        arguments: &[&ValueLocals],
        meta: &WasmFunctionMeta,
        planned: &PlannedLocalArgumentsEntry,
        continuation: &CallContinuation,
        result: &CompletionLocals,
        function: &mut Function,
    ) -> Result<(), EmitError> {
        let schema = self.runtime_schema();
        let done = self.open_frame(ControlFrameKind::Block, function);
        let fallback = self.open_frame(ControlFrameKind::Block, function);
        self.rarely_taken(fallback, function);
        let callable = self.emit_local_argument_callable_or_branch(callee, fallback, function);
        let code = schema.reserve_gc_local(function).initialize(
            schema
                .field(FunctionObjectSchema::CODE)
                .read(&callable, schema, function)
                .reference(),
            function,
        );
        self.emit_source_code_identity_test(meta, &callable, &code, function)?;
        code.clear(function);
        function.instruction(&Instruction::I32Eqz);
        self.emit_branch_if_to_target(fallback, function);
        // A narrow source body cannot observe surplus lanes. Every operand
        // was evaluated already, and the fallback gets the full argument list.
        let target = LocalCallTarget {
            callable: &callable,
            receiver,
            arguments: &arguments[..arguments.len().min(planned.arity().slot_count())],
        };
        match planned.arity() {
            LocalArgumentsArity::Narrow if planned.counted_narrow_formals().is_some() => {
                self.emit_entered_local_argument_call::<CountedNarrowCallable>(
                    &target,
                    LocalCallEntry::Planned {
                        entry: planned,
                        strict: false,
                    },
                    LocalCallThrowMode::PropagateIfAllowed,
                    continuation,
                    result,
                    function,
                )
            }
            LocalArgumentsArity::Narrow => self
                .emit_entered_local_argument_call::<LocalArgumentsCallable>(
                    &target,
                    LocalCallEntry::Planned {
                        entry: planned,
                        strict: meta.strict,
                    },
                    LocalCallThrowMode::PropagateIfAllowed,
                    continuation,
                    result,
                    function,
                ),
            LocalArgumentsArity::Wide => self
                .emit_entered_local_argument_call::<WideLocalArgumentsCallable>(
                    &target,
                    LocalCallEntry::Planned {
                        entry: planned,
                        strict: meta.strict,
                    },
                    LocalCallThrowMode::PropagateIfAllowed,
                    continuation,
                    result,
                    function,
                ),
            LocalArgumentsArity::Extended => self
                .emit_entered_local_argument_call::<ExtendedLocalArgumentsCallable>(
                    &target,
                    LocalCallEntry::Planned {
                        entry: planned,
                        strict: meta.strict,
                    },
                    LocalCallThrowMode::PropagateIfAllowed,
                    continuation,
                    result,
                    function,
                ),
        }
        callable.clear(function);
        if matches!(continuation, CallContinuation::Continue) {
            self.emit_branch_to_target(done, function);
        }
        self.pop_control(ControlFrameKind::Block);
        function.instruction(&Instruction::End);

        // A replaced binding still has the already evaluated actual callee
        // and operands. Fixed-arity continuing calls can reuse shared dispatch.
        function.rarely_reached();
        if !self.try_emit_shared_local_call(
            callee,
            receiver,
            arguments,
            continuation,
            result,
            function,
        )? {
            self.emit_local_argument_call_fallback(
                callee,
                receiver,
                arguments,
                continuation,
                result,
                function,
            )?;
        }
        self.pop_control(ControlFrameKind::Block);
        function.instruction(&Instruction::End);
        Ok(())
    }

    fn emit_local_argument_call_fallback(
        &mut self,
        callee: &ValueLocals,
        receiver: &ValueLocals,
        arguments: &[&ValueLocals],
        continuation: &CallContinuation,
        result: &CompletionLocals,
        function: &mut Function,
    ) -> Result<(), EmitError> {
        let list = self.emit_pre_evaluated_arg_vector(arguments, function);
        match continuation {
            CallContinuation::Continue => self
                .emit_function_or_proxy_call_with_argv(callee, receiver, &list, result, function)?,
            CallContinuation::Return => {
                self.emit_prepared_tail_call(callee, receiver, &list, function)?;
            }
        }
        list.clear(function);
        Ok(())
    }

    /// Borrow once-evaluated values. The owner chooses fallback allocation and
    /// abrupt routing after this guard has preserved the whole call result.
    pub(crate) fn emit_local_argument_call_from_values(
        &mut self,
        callee: &ValueLocals,
        receiver: &ValueLocals,
        arguments: &[&ValueLocals],
        result: &CompletionLocals,
        function: &mut Function,
    ) -> Result<I32Local, EmitError> {
        let handled = self.runtime_schema().reserve_i32_local(function);
        handled.set_constant(0, function);
        self.emit_local_argument_probe(
            callee,
            receiver,
            arguments,
            LocalCallSuccess::SetFlag(handled),
            LocalCallThrowMode::CatchIntoCompletion,
            &CallContinuation::Continue,
            result,
            function,
        );
        Ok(handled)
    }

    /// The argument count selects the typed role; over-width calls use argv.
    pub(super) fn emit_local_argument_call_values_for_count(
        &mut self,
        callee: &ValueLocals,
        receiver: &ValueLocals,
        arguments: &[&ValueLocals],
        continuation: &CallContinuation,
        result: &CompletionLocals,
        function: &mut Function,
    ) -> Result<I32Local, EmitError> {
        let handled = self.runtime_schema().reserve_i32_local(function);
        handled.set_constant(0, function);
        self.emit_local_argument_probe(
            callee,
            receiver,
            arguments,
            LocalCallSuccess::SetFlag(handled),
            LocalCallThrowMode::PropagateIfAllowed,
            continuation,
            result,
            function,
        );
        Ok(handled)
    }

    #[allow(clippy::too_many_arguments)]
    fn emit_local_argument_probe(
        &mut self,
        callee: &ValueLocals,
        receiver: &ValueLocals,
        arguments: &[&ValueLocals],
        success: LocalCallSuccess,
        throw_mode: LocalCallThrowMode,
        continuation: &CallContinuation,
        result: &CompletionLocals,
        function: &mut Function,
    ) {
        match LocalArgumentsArity::for_actuals(arguments.len()) {
            Some(LocalArgumentsArity::Narrow) => self
                .emit_local_argument_call_values::<LocalArgumentsCallable>(
                    callee,
                    receiver,
                    arguments,
                    success,
                    throw_mode,
                    continuation,
                    result,
                    function,
                ),
            Some(LocalArgumentsArity::Wide) => self
                .emit_local_argument_call_values::<WideLocalArgumentsCallable>(
                    callee,
                    receiver,
                    arguments,
                    success,
                    throw_mode,
                    continuation,
                    result,
                    function,
                ),
            Some(LocalArgumentsArity::Extended) => self
                .emit_local_argument_call_values::<ExtendedLocalArgumentsCallable>(
                    callee,
                    receiver,
                    arguments,
                    success,
                    throw_mode,
                    continuation,
                    result,
                    function,
                ),
            None => {}
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn emit_local_argument_call_values<R: LocalArgumentsCallableRole>(
        &mut self,
        callee: &ValueLocals,
        receiver: &ValueLocals,
        arguments: &[&ValueLocals],
        success: LocalCallSuccess,
        throw_mode: LocalCallThrowMode,
        continuation: &CallContinuation,
        result: &CompletionLocals,
        function: &mut Function,
    ) {
        let try_bound = matches!(continuation, CallContinuation::Continue)
            && arguments.len() <= 3
            && self.runtime_helper_base.is_some();
        let schema = self.runtime_schema();
        let fallback = self.open_frame(ControlFrameKind::Block, function);
        let not_function = if try_bound {
            self.open_frame(ControlFrameKind::Block, function)
        } else {
            fallback
        };
        let callable = self.emit_local_argument_callable_or_branch(callee, not_function, function);
        let code = schema.reserve_gc_local(function).initialize(
            schema
                .field(FunctionObjectSchema::CODE)
                .read(&callable, schema, function)
                .reference(),
            function,
        );
        let target = LocalCallTarget {
            callable: &callable,
            receiver,
            arguments,
        };
        self.emit_published_local_argument_call::<R>(
            &target,
            &code,
            success,
            throw_mode,
            continuation,
            result,
            function,
        );
        code.clear(function);
        callable.clear(function);
        if try_bound {
            self.emit_branch_to_target(fallback, function);
            self.pop_control(ControlFrameKind::Block);
            function.instruction(&Instruction::End);
            self.emit_bound_local_call_or_branch(
                callee,
                arguments,
                success,
                continuation,
                fallback,
                result,
                function,
            );
        }
        self.pop_control(ControlFrameKind::Block);
        function.instruction(&Instruction::End);
    }

    fn emit_bound_local_call_or_branch(
        &mut self,
        callee: &ValueLocals,
        arguments: &[&ValueLocals],
        success: LocalCallSuccess,
        continuation: &CallContinuation,
        fallback: ControlTarget,
        result: &CompletionLocals,
        function: &mut Function,
    ) {
        use crate::runtime_helpers::{
            BoundLocalCall0Arguments, BoundLocalCall1Arguments, BoundLocalCall2Arguments,
            BoundLocalCall3Arguments,
        };
        let Some(base) = self.runtime_helper_base else {
            return;
        };
        let schema = self.runtime_schema();
        let bound = schema.reserve_non_null_gc_local(function).initialize(
            callee.sealed_reference_or_branch::<BoundFunction>(
                schema,
                self.local_branch_label(fallback),
                function,
            ),
            function,
        );
        let realm = self.load_current_realm(function);
        macro_rules! call_bound {
            ($row:ident $(, $arg:ident)*) => {{
                schema
                    .call_helper(
                        $row::new(
                            &bound,
                            $($arg,)*
                            &realm,
                            self.current_environment(),
                            self.current_program(),
                        ),
                        base,
                        function,
                    )
                    .store(result, function);
            }};
        }
        match arguments {
            [] => call_bound!(BoundLocalCall0Arguments),
            [first] => call_bound!(BoundLocalCall1Arguments, first),
            [first, second] => call_bound!(BoundLocalCall2Arguments, first, second),
            [first, second, third] => call_bound!(BoundLocalCall3Arguments, first, second, third),
            _ => unreachable!("bound local call helper handles 0..=3 arguments"),
        }
        realm.clear(function);
        bound.clear(function);
        self.emit_local_call_success(success, continuation, function);
    }

    /// Zero-allocation local-arguments dispatch for pre-classified `BoundFunction`
    /// callables (`Uncurry`, `CallForward`, `DirectBind`) with 0..=3 arguments.
    /// Generic bound functions, non-`FunctionObject` `CallForward` callees, and
    /// targets without a local-arguments entry fall back to `ProxyCall`.
    fn emit_bound_local_call_dispatch(
        &mut self,
        bound: &GcLocal<BoundFunction>,
        arguments: &[&ValueLocals],
        result: &CompletionLocals,
        function: &mut Function,
    ) -> Result<(), EmitError> {
        let schema = self.runtime_schema();
        let done = self.open_frame(ControlFrameKind::Block, function);
        let fallback = self.open_frame(ControlFrameKind::Block, function);
        let kind = schema.reserve_i32_local(function);
        schema
            .field(BoundFunctionSchema::FAST_CALL_KIND)
            .read(bound, schema, function)
            .store(kind, function);

        // Uncurry: `Function.prototype.call.bind(fn)` -> `fn.call(arg0, arg1...)`.
        kind.load(function);
        function.instruction(&Instruction::I32Const(BoundFastCallKind::Uncurry.code()));
        function.instruction(&Instruction::I32Eq);
        self.open_frame(ControlFrameKind::If, function);
        let target = schema.reserve_gc_local(function).initialize(
            schema
                .field(BoundFunctionSchema::DIRECT_TARGET)
                .read(bound, schema, function)
                .reference()
                .require_non_null(function),
            function,
        );
        let code = schema.reserve_gc_local(function).initialize(
            schema
                .field(FunctionObjectSchema::CODE)
                .read(&target, schema, function)
                .reference(),
            function,
        );
        if let Some((first, rest)) = arguments.split_first() {
            let call_target = LocalCallTarget {
                callable: &target,
                receiver: first,
                arguments: rest,
            };
            self.emit_published_local_argument_call::<LocalArgumentsCallable>(
                &call_target,
                &code,
                LocalCallSuccess::Branch(done),
                LocalCallThrowMode::CatchIntoCompletion,
                &CallContinuation::Continue,
                result,
                function,
            );
        } else {
            let undefined = schema.reserve_value_local(function);
            undefined.set_undefined(function);
            let call_target = LocalCallTarget {
                callable: &target,
                receiver: &undefined,
                arguments: &[],
            };
            self.emit_published_local_argument_call::<LocalArgumentsCallable>(
                &call_target,
                &code,
                LocalCallSuccess::Branch(done),
                LocalCallThrowMode::CatchIntoCompletion,
                &CallContinuation::Continue,
                result,
                function,
            );
            undefined.clear(function);
        }
        code.clear(function);
        target.clear(function);
        self.emit_branch_to_target(fallback, function);
        self.pop_control(ControlFrameKind::If);
        function.instruction(&Instruction::End);

        // CallForward: `Function.prototype.call.bind(Function.prototype.call)`
        // -> `arg0.call(arg1, arg2...)` when `arg0` is a concrete `FunctionObject`.
        if let Some((callee_arg, after_callee)) = arguments.split_first() {
            kind.load(function);
            function.instruction(&Instruction::I32Const(
                BoundFastCallKind::CallForward.code(),
            ));
            function.instruction(&Instruction::I32Eq);
            self.open_frame(ControlFrameKind::If, function);
            let target =
                self.emit_local_argument_callable_or_branch(callee_arg, fallback, function);
            let code = schema.reserve_gc_local(function).initialize(
                schema
                    .field(FunctionObjectSchema::CODE)
                    .read(&target, schema, function)
                    .reference(),
                function,
            );
            if let Some((receiver_arg, rest)) = after_callee.split_first() {
                let call_target = LocalCallTarget {
                    callable: &target,
                    receiver: receiver_arg,
                    arguments: rest,
                };
                self.emit_published_local_argument_call::<LocalArgumentsCallable>(
                    &call_target,
                    &code,
                    LocalCallSuccess::Branch(done),
                    LocalCallThrowMode::CatchIntoCompletion,
                    &CallContinuation::Continue,
                    result,
                    function,
                );
            } else {
                let undefined = schema.reserve_value_local(function);
                undefined.set_undefined(function);
                let call_target = LocalCallTarget {
                    callable: &target,
                    receiver: &undefined,
                    arguments: &[],
                };
                self.emit_published_local_argument_call::<LocalArgumentsCallable>(
                    &call_target,
                    &code,
                    LocalCallSuccess::Branch(done),
                    LocalCallThrowMode::CatchIntoCompletion,
                    &CallContinuation::Continue,
                    result,
                    function,
                );
                undefined.clear(function);
            }
            code.clear(function);
            target.clear(function);
            self.emit_branch_to_target(fallback, function);
            self.pop_control(ControlFrameKind::If);
            function.instruction(&Instruction::End);
        }

        // DirectBind: `fn.bind(thisArg)` with empty bound arguments.
        kind.load(function);
        function.instruction(&Instruction::I32Const(
            BoundFastCallKind::DirectBind.code(),
        ));
        function.instruction(&Instruction::I32Eq);
        self.open_frame(ControlFrameKind::If, function);
        let target = schema.reserve_gc_local(function).initialize(
            schema
                .field(BoundFunctionSchema::DIRECT_TARGET)
                .read(bound, schema, function)
                .reference()
                .require_non_null(function),
            function,
        );
        let code = schema.reserve_gc_local(function).initialize(
            schema
                .field(FunctionObjectSchema::CODE)
                .read(&target, schema, function)
                .reference(),
            function,
        );
        let stored_this = schema.reserve_gc_local(function).initialize(
            schema
                .field(BoundFunctionSchema::THIS_VALUE)
                .read(bound, schema, function)
                .reference(),
            function,
        );
        let bound_this = schema.reserve_value_local(function);
        schema
            .struct_type::<StoredValue>()
            .read_into(&stored_this, &bound_this, schema, function);
        stored_this.clear(function);
        let call_target = LocalCallTarget {
            callable: &target,
            receiver: &bound_this,
            arguments,
        };
        match LocalArgumentsArity::for_actuals(arguments.len()) {
            Some(LocalArgumentsArity::Narrow) => {
                self.emit_published_local_argument_call::<LocalArgumentsCallable>(
                    &call_target,
                    &code,
                    LocalCallSuccess::Branch(done),
                    LocalCallThrowMode::CatchIntoCompletion,
                    &CallContinuation::Continue,
                    result,
                    function,
                );
            }
            Some(LocalArgumentsArity::Wide) => {
                self.emit_published_local_argument_call::<WideLocalArgumentsCallable>(
                    &call_target,
                    &code,
                    LocalCallSuccess::Branch(done),
                    LocalCallThrowMode::CatchIntoCompletion,
                    &CallContinuation::Continue,
                    result,
                    function,
                );
            }
            _ => unreachable!("bound local call helper handles 0..=3 arguments"),
        }
        bound_this.clear(function);
        code.clear(function);
        target.clear(function);
        self.pop_control(ControlFrameKind::If);
        function.instruction(&Instruction::End);

        schema.release_i32_local(kind, function);
        self.pop_control(ControlFrameKind::Block);
        function.instruction(&Instruction::End);

        function.rarely_reached();
        let callee = schema.reserve_value_local(function);
        callee.set_reference(bound, schema, function);
        let undefined_this = schema.reserve_value_local(function);
        undefined_this.set_undefined(function);
        self.emit_local_argument_call_fallback(
            &callee,
            &undefined_this,
            arguments,
            &CallContinuation::Continue,
            result,
            function,
        )?;
        undefined_this.clear(function);
        callee.clear(function);

        self.pop_control(ControlFrameKind::Block);
        function.instruction(&Instruction::End);
        Ok(())
    }

    pub(crate) fn emit_local_argument_callable_or_branch(
        &self,
        callee: &ValueLocals,
        fallback: ControlTarget,
        function: &mut Function,
    ) -> GcLocal<FunctionObject> {
        let schema = self.runtime_schema();
        // A concrete FunctionObject proves the callable kind. Bound
        // functions and Proxies have separate sealed reference layouts.
        schema.reserve_non_null_gc_local(function).initialize(
            callee.sealed_reference_or_branch::<FunctionObject>(
                schema,
                self.local_branch_label(fallback),
                function,
            ),
            function,
        )
    }

    /// The published typed entry is the guard for an unplanned actual callee.
    #[allow(clippy::too_many_arguments)]
    fn emit_published_local_argument_call<R: LocalArgumentsCallableRole>(
        &mut self,
        target: &LocalCallTarget<'_>,
        code: &GcLocal<ExecutableCode>,
        success: LocalCallSuccess,
        throw_mode: LocalCallThrowMode,
        continuation: &CallContinuation,
        result: &CompletionLocals,
        function: &mut Function,
    ) {
        let schema = self.runtime_schema();
        let optional = R::load_optional_entry(code, schema, function);
        optional.load(function).is_null(function);
        function.instruction(&Instruction::I32Eqz);
        self.open_frame(ControlFrameKind::If, function);
        let entry = schema
            .reserve_function_local::<R, _>(function)
            .initialize(optional.load(function).require_non_null(function), function);
        self.emit_entered_local_argument_call::<R>(
            target,
            LocalCallEntry::Published {
                entry: &entry,
                code,
            },
            throw_mode,
            continuation,
            result,
            function,
        );
        self.emit_local_call_success(success, continuation, function);
        entry.clear(function);
        if R::ARITY == LocalArgumentsArity::Wide {
            // A narrow local-arguments entry proves args >= 2 are unobservable,
            // so a 3..=6 argument call site (e.g. Array.prototype.map/filter/
            // find/reduce) can invoke it directly with the first two arguments.
            function.instruction(&Instruction::Else);
            let narrow_optional =
                LocalArgumentsCallable::load_optional_entry(code, schema, function);
            narrow_optional.load(function).is_null(function);
            function.instruction(&Instruction::I32Eqz);
            self.open_frame(ControlFrameKind::If, function);
            let narrow_entry = schema
                .reserve_function_local::<LocalArgumentsCallable, _>(function)
                .initialize(
                    narrow_optional.load(function).require_non_null(function),
                    function,
                );
            let narrow_target = LocalCallTarget {
                callable: target.callable,
                receiver: target.receiver,
                arguments: &target.arguments[..target
                    .arguments
                    .len()
                    .min(LocalArgumentsArity::Narrow.slot_count())],
            };
            self.emit_entered_local_argument_call::<LocalArgumentsCallable>(
                &narrow_target,
                LocalCallEntry::Published {
                    entry: &narrow_entry,
                    code,
                },
                throw_mode,
                continuation,
                result,
                function,
            );
            self.emit_local_call_success(success, continuation, function);
            narrow_entry.clear(function);
            self.pop_control(ControlFrameKind::If);
            function.instruction(&Instruction::End);
            narrow_optional.clear(function);
        } else if R::ARITY == LocalArgumentsArity::Narrow {
            function.instruction(&Instruction::Else);
            self.emit_published_counted_or_wide_call(
                target,
                code,
                success,
                throw_mode,
                continuation,
                result,
                function,
            );
        }
        self.pop_control(ControlFrameKind::If);
        function.instruction(&Instruction::End);
        optional.clear(function);
    }

    #[allow(clippy::too_many_arguments)]
    fn emit_published_counted_or_wide_call(
        &mut self,
        target: &LocalCallTarget<'_>,
        code: &GcLocal<ExecutableCode>,
        success: LocalCallSuccess,
        throw_mode: LocalCallThrowMode,
        continuation: &CallContinuation,
        result: &CompletionLocals,
        function: &mut Function,
    ) {
        let schema = self.runtime_schema();
        let counted = CountedNarrowCallable::load_optional_entry(code, schema, function);
        counted.load(function).is_null(function);
        function.instruction(&Instruction::I32Eqz);
        schema
            .field(ExecutableCodeSchema::COUNTED_NARROW_FORMALS)
            .read(code, schema, function);
        function.instruction(&Instruction::I32Const(target.arguments.len() as i32));
        function.instruction(&Instruction::I32GeU);
        function.instruction(&Instruction::I32And);
        self.open_frame(ControlFrameKind::If, function);
        let entry = schema
            .reserve_function_local::<CountedNarrowCallable, _>(function)
            .initialize(counted.load(function).require_non_null(function), function);
        self.emit_entered_local_argument_call::<CountedNarrowCallable>(
            target,
            LocalCallEntry::Published {
                entry: &entry,
                code,
            },
            throw_mode,
            continuation,
            result,
            function,
        );
        self.emit_local_call_success(success, continuation, function);
        entry.clear(function);
        function.instruction(&Instruction::Else);

        let wide = WideLocalArgumentsCallable::load_optional_entry(code, schema, function);
        wide.load(function).is_null(function);
        function.instruction(&Instruction::I32Eqz);
        self.open_frame(ControlFrameKind::If, function);
        let entry = schema
            .reserve_function_local::<WideLocalArgumentsCallable, _>(function)
            .initialize(wide.load(function).require_non_null(function), function);
        self.emit_entered_local_argument_call::<WideLocalArgumentsCallable>(
            target,
            LocalCallEntry::Published {
                entry: &entry,
                code,
            },
            throw_mode,
            continuation,
            result,
            function,
        );
        self.emit_local_call_success(success, continuation, function);
        entry.clear(function);
        self.pop_control(ControlFrameKind::If);
        function.instruction(&Instruction::End);
        wide.clear(function);
        self.pop_control(ControlFrameKind::If);
        function.instruction(&Instruction::End);
        counted.clear(function);
    }

    fn emit_local_call_success(
        &self,
        success: LocalCallSuccess,
        continuation: &CallContinuation,
        function: &mut Function,
    ) {
        if matches!(continuation, CallContinuation::Continue) {
            match success {
                LocalCallSuccess::SetFlag(handled) => handled.set_constant(1, function),
                LocalCallSuccess::Branch(done) => self.emit_branch_to_target(done, function),
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn emit_entered_local_argument_call<R: LocalArgumentsCallableRole>(
        &mut self,
        target: &LocalCallTarget<'_>,
        entry: LocalCallEntry<'_, R>,
        throw_mode: LocalCallThrowMode,
        continuation: &CallContinuation,
        result: &CompletionLocals,
        function: &mut Function,
    ) {
        let schema = self.runtime_schema();
        let context = schema
            .field(FunctionObjectSchema::CONTEXT)
            .read(target.callable, schema, function)
            .reference();
        let realm = schema.reserve_gc_local(function).initialize(
            schema
                .field(FunctionContextSchema::REALM)
                .read_top(context, function)
                .reference(),
            function,
        );
        let caller_realm = self.load_current_realm(function);
        match continuation {
            CallContinuation::Continue => {
                self.emit_change_call_realm(&caller_realm, &realm, function);
                let inputs = LocalArgumentCallInputs::<R>::call(
                    target.receiver,
                    target.arguments,
                    &caller_realm,
                    self.current_program(),
                );
                let throwing = matches!(throw_mode, LocalCallThrowMode::PropagateIfAllowed)
                    && self.can_emit_throwing_js_call();
                function.instruction(&Instruction::Block(BlockType::Empty));
                let unwind_done = function.label_depth();
                function.instruction(&Instruction::Block(BlockType::Result(ValType::Ref(
                    wasm_encoder::RefType::EXNREF,
                ))));
                function.instruction(&Instruction::TryTable(
                    BlockType::Empty,
                    std::borrow::Cow::Borrowed(&[wasm_encoder::Catch::AllRef { label: 0 }]),
                ));
                if throwing {
                    match entry {
                        LocalCallEntry::Planned { entry: planned, .. } => {
                            inputs.emit_planned_call_throwing(
                                target.callable,
                                planned,
                                result.value(),
                                schema,
                                function,
                            );
                        }
                        LocalCallEntry::Published { entry, code } => {
                            inputs.emit_call_with_code_throwing(
                                target.callable,
                                code,
                                entry,
                                result.value(),
                                schema,
                                function,
                            );
                        }
                    }
                } else {
                    let helper_base = self
                        .runtime_helper_base
                        .expect("local call catching requires runtime helper base");
                    match entry {
                        LocalCallEntry::Planned { entry: planned, .. } => {
                            inputs.emit_planned_call_catching(
                                target.callable,
                                planned,
                                result,
                                schema,
                                helper_base,
                                function,
                            );
                        }
                        LocalCallEntry::Published { entry, code } => {
                            inputs.emit_call_with_code_catching(
                                target.callable,
                                code,
                                entry,
                                result,
                                schema,
                                helper_base,
                                function,
                            );
                        }
                    }
                }
                function.instruction(&Instruction::End);
                function.branch_to_label(unwind_done);
                function.instruction(&Instruction::End);
                function.rarely_reached();
                self.replace_current_realm(&caller_realm, function);
                function.instruction(&Instruction::ThrowRef);
                function.instruction(&Instruction::End);
                if throwing {
                    result.set_kind(CompletionKind::Normal, function);
                    function.instruction(&Instruction::I32Const(0));
                    result.target().store(function);
                }
                // Only a strict source body can return through a proper tail
                // call in a different Realm. A guarded sloppy body leaves its
                // defining Realm installed on both normal and abrupt exits.
                if R::COUNTED_NARROW
                    || matches!(entry, LocalCallEntry::Planned { strict: false, .. })
                {
                    self.emit_change_call_realm(&realm, &caller_realm, function);
                } else {
                    let live_realm = self.load_current_realm(function);
                    self.emit_change_call_realm(&live_realm, &caller_realm, function);
                    live_realm.clear(function);
                }
            }
            CallContinuation::Return => {
                debug_assert!(
                    self.is_value_return_abi(),
                    "local-argument proper tail calls require a Value-ABI caller"
                );
                // The frame-local program owner survives lexical unwind.
                // Operand evaluation and the entry guard are complete.
                self.emit_retire_tail_call_activation(function);
                self.emit_change_call_realm(&caller_realm, &realm, function);
                let inputs = LocalArgumentCallInputs::<R>::call(
                    target.receiver,
                    target.arguments,
                    &caller_realm,
                    self.current_program(),
                );
                match entry {
                    LocalCallEntry::Planned { entry: planned, .. } => {
                        inputs.emit_planned_return_call(target.callable, planned, schema, function)
                    }
                    LocalCallEntry::Published { entry, code } => {
                        inputs.emit_return_call(target.callable, code, entry, schema, function)
                    }
                }
            }
        }
        caller_realm.clear(function);
        realm.clear(function);
    }

    pub(super) fn emit_change_call_realm(
        &self,
        installed: &GcLocal<crate::gc_types::RealmRecord>,
        required: &GcLocal<crate::gc_types::RealmRecord>,
        function: &mut Function,
    ) {
        let schema = self.runtime_schema();
        installed.load(schema, function);
        required.load(schema, function);
        function.instruction(&Instruction::RefEq);
        function.instruction(&Instruction::I32Eqz);
        function.unlikely(&Instruction::If(BlockType::Empty));
        self.replace_current_realm(required, function);
        function.instruction(&Instruction::End);
    }
}

/// The once-evaluated actual callee and operands of one guarded local call.
struct LocalCallTarget<'a> {
    callable: &'a GcLocal<FunctionObject>,
    receiver: &'a ValueLocals,
    arguments: &'a [&'a ValueLocals],
}

#[derive(Clone, Copy)]
enum LocalCallSuccess {
    /// External owners decide how to resume after the probe.
    SetFlag(I32Local),
    /// The local dispatcher can skip its own vector fallback directly.
    Branch(ControlTarget),
}

enum LocalCallEntry<'a, R: LocalArgumentsCallableRole> {
    /// Proven by the actual code's source identity and defining program.
    Planned {
        entry: &'a PlannedLocalArgumentsEntry,
        strict: bool,
    },
    /// Read from the actual code record and checked non-null.
    Published {
        entry: &'a FunctionLocal<R>,
        code: &'a GcLocal<ExecutableCode>,
    },
}

/// Each arity's signature carries only the evaluated actual operands. The shared
/// dispatch body owns Realm restoration, native caller barriers and the argv miss.
macro_rules! local_call_helper {
    ($compile:ident, $parameters:ident $(, $argument:ident)*) => {
        impl FunctionBuilder<'_> {
            pub(crate) fn $compile(&mut self) -> Result<Function, EmitError> {
                use crate::runtime_helpers::{HelperParameters, $parameters};

                let mut function = self.begin_helper_body($parameters::ID);
                let parameters = self.helper_parameters::<$parameters>(&mut function);
                let result = self.runtime_schema().reserve_completion(&mut function);
                self.emit_unplanned_local_call(
                    &parameters.callee,
                    &parameters.this_value,
                    &[$(&parameters.$argument),*],
                    &CallContinuation::Continue,
                    &result,
                    &mut function,
                )?;
                result.emit(&mut function);
                result.clear(&mut function);
                self.clear_helper_execution_realm(&mut function);
                parameters.release(&mut function);
                function.instruction(&Instruction::End);
                Ok(self.finish_function(function))
            }
        }
    };
}

local_call_helper!(compile_local_call_0_helper, LocalCall0Parameters);
local_call_helper!(compile_local_call_1_helper, LocalCall1Parameters, first);
local_call_helper!(
    compile_local_call_2_helper,
    LocalCall2Parameters,
    first,
    second
);
local_call_helper!(
    compile_local_call_3_helper,
    LocalCall3Parameters,
    first,
    second,
    third
);

macro_rules! bound_local_call_helper {
    ($compile:ident, $parameters:ident $(, $argument:ident)*) => {
        impl FunctionBuilder<'_> {
            pub(crate) fn $compile(&mut self) -> Result<Function, EmitError> {
                use crate::runtime_helpers::{HelperParameters, $parameters};

                let mut function = self.begin_helper_body($parameters::ID);
                let parameters = self.helper_parameters::<$parameters>(&mut function);
                let result = self.runtime_schema().reserve_completion(&mut function);
                self.emit_native_recursion_guard(&result, &mut function, |builder, function| {
                    builder.emit_bound_local_call_dispatch(
                        &parameters.bound,
                        &[$(&parameters.$argument),*],
                        &result,
                        function,
                    )
                })?;
                result.emit(&mut function);
                result.clear(&mut function);
                self.clear_helper_execution_realm(&mut function);
                parameters.release(&mut function);
                function.instruction(&Instruction::End);
                Ok(self.finish_function(function))
            }
        }
    };
}

bound_local_call_helper!(compile_bound_local_call_0_helper, BoundLocalCall0Parameters);
bound_local_call_helper!(
    compile_bound_local_call_1_helper,
    BoundLocalCall1Parameters,
    first
);
bound_local_call_helper!(
    compile_bound_local_call_2_helper,
    BoundLocalCall2Parameters,
    first,
    second
);
bound_local_call_helper!(
    compile_bound_local_call_3_helper,
    BoundLocalCall3Parameters,
    first,
    second,
    third
);
