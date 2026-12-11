//! Terminal integer switches share their return expressions inside a capture.
use super::*;
use scriptw_ir::{FunctionTargetKnowledge, SwitchCaseIr};

const MAX_CASES: usize = 1024;
const MAX_UNIQUE_ARMS: usize = 16;

pub(super) struct IndexedMethod<'a> {
    pub(super) index: u32,
    pub(super) args: &'a [TypedExpr],
    pub(super) targets: &'a FunctionTargetKnowledge,
}

impl<'a> IndexedMethod<'a> {
    pub(super) fn of(callee: &'a TypedExpr, args: &'a [TypedExpr]) -> Option<(&'a str, Self)> {
        let read = forwarding_read(callee)?;
        let ExprIr::Identifier(target) = &read.target.expr else {
            return None;
        };
        let index = match read.key {
            ReadKey::StaticString(key) => canonical_index(key),
            ReadKey::Computed(key) => match &key.expr {
                ExprIr::Number(bits) => super::super::chunked::bounded_counter_literal(*bits),
                ExprIr::String(key) => canonical_index(key),
                _ => None,
            },
            ReadKey::Length => None,
        }?;
        Some((
            target,
            Self {
                index,
                args,
                targets: &callee.function_targets,
            },
        ))
    }

    fn materialized(value: &'a TypedExpr) -> Option<(&'a TypedExpr, Self)> {
        let ExprIr::MaterializeBinding {
            name,
            value: receiver,
            body,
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
        } = &body.expr
        else {
            return None;
        };
        let (target, method) = Self::of(callee, args)?;
        if target != name
            || !matches!(&this_arg.expr, ExprIr::Identifier(receiver) if receiver == name)
            || !args.iter().all(|arg| {
                matches!(&arg.expr, ExprIr::Number(_))
                    || matches!(&arg.expr, ExprIr::Identifier(arg) if arg != name)
            })
        {
            return None;
        }
        Some((receiver, method))
    }
}

fn canonical_index(key: &str) -> Option<u32> {
    let index = key.parse::<u32>().ok()?;
    (index < u32::MAX && index.to_string() == key).then_some(index)
}

fn same_return(left: &TypedExpr, right: &TypedExpr) -> bool {
    if left == right {
        return true;
    }
    // The independently synthesized receiver temporary is private to the
    // expression. The scalar compiler uses the binding, exact index, actual
    // arguments, and source candidates below, all of which must match.
    IndexedMethod::materialized(left)
        .zip(IndexedMethod::materialized(right))
        .is_some_and(|((left, a), (right, b))| {
            left == right && a.index == b.index && a.args == b.args && a.targets == b.targets
        })
}

#[derive(Debug)]
pub(super) struct DenseReturnSwitch {
    representatives: Vec<usize>,
    destinations: Vec<usize>,
    default: Option<usize>,
}

impl DenseReturnSwitch {
    pub(super) fn analyze(statement: &StatementIr) -> Option<Self> {
        let StatementIr::Switch {
            discriminant,
            lexical_environment: None,
            lexical_declarations,
            cases,
        } = statement
        else {
            return None;
        };
        if !lexical_declarations.is_empty()
            || cases.len() > MAX_CASES + 1
            || !pure_argument(discriminant)
        {
            return None;
        }
        let count = cases.iter().filter(|case| case.condition.is_some()).count();
        if !(1..=MAX_CASES).contains(&count) {
            return None;
        }
        let mut destinations = vec![None; count];
        let mut default = None;
        let mut representatives: Vec<usize> = Vec::new();
        for (index, case) in cases.iter().enumerate() {
            let result = return_value(case)?;
            let destination = if let Some(condition) = &case.condition {
                let ExprIr::Number(bits) = condition.expr else {
                    return None;
                };
                let key = super::super::chunked::bounded_counter_literal(bits)? as usize;
                destinations.get_mut(key)?
            } else {
                &mut default
            };
            if destination.is_some() {
                return None;
            }
            let representative = representatives.iter().position(|&previous| {
                same_return(return_value(&cases[previous]).expect("checked arm"), result)
            });
            let representative = match representative {
                Some(representative) => representative,
                None if representatives.len() < MAX_UNIQUE_ARMS => {
                    representatives.push(index);
                    representatives.len() - 1
                }
                None => return None,
            };
            *destination = Some(representative);
        }
        let destinations = destinations.into_iter().collect::<Option<Vec<_>>>()?;
        if default.is_none() {
            // Without a default, the source may normally return undefined.
            // Only a mask whose entire numeric range is covered rules this out.
            let mask = index_mask(discriminant)?;
            if mask as usize >= count {
                return None;
            }
        }
        Some(Self {
            representatives,
            destinations,
            default,
        })
    }

    pub(super) fn representatives<'a>(
        &'a self,
        cases: &'a [SwitchCaseIr],
    ) -> impl Iterator<Item = &'a TypedExpr> {
        self.representatives
            .iter()
            .map(|&index| return_value(&cases[index]).expect("checked arm"))
    }
}

