//! Whole-module reachability DCE, GC type compaction, and validation for
//! self-contained WASI modules.
//!
//! Rooted solely at exported functions (`_start`) and active data segments,
//! this pass:
//! 1. Eliminates every unreachable function (including omitted builtin/helper
//!    stubs and unused WASI imports), unreachable global, and unreachable
//!    passive data segment.
//! 2. Fails clearly if any unmapped `scriptw_wasi_unsupported` host import is
//!    actually reachable from `_start`.
//! 3. Computes the transitive closure of live Wasm GC & function types and
//!    rebuilds the `TypeSection` with dense remapped indices, dropping unused
//!    struct/array/func types from the `rec` group.
//! 4. Removes dead local writes in surviving function bodies.
//! 5. Drops optional custom sections (`name`, `metadata.code.branch_hint`,
//!    `squid:cold`, `scriptw.*`) and validates the resulting module.

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use wasm_encoder::reencode::{self, Reencode};
use wasm_encoder::{
    CodeSection, ConstExpr, DataCountSection, DataSection, ElementSection, Elements, EntityType,
    ExportSection, FunctionSection, GlobalSection, ImportSection, MemorySection, MemoryType,
    Module, TagSection, TagType, TypeSection,
};
use wasmparser::{ExternalKind, Operator, Parser, Payload, TypeRef};

use super::link::UNSUPPORTED_HOST_MODULE;
use crate::EmitError;

mod dead_casts;
mod locals;

fn parser() -> Parser {
    let mut p = Parser::new(0);
    p.set_features(crate::runtime_artifact::program_validation_features());
    p
}

fn err(msg: impl std::fmt::Display) -> EmitError {
    EmitError::unsupported(format!("WASI compaction failed: {msg}"))
}

fn user_err(msg: impl Into<String>) -> reencode::Error<String> {
    reencode::Error::UserError(msg.into())
}

pub(super) struct BodyEdges {
    pub(super) funcs: Vec<u32>,
    ref_funcs: Vec<u32>,
    globals: Vec<u32>,
    tags: Vec<u32>,
    pub(super) data: Vec<u32>,
}

pub(super) fn scan_operators(body: &wasmparser::FunctionBody<'_>) -> Result<BodyEdges, EmitError> {
    let mut funcs = Vec::new();
    let mut ref_funcs = Vec::new();
    let mut globals = Vec::new();
    let mut tags = Vec::new();
    let mut data = Vec::new();
    for op in body.get_operators_reader().map_err(err)? {
        match op.map_err(err)? {
            Operator::Call { function_index } | Operator::ReturnCall { function_index } => {
                funcs.push(function_index);
            }
            Operator::RefFunc { function_index } => {
                funcs.push(function_index);
                ref_funcs.push(function_index);
            }
            Operator::GlobalGet { global_index } | Operator::GlobalSet { global_index } => {
                globals.push(global_index);
            }
            Operator::Throw { tag_index } => {
                tags.push(tag_index);
            }
            Operator::TryTable { try_table } => {
                for catch in try_table.catches {
                    match catch {
                        wasmparser::Catch::One { tag, .. }
                        | wasmparser::Catch::OneRef { tag, .. } => {
                            tags.push(tag);
                        }
                        wasmparser::Catch::All { .. } | wasmparser::Catch::AllRef { .. } => {}
                    }
                }
            }
            Operator::ArrayNewData {
                array_data_index, ..
            }
            | Operator::ArrayInitData {
                array_data_index, ..
            } => {
                data.push(array_data_index);
            }
            Operator::MemoryInit { data_index, .. } | Operator::DataDrop { data_index } => {
                data.push(data_index);
            }
            _ => {}
        }
    }
    Ok(BodyEdges {
        funcs,
        ref_funcs,
        globals,
        tags,
        data,
    })
}

#[derive(Default)]
struct TypeCollector {
    types: BTreeSet<u32>,
}

impl Reencode for TypeCollector {
    type Error = String;

    fn type_index(&mut self, ty: u32) -> Result<u32, reencode::Error<String>> {
        self.types.insert(ty);
        Ok(ty)
    }
}

struct FullRemapper<'a> {
    type_map: &'a BTreeMap<u32, u32>,
    func_map: &'a BTreeMap<u32, u32>,
    global_map: &'a BTreeMap<u32, u32>,
    tag_map: &'a BTreeMap<u32, u32>,
    data_map: &'a BTreeMap<u32, u32>,
}

impl Reencode for FullRemapper<'_> {
    type Error = String;

    fn type_index(&mut self, ty: u32) -> Result<u32, reencode::Error<String>> {
        self.type_map
            .get(&ty)
            .copied()
            .ok_or_else(|| user_err(format!("missing compacted type index {ty}")))
    }

    fn function_index(&mut self, func: u32) -> Result<u32, reencode::Error<String>> {
        self.func_map
            .get(&func)
            .copied()
            .ok_or_else(|| user_err(format!("missing compacted function index {func}")))
    }

    fn global_index(&mut self, global: u32) -> Result<u32, reencode::Error<String>> {
        self.global_map
            .get(&global)
            .copied()
            .ok_or_else(|| user_err(format!("missing compacted global index {global}")))
    }

    fn tag_index(&mut self, tag: u32) -> Result<u32, reencode::Error<String>> {
        self.tag_map
            .get(&tag)
            .copied()
            .ok_or_else(|| user_err(format!("missing compacted tag index {tag}")))
    }

    fn data_index(&mut self, data: u32) -> Result<u32, reencode::Error<String>> {
        self.data_map
            .get(&data)
            .copied()
            .ok_or_else(|| user_err(format!("missing compacted data index {data}")))
    }
}

pub(super) fn compact_wasi_module(
    bytes: &[u8],
    mut names: Option<&mut super::attribution::FunctionNames>,
) -> Result<Vec<u8>, EmitError> {
    let mut current = compact_wasi_once(bytes, names.as_deref_mut())?;
    // Iterate closed-world dead-cast folding + DCE to a small fixpoint so
    // functions/types made unreachable by folded casts are eliminated too.
    for _ in 0..3 {
        let Some(folded) = dead_casts::prune_uninstantiated_casts(&current)? else {
            break;
        };
        current = compact_wasi_once(&folded, names.as_deref_mut())?;
    }
    // Erase nullable references to uninstantiated GC struct/array types that
    // have no remaining direct operations (e.g. pruned subsystem fields on Realm),
    // then compact the TypeSection so those dead types drop out of the rec group.
    for _ in 0..2 {
        let Some(erased) = dead_casts::erase_uninstantiated_gc_types(&current)? else {
            break;
        };
        current = compact_wasi_once(&erased, names.as_deref_mut())?;
    }
    Ok(current)
}

/// Equal parameter/result lists identify a function type only outside a
/// recursive cycle. A signature referring to itself is distinct from a later
/// signature referring to that same index.
fn standalone_signature(
    sub: &wasm_encoder::SubType,
    index: u32,
) -> Option<&wasm_encoder::FuncType> {
    use wasm_encoder::{CompositeInnerType, HeapType, ValType};

    let ty = &sub.composite_type;
    let CompositeInnerType::Func(signature) = &ty.inner else {
        return None;
    };
    if !sub.is_final
        || sub.supertype_idx.is_some()
        || ty.shared
        || ty.descriptor.is_some()
        || ty.describes.is_some()
    {
        return None;
    }
    let recursive = signature.params().iter().chain(signature.results()).any(|vt| {
        matches!(vt, ValType::Ref(rt) if matches!(rt.heap_type, HeapType::Concrete(t) | HeapType::Exact(t) if t == index))
    });
    (!recursive).then_some(signature)
}

