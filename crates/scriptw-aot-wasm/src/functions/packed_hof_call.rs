//! An untouched Array prototype and empty own property table prove the
//! method Get. The ordinary call owns every miss.
use super::*;
use crate::function_layout::SourceBodyOwner;
use crate::gc_types::ValueLocals;
use crate::intrinsics::IntrinsicPropertyLayoutId;

mod body;
mod callback;
mod iteration;
use callback::HofCallbackPlan;
use iteration::{PackedHofMethodGuard, ReduceInitialValue};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum PackedHof {
    Find,
    Filter,
    Map,
    Reduce,
    ForEach,
    Some,
    Every,
}

impl PackedHof {
    pub(super) fn named(name: &str) -> Option<Self> {
        match name {
            "find" => Some(Self::Find),
            "filter" => Some(Self::Filter),
            "map" => Some(Self::Map),
            "reduce" => Some(Self::Reduce),
            "forEach" => Some(Self::ForEach),
            "some" => Some(Self::Some),
            "every" => Some(Self::Every),
            _ => None,
        }
    }

    pub(super) const fn standard_builtin(self) -> StandardBuiltinId {
        match self {
            Self::Find => StandardBuiltinId::ArrayPrototypeFind,
            Self::Filter => StandardBuiltinId::ArrayPrototypeFilter,
            Self::Map => StandardBuiltinId::ArrayPrototypeMap,
            Self::Reduce => StandardBuiltinId::ArrayPrototypeReduce,
            Self::ForEach => StandardBuiltinId::ArrayPrototypeForEach,
            Self::Some => StandardBuiltinId::ArrayPrototypeSome,
            Self::Every => StandardBuiltinId::ArrayPrototypeEvery,
        }
    }

    pub(super) const fn allocates_result_array(self) -> bool {
        matches!(self, Self::Filter | Self::Map)
    }

    pub(super) const fn skips_absent_elements(self) -> bool {
        !matches!(self, Self::Find)
    }

    pub(super) const fn max_inline_parameters(self) -> usize {
        match self {
            Self::Reduce => 3,
            Self::Find | Self::Filter | Self::Map | Self::ForEach | Self::Some | Self::Every => 2,
        }
    }

    pub(super) const fn max_direct_wide_parameters(self) -> u64 {
        match self {
            Self::Reduce => 4,
            Self::Find | Self::Filter | Self::Map | Self::ForEach | Self::Some | Self::Every => 3,
        }
    }
}

fn is_pure_literal(expr: &TypedExpr) -> bool {
    matches!(
        expr.expr,
        ExprIr::Undefined
            | ExprIr::Null
            | ExprIr::Boolean(_)
            | ExprIr::Number(_)
            | ExprIr::String(_)
    )
}

