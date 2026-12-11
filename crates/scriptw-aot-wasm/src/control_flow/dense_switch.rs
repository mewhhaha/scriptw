use super::*;
use crate::code_sink::LabelDepth;
use crate::function_layout::SourceBodyOwner;

#[derive(Clone, Copy, PartialEq, Eq)]
enum CaseEntry {
    Clause(usize),
    Exit,
}

/// Consume the normalized i32 selector. Only a proven in-range selector
/// (an exhaustive masked switch) can omit the fallback. Compare destinations
/// after coalescing so holes, duplicate keys and fallthrough retain their
/// chosen targets.
pub(super) fn branch_on_index<T: Copy + Eq>(
    entries: &[T],
    label: impl Fn(T) -> LabelDepth,
    fallback: Option<LabelDepth>,
    schema: &RuntimeSchema,
    function: &mut Function,
) {
    let mut period = entries;
    // At least 16 table bytes must disappear to pay for a bounds check,
    // mask and local. Equal halves of a power-of-two table allow masking
    // off the high bit; repeat until every remaining bit is needed.
    if entries.len() >= 32 && entries.len().is_power_of_two() {
        while period.len() > 1 {
            let (low, high) = period.split_at(period.len() / 2);
            if low != high {
                break;
            }
            period = low;
        }
    }
    if period.len() < entries.len() {
        if let Some(miss) = fallback {
            // Guard before masking. Unsigned comparison also catches
            // values below the minimum, which wrapped during subtraction.
            let index = schema.reserve_i32_local(function);
            index.store(function);
            index.load(function);
            function.instruction(&Instruction::I32Const(entries.len() as i32));
            function.instruction(&Instruction::I32GeU);
            function.branch_if_to_label(miss);
            index.load(function);
            schema.release_i32_local(index, function);
        }
        if let [only] = period {
            function.instruction(&Instruction::Drop);
            function.branch_to_label(label(*only));
            return;
        }
        function.instruction(&Instruction::I32Const(period.len() as i32 - 1));
        function.instruction(&Instruction::I32And);
        if let [zero, one] = period {
            function.branch_if_to_label(label(*one));
            function.branch_to_label(label(*zero));
            return;
        }
    }
    let default = fallback.unwrap_or_else(|| label(period[0]));
    function.branch_table_to_labels(period.iter().copied().map(label), default);
}

/// Only effect-free integer literals may skip ordered CaseClause evaluation.
/// Entries preserve the first duplicate and the source position of default.
pub(super) struct DenseIntegerSwitch<'a> {
    bodies: Vec<&'a BlockIr>,
    minimum: i32,
    entries: Vec<CaseEntry>,
    fallback: CaseEntry,
}

impl<'a> DenseIntegerSwitch<'a> {
    pub(super) fn analyze(
        builder: &FunctionBuilder<'_>,
        cases: &'a [SwitchCaseIr],
    ) -> Option<Self> {
        if cases.len() > 4096
            || builder.statement_list_value_context.is_some()
            || builder.current_function_meta().is_some_and(|meta| {
                meta.protocol().execution_kind() != FunctionExecutionKind::Ordinary
            })
        {
            return None;
        }
        let mut keys = BTreeMap::new();
        let mut default = None;
        for (index, case) in cases.iter().enumerate() {
            let Some(condition) = &case.condition else {
                if default.replace(index).is_some() {
                    return None;
                }
                continue;
            };
            let value = match &condition.expr {
                ExprIr::Number(bits) => f64::from_bits(*bits),
                ExprIr::UnaryMinusNumeric { expr } => {
                    let ExprIr::Number(bits) = &expr.expr else {
                        return None;
                    };
                    -f64::from_bits(*bits)
                }
                _ => return None,
            };
            if !value.is_finite()
                || value.fract() != 0.0
                || value < f64::from(i32::MIN)
                || value > f64::from(i32::MAX)
            {
                return None;
            }
            keys.entry(value as i32).or_insert(index);
        }
        let (&minimum, _) = keys.first_key_value()?;
        let (&maximum, _) = keys.last_key_value()?;
        let span = usize::try_from(i64::from(maximum) - i64::from(minimum) + 1).ok()?;
        if keys.len() < 4 || span > 4096 || span > keys.len() * 2 {
            return None;
        }
        let coalesce = builder
            .planned_entry()
            .and_then(|entry| entry.source_body_owner())
            == Some(SourceBodyOwner::Program);
        let (bodies, body_indices) = plan_case_bodies(cases, coalesce);
        let entry = |index: usize| CaseEntry::Clause(body_indices[index]);
        let fallback = default.map(entry).unwrap_or(CaseEntry::Exit);
        let mut entries = vec![fallback; span];
        for (value, index) in keys {
            entries[(i64::from(value) - i64::from(minimum)) as usize] = entry(index);
        }
        Some(Self {
            bodies,
            minimum,
            entries,
            fallback,
        })
    }
}

