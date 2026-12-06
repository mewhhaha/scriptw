//! Single-return callbacks that can run against their caller's physical cells.
use super::*;
use scriptw_ir::{
    CapturedBindingInitializationIr, CapturedBindingIr, EnvironmentBindingMutabilityIr,
};

pub(crate) struct PackedHofArrowPlan {
    pub(crate) id: FunctionId,
    pub(crate) parameters: Vec<String>,
    pub(crate) captures: Vec<CapturedBindingIr>,
    pub(crate) owned: Vec<OwnedEnvBindingIr>,
    pub(crate) result: TypedExpr,
    pub(crate) nested: Option<FunctionId>,
}

impl PackedHofArrowPlan {
    pub(super) fn for_program(program: &[&FunctionIr]) -> BTreeMap<FunctionId, Arc<Self>> {
        let mut plans = BTreeMap::new();
        let mut parents = Vec::new();
        for (plan, nested_max_parameters) in program
            .iter()
            .filter_map(|function| Self::candidate(function))
        {
            if let Some(max_parameters) = nested_max_parameters {
                parents.push((plan, max_parameters));
            } else {
                plans.insert(plan.id.clone(), Arc::new(plan));
            }
        }
        // The child's complete capture set must fit the frame the parent
        // can materialize on a nested method miss, including escaping calls.
        for (parent, max_parameters) in parents {
            let Some(child) = parent.nested.as_ref().and_then(|id| plans.get(id)) else {
                continue;
            };
            let ([cell], [capture]) = (parent.owned.as_slice(), child.captures.as_slice()) else {
                continue;
            };
            if child.owned.is_empty()
                && child.parameters.len() <= max_parameters
                && capture.hops == 0
                && capture.slot == cell.slot
                && capture.name == cell.name
                && capture.source_name == cell.name
                && capture.initialization == CapturedBindingInitializationIr::BeforeAnyReference
            {
                plans.insert(parent.id.clone(), Arc::new(parent));
            }
        }
        plans
    }

    fn candidate(function: &FunctionIr) -> Option<(Self, Option<usize>)> {
        if function.protocol != FunctionProtocolIr::Arrow
            || function.template_source.is_some()
            || function.builtin_entry.is_some()
            || function.eval_environment.is_some()
            || function.captures_private_environment
            || function.captures_lexical_this
            || function.captures_lexical_arguments
            || function.body.lexical_environment.is_some()
            || function.params.len() > 3
        {
            return None;
        }
        let [StatementIr::Return(result)] = function.body.statements.as_slice() else {
            return None;
        };
        let mut names = BTreeSet::new();
        for param in &function.params {
            if param.is_rest
                || param.default_init.is_some()
                || param.bound_names() != std::slice::from_ref(&param.name)
                || !names.insert(param.name.as_str())
            {
                return None;
            }
        }
        match function.owned_env_bindings.as_slice() {
            [] => {}
            [cell]
                if cell.slot == 0
                    && cell.mutability == EnvironmentBindingMutabilityIr::Mutable
                    && names.contains(cell.name.as_str()) => {}
            _ => return None,
        }
        for capture in &function.captured_bindings {
            if capture
                .source_name
                .contains(scriptw_ir::PRIVATE_BINDING_NAME_MARK)
                || (!function.owned_env_bindings.is_empty() && capture.hops == 0)
                || !names.insert(&capture.name)
            {
                return None;
            }
        }
        let mut proof = ArrowExpression {
            names,
            remaining: 48,
            nested: None,
        };
        proof.visit(result, true)?;
        if function.owned_env_bindings.is_empty() != proof.nested.is_none() {
            return None;
        }
        let (nested, nested_max_parameters) = match proof.nested {
            Some(candidate) => (Some(candidate.id.clone()), Some(candidate.max_parameters)),
            None => (None, None),
        };
        Some((
            Self {
                id: function.id.clone(),
                parameters: function
                    .params
                    .iter()
                    .map(|param| param.name.clone())
                    .collect(),
                captures: function.captured_bindings.clone(),
                owned: function.owned_env_bindings.clone(),
                result: result.clone(),
                nested,
            },
            nested_max_parameters,
        ))
    }
}

#[derive(Clone, Copy)]
struct NestedHofCandidate<'a> {
    id: &'a FunctionId,
    max_parameters: usize,
}

/// No expression writes a projected parameter or lets arbitrary function
/// literals capture it. A getter can still run arbitrary code; every capture
/// read in the emitted expression must load its live binding in source order.
struct ArrowExpression<'a> {
    names: BTreeSet<&'a str>,
    remaining: u32,
    nested: Option<NestedHofCandidate<'a>>,
}

