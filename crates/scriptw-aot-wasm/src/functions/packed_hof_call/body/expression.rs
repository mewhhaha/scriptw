use super::*;

// SmallInlineBodyIr already proves evaluation effects and strict tail position.
// This additional check establishes that each read names an inlined binding.
pub(super) fn uses_only_bindings<'a>(value: &'a TypedExpr, names: &mut BTreeSet<&'a str>) -> bool {
    match &value.expr {
        ExprIr::Undefined
        | ExprIr::Null
        | ExprIr::Boolean(_)
        | ExprIr::Number(_)
        | ExprIr::String(_) => true,
        ExprIr::Identifier(name) => names.contains(name.as_str()),
        ExprIr::Void { expr }
        | ExprIr::TypeOf { expr }
        | ExprIr::LogicalNot { expr }
        | ExprIr::UnaryPlus { expr }
        | ExprIr::UnaryMinusNumeric { expr }
        | ExprIr::UnaryBitwiseNumeric { expr, .. } => uses_only_bindings(expr, names),
        ExprIr::StrictEquality { lhs, rhs, .. }
        | ExprIr::LooseEquality { lhs, rhs, .. }
        | ExprIr::CompareNumber { lhs, rhs, .. }
        | ExprIr::CompareValue { lhs, rhs, .. }
        | ExprIr::LogicalShortCircuit { lhs, rhs, .. }
        | ExprIr::Comma { lhs, rhs }
        | ExprIr::CoerciveAdd { lhs, rhs }
        | ExprIr::StringConcat { lhs, rhs }
        | ExprIr::BinaryNumber { lhs, rhs, .. }
        | ExprIr::CoerciveBinaryNumber { lhs, rhs, .. }
        | ExprIr::BitwiseNumeric { lhs, rhs, .. } => {
            uses_only_bindings(lhs, names) && uses_only_bindings(rhs, names)
        }
        ExprIr::SpecOperation { operands, .. } => operands
            .iter()
            .all(|operand| uses_only_bindings(operand, names)),
        ExprIr::Conditional {
            condition,
            then_expr,
            else_expr,
        } => {
            uses_only_bindings(condition, names)
                && uses_only_bindings(then_expr, names)
                && uses_only_bindings(else_expr, names)
        }
        ExprIr::ObjectLiteral(properties) => properties.iter().all(|property| match property {
            ObjectPropertyIr::Data { value, .. } => uses_only_bindings(value, names),
            _ => false,
        }),
        ExprIr::PropertyRead { target, key } => {
            uses_only_bindings(target, names)
                && match key {
                    PropertyKeyIr::StaticString(_) | PropertyKeyIr::ArrayLength => true,
                    PropertyKeyIr::StringExpr(key) | PropertyKeyIr::ArrayIndex(key) => {
                        uses_only_bindings(key, names)
                    }
                }
        }
        ExprIr::MaterializeBinding { name, value, body } => {
            if !uses_only_bindings(value, names) || !names.insert(name) {
                return false;
            }
            let valid = uses_only_bindings(body, names);
            names.remove(name.as_str());
            valid
        }
        ExprIr::CallIndirect {
            callee,
            args,
            this_arg,
            direct_eval: None,
            static_regexp_compilation: None,
        } => {
            uses_only_bindings(callee, names)
                && this_arg
                    .as_ref()
                    .is_none_or(|receiver| uses_only_bindings(receiver, names))
                && args
                    .iter()
                    .all(|argument| uses_only_bindings(argument, names))
        }
        ExprIr::CallMethod {
            receiver,
            key: PropertyKeyIr::StaticString(_),
            args,
        } => {
            uses_only_bindings(receiver, names)
                && args
                    .iter()
                    .all(|argument| uses_only_bindings(argument, names))
        }
        _ => false,
    }
}
