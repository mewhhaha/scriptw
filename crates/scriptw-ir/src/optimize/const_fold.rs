//! Pass 4: Pure constant folding, read-only inlined-parameter propagation,
//! and proven-string concatenation reassociation.
//!
//! Soundness invariants:
//! - Arithmetic folds preserve exact IEEE-754 bit patterns (including `-0.0`,
//!   `NaN`, and `±Infinity`).
//! - String folds skip any string containing `JS_STRING_SURROGATE_SENTINEL` so
//!   adjacent unpaired surrogates are never mis-merged.
//! - String concat reassociation `(x + c1) + c2 -> x + (c1 + c2)` requires
//!   `x.kind == ValueKind::String` and pure primitive literals `c1`, `c2`.
//! - `Math.*(const)` calls retain their `CallIndirect` node with the folded
//!   `ExprIr::Number` operand so AOT emits them inside the existing
//!   `ProvenIntrinsicCallee` guard without assuming unmodified `globalThis.Math`.

use std::collections::{BTreeMap, BTreeSet};

use crate::{
    ArithmeticBinaryOp, ExprIr, ScriptIr, SpecOperationIr, StatementIr, TypedExpr, ValueInfo,
    ValueKind,
};

use super::{
    for_each_script_body_mut, is_pure_primitive_literal, map_expr_children_mut,
    map_stmt_expressions_mut, pure_primitive_to_js_string, string_value_info,
};

const MAX_FOLDED_STRING_BYTES: usize = 256;

pub(super) fn fold_constants(script: &mut ScriptIr) {
    for function in &mut script.functions {
        for stmt in &mut function.body.statements {
            map_stmt_expressions_mut(stmt, &mut fold_expr);
        }
    }
    for_each_script_body_mut(script, |body| {
        for stmt in &mut body.statements {
            map_stmt_expressions_mut(stmt, &mut fold_expr);
        }
    });
}

fn fold_expr(expr: &mut TypedExpr) {
    // Bottom-up: fold children first.
    map_expr_children_mut(&mut expr.expr, &mut fold_expr);

    // Propagate read-only pure primitive parameters inside `GuardedInlineCall`
    // and re-fold the body so newly exposed arithmetic/string constants fold
    // before JSON SROA runs.
    if let ExprIr::GuardedInlineCall(inline) = &mut expr.expr {
        let mut written = BTreeSet::new();
        for stmt in &inline.body {
            collect_writes_in_stmt(stmt, &mut written);
        }
        let mut subst = BTreeMap::<String, TypedExpr>::new();
        for param in &inline.parameters {
            if !written.contains(&param.binding) && is_pure_primitive_literal(&param.arg) {
                subst.insert(param.binding.clone(), param.arg.clone());
            }
        }
        if !subst.is_empty() {
            for stmt in &mut inline.body {
                map_stmt_expressions_mut(stmt, &mut |e| substitute_identifiers(e, &subst));
                map_stmt_expressions_mut(stmt, &mut fold_expr);
            }
            inline
                .parameters
                .retain(|p| !subst.contains_key(&p.binding));
            inline
                .local_bindings
                .retain(|b| !subst.contains_key(&b.name));
        }
        return;
    }

    if let Some(folded) = try_fold_single(expr) {
        *expr = folded;
    }
}

fn substitute_identifiers(expr: &mut TypedExpr, subst: &BTreeMap<String, TypedExpr>) {
    if let ExprIr::Identifier(name) = &expr.expr {
        if let Some(replacement) = subst.get(name) {
            *expr = replacement.clone();
            return;
        }
    }
    // Do not substitute into `fallback_args` of nested `GuardedInlineCall`?
    // Wait: a nested `GuardedInlineCall`'s `fallback_args` DOES read the outer
    // `GuardedInlineCall`'s parameter binding! Replacing a read-only pure
    // primitive identifier in `fallback_args` too is REQUIRED before removing
    // the outer parameter from `local_bindings`!
    map_expr_children_mut(&mut expr.expr, &mut |child| {
        substitute_identifiers(child, subst);
    });
}

