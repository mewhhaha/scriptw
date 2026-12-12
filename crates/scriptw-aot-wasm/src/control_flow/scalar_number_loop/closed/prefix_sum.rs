//! Use the largest possible prefix only to prove bounds. The actual number
//! of terms comes from the program at run time, including on repeated calls.
use super::*;

pub(crate) struct PrefixSum {
    magnitude: i64,
    result: Reduction,
}

enum Reduction {
    Joined(joined::JoinedPrefix),
    Sum {
        seed: i64,
        terms: Vec<Scalar>,
    },
    Recurrence {
        seed: i64,
        step: chunked::Recurrence,
        max: u32,
    },
}

impl PrefixSum {
    /// The caller proved a fresh Realm, a positive count range, and
    /// that only the final expression is observed by the caller.
    pub(crate) fn admit(
        function: &FunctionIr,
        globals: &GlobalBindingPlan,
        functions: &[FunctionIr],
        bound: &str,
        counts: std::ops::RangeInclusive<u32>,
        output: &TypedExpr,
    ) -> Option<Self> {
        if !function.params.is_empty() {
            return None;
        }
        Self::prove(
            function,
            globals,
            functions,
            Bound::Global(bound),
            counts,
            output,
        )
    }

    /// The caller checks the initial global binding and consumes the return
    /// value as a number. Only a single plain parameter can be substituted.
    pub(crate) fn call(
        function: &FunctionIr,
        globals: &GlobalBindingPlan,
        functions: &[FunctionIr],
        counts: std::ops::RangeInclusive<u32>,
    ) -> Option<(Self, bool)> {
        let [param] = function.params.as_slice() else {
            return None;
        };
        // A hoisted function declaration can replace a parameter before
        // the first statement, even if its statement lowered to Empty.
        if !param.binds(&param.name)
            || param.default_init.is_some()
            || param.is_rest
            || functions
                .iter()
                .any(|f| f.is_nested && !f.is_expression && f.name == param.name)
        {
            return None;
        }
        let StatementIr::Return(value) = function.body.statements.last()? else {
            return None;
        };
        let (output, string) = match &value.expr {
            ExprIr::CallIndirect {
                direct_eval: None,
                this_arg: None,
                static_regexp_compilation: None,
                callee,
                args,
            } => {
                let (ExprIr::GlobalIdentifierRead { name } | ExprIr::GlobalPropertyRead { name }) =
                    &callee.expr
                else {
                    return None;
                };
                if globals.get(name)?.initializer
                    != GlobalPropertyInitializerIr::BuiltinFunction(
                        StandardBuiltinId::StringConstructor,
                    )
                {
                    return None;
                }
                let [value] = args.as_slice() else {
                    return None;
                };
                (value, true)
            }
            _ => (value, false),
        };
        Some((
            Self::prove(
                function,
                globals,
                functions,
                Bound::Parameter(&param.name),
                counts,
                output,
            )?,
            string,
        ))
    }

