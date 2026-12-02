//! Project closed singleton and typeof predicates over a small packed array.
use super::*;
use dense_array::{private_local, ReadKey, RegionInputSource};
use number_inputs::MaskedTrip;
use scriptw_ir::{EnvironmentIdentifierOperationIr, EnvironmentIdentifierResolutionStart};

pub(super) const EXACT_ACCUMULATION_LIMIT: i64 = 1_i64 << 52;

pub(super) struct PackedDispatch {
    trip: MaskedTrip,
    alias: LocalBindingId,
    phase: RegionInputSource,
    array: ArrayReadLoop,
    mask: u32,
    predicates: Vec<i32>,
    undefined_binding: Option<(CapturedReads, usize)>,
    integer_delta: Option<IntegerDelta>,
    observes_completion: bool,
}

impl PackedDispatch {
    pub(super) fn new(
        builder: &FunctionBuilder<'_>,
        init: Option<&ForInitIr>,
        test: &TypedExpr,
        update: Option<&TypedExpr>,
        body: &StatementIr,
    ) -> Option<Self> {
        if !CapturedReads::admitted(builder) {
            return None;
        }
        let trip = MaskedTrip::of(builder, init, test, update)?;
        let StatementIr::Block(block) = body else {
            return None;
        };
        if block.lexical_environment.is_some() {
            return None;
        }
        let StatementIr::Var(declarations) = block.statements.first()? else {
            return None;
        };
        let [declaration] = declarations.as_slice() else {
            return None;
        };
        let alias = builder.private_local_binding(&declaration.name)?;
        if alias == trip.counter
            || builder
                .local_binding(alias)
                .initialization_check()
                .is_some()
        {
            return None;
        }
        let read = PropertyReadView::of(declaration.init.as_ref()?)?;
        let ReadKey::Computed(key) = read.key else {
            return None;
        };
        let (mask, phase) = MaskedTrip::index(builder, key, trip.counter)?;
        let array = RegionInputSource::of(builder, read.target)?;
        if mask >= 64
            || trip.trips <= mask + 1
            || [alias, trip.counter]
                .iter()
                .any(|id| phase.is_local(*id) || array.is_local(*id))
        {
            return None;
        }
        let array = ArrayReadLoop::masked_values(array, trip.counter, trip.limit, mask);
        Some(Self {
            trip,
            alias,
            phase,
            array,
            mask,
            predicates: Vec::new(),
            undefined_binding: None,
            integer_delta: None,
            observes_completion: builder.observes_statement_completion_value(),
        })
    }

    pub(super) fn alias(&self) -> LocalBindingId {
        self.alias
    }

    pub(super) fn is_receiver(&self, id: LocalBindingId) -> bool {
        id == self.alias || self.phase.is_local(id) || self.array.is_array(id)
    }

    pub(super) fn complete(
        &mut self,
        bindings: &mut [NumberBinding],
        body: &[NumberStatement],
    ) -> Option<()> {
        if self.predicates.is_empty() {
            return None;
        }
        let induction = bindings
            .iter()
            .position(|binding| binding.id == self.trip.counter)?;
        let mut writes = vec![None; bindings.len()];
        for statement in body {
            statement.collect_writes(&mut writes);
        }
        if writes[induction].is_some() {
            return None;
        }
        // Literal start/limit and a single Increment prove the range through
        // exit. Body writes to the original alias, phase or array are declined
        // by the binding proof, so their entry observations stay valid.
        bindings[induction].domain = NumberDomain::Signed32;
        if !self.observes_completion {
            self.integer_delta = IntegerDelta::new(body, &self.predicates, self.trip.trips);
        }
        Some(())
    }

