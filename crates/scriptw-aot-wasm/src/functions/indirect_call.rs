use super::builtin_entry_guard::{IntrinsicMethodReadTarget, IntrinsicMethodReceiver};
use super::guarded_builtin_call::GuardedBuiltinCall1;
use super::guarded_string_call::GuardedStringCall;
use super::*;
use crate::gc_types::{
    ExecutableCodeKind, ExecutableCodeSchema, FunctionContext, FunctionContextSchema,
    FunctionObject, FunctionObjectSchema, GcI32Constant, GcLocal, GcNullability, I32Local,
    RealmRecord, SourceDepthOverflow, ValueLocals,
};
use crate::planning::static_member;
use crate::runtime_helpers::{
    JsonParseGuarded1Arguments, JsonStringifyGuarded1Arguments, MapGetGuardedArguments,
    MapSetGuardedArguments, NumberIsFiniteGuarded1Arguments, NumberIsIntegerGuarded1Arguments,
    ObjectHasOwnGuarded2Arguments, StringCoerceGuarded1Arguments,
};
use scriptw_ir::{SmallInlineBodyIr, SmallInlineEffects, SmallInlineInitializationIr};

/// Indexed member-call callees per body that get the inline probe.
const INLINE_INDEXED_CALLEE_SITES: u32 = 32;
/// Source bodies and indexed callee probes share the per-body code-size budget.
pub(super) const INLINE_SMALL_SOURCE_SITES: u32 = 8;
const INLINE_SMALL_SOURCE_MAX_ARGUMENTS: usize = 6;