fn compact_wasi_once(
    bytes: &[u8],
    names: Option<&mut super::attribution::FunctionNames>,
) -> Result<Vec<u8>, EmitError> {
    // --- 1. Parse all sections of the merged module ---
    let mut rec_groups: Vec<wasmparser::RecGroup> = Vec::new();
    let mut func_imports: Vec<(String, String, u32)> = Vec::new();
    let mut tag_imports: Vec<(String, String, TagType)> = Vec::new();
    let mut def_func_types: Vec<u32> = Vec::new();
    let mut memories: Vec<MemoryType> = Vec::new();
    let mut def_tags: Vec<TagType> = Vec::new();
    let mut globals: Vec<wasmparser::Global<'_>> = Vec::new();
    let mut exports: Vec<(String, ExternalKind, u32)> = Vec::new();
    let mut bodies: Vec<wasmparser::FunctionBody<'_>> = Vec::new();
    let mut data_segments: Vec<wasmparser::Data<'_>> = Vec::new();

    for payload in parser().parse_all(bytes) {
        match payload.map_err(err)? {
            Payload::TypeSection(reader) => {
                for g in reader {
                    rec_groups.push(g.map_err(err)?);
                }
            }
            Payload::ImportSection(reader) => {
                for imp in reader.into_imports() {
                    let imp = imp.map_err(err)?;
                    match imp.ty {
                        TypeRef::Func(ty) | TypeRef::FuncExact(ty) => {
                            func_imports.push((imp.module.to_owned(), imp.name.to_owned(), ty));
                        }
                        TypeRef::Tag(tag) => {
                            tag_imports.push((
                                imp.module.to_owned(),
                                imp.name.to_owned(),
                                TagType::try_from(tag).map_err(err)?,
                            ));
                        }
                        _ => return Err(err("unexpected non-function/tag import in WASI module")),
                    }
                }
            }
            Payload::FunctionSection(reader) => {
                for ty in reader {
                    def_func_types.push(ty.map_err(err)?);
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
                    def_tags.push(TagType::try_from(tag.map_err(err)?).map_err(err)?);
                }
            }
            Payload::GlobalSection(reader) => {
                for g in reader {
                    globals.push(g.map_err(err)?);
                }
            }
            Payload::ExportSection(reader) => {
                for e in reader {
                    let e = e.map_err(err)?;
                    exports.push((e.name.to_owned(), e.kind, e.index));
                }
            }
            Payload::CodeSectionEntry(body) => {
                bodies.push(body);
            }
            Payload::DataSection(reader) => {
                for seg in reader {
                    data_segments.push(seg.map_err(err)?);
                }
            }
            _ => {}
        }
    }

    let num_imports = func_imports.len() as u32;
    let num_tag_imports = tag_imports.len() as u32;

    // --- 2. Reachability DCE from exported functions + active data segments ---
    let mut live_funcs = BTreeSet::new();
    let mut live_ref_funcs = BTreeSet::new();
    let mut live_globals = BTreeSet::new();
    let mut live_tags = BTreeSet::new();
    let mut live_data = BTreeSet::new();
    let mut referenced_data = BTreeSet::new();
    let mut func_queue = VecDeque::new();
    let mut global_queue = VecDeque::new();

    for (_, kind, idx) in &exports {
        match kind {
            ExternalKind::Func | ExternalKind::FuncExact => {
                if live_funcs.insert(*idx) {
                    func_queue.push_back(*idx);
                }
            }
            ExternalKind::Global => {
                if live_globals.insert(*idx) {
                    global_queue.push_back(*idx);
                }
            }
            ExternalKind::Tag => {
                live_tags.insert(*idx);
            }
            _ => {}
        }
    }
    for (i, seg) in data_segments.iter().enumerate() {
        if matches!(seg.kind, wasmparser::DataKind::Active { .. }) {
            live_data.insert(i as u32);
        }
    }

    while !func_queue.is_empty() || !global_queue.is_empty() {
        while let Some(fidx) = func_queue.pop_front() {
            if fidx < num_imports {
                continue;
            }
            let body = &bodies[(fidx - num_imports) as usize];
            let edges = scan_operators(body)?;
            for target in edges.funcs {
                if live_funcs.insert(target) {
                    func_queue.push_back(target);
                }
            }
            for target in edges.ref_funcs {
                live_ref_funcs.insert(target);
            }
            for gidx in edges.globals {
                if live_globals.insert(gidx) {
                    global_queue.push_back(gidx);
                }
            }
            for tidx in edges.tags {
                live_tags.insert(tidx);
            }
            for didx in edges.data {
                live_data.insert(didx);
                referenced_data.insert(didx);
            }
        }
        while let Some(gidx) = global_queue.pop_front() {
            let g = &globals[gidx as usize];
            for op in g.init_expr.get_operators_reader() {
                match op.map_err(err)? {
                    Operator::RefFunc { function_index } => {
                        live_ref_funcs.insert(function_index);
                        if live_funcs.insert(function_index) {
                            func_queue.push_back(function_index);
                        }
                    }
                    Operator::GlobalGet { global_index } => {
                        if live_globals.insert(global_index) {
                            global_queue.push_back(global_index);
                        }
                    }
                    _ => {}
                }
            }
        }
    }

    // Fail honestly if any unsupported host import is actually reachable.
    for (i, (module, name, _)) in func_imports.iter().enumerate() {
        if module == UNSUPPORTED_HOST_MODULE && live_funcs.contains(&(i as u32)) {
            return Err(EmitError::unsupported(format!(
                "WASI target does not yet support reachable host import `{name}`"
            )));
        }
    }
    for (i, (module, name, _)) in tag_imports.iter().enumerate() {
        if module == UNSUPPORTED_HOST_MODULE && live_tags.contains(&(i as u32)) {
            return Err(EmitError::unsupported(format!(
                "WASI target does not yet support reachable host tag import `{name}`"
            )));
        }
    }

    // --- 3. Collect live types and compute transitive closure over TypeSection ---
    let mut type_collector = TypeCollector::default();
    for (i, (_, _, ty)) in func_imports.iter().enumerate() {
        if live_funcs.contains(&(i as u32)) {
            type_collector.types.insert(*ty);
        }
    }
    for (i, (_, _, tag)) in tag_imports.iter().enumerate() {
        if live_tags.contains(&(i as u32)) {
            type_collector.types.insert(tag.func_type_idx);
        }
    }
    for (i, tag) in def_tags.iter().enumerate() {
        if live_tags.contains(&(num_tag_imports + i as u32)) {
            type_collector.types.insert(tag.func_type_idx);
        }
    }
    for (i, &ty) in def_func_types.iter().enumerate() {
        let fidx = num_imports + i as u32;
        if live_funcs.contains(&fidx) {
            type_collector.types.insert(ty);
            let body = &bodies[i];
            for local in body.get_locals_reader().map_err(err)? {
                let (_, vt) = local.map_err(err)?;
                type_collector.val_type(vt).map_err(err)?;
            }
            for op in body.get_operators_reader().map_err(err)? {
                type_collector.instruction(op.map_err(err)?).map_err(err)?;
            }
        }
    }
    for (i, g) in globals.iter().enumerate() {
        if live_globals.contains(&(i as u32)) {
            type_collector.global_type(g.ty).map_err(err)?;
            for op in g.init_expr.get_operators_reader() {
                type_collector.instruction(op.map_err(err)?).map_err(err)?;
            }
        }
    }

    // Flatten type definitions to close type references to fixed point.
    let mut flat_subtypes: Vec<(usize, bool, wasmparser::SubType)> = Vec::new();
    for (gid, group) in rec_groups.iter().enumerate() {
        let is_rec = group.is_explicit_rec_group();
        for sub in group.types() {
            flat_subtypes.push((gid, is_rec, sub.clone()));
        }
    }
    let mut type_queue: VecDeque<u32> = type_collector.types.iter().copied().collect();
    while let Some(tidx) = type_queue.pop_front() {
        let (_, _, ref sub) = flat_subtypes[tidx as usize];
        let mut child_collector = TypeCollector::default();
        child_collector.sub_type(sub.clone()).map_err(err)?;
        for dep in child_collector.types {
            if type_collector.types.insert(dep) {
                type_queue.push_back(dep);
            }
        }
    }

    // Build dense index maps, deduplicating identical final standalone function
    // types (non-rec singletons with no supertype) to minimize rec-group count
    // and native host type-registration work.
    let mut type_map = BTreeMap::new();
    let mut types = TypeSection::new();
    let mut standalone_funcs = std::collections::HashMap::new();
    let mut next_type_idx = 0u32;
    let empty_map = BTreeMap::new();
    let mut cursor = 0u32;
    for group in &rec_groups {
        let start = cursor;
        cursor += group.types().len() as u32;
        // Assign the whole group before rewriting any references within it.
        let surviving: Vec<_> = (start..cursor)
            .zip(group.types())
            .filter(|(index, _)| type_collector.types.contains(index))
            .collect();
        for &(old, _) in &surviving {
            type_map.insert(old, next_type_idx);
            next_type_idx += 1;
        }
        let mut remapper = FullRemapper {
            type_map: &type_map,
            func_map: &empty_map,
            global_map: &empty_map,
            tag_map: &empty_map,
            data_map: &empty_map,
        };
        match surviving.as_slice() {
            [] => {}
            [(old, sub)] => {
                let encoded = remapper.sub_type((*sub).clone()).map_err(err)?;
                let assigned = next_type_idx - 1;
                if let Some(signature) = standalone_signature(&encoded, assigned) {
                    if let Some(&canonical) = standalone_funcs.get(signature) {
                        type_map.insert(*old, canonical);
                        next_type_idx -= 1;
                        continue;
                    }
                    standalone_funcs.insert(signature.clone(), assigned);
                }
                types.ty().subtype(&encoded);
            }
            _ => {
                let members = surviving
                    .into_iter()
                    .map(|(_, sub)| remapper.sub_type(sub.clone()).map_err(err))
                    .collect::<Result<Vec<_>, _>>()?;
                types.ty().rec(members);
            }
        }
    }

    let mut func_map = BTreeMap::new();
    let mut next_func = 0u32;
    for i in 0..num_imports {
        if live_funcs.contains(&i) {
            func_map.insert(i, next_func);
            next_func += 1;
        }
    }
    for i in 0..def_func_types.len() as u32 {
        let old = num_imports + i;
        if live_funcs.contains(&old) {
            func_map.insert(old, next_func);
            next_func += 1;
        }
    }

    if let Some(names) = names {
        names.remap(&func_map);
    }

    let mut global_map = BTreeMap::new();
    for (new_idx, &old_idx) in live_globals.iter().enumerate() {
        global_map.insert(old_idx, new_idx as u32);
    }

    let mut tag_map = BTreeMap::new();
    let mut next_tag = 0u32;
    for i in 0..num_tag_imports {
        if live_tags.contains(&i) {
            tag_map.insert(i, next_tag);
            next_tag += 1;
        }
    }
    for i in 0..def_tags.len() as u32 {
        let old = num_tag_imports + i;
        if live_tags.contains(&old) {
            tag_map.insert(old, next_tag);
            next_tag += 1;
        }
    }

    // Assign contiguous indices to every referenced (or passive) segment first so
    // unreferenced active segments can be split across long zero runs after them
    // without disturbing any code-section `data_index`.
    let mut data_map = BTreeMap::new();
    let mut indexed_data = Vec::new();
    let mut splittable_active_data = Vec::new();
    for &old_idx in &live_data {
        let seg = &data_segments[old_idx as usize];
        if referenced_data.contains(&old_idx) || matches!(seg.kind, wasmparser::DataKind::Passive) {
            data_map.insert(old_idx, indexed_data.len() as u32);
            indexed_data.push(old_idx);
        } else {
            splittable_active_data.push(old_idx);
        }
    }

    // --- 4. Re-encode compacted module ---
    let mut remapper = FullRemapper {
        type_map: &type_map,
        func_map: &func_map,
        global_map: &global_map,
        tag_map: &tag_map,
        data_map: &data_map,
    };

    // ImportSection (always standard Imports::Single for V8 / Wasmtime 47 compatibility)
    let mut imports = ImportSection::new();
    for (i, (module, name, ty)) in func_imports.iter().enumerate() {
        if live_funcs.contains(&(i as u32)) {
            let mapped_ty = remapper.type_index(*ty).map_err(err)?;
            imports.import(module, name, EntityType::Function(mapped_ty));
        }
    }
    for (i, (module, name, tag)) in tag_imports.iter().enumerate() {
        if live_tags.contains(&(i as u32)) {
            let mapped_ty = remapper.type_index(tag.func_type_idx).map_err(err)?;
            imports.import(
                module,
                name,
                EntityType::Tag(TagType {
                    kind: tag.kind,
                    func_type_idx: mapped_ty,
                }),
            );
        }
    }

    // FunctionSection
    let mut functions = FunctionSection::new();
    for (i, &ty) in def_func_types.iter().enumerate() {
        if live_funcs.contains(&(num_imports + i as u32)) {
            functions.function(remapper.type_index(ty).map_err(err)?);
        }
    }

    // MemorySection
    let mut memory_section = MemorySection::new();
    for mem in &memories {
        memory_section.memory(*mem);
    }

    // TagSection (strictly after MemorySection and before GlobalSection)
    let mut tag_section = TagSection::new();
    for (i, tag) in def_tags.iter().enumerate() {
        if live_tags.contains(&(num_tag_imports + i as u32)) {
            tag_section.tag(TagType {
                kind: tag.kind,
                func_type_idx: remapper.type_index(tag.func_type_idx).map_err(err)?,
            });
        }
    }

    // GlobalSection
    let mut global_section = GlobalSection::new();
    for (i, g) in globals.iter().enumerate() {
        if live_globals.contains(&(i as u32)) {
            reencode::utils::parse_global(&mut remapper, &mut global_section, g.clone())
                .map_err(err)?;
        }
    }

    // ExportSection
    let mut export_section = ExportSection::new();
    for (name, kind, idx) in &exports {
        let (ek, mapped) = match kind {
            ExternalKind::Func | ExternalKind::FuncExact => (
                wasm_encoder::ExportKind::Func,
                remapper.function_index(*idx).map_err(err)?,
            ),
            ExternalKind::Memory => (wasm_encoder::ExportKind::Memory, *idx),
            ExternalKind::Global => (
                wasm_encoder::ExportKind::Global,
                remapper.global_index(*idx).map_err(err)?,
            ),
            ExternalKind::Tag => (
                wasm_encoder::ExportKind::Tag,
                remapper.tag_index(*idx).map_err(err)?,
            ),
            _ => continue,
        };
        export_section.export(name, ek, mapped);
    }

    // ElementSection (declarative ref.func list for surviving live functions)
    let mut elem_funcs: Vec<u32> = live_ref_funcs
        .iter()
        .filter_map(|old| func_map.get(old).copied())
        .collect();
    elem_funcs.sort_unstable();
    elem_funcs.dedup();

    // CodeSection
    let mut code = CodeSection::new();
    for (i, body) in bodies.iter().enumerate() {
        if live_funcs.contains(&(num_imports + i as u32)) {
            let params = flat_subtypes[def_func_types[i] as usize]
                .2
                .unwrap_func()
                .params();
            locals::compact_body(&mut remapper, &mut code, body, params.len() as u32)?;
        }
    }

    let mut owned_data: Vec<Option<Vec<u8>>> = vec![None; data_segments.len()];
    compact_runtime_string_pool(
        &data_segments,
        &live_data,
        &bodies,
        &live_funcs,
        num_imports,
        &mut owned_data,
    );

    // DataSection: emit indexed segments first (matching `data_map`), then
    // split unreferenced active segments across runs of >= 24 zero bytes since
    // Wasm linear memory starts zero-initialized.
    let mut data_section = DataSection::new();
    let mut emitted_data_count = 0u32;
    for &old_idx in &indexed_data {
        let i = old_idx as usize;
        let seg = &data_segments[i];
        let seg_bytes: &[u8] = owned_data[i].as_deref().unwrap_or(seg.data);
        match &seg.kind {
            wasmparser::DataKind::Passive => {
                data_section.passive(seg_bytes.iter().copied());
                emitted_data_count += 1;
            }
            wasmparser::DataKind::Active {
                memory_index,
                offset_expr,
            } => {
                let mut ops = offset_expr.get_operators_reader();
                let offset = match ops.read().map_err(err)? {
                    Operator::I32Const { value } => value,
                    other => {
                        return Err(err(format!("unexpected active data offset {other:?}")));
                    }
                };
                let mut trimmed = seg_bytes;
                while trimmed.last() == Some(&0) {
                    trimmed = &trimmed[..trimmed.len() - 1];
                }
                data_section.active(
                    *memory_index,
                    &ConstExpr::i32_const(offset),
                    trimmed.iter().copied(),
                );
                emitted_data_count += 1;
            }
        }
    }
    for &old_idx in &splittable_active_data {
        let i = old_idx as usize;
        let seg = &data_segments[i];
        let seg_bytes: &[u8] = owned_data[i].as_deref().unwrap_or(seg.data);
        let wasmparser::DataKind::Active {
            memory_index,
            offset_expr,
        } = &seg.kind
        else {
            continue;
        };
        let mut ops = offset_expr.get_operators_reader();
        let base_offset = match ops.read().map_err(err)? {
            Operator::I32Const { value } => value,
            other => {
                return Err(err(format!("unexpected active data offset {other:?}")));
            }
        };
        emit_active_nonzero_chunks(
            &mut data_section,
            *memory_index,
            base_offset,
            seg_bytes,
            &mut emitted_data_count,
        );
    }

    // Assemble final module (zero debug/branch-hint/metadata custom sections).
    let mut out = Module::new();
    out.section(&types);
    if imports.len() > 0 {
        out.section(&imports);
    }
    out.section(&functions);
    if !memories.is_empty() {
        out.section(&memory_section);
    }
    if tag_section.len() > 0 {
        out.section(&tag_section);
    }
    if global_section.len() > 0 {
        out.section(&global_section);
    }
    out.section(&export_section);
    if !elem_funcs.is_empty() {
        let mut elems = ElementSection::new();
        elems.declared(Elements::Functions(elem_funcs.into()));
        out.section(&elems);
    }
    if emitted_data_count > 0 {
        out.section(&DataCountSection {
            count: emitted_data_count,
        });
    }
    out.section(&code);
    if emitted_data_count > 0 {
        out.section(&data_section);
    }

    let final_bytes = out.finish();
    super::validate_wasi_bytes(&final_bytes)?;
    let mut portable_features = crate::runtime_artifact::program_validation_features();
    portable_features.remove(wasmparser::WasmFeatures::COMPACT_IMPORTS);
    wasmparser::Validator::new_with_features(portable_features)
        .validate_all(&final_bytes)
        .map_err(|error| {
            EmitError::unsupported(format!(
                "WASI Wasm output must not require compact-imports: {error}"
            ))
        })?;
    Ok(final_bytes)
}

