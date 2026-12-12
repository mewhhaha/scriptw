//! Bounded pure iterations share a backedge; exact residues may compose steps.
//! The original scalar loop remains the tail and owns every rejected boundary.
use super::*;
use std::num::NonZeroU32;

const UNROLL: u32 = 5;
const AFFINE_STEPS: u32 = 8;
const MAX_EXPANDED_NODES: usize = 256;
const EXACT_COUNTER_LIMIT: f64 = (MAX_SAFE_INTEGER - AFFINE_STEPS as i64) as f64;

#[derive(Clone, Copy)]
enum Direction {
    Up,
    Down,
}

enum Limit {
    Constant(u64),
    Binding(usize),
    Snapshot(NumberSnapshot),
}

impl Limit {
    fn new(expression: &NumberExpression, bindings: &[NumberBinding]) -> Option<Self> {
        match expression {
            NumberExpression::Constant(bits) => Some(Self::Constant(*bits)),
            NumberExpression::Binding(index) if !bindings[*index].written => {
                Some(Self::Binding(*index))
            }
            NumberExpression::Captured(snapshot) => Some(Self::Snapshot(*snapshot)),
            _ => None,
        }
    }

    fn emit(&self, locals: &LoopLocals<'_>, function: &mut Function) {
        match self {
            Self::Constant(bits) => {
                function.instruction(&Instruction::F64Const(Ieee64::from(f64::from_bits(*bits))));
            }
            Self::Binding(index) => locals.values[*index].load_number(function),
            Self::Snapshot(snapshot) => locals.captured().load_number(*snapshot, function),
        }
    }
}

/// Only this constructor may remove intermediate tests or recurrence steps.
pub(super) struct ChunkedLoop {
    counter: usize,
    direction: Direction,
    comparison: RelationalBinaryOp,
    limit: Limit,
    affine: Option<Affine32>,
}

impl ChunkedLoop {
    pub(super) fn new(plan: &ScalarNumberLoop) -> Option<Self> {
        if plan.invariant.is_some() {
            return None;
        }
        let (counter, direction) = counter_update(plan.update.as_ref()?)?;
        let NumberPredicate::Compare(op, left, right) = &plan.test else {
            return None;
        };
        let (comparison, limit) = if counter_test(left, counter) {
            (*op, Limit::new(right, &plan.bindings)?)
        } else if counter_test(right, counter) {
            let reversed = match op {
                RelationalBinaryOp::LessThan => RelationalBinaryOp::GreaterThan,
                RelationalBinaryOp::LessThanOrEqual => RelationalBinaryOp::GreaterThanOrEqual,
                RelationalBinaryOp::GreaterThan => RelationalBinaryOp::LessThan,
                RelationalBinaryOp::GreaterThanOrEqual => RelationalBinaryOp::LessThanOrEqual,
            };
            (reversed, Limit::new(left, &plan.bindings)?)
        } else {
            return None;
        };
        if !matches!(
            (direction, comparison),
            (
                Direction::Up,
                RelationalBinaryOp::LessThan | RelationalBinaryOp::LessThanOrEqual
            ) | (
                Direction::Down,
                RelationalBinaryOp::GreaterThan | RelationalBinaryOp::GreaterThanOrEqual
            )
        ) {
            return None;
        }
        let mut writes = vec![None; plan.bindings.len()];
        for expression in &plan.body {
            expression.collect_writes(&mut writes);
        }
        let body_nodes = plan.body.iter().try_fold(0_usize, |count, statement| {
            Some(count + node_count(statement.expression()?))
        })?;
        if writes[counter].is_some() || body_nodes * UNROLL as usize > MAX_EXPANDED_NODES {
            return None;
        }
        Some(Self {
            counter,
            direction,
            comparison,
            limit,
            affine: Affine32::new(plan, counter),
        })
    }

    fn counter(&self, locals: &LoopLocals<'_>) -> F64Local {
        let LoopLocal::Number(counter) = locals.values[self.counter] else {
            unreachable!("unit counter updates establish Number storage")
        };
        counter
    }

    fn advance(&self, count: u32, locals: &LoopLocals<'_>, function: &mut Function) {
        self.counter(locals).load(function);
        function.instruction(&Instruction::F64Const(Ieee64::from(count as f64)));
        function.instruction(&match self.direction {
            Direction::Up => Instruction::F64Add,
            Direction::Down => Instruction::F64Sub,
        });
        self.counter(locals).store(function);
    }