impl<'a> ArrowExpression<'a> {
    fn visit(&mut self, value: &'a TypedExpr, tail: bool) -> Option<()> {
        self.remaining = self.remaining.checked_sub(1)?;
        match &value.expr {
            ExprIr::Identifier(name) if self.names.contains(name.as_str()) => Some(()),
            ExprIr::Undefined
            | ExprIr::Null
            | ExprIr::Boolean(_)
            | ExprIr::Number(_)
            | ExprIr::String(_) => Some(()),
            ExprIr::LogicalNot { expr }
            | ExprIr::TypeOf { expr }
            | ExprIr::Void { expr }
            | ExprIr::UnaryPlus { expr }
            | ExprIr::UnaryMinusNumeric { expr }
            | ExprIr::UnaryBitwiseNumeric { expr, .. } => self.visit(expr, false),
            ExprIr::SpecOperation {
                operation:
                    SpecOperationIr::StrictEqualityComparison
                    | SpecOperationIr::SameValueZero
                    | SpecOperationIr::GetV,
                operands,
            } => {
                let [lhs, rhs] = operands.as_slice() else {
                    return None;
                };
                self.visit(lhs, false)?;
                self.visit(rhs, false)
            }
            ExprIr::StrictEquality { lhs, rhs, .. }
            | ExprIr::LooseEquality { lhs, rhs, .. }
            | ExprIr::CompareNumber { lhs, rhs, .. }
            | ExprIr::CompareValue { lhs, rhs, .. }
            | ExprIr::CoerciveAdd { lhs, rhs }
            | ExprIr::StringConcat { lhs, rhs }
            | ExprIr::BinaryNumber { lhs, rhs, .. }
            | ExprIr::CoerciveBinaryNumber { lhs, rhs, .. }
            | ExprIr::BitwiseNumeric { lhs, rhs, .. } => {
                self.visit(lhs, false)?;
                self.visit(rhs, false)
            }
            ExprIr::LogicalShortCircuit { lhs, rhs, .. } | ExprIr::Comma { lhs, rhs } => {
                self.visit(lhs, false)?;
                self.visit(rhs, tail)
            }
            ExprIr::Conditional {
                condition,
                then_expr,
                else_expr,
            } => {
                self.visit(condition, false)?;
                self.visit(then_expr, tail)?;
                self.visit(else_expr, tail)
            }
            ExprIr::PropertyRead { target, key } => {
                self.visit(target, false)?;
                match key {
                    PropertyKeyIr::StaticString(_) | PropertyKeyIr::ArrayLength => Some(()),
                    PropertyKeyIr::StringExpr(key) | PropertyKeyIr::ArrayIndex(key) => {
                        self.visit(key, false)
                    }
                }
            }
            ExprIr::ObjectLiteral(properties) => {
                for property in properties {
                    let ObjectPropertyIr::Data { value, .. } = property else {
                        return None;
                    };
                    self.visit(value, false)?;
                }
                Some(())
            }
            ExprIr::MaterializeBinding { name, value, body } if !tail && self.nested.is_none() => {
                self.visit(value, false)?;
                let (candidate, second) = nested_hof_literal(name, body)?;
                if self.nested.replace(candidate).is_some() {
                    return None;
                }
                if let Some(second) = second {
                    self.visit(second, false)?;
                }
                Some(())
            }
            _ => None,
        }
    }
}

/// Match the lowered method reference. The saved receiver is a private local
/// both the packed probe and its ordinary miss can reuse after the method Get.
fn nested_hof_literal<'a>(
    name: &str,
    body: &'a TypedExpr,
) -> Option<(NestedHofCandidate<'a>, Option<&'a TypedExpr>)> {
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
    if !name.contains(scriptw_ir::PRIVATE_BINDING_NAME_MARK)
        || !matches!(&this.expr, ExprIr::Identifier(receiver) if receiver == name)
    {
        return None;
    }
    let (receiver, key) = static_member(callee)?;
    if !matches!(&receiver.expr, ExprIr::Identifier(receiver) if receiver == name) {
        return None;
    }
    let max_parameters = match key {
        "find" | "filter" | "map" | "forEach" | "some" | "every" => 2,
        "reduce" => 3,
        _ => return None,
    };
    let (argument, second) = match args.as_slice() {
        [argument] => (argument, None),
        [argument, second] => (argument, Some(second)),
        _ => return None,
    };
    let ExprIr::FunctionValue(id) = &argument.expr else {
        return None;
    };
    Some((NestedHofCandidate { id, max_parameters }, second))
}

#[cfg(test)]
mod tests {
    use super::*;
    use scriptw_front::{parse, ParseOptions};
    use scriptw_ir::{lower_with_host_surface_policy, HostSurfacePolicy};

