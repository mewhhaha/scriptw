//! Scalar replacement for a private dense array built by one push per trip.
//! The array and each literal row have no identity users. We retain a tree
//! of field expressions in the row index, independent of the array length.
//! Unknown reads, writes, aliases and calls fail the enclosing script proof.
use super::*;
use dense_array::ReadKey;
use scriptw_ir::ObjectPropertyIr;

pub(super) struct Sequence {
    pub(super) count: u32,
    row: Field,
}

enum Field {
    Number(Scalar),
    Record(BTreeMap<String, Field>),
    Array(Vec<Field>),
    Unobserved,
}

impl Field {
    fn number(&self) -> Option<Scalar> {
        match self {
            Self::Number(value) => Some(*value),
            _ => None,
        }
    }

    fn new(env: &Projection<'_>, value: &TypedExpr, depth: usize) -> Option<Self> {
        if depth >= MAX_DEPTH {
            return None;
        }
        let child = |v| Self::new(env, v, depth + 1);
        Some(match &value.expr {
            ExprIr::ObjectLiteral(properties) => {
                let mut fields = BTreeMap::new();
                for property in properties {
                    let ObjectPropertyIr::Data { key, value, .. } = property else {
                        return None;
                    };
                    if key == "__proto__" {
                        return None;
                    }
                    fields.insert(key.clone(), child(value)?);
                }
                Self::Record(fields)
            }
            ExprIr::ArrayLiteral(elements) => {
                Self::Array(elements.iter().map(child).collect::<Option<_>>()?)
            }
            ExprIr::String(_) | ExprIr::Null | ExprIr::Undefined | ExprIr::Boolean(_) => {
                Self::Unobserved
            }
            ExprIr::StringConcat { lhs, rhs } => {
                // Both inputs are primitive. Even the longest signed safe
                // integer adds at most 17 UTF-16 units to the literal.
                let (literal, number) = match (&lhs.expr, &rhs.expr) {
                    (ExprIr::String(s), _) => (s, rhs),
                    (_, ExprIr::String(s)) => (s, lhs),
                    _ => return None,
                };
                env.scalar(number, depth + 1)?;
                if i64::try_from(scriptw_ir::decode_js_string_utf16(literal).len()).ok()?
                    > MAX_STRING_LENGTH - 17
                {
                    return None;
                }
                Self::Unobserved
            }
            _ => Self::Number(env.scalar(value, depth)?),
        })
    }
}

impl Sequence {
    pub(super) fn new(
        facts: &ClosedNumbers<'_>,
        range: &Range<'_>,
        value: &TypedExpr,
    ) -> Option<Self> {
        let count = range.trips().get();
        let start = Scalar::constant(i64::from(range.first))?;
        let offset = Scalar::index(count)?;
        let index = if range.descending() {
            start.sub(offset)?
        } else {
            start.add(offset)?
        };
        let env = Projection {
            facts,
            index,
            range,
            accumulator: None,
        };
        Some(Self {
            count,
            row: Field::new(&env, value, 0)?,
        })
    }

    pub(super) fn sorted(&self) -> Option<Self> {
        Some(Self {
            count: self.count,
            row: Field::Number(self.row.number()?.ascending(self.count)?),
        })
    }

    /// Sorting every nonempty prefix agrees with taking a prefix of the
    /// full sort only when the affine sequence starts at its minimum.
    /// Return the first value and stride for observations in producer order.
    pub(super) fn sorted_prefix(&self) -> Option<(Self, i64, i64)> {
        let sorted = self.sorted()?;
        let values = self.row.number()?;
        let first = values.at(0)?;
        if sorted.row.number()?.at(0)? != first {
            return None;
        }
        let step = values.at(1.min(self.count - 1))? - first;
        Some((sorted, first, step))
    }

    pub(super) fn read_constant(&self, key: ReadKey<'_>) -> Option<i64> {
        match key {
            ReadKey::Length | ReadKey::StaticString("length") => Some(self.count.into()),
            ReadKey::Computed(key) => {
                let index = literal_index(key)?;
                if index >= self.count {
                    return None;
                }
                self.row.number()?.at(index)
            }
            _ => None,
        }
    }
}

pub(super) fn literal_index(value: &TypedExpr) -> Option<u32> {
    let ExprIr::Number(bits) = value.expr else {
        return None;
    };
    chunked::bounded_counter_literal(bits)
}

struct Projection<'a> {
    facts: &'a ClosedNumbers<'a>,
    range: &'a Range<'a>,
    index: Scalar,
    accumulator: Option<&'a str>,
}

