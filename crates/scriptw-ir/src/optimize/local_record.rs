//! Scalar replacement for a private record computed from run-time inputs.
//! The top-level declaration dominates every projected read, including reads
//! in branches and loops. Each initializer still runs once, in source order.
use super::{map_expr_children_mut, static_member};
use crate::{
    names::PrivateBindingName, ExprIr, ForInitIr, FunctionIr, FunctionProtocolIr, ObjectPropertyIr,
    PropertyKeyIr, SpecOperationIr, StatementIr, TypedExpr, VarDeclaratorIr,
};
use std::collections::BTreeMap;

const MAX_FIELDS: usize = 16;
// Each candidate needs a complete lifetime check. Cap the number of walks
// even when a large generated function declares many escaping records.
const MAX_CANDIDATES: usize = 4;

pub(super) fn replace(function: &mut FunctionIr) {
    if !matches!(
        function.protocol,
        FunctionProtocolIr::OrdinaryCallOnly
            | FunctionProtocolIr::OrdinaryCallAndConstruct
            | FunctionProtocolIr::Arrow
    ) || function.eval_environment.is_some()
        || function.body.lexical_environment.is_some()
        || !function.captured_bindings.is_empty()
        || function.builtin_entry.is_some()
        || function
            .params
            .iter()
            .any(|p| p.default_init.is_some() || p.is_rest || !p.binds(&p.name))
    {
        return;
    }
    let statements = &mut function.body.statements;
    let mut candidates = 0;
    for index in 0..statements.len() {
        let (before, rest) = statements.split_at_mut(index);
        let (declaration, after) = rest.split_first_mut().unwrap();
        let (name, init) = match declaration {
            StatementIr::Var(vars) => {
                let [VarDeclaratorIr {
                    name,
                    init: Some(init),
                }] = vars.as_mut_slice()
                else {
                    continue;
                };
                (name, init)
            }
            StatementIr::Lexical { name, init, .. } => (name, init),
            _ => continue,
        };
        let ExprIr::ObjectLiteral(properties) = &mut init.expr else {
            continue;
        };
        // Mapped arguments and closures can observe storage independently of
        // the uses in this body. Scoped lexical names are storage identities.
        if properties.is_empty()
            || properties.len() > MAX_FIELDS
            || name == "arguments"
            || name.starts_with("$record.field.")
            || function.params.iter().any(|p| p.binds(name))
            || function.owned_env_bindings.iter().any(|b| b.name == *name)
        {
            continue;
        }
        let offset = index * MAX_FIELDS;
        candidates += 1;
        if project(name, properties, before, after, offset) {
            let slots = std::mem::take(properties)
                .into_iter()
                .enumerate()
                .map(|(index, property)| {
                    let ObjectPropertyIr::Data { value, .. } = property else {
                        unreachable!("only data properties were admitted")
                    };
                    VarDeclaratorIr {
                        name: slot(offset + index),
                        init: Some(value),
                    }
                })
                .collect();
            *declaration = StatementIr::Var(slots);
        }
        if candidates == MAX_CANDIDATES {
            break;
        }
    }
}

fn slot(index: usize) -> String {
    PrivateBindingName::temporary("record.field", index).into_storage_name()
}

fn project(
    name: &str,
    properties: &mut [ObjectPropertyIr],
    before: &mut [StatementIr],
    after: &mut [StatementIr],
    offset: usize,
) -> bool {
    // An empty map rejects every earlier use, including a self-read in
    // an initializer, whether the original binding was hoisted or in TDZ.
    let uninitialized = Projection {
        name,
        fields: BTreeMap::new(),
    };
    let mut fields = BTreeMap::new();
    for (index, property) in properties.iter_mut().enumerate() {
        let ObjectPropertyIr::Data { key, value, .. } = property else {
            return false;
        };
        if key == "__proto__"
            || fields.insert(key.as_str(), slot(offset + index)).is_some()
            || !uninitialized.expression(value, Pass::Check)
        {
            return false;
        }
    }
    let initialized = Projection { name, fields };
    if !uninitialized.statements(before, Pass::Check) || !initialized.statements(after, Pass::Check)
    {
        return false;
    }
    // Traversal replaces only terminal field reads. Check every path before
    // editing any of them so a late escape never leaves a partial rewrite.
    assert!(initialized.statements(after, Pass::Replace));
    true
}

#[derive(Clone, Copy)]
enum Pass {
    Check,
    Replace,
}

struct Projection<'a> {
    name: &'a str,
    fields: BTreeMap<&'a str, String>,
}

