// Receivers whose tag was tested before.
//
// `this.a + this.b` tests twice whether `this` is an object. The pointer that
// the first read takes from it can serve the others, as long as the first read
// always runs before them and the local has no new value. Calls in between
// don't matter: the pointer says nothing about the object's layout, which every
// access compares for itself. A receiver that is no object gives the address of
// an empty layout, so the accesses that follow miss their cache.
import std;
import model;
import ir;
import opt;
import whole;
import rt_layout;
import rt_obj;

const RECEIVERS_MAX: i64 = 24; // remembered at a time

root struct Receivers {
    takes: i64[>..] = [],   // for an operation, the pointer that it leaves behind
    uses: i64[>..] = [],    // and the one that it can use
    ready: bool[>..] = [],  // whether the pointer's code was emitted
}

struct Receiver {
    value: i64,
    id: i64,
}

struct ReceiverScope {
    known: i64,     // receivers before it
    undo: i64,      // and writes
}

struct ReceiverWrite {
    local: i64,
    before: i64,
}

// A write of a field that was read shortly before is worth its own code.
fn field_update(ir: const IrModule&, f: const IrFunc&, at: i64) -> bool {
    for back in 12 {
        let p = at - 1 - back;
        if p < 0 { return false; }
        let past = ir.ops[f.ops_start + p];
        if past.code == IR_PROP_GET && past.a == ir.ops[f.ops_start + at].a { return true; }
    }
    return false;
}

fn receiver_read(m: const Model&, op: IrOp) -> bool {
    if op.a >= PRIVATE_KEY { return true; }
    if op.a == ATOM_LENGTH { return false; }
    let key = model_atom_bytes(m, op.a);
    return rt_cached_name(key) && key != "__proto__";
}

fn receiver_write(values: i64[>..]&, undo: ReceiverWrite[>..]&, fresh: i64&, local: i64, value: i64) {
    undo.push(ReceiverWrite { local: local, before: values[local] });
    if value >= 0 { values[local] = value; }
    else { fresh += 1; values[local] = fresh; }
}

// Leave the values from before a scope, and remember which locals changed.
fn receiver_back(values: i64[>..]&, undo: ReceiverWrite[>..]&, mark: i64, changed: i64[>..]&) {
    while undo.len > mark {
        let last = undo[undo.len - 1];
        values[last.local] = last.before;
        changed.push(last.local);
        undo.pop();
    }
}

