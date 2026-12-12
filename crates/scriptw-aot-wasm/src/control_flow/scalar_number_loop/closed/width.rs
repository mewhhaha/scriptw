//! A private string may change contents while every admitted read observes
//! only its length in UTF-16 code units.
use super::*;
use scriptw_ir::InlineCallEffects;

fn literal_width(value: &TypedExpr) -> Option<i64> {
    let ExprIr::String(text) = &value.expr else {
        return None;
    };
    let units = i64::try_from(scriptw_ir::decode_js_string_utf16(text).len()).ok()?;
    (units <= MAX_STRING_LENGTH).then_some(units)
}

impl<'a> ClosedNumbers<'a> {
    pub(super) fn fixed_width(&self, value: &TypedExpr) -> Option<i64> {
        self.width(value, 0)
    }

    fn width(&self, value: &TypedExpr, depth: usize) -> Option<i64> {
        if depth >= MAX_DEPTH {
            return None;
        }
        match &value.expr {
            ExprIr::String(_) => literal_width(value),
            ExprIr::Identifier(name) => {
                let KnownLocal::Width(units) = self.values.get(name.as_str())? else {
                    return None;
                };
                Some(*units)
            }
            ExprIr::StringConcat { lhs, rhs } | ExprIr::CoerciveAdd { lhs, rhs } => {
                let units = self
                    .width(lhs, depth + 1)?
                    .checked_add(self.width(rhs, depth + 1)?)?;
                (units <= MAX_STRING_LENGTH).then_some(units)
            }
            // Even a direct inlined call can evaluate its callee and arguments.
            // Require the elided callee and a literal return with no other work.
            ExprIr::GuardedInlineCall(call)
                if call.direct
                    && call.effects == InlineCallEffects::Closed
                    && matches!(call.callee.expr, ExprIr::Undefined)
                    && call.parameters.is_empty()
                    && call.fallback_args.is_empty() =>
            {
                let [local] = call.local_bindings.as_slice() else {
                    return None;
                };
                let [StatementIr::Expression(assign), StatementIr::Break { label: Some(label) }] =
                    call.body.as_slice()
                else {
                    return None;
                };
                let ExprIr::AssignIdentifier { name, value } = &assign.expr else {
                    return None;
                };
                if name != &call.result_binding
                    || name != &local.name
                    || label != &call.return_label
                {
                    return None;
                }
                literal_width(value)
            }
            _ => None,
        }
    }

    pub(super) fn width_loop(&mut self, range: &Range<'a>, block: &'a BlockIr) -> Option<()> {
        let reduction = self.width_reduction(range, block)?;
        self.reduce(range, reduction)
    }

    pub(super) fn width_reduction(
        &self,
        range: &Range<'a>,
        block: &'a BlockIr,
    ) -> Option<&'a TypedExpr> {
        if block.lexical_environment.is_some() {
            return None;
        }
        let (StatementIr::Expression(reduction), writes) = block.statements.split_last()? else {
            return None;
        };
        for statement in writes {
            let StatementIr::Expression(TypedExpr {
                expr: ExprIr::AssignIdentifier { name, value },
                ..
            }) = statement
            else {
                return None;
            };
            let KnownLocal::Width(units) = self.values.get(name.as_str())? else {
                return None;
            };
            let ExprIr::Conditional {
                condition,
                then_expr,
                else_expr,
            } = &value.expr
            else {
                return None;
            };
            let (lhs, rhs) = match &condition.expr {
                ExprIr::BinaryNumber { op, lhs, rhs }
                | ExprIr::CoerciveBinaryNumber { op, lhs, rhs }
                    if *op == ArithmeticBinaryOp::Mod =>
                {
                    (lhs, rhs)
                }
                _ => return None,
            };
            let ExprIr::Number(bits) = rhs.expr else {
                return None;
            };
            // Both branches preserve the binding's existing width. No write can
            // alias the integer accumulator or the removed induction binding.
            if !matches!(&lhs.expr, ExprIr::Identifier(id) if id == range.index)
                || chunked::bounded_counter_literal(bits)? == 0
                || literal_width(then_expr)? != *units
                || literal_width(else_expr)? != *units
            {
                return None;
            }
        }
        let (_, term, true) = assignment(reduction)? else {
            return None;
        };
        let read = PropertyReadView::of(term)?;
        if !matches!(
            read.key,
            dense_array::ReadKey::Length | dense_array::ReadKey::StaticString("length")
        ) {
            return None;
        }
        self.fixed_width(read.target)?;
        Some(reduction)
    }
}