/// Compact a merged self-contained host module (`memory` + `main` + `scriptw_host.*`)
/// using the same DCE, dead-cast folding, GC type compaction, dead-local elimination,
/// and runtime string-pool compaction passes as WASI, then attach the Portable
/// source-compilation authority section required by precompiled embedding admission.
pub(super) fn compact_host_module(
    bytes: &[u8],
    outline_min_sites: Option<usize>,
) -> Result<(Vec<u8>, Vec<crate::GcHostImport>), EmitError> {
    let compacted = compact_wasi_module(bytes, None)?;
    let compacted = match outline_min_sites {
        Some(min_sites) => {
            match crate::native_size::outline_allocations_with_min_sites(&compacted, min_sites) {
                Ok(Some(outlined)) if super::validate_wasi_bytes(&outlined).is_ok() => outlined,
                _ => compacted,
            }
        }
        None => compacted,
    };
    let mut gc_host_imports = Vec::new();
    let mut final_bytes = collapse_internal_type_groups(&compacted, &mut gc_host_imports)?;
    let custom = wasm_encoder::CustomSection {
        name: std::borrow::Cow::Borrowed(crate::RUNTIME_SOURCE_COMPILATION_PROFILE_CUSTOM_SECTION),
        data: std::borrow::Cow::Borrowed(
            &[crate::RuntimeSourceCompilationProfile::Portable.wire()],
        ),
    };
    wasm_encoder::Section::append_to(&custom, &mut final_bytes);
    super::validate_wasi_bytes(&final_bytes)?;
    Ok((final_bytes, gc_host_imports))
}

