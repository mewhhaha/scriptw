//! Self-contained WASI Preview 1 module emission.
//!
//! Emits a single standalone `.wasm` module exporting `_start` and `memory`
//! (with no external `R.wasm` sidecar) by:
//! 1. Taking a zero-GC core-Wasm fast path for runtime-free scripts (`1 + 1`,
//!    `print("hello")`, pure constant expressions), or
//! 2. Compiling a builtin-pruned runtime (`R_pruned`) and maximally compact
//!    program (`P`), linking them in pure Rust into one module with inline
//!    WASI Preview 1 host adapters (`fd_write`, `fd_read`, `clock_time_get`,
//!    `random_get`, `proc_exit`), and running whole-module reachability DCE +
//!    GC type compaction + Wasm validation.

use std::borrow::Cow;
use std::sync::Arc;

use scriptw_ir::{ProgramIr, ScriptIr};
use wasm_encoder::{
    CodeSection, ConstExpr, DataSection, EntityType, ExportKind, ExportSection, FunctionSection,
    ImportSection, Instruction, MemorySection, MemoryType, Module, TypeSection, ValType,
};

use crate::arguments_protocol::{ProgramLegacyReflectionAudit, ProgramUse};
use crate::builtin_pruning::{BuiltinFilter, PrunedBuiltins, WasiBuiltinPruning};
use crate::emit;
use crate::planning::ProgramPropertyAccess;
use crate::runtime_artifact::{
    CurrentRuntimeLayoutVersion, ModuleKind, RuntimeArtifact, RuntimeArtifactInputs,
    RuntimeSourceCompilationProfile,
};
use crate::{EmitError, PromiseRejectionPolicy, WasmArtifact};

mod compact;
mod link;

/// Options controlling self-contained WASI `.wasm` emission.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct WasiEmitOptions {
    pub pruning: WasiBuiltinPruning,
}

/// Emit a single self-contained WASI Preview 1 `.wasm` command module exporting
/// `_start` and `memory`.
pub fn emit_wasi(
    program: &ProgramIr,
    intl_profile: &scriptw_intl::IntlCompilationProfile,
    inputs: RuntimeArtifactInputs<'_>,
    options: WasiEmitOptions,
) -> Result<WasmArtifact, EmitError> {
    if let Some(diagnostic) = program.wasm_blocking_diagnostic() {
        return Err(EmitError::unsupported(diagnostic.message.clone()));
    }
    let script = program.script.as_ref().ok_or_else(|| {
        EmitError::unsupported("unsupported in scriptw wasm-aot: no lowered script ir")
    })?;
    let is_module_entry = program.modules.as_ref().is_some_and(|g| !g.entry_is_script);
    if is_module_entry != script.module_entry_evaluation().is_some() {
        return Err(EmitError::unsupported(
            "compiler invariant violated: Module entry and trusted evaluation-completion operation must have the same owner",
        ));
    }

    // Fast path 1: pure constant scalar script -> ~45 B zero-GC core Wasm.
    if let Some(_primitive) = emit::admit_standalone_primitive(script) {
        let bytes = emit_wasi_empty_start()?;
        return Ok(wasi_artifact(bytes, "direct-js-to-wasi module (pure core)"));
    }

    // Fast path 2: straight-line constant print(...) -> ~145 B zero-GC core Wasm.
    if let Some(print) = emit::admit_standalone_print(script) {
        let bytes = emit_wasi_standalone_print(&print.bytes, &print.lines)?;
        return Ok(wasi_artifact(
            bytes,
            "direct-js-to-wasi module (core print)",
        ));
    }

    // Fast path 3: runtime-free expression script (no heap/Realm needed).
    let intl_selection = inputs.intl_selection(intl_profile)?;
    if let Some(standalone) = emit::admit_standalone_runtime_free(script) {
        let emitted = emit::emit_standalone_for_wasi(&standalone, &intl_selection)?;
        let linked = link::wrap_standalone_to_wasi(&emitted.artifact.bytes)?;
        let compacted = compact::compact_wasi_module(&linked)?;
        return Ok(wasi_artifact(
            compacted,
            "direct-js-to-wasi module (standalone)",
        ));
    }

    // General JS/ESM path: pruned R + maximally compact standalone P -> link + DCE + GC type compaction.
    let mut prepared_script = script.clone();
    if options.pruning == WasiBuiltinPruning::Auto {
        strip_builtin_entry_guards(&mut prepared_script);
    }
    let pruned = Arc::new(PrunedBuiltins::for_script(
        &prepared_script,
        options.pruning,
    ));
    if !prepared_script.prepared_dynamic_functions.is_empty() {
        crate::builtins::append_empty_dynamic_function_bodies(&mut prepared_script);
    }
    let filter = BuiltinFilter::Pruned(pruned);

    let (r_bytes, p_bytes) = emit_pruned_pair(program, &prepared_script, &intl_selection, &filter)?;

    let merged = link::merge_to_wasi(&r_bytes, &p_bytes)?;
    let compacted = compact::compact_wasi_module(&merged)?;
    Ok(wasi_artifact(compacted, "direct-js-to-wasi module"))
}

