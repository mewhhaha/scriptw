//! Bindings the closed region reads but never writes.
//!
//! Only source code can assign a binding, and the sealed plan admits no
//! operation that runs source code (no call, property access, coercion or
//! environment operation besides these reads). A statically resolved
//! declarative cell or guarded global data property therefore holds one
//! value for the whole region. A failed snapshot gives the original loop
//! ownership of every read, ReferenceError and coercion.
use super::invariant_step::exact_literal;
use super::packed_dispatch::{emit_guarded_integer, EXACT_ACCUMULATION_LIMIT};
use super::*;
use crate::environments::environment_reference::EnvironmentIdentifierRead;
use crate::function_layout::SourceBodyOwner;
use crate::gc_types::{RuntimeSchema, ScalarValue, ValueLocals};
use scriptw_ir::{
    EnvironmentIdentifierOperationIr, EnvironmentIdentifierResolutionStart, ProvenBindingCellOrigin,
};

/// The fixture shape of global-bound-deep reads twenty captured names.
const MAX_CAPTURED: usize = 32;
const MAX_INVARIANT_TESTS: usize = 16;

#[derive(PartialEq, Eq)]
enum ReadSource {
    Cell { slot: u32, hops: u32 },
    Global(String),
}

struct CapturedRead {
    source: ReadSource,
    /// Some arithmetic or relational use requires a Number snapshot.
    number: bool,
}

/// A side-effect-free operand of an invariant `===`/`!==`.
#[derive(Clone, Copy, PartialEq)]
enum InvariantOperand {
    Captured(usize),
    Undefined,
    Null,
    Boolean(bool),
    Number(u64),
}

impl InvariantOperand {
    /// A literal's value; a captured operand is already in its snapshot.
    fn literal(self, function: &mut Function, schema: &RuntimeSchema) -> Option<ValueLocals> {
        let literal = match self {
            Self::Captured(_) => return None,
            Self::Undefined => ScalarValue::Undefined,
            Self::Null => ScalarValue::Null,
            Self::Boolean(value) => ScalarValue::Boolean(value),
            Self::Number(bits) => ScalarValue::NumberBits(bits as i64),
        };
        let value = schema.reserve_value_local(function);
        value.set_scalar(literal, function);
        Some(value)
    }
}

impl InvariantOperand {
    fn value<'v>(
        self,
        captured: &'v [ValueLocals],
        literal: Option<&'v ValueLocals>,
    ) -> &'v ValueLocals {
        match self {
            Self::Captured(index) => &captured[index],
            Self::Undefined | Self::Null | Self::Boolean(_) | Self::Number(_) => {
                literal.expect("a literal operand owns its value")
            }
        }
    }
}

/// IsStrictlyEqual of two invariant operands, evaluated once at entry.
#[derive(PartialEq)]
struct InvariantTest {
    left: InvariantOperand,
    right: InvariantOperand,
}

#[derive(Clone, Copy)]
pub(super) enum NumberSnapshot {
    Read(usize),
    Arithmetic(usize),
}

enum ArithmeticOperand {
    Number(u64),
    Snapshot(NumberSnapshot),
}

impl ArithmeticOperand {
    fn new(expression: &NumberExpression) -> Option<Self> {
        match expression {
            NumberExpression::Constant(bits) => Some(Self::Number(*bits)),
            NumberExpression::Captured(snapshot) => Some(Self::Snapshot(*snapshot)),
            _ => None,
        }
    }

    fn emit(&self, snapshots: &CapturedSnapshot, function: &mut Function) {
        match self {
            Self::Number(bits) => {
                function.instruction(&Instruction::F64Const(Ieee64::from(f64::from_bits(*bits))));
            }
            Self::Snapshot(snapshot) => snapshots.load_number(*snapshot, function),
        }
    }
}

struct InvariantArithmetic {
    op: NumberArithmetic,
    left: ArithmeticOperand,
    right: ArithmeticOperand,
}

