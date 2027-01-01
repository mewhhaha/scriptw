// Split large returning arms, cold fallback else arms, and try_table bodies
// after instruction selection. At this point we can see all compiler temporaries,
// including ownership bits, and the exact control transfers and cost of each arm.
import std;
import wasm_enc;
import rt_layout;
import rt_gc;

struct ArmLayout {
    fid: i64 = 0,
    target: i64 = 0,
    params: i64 = 0,
    scratch_i32: i64 = 0,
    i64_base: i64 = 0,
    roots: i64 = 0,
    floats: i64 = 0,
    total: i64 = 0,
    floor: i64 = -1,
    has_outer_try: bool = false,
}

struct ArmBlock {
    start: i64,
    op: u8,
    bt: i64 = WT_VOID,
    in_else: bool = false,
    else_has_try: bool = false,
    then_start: i64 = -1,
    then_end: i64 = -1,
    then_prev: u8 = 0,
    try_catch_start: i64 = -1,
}

struct ArmLocal {
    start: i64,
    end: i64,
    slot: i64, // >= 0: local index; -1: GC spill; -2: normal-exit br; -3: ext-exit br
    depth: i64 = 0,
}

struct ColdCand {
    start: i64,       // first byte of body (inside else or inside try_table)
    end: i64,         // byte offset of `0x0b` ending the arm / try_table
    replace_start: i64, // first byte replaced in caller (== start for else; == try_table opcode pos for try)
    replace_end: i64,   // end byte replaced in caller (== end for else; == end + 1 after 0x0b for try)
    is_try: bool,
    enclosing_start: i64, // slice into flat enclosing block table
    enclosing_len: i64,
    catch_start: i64 = -1,
    outer_end: i64 = -1,
}

struct EnclBlock {
    op: u8,
    bt: i64,
}

fn arm_local_kind(wm: const WasmModule&, layout: ArmLayout, idx: i64) -> u8 {
    if idx < layout.params {
        let ty = wm.func_types[layout.target - wm.imports.len];
        let first = wm.types[ty].start + 2;
        return wm.type_bytes[first + idx];
    }
    if idx < layout.i64_base { return WT_I32; }
    if idx < layout.floats { return WT_I64; }
    return WT_F64;
}

fn arm_is_scratch(layout: ArmLayout, idx: i64) -> bool {
    if idx >= layout.params && idx < layout.scratch_i32 { return true; }
    if idx >= layout.i64_base && idx < layout.roots { return true; }
    if idx == layout.floats { return true; }
    return false;
}

fn arm_is_root(layout: ArmLayout, idx: i64) -> bool {
    return idx >= layout.roots && idx < layout.floats;
}

// Compute locals read (excluding GC spill sequences) outside [excl_start..excl_end).
fn arm_scan_ext_reads(code: const u8[:], total: i64, spills: const WasmSpan[:], excl_start: i64, excl_end: i64, ext_reads: bool[>..]&) {
    ext_reads.clear();
    ext_reads.resize(total, false);
    var pos: i64 = 0;
    var spill: i64 = 0;
    while pos < code.len {
        while spill < spills.len && spills[spill].start < pos { spill += 1; }
        if spill < spills.len && spills[spill].start == pos {
            pos += spills[spill].len;
            spill += 1;
            continue;
        }
        let at = pos;
        let op = code[pos];
        let arg = wb_next(code, pos);
        if arg < 0 { break; }
        if (at < excl_start || at >= excl_end) && op == 0x20 && arg < total {
            ext_reads[arg] = true;
        }
    }
}

