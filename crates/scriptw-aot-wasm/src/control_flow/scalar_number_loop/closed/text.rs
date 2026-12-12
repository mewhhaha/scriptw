//! A private array observed only through length and join. Store one period
//! of the selector and keep the separator separate, even for long joins.
use super::*;
use std::rc::Rc;

type Cycle = Rc<[Rc<[u16]>]>;

pub(super) struct TextRows {
    count: u32,
    cycle: Cycle,
}

pub(super) struct JoinedText {
    cycle: Cycle,
    separator: Vec<u16>,
    cycle_units: i64,
    count: u32,
}

fn literal(facts: &ClosedNumbers<'_>, value: &TypedExpr) -> Option<Rc<[u16]>> {
    match &value.expr {
        ExprIr::String(text) => {
            let units = scriptw_ir::decode_js_string_utf16(text);
            (units.len() <= MAX_STRING_LENGTH as usize).then(|| units.into())
        }
        ExprIr::Null | ExprIr::Undefined => Some(Rc::default()),
        ExprIr::GlobalPropertyRead { name } | ExprIr::GlobalIdentifierRead { name }
            if name == "undefined"
                && facts.globals.get(name)?.initializer
                    == GlobalPropertyInitializerIr::Undefined =>
        {
            Some(Rc::default())
        }
        _ => None,
    }
}

/// Admit only `counter % period === residue` with literal operands.
fn selector(condition: &TypedExpr, counter: &str) -> Option<(usize, usize)> {
    let (test, residue) = match &condition.expr {
        ExprIr::SpecOperation {
            operation: SpecOperationIr::StrictEqualityComparison,
            operands,
        } => {
            let [test, residue] = operands.as_slice() else {
                return None;
            };
            (test, residue)
        }
        ExprIr::StrictEquality {
            op: EqualityBinaryOp::StrictEqual,
            lhs,
            rhs,
        } => (lhs.as_ref(), rhs.as_ref()),
        _ => return None,
    };
    let (ExprIr::BinaryNumber {
        op: ArithmeticBinaryOp::Mod,
        lhs,
        rhs,
    }
    | ExprIr::CoerciveBinaryNumber {
        op: ArithmeticBinaryOp::Mod,
        lhs,
        rhs,
    }) = &test.expr
    else {
        return None;
    };
    if !matches!(&lhs.expr, ExprIr::Identifier(name) if name == counter) {
        return None;
    }
    let ExprIr::Number(divisor) = rhs.expr else {
        return None;
    };
    let ExprIr::Number(slot) = residue.expr else {
        return None;
    };
    let period = chunked::bounded_counter_literal(divisor)? as usize;
    let slot = chunked::bounded_counter_literal(slot)? as usize;
    (slot < period && period <= MAX_DEPTH).then_some((period, slot))
}

impl TextRows {
    pub(super) fn new(
        facts: &ClosedNumbers<'_>,
        range: &Range<'_>,
        mut value: &TypedExpr,
    ) -> Option<Self> {
        let mut cycle = Vec::new();
        while let ExprIr::Conditional {
            condition,
            then_expr,
            else_expr,
        } = &value.expr
        {
            let (period, slot) = selector(condition, range.index)?;
            if cycle.is_empty() {
                cycle.resize(period, None);
            }
            if period != cycle.len() || cycle[slot].is_some() {
                return None;
            }
            cycle[slot] = Some(literal(facts, then_expr)?);
            value = else_expr;
        }
        let default = literal(facts, value)?;
        if cycle.is_empty() {
            cycle.push(None);
        }
        let phase = range.first as usize % cycle.len();
        cycle.rotate_left(phase);
        if range.descending() {
            cycle[1..].reverse();
        }
        Some(Self {
            count: range.trips().get(),
            cycle: cycle
                .into_iter()
                .map(|text| text.unwrap_or_else(|| default.clone()))
                .collect(),
        })
    }

    pub(super) fn count(&self) -> u32 {
        self.count
    }

    pub(super) fn join(&self, separator: &str) -> Option<JoinedText> {
        let separator = scriptw_ir::decode_js_string_utf16(separator);
        let width = i64::try_from(separator.len()).ok()?;
        if width > MAX_STRING_LENGTH {
            return None;
        }
        let cycle_units = self
            .cycle
            .iter()
            .map(|text| text.len() as i64 + width)
            .sum();
        let joined = JoinedText {
            cycle: self.cycle.clone(),
            separator,
            cycle_units,
            count: self.count,
        };
        (joined.len() <= MAX_STRING_LENGTH).then_some(joined)
    }
}

impl JoinedText {
    pub(super) fn separator_width(&self) -> i64 {
        self.separator.len() as i64
    }

    pub(super) fn widths(&self) -> impl ExactSizeIterator<Item = i64> + '_ {
        let separator = self.separator_width();
        self.cycle
            .iter()
            .map(move |text| text.len() as i64 + separator)
    }

    /// Each row contributes its separator except the last. The producer
    /// and its admitted prefixes always have at least one row.
    pub(super) fn prefix_len(&self, count: u32) -> i64 {
        debug_assert!((1..=self.count).contains(&count));
        let period = self.cycle.len() as u32;
        let prefix: i64 = self.widths().take((count % period) as usize).sum();
        self.cycle_units * i64::from(count / period) + prefix - self.separator_width()
    }

    pub(super) fn len(&self) -> i64 {
        self.prefix_len(self.count)
    }

    pub(super) fn code_at(&self, index: i64) -> Option<i64> {
        // An out-of-range charCodeAt returns NaN, outside the integer proof.
        if !(0..self.len()).contains(&index) {
            return None;
        }
        let mut offset = (index % self.cycle_units) as usize;
        for text in self.cycle.iter() {
            for part in [text.as_ref(), self.separator.as_slice()] {
                if let Some(unit) = part.get(offset) {
                    return Some(i64::from(*unit));
                }
                offset -= part.len();
            }
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn partial_cycle_keeps_empty_slots_and_unpaired_surrogates() {
        let rows = TextRows {
            count: 5,
            cycle: vec![
                Rc::<[u16]>::default(),
                vec![0xd800, 0].into(),
                vec![97].into(),
            ]
            .into(),
        };
        let joined = rows
            .join(&scriptw_front::encode_js_string_utf16(&[0xdfff]))
            .unwrap();
        let expected = [0xdfff, 0xd800, 0, 0xdfff, 97, 0xdfff, 0xdfff, 0xd800, 0];
        assert_eq!(joined.len(), expected.len() as i64);
        for (i, unit) in expected.into_iter().enumerate() {
            assert_eq!(joined.code_at(i as i64), Some(unit));
        }
        assert_eq!(joined.code_at(-1), None);
        assert_eq!(joined.code_at(joined.len()), None);
    }

    #[test]
    fn joined_length_limit_excludes_the_final_separator() {
        let mut rows = TextRows {
            count: MAX_STRING_LENGTH as u32 + 1,
            cycle: vec![Rc::<[u16]>::default()].into(),
        };
        assert_eq!(rows.join("").unwrap().code_at(0), None);
        assert_eq!(rows.join(",").unwrap().len(), MAX_STRING_LENGTH);
        rows.count += 1;
        assert!(rows.join(",").is_none());
    }
}
