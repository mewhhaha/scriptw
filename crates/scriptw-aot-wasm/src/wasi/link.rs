//! Pure-Rust single-module linker merging `(R_pruned, P)` into one
//! self-contained WASI Preview 1 module (`exports: ["_start", "memory"]`).
//!
//! Linear memory layout (memory 0):
//! - `0..64`: runtime poll bytes (`DEADLINE_POLL_ADDRESS = 8`, `WEAK_ACTIVITY_ADDRESS = 9`)
//! - `64..96`: WASI scratch (`64..72` iovec, `80..88` nread/nwritten/clock/random, `88` `'\n'`)
//! - `96..4096`: 4,000-byte buffered `stdin` read buffer (strictly below `STATIC_DATA_OFFSET = 4096`)
//! - `4096..`: R static data + transient byte scratch heap.

use std::collections::{BTreeMap, BTreeSet};

use wasm_encoder::reencode::{self, Reencode};
use wasm_encoder::{
    BlockType, CodeSection, ConstExpr, DataCountSection, DataSection, ElementSection, Elements,
    EntityType, ExportKind, ExportSection, Function, FunctionSection, GlobalSection, GlobalType,
    ImportSection, Instruction, MemArg, MemorySection, MemoryType, Module, TagSection, TagType,
    TypeSection, ValType,
};
use wasmparser::{CompositeInnerType, ExternalKind, Operator, Parser, Payload, TypeRef};

use crate::emit::CompletionKind;
use crate::EmitError;

const WASI_IOVEC_ADDR: i32 = 64;
const WASI_RESULT_ADDR: i32 = 80;
const WASI_NEWLINE_ADDR: i32 = 88;
const WASI_STDIN_BUF_ADDR: i32 = 96;
const WASI_STDIN_BUF_LEN: i32 = 4000;

const _: () =
    assert!((WASI_STDIN_BUF_ADDR + WASI_STDIN_BUF_LEN) as u32 <= crate::heap::STATIC_DATA_OFFSET);

pub(super) const UNSUPPORTED_HOST_MODULE: &str = "scriptw_wasi_unsupported";

fn parser() -> Parser {
    let mut p = Parser::new(0);
    p.set_features(crate::runtime_artifact::program_validation_features());
    p
}

fn err(msg: impl std::fmt::Display) -> EmitError {
    EmitError::unsupported(format!("WASI linker failed: {msg}"))
}

fn user_err(msg: impl Into<String>) -> reencode::Error<String> {
    reencode::Error::UserError(msg.into())
}

#[derive(Clone, Debug)]
struct ParsedImport {
    module: String,
    name: String,
    type_index: u32,
}

#[derive(Clone, Debug)]
enum ParsedDataKind {
    Passive,
    Active { memory_index: u32, offset: i32 },
}

#[derive(Clone, Debug)]
struct ParsedData {
    kind: ParsedDataKind,
    bytes: Vec<u8>,
}

struct ParsedModule<'a> {
    types_raw: Vec<wasmparser::RecGroup>,
    type_count: u32,
    func_imports: Vec<ParsedImport>,
    global_imports: Vec<(String, String)>,
    tag_imports: Vec<(String, String, TagType)>,
    func_types: Vec<u32>,
    memories: Vec<MemoryType>,
    tags: Vec<TagType>,
    globals: Vec<wasmparser::Global<'a>>,
    func_exports: BTreeMap<String, u32>,
    global_exports: BTreeMap<String, u32>,
    tag_exports: BTreeMap<String, u32>,
    bodies: Vec<wasmparser::FunctionBody<'a>>,
    data_segments: Vec<ParsedData>,
    has_memory_import: bool,
}

fn parse_module<'a>(bytes: &'a [u8]) -> Result<ParsedModule<'a>, EmitError> {
    let mut types_raw = Vec::new();
    let mut type_count = 0u32;
    let mut func_imports = Vec::new();
    let mut global_imports = Vec::new();
    let mut tag_imports = Vec::new();
    let mut func_types = Vec::new();
    let mut memories = Vec::new();
    let mut tags = Vec::new();
    let mut globals = Vec::new();
    let mut func_exports = BTreeMap::new();
    let mut global_exports = BTreeMap::new();
    let mut tag_exports = BTreeMap::new();
    let mut bodies = Vec::new();
    let mut data_segments = Vec::new();
    let mut has_memory_import = false;

    for payload in parser().parse_all(bytes) {
        match payload.map_err(err)? {
            Payload::TypeSection(reader) => {
                for group in reader {
                    let group = group.map_err(err)?;
                    type_count += group.types().len() as u32;
                    types_raw.push(group);
                }
            }
            Payload::ImportSection(reader) => {
                for import in reader.into_imports() {
                    let import = import.map_err(err)?;
                    match import.ty {
                        TypeRef::Func(ty) | TypeRef::FuncExact(ty) => {
                            func_imports.push(ParsedImport {
                                module: import.module.to_owned(),
                                name: import.name.to_owned(),
                                type_index: ty,
                            });
                        }
                        TypeRef::Global(_) => {
                            global_imports.push((import.module.to_owned(), import.name.to_owned()));
                        }
                        TypeRef::Memory(_) => has_memory_import = true,
                        TypeRef::Tag(tag) => {
                            tag_imports.push((
                                import.module.to_owned(),
                                import.name.to_owned(),
                                TagType::try_from(tag).map_err(err)?,
                            ));
                        }
                        TypeRef::Table(_) => {
                            return Err(err("unexpected table import"));
                        }
                    }
                }
            }
            Payload::FunctionSection(reader) => {
                for ty in reader {
                    func_types.push(ty.map_err(err)?);
                }
            }
            Payload::MemorySection(reader) => {
                for mem in reader {
                    let mem = mem.map_err(err)?;
                    memories.push(MemoryType {
                        minimum: mem.initial,
                        maximum: mem.maximum,
                        memory64: mem.memory64,
                        shared: mem.shared,
                        page_size_log2: mem.page_size_log2,
                    });
                }
            }
            Payload::TagSection(reader) => {
                for tag in reader {
                    tags.push(TagType::try_from(tag.map_err(err)?).map_err(err)?);
                }
            }
            Payload::GlobalSection(reader) => {
                for global in reader {
                    globals.push(global.map_err(err)?);
                }
            }
            Payload::ExportSection(reader) => {
                for export in reader {
                    let export = export.map_err(err)?;
                    match export.kind {
                        ExternalKind::Func | ExternalKind::FuncExact => {
                            func_exports.insert(export.name.to_owned(), export.index);
                        }
                        ExternalKind::Global => {
                            global_exports.insert(export.name.to_owned(), export.index);
                        }
                        ExternalKind::Tag => {
                            tag_exports.insert(export.name.to_owned(), export.index);
                        }
                        _ => {}
                    }
                }
            }
            Payload::CodeSectionEntry(body) => {
                bodies.push(body);
            }
            Payload::DataSection(reader) => {
                for seg in reader {
                    let seg = seg.map_err(err)?;
                    let kind = match seg.kind {
                        wasmparser::DataKind::Passive => ParsedDataKind::Passive,
                        wasmparser::DataKind::Active {
                            memory_index,
                            offset_expr,
                        } => {
                            let mut ops = offset_expr.get_operators_reader();
                            let offset = match ops.read().map_err(err)? {
                                Operator::I32Const { value } => value,
                                other => {
                                    return Err(err(format!(
                                        "unsupported active data offset expr: {other:?}"
                                    )));
                                }
                            };
                            ParsedDataKind::Active {
                                memory_index,
                                offset,
                            }
                        }
                    };
                    data_segments.push(ParsedData {
                        kind,
                        bytes: seg.data.to_vec(),
                    });
                }
            }
            _ => {}
        }
    }

    Ok(ParsedModule {
        types_raw,
        type_count,
        func_imports,
        global_imports,
        tag_imports,
        func_types,
        memories,
        tags,
        globals,
        func_exports,
        global_exports,
        tag_exports,
        bodies,
        data_segments,
        has_memory_import,
    })
}