    pub(super) fn predicate(
        &mut self,
        builder: &FunctionBuilder<'_>,
        condition: &TypedExpr,
    ) -> Option<NumberPredicate> {
        let (left, right, strict, equal) = match &condition.expr {
            ExprIr::StrictEquality { op, lhs, rhs } => (
                lhs.as_ref(),
                rhs.as_ref(),
                true,
                *op == EqualityBinaryOp::StrictEqual,
            ),
            ExprIr::LooseEquality { op, lhs, rhs } => (
                lhs.as_ref(),
                rhs.as_ref(),
                false,
                *op == EqualityBinaryOp::LooseEqual,
            ),
            ExprIr::SpecOperation {
                operation,
                operands,
            } => {
                let strict = match operation {
                    SpecOperationIr::StrictEqualityComparison => true,
                    SpecOperationIr::IsLooselyEqual => false,
                    _ => return None,
                };
                let [left, right] = operands.as_slice() else {
                    return None;
                };
                (left, right, strict, true)
            }
            _ => return None,
        };
        let matches = |operand: &TypedExpr, literal: &TypedExpr| {
            if let ExprIr::TypeOf { expr } = &operand.expr {
                if private_local(builder, expr) != Some(self.alias) {
                    return None;
                }
                let ExprIr::String(spelling) = &literal.expr else {
                    return None;
                };
                return typeof_mask(spelling).map(|mask| (mask, false));
            }
            if private_local(builder, operand) != Some(self.alias) {
                return None;
            }
            let (singleton, guard_undefined) = match &literal.expr {
                ExprIr::Null => (WasmRuntimeValueTag::Null, false),
                ExprIr::Undefined => (WasmRuntimeValueTag::Undefined, false),
                ExprIr::Void { expr } if matches!(expr.expr, ExprIr::Number(_)) => {
                    (WasmRuntimeValueTag::Undefined, false)
                }
                ExprIr::EnvironmentIdentifier(reference)
                    if reference.name == "undefined"
                        && matches!(
                            reference.operation,
                            EnvironmentIdentifierOperationIr::Read
                        )
                        && matches!(
                            reference.resolution_start(),
                            EnvironmentIdentifierResolutionStart::GlobalEnvironment
                        ) =>
                {
                    (WasmRuntimeValueTag::Undefined, true)
                }
                ExprIr::GlobalIdentifierRead { name } if name == "undefined" => {
                    (WasmRuntimeValueTag::Undefined, true)
                }
                _ => return None,
            };
            // IsLooselyEqual against either singleton accepts null, undefined
            // and the host's [[IsHTMLDDA]] object, without coercion.
            let mask = if strict {
                tag_bit(singleton)
            } else {
                tag_bit(WasmRuntimeValueTag::Null)
                    | tag_bit(WasmRuntimeValueTag::Undefined)
                    | HTML_DDA
            };
            Some((mask, guard_undefined))
        };
        let ((mask, guard_undefined), literal) = matches(left, right)
            .map(|matched| (matched, right))
            .or_else(|| matches(right, left).map(|matched| (matched, left)))?;
        if guard_undefined && self.undefined_binding.is_none() {
            // Module lowering keeps this spelling as a global Reference.
            // Authenticate an effect-free read with the ordinary global
            // snapshot guard before treating the value as a singleton.
            let mut reads = CapturedReads::default();
            let test = reads.strict_test(builder, literal, &TypedExpr::undefined())?;
            self.undefined_binding = Some((reads, test));
        }
        let index = self
            .predicates
            .iter()
            .position(|existing| *existing == mask)
            .unwrap_or_else(|| {
                self.predicates.push(mask);
                self.predicates.len() - 1
            });
        Some(NumberPredicate::Dispatch(index, equal))
    }

