// Guesses about what a call will reach, from the names in the program. Every
// guess is tested when the call runs: a wrong one costs a comparison.
import std;
import ast;
import model;
import ir;
import rt_layout;
import generator;

const MAX_TARGETS: i64 = 6;

// The function that the operation at `pos` stores, or -1.
fn target_stored(ir: const IrModule&, f: IrFunc, pos: i64) -> i64 {
    var p = pos - 1;
    while p > f.ops_start && ir.ops[p].code == IR_NOP { p -= 1; }
    let op = ir.ops[p];
    return if op.code == IR_CLOSURE || op.code == IR_BORROW_ARROW { op.a } else { -1 };
}

// Collect the functions that the program stores under each name, and the
// name under which each call finds its callee.
fn call_targets(rt: RtPlan&, ir: const IrModule&, atoms: i64) {
    rt.target_first.resize(atoms, -1);
    rt.call_names.resize(ir.ops.len, -1);
    rt.method_calls.resize(ir.ops.len, -1);
    for f in ir.funcs {
        for i in f.ops_len {
            let pos = f.ops_start + i;
            let op = ir.ops[pos];
            if (op.code == IR_DEF_PROP || op.code == IR_PROP_SET) && op.a >= 0 && op.a < atoms {
                let fid = target_stored(ir, f, pos);
                if fid > 0 && rt.js_entries[fid] > 0 && rt.js_entries[fid] < 8 { target_add(rt, op.a, fid); }
            }
            if op.code != IR_PROP_GET || op.a < 0 || op.a >= atoms || i == 0 || i + 1 >= f.ops_len { continue; }
            let save = ir.ops[pos - 1];
            var p = pos + 1;
            if save.code != IR_LOCAL_TEE || ir.ops[p].code != IR_LOCAL_GET || ir.ops[p].a != save.a { continue; }
            // Find the call that takes this function. Everything in between
            // stays above it.
            var above: i64 = 0;
            var open: i64[>..] = [];
            var kinds: bool[>..] = [];
            while p < f.ops_start + f.ops_len {
                let arg = ir.ops[p];
                let c = arg.code;
                if c == IR_CALL && arg.a + 1 == above { rt.call_names[p] = op.a; rt.method_calls[pos] = p; break; }
                if c == IR_BLOCK || c == IR_IF || c == IR_IF_VAL {
                    kinds.push(c == IR_IF_VAL);
                    open.push(above - (if c == IR_BLOCK { 0 } else { 1 }));
                    above = open[open.len - 1];
                } else if c == IR_ELSE && open.len > 0 { above = open[open.len - 1];
                } else if c == IR_END && open.len > 0 {
                    above = open[open.len - 1] + (if kinds[kinds.len - 1] { 1 } else { 0 });
                    open.pop(); kinds.pop();
                } else if c == IR_CALL_SPREAD || (c >= IR_BLOCK && c <= IR_THROW && c != IR_BR && c != IR_BR_IF) || c == IR_RETURN { break; }
                else { above += gen_stack_delta(arg); }
                if above <= 0 { break; }
                p += 1;
            }
        }
    }
}

fn target_add(rt: RtPlan&, atom: i64, fid: i64) {
    var k = rt.target_first[atom];
    var count: i64 = 0;
    var last: i64 = -1;
    while k >= 0 {
        if rt.target_fids[k] == fid { return; }
        last = k; count += 1; k = rt.target_next[k];
    }
    if count == MAX_TARGETS { return; }
    if last < 0 { rt.target_first[atom] = rt.target_fids.len; } else { rt.target_next[last] = rt.target_fids.len; }
    rt.target_fids.push(fid); rt.target_next.push(-1);
}