    pub(super) fn emit(
        &self,
        builder: &mut FunctionBuilder<'_>,
        plan: &ScalarNumberLoop,
        locals: &LoopLocals<'_>,
        value: Option<LoopLocal>,
        iterated: I32Local,
        function: &mut Function,
    ) {
        // Check once. Within these bounds every unit counter step and the
        // last-position lookahead are exact, including after an inclusive test.
        // Fractions, NaN, infinities and the 2^53 boundary keep the original tail.
        function.instruction(&Instruction::I32Const(1));
        for is_counter in [true, false] {
            for (bound, op) in [
                (-EXACT_COUNTER_LIMIT, Instruction::F64Ge),
                (EXACT_COUNTER_LIMIT, Instruction::F64Le),
            ] {
                if is_counter {
                    self.counter(locals).load(function);
                } else {
                    self.limit.emit(locals, function);
                }
                function.instruction(&Instruction::F64Const(Ieee64::from(bound)));
                function.instruction(&op);
                function.instruction(&Instruction::I32And);
            }
        }
        self.counter(locals).load(function);
        self.counter(locals).load(function);
        function.instruction(&Instruction::F64Trunc);
        function.instruction(&Instruction::F64Eq);
        function.instruction(&Instruction::I32And);
        builder.open_frame(ControlFrameKind::If, function);
        let done = builder.open_frame(ControlFrameKind::Block, function);
        let next = builder.open_frame(ControlFrameKind::Loop, function);
        let steps = if self.affine.is_some() {
            AFFINE_STEPS
        } else {
            UNROLL
        };
        self.counter(locals).load(function);
        function.instruction(&Instruction::F64Const(Ieee64::from((steps - 1) as f64)));
        function.instruction(&match self.direction {
            Direction::Up => Instruction::F64Add,
            Direction::Down => Instruction::F64Sub,
        });
        self.limit.emit(locals, function);
        function.instruction(&match self.comparison {
            RelationalBinaryOp::LessThan => Instruction::F64Lt,
            RelationalBinaryOp::LessThanOrEqual => Instruction::F64Le,
            RelationalBinaryOp::GreaterThan => Instruction::F64Gt,
            RelationalBinaryOp::GreaterThanOrEqual => Instruction::F64Ge,
        });
        function.instruction(&Instruction::I32Eqz);
        builder.emit_branch_if_to_target(done, function);
        if let Some(affine) = &self.affine {
            affine.emit(
                locals,
                value.expect("affine assignment has a body value"),
                function,
            );
            self.advance(steps, locals, function);
        } else {
            // Floating-point expressions remain in their original order and
            // round after each source operation. Only dead intermediate body
            // completions and the known unit update's discarded result vanish.
            for step in 0..steps {
                plan.emit_body(
                    builder,
                    locals,
                    (step + 1 == steps).then_some(value).flatten(),
                    function,
                );
                self.advance(1, locals, function);
            }
        }
        iterated.set_constant(1, function);
        builder.emit_branch_to_target(next, function);
        builder.pop_control(ControlFrameKind::Loop);
        function.instruction(&Instruction::End);
        builder.pop_control(ControlFrameKind::Block);
        function.instruction(&Instruction::End);
        builder.pop_control(ControlFrameKind::If);
        function.instruction(&Instruction::End);
    }
}

fn counter_update(expression: &NumberExpression) -> Option<(usize, Direction)> {
    match expression {
        NumberExpression::Update(index, op, _) => Some((
            *index,
            match op {
                NumericUpdateOp::Increment => Direction::Up,
                NumericUpdateOp::Decrement => Direction::Down,
            },
        )),
        NumberExpression::Compound(index, op, value) if one(value) => match op {
            NumberArithmetic::Add => Some((*index, Direction::Up)),
            NumberArithmetic::Sub => Some((*index, Direction::Down)),
            _ => None,
        },
        NumberExpression::Assign(index, value) => {
            let NumberExpression::Arithmetic(op, left, right) = value.as_ref() else {
                return None;
            };
            if !matches!(left.as_ref(), NumberExpression::Binding(id) if id == index) || !one(right)
            {
                return None;
            }
            match op {
                NumberArithmetic::Add => Some((*index, Direction::Up)),
                NumberArithmetic::Sub => Some((*index, Direction::Down)),
                _ => None,
            }
        }
        _ => None,
    }
}