/// Extract the concrete GC array type index from `byte_array_allocate`'s return
/// signature `(param i32) (result (ref null $ByteArray))`.
fn find_byte_array_type(
    groups: &[wasmparser::RecGroup],
    func_type_idx: u32,
) -> Result<u32, EmitError> {
    let mut idx = 0u32;
    for group in groups {
        for sub in group.types() {
            if idx == func_type_idx {
                if let CompositeInnerType::Func(func) = &sub.composite_type.inner {
                    if let [wasmparser::ValType::Ref(rt)] = func.results() {
                        if let wasmparser::HeapType::Concrete(unpacked) = rt.heap_type() {
                            if let wasmparser::UnpackedIndex::Module(arr_idx) = unpacked {
                                return Ok(arr_idx);
                            }
                        }
                    }
                }
            }
            idx += 1;
        }
    }
    Err(err(format!(
        "byte_array_allocate type {func_type_idx} did not return a concrete array ref"
    )))
}

struct IdentityReencoder;
impl Reencode for IdentityReencoder {
    type Error = String;
}

struct BodyRemapper<'a> {
    func_map: &'a [u32],
    global_map: &'a [u32],
    tag_map: &'a [u32],
    data_offset: u32,
    ref_funcs: &'a mut BTreeSet<u32>,
}

impl Reencode for BodyRemapper<'_> {
    type Error = String;

    fn function_index(&mut self, func: u32) -> Result<u32, reencode::Error<String>> {
        self.func_map
            .get(func as usize)
            .copied()
            .ok_or_else(|| user_err(format!("out-of-range function index {func}")))
    }

    fn global_index(&mut self, global: u32) -> Result<u32, reencode::Error<String>> {
        self.global_map
            .get(global as usize)
            .copied()
            .ok_or_else(|| user_err(format!("out-of-range global index {global}")))
    }

    fn tag_index(&mut self, tag: u32) -> Result<u32, reencode::Error<String>> {
        self.tag_map
            .get(tag as usize)
            .copied()
            .ok_or_else(|| user_err(format!("out-of-range tag index {tag}")))
    }

    fn data_index(&mut self, data: u32) -> Result<u32, reencode::Error<String>> {
        Ok(data + self.data_offset)
    }

    fn instruction<'a>(
        &mut self,
        arg: Operator<'a>,
    ) -> Result<Instruction<'a>, reencode::Error<String>> {
        if let Operator::RefFunc { function_index } = arg {
            let mapped = self.function_index(function_index)?;
            self.ref_funcs.insert(mapped);
            return Ok(Instruction::RefFunc(mapped));
        }
        reencode::utils::instruction(self, arg)
    }
}

/// Wrap an already runtime-free standalone module (which exports `main`) in a
/// WASI `_start () -> ()` entry point.
pub(super) fn wrap_standalone_to_wasi(standalone_bytes: &[u8]) -> Result<Vec<u8>, EmitError> {
    let parsed = parse_module(standalone_bytes)?;
    if !parsed.func_imports.is_empty() || !parsed.tag_imports.is_empty() {
        return Err(err("standalone runtime-free module had unexpected imports"));
    }
    let main_idx = *parsed
        .func_exports
        .get("main")
        .ok_or_else(|| err("standalone module missing `main` export"))?;

    let mut types = TypeSection::new();
    let mut id_re = IdentityReencoder;
    for group in &parsed.types_raw {
        reencode::utils::parse_recursive_type_group(&mut id_re, types.ty(), group.clone())
            .map_err(err)?;
    }
    let start_type = parsed.type_count;
    types.ty().function([], []);

    let mut functions = FunctionSection::new();
    for &ty in &parsed.func_types {
        functions.function(ty);
    }
    let start_func_idx = parsed.func_types.len() as u32;
    functions.function(start_type);

    let mut exports = ExportSection::new();
    exports.export("_start", ExportKind::Func, start_func_idx);

    let mut code = CodeSection::new();
    let mut ref_funcs = BTreeSet::new();
    let func_map: Vec<u32> = (0..parsed.func_types.len() as u32).collect();
    let global_map: Vec<u32> = (0..parsed.globals.len() as u32).collect();
    let tag_map: Vec<u32> = (0..parsed.tags.len() as u32).collect();
    for body in &parsed.bodies {
        let mut remapper = BodyRemapper {
            func_map: &func_map,
            global_map: &global_map,
            tag_map: &tag_map,
            data_offset: 0,
            ref_funcs: &mut ref_funcs,
        };
        reencode::utils::parse_function_body(&mut remapper, &mut code, body.clone())
            .map_err(err)?;
    }
    // _start calls main() and drops (tag, scalar, ref, kind, target)
    let mut start = Function::new([]);
    start.instruction(&Instruction::Call(main_idx));
    start.instruction(&Instruction::Drop);
    start.instruction(&Instruction::Drop);
    start.instruction(&Instruction::Drop);
    start.instruction(&Instruction::Drop);
    start.instruction(&Instruction::Drop);
    start.instruction(&Instruction::End);
    code.function(&start);

    let mut module = Module::new();
    module.section(&types).section(&functions);
    if !parsed.tags.is_empty() {
        let mut tags = TagSection::new();
        for &tag in &parsed.tags {
            tags.tag(tag);
        }
        module.section(&tags);
    }
    if !parsed.globals.is_empty() {
        let mut globals = GlobalSection::new();
        for g in &parsed.globals {
            reencode::utils::parse_global(&mut id_re, &mut globals, g.clone()).map_err(err)?;
        }
        module.section(&globals);
    }
    module.section(&exports);
    if !ref_funcs.is_empty() {
        let mut elems = ElementSection::new();
        let funcs: Vec<u32> = ref_funcs.into_iter().collect();
        elems.declared(Elements::Functions(funcs.into()));
        module.section(&elems);
    }
    if !parsed.data_segments.is_empty() {
        module.section(&DataCountSection {
            count: parsed.data_segments.len() as u32,
        });
    }
    module.section(&code);
    if !parsed.data_segments.is_empty() {
        let mut data = DataSection::new();
        for seg in &parsed.data_segments {
            match seg.kind {
                ParsedDataKind::Passive => {
                    data.passive(seg.bytes.iter().copied());
                }
                ParsedDataKind::Active {
                    memory_index,
                    offset,
                } => {
                    data.active(
                        memory_index,
                        &ConstExpr::i32_const(offset),
                        seg.bytes.iter().copied(),
                    );
                }
            }
        }
        module.section(&data);
    }
    Ok(module.finish())
}

