//! Fold repeated additions only after bounding every ordered Number prefix.
use super::number_inputs::MaskedTrip;
use super::packed_dispatch::{emit_guarded_integer, EXACT_ACCUMULATION_LIMIT};
use super::*;

const _: () = assert!((MAX_NODES as i128) * (EXACT_ACCUMULATION_LIMIT as i128) <= i64::MAX as i128);

pub(super) fn exact_literal(bits: u64) -> Option<i64> {
    let value = f64::from_bits(bits);
    (bits != (-0.0_f64).to_bits()
        && value.abs() <= EXACT_ACCUMULATION_LIMIT as f64
        && value.trunc() == value)
        .then_some(value as i64)
}

/// Only a literal induction and writes to one private Number can survive
/// the transformation. Every executed contribution is invariant.
pub(super) struct InvariantStep {
    counter: usize,
    accumulator: usize,
    trip: MaskedTrip,
    increments: Vec<Increment>,
}

impl InvariantStep {
    pub(super) fn new(
        builder: &FunctionBuilder<'_>,
        init: Option<&ForInitIr>,
        source_test: &TypedExpr,
        source_update: Option<&TypedExpr>,
        plan: &ScalarNumberLoop,
    ) -> Option<Self> {
        if builder.observes_statement_completion_value()
            || plan.invariant.is_some()
            || !plan.imul.is_empty()
            || !plan.calls.is_empty()
            || !plan.captured.supports_integer_step()
        {
            return None;
        }
        let trip = MaskedTrip::of(builder, init, source_test, source_update)?;
        let counter = plan
            .bindings
            .iter()
            .position(|binding| binding.id == trip.counter)?;
        let mut accumulator = None;
        let increments = Increment::list(&plan.body, &plan.bindings, &mut accumulator)?;
        let accumulator = accumulator?;
        if counter == accumulator || plan.bindings[accumulator].domain != NumberDomain::Number {
            return None;
        }
        Some(Self {
            counter,
            accumulator,
            trip,
            increments,
        })
    }

    pub(super) fn emit_guarded(
        &self,
        builder: &mut FunctionBuilder<'_>,
        locals: &LoopLocals<'_>,
        done: ControlTarget,
        function: &mut Function,
    ) {
        let (LoopLocal::Number(counter), LoopLocal::Number(accumulator)) =
            (locals.values[self.counter], locals.values[self.accumulator])
        else {
            unreachable!("literal induction and additive writes use Number locals");
        };
        let schema = builder.runtime_schema();
        let miss = builder.open_frame(ControlFrameKind::Block, function);
        let seed = emit_guarded_integer(
            accumulator,
            EXACT_ACCUMULATION_LIMIT,
            builder,
            miss,
            function,
        );
        if let Some(captured) = locals.captured {
            captured.exact_step_guard(builder, miss, function);
        }
        let step = schema.reserve_i64_local(function);
        let magnitude = schema.reserve_i64_local(function);
        step.set_constant(0, function);
        magnitude.set_constant(0, function);
        let sums = StepSums { step, magnitude };
        for increment in &self.increments {
            increment.emit(&sums, locals, builder, miss, function);
        }
        // The scalar proof caps the number of additions at MAX_NODES.
        // Each magnitude is <= 2^52, so their sum cannot overflow i64.
        // Divide the budget before multiplying so an out-of-range trip also
        // cannot overflow. The absolute bound covers every original prefix.
        magnitude.load(function);
        function.instruction(&Instruction::I64Const(EXACT_ACCUMULATION_LIMIT));
        emit_absolute(seed, function);
        function.instruction(&Instruction::I64Sub);
        function.instruction(&Instruction::I64Const(i64::from(self.trip.trips)));
        function.instruction(&Instruction::I64DivU);
        function.instruction(&Instruction::I64GtU);
        builder.emit_branch_if_to_target(miss, function);
        step.load(function);
        function.instruction(&Instruction::I64Const(i64::from(self.trip.trips)));
        function.instruction(&Instruction::I64Mul);
        seed.load(function);
        function.instruction(&Instruction::I64Add);
        function.instruction(&Instruction::F64ConvertI64S);
        accumulator.store(function);
        function.instruction(&Instruction::F64Const(Ieee64::from(f64::from(
            self.trip.limit,
        ))));
        counter.store(function);
        schema.release_i64_local(magnitude, function);
        schema.release_i64_local(step, function);
        schema.release_i64_local(seed, function);
        builder.emit_branch_to_target(done, function);
        builder.pop_control(ControlFrameKind::Block);
        function.instruction(&Instruction::End);
    }
}