pub(super) fn increasing_counter(expression: &NumberExpression) -> Option<usize> {
    let (counter, Direction::Up) = counter_update(expression)? else {
        return None;
    };
    Some(counter)
}

fn one(value: &NumberExpression) -> bool {
    matches!(value, NumberExpression::Constant(bits) if f64::from_bits(*bits) == 1.0)
}

fn counter_test(value: &NumberExpression, counter: usize) -> bool {
    match value {
        NumberExpression::Binding(index) => *index == counter,
        NumberExpression::Arithmetic(
            NumberArithmetic::Add | NumberArithmetic::Sub,
            left,
            right,
        ) if matches!(right.as_ref(), NumberExpression::Constant(bits) if f64::from_bits(*bits) == 0.0) =>
        {
            matches!(left.as_ref(), NumberExpression::Binding(index) if *index == counter)
        }
        _ => false,
    }
}

fn node_count(value: &NumberExpression) -> usize {
    1 + match value {
        NumberExpression::Constant(_)
        | NumberExpression::Call(_, _)
        | NumberExpression::CallSlot(_, _)
        | NumberExpression::Binding(_)
        | NumberExpression::Captured(_)
        | NumberExpression::ArrayLength
        | NumberExpression::ArrayElement
        | NumberExpression::MaskedInputIndex
        | NumberExpression::CompactPath(_)
        | NumberExpression::JoinedLength
        | NumberExpression::Update(_, _, _) => 0,
        NumberExpression::Negate(value)
        | NumberExpression::AssignCallSlot(_, value)
        | NumberExpression::SelectCall(value, _, _)
        | NumberExpression::Complement(value)
        | NumberExpression::Assign(_, value)
        | NumberExpression::Compound(_, _, value) => node_count(value),
        NumberExpression::Arithmetic(_, left, right)
        | NumberExpression::Bitwise(_, left, right)
        | NumberExpression::Imul(left, right)
        | NumberExpression::Comma(left, right) => node_count(left) + node_count(right),
    }
}

/// Only an exact positive trip count may bypass the existing iterations.
/// All Number/native entry guards remain outside it.
pub(super) struct WholeTripAffine32 {
    counter: usize,
    initial: u32,
    end: AffineEnd,
}

enum AffineEnd {
    Literal { limit: u32, composed: Affine32 },
    Runtime { limit: Limit, step: Affine32 },
}

impl WholeTripAffine32 {
    pub(super) fn new(
        builder: &FunctionBuilder<'_>,
        init: Option<&ForInitIr>,
        source_test: &TypedExpr,
        plan: &ScalarNumberLoop,
    ) -> Option<Self> {
        if plan.invariant.is_some() {
            return None;
        }
        let (counter, Direction::Up) = counter_update(plan.update.as_ref()?)? else {
            return None;
        };
        let Some(ForInitIr::Var(declarators)) = init else {
            return None;
        };
        let [declarator] = declarators.as_slice() else {
            return None;
        };
        let ExprIr::Number(initial_bits) = &declarator.init.as_ref()?.expr else {
            return None;
        };
        let initial = bounded_counter_literal(*initial_bits)?;
        let initial_binding = builder.private_local_binding(&declarator.name)?;
        let counter_binding = plan.bindings[counter].id;
        if initial_binding != counter_binding {
            return None;
        }
        // Inspect the original IR as well as the admitted Number tree: that
        // tree deliberately normalizes unary plus and other counter forms.
        let (left, right) = match &source_test.expr {
            ExprIr::CompareNumber {
                op: RelationalBinaryOp::LessThan,
                lhs,
                rhs,
            }
            | ExprIr::CompareValue {
                op: RelationalBinaryOp::LessThan,
                lhs,
                rhs,
            } => (lhs, rhs),
            _ => return None,
        };
        let ExprIr::Identifier(name) = &left.expr else {
            return None;
        };
        let NumberPredicate::Compare(
            RelationalBinaryOp::LessThan,
            NumberExpression::Binding(index),
            bound,
        ) = &plan.test
        else {
            return None;
        };
        if builder.private_local_binding(name)? != counter_binding || *index != counter {
            return None;
        }
        // This is the existing one-assignment/exact32 affine admission. It
        // rejects counter reads, nested observers and every additional write.
        let step = Affine32::one_step(plan, counter)?;
        if plan.bindings[step.binding].id == counter_binding {
            return None;
        }
        let end = match Limit::new(bound, &plan.bindings)? {
            Limit::Constant(bits) => {
                if !matches!(right.expr, ExprIr::Number(raw) if raw == bits) {
                    return None;
                }
                let limit = bounded_counter_literal(bits)?;
                let count = NonZeroU32::new(limit.checked_sub(initial)?)?;
                AffineEnd::Literal {
                    limit,
                    composed: step.repeated(count),
                }
            }
            limit => AffineEnd::Runtime { limit, step },
        };
        Some(Self {
            counter,
            initial,
            end,
        })
    }