// Check whether a catch body [catch_start..outer_end) does NOT observe any local in `written[]`
// on throw: no written local is live-in at catch_start, AND catch_body unconditionally exits
// (or no written local is read after outer_end).
fn arm_catch_safe(code: const u8[:], layout: ArmLayout, spills: const WasmSpan[:], written: const bool[:], catch_start: i64, outer_end: i64) -> bool {
    if catch_start < 0 || outer_end <= catch_start { return false; }
    var defined: bool[>..] = [];
    defined.resize(layout.total, false);
    var writes: i64[>..] = [];
    var scopes: i64[>..] = [];
    var pos = catch_start;
    var spill: i64 = 0;
    while spill < spills.len && spills[spill].start < pos { spill += 1; }
    var prev_op: u8 = 0;
    var br_to_outer = false;
    while pos < outer_end {
        if spill < spills.len && spills[spill].start == pos {
            pos += spills[spill].len;
            spill += 1;
            continue;
        }
        let op = code[pos];
        let arg = wb_next(code, pos);
        if arg < 0 { return false; }
        if (op >= 2 && op <= 4) || op == 0x1f {
            scopes.push(writes.len);
        } else if op == 5 || op == 11 {
            if scopes.len > 0 {
                let mark = scopes[scopes.len - 1];
                while writes.len > mark {
                    defined[writes[writes.len - 1]] = false;
                    writes.pop();
                }
                if op == 11 { scopes.pop(); }
            }
        } else if op == 0x0c || op == 0x0d {
            if arg == scopes.len { br_to_outer = true; }
        } else if op == 0x0e {
            if arg >= scopes.len { return false; }
        } else if op >= 0x20 && op <= 0x22 && arg < layout.total {
            if op == 0x20 {
                if !defined[arg] && written[arg] && !arm_is_scratch(layout, arg) { return false; }
            } else if !defined[arg] {
                defined[arg] = true;
                writes.push(arg);
            }
        }
        prev_op = op;
    }
    if !br_to_outer && (prev_op == 0x0f || prev_op == 0x0c || prev_op == 0x08 || prev_op == 0x00) {
        return true;
    }
    // If catch can fall through to outer_end, ensure no non-scratch written local is read after outer_end.
    pos = outer_end + 1;
    while spill < spills.len && spills[spill].start < pos { spill += 1; }
    while pos < code.len {
        if spill < spills.len && spills[spill].start == pos {
            pos += spills[spill].len;
            spill += 1;
            continue;
        }
        let op = code[pos];
        let arg = wb_next(code, pos);
        if arg < 0 { return false; }
        if op == 0x20 && arg < layout.total && written[arg] && !arm_is_scratch(layout, arg) {
            return false;
        }
    }
    return true;
}

// Core helper: outline a non-returning cold `else` arm or `try_table` body into a helper function.
// Live-out modified non-scratch locals are returned via `rt.outline_spill` (zero JS between
// helper store and caller reload). Supports 0 or 1 external WT_VOID `block` branch target.
// When `cand.is_try` is true, leaves `body` & `helper_spills` populated so the caller can
// run `outline_cold_else` on `body` before finalizing it (avoiding mutual recursion).
struct TryHelperOut {
    helper: i64 = -1,
    i32s: i64 = 0,
    i64s: i64 = 0,
    f64s: i64 = 0,
    layout: ArmLayout = ArmLayout {},
}