/// The merged module cannot use the linked runtime's source compiler,
/// Intl provider, or shared agent resources. Mark these imports before DCE
/// so a dead builtin does not disqualify an otherwise standalone program.
fn standalone_host_callback(module: &str, name: &str) -> bool {
    use crate::GcHostImport::*;

    if module != crate::HOST_IMPORT_MODULE || name == crate::module::HOST_IMPORT_AGENT_CALL {
        return false;
    }
    let Some(&callback) = crate::GcHostImport::ALL
        .iter()
        .find(|row| row.name() == name)
    else {
        // Fixed scalar callbacks (print, clocks, math, etc.).
        return true;
    };
    match callback {
        CollectGc
        | ByteArrayAllocate
        | WeakEntryPut
        | WeakMapRegisterTable
        | WeakEntryHas
        | WeakEntryDelete
        | WeakRefAllocate
        | WeakRefDeref
        | WeakJobFinish
        | FinalizationTrack
        | FinalizationNextRegistry
        | FinalizationCellAllocate
        | FinalizationTargetAlive
        | FinalizationTokenMatches
        | FinalizationCellRemove
        | ReportCleanupException => true,
        CompileDynamicFunction
        | CompileGlobalScript
        | CompileDirectEval
        | IntlProviderCall
        | SystemTimeZoneSnapshot
        | SharedBufferAllocate
        | SharedBufferSameBacking
        | SharedBufferBase
        | SharedBufferLength
        | SharedBufferMaximum
        | SharedBufferGrowable
        | SharedBufferGrow
        | SharedBufferWait
        | AgentBroadcastResource
        | AgentReceiveResource
        | RegisterAsyncWaiter
        | NotifyAsyncWaiters => false,
    }
}

