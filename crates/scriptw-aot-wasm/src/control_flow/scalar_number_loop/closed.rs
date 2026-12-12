//! Constant propagation through private Number bindings. The only admitted
//! backedges have exact closed forms. Never execute the source loop at
//! compile time, even for small trip counts.
use super::*;
use std::collections::BTreeMap;
use std::num::NonZeroU32;

mod joined;
mod methods;
mod prefix_sum;
pub(crate) use prefix_sum::PrefixSum;
mod scalar;
mod sequence;
mod text;
mod width;
use scalar::Scalar;
use sequence::Sequence;
use text::{JoinedText, TextRows};

enum KnownLocal {
    Integer(i64),
    Imul,
    Sequence(Sequence),
    TextRows(TextRows),
    Joined(JoinedText),
    Width(i64),
    // A dense literal of primitive strings cannot observe its allocation.
    // Keep only the two quantities needed by length and join(...).length.
    Strings { count: i64, units: i64 },
}

pub(crate) struct ClosedNumbers<'a> {
    globals: &'a GlobalBindingPlan,
    functions: &'a [FunctionIr],
    values: BTreeMap<&'a str, KnownLocal>,
}

impl<'a> ClosedNumbers<'a> {
    /// Only the final statement can publish a result. No parameters, nested
    /// scopes, captured cells, observable property writes or arbitrary calls.
    pub(crate) fn prefix(
        function: &'a FunctionIr,
        globals: &'a GlobalBindingPlan,
        functions: &'a [FunctionIr],
    ) -> Option<(Self, &'a StatementIr)> {
        if !function.params.is_empty() {
            return None;
        }
        let mut facts = Self::for_function(function, globals, functions)?;
        let (last, prefix) = function.body.statements.split_last()?;
        for statement in prefix {
            match statement {
                StatementIr::Empty
                | StatementIr::Expression(TypedExpr {
                    expr: ExprIr::String(_),
                    ..
                }) => {}
                StatementIr::Var(_) => facts.declare(statement)?,
                StatementIr::For { .. } => facts.fold_loop(statement)?,
                StatementIr::Expression(expr) => {
                    let name = methods::sort(expr, functions, false)?;
                    let KnownLocal::Sequence(rows) = facts.values.get_mut(name)? else {
                        return None;
                    };
                    *rows = rows.sorted()?;
                }
                _ => return None,
            }
        }
        Some((facts, last))
    }

    fn for_function(
        function: &'a FunctionIr,
        globals: &'a GlobalBindingPlan,
        functions: &'a [FunctionIr],
    ) -> Option<Self> {
        if !matches!(
            function.protocol,
            FunctionProtocolIr::OrdinaryCallAndConstruct
                | FunctionProtocolIr::OrdinaryCallOnly
                | FunctionProtocolIr::Arrow
        ) || function.eval_environment.is_some()
            // A sloppy formal can have a slot for its mapped arguments
            // object. The prefix proof excludes arguments reads, aliases
            // and parameter writes. Other captured cells remain ineligible.
            || function.owned_env_bindings.iter().any(|slot| {
                !matches!(function.params.as_slice(), [param] if param.name == slot.name)
            })
            || !function.captured_bindings.is_empty()
            || function.body.lexical_environment.is_some()
        {
            return None;
        }
        Some(Self {
            globals,
            functions,
            values: BTreeMap::new(),
        })
    }

    fn declare(&mut self, statement: &'a StatementIr) -> Option<()> {
        let StatementIr::Var(vars) = statement else {
            return None;
        };
        for var in vars {
            let init = var.init.as_ref()?;
            let value = if let ExprIr::ArrayLiteral(elements) = &init.expr {
                let mut units = 0i64;
                for element in elements {
                    let ExprIr::String(text) = &element.expr else {
                        return None;
                    };
                    units = units.checked_add(
                        i64::try_from(scriptw_ir::decode_js_string_utf16(text).len()).ok()?,
                    )?;
                }
                KnownLocal::Strings {
                    count: i64::try_from(elements.len()).ok()?,
                    units,
                }
            } else {
                self.initializer(init)?
            };
            self.values.insert(&var.name, value);
        }
        Some(())
    }

    fn is_initial_imul(&self, receiver: &TypedExpr, key: &str) -> bool {
        matches!(&receiver.expr, ExprIr::GlobalPropertyRead {name} | ExprIr::GlobalIdentifierRead { name }
            if key == "imul" && self.globals.get(name).is_some_and(|binding| binding.initializer == GlobalPropertyInitializerIr::MathObject))
    }

