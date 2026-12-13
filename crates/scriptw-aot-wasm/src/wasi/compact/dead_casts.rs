//! Closed-world pruning of casts and type tests targeting GC struct/array types
//! that have zero construction sites anywhere in a self-contained WASI module.
//!
//! Because a standalone WASI module owns its entire GC heap (imports/exports
//! carry only core scalars), a concrete non-function GC type with no
//! `struct.new*` / `array.new*` site (and no instantiated subtype) can never be
//! inhabited by a non-null reference at runtime. This pass:
//! 1. Collects all instantiated concrete GC struct/array types and closes them
//!    upward along `supertype_idx`.
//! 2. Folds `ref.test (ref $Dead)` followed by `if` / `i32.eqz; if` directly,
//!    and replaces remaining `ref.test (ref $Dead)` with `drop; i32.const 0`.
//! 3. Eliminates dead `br_on_cast ... (ref $Dead)` instructions and any
//!    `block (result (ref $Dead))` whose only incoming branch was such a cast
//!    and whose fallthrough ends unconditionally, along with the unreachable
//!    handler tail after that block's `end`.
//! 4. Drops now-unreferenced non-parameter locals from rewritten bodies so
//!    subsequent type compaction removes dead GC types completely.

use std::collections::{BTreeMap, BTreeSet};

use wasm_encoder::reencode::{Reencode, RoundtripReencoder};
use wasm_encoder::{CodeSection, Function, Instruction, Module, RawSection, ValType};
use wasmparser::{
    BlockType, Catch, CompositeInnerType, FunctionBody, HeapType, Operator, Payload, TypeRef,
    UnpackedIndex,
};

use super::{err, parser, EmitError};

struct TypeInfo {
    is_gc_aggregate: bool,
    supertype: Option<u32>,
    param_count: u32,
}

fn concrete_module_type(hty: HeapType) -> Option<u32> {
    match hty {
        HeapType::Concrete(UnpackedIndex::Module(idx)) => Some(idx),
        _ => None,
    }
}

fn collect_valtype_concrete(ty: wasmparser::ValType, out: &mut BTreeSet<u32>) {
    if let wasmparser::ValType::Ref(rt) = ty {
        if let Some(idx) = concrete_module_type(rt.heap_type()) {
            out.insert(idx);
        }
    }
}

fn is_opener(op: &Operator<'_>) -> bool {
    matches!(
        op,
        Operator::Block { .. }
            | Operator::Loop { .. }
            | Operator::If { .. }
            | Operator::TryTable { .. }
    )
}

fn is_terminator(op: &Operator<'_>) -> bool {
    matches!(
        op,
        Operator::Unreachable
            | Operator::Br { .. }
            | Operator::BrTable { .. }
            | Operator::Return
            | Operator::ReturnCall { .. }
            | Operator::ReturnCallIndirect { .. }
            | Operator::ReturnCallRef { .. }
            | Operator::Throw { .. }
            | Operator::ThrowRef
    )
}