fn plan_case_bodies(cases: &[SwitchCaseIr], coalesce: bool) -> (Vec<&BlockIr>, Vec<usize>) {
    let mut bodies = Vec::<&BlockIr>::with_capacity(cases.len());
    let mut body_indices = Vec::with_capacity(cases.len());
    let mut terminals = Vec::<usize>::new();
    let mut may_fall_through = false;
    for case in cases {
        let body = &case.body;
        let terminal = coalesce
            && body.lexical_environment.is_none()
            && matches!(
                &body.statements[..],
                [StatementIr::Return(_) | StatementIr::Throw(_)]
            );
        // Only a table edge may be redirected backward. A physical fallthrough
        // must still find this clause in source order. Every skipped body also
        // terminates, so skipping a run of duplicates preserves this invariant.
        let shared = if terminal && !may_fall_through {
            terminals
                .iter()
                .copied()
                .find(|&index| equivalent_terminal(bodies[index], body))
        } else {
            None
        };
        let index = shared.unwrap_or_else(|| {
            let index = bodies.len();
            bodies.push(body);
            // Bound structural comparisons for large switches with unrelated
            // return operands, which can individually contain large trees.
            if terminal && terminals.len() < 32 {
                terminals.push(index);
            }
            index
        });
        body_indices.push(index);
        may_fall_through = !terminal;
    }
    (bodies, body_indices)
}

fn equivalent_terminal(left: &BlockIr, right: &BlockIr) -> bool {
    if left == right {
        return true;
    }
    // The full IR comparison preserves source-owned identities and emission
    // facts. Relax only the private receiver name minted for a method call.
    let (left_value, right_value) = match (&left.statements[..], &right.statements[..]) {
        ([StatementIr::Return(left)], [StatementIr::Return(right)])
        | ([StatementIr::Throw(left)], [StatementIr::Throw(right)]) => (left, right),
        _ => return false,
    };
    left.result_kind == right.result_kind
        && same_value_facts(left_value, right_value)
        && MaterializedMethod::of(left_value)
            .zip(MaterializedMethod::of(right_value))
            .is_some_and(|(left, right)| left.equivalent(right))
}

#[derive(PartialEq, Eq)]
enum MethodKey<'a> {
    Property(&'a PropertyKeyIr),
    GetV(&'a TypedExpr),
}

struct MaterializedMethod<'a> {
    receiver: &'a TypedExpr,
    call: &'a TypedExpr,
    this_arg: &'a TypedExpr,
    callee: &'a TypedExpr,
    base: &'a TypedExpr,
    key: MethodKey<'a>,
    args: &'a [TypedExpr],
}

impl<'a> MaterializedMethod<'a> {
    fn of(value: &'a TypedExpr) -> Option<Self> {
        let ExprIr::MaterializeBinding {
            name,
            value: receiver,
            body: call,
        } = &value.expr
        else {
            return None;
        };
        let ExprIr::CallIndirect {
            direct_eval: None,
            callee,
            this_arg: Some(this_arg),
            args,
            static_regexp_compilation: None,
        } = &call.expr
        else {
            return None;
        };
        let (base, key) = match &callee.expr {
            ExprIr::PropertyRead { target, key } if literal_property_key(key) => {
                (target.as_ref(), MethodKey::Property(key))
            }
            ExprIr::SpecOperation {
                operation: SpecOperationIr::GetV,
                operands,
            } => {
                let [base, key] = operands.as_slice() else {
                    return None;
                };
                if !number_or_string_literal(key) {
                    return None;
                }
                (base, MethodKey::GetV(key))
            }
            _ => return None,
        };
        // No other operand may mention the receiver binding. The key is
        // a literal, and identifier arguments must name a different binding.
        let is_receiver = |operand: &TypedExpr| matches!(&operand.expr, ExprIr::Identifier(binding) if binding == name);
        if !is_receiver(base)
            || !is_receiver(this_arg)
            || !args.iter().all(|arg| {
                number_or_string_literal(arg)
                    || matches!(&arg.expr, ExprIr::Identifier(binding) if binding != name)
            })
        {
            return None;
        }
        Some(Self {
            receiver,
            call,
            this_arg,
            callee,
            base,
            key,
            args,
        })
    }

