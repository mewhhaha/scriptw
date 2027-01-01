// for...in over compact objects reads the names from their shared layout.
//
// The state of such a loop has {object i64 @0, layout i64 @32, end @40, next @44}
// where end and next count bytes of names. As long as the object keeps its
// layout, it still has all of them, in that order, and all are enumerable.
// Otherwise `end` is zero and the rest of the state says how to go on, see
// emit_rt_enumeration.
import std;
import ir;
import wasm_enc;
import rt_layout;
import rt_core;
import rt_shape;

fn has_enum(ir: const IrModule&) -> bool {
    for op in ir.ops { if op.code == IR_ENUM_NEXT { return true; } }
    return false;
}

const ENUM_STATE_BYTES: i64 = 48;

// Locals: 1 state, 2 and `shape` scratch; the object is in `object`.
fn w_enum_layout(b: u8[>..]&, rt: const RtPlan&, object: i64, state: i64, ptr: i64, shape: i64) {
    if rt.g_enum_at < 0 { return; }
    w_block(b, WT_VOID);
        w_has_tag_local(b, object, TAG_OBJ); w_i32_eqz(b); w_br_if(b, 0);
        w_local_get(b, object); w_i32_wrap_i64(b); w_local_tee(b, ptr); w_i32_load(b, 0); w_br_if(b, 0);
        w_exact_shape(b, ptr, shape); w_i32_eqz(b); w_br_if(b, 0);
        // No number among the names, which would come first.
        w_local_get(b, shape); w_i32_load(b, 4); w_i32_eqz(b); w_br_if(b, 0);
        if rt.fn_define_private >= 0 {
            // No private name either. Count down in `next`.
            w_local_get(b, state); w_local_get(b, shape); w_i32_load(b, 0); w_i32_store(b, 44);
            w_block(b, WT_VOID); w_loop(b, WT_VOID);
                w_local_get(b, state); w_i32_load(b, 44); w_i32_eqz(b); w_br_if(b, 1);
                w_local_get(b, state); w_local_get(b, state); w_i32_load(b, 44); w_i32_const(b, 1); w_i32_sub(b); w_i32_store(b, 44);
                w_local_get(b, shape); w_local_get(b, state); w_i32_load(b, 44); w_i32_const(b, 3); w_i32_shl(b); w_i32_add(b);
                w_i32_load(b, 12); w_i32_const(b, TAG_STR >> 32); w_i32_eq(b); w_br_if(b, 0);
                w_local_get(b, state); w_i32_const(b, 0); w_i32_store(b, 44); w_br(b, 2);
            w_end(b); w_end(b);
        }
        w_local_get(b, state); w_local_get(b, ptr); w_i64_load(b, 20); w_i64_store(b, 32);
        w_local_get(b, state); w_local_get(b, shape); w_i32_load(b, 0); w_i32_const(b, 3); w_i32_shl(b); w_i32_store(b, 40);
    w_end(b);
}

// The next name in a block of the type i64, or go on after the block inside
// it. `ptr` has the state.
fn w_enum_step(b: u8[>..]&, rt: const RtPlan&, ptr: i64, next: i64) {
    w_local_get(b, ptr); w_i32_load(b, 44); w_local_tee(b, next); w_local_get(b, ptr); w_i32_load(b, 40); w_i32_ge_u(b); w_br_if(b, 0);
    w_local_get(b, ptr); w_i32_load(b, 0); w_i64_load(b, 20); w_local_get(b, ptr); w_i64_load(b, 32); w_i64_ne(b); w_br_if(b, 0);
    w_local_get(b, next); w_global_set(b, rt.g_enum_at);
    w_local_get(b, ptr); w_local_get(b, next); w_i32_const(b, 8); w_i32_add(b); w_i32_store(b, 44);
    w_local_get(b, ptr); w_i32_load(b, 36); w_local_get(b, next); w_i32_add(b); w_i64_load(b, 8);
}