fn outline_region(wm: WasmModule&, rt: RtPlan&, layout: ArmLayout, code: const u8[:], cand: ColdCand,
                  encl: const EnclBlock[:], caller: u8[>..]&, spills: const WasmSpan[:],
                  out_body: u8[>..]&, out_spills: WasmSpan[>..]&, out_meta: TryHelperOut&) -> bool {
    if rt.outline_spill == 0 || (cand.is_try && rt.g_try_exn < 0) { return false; }
    let start = cand.start;
    let end = cand.end;
    let keep_params = if layout.params < 2 { layout.params } else { 2 };

    var used: bool[>..] = [];
    var input: bool[>..] = [];
    var defined: bool[>..] = [];
    var written: bool[>..] = [];
    used.resize(layout.total, false);
    input.resize(layout.total, false);
    defined.resize(layout.total, false);
    written.resize(layout.total, false);
    var writes: i64[>..] = [];
    var scopes: i64[>..] = [];
    var refs: ArmLocal[>..] = [];
    var pos = start;
    var gc = false;
    var has_norm_br = false;
    var ext_rel: i64 = -1;
    var spill: i64 = 0;
    while spill < spills.len && spills[spill].start < start { spill += 1; }
    while pos < end {
        let at = pos;
        if spill < spills.len && spills[spill].start == pos {
            pos += spills[spill].len;
            refs.push(ArmLocal { start: at, end: pos, slot: -1 });
            if layout.floor < 0 { return false; }
            used[layout.floor] = true;
            gc = true;
            spill += 1;
            continue;
        }
        let op = code[pos];
        let arg = wb_next(code, pos);
        if arg < 0 || op == 0x0f { return false; }
        if (op == 0x0e || op == 0x1f) && arg >= scopes.len { return false; }
        if (op == 0x0c || op == 0x0d) && arg >= scopes.len {
            let outer_rel = arg - scopes.len;
            if outer_rel == 0 {
                has_norm_br = true;
                refs.push(ArmLocal { start: at + 1, end: pos, slot: -2, depth: scopes.len });
            } else {
                let outer_idx = cand.enclosing_len - 1 - outer_rel;
                if outer_idx < 0 { return false; }
                let eb = encl[cand.enclosing_start + outer_idx];
                if eb.op != 2 || eb.bt != WT_VOID { return false; }
                if ext_rel < 0 { ext_rel = outer_rel; }
                else if ext_rel != outer_rel { return false; }
                refs.push(ArmLocal { start: at + 1, end: pos, slot: -3, depth: scopes.len });
            }
            continue;
        }
        if (op >= 2 && op <= 4) || op == 0x1f {
            scopes.push(writes.len);
        } else if op == 5 || op == 11 {
            if scopes.len == 0 { return false; }
            let mark = scopes[scopes.len - 1];
            while writes.len > mark {
                defined[writes[writes.len - 1]] = false;
                writes.pop();
            }
            if op == 11 { scopes.pop(); }
        } else if op >= 0x20 && op <= 0x22 {
            if arg < keep_params {
                if op != 0x20 { return false; }
            } else if arg < layout.total {
                used[arg] = true;
                if op == 0x20 {
                    if !defined[arg] { input[arg] = true; }
                } else {
                    written[arg] = true;
                    if !defined[arg] {
                        defined[arg] = true;
                        writes.push(arg);
                    }
                }
                refs.push(ArmLocal { start: at + 1, end: pos, slot: arg });
            } else {
                return false;
            }
        }
    }
    if scopes.len != 0 { return false; }
    if cand.is_try && !arm_catch_safe(code, layout, spills, written[..], cand.catch_start, cand.outer_end) {
        return false;
    }

    var ext_reads: bool[>..] = [];
    arm_scan_ext_reads(code, layout.total, spills, cand.replace_start, cand.replace_end, ext_reads);
    var outputs: i64[>..] = [];
    for i in keep_params..layout.total {
        if !written[i] || arm_is_scratch(layout, i) || !ext_reads[i] { continue; }
        outputs.push(i);
        // Any conditionally-written live-out must enter with caller's prior value so spilling is always exact.
        used[i] = true;
        input[i] = true;
    }
    if outputs.len > 63 || (cand.is_try && outputs.len > 10) { return false; }

    let ty = wm.func_types[layout.target - wm.imports.len];
    let first = wm.types[ty].start + 2;
    var types: u8[>..] = [];
    for i in keep_params { types.push(wm.type_bytes[first + i]); }
    var slots: i64[>..] = [];
    slots.resize(layout.total, -1);
    var count: i64 = 0;
    var i32s: i64 = 0;
    var i64s: i64 = 0;
    var roots: i64 = 0;
    var h_scratch_i32: i64 = 0;

    // Assign compacted local slots in canonical Wasm type order:
    // 1. i32 (scratch first so h_scratch_i32 stays exact), 2. i64 (non-roots then roots), 3. f64.
    for i in keep_params..layout.total {
        if used[i] && arm_local_kind(wm, layout, i) == WT_I32 && arm_is_scratch(layout, i) {
            slots[i] = count; count += 1; i32s += 1; h_scratch_i32 += 1;
        }
    }
    for i in keep_params..layout.total {
        if used[i] && arm_local_kind(wm, layout, i) == WT_I32 && !arm_is_scratch(layout, i) {
            slots[i] = count; count += 1; i32s += 1;
        }
    }
    for i in keep_params..layout.total {
        if used[i] && arm_local_kind(wm, layout, i) == WT_I64 && !arm_is_root(layout, i) {
            slots[i] = count; count += 1; i64s += 1;
        }
    }
    for i in keep_params..layout.total {
        if used[i] && arm_local_kind(wm, layout, i) == WT_I64 && arm_is_root(layout, i) {
            slots[i] = count; count += 1; i64s += 1; roots += 1;
        }
    }
    for i in keep_params..layout.total {
        if used[i] && arm_local_kind(wm, layout, i) == WT_F64 {
            slots[i] = count; count += 1;
        }
    }

    for i in keep_params..layout.total {
        if input[i] { types.push(arm_local_kind(wm, layout, i)); }
    }
    if types.len > 64 { return false; }

    let has_ext = ext_rel > 0;
    var res_void: u8[0] = [];
    var res_i32: u8[1] = [WT_I32];
    let body_ty = if !cand.is_try && has_ext {
        wm_add_type(wm, types[..], res_i32[..])
    } else {
        wm_add_type(wm, types[..], res_void[..])
    };
    let helper = wm_reserve_func(wm, body_ty);
    var body: u8[>..] = [];
    for i in keep_params { w_local_get(caller, i); }
    var next = keep_params;
    for i in keep_params..layout.total {
        if input[i] {
            w_local_get(caller, i);
            w_local_get(body, next);
            w_local_set(body, types.len + slots[i]);
            next += 1;
        }
    }
    if gc {
        w_global_get(body, rt.g_heap_ptr);
        w_local_set(body, types.len + slots[layout.floor]);
    }
    if has_ext { w_block(body, WT_VOID); }
    if has_norm_br { w_block(body, WT_VOID); }

    var helper_spills: WasmSpan[>..] = [];
    pos = start;
    for r in refs {
        body.append(code[pos..r.start]);
        if r.slot == -1 {
            let sp_s = body.len;
            w_gc_checkpoint(body, rt, types.len + slots[layout.floor], types.len + i32s + i64s - roots, roots, -1);
            helper_spills.push(WasmSpan { start: sp_s, len: body.len - sp_s });
        } else if r.slot == -2 {
            wb_u32(body, r.depth);
        } else if r.slot == -3 {
            wb_u32(body, r.depth + (if has_norm_br { 1 } else { 0 }));
        } else {
            wb_u32(body, types.len + slots[r.slot]);
        }
        pos = r.end;
    }
    body.append(code[pos..end]);
    if has_norm_br { w_end(body); }

    // Spill live-out locals on normal fallthrough.
    for k in outputs.len {
        let orig = outputs[k];
        let kind = arm_local_kind(wm, layout, orig);
        w_i32_const(body, rt.outline_spill + k * 8);
        w_local_get(body, types.len + slots[orig]);
        if kind == WT_I32 { w_i32_store(body, 0); }
        else if kind == WT_I64 { w_i64_store(body, 0); }
        else { w_f64_store(body, 0); }
    }
    if has_ext {
        if cand.is_try {
            w_i32_const(body, rt.outline_spill + 512); w_i32_const(body, 0); w_i32_store(body, 0);
            w_return(body);
            w_end(body);
            for k in outputs.len {
                let orig = outputs[k];
                let kind = arm_local_kind(wm, layout, orig);
                w_i32_const(body, rt.outline_spill + k * 8);
                w_local_get(body, types.len + slots[orig]);
                if kind == WT_I32 { w_i32_store(body, 0); }
                else if kind == WT_I64 { w_i64_store(body, 0); }
                else { w_f64_store(body, 0); }
            }
            w_i32_const(body, rt.outline_spill + 512); w_i32_const(body, 1); w_i32_store(body, 0);
        } else {
            w_i32_const(body, 0); w_return(body);
            w_end(body);
            for k in outputs.len {
                let orig = outputs[k];
                let kind = arm_local_kind(wm, layout, orig);
                w_i32_const(body, rt.outline_spill + k * 8);
                w_local_get(body, types.len + slots[orig]);
                if kind == WT_I32 { w_i32_store(body, 0); }
                else if kind == WT_I64 { w_i64_store(body, 0); }
                else { w_f64_store(body, 0); }
            }
            w_i32_const(body, 1);
        }
    }

    if cand.is_try {
        out_body.clear();
        out_body.append(body[..]);
        out_spills.clear();
        for sp in helper_spills { out_spills.push(sp); }
        out_meta = TryHelperOut {
            helper: helper,
            i32s: i32s,
            i64s: i64s,
            f64s: count - i32s - i64s,
            layout: ArmLayout {
                fid: layout.fid,
                target: helper,
                params: types.len,
                scratch_i32: types.len + h_scratch_i32,
                i64_base: types.len + i32s,
                roots: types.len + i32s + i64s - roots,
                floats: types.len + i32s + i64s,
                total: types.len + count,
                floor: if layout.floor >= 0 && slots[layout.floor] >= 0 { types.len + slots[layout.floor] } else { -1 },
                has_outer_try: false,
            },
        };
    } else {
        wm_set_func_body(wm, helper, i32s, i64s, count - i32s - i64s, body[..]);
    }

    if cand.is_try {
        // Emit a tiny ~25-byte try_table wrapper around `helper` so the caller stays 100% try_table-free!
        let wrap_ty = wm_add_type(wm, types[..], res_i32[..]);
        let wrap_fn = wm_reserve_func(wm, wrap_ty);
        var wb: u8[>..] = [];
        w_block(wb, WT_I64);
            w_try_table_catch(wb, WT_VOID, rt.tag_js_exn, 0);
                for pi in types.len { w_local_get(wb, pi); }
                w_call(wb, helper);
                w_i32_const(wb, 0); w_return(wb);
            w_end(wb);
            w_unreachable(wb);
        w_end(wb);
        w_global_set(wb, rt.g_try_exn);
        w_i32_const(wb, 1);
        wm_set_func_body(wm, wrap_fn, 0, 0, 0, wb[..]);

        w_call(caller, wrap_fn);
        w_if(caller, WT_VOID);
            w_global_get(caller, rt.g_try_exn);
            w_i64_const(caller, JS_UNDEF); w_global_set(caller, rt.g_try_exn);
            w_br(caller, 1); // Jump directly to catch_blk (WT_I64) with caught JSVal on stack!
        w_end(caller);
        for k in outputs.len {
            let orig = outputs[k];
            let kind = arm_local_kind(wm, layout, orig);
            w_i32_const(caller, rt.outline_spill + k * 8);
            if kind == WT_I32 { w_i32_load(caller, 0); }
            else if kind == WT_I64 { w_i64_load(caller, 0); }
            else { w_f64_load(caller, 0); }
            w_local_set(caller, orig);
        }
        if has_ext {
            w_i32_const(caller, rt.outline_spill + 512); w_i32_load(caller, 0);
            w_br_if(caller, ext_rel - 1);
        }
    } else {
        w_call(caller, helper);
        for k in outputs.len {
            let orig = outputs[k];
            let kind = arm_local_kind(wm, layout, orig);
            w_i32_const(caller, rt.outline_spill + k * 8);
            if kind == WT_I32 { w_i32_load(caller, 0); }
            else if kind == WT_I64 { w_i64_load(caller, 0); }
            else { w_f64_load(caller, 0); }
            w_local_set(caller, orig);
        }
        if has_ext {
            w_br_if(caller, ext_rel);
        }
    }
    return true;
}