fn try_fold_single(expr: &TypedExpr) -> Option<TypedExpr> {
    match &expr.expr {
        ExprIr::UnaryPlus { expr: inner } => {
            if let ExprIr::Number(bits) = inner.expr {
                return Some(TypedExpr::from_info(
                    ValueInfo::new(ValueKind::Number),
                    ExprIr::Number(bits),
                ));
            }
            None
        }
        ExprIr::UnaryMinusNumeric { expr: inner } => {
            if let ExprIr::Number(bits) = inner.expr {
                let negated = (-f64::from_bits(bits)).to_bits();
                return Some(TypedExpr::from_info(
                    ValueInfo::new(ValueKind::Number),
                    ExprIr::Number(negated),
                ));
            }
            None
        }
        ExprIr::LogicalNot { expr: inner } => {
            if let ExprIr::Boolean(value) = inner.expr {
                return Some(TypedExpr::from_info(
                    ValueInfo::new(ValueKind::Boolean),
                    ExprIr::Boolean(!value),
                ));
            }
            None
        }
        ExprIr::BinaryNumber { op, lhs, rhs } | ExprIr::CoerciveBinaryNumber { op, lhs, rhs } => {
            let (ExprIr::Number(a_bits), ExprIr::Number(b_bits)) = (&lhs.expr, &rhs.expr) else {
                return None;
            };
            let a = f64::from_bits(*a_bits);
            let b = f64::from_bits(*b_bits);
            let result = match op {
                ArithmeticBinaryOp::Add => a + b,
                ArithmeticBinaryOp::Sub => a - b,
                ArithmeticBinaryOp::Mul => a * b,
                ArithmeticBinaryOp::Div => a / b,
                ArithmeticBinaryOp::Mod => a % b,
                ArithmeticBinaryOp::Exp => return None,
            };
            Some(TypedExpr::from_info(
                ValueInfo::new(ValueKind::Number),
                ExprIr::Number(result.to_bits()),
            ))
        }
        ExprIr::CoerciveAdd { lhs, rhs } => {
            if let (ExprIr::Number(a_bits), ExprIr::Number(b_bits)) = (&lhs.expr, &rhs.expr) {
                let sum = f64::from_bits(*a_bits) + f64::from_bits(*b_bits);
                return Some(TypedExpr::from_info(
                    ValueInfo::new(ValueKind::Number),
                    ExprIr::Number(sum.to_bits()),
                ));
            }
            if matches!(lhs.expr, ExprIr::String(_)) || matches!(rhs.expr, ExprIr::String(_)) {
                if let (Some(l), Some(r)) = (
                    pure_primitive_to_js_string(lhs),
                    pure_primitive_to_js_string(rhs),
                ) {
                    if l.len() + r.len() <= MAX_FOLDED_STRING_BYTES {
                        let mut combined = String::with_capacity(l.len() + r.len());
                        combined.push_str(&l);
                        combined.push_str(&r);
                        return Some(TypedExpr::from_info(
                            string_value_info(),
                            ExprIr::String(combined),
                        ));
                    }
                }
            }
            try_reassociate_string_concat(lhs, rhs)
        }
        ExprIr::StringConcat { lhs, rhs } => {
            if let (Some(l), Some(r)) = (
                pure_primitive_to_js_string(lhs),
                pure_primitive_to_js_string(rhs),
            ) {
                if l.len() + r.len() <= MAX_FOLDED_STRING_BYTES {
                    let mut combined = String::with_capacity(l.len() + r.len());
                    combined.push_str(&l);
                    combined.push_str(&r);
                    return Some(TypedExpr::from_info(
                        string_value_info(),
                        ExprIr::String(combined),
                    ));
                }
            }
            try_reassociate_string_concat(lhs, rhs)
        }
        ExprIr::SpecOperation {
            operation: SpecOperationIr::ToString,
            operands,
        } => {
            let [operand] = operands.as_slice() else {
                return None;
            };
            let s = pure_primitive_to_js_string(operand)?;
            if s.len() <= MAX_FOLDED_STRING_BYTES {
                return Some(TypedExpr::from_info(string_value_info(), ExprIr::String(s)));
            }
            None
        }
        _ => None,
    }
}

