// Map, Set, WeakMap and WeakSet share an append-only entry layout.
// The standalone heap does not reclaim unreachable objects yet. Keep the
// weak kinds distinct so a collector can trace their entries as ephemerons.
import std;
import model;
import wasm_enc;
import rt_layout;
import rt_core;
import rt_obj;

fn w_collection_brand(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&, kind: i64) {
    w_has_tag_local(b, 1, TAG_OBJ);
    w_if(b, WT_I32);
        w_local_get(b, 1); w_i32_wrap_i64(b); w_local_tee(b, 9); w_i32_load(b, 0); w_i32_const(b, kind); w_i32_ne(b);
    w_else(b); w_i32_const(b, 1); w_end(b);
    w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Incompatible receiver"); w_end(b);
}

fn w_call_no_args(b: u8[>..]&, rt: const RtPlan&, receiver: i64) {
    w_local_get(b, receiver); w_global_get(b, rt.g_arg_sp); w_i32_const(b, 0); w_i64_const(b, JS_UNDEF);
    w_call(b, rt.fn_call);
}

// Close on a throw completion. A throwing return getter or method does
// not replace the original exception. Scratch locals 11, 20.
fn w_close_on_throw(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&, iter: i64) {
    w_local_get(b, 11); w_global_set(b, rt.g_arg_sp);
    w_block(b, WT_I64); w_try_table_catch(b, WT_VOID, rt.tag_js_exn, 0);
        w_local_get(b, iter); w_push_static_str(b, wm, rt, m, "return"); w_call(b, rt.fn_prop_get); w_local_set(b, 20);
        w_has_tag_local(b, 20, TAG_FN);
        w_if(b, WT_VOID); w_local_get(b, 20); w_call_no_args(b, rt, iter); w_drop(b); w_end(b);
    w_end(b); w_i64_const(b, JS_UNDEF); w_end(b); w_drop(b);
    w_local_get(b, 11); w_global_set(b, rt.g_arg_sp);
    w_throw(b, rt.tag_js_exn);
}

fn w_collection_new(b: u8[>..]&, rt: const RtPlan&, kind: i64) {
    w_call(b, rt.fn_new_obj); w_local_tee(b, 19); w_i32_wrap_i64(b); w_local_set(b, 9);
    w_local_get(b, 9); w_i32_const(b, kind); w_i32_store(b, 0);
    w_local_get(b, 9); w_i32_const(b, 8); w_i32_store(b, 28);
    w_local_get(b, 9); w_i32_const(b, 8 * 24); w_call(b, rt.fn_alloc); w_i32_store(b, 32);
    if kind == OK_WEAK_MAP || kind == OK_WEAK_SET {
        w_gc_kind(b, 9, GC_WEAK_COLLECTION);
        w_local_get(b, 9); w_i32_load(b, 32); w_local_set(b, 14);
        w_gc_kind(b, 14, GC_WEAK_TABLE);
    }
}

fn w_collection_ctor(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&, bi: i64, kind: i64, proto: i64) {
    w_bi_case(b, bi);
        w_local_get(b, 4); w_i64_const(b, JS_UNDEF); w_i64_eq(b);
        w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Collection constructor requires new"); w_end(b);
        w_local_get(b, 4); w_push_static_str_atom(b, wm, rt, m, ATOM_PROTOTYPE); w_call(b, rt.fn_prop_get); w_local_set(b, 15);
        w_is_objlike_local(b, 15);
        w_if(b, WT_I32); w_local_get(b, 15); w_i32_wrap_i64(b); w_else(b); w_global_get(b, proto); w_end(b);
        w_collection_new(b, rt, kind);
        w_i32_const(b, if kind == OK_MAP || kind == OK_WEAK_MAP { 2 } else { 1 }); w_local_set(b, 8);
        w_br(b, 1);
    w_end(b);
}

// Items in 15, iterator in 17, next in 18, saved argument stack in 11.
fn w_get_collection_iterator(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&) {
    w_local_get(b, 15); w_i64_const(b, TAG_SYM | SYM_ITERATOR); w_call(b, rt.fn_prop_get);
    w_call_no_args(b, rt, 15); w_local_set(b, 17);
    w_is_objlike_local(b, 17); w_i32_eqz(b);
    w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Expected iterator object"); w_end(b);
    w_local_get(b, 17); w_push_static_str_atom(b, wm, rt, m, ATOM_NEXT); w_call(b, rt.fn_prop_get); w_local_set(b, 18);
    w_global_get(b, rt.g_arg_sp); w_local_set(b, 11);
}

// Exit the enclosing loop on done, otherwise put the value in local 20.
fn w_collection_step(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&) {
    w_local_get(b, 18); w_call_no_args(b, rt, 17); w_local_set(b, 20);
    w_is_objlike_local(b, 20); w_i32_eqz(b);
    w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Expected iterator result object"); w_end(b);
    w_local_get(b, 20); w_push_static_str_atom(b, wm, rt, m, ATOM_DONE); w_call(b, rt.fn_prop_get);
    w_call(b, rt.fn_to_bool); w_br_if(b, 1);
    w_local_get(b, 20); w_push_static_str_atom(b, wm, rt, m, ATOM_VALUE); w_call(b, rt.fn_prop_get); w_local_set(b, 20);
}