// Outline outermost large cold `else` arms (>= 768B, whose `if`-true arm is substantial >= 256B
// and not an early-return/branch guard) when not inside an inner JS try_table.
fn outline_cold_else(wm: WasmModule&, rt: RtPlan&, layout: ArmLayout, code: u8[>..]&, spills: const WasmSpan[:]) {
    if rt.outline_spill == 0 || code.len < 1024 { return; }
    let max_handlers = if layout.has_outer_try { 1 } else { 0 };
    var blocks: ArmBlock[>..] = [];
    var cands: ColdCand[>..] = [];
    var encl: EnclBlock[>..] = [];
    var pos: i64 = 0;
    var handlers: i64 = 0;
    var previous: u8 = 0;
    while pos < code.len {
        let at = pos;
        let op = code[pos];
        let arg = wb_next(code[..], pos);
        if arg < 0 { break; }
        if (op >= 2 && op <= 4) || op == 0x1f {
            if op == 0x1f {
                handlers += 1;
                for bi in blocks.len {
                    if blocks[bi].in_else { blocks[bi].else_has_try = true; }
                }
            }
            let bt = if op == 0x1f { WT_VOID } else { arg };
            blocks.push(ArmBlock { start: pos, op: op, bt: bt, then_start: pos });
        } else if op == 5 {
            if blocks.len > 0 {
                let idx = blocks.len - 1;
                blocks[idx].in_else = true;
                blocks[idx].else_has_try = false;
                blocks[idx].then_end = at;
                blocks[idx].then_prev = previous;
                blocks[idx].start = pos;
            }
        } else if op == 11 {
            if blocks.len == 0 { break; }
            let scope = blocks[blocks.len - 1];
            let then_len = scope.then_end - scope.then_start;
            let else_len = at - scope.start;
            let marked_cold = scope.else_has_try || (scope.start < code.len && code[scope.start] == 0x01);
            if scope.op == 4 && scope.bt == WT_VOID && scope.in_else && handlers == max_handlers &&
               marked_cold && else_len >= 768 && then_len >= 256 &&
               scope.then_prev != 0x0f && scope.then_prev != 0x0c && scope.then_prev != 0x00 {
                let es = encl.len;
                for bk in blocks { encl.push(EnclBlock { op: bk.op, bt: bk.bt }); }
                cands.push(ColdCand {
                    start: scope.start,
                    end: at,
                    replace_start: scope.start,
                    replace_end: at,
                    is_try: false,
                    enclosing_start: es,
                    enclosing_len: blocks.len,
                });
            }
            if scope.op == 0x1f { handlers -= 1; }
            blocks.pop();
        }
        previous = op;
    }
    if cands.len == 0 { return; }

    // Select outermost disjoint candidates: a later candidate in post-order can enclose earlier ones.
    var chosen: ColdCand[>..] = [];
    for c in cands {
        while chosen.len > 0 && chosen[chosen.len - 1].replace_start >= c.replace_start &&
              chosen[chosen.len - 1].replace_end <= c.replace_end {
            chosen.pop();
        }
        if chosen.len == 0 || c.replace_start >= chosen[chosen.len - 1].replace_end {
            chosen.push(c);
        }
    }

    var caller: u8[>..] = [];
    var dummy_body: u8[>..] = [];
    var dummy_spills: WasmSpan[>..] = [];
    var dummy_meta = TryHelperOut {};
    var copied: i64 = 0;
    for c in chosen {
        if c.replace_start < copied { continue; }
        let saved = caller.len;
        caller.append(code[copied..c.replace_start]);
        if outline_region(wm, rt, layout, code[..], c, encl[..], caller, spills, dummy_body, dummy_spills, dummy_meta) {
            copied = c.replace_end;
        } else {
            caller.resize(saved, 0);
        }
    }
    if copied > 0 {
        caller.append(code[copied..]);
        code.clear();
        code.append(caller[..]);
    }
}