    pub(super) fn guard<'a>(
        &'a self,
        builder: &mut FunctionBuilder<'_>,
        accepted: I32Local,
        function: &mut Function,
    ) -> Result<DispatchProjection<'a>, EmitError> {
        let s = builder.runtime_schema();
        let phase = MaskedTrip::guard_phase(
            self.trip.counter,
            self.trip.limit,
            &self.phase,
            builder,
            accepted,
            function,
        );
        let array = ArrayReadBorrow::new(&self.array, builder, accepted, function);
        if let Some((reads, index)) = &self.undefined_binding {
            let snapshot = reads.guard(builder, accepted, function)?;
            accepted.load(function);
            snapshot.load_test(*index, function);
            function.instruction(&Instruction::I32And);
            accepted.store(function);
            snapshot.release(builder, function);
        }
        let slot = s.reserve_i32_local(function);
        slot.set_constant(0, function);
        let truth = self
            .predicates
            .iter()
            .map(|_| {
                let word = s.reserve_i64_local(function);
                word.set_constant(0, function);
                word
            })
            .collect::<Vec<_>>();
        let deltas = self.integer_delta.as_ref().map(|_| {
            s.reserve_gc_local::<NumberBitsI64Array, Nullable>(function)
                .initialize_null(s, function)
        });
        let period_delta = (deltas.is_some() && self.cycles().0 != 0).then(|| {
            let total = s.reserve_i64_local(function);
            total.set_constant(0, function);
            total
        });
        accepted.load(function);
        builder.open_frame(ControlFrameKind::If, function);
        if let Some(deltas) = &deltas {
            slot.set_constant((self.mask + 1) as i32, function);
            deltas.replace(
                s.array_type::<NumberBitsI64Array>()
                    .filled(GcOperand::i64(0), slot, function)
                    .nullable(),
                function,
            );
            slot.set_constant(0, function);
        }
        let cursor = s.reserve_i32_local(function);
        cursor.set_constant(0, function);
        let value = s.reserve_value_local(function);
        value.set_undefined(function);
        let kind = s.reserve_i32_local(function);
        let shift = s.reserve_i64_local(function);
        let delta = deltas.as_ref().map(|_| s.reserve_i64_local(function));
        let repeat = builder.open_frame(ControlFrameKind::Loop, function);
        array.emit_value_at(cursor, &value, builder, function);
        emit_kind_bit(&value, builder, function);
        kind.store(function);
        cursor.load(function);
        function.instruction(&Instruction::I64ExtendI32U);
        shift.store(function);
        for (&mask, word) in self.predicates.iter().zip(&truth) {
            function.instruction(&Instruction::I32Const(mask));
            kind.load(function);
            function.instruction(&Instruction::I32And);
            function.instruction(&Instruction::I32Eqz);
            function.instruction(&Instruction::I32Eqz);
            function.instruction(&Instruction::I64ExtendI32U);
            shift.load(function);
            function.instruction(&Instruction::I64Shl);
            word.load(function);
            function.instruction(&Instruction::I64Or);
            word.store(function);
        }
        if let (Some(plan), Some(table), Some(delta)) = (&self.integer_delta, &deltas, delta) {
            plan.emit_delta(kind, function);
            delta.store(function);
            if let Some(total) = period_delta {
                total.load(function);
                delta.load(function);
                function.instruction(&Instruction::I64Add);
                total.store(function);
            }
            s.array_type::<NumberBitsI64Array>().write(
                table,
                cursor,
                GcOperand::i64_local(delta),
                s,
                function,
            );
        }
        cursor.load(function);
        function.instruction(&Instruction::I32Const(1));
        function.instruction(&Instruction::I32Add);
        cursor.store(function);
        cursor.load(function);
        function.instruction(&Instruction::I32Const(self.mask as i32));
        function.instruction(&Instruction::I32LeU);
        builder.emit_branch_if_to_target(repeat, function);
        builder.pop_control(ControlFrameKind::Loop);
        function.instruction(&Instruction::End);
        if let Some(delta) = delta {
            s.release_i64_local(delta, function);
        }
        s.release_i64_local(shift, function);
        s.release_i32_local(kind, function);
        value.clear(function);
        s.release_i32_local(cursor, function);
        builder.pop_control(ControlFrameKind::If);
        function.instruction(&Instruction::End);
        Ok(DispatchProjection {
            plan: self,
            array,
            phase,
            slot,
            truth,
            deltas,
            period_delta,
        })
    }

    fn cycles(&self) -> (u32, u32) {
        let period = self.mask + 1;
        if period.is_power_of_two() {
            (self.trip.trips / period, self.trip.trips % period)
        } else {
            (0, self.trip.trips)
        }
    }
}