fn emit_collection_ctors(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&) {
    w_block(b, WT_VOID); w_block(b, WT_VOID);
        w_collection_ctor(b, wm, rt, m, BI_MAP_CTOR, OK_MAP, rt.g_map_proto);
        w_collection_ctor(b, wm, rt, m, BI_SET_CTOR, OK_SET, rt.g_set_proto);
        w_collection_ctor(b, wm, rt, m, BI_WEAK_MAP_CTOR, OK_WEAK_MAP, rt.g_weak_map_proto);
        w_collection_ctor(b, wm, rt, m, BI_WEAK_SET_CTOR, OK_WEAK_SET, rt.g_weak_set_proto);
        w_br(b, 1);
    w_end(b);
        w_bi_arg(b, 0); w_local_tee(b, 15);
        w_i64_const(b, JS_UNDEF); w_i64_eq(b); w_local_get(b, 15); w_i64_const(b, JS_NULL); w_i64_eq(b); w_i32_or(b);
        w_if(b, WT_VOID); w_local_get(b, 19); w_return(b); w_end(b);
        w_local_get(b, 19); w_local_get(b, 8); w_i32_const(b, 2); w_i32_eq(b);
        w_if(b, WT_I64); w_push_static_str(b, wm, rt, m, "set"); w_else(b); w_push_static_str(b, wm, rt, m, "add"); w_end(b);
        w_call(b, rt.fn_prop_get); w_local_set(b, 16);
        w_has_tag_local(b, 16, TAG_FN); w_i32_eqz(b);
        w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Collection adder must be callable"); w_end(b);
        w_get_collection_iterator(b, wm, rt, m);
        w_block(b, WT_VOID); w_loop(b, WT_VOID);
            w_collection_step(b, wm, rt, m);
            w_block(b, WT_I64); w_try_table_catch(b, WT_VOID, rt.tag_js_exn, 0);
                w_local_get(b, 11); w_i32_const(b, 16); w_i32_add(b); w_global_set(b, rt.g_arg_sp);
                w_local_get(b, 8); w_i32_const(b, 2); w_i32_eq(b);
                w_if(b, WT_VOID);
                    w_is_objlike_local(b, 20); w_i32_eqz(b);
                    w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Expected key/value pair"); w_end(b);
                    for i in 2 {
                        w_local_get(b, 11); w_local_get(b, 20); w_i32_const(b, i); w_f64_convert_i32_u(b); w_call(b, rt.fn_box_f64);
                        w_call(b, rt.fn_prop_get); w_i64_store(b, i * 8);
                    }
                w_else(b); w_local_get(b, 11); w_local_get(b, 20); w_i64_store(b, 0); w_end(b);
                w_local_get(b, 16); w_local_get(b, 19); w_local_get(b, 11); w_local_get(b, 8); w_i64_const(b, JS_UNDEF);
                w_call(b, rt.fn_call); w_drop(b);
                w_local_get(b, 11); w_global_set(b, rt.g_arg_sp);
            w_end(b); w_br(b, 1); w_end(b);
            w_close_on_throw(b, wm, rt, m, 17);
        w_end(b); w_end(b);
        w_local_get(b, 19); w_return(b);
    w_end(b);
}

// SameValueZero extends strict equality with equality of NaNs.
fn w_collection_key_equal(b: u8[>..]&, rt: const RtPlan&) {
    w_local_get(b, 13); w_i64_load(b, 0); w_local_tee(b, 17); w_local_get(b, 15); w_call(b, rt.fn_seq);
    w_is_num_local(b, 17); w_is_num_local(b, 15); w_i32_and(b);
    for i in 2 {
        let v = 15 + i * 2;
        w_local_get(b, v); w_f64_reinterpret_i64(b); w_local_get(b, v); w_f64_reinterpret_i64(b); w_f64_ne(b); w_i32_and(b);
    }
    w_i32_or(b);
}

// SameValueZero keys need stable hashes across distinct allocations of
// the same string or BigInt. Object and symbol identities are stable in
// the non-moving heap. Normalize both zero signs and all NaN payloads.
fn emit_collection_hash(wm: WasmModule&, rt: const RtPlan&) {
    var b: u8[>..] = [];
    w_has_tag_local(b, 0, TAG_STR); w_has_tag_local(b, 0, TAG_BIG); w_i32_or(b);
    w_if(b, WT_VOID);
        w_local_get(b, 0); w_i32_wrap_i64(b); w_local_tee(b, 1); w_i32_load(b, 0); w_local_set(b, 2);
        w_i32_const(b, -2128831035); w_local_set(b, 3);
        w_block(b, WT_VOID); w_loop(b, WT_VOID);
            w_local_get(b, 2); w_i32_eqz(b); w_br_if(b, 1);
            w_local_get(b, 3); w_local_get(b, 1); w_i32_load8_u(b, 8); w_i32_xor(b);
            w_i32_const(b, 16777619); w_i32_mul(b); w_local_set(b, 3);
            w_local_get(b, 1); w_i32_const(b, 1); w_i32_add(b); w_local_set(b, 1);
            w_local_get(b, 2); w_i32_const(b, 1); w_i32_sub(b); w_local_set(b, 2); w_br(b, 0);
        w_end(b); w_end(b);
        w_local_get(b, 3); w_return(b);
    w_end(b);
    w_is_num_local(b, 0); w_if(b, WT_VOID);
        w_local_get(b, 0); w_f64_reinterpret_i64(b); w_f64_const(b, 0.0); w_f64_eq(b);
        w_if(b, WT_VOID); w_i32_const(b, 0); w_return(b); w_end(b);
        for i in 2 { w_local_get(b, 0); w_f64_reinterpret_i64(b); }
        w_f64_ne(b); w_if(b, WT_VOID); w_i32_const(b, -1); w_return(b); w_end(b);
    w_end(b);
    w_local_get(b, 0); w_i32_wrap_i64(b);
    w_local_get(b, 0); w_i64_const(b, 32); w_i64_shr_u(b); w_i32_wrap_i64(b); w_i32_xor(b);
    for i in 2 {
        w_local_tee(b, 3); w_local_get(b, 3); w_i32_const(b, 16); w_i32_shr_u(b); w_i32_xor(b);
        w_i32_const(b, 73244475); w_i32_mul(b);
    }
    w_local_tee(b, 3); w_local_get(b, 3); w_i32_const(b, 16); w_i32_shr_u(b); w_i32_xor(b);
    wm_set_func_body(wm, rt.fn_collection_hash, 3, 0, 0, b[..]);
}