// Outline top-level JS `try_table` bodies (>= 512B) into `$try_wrap -> $try_body` so the
// enclosing function (and `$try_body` itself) stay completely free of `try_table`!
fn outline_try_wrappers(wm: WasmModule&, rt: RtPlan&, layout: ArmLayout, code: u8[>..]&, spills: WasmSpan[>..]&) {
    if rt.outline_spill == 0 || rt.g_try_exn < 0 || code.len < 1024 { return; }
    let outer_handlers = if layout.has_outer_try { 1 } else { 0 };
    var blocks: ArmBlock[>..] = [];
    var cands: ColdCand[>..] = [];
    var encl: EnclBlock[>..] = [];
    var pos: i64 = 0;
    var handlers: i64 = 0;
    while pos < code.len {
        let at = pos;
        let op = code[pos];
        let arg = wb_next(code[..], pos);
        if arg < 0 { break; }
        if (op >= 2 && op <= 4) || op == 0x1f {
            let bt = if op == 0x1f { WT_VOID } else { arg };
            if op == 0x1f {
                handlers += 1;
                // Must be the outermost JS try_table (handlers == outer_handlers + 1), catching label 0 (`WT_I64` catch_blk inside `WT_VOID` outer_blk).
                let ok_try = handlers == outer_handlers + 1 && arg == 0 && blocks.len >= 2 &&
                    blocks[blocks.len - 1].op == 2 && blocks[blocks.len - 1].bt == WT_I64 &&
                    blocks[blocks.len - 2].op == 2 && blocks[blocks.len - 2].bt == WT_VOID;
                blocks.push(ArmBlock { start: pos, op: op, bt: bt, then_start: if ok_try { at } else { -1 } });
            } else {
                blocks.push(ArmBlock { start: pos, op: op, bt: bt });
            }
        } else if op == 11 {
            if blocks.len == 0 { break; }
            let scope = blocks[blocks.len - 1];
            if scope.op == 0x1f {
                handlers -= 1;
                if scope.then_start >= 0 && at - scope.start >= 512 {
                    let es = encl.len;
                    for bk in blocks { encl.push(EnclBlock { op: bk.op, bt: bk.bt }); }
                    // Record pending candidate on enclosing `outer_blk` (blocks.len - 3) to fill catch_start & outer_end!
                    let cidx = cands.len;
                    cands.push(ColdCand {
                        start: scope.start,
                        end: at,
                        replace_start: scope.then_start,
                        replace_end: pos,
                        is_try: true,
                        enclosing_start: es,
                        enclosing_len: blocks.len,
                    });
                    blocks[blocks.len - 2].try_catch_start = cidx;
                    blocks[blocks.len - 3].try_catch_start = cidx;
                }
            } else if scope.try_catch_start >= 0 {
                let cidx = scope.try_catch_start;
                if scope.bt == WT_I64 && cands[cidx].catch_start < 0 {
                    cands[cidx].catch_start = pos;
                } else if scope.bt == WT_VOID && cands[cidx].outer_end < 0 {
                    cands[cidx].outer_end = at;
                }
            }
            blocks.pop();
        }
    }
    if cands.len == 0 { return; }

    var caller: u8[>..] = [];
    var new_spills: WasmSpan[>..] = [];
    var try_body: u8[>..] = [];
    var try_spills: WasmSpan[>..] = [];
    var try_meta = TryHelperOut {};
    var sp_i: i64 = 0;
    var copied: i64 = 0;
    for c in cands {
        if c.replace_start < copied || c.catch_start < 0 || c.outer_end <= c.catch_start { continue; }
        let saved = caller.len;
        let saved_sp = new_spills.len;
        let saved_spi = sp_i;
        let shift = caller.len - copied;
        while sp_i < spills.len && spills[sp_i].start < c.replace_start {
            if spills[sp_i].start >= copied {
                new_spills.push(WasmSpan { start: spills[sp_i].start + shift, len: spills[sp_i].len });
            }
            sp_i += 1;
        }
        caller.append(code[copied..c.replace_start]);
        if outline_region(wm, rt, layout, code[..], c, encl[..], caller, spills[..], try_body, try_spills, try_meta) {
            if try_body.len >= 1024 {
                outline_cold_else(wm, rt, try_meta.layout, try_body, try_spills[..]);
            }
            wm_set_func_body(wm, try_meta.helper, try_meta.i32s, try_meta.i64s, try_meta.f64s, try_body[..]);
            copied = c.replace_end;
            while sp_i < spills.len && spills[sp_i].start < copied { sp_i += 1; }
        } else {
            caller.resize(saved, 0);
            new_spills.resize(saved_sp, WasmSpan {});
            sp_i = saved_spi;
        }
    }
    if copied > 0 {
        let shift = caller.len - copied;
        while sp_i < spills.len {
            if spills[sp_i].start >= copied {
                new_spills.push(WasmSpan { start: spills[sp_i].start + shift, len: spills[sp_i].len });
            }
            sp_i += 1;
        }
        caller.append(code[copied..]);
        code.clear();
        code.append(caller[..]);
        spills.clear();
        for sp in new_spills { spills.push(sp); }
    }
}