    pub(super) fn emit_guarded(
        &self,
        builder: &mut FunctionBuilder<'_>,
        locals: &LoopLocals<'_>,
        value: LoopLocal,
        iterated: I32Local,
        done: ControlTarget,
        function: &mut Function,
    ) {
        let LoopLocal::Number(counter) = locals.values[self.counter] else {
            unreachable!("unit counter updates establish Number storage")
        };
        counter.load(function);
        function.instruction(&Instruction::I64ReinterpretF64);
        function.instruction(&Instruction::I64Const(
            f64::from(self.initial).to_bits() as i64
        ));
        function.instruction(&Instruction::I64Eq);
        let miss = builder.open_frame(ControlFrameKind::If, function);
        match &self.end {
            AffineEnd::Literal { limit, composed } => {
                composed.emit(locals, value, function);
                function.instruction(&Instruction::F64Const(Ieee64::from(f64::from(*limit))));
                counter.store(function);
            }
            AffineEnd::Runtime { limit, step } => {
                // Require a strictly larger uint32 endpoint. Every counter
                // increment up to it is exact, and subtraction cannot wrap.
                let schema = builder.runtime_schema();
                let remaining = schema.reserve_i32_local(function);
                limit.emit(locals, function);
                function.instruction(&Instruction::I32TruncSatF64U);
                remaining.store(function);
                remaining.load(function);
                function.instruction(&Instruction::F64ConvertI32U);
                limit.emit(locals, function);
                function.instruction(&Instruction::F64Ne);
                builder.emit_branch_if_to_target(miss, function);
                remaining.load(function);
                function.instruction(&Instruction::I32Const(self.initial as i32));
                function.instruction(&Instruction::I32LeU);
                builder.emit_branch_if_to_target(miss, function);
                limit.emit(locals, function);
                counter.store(function);
                remaining.load(function);
                function.instruction(&Instruction::I32Const(self.initial as i32));
                function.instruction(&Instruction::I32Sub);
                remaining.store(function);
                step.emit_repeated(remaining, builder, locals, value, function);
                schema.release_i32_local(remaining, function);
            }
        }
        iterated.set_constant(1, function);
        builder.emit_branch_to_target(done, function);
        builder.pop_control(ControlFrameKind::If);
        function.instruction(&Instruction::End);
    }
}

pub(super) fn bounded_counter_literal(bits: u64) -> Option<u32> {
    let value = f64::from_bits(bits);
    if !value.is_finite()
        || value < 0.0
        || value > i32::MAX as f64
        || value.trunc() != value
        || bits == (-0.0_f64).to_bits()
    {
        return None;
    }
    Some(value as u32)
}

struct Affine32 {
    binding: usize,
    multiplier: u32,
    addend: u32,
}

impl Affine32 {
    fn new(plan: &ScalarNumberLoop, counter: usize) -> Option<Self> {
        let step = Self::one_step(plan, counter)?;
        let (multiplier, addend) = (step.multiplier, step.addend);
        let (mut composed_multiplier, mut composed_addend) = (1_u32, 0_u32);
        for _ in 0..AFFINE_STEPS {
            composed_multiplier = multiplier.wrapping_mul(composed_multiplier);
            composed_addend = multiplier
                .wrapping_mul(composed_addend)
                .wrapping_add(addend);
        }
        Some(Self {
            binding: step.binding,
            multiplier: composed_multiplier,
            addend: composed_addend,
        })
    }