/// Sealed by the loop proof; empty for a region without captured reads.
#[derive(Default)]
pub(super) struct CapturedReads {
    reads: Vec<CapturedRead>,
    tests: Vec<InvariantTest>,
    arithmetic: Vec<InvariantArithmetic>,
}

/// Classification of an identifier the region reads: a private Number
/// local stays with the binding proof, everything else needs a slot.
enum Atom {
    Read(ReadSource),
    Literal(InvariantOperand),
}

impl CapturedReads {
    /// Whether this body may snapshot captured cells at all. A body whose
    /// own records are visible to source direct eval keeps the generic path.
    pub(super) fn admitted(builder: &FunctionBuilder<'_>) -> bool {
        builder.direct_eval_execution_context_local().is_none() && !builder.has_eval_environment()
    }

    pub(super) fn is_empty(&self) -> bool {
        self.reads.is_empty()
    }

    pub(super) fn reads_globals(&self) -> bool {
        self.reads
            .iter()
            .any(|read| matches!(read.source, ReadSource::Global(_)))
    }

    /// The initial test itself reads the sole global even on a zero-trip
    /// loop. Its other operand has already passed the private Number guard.
    pub(super) fn sole_global_bound(&self, test: &NumberPredicate) -> bool {
        use NumberExpression::{Binding, Captured};
        use NumberSnapshot::Read;
        matches!(
            self.reads.as_slice(),
            [CapturedRead {
                source: ReadSource::Global(_),
                number: true
            }]
        ) && matches!(
            test,
            NumberPredicate::Compare(_, Binding(_), Captured(Read(0)))
                | NumberPredicate::Compare(_, Captured(Read(0)), Binding(_))
        )
    }

    fn atom(builder: &FunctionBuilder<'_>, value: &TypedExpr) -> Option<Atom> {
        Some(match &value.expr {
            ExprIr::Identifier(name) => {
                // `this` is not an environment cell of this compilation,
                // and private locals belong to the Number binding proof.
                if name == LEXICAL_THIS_NAME || builder.private_local_binding(name).is_some() {
                    return None;
                }
                // The original loop reads exactly this storage: an
                // Identifier carries an already resolved name and
                // `lookup_binding` wins over every global path.
                let BindingStorage::EnvSlot { slot, hops } = builder.lookup_binding(name)? else {
                    return None;
                };
                Atom::Read(ReadSource::Cell { slot, hops })
            }
            ExprIr::EnvironmentIdentifier(reference)
                if matches!(reference.operation, EnvironmentIdentifierOperationIr::Read) =>
            {
                match reference.resolution_start() {
                    EnvironmentIdentifierResolutionStart::GlobalEnvironment => {
                        Atom::Read(ReadSource::Global(reference.name.clone()))
                    }
                    EnvironmentIdentifierResolutionStart::Cell(proof)
                        if matches!(
                            builder
                                .planned_entry()
                                .and_then(|entry| entry.source_body_owner()),
                            Some(SourceBodyOwner::Program)
                        ) && matches!(
                            proof.origin(),
                            ProvenBindingCellOrigin::Captured { .. }
                        ) =>
                    {
                        // Use the ordinary read's authenticated storage, with
                        // its active scope's hop adjustment.
                        let BindingStorage::EnvSlot { slot, hops } =
                            builder.module_cell_storage(&proof, &reference.name).ok()?
                        else {
                            return None;
                        };
                        Atom::Read(ReadSource::Cell { slot, hops })
                    }
                    _ => return None,
                }
            }
            ExprIr::GlobalIdentifierRead { name } => Atom::Read(ReadSource::Global(name.clone())),
            ExprIr::Undefined => Atom::Literal(InvariantOperand::Undefined),
            ExprIr::Null => Atom::Literal(InvariantOperand::Null),
            ExprIr::Boolean(value) => Atom::Literal(InvariantOperand::Boolean(*value)),
            ExprIr::Number(bits) => Atom::Literal(InvariantOperand::Number(*bits)),
            _ => return None,
        })
    }

