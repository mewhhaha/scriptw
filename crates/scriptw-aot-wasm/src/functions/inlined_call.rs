//! Codegen for `scriptw-ir` Milestone 1 optimizer expressions:
//! - `ExprIr::GuardedInlineCall`: runtime identity-guarded (or statically elided)
//!   inlined function calls with full activation-depth and throw-cleanup hygiene.
//! - `ExprIr::JsonStringifyPlainObject`: fused `JSON.stringify({ ... })` with
//!   Tier 1 constant JSON literal loads and Tier 2 zero-object single-allocation
//!   serialization.
//! - `ExprIr::ConstantTableLookup`: scalar-replaced `Object.hasOwn(table, key)`
//!   and `table[key]` lookups against lazily materialized constant plain objects.

use super::builtin_entry_guard::{IntrinsicMethodReadTarget, IntrinsicMethodReceiver};
use super::*;
use crate::builtins::JsonIntegerPass;
use crate::gc_types::{
    ByteArray, CodeUnitArray, FunctionContextSchema, FunctionObject, FunctionObjectSchema, GcLocal,
    GcNullability, I32Local, Latin1String, Latin1StringConstruction, Latin1StringSchema, Nullable,
    ScalarValue, StringConstruction, StringValue, Utf16String, Utf16StringSchema, ValueLocals,
};
use crate::objects::{PropertyKeyLocals, ProtectedPrototypeRows};
use crate::runtime_helpers::{
    HelperParameters, JsonStringifyDynamic1Arguments, JsonStringifyDynamic1Parameters,
    JsonStringifyDynamic2Arguments, JsonStringifyDynamic2Parameters,
    JsonStringifyGuarded1Arguments,
};
use scriptw_ir::{
    ConstantTableLookupIr, ConstantTableLookupKindIr, GuardedInlineCallIr, InlineCallEffects,
    JsonStringifyPlainObjectIr, PropertyKeyIr, SpecOperationIr, StandardBuiltinId, TypedExpr,
    ValueKind,
};

const MAX_INLINE_JSON_STRING_UNITS: i32 = 65_536;
const MAX_INLINE_TABLE_KEY_UNITS: usize = 4;

/// Static-segment decomposition of a `JsonStringifyPlainObject` entry list for
/// Tier 2 direct serialization. Shared between `data.rs` (eager string pool
/// registration) and `emit_json_stringify_plain_object` (code generation).
pub(crate) struct JsonPlainPlan {
    /// `(entry_index, static_prefix_before_value)` for every dynamic entry.
    pub(crate) dynamic_pieces: Vec<(usize, String)>,
    /// Trailing static JSON text after the final dynamic entry (ends with `}`).
    pub(crate) suffix: String,
}

impl JsonPlainPlan {
    pub(crate) fn build(entries: &[(String, TypedExpr)]) -> Self {
        let mut dynamic_pieces = Vec::new();
        let mut current = String::from("{");
        let mut first = true;
        for (idx, (key, value)) in entries.iter().enumerate() {
            if let Some(static_val) = format_static_json_entry_value(value) {
                if let Some(json_text) = static_val {
                    push_json_key(&mut current, key, &mut first);
                    current.push_str(&json_text);
                }
                // `Some(None)` means static `undefined`: omitted by JSON.stringify.
            } else {
                push_json_key(&mut current, key, &mut first);
                let prefix = std::mem::take(&mut current);
                dynamic_pieces.push((idx, prefix));
            }
        }
        current.push('}');
        Self {
            dynamic_pieces,
            suffix: current,
        }
    }

    /// Whether this dynamic plain-object JSON plan should dispatch through the
    /// shared `JsonStringifyDynamic1`/`JsonStringifyDynamic2` R helpers instead
    /// of going directly to object construction + `JsonStringifyGuarded1`.
    pub(crate) fn uses_dynamic_helper(&self, entries: &[(String, TypedExpr)]) -> bool {
        if !matches!(self.dynamic_pieces.len(), 1 | 2) {
            return false;
        }
        if entries.iter().any(|(key, _)| {
            scriptw_ir::decode_js_string_utf16(key)
                .iter()
                .any(|&u| (0xD800..=0xDFFF).contains(&u))
        }) {
            return false;
        }
        self.dynamic_pieces.iter().all(|&(entry_idx, _)| {
            !matches!(
                entries[entry_idx].1.kind,
                ValueKind::Object
                    | ValueKind::Function
                    | ValueKind::Symbol
                    | ValueKind::BigInt
                    | ValueKind::Undefined
            )
        })
    }
}

/// Visits every static JSON fragment that Tier 2 dynamic helper codegen loads
/// from the program string pool.
pub(crate) fn for_each_json_plain_static_fragment(
    entries: &[(String, TypedExpr)],
    mut visit: impl FnMut(&str),
) {
    let plan = JsonPlainPlan::build(entries);
    if !plan.uses_dynamic_helper(entries) {
        return;
    }
    for (_, prefix) in &plan.dynamic_pieces {
        visit(prefix);
    }
    visit(&plan.suffix);
}

/// Returns:
/// - `Some(None)` if `expr` is static `undefined` (omitted property),
/// - `Some(Some(json))` if `expr` has an exact compile-time JSON representation,
/// - `None` if `expr` must be serialized dynamically at runtime.
fn format_static_json_entry_value(expr: &TypedExpr) -> Option<Option<String>> {
    match &expr.expr {
        ExprIr::Undefined => Some(None),
        ExprIr::Null => Some(Some("null".to_string())),
        ExprIr::Boolean(true) => Some(Some("true".to_string())),
        ExprIr::Boolean(false) => Some(Some("false".to_string())),
        ExprIr::Number(bits) => {
            let value = f64::from_bits(*bits);
            if !value.is_finite() {
                Some(Some("null".to_string()))
            } else if value == 0.0 {
                Some(Some("0".to_string()))
            } else if value.fract() == 0.0 && value.abs() <= 9_007_199_254_740_991.0 {
                Some(Some((value as i64).to_string()))
            } else {
                None
            }
        }
        ExprIr::String(s) => {
            if scriptw_ir::decode_js_string_utf16(s)
                .iter()
                .any(|&u| (0xD800..=0xDFFF).contains(&u))
            {
                return None;
            }
            let mut quoted = String::with_capacity(s.len() + 2);
            push_quoted_json_string(&mut quoted, s);
            Some(Some(quoted))
        }
        _ => None,
    }
}

fn push_json_key(out: &mut String, key: &str, first: &mut bool) {
    if !*first {
        out.push(',');
    }
    *first = false;
    push_quoted_json_string(out, key);
    out.push(':');
}

fn push_quoted_json_string(out: &mut String, value: &str) {
    out.push('"');
    for ch in value.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\u{0008}' => out.push_str("\\b"),
            '\u{000C}' => out.push_str("\\f"),
            '\u{000A}' => out.push_str("\\n"),
            '\u{000D}' => out.push_str("\\r"),
            '\u{0009}' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => {
                use std::fmt::Write;
                let _ = write!(out, "\\u{:04x}", c as u32);
            }
            c => out.push(c),
        }
    }
    out.push('"');
}

fn static_member_expr(expr: &TypedExpr) -> Option<(&TypedExpr, &str)> {
    match &expr.expr {
        ExprIr::PropertyRead {
            target,
            key: PropertyKeyIr::StaticString(name),
        } => Some((target, name)),
        ExprIr::SpecOperation {
            operation: SpecOperationIr::GetV,
            operands,
        } => match operands.as_slice() {
            [target, TypedExpr {
                expr: ExprIr::String(name),
                ..
            }] => Some((target, name)),
            _ => None,
        },
        _ => None,
    }
}

