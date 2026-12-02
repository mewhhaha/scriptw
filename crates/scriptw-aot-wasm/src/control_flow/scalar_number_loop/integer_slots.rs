//! Exact ranges for the guarded integer row path, including callee temporaries.
use super::*;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct IntegerRange {
    lower: i64,
    upper: i64,
}

impl IntegerRange {
    pub(super) fn join(self, other: Self) -> Self {
        Self {
            lower: self.lower.min(other.lower),
            upper: self.upper.max(other.upper),
        }
    }

    fn add_or_sub(self, op: NumberArithmetic, right: Self) -> Option<Self> {
        let (lower, upper) = match op {
            NumberArithmetic::Add => (self.lower + right.lower, self.upper + right.upper),
            NumberArithmetic::Sub => (self.lower - right.upper, self.upper - right.lower),
            NumberArithmetic::Mul | NumberArithmetic::Div => return None,
        };
        (lower >= -MAX_SAFE_INTEGER && upper <= MAX_SAFE_INTEGER).then_some(Self { lower, upper })
    }
}

pub(super) struct IntegerCallSlot {
    pub(super) range: IntegerRange,
    pub(super) value: I64Local,
}

impl NumberExpression {
    pub(super) fn projected_range(
        &self,
        bindings: &[NumberBinding],
        slot_range: &impl Fn(usize) -> Option<IntegerRange>,
    ) -> Option<IntegerRange> {
        let domain = match self {
            Self::Arithmetic(op, left, right) => {
                return left
                    .projected_range(bindings, slot_range)?
                    .add_or_sub(*op, right.projected_range(bindings, slot_range)?);
            }
            Self::CompactPath(_) => NumberDomain::Signed32,
            Self::Binding(index) => bindings[*index].domain,
            Self::CallSlot(index, domain) => {
                if let Some(range) = slot_range(*index) {
                    return Some(range);
                }
                *domain
            }
            Self::Constant(_) | Self::Bitwise(..) | Self::Complement(_) | Self::Imul(..) => {
                self.intrinsic_domain()
            }
            _ => return None,
        };
        let (lower, upper) = self.integer_bounds(domain)?;
        Some(IntegerRange { lower, upper })
    }

    /// Only a projected range proof can request this form. It proves all
    /// intermediate Add/Sub operations, including their observable Number
    /// results when the enclosing callee uses the temporary without coercion.
    pub(super) fn emit_projected_i64(
        &self,
        builder: &mut FunctionBuilder<'_>,
        locals: &LoopLocals<'_>,
        function: &mut Function,
    ) {
        match self {
            Self::Constant(bits) => {
                function.instruction(&Instruction::I64Const(f64::from_bits(*bits) as i64));
            }
            Self::Arithmetic(op, left, right) => {
                left.emit_projected_i64(builder, locals, function);
                right.emit_projected_i64(builder, locals, function);
                function.instruction(&match op {
                    NumberArithmetic::Add => Instruction::I64Add,
                    NumberArithmetic::Sub => Instruction::I64Sub,
                    NumberArithmetic::Mul | NumberArithmetic::Div => unreachable!(),
                });
            }
            Self::CallSlot(index, _) if locals.integer_call_slot(*index).is_some() => {
                locals
                    .integer_call_slot(*index)
                    .unwrap()
                    .value
                    .load(function);
            }
            _ => match self.domain(locals) {
                NumberDomain::Signed32 | NumberDomain::Unsigned32 => {
                    assert!(self.emit_exact_i64(builder, locals, function));
                }
                NumberDomain::SafeInteger => {
                    self.emit(builder, locals, function);
                    function.instruction(&Instruction::I64TruncSatF64S);
                }
                NumberDomain::Number => unreachable!("the temporary's Number is exact"),
            },
        }
    }
}
