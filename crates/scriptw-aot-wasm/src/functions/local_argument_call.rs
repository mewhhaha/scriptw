//! The actual callable's published typed entry is the guard, including across P.
//! A planned source target's code identity proves its entry without reading it.
use super::bound_function_allocation::BoundFastCallKind;
use super::*;
use crate::function_entry::{
    LocalArgumentCallInputs, LocalArgumentsArity, LocalArgumentsCallableRole,
    PlannedLocalArgumentsEntry,
};
use crate::gc_types::{
    BoundFunction, BoundFunctionSchema, CompletionLocals, CountedNarrowCallable, EqRefLocal,
    ExecutableCode, ExecutableCodeSchema, ExtendedLocalArgumentsCallable, FunctionContextSchema,
    FunctionLocal, FunctionObject, FunctionObjectSchema, GcI32Constant, GcLocal, I32Local,
    LocalArgumentsCallable, ValueLocals, WideLocalArgumentsCallable,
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

#[derive(Clone, Copy)]
enum LocalCallDestination<'a> {
    /// Throwing caller accepting a packed `EqRef` result directly (no `$t0`
    /// catch, no unpack/repack).
    PackedThrowing(&'a EqRefLocal),
    /// Completion-based caller.
    Completion(&'a CompletionLocals),
}

#[derive(Clone, Copy)]
enum CalleeOperand<'a> {
    Value(&'a ValueLocals),
    Packed(&'a EqRefLocal),
}

impl CalleeOperand<'_> {
    fn sealed_reference_or_branch<T: crate::gc_types::JavaScriptReference>(
        self,
        schema: &crate::gc_types::RuntimeSchema,
        target: crate::LabelDepth,
        function: &mut Function,
    ) -> crate::gc_types::GcStackReference<T> {
        match self {
            Self::Value(value) => value.sealed_reference_or_branch::<T>(schema, target, function),
            Self::Packed(eq) => eq.sealed_reference_or_branch::<T>(schema, target, function),
        }
    }
}

fn fixed_local_arguments(arguments: &[TypedExpr]) -> bool {
    LocalArgumentsArity::for_actuals(arguments.len()).is_some()
        && !arguments.iter().any(|arg| {
            matches!(
                arg.expr,
                ExprIr::SpreadArgument(_) | ExprIr::CapturedArgumentList(_)
            )
        })
}

/// A source call can feed the next packed operand without reconstructing
/// the tag, scalar and reference lanes in between.
pub(super) enum FixedCallOutput<'a> {
    Value(&'a ValueLocals, &'a CallContinuation),
    Packed(&'a EqRefLocal),
}

enum FixedReceiver<'a> {
    Implicit,
    Value(&'a ValueLocals),
    Packed(&'a EqRefLocal),
}

/// A single lowered Reference owns both the lookup base and the receiver.
/// A repeated source identifier is insufficient since the getter can rebind it.
struct PackedMethod<'ir> {
    binding: &'ir str,
    base: &'ir TypedExpr,
    property: &'ir str,
    target: &'ir TypedExpr,
    arguments: &'ir [TypedExpr],
}

fn accepts_actuals(entry: &PlannedLocalArgumentsEntry, count: usize) -> bool {
    if let Some(formals) = entry.counted_narrow_formals() {
        count <= formals
    } else {
        entry.arity() != LocalArgumentsArity::Wide || count <= entry.slot_count()
    }
}

type PlannedSourceCall<'a> = (&'a WasmFunctionMeta, &'a PlannedLocalArgumentsEntry);

impl<'a> FunctionBuilder<'a> {
    /// Leave specialized leaf calls and builtin guards with the ordinary
    /// planner. A predicted source target still needs its live code guard.
    fn packed_binding_call(
        &self,
        callee: &TypedExpr,
        arguments: &[TypedExpr],
    ) -> Option<(BindingStorage, Option<PlannedSourceCall<'a>>)> {
        let ExprIr::Identifier(name) = &callee.expr else {
            return None;
        };
        if name == LEXICAL_THIS_NAME || !fixed_local_arguments(arguments) {
            return None;
        }
        let storage = self
            .lookup_binding(name)
            .filter(|s| self.binding_storage_prefers_packed(*s))?;
        let targets = callee.function_targets.known_targets();
        if targets.is_empty() {
            return Some((storage, None));
        }
        if targets.len() != 1 {
            return None;
        }
        let meta = self.functions.get(targets.first()?)?;
        let entry = meta.entry.local_arguments()?;
        (entry.is_source()
            && meta.constant_leaf.is_none()
            && meta.numeric_leaf.is_none()
            && accepts_actuals(entry, arguments.len()))
        .then_some((storage, Some((meta, entry))))
    }

    fn packed_method<'ir>(&self, expression: &'ir TypedExpr) -> Option<PackedMethod<'ir>> {
        let ExprIr::MaterializeBinding { name, value, body } = &expression.expr else {
            return None;
        };
        let ExprIr::CallIndirect {
            callee,
            this_arg: Some(this),
            args,
            direct_eval: None,
            static_regexp_compilation: None,
        } = &body.expr
        else {
            return None;
        };
        let (target, property) = self.packed_static_read(callee)?;
        if !matches!((&target.expr, &this.expr),
            (ExprIr::Identifier(a), ExprIr::Identifier(b)) if a == name && b == name)
            || !fixed_local_arguments(args)
            || !callee.function_targets.known_targets().is_empty()
            || self.has_specialized_method_call(property, args)
        {
            return None;
        }
        Some(PackedMethod {
            binding: name,
            base: value,
            property,
            target,
            arguments: args,
        })
    }

    fn emit_packed_method(
        &mut self,
        method: PackedMethod<'_>,
        output: FixedCallOutput<'_>,
        function: &mut Function,
    ) -> Result<(), EmitError> {
        let schema = self.runtime_schema();
        let receiver = schema.reserve_eqref_local(function);
        // A loop's general pack inlines the entire Number conversion. Keep
        // the reference check inline for local receivers and share its miss.
        if self.inline_packed_conversion()
            && matches!(method.base.expr, ExprIr::Identifier(_))
            && !self.has_packed_operand(method.base)
        {
            let value = schema.reserve_value_local(function);
            self.compile_expr_to_value(method.base, &value, function)?;
            self.emit_propagate_current_throw_if_needed(function);
            self.emit_pack_ref_value_to_eqref(&value, &receiver, function);
            value.clear(function);
        } else {
            self.emit_compile_expr_to_packed_eq(method.base, &receiver, function)?;
        }
        let callee = schema.reserve_eqref_local(function);
        // Keep the lowered binding in scope for the operands. The getter and
        // later argument effects cannot change either rooted snapshot.
        self.push_scope();
        let storage = self.allocate_packed_compiler_temporary_binding(&receiver, function);
        let BindingStorage::Local(id) = storage else {
            unreachable!()
        };
        self.binding_scopes
            .last_mut()
            .expect("operand scope")
            .insert(method.binding.to_owned(), storage);
        self.compile_packed_static_read(method.target, method.property, &callee, function)?;
        let result = self.emit_fixed_local_call(
            CalleeOperand::Packed(&callee),
            FixedReceiver::Packed(&receiver),
            method.arguments,
            None,
            output,
            function,
        );
        self.pop_scope();
        self.release_local_binding(id, function);
        callee.release(function);
        receiver.release(function);
        result
    }

    pub(crate) fn try_emit_method_to_value(
        &mut self,
        expression: &TypedExpr,
        output: &ValueLocals,
        function: &mut Function,
    ) -> Result<bool, EmitError> {
        let Some(method) = self.packed_method(expression) else {
            return Ok(false);
        };
        self.emit_packed_method(
            method,
            FixedCallOutput::Value(output, &CallContinuation::Continue),
            function,
        )?;
        Ok(true)
    }

    fn packed_call_operands<'ir>(
        &self,
        expression: &'ir TypedExpr,
    ) -> Option<(&'ir TypedExpr, &'ir [TypedExpr])> {
        let ExprIr::CallIndirect {
            callee,
            args,
            this_arg: None,
            direct_eval: None,
            static_regexp_compilation: None,
        } = &expression.expr
        else {
            return None;
        };
        self.can_emit_throwing_js_call().then_some((callee, args))
    }

    pub(crate) fn has_packed_call_result(&self, expression: &TypedExpr) -> bool {
        (self.can_emit_throwing_js_call() && self.packed_method(expression).is_some())
            || self
                .packed_call_operands(expression)
                .is_some_and(|(callee, args)| self.packed_binding_call(callee, args).is_some())
    }

    pub(crate) fn try_compile_packed_call(
        &mut self,
        expression: &TypedExpr,
        output: &EqRefLocal,
        function: &mut Function,
    ) -> Result<bool, EmitError> {
        if self.can_emit_throwing_js_call() {
            if let Some(method) = self.packed_method(expression) {
                self.emit_packed_method(method, FixedCallOutput::Packed(output), function)?;
                return Ok(true);
            }
        }
        let Some((callee, args)) = self.packed_call_operands(expression) else {
            return Ok(false);
        };
        self.try_emit_packed_binding_call(callee, args, FixedCallOutput::Packed(output), function)
    }

    pub(super) fn try_emit_packed_binding_call(
        &mut self,
        expression: &TypedExpr,
        arguments: &[TypedExpr],
        output: FixedCallOutput<'_>,
        function: &mut Function,
    ) -> Result<bool, EmitError> {
        let Some((storage, known)) = self.packed_binding_call(expression, arguments) else {
            return Ok(false);
        };
        // Snapshot before argument effects can replace the binding or run GC.
        let callee = self.runtime_schema().reserve_eqref_local(function);
        self.read_binding_to_packed_eq(storage, &callee, function)?;
        self.emit_propagate_current_throw_if_needed(function);
        self.emit_fixed_local_call(
            CalleeOperand::Packed(&callee),
            FixedReceiver::Implicit,
            arguments,
            known,
            output,
            function,
        )?;
        callee.release(function);
        Ok(true)
    }

    pub(super) fn try_emit_local_argument_call(
        &mut self,
        callee: &ValueLocals,
        receiver: Option<&ValueLocals>,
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
        if known_entry.is_some_and(|entry| !accepts_actuals(entry, arguments.len())) {
            // Its projected reads may observe surplus indexed arguments.
            return Ok(false);
        }
        if !fixed_local_arguments(arguments) {
            return Ok(false);
        }
        self.emit_fixed_local_call(
            CalleeOperand::Value(callee),
            receiver.map_or(FixedReceiver::Implicit, FixedReceiver::Value),
            arguments,
            known_target.zip(known_entry),
            FixedCallOutput::Value(output, continuation),
            function,
        )?;
        Ok(true)
    }

    fn emit_fixed_local_call(
        &mut self,
        callee: CalleeOperand<'_>,
        receiver: FixedReceiver<'_>,
        arguments: &[TypedExpr],
        known: Option<(&WasmFunctionMeta, &PlannedLocalArgumentsEntry)>,
        output: FixedCallOutput<'_>,
        function: &mut Function,
    ) -> Result<(), EmitError> {
        let schema = self.runtime_schema();
        let mut values = Vec::with_capacity(arguments.len());
        for argument in arguments {
            let value = schema.reserve_eqref_local(function);
            self.emit_compile_expr_to_packed_eq(argument, &value, function)?;
            // A later operand can call, allocate, or replace the source binding.
            // Keep both the actual callee and all preceding arguments rooted.
            values.push(value);
        }
        let receiver_eq = schema.reserve_eqref_local(function);
        match receiver {
            FixedReceiver::Value(value) => {
                self.emit_pack_ref_value_to_eqref(value, &receiver_eq, function)
            }
            FixedReceiver::Implicit => receiver_eq.set_undefined(schema, function),
            FixedReceiver::Packed(value) => receiver_eq.copy_from(value, function),
        }
        let references: Vec<_> = values.iter().collect();
        let continuation = match output {
            FixedCallOutput::Value(_, continuation) => continuation,
            FixedCallOutput::Packed(_) => &CallContinuation::Continue,
        };
        let packed_throwing =
            matches!(continuation, CallContinuation::Continue) && self.can_emit_throwing_js_call();
        let mut dispatch = |destination: LocalCallDestination<'_>, function: &mut Function| {
            if let Some((meta, planned)) = known.filter(|(_, entry)| entry.is_source()) {
                return self.emit_planned_local_argument_call(
                    callee,
                    &receiver_eq,
                    &references,
                    meta,
                    planned,
                    continuation,
                    destination,
                    function,
                );
            }
            if known.is_none()
                && (self.compact_source_operations()
                    || (self.is_source_body
                        && self.functions.share_non_loop_dispatch
                        && !self.in_static_property_loop()))
                && self.try_emit_shared_local_call(
                    callee,
                    &receiver_eq,
                    &references,
                    LocalCallThrowMode::PropagateIfAllowed,
                    continuation,
                    destination,
                    function,
                )?
            {
                return Ok(());
            }
            self.emit_unplanned_local_call(
                callee,
                &receiver_eq,
                &references,
                continuation,
                destination,
                function,
            )
        };
        match output {
            FixedCallOutput::Packed(out_eq) => {
                debug_assert!(packed_throwing);
                dispatch(LocalCallDestination::PackedThrowing(out_eq), function)?;
            }
            FixedCallOutput::Value(output, _) if packed_throwing => {
                let out_eq = schema.reserve_eqref_local(function);
                dispatch(LocalCallDestination::PackedThrowing(&out_eq), function)?;
                self.emit_unpack_eqref_fast_into_value(&out_eq, output, function);
                out_eq.release(function);
            }
            FixedCallOutput::Value(output, _) => {
                let result = schema.reserve_completion(function);
                dispatch(LocalCallDestination::Completion(&result), function)?;
                if matches!(continuation, CallContinuation::Continue) {
                    self.emit_propagate_pending_throw(&result, &[], function);
                    output.copy_from(result.value(), function);
                } else {
                    // Both the typed entry and the argv fallback tail-call.
                    function.instruction(&Instruction::Unreachable);
                }
                result.clear(function);
            }
        }
        receiver_eq.release(function);
        for value in values.into_iter().rev() {
            value.release(function);
        }
        Ok(())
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
            let value = schema.reserve_eqref_local(function);
            self.emit_compile_expr_to_packed_eq(argument, &value, function)?;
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
        let receiver_eq = schema.reserve_eqref_local(function);
        receiver_eq.copy_from(receiver.reference(), function);
        let new_target_eq = schema.reserve_eqref_local(function);
        new_target_eq.set_reference(&callable, schema, function);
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
        let inputs = LocalArgumentCallInputs::<ExtendedLocalArgumentsCallable>::new(
            &callable,
            &receiver_eq,
            &new_target_eq,
            &arguments,
            &caller_realm,
            self.current_program(),
        );
        let helper_base = self.runtime_helper_base()?;
        inputs.call_published_with_code_catching(
            &code,
            &entry,
            schema,
            Some(helper_base),
            result,
            function,
        );
        self.replace_current_realm(&caller_realm, function);
        new_target_eq.release(function);
        receiver_eq.release(function);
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
        let vector = self.emit_pre_evaluated_eq_arg_vector(&arguments, function);
        self.emit_function_or_proxy_construct_with_argv(callee, callee, &vector, result, function)?;
        vector.clear(function);
        self.pop_control(ControlFrameKind::Block);
        function.instruction(&Instruction::End);
        for value in values.into_iter().rev() {
            value.release(function);
        }
        Ok(true)
    }

    /// Tries the published fast entries before constructing the general argument vector.
    fn emit_unplanned_local_call(
        &mut self,
        callee: CalleeOperand<'_>,
        receiver: &EqRefLocal,
        arguments: &[&EqRefLocal],
        continuation: &CallContinuation,
        destination: LocalCallDestination<'_>,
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
            destination,
            function,
        );
        self.emit_local_argument_call_fallback(
            callee,
            receiver,
            arguments,
            continuation,
            destination,
            function,
        )?;
        self.pop_control(ControlFrameKind::Block);
        function.instruction(&Instruction::End);
        Ok(())
    }

    /// Share ordinary dispatch at these fixed arities for compact sites and
    /// cold misses of planned calls. Proper-tail transfers retain their own path.
    #[allow(clippy::too_many_arguments)]
    fn try_emit_shared_local_call(
        &mut self,
        callee: CalleeOperand<'_>,
        receiver: &EqRefLocal,
        arguments: &[&EqRefLocal],
        throw_mode: LocalCallThrowMode,
        continuation: &CallContinuation,
        destination: LocalCallDestination<'_>,
        function: &mut Function,
    ) -> Result<bool, EmitError> {
        use crate::runtime_helpers::{
            LocalCall0Arguments, LocalCall1Arguments, LocalCall2Arguments, LocalCall3Arguments,
        };

        if !matches!(continuation, CallContinuation::Continue) || arguments.len() > 3 {
            return Ok(false);
        }

        let schema = self.runtime_schema();
        let packed_callee = match callee {
            CalleeOperand::Packed(_) => None,
            CalleeOperand::Value(value) => {
                let eq = schema.reserve_eqref_local(function);
                self.emit_pack_ref_value_to_eqref(value, &eq, function);
                Some(eq)
            }
        };
        let callee_eq = match callee {
            CalleeOperand::Packed(eq) => eq,
            CalleeOperand::Value(_) => packed_callee.as_ref().unwrap(),
        };
        let realm = self.load_current_realm(function);
        let base = self.runtime_helper_base()?;
        macro_rules! call {
            ($row:ident $(, $arg:ident)*) => {{
                let args = $row::new(
                    callee_eq,
                    receiver,
                    $($arg,)*
                    &realm,
                    self.current_environment(),
                    self.current_program(),
                );
                match destination {
                    LocalCallDestination::PackedThrowing(out_eq) => {
                        schema.call_helper(args, base, function).store(out_eq, function);
                    }
                    LocalCallDestination::Completion(result) => {
                        if matches!(throw_mode, LocalCallThrowMode::PropagateIfAllowed)
                            && self.can_emit_throwing_js_call()
                        {
                            self.emit_call_eq_helper_value_or_propagate(args, result.value(), function)?;
                            result.set_kind(CompletionKind::Normal, function);
                            result.target().set_constant(0, function);
                        } else {
                            schema.call_eq_helper_catching(args, result, base, function);
                        }
                    }
                }
            }};
        }
        match arguments {
            [] => call!(LocalCall0Arguments),
            [first] => call!(LocalCall1Arguments, first),
            [first, second] => call!(LocalCall2Arguments, first, second),
            [first, second, third] => call!(LocalCall3Arguments, first, second, third),
            _ => unreachable!("checked arguments.len() <= 3"),
        }
        realm.clear(function);
        if let Some(eq) = packed_callee {
            eq.release(function);
        }
        Ok(true)
    }

    #[allow(clippy::too_many_arguments)]
    fn emit_planned_local_argument_call(
        &mut self,
        callee: CalleeOperand<'_>,
        receiver: &EqRefLocal,
        arguments: &[&EqRefLocal],
        meta: &WasmFunctionMeta,
        planned: &PlannedLocalArgumentsEntry,
        continuation: &CallContinuation,
        destination: LocalCallDestination<'_>,
        function: &mut Function,
    ) -> Result<(), EmitError> {
        let schema = self.runtime_schema();
        let done = self.open_frame(ControlFrameKind::Block, function);
        let fallback = self.open_frame(ControlFrameKind::Block, function);
        self.rarely_taken(fallback, function);
        let callable = schema.reserve_non_null_gc_local(function).initialize(
            callee.sealed_reference_or_branch::<FunctionObject>(
                schema,
                self.local_branch_label(fallback),
                function,
            ),
            function,
        );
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
                    destination,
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
                    destination,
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
                    destination,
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
                    destination,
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
            LocalCallThrowMode::PropagateIfAllowed,
            continuation,
            destination,
            function,
        )? {
            self.emit_local_argument_call_fallback(
                callee,
                receiver,
                arguments,
                continuation,
                destination,
                function,
            )?;
        }
        self.pop_control(ControlFrameKind::Block);
        function.instruction(&Instruction::End);
        Ok(())
    }

    fn emit_local_argument_call_fallback(
        &mut self,
        callee: CalleeOperand<'_>,
        receiver: &EqRefLocal,
        arguments: &[&EqRefLocal],
        continuation: &CallContinuation,
        destination: LocalCallDestination<'_>,
        function: &mut Function,
    ) -> Result<(), EmitError> {
        let schema = self.runtime_schema();
        let list = self.emit_pre_evaluated_eq_arg_vector(arguments, function);
        let unpacked_callee = match callee {
            CalleeOperand::Value(_) => None,
            CalleeOperand::Packed(eq) => {
                let value = schema.reserve_value_local(function);
                self.emit_unpack_eqref_into_value(eq, &value, function);
                Some(value)
            }
        };
        let callee_value = match callee {
            CalleeOperand::Value(value) => value,
            CalleeOperand::Packed(_) => unpacked_callee.as_ref().unwrap(),
        };
        let receiver_value = schema.reserve_value_local(function);
        self.emit_unpack_eqref_into_value(receiver, &receiver_value, function);
        match continuation {
            CallContinuation::Continue => match destination {
                LocalCallDestination::PackedThrowing(out_eq) => {
                    self.emit_function_or_proxy_call_with_argv_packed_throwing(
                        callee_value,
                        &receiver_value,
                        &list,
                        out_eq,
                        function,
                    )?;
                }
                LocalCallDestination::Completion(result) => {
                    self.emit_function_or_proxy_call_with_argv(
                        callee_value,
                        &receiver_value,
                        &list,
                        result,
                        function,
                    )?;
                }
            },
            CallContinuation::Return => {
                self.emit_prepared_tail_call(callee_value, &receiver_value, &list, function)?;
            }
        }
        receiver_value.clear(function);
        if let Some(value) = unpacked_callee {
            value.clear(function);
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
        let schema = self.runtime_schema();
        let handled = schema.reserve_i32_local(function);
        handled.set_constant(0, function);
        if LocalArgumentsArity::for_actuals(arguments.len()).is_some() {
            let receiver_eq = schema.reserve_eqref_local(function);
            self.emit_pack_value_to_eqref(receiver, &receiver_eq, function);
            let mut arg_eqs = Vec::with_capacity(arguments.len());
            for argument in arguments {
                let eq = schema.reserve_eqref_local(function);
                self.emit_pack_value_to_eqref(argument, &eq, function);
                arg_eqs.push(eq);
            }
            let arg_refs: Vec<_> = arg_eqs.iter().collect();
            self.emit_local_argument_probe(
                CalleeOperand::Value(callee),
                &receiver_eq,
                &arg_refs,
                LocalCallSuccess::SetFlag(handled),
                LocalCallThrowMode::CatchIntoCompletion,
                &CallContinuation::Continue,
                LocalCallDestination::Completion(result),
                function,
            );
            for eq in arg_eqs.into_iter().rev() {
                eq.release(function);
            }
            receiver_eq.release(function);
        }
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
        let schema = self.runtime_schema();
        let handled = schema.reserve_i32_local(function);
        handled.set_constant(0, function);
        if LocalArgumentsArity::for_actuals(arguments.len()).is_some() {
            let receiver_eq = schema.reserve_eqref_local(function);
            self.emit_pack_value_to_eqref(receiver, &receiver_eq, function);
            let mut arg_eqs = Vec::with_capacity(arguments.len());
            for argument in arguments {
                let eq = schema.reserve_eqref_local(function);
                self.emit_pack_value_to_eqref(argument, &eq, function);
                arg_eqs.push(eq);
            }
            let arg_refs: Vec<_> = arg_eqs.iter().collect();
            self.emit_local_argument_probe(
                CalleeOperand::Value(callee),
                &receiver_eq,
                &arg_refs,
                LocalCallSuccess::SetFlag(handled),
                LocalCallThrowMode::PropagateIfAllowed,
                continuation,
                LocalCallDestination::Completion(result),
                function,
            );
            for eq in arg_eqs.into_iter().rev() {
                eq.release(function);
            }
            receiver_eq.release(function);
        }
        Ok(handled)
    }

    #[allow(clippy::too_many_arguments)]
    fn emit_local_argument_probe(
        &mut self,
        callee: CalleeOperand<'_>,
        receiver: &EqRefLocal,
        arguments: &[&EqRefLocal],
        success: LocalCallSuccess,
        throw_mode: LocalCallThrowMode,
        continuation: &CallContinuation,
        destination: LocalCallDestination<'_>,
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
                    destination,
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
                    destination,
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
                    destination,
                    function,
                ),
            None => {}
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn emit_local_argument_call_values<R: LocalArgumentsCallableRole>(
        &mut self,
        callee: CalleeOperand<'_>,
        receiver: &EqRefLocal,
        arguments: &[&EqRefLocal],
        success: LocalCallSuccess,
        throw_mode: LocalCallThrowMode,
        continuation: &CallContinuation,
        destination: LocalCallDestination<'_>,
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
        let callable = schema.reserve_non_null_gc_local(function).initialize(
            callee.sealed_reference_or_branch::<FunctionObject>(
                schema,
                self.local_branch_label(not_function),
                function,
            ),
            function,
        );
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
            destination,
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
                throw_mode,
                continuation,
                fallback,
                destination,
                function,
            );
        }
        self.pop_control(ControlFrameKind::Block);
        function.instruction(&Instruction::End);
    }

    #[allow(clippy::too_many_arguments)]
    fn emit_bound_local_call_or_branch(
        &mut self,
        callee: CalleeOperand<'_>,
        arguments: &[&EqRefLocal],
        success: LocalCallSuccess,
        throw_mode: LocalCallThrowMode,
        continuation: &CallContinuation,
        fallback: ControlTarget,
        destination: LocalCallDestination<'_>,
        function: &mut Function,
    ) {
        use crate::runtime_helpers::{
            BoundLocalCall0Arguments, BoundLocalCall1Arguments, BoundLocalCall2Arguments,
            BoundLocalCall3Arguments,
        };
        let Some(base) = self.runtime_helper_base else {
            return;
        };
        if self.is_pruned_for_size()
            && !self.has_standard_builtin(StandardBuiltinId::FunctionPrototypeBind)
        {
            self.emit_branch_to_target(fallback, function);
            return;
        }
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
                let args = $row::new(
                    &bound,
                    $($arg,)*
                    &realm,
                    self.current_environment(),
                    self.current_program(),
                );
                match destination {
                    LocalCallDestination::PackedThrowing(out_eq) => {
                        schema.call_helper(args, base, function).store(out_eq, function);
                    }
                    LocalCallDestination::Completion(result) => {
                        if matches!(throw_mode, LocalCallThrowMode::PropagateIfAllowed)
                            && self.can_emit_throwing_js_call()
                        {
                            let packed = schema.reserve_eqref_local(function);
                            schema.call_helper(args, base, function).store(&packed, function);
                            self.emit_unpack_eqref_fast_into_value(&packed, result.value(), function);
                            packed.release(function);
                            result.set_kind(CompletionKind::Normal, function);
                            result.target().set_constant(0, function);
                        } else {
                            schema.call_eq_helper_catching(args, result, base, function);
                        }
                    }
                }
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
        arguments: &[&EqRefLocal],
        output: &EqRefLocal,
        function: &mut Function,
    ) -> Result<(), EmitError> {
        let schema = self.runtime_schema();
        let destination = LocalCallDestination::PackedThrowing(output);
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
                LocalCallThrowMode::PropagateIfAllowed,
                &CallContinuation::Continue,
                destination,
                function,
            );
        } else {
            let undefined = schema.reserve_eqref_local(function);
            undefined.set_undefined(schema, function);
            let call_target = LocalCallTarget {
                callable: &target,
                receiver: &undefined,
                arguments: &[],
            };
            self.emit_published_local_argument_call::<LocalArgumentsCallable>(
                &call_target,
                &code,
                LocalCallSuccess::Branch(done),
                LocalCallThrowMode::PropagateIfAllowed,
                &CallContinuation::Continue,
                destination,
                function,
            );
            undefined.release(function);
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
                self.emit_local_argument_callable_eq_or_branch(callee_arg, fallback, function);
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
                    LocalCallThrowMode::PropagateIfAllowed,
                    &CallContinuation::Continue,
                    destination,
                    function,
                );
            } else {
                let undefined = schema.reserve_eqref_local(function);
                undefined.set_undefined(schema, function);
                let call_target = LocalCallTarget {
                    callable: &target,
                    receiver: &undefined,
                    arguments: &[],
                };
                self.emit_published_local_argument_call::<LocalArgumentsCallable>(
                    &call_target,
                    &code,
                    LocalCallSuccess::Branch(done),
                    LocalCallThrowMode::PropagateIfAllowed,
                    &CallContinuation::Continue,
                    destination,
                    function,
                );
                undefined.release(function);
            }
            code.clear(function);
            target.clear(function);
            self.emit_branch_to_target(fallback, function);
            self.pop_control(ControlFrameKind::If);
            function.instruction(&Instruction::End);
        }

        // DirectBind: `fn.bind(thisArg)` with empty bound arguments.
        kind.load(function);
        function.instruction(&Instruction::I32Const(BoundFastCallKind::DirectBind.code()));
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
        let bound_this = schema.reserve_eqref_local(function);
        schema
            .field(BoundFunctionSchema::THIS_VALUE)
            .read(bound, schema, function)
            .store_eq(&bound_this, function);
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
                    LocalCallThrowMode::PropagateIfAllowed,
                    &CallContinuation::Continue,
                    destination,
                    function,
                );
            }
            Some(LocalArgumentsArity::Wide) => {
                self.emit_published_local_argument_call::<WideLocalArgumentsCallable>(
                    &call_target,
                    &code,
                    LocalCallSuccess::Branch(done),
                    LocalCallThrowMode::PropagateIfAllowed,
                    &CallContinuation::Continue,
                    destination,
                    function,
                );
            }
            _ => unreachable!("bound local call helper handles 0..=3 arguments"),
        }
        bound_this.release(function);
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
        let list = self.emit_pre_evaluated_eq_arg_vector(arguments, function);
        self.emit_function_or_proxy_call_with_argv_packed_throwing(
            &callee,
            &undefined_this,
            &list,
            output,
            function,
        )?;
        list.clear(function);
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

    fn emit_local_argument_callable_eq_or_branch(
        &self,
        callee: &EqRefLocal,
        fallback: ControlTarget,
        function: &mut Function,
    ) -> GcLocal<FunctionObject> {
        let schema = self.runtime_schema();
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
        destination: LocalCallDestination<'_>,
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
            destination,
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
                destination,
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
                destination,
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
        destination: LocalCallDestination<'_>,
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
            destination,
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
            destination,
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
        destination: LocalCallDestination<'_>,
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
                    target.callable,
                    target.receiver,
                    target.arguments,
                    &caller_realm,
                    self.current_program(),
                );
                let throwing = match destination {
                    LocalCallDestination::PackedThrowing(_) => true,
                    LocalCallDestination::Completion(_) => {
                        matches!(throw_mode, LocalCallThrowMode::PropagateIfAllowed)
                            && self.can_emit_throwing_js_call()
                    }
                };
                // Catch boundaries (`open_js_throw_catch_region`, `emit_eq_call_catching`,
                // `call_published_with_code_catching`, `call_*_helper_catching`) save and
                // restore `current_realm` on `$t0` unwind, so direct calls need no per-site
                // `try_table` wrapper.
                match destination {
                    LocalCallDestination::PackedThrowing(out_eq) => match entry {
                        LocalCallEntry::Planned { entry: planned, .. } => {
                            inputs.call_planned_eq(planned, schema, out_eq, function);
                        }
                        LocalCallEntry::Published { entry, code } => {
                            inputs
                                .call_published_with_code_eq(code, entry, schema, out_eq, function);
                        }
                    },
                    LocalCallDestination::Completion(result) if throwing => match entry {
                        LocalCallEntry::Planned { entry: planned, .. } => {
                            inputs.call_planned_value(
                                planned,
                                schema,
                                self.runtime_helper_base,
                                result.value(),
                                function,
                            );
                        }
                        LocalCallEntry::Published { entry, code } => {
                            inputs.call_published_with_code_value(
                                code,
                                entry,
                                schema,
                                self.runtime_helper_base,
                                result.value(),
                                function,
                            );
                        }
                    },
                    LocalCallDestination::Completion(result) => {
                        let helper_base = self.runtime_helper_base;
                        match entry {
                            LocalCallEntry::Planned { entry: planned, .. } => {
                                inputs.call_planned_catching(
                                    planned,
                                    schema,
                                    helper_base,
                                    result,
                                    function,
                                );
                            }
                            LocalCallEntry::Published { entry, code } => {
                                inputs.call_published_with_code_catching(
                                    code,
                                    entry,
                                    schema,
                                    helper_base,
                                    result,
                                    function,
                                );
                            }
                        }
                    }
                }
                if let LocalCallDestination::Completion(result) = destination {
                    if throwing {
                        result.set_kind(CompletionKind::Normal, function);
                        function.instruction(&Instruction::I32Const(0));
                        result.target().store(function);
                    }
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
                    self.is_eq_return_abi(),
                    "local-argument proper tail calls require an EqRef-ABI caller"
                );
                // The frame-local program owner survives lexical unwind.
                // Operand evaluation and the entry guard are complete.
                self.emit_retire_tail_call_activation(function);
                self.emit_change_call_realm(&caller_realm, &realm, function);
                let inputs = LocalArgumentCallInputs::<R>::call(
                    target.callable,
                    target.receiver,
                    target.arguments,
                    &caller_realm,
                    self.current_program(),
                );
                match entry {
                    LocalCallEntry::Planned { entry: planned, .. } => {
                        inputs.return_call_planned(planned, schema, function)
                    }
                    LocalCallEntry::Published { entry, code } => {
                        inputs.return_call_published_with_code(code, entry, schema, function)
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
    receiver: &'a EqRefLocal,
    arguments: &'a [&'a EqRefLocal],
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
                let output = self.runtime_schema().reserve_eqref_local(&mut function);
                self.emit_unplanned_local_call(
                    CalleeOperand::Packed(&parameters.callee),
                    &parameters.this_value,
                    &[$(&parameters.$argument),*],
                    &CallContinuation::Continue,
                    LocalCallDestination::PackedThrowing(&output),
                    &mut function,
                )?;
                output.load(&mut function);
                output.release(&mut function);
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
                let schema = self.runtime_schema();
                let output = schema.reserve_eqref_local(&mut function);
                schema.emit_native_recursion_exhausted_i32(&mut function);
                self.open_frame(ControlFrameKind::If, &mut function);
                function.rarely_reached();
                let overflow = schema.reserve_completion(&mut function);
                self.emit_throw_runtime_error(
                    NativeErrorKind::RangeError,
                    RuntimeErrorMessage::MAXIMUM_NATIVE_RECURSION_DEPTH_EXCEEDED,
                    &overflow,
                    &mut function,
                )?;
                self.emit_js_throw_value(overflow.value(), &mut function);
                overflow.clear(&mut function);
                function.instruction(&Instruction::Else);
                schema.emit_native_recursion_counted(&mut function, |function| {
                    self.emit_bound_local_call_dispatch(
                        &parameters.bound,
                        &[$(&parameters.$argument),*],
                        &output,
                        function,
                    )
                })?;
                self.pop_control(ControlFrameKind::If);
                function.instruction(&Instruction::End);
                output.load(&mut function);
                output.release(&mut function);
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