/// Reassociates `(x + const1) + const2` into `x + (const1 + const2)` when:
/// - `x` is statically proven `ValueKind::String` and `const1`, `const2` are
///   pure primitive literals (emits `ExprIr::StringConcat`), OR
/// - `const1` is strictly a pure `ExprIr::String` literal and `const2` is a
///   pure primitive literal (emits `ExprIr::CoerciveAdd` with `String` result):
///   evaluating `x` and `ToPrimitive(x)` runs once in either order, `const1`
///   guarantees string concatenation in the inner `+`, and pure primitive
///   `const2` has no observable effects or throws.
fn try_reassociate_string_concat(lhs: &TypedExpr, rhs: &TypedExpr) -> Option<TypedExpr> {
    let s2 = pure_primitive_to_js_string(rhs)?;
    let (inner_lhs, inner_rhs) = match &lhs.expr {
        ExprIr::StringConcat { lhs, rhs } | ExprIr::CoerciveAdd { lhs, rhs } => {
            (lhs.as_ref(), rhs.as_ref())
        }
        _ => return None,
    };
    let lhs_is_string = inner_lhs.kind == ValueKind::String;
    if !lhs_is_string && !matches!(inner_rhs.expr, ExprIr::String(_)) {
        return None;
    }
    let s1 = pure_primitive_to_js_string(inner_rhs)?;
    if s1.len() + s2.len() > MAX_FOLDED_STRING_BYTES {
        return None;
    }
    let mut combined = String::with_capacity(s1.len() + s2.len());
    combined.push_str(&s1);
    combined.push_str(&s2);
    let combined_rhs = Box::new(TypedExpr::from_info(
        string_value_info(),
        ExprIr::String(combined),
    ));
    let new_expr = if lhs_is_string {
        ExprIr::StringConcat {
            lhs: Box::new(inner_lhs.clone()),
            rhs: combined_rhs,
        }
    } else {
        ExprIr::CoerciveAdd {
            lhs: Box::new(inner_lhs.clone()),
            rhs: combined_rhs,
        }
    };
    Some(TypedExpr::from_info(string_value_info(), new_expr))
}

fn collect_writes_in_stmt(stmt: &StatementIr, out: &mut BTreeSet<String>) {
    match stmt {
        StatementIr::ForOfIterator {
            head: crate::ForOfIteratorHeadIr::Assignment { binding, .. },
            iterable,
            body,
            ..
        } => {
            out.insert(binding.name.clone());
            collect_writes_in_expr(iterable, out);
            collect_writes_in_stmt(body, out);
            return;
        }
        StatementIr::ForInArray {
            name, target, body, ..
        }
        | StatementIr::ForInString {
            name, target, body, ..
        }
        | StatementIr::ForInObject {
            name, target, body, ..
        } => {
            out.insert(name.clone());
            collect_writes_in_expr(target, out);
            collect_writes_in_stmt(body, out);
            return;
        }
        _ => {}
    }
    super::inline::visit_stmt_exprs_ro(stmt, &mut |e| collect_writes_in_expr(e, out));
}

fn collect_writes_in_expr(expr: &TypedExpr, out: &mut BTreeSet<String>) {
    match &expr.expr {
        ExprIr::AssignIdentifier { name, .. }
        | ExprIr::UpdateIdentifier { name, .. }
        | ExprIr::CompoundAssignIdentifier { name, .. } => {
            out.insert(name.clone());
        }
        ExprIr::EnvironmentIdentifier(id) => {
            out.insert(id.name.clone());
        }
        _ => {}
    }
    super::inline::visit_expr_children_ro(&expr.expr, &mut |child| {
        collect_writes_in_expr(child, out);
    });
}