// In enum_next: the loop ends, or goes on with a list of the names.
// 1 state, 3 and 4 scratch, 6 keys
fn w_enum_leave(b: u8[>..]&, rt: const RtPlan&) {
    if rt.g_enum_at < 0 { return; }
    w_local_get(b, 1); w_i32_load(b, 40);
    w_if(b, WT_VOID);
        w_block(b, WT_VOID); w_enum_step(b, rt, 1, 3); w_return(b); w_end(b);
        w_local_get(b, 1); w_i32_load(b, 0); w_local_tee(b, 4); w_i64_load(b, 20); w_local_get(b, 1); w_i64_load(b, 32); w_i64_eq(b);
        w_local_get(b, 4); w_i32_load(b, 4); w_global_get(b, rt.g_obj_proto); w_i32_eq(b); w_i32_and(b);
        w_global_get(b, rt.g_intrinsic_dirty); w_i32_eqz(b); w_i32_and(b);
        w_if(b, WT_VOID); w_i64_const(b, JS_UNDEF); w_return(b); w_end(b);
        w_local_get(b, 1); w_local_get(b, 1); w_i32_load(b, 44); w_i32_const(b, 3); w_i32_shr_u(b); w_i32_store(b, 16);
        w_local_get(b, 1); w_i32_load(b, 40); w_i32_const(b, 3); w_i32_shr_u(b); w_local_tee(b, 3); w_call(b, rt.fn_new_arr); w_local_tee(b, 6);
        w_i32_wrap_i64(b); w_local_tee(b, 4); w_local_get(b, 3); w_i32_store(b, 24);
        w_local_get(b, 4); w_i32_load(b, 32); w_local_get(b, 1); w_i32_load(b, 36); w_i32_const(b, 8); w_i32_add(b); w_local_get(b, 1); w_i32_load(b, 40); w_memory_copy(b);
        w_local_get(b, 1); w_local_get(b, 6); w_i64_store(b, 8);
        w_local_get(b, 1); w_i32_const(b, 0); w_i32_store(b, 40);
    w_end(b);
}

// For each local that takes the names of a loop: the local with its state.
// That one never has anything else, so it can be read at any time.
fn enum_names(ir: const IrModule&, f: IrFunc, states: i64[>..]&) {
    states.clear();
    for i in f.ops_len {
        let at = f.ops_start + i;
        let op = ir.ops[at];
        if i == 0 || op.code != IR_ENUM_NEXT && op.code != IR_LOCAL_SET && op.code != IR_LOCAL_TEE { continue; }
        let before = ir.ops[at - 1];
        if before.code != IR_LOCAL_GET { continue; }
        if op.code == IR_ENUM_NEXT {
            if ir.ops[at + 1].code != IR_LOCAL_TEE || !enum_state(ir, f, before.a) { continue; }
            if states.len == 0 { states.resize(f.local_count, -1); }
            states[ir.ops[at + 1].a] = before.a;
        } else if states.len > 0 && states[before.a] >= 0 { states[op.a] = states[before.a]; }
    }
}

fn enum_state(ir: const IrModule&, f: IrFunc, local: i64) -> bool {
    if local < f.arity { return false; }
    for i in f.ops_len {
        let op = ir.ops[f.ops_start + i];
        if (op.code == IR_LOCAL_SET || op.code == IR_LOCAL_TEE) && op.a == local && (i == 0 || ir.ops[f.ops_start + i - 1].code != IR_ENUM_BEGIN) { return false; }
    }
    return true;
}

// The state of the loop that gave the key of the read at `at`, or -1.
fn enum_state_of(ir: const IrModule&, f: IrFunc, at: i64, states: const i64[:]) -> i64 {
    if states.len == 0 { return -1; }
    var key = at - 1;
    while key > 0 && ir.ops[f.ops_start + key].code == IR_NOP { key -= 1; }
    let op = ir.ops[f.ops_start + key];
    return if op.code == IR_LOCAL_GET { states[op.a] } else { -1 };
}

// object[name] in a block of the type i64, or go on after the block inside it.
// The state may belong to another object, and the local have another value.
fn w_enum_read(b: u8[>..]&, state: i64, object: i64, name: i64, ptr: i64, at: i64, value: i64) {
    w_local_get(b, state); w_i32_wrap_i64(b); w_local_tee(b, ptr); w_i32_eqz(b); w_br_if(b, 0);
    w_local_get(b, ptr); w_i64_load(b, 0); w_local_get(b, object); w_i64_ne(b); w_br_if(b, 0);
    w_local_get(b, ptr); w_i32_load(b, 36); w_i32_eqz(b); w_br_if(b, 0);
    w_local_get(b, object); w_i32_wrap_i64(b); w_i64_load(b, 20); w_local_get(b, ptr); w_i64_load(b, 32); w_i64_ne(b); w_br_if(b, 0);
    w_local_get(b, ptr); w_i32_load(b, 36); w_local_get(b, ptr); w_i32_load(b, 44); w_local_tee(b, at); w_i32_add(b); w_i64_load(b, 0); w_local_get(b, name); w_i64_ne(b); w_br_if(b, 0);
    w_local_get(b, object); w_i32_wrap_i64(b); w_local_get(b, at); w_i32_add(b); w_i64_load(b, RECORD_VALUE_OFFSET - 8); w_local_tee(b, value); w_marked_text(b); w_br_if(b, 0);
    w_local_get(b, value);
}
