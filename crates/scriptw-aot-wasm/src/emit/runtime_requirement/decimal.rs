//! Print proven safe integers. Only WASI needs a decimal buffer in memory.
use super::{clock::ClockBody, ClockPrint, Function, Instruction, LocalDeclarations};
use wasm_encoder::{BlockType, MemArg};

const CLOCK: u32 = 0;
const COUNT: u32 = 1;
const VALUE: u32 = 2;
const MAGNITUDE: u32 = 3;
const START: u32 = 4;
const END: i32 = 17;
const BYTE: MemArg = MemArg {
    offset: 0,
    align: 0,
    memory_index: 0,
};

#[derive(Clone, Copy)]
pub(crate) enum IntegerOutput {
    Host(u32),
    Wasi(u32),
}

impl ClockPrint {
    /// Both host ABIs use the same locals, clock sample and arithmetic.
    /// The caller appends the completion appropriate to its entry point.
    pub(crate) fn emit_body(&self, clock: u32, print: IntegerOutput) -> Function {
        use wasm_encoder::ValType::{I32, I64};
        let locals = LocalDeclarations::from_types([I64, I64, I64, I64, I32, I64, I64]);
        let mut f = Function::new(locals);
        self.emit(&mut f, clock, print);
        f
    }

    fn emit(&self, f: &mut Function, clock: u32, print: IntegerOutput) {
        use Instruction::*;
        // HostClock supplies whole milliseconds within the Date time clip.
        // Signed remainder also covers clocks before 1970. Both signs of
        // zero have the same decimal spelling and identical positive bounds.
        f.instruction(&Call(clock))
            .instruction(&I64TruncF64S)
            .instruction(&I64Const(self.modulus))
            .instruction(&I64RemS)
            .instruction(&LocalSet(CLOCK));
        for &offset in &self.offsets {
            f.instruction(&LocalGet(CLOCK))
                .instruction(&I64Const(offset))
                .instruction(&I64Add);
            emit_integer(f, print);
        }
        match &self.body {
            ClockBody::Fold(fold) => fold.emit(f, print),
            ClockBody::Single { bound_offset, sum } => {
                f.instruction(&LocalGet(CLOCK))
                    .instruction(&I64Const(*bound_offset))
                    .instruction(&I64Add)
                    .instruction(&LocalSet(COUNT));
                sum.emit(f, COUNT, VALUE);
                emit_integer(f, print);
            }
        }
    }
}

pub(super) fn emit_integer(f: &mut Function, print: IntegerOutput) {
    use Instruction::*;
    let print = match print {
        IntegerOutput::Host(index) => {
            f.instruction(&Call(index));
            return;
        }
        IntegerOutput::Wasi(index) => index,
    };
    f.instruction(&LocalTee(VALUE))
        .instruction(&I64Const(0))
        .instruction(&I64LtS)
        .instruction(&If(BlockType::Result(wasm_encoder::ValType::I64)))
        .instruction(&I64Const(0))
        .instruction(&LocalGet(VALUE))
        .instruction(&I64Sub)
        .instruction(&Else)
        .instruction(&LocalGet(VALUE))
        .instruction(&End)
        .instruction(&LocalSet(MAGNITUDE))
        .instruction(&I32Const(END))
        .instruction(&LocalSet(START));
    f.instruction(&Loop(BlockType::Empty));
    previous_byte(f);
    f.instruction(&LocalGet(MAGNITUDE))
        .instruction(&I64Const(10))
        .instruction(&I64RemU)
        .instruction(&I32WrapI64)
        .instruction(&I32Const(b'0' as i32))
        .instruction(&I32Add)
        .instruction(&I32Store8(BYTE))
        .instruction(&LocalGet(MAGNITUDE))
        .instruction(&I64Const(10))
        .instruction(&I64DivU)
        .instruction(&LocalTee(MAGNITUDE))
        .instruction(&I64Eqz)
        .instruction(&I32Eqz)
        .instruction(&BrIf(0))
        .instruction(&End);
    f.instruction(&LocalGet(VALUE))
        .instruction(&I64Const(0))
        .instruction(&I64LtS)
        .instruction(&If(BlockType::Empty));
    previous_byte(f);
    f.instruction(&I32Const(b'-' as i32))
        .instruction(&I32Store8(BYTE))
        .instruction(&End)
        .instruction(&LocalGet(START))
        .instruction(&I32Const(END))
        .instruction(&LocalGet(START))
        .instruction(&I32Sub)
        .instruction(&Call(print));
}

fn previous_byte(f: &mut Function) {
    use Instruction::*;
    f.instruction(&LocalGet(START))
        .instruction(&I32Const(1))
        .instruction(&I32Sub)
        .instruction(&LocalTee(START));
}
