// Split large returning arms after instruction selection. At this point
// we can see all compiler temporaries, including ownership bits, and the
// exact control transfers and cost of each arm.
import std;
import wasm_enc;
import rt_layout;
import rt_gc;

struct ArmLayout {
    fid: i64,
    target: i64,
    params: i64,
    i64_base: i64,
    roots: i64,
    floats: i64,
    total: i64,
    floor: i64,
}

struct ArmBlock {
    start: i64,
    op: u8,
}

struct ArmLocal {
    start: i64,
    end: i64,
    slot: i64,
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
        if arg < 0 || op == 0x0e { return false; }
        if (op == 0x0c || op == 0x0d || op == 0x1f) && arg >= scopes.len { return false; }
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
    for i in layout.total {
        if !used[i] { continue; }
        slots[i] = count;
        count += 1;
        let kind = if i < layout.i64_base { WT_I32 } else if i < layout.floats { WT_I64 } else { WT_F64 };
        if kind == WT_I32 { i32s += 1; }
        if kind == WT_I64 { i64s += 1; }
        if i >= layout.roots && i < layout.floats { roots += 1; }
        if input[i] { types.push(kind); }
    }
    // Bound the caller's argument traffic even for very wide frames.
    if types.len > 24 { return false; }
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
    pos = start;
    for r in refs {
        body.append(code[pos..r.start]);
        if r.slot < 0 {
            w_gc_checkpoint(body, rt, types.len + slots[layout.floor], types.len+i32s+i64s-roots, roots, -1);
        } else { wb_u32(body, types.len + slots[r.slot]); }
        pos = r.end;
    }
    body.append(code[pos..end]);
    wm_set_func_body(wm, helper, i32s, i64s, count-i32s-i64s, body[..]);
    rt.outlines.push(OutlinedArm { fid: layout.fid, offset: start, index: helper });
    // The original return already leaves the JS trace. Keep the parent's
    // outer exception handler active to unwind that same frame on throw.
    w_call(caller, helper); w_return(caller);
    return true;
}

fn outline_returns(wm: WasmModule&, rt: RtPlan&, layout: ArmLayout, code: u8[>..]&, spills: const WasmSpan[:]) {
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
            blocks.push(ArmBlock { start: start, op: op });
        } else if op == 5 || op == 11 {
            let scope = blocks[blocks.len-1];
            // Prefer disjoint innermost arms. The sole enclosing handler
            // must be the JS frame's exception cleanup.
            if scope.start >= copied && previous == 15 && at-scope.start >= 768 {
                let saved = caller.len;
                caller.append(code[copied..scope.start]);
                if outline_arm(wm, rt, layout, code[..], scope.start, at, caller, spills) {
                    copied = at;
                } else { caller.resize(saved, 0); }
            }
            if op == 11 {
                if scope.op == 0x1f { handlers -= 1; }
                blocks.pop();
            } else if scope.start >= 0 { blocks[blocks.len-1].start = pos; }
        }
        previous = op;
    }
    if copied > 0 {
        caller.append(code[copied..]);
        code.clear();
        code.append(caller[..]);
    }
}