fn return_value(case: &SwitchCaseIr) -> Option<&TypedExpr> {
    match case.body.statements.as_slice() {
        [StatementIr::Return(value)] if case.body.lexical_environment.is_none() => Some(value),
        _ => None,
    }
}

pub(super) fn index_mask(discriminant: &TypedExpr) -> Option<u32> {
    let ExprIr::BitwiseNumeric {
        op: BitwiseBinaryOp::And,
        rhs,
        ..
    } = &discriminant.expr
    else {
        return None;
    };
    let ExprIr::Number(bits) = rhs.expr else {
        return None;
    };
    super::super::chunked::bounded_counter_literal(bits)
}

pub(super) enum SourceResult {
    Expression(NumberExpression),
    Switch(CapturedSwitch),
}

pub(super) struct CapturedSwitch {
    discriminant: NumberExpression,
    arms: Vec<NumberExpression>,
    destinations: Vec<usize>,
    default: Option<usize>,
}

impl SourceCompiler<'_, '_, '_> {
    pub(super) fn compile_switch(
        &mut self,
        switch: &DenseReturnSwitch,
        discriminant: &TypedExpr,
        cases: &[SwitchCaseIr],
    ) -> Option<CapturedSwitch> {
        let discriminant = self.expression(discriminant)?;
        let before = self.domains.clone();
        self.in_branch = true;
        let mut arms = Vec::new();
        for result in switch.representatives(cases) {
            self.domains.clone_from(&before);
            arms.push(self.expression(result)?);
        }
        Some(CapturedSwitch {
            discriminant,
            arms,
            destinations: switch.destinations.clone(),
            default: switch.default,
        })
    }
}

impl SourceResult {
    pub(super) fn intrinsic_domain(&self) -> NumberDomain {
        match self {
            Self::Expression(expression) => expression.intrinsic_domain(),
            Self::Switch(switch) => switch
                .arms
                .iter()
                .map(NumberExpression::intrinsic_domain)
                .reduce(NumberDomain::join)
                .expect("an admitted switch has a return"),
        }
    }

    pub(super) fn visit_mut(&mut self, visit: &mut dyn FnMut(&mut NumberExpression)) {
        match self {
            Self::Expression(expression) => expression.visit_mut(visit),
            Self::Switch(switch) => {
                switch.discriminant.visit_mut(visit);
                for arm in &mut switch.arms {
                    arm.visit_mut(visit);
                }
            }
        }
    }

    pub(super) fn emit(
        &self,
        representation: CallResultRepresentation,
        builder: &mut FunctionBuilder<'_>,
        locals: &LoopLocals<'_>,
        function: &mut Function,
    ) {
        match self {
            Self::Expression(expression) => {
                representation.emit_expression(expression, builder, locals, function)
            }
            Self::Switch(switch) => switch.emit(representation, builder, locals, function),
        }
    }
}

impl CapturedSwitch {
    fn emit(
        &self,
        representation: CallResultRepresentation,
        builder: &mut FunctionBuilder<'_>,
        locals: &LoopLocals<'_>,
        function: &mut Function,
    ) {
        let schema = builder.runtime_schema();
        let result = representation.reserve(schema, function);
        let done = builder.open_frame(ControlFrameKind::Block, function);
        let entries: Vec<_> = (0..self.arms.len())
            .map(|_| builder.open_frame(ControlFrameKind::Block, function))
            .collect();
        let entry = |arm: usize| entries[entries.len() - arm - 1].label;
        let fallback = self.default.map(entry);
        if matches!(
            self.discriminant.domain(locals),
            NumberDomain::Signed32 | NumberDomain::Unsigned32
        ) {
            self.discriminant.emit_uint32(builder, locals, function);
        } else {
            // A table key must strictly equal the discriminant. Truncation
            // alone would misroute fractions, NaN and out-of-range Numbers.
            let number = schema.reserve_f64_local(function);
            let index = schema.reserve_i32_local(function);
            self.discriminant.emit(builder, locals, function);
            number.store(function);
            number.load(function);
            function.instruction(&Instruction::I32TruncSatF64S);
            index.store(function);
            index.load(function);
            function.instruction(&Instruction::F64ConvertI32S);
            number.load(function);
            function.instruction(&Instruction::F64Ne);
            function
                .branch_if_to_label(fallback.expect("only exhaustive int32 masks omit default"));
            index.load(function);
            schema.release_i32_local(index, function);
            schema.release_f64_local(number, function);
        }
        crate::control_flow::dense_switch::branch_on_index(
            &self.destinations,
            entry,
            fallback,
            schema,
            function,
        );
        for (index, arm) in self.arms.iter().enumerate() {
            builder.pop_control(ControlFrameKind::Block);
            function.instruction(&Instruction::End);
            representation.emit_expression(arm, builder, locals, function);
            result.store(function);
            if index + 1 != self.arms.len() {
                builder.emit_branch_to_target(done, function);
            }
        }
        builder.pop_control(ControlFrameKind::Block);
        function.instruction(&Instruction::End);
        result.load_and_release(schema, function);
    }
}