    fn equivalent(&self, other: Self) -> bool {
        self.receiver == other.receiver
            && self.key == other.key
            && self.args == other.args
            && same_value_facts(self.call, other.call)
            && same_value_facts(self.this_arg, other.this_arg)
            && same_value_facts(self.callee, other.callee)
            && same_value_facts(self.base, other.base)
    }
}

fn literal_property_key(key: &PropertyKeyIr) -> bool {
    match key {
        PropertyKeyIr::StaticString(_) | PropertyKeyIr::ArrayLength => true,
        PropertyKeyIr::StringExpr(expr) | PropertyKeyIr::ArrayIndex(expr) => {
            number_or_string_literal(expr)
        }
    }
}

fn number_or_string_literal(expr: &TypedExpr) -> bool {
    matches!(&expr.expr, ExprIr::Number(_) | ExprIr::String(_))
}

fn same_value_facts(left: &TypedExpr, right: &TypedExpr) -> bool {
    left.kind == right.kind
        && left.possible_kinds == right.possible_kinds
        && left.heap_shape == right.heap_shape
        && left.function_targets == right.function_targets
}

#[cfg(test)]
mod tests {
    use super::*;
    use scriptw_front::{parse, ParseOptions};
    use wasmparser::{Operator, Parser, Payload, Validator, WasmFeatures};

    #[test]
    fn terminal_body_sharing_keeps_fallthrough_and_abrupt_kinds() {
        let parsed = parse(
            "function dispatch(value) {
                switch (value) {
                    case 0: return 7;
                    case 1: value++;
                    case 2: return 7;
                    default: return 7;
                    case 3: throw 7;
                    case 4: return 8;
                    case 5: return 7;
                    case 6: return () => 1;
                    case 7: return () => 1;
                }
            }",
            ParseOptions::script(),
        )
        .unwrap();
        let lowered = scriptw_ir::lower(&parsed);
        let script = lowered.script.as_ref().unwrap();
        let dispatch = script
            .functions
            .iter()
            .find(|f| f.name == "dispatch")
            .unwrap();
        let [StatementIr::Switch { cases, .. }] = dispatch.body.statements.as_slice() else {
            panic!("expected the original dense switch");
        };
        let (bodies, indices) = plan_case_bodies(cases, true);
        assert_eq!(bodies.len(), 7);
        assert_eq!(indices, [0, 1, 2, 0, 3, 4, 0, 5, 6]);
        let (_, without_sharing) = plan_case_bodies(cases, false);
        assert_eq!(without_sharing, (0..cases.len()).collect::<Vec<_>>());
    }

    #[test]
    fn frame_sized_tables_share_materialized_method_calls() {
        for count in [32, 512] {
            let cases = (0..count)
                .map(|index| format!("case {index}: return steps[{}](row);", index & 1))
                .collect::<String>();
            let source = format!(
                "var steps;
                export function prepare(input) {{
                    var tick = input;
                    steps = [function (row) {{ return row.x + ++tick; }},
                             function (row) {{ return row.y + ++tick; }}];
                }}
                export function frame(index, row) {{
                    switch (index & {}) {{ {cases} }}
                }}",
                count - 1
            );
            let parsed = parse(&source, ParseOptions::module()).unwrap();
            let lowered = scriptw_ir::lower(&parsed);
            let artifact = crate::emit(&lowered).expect("frame source emits");
            let features = WasmFeatures::default()
                | WasmFeatures::THREADS
                | WasmFeatures::FUNCTION_REFERENCES
                | WasmFeatures::GC
                | WasmFeatures::EXCEPTIONS
                | WasmFeatures::COMPACT_IMPORTS;
            Validator::new_with_features(features)
                .validate_all(&artifact.bytes)
                .expect("coalesced table validates");
            let code =
                Parser::new(0)
                    .parse_all(&artifact.bytes)
                    .filter_map(|payload| match payload.expect("module parses") {
                        Payload::CodeSectionEntry(body) => Some(body),
                        _ => None,
                    });
            let mut found = false;
            for (summary, body) in artifact.function_sizes.iter().zip(code) {
                if !summary.name.starts_with("js::frame#") {
                    continue;
                }
                found = true;
                assert!(summary.body_bytes.bytes() < 16 * 1024);
                let ops = crate::tests::emitted_operators(&body);
                assert!(!ops.iter().any(|op| matches!(op, Operator::BrTable { .. })));
                assert!(
                    ops.windows(8).any(|window| matches!(
                        window,
                        [
                            Operator::I32Const { value },
                            Operator::I32GeU,
                            Operator::BrIf { relative_depth: miss },
                            Operator::LocalGet { .. },
                            Operator::I32Const { value: 1 },
                            Operator::I32And,
                            Operator::BrIf { relative_depth: odd },
                            Operator::Br { relative_depth: even },
                        ] if *value == count && odd != even && miss != even && miss != odd
                    )),
                    "guard the full range before selecting the two distinct methods"
                );
            }
            assert!(found, "the frame source body was inspected");
        }
    }
}