// A return has no live outputs besides the JS result. A branch to a
// surrounding label or a catch in the caller would invalidate this.
fn outline_arm(wm: WasmModule&, rt: RtPlan&, layout: ArmLayout, code: const u8[:], start: i64, end: i64, caller: u8[>..]&, spills: const WasmSpan[:]) -> bool {
    var used: bool[>..] = [];
    var input: bool[>..] = [];
    var defined: bool[>..] = [];
    used.resize(layout.total, false);
    input.resize(layout.total, false);
    defined.resize(layout.total, false);
    var writes: i64[>..] = [];
    var scopes: i64[>..] = [];
    var refs: ArmLocal[>..] = [];
    var pos = start;
    var gc = false;
    var spill: i64 = 0;
    while spill < spills.len && spills[spill].start < start { spill += 1; }
    while pos < end {
        let at = pos;
        if spill < spills.len && spills[spill].start == pos {
            pos += spills[spill].len;
            refs.push(ArmLocal { start: at, end: pos, slot: -1 });
            used[layout.floor] = true;
            gc = true;
            spill += 1;
            continue;
        }
        let op = code[pos];
        let arg = wb_next(code, pos);
        if arg < 0 { return false; }
        if (op >= 0x0c && op <= 0x0e || op == 0x1f) && arg >= scopes.len { return false; }
        if (op >= 2 && op <= 4) || op == 0x1f {
            scopes.push(writes.len);
        } else if op == 5 || op == 11 {
            // A write in a sibling arm or a block with an early exit
            // cannot prove that a later read has a value.
            let mark = scopes[scopes.len-1];
            while writes.len > mark {
                defined[writes[writes.len-1]] = false;
                writes.pop();
            }
            if op == 11 { scopes.pop(); }
        } else if op >= 0x20 && op <= 0x22 && arg >= layout.params {
            used[arg] = true;
            if op == 0x20 {
                if !defined[arg] { input[arg] = true; }
            } else if !defined[arg] {
                defined[arg] = true;
                writes.push(arg);
            }
            refs.push(ArmLocal { start: at+1, end: pos, slot: arg });
        }
    }

    // Preserve the entry parameters (including receiver at slot 1).
    // Pass additional live inputs by value. Compact the local declarations
    // in type order so the JS roots still form a contiguous range.
    let ty = wm.func_types[layout.target-wm.imports.len];
    // Generic and fast JS signatures both have a single-byte arity.
    let first = wm.types[ty].start + 2;
    var types: u8[>..] = [];
    types.append(wm.type_bytes[first..first+layout.params]);
    var slots: i64[>..] = [];
    slots.resize(layout.total, -1);
    var count: i64 = 0;
    var roots: i64 = 0;
    var i32s: i64 = 0;
    var i64s: i64 = 0;
    var h_scratch_i32: i64 = 0;
    for i in layout.total {
        if !used[i] { continue; }
        slots[i] = count;
        count += 1;
        let kind = if i < layout.i64_base { WT_I32 } else if i < layout.floats { WT_I64 } else { WT_F64 };
        if kind == WT_I32 {
            i32s += 1;
            if i >= layout.params && i < layout.scratch_i32 { h_scratch_i32 += 1; }
        }
        if kind == WT_I64 { i64s += 1; }
        if i >= layout.roots && i < layout.floats { roots += 1; }
        if input[i] { types.push(kind); }
    }
    // Bound the caller's argument traffic even for very wide frames.
    if types.len > 36 { return false; }
    let result: u8[1] = [WT_I64];
    let helper = wm_reserve_func(wm, wm_add_type(wm, types[..], result[..]));
    var body: u8[>..] = [];
    for i in layout.params { w_local_get(caller, i); }
    var next = layout.params;
    for i in layout.total {
        if input[i] {
            w_local_get(caller, i);
            w_local_get(body, next);
            w_local_set(body, types.len + slots[i]);
            next += 1;
        }
    }
    // Keep allocations made by the parent below the collection floor.
    // Only the helper's private JS slots can hold new live roots.
    if gc { w_global_get(body, rt.g_heap_ptr); w_local_set(body, types.len + slots[layout.floor]); }
    var helper_spills: WasmSpan[>..] = [];
    pos = start;
    for r in refs {
        body.append(code[pos..r.start]);
        if r.slot < 0 {
            let sp_s = body.len;
            w_gc_checkpoint(body, rt, types.len + slots[layout.floor], types.len+i32s+i64s-roots, roots, -1);
            helper_spills.push(WasmSpan { start: sp_s, len: body.len - sp_s });
        } else { wb_u32(body, types.len + slots[r.slot]); }
        pos = r.end;
    }
    body.append(code[pos..end]);
    // Strip try_table wrappers and cold else fallbacks out of the outlined returning helper too!
    if body.len >= 2048 {
        let h_layout = ArmLayout {
            fid: layout.fid,
            target: helper,
            params: types.len,
            scratch_i32: types.len + h_scratch_i32,
            i64_base: types.len + i32s,
            roots: types.len + i32s + i64s - roots,
            floats: types.len + i32s + i64s,
            total: types.len + count,
            floor: if layout.floor >= 0 && slots[layout.floor] >= 0 { types.len + slots[layout.floor] } else { -1 },
            has_outer_try: false,
        };
        // Strip cold else fallbacks out of the outlined returning helper (zero hot-path overhead!).
        outline_cold_else(wm, rt, h_layout, body, helper_spills[..]);
    }
    wm_set_func_body(wm, helper, i32s, i64s, count-i32s-i64s, body[..]);
    rt.outlines.push(OutlinedArm { fid: layout.fid, offset: start, index: helper });
    // The original return already leaves the JS trace. Keep the parent's
    // outer exception handler active to unwind that same frame on throw.
    w_call(caller, helper); w_return(caller);
    return true;
}