/// Merge `R_pruned` and `P` into a single WASI Preview 1 module.
pub(super) fn merge_to_wasi(
    r_bytes: &[u8],
    p_bytes: &[u8],
    names: Option<&mut super::attribution::FunctionNames>,
) -> Result<Vec<u8>, EmitError> {
    let r = parse_module(r_bytes)?;
    let p = parse_module(p_bytes)?;

    if r.memories.is_empty() {
        return Err(err("pruned runtime has no defined linear memory"));
    }
    if r.memories[0].shared {
        return Err(err(
            "WASI target does not support shared memory / Atomics yet",
        ));
    }

    // --- 1. Types: R_pruned owns the un-retired [0 .. r.type_count) prefix
    // (shared GC rec group + core helper signatures), while P appends
    // [r.type_count .. p.type_count) (program helpers + foreign module ABI).
    // P's trailing_types pass retires unused standalone slots in-place without
    // shifting indices, so taking [0..r.type_count) from R and [r.type_count..p.type_count)
    // from P preserves every live type index for both modules without remapping. ---
    if p.type_count < r.type_count {
        return Err(err(format!(
            "P type count ({}) is smaller than R_pruned type count ({})",
            p.type_count, r.type_count
        )));
    }
    let mut types = TypeSection::new();
    let mut id_re = IdentityReencoder;
    for group in &r.types_raw {
        reencode::utils::parse_recursive_type_group(&mut id_re, types.ty(), group.clone())
            .map_err(err)?;
    }
    let mut p_cursor = 0u32;
    for group in &p.types_raw {
        let len = group.types().len() as u32;
        if p_cursor >= r.type_count {
            reencode::utils::parse_recursive_type_group(&mut id_re, types.ty(), group.clone())
                .map_err(err)?;
        } else if p_cursor + len > r.type_count {
            return Err(err(format!(
                "P rec group ({p_cursor}..{}) straddles R_pruned type boundary {}",
                p_cursor + len,
                r.type_count
            )));
        }
        p_cursor += len;
    }
    let mut next_type = p.type_count;
    let ty_fd_io = next_type;
    next_type += 1;
    types.ty().function(
        [ValType::I32, ValType::I32, ValType::I32, ValType::I32],
        [ValType::I32],
    );
    let ty_clock = next_type;
    next_type += 1;
    types
        .ty()
        .function([ValType::I32, ValType::I64, ValType::I32], [ValType::I32]);
    let ty_random = next_type;
    next_type += 1;
    types
        .ty()
        .function([ValType::I32, ValType::I32], [ValType::I32]);
    let ty_proc_exit = next_type;
    next_type += 1;
    types.ty().function([ValType::I32], []);
    let ty_start = next_type;
    types.ty().function([], []);

    // --- 2. Classify all non-runtime host/foreign function imports from R and P ---
    // WASI imports always occupy merged function indices 0..5.
    const FN_FD_WRITE: u32 = 0;
    const FN_FD_READ: u32 = 1;
    const FN_CLOCK_TIME_GET: u32 = 2;
    const FN_RANDOM_GET: u32 = 3;
    const FN_PROC_EXIT: u32 = 4;

    let mut imports = ImportSection::new();
    imports.import(
        "wasi_snapshot_preview1",
        "fd_write",
        EntityType::Function(ty_fd_io),
    );
    imports.import(
        "wasi_snapshot_preview1",
        "fd_read",
        EntityType::Function(ty_fd_io),
    );
    imports.import(
        "wasi_snapshot_preview1",
        "clock_time_get",
        EntityType::Function(ty_clock),
    );
    imports.import(
        "wasi_snapshot_preview1",
        "random_get",
        EntityType::Function(ty_random),
    );
    imports.import(
        "wasi_snapshot_preview1",
        "proc_exit",
        EntityType::Function(ty_proc_exit),
    );

    // Track unsupported host imports (imported under `UNSUPPORTED_HOST_MODULE` so
    // DCE strips them if unused, and fails clearly if actually reachable!).
    let mut unsupported_imports: BTreeMap<(String, String), (u32, u32)> = BTreeMap::new();
    let mut next_import_func = 5u32;

    // Collect deduplicated defined WASI adapter specs: (module, name) -> type_index
    let mut adapter_specs: BTreeMap<(String, String), u32> = BTreeMap::new();
    let is_supported_adapter = |module: &str, name: &str| -> bool {
        (module == "scriptw_host"
            && matches!(
                name,
                "print_line_utf8"
                    | "wall_clock_millis"
                    | "monotonic_clock_nanos"
                    | "random_f64"
                    | "byte_array_allocate"
                    | "agent_can_suspend"
                    | "collect_gc"
                    | "weak_job_finish"
                    | "report_cleanup_exception"
                    | "reject_runtime_semantics"
            ))
            || (module == "stdio" && name == "read_byte")
    };

    for imp in r.func_imports.iter().chain(p.func_imports.iter()) {
        if imp.module == crate::RUNTIME_IMPORT_NAMESPACE {
            continue;
        }
        let key = (imp.module.clone(), imp.name.clone());
        if is_supported_adapter(&imp.module, &imp.name) {
            adapter_specs.entry(key).or_insert(imp.type_index);
        } else if !unsupported_imports.contains_key(&key) {
            let idx = next_import_func;
            next_import_func += 1;
            let label = format!("{}.{}", imp.module, imp.name);
            imports.import(
                UNSUPPORTED_HOST_MODULE,
                &label,
                EntityType::Function(imp.type_index),
            );
            unsupported_imports.insert(key, (idx, imp.type_index));
        }
    }

    // --- 2b. Tags: resolve P's runtime tag imports to R's defined tags; any
    // non-runtime tag imports become unsupported marker imports (DCE-able if unused). ---
    if !r.tag_imports.is_empty() {
        return Err(err("R_pruned had unexpected tag imports"));
    }
    let mut unsupported_tag_imports: BTreeMap<(String, String), u32> = BTreeMap::new();
    let mut next_import_tag = 0u32;
    for (module, name, tag_ty) in &p.tag_imports {
        if module == crate::RUNTIME_IMPORT_NAMESPACE {
            continue;
        }
        let key = (module.clone(), name.clone());
        if !unsupported_tag_imports.contains_key(&key) {
            let idx = next_import_tag;
            next_import_tag += 1;
            let label = format!("{module}.{name}");
            imports.import(UNSUPPORTED_HOST_MODULE, &label, EntityType::Tag(*tag_ty));
            unsupported_tag_imports.insert(key, idx);
        }
    }
    let r_tags_start = next_import_tag;
    let p_tags_start = r_tags_start + r.tags.len() as u32;
    let r_tag_map: Vec<u32> = (0..r.tags.len() as u32).map(|i| r_tags_start + i).collect();
    let mut r_export_tag_merged = BTreeMap::new();
    for (name, &old_idx) in &r.tag_exports {
        let mapped = *r_tag_map
            .get(old_idx as usize)
            .ok_or_else(|| err(format!("R tag export {name} index {old_idx} out of range")))?;
        r_export_tag_merged.insert(name.as_str(), mapped);
    }
    let mut p_tag_map = Vec::with_capacity(p.tag_imports.len() + p.tags.len());
    for (module, name, _) in &p.tag_imports {
        if module == crate::RUNTIME_IMPORT_NAMESPACE {
            let target = *r_export_tag_merged.get(name.as_str()).ok_or_else(|| {
                err(format!(
                    "P imports tag scriptw_runtime.{name} which R_pruned did not export"
                ))
            })?;
            p_tag_map.push(target);
        } else {
            let key = (module.clone(), name.clone());
            let idx = *unsupported_tag_imports
                .get(&key)
                .ok_or_else(|| err(format!("unresolved tag import {module}.{name}")))?;
            p_tag_map.push(idx);
        }
    }
    for i in 0..p.tags.len() as u32 {
        p_tag_map.push(p_tags_start + i);
    }
    let mut tag_section = TagSection::new();
    for &tag in r.tags.iter().chain(p.tags.iter()) {
        tag_section.tag(tag);
    }

    // --- 3. Assign merged function indices ---
    // Layout:
    //   [0..next_import_func)                          : WASI imports + unsupported marker imports
    //   [adapters_start .. r_defs_start)               : inline WASI adapter functions
    //   [r_defs_start .. p_defs_start)                 : R_pruned defined functions
    //   [p_defs_start .. start_func_idx)               : P defined functions
    //   [start_func_idx]                               : _start () -> ()
    let mut adapter_indices: BTreeMap<(String, String), u32> = BTreeMap::new();
    let mut next_def_func = next_import_func;
    let mut functions = FunctionSection::new();
    for (key, &ty) in &adapter_specs {
        adapter_indices.insert(key.clone(), next_def_func);
        functions.function(ty);
        next_def_func += 1;
    }

    let r_defs_start = next_def_func;
    for &ty in &r.func_types {
        functions.function(ty);
    }
    next_def_func += r.func_types.len() as u32;

    let p_defs_start = next_def_func;
    for &ty in &p.func_types {
        functions.function(ty);
    }
    next_def_func += p.func_types.len() as u32;

    let start_func_idx = next_def_func;
    functions.function(ty_start);

    if let Some(names) = names {
        names.record(
            r_bytes,
            "runtime",
            r.func_imports.len() as u32,
            r_defs_start,
        )?;
        names.record(
            p_bytes,
            "program",
            p.func_imports.len() as u32,
            p_defs_start,
        )?;
        for ((module, name), index) in &adapter_indices {
            names.insert(*index, format!("adapter::{module}.{name}"));
        }
    }

    // Build function index maps for R and P.
    let resolve_host = |module: &str, name: &str| -> Result<u32, EmitError> {
        let key = (module.to_owned(), name.to_owned());
        if let Some(&idx) = adapter_indices.get(&key) {
            return Ok(idx);
        }
        if let Some(&(idx, _)) = unsupported_imports.get(&key) {
            return Ok(idx);
        }
        Err(err(format!("unresolved host import {module}.{name}")))
    };

    let mut r_func_map = Vec::with_capacity(r.func_imports.len() + r.func_types.len());
    for imp in &r.func_imports {
        r_func_map.push(resolve_host(&imp.module, &imp.name)?);
    }
    for i in 0..r.func_types.len() as u32 {
        r_func_map.push(r_defs_start + i);
    }

    let mut r_export_func_merged = BTreeMap::new();
    for (name, &old_idx) in &r.func_exports {
        let mapped = *r_func_map
            .get(old_idx as usize)
            .ok_or_else(|| err(format!("R export {name} index {old_idx} out of range")))?;
        r_export_func_merged.insert(name.as_str(), mapped);
    }

    let mut p_func_map = Vec::with_capacity(p.func_imports.len() + p.func_types.len());
    for imp in &p.func_imports {
        if imp.module == crate::RUNTIME_IMPORT_NAMESPACE {
            let target = *r_export_func_merged.get(imp.name.as_str()).ok_or_else(|| {
                err(format!(
                    "P imports scriptw_runtime.{} which R_pruned did not export",
                    imp.name
                ))
            })?;
            p_func_map.push(target);
        } else {
            p_func_map.push(resolve_host(&imp.module, &imp.name)?);
        }
    }
    for i in 0..p.func_types.len() as u32 {
        p_func_map.push(p_defs_start + i);
    }

    let p_main_old = *p
        .func_exports
        .get("main")
        .ok_or_else(|| err("P missing `main` export"))?;
    let p_main = p_func_map[p_main_old as usize];

    // --- 4. Globals ---
    // [0..r_globals)           : R_pruned defined globals
    // [r_globals, r_globals+1] : WASI stdin cursor & length globals
    // [r_globals+2 ..)         : P defined globals
    if !r.global_imports.is_empty() {
        return Err(err("R_pruned had unexpected global imports"));
    }
    let r_global_count = r.globals.len() as u32;
    let stdin_cursor_global = r_global_count;
    let stdin_len_global = r_global_count + 1;
    let p_globals_start = r_global_count + 2;

    let r_global_map: Vec<u32> = (0..r_global_count).collect();
    let mut p_global_map = Vec::with_capacity(p.global_imports.len() + p.globals.len());
    for (module, name) in &p.global_imports {
        if module != crate::RUNTIME_IMPORT_NAMESPACE {
            return Err(err(format!("unexpected P global import {module}.{name}")));
        }
        let target = *r.global_exports.get(name).ok_or_else(|| {
            err(format!(
                "P imports global scriptw_runtime.{name} not exported by R_pruned"
            ))
        })?;
        p_global_map.push(target);
    }
    for i in 0..p.globals.len() as u32 {
        p_global_map.push(p_globals_start + i);
    }

    let mut globals = GlobalSection::new();
    let mut ref_funcs = BTreeSet::new();
    for g in &r.globals {
        let mut remapper = BodyRemapper {
            func_map: &r_func_map,
            global_map: &r_global_map,
            tag_map: &r_tag_map,
            data_offset: 0,
            ref_funcs: &mut ref_funcs,
        };
        reencode::utils::parse_global(&mut remapper, &mut globals, g.clone()).map_err(err)?;
    }
    let i32_mut = GlobalType {
        val_type: ValType::I32,
        mutable: true,
        shared: false,
    };
    globals.global(i32_mut, &ConstExpr::i32_const(0));
    globals.global(i32_mut, &ConstExpr::i32_const(0));
    for g in &p.globals {
        let mut remapper = BodyRemapper {
            func_map: &p_func_map,
            global_map: &p_global_map,
            tag_map: &p_tag_map,
            data_offset: r.data_segments.len() as u32,
            ref_funcs: &mut ref_funcs,
        };
        reencode::utils::parse_global(&mut remapper, &mut globals, g.clone()).map_err(err)?;
    }

    // --- 5. Memory ---
    let mut mem = r.memories[0];
    if let Some(p_mem) = p.memories.first() {
        mem.minimum = mem.minimum.max(p_mem.minimum);
    }
    let mut memories = MemorySection::new();
    memories.memory(mem);

    // --- 6. Exports ---
    let mut exports = ExportSection::new();
    exports.export("memory", ExportKind::Memory, 0);
    exports.export("_start", ExportKind::Func, start_func_idx);

    // --- 7. Code Section ---
    let mut code = CodeSection::new();
    for ((module, name), &ty) in &adapter_specs {
        let body = build_wasi_adapter(
            module,
            name,
            ty,
            &r.types_raw,
            FN_FD_WRITE,
            FN_FD_READ,
            FN_CLOCK_TIME_GET,
            FN_RANDOM_GET,
            FN_PROC_EXIT,
            stdin_cursor_global,
            stdin_len_global,
        )?;
        code.function(&body);
    }

    for body in &r.bodies {
        let mut remapper = BodyRemapper {
            func_map: &r_func_map,
            global_map: &r_global_map,
            tag_map: &r_tag_map,
            data_offset: 0,
            ref_funcs: &mut ref_funcs,
        };
        reencode::utils::parse_function_body(&mut remapper, &mut code, body.clone())
            .map_err(err)?;
    }

    let r_data_count = r.data_segments.len() as u32;
    for body in &p.bodies {
        let mut remapper = BodyRemapper {
            func_map: &p_func_map,
            global_map: &p_global_map,
            tag_map: &p_tag_map,
            data_offset: r_data_count,
            ref_funcs: &mut ref_funcs,
        };
        reencode::utils::parse_function_body(&mut remapper, &mut code, body.clone())
            .map_err(err)?;
    }

    // _start () -> ()
    let mut start = Function::new([(1, ValType::I32)]);
    start.instruction(&Instruction::Call(p_main));
    // Stack top-to-bottom: target (i32), kind (i32), ref (eqref), scalar (i64), tag (i32)
    start.instruction(&Instruction::Drop); // target
    start.instruction(&Instruction::LocalSet(0)); // kind
    start.instruction(&Instruction::Drop); // ref
    start.instruction(&Instruction::Drop); // scalar
    start.instruction(&Instruction::Drop); // tag
    start.instruction(&Instruction::LocalGet(0));
    start.instruction(&Instruction::I32Const(CompletionKind::Throw.code() as i32));
    start.instruction(&Instruction::I32Eq);
    start.instruction(&Instruction::If(BlockType::Empty));
    start.instruction(&Instruction::I32Const(1));
    start.instruction(&Instruction::Call(FN_PROC_EXIT));
    start.instruction(&Instruction::Unreachable);
    start.instruction(&Instruction::End);
    start.instruction(&Instruction::End);
    code.function(&start);

    // --- 8. Data Section (R segments followed by P segments) ---
    let total_data = r.data_segments.len() + p.data_segments.len();
    let mut data = DataSection::new();
    for seg in r.data_segments.iter().chain(p.data_segments.iter()) {
        match seg.kind {
            ParsedDataKind::Passive => {
                data.passive(seg.bytes.iter().copied());
            }
            ParsedDataKind::Active {
                memory_index,
                offset,
            } => {
                data.active(
                    memory_index,
                    &ConstExpr::i32_const(offset),
                    seg.bytes.iter().copied(),
                );
            }
        }
    }

    // --- 9. Assemble merged module ---
    let mut module = Module::new();
    module
        .section(&types)
        .section(&imports)
        .section(&functions)
        .section(&memories);
    if tag_section.len() > 0 {
        module.section(&tag_section);
    }
    module.section(&globals).section(&exports);
    if !ref_funcs.is_empty() {
        let mut elems = ElementSection::new();
        let funcs: Vec<u32> = ref_funcs.into_iter().collect();
        elems.declared(Elements::Functions(funcs.into()));
        module.section(&elems);
    }
    if total_data > 0 {
        module.section(&DataCountSection {
            count: total_data as u32,
        });
    }
    module.section(&code);
    if total_data > 0 {
        module.section(&data);
    }
    Ok(module.finish())
}