    fn initializer(&self, init: &TypedExpr) -> Option<KnownLocal> {
        if let Some(PropertyReadView {
            target,
            key: dense_array::ReadKey::StaticString(key),
        }) = PropertyReadView::of(init)
        {
            if self.is_initial_imul(target, key) {
                return Some(KnownLocal::Imul);
            }
        }
        if let Some((name, separator)) = JoinedStringArrayLength::join_parts(init) {
            let KnownLocal::TextRows(rows) = self.values.get(name)? else {
                return None;
            };
            return Some(KnownLocal::Joined(rows.join(separator)?));
        }
        if let Some(width) = self.fixed_width(init) {
            return Some(KnownLocal::Width(width));
        }
        if let Some(name) = methods::sort(init, self.functions, true) {
            return Some(KnownLocal::Sequence(self.sequence(name)?.sorted()?));
        }
        self.number(init).map(KnownLocal::Integer)
    }

    // Only the final observation and its index expressions can freely
    // combine bindings. Inside reductions we must track loop-carried reads.
    pub(crate) fn number(&self, value: &TypedExpr) -> Option<i64> {
        self.observation(value, 0)
    }

    fn observation(&self, value: &TypedExpr, depth: usize) -> Option<i64> {
        if depth >= MAX_DEPTH {
            return None;
        }
        let child = |v| self.observation(v, depth + 1);
        let exact = |n: i64| (n.abs() <= MAX_SAFE_INTEGER).then_some(n);
        match &value.expr {
            ExprIr::CoerciveAdd { lhs, rhs }
            | ExprIr::BinaryNumber {
                op: ArithmeticBinaryOp::Add,
                lhs,
                rhs,
            }
            | ExprIr::CoerciveBinaryNumber {
                op: ArithmeticBinaryOp::Add,
                lhs,
                rhs,
            } => exact(child(lhs)? + child(rhs)?),
            ExprIr::BinaryNumber {
                op: ArithmeticBinaryOp::Sub,
                lhs,
                rhs,
            }
            | ExprIr::CoerciveBinaryNumber {
                op: ArithmeticBinaryOp::Sub,
                lhs,
                rhs,
            } => exact(child(lhs)? - child(rhs)?),
            ExprIr::MaterializeBinding { .. } => {
                let (name, index) = methods::method(value, "charCodeAt")?;
                let KnownLocal::Joined(text) = self.values.get(name)? else {
                    return None;
                };
                text.code_at(child(index)?)
            }
            _ => self.atom(value),
        }
    }

    fn atom(&self, value: &TypedExpr) -> Option<i64> {
        match &value.expr {
            ExprIr::Identifier(name) => match self.values.get(name.as_str())? {
                KnownLocal::Integer(n) => Some(*n),
                KnownLocal::Strings { .. }
                | KnownLocal::Imul
                | KnownLocal::Sequence(_)
                | KnownLocal::Width(_)
                | KnownLocal::TextRows(_)
                | KnownLocal::Joined(_) => None,
            },
            ExprIr::Number(bits) => {
                let v = f64::from_bits(*bits);
                (v.fract() == 0.0
                    && *bits != (-0.0_f64).to_bits()
                    && v.abs() <= MAX_SAFE_INTEGER as f64)
                    .then_some(v as i64)
            }
            _ => {
                let read = PropertyReadView::of(value)?;
                if let ExprIr::Identifier(name) = &read.target.expr {
                    if let Some(rows) = self.sequence(name) {
                        return rows.read_constant(read.key);
                    }
                }
                if !matches!(
                    read.key,
                    dense_array::ReadKey::Length | dense_array::ReadKey::StaticString("length")
                ) {
                    return None;
                }
                if let Some(width) = self.fixed_width(read.target) {
                    return Some(width);
                }
                if let ExprIr::Identifier(name) = &read.target.expr {
                    return match self.values.get(name.as_str())? {
                        KnownLocal::Strings { count, .. } => Some(*count),
                        KnownLocal::TextRows(rows) => Some(i64::from(rows.count())),
                        KnownLocal::Joined(text) => Some(text.len()),
                        _ => None,
                    };
                }
                let (name, separator) = JoinedStringArrayLength::join_parts(read.target)?;
                let (count, units) = match self.values.get(name)? {
                    KnownLocal::TextRows(rows) => return Some(rows.join(separator)?.len()),
                    KnownLocal::Strings { count, units } => (*count, *units),
                    _ => return None,
                };
                let width =
                    i64::try_from(scriptw_ir::decode_js_string_utf16(separator).len()).ok()?;
                let separators = (count - 1).max(0).checked_mul(width)?;
                let length = units.checked_add(separators)?;
                (length <= MAX_STRING_LENGTH).then_some(length)
            }
        }
    }