    fn one_step(plan: &ScalarNumberLoop, counter: usize) -> Option<Self> {
        let [NumberStatement::Expression(NumberExpression::Assign(binding, value))] =
            plan.body.as_slice()
        else {
            return None;
        };
        if *binding == counter
            || !matches!(
                plan.bindings[*binding].domain,
                NumberDomain::Signed32 | NumberDomain::Unsigned32
            )
        {
            return None;
        }
        let (multiplier, addend) = affine(value, *binding, &|v| v.binding_domain(&plan.bindings))?;
        Some(Self {
            binding: *binding,
            multiplier,
            addend,
        })
    }

    fn repeated(self, iterations: NonZeroU32) -> Self {
        let mut remaining = iterations.get();
        let mut result = (1_u32, 0_u32);
        let mut power = (self.multiplier, self.addend);
        // An inclusive i32::MAX bound can take 2^31 trips. Each step consumes one bit.
        // Both coefficients are computed from the old pairs before assignment.
        while remaining != 0 {
            if remaining & 1 != 0 {
                result = compose_affine(power, result);
            }
            power = compose_affine(power, power);
            remaining >>= 1;
        }
        Self {
            binding: self.binding,
            multiplier: result.0,
            addend: result.1,
        }
    }

    fn state(&self, locals: &LoopLocals<'_>) -> I32Local {
        let (LoopLocal::Signed32(state) | LoopLocal::Unsigned32(state)) =
            locals.values[self.binding]
        else {
            unreachable!("affine recurrence requires an exact32 local")
        };
        state
    }

    fn emit(&self, locals: &LoopLocals<'_>, value: LoopLocal, function: &mut Function) {
        let state = self.state(locals);
        state.load(function);
        function.instruction(&Instruction::I32Const(self.multiplier as i32));
        function.instruction(&Instruction::I32Mul);
        function.instruction(&Instruction::I32Const(self.addend as i32));
        function.instruction(&Instruction::I32Add);
        state.store(function);
        state.load(function);
        value.store(function);
    }

    /// Apply powers of the same affine map to the live state, modulo 2^32.
    /// Squaring x ↦ ax + b gives x ↦ a²x + (a + 1)b. Each iteration
    /// consumes one bit of the trip count, with no intermediate observers.
    fn emit_repeated(
        &self,
        remaining: I32Local,
        builder: &mut FunctionBuilder<'_>,
        locals: &LoopLocals<'_>,
        value: LoopLocal,
        function: &mut Function,
    ) {
        let schema = builder.runtime_schema();
        let state = self.state(locals);
        let a = schema.reserve_i32_local(function);
        let b = schema.reserve_i32_local(function);
        a.set_constant(self.multiplier as i32, function);
        b.set_constant(self.addend as i32, function);
        let next = builder.open_frame(ControlFrameKind::Loop, function);
        remaining.load(function);
        function.instruction(&Instruction::I32Const(1));
        function.instruction(&Instruction::I32And);
        builder.open_frame(ControlFrameKind::If, function);
        state.load(function);
        a.load(function);
        function.instruction(&Instruction::I32Mul);
        b.load(function);
        function.instruction(&Instruction::I32Add);
        state.store(function);
        builder.pop_control(ControlFrameKind::If);
        function.instruction(&Instruction::End);
        a.load(function);
        function.instruction(&Instruction::I32Const(1));
        function.instruction(&Instruction::I32Add);
        b.load(function);
        function.instruction(&Instruction::I32Mul);
        b.store(function);
        a.load(function);
        a.load(function);
        function.instruction(&Instruction::I32Mul);
        a.store(function);
        remaining.load(function);
        function.instruction(&Instruction::I32Const(1));
        function.instruction(&Instruction::I32ShrU);
        remaining.store(function);
        remaining.load(function);
        builder.emit_branch_if_to_target(next, function);
        builder.pop_control(ControlFrameKind::Loop);
        function.instruction(&Instruction::End);
        schema.release_i32_local(b, function);
        schema.release_i32_local(a, function);
        state.load(function);
        value.store(function);
    }
}

fn compose_affine((a, b): (u32, u32), (c, d): (u32, u32)) -> (u32, u32) {
    (a.wrapping_mul(c), a.wrapping_mul(d).wrapping_add(b))
}