// Ordered entries use their spare word at +20 for one-based links.
// Deleting an entry preserves its link for outstanding probe chains.
// Buckets at +44 are disposable after growth, clear or GC compaction.
fn collection_bucket(b: u8[>..]&, rt: const RtPlan&, entry: bool) {
    w_local_get(b, 9); w_i32_load(b, 44);
    if entry { w_local_get(b, 13); w_i64_load(b, 0); }
    else { w_local_get(b, 15); }
    w_call(b, rt.fn_collection_hash);
    w_local_get(b, 9); w_i32_load(b, 28); w_i32_const(b, 1); w_i32_sub(b); w_i32_and(b);
    w_i32_const(b, 2); w_i32_shl(b); w_i32_add(b); w_local_set(b, 14);
}

fn collection_link(b: u8[>..]&, rt: const RtPlan&, idx: i64) {
    collection_bucket(b, rt, true);
    w_local_get(b, 13); w_local_get(b, 14); w_i32_load(b, 0); w_i32_store(b, 20);
    w_local_get(b, 14); w_local_get(b, idx); w_i32_const(b, 1); w_i32_add(b); w_i32_store(b, 0);
}

fn collection_indexed_find(b: u8[>..]&, rt: const RtPlan&) {
    w_local_get(b, 9); w_i32_load(b, 44); w_i32_eqz(b);
    w_if(b, WT_VOID);
        w_local_get(b, 9); w_local_get(b, 9); w_i32_load(b, 28);
        w_i32_const(b, 2); w_i32_shl(b); w_call(b, rt.fn_alloc); w_i32_store(b, 44);
        w_block(b, WT_VOID); w_loop(b, WT_VOID);
            w_local_get(b, 5); w_local_get(b, 8); w_i32_ge_u(b); w_br_if(b, 1);
            w_local_get(b, 10); w_local_get(b, 5); w_i32_const(b, 24); w_i32_mul(b); w_i32_add(b); w_local_tee(b, 13);
            w_i32_load(b, 16);
            w_if(b, WT_VOID); collection_link(b, rt, 5); w_end(b);
            w_local_get(b, 5); w_i32_const(b, 1); w_i32_add(b); w_local_set(b, 5); w_br(b, 0);
        w_end(b); w_end(b);
    w_end(b);
    collection_bucket(b, rt, false);
    w_local_get(b, 14); w_i32_load(b, 0); w_local_set(b, 5);
    w_block(b, WT_VOID); w_loop(b, WT_VOID);
        w_i32_const(b, 0); w_local_set(b, 13);
        w_local_get(b, 5); w_i32_eqz(b); w_br_if(b, 1);
        w_local_get(b, 10); w_local_get(b, 5); w_i32_const(b, 1); w_i32_sub(b);
        w_i32_const(b, 24); w_i32_mul(b); w_i32_add(b); w_local_tee(b, 13);
        w_i32_load(b, 16);
        w_if(b, WT_VOID); w_collection_key_equal(b, rt); w_br_if(b, 2); w_end(b);
        w_local_get(b, 13); w_i32_load(b, 20); w_local_set(b, 5); w_br(b, 0);
    w_end(b); w_end(b);
}

// Search the current entry store. Local 13 is the matching entry or zero.
// Receiver 9, key 15 and value 16 survive, scratch 5, 8, 10, 14, 17.
fn w_collection_find(b: u8[>..]&, rt: const RtPlan&) {
    w_local_get(b, 9); w_i32_load(b, 24); w_local_set(b, 8);
    w_local_get(b, 9); w_i32_load(b, 32); w_local_set(b, 10);
    w_i32_const(b, 0); w_local_set(b, 5);
    w_local_get(b, 8); w_i32_const(b, 8); w_i32_ge_u(b);
    w_if(b, WT_VOID); collection_indexed_find(b, rt);
    w_else(b);
        w_block(b, WT_VOID); w_loop(b, WT_VOID);
            w_i32_const(b, 0); w_local_set(b, 13);
            w_local_get(b, 5); w_local_get(b, 8); w_i32_ge_u(b); w_br_if(b, 1);
            w_local_get(b, 10); w_local_get(b, 5); w_i32_const(b, 24); w_i32_mul(b); w_i32_add(b); w_local_tee(b, 13);
            w_i32_load(b, 16);
            w_if(b, WT_VOID);
                w_collection_key_equal(b, rt); w_br_if(b, 2);
            w_end(b);
            w_local_get(b, 5); w_i32_const(b, 1); w_i32_add(b); w_local_set(b, 5); w_br(b, 0);
        w_end(b); w_end(b);
    w_end(b);
}

