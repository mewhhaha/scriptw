//! A positive prefix of a periodic private string array. The source count
//! selects the length at runtime. Only invariant UTF-16 reads may fold.
use super::*;

pub(super) struct JoinedPrefix {
    widths: Vec<i64>,
    offset: i64,
    magnitude: i64,
}

impl JoinedPrefix {
    pub(super) fn admit(
        facts: &mut ClosedNumbers<'_>,
        rest: &[StatementIr],
        bound: Bound<'_>,
        min: u32,
        max: u32,
        output: &TypedExpr,
    ) -> Option<Self> {
        let (producer, following) = rest.split_first()?;
        let range = Range::parse(producer, facts, Some((bound, max)))?;
        if min == 0 || min > max || range.first != 0 || range.end != max {
            return None;
        }
        let StatementIr::Expression(push) = range.body else {
            return None;
        };
        let (array, row) = methods::push(push)?;
        if array == range.index
            || !matches!(
                facts.values.get(array)?,
                KnownLocal::Strings { count: 0, .. }
            )
        {
            return None;
        }
        let (join, local) = match following {
            [] => (length_target(output)?, None),
            [StatementIr::Var(vars)] => {
                let [var] = vars.as_slice() else { return None };
                if matches!(bound, Bound::Parameter(id) if var.name == id) {
                    return None;
                }
                (var.init.as_ref()?, Some(var.name.as_str()))
            }
            _ => return None,
        };
        let (receiver, separator) = JoinedStringArrayLength::join_parts(join)?;
        if receiver != array {
            return None;
        }
        // Every added row contributes a nonnegative number of code units.
        // Checking the longest prefix proves the string limit for all counts.
        let text = TextRows::new(facts, &range, row)?.join(separator)?;
        let (copies, units) = match local {
            Some(name) => observation(output, name, &text, text.prefix_len(min), 0)?,
            None => (1, 0),
        };
        // All summands are nonnegative, so this also bounds each partial sum.
        let magnitude = copies.checked_mul(text.len())?.checked_add(units)?;
        if magnitude > MAX_SAFE_INTEGER {
            return None;
        }
        // Include the separator in each row, then remove the final one once
        // per length observation. No text data survives into emitted code.
        let trailing = copies.checked_mul(text.separator_width())?;
        magnitude.checked_add(trailing)?;
        let widths = text
            .widths()
            .map(|width| width.checked_mul(copies))
            .collect::<Option<_>>()?;
        Some(Self {
            widths,
            offset: units - trailing,
            magnitude,
        })
    }

    pub(super) fn magnitude(&self) -> i64 {
        self.magnitude
    }

    pub(super) fn emit(&self, f: &mut Function, count: u32) {
        use wasm_encoder::Instruction::*;
        f.instruction(&I64Const(self.offset));
        let period = self.widths.len() as i64;
        for (i, &units) in self.widths.iter().enumerate() {
            if units == 0 {
                continue;
            }
            // Slot i occurs floor((count + period - 1 - i) / period) times.
            f.instruction(&LocalGet(count));
            if period != 1 {
                f.instruction(&I64Const(period - 1 - i as i64))
                    .instruction(&I64Add)
                    .instruction(&I64Const(period))
                    .instruction(&I64DivU);
            }
            f.instruction(&I64Const(units))
                .instruction(&I64Mul)
                .instruction(&I64Add);
        }
    }
}

fn length_target(value: &TypedExpr) -> Option<&TypedExpr> {
    let read = PropertyReadView::of(value)?;
    matches!(
        read.key,
        dense_array::ReadKey::Length | dense_array::ReadKey::StaticString("length")
    )
    .then_some(read.target)
}

/// Return the number of length terms and the sum of constant code units.
fn observation(
    value: &TypedExpr,
    name: &str,
    text: &JoinedText,
    shortest: i64,
    depth: usize,
) -> Option<(i64, i64)> {
    if depth >= MAX_DEPTH {
        return None;
    }
    let is_length = |v: &TypedExpr| {
        length_target(v)
            .is_some_and(|target| matches!(&target.expr, ExprIr::Identifier(id) if id == name))
    };
    if is_length(value) {
        return Some((1, 0));
    }
    if let ExprIr::CoerciveAdd { lhs, rhs }
    | ExprIr::BinaryNumber {
        op: ArithmeticBinaryOp::Add,
        lhs,
        rhs,
    }
    | ExprIr::CoerciveBinaryNumber {
        op: ArithmeticBinaryOp::Add,
        lhs,
        rhs,
    } = &value.expr
    {
        let (a, b) = observation(lhs, name, text, shortest, depth + 1)?;
        let (c, d) = observation(rhs, name, text, shortest, depth + 1)?;
        return Some((a.checked_add(c)?, b.checked_add(d)?));
    }
    let (receiver, index) = methods::method(value, "charCodeAt")?;
    if receiver != name {
        return None;
    }
    let position = match &index.expr {
        // Only a one-row cycle has a proven common suffix. An extra row
        // prepends the same row and separator to every shorter prefix.
        ExprIr::BinaryNumber {
            op: ArithmeticBinaryOp::Sub,
            lhs,
            rhs,
        }
        | ExprIr::CoerciveBinaryNumber {
            op: ArithmeticBinaryOp::Sub,
            lhs,
            rhs,
        } if text.widths().len() == 1 && is_length(lhs) => {
            shortest - i64::from(sequence::literal_index(rhs)?)
        }
        _ => i64::from(sequence::literal_index(index)?),
    };
    (0..shortest).contains(&position).then_some(())?;
    Some((0, text.code_at(position)?))
}
