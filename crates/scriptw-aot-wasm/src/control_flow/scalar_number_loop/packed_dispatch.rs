//! Project closed singleton and typeof predicates over a small packed array.
use super::*;
use dense_array::{private_local, ReadKey, RegionInputSource};
use number_inputs::MaskedTrip;
use scriptw_ir::{EnvironmentIdentifierOperationIr, EnvironmentIdentifierResolutionStart};

pub(super) struct PackedDispatch {
    trip: MaskedTrip,
    alias: LocalBindingId,
    phase: RegionInputSource,
    array: ArrayReadLoop,
    mask: u32,
    predicates: Vec<i32>,
    undefined_binding: Option<(CapturedReads, usize)>,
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
        })
    }

    pub(super) fn alias(&self) -> LocalBindingId {
        self.alias
    }

    pub(super) fn is_receiver(&self, id: LocalBindingId) -> bool {
        id == self.alias || self.phase.is_local(id) || self.array.is_array(id)
    }

    pub(super) fn complete(
        &self,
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
        accepted.load(function);
        builder.open_frame(ControlFrameKind::If, function);
        let cursor = s.reserve_i32_local(function);
        cursor.set_constant(0, function);
        let value = s.reserve_value_local(function);
        value.set_undefined(function);
        let kind = s.reserve_i32_local(function);
        let shift = s.reserve_i64_local(function);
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
        })
    }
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
}

impl DispatchProjection<'_> {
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
        let s = builder.runtime_schema();
        for word in self.truth {
            s.release_i64_local(word, function);
        }
        s.release_i32_local(self.slot, function);
        s.release_i32_local(self.phase, function);
    }
}