    fn prove(
        function: &FunctionIr,
        globals: &GlobalBindingPlan,
        functions: &[FunctionIr],
        bound: Bound<'_>,
        counts: std::ops::RangeInclusive<u32>,
        output: &TypedExpr,
    ) -> Option<Self> {
        let (min, max) = counts.into_inner();
        // The largest intermediate for the sum of squares is below 2^61.
        if min == 0 || min > max || max > 1_000_000 {
            return None;
        }
        let mut facts = ClosedNumbers::for_function(function, globals, functions)?;
        let (_, prefix) = function.body.statements.split_last()?;
        let mut rest = prefix;
        while let [statement, tail @ ..] = rest {
            match statement {
                StatementIr::Var(_) => facts.declare(statement)?,
                StatementIr::Empty => {}
                _ => break,
            }
            rest = tail;
        }

        let ExprIr::Identifier(output) = &output.expr else {
            let joined = joined::JoinedPrefix::admit(&mut facts, rest, bound, min, max, output)?;
            return Some(Self {
                magnitude: joined.magnitude(),
                result: Reduction::Joined(joined),
            });
        };
        let (last, rest) = rest.split_last()?;
        let (seed, terms) = if rest.is_empty() {
            let range = Range::parse(last, &facts, Some((bound, max)))?;
            if range.first != 0 || range.end != max {
                return None;
            }
            if let StatementIr::Expression(expr) = range.body {
                let (target, term, sum) = assignment(expr)?;
                if !sum {
                    if target != output || target == range.index {
                        return None;
                    }
                    let KnownLocal::Integer(seed) = *facts.values.get(target)? else {
                        return None;
                    };
                    let value = facts.symbolic(term, target, range.index, 0)?;
                    let step = chunked::Recurrence::new(&value, 0)?;
                    return Some(Self {
                        magnitude: u32::MAX.into(),
                        result: Reduction::Recurrence { seed, step, max },
                    });
                }
            }
            facts.single_sum(&range, output, true)?
        } else {
            // A sequence is allowed only as the input of the final fold.
            // Neither its maximum length nor the producer's terminal index
            // may escape as a constant.
            let seed_step = facts.sequence_prefix(rest, bound, max, output)?;
            // A start such as rows.length - max must not be evaluated
            // against the upper bound. Only a literal is invariant here.
            let StatementIr::For {
                init: Some(ForInitIr::Var(vars)),
                ..
            } = last
            else {
                return None;
            };
            sequence::literal_index(vars.first()?.init.as_ref()?)?;
            let range = Range::new(last, &facts)?;
            let (seed, mut terms) = if matches!(range.body, StatementIr::For { .. }) {
                if !length_bound(range.body) {
                    return None;
                }
                facts.values.remove(range.index);
                facts.column_terms(&range, output, max)?
            } else {
                if !length_bound(last) || range.first != 0 || range.end != max {
                    return None;
                }
                facts.single_sum(&range, output, false)?
            };
            if seed_step != 0 {
                terms.push(Scalar::constant(seed_step)?);
            }
            (seed, terms)
        };
        // Prove every intermediate addition even when columns have opposing
        // signs. Use the same domain for every column and every prefix.
        let mut magnitude = i128::from(seed).abs();
        for term in &terms {
            magnitude += term.prefix_magnitude(max)?;
        }
        (magnitude <= i128::from(MAX_SAFE_INTEGER)).then_some(Self {
            magnitude: magnitude as i64,
            result: Reduction::Sum { seed, terms },
        })
    }

    pub(crate) fn magnitude(&self) -> i64 {
        self.magnitude
    }

    pub(crate) fn emit(&self, f: &mut Function, count: u32, scratch: u32) {
        match &self.result {
            Reduction::Joined(joined) => joined.emit(f, count),
            Reduction::Sum { seed, terms } => {
                f.instruction(&Instruction::I64Const(*seed));
                for term in terms {
                    term.emit_sum(f, count, scratch);
                }
            }
            Reduction::Recurrence { seed, step, max } => step.emit(f, *seed, *max, count, scratch),
        }
    }
}

fn length_bound(statement: &StatementIr) -> bool {
    let StatementIr::For {
        test: Some(test), ..
    } = statement
    else {
        return false;
    };
    match &test.expr {
        ExprIr::CompareNumber {
            op: RelationalBinaryOp::LessThan,
            rhs,
            ..
        }
        | ExprIr::CompareValue {
            op: RelationalBinaryOp::LessThan,
            rhs,
            ..
        } => {
            // Range::new has checked a literal or a sealed sequence length.
            !matches!(rhs.expr, ExprIr::Number(_))
        }
        _ => false,
    }
}

