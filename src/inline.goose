// Small methods in place of their calls.
//
// Where the whole program stores only one function under a name, a call
// `o.name(x)` most likely reaches it. Its body can stand right there, behind a
// test whether the method of this object is that function. The ordinary call
// remains for everything else.
import std;
import ast;
import model;
import ir;
import rt_layout;
import targets;
import opt;

const METHOD_ARGS: i64 = 12; // operations that compute the arguments, which are there twice

struct MethodSite {
    at: i64,     // the read of the method, after the receiver was stored
    call: i64,
    target: i64,
}

// Whether the operation computes part of an argument and nothing else.
fn inline_quiet(c: i64) -> bool {
    return c >= IR_UNDEF && c <= IR_STR || c == IR_LOCAL_GET || c == IR_CELL_GET || c == IR_UPVAL_GET || c == IR_THIS || c == IR_CHECK_TDZ ||
           c == IR_PROP_GET || c == IR_ELEM_GET || c >= IR_ADD && c <= IR_GE || c >= IR_NEG && c <= IR_TYPEOF || c == IR_GLOBAL_GET;
}

// The call that takes the method read at `pos`, or -1.
fn inline_call(ir: const IrModule&, f: IrFunc, pos: i64) -> i64 {
    let end = f.ops_start + f.ops_len;
    let save = ir.ops[pos - 1];
    if save.code != IR_LOCAL_TEE || save.b != 0 || save.c != 0 || pos + 2 >= end { return -1; }
    let this = ir.ops[pos + 1];
    if this.code != IR_LOCAL_GET || this.a != save.a || this.b != 0 { return -1; }
    var depth: i64 = 0;
    var count: i64 = 0;
    for k in METHOD_ARGS * 4 {
        let p = pos + 2 + k;
        if p >= end { return -1; }
        let op = ir.ops[p];
        if op.code == IR_NOP { continue; }
        count += 1;
        if count > METHOD_ARGS + 1 { return -1; }
        if op.code == IR_CALL { return if op.a == depth && op.c >= 0 && op.c <= 1 && op.b == 0 { p } else { -1 }; }
        if !inline_quiet(op.code) || op.code == IR_LOCAL_GET && op.b != 0 || op.code == IR_ADD && op.a != 0 { return -1; }
        depth = opt_expr_depth(op, depth);
        if depth < 0 { return -1; }
    }
    return -1;
}

fn inline_methods(m: const Model&, ir: IrModule&) {
    // The only function of each name, or -2 if there are several.
    var only: i64[>..] = [];
    only.resize(m.atoms.len, -1);
    for f in ir.funcs {
        for i in f.ops_len {
            let op = ir.ops[f.ops_start + i];
            if op.code != IR_DEF_PROP && op.code != IR_PROP_SET || op.a < 0 || op.a >= only.len { continue; }
            let fid = target_stored(ir, f, f.ops_start + i);
            if fid > 0 { only[op.a] = if only[op.a] == -1 || only[op.a] == fid { fid } else { -2 }; }
        }
    }
    var bodies: InlineBody[>..] = [];
    bodies.resize(ir.funcs.len, InlineBody {});
    var sites: MethodSite[>..] = [];
    var funcs: IrFunc[>..] = [];
    for f in ir.funcs { funcs.push(f); }
    for f in funcs {
        if f.ops_len == 0 || (f.flags & (FN_ASYNC | FN_GEN | FN_EVAL | FN_SCRIPT_SOURCE)) != 0 { continue; }
        for i in f.ops_len {
            let pos = f.ops_start + i;
            let op = ir.ops[pos];
            if op.code != IR_PROP_GET || i == 0 || op.a < 0 || op.a >= only.len || op.c != 0 || op.b < 0 { continue; }
            let fid = only[op.a];
            if fid <= 0 || fid == f.id || !rt_cached_name(model_atom_bytes(m, op.a)) { continue; }
            let tf = funcs[fid];
            if !tf.is_strict || tf.mapped_args || (tf.flags & (FN_CONSTRUCTOR | FN_ARROW | FN_GEN | FN_ASYNC | FN_EVAL)) != 0 { continue; }
            if !bodies[fid].checked {
                bodies[fid] = opt_inline_body(ir, fid, true);
                let arity = ir_fast_arity(ir, fid);
                if arity < 0 || arity > 3 { bodies[fid].end = -1; }
            }
            if bodies[fid].end < 0 || ir.funcs[f.id].local_count + tf.local_count + tf.arity + 2 > MAX_RECORD_LOCALS / 2 { continue; }
            let call = inline_call(ir, f, pos);
            if call < 0 { continue; }
            // Recursion in tail position must not use up the stack.
            if ir.ops[call].c == 1 && bodies[fid].tails { continue; }
            ir.funcs[f.id].local_count += tf.local_count + tf.arity + 2;
            sites.push(MethodSite { at: pos, call: call, target: fid });
        }
    }
    if sites.len == 0 { return; }
    var ops: IrOp[>..] = [];
    var next: i64 = 0;
    for f in funcs {
        let start = ops.len;
        var base = f.local_count;
        var copied = f.ops_start;
        while next < sites.len && sites[next].at < f.ops_start + f.ops_len {
            let site = sites[next];
            next += 1;
            if site.at < copied { continue; }
            while copied < site.at { ops.push(ir.ops[copied]); copied += 1; }
            let receiver = ir.ops[site.at - 1].a;
            let tf = funcs[site.target];
            let callee = if bodies[site.target].cells { base + tf.local_count + tf.arity + 1 } else { -1 };
            ops.push(IrOp { code: IR_METHOD_IS, a: ir.ops[site.at].a, b: site.target, c: callee + 1 });
            ops.push(IrOp { code: IR_IF_VAL });
            for p in site.call - site.at - 2 { ops.push(ir.ops[site.at + 2 + p]); }
            opt_put_body(ir, ops, f.id, tf, site.target, -1, bodies[site.target], ir.ops[site.call].a, base, receiver, callee);
            base += tf.local_count + tf.arity + 2;
            ops.push(IrOp { code: IR_ELSE });
            ops.push(IrOp { code: IR_LOCAL_GET, a: receiver });
            ops.push(IrOp { code: IR_LOCAL_TEE, a: receiver });
            while copied <= site.call { ops.push(ir.ops[copied]); copied += 1; }
            ops.push(IrOp { code: IR_END });
        }
        while copied < f.ops_start + f.ops_len { ops.push(ir.ops[copied]); copied += 1; }
        ir.funcs[f.id].ops_start = start;
        ir.funcs[f.id].ops_len = ops.len - start;
    }
    ir.ops.clear();
    for op in ops { ir.ops.push(op); }
}