impl Projection<'_> {
    fn statements(&self, statements: &mut [StatementIr], pass: Pass) -> bool {
        statements.iter_mut().all(|stmt| self.statement(stmt, pass))
    }

    fn variables(&self, vars: &mut [VarDeclaratorIr], pass: Pass) -> bool {
        vars.iter_mut().all(|var| {
            var.name != self.name
                && var
                    .init
                    .as_mut()
                    .is_none_or(|init| self.expression(init, pass))
        })
    }

    fn statement(&self, stmt: &mut StatementIr, pass: Pass) -> bool {
        match stmt {
            StatementIr::Empty | StatementIr::Break { .. } | StatementIr::Continue { .. } => true,
            StatementIr::Expression(value)
            | StatementIr::DeclarationEvaluation(value)
            | StatementIr::Return(value)
            | StatementIr::Throw(value) => self.expression(value, pass),
            StatementIr::Var(vars) => self.variables(vars, pass),
            StatementIr::Lexical { name, init, .. } => {
                name != self.name && self.expression(init, pass)
            }
            StatementIr::Block(block) => {
                block.lexical_environment.is_none() && self.statements(&mut block.statements, pass)
            }
            StatementIr::LexicalBlock(stmts) => self.statements(stmts, pass),
            StatementIr::If {
                condition,
                then_branch,
                else_branch,
            } => {
                self.expression(condition, pass)
                    && self.statement(then_branch, pass)
                    && else_branch
                        .as_mut()
                        .is_none_or(|branch| self.statement(branch, pass))
            }
            StatementIr::While { condition, body } | StatementIr::DoWhile { condition, body } => {
                self.expression(condition, pass) && self.statement(body, pass)
            }
            StatementIr::For {
                init,
                test,
                update,
                body,
                lexical_environment: None,
            } => {
                let safe_init = match init {
                    None => true,
                    Some(ForInitIr::Expression(value)) => self.expression(value, pass),
                    Some(ForInitIr::Var(vars)) => self.variables(vars, pass),
                    Some(ForInitIr::Lexical { name, init, .. }) => {
                        name != self.name && self.expression(init, pass)
                    }
                    _ => false,
                };
                safe_init
                    && test
                        .as_mut()
                        .is_none_or(|value| self.expression(value, pass))
                    && update
                        .as_mut()
                        .is_none_or(|value| self.expression(value, pass))
                    && self.statement(body, pass)
            }
            _ => false,
        }
    }

    // Both branches must name own data fields. The condition still runs once
    // at the read site, including any calls, exceptions or other projections.
    fn conditional_read(&self, read: &mut TypedExpr, pass: Pass) -> bool {
        let result = read.value_info();
        let (target, key) = match &mut read.expr {
            ExprIr::PropertyRead {
                target,
                key: PropertyKeyIr::StringExpr(key),
            } => (&**target, key.as_mut()),
            ExprIr::SpecOperation {
                operation: SpecOperationIr::GetV,
                operands,
            } => {
                let [target, key] = operands.as_mut_slice() else {
                    return false;
                };
                (&*target, key)
            }
            _ => return false,
        };
        if !matches!(&target.expr, ExprIr::Identifier(name) if name == self.name) {
            return false;
        }
        let ExprIr::Conditional {
            condition,
            then_expr,
            else_expr,
        } = &mut key.expr
        else {
            return false;
        };
        let (ExprIr::String(yes), ExprIr::String(no)) = (&then_expr.expr, &else_expr.expr) else {
            return false;
        };
        let (Some(yes), Some(no)) = (self.fields.get(yes.as_str()), self.fields.get(no.as_str()))
        else {
            return false;
        };
        if !self.expression(condition, pass) {
            return false;
        }
        if matches!(pass, Pass::Replace) {
            // Use the read's result type for both branches. The original
            // string key type says nothing about the values in those slots.
            **then_expr = TypedExpr::from_info(result.clone(), ExprIr::Identifier(yes.clone()));
            **else_expr = TypedExpr::from_info(result, ExprIr::Identifier(no.clone()));
            read.expr = std::mem::replace(&mut key.expr, ExprIr::Undefined);
        }
        true
    }

    fn expression(&self, value: &mut TypedExpr, pass: Pass) -> bool {
        if let Some((target, key)) = static_member(value) {
            if matches!(&target.expr, ExprIr::Identifier(name) if name == self.name) {
                let Some(slot) = self.fields.get(key) else {
                    return false;
                };
                if matches!(pass, Pass::Replace) {
                    value.expr = ExprIr::Identifier(slot.clone());
                }
                return true;
            }
        } else {
            match &value.expr {
                ExprIr::PropertyRead { .. }
                | ExprIr::SpecOperation {
                    operation: SpecOperationIr::GetV,
                    ..
                } => return self.conditional_read(value, pass),
                ExprIr::Identifier(name)
                | ExprIr::GlobalIdentifierRead { name }
                | ExprIr::GlobalPropertyRead { name }
                | ExprIr::UpdateIdentifier { name, .. } => return name != self.name,
                ExprIr::Undefined
                | ExprIr::Null
                | ExprIr::Boolean(_)
                | ExprIr::Number(_)
                | ExprIr::BigInt(_)
                | ExprIr::String(_) => return true,
                ExprIr::AssignIdentifier { name, .. }
                | ExprIr::CompoundAssignIdentifier { name, .. }
                    if name != self.name => {}
                ExprIr::ObjectLiteral(properties)
                    if properties
                        .iter()
                        .all(|p| matches!(p, ObjectPropertyIr::Data { .. })) => {}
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
                | ExprIr::SpecOperation {
                    operation:
                        SpecOperationIr::StrictEqualityComparison | SpecOperationIr::IsLooselyEqual,
                    ..
                }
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
            safe = safe && self.expression(child, pass);
        });
        safe
    }
}