    fn intern(&mut self, source: ReadSource, number: bool) -> Option<usize> {
        if let Some(index) = self.reads.iter().position(|read| read.source == source) {
            self.reads[index].number |= number;
            return Some(index);
        }
        if self.reads.len() == MAX_CAPTURED {
            return None;
        }
        self.reads.push(CapturedRead { source, number });
        Some(self.reads.len() - 1)
    }

    /// A Number use of a captured identifier.
    pub(super) fn number(
        &mut self,
        builder: &FunctionBuilder<'_>,
        value: &TypedExpr,
    ) -> Option<NumberSnapshot> {
        let Atom::Read(source) = Self::atom(builder, value)? else {
            return None;
        };
        self.intern(source, true).map(NumberSnapshot::Read)
    }

    /// Evaluate only already invariant subtrees and keep the original binary64
    /// operation and grouping, including each intermediate rounding.
    pub(super) fn arithmetic(
        &mut self,
        op: NumberArithmetic,
        left: &NumberExpression,
        right: &NumberExpression,
    ) -> Option<NumberSnapshot> {
        let left = ArithmeticOperand::new(left)?;
        let right = ArithmeticOperand::new(right)?;
        if matches!(left, ArithmeticOperand::Number(_))
            && matches!(right, ArithmeticOperand::Number(_))
        {
            return None;
        }
        let index = self.arithmetic.len();
        self.arithmetic
            .push(InvariantArithmetic { op, left, right });
        Some(NumberSnapshot::Arithmetic(index))
    }

    /// `left === right` where both operands are invariant and at least one
    /// is a captured read. Returns the test's entry slot.
    pub(super) fn strict_test(
        &mut self,
        builder: &FunctionBuilder<'_>,
        left: &TypedExpr,
        right: &TypedExpr,
    ) -> Option<usize> {
        let left = Self::atom(builder, left)?;
        let right = Self::atom(builder, right)?;
        if matches!((&left, &right), (Atom::Literal(_), Atom::Literal(_))) {
            return None;
        }
        let mut operand = |atom: Atom| match atom {
            Atom::Read(source) => self.intern(source, false).map(InvariantOperand::Captured),
            Atom::Literal(literal) => Some(literal),
        };
        let test = InvariantTest {
            left: operand(left)?,
            right: operand(right)?,
        };
        if let Some(index) = self.tests.iter().position(|existing| existing == &test) {
            return Some(index);
        }
        if self.tests.len() == MAX_INVARIANT_TESTS {
            return None;
        }
        self.tests.push(test);
        Some(self.tests.len() - 1)
    }

    /// The Number snapshots that feed integer increments must come from
    /// exact Add/Sub trees. Every leaf and intermediate is checked at run
    /// time. Literal operands live in the tree rather than in a snapshot.
    pub(super) fn supports_integer_step(&self) -> bool {
        self.arithmetic.iter().all(|arithmetic| {
            matches!(arithmetic.op, NumberArithmetic::Add | NumberArithmetic::Sub)
                && [&arithmetic.left, &arithmetic.right]
                    .into_iter()
                    .all(|operand| match operand {
                        ArithmeticOperand::Number(bits) => exact_literal(*bits).is_some(),
                        ArithmeticOperand::Snapshot(_) => true,
                    })
        })
    }