impl FunctionBuilder<'_> {
    fn is_program_source_body(&self) -> bool {
        self.is_main()
            || self.is_body_chunk()
            || self.planned_entry().and_then(|e| e.source_body_owner())
                == Some(crate::function_layout::SourceBodyOwner::Program)
    }

    fn can_elide_stable_global_inline_guard(
        &self,
        callee: &TypedExpr,
        target_id: &scriptw_ir::FunctionId,
    ) -> bool {
        if !self.is_program_source_body() {
            return false;
        }
        let (ExprIr::GlobalIdentifierRead { name } | ExprIr::GlobalPropertyRead { name }) =
            &callee.expr
        else {
            return false;
        };
        self.functions.stable_global_target_matches(name, target_id)
    }

    /// Emits `ExprIr::GuardedInlineCall`:
    /// 1. Evaluates `callee` once (elided when `direct && Undefined` or when a
    ///    `Standalone` `ClosedScript` proves `callee` is the stable global
    ///    declaration for `target_id`).
    /// 2. When not statically elided, checks current-Realm `FunctionObject`
    ///    identity for `target_id`; on guard miss, evaluates `fallback_args`
    ///    and performs normal indirect call dispatch.
    /// 3. On hit (or elided), binds `local_bindings` in a fresh unchecked local
    ///    scope, evaluates `parameters` left-to-right in caller strictness,
    ///    checks/enters `source_activation_depth` (if `effects != Closed`),
    ///    executes `body` in callee strictness inside a labelled block named
    ///    `return_label`, restores depth & roots on BOTH normal exit and throw,
    ///    and stores `result_binding` into `output`.
    pub(crate) fn emit_guarded_inline_call(
        &mut self,
        inline: &GuardedInlineCallIr,
        continuation: &CallContinuation,
        output: &ValueLocals,
        function: &mut Function,
    ) -> Result<(), EmitError> {
        if ((matches!(continuation, CallContinuation::Return)
            && inline.effects != InlineCallEffects::Closed)
            || (!inline.strict
                && inline.effects == InlineCallEffects::SloppyActivation
                && !self.functions.program_omits_legacy_reflection()))
            && !matches!(inline.callee.expr, ExprIr::Undefined)
        {
            debug_assert!(
                inline
                    .parameters
                    .iter()
                    .skip(inline.fallback_args.len())
                    .all(|param| matches!(param.arg.expr, ExprIr::Undefined)),
                "sloppy non-closed fallback dropped a non-undefined argument from fallback_args"
            );
            return self.emit_indirect_call(
                &inline.callee,
                None,
                &inline.fallback_args,
                None,
                None,
                continuation,
                output,
                function,
            );
        }
        let schema = self.runtime_schema();
        let elided_by_stable_global = !inline.direct
            && self.can_elide_stable_global_inline_guard(&inline.callee, &inline.target_id);
        let elided = inline.direct || elided_by_stable_global;
        let skip_callee_eval = elided_by_stable_global
            || (inline.direct && matches!(inline.callee.expr, ExprIr::Undefined));

        let callee_local = if skip_callee_eval {
            None
        } else {
            let local = schema.reserve_value_local(function);
            self.compile_expr_to_value(&inline.callee, &local, function)?;
            self.emit_propagate_current_throw_if_needed(function);
            Some(local)
        };

        let is_strict_ptc =
            matches!(continuation, CallContinuation::Return) && self.strict && inline.strict;
        let guarded_frames = if !elided {
            let meta = self
                .functions
                .get(&inline.target_id)
                .cloned()
                .ok_or_else(|| {
                    EmitError::unsupported(format!(
                        "guarded inline call missing target metadata `{}`",
                        inline.target_id
                    ))
                })?;
            let callee = callee_local
                .as_ref()
                .expect("guarded inline call evaluated callee");
            let done = self.open_frame(ControlFrameKind::Block, function);
            let miss = self.open_frame(ControlFrameKind::Block, function);
            self.rarely_taken(miss, function);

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
            if !is_strict_ptc {
                // A call at the implementation's source-depth bound must fall
                // back to its ordinary checked boundary and throw RangeError,
                // even when the inlined callee body is Closed.
                schema.emit_source_activation_admission_test(function);
                function.instruction(&Instruction::I32And);
            }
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
            self.emit_source_code_identity_test(&meta, &callable, &code, function)?;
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

            Some((done, miss))
        } else {
            None
        };

        // Fast path: bind fresh unchecked locals for `local_bindings`.
        self.push_scope();
        let mut allocated_locals = Vec::with_capacity(inline.local_bindings.len());
        for local in &inline.local_bindings {
            let storage = self.allocate_unchecked_lexical_binding(function);
            let BindingStorage::Local(id) = storage else {
                unreachable!("allocate_unchecked_lexical_binding returns Local");
            };
            allocated_locals.push(id);
            self.binding_scopes
                .last_mut()
                .expect("binding scope stack must exist")
                .insert(local.name.clone(), storage);
        }

        // Catch any throw during parameter evaluation, depth check, or body so
        // every inlined local binding is released before propagating.
        let param_cleanup = self.open_frame(ControlFrameKind::Block, function);
        self.throw_handler_stack.push(param_cleanup);

        // Evaluate parameters left-to-right in the CALLER's strictness.
        if !inline.parameters.is_empty() {
            let arg_tmp = schema.reserve_value_local(function);
            for param in &inline.parameters {
                self.compile_expr_to_value(&param.arg, &arg_tmp, function)?;
                self.emit_propagate_current_throw_if_needed(function);
                let storage = self
                    .lookup_current_scope_binding(&param.binding)
                    .expect("inlined parameter binding was reserved");
                self.write_binding_from_locals(storage, &arg_tmp, function);
            }
            arg_tmp.clear(function);
        }

        let needs_activation = inline.effects != InlineCallEffects::Closed;
        let depth = if needs_activation && !is_strict_ptc {
            schema.emit_source_activation_admission_test(function);
            function.instruction(&Instruction::I32Eqz);
            self.open_frame(ControlFrameKind::If, function);
            function.rarely_reached();
            let overflow = schema.reserve_completion(function);
            self.emit_throw_runtime_error(
                NativeErrorKind::RangeError,
                crate::data::RuntimeErrorMessage::MAXIMUM_SOURCE_CALL_STACK_SIZE_EXCEEDED,
                &overflow,
                function,
            )?;
            self.completion().copy_from(&overflow, function);
            overflow.clear(function);
            self.emit_propagate_current_throw(function);
            self.pop_control(ControlFrameKind::If);
            function.instruction(&Instruction::End);
            Some(schema.enter_admitted_source_activation_depth(function))
        } else {
            None
        };

        let previous_active_fn =
            if !needs_activation || self.function_arguments_protocol.omits_legacy_reflection() {
                None
            } else if let Some(callee) = &callee_local {
                let callable = schema.reserve_gc_local(function).initialize(
                    callee.cast_reference::<FunctionObject>(schema, function),
                    function,
                );
                let previous = schema.save_active_source_function_nullable(function);
                schema.replace_active_source_function(&callable, function);
                callable.clear(function);
                Some(previous)
            } else if inline.strict && !self.functions.program_omits_legacy_reflection() {
                // A direct-only strict closure may have been eliminated. Its
                // callees must still see null for .caller. Use the same unwind
                // and return cleanup without materializing a function object.
                let previous = schema.save_active_source_function_nullable(function);
                schema.clear_active_source_function(function);
                Some(previous)
            } else {
                None
            };

        let saved_stmt_value = self.save_statement_list_value(function);

        // Execute `body` inside a cleanup handler that always restores depth,
        // `active_source_function`, and `saved_stmt_value` on both normal exit
        // and Throw (including native Wasm exceptions).
        let unwind_guard = if previous_active_fn.is_some() || depth.is_some() {
            function.instruction(&Instruction::Block(BlockType::Empty));
            let unwind_done = function.label_depth();
            function.instruction(&Instruction::Block(BlockType::Result(ValType::Ref(
                wasm_encoder::RefType::EXNREF,
            ))));
            function.instruction(&Instruction::TryTable(
                BlockType::Empty,
                std::borrow::Cow::Borrowed(&[wasm_encoder::Catch::AllRef { label: 0 }]),
            ));
            Some(unwind_done)
        } else {
            None
        };
        let body_cleanup = self.open_frame(ControlFrameKind::Block, function);
        self.throw_handler_stack.push(body_cleanup);
        let body_js_catch = self.open_js_throw_catch_region(body_cleanup, function);

        let return_frame = self.open_frame(ControlFrameKind::Block, function);
        self.push_labels(
            std::slice::from_ref(&inline.return_label),
            return_frame,
            None,
        );
        let saved_strict = std::mem::replace(&mut self.strict, inline.strict);
        let body_result = (|| -> Result<(), EmitError> {
            for stmt in &inline.body {
                self.compile_statement(stmt, function)?;
            }
            Ok(())
        })();
        self.strict = saved_strict;
        self.pop_labels(1);
        self.pop_control(ControlFrameKind::Block);
        function.instruction(&Instruction::End);
        body_result?;

        self.close_js_throw_catch_region(body_js_catch, function);
        self.throw_handler_stack.pop();
        self.pop_control(ControlFrameKind::Block);
        function.instruction(&Instruction::End);
        if let Some(unwind_done) = unwind_guard {
            function.instruction(&Instruction::End); // try_table
            function.branch_to_label(unwind_done);
            function.instruction(&Instruction::End); // $unwind (result exnref)
            function.rarely_reached();
            if let Some(previous) = &previous_active_fn {
                schema.replace_active_source_function(previous, function);
            }
            if let Some(depth) = &depth {
                depth.restore(function);
            }
            function.instruction(&Instruction::ThrowRef);
            function.instruction(&Instruction::End); // $unwind_done
        }

        if let Some(previous) = previous_active_fn {
            schema.replace_active_source_function(&previous, function);
            previous.clear(function);
        }
        if let Some(depth) = depth {
            depth.restore(function);
            depth.clear(function);
        }
        self.restore_statement_list_value_without_propagating(saved_stmt_value, function);

        // Load `result_binding` into `output` only on Normal exit.
        let result_storage = self
            .lookup_current_scope_binding(&inline.result_binding)
            .expect("inlined result binding was reserved");
        self.completion().kind().load(function);
        function.instruction(&Instruction::I32Const(CompletionKind::Normal.code() as i32));
        function.instruction(&Instruction::I32Eq);
        self.open_frame(ControlFrameKind::If, function);
        self.read_binding_to_locals(result_storage, output, function)?;
        self.pop_control(ControlFrameKind::If);
        function.instruction(&Instruction::End);

        self.throw_handler_stack.pop();
        self.pop_control(ControlFrameKind::Block);
        function.instruction(&Instruction::End);

        self.pop_scope();
        for id in allocated_locals.into_iter().rev() {
            self.release_local_binding(id, function);
        }

        if let Some((done, _miss)) = guarded_frames {
            self.emit_branch_to_target(done, function);
            self.pop_control(ControlFrameKind::Block);
            function.instruction(&Instruction::End);
            function.rarely_reached();
            let callee = callee_local
                .as_ref()
                .expect("guarded inline call evaluated callee");
            self.emit_indirect_call_from_locals(
                callee,
                None,
                &inline.fallback_args,
                continuation,
                output,
                function,
            )?;
            self.pop_control(ControlFrameKind::Block);
            function.instruction(&Instruction::End);
        }

        if let Some(callee) = callee_local {
            callee.clear(function);
        }
        self.emit_propagate_current_throw_if_needed(function);
        Ok(())
    }

    /// Emits `ExprIr::JsonStringifyPlainObject`:
    /// - Tier 1 (`const_json: Some(s)`): loads interned literal `s` directly
    ///   when callee is `%JSON.stringify%` and `%Object.prototype%` is intact.
    /// - Tier 2 (`const_json: None`, 1..=2 plausible primitive dynamic fields):
    ///   evaluates dynamic entries once, checks callee + `%Object.prototype%`,
    ///   and calls the compact shared `JsonStringifyDynamic1`/`2` R helper
    ///   (zero `OrdinaryObject` allocation, ~150 B per site).
    /// - Cold / non-primitive fallback: builds the plain `OrdinaryObject` from
    ///   already-evaluated locals (never re-running side effects) and dispatches
    ///   via `JsonStringifyGuarded1` (or indirect call for strict PTC).
    pub(crate) fn emit_json_stringify_plain_object(
        &mut self,
        json: &JsonStringifyPlainObjectIr,
        continuation: &CallContinuation,
        output: &ValueLocals,
        function: &mut Function,
    ) -> Result<(), EmitError> {
        let schema = self.runtime_schema();
        let plan = if json.const_json.is_none() {
            Some(JsonPlainPlan::build(&json.entries))
        } else {
            None
        };
        let use_dynamic_helper = !self.is_pruned_for_size()
            && plan.as_ref().is_some_and(|p| {
                p.uses_dynamic_helper(&json.entries)
                    && self.runtime_helper_base.is_some()
                    && self
                        .functions
                        .get(&StandardBuiltinId::JsonStringify.function_id())
                        .is_some()
            });

        let callee = schema.reserve_value_local(function);
        let proven = if json.const_json.is_some() || use_dynamic_helper {
            self.compile_intrinsic_method_or_value(
                &json.callee,
                IntrinsicMethodReceiver::Json,
                "stringify",
                &callee,
                function,
            )?
        } else {
            self.compile_expr_to_value(&json.callee, &callee, function)?;
            None
        };
        self.emit_propagate_current_throw_if_needed(function);

        let receiver = schema.reserve_value_local(function);
        self.compile_expr_to_value(&json.json_receiver, &receiver, function)?;
        self.emit_propagate_current_throw_if_needed(function);

        // Tier 1: all entries are pure compile-time constants (`const_json`).
        if let Some(const_json) = &json.const_json {
            let done = self.open_frame(ControlFrameKind::Block, function);
            let miss = self.open_frame(ControlFrameKind::Block, function);
            self.rarely_taken(miss, function);
            self.emit_proven_or_native_builtin(
                &callee,
                StandardBuiltinId::JsonStringify,
                proven,
                miss,
                function,
            );
            self.emit_protected_prototype_rows_unchanged_or_branch(
                ProtectedPrototypeRows {
                    object: true,
                    array: const_json.contains('['),
                    ..Default::default()
                },
                miss,
                function,
            );
            let lit = schema.reserve_non_null_gc_local(function).initialize(
                self.emit_interned_string_reference(const_json, function)?,
                function,
            );
            output.set_reference(&lit, schema, function);
            lit.clear(function);
            self.emit_branch_to_target(done, function);
            self.pop_control(ControlFrameKind::Block);
            function.instruction(&Instruction::End);
            function.rarely_reached();

            self.emit_json_stringify_plain_fallback(
                &callee,
                &receiver,
                &json.entries,
                &[],
                continuation,
                output,
                function,
            )?;

            self.pop_control(ControlFrameKind::Block);
            function.instruction(&Instruction::End);
            if let Some(flag) = proven {
                schema.release_i32_local(flag, function);
            }
            receiver.clear(function);
            callee.clear(function);
            return Ok(());
        }

        // Non-Tier-2 dynamic plain object (`>= 3` dynamic fields or statically
        // non-primitive entries such as arrays/objects): emit compact fallback
        // directly without dead Tier-2 fast-path code.
        if !use_dynamic_helper {
            self.emit_json_stringify_plain_fallback(
                &callee,
                &receiver,
                &json.entries,
                &[],
                continuation,
                output,
                function,
            )?;
            if let Some(flag) = proven {
                schema.release_i32_local(flag, function);
            }
            receiver.clear(function);
            callee.clear(function);
            return Ok(());
        }

        // Tier 2: evaluate 1..=2 dynamic entry values ONCE left-to-right before
        // calling the shared `JsonStringifyDynamic1`/`2` R helper.
        let plan = plan.expect("plan built for non-const JsonStringifyPlainObject");
        let base = self
            .runtime_helper_base
            .expect("checked runtime_helper_base.is_some()");
        let mut evaluated_dynamic: Vec<(usize, ValueLocals)> =
            Vec::with_capacity(plan.dynamic_pieces.len());
        let eval_cleanup = self.open_frame(ControlFrameKind::Block, function);
        self.throw_handler_stack.push(eval_cleanup);
        for &(entry_idx, _) in &plan.dynamic_pieces {
            let val = schema.reserve_value_local(function);
            self.compile_expr_to_value(&json.entries[entry_idx].1, &val, function)?;
            self.emit_propagate_current_throw_if_needed(function);
            evaluated_dynamic.push((entry_idx, val));
        }
        self.throw_handler_stack.pop();
        self.pop_control(ControlFrameKind::Block);
        function.instruction(&Instruction::End);

        // If any dynamic entry threw, release locals and propagate immediately.
        self.completion().kind().load(function);
        function.instruction(&Instruction::I32Const(CompletionKind::Throw.code() as i32));
        function.instruction(&Instruction::I32Eq);
        self.open_frame(ControlFrameKind::If, function);
        for (_, val) in evaluated_dynamic.iter().rev() {
            val.reference().clear(function);
        }
        receiver.reference().clear(function);
        callee.reference().clear(function);
        self.emit_propagate_current_throw(function);
        self.pop_control(ControlFrameKind::If);
        function.instruction(&Instruction::End);

        let done = self.open_frame(ControlFrameKind::Block, function);
        let miss = self.open_frame(ControlFrameKind::Block, function);
        self.rarely_taken(miss, function);

        self.emit_proven_or_native_builtin(
            &callee,
            StandardBuiltinId::JsonStringify,
            proven,
            miss,
            function,
        );
        self.emit_protected_prototype_rows_unchanged_or_branch(
            ProtectedPrototypeRows {
                object: true,
                ..Default::default()
            },
            miss,
            function,
        );

        let formatted = match plan.dynamic_pieces.as_slice() {
            [(_, prefix0)] => {
                let p0 = schema.reserve_non_null_gc_local(function).initialize(
                    self.emit_interned_string_reference(prefix0, function)?,
                    function,
                );
                let suf = schema.reserve_non_null_gc_local(function).initialize(
                    self.emit_interned_string_reference(&plan.suffix, function)?,
                    function,
                );
                let out = schema
                    .call_helper(
                        JsonStringifyDynamic1Arguments::new(&p0, &evaluated_dynamic[0].1, &suf),
                        base,
                        function,
                    )
                    .bind(schema, schema.reserve_gc_local(function), function);
                suf.clear(function);
                p0.clear(function);
                out
            }
            [(_, prefix0), (_, prefix1)] => {
                let p0 = schema.reserve_non_null_gc_local(function).initialize(
                    self.emit_interned_string_reference(prefix0, function)?,
                    function,
                );
                let p1 = schema.reserve_non_null_gc_local(function).initialize(
                    self.emit_interned_string_reference(prefix1, function)?,
                    function,
                );
                let suf = schema.reserve_non_null_gc_local(function).initialize(
                    self.emit_interned_string_reference(&plan.suffix, function)?,
                    function,
                );
                let out = schema
                    .call_helper(
                        JsonStringifyDynamic2Arguments::new(
                            &p0,
                            &evaluated_dynamic[0].1,
                            &p1,
                            &evaluated_dynamic[1].1,
                            &suf,
                        ),
                        base,
                        function,
                    )
                    .bind(schema, schema.reserve_gc_local(function), function);
                suf.clear(function);
                p1.clear(function);
                p0.clear(function);
                out
            }
            _ => unreachable!("uses_dynamic_helper guarantees 1 or 2 dynamic pieces"),
        };

        formatted.load(schema, function).is_null(function);
        self.emit_branch_if_to_target(miss, function);
        let present = schema.reserve_non_null_gc_local(function).initialize(
            formatted.load(schema, function).require_non_null(function),
            function,
        );
        output.set_reference(&present, schema, function);
        present.clear(function);
        formatted.clear(function);
        self.emit_branch_to_target(done, function);

        // Cold fallback: materialize the OrdinaryObject from already-evaluated
        // dynamic locals + static literals and invoke `callee`.
        self.pop_control(ControlFrameKind::Block);
        function.instruction(&Instruction::End);
        function.rarely_reached();

        self.emit_json_stringify_plain_fallback(
            &callee,
            &receiver,
            &json.entries,
            &evaluated_dynamic,
            continuation,
            output,
            function,
        )?;

        self.pop_control(ControlFrameKind::Block);
        function.instruction(&Instruction::End);

        for (_, val) in evaluated_dynamic.into_iter().rev() {
            val.clear(function);
        }
        if let Some(flag) = proven {
            schema.release_i32_local(flag, function);
        }
        receiver.clear(function);
        callee.clear(function);
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    fn emit_json_stringify_plain_fallback(
        &mut self,
        callee: &ValueLocals,
        receiver: &ValueLocals,
        entries: &[(String, TypedExpr)],
        pre_evaluated: &[(usize, ValueLocals)],
        continuation: &CallContinuation,
        output: &ValueLocals,
        function: &mut Function,
    ) -> Result<(), EmitError> {
        let schema = self.runtime_schema();
        let arg_obj = schema.reserve_value_local(function);
        self.emit_plain_object_from_entries(entries, pre_evaluated, &arg_obj, function)?;
        if !self.compact_source_operations() && matches!(continuation, CallContinuation::Continue) {
            if let Some(base) = self.runtime_helper_base {
                let realm = self.load_current_realm(function);
                let callee_eq = schema.reserve_eqref_local(function);
                let receiver_eq = schema.reserve_eqref_local(function);
                let arg_eq = schema.reserve_eqref_local(function);
                self.emit_pack_ref_value_to_eqref(callee, &callee_eq, function);
                self.emit_pack_ref_value_to_eqref(receiver, &receiver_eq, function);
                arg_eq.copy_from(arg_obj.reference(), function);
                let call_args = JsonStringifyGuarded1Arguments::new(
                    &callee_eq,
                    &receiver_eq,
                    &arg_eq,
                    &realm,
                    self.current_environment(),
                    self.current_program(),
                );
                if self.can_emit_throwing_js_call() {
                    self.emit_call_eq_helper_expected_value_or_propagate(
                        crate::gc_types::ExpectedEqKind::String,
                        call_args,
                        output,
                        function,
                    )?;
                    arg_eq.release(function);
                    receiver_eq.release(function);
                    callee_eq.release(function);
                    realm.clear(function);
                    arg_obj.clear(function);
                    return Ok(());
                }
                let pending = schema.reserve_completion(function);
                schema.call_eq_helper_catching(call_args, &pending, base, function);
                arg_eq.release(function);
                receiver_eq.release(function);
                callee_eq.release(function);
                realm.clear(function);
                arg_obj.clear(function);
                let mut roots: Vec<&ValueLocals> = Vec::with_capacity(pre_evaluated.len() + 2);
                roots.push(callee);
                roots.push(receiver);
                for (_, val) in pre_evaluated {
                    roots.push(val);
                }
                self.emit_propagate_pending_throw(&pending, &roots, function);
                output.copy_from(pending.value(), function);
                pending.clear(function);
                return Ok(());
            }
        }
        let argv = self.emit_pre_evaluated_arg_vector(&[&arg_obj], function);
        self.emit_indirect_call_with_argv_to_value(
            callee,
            receiver,
            &argv,
            continuation,
            output,
            function,
        )?;
        argv.clear(function);
        arg_obj.clear(function);
        Ok(())
    }

    /// Compiles the shared R helper `JsonStringifyDynamic1`: formats
    /// `prefix0 + json(value0) + suffix` into one exact `StringValue`, or
    /// returns `null` when `value0` requires JSON escaping, surrogate handling,
    /// non-integer float formatting, or general `JSON.stringify` traversal.
    pub(crate) fn compile_json_stringify_dynamic1_helper(&mut self) -> Result<Function, EmitError> {
        let mut f = self.begin_helper_body(RuntimeHelperId::JsonStringifyDynamic1);
        let p = self.helper_parameters::<JsonStringifyDynamic1Parameters>(&mut f);
        let s = self.runtime_schema();
        let result = self.emit_json_stringify_dynamic_helper_body(
            &[(&p.prefix0, &p.value0)],
            &p.suffix,
            &mut f,
        );
        result.load(s, &mut f);
        result.clear(&mut f);
        p.release(&mut f);
        f.instruction(&Instruction::End);
        Ok(self.finish_function(f))
    }

    /// Compiles the shared R helper `JsonStringifyDynamic2`: formats
    /// `prefix0 + json(value0) + prefix1 + json(value1) + suffix` into one
    /// exact `StringValue`, or returns `null` to trigger the caller's fallback.
    pub(crate) fn compile_json_stringify_dynamic2_helper(&mut self) -> Result<Function, EmitError> {
        let mut f = self.begin_helper_body(RuntimeHelperId::JsonStringifyDynamic2);
        let p = self.helper_parameters::<JsonStringifyDynamic2Parameters>(&mut f);
        let s = self.runtime_schema();
        let result = self.emit_json_stringify_dynamic_helper_body(
            &[(&p.prefix0, &p.value0), (&p.prefix1, &p.value1)],
            &p.suffix,
            &mut f,
        );
        result.load(s, &mut f);
        result.clear(&mut f);
        p.release(&mut f);
        f.instruction(&Instruction::End);
        Ok(self.finish_function(f))
    }

    fn emit_json_stringify_dynamic_helper_body(
        &mut self,
        pairs: &[(&GcLocal<StringValue>, &ValueLocals)],
        suffix: &GcLocal<StringValue>,
        function: &mut Function,
    ) -> GcLocal<StringValue, Nullable> {
        let schema = self.runtime_schema();
        let result = schema
            .reserve_gc_local::<StringValue, Nullable>(function)
            .initialize_null(schema, function);

        let mut prefix_lens: Vec<I32Local> = Vec::with_capacity(pairs.len());
        let offset = schema.reserve_i32_local(function);
        let all_latin1 = schema.reserve_i32_local(function);
        offset.set_constant(0, function);
        all_latin1.set_constant(1, function);

        for &(prefix, _) in pairs {
            let len = schema.reserve_i32_local(function);
            self.emit_string_length_i32(prefix, function);
            len.store(function);
            offset.load(function);
            len.load(function);
            function.instruction(&Instruction::I32Add);
            offset.store(function);
            all_latin1.load(function);
            self.emit_string_is_latin1_i32(prefix, function);
            function.instruction(&Instruction::I32And);
            all_latin1.store(function);
            prefix_lens.push(len);
        }

        let suffix_len = schema.reserve_i32_local(function);
        self.emit_string_length_i32(suffix, function);
        suffix_len.store(function);
        offset.load(function);
        suffix_len.load(function);
        function.instruction(&Instruction::I32Add);
        offset.store(function);
        all_latin1.load(function);
        self.emit_string_is_latin1_i32(suffix, function);
        function.instruction(&Instruction::I32And);
        all_latin1.store(function);

        let miss = self.open_frame(ControlFrameKind::Block, function);
        self.rarely_taken(miss, function);

        // Pass 1: measure dynamic values, track Latin-1 width, and reject
        // non-primitive / huge strings.
        for &(_, val) in pairs {
            self.emit_json_plain_measure_dynamic_value(val, offset, all_latin1, miss, function);
        }

        // Pass 2: allocate one exact `Latin1StringConstruction` when every
        // prefix, dynamic string, and suffix is Latin-1; otherwise UTF-16.
        all_latin1.load(function);
        self.open_frame(ControlFrameKind::If, function);
        {
            let construction = Latin1StringConstruction::allocate(
                schema,
                schema.reserve_gc_local(function),
                offset,
                function,
            );
            offset.set_constant(0, function);
            let src_off = schema.reserve_i32_local(function);

            for (&p_len, &(prefix, val)) in prefix_lens.iter().zip(pairs.iter()) {
                let p_l = schema.reserve_gc_local(function).initialize(
                    prefix
                        .load(schema, function)
                        .cast_subtype::<Latin1String>(schema, function),
                    function,
                );
                let p_bytes = schema.reserve_gc_local(function).initialize(
                    schema
                        .field(Latin1StringSchema::BYTES)
                        .read(&p_l, schema, function)
                        .reference(),
                    function,
                );
                schema
                    .field(Latin1StringSchema::OFFSET)
                    .read(&p_l, schema, function)
                    .store(src_off, function);
                p_l.clear(function);
                construction
                    .copy_bytes_range_from(offset, &p_bytes, src_off, p_len, schema, function);
                p_bytes.clear(function);
                offset.load(function);
                p_len.load(function);
                function.instruction(&Instruction::I32Add);
                offset.store(function);
                self.emit_json_plain_write_dynamic_value_latin1(
                    &construction,
                    offset,
                    val,
                    miss,
                    function,
                );
            }
            let s_l = schema.reserve_gc_local(function).initialize(
                suffix
                    .load(schema, function)
                    .cast_subtype::<Latin1String>(schema, function),
                function,
            );
            let s_bytes = schema.reserve_gc_local(function).initialize(
                schema
                    .field(Latin1StringSchema::BYTES)
                    .read(&s_l, schema, function)
                    .reference(),
                function,
            );
            schema
                .field(Latin1StringSchema::OFFSET)
                .read(&s_l, schema, function)
                .store(src_off, function);
            s_l.clear(function);
            construction
                .copy_bytes_range_from(offset, &s_bytes, src_off, suffix_len, schema, function);
            s_bytes.clear(function);
            schema.release_i32_local(src_off, function);
            result.replace(construction.publish(schema, function).nullable(), function);
        }
        function.instruction(&Instruction::Else);
        {
            let construction = StringConstruction::allocate(
                schema,
                schema.reserve_gc_local(function),
                offset,
                function,
            );
            offset.set_constant(0, function);

            for (&p_len, &(prefix, val)) in prefix_lens.iter().zip(pairs.iter()) {
                construction.copy_string_from(
                    offset,
                    prefix,
                    self.runtime_helper_base,
                    schema,
                    function,
                );
                offset.load(function);
                p_len.load(function);
                function.instruction(&Instruction::I32Add);
                offset.store(function);
                self.emit_json_plain_write_dynamic_value(
                    &construction,
                    offset,
                    val,
                    miss,
                    function,
                );
            }
            construction.copy_string_from(
                offset,
                suffix,
                self.runtime_helper_base,
                schema,
                function,
            );
            result.replace(construction.publish(schema, function).nullable(), function);
        }
        self.pop_control(ControlFrameKind::If);
        function.instruction(&Instruction::End);

        self.pop_control(ControlFrameKind::Block);
        function.instruction(&Instruction::End);

        schema.release_i32_local(suffix_len, function);
        for p_len in prefix_lens.into_iter().rev() {
            schema.release_i32_local(p_len, function);
        }
        schema.release_i32_local(all_latin1, function);
        schema.release_i32_local(offset, function);
        result
    }

    /// Emits `ExprIr::ConstantTableLookup` (`Object.hasOwn(table, key)` or
    /// `table[key]`) with zero allocations on the fast path and lazy
    /// materialization of `table_binding` on any cold fallback.
    pub(crate) fn emit_constant_table_lookup(
        &mut self,
        lookup: &ConstantTableLookupIr,
        continuation: &CallContinuation,
        output: &ValueLocals,
        function: &mut Function,
    ) -> Result<(), EmitError> {
        let storage = self.lookup_binding(&lookup.table_binding).ok_or_else(|| {
            EmitError::unsupported(format!(
                "constant table lookup missing binding `{}`",
                lookup.table_binding
            ))
        })?;
        match &lookup.kind {
            ConstantTableLookupKindIr::HasOwn {
                callee,
                object_receiver,
            } => self.emit_constant_table_has_own(
                storage,
                callee,
                object_receiver,
                &lookup.key,
                &lookup.entries,
                continuation,
                output,
                function,
            ),
            ConstantTableLookupKindIr::Get => self.emit_constant_table_get(
                storage,
                &lookup.key,
                &lookup.entries,
                output,
                function,
            ),
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn emit_constant_table_has_own(
        &mut self,
        storage: BindingStorage,
        callee_expr: &TypedExpr,
        receiver_expr: &TypedExpr,
        key_expr: &TypedExpr,
        entries: &[(String, TypedExpr)],
        continuation: &CallContinuation,
        output: &ValueLocals,
        function: &mut Function,
    ) -> Result<(), EmitError> {
        let schema = self.runtime_schema();
        let callee = schema.reserve_value_local(function);
        let proven = self.compile_intrinsic_method_or_value(
            callee_expr,
            IntrinsicMethodReceiver::ObjectConstructor,
            "hasOwn",
            &callee,
            function,
        )?;
        self.emit_propagate_current_throw_if_needed(function);

        let receiver = schema.reserve_value_local(function);
        self.compile_expr_to_value(receiver_expr, &receiver, function)?;
        self.emit_propagate_current_throw_if_needed(function);

        let table = schema.reserve_value_local(function);
        self.read_binding_to_locals(storage, &table, function)?;

        let key = schema.reserve_value_local(function);
        self.compile_expr_to_value(key_expr, &key, function)?;
        self.emit_propagate_current_throw_if_needed(function);

        let done = self.open_frame(ControlFrameKind::Block, function);
        let miss = self.open_frame(ControlFrameKind::Block, function);
        self.rarely_taken(miss, function);

        // Fast path requires unmaterialized table (`Undefined`) and canonical `%Object.hasOwn%`.
        table.tag().load(function);
        function.instruction(&Instruction::I32Const(WasmRuntimeValueTag::Undefined.tag()));
        function.instruction(&Instruction::I32Ne);
        self.emit_branch_if_to_target(miss, function);

        self.emit_proven_or_native_builtin(
            &callee,
            StandardBuiltinId::ObjectHasOwn,
            proven,
            miss,
            function,
        );

        // Symbol keys are never own properties of a static-string-keyed table.
        key.tag().load(function);
        function.instruction(&Instruction::I32Const(WasmRuntimeValueTag::Symbol.tag()));
        function.instruction(&Instruction::I32Eq);
        self.open_frame(ControlFrameKind::If, function);
        output.set_scalar(ScalarValue::Boolean(false), function);
        self.emit_branch_to_target(done, function);
        self.pop_control(ControlFrameKind::If);
        function.instruction(&Instruction::End);

        // Non-String keys (Number/Boolean/Object/Null/Undefined/BigInt) take the cold fallback.
        key.tag().load(function);
        function.instruction(&Instruction::I32Const(WasmRuntimeValueTag::String.tag()));
        function.instruction(&Instruction::I32Ne);
        self.emit_branch_if_to_target(miss, function);

        let key_str = schema.reserve_non_null_gc_local(function).initialize(
            key.cast_reference::<StringValue>(schema, function),
            function,
        );
        let key_len = schema.reserve_i32_local(function);
        self.emit_string_length_i32(&key_str, function);
        key_len.store(function);

        let matched = self.open_frame(ControlFrameKind::Block, function);
        for (entry_key, _) in entries {
            self.emit_table_key_equals_i32(&key_str, key_len, entry_key, function)?;
            self.open_frame(ControlFrameKind::If, function);
            output.set_scalar(ScalarValue::Boolean(true), function);
            self.emit_branch_to_target(matched, function);
            self.pop_control(ControlFrameKind::If);
            function.instruction(&Instruction::End);
        }
        output.set_scalar(ScalarValue::Boolean(false), function);
        self.pop_control(ControlFrameKind::Block);
        function.instruction(&Instruction::End);

        schema.release_i32_local(key_len, function);
        key_str.clear(function);
        self.emit_branch_to_target(done, function);

        // Cold fallback: lazily materialize `table_binding` if still `Undefined`,
        // then call `callee(table, key)`.
        self.pop_control(ControlFrameKind::Block);
        function.instruction(&Instruction::End);
        function.rarely_reached();
        self.emit_materialize_constant_table_if_needed(storage, &table, entries, function)?;
        let argv = self.emit_pre_evaluated_arg_vector(&[&table, &key], function);
        self.emit_indirect_call_with_argv_to_value(
            &callee,
            &receiver,
            &argv,
            continuation,
            output,
            function,
        )?;
        argv.clear(function);

        self.pop_control(ControlFrameKind::Block);
        function.instruction(&Instruction::End);
        key.clear(function);
        table.clear(function);
        if let Some(flag) = proven {
            schema.release_i32_local(flag, function);
        }
        receiver.clear(function);
        callee.clear(function);
        Ok(())
    }

    fn emit_constant_table_get(
        &mut self,
        storage: BindingStorage,
        key_expr: &TypedExpr,
        entries: &[(String, TypedExpr)],
        output: &ValueLocals,
        function: &mut Function,
    ) -> Result<(), EmitError> {
        let schema = self.runtime_schema();
        let table = schema.reserve_value_local(function);
        self.read_binding_to_locals(storage, &table, function)?;

        let key = schema.reserve_value_local(function);
        self.compile_expr_to_value(key_expr, &key, function)?;
        self.emit_propagate_current_throw_if_needed(function);

        let done = self.open_frame(ControlFrameKind::Block, function);
        let miss = self.open_frame(ControlFrameKind::Block, function);
        self.rarely_taken(miss, function);

        table.tag().load(function);
        function.instruction(&Instruction::I32Const(WasmRuntimeValueTag::Undefined.tag()));
        function.instruction(&Instruction::I32Ne);
        self.emit_branch_if_to_target(miss, function);

        key.tag().load(function);
        function.instruction(&Instruction::I32Const(WasmRuntimeValueTag::String.tag()));
        function.instruction(&Instruction::I32Ne);
        self.emit_branch_if_to_target(miss, function);

        let key_str = schema.reserve_non_null_gc_local(function).initialize(
            key.cast_reference::<StringValue>(schema, function),
            function,
        );
        let key_len = schema.reserve_i32_local(function);
        self.emit_string_length_i32(&key_str, function);
        key_len.store(function);

        let hit = self.open_frame(ControlFrameKind::Block, function);
        for (entry_key, entry_val) in entries {
            self.emit_table_key_equals_i32(&key_str, key_len, entry_key, function)?;
            self.open_frame(ControlFrameKind::If, function);
            self.compile_expr_to_value(entry_val, output, function)?;
            self.emit_branch_to_target(hit, function);
            self.pop_control(ControlFrameKind::If);
            function.instruction(&Instruction::End);
        }
        // Key not in table: branch to materialize & check `Object.prototype`.
        self.emit_branch_to_target(miss, function);
        self.pop_control(ControlFrameKind::Block);
        function.instruction(&Instruction::End);
        schema.release_i32_local(key_len, function);
        key_str.clear(function);
        self.emit_branch_to_target(done, function);

        // Cold fallback: materialize `table_binding` and perform normal dynamic `GetV`.
        self.pop_control(ControlFrameKind::Block);
        function.instruction(&Instruction::End);
        function.rarely_reached();
        self.emit_materialize_constant_table_if_needed(storage, &table, entries, function)?;
        let read_args = crate::runtime_helpers::DynamicPropertyReadArguments::new(
            &table,
            &table,
            &key,
            self.current_environment(),
            self.current_program(),
        );
        if self.can_emit_throwing_js_call() {
            self.emit_call_eq_helper_value_or_propagate(read_args, output, function)?;
        } else {
            let pending = schema.reserve_completion(function);
            schema.call_eq_helper_catching(
                read_args,
                &pending,
                self.runtime_helper_base()?,
                function,
            );
            self.emit_propagate_pending_throw(&pending, &[&table, &key, pending.value()], function);
            output.copy_from(pending.value(), function);
            pending.clear(function);
        }

        self.pop_control(ControlFrameKind::Block);
        function.instruction(&Instruction::End);
        key.clear(function);
        table.clear(function);
        Ok(())
    }

    // ------------------------------------------------------------------------
    // Shared internal helpers for JsonStringifyPlainObject & ConstantTableLookup
    // ------------------------------------------------------------------------

    fn compile_intrinsic_method_or_value(
        &mut self,
        callee_expr: &TypedExpr,
        owner: IntrinsicMethodReceiver,
        expected_name: &str,
        callee: &ValueLocals,
        function: &mut Function,
    ) -> Result<Option<I32Local>, EmitError> {
        let schema = self.runtime_schema();
        if let Some((target, name)) = static_member_expr(callee_expr) {
            if name == expected_name {
                if let Some(property) = self
                    .strings
                    .intrinsic_named_data_property(owner.layout(), name)
                {
                    let proven = schema.reserve_i32_local(function);
                    self.compile_intrinsic_method_read(
                        IntrinsicMethodReadTarget::Single {
                            owner,
                            property,
                            require_current_realm: true,
                        },
                        callee_expr,
                        target,
                        name,
                        callee,
                        Some(proven),
                        function,
                    )?;
                    return Ok(Some(proven));
                }
            }
        }
        self.compile_expr_to_value(callee_expr, callee, function)?;
        Ok(None)
    }

    fn emit_proven_or_native_builtin(
        &mut self,
        callee: &ValueLocals,
        builtin: StandardBuiltinId,
        proven: Option<I32Local>,
        miss: ControlTarget,
        function: &mut Function,
    ) {
        if let Some(flag) = proven {
            let proved = self.open_frame(ControlFrameKind::Block, function);
            flag.load(function);
            self.emit_branch_if_to_target(proved, function);
            self.emit_current_native_builtin_or_branch(callee, builtin, miss, function);
            self.pop_control(ControlFrameKind::Block);
            function.instruction(&Instruction::End);
        } else {
            self.emit_current_native_builtin_or_branch(callee, builtin, miss, function);
        }
    }

    fn emit_json_plain_measure_dynamic_value(
        &mut self,
        value: &ValueLocals,
        offset: I32Local,
        all_latin1: I32Local,
        miss: ControlTarget,
        function: &mut Function,
    ) {
        let schema = self.runtime_schema();
        let measured = self.open_frame(ControlFrameKind::Block, function);

        // String: length + 2 quotes (bounded so sum stays in i32 domain).
        value.tag().load(function);
        function.instruction(&Instruction::I32Const(WasmRuntimeValueTag::String.tag()));
        function.instruction(&Instruction::I32Eq);
        self.open_frame(ControlFrameKind::If, function);
        let string = schema.reserve_non_null_gc_local(function).initialize(
            value.cast_reference::<StringValue>(schema, function),
            function,
        );
        let length = schema.reserve_i32_local(function);
        self.emit_string_length_i32(&string, function);
        length.store(function);
        all_latin1.load(function);
        self.emit_string_is_latin1_i32(&string, function);
        function.instruction(&Instruction::I32And);
        all_latin1.store(function);
        string.clear(function);
        length.load(function);
        function.instruction(&Instruction::I32Const(MAX_INLINE_JSON_STRING_UNITS));
        function.instruction(&Instruction::I32GtU);
        self.emit_branch_if_to_target(miss, function);
        offset.load(function);
        length.load(function);
        function.instruction(&Instruction::I32Add);
        function.instruction(&Instruction::I32Const(2));
        function.instruction(&Instruction::I32Add);
        offset.store(function);
        schema.release_i32_local(length, function);
        self.emit_branch_to_target(measured, function);
        self.pop_control(ControlFrameKind::If);
        function.instruction(&Instruction::End);

        // Safe integer Number (reuses exact JSON integer width measure).
        value.tag().load(function);
        function.instruction(&Instruction::I32Const(WasmRuntimeValueTag::Number.tag()));
        function.instruction(&Instruction::I32Eq);
        self.open_frame(ControlFrameKind::If, function);
        self.emit_json_integer_decimal(
            offset,
            value,
            JsonIntegerPass::<fn(I32Local, I32Local, &mut Function)>::Measure,
            miss,
            function,
        );
        self.emit_branch_to_target(measured, function);
        self.pop_control(ControlFrameKind::If);
        function.instruction(&Instruction::End);

        // Boolean: "true" (4) or "false" (5).
        value.tag().load(function);
        function.instruction(&Instruction::I32Const(WasmRuntimeValueTag::Boolean.tag()));
        function.instruction(&Instruction::I32Eq);
        self.open_frame(ControlFrameKind::If, function);
        offset.load(function);
        function.instruction(&Instruction::I32Const(5));
        function.instruction(&Instruction::I32Const(4));
        value.scalar().load(function);
        function.instruction(&Instruction::I64Eqz);
        function.instruction(&Instruction::Select);
        function.instruction(&Instruction::I32Add);
        offset.store(function);
        self.emit_branch_to_target(measured, function);
        self.pop_control(ControlFrameKind::If);
        function.instruction(&Instruction::End);

        // Null: "null" (4).
        value.tag().load(function);
        function.instruction(&Instruction::I32Const(WasmRuntimeValueTag::Null.tag()));
        function.instruction(&Instruction::I32Eq);
        self.open_frame(ControlFrameKind::If, function);
        offset.load(function);
        function.instruction(&Instruction::I32Const(4));
        function.instruction(&Instruction::I32Add);
        offset.store(function);
        self.emit_branch_to_target(measured, function);
        self.pop_control(ControlFrameKind::If);
        function.instruction(&Instruction::End);

        // Undefined, Object, Array, Function, Symbol, BigInt -> cold fallback.
        self.emit_branch_to_target(miss, function);
        self.pop_control(ControlFrameKind::Block);
        function.instruction(&Instruction::End);
    }

    fn emit_json_plain_write_dynamic_value_latin1(
        &mut self,
        construction: &Latin1StringConstruction,
        offset: I32Local,
        value: &ValueLocals,
        miss: ControlTarget,
        function: &mut Function,
    ) {
        let schema = self.runtime_schema();
        let written = self.open_frame(ControlFrameKind::Block, function);

        // String: `"` + plain Latin-1 run (16B SIMD) + `"`, branching to `miss`
        // if any byte requires JSON escaping.
        value.tag().load(function);
        function.instruction(&Instruction::I32Const(WasmRuntimeValueTag::String.tag()));
        function.instruction(&Instruction::I32Eq);
        self.open_frame(ControlFrameKind::If, function);
        self.emit_write_ascii_bytes_latin1(construction, offset, b"\"", function);
        let string = schema.reserve_gc_local(function).initialize(
            value.cast_reference::<Latin1String>(schema, function),
            function,
        );
        let bytes = schema.reserve_gc_local(function).initialize(
            schema
                .field(Latin1StringSchema::BYTES)
                .read(&string, schema, function)
                .reference(),
            function,
        );
        let src_offset = schema.reserve_i32_local(function);
        let length = schema.reserve_i32_local(function);
        schema
            .field(Latin1StringSchema::OFFSET)
            .read(&string, schema, function)
            .store(src_offset, function);
        schema
            .field(Latin1StringSchema::LENGTH)
            .read(&string, schema, function)
            .store(length, function);
        string.clear(function);

        let copied = self.open_frame(ControlFrameKind::Block, function);
        if let Some(base) = self.runtime_helper_base {
            length.load(function);
            function.instruction(&Instruction::I32Const(16));
            function.instruction(&Instruction::I32GeU);
            self.open_frame(ControlFrameKind::If, function);
            let stopped = construction.copy_json_plain_run_range(
                offset, &bytes, src_offset, length, base, schema, function,
            );
            stopped.load(function);
            src_offset.load(function);
            length.load(function);
            function.instruction(&Instruction::I32Add);
            function.instruction(&Instruction::I32Ne);
            schema.release_i32_local(stopped, function);
            self.emit_branch_if_to_target(miss, function);
            offset.load(function);
            length.load(function);
            function.instruction(&Instruction::I32Add);
            offset.store(function);
            self.emit_branch_to_target(copied, function);
            self.pop_control(ControlFrameKind::If);
            function.instruction(&Instruction::End);
        }

        let end = schema.reserve_i32_local(function);
        src_offset.load(function);
        length.load(function);
        function.instruction(&Instruction::I32Add);
        end.store(function);
        let unit = schema.reserve_i32_local(function);
        let loop_done = self.open_frame(ControlFrameKind::Block, function);
        let next = self.open_frame(ControlFrameKind::Loop, function);
        src_offset.load(function);
        end.load(function);
        function.instruction(&Instruction::I32GeU);
        self.emit_branch_if_to_target(loop_done, function);
        schema
            .array_type::<ByteArray>()
            .read(&bytes, src_offset, schema, function)
            .store(unit, function);
        let clean = self.open_frame(ControlFrameKind::Block, function);
        unit.load(function);
        function.instruction(&Instruction::I32Const(0x5d));
        function.instruction(&Instruction::I32GeU);
        self.emit_branch_if_to_target(clean, function);
        self.emit_json_quote_stop_byte(unit, miss, function);
        self.pop_control(ControlFrameKind::Block);
        function.instruction(&Instruction::End);
        construction.write(offset, unit, schema, function);
        offset.load(function);
        function.instruction(&Instruction::I32Const(1));
        function.instruction(&Instruction::I32Add);
        offset.store(function);
        src_offset.load(function);
        function.instruction(&Instruction::I32Const(1));
        function.instruction(&Instruction::I32Add);
        src_offset.store(function);
        self.emit_branch_to_target(next, function);
        self.pop_control(ControlFrameKind::Loop);
        function.instruction(&Instruction::End);
        self.pop_control(ControlFrameKind::Block);
        function.instruction(&Instruction::End);
        schema.release_i32_local(unit, function);
        schema.release_i32_local(end, function);

        self.pop_control(ControlFrameKind::Block);
        function.instruction(&Instruction::End);
        schema.release_i32_local(length, function);
        schema.release_i32_local(src_offset, function);
        bytes.clear(function);
        self.emit_write_ascii_bytes_latin1(construction, offset, b"\"", function);
        self.emit_branch_to_target(written, function);
        self.pop_control(ControlFrameKind::If);
        function.instruction(&Instruction::End);

        // Safe integer Number (already validated in Pass 1).
        value.tag().load(function);
        function.instruction(&Instruction::I32Const(WasmRuntimeValueTag::Number.tag()));
        function.instruction(&Instruction::I32Eq);
        self.open_frame(ControlFrameKind::If, function);
        self.emit_json_integer_decimal(
            offset,
            value,
            JsonIntegerPass::WriteMeasured(|at, unit, f: &mut Function| {
                construction.write(at, unit, schema, f);
            }),
            miss,
            function,
        );
        self.emit_branch_to_target(written, function);
        self.pop_control(ControlFrameKind::If);
        function.instruction(&Instruction::End);

        // Boolean.
        value.tag().load(function);
        function.instruction(&Instruction::I32Const(WasmRuntimeValueTag::Boolean.tag()));
        function.instruction(&Instruction::I32Eq);
        self.open_frame(ControlFrameKind::If, function);
        value.scalar().load(function);
        function.instruction(&Instruction::I64Eqz);
        self.open_frame(ControlFrameKind::If, function);
        self.emit_write_ascii_bytes_latin1(construction, offset, b"false", function);
        function.instruction(&Instruction::Else);
        self.emit_write_ascii_bytes_latin1(construction, offset, b"true", function);
        self.pop_control(ControlFrameKind::If);
        function.instruction(&Instruction::End);
        self.emit_branch_to_target(written, function);
        self.pop_control(ControlFrameKind::If);
        function.instruction(&Instruction::End);

        // Null (only remaining tag admitted by Pass 1).
        self.emit_write_ascii_bytes_latin1(construction, offset, b"null", function);

        self.pop_control(ControlFrameKind::Block);
        function.instruction(&Instruction::End);
    }

    fn emit_json_plain_write_dynamic_value(
        &mut self,
        construction: &StringConstruction,
        offset: I32Local,
        value: &ValueLocals,
        miss: ControlTarget,
        function: &mut Function,
    ) {
        let schema = self.runtime_schema();
        let written = self.open_frame(ControlFrameKind::Block, function);

        // String: `"` + plain run (Latin-1 or UTF-16) + `"`, branching to `miss`
        // if any unit requires JSON escaping or surrogate handling.
        value.tag().load(function);
        function.instruction(&Instruction::I32Const(WasmRuntimeValueTag::String.tag()));
        function.instruction(&Instruction::I32Eq);
        self.open_frame(ControlFrameKind::If, function);
        self.emit_write_ascii_bytes(construction, offset, b"\"", function);
        let string = schema.reserve_non_null_gc_local(function).initialize(
            value.cast_reference::<StringValue>(schema, function),
            function,
        );
        let length = schema.reserve_i32_local(function);
        let src_offset = schema.reserve_i32_local(function);
        let end = schema.reserve_i32_local(function);
        let unit = schema.reserve_i32_local(function);
        self.emit_string_length_i32(&string, function);
        length.store(function);

        self.emit_string_is_latin1_i32(&string, function);
        self.open_frame(ControlFrameKind::If, function);
        {
            let l = schema.reserve_gc_local(function).initialize(
                string
                    .load(schema, function)
                    .cast_subtype::<Latin1String>(schema, function),
                function,
            );
            let bytes = schema.reserve_gc_local(function).initialize(
                schema
                    .field(Latin1StringSchema::BYTES)
                    .read(&l, schema, function)
                    .reference(),
                function,
            );
            schema
                .field(Latin1StringSchema::OFFSET)
                .read(&l, schema, function)
                .store(src_offset, function);
            l.clear(function);
            src_offset.load(function);
            length.load(function);
            function.instruction(&Instruction::I32Add);
            end.store(function);
            let loop_done = self.open_frame(ControlFrameKind::Block, function);
            let next = self.open_frame(ControlFrameKind::Loop, function);
            src_offset.load(function);
            end.load(function);
            function.instruction(&Instruction::I32GeU);
            self.emit_branch_if_to_target(loop_done, function);
            schema
                .array_type::<ByteArray>()
                .read(&bytes, src_offset, schema, function)
                .store(unit, function);
            let clean = self.open_frame(ControlFrameKind::Block, function);
            unit.load(function);
            function.instruction(&Instruction::I32Const(0x5d));
            function.instruction(&Instruction::I32GeU);
            self.emit_branch_if_to_target(clean, function);
            self.emit_json_quote_stop_byte(unit, miss, function);
            self.pop_control(ControlFrameKind::Block);
            function.instruction(&Instruction::End);
            construction.write(offset, unit, schema, function);
            offset.load(function);
            function.instruction(&Instruction::I32Const(1));
            function.instruction(&Instruction::I32Add);
            offset.store(function);
            src_offset.load(function);
            function.instruction(&Instruction::I32Const(1));
            function.instruction(&Instruction::I32Add);
            src_offset.store(function);
            self.emit_branch_to_target(next, function);
            self.pop_control(ControlFrameKind::Loop);
            function.instruction(&Instruction::End);
            self.pop_control(ControlFrameKind::Block);
            function.instruction(&Instruction::End);
            bytes.clear(function);
        }
        function.instruction(&Instruction::Else);
        {
            let u = schema.reserve_gc_local(function).initialize(
                string
                    .load(schema, function)
                    .cast_subtype::<Utf16String>(schema, function),
                function,
            );
            let units = schema.reserve_gc_local(function).initialize(
                schema
                    .field(Utf16StringSchema::UNITS)
                    .read(&u, schema, function)
                    .reference(),
                function,
            );
            schema
                .field(Utf16StringSchema::OFFSET)
                .read(&u, schema, function)
                .store(src_offset, function);
            u.clear(function);
            src_offset.load(function);
            length.load(function);
            function.instruction(&Instruction::I32Add);
            end.store(function);

            let copied = self.open_frame(ControlFrameKind::Block, function);
            if let Some(base) = self.runtime_helper_base {
                length.load(function);
                function.instruction(&Instruction::I32Const(16));
                function.instruction(&Instruction::I32GeU);
                self.open_frame(ControlFrameKind::If, function);
                let stopped = construction.copy_json_plain_run_range(
                    offset, &units, src_offset, length, base, schema, function,
                );
                stopped.load(function);
                end.load(function);
                function.instruction(&Instruction::I32Ne);
                schema.release_i32_local(stopped, function);
                self.emit_branch_if_to_target(miss, function);
                offset.load(function);
                length.load(function);
                function.instruction(&Instruction::I32Add);
                offset.store(function);
                self.emit_branch_to_target(copied, function);
                self.pop_control(ControlFrameKind::If);
                function.instruction(&Instruction::End);
            }

            let loop_done = self.open_frame(ControlFrameKind::Block, function);
            let next = self.open_frame(ControlFrameKind::Loop, function);
            src_offset.load(function);
            end.load(function);
            function.instruction(&Instruction::I32GeU);
            self.emit_branch_if_to_target(loop_done, function);
            schema
                .array_type::<CodeUnitArray>()
                .read(&units, src_offset, schema, function)
                .store(unit, function);
            let clean = self.open_frame(ControlFrameKind::Block, function);
            unit.load(function);
            function.instruction(&Instruction::I32Const(0x5d));
            function.instruction(&Instruction::I32Sub);
            function.instruction(&Instruction::I32Const(0xd800 - 0x5d));
            function.instruction(&Instruction::I32LtU);
            self.emit_branch_if_to_target(clean, function);
            self.emit_json_quote_stop_latin1(unit, miss, function);
            self.pop_control(ControlFrameKind::Block);
            function.instruction(&Instruction::End);
            construction.write(offset, unit, schema, function);
            offset.load(function);
            function.instruction(&Instruction::I32Const(1));
            function.instruction(&Instruction::I32Add);
            offset.store(function);
            src_offset.load(function);
            function.instruction(&Instruction::I32Const(1));
            function.instruction(&Instruction::I32Add);
            src_offset.store(function);
            self.emit_branch_to_target(next, function);
            self.pop_control(ControlFrameKind::Loop);
            function.instruction(&Instruction::End);
            self.pop_control(ControlFrameKind::Block);
            function.instruction(&Instruction::End);
            self.pop_control(ControlFrameKind::Block);
            function.instruction(&Instruction::End);
            units.clear(function);
        }
        self.pop_control(ControlFrameKind::If);
        function.instruction(&Instruction::End);

        schema.release_i32_local(unit, function);
        schema.release_i32_local(end, function);
        schema.release_i32_local(src_offset, function);
        schema.release_i32_local(length, function);
        string.clear(function);
        self.emit_write_ascii_bytes(construction, offset, b"\"", function);
        self.emit_branch_to_target(written, function);
        self.pop_control(ControlFrameKind::If);
        function.instruction(&Instruction::End);

        // Safe integer Number (already validated in Pass 1).
        value.tag().load(function);
        function.instruction(&Instruction::I32Const(WasmRuntimeValueTag::Number.tag()));
        function.instruction(&Instruction::I32Eq);
        self.open_frame(ControlFrameKind::If, function);
        self.emit_json_integer_decimal(
            offset,
            value,
            JsonIntegerPass::WriteMeasured(|at, unit, f: &mut Function| {
                construction.write(at, unit, schema, f);
            }),
            miss,
            function,
        );
        self.emit_branch_to_target(written, function);
        self.pop_control(ControlFrameKind::If);
        function.instruction(&Instruction::End);

        // Boolean.
        value.tag().load(function);
        function.instruction(&Instruction::I32Const(WasmRuntimeValueTag::Boolean.tag()));
        function.instruction(&Instruction::I32Eq);
        self.open_frame(ControlFrameKind::If, function);
        value.scalar().load(function);
        function.instruction(&Instruction::I64Eqz);
        self.open_frame(ControlFrameKind::If, function);
        self.emit_write_ascii_bytes(construction, offset, b"false", function);
        function.instruction(&Instruction::Else);
        self.emit_write_ascii_bytes(construction, offset, b"true", function);
        self.pop_control(ControlFrameKind::If);
        function.instruction(&Instruction::End);
        self.emit_branch_to_target(written, function);
        self.pop_control(ControlFrameKind::If);
        function.instruction(&Instruction::End);

        // Null (only remaining tag admitted by Pass 1).
        self.emit_write_ascii_bytes(construction, offset, b"null", function);

        self.pop_control(ControlFrameKind::Block);
        function.instruction(&Instruction::End);
    }

    fn emit_write_ascii_bytes_latin1(
        &self,
        construction: &Latin1StringConstruction,
        offset: I32Local,
        bytes: &[u8],
        function: &mut Function,
    ) {
        let schema = self.runtime_schema();
        let unit = schema.reserve_i32_local(function);
        for &byte in bytes {
            unit.set_constant(i32::from(byte), function);
            construction.write(offset, unit, schema, function);
            offset.load(function);
            function.instruction(&Instruction::I32Const(1));
            function.instruction(&Instruction::I32Add);
            offset.store(function);
        }
        schema.release_i32_local(unit, function);
    }

    fn emit_write_ascii_bytes(
        &self,
        construction: &StringConstruction,
        offset: I32Local,
        bytes: &[u8],
        function: &mut Function,
    ) {
        let schema = self.runtime_schema();
        let unit = schema.reserve_i32_local(function);
        for &byte in bytes {
            unit.set_constant(i32::from(byte), function);
            construction.write(offset, unit, schema, function);
            offset.load(function);
            function.instruction(&Instruction::I32Const(1));
            function.instruction(&Instruction::I32Add);
            offset.store(function);
        }
        schema.release_i32_local(unit, function);
    }

    fn emit_table_key_equals_i32(
        &self,
        key_str: &GcLocal<StringValue>,
        key_len: I32Local,
        expected: &str,
        function: &mut Function,
    ) -> Result<(), EmitError> {
        let schema = self.runtime_schema();
        let utf16 = scriptw_ir::decode_js_string_utf16(expected);
        key_len.load(function);
        function.instruction(&Instruction::I32Const(utf16.len() as i32));
        function.instruction(&Instruction::I32Eq);
        if utf16.is_empty() {
            return Ok(());
        }
        function.instruction(&Instruction::If(BlockType::Result(ValType::I32)));
        if utf16.len() <= MAX_INLINE_TABLE_KEY_UNITS {
            let all_latin1 = utf16.iter().all(|&u| u <= 0xFF);
            let src_offset = schema.reserve_i32_local(function);
            let pos = schema.reserve_i32_local(function);
            self.emit_string_is_latin1_i32(key_str, function);
            if all_latin1 {
                function.likely(&Instruction::If(BlockType::Result(ValType::I32)));
                let l = schema.reserve_gc_local(function).initialize(
                    key_str
                        .load(schema, function)
                        .cast_subtype::<Latin1String>(schema, function),
                    function,
                );
                let bytes = schema.reserve_gc_local(function).initialize(
                    schema
                        .field(Latin1StringSchema::BYTES)
                        .read(&l, schema, function)
                        .reference(),
                    function,
                );
                schema
                    .field(Latin1StringSchema::OFFSET)
                    .read(&l, schema, function)
                    .store(src_offset, function);
                l.clear(function);
                let byte_array = schema.array_type::<ByteArray>();
                for (idx, &code_unit) in utf16.iter().enumerate() {
                    let at = if idx == 0 {
                        src_offset
                    } else {
                        src_offset.load(function);
                        function.instruction(&Instruction::I32Const(idx as i32));
                        function.instruction(&Instruction::I32Add);
                        pos.store(function);
                        pos
                    };
                    byte_array.read(&bytes, at, schema, function);
                    function.instruction(&Instruction::I32Const(i32::from(code_unit)));
                    function.instruction(&Instruction::I32Eq);
                    if idx > 0 {
                        function.instruction(&Instruction::I32And);
                    }
                }
                bytes.clear(function);
            } else {
                function.instruction(&Instruction::If(BlockType::Result(ValType::I32)));
                // A Latin1String can never match a key containing a >0xFF unit.
                function.instruction(&Instruction::I32Const(0));
            }
            function.instruction(&Instruction::Else);
            let u = schema.reserve_gc_local(function).initialize(
                key_str
                    .load(schema, function)
                    .cast_subtype::<Utf16String>(schema, function),
                function,
            );
            let units = schema.reserve_gc_local(function).initialize(
                schema
                    .field(Utf16StringSchema::UNITS)
                    .read(&u, schema, function)
                    .reference(),
                function,
            );
            schema
                .field(Utf16StringSchema::OFFSET)
                .read(&u, schema, function)
                .store(src_offset, function);
            u.clear(function);
            let unit_array = schema.array_type::<CodeUnitArray>();
            for (idx, &code_unit) in utf16.iter().enumerate() {
                let at = if idx == 0 {
                    src_offset
                } else {
                    src_offset.load(function);
                    function.instruction(&Instruction::I32Const(idx as i32));
                    function.instruction(&Instruction::I32Add);
                    pos.store(function);
                    pos
                };
                unit_array.read(&units, at, schema, function);
                function.instruction(&Instruction::I32Const(i32::from(code_unit)));
                function.instruction(&Instruction::I32Eq);
                if idx > 0 {
                    function.instruction(&Instruction::I32And);
                }
            }
            units.clear(function);
            function.instruction(&Instruction::End);
            schema.release_i32_local(pos, function);
            schema.release_i32_local(src_offset, function);
        } else {
            let literal = schema.reserve_non_null_gc_local(function).initialize(
                self.emit_interned_string_reference(expected, function)?,
                function,
            );
            let _ = key_str.load(schema, function);
            let _ = literal.load(schema, function);
            function.instruction(&Instruction::RefEq);
            function.instruction(&Instruction::If(BlockType::Result(ValType::I32)));
            function.instruction(&Instruction::I32Const(1));
            function.instruction(&Instruction::Else);
            if let Some(base) = self.runtime_helper_base {
                let fold = schema.reserve_i32_local(function);
                fold.set_constant(0, function);
                let result = schema.reserve_i32_local(function);
                schema
                    .call_helper(
                        crate::runtime_helpers::StringEqualityArguments::new(
                            key_str, &literal, fold,
                        ),
                        base,
                        function,
                    )
                    .store(result, function);
                result.load(function);
                schema.release_i32_local(result, function);
                schema.release_i32_local(fold, function);
            } else {
                self.emit_string_payload_equality_i32(key_str, &literal, function);
            }
            function.instruction(&Instruction::End);
            literal.clear(function);
        }
        function.instruction(&Instruction::Else);
        function.instruction(&Instruction::I32Const(0));
        function.instruction(&Instruction::End);
        Ok(())
    }

    fn emit_materialize_constant_table_if_needed(
        &mut self,
        storage: BindingStorage,
        table: &ValueLocals,
        entries: &[(String, TypedExpr)],
        function: &mut Function,
    ) -> Result<(), EmitError> {
        table.tag().load(function);
        function.instruction(&Instruction::I32Const(WasmRuntimeValueTag::Undefined.tag()));
        function.instruction(&Instruction::I32Eq);
        self.open_frame(ControlFrameKind::If, function);
        self.emit_plain_object_from_entries(entries, &[], table, function)?;
        self.write_binding_from_locals(storage, table, function);
        self.pop_control(ControlFrameKind::If);
        function.instruction(&Instruction::End);
        Ok(())
    }

    /// Allocates a fresh plain `OrdinaryObject` inheriting from `%Object.prototype%`
    /// and populates each `(key, expr)` in source order, reusing any pre-evaluated
    /// local in `pre_evaluated` so side effects never run twice.
    fn emit_plain_object_from_entries(
        &mut self,
        entries: &[(String, TypedExpr)],
        pre_evaluated: &[(usize, ValueLocals)],
        output: &ValueLocals,
        function: &mut Function,
    ) -> Result<(), EmitError> {
        let schema = self.runtime_schema();
        let prototype = schema.reserve_value_local(function);
        self.emit_source_literal_prototype_to_value(
            crate::environments::global_environment::SourceLiteralPrototype::Object,
            &prototype,
            function,
        );
        let object = schema.reserve_gc_local(function).initialize(
            self.emit_alloc_compact_object_with_prototype(&prototype, function)?,
            function,
        );
        let tmp_val = schema.reserve_value_local(function);
        for (idx, (key_name, value_expr)) in entries.iter().enumerate() {
            let name = schema.reserve_gc_local(function).initialize(
                self.emit_interned_string_reference(key_name, function)?,
                function,
            );
            let prop_key = PropertyKeyLocals::from_string(schema, &name, function);
            name.clear(function);
            let val_ref = if let Some((_, existing)) = pre_evaluated
                .iter()
                .find(|(entry_idx, _)| *entry_idx == idx)
            {
                existing
            } else {
                self.compile_expr_to_value(value_expr, &tmp_val, function)?;
                self.emit_propagate_current_throw_if_needed(function);
                &tmp_val
            };
            self.emit_object_append_data_property_with_flags(
                &object, &prop_key, val_ref, true, true, true, function,
            )?;
            prop_key.clear(function);
        }
        output.set_reference(&object, schema, function);
        tmp_val.clear(function);
        object.clear(function);
        prototype.clear(function);
        Ok(())
    }
}