    fn fold_loop(&mut self, statement: &'a StatementIr) -> Option<()> {
        let range = Range::new(statement, self)?;
        // An earlier binding of the induction variable is no longer live.
        // Leave it unavailable to constant lookup throughout the body.
        self.values.remove(range.index);
        match range.body {
            StatementIr::For { .. } => self.sum_columns(&range)?,
            StatementIr::Block(block) => self.width_loop(&range, block)?,
            StatementIr::Expression(expr) => {
                if let Some((name, row)) = methods::push(expr) {
                    // Only a fresh, empty literal can acquire a producer. No
                    // alias or read of the growing array is allowed.
                    let KnownLocal::Strings { count: 0, .. } = self.values.remove(name)? else {
                        return None;
                    };
                    let value = if let Some(rows) = TextRows::new(self, &range, row) {
                        KnownLocal::TextRows(rows)
                    } else {
                        KnownLocal::Sequence(Sequence::new(self, &range, row)?)
                    };
                    self.values.insert(name, value);
                } else {
                    self.reduce(&range, expr)?;
                }
            }
            _ => return None,
        }
        self.values
            .insert(range.index, KnownLocal::Integer(i64::from(range.end)));
        Some(())
    }

    fn reduce(&mut self, range: &Range<'_>, expr: &TypedExpr) -> Option<()> {
        let index = range.index;
        let (target, term, sum) = assignment(expr)?;
        if target == index || range.descending() {
            return None;
        }
        let KnownLocal::Integer(seed) = *self.values.get(target)? else {
            return None;
        };
        let trips = range.trips();
        let result = if sum {
            self.symbolic(term, index, target, 0)
                .and_then(|v| whole_trip::SumBounds::new(&v, 0, range.first, trips.get()))
                .and_then(|sum| sum.apply(seed))
                .or_else(|| self.projected_sum(range, target, term, seed))?
        } else {
            let expression = self.symbolic(term, target, index, 0)?;
            chunked::closed_recurrence(&expression, 0, seed, trips)?
        };
        *self.values.get_mut(target)? = KnownLocal::Integer(result);
        Some(())
    }

    fn symbolic(
        &self,
        value: &TypedExpr,
        variable: &str,
        forbidden: &str,
        depth: usize,
    ) -> Option<NumberExpression> {
        if depth >= MAX_DEPTH {
            return None;
        }
        let child = |v| {
            self.symbolic(v, variable, forbidden, depth + 1)
                .map(Box::new)
        };
        Some(match &value.expr {
            ExprIr::Identifier(name) if name == variable => NumberExpression::Binding(0),
            ExprIr::Identifier(name) if name == forbidden => return None,
            ExprIr::Number(_)
            | ExprIr::Identifier(_)
            | ExprIr::SpecOperation { .. }
            | ExprIr::PropertyRead { .. } => {
                NumberExpression::Constant((self.atom(value)? as f64).to_bits())
            }
            ExprIr::CoerciveAdd { lhs, rhs } => {
                NumberExpression::Arithmetic(NumberArithmetic::Add, child(lhs)?, child(rhs)?)
            }
            ExprIr::BinaryNumber { op, lhs, rhs }
            | ExprIr::CoerciveBinaryNumber { op, lhs, rhs } => {
                NumberExpression::Arithmetic(NumberArithmetic::new(*op)?, child(lhs)?, child(rhs)?)
            }
            ExprIr::BitwiseNumeric { op, lhs, rhs } => {
                NumberExpression::Bitwise(*op, child(lhs)?, child(rhs)?)
            }
            ExprIr::UnaryMinusNumeric { expr } => NumberExpression::Negate(child(expr)?),
            ExprIr::MaterializeBinding { .. } => {
                let (receiver, key, left, right) = InvariantImul::operands(value)?;
                if !self.is_initial_imul(receiver, key) {
                    return None;
                }
                NumberExpression::Imul(child(left)?, child(right)?)
            }
            ExprIr::CallIndirect {
                direct_eval: None,
                this_arg: None,
                static_regexp_compilation: None,
                callee,
                args,
            } => {
                let ExprIr::Identifier(name) = &callee.expr else {
                    return None;
                };
                let KnownLocal::Imul = self.values.get(name.as_str())? else {
                    return None;
                };
                let [left, right] = args.as_slice() else {
                    return None;
                };
                NumberExpression::Imul(child(left)?, child(right)?)
            }
            _ => return None,
        })
    }
}

fn assignment(expr: &TypedExpr) -> Option<(&str, &TypedExpr, bool)> {
    let (target, term, sum) = match &expr.expr {
        ExprIr::CompoundAssignIdentifier {
            name,
            op: ArithmeticBinaryOp::Add,
            value,
        } => (name, value, true),
        ExprIr::AssignIdentifier { name, value } => match &value.expr {
            ExprIr::BinaryNumber {
                op: ArithmeticBinaryOp::Add,
                lhs,
                rhs,
            }
            | ExprIr::CoerciveBinaryNumber {
                op: ArithmeticBinaryOp::Add,
                lhs,
                rhs,
            }
            | ExprIr::CoerciveAdd { lhs, rhs }
                if matches!(&lhs.expr, ExprIr::Identifier(id) if id == name) =>
            {
                (name, rhs, true)
            }
            _ => (name, value, false),
        },
        _ => return None,
    };
    Some((target, term, sum))
}