/// One Number accumulator, with a constant integer change for each classified
/// kind. The absolute cost counts source additions before they are combined:
/// even a canceling prefix must stay exact in binary64.
struct IntegerDelta {
    accumulator: usize,
    max_initial: i64,
    default: i32,
    kind_masks: BTreeMap<i32, i32>,
}

impl IntegerDelta {
    fn new(body: &[NumberStatement], predicates: &[i32], trips: u32) -> Option<Self> {
        let mut accumulator = None;
        let (default, mut max_cost) = Self::sum(body, predicates, 0, &mut accumulator)?;
        let default = i32::try_from(default).ok()?;
        let mut kind_masks = BTreeMap::new();
        for bit in 0..32 {
            let kind = 1_i32 << bit;
            let (delta, cost) = Self::sum(body, predicates, kind, &mut accumulator)?;
            let delta = i32::try_from(delta).ok()?;
            max_cost = max_cost.max(cost);
            if delta != default {
                *kind_masks.entry(delta).or_insert(0) |= kind;
            }
        }
        let max_initial =
            EXACT_ACCUMULATION_LIMIT.checked_sub(max_cost.checked_mul(i64::from(trips))?)?;
        Some(Self {
            accumulator: accumulator?,
            max_initial: (max_initial >= 0).then_some(max_initial)?,
            default,
            kind_masks,
        })
    }

    fn sum(
        body: &[NumberStatement],
        predicates: &[i32],
        kind: i32,
        accumulator: &mut Option<usize>,
    ) -> Option<(i64, i64)> {
        body.iter()
            .try_fold((0_i64, 0_i64), |(sum, cost), statement| {
                let (delta, magnitude) = match statement {
                    NumberStatement::Expression(expression) => {
                        let (binding, delta) = Self::increment(expression)?;
                        if *accumulator.get_or_insert(binding) != binding {
                            return None;
                        }
                        (delta, delta.abs())
                    }
                    NumberStatement::If {
                        test,
                        consequent,
                        alternate,
                    } => {
                        let branch = if Self::test(test, predicates, kind)? {
                            consequent
                        } else {
                            alternate
                        };
                        Self::sum(branch, predicates, kind, accumulator)?
                    }
                    _ => return None,
                };
                Some((sum.checked_add(delta)?, cost.checked_add(magnitude)?))
            })
    }

    fn test(test: &NumberPredicate, predicates: &[i32], kind: i32) -> Option<bool> {
        match test {
            NumberPredicate::Dispatch(index, equal) => {
                Some((predicates[*index] & kind != 0) == *equal)
            }
            // Some loose inequalities reach the proof as a negated equality.
            NumberPredicate::Not(inner) => Self::test(inner, predicates, kind).map(|test| !test),
            _ => None,
        }
    }

    fn increment(expression: &NumberExpression) -> Option<(usize, i64)> {
        let (binding, op, rhs) = match expression {
            NumberExpression::Compound(binding, op, rhs) => (*binding, op, rhs),
            NumberExpression::Assign(binding, value) => {
                let NumberExpression::Arithmetic(op, lhs, rhs) = value.as_ref() else {
                    return None;
                };
                if !matches!(lhs.as_ref(), NumberExpression::Binding(lhs) if lhs == binding) {
                    return None;
                }
                (*binding, op, rhs)
            }
            NumberExpression::Update(binding, NumericUpdateOp::Increment, _) => {
                return Some((*binding, 1));
            }
            NumberExpression::Update(binding, NumericUpdateOp::Decrement, _) => {
                return Some((*binding, -1));
            }
            _ => return None,
        };
        let constant = match rhs.as_ref() {
            NumberExpression::Constant(bits) => f64::from_bits(*bits),
            NumberExpression::Negate(value) => {
                let NumberExpression::Constant(bits) = value.as_ref() else {
                    return None;
                };
                -f64::from_bits(*bits)
            }
            _ => return None,
        };
        if constant.to_bits() == (-0.0_f64).to_bits()
            || constant.abs() > EXACT_ACCUMULATION_LIMIT as f64
            || constant.trunc() != constant
        {
            return None;
        }
        Some((
            binding,
            match op {
                NumberArithmetic::Add => constant as i64,
                NumberArithmetic::Sub => -(constant as i64),
                _ => return None,
            },
        ))
    }

