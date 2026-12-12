//! Core Wasm commands for proven print-only scripts. Reserve the first 24
//! bytes for the decimal buffer and its newline. The clock and fd_write can
//! share a result slot because the clock is sampled before any printed line.
use super::validate_wasi_bytes;
use crate::{
    emit::runtime_requirement::{ClockPrint, IntegerOutput},
    EmitError,
};
use wasm_encoder::{
    BlockType, CodeSection, ConstExpr, DataSection, EntityType, ExportKind, ExportSection,
    Function, FunctionSection, ImportSection,
    Instruction::*,
    MemArg, MemorySection, MemoryType, Module, TypeSection,
    ValType::{F64, I32, I64},
};

const WASI: &str = "wasi_snapshot_preview1";
const IOVEC: i32 = 24;
const RESULT: i32 = 32;
const DATA: i32 = 40;
const WORD: MemArg = MemArg {
    offset: 0,
    align: 2,
    memory_index: 0,
};

pub(super) fn constant(raw: &[u8], lines: &[(i32, i32)]) -> Result<Vec<u8>, EmitError> {
    let mut output = Vec::with_capacity(raw.len() + lines.len());
    for &(offset, len) in lines {
        let start = offset as usize;
        output.extend_from_slice(&raw[start..start + len as usize]);
        output.push(b'\n');
    }
    module(Output::Constant(&output))
}

pub(super) fn clock(print: &ClockPrint) -> Result<Vec<u8>, EmitError> {
    module(Output::Clock(print))
}

enum Output<'a> {
    Constant(&'a [u8]),
    Clock(&'a ClockPrint),
}

fn constant_start(output: &[u8]) -> Result<Function, EmitError> {
    let len = i32::try_from(output.len())
        .map_err(|_| EmitError::unsupported("WASI print payload exceeds i32 length"))?;
    let mut start = Function::new([(3, I32)]);
    if len != 0 {
        start
            .instruction(&I32Const(DATA))
            .instruction(&LocalSet(0))
            .instruction(&I32Const(len))
            .instruction(&LocalSet(1));
        write_all(&mut start);
    }
    start.instruction(&End);
    Ok(start)
}

fn module(command: Output<'_>) -> Result<Vec<u8>, EmitError> {
    let mut types = TypeSection::new();
    let mut imports = ImportSection::new();
    let mut functions = FunctionSection::new();
    let mut code = CodeSection::new();
    types.ty().function([I32; 4], [I32]);
    imports.import(WASI, "fd_write", EntityType::Function(0));
    let (start, output) = match command {
        Output::Constant(bytes) => (constant_start(bytes)?, bytes),
        Output::Clock(print) => {
            types.ty().function([I32, I64, I32], [I32]);
            imports.import(WASI, "clock_time_get", EntityType::Function(1));
            let clock = imports.len() + functions.len();
            functions.function(types.len());
            types.ty().function([], [F64]);
            code.function(&wall_millis());

            let line = imports.len() + functions.len();
            functions.function(types.len());
            types.ty().function([I32, I32], []);
            code.function(&print_line());

            let mut start = print.emit_body(clock, IntegerOutput::Wasi(line));
            start.instruction(&End);
            (start.finish_named(&"WASI _start").body, &[][..])
        }
    };
    let entry = imports.len() + functions.len();
    functions.function(types.len());
    types.ty().function([], []);
    code.function(&start);
    let mut memory = MemorySection::new();
    memory.memory(MemoryType {
        minimum: (DATA as usize + output.len()).div_ceil(65_536) as u64,
        maximum: None,
        memory64: false,
        shared: false,
        page_size_log2: None,
    });
    let mut exports = ExportSection::new();
    exports.export("memory", ExportKind::Memory, 0);
    exports.export("_start", ExportKind::Func, entry);
    let mut module = Module::new();
    module
        .section(&types)
        .section(&imports)
        .section(&functions)
        .section(&memory)
        .section(&exports)
        .section(&code);
    if !output.is_empty() {
        let mut data = DataSection::new();
        data.active(0, &ConstExpr::i32_const(DATA), output.iter().copied());
        module.section(&data);
    }
    let bytes = module.finish();
    validate_wasi_bytes(&bytes)?;
    Ok(bytes)
}

fn trap_if(f: &mut Function) {
    f.instruction(&If(BlockType::Empty))
        .instruction(&Unreachable)
        .instruction(&End);
}

fn wall_millis() -> Function {
    let mut f = Function::new([]);
    f.instruction(&I32Const(0)) // CLOCKID_REALTIME
        .instruction(&I64Const(1_000_000))
        .instruction(&I32Const(RESULT))
        .instruction(&Call(1));
    trap_if(&mut f);
    // Divide nanoseconds before converting to Number to preserve milliseconds.
    f.instruction(&I32Const(RESULT))
        .instruction(&I64Load(MemArg { align: 3, ..WORD }))
        .instruction(&I64Const(1_000_000))
        .instruction(&I64DivU)
        .instruction(&F64ConvertI64U)
        .instruction(&End);
    f
}

fn print_line() -> Function {
    let mut f = Function::new([(1, I32)]);
    // The decimal buffer is private and has a spare byte after every line.
    f.instruction(&LocalGet(0))
        .instruction(&LocalGet(1))
        .instruction(&I32Add)
        .instruction(&I32Const(10))
        .instruction(&I32Store8(MemArg { align: 0, ..WORD }))
        .instruction(&LocalGet(1))
        .instruction(&I32Const(1))
        .instruction(&I32Add)
        .instruction(&LocalSet(1));
    write_all(&mut f);
    f.instruction(&End);
    f
}

/// Locals 0 and 1 hold a nonempty byte range. Retry short writes on the
/// remaining suffix. A host error or impossible count must not lose output.
fn write_all(f: &mut Function) {
    f.instruction(&Loop(BlockType::Empty))
        .instruction(&I32Const(IOVEC))
        .instruction(&LocalGet(0))
        .instruction(&I32Store(WORD))
        .instruction(&I32Const(IOVEC + 4))
        .instruction(&LocalGet(1))
        .instruction(&I32Store(WORD))
        .instruction(&I32Const(1))
        .instruction(&I32Const(IOVEC))
        .instruction(&I32Const(1))
        .instruction(&I32Const(RESULT))
        .instruction(&Call(0));
    trap_if(f);
    f.instruction(&I32Const(RESULT))
        .instruction(&I32Load(WORD))
        .instruction(&LocalTee(2))
        .instruction(&I32Eqz)
        .instruction(&LocalGet(2))
        .instruction(&LocalGet(1))
        .instruction(&I32GtU)
        .instruction(&I32Or);
    trap_if(f);
    f.instruction(&LocalGet(0))
        .instruction(&LocalGet(2))
        .instruction(&I32Add)
        .instruction(&LocalSet(0))
        .instruction(&LocalGet(1))
        .instruction(&LocalGet(2))
        .instruction(&I32Sub)
        .instruction(&LocalTee(1))
        .instruction(&BrIf(0))
        .instruction(&End);
}
