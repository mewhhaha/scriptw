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
        for plan in program
            .iter()
            .filter_map(|function| Self::candidate(function))
        {
            if plan.nested.is_some() {
                parents.push(plan);
            } else {
                plans.insert(plan.id.clone(), Arc::new(plan));
            }
        }
        // The child's complete capture set must fit the frame the parent
        // can materialize on a nested method miss, including escaping calls.
        for parent in parents {
            let Some(child) = parent.nested.as_ref().and_then(|id| plans.get(id)) else {
                continue;
            };
            let ([cell], [capture]) = (parent.owned.as_slice(), child.captures.as_slice()) else {
                continue;
            };
            if child.owned.is_empty()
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

    fn candidate(function: &FunctionIr) -> Option<Self> {
        if function.protocol != FunctionProtocolIr::Arrow
            || function.template_source.is_some()
            || function.builtin_entry.is_some()
            || function.eval_environment.is_some()
            || function.captures_private_environment
            || function.captures_lexical_this
            || function.captures_lexical_arguments
            || function.body.lexical_environment.is_some()
            || !(1..=2).contains(&function.params.len())
            || (function.captured_bindings.is_empty() && function.owned_env_bindings.is_empty())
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
        Some(Self {
            id: function.id.clone(),
            parameters: function
                .params
                .iter()
                .map(|param| param.name.clone())
                .collect(),
            captures: function.captured_bindings.clone(),
            owned: function.owned_env_bindings.clone(),
            result: result.clone(),
            nested: proof.nested.cloned(),
        })
    }
}

/// No expression writes a projected parameter or lets arbitrary function
/// literals capture it. A getter can still run arbitrary code; every capture
/// read in the emitted expression must load its live binding in source order.
struct ArrowExpression<'a> {
    names: BTreeSet<&'a str>,
    remaining: u32,
    nested: Option<&'a FunctionId>,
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
            ExprIr::LogicalNot { expr } | ExprIr::TypeOf { expr } | ExprIr::Void { expr } => {
                self.visit(expr, false)
            }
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
            | ExprIr::CoerciveAdd { lhs, rhs }
            | ExprIr::BinaryNumber { lhs, rhs, .. } => {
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
            ExprIr::PropertyRead {
                target,
                key: PropertyKeyIr::StaticString(_),
            } => self.visit(target, false),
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
                let id = nested_hof_literal(name, body)?;
                self.nested.replace(id).is_none().then_some(())
            }
            _ => None,
        }
    }
}

/// Match the lowered method reference. The saved receiver is a private local
/// both the packed probe and its ordinary miss can reuse after the method Get.
fn nested_hof_literal<'a>(name: &str, body: &'a TypedExpr) -> Option<&'a FunctionId> {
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
    if !matches!(&receiver.expr, ExprIr::Identifier(receiver) if receiver == name)
        || !matches!(key, "find" | "filter" | "map")
    {
        return None;
    }
    let [argument] = args.as_slice() else {
        return None;
    };
    let ExprIr::FunctionValue(id) = &argument.expr else {
        return None;
    };
    Some(id)
}