impl FunctionBuilder<'_> {
    #[allow(clippy::too_many_arguments)]
    pub(super) fn try_emit_packed_array_hof_call(
        &mut self,
        kind: PackedHof,
        name: &str,
        target: &TypedExpr,
        this: &TypedExpr,
        callee_expression: &TypedExpr,
        arguments: &[TypedExpr],
        output: &ValueLocals,
        f: &mut Function,
    ) -> Result<bool, EmitError> {
        // Method lowering retained the receiver before the Get. Only a
        // source-inaccessible local can be reread on the miss after a getter.
        if self.is_pruned_for_size() {
            return Ok(false);
        }
        let (ExprIr::Identifier(base), ExprIr::Identifier(receiver_name)) =
            (&target.expr, &this.expr)
        else {
            return Ok(false);
        };
        if base != receiver_name
            || !base.contains(scriptw_ir::PRIVATE_BINDING_NAME_MARK)
            || self.private_local_binding(base).is_none()
            || !self.functions.allows_cached_executable_code_globals()
        {
            return Ok(false);
        }
        let Some(property) = self
            .strings
            .intrinsic_named_data_property(IntrinsicPropertyLayoutId::ArrayPrototype, name)
        else {
            return Ok(false);
        };
        if kind.allocates_result_array()
            && !self
                .strings
                .has_intrinsic_property_layout(IntrinsicPropertyLayoutId::ArrayConstructor)?
        {
            return Ok(false);
        }
        let (callback_expr, second_arg) = match arguments {
            [callback] => (callback, None),
            [callback, second] => (callback, Some(second)),
            _ => return Ok(false),
        };
        let ExprIr::FunctionValue(id) = &callback_expr.expr else {
            return Ok(false);
        };
        if self.inline_indexed_callee_sites >= super::indirect_call::INLINE_SMALL_SOURCE_SITES
            && !self.has_virtual_hof_parent(id)
        {
            return Ok(false);
        }
        let Some(meta) = self.functions.get(id) else {
            return Ok(false);
        };
        if meta.entry.source_body_owner() != Some(SourceBodyOwner::Program)
            || meta.protocol() != FunctionProtocolIr::Arrow
            || !self.has_source_execution_environment()
            || self
                .planned_entry()
                .and_then(|entry| entry.source_body_owner())
                == Some(SourceBodyOwner::Runtime)
        {
            return Ok(false);
        }
        let Some(body) = HofCallbackPlan::for_literal(self, kind, id, meta) else {
            return Ok(false);
        };
        self.inline_indexed_callee_sites += 1;
        let s = self.runtime_schema();
        let receiver = s.reserve_value_local(f);
        self.compile_expr_to_value(target, &receiver, f)?;
        self.emit_propagate_current_throw_if_needed(f);
        if second_arg.is_none_or(is_pure_literal) {
            let done = self.open_frame(ControlFrameKind::Block, f);
            let miss = self.open_frame(ControlFrameKind::Block, f);
            let initial_value = match (kind, second_arg) {
                (PackedHof::Reduce, None) => Some(ReduceInitialValue::FirstElement),
                (PackedHof::Reduce, Some(expr)) => Some(ReduceInitialValue::DeferredLiteral(expr)),
                (_, _) => None,
            };
            self.emit_packed_hof_iteration(
                kind,
                PackedHofMethodGuard::DeferredGet(property),
                &receiver,
                &body,
                initial_value,
                output,
                miss,
                f,
            )?;
            self.emit_branch_to_target(done, f);
            self.pop_control(ControlFrameKind::Block);
            f.instruction(&Instruction::End);
            f.rarely_reached();
            let callee = s.reserve_value_local(f);
            self.compile_expr_to_value(callee_expression, &callee, f)?;
            self.emit_propagate_current_throw_if_needed(f);
            if !self.emit_virtual_hof_miss_from_locals(&callee, &receiver, arguments, output, f)? {
                self.emit_indirect_call_from_locals(
                    &callee,
                    Some(&receiver),
                    arguments,
                    &CallContinuation::Continue,
                    output,
                    f,
                )?;
            }
            callee.clear(f);
            self.pop_control(ControlFrameKind::Block);
            f.instruction(&Instruction::End);
        } else {
            // A non-literal second argument (initialValue or thisArg) can throw
            // or mutate the receiver or Array.prototype. Evaluate callee and
            // second argument once in spec order before testing packed guards,
            // and reuse both locals on a miss without double evaluation.
            let second_expr = second_arg.expect("non-literal path requires second argument");
            let callee = s.reserve_value_local(f);
            self.compile_expr_to_value(callee_expression, &callee, f)?;
            self.emit_propagate_current_throw_if_needed(f);
            let second_value = s.reserve_value_local(f);
            self.compile_expr_to_value(second_expr, &second_value, f)?;
            self.emit_propagate_current_throw_if_needed(f);
            let done = self.open_frame(ControlFrameKind::Block, f);
            let miss = self.open_frame(ControlFrameKind::Block, f);
            let initial_value = (kind == PackedHof::Reduce)
                .then_some(ReduceInitialValue::PreEvaluated(&second_value));
            self.emit_packed_hof_iteration(
                kind,
                PackedHofMethodGuard::PreEvaluated {
                    callee: &callee,
                    property,
                },
                &receiver,
                &body,
                initial_value,
                output,
                miss,
                f,
            )?;
            self.emit_branch_to_target(done, f);
            self.pop_control(ControlFrameKind::Block);
            f.instruction(&Instruction::End);
            f.rarely_reached();
            let callback_value = s.reserve_value_local(f);
            self.emit_hof_closure_value(id, meta, &callback_value, f)?;
            self.emit_pre_evaluated_fallback_call(
                &callee,
                &receiver,
                &[&callback_value, &second_value],
                &CallContinuation::Continue,
                output,
                f,
            )?;
            callback_value.clear(f);
            self.pop_control(ControlFrameKind::Block);
            f.instruction(&Instruction::End);
            second_value.clear(f);
            callee.clear(f);
        }
        receiver.clear(f);
        Ok(true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::{
        emitted_operators, function_names_in_bytes, imported_function_count_in_bytes,
    };
    use scriptw_front::{parse, ParseOptions};
    use wasmparser::{Operator, Parser, Payload, Validator};

    fn emit_and_validate(source: &str) -> (ScriptIr, Vec<u8>) {
        let parsed = parse(source, ParseOptions::script()).expect("script should parse");
        let lowered = scriptw_ir::lower(&parsed);
        let artifact = crate::emit(&lowered).expect("script should emit");
        Validator::new_with_features(crate::runtime_artifact::program_validation_features())
            .validate_all(&artifact.bytes)
            .expect("emitted Wasm module must validate");
        (lowered.script.expect("script should lower"), artifact.bytes)
    }

    fn function_loops_and_calls(bytes: &[u8], prefix: &str) -> (usize, Vec<u32>) {
        let names = function_names_in_bytes(bytes);
        let mut index = imported_function_count_in_bytes(bytes);
        let mut found = false;
        let mut max_loops = 0;
        let mut all_calls = Vec::new();
        for payload in Parser::new(0).parse_all(bytes) {
            if let Payload::CodeSectionEntry(body) = payload.unwrap() {
                if names
                    .get(&index)
                    .is_some_and(|name| name.starts_with(prefix))
                {
                    found = true;
                    let ops = emitted_operators(&body);
                    let loops = ops
                        .iter()
                        .filter(|op| matches!(op, Operator::Loop { .. }))
                        .count();
                    max_loops = max_loops.max(loops);
                    all_calls.extend(ops.iter().filter_map(|op| match op {
                        Operator::Call { function_index } => Some(*function_index),
                        _ => None,
                    }));
                }
                index += 1;
            }
        }
        assert!(found, "expected emitted function with prefix `{prefix}`");
        (max_loops, all_calls)
    }

    #[test]
    fn edge_json_api_inlines_map_and_reduce_into_handle_and_validates() {
        let source =
            include_str!("../../../scriptw-cli/tests/fixtures/edge_rendering/edge-json-api.js");
        let (script, bytes) = emit_and_validate(source);
        let names = function_names_in_bytes(&bytes);
        let arrow_ids: Vec<&str> = script
            .functions
            .iter()
            .filter(|function| function.protocol == FunctionProtocolIr::Arrow)
            .map(|function| function.id.as_str())
            .collect();
        assert_eq!(arrow_ids.len(), 2);
        let arrow_indices: Vec<u32> = names
            .iter()
            .filter_map(|(&index, name)| {
                arrow_ids
                    .iter()
                    .any(|id| name == &format!("js::{id}") || name.ends_with(&format!("#{id}")))
                    .then_some(index)
            })
            .collect();
        let (loops, calls) = function_loops_and_calls(&bytes, "js::handle#");
        // handle has the for-of loop plus the inlined packed map and reduce loops.
        assert!(
            loops >= 3,
            "expected handle to contain at least 3 loops (for-of + map + reduce), got {loops}"
        );
        for arrow in arrow_indices {
            assert!(
                !calls.contains(&arrow),
                "expected handle not to direct-call inlined arrow index {arrow}"
            );
        }
    }

    #[test]
    fn emitted_packed_hof_variants_validate_for_inline_direct_and_pre_evaluated_paths() {
        let (_, bytes) = emit_and_validate(
            r#"
            function exerciseReduce(items, init) {
                let side = 0;
                const r1 = items.reduce((a, b) => a + b.v);
                const r2 = items.reduce((a, b) => a + b.v, 0);
                const r3 = items.reduce((a, b, i) => a + b.v + i, init);
                const r4 = items.reduce((a, b, i, arr) => { side += arr.length; return a + b.v + i; }, init);
                return [r1, r2, r3, r4, side];
            }
            function exercisePredicates(items, ctx) {
                let side = 0;
                const s1 = items.some(x => x.v > 5);
                const s2 = items.some((x, i) => x.v + i > 5, ctx);
                const e1 = items.every(x => x.v >= 0);
                const e2 = items.every((x, i, arr) => { side += arr.length; return x.v >= 0; }, ctx);
                items.forEach(x => x.v);
                items.forEach((x, i) => { side += x.v + i; }, ctx);
                return [s1, s2, e1, e2, side];
            }
            function exerciseNestedLiteral(items) {
                return items.map(order => ({
                    sum: order.lines.reduce((acc, line) => acc + line.cents + order.fee, 0),
                }));
            }
            function exerciseNestedDynamic(items, init) {
                return items.map(order => ({
                    sum: order.lines.reduce((acc, line) => acc + line.cents + order.fee, init),
                }));
            }
            const sample = [{ v: 1, fee: 2, lines: [{ cents: 10 }] }];
            print(
                exerciseReduce(sample, 5),
                exercisePredicates(sample, {}),
                exerciseNestedLiteral(sample),
                exerciseNestedDynamic(sample, 5),
            );
            "#,
        );
        let (reduce_loops, _) = function_loops_and_calls(&bytes, "js::exerciseReduce#");
        assert!(
            reduce_loops >= 4,
            "expected exerciseReduce to emit 4 packed HOF loops, got {reduce_loops}"
        );
        let (predicate_loops, _) = function_loops_and_calls(&bytes, "js::exercisePredicates#");
        assert!(
            predicate_loops >= 6,
            "expected exercisePredicates to emit 6 packed HOF loops, got {predicate_loops}"
        );
        let (nested_lit_loops, _) = function_loops_and_calls(&bytes, "js::exerciseNestedLiteral#");
        assert!(
            nested_lit_loops >= 2,
            "expected exerciseNestedLiteral to inline outer map and inner reduce loops, got {nested_lit_loops}"
        );
        let (nested_dyn_loops, _) = function_loops_and_calls(&bytes, "js::exerciseNestedDynamic#");
        assert!(
            nested_dyn_loops >= 2,
            "expected exerciseNestedDynamic to inline outer map and inner reduce loops, got {nested_dyn_loops}"
        );
    }
}