/// Place all internal (non-import, non-export, non-tag) types of a self-contained
/// standalone host module into a single `rec` group, keeping boundary function
/// types (`scriptw_host.*` imports, `main` export, tags) as standalone final
/// types so host `Linker`/`TypedFunc` canonical types match.
fn collapse_internal_type_groups(
    bytes: &[u8],
    gc_host_imports: &mut Vec<crate::GcHostImport>,
) -> Result<Vec<u8>, EmitError> {
    let mut flat_subtypes: Vec<wasmparser::SubType> = Vec::new();
    let mut func_import_types: Vec<u32> = Vec::new();
    let mut def_func_types: Vec<u32> = Vec::new();
    let mut tag_types: Vec<u32> = Vec::new();
    let mut export_funcs: Vec<u32> = Vec::new();

    for payload in parser().parse_all(bytes) {
        match payload.map_err(err)? {
            Payload::TypeSection(reader) => {
                for group in reader {
                    for sub in group.map_err(err)?.into_types() {
                        flat_subtypes.push(sub);
                    }
                }
            }
            Payload::ImportSection(reader) => {
                for imp in reader.into_imports() {
                    let imp = imp.map_err(err)?;
                    match imp.ty {
                        TypeRef::Func(ty) | TypeRef::FuncExact(ty) => {
                            func_import_types.push(ty);
                            if let Some(&row) = crate::GcHostImport::ALL
                                .iter()
                                .find(|row| row.module() == imp.module && row.name() == imp.name)
                            {
                                gc_host_imports.push(row);
                            }
                        }
                        TypeRef::Tag(tag) => tag_types.push(tag.func_type_idx),
                        _ => {}
                    }
                }
            }
            Payload::FunctionSection(reader) => {
                for ty in reader {
                    def_func_types.push(ty.map_err(err)?);
                }
            }
            Payload::TagSection(reader) => {
                for tag in reader {
                    tag_types.push(tag.map_err(err)?.func_type_idx);
                }
            }
            Payload::ExportSection(reader) => {
                for exp in reader {
                    let exp = exp.map_err(err)?;
                    if matches!(exp.kind, ExternalKind::Func | ExternalKind::FuncExact) {
                        export_funcs.push(exp.index);
                    }
                }
            }
            Payload::CodeSectionStart { .. } => break,
            _ => {}
        }
    }

    if flat_subtypes.len() <= 8 {
        return Ok(bytes.to_vec());
    }

    let mut boundary_types: BTreeSet<u32> = BTreeSet::new();
    boundary_types.extend(func_import_types.iter().copied());
    boundary_types.extend(tag_types.iter().copied());
    let num_imports = func_import_types.len() as u32;
    for func_idx in export_funcs {
        let sig = if func_idx < num_imports {
            func_import_types[func_idx as usize]
        } else {
            def_func_types[(func_idx - num_imports) as usize]
        };
        boundary_types.insert(sig);
    }

    let mut internal_order: Vec<u32> = Vec::with_capacity(flat_subtypes.len());
    let mut early_boundary: Vec<u32> = Vec::new();
    let mut late_boundary: Vec<u32> = Vec::new();
    for idx in 0..flat_subtypes.len() as u32 {
        if !boundary_types.contains(&idx) {
            internal_order.push(idx);
        } else {
            let mut deps = TypeCollector::default();
            deps.sub_type(flat_subtypes[idx as usize].clone())
                .map_err(err)?;
            if deps.types.iter().any(|d| !boundary_types.contains(d)) {
                late_boundary.push(idx);
            } else {
                early_boundary.push(idx);
            }
        }
    }
    if internal_order.len() <= 1 {
        return Ok(bytes.to_vec());
    }

    // Check that no internal type references a late_boundary type and no
    // early_boundary type references a late_boundary type.
    let late_set: BTreeSet<u32> = late_boundary.iter().copied().collect();
    for &idx in internal_order.iter().chain(early_boundary.iter()) {
        let mut deps = TypeCollector::default();
        deps.sub_type(flat_subtypes[idx as usize].clone())
            .map_err(err)?;
        if deps.types.iter().any(|d| late_set.contains(d)) {
            return Ok(bytes.to_vec());
        }
    }

    struct RegroupTypes<'a> {
        type_map: BTreeMap<u32, u32>,
        subtypes: &'a [wasmparser::SubType],
        early: &'a [u32],
        internal: &'a [u32],
        late: &'a [u32],
    }
    impl Reencode for RegroupTypes<'_> {
        type Error = String;

        fn type_index(&mut self, ty: u32) -> Result<u32, reencode::Error<String>> {
            self.type_map
                .get(&ty)
                .copied()
                .ok_or_else(|| user_err(format!("missing collapsed type index {ty}")))
        }

        fn parse_type_section(
            &mut self,
            types: &mut TypeSection,
            _: wasmparser::TypeSectionReader<'_>,
        ) -> Result<(), reencode::Error<String>> {
            for &idx in self.early {
                types
                    .ty()
                    .subtype(&self.sub_type(self.subtypes[idx as usize].clone())?);
            }
            let mut members = Vec::with_capacity(self.internal.len());
            for &idx in self.internal {
                members.push(self.sub_type(self.subtypes[idx as usize].clone())?);
            }
            types.ty().rec(members);
            for &idx in self.late {
                types
                    .ty()
                    .subtype(&self.sub_type(self.subtypes[idx as usize].clone())?);
            }
            Ok(())
        }
    }

    let mut remapper = RegroupTypes {
        type_map: early_boundary
            .iter()
            .chain(&internal_order)
            .chain(&late_boundary)
            .enumerate()
            .map(|(new, &old)| (old, new as u32))
            .collect(),
        subtypes: &flat_subtypes,
        early: &early_boundary,
        internal: &internal_order,
        late: &late_boundary,
    };
    let mut out = Module::new();
    remapper
        .parse_core_module(&mut out, parser(), bytes)
        .map_err(err)?;
    Ok(out.finish())
}