    fn plan_arrows(source: &str) -> (ScriptIr, BTreeMap<FunctionId, Arc<PackedHofArrowPlan>>) {
        let parsed = parse(source, ParseOptions::script()).expect("script should parse");
        let lowered = lower_with_host_surface_policy(&parsed, HostSurfacePolicy::Test262);
        let script = lowered.script.expect("script should lower");
        let refs: Vec<&FunctionIr> = script.functions.iter().collect();
        let plans = PackedHofArrowPlan::for_program(&refs);
        (script, plans)
    }

    fn arrows<'a>(script: &'a ScriptIr) -> Vec<&'a FunctionIr> {
        script
            .functions
            .iter()
            .filter(|function| function.protocol == FunctionProtocolIr::Arrow)
            .collect()
    }

    #[test]
    fn edge_json_api_map_and_reduce_arrows_are_both_planned() {
        let source =
            include_str!("../../../scriptw-cli/tests/fixtures/edge_rendering/edge-json-api.js");
        let (script, plans) = plan_arrows(source);
        let arrow_functions = arrows(&script);
        assert_eq!(arrow_functions.len(), 2);

        let map_arrow = arrow_functions
            .iter()
            .find(|function| function.params.len() == 1)
            .expect("order.items.map arrow");
        let map_plan = plans
            .get(&map_arrow.id)
            .expect("order.items.map arrow with prices[item.sku] * item.quantity must plan");
        assert_eq!(map_plan.parameters, vec!["item"]);
        assert_eq!(map_plan.captures.len(), 1);
        assert_eq!(map_plan.captures[0].name, "prices");

        let reduce_arrow = arrow_functions
            .iter()
            .find(|function| function.params.len() == 2)
            .expect("lines.reduce arrow");
        let reduce_plan = plans
            .get(&reduce_arrow.id)
            .expect("capture-free sloppy lines.reduce arrow must plan");
        assert_eq!(reduce_plan.parameters, vec!["sum", "line"]);
        assert!(reduce_plan.captures.is_empty());
        assert!(reduce_plan.owned.is_empty());
    }

    #[test]
    fn plans_capture_free_reduce_some_every_foreach_arrows_and_rejects_unsupported_params() {
        let (script, plans) = plan_arrows(
            r#"
            function f(arr, prices) {
                const a = arr.reduce((acc, item, index) => acc + prices[item.sku] * item.qty + index, 0);
                const b = arr.some(x => x.qty > 0);
                const c = arr.every(x => x.qty >= 1 && x.qty <= 10);
                const d = arr.forEach(x => x.sku);
                const e = arr.reduce((acc, x, i, whole) => acc + whole.length, 0);
                const g = arr.reduce((acc, x = 1) => acc + x, 0);
                const h = arr.reduce((...rest) => rest.length, 0);
                return [a, b, c, d, e, g, h];
            }
            "#,
        );
        let arrow_functions = arrows(&script);
        assert_eq!(arrow_functions.len(), 7);
        let planned_param_counts: Vec<usize> = arrow_functions
            .iter()
            .filter_map(|function| plans.get(&function.id).map(|plan| plan.parameters.len()))
            .collect();
        // Only the 3-param reduce, 1-param some, 1-param every, 1-param forEach qualify;
        // 4-param, default-param, and rest-param arrows are rejected.
        assert_eq!(planned_param_counts, vec![3, 1, 1, 1]);
    }

    #[test]
    fn nested_hof_parent_checks_child_parameter_bound_for_reduce_vs_map() {
        let (ok_script, ok_plans) = plan_arrows(
            r#"
            function run(orders) {
                return orders.map(order => ({
                    total: order.items.reduce((sum, item, idx) => sum + item.cents + order.fee + idx, 0),
                }));
            }
            "#,
        );
        let ok_arrows = arrows(&ok_script);
        assert_eq!(ok_arrows.len(), 2);
        assert_eq!(
            ok_plans.len(),
            2,
            "nested 3-param reduce child must qualify with its virtualized parent"
        );

        let (bad_script, bad_plans) = plan_arrows(
            r#"
            function run(orders) {
                return orders.map(order => ({
                    mapped: order.items.map((item, idx, third) => item.cents + order.fee + idx),
                }));
            }
            "#,
        );
        let bad_arrows = arrows(&bad_script);
        assert_eq!(bad_arrows.len(), 2);
        // The 3-param child itself plans for potential reduce use, but the outer map
        // parent must NOT admit a 3-param child into a non-reduce nested call.
        assert_eq!(bad_plans.len(), 1);
        assert!(bad_plans.values().all(|plan| plan.nested.is_none()));
    }
}