/// A closed recurrence has no entry guard. Use only ranges established
/// by the operations themselves, even for the first iteration.
pub(super) fn closed_recurrence(
    value: &NumberExpression,
    binding: usize,
    seed: i64,
    trips: NonZeroU32,
) -> Option<i64> {
    let step = Recurrence::new(value, binding)?;
    let composed = Affine32 {
        binding,
        multiplier: step.multiplier,
        addend: step.addend,
    }
    .repeated(trips);
    let bits = composed
        .multiplier
        .wrapping_mul(seed as u32)
        .wrapping_add(composed.addend);
    Some(if step.signed {
        i64::from(bits as i32)
    } else {
        i64::from(bits)
    })
}

pub(super) struct Recurrence {
    multiplier: u32,
    addend: u32,
    signed: bool,
}

impl Recurrence {
    pub(super) fn new(value: &NumberExpression, binding: usize) -> Option<Self> {
        let (multiplier, addend) = affine(value, binding, &NumberExpression::intrinsic_domain)?;
        let signed = match value.intrinsic_domain() {
            NumberDomain::Signed32 => true,
            NumberDomain::Unsigned32 => false,
            _ => return None,
        };
        Some(Self {
            multiplier,
            addend,
            signed,
        })
    }

    // One branch per significant count bit. Here the seed and coefficients
    // are constant, so squaring needs no runtime temporaries or backedge.
    pub(super) fn emit(&self, f: &mut Function, seed: i64, max: u32, count: u32, state: u32) {
        use wasm_encoder::Instruction::*;
        let mut power = (self.multiplier, self.addend);
        f.instruction(&I64Const(seed)).instruction(&LocalSet(state));
        for bit in 0..max.ilog2() + 1 {
            f.instruction(&LocalGet(count))
                .instruction(&I32WrapI64)
                .instruction(&I32Const(1 << bit))
                .instruction(&I32And)
                .instruction(&If(wasm_encoder::BlockType::Empty))
                .instruction(&LocalGet(state))
                .instruction(&I32WrapI64)
                .instruction(&I32Const(power.0 as i32))
                .instruction(&I32Mul)
                .instruction(&I32Const(power.1 as i32))
                .instruction(&I32Add)
                .instruction(if self.signed {
                    &I64ExtendI32S
                } else {
                    &I64ExtendI32U
                })
                .instruction(&LocalSet(state))
                .instruction(&End);
            power = compose_affine(power, power);
        }
        f.instruction(&LocalGet(state));
    }
}

/// Return coefficients only where the existing residue emitter proves the
/// source Number operation exact. In particular ordinary floating multiply,
/// nested assignments and nonzero bit shifts cannot enter this algebra.
fn affine(
    value: &NumberExpression,
    binding: usize,
    domain: &impl Fn(&NumberExpression) -> NumberDomain,
) -> Option<(u32, u32)> {
    match value {
        NumberExpression::Binding(index) if *index == binding => Some((1, 0)),
        NumberExpression::Constant(bits) if value.intrinsic_domain() != NumberDomain::Number => {
            Some((0, f64::from_bits(*bits) as i64 as u32))
        }
        NumberExpression::Imul(left, right) => {
            let (a, b) = affine(left, binding, domain)?;
            let (c, d) = affine(right, binding, domain)?;
            if a == 0 {
                Some((c.wrapping_mul(b), d.wrapping_mul(b)))
            } else if c == 0 {
                Some((a.wrapping_mul(d), b.wrapping_mul(d)))
            } else {
                None
            }
        }
        NumberExpression::Arithmetic(op, left, right)
            if domain(value) == NumberDomain::SafeInteger =>
        {
            let (a, b) = affine(left, binding, domain)?;
            let (c, d) = affine(right, binding, domain)?;
            match op {
                NumberArithmetic::Add => Some((a.wrapping_add(c), b.wrapping_add(d))),
                NumberArithmetic::Sub => Some((a.wrapping_sub(c), b.wrapping_sub(d))),
                _ => None,
            }
        }
        NumberExpression::Bitwise(op, left, right)
            if matches!(right.as_ref(), NumberExpression::Constant(bits) if f64::from_bits(*bits) == 0.0)
                && matches!(
                    op,
                    BitwiseBinaryOp::Or
                        | BitwiseBinaryOp::Xor
                        | BitwiseBinaryOp::Shl
                        | BitwiseBinaryOp::Shr
                        | BitwiseBinaryOp::UShr
                ) =>
        {
            affine(left, binding, domain)
        }
        NumberExpression::Complement(inner) => {
            let (a, b) = affine(inner, binding, domain)?;
            Some((0_u32.wrapping_sub(a), !b))
        }
        _ => None,
    }
}