fn emit_active_nonzero_chunks(
    data_section: &mut DataSection,
    memory_index: u32,
    base_offset: i32,
    bytes: &[u8],
    emitted_count: &mut u32,
) {
    // Each active segment header is ~7 bytes, so omitting runs of >= 24 zeros
    // strictly shrinks the Wasm module while preserving zero-initialized memory.
    const MIN_ZERO_GAP: usize = 24;
    let mut cursor = 0usize;
    let len = bytes.len();
    while cursor < len {
        while cursor < len && bytes[cursor] == 0 {
            cursor += 1;
        }
        if cursor >= len {
            break;
        }
        let chunk_start = cursor;
        let mut chunk_end = cursor;
        while cursor < len {
            if bytes[cursor] != 0 {
                cursor += 1;
                chunk_end = cursor;
            } else {
                let zero_start = cursor;
                while cursor < len && bytes[cursor] == 0 {
                    cursor += 1;
                }
                if cursor - zero_start >= MIN_ZERO_GAP || cursor >= len {
                    break;
                }
            }
        }
        let offset = base_offset.wrapping_add(chunk_start as i32);
        data_section.active(
            memory_index,
            &ConstExpr::i32_const(offset),
            bytes[chunk_start..chunk_end].iter().copied(),
        );
        *emitted_count += 1;
    }
}