    fn emit_delta(&self, kind: I32Local, function: &mut Function) {
        for &delta in self.kind_masks.keys() {
            function.instruction(&Instruction::I64Const(i64::from(delta)));
        }
        function.instruction(&Instruction::I64Const(i64::from(self.default)));
        for &mask in self.kind_masks.values().rev() {
            kind.load(function);
            function.instruction(&Instruction::I32Const(mask));
            function.instruction(&Instruction::I32And);
            function.instruction(&Instruction::Select);
        }
    }
}

/// Checks a bounded binary64 operand before any source writes. Integer locals
/// cannot represent -0, and a saturated conversion alone would accept NaN
/// and truncated fractions.
pub(super) fn emit_guarded_integer(
    value: F64Local,
    max_abs: i64,
    builder: &FunctionBuilder<'_>,
    miss: ControlTarget,
    function: &mut Function,
) -> I64Local {
    let integer = builder.runtime_schema().reserve_i64_local(function);
    value.load(function);
    function.instruction(&Instruction::F64Abs);
    function.instruction(&Instruction::F64Const(Ieee64::from(max_abs as f64)));
    function.instruction(&Instruction::F64Le);
    value.load(function);
    function.instruction(&Instruction::I64TruncSatF64S);
    integer.store(function);
    integer.load(function);
    function.instruction(&Instruction::F64ConvertI64S);
    value.load(function);
    function.instruction(&Instruction::F64Eq);
    function.instruction(&Instruction::I32And);
    value.load(function);
    function.instruction(&Instruction::I64ReinterpretF64);
    function.instruction(&Instruction::I64Const(i64::MIN));
    function.instruction(&Instruction::I64Ne);
    function.instruction(&Instruction::I32And);
    function.instruction(&Instruction::I32Eqz);
    builder.emit_branch_if_to_target(miss, function);
    integer
}

// This separate class represents the host [[IsHTMLDDA]] object. It has
// typeof "undefined" and loose nullish equality, but fails strict equality
// with either singleton.
const HTML_DDA: i32 = i32::MIN;

const fn tag_bit(tag: WasmRuntimeValueTag) -> i32 {
    1 << tag.tag()
}

fn typeof_mask(spelling: &str) -> Option<i32> {
    use WasmRuntimeValueTag::*;
    Some(match spelling {
        "undefined" => tag_bit(Undefined) | HTML_DDA,
        "boolean" => tag_bit(Boolean),
        "number" => tag_bit(Number),
        "bigint" => tag_bit(BigInt),
        "string" => tag_bit(String),
        "symbol" => tag_bit(Symbol),
        "function" => tag_bit(Function),
        "object" => tag_bit(Null) | tag_bit(Object) | tag_bit(Array) | tag_bit(Arguments),
        _ => return None,
    })
}