// Check the receiver once and translate the method to the corresponding
// Map operation. Method ranges are contiguous within each collection.
fn w_collection_methods(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&, kind: i64, first: i64, last: i64, base: i64) {
    w_local_get(b, 0); w_i32_const(b, first); w_i32_sub(b); w_i32_const(b, last - first); w_i32_le_u(b);
    w_if(b, WT_VOID);
        w_collection_brand(b, wm, rt, m, kind);
        w_local_get(b, 0); w_i32_const(b, first - base); w_i32_sub(b); w_local_set(b, 0);
        w_br(b, 1);
    w_end(b);
}

fn emit_collection_methods(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&) {
    for i in 2 {
        w_bi_case(b, if i == 0 { BI_MAP_SIZE } else { BI_SET_SIZE });
            w_collection_brand(b, wm, rt, m, if i == 0 { OK_MAP } else { OK_SET });
            w_local_get(b, 9); w_i32_load(b, 36); w_f64_convert_i32_u(b); w_call(b, rt.fn_box_f64); w_return(b);
        w_end(b);
    }
    w_block(b, WT_VOID); w_block(b, WT_VOID);
        w_collection_methods(b, wm, rt, m, OK_MAP, BI_MAP_GET, BI_MAP_FOR_EACH, BI_MAP_GET);
        w_collection_methods(b, wm, rt, m, OK_SET, BI_SET_ADD, BI_SET_FOR_EACH, BI_MAP_SET);
        w_collection_methods(b, wm, rt, m, OK_WEAK_MAP, BI_WEAK_MAP_GET, BI_WEAK_MAP_DELETE, BI_MAP_GET);
        w_collection_methods(b, wm, rt, m, OK_WEAK_SET, BI_WEAK_SET_ADD, BI_WEAK_SET_DELETE, BI_MAP_SET);
        w_collection_methods(b, wm, rt, m, OK_MAP, BI_MAP_INSERT, BI_MAP_COMPUTE, BI_MAP_INSERT);
        w_collection_methods(b, wm, rt, m, OK_WEAK_MAP, BI_WEAK_MAP_INSERT, BI_WEAK_MAP_COMPUTE, BI_MAP_INSERT);
        w_br(b, 1);
    w_end(b);
    w_bi_case(b, BI_MAP_CLEAR);
        // Retain the high water mark for outstanding cursors.
        w_local_get(b, 9); w_i32_load(b, 32); w_i32_const(b, 0);
        w_local_get(b, 9); w_i32_load(b, 24); w_i32_const(b, 24); w_i32_mul(b); w_memory_fill(b);
        w_local_get(b, 9); w_i32_const(b, 0); w_i32_store(b, 36);
        w_local_get(b, 9); w_i32_const(b, 0); w_i32_store(b, 44);
        w_i64_const(b, JS_UNDEF); w_return(b);
    w_end(b);
    w_bi_case(b, BI_MAP_FOR_EACH);
        w_bi_arg(b, 0); w_local_set(b, 15);
        w_has_tag_local(b, 15, TAG_FN); w_i32_eqz(b);
        w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Expected callable callback"); w_end(b);
        w_bi_arg(b, 1); w_local_set(b, 16);
        w_i32_const(b, 0); w_local_set(b, 5);
        w_block(b, WT_VOID); w_loop(b, WT_VOID);
            w_local_get(b, 5); w_local_get(b, 9); w_i32_load(b, 24); w_i32_ge_u(b); w_br_if(b, 1);
            w_local_get(b, 9); w_i32_load(b, 32); w_local_get(b, 5); w_i32_const(b, 24); w_i32_mul(b); w_i32_add(b); w_local_tee(b, 13);
            w_i32_load(b, 16);
            w_if(b, WT_VOID);
                w_global_get(b, rt.g_arg_sp); w_local_tee(b, 11);
                w_local_get(b, 13); w_i64_load(b, 8); w_i64_store(b, 0);
                w_local_get(b, 11); w_local_get(b, 13); w_i64_load(b, 0); w_i64_store(b, 8);
                w_local_get(b, 11); w_local_get(b, 1); w_i64_store(b, 16);
                w_local_get(b, 11); w_i32_const(b, 24); w_i32_add(b); w_global_set(b, rt.g_arg_sp);
                w_local_get(b, 15); w_local_get(b, 16); w_local_get(b, 11); w_i32_const(b, 3); w_i64_const(b, JS_UNDEF);
                w_call(b, rt.fn_call); w_drop(b);
                w_local_get(b, 11); w_global_set(b, rt.g_arg_sp);
            w_end(b);
            w_local_get(b, 5); w_i32_const(b, 1); w_i32_add(b); w_local_set(b, 5); w_br(b, 0);
        w_end(b); w_end(b);
        w_i64_const(b, JS_UNDEF); w_return(b);
    w_end(b);
    w_bi_arg(b, 0); w_local_set(b, 15);
    w_bi_arg(b, 1); w_local_set(b, 16);
    w_bi_case(b, BI_MAP_COMPUTE);
        w_has_tag_local(b, 16, TAG_FN); w_i32_eqz(b);
        w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Expected callable callback"); w_end(b);
    w_end(b);
    w_local_get(b, 9); w_i32_load(b, 0); w_local_set(b, 6);
    w_local_get(b, 6); w_i32_const(b, OK_WEAK_MAP); w_i32_eq(b);
    w_local_get(b, 6); w_i32_const(b, OK_WEAK_SET); w_i32_eq(b); w_i32_or(b);
    w_if(b, WT_VOID);
        w_has_tag_local(b, 15, TAG_SYM);
        w_if(b, WT_I32);
            w_builtin_one(b, rt, BI_SYM_KEY_FOR, 15, 11); w_i64_const(b, JS_UNDEF); w_i64_ne(b);
        w_else(b); w_is_objlike_local(b, 15); w_i32_eqz(b); w_end(b);
        w_if(b, WT_VOID);
            w_bi_case(b, BI_MAP_GET); w_i64_const(b, JS_UNDEF); w_return(b); w_end(b);
            w_bi_case(b, BI_MAP_HAS); w_i64_const(b, JS_FALSE); w_return(b); w_end(b);
            w_bi_case(b, BI_MAP_DELETE); w_i64_const(b, JS_FALSE); w_return(b); w_end(b);
            w_type_error(b, wm, rt, m, "Invalid weak collection key");
        w_end(b);
    w_end(b);
    w_local_get(b, 15); w_i64_const(b, 1); w_i64_shl(b); w_i64_eqz(b);
    w_if(b, WT_VOID); w_i64_const(b, 0); w_local_set(b, 15); w_end(b);
    w_local_get(b, 6); w_i32_const(b, OK_SET); w_i32_eq(b);
    w_local_get(b, 6); w_i32_const(b, OK_WEAK_SET); w_i32_eq(b); w_i32_or(b);
    w_if(b, WT_VOID); w_local_get(b, 15); w_local_set(b, 16); w_end(b);
    w_collection_find(b, rt);
    w_bi_case(b, BI_MAP_HAS);
        w_local_get(b, 13); w_if(b, WT_I64); w_i64_const(b, JS_TRUE); w_else(b); w_i64_const(b, JS_FALSE); w_end(b); w_return(b);
    w_end(b);
    w_bi_case(b, BI_MAP_DELETE);
        w_local_get(b, 13); w_i32_eqz(b);
        w_if(b, WT_VOID); w_i64_const(b, JS_FALSE); w_return(b); w_end(b);
        w_local_get(b, 13); w_i32_const(b, 0); w_i32_const(b, 20); w_memory_fill(b);
        w_local_get(b, 9); w_local_get(b, 9); w_i32_load(b, 36); w_i32_const(b, 1); w_i32_sub(b); w_i32_store(b, 36);
        w_i64_const(b, JS_TRUE); w_return(b);
    w_end(b);
    w_local_get(b, 13); w_i32_eqz(b); w_i32_eqz(b);
    w_local_get(b, 0); w_i32_const(b, BI_MAP_SET); w_i32_ne(b); w_i32_and(b);
    w_if(b, WT_VOID); w_local_get(b, 13); w_i64_load(b, 8); w_return(b); w_end(b);
    w_bi_case(b, BI_MAP_GET); w_i64_const(b, JS_UNDEF); w_return(b); w_end(b);
    w_bi_case(b, BI_MAP_COMPUTE);
        w_global_get(b, rt.g_arg_sp); w_local_tee(b, 11); w_local_get(b, 15); w_i64_store(b, 0);
        w_local_get(b, 11); w_i32_const(b, 8); w_i32_add(b); w_global_set(b, rt.g_arg_sp);
        w_local_get(b, 16); w_i64_const(b, JS_UNDEF); w_local_get(b, 11); w_i32_const(b, 1); w_i64_const(b, JS_UNDEF);
        w_call(b, rt.fn_call); w_local_set(b, 16);
        w_local_get(b, 11); w_global_set(b, rt.g_arg_sp);
        // The callback may have inserted this key or replaced the store.
        w_collection_find(b, rt);
    w_end(b);
    w_local_get(b, 13); w_i32_eqz(b);
    w_if(b, WT_VOID);
        // Grow entries if len >= cap
        w_local_get(b, 8); w_local_get(b, 9); w_i32_load(b, 28); w_i32_ge_u(b);
        w_if(b, WT_VOID);
            w_local_get(b, 9); w_i32_load(b, 28); w_i32_const(b, 2); w_i32_mul(b); w_local_set(b, 12);
            w_local_get(b, 12); w_i32_const(b, 24); w_i32_mul(b); w_call(b, rt.fn_alloc); w_local_tee(b, 14);
            w_local_get(b, 10); w_local_get(b, 8); w_i32_const(b, 24); w_i32_mul(b); w_memory_copy(b);
            w_local_get(b, 9); w_local_get(b, 14); w_i32_store(b, 32);
            w_local_get(b, 6); w_i32_const(b, OK_WEAK_MAP); w_i32_eq(b);
            w_local_get(b, 6); w_i32_const(b, OK_WEAK_SET); w_i32_eq(b); w_i32_or(b);
            w_if(b, WT_VOID); w_gc_kind(b, 14, GC_WEAK_TABLE); w_end(b);
            w_local_get(b, 9); w_local_get(b, 12); w_i32_store(b, 28);
            w_local_get(b, 9); w_i32_const(b, 0); w_i32_store(b, 44);
            w_local_get(b, 14); w_local_set(b, 10);
        w_end(b);
        w_local_get(b, 10); w_local_get(b, 8); w_i32_const(b, 24); w_i32_mul(b); w_i32_add(b); w_local_tee(b, 13);
        w_local_get(b, 15); w_i64_store(b, 0);
        w_local_get(b, 13); w_local_get(b, 16); w_i64_store(b, 8);
        w_local_get(b, 13); w_i32_const(b, 1); w_i32_store(b, 16);
        w_local_get(b, 9); w_i32_load(b, 44);
        w_if(b, WT_VOID); collection_link(b, rt, 8); w_end(b);
        w_local_get(b, 9); w_local_get(b, 8); w_i32_const(b, 1); w_i32_add(b); w_i32_store(b, 24);
        w_local_get(b, 9); w_local_get(b, 9); w_i32_load(b, 36); w_i32_const(b, 1); w_i32_add(b); w_i32_store(b, 36);
    w_else(b);
        w_local_get(b, 13); w_local_get(b, 16); w_i64_store(b, 8);
    w_end(b);
    w_bi_case(b, BI_MAP_SET); w_local_get(b, 1); w_return(b); w_end(b);
    w_local_get(b, 16); w_return(b);
    w_end(b);
}

