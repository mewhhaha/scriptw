// Captured bindings that a loop cannot change.
//
// A cell changes while its owner runs, or through a closure that assigns to
// it. While the loop of another function runs, the owner waits below it on the
// stack or has returned. So if no closure assigns to a binding, a loop may
// read it once before it starts. That also holds for a binding that is still
// uninitialized, whose checks stay where they are. Generators and async
// functions go on in between, and mapped arguments write without an assignment.
import std;
import ir;
import opt;
import whole;

fn hoist_moving(ir: const IrModule&, moving: bool[>..]&) {
    var count: i64 = 0;
    for uv in ir.upvals { count = max(count, uv.binding_id + 1); }
    moving.resize(count, false);
    for f in ir.funcs {
        var resumes = (f.flags & (FN_ASYNC | FN_GEN)) != 0;
        if !resumes { for i in f.ops_len { if ir.ops[f.ops_start + i].code == IR_MAP_ARG { resumes = true; break; } } }
        for i in f.ops_len {
            let op = ir.ops[f.ops_start + i];
            if op.code == IR_UPVAL_SET {
                let bid = ir.upvals[f.upval_start + op.a].binding_id;
                if bid >= 0 { moving[bid] = true; }
            } else if resumes && (op.code == IR_CLOSURE || op.code == IR_CLOSURE_ENV || op.code == IR_BORROW_ARROW) {
                let target = ir.funcs[op.a];
                for u in target.upval_len {
                    let uv = ir.upvals[target.upval_start + u];
                    if uv.from_local && uv.binding_id >= 0 { moving[uv.binding_id] = true; }
                }
            }
        }
    }
}

// The read that leaves the operand ending before `end`, if it is one of a
// captured binding.
fn hoist_read(ir: const IrModule&, start: i64, end: i64) -> i64 {
    var p = end - 1;
    while p > start && (ir.ops[p].code == IR_NOP || ir.ops[p].code == IR_CHECK_TDZ) { p -= 1; }
    if p < start { return -1; }
    let op = ir.ops[p];
    return if (op.code == IR_UPVAL_GET || op.code == IR_CELL_GET) && op.b == 0 && op.c == 0 { p } else { -1 };
}

struct Hoisted {
    from: i64 = 0,      // offsets of the loop
    end: i64 = 0,
    read: IrOp = IrOp {},
    local: i64 = 0,
}

// Does any operation from `from` on give another cell or value to a slot?
fn hoist_cell_kept(ir: const IrModule&, from: i64, end: i64, slot: i64) -> bool {
    for k in end - from {
        let op = ir.ops[from + k];
        if (op.code == IR_CELL_SET || op.code == IR_LOCAL_SET || op.code == IR_LOCAL_TEE) && op.a == slot { return false; }
    }
    return true;
}

fn hoist_loops(ir: const IrModule&, f: IrFunc, moving: const bool[:], loops: Hoisted[>..]&) {
    loops.clear();
    let start = f.ops_start;
    // Bindings in the cells of this function.
    var slots: i64[>..] = [];
    slots.resize(f.local_count, -1);
    for i in f.ops_len {
        let op = ir.ops[start + i];
        if op.code == IR_MAP_ARG { return; }
        if op.code != IR_CELL_NEW || i + 1 >= f.ops_len { continue; }
        let set = ir.ops[start + i + 1];
        if set.code != IR_LOCAL_SET { continue; }
        slots[set.a] = if op.c > 0 && op.c <= moving.len && (slots[set.a] == -1 || slots[set.a] == op.c - 1) { op.c - 1 } else { -2 };
    }
    var reads: i64[>..] = [];
    var outer_end: i64 = 0;
    for i in f.ops_len {
        let at = start + i;
        if ir.ops[at].code != IR_LOOP || at < outer_end { continue; }
        outer_end = opt_skip_block(ir, at, start + f.ops_len);
        for k in outer_end - at {
            let p = at + k;
            let op = ir.ops[p];
            let c = op.code;
            reads.clear();
            if c == IR_PROP_GET { if op.b == 0 { reads.push(hoist_read(ir, start, p)); } }
            else if c == IR_ELEM_GET || c == IR_INTRINSIC && op.a == INTR_STR_CHAR_CODE_AT || c >= IR_ADD && c <= IR_GE {
                let right = expression_start(ir, start, p);
                if right < 0 { continue; }
                if c != IR_ELEM_GET { reads.push(hoist_read(ir, start, p)); }
                reads.push(hoist_read(ir, start, right));
            } else if c == IR_LOCAL_SET { reads.push(hoist_read(ir, start, p)); }
            for r in reads {
                if r < at { continue; }
                let read = ir.ops[r];
                var known = false;
                for h in loops { if h.from <= r && r < h.end && h.read.code == read.code && h.read.a == read.a { known = true; } }
                if known { continue; }
                if read.code == IR_UPVAL_GET {
                    let bid = ir.upvals[f.upval_start + read.a].binding_id;
                    if bid < 0 || moving[bid] { continue; }
                    loops.push(Hoisted { from: at, end: outer_end, read: read });
                    continue;
                }
                let bid = slots[read.a];
                if bid < 0 || moving[bid] { continue; }
                // The outermost loop that leaves the cell alone.
                for q in r - at {
                    if ir.ops[at + q].code != IR_LOOP { continue; }
                    let end = opt_skip_block(ir, at + q, start + f.ops_len);
                    if end <= r || !hoist_cell_kept(ir, at + q, end, read.a) { continue; }
                    loops.push(Hoisted { from: at + q, end: end, read: read });
                    break;
                }
            }
        }
    }
}

fn opt_hoist_captures(ir: IrModule&) {
    if ir.upvals.len == 0 || opt_has_dynamic_scope(ir) { return; }
    var moving: bool[>..] = [];
    hoist_moving(ir, moving);
    var ops: IrOp[>..] = [];
    var loops: Hoisted[>..] = [];
    for fid in ir.funcs.len {
        let f = ir.funcs[fid];
        let start = ops.len;
        loops.clear();
        if (f.flags & (FN_ASYNC | FN_GEN | FN_EVAL | FN_SCRIPT_SOURCE)) == 0 { hoist_loops(ir, f, moving[..], loops); }
        for k in loops.len { loops[k].local = f.local_count + k; }
        for i in f.ops_len {
            let at = f.ops_start + i;
            var op = ir.ops[at];
            for h in loops {
                if h.from == at { ops.push(IrOp { code: h.read.code, a: h.read.a, c: READ_HOISTED }); ops.push(IrOp { code: IR_LOCAL_SET, a: h.local }); }
                if h.from < at && at < h.end && op.code == h.read.code && op.a == h.read.a && op.b == 0 && op.c == 0 { op = IrOp { code: IR_LOCAL_GET, a: h.local }; }
            }
            ops.push(op);
        }
        ir.funcs[fid].local_count += loops.len;
        ir.funcs[fid].ops_start = start;
        ir.funcs[fid].ops_len = ops.len - start;
    }
    ir.ops.clear();
    for op in ops { ir.ops.push(op); }
}
