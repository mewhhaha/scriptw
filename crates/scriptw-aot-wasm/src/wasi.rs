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
    CodeSection, ExportKind, ExportSection, FunctionSection, Instruction, Module, TypeSection,
};

use crate::arguments_protocol::{ProgramLegacyReflectionAudit, ProgramUse};
use crate::builtin_pruning::{BuiltinFilter, PrunedBuiltins, WasiBuiltinPruning};
use crate::emit;
use crate::planning::ProgramPropertyAccess;
use crate::runtime_artifact::{
    CurrentRuntimeLayoutVersion, ModuleKind, RuntimeArtifact, RuntimeArtifactInputs,
};
use crate::{EmitError, PromiseRejectionPolicy, RuntimeSourceCompilationProfile, WasmArtifact};

mod attribution;
mod compact;
mod link;
mod output;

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
    let path = std::env::var_os("SCRIPTW_WASI_MAP_PATH");
    let mut map = path.as_ref().map(|_| attribution::FunctionNames::default());
    let artifact = emit_command(program, intl_profile, inputs, options, map.as_mut())?;
    if let (Some(map), Some(path)) = (map, path) {
        map.write(&artifact.bytes, path.as_ref())?;
    }
    Ok(artifact)
}

fn emit_command(
    program: &ProgramIr,
    intl_profile: &scriptw_intl::IntlCompilationProfile,
    inputs: RuntimeArtifactInputs<'_>,
    options: WasiEmitOptions,
    mut map: Option<&mut attribution::FunctionNames>,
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

    // Print-only commands need no heap or linked runtime, including proven
    // reductions with a live clock input.
    if let Some(print) = emit::admit_standalone_print(script) {
        let bytes = output::constant(&print.bytes, &print.lines)?;
        return Ok(wasi_artifact(
            bytes,
            "direct-js-to-wasi module (core print)",
        ));
    }

    if let Some(print) = emit::runtime_requirement::ClockPrint::admit(script) {
        return Ok(wasi_artifact(
            output::clock(&print)?,
            "direct-js-to-wasi module (core clock and print)",
        ));
    }

    // Fast path 3: runtime-free expression script (no heap/Realm needed).
    let intl_selection = inputs.intl_selection(intl_profile)?;
    if let Some(standalone) = emit::admit_standalone_runtime_free(script) {
        let emitted = emit::emit_standalone_for_wasi(&standalone, &intl_selection)?;
        if let Some(names) = map.as_deref_mut() {
            names.record(&emitted.artifact.bytes, "program", 0, 0)?;
        }
        let linked = link::wrap_standalone_to_wasi(&emitted.artifact.bytes)?;
        let compacted = compact::compact_wasi_module(&linked, map)?;
        return Ok(wasi_artifact(
            compacted,
            "direct-js-to-wasi module (standalone)",
        ));
    }

    // General JS/ESM path: pruned R + maximally compact standalone P -> link + DCE + GC type compaction.
    let mut prepared_script = script.clone();
    if matches!(
        options.pruning,
        WasiBuiltinPruning::Auto | WasiBuiltinPruning::Static
    ) {
        strip_builtin_entry_guards(&mut prepared_script);
        scriptw_ir::strip_non_direct_guarded_inlines(&mut prepared_script);
    }
    let audit = ProgramLegacyReflectionAudit::for_program(program, ProgramUse::Standalone);
    let pruned = Arc::new(PrunedBuiltins::for_script(
        &prepared_script,
        options.pruning,
        &audit,
    )?);
    if !prepared_script.prepared_dynamic_functions.is_empty() {
        crate::builtins::append_empty_dynamic_function_bodies(&mut prepared_script);
    }
    let filter = BuiltinFilter::Pruned(pruned);

    let (r_bytes, p_bytes) = emit_pruned_pair(
        audit,
        &prepared_script,
        &intl_selection,
        &filter,
        ProgramPropertyAccess::SharedAll,
    )?;

    let merged = link::merge_to_wasi(&r_bytes, &p_bytes, map.as_deref_mut())?;
    let compacted = compact::compact_wasi_module(&merged, map)?;
    // Share repeated typed constructors after linking, when the complete
    // set of live allocation sites is known. Original indices stay fixed.
    // Replacing inline GC allocations with helper calls can add a few hundred
    // bytes to `.wasm` while eliminating tens of kilobytes of native bump-alloc
    // sequences and GC safepoint tables, so keep the outlined module even when
    // `.wasm` grows slightly.
    let compacted = match crate::native_size::outline_allocations_with_min_sites(&compacted, 2)
        .map_err(|error| EmitError::unsupported(format!("WASI allocation outlining: {error}")))?
    {
        Some(outlined) => {
            validate_wasi_bytes(&outlined)?;
            outlined
        }
        None => compacted,
    };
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

/// Emit a self-contained host module (`memory`, `main`, live `scriptw_host.*`
/// imports, no `scriptw_runtime` dependency) by merging a builtin-pruned runtime
/// with the compiled program and running whole-module DCE, dead-cast folding,
/// and GC type compaction.
///
/// Requires the caller to guarantee the static builtin name contract
/// of [`WasiBuiltinPruning::Static`].
///
/// Returns `Ok(None)` when the program either already qualifies for the zero-GC
/// scalar standalone fast path or requires a feature better served by the shared
/// linked runtime (ES module exports, Intl, shared memory, foreign modules, or
/// dynamic source compilation).
pub fn emit_host_standalone_pruned(
    program: &ProgramIr,
    intl_profile: &scriptw_intl::IntlCompilationProfile,
    inputs: RuntimeArtifactInputs<'_>,
    optimize_for_size: bool,
) -> Result<Option<WasmArtifact>, EmitError> {
    if program.wasm_blocking_diagnostic().is_some() {
        return Ok(None);
    }
    if *intl_profile != scriptw_intl::IntlCompilationProfile::Minimal {
        return Ok(None);
    }
    let Some(script) = program.script.as_ref() else {
        return Ok(None);
    };
    let is_module_entry = program.modules.as_ref().is_some_and(|g| !g.entry_is_script);
    if is_module_entry || script.module_entry_evaluation().is_some() {
        return Ok(None);
    }
    if !script.prepared_dynamic_functions.is_empty()
        || !script.foreign_modules.is_empty()
        || script.foreign_modules.error_tag().is_some()
    {
        return Ok(None);
    }
    // Let pure runtime-free scalar scripts keep the zero-GC scalar fast path.
    if emit::admit_standalone_primitive(script).is_some()
        || emit::admit_standalone_print(script).is_some()
        || emit::runtime_requirement::ClockPrint::admit(script).is_some()
        || emit::admit_standalone_runtime_free(script).is_some()
    {
        return Ok(None);
    }

    let intl_selection = inputs.intl_selection(intl_profile)?;
    let mut prepared_script = script.clone();
    if optimize_for_size {
        strip_builtin_entry_guards(&mut prepared_script);
        scriptw_ir::strip_non_direct_guarded_inlines(&mut prepared_script);
    }
    let audit = ProgramLegacyReflectionAudit::for_program(program, ProgramUse::Standalone);
    let pruned = Arc::new(PrunedBuiltins::for_script_with_goal(
        &prepared_script,
        WasiBuiltinPruning::Static,
        &audit,
        optimize_for_size,
    )?);
    let filter = BuiltinFilter::Pruned(pruned);
    let property_access = if optimize_for_size {
        ProgramPropertyAccess::SharedAll
    } else {
        ProgramPropertyAccess::Inline
    };

    let (r_bytes, p_bytes) = emit_pruned_pair(
        audit,
        &prepared_script,
        &intl_selection,
        &filter,
        property_access,
    )?;
    let Ok(merged) = link::merge_to_host_standalone(&r_bytes, &p_bytes) else {
        return Ok(None);
    };
    let outline_min_sites = if optimize_for_size { Some(2) } else { Some(6) };
    let Ok((compacted, gc_host_imports)) = compact::compact_host_module(&merged, outline_min_sites)
    else {
        return Ok(None);
    };
    let len = compacted.len();
    Ok(Some(WasmArtifact {
        bytes: compacted,
        invariant_note: "direct-js-to-wasm pruned standalone host module",
        debug_dump: format!("module: js-aot-standalone-pruned\nexport func: main\nbytes: {len}"),
        function_sizes: Vec::new(),
        gc_host_imports,
        runtime: None,
        site_map: crate::profile::SiteMap::default(),
    }))
}

fn emit_pruned_pair(
    audit: ProgramLegacyReflectionAudit,
    script: &ScriptIr,
    intl_selection: &scriptw_intl::IntlDataSelection,
    filter: &BuiltinFilter,
    property_access: ProgramPropertyAccess,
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

    let program_emitted = emit::emit_program_module_with_filter(
        script,
        audit,
        ModuleKind::Program(&runtime),
        PromiseRejectionPolicy::default(),
        intl_selection,
        crate::profile::ProfileUse::None,
        property_access,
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