impl<'a> ClosedNumbers<'a> {
    fn single_sum(
        &mut self,
        range: &Range<'a>,
        output: &str,
        allow_width: bool,
    ) -> Option<(i64, Vec<Scalar>)> {
        self.values.remove(range.index);
        let expr = match range.body {
            StatementIr::Expression(expr) => expr,
            StatementIr::Block(block) if allow_width => self.width_reduction(range, block)?,
            _ => return None,
        };
        let (target, term, true) = assignment(expr)? else {
            return None;
        };
        if target != output {
            return None;
        }
        let KnownLocal::Integer(seed) = self.values.remove(target)? else {
            return None;
        };
        let term = self.project(range, target, term).or_else(|| {
            // A fixed width (including literal-array joins) can be used
            // only in the absence of a variable-length producer.
            if !allow_width {
                return None;
            }
            Scalar::constant(self.atom(term)?)
        })?;
        Some((seed, vec![term]))
    }

    fn sequence_prefix(
        &mut self,
        statements: &'a [StatementIr],
        bound: Bound<'_>,
        max: u32,
        output: &str,
    ) -> Option<i64> {
        let (producer, mut rest) = statements.split_first()?;
        let mut range = Range::parse(producer, self, Some((bound, max)))?;
        let StatementIr::Expression(call) = range.body else {
            return None;
        };
        let (name, row) = methods::push(call)?;
        self.values.remove(range.index);
        let KnownLocal::Strings { count: 0, .. } = self.values.remove(name)? else {
            return None;
        };
        let sorted = match rest {
            [StatementIr::Expression(expr), tail @ ..] => {
                if methods::sort(expr, self.functions, false)? != name {
                    return None;
                }
                rest = tail;
                Some(name)
            }
            [StatementIr::Var(vars), tail @ ..] if vars.len() == 1 => {
                let copy = &vars[0];
                if methods::sort(copy.init.as_ref()?, self.functions, true) == Some(name)
                    && copy.name != name
                {
                    rest = tail;
                    Some(copy.name.as_str())
                } else {
                    None
                }
            }
            _ => None,
        };
        let descending = range.descending();
        if descending {
            // Normalize n..=1 to 1..=n for the sort. Never publish this
            // normalized sequence as the unsorted source of a copy.
            if sorted.is_none() || range.first != max || range.end != 0 {
                return None;
            }
            range.first = 1;
            range.end = max + 1;
        }
        if range.trips().get() != max {
            return None;
        }
        let rows = Sequence::new(self, &range, row)?;
        let mut original_first = None;
        if let Some(receiver) = sorted {
            let (sorted_rows, first, step) = rows.sorted_prefix()?;
            if receiver != name {
                // In descending order a[0] = first + step * (n - 1).
                // Account for step * n as one more term in the reduction.
                original_first = Some(if descending {
                    (first - step, step)
                } else {
                    (first, 0)
                });
            }
            self.values
                .insert(receiver, KnownLocal::Sequence(sorted_rows));
        } else {
            self.values.insert(name, KnownLocal::Sequence(rows));
        }
        let mut seed_step = 0;
        for stmt in rest {
            let StatementIr::Var(vars) = stmt else {
                return None;
            };
            for var in vars {
                if var.name == name || sorted == Some(var.name.as_str()) {
                    return None;
                }
                let init = var.init.as_ref()?;
                let value = if matches!(init.expr, ExprIr::Number(_)) {
                    if var.name == output {
                        seed_step = 0;
                    }
                    self.atom(init)?
                } else {
                    let (first, step) = original_first?;
                    let read = PropertyReadView::of(init)?;
                    let dense_array::ReadKey::Computed(index) = read.key else {
                        return None;
                    };
                    if var.name != output
                        || !matches!(&read.target.expr, ExprIr::Identifier(id) if id == name)
                        || sequence::literal_index(index)? != 0
                    {
                        return None;
                    }
                    seed_step = step;
                    first
                };
                self.values.insert(&var.name, KnownLocal::Integer(value));
            }
        }
        Some(seed_step)
    }
}