fn strip_builtin_entry_guards(script: &mut ScriptIr) {
    let mut fallback_ids = std::collections::BTreeSet::new();
    for function in &mut script.functions {
        if let Some(scriptw_ir::BuiltinEntryRoleIr::Guarded { fallback, .. }) =
            function.builtin_entry.take()
        {
            let id = function.id.clone();
            fallback_ids.insert(fallback.id.clone());
            *function = (*fallback).clone();
            function.id = id;
            function.builtin_entry = None;
        }
    }
    if !fallback_ids.is_empty() {
        script
            .functions
            .retain(|function| !fallback_ids.contains(&function.id));
    }
}

fn emit_pruned_pair(
    program: &ProgramIr,
    script: &ScriptIr,
    intl_selection: &scriptw_intl::IntlDataSelection,
    filter: &BuiltinFilter,
) -> Result<(Vec<u8>, Vec<u8>), EmitError> {
    let empty_parsed = scriptw_front::parse(";", scriptw_front::ParseOptions::script())
        .map_err(|_| EmitError::unsupported("the empty runtime script must parse"))?;
    let empty_script = scriptw_ir::lower(&empty_parsed)
        .script
        .ok_or_else(|| EmitError::unsupported("the empty runtime script must lower"))?;

    let include_empty_dynamic = !script.prepared_dynamic_functions.is_empty();
    let runtime_emitted = emit::emit_runtime_module_with_filter(
        &empty_script,
        intl_selection,
        RuntimeSourceCompilationProfile::Portable,
        filter,
        include_empty_dynamic,
    )?;
    let layout = runtime_emitted
        .runtime_layout
        .ok_or_else(|| EmitError::unsupported("pruned runtime module must describe its layout"))?;
    let compilation = intl_selection
        .compilation_data()
        .map_err(|error| EmitError::unsupported(error.to_string()))?;
    let r_bytes = runtime_emitted.artifact.bytes;
    let runtime = Arc::new(RuntimeArtifact::new(
        Cow::Owned(r_bytes.clone()),
        layout,
        CurrentRuntimeLayoutVersion::emitted_current(),
        RuntimeSourceCompilationProfile::Portable,
        Arc::clone(compilation),
    ));

    let audit = ProgramLegacyReflectionAudit::for_program(program, ProgramUse::Standalone);
    let program_emitted = emit::emit_program_module_with_filter(
        script,
        audit,
        ModuleKind::Program(&runtime),
        PromiseRejectionPolicy::default(),
        intl_selection,
        crate::profile::ProfileUse::None,
        ProgramPropertyAccess::SharedAll,
        filter,
    )?;

    Ok((r_bytes, program_emitted.artifact.bytes))
}

fn emit_wasi_empty_start() -> Result<Vec<u8>, EmitError> {
    let mut types = TypeSection::new();
    types.ty().function([], []);
    let mut functions = FunctionSection::new();
    functions.function(0);
    let mut exports = ExportSection::new();
    exports.export("_start", ExportKind::Func, 0);
    let mut code = CodeSection::new();
    let mut start = wasm_encoder::Function::new([]);
    start.instruction(&Instruction::End);
    code.function(&start);

    let mut module = Module::new();
    module
        .section(&types)
        .section(&functions)
        .section(&exports)
        .section(&code);
    let bytes = module.finish();
    validate_wasi_bytes(&bytes)?;
    Ok(bytes)
}