// Call an intrinsic Set operation, bypassing overridden instance methods.
// The element is in local 20 and the original arguments remain untouched.
fn w_set_op(b: u8[>..]&, rt: const RtPlan&, bi: i64, target: i64) {
    w_global_get(b, rt.g_arg_sp); w_local_tee(b, 11); w_local_get(b, 20); w_i64_store(b, 0);
    w_local_get(b, 11); w_i32_const(b, 8); w_i32_add(b); w_global_set(b, rt.g_arg_sp);
    w_i32_const(b, bi); w_local_get(b, target); w_local_get(b, 11); w_i32_const(b, 1); w_i64_const(b, JS_UNDEF);
    w_call(b, rt.fn_call_builtin); w_local_get(b, 11); w_global_set(b, rt.g_arg_sp);
}

fn w_is_op(b: u8[>..]&, bi: i64) {
    w_local_get(b, 0); w_i32_const(b, bi); w_i32_eq(b);
}

// A fresh Set has no observers. Copy the ordered backing store directly.
// Never consult the receiver's iterator, constructor, species or add method.
fn w_copy_set(b: u8[>..]&, rt: const RtPlan&) {
    w_global_get(b, rt.g_set_proto); w_call(b, rt.fn_new_obj); w_local_tee(b, 19); w_i32_wrap_i64(b); w_local_set(b, 10);
    w_local_get(b, 10); w_i32_const(b, OK_SET); w_i32_store(b, 0);
    w_local_get(b, 10); w_local_get(b, 9); w_i32_load(b, 24); w_i32_store(b, 24);
    w_local_get(b, 10); w_local_get(b, 9); w_i32_load(b, 36); w_i32_store(b, 36);
    w_local_get(b, 10); w_local_get(b, 9); w_i32_load(b, 28); w_i32_store(b, 28);
    w_local_get(b, 10); w_local_get(b, 9); w_i32_load(b, 28); w_i32_const(b, 24); w_i32_mul(b); w_call(b, rt.fn_alloc); w_i32_store(b, 32);
    w_local_get(b, 10); w_i32_load(b, 32); w_local_get(b, 9); w_i32_load(b, 32);
    w_local_get(b, 9); w_i32_load(b, 24); w_i32_const(b, 24); w_i32_mul(b); w_memory_copy(b);
}

