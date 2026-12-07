//! A fresh script's audited, never-written global source declaration.
use super::*;
use crate::function_entry::{
    LocalArgumentCallInputs, LocalArgumentsArity, PlannedLocalArgumentsEntry,
};
use crate::gc_types::{FunctionObject, GcLocal, LocalArgumentsCallable, ValueLocals};

impl FunctionBuilder<'_> {
    /// Stores a newly instantiated top-level `ClosedScript::stable_globals`
    /// `FunctionObject` into its P-local cached global during
    /// `emit_entry_global_declarations` so subsequent calls bypass global reads.
    pub(crate) fn emit_cache_stable_global_function(
        &mut self,
        name: &str,
        callable: &GcLocal<FunctionObject>,
        f: &mut Function,
    ) -> Result<(), EmitError> {
        let Some(site) = self.cached_stable_global_function_global(name)? else {
            return Ok(());
        };
        let schema = self.runtime_schema();
        site.store(callable.load(schema, f), f);
        Ok(())
    }

    /// Calls an audited closed-script stable global function directly from its
    /// cached P-local `FunctionObject` global without emitting a global read
    /// site. Intended to run immediately before `compile_callee_to_value`.
    pub(crate) fn try_emit_pre_evaluated_stable_global_call(
        &mut self,
        callee_expression: &TypedExpr,
        this_expression: Option<&TypedExpr>,
        arguments: &[TypedExpr],
        continuation: &CallContinuation,
        output: &ValueLocals,
        f: &mut Function,
    ) -> Result<bool, EmitError> {
        if this_expression.is_some()
            || !matches!(continuation, CallContinuation::Continue)
            || self.planned_entry().and_then(|e| e.source_body_owner())
                != Some(crate::function_layout::SourceBodyOwner::Program)
        {
            return Ok(false);
        }
        let (ExprIr::GlobalIdentifierRead { name } | ExprIr::GlobalPropertyRead { name }) =
            &callee_expression.expr
        else {
            return Ok(false);
        };
        if arguments.len() > LocalArgumentsArity::Narrow.slot_count()
            || arguments.iter().any(|a| {
                matches!(
                    a.expr,
                    ExprIr::SpreadArgument(_) | ExprIr::CapturedArgumentList(_)
                )
            })
        {
            return Ok(false);
        }
        let Some(entry) = self.functions.stable_global_entry(name).cloned() else {
            return Ok(false);
        };
        let Some(site) = self.cached_stable_global_function_global(name)? else {
            return Ok(false);
        };
        // Top-level FunctionDeclarations are hoisted and instantiated in
        // GlobalDeclarationInstantiation before any script statement runs.
        let schema = self.runtime_schema();
        let callable = schema
            .reserve_non_null_gc_local(f)
            .initialize(site.load(schema, f).require_non_null(f), f);
        let receiver = schema.reserve_value_local(f);
        receiver.set_undefined(f);
        let emitted =
            self.emit_stable_global_narrow_call(&callable, &entry, &receiver, arguments, output, f);
        receiver.clear(f);
        callable.clear(f);
        emitted?;
        Ok(true)
    }

    pub(super) fn try_emit_stable_global_call(
        &mut self,
        expression: &TypedExpr,
        callee: &ValueLocals,
        receiver: &ValueLocals,
        arguments: &[TypedExpr],
        output: &ValueLocals,
        f: &mut Function,
    ) -> Result<bool, EmitError> {
        let (ExprIr::GlobalIdentifierRead { name } | ExprIr::GlobalPropertyRead { name }) =
            &expression.expr
        else {
            return Ok(false);
        };
        if arguments.len() > LocalArgumentsArity::Narrow.slot_count()
            || arguments.iter().any(|a| {
                matches!(
                    a.expr,
                    ExprIr::SpreadArgument(_) | ExprIr::CapturedArgumentList(_)
                )
            })
            || self.planned_entry().and_then(|e| e.source_body_owner())
                != Some(crate::function_layout::SourceBodyOwner::Program)
        {
            return Ok(false);
        }
        let Some(entry) = self.functions.stable_global_entry(name).cloned() else {
            return Ok(false);
        };
        // The global read has already completed. Keep its actual closure across
        // argument evaluation and enter with its original function context.
        let schema = self.runtime_schema();
        let callable = schema
            .reserve_non_null_gc_local(f)
            .initialize(callee.cast_reference::<FunctionObject>(schema, f), f);
        let emitted =
            self.emit_stable_global_narrow_call(&callable, &entry, receiver, arguments, output, f);
        callable.clear(f);
        emitted?;
        Ok(true)
    }

    fn emit_stable_global_narrow_call(
        &mut self,
        callable: &GcLocal<FunctionObject>,
        entry: &PlannedLocalArgumentsEntry,
        receiver: &ValueLocals,
        arguments: &[TypedExpr],
        output: &ValueLocals,
        f: &mut Function,
    ) -> Result<(), EmitError> {
        let schema = self.runtime_schema();
        let mut saved = Vec::with_capacity(arguments.len());
        for argument in arguments {
            let value = schema.reserve_value_local(f);
            self.compile_expr_to_value(argument, &value, f)?;
            self.emit_propagate_current_throw_if_needed(f);
            saved.push(value);
        }
        let arguments = saved.iter().collect::<Vec<_>>();
        // A closed fresh script has only its initial Realm, and this sloppy
        // body cannot leave its caller through a proper tail call.
        let realm = self.load_current_realm(f);
        let inputs = LocalArgumentCallInputs::<LocalArgumentsCallable>::call(
            receiver,
            &arguments,
            &realm,
            self.current_program(),
        );
        if self.can_emit_throwing_js_call() {
            inputs.emit_planned_call_throwing(callable, entry, output, schema, f);
            realm.clear(f);
            for value in saved.into_iter().rev() {
                value.clear(f);
            }
            return Ok(());
        }
        let result = schema.reserve_completion(f);
        let helper_base = self.runtime_helper_base()?;
        inputs.emit_planned_call_catching(callable, entry, &result, schema, helper_base, f);
        realm.clear(f);
        for value in saved.into_iter().rev() {
            value.clear(f);
        }
        self.emit_propagate_pending_throw(&result, &[], f);
        output.copy_from(result.value(), f);
        result.clear(f);
        Ok(())
    }
}