fn emit_wasi_standalone_print(
    raw_bytes: &[u8],
    lines: &[(i32, i32)],
) -> Result<Vec<u8>, EmitError> {
    // Flatten lines with trailing '\n' into one contiguous static output buffer.
    let mut out_bytes = Vec::with_capacity(raw_bytes.len() + lines.len());
    for &(offset, len) in lines {
        let start = offset as usize;
        let end = start + len as usize;
        out_bytes.extend_from_slice(&raw_bytes[start..end]);
        out_bytes.push(b'\n');
    }
    const DATA_OFFSET: i32 = 32;
    let total_len = i32::try_from(out_bytes.len())
        .map_err(|_| EmitError::unsupported("WASI print payload exceeds i32 length"))?;
    let pages = ((DATA_OFFSET as usize + out_bytes.len()).div_ceil(65_536)).max(1) as u64;

    let mut types = TypeSection::new();
    // type 0: fd_write (i32, i32, i32, i32) -> i32
    types.ty().function(
        [ValType::I32, ValType::I32, ValType::I32, ValType::I32],
        [ValType::I32],
    );
    // type 1: _start () -> ()
    types.ty().function([], []);

    let mut imports = ImportSection::new();
    imports.import(
        "wasi_snapshot_preview1",
        "fd_write",
        EntityType::Function(0),
    );

    let mut functions = FunctionSection::new();
    functions.function(1);

    let mut memories = MemorySection::new();
    memories.memory(MemoryType {
        minimum: pages,
        maximum: None,
        memory64: false,
        shared: false,
        page_size_log2: None,
    });

    let mut exports = ExportSection::new();
    exports.export("memory", ExportKind::Memory, 0);
    exports.export("_start", ExportKind::Func, 1);

    let mut code = CodeSection::new();
    let mut start = wasm_encoder::Function::new([(3, ValType::I32)]);
    // local 0 = pos, local 1 = remaining, local 2 = written
    if total_len > 0 {
        let mem = wasm_encoder::MemArg {
            offset: 0,
            align: 2,
            memory_index: 0,
        };
        start.instruction(&Instruction::I32Const(DATA_OFFSET));
        start.instruction(&Instruction::LocalSet(0));
        start.instruction(&Instruction::I32Const(total_len));
        start.instruction(&Instruction::LocalSet(1));
        start.instruction(&Instruction::Loop(wasm_encoder::BlockType::Empty));
        // iovec.buf = pos at addr 0
        start.instruction(&Instruction::I32Const(0));
        start.instruction(&Instruction::LocalGet(0));
        start.instruction(&Instruction::I32Store(mem));
        // iovec.len = remaining at addr 4
        start.instruction(&Instruction::I32Const(4));
        start.instruction(&Instruction::LocalGet(1));
        start.instruction(&Instruction::I32Store(mem));
        // fd_write(1, 0, 1, 8)
        start.instruction(&Instruction::I32Const(1));
        start.instruction(&Instruction::I32Const(0));
        start.instruction(&Instruction::I32Const(1));
        start.instruction(&Instruction::I32Const(8));
        start.instruction(&Instruction::Call(0));
        start.instruction(&Instruction::If(wasm_encoder::BlockType::Empty));
        start.instruction(&Instruction::Unreachable);
        start.instruction(&Instruction::End);
        start.instruction(&Instruction::I32Const(8));
        start.instruction(&Instruction::I32Load(mem));
        start.instruction(&Instruction::LocalTee(2));
        start.instruction(&Instruction::I32Eqz);
        start.instruction(&Instruction::If(wasm_encoder::BlockType::Empty));
        start.instruction(&Instruction::Unreachable);
        start.instruction(&Instruction::End);
        start.instruction(&Instruction::LocalGet(0));
        start.instruction(&Instruction::LocalGet(2));
        start.instruction(&Instruction::I32Add);
        start.instruction(&Instruction::LocalSet(0));
        start.instruction(&Instruction::LocalGet(1));
        start.instruction(&Instruction::LocalGet(2));
        start.instruction(&Instruction::I32Sub);
        start.instruction(&Instruction::LocalTee(1));
        start.instruction(&Instruction::BrIf(0));
        start.instruction(&Instruction::End);
    }
    start.instruction(&Instruction::End);
    code.function(&start);

    let mut module = Module::new();
    module
        .section(&types)
        .section(&imports)
        .section(&functions)
        .section(&memories)
        .section(&exports)
        .section(&code);
    if !out_bytes.is_empty() {
        let mut data = DataSection::new();
        data.active(
            0,
            &ConstExpr::i32_const(DATA_OFFSET),
            out_bytes.iter().copied(),
        );
        module.section(&data);
    }
    let bytes = module.finish();
    validate_wasi_bytes(&bytes)?;
    Ok(bytes)
}