// Checkpoints that stay in the caller keep their place in `spills`.
fn outline_returns(wm: WasmModule&, rt: RtPlan&, layout: ArmLayout, code: u8[>..]&, spills: WasmSpan[>..]&) {
    var kept: WasmSpan[>..] = [];
    var span: i64 = 0;
    var blocks: ArmBlock[>..] = [];
    var caller: u8[>..] = [];
    var pos: i64 = 0;
    var copied: i64 = 0;
    var handlers: i64 = 0;
    var previous: u8 = 0;
    while pos < code.len {
        let at = pos;
        let op = code[pos];
        let arg = wb_next(code[..], pos);
        if arg < 0 { break; }
        if (op >= 2 && op <= 4) || op == 0x1f {
            if op == 0x1f { handlers += 1; }
            let start = if op == 4 && arg == WT_VOID && handlers == 1 { pos } else { -1 };
            // The case of a switch runs from the end of a block, which comes
            // first in the block around it, to the end of that one. Calls cost
            // React more than smaller functions give, so only huge ones move.
            let first = op == 2 && arg == WT_VOID && handlers == 1 && previous == 2 && blocks.len > 0 && blocks[blocks.len - 1].bt == WT_VOID;
            blocks.push(ArmBlock { start: start, op: op, bt: if op == 2 { arg } else { -1 }, then_start: if first { 0 } else { -1 } });
        } else if op == 5 || op == 11 {
            let scope = blocks[blocks.len-1];
            // Prefer disjoint innermost arms. The sole enclosing handler
            // must be the JS frame's exception cleanup.
            if scope.start >= copied && previous == 15 && at-scope.start >= (if scope.op == 2 { 16384 } else { 768 }) {
                let saved = caller.len;
                caller.append(code[copied..scope.start]);
                let shift = saved - copied;
                if outline_arm(wm, rt, layout, code[..], scope.start, at, caller, spills[..]) {
                    while span < spills.len && spills[span].start < at {
                        let s = spills[span];
                        if s.start < scope.start { kept.push(WasmSpan { start: s.start + shift, len: s.len }); }
                        span += 1;
                    }
                    copied = at;
                } else { caller.resize(saved, 0); }
            }
            if op == 11 {
                if scope.op == 0x1f { handlers -= 1; }
                blocks.pop();
                if scope.then_start == 0 { blocks[blocks.len - 1].start = pos; }
            } else if scope.start >= 0 { blocks[blocks.len-1].start = pos; }
        }
        previous = op;
    }
    if copied > 0 {
        while span < spills.len {
            kept.push(WasmSpan { start: spills[span].start + caller.len - copied, len: spills[span].len });
            span += 1;
        }
        caller.append(code[copied..]);
        code.clear();
        code.append(caller[..]);
        spills.clear();
        for s in kept { spills.push(s); }
    }
}