struct StepSums {
    step: I64Local,
    magnitude: I64Local,
}

enum Increment {
    Additive(Term, AdditiveOperation),
    If {
        test: Condition,
        consequent: Vec<Self>,
        alternate: Vec<Self>,
    },
}

impl Increment {
    fn list(
        statements: &[NumberStatement],
        bindings: &[NumberBinding],
        accumulator: &mut Option<usize>,
    ) -> Option<Vec<Self>> {
        statements
            .iter()
            .map(|statement| match statement {
                NumberStatement::Expression(expression) => {
                    let (binding, term, operation) = match expression {
                        NumberExpression::Compound(binding, op, rhs) => (
                            *binding,
                            Term::new(rhs, bindings)?,
                            AdditiveOperation::new(*op)?,
                        ),
                        NumberExpression::Assign(binding, value) => {
                            let NumberExpression::Arithmetic(op, left, rhs) = value.as_ref()
                            else {
                                return None;
                            };
                            if !matches!(left.as_ref(), NumberExpression::Binding(left) if left == binding)
                            {
                                return None;
                            }
                            (
                                *binding,
                                Term::new(rhs, bindings)?,
                                AdditiveOperation::new(*op)?,
                            )
                        }
                        NumberExpression::Update(binding, op, _) => (
                            *binding,
                            Term::Literal(1),
                            match op {
                                NumericUpdateOp::Increment => AdditiveOperation::Add,
                                NumericUpdateOp::Decrement => AdditiveOperation::Sub,
                            },
                        ),
                        _ => return None,
                    };
                    if *accumulator.get_or_insert(binding) != binding {
                        return None;
                    }
                    Some(Self::Additive(term, operation))
                }
                NumberStatement::If {
                    test,
                    consequent,
                    alternate,
                } => Some(Self::If {
                    test: Condition::new(test, false)?,
                    consequent: Self::list(consequent, bindings, accumulator)?,
                    alternate: Self::list(alternate, bindings, accumulator)?,
                }),
                NumberStatement::Initialize(_) => None,
            })
            .collect()
    }

    fn emit(
        &self,
        sums: &StepSums,
        locals: &LoopLocals<'_>,
        builder: &mut FunctionBuilder<'_>,
        miss: ControlTarget,
        function: &mut Function,
    ) {
        match self {
            Self::Additive(term, operation) => {
                let schema = builder.runtime_schema();
                let contribution = schema.reserve_i64_local(function);
                term.emit(locals, builder, miss, function);
                contribution.store(function);
                sums.step.load(function);
                contribution.load(function);
                operation.emit(function);
                sums.step.store(function);
                sums.magnitude.load(function);
                emit_absolute(contribution, function);
                function.instruction(&Instruction::I64Add);
                sums.magnitude.store(function);
                schema.release_i64_local(contribution, function);
            }
            Self::If {
                test,
                consequent,
                alternate,
            } => {
                test.emit(locals, function);
                builder.open_frame(ControlFrameKind::If, function);
                for increment in consequent {
                    increment.emit(sums, locals, builder, miss, function);
                }
                if !alternate.is_empty() {
                    function.instruction(&Instruction::Else);
                    for increment in alternate {
                        increment.emit(sums, locals, builder, miss, function);
                    }
                }
                builder.pop_control(ControlFrameKind::If);
                function.instruction(&Instruction::End);
            }
        }
    }
}

enum AdditiveOperation {
    Add,
    Sub,
}

impl AdditiveOperation {
    fn new(op: NumberArithmetic) -> Option<Self> {
        match op {
            NumberArithmetic::Add => Some(Self::Add),
            NumberArithmetic::Sub => Some(Self::Sub),
            NumberArithmetic::Mul | NumberArithmetic::Div => None,
        }
    }

