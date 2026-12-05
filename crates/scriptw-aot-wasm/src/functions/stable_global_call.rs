//! A fresh script's audited, never-written global source declaration.
use super::*;
use crate::function_entry::{LocalArgumentCallInputs, LocalArgumentsArity};
use crate::gc_types::{FunctionObject, LocalArgumentsCallable, ValueLocals};

impl FunctionBuilder<'_> {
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
        let result = schema.reserve_completion(f);
        let inputs = LocalArgumentCallInputs::<LocalArgumentsCallable>::call(
            receiver,
            &arguments,
            &realm,
            self.current_program(),
        );
        result.store_call(inputs.emit_planned_call(&callable, &entry, schema, f), f);
        realm.clear(f);
        callable.clear(f);
        for value in saved.into_iter().rev() {
            value.clear(f);
        }
        self.emit_propagate_pending_throw(&result, &[], f);
        output.copy_from(result.value(), f);
        result.clear(f);
        Ok(true)
    }
}