/// The evaluated switch value as the table dispatch reads it.
pub(super) enum DenseDiscriminant<'a> {
    Value(&'a ValueLocals),
    /// The bits of an int32-domain Number: always an exact integer, never
    /// -0, so the only remaining test is an unsigned value above 2^31-1,
    /// which no int32 case key equals.
    Int32(I32Local, crate::operations::Int32Signedness),
}

impl FunctionBuilder<'_> {
    pub(super) fn compile_dense_integer_switch(
        &mut self,
        dispatch: &DenseIntegerSwitch<'_>,
        discriminant: DenseDiscriminant<'_>,
        labels: &[String],
        function: &mut Function,
    ) -> Result<(), EmitError> {
        let schema = self.runtime_schema();
        let (index, owned_index) = match discriminant {
            DenseDiscriminant::Value(_) => {
                let index = schema.reserve_i32_local(function);
                (index, Some(index))
            }
            DenseDiscriminant::Int32(bits, _) => (bits, None),
        };
        self.emit_statement_result(function);
        let break_frame = self.open_frame(ControlFrameKind::Block, function);
        self.breakable_stack.push(break_frame);
        self.push_labels(labels, break_frame, None);
        // Exiting the innermost block enters the first source body; each next
        // block ends after its predecessor, so ordinary execution falls through.
        let mut entries = Vec::with_capacity(dispatch.bodies.len());
        for _ in &dispatch.bodies {
            entries.push(self.open_frame(ControlFrameKind::Block, function));
        }
        entries.reverse();
        let target = |entry| match entry {
            CaseEntry::Clause(index) => entries[index],
            CaseEntry::Exit => break_frame,
        };

        match discriminant {
            DenseDiscriminant::Value(discriminant) => {
                discriminant.scalar().load(function);
                function.instruction(&Instruction::F64ReinterpretI64);
                function.instruction(&Instruction::I32TruncSatF64S);
                index.store(function);
                discriminant.tag().load(function);
                function.instruction(&Instruction::I32Const(WasmRuntimeValueTag::Number.tag()));
                function.instruction(&Instruction::I32Eq);
                discriminant.scalar().load(function);
                function.instruction(&Instruction::F64ReinterpretI64);
                index.load(function);
                function.instruction(&Instruction::F64ConvertI32S);
                function.instruction(&Instruction::F64Eq);
                function.instruction(&Instruction::I32And);
            }
            DenseDiscriminant::Int32(_, crate::operations::Int32Signedness::Signed) => {
                function.instruction(&Instruction::I32Const(1));
            }
            DenseDiscriminant::Int32(_, crate::operations::Int32Signedness::Unsigned) => {
                index.load(function);
                function.instruction(&Instruction::I32Const(0));
                function.instruction(&Instruction::I32GeS);
            }
        }
        function.instruction(&Instruction::If(BlockType::Empty));
        index.load(function);
        function.instruction(&Instruction::I32Const(dispatch.minimum));
        function.instruction(&Instruction::I32Sub);
        let fallback = target(dispatch.fallback);
        branch_on_index(
            &dispatch.entries,
            |entry| target(entry).label,
            Some(fallback.label),
            schema,
            function,
        );
        function.instruction(&Instruction::End);
        // No conversion, getter, or user code is allowed on a failed guard.
        function.branch_to_label(fallback.label);

        for body in &dispatch.bodies {
            self.pop_control(ControlFrameKind::Block);
            function.instruction(&Instruction::End);
            self.compile_switch_case_body(body, function)?;
        }
        self.pop_labels(labels.len());
        self.breakable_stack.pop();
        self.pop_control(ControlFrameKind::Block);
        function.instruction(&Instruction::End);
        if let Some(index) = owned_index {
            schema.release_i32_local(index, function);
        }
        Ok(())
    }
}