fn emit_kind_bit(value: &ValueLocals, builder: &FunctionBuilder<'_>, function: &mut Function) {
    // The Object tag may represent a callable Proxy. Its [[Call]] bit is
    // fixed at creation and survives revocation. No trap or target is read.
    value.tag().load(function);
    function.instruction(&Instruction::I32Const(WasmRuntimeValueTag::Object.tag()));
    function.instruction(&Instruction::I32Eq);
    function.instruction(&Instruction::If(BlockType::Result(ValType::I32)));
    function.instruction(&Instruction::I32Const(tag_bit(
        WasmRuntimeValueTag::Function,
    )));
    function.instruction(&Instruction::I32Const(tag_bit(WasmRuntimeValueTag::Object)));
    builder.emit_object_tag_proxy_call_capability_i32(value, function);
    function.instruction(&Instruction::Select);
    function.instruction(&Instruction::Else);
    value.tag().load(function);
    function.instruction(&Instruction::I32Const(WasmRuntimeValueTag::Function.tag()));
    function.instruction(&Instruction::I32Eq);
    function.instruction(&Instruction::If(BlockType::Result(ValType::I32)));
    function.instruction(&Instruction::I32Const(HTML_DDA));
    function.instruction(&Instruction::I32Const(tag_bit(
        WasmRuntimeValueTag::Function,
    )));
    builder.emit_function_tag_is_htmldda_i32(value, function);
    function.instruction(&Instruction::Select);
    function.instruction(&Instruction::Else);
    function.instruction(&Instruction::I32Const(1));
    value.tag().load(function);
    function.instruction(&Instruction::I32Shl);
    function.instruction(&Instruction::End);
    function.instruction(&Instruction::End);
}

pub(super) struct DispatchProjection<'a> {
    plan: &'a PackedDispatch,
    array: ArrayReadBorrow<'a>,
    phase: I32Local,
    slot: I32Local,
    truth: Vec<I64Local>,
    deltas: Option<GcLocal<NumberBitsI64Array, Nullable>>,
    period_delta: Option<I64Local>,
}