fn emit_set_algebra(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&) {
    w_local_get(b, 0); w_i32_const(b, BI_SET_UNION); w_i32_sub(b);
    w_i32_const(b, BI_SET_DISJOINT - BI_SET_UNION); w_i32_le_u(b);
    w_if(b, WT_VOID);
    w_collection_brand(b, wm, rt, m, OK_SET);
    // GetSetRecord observes size, has, then keys even when size lets a
    // predicate exit immediately. 15=other, 16=has, 17=keys, 21=size.
    w_bi_arg(b, 0); w_local_set(b, 15);
    w_is_objlike_local(b, 15); w_i32_eqz(b);
    w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Expected set-like object"); w_end(b);
    w_local_get(b, 15); w_push_static_str(b, wm, rt, m, "size"); w_call(b, rt.fn_prop_get);
    w_call(b, rt.fn_to_num); w_f64_trunc(b); w_local_tee(b, 21); w_local_get(b, 21); w_f64_ne(b);
    w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Set size must be numeric"); w_end(b);
    w_local_get(b, 21); w_f64_const(b, 0.0); w_f64_lt(b);
    w_if(b, WT_VOID); w_i32_const(b, 3); w_push_static_str(b, wm, rt, m, "Negative set size"); w_call(b, rt.fn_throw_err); w_end(b);
    for i in 2 {
        w_local_get(b, 15);
        if i == 0 { w_push_static_str(b, wm, rt, m, "has"); } else { w_push_static_str(b, wm, rt, m, "keys"); }
        w_call(b, rt.fn_prop_get); w_local_set(b, 16 + i);
        w_has_tag_local(b, 16 + i, TAG_FN); w_i32_eqz(b);
        w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Expected callable set method"); w_end(b);
    }
    w_local_get(b, 9); w_i32_load(b, 36); w_f64_convert_i32_u(b); w_local_tee(b, 22); w_local_get(b, 21); w_f64_le(b); w_local_set(b, 6);
    w_is_op(b, BI_SET_SUBSET); w_local_get(b, 6); w_i32_eqz(b); w_i32_and(b);
    w_is_op(b, BI_SET_SUPERSET); w_local_get(b, 22); w_local_get(b, 21); w_f64_lt(b); w_i32_and(b); w_i32_or(b);
    w_if(b, WT_VOID); w_i64_const(b, JS_FALSE); w_return(b); w_end(b);
    w_i64_const(b, JS_TRUE); w_local_set(b, 19);
    w_bi_case(b, BI_SET_INTERSECTION);
        w_global_get(b, rt.g_set_proto); w_collection_new(b, rt, OK_SET);
        w_local_get(b, 1); w_i32_wrap_i64(b); w_local_set(b, 9);
    w_end(b);
    w_bi_case(b, BI_SET_DIFFERENCE); w_copy_set(b, rt); w_end(b);
    w_local_get(b, 6);
    w_is_op(b, BI_SET_UNION); w_is_op(b, BI_SET_SYMMETRIC); w_i32_or(b); w_is_op(b, BI_SET_SUPERSET); w_i32_or(b); w_i32_eqz(b); w_i32_and(b);
    w_if(b, WT_VOID);
        // Iterate the live receiver, except that difference walks its copy.
        w_bi_case(b, BI_SET_DIFFERENCE); w_local_get(b, 19); w_i32_wrap_i64(b); w_local_set(b, 9); w_end(b);
        w_i32_const(b, 0); w_local_set(b, 5);
        w_block(b, WT_VOID); w_loop(b, WT_VOID);
            w_local_get(b, 5); w_local_get(b, 9); w_i32_load(b, 24); w_i32_ge_u(b); w_br_if(b, 1);
            w_local_get(b, 9); w_i32_load(b, 32); w_local_get(b, 5); w_i32_const(b, 24); w_i32_mul(b); w_i32_add(b); w_local_set(b, 13);
            w_local_get(b, 5); w_i32_const(b, 1); w_i32_add(b); w_local_set(b, 5);
            w_local_get(b, 13); w_i32_load(b, 16); w_i32_eqz(b); w_br_if(b, 0);
            w_global_get(b, rt.g_arg_sp); w_local_tee(b, 11);
            w_local_get(b, 13); w_i64_load(b, 0); w_local_tee(b, 20); w_i64_store(b, 0);
            w_local_get(b, 11); w_i32_const(b, 8); w_i32_add(b); w_global_set(b, rt.g_arg_sp);
            w_local_get(b, 16); w_local_get(b, 15); w_local_get(b, 11); w_i32_const(b, 1); w_i64_const(b, JS_UNDEF);
            w_call(b, rt.fn_call); w_call(b, rt.fn_to_bool); w_local_set(b, 7);
            w_local_get(b, 11); w_global_set(b, rt.g_arg_sp);
            w_local_get(b, 7); w_is_op(b, BI_SET_SUBSET); w_i32_xor(b); w_i32_eqz(b); w_br_if(b, 0);
            w_bi_case(b, BI_SET_INTERSECTION); w_set_op(b, rt, BI_SET_ADD, 19); w_drop(b); w_br(b, 1); w_end(b);
            w_bi_case(b, BI_SET_DIFFERENCE); w_set_op(b, rt, BI_SET_DELETE, 19); w_drop(b); w_br(b, 1); w_end(b);
            w_i64_const(b, JS_FALSE); w_return(b);
        w_end(b); w_end(b);
        w_local_get(b, 19); w_return(b);
    w_end(b);
    // Iterate other.keys(). Its result need not itself be iterable.
    w_local_get(b, 17); w_call_no_args(b, rt, 15); w_local_set(b, 17);
    w_is_objlike_local(b, 17); w_i32_eqz(b);
    w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Expected keys iterator"); w_end(b);
    w_local_get(b, 17); w_push_static_str_atom(b, wm, rt, m, ATOM_NEXT); w_call(b, rt.fn_prop_get); w_local_set(b, 18);
    w_is_op(b, BI_SET_UNION); w_is_op(b, BI_SET_SYMMETRIC); w_i32_or(b);
    w_if(b, WT_VOID); w_copy_set(b, rt); w_end(b);
    w_block(b, WT_VOID); w_loop(b, WT_VOID);
        w_collection_step(b, wm, rt, m);
        w_bi_case(b, BI_SET_UNION); w_set_op(b, rt, BI_SET_ADD, 19); w_drop(b); w_br(b, 1); w_end(b);
        w_bi_case(b, BI_SET_DIFFERENCE); w_set_op(b, rt, BI_SET_DELETE, 19); w_drop(b); w_br(b, 1); w_end(b);
        w_set_op(b, rt, BI_SET_HAS, 1); w_i64_const(b, JS_TRUE); w_i64_eq(b); w_local_set(b, 7);
        w_bi_case(b, BI_SET_SYMMETRIC);
            w_local_get(b, 7);
            w_if(b, WT_VOID); w_set_op(b, rt, BI_SET_DELETE, 19); w_drop(b);
            w_else(b); w_set_op(b, rt, BI_SET_ADD, 19); w_drop(b); w_end(b);
            w_br(b, 1);
        w_end(b);
        w_local_get(b, 7); w_is_op(b, BI_SET_SUPERSET); w_i32_xor(b); w_i32_eqz(b); w_br_if(b, 0);
        w_bi_case(b, BI_SET_INTERSECTION); w_set_op(b, rt, BI_SET_ADD, 19); w_drop(b); w_br(b, 1); w_end(b);
        w_local_get(b, 17); w_push_static_str(b, wm, rt, m, "return"); w_call(b, rt.fn_prop_get); w_local_set(b, 20);
        w_has_method(b, wm, rt, m, 20);
        w_if(b, WT_VOID);
            w_local_get(b, 20); w_call_no_args(b, rt, 17); w_local_set(b, 20);
            w_is_objlike_local(b, 20); w_i32_eqz(b);
            w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Invalid iterator return result"); w_end(b);
        w_end(b);
        w_i64_const(b, JS_FALSE); w_return(b);
    w_end(b); w_end(b);
    w_local_get(b, 19); w_return(b);
    w_end(b);
}

