use wasm_encoder::Instruction;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Operand {
    Local(u32),
    Constant(i32),
}

/// A comparison between a Wasm local and an exact i32 bit pattern.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) struct ExactI32Guard {
    pub(super) local: u32,
    pub(super) value: i32,
    pub(super) equal_on_true: bool,
}

/// Recognize an adjacent operand/compare/branch sequence. No other
/// instruction carries a candidate forward, including labels and local writes.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(super) struct GuardInstructionHistory {
    operands: [Option<Operand>; 2],
    predicate: Option<ExactI32Guard>,
}

impl GuardInstructionHistory {
    pub(super) fn observe(&mut self, instruction: &Instruction<'_>) -> Option<ExactI32Guard> {
        let tested = self.predicate.take();
        let operand = match *instruction {
            Instruction::LocalGet(local) => Some(Operand::Local(local)),
            Instruction::I32Const(value) => Some(Operand::Constant(value)),
            _ => None,
        };
        match *instruction {
            Instruction::I32Eq | Instruction::I32Ne => {
                let pair = match self.operands {
                    [Some(Operand::Local(local)), Some(Operand::Constant(value))]
                    | [Some(Operand::Constant(value)), Some(Operand::Local(local))] => {
                        Some((local, value))
                    }
                    _ => None,
                };
                self.predicate = pair.map(|(local, value)| ExactI32Guard {
                    local,
                    value,
                    equal_on_true: matches!(instruction, Instruction::I32Eq),
                });
            }
            Instruction::I32Eqz => {
                if let Some(Operand::Local(local)) = self.operands[1] {
                    self.predicate = Some(ExactI32Guard {
                        local,
                        value: 0,
                        equal_on_true: true,
                    });
                }
            }
            _ => {}
        }
        self.operands = if operand.is_some() {
            [self.operands[1], operand]
        } else {
            [None, None]
        };
        if matches!(instruction, Instruction::If(_) | Instruction::BrIf(_)) {
            tested
        } else {
            None
        }
    }
}