impl DispatchProjection<'_> {
    pub(super) fn has_integer_delta(&self) -> bool {
        self.deltas.is_some()
    }

    pub(super) fn emit_integer_delta(
        &self,
        builder: &mut FunctionBuilder<'_>,
        locals: &LoopLocals<'_>,
        done: ControlTarget,
        function: &mut Function,
    ) {
        let (Some(plan), Some(deltas)) = (&self.plan.integer_delta, &self.deltas) else {
            return;
        };
        let LoopLocal::Number(sum) = locals.values[plan.accumulator] else {
            unreachable!("linear accumulation has a Number fallback");
        };
        let schema = builder.runtime_schema();
        let miss = builder.open_frame(ControlFrameKind::Block, function);
        let accumulator = emit_guarded_integer(sum, plan.max_initial, builder, miss, function);
        let (periods, tail) = self.plan.cycles();
        if let Some(period_delta) = self.period_delta {
            // Every full low-bit period visits the same slots. The ordered
            // prefix bound already proves these reordered additions exact.
            accumulator.load(function);
            period_delta.load(function);
            function.instruction(&Instruction::I64Const(i64::from(periods)));
            function.instruction(&Instruction::I64Mul);
            function.instruction(&Instruction::I64Add);
            accumulator.store(function);
        }
        let counter = MaskedTrip::counter(self.plan.trip.counter, locals);
        if tail != 0 {
            self.emit_integer_tail(tail, deltas, accumulator, counter, builder, function);
        }
        function.instruction(&Instruction::I32Const((self.plan.trip.limit - 1) as i32));
        self.phase.load(function);
        function.instruction(&Instruction::I32Add);
        function.instruction(&Instruction::I32Const(self.plan.mask as i32));
        function.instruction(&Instruction::I32And);
        self.slot.store(function);
        counter.set_constant(self.plan.trip.limit as i32, function);
        accumulator.load(function);
        function.instruction(&Instruction::F64ConvertI64S);
        sum.store(function);
        builder.emit_branch_to_target(done, function);
        builder.pop_control(ControlFrameKind::Block);
        function.instruction(&Instruction::End);
        schema.release_i64_local(accumulator, function);
    }

    fn emit_integer_tail(
        &self,
        tail: u32,
        deltas: &GcLocal<NumberBitsI64Array, Nullable>,
        accumulator: I64Local,
        counter: I32Local,
        builder: &mut FunctionBuilder<'_>,
        function: &mut Function,
    ) {
        let schema = builder.runtime_schema();
        let cursor = schema.reserve_i32_local(function);
        let end = schema.reserve_i32_local(function);
        // Adding the phase once and comparing a wrapped endpoint avoids a
        // second live induction in the hot loop. The original Number sum of
        // phase and counter is exact throughout; the mask consumes its i32 bits.
        counter.load(function);
        self.phase.load(function);
        function.instruction(&Instruction::I32Add);
        cursor.store(function);
        cursor.load(function);
        function.instruction(&Instruction::I32Const(tail as i32));
        function.instruction(&Instruction::I32Add);
        end.store(function);
        let next = builder.open_frame(ControlFrameKind::Loop, function);
        cursor.load(function);
        function.instruction(&Instruction::I32Const(self.plan.mask as i32));
        function.instruction(&Instruction::I32And);
        self.slot.store(function);
        accumulator.load(function);
        schema
            .array_type::<NumberBitsI64Array>()
            .read(deltas, self.slot, schema, function);
        function.instruction(&Instruction::I64Add);
        accumulator.store(function);
        cursor.load(function);
        function.instruction(&Instruction::I32Const(1));
        function.instruction(&Instruction::I32Add);
        cursor.store(function);
        cursor.load(function);
        end.load(function);
        function.instruction(&Instruction::I32Ne);
        builder.emit_branch_if_to_target(next, function);
        builder.pop_control(ControlFrameKind::Loop);
        function.instruction(&Instruction::End);
        schema.release_i32_local(end, function);
        schema.release_i32_local(cursor, function);
    }

    pub(super) fn emit_test(&self, locals: &LoopLocals<'_>, function: &mut Function) {
        MaskedTrip::emit_test(
            self.plan.trip.counter,
            self.plan.trip.limit,
            locals,
            function,
        );
    }

    pub(super) fn advance(&self, locals: &LoopLocals<'_>, function: &mut Function) {
        MaskedTrip::advance(self.plan.trip.counter, locals, function);
    }

    pub(super) fn prepare_iteration(&self, locals: &LoopLocals<'_>, function: &mut Function) {
        MaskedTrip::counter(self.plan.trip.counter, locals).load(function);
        self.phase.load(function);
        function.instruction(&Instruction::I32Add);
        function.instruction(&Instruction::I32Const(self.plan.mask as i32));
        function.instruction(&Instruction::I32And);
        self.slot.store(function);
    }

    pub(super) fn emit_predicate(&self, index: usize, equal: bool, function: &mut Function) {
        self.truth[index].load(function);
        self.slot.load(function);
        function.instruction(&Instruction::I64ExtendI32U);
        function.instruction(&Instruction::I64ShrU);
        function.instruction(&Instruction::I32WrapI64);
        function.instruction(&Instruction::I32Const(1));
        function.instruction(&Instruction::I32And);
        if !equal {
            function.instruction(&Instruction::I32Eqz);
        }
    }

    pub(super) fn publish(
        &self,
        iterated: I32Local,
        builder: &mut FunctionBuilder<'_>,
        function: &mut Function,
    ) {
        // The alias can escape after exit. Its last value still resides in
        // the immutable-for-this-region own data slot that we classified.
        iterated.load(function);
        builder.open_frame(ControlFrameKind::If, function);
        let output = builder.runtime_schema().reserve_value_local(function);
        self.array
            .emit_value_at(self.slot, &output, builder, function);
        builder
            .local_binding(self.plan.alias)
            .value()
            .copy_from(&output, function);
        output.clear(function);
        builder.pop_control(ControlFrameKind::If);
        function.instruction(&Instruction::End);
    }

    pub(super) fn release(self, builder: &FunctionBuilder<'_>, function: &mut Function) {
        self.array.release(builder, function);
        if let Some(deltas) = self.deltas {
            deltas.clear(function);
        }
        let s = builder.runtime_schema();
        if let Some(period_delta) = self.period_delta {
            s.release_i64_local(period_delta, function);
        }
        for word in self.truth {
            s.release_i64_local(word, function);
        }
        s.release_i32_local(self.slot, function);
        s.release_i32_local(self.phase, function);
    }
}