pub(super) fn validate_wasi_bytes(bytes: &[u8]) -> Result<(), EmitError> {
    let mut validator = wasmparser::Validator::new_with_features(
        crate::runtime_artifact::program_validation_features(),
    );
    validator
        .validate_all(bytes)
        .map_err(|error| EmitError::unsupported(format!("WASI Wasm validation failed: {error}")))?;
    Ok(())
}

fn wasi_artifact(bytes: Vec<u8>, note: &'static str) -> WasmArtifact {
    let len = bytes.len();
    WasmArtifact {
        bytes,
        invariant_note: note,
        debug_dump: format!("module: js-aot-wasi\nexport func: _start\nbytes: {len}"),
        function_sizes: Vec::new(),
        gc_host_imports: Vec::new(),
        runtime: None,
        site_map: crate::profile::SiteMap::default(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn emit_script_wasi(
        source: &str,
        pruning: WasiBuiltinPruning,
    ) -> Result<WasmArtifact, EmitError> {
        let parsed = scriptw_front::parse(source, scriptw_front::ParseOptions::script())
            .expect("script parses");
        let program = scriptw_ir::lower(&parsed);
        emit_wasi(
            &program,
            &scriptw_intl::IntlCompilationProfile::Minimal,
            RuntimeArtifactInputs::new(None),
            WasiEmitOptions { pruning },
        )
    }

    #[test]
    fn wasi_emits_compact_valid_modules_for_core_and_edge_scripts() {
        let cases: &[(&str, &str)] = &[
            ("add", "1 + 1;"),
            ("hello_print", r#"print("hello");"#),
            ("console_log", r#"console.log("hello");"#),
            (
                "fib",
                "function fib(n) { return n <= 1 ? n : fib(n - 1) + fib(n - 2); } print(fib(20));",
            ),
            (
                "top_three_script",
                r#"
function readInput() {
  const bytes = [51,10,49,10,50,10,51,10,50,10,51,10,52,10,50,10,49,10,49,10];
  return new TextDecoder().decode(new Uint8Array(bytes));
}
function topThreeProduct(input) {
  const arr = Object.entries(
    input
      .split("\n")
      .map(Number)
      .reduce((acc, e) => {
        acc[e] ? (acc[e] = acc[e] + 1) : (acc[e] = 1);
        return acc;
      }, {}),
  ).sort((a, b) => b[1] - a[1]);
  return arr[0][0] * arr[1][0] * arr[2][0];
}
print(topThreeProduct(readInput()));
"#,
            ),
        ];

        for &(name, src) in cases {
            let auto = emit_script_wasi(src, WasiBuiltinPruning::Auto)
                .unwrap_or_else(|e| panic!("{name} auto failed: {e}"));
            let fam = emit_script_wasi(src, WasiBuiltinPruning::Families)
                .unwrap_or_else(|e| panic!("{name} families failed: {e}"));
            eprintln!(
                "WASI {name:20}: auto = {:>9} B | families = {:>9} B",
                auto.bytes.len(),
                fam.bytes.len()
            );
        }

        assert!(
            emit_script_wasi("1 + 1;", WasiBuiltinPruning::Auto)
                .unwrap()
                .bytes
                .len()
                <= 64
        );
        assert!(
            emit_script_wasi(r#"print("hello");"#, WasiBuiltinPruning::Auto)
                .unwrap()
                .bytes
                .len()
                <= 256
        );
    }
}
