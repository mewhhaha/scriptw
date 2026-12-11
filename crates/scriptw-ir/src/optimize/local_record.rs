//! Scalar replacement for a private record computed from run-time inputs.
//! The complete lifetime fits between one declaration and a return. A field
//! keeps its own slot even when unused or read repeatedly: getters, calls and
//! coercions must execute exactly once, in initializer order.
use super::{map_expr_children_mut, static_member};
use crate::{
    names::PrivateBindingName, ExprIr, FunctionIr, FunctionProtocolIr, ObjectPropertyIr,
    StatementIr, TypedExpr, VarDeclaratorIr,
};
use std::collections::BTreeMap;

pub(super) fn replace(function: &mut FunctionIr) {
    let statements = &mut function.body.statements;
    let first = statements
        .iter()
        .position(|stmt| {
            !matches!(
                stmt,
                StatementIr::Empty
                    | StatementIr::Expression(TypedExpr {
                        expr: ExprIr::String(_),
                        ..
                    })
            )
        })
        .unwrap_or(statements.len());
    let [declaration, StatementIr::Return(result)] = &mut statements[first..] else {
        return;
    };
    let (name, init) = match declaration {
        StatementIr::Var(vars) => {
            let [VarDeclaratorIr {
                name,
                init: Some(init),
            }] = vars.as_mut_slice()
            else {
                return;
            };
            (name, init)
        }
        StatementIr::Lexical { name, init, .. } => (name, init),
        _ => return,
    };
    let ExprIr::ObjectLiteral(properties) = &init.expr else {
        return;
    };
    // A redeclared parameter may be observed through mapped arguments.
    // Mapped parameters may themselves live in environment cells. Reading
    // them into private slots is safe. The record must stay local.
    if !matches!(
        function.protocol,
        FunctionProtocolIr::OrdinaryCallOnly
            | FunctionProtocolIr::OrdinaryCallAndConstruct
            | FunctionProtocolIr::Arrow
    ) || function.eval_environment.is_some()
        || function.body.lexical_environment.is_some()
        || function
            .owned_env_bindings
            .iter()
            .any(|binding| binding.name == *name)
        || !function.captured_bindings.is_empty()
        || function.builtin_entry.is_some()
        || name.as_str() == "arguments"
        || function
            .params
            .iter()
            .any(|p| p.default_init.is_some() || p.is_rest || !p.binds(&p.name) || p.name == *name)
        || properties.is_empty()
        || properties.len() > 16
    {
        return;
    }

    let mut fields = BTreeMap::new();
    let mut slots = Vec::with_capacity(properties.len());
    for (index, property) in properties.iter().enumerate() {
        let ObjectPropertyIr::Data { key, value, .. } = property else {
            return;
        };
        let slot = PrivateBindingName::temporary("record.field", index).into_storage_name();
        if key == "__proto__" || fields.insert(key.as_str(), slot.clone()).is_some() {
            return;
        }
        let mut init = value.clone();
        if !rewrite(&mut init, name, &BTreeMap::new()) {
            return;
        }
        slots.push(VarDeclaratorIr {
            name: slot,
            init: Some(init),
        });
    }
    // Stage edits so an escape discovered after a successful projection
    // leaves every original read intact.
    let mut projected = result.clone();
    if rewrite(&mut projected, name, &fields) {
        *declaration = StatementIr::Var(slots);
        *result = projected;
    }
}

/// Before initialization the field map is empty, rejecting all self-reads
/// (including TDZ). Afterwards the only admitted use is a known own field.
/// Changes to a value's prototype cannot intercept this Get.
fn rewrite(value: &mut TypedExpr, record: &str, fields: &BTreeMap<&str, String>) -> bool {
    if let Some((target, key)) = static_member(value) {
        if matches!(&target.expr, ExprIr::Identifier(name) if name == record) {
            let Some(slot) = fields.get(key) else {
                return false;
            };
            value.expr = ExprIr::Identifier(slot.clone());
            return true;
        }
        // Other static reads can invoke getters. Their receiver must itself
        // be a safe expression and the Get stays at its original position.
    } else {
        match &value.expr {
            ExprIr::Identifier(name) => return name != record,
            ExprIr::Undefined
            | ExprIr::Null
            | ExprIr::Boolean(_)
            | ExprIr::Number(_)
            | ExprIr::BigInt(_)
            | ExprIr::String(_) => return true,
            ExprIr::UnaryPlus { .. }
            | ExprIr::UnaryMinusNumeric { .. }
            | ExprIr::UnaryBitwiseNumeric { .. }
            | ExprIr::LogicalNot { .. }
            | ExprIr::BinaryNumber { .. }
            | ExprIr::CoerciveBinaryNumber { .. }
            | ExprIr::CoerciveAdd { .. }
            | ExprIr::BitwiseNumeric { .. }
            | ExprIr::StringConcat { .. }
            | ExprIr::CompareNumber { .. }
            | ExprIr::CompareValue { .. }
            | ExprIr::StrictEquality { .. }
            | ExprIr::LooseEquality { .. }
            | ExprIr::LogicalShortCircuit { .. }
            | ExprIr::Conditional { .. }
            | ExprIr::Comma { .. }
            | ExprIr::CallIndirect {
                direct_eval: None,
                this_arg: None,
                static_regexp_compilation: None,
                ..
            } => {}
            _ => return false,
        }
    }
    let mut safe = true;
    map_expr_children_mut(&mut value.expr, &mut |child| {
        safe = safe && rewrite(child, record, fields);
    });
    safe
}