    /// Reads each source once, only while the region's preceding checks
    /// succeed. A global is either in the initial comparison itself or
    /// reached only after the caller has admitted the first trip.
    pub(super) fn guard(
        &self,
        builder: &mut FunctionBuilder<'_>,
        accepted: I32Local,
        function: &mut Function,
    ) -> Result<CapturedSnapshot, EmitError> {
        let schema = builder.runtime_schema();
        let values: Vec<_> = self
            .reads
            .iter()
            .map(|_| schema.reserve_value_local(function))
            .collect();
        let mut numbers = Vec::with_capacity(self.reads.len());
        let miss = builder.open_frame(ControlFrameKind::Block, function);
        accepted.load(function);
        function.instruction(&Instruction::I32Eqz);
        builder.emit_branch_if_to_target(miss, function);
        let global = self.reads_globals().then(|| {
            let global = builder.emit_source_global_environment_to_local(function);
            let record = schema
                .reserve_gc_local(function)
                .initialize(global.load(schema, function).nullable(), function);
            global.clear(function);
            record
        });
        for (read, value) in self.reads.iter().zip(&values) {
            let found = match &read.source {
                ReadSource::Cell { slot, hops } => {
                    builder.read_env_slot_snapshot(*slot, *hops, value, function)
                }
                ReadSource::Global(name) => Some(
                    builder.emit_global_read_site_i32(
                        global
                            .as_ref()
                            .expect("a global read needs its environment"),
                        name,
                        EnvironmentIdentifierRead::Value,
                        value,
                        function,
                    )?,
                ),
            };
            if let Some(found) = found {
                accepted.load(function);
                found.load(function);
                function.instruction(&Instruction::I32And);
                accepted.store(function);
                schema.release_i32_local(found, function);
            }
            numbers.push(read.number.then(|| {
                accepted.load(function);
                value.tag().load(function);
                function.instruction(&Instruction::I32Const(WasmRuntimeValueTag::Number.tag()));
                function.instruction(&Instruction::I32Eq);
                function.instruction(&Instruction::I32And);
                accepted.store(function);
                let number = schema.reserve_f64_local(function);
                value.scalar().load(function);
                function.instruction(&Instruction::F64ReinterpretI64);
                number.store(function);
                number
            }));
            accepted.load(function);
            function.instruction(&Instruction::I32Eqz);
            builder.emit_branch_if_to_target(miss, function);
        }
        let mut snapshots = CapturedSnapshot {
            numbers,
            tests: Vec::with_capacity(self.tests.len()),
            arithmetic: Vec::with_capacity(self.arithmetic.len()),
        };
        for arithmetic in &self.arithmetic {
            arithmetic.left.emit(&snapshots, function);
            arithmetic.right.emit(&snapshots, function);
            arithmetic.op.emit(function);
            let result = schema.reserve_f64_local(function);
            result.store(function);
            snapshots.arithmetic.push(result);
        }
        for test in &self.tests {
            let left = test.left.literal(function, schema);
            let right = test.right.literal(function, schema);
            builder.emit_tagged_payload_equality_i32(
                test.left.value(&values, left.as_ref()),
                test.right.value(&values, right.as_ref()),
                function,
            )?;
            let result = schema.reserve_i32_local(function);
            result.store(function);
            snapshots.tests.push(result);
            for literal in [right, left].into_iter().flatten() {
                literal.clear(function);
            }
        }
        builder.pop_control(ControlFrameKind::Block);
        function.instruction(&Instruction::End);
        if let Some(global) = global {
            global.clear(function);
        }
        for value in values.into_iter().rev() {
            value.clear(function);
        }
        Ok(snapshots)
    }
}

/// The entry values both loop paths may read until release.
pub(super) struct CapturedSnapshot {
    numbers: Vec<Option<F64Local>>,
    tests: Vec<I32Local>,
    arithmetic: Vec<F64Local>,
}

impl CapturedSnapshot {
    pub(super) fn exact_step_guard(
        &self,
        builder: &FunctionBuilder<'_>,
        miss: ControlTarget,
        function: &mut Function,
    ) {
        let schema = builder.runtime_schema();
        for &value in self.numbers.iter().flatten().chain(&self.arithmetic) {
            let integer =
                emit_guarded_integer(value, EXACT_ACCUMULATION_LIMIT, builder, miss, function);
            schema.release_i64_local(integer, function);
        }
    }

    pub(super) fn load_number(&self, snapshot: NumberSnapshot, function: &mut Function) {
        let number = match snapshot {
            NumberSnapshot::Read(index) => {
                self.numbers[index].expect("a Number use admitted its snapshot")
            }
            NumberSnapshot::Arithmetic(index) => self.arithmetic[index],
        };
        number.load(function);
    }