/// Find matching `Else` (if any at depth 0) and `End` for the opener at `start`.
fn find_frame_bounds(ops: &[Operator<'_>], start: usize) -> Option<(Option<usize>, usize)> {
    let mut depth = 0usize;
    let mut else_idx = None;
    for (idx, op) in ops.iter().enumerate().skip(start + 1) {
        if is_opener(op) {
            depth += 1;
        } else if matches!(op, Operator::Else) && depth == 0 {
            else_idx = Some(idx);
        } else if matches!(op, Operator::End) {
            if depth == 0 {
                return Some((else_idx, idx));
            }
            depth -= 1;
        }
    }
    None
}

/// Skip instructions inside a dead tail up to the enclosing `Else` or `End` at depth 0.
/// Returns the index of that enclosing `Else` or `End`.
fn find_enclosing_tail_stop(ops: &[Operator<'_>], start: usize) -> usize {
    let mut depth = 0usize;
    let mut idx = start;
    while idx < ops.len() {
        let op = &ops[idx];
        if is_opener(op) {
            depth += 1;
        } else if matches!(op, Operator::Else) && depth == 0 {
            return idx;
        } else if matches!(op, Operator::End) {
            if depth == 0 {
                return idx;
            }
            depth -= 1;
        }
        idx += 1;
    }
    ops.len()
}

fn is_dead_gc_type(hty: HeapType, types: &[TypeInfo], instantiated: &BTreeSet<u32>) -> bool {
    let Some(idx) = concrete_module_type(hty) else {
        return false;
    };
    types
        .get(idx as usize)
        .is_some_and(|info| info.is_gc_aggregate && !instantiated.contains(&idx))
}

fn is_dead_non_null_block_result(
    blockty: BlockType,
    types: &[TypeInfo],
    instantiated: &BTreeSet<u32>,
) -> bool {
    matches!(
        blockty,
        BlockType::Type(wasmparser::ValType::Ref(rt))
            if !rt.is_nullable() && is_dead_gc_type(rt.heap_type(), types, instantiated)
    )
}

/// Checks whether a `Block(result (ref $Dead))` at `block_start..=block_end` can
/// be elided cleanly:
/// - No live branch/catch targets `block_start` (only dead `BrOnCast` to a dead
///   non-null concrete type, which will itself be dropped, may target it).
/// - Its body terminates unconditionally before `block_end` (or ends with a
///   nested dead block that itself terminates unconditionally).
fn can_elide_dead_block(
    ops: &[Operator<'_>],
    block_start: usize,
    block_end: usize,
    types: &[TypeInfo],
    instantiated: &BTreeSet<u32>,
) -> bool {
    let mut depth = 0u32;
    let mut last_top_op: Option<usize> = None;
    let mut idx = block_start + 1;
    while idx < block_end {
        let op = &ops[idx];
        if depth == 0 {
            last_top_op = Some(idx);
        }
        match op {
            Operator::Block { .. } | Operator::Loop { .. } | Operator::If { .. } => {
                depth += 1;
            }
            Operator::TryTable { try_table } => {
                for catch in &try_table.catches {
                    let label = match *catch {
                        Catch::One { label, .. }
                        | Catch::OneRef { label, .. }
                        | Catch::All { label }
                        | Catch::AllRef { label } => label,
                    };
                    if label == depth {
                        return false;
                    }
                }
                depth += 1;
            }
            Operator::End => {
                if depth == 0 {
                    return false;
                }
                depth -= 1;
            }
            Operator::Br { relative_depth }
            | Operator::BrIf { relative_depth }
            | Operator::BrOnNull { relative_depth }
            | Operator::BrOnNonNull { relative_depth }
            | Operator::BrOnCastFail { relative_depth, .. } => {
                if *relative_depth == depth {
                    return false;
                }
            }
            Operator::BrOnCast {
                relative_depth,
                to_ref_type,
                ..
            } => {
                if *relative_depth == depth
                    && (to_ref_type.is_nullable()
                        || !is_dead_gc_type(to_ref_type.heap_type(), types, instantiated))
                {
                    return false;
                }
            }
            Operator::BrTable { targets } => {
                if targets.default() == depth {
                    return false;
                }
                for t in targets.targets() {
                    if t.ok() == Some(depth) {
                        return false;
                    }
                }
            }
            _ => {}
        }
        idx += 1;
    }
    let Some(last_idx) = last_top_op else {
        return false;
    };
    if is_terminator(&ops[last_idx]) {
        return true;
    }
    // Also accept a nested dead block whose own `end` sits right before `block_end`
    // (such as `object_header_projection`'s nested `block (result (ref $T))` ladder).
    if matches!(ops[last_idx], Operator::End) {
        let mut scan = block_start + 1;
        let mut nested_start = None;
        let mut d = 0usize;
        while scan < last_idx {
            if is_opener(&ops[scan]) {
                if d == 0 {
                    nested_start = Some(scan);
                }
                d += 1;
            } else if matches!(ops[scan], Operator::End) {
                d -= 1;
            }
            scan += 1;
        }
        if let Some(ns) = nested_start {
            if let Operator::Block { blockty } = ops[ns] {
                if is_dead_non_null_block_result(blockty, types, instantiated) {
                    return can_elide_dead_block(ops, ns, last_idx, types, instantiated);
                }
            }
        }
    }
    false
}

/// Adjust a relative branch depth `d` across open frames (`true` = kept, `false` = elided).
fn remap_depth(frames: &[bool], d: u32) -> Result<u32, EmitError> {
    let len = frames.len();
    let d_usize = d as usize;
    if d_usize >= len {
        return Err(err(
            "branch depth exceeds open control frames in dead-cast pass",
        ));
    }
    let target_idx = len - 1 - d_usize;
    if !frames[target_idx] {
        return Err(err("live branch targeted an elided dead-type block"));
    }
    let kept_between = frames[target_idx + 1..].iter().filter(|&&k| k).count();
    Ok(kept_between as u32)
}

#[derive(Clone, Copy)]
enum FrameAction {
    /// Ordinary frame: emit `End` on close.
    Keep,
    /// `If` folded to `Block` (constant-false `If..Else` or constant-true `If`): emit `End`.
    FoldedBlock,
    /// Elided dead `Block(result (ref $Dead))`: emit no `End`, skip unreachable tail.
    ElidedDeadBlock,
}

fn rewrite_body(
    body: &FunctionBody<'_>,
    param_count: u32,
    types: &[TypeInfo],
    instantiated: &BTreeSet<u32>,
) -> Result<(bool, Function), EmitError> {
    let mut locals_orig = Vec::new();
    for entry in body.get_locals_reader().map_err(err)? {
        let (count, val_type) = entry.map_err(err)?;
        let encoded = RoundtripReencoder.val_type(val_type).map_err(err)?;
        for _ in 0..count {
            locals_orig.push(encoded);
        }
    }
    let mut ops = Vec::new();
    let mut reader = body.get_operators_reader().map_err(err)?;
    while !reader.eof() {
        ops.push(reader.read().map_err(err)?);
    }
    // Strip the final function-closing `End` during body walk and re-emit at the end.
    if !matches!(ops.last(), Some(Operator::End)) {
        return Err(err("function body does not terminate with End"));
    }
    let body_ops = &ops[..ops.len() - 1];

    // Precompute which dead blocks can be elided.
    let mut elidable_blocks = BTreeSet::new();
    for (idx, op) in body_ops.iter().enumerate() {
        if let Operator::Block { blockty } = *op {
            if is_dead_non_null_block_result(blockty, types, instantiated) {
                if let Some((None, end_idx)) = find_frame_bounds(body_ops, idx) {
                    if can_elide_dead_block(body_ops, idx, end_idx, types, instantiated) {
                        elidable_blocks.insert(idx);
                    }
                }
            }
        }
    }

    let mut changed = false;
    let mut out_insns: Vec<Instruction<'_>> = Vec::with_capacity(body_ops.len());
    // Frame 0 is the implicit function body frame (always kept).
    let mut frames_kept: Vec<bool> = vec![true];
    let mut frame_actions: Vec<FrameAction> = Vec::new();
    // For folded `If .. Else .. End` where we kept the `Then` arm (from `RefTest; I32Eqz; If`),
    // record the `Else` index so when we hit it we skip straight to `End`.
    let mut skip_else_to_end: BTreeMap<usize, usize> = BTreeMap::new();

    let mut i = 0usize;
    while i < body_ops.len() {
        if let Some(&end_idx) = skip_else_to_end.get(&i) {
            // Reached the dead `Else` of a folded true `If`: jump directly to its `End`.
            i = end_idx;
            continue;
        }
        let op = &body_ops[i];
        match op {
            Operator::RefTestNonNull { hty } if is_dead_gc_type(*hty, types, instantiated) => {
                changed = true;
                // Pattern 1: `ref.test (ref $Dead); if (Empty|Type) ... [else ...] end`
                if let Some(Operator::If { blockty }) = body_ops.get(i + 1) {
                    if matches!(blockty, BlockType::Empty | BlockType::Type(_)) {
                        if let Some((else_idx, end_idx)) = find_frame_bounds(body_ops, i + 1) {
                            out_insns.push(Instruction::Drop);
                            match else_idx {
                                None => {
                                    // Dead empty `if` with no `else`: drop entire `if..end`.
                                    i = end_idx + 1;
                                    continue;
                                }
                                Some(e_idx) => {
                                    // Dead `then`, live `else`: turn into `block <else> end`.
                                    let bt =
                                        RoundtripReencoder.block_type(*blockty).map_err(err)?;
                                    out_insns.push(Instruction::Block(bt));
                                    frames_kept.push(true);
                                    frame_actions.push(FrameAction::FoldedBlock);
                                    i = e_idx + 1;
                                    continue;
                                }
                            }
                        }
                    }
                }
                // Pattern 2: `ref.test (ref $Dead); i32.eqz; if (Empty|Type) ... [else ...] end`
                if matches!(body_ops.get(i + 1), Some(Operator::I32Eqz)) {
                    if let Some(Operator::If { blockty }) = body_ops.get(i + 2) {
                        if matches!(blockty, BlockType::Empty | BlockType::Type(_)) {
                            if let Some((else_idx, end_idx)) = find_frame_bounds(body_ops, i + 2) {
                                out_insns.push(Instruction::Drop);
                                let bt = RoundtripReencoder.block_type(*blockty).map_err(err)?;
                                out_insns.push(Instruction::Block(bt));
                                frames_kept.push(true);
                                frame_actions.push(FrameAction::FoldedBlock);
                                if let Some(e_idx) = else_idx {
                                    skip_else_to_end.insert(e_idx, end_idx);
                                }
                                i += 3;
                                continue;
                            }
                        }
                    }
                }
                // Fallback: always false.
                out_insns.push(Instruction::Drop);
                out_insns.push(Instruction::I32Const(0));
                i += 1;
                continue;
            }
            Operator::BrOnCast { to_ref_type, .. }
                if !to_ref_type.is_nullable()
                    && is_dead_gc_type(to_ref_type.heap_type(), types, instantiated) =>
            {
                changed = true;
                i += 1;
                continue;
            }
            Operator::Block { .. } if elidable_blocks.contains(&i) => {
                changed = true;
                frames_kept.push(false);
                frame_actions.push(FrameAction::ElidedDeadBlock);
                i += 1;
                continue;
            }
            Operator::Block { blockty } => {
                let bt = RoundtripReencoder.block_type(*blockty).map_err(err)?;
                out_insns.push(Instruction::Block(bt));
                frames_kept.push(true);
                frame_actions.push(FrameAction::Keep);
                i += 1;
                continue;
            }
            Operator::Loop { blockty } => {
                let bt = RoundtripReencoder.block_type(*blockty).map_err(err)?;
                out_insns.push(Instruction::Loop(bt));
                frames_kept.push(true);
                frame_actions.push(FrameAction::Keep);
                i += 1;
                continue;
            }
            Operator::If { blockty } => {
                let bt = RoundtripReencoder.block_type(*blockty).map_err(err)?;
                out_insns.push(Instruction::If(bt));
                frames_kept.push(true);
                frame_actions.push(FrameAction::Keep);
                i += 1;
                continue;
            }
            Operator::TryTable { try_table } => {
                let bt = RoundtripReencoder.block_type(try_table.ty).map_err(err)?;
                let mut catches = Vec::with_capacity(try_table.catches.len());
                for c in &try_table.catches {
                    catches.push(match *c {
                        Catch::One { tag, label } => wasm_encoder::Catch::One {
                            tag,
                            label: remap_depth(&frames_kept, label)?,
                        },
                        Catch::OneRef { tag, label } => wasm_encoder::Catch::OneRef {
                            tag,
                            label: remap_depth(&frames_kept, label)?,
                        },
                        Catch::All { label } => wasm_encoder::Catch::All {
                            label: remap_depth(&frames_kept, label)?,
                        },
                        Catch::AllRef { label } => wasm_encoder::Catch::AllRef {
                            label: remap_depth(&frames_kept, label)?,
                        },
                    });
                }
                out_insns.push(Instruction::TryTable(bt, catches.into()));
                frames_kept.push(true);
                frame_actions.push(FrameAction::Keep);
                i += 1;
                continue;
            }
            Operator::End => {
                frames_kept.pop();
                match frame_actions.pop() {
                    Some(FrameAction::Keep | FrameAction::FoldedBlock) => {
                        out_insns.push(Instruction::End);
                        i += 1;
                    }
                    Some(FrameAction::ElidedDeadBlock) => {
                        // Skip the unreachable tail following the elided dead block up to
                        // the enclosing frame's Else or End.
                        i = find_enclosing_tail_stop(body_ops, i + 1);
                    }
                    None => {
                        return Err(err("unbalanced End in dead-cast pass"));
                    }
                }
                continue;
            }
            Operator::Br { relative_depth } => {
                out_insns.push(Instruction::Br(remap_depth(&frames_kept, *relative_depth)?));
            }
            Operator::BrIf { relative_depth } => {
                out_insns.push(Instruction::BrIf(remap_depth(
                    &frames_kept,
                    *relative_depth,
                )?));
            }
            Operator::BrOnNull { relative_depth } => {
                out_insns.push(Instruction::BrOnNull(remap_depth(
                    &frames_kept,
                    *relative_depth,
                )?));
            }
            Operator::BrOnNonNull { relative_depth } => {
                out_insns.push(Instruction::BrOnNonNull(remap_depth(
                    &frames_kept,
                    *relative_depth,
                )?));
            }
            Operator::BrOnCast {
                relative_depth,
                from_ref_type,
                to_ref_type,
            } => {
                out_insns.push(Instruction::BrOnCast {
                    relative_depth: remap_depth(&frames_kept, *relative_depth)?,
                    from_ref_type: RoundtripReencoder.ref_type(*from_ref_type).map_err(err)?,
                    to_ref_type: RoundtripReencoder.ref_type(*to_ref_type).map_err(err)?,
                });
            }
            Operator::BrOnCastFail {
                relative_depth,
                from_ref_type,
                to_ref_type,
            } => {
                out_insns.push(Instruction::BrOnCastFail {
                    relative_depth: remap_depth(&frames_kept, *relative_depth)?,
                    from_ref_type: RoundtripReencoder.ref_type(*from_ref_type).map_err(err)?,
                    to_ref_type: RoundtripReencoder.ref_type(*to_ref_type).map_err(err)?,
                });
            }
            Operator::BrTable { targets } => {
                let default = remap_depth(&frames_kept, targets.default())?;
                let mut labels = Vec::new();
                for t in targets.targets() {
                    labels.push(remap_depth(&frames_kept, t.map_err(err)?)?);
                }
                out_insns.push(Instruction::BrTable(labels.into(), default));
            }
            _ => {
                out_insns.push(RoundtripReencoder.instruction(op.clone()).map_err(err)?);
            }
        }
        i += 1;
    }

    // Compact away unreferenced non-parameter locals so dead GC types in local
    // declarations are dropped too.
    let mut used_locals = vec![false; locals_orig.len()];
    for insn in &out_insns {
        let idx = match *insn {
            Instruction::LocalGet(idx)
            | Instruction::LocalSet(idx)
            | Instruction::LocalTee(idx) => Some(idx),
            _ => None,
        };
        if let Some(idx) = idx {
            if idx >= param_count {
                if let Some(slot) = used_locals.get_mut((idx - param_count) as usize) {
                    *slot = true;
                }
            }
        }
    }
    let mut local_remap: Vec<u32> = Vec::with_capacity(locals_orig.len());
    let mut new_locals: Vec<ValType> = Vec::with_capacity(locals_orig.len());
    let mut next_local = param_count;
    for (idx, &ty) in locals_orig.iter().enumerate() {
        if used_locals[idx] {
            local_remap.push(next_local);
            new_locals.push(ty);
            next_local += 1;
        } else {
            local_remap.push(u32::MAX);
            changed = true;
        }
    }
    if !changed {
        return Ok((false, Function::new([])));
    }
    let mut encoded_locals: Vec<(u32, ValType)> = Vec::new();
    for ty in new_locals {
        if let Some((count, last)) = encoded_locals.last_mut() {
            if *last == ty {
                *count += 1;
                continue;
            }
        }
        encoded_locals.push((1, ty));
    }
    let mut function = Function::new(encoded_locals);
    for insn in &mut out_insns {
        match insn {
            Instruction::LocalGet(idx)
            | Instruction::LocalSet(idx)
            | Instruction::LocalTee(idx)
                if *idx >= param_count =>
            {
                *idx = local_remap[(*idx - param_count) as usize];
            }
            _ => {}
        }
        function.instruction(insn);
    }
    function.instruction(&Instruction::End);
    Ok((true, function))
}

/// Rewrite a compacted self-contained WASI module to fold casts/tests against
/// uninstantiated concrete GC struct/array types. Returns `Ok(None)` if nothing
/// changed.
pub(super) fn prune_uninstantiated_casts(bytes: &[u8]) -> Result<Option<Vec<u8>>, EmitError> {
    let mut types: Vec<TypeInfo> = Vec::new();
    let mut func_import_types: Vec<u32> = Vec::new();
    let mut def_func_types: Vec<u32> = Vec::new();
    let mut bodies: Vec<FunctionBody<'_>> = Vec::new();
    let mut instantiated: BTreeSet<u32> = BTreeSet::new();
    let mut export_funcs: Vec<u32> = Vec::new();
    let mut tag_types: Vec<u32> = Vec::new();

    for payload in parser().parse_all(bytes) {
        match payload.map_err(err)? {
            Payload::TypeSection(reader) => {
                for group in reader {
                    for sub in group.map_err(err)?.into_types() {
                        let supertype = sub.supertype_idx.and_then(|u| match u.unpack() {
                            UnpackedIndex::Module(idx) => Some(idx),
                            _ => None,
                        });
                        let (is_gc_aggregate, param_count) = match &sub.composite_type.inner {
                            CompositeInnerType::Struct(_) | CompositeInnerType::Array(_) => {
                                (true, 0)
                            }
                            CompositeInnerType::Func(f) => (false, f.params().len() as u32),
                            _ => (false, 0),
                        };
                        types.push(TypeInfo {
                            is_gc_aggregate,
                            supertype,
                            param_count,
                        });
                    }
                }
            }
            Payload::ImportSection(reader) => {
                for imp in reader.into_imports() {
                    let imp = imp.map_err(err)?;
                    match imp.ty {
                        TypeRef::Func(ty) | TypeRef::FuncExact(ty) => func_import_types.push(ty),
                        TypeRef::Tag(tag) => tag_types.push(tag.func_type_idx),
                        TypeRef::Global(g) => {
                            collect_valtype_concrete(g.content_type, &mut instantiated)
                        }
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
            Payload::GlobalSection(reader) => {
                for g in reader {
                    let g = g.map_err(err)?;
                    for op in g.init_expr.get_operators_reader() {
                        record_allocation(&op.map_err(err)?, &mut instantiated);
                    }
                }
            }
            Payload::ExportSection(reader) => {
                for exp in reader {
                    let exp = exp.map_err(err)?;
                    if matches!(
                        exp.kind,
                        wasmparser::ExternalKind::Func | wasmparser::ExternalKind::FuncExact
                    ) {
                        export_funcs.push(exp.index);
                    }
                }
            }
            Payload::CodeSectionEntry(body) => {
                for op in body.get_operators_reader().map_err(err)? {
                    record_allocation(&op.map_err(err)?, &mut instantiated);
                }
                bodies.push(body);
            }
            _ => {}
        }
    }

    // Conservatively mark any concrete GC type referenced in import/export/tag signatures.
    let mut boundary_sig_types: BTreeSet<u32> = BTreeSet::new();
    boundary_sig_types.extend(func_import_types.iter().copied());
    boundary_sig_types.extend(tag_types.iter().copied());
    let num_imports = func_import_types.len() as u32;
    for func_idx in export_funcs {
        let sig = if func_idx < num_imports {
            func_import_types[func_idx as usize]
        } else {
            def_func_types[(func_idx - num_imports) as usize]
        };
        boundary_sig_types.insert(sig);
    }
    if !boundary_sig_types.is_empty() {
        let mut cursor = 0u32;
        for payload in parser().parse_all(bytes) {
            if let Payload::TypeSection(reader) = payload.map_err(err)? {
                for group in reader {
                    for sub in group.map_err(err)?.into_types() {
                        if boundary_sig_types.contains(&cursor) {
                            if let CompositeInnerType::Func(f) = &sub.composite_type.inner {
                                for &p in f.params().iter().chain(f.results().iter()) {
                                    collect_valtype_concrete(p, &mut instantiated);
                                }
                            }
                        }
                        cursor += 1;
                    }
                }
            }
        }
    }

    // Close instantiated types upward along `supertype_idx`.
    let seeds: Vec<u32> = instantiated.iter().copied().collect();
    for mut ty in seeds {
        while let Some(parent) = types.get(ty as usize).and_then(|t| t.supertype) {
            if !instantiated.insert(parent) {
                break;
            }
            ty = parent;
        }
    }

    let mut any_changed = false;
    let mut code = CodeSection::new();
    for (idx, body) in bodies.iter().enumerate() {
        let sig = def_func_types[idx];
        let param_count = types[sig as usize].param_count;
        let (changed, rewritten) = rewrite_body(body, param_count, &types, &instantiated)?;
        if changed {
            any_changed = true;
            code.function(&rewritten);
        } else {
            code.raw(&bytes[body.range()]);
        }
    }
    if !any_changed {
        return Ok(None);
    }

    let mut module = Module::new();
    for payload in parser().parse_all(bytes) {
        if let Some((id, range)) = payload.map_err(err)?.as_section() {
            if id == 10 {
                module.section(&code);
            } else {
                module.section(&RawSection {
                    id,
                    data: &bytes[range],
                });
            }
        }
    }
    Ok(Some(module.finish()))
}

fn record_allocation(op: &Operator<'_>, instantiated: &mut BTreeSet<u32>) {
    match *op {
        Operator::StructNew { struct_type_index }
        | Operator::StructNewDefault { struct_type_index } => {
            instantiated.insert(struct_type_index);
        }
        Operator::ArrayNew { array_type_index }
        | Operator::ArrayNewDefault { array_type_index }
        | Operator::ArrayNewFixed {
            array_type_index, ..
        }
        | Operator::ArrayNewData {
            array_type_index, ..
        }
        | Operator::ArrayNewElem {
            array_type_index, ..
        } => {
            instantiated.insert(array_type_index);
        }
        _ => {}
    }
}

fn record_direct_gc_op(op: &Operator<'_>, used: &mut BTreeSet<u32>) {
    match *op {
        Operator::StructNew { struct_type_index }
        | Operator::StructNewDefault { struct_type_index }
        | Operator::StructGet {
            struct_type_index, ..
        }
        | Operator::StructGetS {
            struct_type_index, ..
        }
        | Operator::StructGetU {
            struct_type_index, ..
        }
        | Operator::StructSet {
            struct_type_index, ..
        } => {
            used.insert(struct_type_index);
        }
        Operator::ArrayNew { array_type_index }
        | Operator::ArrayNewDefault { array_type_index }
        | Operator::ArrayNewFixed {
            array_type_index, ..
        }
        | Operator::ArrayNewData {
            array_type_index, ..
        }
        | Operator::ArrayNewElem {
            array_type_index, ..
        }
        | Operator::ArrayGet { array_type_index }
        | Operator::ArrayGetS { array_type_index }
        | Operator::ArrayGetU { array_type_index }
        | Operator::ArraySet { array_type_index }
        | Operator::ArrayFill { array_type_index }
        | Operator::ArrayInitData {
            array_type_index, ..
        }
        | Operator::ArrayInitElem {
            array_type_index, ..
        } => {
            used.insert(array_type_index);
        }
        Operator::ArrayCopy {
            array_type_index_dst,
            array_type_index_src,
        } => {
            used.insert(array_type_index_dst);
            used.insert(array_type_index_src);
        }
        Operator::RefTestNonNull { hty }
        | Operator::RefTestNullable { hty }
        | Operator::RefCastNonNull { hty }
        | Operator::RefCastNullable { hty } => {
            if let wasmparser::HeapType::Concrete(UnpackedIndex::Module(t)) = hty {
                used.insert(t);
            }
        }
        Operator::BrOnCast {
            from_ref_type,
            to_ref_type,
            ..
        }
        | Operator::BrOnCastFail {
            from_ref_type,
            to_ref_type,
            ..
        } => {
            for rt in [from_ref_type, to_ref_type] {
                if let wasmparser::HeapType::Concrete(UnpackedIndex::Module(t)) = rt.heap_type() {
                    used.insert(t);
                }
            }
        }
        Operator::TypedSelect { ty }
        | Operator::Block {
            blockty: BlockType::Type(ty),
        }
        | Operator::Loop {
            blockty: BlockType::Type(ty),
        }
        | Operator::If {
            blockty: BlockType::Type(ty),
        } => record_non_null_valtype(ty, used),
        Operator::TryTable { ref try_table } => {
            if let BlockType::Type(ty) = try_table.ty {
                record_non_null_valtype(ty, used);
            }
        }
        _ => {}
    }
}

fn non_null_type(vt: wasmparser::ValType) -> Option<u32> {
    match vt {
        wasmparser::ValType::Ref(rt) if !rt.is_nullable() => concrete_module_type(rt.heap_type()),
        _ => None,
    }
}

fn record_non_null_valtype(vt: wasmparser::ValType, used: &mut BTreeSet<u32>) {
    if let Some(t) = non_null_type(vt) {
        used.insert(t);
    }
}

struct DeadTypeEraser<'a> {
    erasable: &'a BTreeSet<u32>,
    changed: bool,
}

impl Reencode for DeadTypeEraser<'_> {
    type Error = String;

    fn heap_type(
        &mut self,
        heap_type: wasmparser::HeapType,
    ) -> Result<wasm_encoder::HeapType, wasm_encoder::reencode::Error<String>> {
        if let wasmparser::HeapType::Concrete(UnpackedIndex::Module(t)) = heap_type {
            if self.erasable.contains(&t) {
                self.changed = true;
                return Ok(wasm_encoder::HeapType::Abstract {
                    shared: false,
                    ty: wasm_encoder::AbstractHeapType::None,
                });
            }
        }
        wasm_encoder::reencode::utils::heap_type(self, heap_type)
    }
}

/// Replace nullable references to uninstantiated concrete GC struct/array types
/// that have no direct struct/array/cast operations (e.g. pruned subsystem slots
/// on `Realm`) with `(ref null none)` so a subsequent compaction pass drops the
/// dead struct/array definitions from the `rec` group.
pub(super) fn erase_uninstantiated_gc_types(bytes: &[u8]) -> Result<Option<Vec<u8>>, EmitError> {
    let mut flat_subtypes: Vec<wasmparser::SubType> = Vec::new();
    let mut func_import_types: Vec<u32> = Vec::new();
    let mut def_func_types: Vec<u32> = Vec::new();
    let mut tag_types: Vec<u32> = Vec::new();
    let mut globals: Vec<wasmparser::Global<'_>> = Vec::new();
    let mut export_funcs: Vec<u32> = Vec::new();
    let mut export_globals: Vec<u32> = Vec::new();
    let mut keep_gc: BTreeSet<u32> = BTreeSet::new();

    for payload in parser().parse_all(bytes) {
        match payload.map_err(err)? {
            Payload::TypeSection(reader) => {
                for group in reader {
                    flat_subtypes.extend(group.map_err(err)?.into_types());
                }
            }
            Payload::ImportSection(reader) => {
                for imp in reader.into_imports() {
                    let imp = imp.map_err(err)?;
                    match imp.ty {
                        TypeRef::Func(ty) | TypeRef::FuncExact(ty) => func_import_types.push(ty),
                        TypeRef::Tag(tag) => tag_types.push(tag.func_type_idx),
                        TypeRef::Global(g) => {
                            collect_valtype_concrete(g.content_type, &mut keep_gc)
                        }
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
            Payload::GlobalSection(reader) => {
                for g in reader {
                    let g = g.map_err(err)?;
                    record_non_null_valtype(g.ty.content_type, &mut keep_gc);
                    for op in g.init_expr.get_operators_reader() {
                        record_direct_gc_op(&op.map_err(err)?, &mut keep_gc);
                    }
                    globals.push(g);
                }
            }
            Payload::ExportSection(reader) => {
                for exp in reader {
                    let exp = exp.map_err(err)?;
                    match exp.kind {
                        wasmparser::ExternalKind::Func | wasmparser::ExternalKind::FuncExact => {
                            export_funcs.push(exp.index);
                        }
                        wasmparser::ExternalKind::Global => {
                            export_globals.push(exp.index);
                        }
                        _ => {}
                    }
                }
            }
            Payload::CodeSectionEntry(body) => {
                for local in body.get_locals_reader().map_err(err)? {
                    let (_, vt) = local.map_err(err)?;
                    record_non_null_valtype(vt, &mut keep_gc);
                }
                for op in body.get_operators_reader().map_err(err)? {
                    record_direct_gc_op(&op.map_err(err)?, &mut keep_gc);
                }
            }
            _ => {}
        }
    }

    // Keep concrete GC types on import/export/tag/exported-global boundaries,
    // non-nullable references in function signatures, and packed-scalar arrays
    // used by host completion reflection (StringValue Latin1/UTF-16 & BigInt limbs).
    let mut boundary_sig_types: BTreeSet<u32> = BTreeSet::new();
    boundary_sig_types.extend(func_import_types.iter().copied());
    boundary_sig_types.extend(tag_types.iter().copied());
    let num_imports = func_import_types.len() as u32;
    for func_idx in export_funcs {
        let sig = if func_idx < num_imports {
            func_import_types[func_idx as usize]
        } else {
            def_func_types[(func_idx - num_imports) as usize]
        };
        boundary_sig_types.insert(sig);
    }
    for gidx in export_globals {
        if let Some(g) = globals.get(gidx as usize) {
            collect_valtype_concrete(g.ty.content_type, &mut keep_gc);
        }
    }
    for (idx, sub) in flat_subtypes.iter().enumerate() {
        let idx_u32 = idx as u32;
        match &sub.composite_type.inner {
            CompositeInnerType::Func(f) => {
                let is_boundary = boundary_sig_types.contains(&idx_u32);
                for &vt in f.params().iter().chain(f.results().iter()) {
                    if is_boundary {
                        collect_valtype_concrete(vt, &mut keep_gc);
                    } else {
                        record_non_null_valtype(vt, &mut keep_gc);
                    }
                }
            }
            CompositeInnerType::Array(arr) => {
                if matches!(
                    arr.0.element_type,
                    wasmparser::StorageType::I8
                        | wasmparser::StorageType::I16
                        | wasmparser::StorageType::Val(wasmparser::ValType::I64)
                ) {
                    keep_gc.insert(idx_u32);
                }
            }
            _ => {}
        }
    }

    // Close `keep_gc` to a fixpoint over supertypes and non-nullable fields of
    // kept GC structs/arrays.
    let mut queue: std::collections::VecDeque<u32> = keep_gc.iter().copied().collect();
    while let Some(ty) = queue.pop_front() {
        let Some(sub) = flat_subtypes.get(ty as usize) else {
            continue;
        };
        if let Some(UnpackedIndex::Module(parent)) = sub.supertype_idx.map(|u| u.unpack()) {
            if keep_gc.insert(parent) {
                queue.push_back(parent);
            }
        }
        let fields: &[wasmparser::FieldType] = match &sub.composite_type.inner {
            CompositeInnerType::Struct(st) => &st.fields,
            CompositeInnerType::Array(arr) => std::slice::from_ref(&arr.0),
            _ => &[],
        };
        for field in fields {
            if let wasmparser::StorageType::Val(vt) = field.element_type {
                if let Some(dep) = non_null_type(vt) {
                    if keep_gc.insert(dep) {
                        queue.push_back(dep);
                    }
                }
            }
        }
    }

    let mut erasable: BTreeSet<u32> = BTreeSet::new();
    for (idx, sub) in flat_subtypes.iter().enumerate() {
        let idx_u32 = idx as u32;
        if matches!(
            sub.composite_type.inner,
            CompositeInnerType::Struct(_) | CompositeInnerType::Array(_)
        ) && !keep_gc.contains(&idx_u32)
        {
            erasable.insert(idx_u32);
        }
    }
    if erasable.is_empty() {
        return Ok(None);
    }

    let mut eraser = DeadTypeEraser {
        erasable: &erasable,
        changed: false,
    };

    let mut module = Module::new();
    eraser
        .parse_core_module(&mut module, parser(), bytes)
        .map_err(err)?;
    Ok(eraser.changed.then(|| module.finish()))
}
