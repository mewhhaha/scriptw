//! An activation whose only parameter reads precede re-entry needs no alias
//! between the source bindings and the arguments object it later exposes.

use super::*;

pub(super) fn all_parameter_reads_precede_observation(function: &FunctionIr) -> bool {
    if function.body.lexical_environment.is_some() {
        return false;
    }
    let body = function.body.statements.iter().filter(|statement| {
        !matches!(
            statement,
            StatementIr::Empty
                | StatementIr::Expression(TypedExpr {
                    expr: ExprIr::String(_),
                    ..
                })
        )
    });
    let mut body = body.peekable();
    let Some(StatementIr::Return(value)) = body.next() else {
        return false;
    };
    body.next().is_none()
        && ReturnExpression {
            params: &function.params,
            may_reenter: false,
        }
        .visit(value)
}

struct ReturnExpression<'a> {
    params: &'a [scriptw_ir::FunctionParamIr],
    may_reenter: bool,
}

impl ReturnExpression<'_> {
    fn read_parameter(&self, name: &str) -> bool {
        !self.may_reenter && self.params.iter().any(|param| param.name == name)
    }

    fn call(&mut self, arguments: &[TypedExpr]) -> bool {
        let admitted = arguments.iter().all(|arg| self.visit(arg));
        self.may_reenter = true;
        admitted
    }

    fn visit(&mut self, value: &TypedExpr) -> bool {
        match &value.expr {
            ExprIr::Undefined
            | ExprIr::Null
            | ExprIr::Boolean(_)
            | ExprIr::Number(_)
            | ExprIr::BigInt(_)
            | ExprIr::String(_)
            | ExprIr::ArrayHole => true,
            ExprIr::Identifier(name) => self.read_parameter(name),
            ExprIr::ArrayLiteral(values) => values.iter().all(|value| self.visit(value)),
            ExprIr::ObjectLiteral(properties) => properties.iter().all(|property| match property {
                ObjectPropertyIr::Data { value, .. }
                | ObjectPropertyIr::NonEnumerableData { value, .. } => self.visit(value),
                _ => false,
            }),
            ExprIr::StrictEquality { lhs, rhs, .. }
            | ExprIr::Comma { lhs, rhs }
            | ExprIr::LogicalShortCircuit { lhs, rhs, .. } => self.visit(lhs) && self.visit(rhs),
            ExprIr::LogicalNot { expr } | ExprIr::Void { expr } | ExprIr::TypeOf { expr } => {
                self.visit(expr)
            }
            ExprIr::CallIndirect {
                direct_eval: None,
                callee,
                this_arg,
                args,
                ..
            } => {
                self.visit(callee)
                    && this_arg.as_deref().is_none_or(|value| self.visit(value))
                    && self.call(args)
            }
            // Even a simple named global callee may run a getter before
            // evaluating its operands. Only a proven local parameter is inert.
            ExprIr::CallNamed { name, args } => self.read_parameter(name) && self.call(args),
            _ => false,
        }
    }
}