    pub(super) fn load_test(&self, index: usize, function: &mut Function) {
        self.tests[index].load(function);
    }

    pub(super) fn release(self, builder: &FunctionBuilder<'_>, function: &mut Function) {
        let schema = builder.runtime_schema();
        for test in self.tests.into_iter().rev() {
            schema.release_i32_local(test, function);
        }
        for result in self.arithmetic.into_iter().rev() {
            schema.release_f64_local(result, function);
        }
        for number in self.numbers.into_iter().rev().flatten() {
            schema.release_f64_local(number, function);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::EXACT_ACCUMULATION_LIMIT;
    use scriptw_front::{parse, ParseOptions};
    use wasmparser::{Operator, Parser, Payload, Validator, WasmFeatures};

    fn closed_loop_additions(body: &wasmparser::FunctionBody<'_>) -> Option<usize> {
        let operators = crate::tests::emitted_operators(body);
        let mut frames = Vec::new();
        for (index, operator) in operators.iter().enumerate() {
            match operator {
                Operator::Loop { .. } => frames.push(Some(index)),
                Operator::Block { .. } | Operator::If { .. } | Operator::TryTable { .. } => {
                    frames.push(None);
                }
                Operator::End => {
                    if let Some(Some(start)) = frames.pop() {
                        let loop_body = &operators[start + 1..index];
                        let additions = loop_body
                            .iter()
                            .filter(|op| matches!(op, Operator::F64Add))
                            .count();
                        if additions > 0
                            && loop_body.iter().all(|op| {
                                !matches!(
                                    op,
                                    Operator::StructGet { .. }
                                        | Operator::StructGetU { .. }
                                        | Operator::StructGetS { .. }
                                        | Operator::StructSet { .. }
                                        | Operator::Call { .. }
                                        | Operator::CallRef { .. }
                                        | Operator::CallIndirect { .. }
                                        | Operator::ReturnCall { .. }
                                        | Operator::ReturnCallRef { .. }
                                )
                            })
                        {
                            return Some(additions);
                        }
                    }
                }
                _ => {}
            }
        }
        None
    }

    #[test]
    fn closed_module_loop_hoists_guarded_global_and_capture_identity() {
        let source = r#"
            export function make(left, right, a, b, c) {
                function closed() {
                    var sum = 0;
                    for (var i = 0; i < 64; i++) {
                        if (left === right) sum++;
                        if (left !== right) sum += 2;
                    }
                    return sum;
                }
                function globalRead(n) {
                    var sum = 0;
                    for (var i = 0; i < n; i++) {
                        sum += a + b + c;
                        if (externalValue === right) sum++;
                        if (externalValue !== left) sum += 2;
                    }
                    return sum;
                }
                function writesCapture() {
                    var sum = 0;
                    for (var i = 0; i < 64; i++) {
                        if (left === right) sum++;
                        left = sum;
                    }
                    return sum;
                }
                return [closed, globalRead, writesCapture];
            }
        "#;
        let module = parse(source, ParseOptions::module()).expect("module parses");
        let artifact = crate::emit(&scriptw_ir::lower(&module)).expect("module emits");
        Validator::new_with_features(WasmFeatures::all())
            .validate_all(&artifact.bytes)
            .expect("snapshot and fallback paths validate");
        let bodies = Parser::new(0)
            .parse_all(&artifact.bytes)
            .filter_map(|item| match item.expect("emitted module parses") {
                Payload::CodeSectionEntry(body) => Some(body),
                _ => None,
            });
        let bodies: Vec<_> = artifact.function_sizes.iter().zip(bodies).collect();
        for (name, expected) in [
            ("closed", Some(3)),
            ("globalRead", Some(4)),
            ("writesCapture", None),
        ] {
            let prefix = format!("js::{name}#");
            let mut matching = bodies
                .iter()
                .filter(|(size, _)| size.name.starts_with(&prefix));
            let (_, body) = matching.next().expect("named source body emitted");
            assert_eq!(closed_loop_additions(body), expected, "{name}");
            for (_, body) in matching {
                assert_eq!(closed_loop_additions(body), expected, "{name}");
            }
        }
    }

    #[test]
    fn invariant_integer_step_guards_each_number_and_keeps_ordered_fallback() {
        let source = r#"
            export function make(a, b, left, right) {
                function folded(seed) {
                    var sum = seed;
                    for (var i = 1; i < 4; i++) {
                        sum += a + b;
                        if (left === right) sum++;
                    }
                    return [sum, i];
                }
                function zero(seed) {
                    var sum = seed;
                    for (var i = 0; i < 0; i++) sum += a + b;
                    return [sum, i];
                }
                function dependent(seed) {
                    var sum = seed;
                    for (var i = 1; i < 4; i++) sum += a + sum;
                    return [sum, i];
                }
                return [folded, zero, dependent];
            }
        "#;
        let module = parse(source, ParseOptions::module()).expect("module parses");
        let artifact = crate::emit(&scriptw_ir::lower(&module)).expect("module emits");
        Validator::new_with_features(WasmFeatures::all())
            .validate_all(&artifact.bytes)
            .expect("integer guard and both fallback paths validate");
        let bodies = Parser::new(0)
            .parse_all(&artifact.bytes)
            .filter_map(|item| match item.expect("emitted module parses") {
                Payload::CodeSectionEntry(body) => Some(body),
                _ => None,
            });
        let bodies: Vec<_> = artifact.function_sizes.iter().zip(bodies).collect();
        for (name, admitted) in [("folded", true), ("zero", false), ("dependent", false)] {
            let prefix = format!("js::{name}#");
            let mut matching = bodies
                .iter()
                .filter(|(size, _)| size.name.starts_with(&prefix));
            let first = matching.next().expect("named source body emitted");
            for (_, body) in std::iter::once(first).chain(matching) {
                let ops = crate::tests::emitted_operators(body);
                let prefix_guard = ops.windows(4).position(|ops| {
                    matches!(
                        ops,
                        [
                            Operator::I64Const { value: 3 },
                            Operator::I64DivU,
                            Operator::I64GtU,
                            Operator::BrIf { .. },
                        ]
                    )
                });
                assert_eq!(prefix_guard.is_some(), admitted, "{name}");
                let Some(prefix_guard) = prefix_guard else {
                    continue;
                };
                let preflight = &ops[..prefix_guard];
                // The seed, both captured operands and their binary64 sum
                // each reject fractions (and NaN), negative zero and a
                // magnitude above the exact integer limit before any write.
                for guard_count in [
                    preflight
                        .windows(2)
                        .filter(|ops| {
                            matches!(ops, [
                        Operator::F64Const { value },
                        Operator::F64Le,
                    ] if value.bits() == (EXACT_ACCUMULATION_LIMIT as f64).to_bits())
                        })
                        .count(),
                    preflight
                        .windows(3)
                        .filter(|ops| {
                            matches!(
                                ops,
                                [
                                    Operator::F64ConvertI64S,
                                    Operator::LocalGet { .. },
                                    Operator::F64Eq,
                                ]
                            )
                        })
                        .count(),
                    preflight
                        .windows(3)
                        .filter(|ops| {
                            matches!(
                                ops,
                                [
                                    Operator::I64ReinterpretF64,
                                    Operator::I64Const { value: i64::MIN },
                                    Operator::I64Ne,
                                ]
                            )
                        })
                        .count(),
                ] {
                    assert!(guard_count >= 4, "{name} guards all four Number inputs");
                }
                assert!(ops[prefix_guard..].windows(2).any(|ops| matches!(
                    ops,
                    [Operator::I64Const { value: 3 }, Operator::I64Mul,]
                )));
                assert_eq!(
                    closed_loop_additions(body),
                    Some(3),
                    "ordered binary64 fallback"
                );
            }
        }
    }
}