/// Merge `R_pruned` and `P` into a single self-contained host module that
/// imports only live `scriptw_host.*` callbacks (no `scriptw_runtime` imports,
/// no WASI adapters) and exports `memory`, `main`, and diagnostic globals for
/// `EmbeddedRuntime` / `scriptw-run`.
pub(super) fn merge_to_host_standalone(
    r_bytes: &[u8],
    p_bytes: &[u8],
) -> Result<Vec<u8>, EmitError> {
    let r = parse_module(r_bytes)?;
    let p = parse_module(p_bytes)?;

    if r.memories.is_empty() {
        return Err(err("pruned runtime has no defined linear memory"));
    }
    // BodyRemapper preserves memory indices. Both halves must use the
    // same private memory at index zero, with no imported/shared backing.
    if r.has_memory_import
        || p.has_memory_import
        || r.memories.len() != 1
        || p.memories.len() > 1
        || r.memories.iter().chain(&p.memories).any(|m| m.shared)
    {
        return Err(err("standalone host requires a single private memory"));
    }
    if !r.tag_imports.is_empty() || !r.global_imports.is_empty() {
        return Err(err("pruned runtime had unexpected tag or global imports"));
    }
    if p.type_count < r.type_count {
        return Err(err(format!(
            "P type count ({}) is smaller than R_pruned type count ({})",
            p.type_count, r.type_count
        )));
    }

    // --- 1. Types: R_pruned owns [0..r.type_count), P appends [r.type_count..p.type_count) ---
    let mut types = TypeSection::new();
    let mut id_re = IdentityReencoder;
    for group in &r.types_raw {
        reencode::utils::parse_recursive_type_group(&mut id_re, types.ty(), group.clone())
            .map_err(err)?;
    }
    let mut p_cursor = 0u32;
    for group in &p.types_raw {
        let len = group.types().len() as u32;
        if p_cursor >= r.type_count {
            reencode::utils::parse_recursive_type_group(&mut id_re, types.ty(), group.clone())
                .map_err(err)?;
        } else if p_cursor + len > r.type_count {
            return Err(err(format!(
                "P rec group ({p_cursor}..{}) straddles R_pruned type boundary {}",
                p_cursor + len,
                r.type_count
            )));
        }
        p_cursor += len;
    }

    // --- 2. Classify non-runtime imports ---
    let mut imports = ImportSection::new();
    let mut host_import_indices: BTreeMap<(String, String), u32> = BTreeMap::new();
    let mut next_import_func = 0u32;
    for imp in r.func_imports.iter().chain(p.func_imports.iter()) {
        if imp.module == crate::RUNTIME_IMPORT_NAMESPACE {
            continue;
        }
        let key = (imp.module.clone(), imp.name.clone());
        if host_import_indices.contains_key(&key) {
            continue;
        }
        let idx = next_import_func;
        next_import_func += 1;
        if standalone_host_callback(&imp.module, &imp.name) {
            imports.import(&imp.module, &imp.name, EntityType::Function(imp.type_index));
        } else {
            let label = format!("{}.{}", imp.module, imp.name);
            imports.import(
                UNSUPPORTED_HOST_MODULE,
                &label,
                EntityType::Function(imp.type_index),
            );
        }
        host_import_indices.insert(key, idx);
    }

    // --- 2b. Tags ---
    let mut unsupported_tag_imports: BTreeMap<(String, String), u32> = BTreeMap::new();
    let mut next_import_tag = 0u32;
    for (module, name, tag_ty) in &p.tag_imports {
        if module == crate::RUNTIME_IMPORT_NAMESPACE {
            continue;
        }
        let key = (module.clone(), name.clone());
        if !unsupported_tag_imports.contains_key(&key) {
            let idx = next_import_tag;
            next_import_tag += 1;
            let label = format!("{module}.{name}");
            imports.import(UNSUPPORTED_HOST_MODULE, &label, EntityType::Tag(*tag_ty));
            unsupported_tag_imports.insert(key, idx);
        }
    }
    let r_tags_start = next_import_tag;
    let p_tags_start = r_tags_start + r.tags.len() as u32;
    let r_tag_map: Vec<u32> = (0..r.tags.len() as u32).map(|i| r_tags_start + i).collect();
    let mut r_export_tag_merged = BTreeMap::new();
    for (name, &old_idx) in &r.tag_exports {
        let mapped = *r_tag_map
            .get(old_idx as usize)
            .ok_or_else(|| err(format!("R tag export {name} index {old_idx} out of range")))?;
        r_export_tag_merged.insert(name.as_str(), mapped);
    }
    let mut p_tag_map = Vec::with_capacity(p.tag_imports.len() + p.tags.len());
    for (module, name, _) in &p.tag_imports {
        if module == crate::RUNTIME_IMPORT_NAMESPACE {
            let target = *r_export_tag_merged.get(name.as_str()).ok_or_else(|| {
                err(format!(
                    "P imports tag scriptw_runtime.{name} which R_pruned did not export"
                ))
            })?;
            p_tag_map.push(target);
        } else {
            let key = (module.clone(), name.clone());
            let idx = *unsupported_tag_imports
                .get(&key)
                .ok_or_else(|| err(format!("unresolved tag import {module}.{name}")))?;
            p_tag_map.push(idx);
        }
    }
    for i in 0..p.tags.len() as u32 {
        p_tag_map.push(p_tags_start + i);
    }
    let mut tag_section = TagSection::new();
    for &tag in r.tags.iter().chain(p.tags.iter()) {
        tag_section.tag(tag);
    }

    // --- 3. Functions ---
    let mut functions = FunctionSection::new();
    let r_defs_start = next_import_func;
    for &ty in &r.func_types {
        functions.function(ty);
    }
    let p_defs_start = r_defs_start + r.func_types.len() as u32;
    for &ty in &p.func_types {
        functions.function(ty);
    }

    let resolve_host = |module: &str, name: &str| -> Result<u32, EmitError> {
        let key = (module.to_owned(), name.to_owned());
        host_import_indices
            .get(&key)
            .copied()
            .ok_or_else(|| err(format!("unresolved host import {module}.{name}")))
    };

    let mut r_func_map = Vec::with_capacity(r.func_imports.len() + r.func_types.len());
    for imp in &r.func_imports {
        r_func_map.push(resolve_host(&imp.module, &imp.name)?);
    }
    for i in 0..r.func_types.len() as u32 {
        r_func_map.push(r_defs_start + i);
    }

    let mut r_export_func_merged = BTreeMap::new();
    for (name, &old_idx) in &r.func_exports {
        let mapped = *r_func_map
            .get(old_idx as usize)
            .ok_or_else(|| err(format!("R export {name} index {old_idx} out of range")))?;
        r_export_func_merged.insert(name.as_str(), mapped);
    }

    let mut p_func_map = Vec::with_capacity(p.func_imports.len() + p.func_types.len());
    for imp in &p.func_imports {
        if imp.module == crate::RUNTIME_IMPORT_NAMESPACE {
            let target = *r_export_func_merged.get(imp.name.as_str()).ok_or_else(|| {
                err(format!(
                    "P imports scriptw_runtime.{} which R_pruned did not export",
                    imp.name
                ))
            })?;
            p_func_map.push(target);
        } else {
            p_func_map.push(resolve_host(&imp.module, &imp.name)?);
        }
    }
    for i in 0..p.func_types.len() as u32 {
        p_func_map.push(p_defs_start + i);
    }

    let p_main_old = *p
        .func_exports
        .get("main")
        .ok_or_else(|| err("P missing `main` export"))?;
    let p_main = p_func_map[p_main_old as usize];

    // --- 4. Globals ---
    let r_global_count = r.globals.len() as u32;
    let p_globals_start = r_global_count;
    let r_global_map: Vec<u32> = (0..r_global_count).collect();
    let mut p_global_map = Vec::with_capacity(p.global_imports.len() + p.globals.len());
    for (module, name) in &p.global_imports {
        if module != crate::RUNTIME_IMPORT_NAMESPACE {
            return Err(err(format!("unexpected P global import {module}.{name}")));
        }
        let target = *r.global_exports.get(name).ok_or_else(|| {
            err(format!(
                "P imports global scriptw_runtime.{name} not exported by R_pruned"
            ))
        })?;
        p_global_map.push(target);
    }
    for i in 0..p.globals.len() as u32 {
        p_global_map.push(p_globals_start + i);
    }

    let mut globals = GlobalSection::new();
    let mut ref_funcs = BTreeSet::new();
    for g in &r.globals {
        let mut remapper = BodyRemapper {
            func_map: &r_func_map,
            global_map: &r_global_map,
            tag_map: &r_tag_map,
            data_offset: 0,
            ref_funcs: &mut ref_funcs,
        };
        reencode::utils::parse_global(&mut remapper, &mut globals, g.clone()).map_err(err)?;
    }
    for g in &p.globals {
        let mut remapper = BodyRemapper {
            func_map: &p_func_map,
            global_map: &p_global_map,
            tag_map: &p_tag_map,
            data_offset: r.data_segments.len() as u32,
            ref_funcs: &mut ref_funcs,
        };
        reencode::utils::parse_global(&mut remapper, &mut globals, g.clone()).map_err(err)?;
    }

    // --- 5. Memory ---
    let mut mem = r.memories[0];
    if let Some(p_mem) = p.memories.first() {
        mem.minimum = mem.minimum.max(p_mem.minimum);
    }
    let mut memories = MemorySection::new();
    memories.memory(mem);

    // --- 6. Exports ---
    let mut exports = ExportSection::new();
    exports.export("memory", ExportKind::Memory, 0);
    exports.export("main", ExportKind::Func, p_main);
    exports.export(crate::STANDALONE_MAIN_EXPORT, ExportKind::Func, p_main);
    for name in [
        crate::GLOBAL_SCRIPT_PRELUDE_PHASE_EXPORT,
        crate::MODULE_EVALUATION_STATUS_EXPORT,
    ] {
        if let Some(&old_idx) = p.global_exports.get(name) {
            if let Some(&mapped) = p_global_map.get(old_idx as usize) {
                exports.export(name, ExportKind::Global, mapped);
            }
        }
    }
    for name in [
        "throw_error_name",
        "throw_error_message",
        "throw_error_constructor_name",
    ] {
        if let Some(&old_idx) = r.global_exports.get(name) {
            if let Some(&mapped) = r_global_map.get(old_idx as usize) {
                exports.export(name, ExportKind::Global, mapped);
            }
        }
    }

    // --- 7. Code ---
    let mut code = CodeSection::new();
    for body in &r.bodies {
        let mut remapper = BodyRemapper {
            func_map: &r_func_map,
            global_map: &r_global_map,
            tag_map: &r_tag_map,
            data_offset: 0,
            ref_funcs: &mut ref_funcs,
        };
        reencode::utils::parse_function_body(&mut remapper, &mut code, body.clone())
            .map_err(err)?;
    }
    let r_data_count = r.data_segments.len() as u32;
    for body in &p.bodies {
        let mut remapper = BodyRemapper {
            func_map: &p_func_map,
            global_map: &p_global_map,
            tag_map: &p_tag_map,
            data_offset: r_data_count,
            ref_funcs: &mut ref_funcs,
        };
        reencode::utils::parse_function_body(&mut remapper, &mut code, body.clone())
            .map_err(err)?;
    }

    // --- 8. Data ---
    let total_data = r.data_segments.len() + p.data_segments.len();
    let mut data = DataSection::new();
    for seg in r.data_segments.iter().chain(p.data_segments.iter()) {
        match seg.kind {
            ParsedDataKind::Passive => {
                data.passive(seg.bytes.iter().copied());
            }
            ParsedDataKind::Active {
                memory_index,
                offset,
            } => {
                data.active(
                    memory_index,
                    &ConstExpr::i32_const(offset),
                    seg.bytes.iter().copied(),
                );
            }
        }
    }

    // --- 9. Assemble ---
    let mut module = Module::new();
    module.section(&types);
    if imports.len() > 0 {
        module.section(&imports);
    }
    module.section(&functions).section(&memories);
    if tag_section.len() > 0 {
        module.section(&tag_section);
    }
    module.section(&globals).section(&exports);
    if !ref_funcs.is_empty() {
        let mut elems = ElementSection::new();
        let funcs: Vec<u32> = ref_funcs.into_iter().collect();
        elems.declared(Elements::Functions(funcs.into()));
        module.section(&elems);
    }
    if total_data > 0 {
        module.section(&DataCountSection {
            count: total_data as u32,
        });
    }
    module.section(&code);
    if total_data > 0 {
        module.section(&data);
    }
    Ok(module.finish())
}

