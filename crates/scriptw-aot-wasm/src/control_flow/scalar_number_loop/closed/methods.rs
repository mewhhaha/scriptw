//! The caller proves the array is private and its intrinsics are pristine.
//! Check that lookup and invocation use the same materialized receiver, with
//! no computed key, spread iteration or other arguments to evaluate.
use super::*;
use crate::functions::NumericLeafPlan;
use scriptw_ir::ArithmeticBinaryOp;

pub(super) fn method<'a>(value: &'a TypedExpr, key: &str) -> Option<(&'a str, &'a TypedExpr)> {
    let ExprIr::MaterializeBinding { name, value, body } = &value.expr else {
        return None;
    };
    let ExprIr::Identifier(receiver) = &value.expr else {
        return None;
    };
    let ExprIr::CallIndirect {
        direct_eval: None,
        callee,
        this_arg: Some(this_arg),
        args,
        static_regexp_compilation: None,
    } = &body.expr
    else {
        return None;
    };
    let [argument] = args.as_slice() else {
        return None;
    };
    let read = PropertyReadView::of(callee)?;
    if !matches!(read.key, dense_array::ReadKey::StaticString(actual) if actual == key)
        || !matches!(&read.target.expr, ExprIr::Identifier(target) if target == name)
        || !matches!(&this_arg.expr, ExprIr::Identifier(this) if this == name)
        || matches!(
            argument.expr,
            ExprIr::SpreadArgument(_) | ExprIr::CapturedArgumentList(_)
        )
    {
        return None;
    }
    Some((receiver, argument))
}

pub(super) fn push(value: &TypedExpr) -> Option<(&str, &TypedExpr)> {
    method(value, "push")
}

pub(super) fn sort<'a>(
    value: &'a TypedExpr,
    functions: &[FunctionIr],
    copy: bool,
) -> Option<&'a str> {
    let (receiver, comparator) = method(value, if copy { "toSorted" } else { "sort" })?;
    let ExprIr::FunctionValue(id) = &comparator.expr else {
        return None;
    };
    let function = functions.iter().find(|f| &f.id == id)?;
    // The existing leaf check excludes observable initialization, duplicate
    // parameters and nonordinary execution. For the caller's integer elements,
    // subtracting these exact parameters cannot coerce an object or call JS.
    NumericLeafPlan::for_function(function)?;
    let [first, second] = function.params.as_slice() else {
        return None;
    };
    let [StatementIr::Return(result)] = function.body.statements.as_slice() else {
        return None;
    };
    let (ExprIr::BinaryNumber {
        op: ArithmeticBinaryOp::Sub,
        lhs,
        rhs,
    }
    | ExprIr::CoerciveBinaryNumber {
        op: ArithmeticBinaryOp::Sub,
        lhs,
        rhs,
    }) = &result.expr
    else {
        return None;
    };
    (matches!(&lhs.expr, ExprIr::Identifier(left) if left == &first.name)
        && matches!(&rhs.expr, ExprIr::Identifier(right) if right == &second.name))
    .then_some(receiver)
}