fn plan_receivers(m: const Model&, ir: const IrModule&, f: const IrFunc&, plan: Receivers&) {
    let start = f.ops_start;
    var any: i64 = 0;
    for i in f.ops_len {
        let op = ir.ops[start + i];
        if op.code == IR_PROP_GET && receiver_read(m, op) || op.code == IR_METHOD_IS { any += 1; }
    }
    if any < 1 || f.local_count > 4000 { return; }
    plan.takes.resize(f.ops_len, -1);
    plan.uses.resize(f.ops_len, -1);
    // Every local has the number of its value, `this` is 0.
    var values: i64[>..] = [];
    for l in f.local_count { values.push(l + 1); }
    var fresh = f.local_count;
    var at_read: i64[>..] = [];
    at_read.resize(f.ops_len, -1);
    var known: Receiver[>..] = [];
    var scopes: ReceiverScope[>..] = [];
    var undo: ReceiverWrite[>..] = [];
    var changed: i64[>..] = [];
    var first: i64[>..] = [];   // the operation of each pointer
    var used: bool[>..] = [];
    var last: i64 = -1;     // the operation before, without those that do nothing
    for i in f.ops_len {
        let op = ir.ops[start + i];
        let c = op.code;
        if c == IR_NOP { continue; }
        let before = last;
        last = i;
        if c == IR_THIS { if f.derived_this < 0 { at_read[i] = 0; } }
        else if c == IR_LOCAL_GET { at_read[i] = values[op.a]; }
        else if c == IR_CHECK_TDZ { if before >= 0 { at_read[i] = at_read[before]; } }
        else if c == IR_LOCAL_SET || c == IR_LOCAL_TEE {
            let value = if before >= 0 { at_read[before] } else { -1 };
            receiver_write(values, undo, fresh, op.a, value);
            if c == IR_LOCAL_TEE { at_read[i] = values[op.a]; }
        } else if c == IR_PROP_GET || c == IR_PROP_SET || c == IR_METHOD_IS {
            if c != IR_METHOD_IS && !receiver_read(m, op) { continue; }
            var from = before;
            if c == IR_PROP_SET {
                if op.c > 0 || op.a < PRIVATE_KEY && !field_update(ir, f, i) { continue; }
                let p = expression_start(ir, start, start + i);
                if p < 0 { continue; }
                from = p - 1 - start;
                while from >= 0 && ir.ops[start + from].code == IR_NOP { from -= 1; }
            } else if c == IR_PROP_GET && before >= 0 && i + 1 < f.ops_len && ir.ops[start + before].code == IR_LOCAL_TEE &&
                      ir.ops[start + i + 1].code == IR_LOCAL_GET && ir.ops[start + i + 1].a == ir.ops[start + before].a {
                continue; // a method call finds its receiver itself
            }
            if from < 0 || at_read[from] < 0 { continue; }
            let value = at_read[from];
            var id: i64 = -1;
            for r in known { if r.value == value { id = r.id; } }
            if id >= 0 { plan.uses[i] = id; used[id] = true; continue; }
            if c == IR_PROP_SET || known.len >= RECEIVERS_MAX { continue; }
            known.push(Receiver { value: value, id: first.len });
            first.push(i); used.push(false);
        } else if opt_is_block_opener(c) || c == IR_TRY_BEGIN {
            if c == IR_TRY_BEGIN { receiver_write(values, undo, fresh, op.a, -1); }
            scopes.push(ReceiverScope { known: known.len, undo: undo.len });
            if c == IR_LOOP {
                // The loop can run again with what it writes.
                let end = opt_skip_block(ir, start + i, start + f.ops_len);
                let stop = if end < 0 { start + f.ops_len } else { end };
                for p in stop - start - i {
                    let inner = ir.ops[start + i + p];
                    if inner.code == IR_LOCAL_SET || inner.code == IR_LOCAL_TEE { receiver_write(values, undo, fresh, inner.a, -1); }
                    else if whole_other_writer(inner.code) {
                        for l in f.local_count { if opt_op_other_writes_loc(ir, inner, l) { receiver_write(values, undo, fresh, l, -1); } }
                    }
                }
            }
        } else if c == IR_ELSE || c == IR_TRY_CATCH || c == IR_END || c == IR_CONST_LIT_END || c == IR_TRY_END {
            if scopes.len == 0 { plan.takes.clear(); plan.uses.clear(); return; }
            let scope = scopes[scopes.len - 1];
            scopes.pop();
            while known.len > scope.known { known.pop(); }
            changed.clear();
            receiver_back(values, undo, scope.undo, changed);
            // Whatever was written in one arm has an unknown value after it. That
            // is more than needed for the other arm, but never wrong.
            for l in changed { receiver_write(values, undo, fresh, l, -1); }
            if c == IR_ELSE || c == IR_TRY_CATCH { scopes.push(ReceiverScope { known: known.len, undo: scope.undo }); }
        }
        if whole_other_writer(c) {
            for l in f.local_count { if opt_op_other_writes_loc(ir, op, l) { receiver_write(values, undo, fresh, l, -1); } }
        }
    }
    // Number the pointers that something uses.
    var ids: i64[>..] = [];
    for k in first.len {
        ids.push(if used[k] { plan.ready.len } else { -1 });
        if used[k] { plan.takes[first[k]] = plan.ready.len; plan.ready.push(false); }
    }
    for i in f.ops_len { if plan.uses[i] >= 0 { plan.uses[i] = ids[plan.uses[i]]; } }
}

// Leave the object's pointer on the stack, or leave the block around this if
// the value in `value` is no object. The result is the local with the pointer.
// An operation that doesn't `always` run leaves no pointer for others.
fn w_receiver(b: u8[>..]&, rt: const RtPlan&, plan: Receivers&, at: i64, base: i64, value: i64, scratch: i64, always: bool) -> i64 {
    if plan.uses.len > 0 && plan.uses[at] >= 0 && plan.ready[plan.uses[at]] {
        w_local_get(b, base + plan.uses[at]);
        return base + plan.uses[at];
    }
    if !always || plan.takes.len == 0 || plan.takes[at] < 0 {
        w_has_tag_local(b, value, TAG_OBJ); w_i32_eqz(b); w_br_if(b, 0);
        w_local_get(b, value); w_i32_wrap_i64(b); w_local_tee(b, scratch);
        return scratch;
    }
    let ptr = base + plan.takes[at];
    plan.ready[plan.takes[at]] = true;
    w_has_tag_local(b, value, TAG_OBJ); w_i32_eqz(b);
    w_if(b, WT_VOID); w_i32_const(b, rt.no_object - 20); w_local_set(b, ptr); w_br(b, 1); w_end(b);
    w_local_get(b, value); w_i32_wrap_i64(b); w_local_tee(b, ptr);
    return ptr;
}