#[derive(Clone, Copy)]
enum Bound<'a> {
    Global(&'a str),
    Parameter(&'a str),
}

impl Bound<'_> {
    fn matches(self, expr: &TypedExpr) -> bool {
        match (self, &expr.expr) {
            (
                Self::Global(id),
                ExprIr::GlobalPropertyRead { name } | ExprIr::GlobalIdentifierRead { name },
            )
            | (Self::Parameter(id), ExprIr::Identifier(name)) => name == id,
            _ => false,
        }
    }
}

/// A nonempty range with a known final counter. Bounds are literals or
/// the length of an already sealed sequence, never the growing receiver.
struct Range<'a> {
    index: &'a str,
    first: u32,
    end: u32,
    body: &'a StatementIr,
}

impl<'a> Range<'a> {
    fn new(statement: &'a StatementIr, facts: &ClosedNumbers<'_>) -> Option<Self> {
        Self::parse(statement, facts, None)
    }

    fn parse(
        statement: &'a StatementIr,
        facts: &ClosedNumbers<'_>,
        dynamic: Option<(Bound<'_>, u32)>,
    ) -> Option<Self> {
        let StatementIr::For {
            init: Some(ForInitIr::Var(vars)),
            test: Some(test),
            update: Some(update),
            body,
            lexical_environment: None,
        } = statement
        else {
            return None;
        };
        let [counter] = vars.as_slice() else {
            return None;
        };
        let index = counter.name.as_str();
        let initial = counter.init.as_ref()?;
        if let Some((Bound::Parameter(id), _)) = dynamic {
            if index == id || facts.values.contains_key(id) {
                return None;
            }
        }
        let first = match dynamic {
            Some((bound, max)) if bound.matches(initial) => max,
            Some(_) => sequence::literal_index(initial)?,
            None => chunked::bounded_counter_literal((facts.number(initial)? as f64).to_bits())?,
        };
        let (op, lhs, rhs) = match &test.expr {
            ExprIr::CompareNumber { op, lhs, rhs } | ExprIr::CompareValue { op, lhs, rhs } => {
                (op, lhs, rhs)
            }
            _ => return None,
        };
        let ExprIr::UpdateIdentifier { name, op: step, .. } = &update.expr else {
            return None;
        };
        if name != index
            || !matches!(&whole_trip::counter_operand(lhs)?.expr, ExprIr::Identifier(v) if v == index)
        {
            return None;
        }
        let body = match body.as_ref() {
            StatementIr::Block(block) if block.lexical_environment.is_none() => {
                match block.statements.as_slice() {
                    [only] => only,
                    _ => body.as_ref(),
                }
            }
            StatementIr::Block(_) => return None,
            other => other,
        };
        let limit = match dynamic {
            Some((bound, max)) if bound.matches(rhs) => max,
            Some((bound, _)) if bound.matches(initial) => sequence::literal_index(rhs)?,
            Some(_) => return None,
            None => match &rhs.expr {
                ExprIr::Number(bits) => chunked::bounded_counter_literal(*bits)?,
                _ => {
                    // A nested loop can rebind the array through its own
                    // counter declaration. Only literal outer bounds are stable.
                    if matches!(body, StatementIr::For { .. }) {
                        return None;
                    }
                    let read = PropertyReadView::of(rhs)?;
                    let ExprIr::Identifier(receiver) = &read.target.expr else {
                        return None;
                    };
                    if receiver == index
                        || !matches!(
                            read.key,
                            dense_array::ReadKey::Length
                                | dense_array::ReadKey::StaticString("length")
                        )
                    {
                        return None;
                    }
                    facts.sequence(receiver)?.count
                }
            },
        };
        let end = match (op, step) {
            (RelationalBinaryOp::LessThan, NumericUpdateOp::Increment) if first < limit => limit,
            (RelationalBinaryOp::LessThanOrEqual, NumericUpdateOp::Increment) if first <= limit => {
                limit.checked_add(1)?
            }
            (RelationalBinaryOp::GreaterThan, NumericUpdateOp::Decrement) if first > limit => limit,
            _ => return None,
        };
        if let Some((bound, _)) = dynamic {
            if bound.matches(initial) != (first > end) || bound.matches(rhs) != (first < end) {
                return None;
            }
        }
        Some(Self {
            index,
            first,
            end,
            body,
        })
    }

    fn descending(&self) -> bool {
        self.first > self.end
    }
    fn trips(&self) -> NonZeroU32 {
        NonZeroU32::new(self.first.abs_diff(self.end)).expect("range is nonempty")
    }
}