    fn emit(&self, function: &mut Function) {
        function.instruction(&match self {
            Self::Add => Instruction::I64Add,
            Self::Sub => Instruction::I64Sub,
        });
    }
}

enum Condition {
    Literal(bool),
    Snapshot { index: usize, equal: bool },
}

impl Condition {
    fn new(test: &NumberPredicate, inverted: bool) -> Option<Self> {
        Some(match test {
            NumberPredicate::Boolean(value) => Self::Literal(*value ^ inverted),
            NumberPredicate::Invariant(index, equal) => Self::Snapshot {
                index: *index,
                equal: *equal ^ inverted,
            },
            NumberPredicate::Not(inner) => return Self::new(inner, !inverted),
            _ => return None,
        })
    }

    fn emit(&self, locals: &LoopLocals<'_>, function: &mut Function) {
        match *self {
            Self::Literal(value) => {
                function.instruction(&Instruction::I32Const(i32::from(value)));
            }
            Self::Snapshot { index, equal } => {
                locals.captured().load_test(index, function);
                if !equal {
                    function.instruction(&Instruction::I32Eqz);
                }
            }
        }
    }
}

enum Term {
    Literal(i64),
    Binding(usize),
    Snapshot(NumberSnapshot),
    Arithmetic(Box<Self>, Box<Self>, AdditiveOperation),
}

impl Term {
    fn new(value: &NumberExpression, bindings: &[NumberBinding]) -> Option<Self> {
        Some(match value {
            NumberExpression::Constant(bits) => Self::Literal(exact_literal(*bits)?),
            NumberExpression::Binding(index) if !bindings[*index].written => Self::Binding(*index),
            NumberExpression::Captured(snapshot) => Self::Snapshot(*snapshot),
            NumberExpression::Arithmetic(op, lhs, rhs) => Self::Arithmetic(
                Box::new(Self::new(lhs, bindings)?),
                Box::new(Self::new(rhs, bindings)?),
                AdditiveOperation::new(*op)?,
            ),
            _ => return None,
        })
    }

    /// The caller can convert checked binary64 snapshots without another
    /// check. Add/Sub of checked operands cannot round before this node's
    /// range check, even when its result falls beyond EXACT_ACCUMULATION_LIMIT.
    fn emit(
        &self,
        locals: &LoopLocals<'_>,
        builder: &mut FunctionBuilder<'_>,
        miss: ControlTarget,
        function: &mut Function,
    ) {
        let schema = builder.runtime_schema();
        match self {
            Self::Literal(value) => {
                function.instruction(&Instruction::I64Const(*value));
            }
            Self::Binding(index) => {
                let value = schema.reserve_f64_local(function);
                locals.values[*index].load_number(function);
                value.store(function);
                let integer =
                    emit_guarded_integer(value, EXACT_ACCUMULATION_LIMIT, builder, miss, function);
                integer.load(function);
                schema.release_i64_local(integer, function);
                schema.release_f64_local(value, function);
            }
            Self::Snapshot(index) => {
                locals.captured().load_number(*index, function);
                function.instruction(&Instruction::I64TruncSatF64S);
            }
            Self::Arithmetic(left, right, operation) => {
                let result = schema.reserve_i64_local(function);
                left.emit(locals, builder, miss, function);
                right.emit(locals, builder, miss, function);
                operation.emit(function);
                result.store(function);
                emit_absolute(result, function);
                function.instruction(&Instruction::I64Const(EXACT_ACCUMULATION_LIMIT));
                function.instruction(&Instruction::I64GtU);
                builder.emit_branch_if_to_target(miss, function);
                result.load(function);
                schema.release_i64_local(result, function);
            }
        }
    }
}

fn emit_absolute(value: I64Local, function: &mut Function) {
    function.instruction(&Instruction::I64Const(0));
    value.load(function);
    function.instruction(&Instruction::I64Sub);
    value.load(function);
    value.load(function);
    function.instruction(&Instruction::I64Const(0));
    function.instruction(&Instruction::I64LtS);
    function.instruction(&Instruction::Select);
}