impl FunctionBuilder<'_> {
    /// Give the intrinsic guards and virtual callback planner first refusal.
    /// This only selects an emitter. Every method still performs its live Get.
    pub(super) fn has_specialized_method_call(&self, name: &str, args: &[TypedExpr]) -> bool {
        use crate::intrinsics::IntrinsicPropertyLayoutId as Layout;
        // Array iteration and virtual captures both require a literal
        // callback. A method name alone says nothing about the receiver.
        matches!(
            args.first().map(|arg| &arg.expr),
            Some(ExprIr::FunctionValue(_))
        ) || matches!(name, "call" | "get" | "set" | "push" | "join")
            || [
                Layout::Math,
                Layout::Json,
                Layout::ArrayConstructor,
                Layout::StringPrototype,
                Layout::NumberConstructor,
                Layout::ObjectConstructor,
            ]
            .iter()
            .any(|id| {
                self.strings
                    .intrinsic_named_data_property(*id, name)
                    .is_some()
            })
    }

    pub(crate) fn emit_indirect_call(
        &mut self,
        callee_expression: &TypedExpr,
        this_expression: Option<&TypedExpr>,
        arguments: &[TypedExpr],
        static_regexp_compilation: Option<&StaticRegExpCompilation>,
        direct_eval: Option<&scriptw_ir::DirectEvalContextIr>,
        continuation: &CallContinuation,
        output: &ValueLocals,
        function: &mut Function,
    ) -> Result<(), EmitError> {
        if let Some(context) = direct_eval {
            return self.emit_direct_eval_call(
                context,
                callee_expression,
                this_expression,
                arguments,
                continuation,
                output,
                function,
            );
        }
        // Static regexp annotations have already populated the native program
        // cache during StringPool planning. Only the actual native constructor
        // may use that cache after it performs its own argument coercions.
        if matches!(continuation, CallContinuation::Continue)
            && arguments.is_empty()
            && static_regexp_compilation.is_none()
            && self
                .current_function_meta()
                .is_some_and(|meta| meta.protocol().class_kind() == ClassFunctionKind::Constructor)
        {
            if let (ExprIr::FunctionValue(id), Some(this_expression)) =
                (&callee_expression.expr, this_expression)
            {
                if matches!(this_expression.expr, ExprIr::This) {
                    if let Some(meta) = self.functions.get(id).cloned().filter(|meta| {
                        meta.class_element_execution_kind
                            == ClassElementExecutionKind::InstanceFieldInitializer
                    }) {
                        let schema = self.runtime_schema();
                        let context = schema
                            .reserve_gc_local::<FunctionContext, _>(function)
                            .initialize(
                                self.body_entry_locals()
                                    .expect("class initializer owns its body entry")
                                    .function_context()
                                    .expect("class initializer owns its captures")
                                    .load(schema, function),
                                function,
                            );
                        let receiver = schema.reserve_value_local(function);
                        self.compile_expr_to_value(this_expression, &receiver, function)?;
                        let result = schema.reserve_completion(function);
                        self.emit_direct_class_element_js_call(
                            &meta,
                            &context,
                            Some(&receiver),
                            &[],
                            &result,
                            function,
                        )?;
                        self.emit_propagate_pending_throw(&result, &[], function);
                        output.copy_from(result.value(), function);
                        result.clear(function);
                        receiver.clear(function);
                        context.clear(function);
                        return Ok(());
                    }
                }
            }
        }
        let fixed_member = matches!(continuation, CallContinuation::Continue)
            && this_expression.is_some()
            && arguments.iter().all(|arg| {
                !matches!(
                    arg.expr,
                    ExprIr::SpreadArgument(_) | ExprIr::CapturedArgumentList(_)
                )
            });
        if let (true, Some(this), Some((target, name))) = (
            fixed_member,
            this_expression,
            static_member(callee_expression),
        ) {
            if let Some(kind) = super::packed_hof_call::PackedHof::named(name) {
                if self.try_emit_packed_array_hof_call(
                    kind,
                    name,
                    target,
                    this,
                    callee_expression,
                    arguments,
                    output,
                    function,
                )? {
                    return Ok(());
                }
            }
        }
        if this_expression.is_none()
            && static_regexp_compilation.is_none()
            && self.try_emit_packed_binding_call(
                callee_expression,
                arguments,
                super::local_argument_call::FixedCallOutput::Value(output, continuation),
                function,
            )?
        {
            return Ok(());
        }
        if self.try_emit_pre_evaluated_stable_global_call(
            callee_expression,
            this_expression,
            arguments,
            continuation,
            output,
            function,
        )? {
            return Ok(());
        }
        let schema = self.runtime_schema();
        let callee = schema.reserve_value_local(function);
        let receiver = schema.reserve_value_local(function);
        let guarded_method = (fixed_member && !self.compact_source_operations())
            .then(|| GuardedStaticMethod::of(callee_expression, arguments.len()))
            .flatten();
        let guarded_method = guarded_method.filter(|site| {
            site.map_name().is_none()
                || self.functions.property_access == crate::planning::ProgramPropertyAccess::Inline
        });
        let cached_read = static_member(callee_expression).and_then(|(target, name)| {
            if !fixed_member
                || self.functions.property_access != crate::planning::ProgramPropertyAccess::Inline
                || self.compact_source_operations()
            {
                return None;
            }
            let same_receiver = this_expression.is_some_and(|this| {
                matches!(
                    (&target.expr, &this.expr),
                    (ExprIr::Identifier(a), ExprIr::Identifier(b)) if a == b
                )
            });
            let single = |owner: IntrinsicMethodReceiver,
                          proven: Option<StandardBuiltinId>,
                          proves_map: bool| {
                let property = self
                    .strings
                    .intrinsic_named_data_property(owner.layout(), name)?;
                Some((
                    IntrinsicMethodReadTarget::Single {
                        owner,
                        property,
                        require_current_realm: proven.is_some(),
                    },
                    proven,
                    proves_map && same_receiver,
                    target,
                    name,
                ))
            };
            match (guarded_method, name, arguments.len()) {
                (Some(GuardedStaticMethod::MapGet), _, _) => single(
                    IntrinsicMethodReceiver::MapPrototype,
                    Some(StandardBuiltinId::MapPrototypeGet),
                    true,
                ),
                (Some(GuardedStaticMethod::MapSet), _, _) => single(
                    IntrinsicMethodReceiver::MapPrototype,
                    Some(StandardBuiltinId::MapPrototypeSet),
                    true,
                ),
                (Some(GuardedStaticMethod::ObjectHasOwn), _, _) => {
                    single(IntrinsicMethodReceiver::ObjectConstructor, None, false)
                }
                (
                    Some(
                        GuardedStaticMethod::NumberIsInteger | GuardedStaticMethod::NumberIsFinite,
                    ),
                    _,
                    _,
                ) => single(IntrinsicMethodReceiver::NumberConstructor, None, false),
                (_, "floor", 1) if target.possible_kinds.contains(ValueKind::Object) => single(
                    IntrinsicMethodReceiver::Math,
                    Some(StandardBuiltinId::MathFloor),
                    false,
                ),
                (_, "ceil", 1) if target.possible_kinds.contains(ValueKind::Object) => single(
                    IntrinsicMethodReceiver::Math,
                    Some(StandardBuiltinId::MathCeil),
                    false,
                ),
                (_, "trunc", 1) if target.possible_kinds.contains(ValueKind::Object) => single(
                    IntrinsicMethodReceiver::Math,
                    Some(StandardBuiltinId::MathTrunc),
                    false,
                ),
                (_, "abs", 1) if target.possible_kinds.contains(ValueKind::Object) => single(
                    IntrinsicMethodReceiver::Math,
                    Some(StandardBuiltinId::MathAbs),
                    false,
                ),
                (_, "sqrt", 1) if target.possible_kinds.contains(ValueKind::Object) => single(
                    IntrinsicMethodReceiver::Math,
                    Some(StandardBuiltinId::MathSqrt),
                    false,
                ),
                (_, "min", 2) if target.possible_kinds.contains(ValueKind::Object) => single(
                    IntrinsicMethodReceiver::Math,
                    Some(StandardBuiltinId::MathMin),
                    false,
                ),
                (_, "max", 2) if target.possible_kinds.contains(ValueKind::Object) => single(
                    IntrinsicMethodReceiver::Math,
                    Some(StandardBuiltinId::MathMax),
                    false,
                ),
                (_, "stringify" | "parse", _)
                    if target.possible_kinds.contains(ValueKind::Object) =>
                {
                    single(IntrinsicMethodReceiver::Json, None, false)
                }
                (_, "push", 1..=8) if target.possible_kinds.contains(ValueKind::Array) => single(
                    IntrinsicMethodReceiver::ArrayPrototype,
                    Some(StandardBuiltinId::ArrayPrototypePush),
                    false,
                ),
                (_, "trim" | "toLowerCase", 0) | (_, "split" | "endsWith", 1)
                    if target.possible_kinds.contains(ValueKind::String) =>
                {
                    single(IntrinsicMethodReceiver::StringPrototype, None, false)
                }
                (_, "indexOf", 1) | (_, "slice", 1 | 2) => {
                    let may_be_string = target.possible_kinds.contains(ValueKind::String);
                    let may_be_array = target.possible_kinds.contains(ValueKind::Array);
                    match (may_be_string, may_be_array) {
                        (true, true) => {
                            let string_property = self.strings.intrinsic_named_data_property(
                                IntrinsicMethodReceiver::StringPrototype.layout(),
                                name,
                            );
                            let array_property = self.strings.intrinsic_named_data_property(
                                IntrinsicMethodReceiver::ArrayPrototype.layout(),
                                name,
                            );
                            match (string_property, array_property) {
                                (Some(string_property), Some(array_property)) => Some((
                                    IntrinsicMethodReadTarget::StringOrArray {
                                        string_property,
                                        array_property,
                                    },
                                    None,
                                    false,
                                    target,
                                    name,
                                )),
                                (Some(property), None) => Some((
                                    IntrinsicMethodReadTarget::Single {
                                        owner: IntrinsicMethodReceiver::StringPrototype,
                                        property,
                                        require_current_realm: false,
                                    },
                                    None,
                                    false,
                                    target,
                                    name,
                                )),
                                (None, Some(property)) => Some((
                                    IntrinsicMethodReadTarget::Single {
                                        owner: IntrinsicMethodReceiver::ArrayPrototype,
                                        property,
                                        require_current_realm: false,
                                    },
                                    None,
                                    false,
                                    target,
                                    name,
                                )),
                                (None, None) => None,
                            }
                        }
                        (true, false) => {
                            single(IntrinsicMethodReceiver::StringPrototype, None, false)
                        }
                        (false, true) => {
                            single(IntrinsicMethodReceiver::ArrayPrototype, None, false)
                        }
                        (false, false) => None,
                    }
                }
                _ => None,
            }
        });
        let proven_callee =
            if let Some((plan, proven_builtin, proves_map_receiver, target, name)) = cached_read {
                let proven_local = proven_builtin.map(|_| schema.reserve_i32_local(function));
                self.compile_intrinsic_method_read(
                    plan,
                    callee_expression,
                    target,
                    name,
                    &callee,
                    proven_local,
                    function,
                )?;
                proven_builtin
                    .zip(proven_local)
                    .map(|(builtin, proven)| ProvenIntrinsicCallee {
                        builtin,
                        proven,
                        proves_map_receiver,
                    })
            } else {
                self.compile_callee_to_value(callee_expression, &callee, function)?;
                None
            };
        let release_proven = |proven_callee: Option<ProvenIntrinsicCallee>,
                              function: &mut Function| {
            if let Some(proven) = proven_callee {
                schema.release_i32_local(proven.proven, function);
            }
        };
        self.emit_propagate_current_throw_if_needed(function);
        match this_expression {
            Some(expression) => {
                self.compile_expr_to_value(expression, &receiver, function)?;
                self.emit_propagate_current_throw_if_needed(function);
            }
            None => receiver.set_undefined(function),
        }
        if fixed_member
            && self.emit_virtual_hof_miss_from_locals(
                &callee, &receiver, arguments, output, function,
            )?
        {
            release_proven(proven_callee, function);
            receiver.clear(function);
            callee.clear(function);
            return Ok(());
        }
        if this_expression.is_none()
            && self.try_emit_decode_uri_component_plus_to_space(
                &callee,
                callee_expression,
                arguments,
                continuation,
                output,
                function,
            )?
        {
            release_proven(proven_callee, function);
            receiver.clear(function);
            callee.clear(function);
            return Ok(());
        }
        if let Some(site) = guarded_method {
            let known_map = matches!(
                callee_expression
                    .function_targets
                    .exact_single_target()
                    .and_then(|id| StandardBuiltinId::from_function_id(id)),
                Some(StandardBuiltinId::MapPrototypeGet | StandardBuiltinId::MapPrototypeSet)
            );
            let proven_map = proven_callee
                .filter(|proven| proven.proves_map_receiver)
                .map(|proven| proven.proven);
            site.emit(
                self, &callee, &receiver, arguments, known_map, proven_map, output, function,
            )?;
            release_proven(proven_callee, function);
            receiver.clear(function);
            callee.clear(function);
            return Ok(());
        }
        let targets = callee_expression.function_targets.known_targets();
        let known_target = if targets.len() == 1 {
            targets
                .iter()
                .next()
                .and_then(|id| self.functions.get(id))
                .cloned()
        } else {
            None
        };
        // A constant RegExp site binds its compile-time program only when the
        // actual callee is this Realm's %RegExp%; any other callee takes the
        // original dispatch with the same (effect-free, literal) operands.
        // A tail continuation admits it too: the bound allocation runs no
        // user code, its value returns normally, and a miss keeps the proper
        // tail call.
        if let Some(site) = crate::expressions::ConstantRegExpConstructionSite::of(
            callee_expression,
            arguments,
            static_regexp_compilation,
        ) {
            let handled = self
                .emit_constant_regexp_construction_if_intrinsic(&callee, &site, output, function)?;
            handled.load(function);
            function.instruction(&Instruction::I32Eqz);
            self.open_frame(ControlFrameKind::If, function);
            self.emit_indirect_call_from_locals_with_known_target(
                &callee,
                this_expression.map(|_| &receiver),
                arguments,
                known_target.as_ref(),
                continuation,
                output,
                function,
            )?;
            self.pop_control(ControlFrameKind::If);
            function.instruction(&Instruction::End);
            self.runtime_schema().release_i32_local(handled, function);
            release_proven(proven_callee, function);
            receiver.clear(function);
            callee.clear(function);
            return Ok(());
        }
        if let Some(meta) = &known_target {
            if self.try_emit_known_leaf_call_from_locals(
                meta,
                &callee,
                &receiver,
                arguments,
                continuation,
                output,
                function,
            )? {
                release_proven(proven_callee, function);
                receiver.clear(function);
                callee.clear(function);
                return Ok(());
            }
            if let Some(plan) = meta
                .constant_leaf
                .as_ref()
                .and_then(|plan| plan.small_source())
            {
                if matches!(callee_expression.expr, ExprIr::Identifier(_))
                    && this_expression.is_none()
                    && callee_expression
                        .function_targets
                        .proves_closed_local_call()
                    && (plan.effects() == SmallInlineEffects::Closed
                        || (self.planned_entry().is_some_and(|entry| {
                            matches!(
                                entry.source_body_owner(),
                                Some(crate::function_layout::SourceBodyOwner::Program)
                            )
                        }) && (matches!(continuation, CallContinuation::Continue)
                            || (self.strict && self.source_activation.is_some()))))
                    && self.inline_indexed_callee_sites < INLINE_SMALL_SOURCE_SITES
                    && arguments.len() <= INLINE_SMALL_SOURCE_MAX_ARGUMENTS
                    && arguments.iter().all(|argument| {
                        !matches!(
                            argument.expr,
                            ExprIr::SpreadArgument(_) | ExprIr::CapturedArgumentList(_)
                        )
                    })
                {
                    self.inline_indexed_callee_sites += 1;
                    self.emit_small_source_call(
                        meta,
                        plan,
                        &callee,
                        &receiver,
                        arguments,
                        continuation,
                        output,
                        function,
                    )?;
                    release_proven(proven_callee, function);
                    receiver.clear(function);
                    callee.clear(function);
                    if plan.effects() == SmallInlineEffects::StrictActivation {
                        self.emit_propagate_current_throw_if_needed(function);
                    }
                    return Ok(());
                }
            }
        }
        if this_expression.is_none()
            && matches!(continuation, CallContinuation::Continue)
            && self.try_emit_stable_global_call(
                callee_expression,
                &callee,
                arguments,
                output,
                function,
            )?
        {
            release_proven(proven_callee, function);
            receiver.clear(function);
            callee.clear(function);
            return Ok(());
        }
        let targets_builtin = |builtin| {
            targets
                .iter()
                .any(|id| StandardBuiltinId::from_function_id(id) == Some(builtin))
        };
        let has_member_name = |name: &str| {
            this_expression.is_some() && callee_reads_static_property(callee_expression, name)
        };
        if let Some((site, argument)) = GuardedBuiltinCall1::nominate(
            callee_expression,
            this_expression.is_some(),
            arguments,
            continuation,
        ) {
            if !self.compact_source_operations()
                || matches!(site, GuardedBuiltinCall1::JsonStringify)
            {
                site.emit(self, &callee, &receiver, argument, output, function)?;
                release_proven(proven_callee, function);
                receiver.clear(function);
                callee.clear(function);
                return Ok(());
            }
        }
        let known_packed_push = targets_builtin(StandardBuiltinId::ArrayPrototypePush);
        let packed_push_candidate = known_packed_push || has_member_name("push");
        let shared_push =
            arguments.len() == 1 && matches!(continuation, CallContinuation::Continue);
        if packed_push_candidate
            && (known_packed_push || shared_push)
            && self.try_emit_packed_array_push_call(
                &callee,
                &receiver,
                arguments,
                proven_callee.and_then(|p| p.local_for(StandardBuiltinId::ArrayPrototypePush)),
                continuation,
                output,
                function,
            )?
        {
            release_proven(proven_callee, function);
            receiver.clear(function);
            callee.clear(function);
            return Ok(());
        }
        let receiver_may_be_string = this_expression
            .is_some_and(|expression| expression.possible_kinds.contains(ValueKind::String));
        let receiver_may_be_non_string = this_expression.is_none_or(|expression| {
            !expression
                .possible_kinds
                .is_subset_of(scriptw_ir::KindSet::from_kind(ValueKind::String))
        });
        if let Some(site) = GuardedStringCall::nominate(arguments.len(), |builtin, name| {
            targets_builtin(builtin) || (receiver_may_be_string && has_member_name(name))
        }) {
            if site.try_emit(
                self,
                &callee,
                &receiver,
                receiver_may_be_non_string,
                arguments,
                continuation,
                output,
                function,
            )? {
                release_proven(proven_callee, function);
                receiver.clear(function);
                callee.clear(function);
                return Ok(());
            }
        }
        let packed_join_candidate = targets.iter().any(|id| {
            StandardBuiltinId::from_function_id(id) == Some(StandardBuiltinId::ArrayPrototypeJoin)
        });
        if packed_join_candidate
            && self.try_emit_packed_array_join_call(
                &callee,
                &receiver,
                arguments,
                continuation,
                output,
                function,
            )?
        {
            release_proven(proven_callee, function);
            receiver.clear(function);
            callee.clear(function);
            return Ok(());
        }
        // Target knowledge or `x.imul(...)` syntax selects a candidate only.
        // The actual once-read callee and evaluated operands still prove the
        // guarded route at runtime. Syntax matters where the receiver has no
        // static facts, e.g. a module's `Math`, which resolves through the
        // live global environment rather than the script's global property
        // facts.
        let numeric_imul_candidate = callee_expression
            .function_targets
            .known_targets()
            .iter()
            .any(|id| StandardBuiltinId::from_function_id(id) == Some(StandardBuiltinId::MathImul))
            || callee_reads_static_property(callee_expression, "imul");
        let numeric_math_unary_candidate = [
            (StandardBuiltinId::MathFloor, "floor"),
            (StandardBuiltinId::MathCeil, "ceil"),
            (StandardBuiltinId::MathTrunc, "trunc"),
            (StandardBuiltinId::MathAbs, "abs"),
            (StandardBuiltinId::MathSqrt, "sqrt"),
        ]
        .into_iter()
        .find(|(builtin, name)| {
            targets
                .iter()
                .any(|id| StandardBuiltinId::from_function_id(id) == Some(*builtin))
                || callee_reads_static_property(callee_expression, name)
        })
        .map(|(builtin, _)| builtin);
        let numeric_math_binary_candidate = [
            (StandardBuiltinId::MathMin, "min"),
            (StandardBuiltinId::MathMax, "max"),
        ]
        .into_iter()
        .find(|(builtin, name)| {
            targets
                .iter()
                .any(|id| StandardBuiltinId::from_function_id(id) == Some(*builtin))
                || callee_reads_static_property(callee_expression, name)
        })
        .map(|(builtin, _)| builtin);
        let string_constructor_candidate = !self.compact_source_operations()
            && (targets.iter().any(|id| {
                StandardBuiltinId::from_function_id(id)
                    == Some(StandardBuiltinId::StringConstructor)
            }) || callee_nominates_identifier(callee_expression, "String"));
        let number_constructor_candidate = !self.compact_source_operations()
            && (targets.iter().any(|id| {
                StandardBuiltinId::from_function_id(id)
                    == Some(StandardBuiltinId::NumberConstructor)
            }) || callee_nominates_identifier(callee_expression, "Number"));
        let array_is_array_candidate = !self.compact_source_operations()
            && (targets.iter().any(|id| {
                StandardBuiltinId::from_function_id(id) == Some(StandardBuiltinId::ArrayIsArray)
            }) || callee_reads_static_property(callee_expression, "isArray"));
        let weak_map_get_candidate = this_expression.is_some()
            && (targets.iter().any(|id| {
                StandardBuiltinId::from_function_id(id)
                    == Some(StandardBuiltinId::WeakMapPrototypeGet)
            }) || callee_reads_static_property(callee_expression, "get"));
        let weak_map_set_candidate = this_expression.is_some()
            && (targets.iter().any(|id| {
                StandardBuiltinId::from_function_id(id)
                    == Some(StandardBuiltinId::WeakMapPrototypeSet)
            }) || callee_reads_static_property(callee_expression, "set"));
        // `x.call(...)` syntax or target knowledge only nominates the
        // forwarding guard; the actual callee's code identity decides, with
        // these once-evaluated operands.
        let call_forwarding_candidate = !self.compact_source_operations()
            && this_expression.is_some()
            && (targets.iter().any(|id| {
                StandardBuiltinId::from_function_id(id)
                    == Some(StandardBuiltinId::FunctionPrototypeCall)
            }) || callee_reads_static_property(callee_expression, "call"));
        if (!numeric_imul_candidate
            || !self.try_emit_numeric_imul_call(
                &callee,
                &receiver,
                arguments,
                continuation,
                output,
                function,
            )?)
            && numeric_math_unary_candidate
                .map(|builtin| {
                    self.try_emit_numeric_math_unary_call(
                        &callee,
                        &receiver,
                        arguments,
                        builtin,
                        proven_callee.and_then(|p| p.local_for(builtin)),
                        continuation,
                        output,
                        function,
                    )
                })
                .transpose()?
                != Some(true)
            && numeric_math_binary_candidate
                .map(|builtin| {
                    self.try_emit_numeric_math_binary_call(
                        &callee,
                        &receiver,
                        arguments,
                        builtin,
                        proven_callee.and_then(|p| p.local_for(builtin)),
                        continuation,
                        output,
                        function,
                    )
                })
                .transpose()?
                != Some(true)
            && (!string_constructor_candidate
                || !self.try_emit_string_constructor_call(
                    &callee,
                    &receiver,
                    arguments,
                    continuation,
                    output,
                    function,
                )?)
            && (!number_constructor_candidate
                || !self.try_emit_number_constructor_call(
                    &callee,
                    &receiver,
                    arguments,
                    continuation,
                    output,
                    function,
                )?)
            && (!array_is_array_candidate
                || !self.try_emit_array_is_array_call(
                    &callee,
                    &receiver,
                    arguments,
                    continuation,
                    output,
                    function,
                )?)
            && (!weak_map_get_candidate
                || !self.try_emit_weak_map_get_call(
                    &callee,
                    &receiver,
                    arguments,
                    continuation,
                    output,
                    function,
                )?)
            && (!weak_map_set_candidate
                || !self.try_emit_weak_map_set_call(
                    &callee,
                    &receiver,
                    arguments,
                    continuation,
                    output,
                    function,
                )?)
            && (!call_forwarding_candidate
                || !self.try_emit_function_call_forwarding(
                    &callee,
                    &receiver,
                    arguments,
                    continuation,
                    output,
                    function,
                )?)
        {
            // A declaration is only a prediction for a mutable global read.
            // Keep it out of the leaf and small-source paths above.
            let guarded_target = known_target.or_else(|| {
                if this_expression.is_some() {
                    return None;
                }
                match &callee_expression.expr {
                    ExprIr::GlobalIdentifierRead { name } | ExprIr::GlobalPropertyRead { name } => {
                        self.nominate_global_source_call(name).cloned()
                    }
                    _ => None,
                }
            });
            self.emit_indirect_call_from_locals_with_known_target(
                &callee,
                this_expression.map(|_| &receiver),
                arguments,
                guarded_target.as_ref(),
                continuation,
                output,
                function,
            )?;
        }
        release_proven(proven_callee, function);
        receiver.clear(function);
        callee.clear(function);
        Ok(())
    }

    /// Proves that `value` is a sealed `FunctionObject` whose immutable code
    /// identifies the standard builtin `builtin` of any Realm, branching to
    /// `miss` otherwise. Proxies, bound functions, wrappers, and source
    /// functions fail.
    pub(super) fn emit_standard_builtin_or_branch(
        &self,
        value: &ValueLocals,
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

    /// Proves that `value` is a sealed `FunctionObject` whose immutable code
    /// identifies `builtin` and whose defining Realm is `realm`, returning the
    /// narrowed callable or branching to `miss`.
    pub(super) fn emit_realm_standard_builtin_callable_or_branch(
        &self,
        value: &ValueLocals,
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

    /// Proves `value` is `realm`'s canonical `builtin`, branching to `miss`.
    pub(super) fn emit_realm_standard_builtin_or_branch(
        &self,
        value: &ValueLocals,
        builtin: StandardBuiltinId,
        realm: &GcLocal<RealmRecord>,
        miss: ControlTarget,
        function: &mut Function,
    ) {
        let callable = self
            .emit_realm_standard_builtin_callable_or_branch(value, builtin, realm, miss, function);
        callable.clear(function);
    }

    /// Proves `value` is the current execution Realm's canonical `builtin`,
    /// branching to `miss`.
    pub(super) fn emit_current_native_builtin_or_branch(
        &self,
        value: &ValueLocals,
        builtin: StandardBuiltinId,
        miss: ControlTarget,
        function: &mut Function,
    ) {
        let realm = self.load_current_realm(function);
        self.emit_realm_standard_builtin_or_branch(value, builtin, &realm, miss, function);
        realm.clear(function);
    }

    /// Dispatches once-evaluated operands through the typed local-arguments
    /// entry first, falling back to argv dispatch only when the actual callee
    /// lacks a matching local entry. Preserves proper tail calls for
    /// `CallContinuation::Return`.
    pub(crate) fn emit_pre_evaluated_fallback_call(
        &mut self,
        callee: &ValueLocals,
        receiver: &ValueLocals,
        arguments: &[&ValueLocals],
        continuation: &CallContinuation,
        output: &ValueLocals,
        function: &mut Function,
    ) -> Result<(), EmitError> {
        let schema = self.runtime_schema();
        let result = schema.reserve_completion(function);
        let entered = self.emit_local_argument_call_values_for_count(
            callee,
            receiver,
            arguments,
            continuation,
            &result,
            function,
        )?;
        entered.load(function);
        function.instruction(&Instruction::I32Eqz);
        self.open_frame(ControlFrameKind::If, function);
        let list = self.emit_pre_evaluated_arg_vector(arguments, function);
        match continuation {
            CallContinuation::Continue => self.emit_function_or_proxy_call_with_argv(
                callee, receiver, &list, &result, function,
            )?,
            CallContinuation::Return => {
                self.emit_prepared_tail_call(callee, receiver, &list, function)?;
            }
        }
        list.clear(function);
        self.pop_control(ControlFrameKind::If);
        function.instruction(&Instruction::End);
        schema.release_i32_local(entered, function);

        if matches!(continuation, CallContinuation::Continue) {
            self.emit_propagate_pending_throw(&result, &[], function);
            output.copy_from(result.value(), function);
        } else {
            // Both the typed local entry and the argv fallback tail-call.
            function.instruction(&Instruction::Unreachable);
        }
        result.clear(function);
        Ok(())
    }

    /// Hold the actual operands across the identity, Realm and depth checks
    /// so the same arguments reach either arm. Observable strict activations
    /// still own their source depth and caller identity across nested effects.
    #[allow(clippy::too_many_arguments)]
    fn emit_small_source_call(
        &mut self,
        meta: &WasmFunctionMeta,
        plan: &SmallInlineBodyIr,
        callee: &ValueLocals,
        receiver: &ValueLocals,
        arguments: &[TypedExpr],
        continuation: &CallContinuation,
        output: &ValueLocals,
        function: &mut Function,
    ) -> Result<(), EmitError> {
        let schema = self.runtime_schema();
        let mut values = Vec::with_capacity(arguments.len());
        for argument in arguments {
            let value = schema.reserve_value_local(function);
            self.compile_expr_to_value(argument, &value, function)?;
            self.emit_propagate_current_throw_if_needed(function);
            values.push(value);
        }

        let done = self.open_frame(ControlFrameKind::Block, function);
        let miss = self.open_frame(ControlFrameKind::Block, function);
        callee.tag().load(function);
        function.instruction(&Instruction::I32Const(WasmRuntimeValueTag::Function.tag()));
        function.instruction(&Instruction::I32Eq);
        callee.reference().load(function);
        function.instruction(&Instruction::RefTestNonNull(
            schema
                .reference_type::<FunctionObject>(GcNullability::NonNullable)
                .heap_type,
        ));
        function.instruction(&Instruction::I32And);
        schema.emit_source_activation_admission_test(function);
        function.instruction(&Instruction::I32And);
        function.instruction(&Instruction::I32Eqz);
        self.emit_branch_if_to_target(miss, function);

        let callable = schema.reserve_gc_local(function).initialize(
            callee.cast_reference::<FunctionObject>(schema, function),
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
        let caller_realm = self.emit_execution_realm(function);
        let context = schema
            .field(FunctionObjectSchema::CONTEXT)
            .read(&callable, schema, function)
            .reference();
        schema
            .field(FunctionContextSchema::REALM)
            .read_top(context, function);
        caller_realm.load(schema, function);
        function.instruction(&Instruction::RefEq);
        function.instruction(&Instruction::I32And);
        caller_realm.clear(function);
        callable.clear(function);
        function.instruction(&Instruction::I32Eqz);
        self.emit_branch_if_to_target(miss, function);

        match plan.effects() {
            SmallInlineEffects::Closed => {
                self.emit_small_source_body(plan, &values, output, function)?;
            }
            SmallInlineEffects::StrictActivation => {
                let callable = schema.reserve_gc_local(function).initialize(
                    callee.cast_reference::<FunctionObject>(schema, function),
                    function,
                );
                let depth = if matches!(continuation, CallContinuation::Continue) {
                    // The same depth was just admitted, before any body effect.
                    let depth = schema.enter_source_activation_depth(function, |function| {
                        function.rarely_reached();
                        let overflow = schema.reserve_completion(function);
                        self.emit_throw_runtime_error(
                            NativeErrorKind::RangeError,
                            RuntimeErrorMessage::MAXIMUM_SOURCE_CALL_STACK_SIZE_EXCEEDED,
                            &overflow,
                            function,
                        )?;
                        self.completion().copy_from(&overflow, function);
                        overflow.clear(function);
                        self.emit_propagate_current_throw(function);
                        Ok::<_, EmitError>(SourceDepthOverflow::Terminal)
                    })?;
                    Some(depth)
                } else {
                    // Both bodies are strict. A proper tail call replaces the
                    // caller's opaque activation at the same source depth.
                    None
                };
                let previous = schema
                    .reserve_gc_local(function)
                    .initialize(schema.load_active_source_function(function), function);
                schema.replace_active_source_function(&callable, function);
                callable.clear(function);
                function.instruction(&Instruction::Block(BlockType::Empty));
                let unwind_done = function.label_depth();
                function.instruction(&Instruction::Block(BlockType::Result(ValType::Ref(
                    wasm_encoder::RefType::EXNREF,
                ))));
                function.instruction(&Instruction::TryTable(
                    BlockType::Empty,
                    std::borrow::Cow::Borrowed(&[wasm_encoder::Catch::AllRef { label: 0 }]),
                ));
                self.emit_small_source_body(plan, &values, output, function)?;
                function.instruction(&Instruction::End);
                function.branch_to_label(unwind_done);
                function.instruction(&Instruction::End);
                function.rarely_reached();
                schema.replace_active_source_function(&previous, function);
                if let Some(depth) = &depth {
                    depth.restore(function);
                }
                function.instruction(&Instruction::ThrowRef);
                function.instruction(&Instruction::End);
                schema.replace_active_source_function(&previous, function);
                previous.clear(function);
                if let Some(depth) = depth {
                    depth.restore(function);
                    depth.clear(function);
                }
            }
        }
        self.emit_branch_to_target(done, function);
        self.pop_control(ControlFrameKind::Block);
        function.instruction(&Instruction::End);

        let references: Vec<_> = values.iter().collect();
        let argv = self.emit_pre_evaluated_arg_vector(&references, function);
        self.emit_indirect_call_with_argv_to_value(
            callee,
            receiver,
            &argv,
            continuation,
            output,
            function,
        )?;
        argv.clear(function);
        self.pop_control(ControlFrameKind::Block);
        function.instruction(&Instruction::End);
        for value in values.into_iter().rev() {
            value.clear(function);
        }
        Ok(())
    }

    fn emit_small_source_body(
        &mut self,
        plan: &SmallInlineBodyIr,
        arguments: &[ValueLocals],
        output: &ValueLocals,
        function: &mut Function,
    ) -> Result<(), EmitError> {
        let schema = self.runtime_schema();
        let value = schema.reserve_value_local(function);
        value.set_undefined(function);
        self.push_scope();
        let mut bindings = Vec::new();
        for (index, name) in plan.parameters().iter().enumerate() {
            let argument = arguments.get(index).unwrap_or(&value);
            bindings.push(self.retain_expression_operand(name, argument, function).1);
        }
        for initialization in plan.initializations() {
            let names = match initialization {
                SmallInlineInitializationIr::Binding { name, .. } => std::slice::from_ref(name),
                SmallInlineInitializationIr::ObjectPattern { names, .. } => names.as_slice(),
            };
            for name in names {
                bindings.push(self.retain_expression_operand(name, &value, function).1);
            }
        }
        // Retire these explicit roots even if a getter or coercion throws.
        let cleanup = (plan.effects() == SmallInlineEffects::StrictActivation)
            .then(|| self.open_frame(ControlFrameKind::Block, function));
        if let Some(cleanup) = cleanup {
            self.throw_handler_stack.push(cleanup);
        }
        for initialization in plan.initializations() {
            match initialization {
                SmallInlineInitializationIr::Binding {
                    name,
                    value: expression,
                } => {
                    self.compile_expr_to_value(expression, &value, function)?;
                    let storage = self
                        .lookup_current_scope_binding(name)
                        .expect("inline binding was reserved");
                    self.write_binding_from_locals(storage, &value, function);
                }
                SmallInlineInitializationIr::ObjectPattern { expression, .. } => {
                    self.compile_expr_to_value(expression, &value, function)?;
                }
            }
        }
        self.compile_expr_to_value(plan.result(), output, function)?;
        if cleanup.is_some() {
            self.throw_handler_stack.pop();
            self.pop_control(ControlFrameKind::Block);
            function.instruction(&Instruction::End);
        }
        self.pop_scope();
        for binding in bindings.into_iter().rev() {
            self.release_local_binding(binding, function);
        }
        value.clear(function);
        Ok(())
    }

    /// The callee of `base[key](...)` with a key that may be a Number: the
    /// base, then the key, then the same conversion-free own-data probe that
    /// a computed GetV read (`rows[i & 63]`) uses, which answers a present
    /// packed element of an actual Array without ToObject, ToPropertyKey or
    /// a call. Every other case, a miss of any of its guards included, takes
    /// the complete Get with the same evaluated base and raw key, exactly as
    /// the read would on its own. The base value is the call's `this`
    /// through the call's own materialized receiver binding.
    fn compile_callee_to_value(
        &mut self,
        callee_expression: &TypedExpr,
        callee: &ValueLocals,
        function: &mut Function,
    ) -> Result<(), EmitError> {
        // The probe is about 60 Wasm instructions per site: past the first
        // INLINE_INDEXED_CALLEE_SITES sites of a body the extra native code
        // costs more in instruction-cache misses than the probe saves.
        let Some(read) = IndexedCalleeRead::of(callee_expression)
            .filter(|_| self.inline_indexed_callee_sites < INLINE_INDEXED_CALLEE_SITES)
        else {
            return self.compile_expr_to_value(callee_expression, callee, function);
        };
        self.inline_indexed_callee_sites += 1;
        // A projected `arguments` read keeps its own route.
        if self.compile_projected_arguments_read(callee_expression, callee, function)? {
            return Ok(());
        }
        let schema = self.runtime_schema();
        let base = schema.reserve_value_local(function);
        self.compile_expr_to_value(read.base, &base, function)?;
        let key = schema.reserve_value_local(function);
        let pending = schema.reserve_completion(function);
        // An int32-domain key probes with its bits; its Number is
        // materialized only for the complete Get on a miss.
        let (found, key_bits) = match crate::operations::Int32Expression::of(read.key) {
            Some(value) => {
                let bits = schema.reserve_i32_local(function);
                self.compile_int32_bits(&value, function)?;
                bits.store(function);
                let signedness = value.signedness();
                let found = self
                    .emit_int32_array_own_data_read(&base, bits, signedness, &pending, function);
                (found, Some((bits, signedness)))
            }
            None => {
                self.compile_expr_to_value(read.key, &key, function)?;
                let found =
                    self.emit_raw_numeric_array_own_data_read(&base, &key, &pending, function);
                (found, None)
            }
        };
        found.load(function);
        schema.release_i32_local(found, function);
        function.instruction(&Instruction::I32Eqz);
        self.open_frame(ControlFrameKind::If, function);
        if let Some((bits, signedness)) = key_bits {
            bits.load(function);
            signedness.emit_to_f64(function);
            function.instruction(&Instruction::I64ReinterpretF64);
            key.scalar().store(function);
            key.set_number(key.scalar(), function);
        }
        let read_args = crate::runtime_helpers::DynamicPropertyReadArguments::new(
            &base,
            &base,
            &key,
            self.current_environment(),
            self.current_program(),
        );
        if self.can_emit_throwing_js_call() {
            self.emit_call_eq_helper_value_or_propagate(read_args, pending.value(), function)?;
            pending.set_kind(CompletionKind::Normal, function);
            pending.target().set_constant(0, function);
        } else {
            schema.call_eq_helper_catching(
                read_args,
                &pending,
                self.runtime_helper_base()?,
                function,
            );
        }
        self.pop_control(ControlFrameKind::If);
        function.instruction(&Instruction::End);
        if let Some((bits, _)) = key_bits {
            schema.release_i32_local(bits, function);
        }
        key.clear(function);
        base.clear(function);
        self.emit_propagate_pending_throw(&pending, &[pending.value()], function);
        callee.copy_from(pending.value(), function);
        pending.clear(function);
        Ok(())
    }
}

/// `base[key]` as a callee, where `key` is a computed key that may be a
/// Number and `base` may be an Array: the only reads the raw-key probe can
/// answer. Lowering gives a constant index (`steps[0]`) this form.
struct IndexedCalleeRead<'a> {
    base: &'a TypedExpr,
    key: &'a TypedExpr,
}

impl<'a> IndexedCalleeRead<'a> {
    fn of(callee: &'a TypedExpr) -> Option<Self> {
        let ExprIr::PropertyRead {
            target,
            key: PropertyKeyIr::ArrayIndex(key) | PropertyKeyIr::StringExpr(key),
        } = &callee.expr
        else {
            return None;
        };
        (target.possible_kinds.contains(ValueKind::Array)
            && key.possible_kinds.contains(ValueKind::Number))
        .then_some(Self { base: target, key })
    }
}

/// The callee is a `Get` of the static property `name`. Syntax only nominates
/// a guarded native route; it never proves the callee.
fn callee_reads_static_property(callee: &TypedExpr, name: &str) -> bool {
    static_member(callee).is_some_and(|(_, key)| key == name)
}

/// The callee is an identifier, global read, or static property named
/// `expected`. Syntax only nominates a guarded native route; the runtime
/// builtin guard still proves the evaluated callee and its Realm.
fn callee_nominates_identifier(callee: &TypedExpr, expected: &str) -> bool {
    match &callee.expr {
        ExprIr::GlobalPropertyRead { name }
        | ExprIr::GlobalIdentifierRead { name }
        | ExprIr::Identifier(name) => name == expected,
        ExprIr::EnvironmentIdentifier(identifier) => {
            identifier.name == expected
                && matches!(
                    identifier.operation,
                    scriptw_ir::EnvironmentIdentifierOperationIr::Read
                )
        }
        _ => callee_reads_static_property(callee, expected),
    }
}

/// Runtime proof emitted by `compile_intrinsic_method_read` that `callee` is
/// the current Realm's unmodified canonical `builtin`.
#[derive(Clone, Copy)]
struct ProvenIntrinsicCallee {
    builtin: StandardBuiltinId,
    proven: I32Local,
    proves_map_receiver: bool,
}

impl ProvenIntrinsicCallee {
    fn local_for(self, expected: StandardBuiltinId) -> Option<I32Local> {
        (self.builtin == expected).then_some(self.proven)
    }
}

#[derive(Clone, Copy)]
enum GuardedStaticMethod {
    MapGet,
    MapSet,
    ObjectHasOwn,
    NumberIsInteger,
    NumberIsFinite,
}

impl GuardedStaticMethod {
    fn of(callee: &TypedExpr, arity: usize) -> Option<Self> {
        let (_, name) = static_member(callee)?;
        // A known WeakMap site already has a one-probe inline implementation.
        if matches!(name, "get" | "set")
            && matches!(
                callee
                    .function_targets
                    .exact_single_target()
                    .and_then(|id| StandardBuiltinId::from_function_id(id)),
                Some(
                    StandardBuiltinId::WeakMapPrototypeGet | StandardBuiltinId::WeakMapPrototypeSet
                )
            )
        {
            return None;
        }
        match (name, arity) {
            ("get", 1) => Some(Self::MapGet),
            ("set", 2) => Some(Self::MapSet),
            ("hasOwn", 2) => Some(Self::ObjectHasOwn),
            ("isInteger", 1) => Some(Self::NumberIsInteger),
            ("isFinite", 1) => Some(Self::NumberIsFinite),
            _ => None,
        }
    }

    fn map_name(self) -> Option<&'static str> {
        match self {
            Self::MapGet => Some("get"),
            Self::MapSet => Some("set"),
            _ => None,
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn emit(
        self,
        builder: &mut FunctionBuilder<'_>,
        callee: &ValueLocals,
        receiver: &ValueLocals,
        arguments: &[TypedExpr],
        known_map: bool,
        proven_map_receiver: Option<I32Local>,
        output: &ValueLocals,
        f: &mut Function,
    ) -> Result<(), EmitError> {
        let s = builder.runtime_schema();
        let needs_weak_map = self.map_name().is_some() && !known_map;
        let mut saved = Vec::new();
        let mut saved_eq = Vec::with_capacity(arguments.len());
        if needs_weak_map {
            saved.reserve(arguments.len());
            for argument in arguments {
                let value = s.reserve_value_local(f);
                builder.compile_expr_to_value(argument, &value, f)?;
                builder.emit_propagate_current_throw_if_needed(f);
                saved.push(value);
            }
        } else {
            for argument in arguments {
                let value = s.reserve_eqref_local(f);
                builder.emit_compile_expr_to_packed_eq(argument, &value, f)?;
                saved_eq.push(value);
            }
        }

        // Map and WeakMap share the same two method names. Preserve the existing
        // inline WeakMap probe with the values acquired before this dispatch,
        // but skip it completely on statically known Maps or when the preceding
        // MapPrototype intrinsic read already proved `receiver` is a MapObject.
        let done = builder.open_frame(ControlFrameKind::Block, f);
        if needs_weak_map {
            if let Some(proven) = proven_map_receiver {
                proven.load(f);
                f.instruction(&Instruction::I32Eqz);
                builder.open_frame(ControlFrameKind::If, f);
                f.rarely_reached();
            }
            receiver.reference().load(f);
            f.instruction(&Instruction::RefTestNonNull(
                s.reference_type::<crate::gc_types::WeakMapObject>(GcNullability::NonNullable)
                    .heap_type,
            ));
            builder.open_frame(ControlFrameKind::If, f);
            if proven_map_receiver.is_none() {
                f.rarely_reached();
            }
            builder.push_scope();
            let (operands, bindings): (Vec<_>, Vec<_>) = ["$map.key", "$map.value"]
                .into_iter()
                .zip(&saved)
                .map(|(name, value)| builder.retain_expression_operand(name, value, f))
                .unzip();
            let emitted = match self {
                Self::MapGet => builder.try_emit_weak_map_get_call(
                    callee,
                    receiver,
                    &operands,
                    &CallContinuation::Continue,
                    output,
                    f,
                )?,
                Self::MapSet => builder.try_emit_weak_map_set_call(
                    callee,
                    receiver,
                    &operands,
                    &CallContinuation::Continue,
                    output,
                    f,
                )?,
                _ => unreachable!(),
            };
            debug_assert!(emitted);
            builder.pop_scope();
            for binding in bindings.into_iter().rev() {
                builder.release_local_binding(binding, f);
            }
            builder.emit_branch_to_target(done, f);
            builder.pop_control(ControlFrameKind::If);
            f.instruction(&Instruction::End);
            if proven_map_receiver.is_some() {
                builder.pop_control(ControlFrameKind::If);
                f.instruction(&Instruction::End);
            }
            for value in &saved {
                let eq = s.reserve_eqref_local(f);
                builder.emit_pack_value_to_eqref(value, &eq, f);
                saved_eq.push(eq);
            }
        }

        let realm = builder.load_current_realm(f);
        let callee_eq = s.reserve_eqref_local(f);
        let receiver_eq = s.reserve_eqref_local(f);
        builder.emit_pack_ref_value_to_eqref(callee, &callee_eq, f);
        builder.emit_pack_ref_value_to_eqref(receiver, &receiver_eq, f);
        macro_rules! invoke {
            ($args:ident, $($arg:ident),+) => {
                builder.emit_call_eq_helper_value_or_propagate(
                    $args::new(
                        &callee_eq,
                        &receiver_eq,
                        $($arg,)+
                        &realm,
                        builder.current_environment(),
                        builder.current_program(),
                    ),
                    output,
                    f,
                )?
            };
        }
        macro_rules! invoke_bool {
            ($args:ident, $($arg:ident),+) => {
                builder.emit_call_eq_helper_expected_value_or_propagate(
                    crate::gc_types::ExpectedEqKind::Boolean,
                    $args::new(
                        &callee_eq,
                        &receiver_eq,
                        $($arg,)+
                        &realm,
                        builder.current_environment(),
                        builder.current_program(),
                    ),
                    output,
                    f,
                )?
            };
        }
        match (self, saved_eq.as_slice()) {
            (Self::MapGet, [key]) => invoke!(MapGetGuardedArguments, key),
            (Self::MapSet, [key, value]) => invoke!(MapSetGuardedArguments, key, value),
            (Self::ObjectHasOwn, [object, key]) => {
                invoke_bool!(ObjectHasOwnGuarded2Arguments, object, key)
            }
            (Self::NumberIsInteger, [value]) => {
                invoke_bool!(NumberIsIntegerGuarded1Arguments, value)
            }
            (Self::NumberIsFinite, [value]) => {
                invoke_bool!(NumberIsFiniteGuarded1Arguments, value)
            }
            _ => unreachable!("guarded method requires its nominated arity"),
        }
        receiver_eq.release(f);
        callee_eq.release(f);
        realm.clear(f);
        builder.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);
        for value in saved_eq.into_iter().rev() {
            value.release(f);
        }
        for value in saved.into_iter().rev() {
            value.clear(f);
        }
        Ok(())
    }
}

impl GuardedBuiltinCall1 {
    fn nominate<'a>(
        callee: &TypedExpr,
        has_receiver: bool,
        arguments: &'a [TypedExpr],
        continuation: &CallContinuation,
    ) -> Option<(Self, &'a TypedExpr)> {
        let ([argument], CallContinuation::Continue) = (arguments, continuation) else {
            return None;
        };
        if matches!(
            argument.expr,
            ExprIr::SpreadArgument(_) | ExprIr::CapturedArgumentList(_)
        ) {
            return None;
        }
        // Proof-free lowering preserves these names. Only the identity
        // check in R authorizes the native operation.
        let site = if has_receiver && callee_reads_static_property(callee, "stringify") {
            Self::JsonStringify
        } else if has_receiver && callee_reads_static_property(callee, "parse") {
            Self::JsonParse
        } else if !has_receiver && callee_nominates_identifier(callee, "String") {
            Self::StringCoerce
        } else {
            return None;
        };
        Some((site, argument))
    }

    fn emit(
        self,
        builder: &mut FunctionBuilder<'_>,
        callee: &ValueLocals,
        receiver: &ValueLocals,
        argument: &TypedExpr,
        output: &ValueLocals,
        f: &mut Function,
    ) -> Result<(), EmitError> {
        let schema = builder.runtime_schema();
        let saved = schema.reserve_eqref_local(f);
        builder.emit_compile_expr_to_packed_eq(argument, &saved, f)?;
        let realm = builder.load_current_realm(f);
        let callee_eq = schema.reserve_eqref_local(f);
        let receiver_eq = schema.reserve_eqref_local(f);
        builder.emit_pack_ref_value_to_eqref(callee, &callee_eq, f);
        builder.emit_pack_ref_value_to_eqref(receiver, &receiver_eq, f);
        match self {
            Self::JsonStringify => builder.emit_call_eq_helper_expected_value_or_propagate(
                crate::gc_types::ExpectedEqKind::String,
                JsonStringifyGuarded1Arguments::new(
                    &callee_eq,
                    &receiver_eq,
                    &saved,
                    &realm,
                    builder.current_environment(),
                    builder.current_program(),
                ),
                output,
                f,
            )?,
            Self::JsonParse => builder.emit_call_eq_helper_value_or_propagate(
                JsonParseGuarded1Arguments::new(
                    &callee_eq,
                    &receiver_eq,
                    &saved,
                    &realm,
                    builder.current_environment(),
                    builder.current_program(),
                ),
                output,
                f,
            )?,
            Self::StringCoerce => builder.emit_call_eq_helper_expected_value_or_propagate(
                crate::gc_types::ExpectedEqKind::String,
                StringCoerceGuarded1Arguments::new(
                    &callee_eq,
                    &receiver_eq,
                    &saved,
                    &realm,
                    builder.current_environment(),
                    builder.current_program(),
                ),
                output,
                f,
            )?,
        }
        receiver_eq.release(f);
        callee_eq.release(f);
        realm.clear(f);
        saved.release(f);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gc_types::{GlobalLedger, RuntimeModuleTypes};
    use crate::tests::{
        emitted_operators, function_names_in_bytes, imported_function_count_in_bytes,
    };
    use scriptw_front::{parse, ParseOptions};
    use wasmparser::{HeapType, Operator, Parser, Payload, TypeRef, UnpackedIndex};

    #[test]
    fn edge_global_calls_guard_the_direct_source_entry() {
        let fixtures = [
            (
                include_str!("../../../scriptw-cli/tests/fixtures/edge_rendering/edge-query.js"),
                "js::decode#f0",
                2,
            ),
            (
                include_str!("../../../scriptw-cli/tests/fixtures/edge_rendering/edge-html.js"),
                "js::escapeHtml#f0",
                4,
            ),
        ];
        let registered = RuntimeModuleTypes::register(crate::tests::standalone_kind())
            .finalize_globals(GlobalLedger::new(), false, 0);
        let wasm_encoder::HeapType::Concrete(callable_type) = registered
            .globals()
            .schema()
            .reference_type::<FunctionObject>(GcNullability::NonNullable)
            .heap_type
        else {
            panic!("FunctionObject has a concrete layout");
        };
        for (source, target_name, expected) in fixtures {
            let parsed = parse(source, ParseOptions::script()).unwrap();
            let artifact = crate::emit(&scriptw_ir::lower(&parsed)).unwrap();
            wasmparser::Validator::new_with_features(wasmparser::WasmFeatures::all())
                .validate_all(&artifact.bytes)
                .unwrap();
            let names = function_names_in_bytes(&artifact.bytes);
            let (&target, _) = names.iter().find(|(_, name)| *name == target_name).unwrap();
            let runtime_names = function_names_in_bytes(artifact.runtime().unwrap().bytes());
            let mut next_import = 0;
            let mut fallback = None;
            let mut index = imported_function_count_in_bytes(&artifact.bytes);
            let mut guarded_calls = 0;
            for payload in crate::runtime_identity::wasm_parser_with_compact_imports()
                .parse_all(&artifact.bytes)
            {
                match payload.unwrap() {
                    Payload::ImportSection(section) => {
                        for row in section.into_imports().map(Result::unwrap) {
                            if !matches!(row.ty, TypeRef::Func(_) | TypeRef::FuncExact(_)) {
                                continue;
                            }
                            if row.module == crate::RUNTIME_IMPORT_NAMESPACE {
                                let exported = row.name.strip_prefix('f').unwrap().parse().unwrap();
                                if runtime_names
                                    .get(&exported)
                                    .is_some_and(|name| name == "helper::local_call_1")
                                {
                                    fallback = Some(next_import);
                                }
                            }
                            next_import += 1;
                        }
                    }
                    Payload::CodeSectionEntry(body) => {
                        if names
                            .get(&index)
                            .is_some_and(|name| name.starts_with("js::handle#"))
                        {
                            let ops = emitted_operators(&body);
                            let mut start = 0;
                            for (position, op) in ops.iter().enumerate() {
                                if !matches!(op, Operator::Call { function_index } if *function_index == target)
                                {
                                    continue;
                                }
                                let guard = &ops[start..position];
                                assert!(guard.iter().any(|op| matches!(op,
                                    Operator::BrOnCast { to_ref_type, .. }
                                        if to_ref_type.heap_type() == HeapType::Concrete(UnpackedIndex::Module(callable_type))
                                )));
                                assert!(
                                    guard.windows(4).any(|ops| matches!(
                                        ops,
                                        [
                                            Operator::GlobalGet { .. },
                                            Operator::RefEq,
                                            Operator::I32Eqz,
                                            Operator::BrIf { relative_depth: 0 },
                                        ]
                                    )),
                                    "{target_name} must branch on ExecutableCode identity"
                                );
                                start = ops[position + 1..]
                                    .iter()
                                    .position(|op| {
                                        matches!(op,
                                            Operator::Call { function_index }
                                                if Some(*function_index) == fallback
                                        )
                                    })
                                    .map(|offset| position + 2 + offset)
                                    .expect(
                                        "guard miss uses shared dispatch for the saved argument",
                                    );
                                assert!(
                                    ops[position + 1..start].windows(2).any(|ops| matches!(
                                        ops,
                                        [Operator::Br { relative_depth: 1 }, Operator::End]
                                    )),
                                    "the direct arm skips dispatch"
                                );
                                guarded_calls += 1;
                            }
                        }
                        index += 1;
                    }
                    _ => {}
                }
            }
            assert_eq!(guarded_calls, expected, "{target_name}");
        }
    }
}