#[allow(clippy::too_many_arguments)]
fn build_wasi_adapter(
    module: &str,
    name: &str,
    type_index: u32,
    types_raw: &[wasmparser::RecGroup],
    fn_fd_write: u32,
    fn_fd_read: u32,
    fn_clock_time_get: u32,
    fn_random_get: u32,
    fn_proc_exit: u32,
    stdin_cursor_global: u32,
    stdin_len_global: u32,
) -> Result<Function, EmitError> {
    let mem4 = MemArg {
        offset: 0,
        align: 2,
        memory_index: 0,
    };
    let mem8 = MemArg {
        offset: 0,
        align: 3,
        memory_index: 0,
    };
    let mem1 = MemArg {
        offset: 0,
        align: 0,
        memory_index: 0,
    };

    if module == "stdio" && name == "read_byte" {
        // () -> f64: buffered WASI stdin read returning 0..255 or -1 on EOF.
        let mut f = Function::new([(1, ValType::I32)]); // local 0 = position
        f.instruction(&Instruction::GlobalGet(stdin_cursor_global));
        f.instruction(&Instruction::GlobalGet(stdin_len_global));
        f.instruction(&Instruction::I32Eq);
        f.instruction(&Instruction::If(BlockType::Empty));
        f.instruction(&Instruction::I32Const(WASI_IOVEC_ADDR));
        f.instruction(&Instruction::I32Const(WASI_STDIN_BUF_ADDR));
        f.instruction(&Instruction::I32Store(mem4));
        f.instruction(&Instruction::I32Const(WASI_IOVEC_ADDR + 4));
        f.instruction(&Instruction::I32Const(WASI_STDIN_BUF_LEN));
        f.instruction(&Instruction::I32Store(mem4));
        f.instruction(&Instruction::I32Const(0)); // stdin fd
        f.instruction(&Instruction::I32Const(WASI_IOVEC_ADDR));
        f.instruction(&Instruction::I32Const(1));
        f.instruction(&Instruction::I32Const(WASI_RESULT_ADDR));
        f.instruction(&Instruction::Call(fn_fd_read));
        f.instruction(&Instruction::If(BlockType::Empty));
        f.instruction(&Instruction::I32Const(1));
        f.instruction(&Instruction::Call(fn_proc_exit));
        f.instruction(&Instruction::Unreachable);
        f.instruction(&Instruction::End);
        f.instruction(&Instruction::I32Const(0));
        f.instruction(&Instruction::GlobalSet(stdin_cursor_global));
        f.instruction(&Instruction::I32Const(WASI_RESULT_ADDR));
        f.instruction(&Instruction::I32Load(mem4));
        f.instruction(&Instruction::GlobalSet(stdin_len_global));
        f.instruction(&Instruction::GlobalGet(stdin_len_global));
        f.instruction(&Instruction::I32Eqz);
        f.instruction(&Instruction::If(BlockType::Empty));
        f.instruction(&Instruction::F64Const((-1.0).into()));
        f.instruction(&Instruction::Return);
        f.instruction(&Instruction::End);
        f.instruction(&Instruction::End);
        f.instruction(&Instruction::GlobalGet(stdin_cursor_global));
        f.instruction(&Instruction::LocalTee(0));
        f.instruction(&Instruction::I32Const(1));
        f.instruction(&Instruction::I32Add);
        f.instruction(&Instruction::GlobalSet(stdin_cursor_global));
        f.instruction(&Instruction::LocalGet(0));
        f.instruction(&Instruction::I32Const(WASI_STDIN_BUF_ADDR));
        f.instruction(&Instruction::I32Add);
        f.instruction(&Instruction::I32Load8U(mem1));
        f.instruction(&Instruction::F64ConvertI32U);
        f.instruction(&Instruction::End);
        return Ok(f);
    }

    match name {
        "print_line_utf8" => {
            // (param 0: addr i32, param 1: len i32) -> ()
            // Writes [addr..addr+len) directly without copying, then writes '\n'.
            let mut f = Function::new([(1, ValType::I32)]); // local 2 = written
                                                            // Loop writing the line bytes when len > 0
            f.instruction(&Instruction::LocalGet(1));
            f.instruction(&Instruction::If(BlockType::Empty));
            f.instruction(&Instruction::Loop(BlockType::Empty));
            f.instruction(&Instruction::I32Const(WASI_IOVEC_ADDR));
            f.instruction(&Instruction::LocalGet(0));
            f.instruction(&Instruction::I32Store(mem4));
            f.instruction(&Instruction::I32Const(WASI_IOVEC_ADDR + 4));
            f.instruction(&Instruction::LocalGet(1));
            f.instruction(&Instruction::I32Store(mem4));
            f.instruction(&Instruction::I32Const(1)); // stdout fd
            f.instruction(&Instruction::I32Const(WASI_IOVEC_ADDR));
            f.instruction(&Instruction::I32Const(1));
            f.instruction(&Instruction::I32Const(WASI_RESULT_ADDR));
            f.instruction(&Instruction::Call(fn_fd_write));
            f.instruction(&Instruction::If(BlockType::Empty));
            f.instruction(&Instruction::I32Const(1));
            f.instruction(&Instruction::Call(fn_proc_exit));
            f.instruction(&Instruction::Unreachable);
            f.instruction(&Instruction::End);
            f.instruction(&Instruction::I32Const(WASI_RESULT_ADDR));
            f.instruction(&Instruction::I32Load(mem4));
            f.instruction(&Instruction::LocalTee(2));
            f.instruction(&Instruction::I32Eqz);
            f.instruction(&Instruction::If(BlockType::Empty));
            f.instruction(&Instruction::I32Const(1));
            f.instruction(&Instruction::Call(fn_proc_exit));
            f.instruction(&Instruction::Unreachable);
            f.instruction(&Instruction::End);
            f.instruction(&Instruction::LocalGet(0));
            f.instruction(&Instruction::LocalGet(2));
            f.instruction(&Instruction::I32Add);
            f.instruction(&Instruction::LocalSet(0));
            f.instruction(&Instruction::LocalGet(1));
            f.instruction(&Instruction::LocalGet(2));
            f.instruction(&Instruction::I32Sub);
            f.instruction(&Instruction::LocalTee(1));
            f.instruction(&Instruction::BrIf(0));
            f.instruction(&Instruction::End);
            f.instruction(&Instruction::End);
            // Write trailing '\n'
            f.instruction(&Instruction::I32Const(WASI_NEWLINE_ADDR));
            f.instruction(&Instruction::I32Const(10));
            f.instruction(&Instruction::I32Store8(mem1));
            f.instruction(&Instruction::I32Const(WASI_IOVEC_ADDR));
            f.instruction(&Instruction::I32Const(WASI_NEWLINE_ADDR));
            f.instruction(&Instruction::I32Store(mem4));
            f.instruction(&Instruction::I32Const(WASI_IOVEC_ADDR + 4));
            f.instruction(&Instruction::I32Const(1));
            f.instruction(&Instruction::I32Store(mem4));
            f.instruction(&Instruction::I32Const(1));
            f.instruction(&Instruction::I32Const(WASI_IOVEC_ADDR));
            f.instruction(&Instruction::I32Const(1));
            f.instruction(&Instruction::I32Const(WASI_RESULT_ADDR));
            f.instruction(&Instruction::Call(fn_fd_write));
            f.instruction(&Instruction::If(BlockType::Empty));
            f.instruction(&Instruction::I32Const(1));
            f.instruction(&Instruction::Call(fn_proc_exit));
            f.instruction(&Instruction::Unreachable);
            f.instruction(&Instruction::End);
            f.instruction(&Instruction::End);
            Ok(f)
        }
        "wall_clock_millis" => {
            // () -> f64
            let mut f = Function::new([]);
            f.instruction(&Instruction::I32Const(0)); // CLOCKID_REALTIME
            f.instruction(&Instruction::I64Const(1_000_000));
            f.instruction(&Instruction::I32Const(WASI_RESULT_ADDR));
            f.instruction(&Instruction::Call(fn_clock_time_get));
            f.instruction(&Instruction::Drop);
            f.instruction(&Instruction::I32Const(WASI_RESULT_ADDR));
            f.instruction(&Instruction::I64Load(mem8));
            f.instruction(&Instruction::I64Const(1_000_000));
            f.instruction(&Instruction::I64DivU);
            f.instruction(&Instruction::F64ConvertI64U);
            f.instruction(&Instruction::End);
            Ok(f)
        }
        "monotonic_clock_nanos" => {
            // () -> i64
            let mut f = Function::new([]);
            f.instruction(&Instruction::I32Const(1)); // CLOCKID_MONOTONIC
            f.instruction(&Instruction::I64Const(1));
            f.instruction(&Instruction::I32Const(WASI_RESULT_ADDR));
            f.instruction(&Instruction::Call(fn_clock_time_get));
            f.instruction(&Instruction::Drop);
            f.instruction(&Instruction::I32Const(WASI_RESULT_ADDR));
            f.instruction(&Instruction::I64Load(mem8));
            f.instruction(&Instruction::End);
            Ok(f)
        }
        "random_f64" => {
            // () -> f64 in [0, 1)
            let mut f = Function::new([]);
            f.instruction(&Instruction::I32Const(WASI_RESULT_ADDR));
            f.instruction(&Instruction::I32Const(8));
            f.instruction(&Instruction::Call(fn_random_get));
            f.instruction(&Instruction::Drop);
            f.instruction(&Instruction::I32Const(WASI_RESULT_ADDR));
            f.instruction(&Instruction::I64Load(mem8));
            f.instruction(&Instruction::I64Const(11));
            f.instruction(&Instruction::I64ShrU);
            f.instruction(&Instruction::F64ConvertI64U);
            f.instruction(&Instruction::F64Const(
                (1.0_f64 / ((1u64 << 53) as f64)).into(),
            ));
            f.instruction(&Instruction::F64Mul);
            f.instruction(&Instruction::End);
            Ok(f)
        }
        "byte_array_allocate" => {
            let array_ty = find_byte_array_type(types_raw, type_index)?;
            let mut f = Function::new([]);
            f.instruction(&Instruction::LocalGet(0));
            f.instruction(&Instruction::ArrayNewDefault(array_ty));
            f.instruction(&Instruction::End);
            Ok(f)
        }
        "agent_can_suspend" => {
            let mut f = Function::new([]);
            f.instruction(&Instruction::I32Const(0));
            f.instruction(&Instruction::End);
            Ok(f)
        }
        "collect_gc" | "weak_job_finish" | "report_cleanup_exception" => {
            let mut f = Function::new([]);
            f.instruction(&Instruction::End);
            Ok(f)
        }
        "reject_runtime_semantics" => {
            let mut f = Function::new([]);
            f.instruction(&Instruction::I32Const(1));
            f.instruction(&Instruction::Call(fn_proc_exit));
            f.instruction(&Instruction::Unreachable);
            f.instruction(&Instruction::End);
            Ok(f)
        }
        other => Err(err(format!("unexpected WASI adapter `{module}.{other}`"))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{GcHostImport, RuntimeSourceCompilationProfile};

    // Use the same trivial signature for all callbacks. Only the name and
    // reachability matter when deciding whether to fall back to linked R.
    fn standalone_with_callback(
        callback: GcHostImport,
        live: bool,
    ) -> Result<(Vec<u8>, Vec<GcHostImport>), EmitError> {
        let mut memory = MemorySection::new();
        memory.memory(MemoryType {
            minimum: 1,
            maximum: None,
            memory64: false,
            shared: false,
            page_size_log2: None,
        });
        let mut runtime = Module::new();
        runtime.section(&memory);

        let mut types = TypeSection::new();
        types.ty().function([], []);
        let mut imports = ImportSection::new();
        imports.import(callback.module(), callback.name(), EntityType::Function(0));
        let mut functions = FunctionSection::new();
        functions.function(0);
        let mut exports = ExportSection::new();
        exports.export("main", ExportKind::Func, 1);
        let mut main = Function::new([]);
        if live {
            main.instruction(&Instruction::Call(0));
        }
        main.instruction(&Instruction::End);
        let mut code = CodeSection::new();
        code.function(&main);
        let mut program = Module::new();
        program
            .section(&types)
            .section(&imports)
            .section(&functions)
            .section(&exports)
            .section(&code);

        let merged = merge_to_host_standalone(&runtime.finish(), &program.finish())?;
        crate::wasi::compact::compact_host_module(&merged, None)
    }

    #[test]
    fn standalone_admission_follows_live_host_imports() {
        for callback in GcHostImport::SOURCE_COMPILERS.into_iter().chain([
            GcHostImport::IntlProviderCall,
            GcHostImport::SystemTimeZoneSnapshot,
            GcHostImport::SharedBufferAllocate,
        ]) {
            let error = standalone_with_callback(callback, true).unwrap_err();
            assert!(error.to_string().contains(callback.name()), "{error}");
        }

        let (bytes, imports) =
            standalone_with_callback(GcHostImport::CompileDirectEval, false).unwrap();
        assert!(imports.is_empty());
        assert_eq!(
            RuntimeSourceCompilationProfile::from_module(&bytes).unwrap(),
            RuntimeSourceCompilationProfile::Portable
        );

        let (bytes, imports) = standalone_with_callback(GcHostImport::CollectGc, true).unwrap();
        assert_eq!(imports, [GcHostImport::CollectGc]);
        assert_eq!(
            RuntimeSourceCompilationProfile::from_module(&bytes).unwrap(),
            RuntimeSourceCompilationProfile::Portable
        );
    }
}