/// Repack R's passive Latin-1/UTF-16 string segment (`seg 0`) to retain only
/// string ordinals referenced by live Wasm functions or static tables, updating
/// the matching `(tagged_byte_offset, char_len)` rows in
/// `runtime_string_descriptors` at the tail of R's active static segment in
/// place without renumbering ordinals.
fn compact_runtime_string_pool(
    data_segments: &[wasmparser::Data<'_>],
    live_data: &BTreeSet<u32>,
    bodies: &[wasmparser::FunctionBody<'_>],
    live_funcs: &BTreeSet<u32>,
    num_imports: u32,
    owned_data: &mut [Option<Vec<u8>>],
) {
    if data_segments.is_empty() || !live_data.contains(&0) {
        return;
    }
    if !matches!(data_segments[0].kind, wasmparser::DataKind::Passive) {
        return;
    }
    let seg0 = data_segments[0].data;
    if seg0.len() < 32 {
        return;
    }
    const FNV_OFFSET_BASIS: u64 = 14695981039346656037;
    const FNV_PRIME: u64 = 1099511628211;
    const LATIN1_FLAG: u32 = crate::data::LATIN1_LITERAL_OFFSET_FLAG;
    let fnv1a_latin1 = |bytes: &[u8]| -> u64 {
        let mut hash = FNV_OFFSET_BASIS;
        for &byte in bytes {
            hash ^= u64::from(byte);
            hash = hash.wrapping_mul(FNV_PRIME);
        }
        hash
    };
    let fnv1a_utf16 = |bytes: &[u8]| -> u64 {
        let mut hash = FNV_OFFSET_BASIS;
        for unit in bytes.chunks_exact(2) {
            hash ^= u64::from(u16::from_le_bytes(unit.try_into().unwrap()));
            hash = hash.wrapping_mul(FNV_PRIME);
        }
        hash
    };

    let mut found = None;
    for (seg_idx, seg) in data_segments.iter().enumerate() {
        if seg_idx == 0
            || !live_data.contains(&(seg_idx as u32))
            || !matches!(seg.kind, wasmparser::DataKind::Active { .. })
            || seg.data.len() < 32
        {
            continue;
        }
        let seg_bytes = seg.data;
        let mut start = seg_bytes.len() % 16;
        while start + 32 <= seg_bytes.len() {
            let h0 = u64::from_le_bytes(seg_bytes[start..start + 8].try_into().unwrap());
            let raw_o0 = u32::from_le_bytes(seg_bytes[start + 8..start + 12].try_into().unwrap());
            let l0 = u32::from_le_bytes(seg_bytes[start + 12..start + 16].try_into().unwrap());
            if h0 == FNV_OFFSET_BASIS && (raw_o0 & !LATIN1_FLAG) == 0 && l0 == 0 {
                let mut off = 0usize;
                let mut valid = true;
                let mut k = start;
                while k < seg_bytes.len() {
                    let h = u64::from_le_bytes(seg_bytes[k..k + 8].try_into().unwrap());
                    let raw_o = u32::from_le_bytes(seg_bytes[k + 8..k + 12].try_into().unwrap());
                    let is_latin1 = (raw_o & LATIN1_FLAG) != 0;
                    let o = (raw_o & !LATIN1_FLAG) as usize;
                    let l =
                        u32::from_le_bytes(seg_bytes[k + 12..k + 16].try_into().unwrap()) as usize;
                    if !is_latin1 && off % 2 != 0 {
                        off += 1;
                    }
                    let byte_len = if is_latin1 { l } else { l * 2 };
                    if o != off || off + byte_len > seg0.len() {
                        valid = false;
                        break;
                    }
                    let expected_hash = if is_latin1 {
                        fnv1a_latin1(&seg0[off..off + byte_len])
                    } else {
                        fnv1a_utf16(&seg0[off..off + byte_len])
                    };
                    if h != expected_hash {
                        valid = false;
                        break;
                    }
                    off += byte_len;
                    k += 16;
                }
                if valid && off == seg0.len() {
                    found = Some((seg_idx, start));
                    break;
                }
            }
            start += 16;
        }
        if found.is_some() {
            break;
        }
    }
    let Some((desc_seg_idx, desc_start)) = found else {
        return;
    };
    let seg2 = data_segments[desc_seg_idx].data;
    let count = (seg2.len() - desc_start) / 16;
    if count < 16 {
        return;
    }

    let mut used = vec![false; count];
    used[0] = true;
    // Preserve pooled small-integer decimal spellings ("0".."31") which
    // NumberToString indexes via computed `(integer + offset)` ordinals.
    for (k, slot) in used.iter_mut().enumerate() {
        let row = desc_start + k * 16;
        let raw_o = u32::from_le_bytes(seg2[row + 8..row + 12].try_into().unwrap());
        let is_latin1 = (raw_o & LATIN1_FLAG) != 0;
        let o = (raw_o & !LATIN1_FLAG) as usize;
        let l = u32::from_le_bytes(seg2[row + 12..row + 16].try_into().unwrap()) as usize;
        if (1..=2).contains(&l) {
            if is_latin1 {
                let slice = &seg0[o..o + l];
                if slice.iter().all(u8::is_ascii_digit) {
                    *slot = true;
                }
            } else {
                let slice = &seg0[o..o + l * 2];
                if slice.chunks_exact(2).all(|u| {
                    let cu = u16::from_le_bytes(u.try_into().unwrap());
                    (b'0' as u16..=b'9' as u16).contains(&cu)
                }) {
                    *slot = true;
                }
            }
        }
    }
    for (i, body) in bodies.iter().enumerate() {
        if !live_funcs.contains(&(num_imports + i as u32)) {
            continue;
        }
        if let Ok(mut ops) = body.get_operators_reader() {
            while let Ok(op) = ops.read() {
                if let Operator::I32Const { value } = op {
                    if value >= 0 && (value as usize) < count {
                        used[value as usize] = true;
                    } else if value < 0 && ((!value) as usize) < count {
                        used[(!value) as usize] = true;
                    }
                }
            }
        }
    }
    for chunk in seg2[..desc_start].chunks_exact(4) {
        let word = u32::from_le_bytes(chunk.try_into().unwrap()) as usize;
        if word < count {
            used[word] = true;
        }
    }
    for (i, seg) in data_segments.iter().enumerate() {
        if i == 0 || i == desc_seg_idx || !live_data.contains(&(i as u32)) {
            continue;
        }
        for chunk in seg.data.chunks_exact(4) {
            let word = u32::from_le_bytes(chunk.try_into().unwrap()) as usize;
            if word < count {
                used[word] = true;
            }
        }
    }

    let mut new_seg0 = Vec::with_capacity(seg0.len() / 2);
    let mut new_seg2 = seg2.to_vec();
    for (k, &is_used) in used.iter().enumerate() {
        let row = desc_start + k * 16;
        let raw_old_off = u32::from_le_bytes(seg2[row + 8..row + 12].try_into().unwrap());
        let is_latin1 = (raw_old_off & LATIN1_FLAG) != 0;
        let old_off = (raw_old_off & !LATIN1_FLAG) as usize;
        let len = u32::from_le_bytes(seg2[row + 12..row + 16].try_into().unwrap()) as usize;
        if is_used && len > 0 {
            if !is_latin1 && new_seg0.len() % 2 != 0 {
                new_seg0.push(0);
            }
            let new_off = new_seg0.len() as u32;
            let byte_len = if is_latin1 { len } else { len * 2 };
            new_seg0.extend_from_slice(&seg0[old_off..old_off + byte_len]);
            let tagged_off = if is_latin1 {
                new_off | LATIN1_FLAG
            } else {
                new_off
            };
            new_seg2[row + 8..row + 12].copy_from_slice(&tagged_off.to_le_bytes());
            new_seg2[row + 12..row + 16].copy_from_slice(&(len as u32).to_le_bytes());
        } else if is_used {
            let tagged_zero = if is_latin1 { LATIN1_FLAG } else { 0u32 };
            new_seg2[row + 8..row + 12].copy_from_slice(&tagged_zero.to_le_bytes());
            new_seg2[row + 12..row + 16].copy_from_slice(&0u32.to_le_bytes());
        } else {
            new_seg2[row..row + 16].fill(0);
        }
    }
    owned_data[0] = Some(new_seg0);
    owned_data[desc_seg_idx] = Some(new_seg2);
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::borrow::Cow;
    use wasm_encoder::{
        BlockType, Catch, ExportKind, Function, GlobalType, Instruction, TagKind, ValType,
    };

    #[test]
    fn compact_wasi_keeps_loop_carried_values_handler_inputs_and_traps() {
        use Instruction::*;
        let mut types = TypeSection::new();
        types.ty().function([], []);
        let mut functions = FunctionSection::new();
        functions.function(0).function(0);
        let mut tags = TagSection::new();
        tags.tag(TagType {
            kind: TagKind::Exception,
            func_type_idx: 0,
        });
        let mut exports = ExportSection::new();
        exports.export("_start", ExportKind::Func, 0);
        let mut start = Function::new([(1, ValType::I32)]);
        for op in [
            I32Const(1),
            LocalSet(0),
            Loop(BlockType::Empty),
            LocalGet(0),
            I32Const(0),
            LocalSet(0), // Used only on the backedge.
            BrIf(0),
            End,
            Block(BlockType::Empty),
            TryTable(
                BlockType::Empty,
                Cow::Borrowed(&[wasm_encoder::Catch::All { label: 0 }]),
            ),
            I32Const(2),
            LocalSet(0), // Used only if the call throws.
            Call(1),
            End,
            Return,
            End,
            LocalGet(0),
            Drop,
            I32Const(3),
            LocalSet(0), // Dead.
            I32Const(4),
            I32Const(0),
            I32DivS,
            LocalSet(0), // Dead result, observable trap.
            End,
        ] {
            start.instruction(&op);
        }
        let mut thrower = Function::new([]);
        thrower.instruction(&Throw(0)).instruction(&End);
        let mut code = CodeSection::new();
        code.function(&start).function(&thrower);
        let mut module = Module::new();
        module
            .section(&types)
            .section(&functions)
            .section(&tags)
            .section(&exports)
            .section(&code);
        let bytes = compact_wasi_module(&module.finish(), None).unwrap();
        let mut constants = Vec::new();
        let mut division = false;
        for payload in parser().parse_all(&bytes) {
            if let Payload::CodeSectionEntry(body) = payload.unwrap() {
                for op in body.get_operators_reader().unwrap() {
                    match op.unwrap() {
                        Operator::I32Const { value } => constants.push(value),
                        Operator::I32DivS => division = true,
                        _ => {}
                    }
                }
            }
        }
        assert_eq!(constants, [1, 0, 2, 4, 0]);
        assert!(division);
    }

    #[test]
    fn compact_wasi_preserves_live_tags_drops_dead_tags_and_keeps_section_order() {
        let mut types = TypeSection::new();
        types.ty().function([], []); // 0: _start
        types.ty().function([ValType::I64], []); // 1: dead tag signature
        types.ty().function([ValType::I32], []); // 2: live tag signature

        let mut functions = FunctionSection::new();
        functions.function(0);

        let mut memories = MemorySection::new();
        memories.memory(MemoryType {
            minimum: 1,
            maximum: Some(1),
            memory64: false,
            shared: false,
            page_size_log2: None,
        });

        let mut tags = TagSection::new();
        tags.tag(TagType {
            kind: TagKind::Exception,
            func_type_idx: 1,
        });
        tags.tag(TagType {
            kind: TagKind::Exception,
            func_type_idx: 2,
        });

        let mut globals = GlobalSection::new();
        globals.global(
            GlobalType {
                val_type: ValType::I32,
                mutable: false,
                shared: false,
            },
            &ConstExpr::i32_const(7),
        );

        let mut exports = ExportSection::new();
        exports.export("_start", ExportKind::Func, 0);
        exports.export("memory", ExportKind::Memory, 0);

        let mut body = Function::new([]);
        body.instruction(&Instruction::GlobalGet(0));
        body.instruction(&Instruction::Drop);
        body.instruction(&Instruction::Block(BlockType::Result(ValType::I32)));
        body.instruction(&Instruction::TryTable(
            BlockType::Empty,
            Cow::Borrowed(&[Catch::One { tag: 1, label: 0 }]),
        ));
        body.instruction(&Instruction::I32Const(42));
        body.instruction(&Instruction::Throw(1));
        body.instruction(&Instruction::End);
        body.instruction(&Instruction::I32Const(0));
        body.instruction(&Instruction::End);
        body.instruction(&Instruction::Drop);
        body.instruction(&Instruction::End);

        let mut code = CodeSection::new();
        code.function(&body);

        let mut module = Module::new();
        module
            .section(&types)
            .section(&functions)
            .section(&memories)
            .section(&tags)
            .section(&globals)
            .section(&exports)
            .section(&code);
        let input = module.finish();

        let compacted =
            compact_wasi_module(&input, None).expect("WASI compaction handles live/dead tags");

        let mut section_ids = Vec::new();
        let mut tag_count = 0u32;
        let mut saw_throw_zero = false;
        let mut saw_catch_zero = false;
        for payload in parser().parse_all(&compacted) {
            let payload = payload.unwrap();
            if let Some((id, _)) = payload.as_section() {
                section_ids.push(id);
            }
            match payload {
                Payload::TagSection(reader) => tag_count = reader.count(),
                Payload::CodeSectionEntry(entry) => {
                    for op in entry.get_operators_reader().unwrap() {
                        match op.unwrap() {
                            Operator::Throw { tag_index } => {
                                assert_eq!(tag_index, 0);
                                saw_throw_zero = true;
                            }
                            Operator::TryTable { try_table } => {
                                assert_eq!(
                                    try_table.catches,
                                    vec![wasmparser::Catch::One { tag: 0, label: 0 }]
                                );
                                saw_catch_zero = true;
                            }
                            _ => {}
                        }
                    }
                }
                _ => {}
            }
        }
        assert_eq!(tag_count, 1, "dead tag 0 must be stripped");
        assert!(saw_throw_zero && saw_catch_zero);
        let mem_pos = section_ids.iter().position(|&id| id == 5).unwrap();
        let tag_pos = section_ids.iter().position(|&id| id == 13).unwrap();
        let glob_pos = section_ids.iter().position(|&id| id == 6).unwrap();
        assert!(
            mem_pos < tag_pos && tag_pos < glob_pos,
            "TagSection (13) must appear strictly between MemorySection (5) and GlobalSection (6): {section_ids:?}"
        );
    }

    #[test]
    fn compact_wasi_compacts_latin1_and_utf16_string_pool_and_splits_active_zeros() {
        const FNV_OFFSET_BASIS: u64 = 14695981039346656037;
        const FNV_PRIME: u64 = 1099511628211;
        const LATIN1_FLAG: u32 = crate::data::LATIN1_LITERAL_OFFSET_FLAG;

        let mut seg0 = Vec::new();
        let mut seg1 = vec![0xAAu8; 4]; // 4-byte non-16-aligned prefix
        let entries: Vec<&str> = vec![
            "",
            "alpha",
            "unused-string-one",
            "unused-string-two",
            "unused-string-three",
            "unused-string-four",
            "unused-string-five",
            "unused-string-six",
            "unused-string-seven",
            "unused-string-eight",
            "unused-string-nine",
            "unused-string-ten",
            "unused-string-eleven",
            "unused-string-twelve",
            "7",
            "caf\u{2603}", // UTF-16 (needs 2-byte alignment after odd-length Latin-1)
        ];
        for s in &entries {
            let units: Vec<u16> = s.encode_utf16().collect();
            let is_latin1 = units.iter().all(|&u| u <= 0xFF);
            if !is_latin1 && seg0.len() % 2 != 0 {
                seg0.push(0);
            }
            let off = seg0.len() as u32;
            let mut hash = FNV_OFFSET_BASIS;
            for &u in &units {
                hash ^= u64::from(u);
                hash = hash.wrapping_mul(FNV_PRIME);
                if is_latin1 {
                    seg0.push(u as u8);
                } else {
                    seg0.extend_from_slice(&u.to_le_bytes());
                }
            }
            let tagged_off = if is_latin1 { off | LATIN1_FLAG } else { off };
            seg1.extend_from_slice(&hash.to_le_bytes());
            seg1.extend_from_slice(&tagged_off.to_le_bytes());
            seg1.extend_from_slice(&(units.len() as u32).to_le_bytes());
        }
        let orig_seg0_len = seg0.len();

        let mut types = TypeSection::new();
        types.ty().function([], []);
        let mut functions = FunctionSection::new();
        functions.function(0);
        let mut memories = MemorySection::new();
        memories.memory(MemoryType {
            minimum: 1,
            maximum: Some(1),
            memory64: false,
            shared: false,
            page_size_log2: None,
        });
        let mut exports = ExportSection::new();
        exports.export("_start", ExportKind::Func, 0);
        exports.export("memory", ExportKind::Memory, 0);
        // Reference passive seg0 via memory.init (unused in execution but marks seg0 referenced)
        // and reference string ordinals 1 ("alpha") and 15 ("caf☃").
        let mut body = Function::new([]);
        body.instruction(&Instruction::I32Const(1));
        body.instruction(&Instruction::Drop);
        body.instruction(&Instruction::I32Const(15));
        body.instruction(&Instruction::Drop);
        body.instruction(&Instruction::I32Const(0));
        body.instruction(&Instruction::I32Const(0));
        body.instruction(&Instruction::I32Const(0));
        body.instruction(&Instruction::MemoryInit {
            mem: 0,
            data_index: 0,
        });
        body.instruction(&Instruction::End);
        let mut code = CodeSection::new();
        code.function(&body);
        let data_count = DataCountSection { count: 2 };
        let mut data = DataSection::new();
        data.passive(seg0.iter().copied());
        data.active(0, &ConstExpr::i32_const(1024), seg1.iter().copied());

        let mut module = Module::new();
        module
            .section(&types)
            .section(&functions)
            .section(&memories)
            .section(&exports)
            .section(&data_count)
            .section(&code)
            .section(&data);
        let input = module.finish();
        let compacted =
            compact_wasi_module(&input, None).expect("ABI 133 pool compaction succeeds");

        let mut out_passive = Vec::new();
        let mut out_active_mem = vec![0u8; 4096];
        let mut active_chunk_count = 0usize;
        let mut active_payload_bytes = 0usize;
        for payload in parser().parse_all(&compacted) {
            if let Payload::DataSection(reader) = payload.unwrap() {
                for seg in reader {
                    let seg = seg.unwrap();
                    match seg.kind {
                        wasmparser::DataKind::Passive => out_passive.push(seg.data.to_vec()),
                        wasmparser::DataKind::Active { offset_expr, .. } => {
                            let mut ops = offset_expr.get_operators_reader();
                            let Operator::I32Const { value } = ops.read().unwrap() else {
                                panic!("expected i32.const active offset");
                            };
                            let start = value as usize;
                            out_active_mem[start..start + seg.data.len()].copy_from_slice(seg.data);
                            active_chunk_count += 1;
                            active_payload_bytes += seg.data.len();
                        }
                    }
                }
            }
        }
        assert_eq!(out_passive.len(), 1);
        let new_seg0 = &out_passive[0];
        assert!(
            new_seg0.len() < orig_seg0_len / 2,
            "unused strings should be stripped: {} -> {}",
            orig_seg0_len,
            new_seg0.len()
        );
        assert!(
            active_chunk_count >= 2 && active_payload_bytes < seg1.len(),
            "dead descriptor rows should be split into sparse active chunks: chunks={active_chunk_count} bytes={active_payload_bytes}/{}",
            seg1.len()
        );
        // Verify prefix and retained entries 1 ("alpha"), 14 ("7"), 15 ("caf☃").
        assert_eq!(&out_active_mem[1024..1028], &[0xAAu8; 4]);
        let check_row = |idx: usize, expected: &str, expect_latin1: bool| {
            let row = 1024 + 4 + idx * 16;
            let raw_off = u32::from_le_bytes(out_active_mem[row + 8..row + 12].try_into().unwrap());
            let len =
                u32::from_le_bytes(out_active_mem[row + 12..row + 16].try_into().unwrap()) as usize;
            assert_eq!((raw_off & LATIN1_FLAG) != 0, expect_latin1);
            let off = (raw_off & !LATIN1_FLAG) as usize;
            let units: Vec<u16> = expected.encode_utf16().collect();
            assert_eq!(len, units.len());
            if expect_latin1 {
                assert_eq!(&new_seg0[off..off + len], expected.as_bytes());
            } else {
                assert_eq!(off % 2, 0, "UTF-16 literal must stay 2-byte aligned");
                let got: Vec<u16> = new_seg0[off..off + len * 2]
                    .chunks_exact(2)
                    .map(|c| u16::from_le_bytes(c.try_into().unwrap()))
                    .collect();
                assert_eq!(got, units);
            }
        };
        check_row(1, "alpha", true);
        check_row(14, "7", true);
        check_row(15, "caf\u{2603}", false);
        // Unused row 5 must be zeroed.
        let dead_row = 1024 + 4 + 5 * 16;
        assert_eq!(&out_active_mem[dead_row..dead_row + 16], &[0u8; 16]);
    }

    #[test]
    fn compact_wasi_folds_uninstantiated_gc_casts_and_drops_dead_types_and_helpers() {
        use wasm_encoder::{
            BlockType, CompositeInnerType, CompositeType, ExportKind, FieldType, Function,
            HeapType, Instruction, RefType, StorageType, StructType, SubType, ValType,
        };

        // Type 0: Base (non-final empty struct)
        // Type 1: Live (final sub of Base, instantiated via struct.new 1)
        // Type 2: Dead (final sub of Base, NEVER instantiated)
        // Type 3: () -> ()
        // Type 4: ((ref 2)) -> ()
        let mut types = TypeSection::new();
        types.ty().rec([
            SubType {
                is_final: false,
                supertype_idx: None,
                composite_type: CompositeType {
                    inner: CompositeInnerType::Struct(StructType {
                        fields: Box::new([]),
                    }),
                    shared: false,
                    descriptor: None,
                    describes: None,
                },
            },
            SubType {
                is_final: true,
                supertype_idx: Some(0),
                composite_type: CompositeType {
                    inner: CompositeInnerType::Struct(StructType {
                        fields: Box::new([FieldType {
                            element_type: StorageType::Val(ValType::I32),
                            mutable: false,
                        }]),
                    }),
                    shared: false,
                    descriptor: None,
                    describes: None,
                },
            },
            SubType {
                is_final: true,
                supertype_idx: Some(0),
                composite_type: CompositeType {
                    inner: CompositeInnerType::Struct(StructType {
                        fields: Box::new([FieldType {
                            element_type: StorageType::Val(ValType::I64),
                            mutable: false,
                        }]),
                    }),
                    shared: false,
                    descriptor: None,
                    describes: None,
                },
            },
        ]);
        types.ty().function([], []);
        types.ty().function(
            [ValType::Ref(RefType {
                nullable: false,
                heap_type: HeapType::Concrete(2),
            })],
            [],
        );

        let mut functions = FunctionSection::new();
        functions.function(3); // func 0: _start
        functions.function(4); // func 1: dead_helper

        let mut exports = ExportSection::new();
        exports.export("_start", ExportKind::Func, 0);

        let mut code = CodeSection::new();
        // func 0: creates Live, tests ref.test (ref 2) and br_on_cast eqref (ref 2)
        let mut start = Function::new([(1, ValType::Ref(RefType::EQREF))]);
        start.instruction(&Instruction::I32Const(42));
        start.instruction(&Instruction::StructNew(1));
        start.instruction(&Instruction::LocalSet(0));
        // Dead ref.test + if (then calls dead_helper)
        start.instruction(&Instruction::LocalGet(0));
        start.instruction(&Instruction::RefTestNonNull(HeapType::Concrete(2)));
        start.instruction(&Instruction::If(BlockType::Empty));
        start.instruction(&Instruction::LocalGet(0));
        start.instruction(&Instruction::RefCastNonNull(HeapType::Concrete(2)));
        start.instruction(&Instruction::Call(1));
        start.instruction(&Instruction::End);
        // Dead br_on_cast ladder inside Block(Result((ref 2)))
        start.instruction(&Instruction::Block(BlockType::Empty));
        start.instruction(&Instruction::Block(BlockType::Result(ValType::Ref(
            RefType {
                nullable: false,
                heap_type: HeapType::Concrete(2),
            },
        ))));
        start.instruction(&Instruction::LocalGet(0));
        start.instruction(&Instruction::BrOnCast {
            relative_depth: 0,
            from_ref_type: RefType::EQREF,
            to_ref_type: RefType {
                nullable: false,
                heap_type: HeapType::Concrete(2),
            },
        });
        start.instruction(&Instruction::Drop);
        start.instruction(&Instruction::Br(1));
        start.instruction(&Instruction::End);
        start.instruction(&Instruction::Call(1));
        start.instruction(&Instruction::End);
        start.instruction(&Instruction::End);
        code.function(&start);

        let mut dead_helper = Function::new([]);
        dead_helper.instruction(&Instruction::End);
        code.function(&dead_helper);

        let mut module = Module::new();
        module
            .section(&types)
            .section(&functions)
            .section(&exports)
            .section(&code);
        let input = module.finish();
        super::super::validate_wasi_bytes(&input).expect("input module validates");

        let compacted = compact_wasi_module(&input, None).expect("dead-cast compaction succeeds");
        super::super::validate_wasi_bytes(&compacted).expect("compacted module validates");

        let mut func_count = 0usize;
        let mut struct_types = 0usize;
        let mut saw_cast_or_test = false;
        for payload in parser().parse_all(&compacted) {
            match payload.unwrap() {
                Payload::TypeSection(reader) => {
                    for group in reader {
                        for sub in group.unwrap().into_types() {
                            if matches!(
                                sub.composite_type.inner,
                                wasmparser::CompositeInnerType::Struct(_)
                            ) {
                                struct_types += 1;
                            }
                        }
                    }
                }
                Payload::FunctionSection(reader) => {
                    func_count = reader.count() as usize;
                }
                Payload::CodeSectionEntry(body) => {
                    for op in body.get_operators_reader().unwrap() {
                        if matches!(
                            op.unwrap(),
                            Operator::RefTestNonNull { .. }
                                | Operator::BrOnCast { .. }
                                | Operator::RefCastNonNull { .. }
                        ) {
                            saw_cast_or_test = true;
                        }
                    }
                }
                _ => {}
            }
        }
        assert_eq!(
            func_count, 1,
            "dead_helper should be eliminated after cast folding"
        );
        assert!(
            !saw_cast_or_test,
            "all casts/tests to uninstantiated Dead type should be folded away"
        );
        assert_eq!(
            struct_types, 2,
            "only Base and Live struct types should remain (Dead dropped)"
        );
    }
}
