//! Closed integer operands. Prove each intermediate before recording the
//! corresponding Wasm instruction, including the dividend before remainder.
use super::{
    global_read_name, literal, ArithmeticBinaryOp, ExprIr, Function, Instruction, TypedExpr, CLOCK,
    INDEX, MAX_SAFE,
};

pub(super) struct Inputs<'a> {
    pub(super) clock: &'a str,
    pub(super) radius: i64,
    pub(super) index: &'a str,
    pub(super) start: i64,
    pub(super) end: i64,
}

pub(super) struct Integer {
    pub(super) min: i64,
    pub(super) max: i64,
    code: Vec<Instruction<'static>>,
}

impl Integer {
    pub(super) fn constant(value: i64) -> Self {
        Self {
            min: value,
            max: value,
            code: vec![Instruction::I64Const(value)],
        }
    }

    pub(super) fn emit(&self, f: &mut Function) {
        for instruction in &self.code {
            f.instruction(instruction);
        }
    }
}

impl Inputs<'_> {
    pub(super) fn parse(&self, value: &TypedExpr, depth: u8) -> Option<Integer> {
        if depth >= 8 {
            return None;
        }
        if let Some(value) = literal(value) {
            return Some(Integer::constant(value));
        }
        if let Some(name) = global_read_name(value) {
            let (min, max, local) = if name == self.clock {
                (-self.radius, self.radius, CLOCK)
            } else if name == self.index {
                (self.start, self.end - 1, INDEX)
            } else {
                return None;
            };
            return Some(Integer {
                min,
                max,
                code: vec![Instruction::LocalGet(local)],
            });
        }
        let (op, lhs, rhs) = match &value.expr {
            ExprIr::BinaryNumber { op, lhs, rhs }
            | ExprIr::CoerciveBinaryNumber { op, lhs, rhs } => (*op, lhs, rhs),
            ExprIr::CoerciveAdd { lhs, rhs } => (ArithmeticBinaryOp::Add, lhs, rhs),
            _ => return None,
        };
        let lhs = self.parse(lhs, depth + 1)?;
        let rhs = self.parse(rhs, depth + 1)?;
        let [a, b, c, d] = [lhs.min, lhs.max, rhs.min, rhs.max].map(i128::from);
        let (min, max, instruction) = match op {
            ArithmeticBinaryOp::Add => (a + c, b + d, Instruction::I64Add),
            ArithmeticBinaryOp::Sub => (a - d, b - c, Instruction::I64Sub),
            ArithmeticBinaryOp::Mul => {
                let products = [a * c, a * d, b * c, b * d];
                (
                    *products.iter().min()?,
                    *products.iter().max()?,
                    Instruction::I64Mul,
                )
            }
            ArithmeticBinaryOp::Mod if c == d && c > 0 => {
                // Both signs of zero print identically. No admitted operation
                // can otherwise distinguish them (notably, no division).
                (
                    a.min(0).max(1 - c),
                    b.max(0).min(c - 1),
                    Instruction::I64RemS,
                )
            }
            _ => return None,
        };
        if min < -i128::from(MAX_SAFE) || max > i128::from(MAX_SAFE) {
            return None;
        }
        let mut code = lhs.code;
        code.extend(rhs.code);
        code.push(instruction);
        Some(Integer {
            min: min as i64,
            max: max as i64,
            code,
        })
    }
}