// GroupBy consumes a single iterator and closes it on abrupt callback or
// ToPropertyKey completion. Map groups preserve identity and SameValueZero.
fn emit_group_by(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&) {
    w_is_op(b, BI_MAP_GROUP); w_is_op(b, BI_OBJ_GROUP); w_i32_or(b);
    w_if(b, WT_VOID);
        w_bi_arg(b, 0); w_local_set(b, 15);
        w_bi_arg(b, 1); w_local_set(b, 16);
        w_has_tag_local(b, 16, TAG_FN); w_i32_eqz(b);
        w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Expected callable grouping function"); w_end(b);
        w_bi_case(b, BI_MAP_GROUP);
            w_global_get(b, rt.g_map_proto); w_collection_new(b, rt, OK_MAP);
        w_else(b);
            w_i32_const(b, 0); w_call(b, rt.fn_new_obj); w_local_set(b, 19);
        w_end(b);
        w_get_collection_iterator(b, wm, rt, m);
        w_i32_const(b, 0); w_local_set(b, 5);
        w_block(b, WT_VOID); w_loop(b, WT_VOID);
            w_collection_step(b, wm, rt, m);
            w_block(b, WT_VOID); w_block(b, WT_I64); w_try_table_catch(b, WT_VOID, rt.tag_js_exn, 0);
                w_local_get(b, 11); w_local_get(b, 20); w_i64_store(b, 0);
                w_local_get(b, 11); w_local_get(b, 5); w_f64_convert_i32_u(b); w_call(b, rt.fn_box_f64); w_i64_store(b, 8);
                w_local_get(b, 11); w_i32_const(b, 16); w_i32_add(b); w_global_set(b, rt.g_arg_sp);
                w_local_get(b, 16); w_i64_const(b, JS_UNDEF); w_local_get(b, 11); w_i32_const(b, 2); w_i64_const(b, JS_UNDEF);
                w_call(b, rt.fn_call); w_local_set(b, 15);
                w_local_get(b, 11); w_global_set(b, rt.g_arg_sp);
                w_bi_case(b, BI_MAP_GROUP);
                    w_local_get(b, 15); w_i64_const(b, 1); w_i64_shl(b); w_i64_eqz(b);
                    w_if(b, WT_VOID); w_i64_const(b, 0); w_local_set(b, 15); w_end(b);
                w_else(b); w_property_key(b, rt, 15); w_end(b);
            w_end(b); w_br(b, 1); w_end(b);
            w_close_on_throw(b, wm, rt, m, 17);
            w_end(b);
            w_bi_case(b, BI_MAP_GROUP);
                w_local_get(b, 11); w_local_get(b, 15); w_i64_store(b, 0);
                w_local_get(b, 11); w_i32_const(b, 16); w_i32_add(b); w_global_set(b, rt.g_arg_sp);
                w_i32_const(b, BI_MAP_GET); w_local_get(b, 19); w_local_get(b, 11); w_i32_const(b, 1); w_i64_const(b, JS_UNDEF);
                w_call(b, rt.fn_call_builtin); w_local_tee(b, 1); w_i64_const(b, JS_UNDEF); w_i64_eq(b);
                w_if(b, WT_VOID);
                    w_local_get(b, 11); w_i32_const(b, 1); w_call(b, rt.fn_new_arr); w_local_tee(b, 1); w_i64_store(b, 8);
                    w_i32_const(b, BI_MAP_SET); w_local_get(b, 19); w_local_get(b, 11); w_i32_const(b, 2); w_i64_const(b, JS_UNDEF);
                    w_call(b, rt.fn_call_builtin); w_drop(b);
                w_end(b);
                w_local_get(b, 11); w_global_set(b, rt.g_arg_sp);
            w_else(b);
                w_local_get(b, 19); w_local_get(b, 15); w_call(b, rt.fn_prop_get); w_local_tee(b, 1);
                w_i64_const(b, JS_UNDEF); w_i64_eq(b);
                w_if(b, WT_VOID);
                    w_local_get(b, 19); w_i32_wrap_i64(b); w_local_get(b, 15);
                    w_i32_const(b, 1); w_call(b, rt.fn_new_arr); w_local_tee(b, 1);
                    w_i32_const(b, PDF_DEFAULT); w_call(b, rt.fn_prop_def_raw);
                w_end(b);
            w_end(b);
            w_local_get(b, 1); w_local_get(b, 20); w_call(b, rt.fn_arr_push); w_drop(b);
            w_local_get(b, 5); w_i32_const(b, 1); w_i32_add(b); w_local_set(b, 5); w_br(b, 0);
        w_end(b); w_end(b);
        w_local_get(b, 19); w_return(b);
    w_end(b);
}