impl Projection<'_> {
    fn scalar(&self, value: &TypedExpr, depth: usize) -> Option<Scalar> {
        if depth >= MAX_DEPTH {
            return None;
        }
        let child = |v| self.scalar(v, depth + 1);
        match &value.expr {
            ExprIr::Identifier(name) if name == self.range.index => Some(self.index),
            ExprIr::Identifier(name) if self.accumulator == Some(name.as_str()) => None,
            ExprIr::Identifier(_) | ExprIr::Number(_) => {
                Scalar::constant(self.facts.number(value)?)
            }
            ExprIr::CoerciveAdd { lhs, rhs } => child(lhs)?.add(child(rhs)?),
            ExprIr::BinaryNumber { op, lhs, rhs }
            | ExprIr::CoerciveBinaryNumber { op, lhs, rhs } => {
                let a = child(lhs)?;
                let b = child(rhs)?;
                match op {
                    ArithmeticBinaryOp::Add => a.add(b),
                    ArithmeticBinaryOp::Sub => a.sub(b),
                    ArithmeticBinaryOp::Mul => a.mul(b),
                    ArithmeticBinaryOp::Mod => a.rem(b),
                    ArithmeticBinaryOp::Div | ArithmeticBinaryOp::Exp => None,
                }
            }
            _ => self.facts.field(self.range, value, depth)?.number(),
        }
    }
}

impl<'a> ClosedNumbers<'a> {
    pub(super) fn sequence(&self, name: &str) -> Option<&Sequence> {
        let KnownLocal::Sequence(rows) = self.values.get(name)? else {
            return None;
        };
        Some(rows)
    }

    // Only the loop's own counter may select a row. All later projections
    // must resolve to own data, so no prototype lookup or accessor can run.
    fn field(&self, range: &Range<'_>, value: &TypedExpr, depth: usize) -> Option<&Field> {
        if depth >= MAX_DEPTH {
            return None;
        }
        let read = PropertyReadView::of(value)?;
        if let ExprIr::Identifier(name) = &read.target.expr {
            let ReadKey::Computed(index) = read.key else {
                return None;
            };
            let rows = self.sequence(name)?;
            if range.first != 0
                || range.end > rows.count
                || !matches!(&index.expr, ExprIr::Identifier(key) if key == range.index)
            {
                return None;
            }
            return Some(&rows.row);
        }
        let field = self.field(range, read.target, depth + 1)?;
        match (field, read.key) {
            (Field::Record(fields), ReadKey::StaticString(key)) => fields.get(key),
            (Field::Array(elements), ReadKey::Computed(index)) => {
                elements.get(literal_index(index)? as usize)
            }
            _ => None,
        }
    }

    pub(super) fn projected_sum(
        &self,
        range: &Range<'_>,
        target: &str,
        term: &TypedExpr,
        seed: i64,
    ) -> Option<i64> {
        if range.first != 0
            || !self
                .values
                .values()
                .any(|v| matches!(v, KnownLocal::Sequence(_)))
        {
            return None;
        }
        self.project(range, target, term)?.sum(range.end, seed)
    }

    pub(super) fn project(
        &self,
        range: &Range<'_>,
        target: &str,
        term: &TypedExpr,
    ) -> Option<Scalar> {
        let env = Projection {
            facts: self,
            range,
            index: Scalar::index(range.end)?,
            accumulator: Some(target),
        };
        env.scalar(term, 0)
    }

    /// A column-major reduction visits the fields of a literal tuple in
    /// order. Prove each complete column before applying the next seed.
    pub(super) fn sum_columns(&mut self, columns: &Range<'a>) -> Option<()> {
        let (rows, target, mut seed, fields) = self.columns(columns)?;
        for field in fields {
            seed = field.number()?.sum(rows.end, seed)?;
        }
        *self.values.get_mut(target)? = KnownLocal::Integer(seed);
        self.values
            .insert(rows.index, KnownLocal::Integer(i64::from(rows.end)));
        Some(())
    }

    pub(super) fn column_terms(
        &mut self,
        columns: &Range<'a>,
        output: &str,
        count: u32,
    ) -> Option<(i64, Vec<Scalar>)> {
        let (rows, target, seed, fields) = self.columns(columns)?;
        if rows.end != count || target != output || fields.len() > MAX_DEPTH {
            return None;
        }
        Some((
            seed,
            fields.iter().map(Field::number).collect::<Option<_>>()?,
        ))
    }

    fn columns(&mut self, columns: &Range<'a>) -> Option<(Range<'a>, &'a str, i64, &[Field])> {
        let StatementIr::For {
            init: Some(ForInitIr::Var(vars)),
            ..
        } = columns.body
        else {
            return None;
        };
        let [counter] = vars.as_slice() else {
            return None;
        };
        // The inner counter is reset independently of all loop-carried values.
        if literal_index(counter.init.as_ref()?)? != 0 {
            return None;
        }
        let rows = Range::new(columns.body, self)?;
        if rows.index == columns.index || columns.descending() {
            return None;
        }
        self.values.remove(rows.index);
        let StatementIr::Expression(expr) = rows.body else {
            return None;
        };
        let (target, term, true) = assignment(expr)? else {
            return None;
        };
        let KnownLocal::Integer(seed) = *self.values.get(target)? else {
            return None;
        };
        let read = PropertyReadView::of(term)?;
        let ReadKey::Computed(column) = read.key else {
            return None;
        };
        if !matches!(&column.expr, ExprIr::Identifier(name) if name == columns.index) {
            return None;
        }
        let Field::Array(elements) = self.field(&rows, read.target, 0)? else {
            return None;
        };
        Some((
            rows,
            target,
            seed,
            elements.get(columns.first as usize..columns.end as usize)?,
        ))
    }
}
