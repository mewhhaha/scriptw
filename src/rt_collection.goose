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
        w_constructor_proto(b, wm, rt, m, 4, 15, proto);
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

// Before a loop: intrinsic iterators can then do without result objects.
fn w_collection_guard(b: u8[>..]&, rt: const RtPlan&) {
    w_local_get(b, 18); w_local_get(b, 17); w_call(b, rt.fn_iter_guard); w_local_set(b, 12);
}

// Exit the enclosing loop on done, otherwise put the value in local 20.
// The guard is in local 12, if there is one.
fn w_collection_step(b: u8[>..]&, rt: const RtPlan&, guarded: bool) {
    w_local_get(b, 18); w_local_get(b, 17);
    if guarded { w_local_get(b, 12); } else { w_i32_const(b, 0); }
    w_call(b, rt.fn_iter_step); w_local_tee(b, 20);
    w_i64_const(b, JS_HOLE); w_i64_eq(b); w_br_if(b, 1);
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
        // 6 is the method if it is the intrinsic one. Nothing can be observed
        // while that takes an item, or a pair from a dense array.
        w_i32_const(b, 0); w_local_set(b, 6);
        w_block(b, WT_VOID);
            w_plain_callee(b, rt, 16, 5);
            w_local_get(b, 5); w_i32_load(b, 36); w_local_tee(b, 7);
            w_i32_const(b, BI_MAP_SET); w_i32_const(b, BI_SET_ADD); w_local_get(b, 8); w_i32_const(b, 2); w_i32_eq(b); w_select(b);
            w_i32_ne(b); w_br_if(b, 0);
            w_local_get(b, 9); w_i32_load(b, 0); w_i32_const(b, OK_MAP); w_i32_sub(b); w_i32_const(b, OK_SET - OK_MAP); w_i32_gt_u(b); w_br_if(b, 0);
            w_local_get(b, 7); w_local_set(b, 6);
        w_end(b);
        w_get_collection_iterator(b, wm, rt, m);
        w_collection_guard(b, rt);
        w_block(b, WT_VOID); w_loop(b, WT_VOID);
            w_collection_step(b, rt, true);
            w_block(b, WT_VOID);
                w_local_get(b, 6); w_i32_eqz(b); w_br_if(b, 0);
                w_local_get(b, 8); w_i32_const(b, 2); w_i32_eq(b);
                w_if(b, WT_VOID);
                    w_has_tag_local(b, 20, TAG_ARR); w_i32_eqz(b); w_br_if(b, 1);
                    w_local_get(b, 20); w_i32_wrap_i64(b); w_local_tee(b, 7); w_i32_load(b, 0); w_i32_const(b, OK_ARR); w_i32_ne(b); w_br_if(b, 1);
                    w_local_get(b, 7); w_i32_load(b, 24); w_i32_const(b, 2); w_i32_lt_u(b); w_br_if(b, 1);
                    w_local_get(b, 7); w_i32_load(b, 32); w_local_tee(b, 7); w_i64_load(b, 0); w_i64_const(b, JS_HOLE); w_i64_eq(b);
                    w_local_get(b, 7); w_i64_load(b, 8); w_local_tee(b, 15); w_i64_const(b, JS_HOLE); w_i64_eq(b); w_i32_or(b); w_br_if(b, 1);
                    w_local_get(b, 7); w_i64_load(b, 0); w_local_set(b, 20);
                w_end(b);
                w_local_get(b, 6); w_local_get(b, 9); w_local_get(b, 20); w_local_get(b, 15); w_call(b, rt.fn_collection_call); w_drop(b); w_br(b, 1);
            w_end(b);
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

// SameValueZero keys need stable hashes across distinct allocations of
// the same string or BigInt. Object and symbol identities are stable in
// the non-moving heap. Normalize both zero signs and all NaN payloads.
fn w_hash_word(b: u8[>..]&) {
    w_i32_xor(b); w_i32_const(b, 16777619); w_i32_mul(b); w_local_tee(b, 3);
    w_local_get(b, 3); w_i32_const(b, 15); w_i32_shr_u(b); w_i32_xor(b); w_local_set(b, 3);
}

fn emit_collection_hash(wm: WasmModule&, rt: const RtPlan&) {
    var b: u8[>..] = [];
    w_has_tag_local(b, 0, TAG_STR); w_has_tag_local(b, 0, TAG_BIG); w_i32_or(b);
    w_if(b, WT_VOID);
        // Four bytes at a time. source_hash in lower.goose is the same.
        w_local_get(b, 0); w_i32_wrap_i64(b); w_local_tee(b, 1); w_i32_load(b, 0); w_local_tee(b, 2);
        w_i32_const(b, -2128831035); w_i32_xor(b); w_local_set(b, 3);
        w_block(b, WT_VOID); w_loop(b, WT_VOID);
            w_local_get(b, 2); w_i32_const(b, 4); w_i32_lt_u(b); w_br_if(b, 1);
            w_local_get(b, 3); w_local_get(b, 1); w_i32_load(b, 8); w_hash_word(b);
            big_step(b, 1, 4); big_step(b, 2, -4); w_br(b, 0);
        w_end(b); w_end(b);
        w_local_get(b, 2);
        w_if(b, WT_VOID);
            // The header makes the four bytes before the end readable.
            w_local_get(b, 3);
            w_local_get(b, 1); w_local_get(b, 2); w_i32_add(b); w_i32_load(b, 4);
            w_i32_const(b, 4); w_local_get(b, 2); w_i32_sub(b); w_i32_const(b, 3); w_i32_shl(b); w_i32_shr_u(b);
            w_hash_word(b);
        w_end(b);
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

// Entries are in insertion order: key +0, value +8, state +16, link +20.
// The state is the hash with its lowest bit set, or zero once the entry is
// deleted. Links are one-based and keep outstanding probe chains together.
// Buckets at +44 are disposable after growth, clear or GC compaction. Up to
// seven entries do without them.
const COLLECTION_SMALL: i64 = 8;

// Equal numbers have equal bits once zero and NaN have only one form.
fn w_collection_key(b: u8[>..]&, key: i64) {
    w_is_num_local(b, key);
    w_if(b, WT_VOID);
        w_local_get(b, key); w_f64_reinterpret_i64(b); w_f64_const(b, 0.0); w_f64_eq(b);
        w_if(b, WT_VOID); w_i64_const(b, 0); w_local_set(b, key); w_end(b);
        for i in 2 { w_local_get(b, key); w_f64_reinterpret_i64(b); }
        w_f64_ne(b); w_if(b, WT_VOID); w_i64_const(b, CANON_NAN); w_local_set(b, key); w_end(b);
    w_end(b);
}

fn w_collection_hash(b: u8[>..]&, rt: const RtPlan&, key: i64) {
    w_local_get(b, key); w_call(b, rt.fn_collection_hash); w_i32_const(b, 1); w_i32_or(b);
}

// Return the entry at local 3 if it holds the key in local 1. Locals 7 and 8.
fn w_collection_match(b: u8[>..]&, rt: const RtPlan&) {
    w_local_get(b, 3); w_i64_load(b, 0); w_local_tee(b, 8); w_local_get(b, 1); w_i64_eq(b);
    w_if(b, WT_VOID); w_local_get(b, 3); w_return(b); w_end(b);
    w_local_get(b, 7);
    w_if(b, WT_VOID);
        w_local_get(b, 8); w_local_get(b, 1); w_i64_xor(b); w_i64_const(b, TAG_MASK); w_i64_and(b); w_i64_eqz(b);
        w_if(b, WT_VOID);
            w_local_get(b, 8); w_local_get(b, 1); w_call(b, rt.fn_seq);
            w_if(b, WT_VOID); w_local_get(b, 3); w_return(b); w_end(b);
        w_end(b);
    w_end(b);
}

fn w_collection_entry(b: u8[>..]&, store: i64, index: i64) {
    w_local_get(b, store); w_local_get(b, index); w_i32_const(b, 24); w_i32_mul(b); w_i32_add(b);
}

// Put entry `entry` (one-based index in `index`) at the head of its bucket.
fn w_collection_link(b: u8[>..]&, ptr: i64, entry: i64, index: i64, bucket: i64) {
    w_local_get(b, ptr); w_i32_load(b, 44);
    w_local_get(b, entry); w_i32_load(b, 16); w_i32_const(b, 1); w_i32_shr_u(b);
    w_local_get(b, ptr); w_i32_load(b, 28); w_i32_const(b, 1); w_i32_sub(b); w_i32_and(b);
    w_i32_const(b, 2); w_i32_shl(b); w_i32_add(b); w_local_set(b, bucket);
    w_local_get(b, entry); w_local_get(b, bucket); w_i32_load(b, 0); w_i32_store(b, 20);
    w_local_get(b, bucket); w_local_get(b, index); w_i32_store(b, 0);
}

fn emit_collections(wm: WasmModule&, rt: RtPlan&, m: Model&) {
    // (collection, key) -> entry or 0. Locals 2 length, 3 entry, 4 index or
    // end, 5 hash, 6 bucket, 7 compare contents, 8 key of the entry.
    var b: u8[>..] = [];
    w_collection_key(b, 1);
    w_has_tag_local(b, 1, TAG_STR); w_has_tag_local(b, 1, TAG_BIG); w_i32_or(b); w_local_set(b, 7);
    w_local_get(b, 0); w_i32_load(b, 32); w_local_set(b, 3);
    w_local_get(b, 0); w_i32_load(b, 24); w_local_tee(b, 2); w_i32_const(b, COLLECTION_SMALL); w_i32_lt_u(b);
    w_if(b, WT_VOID);
        w_collection_entry(b, 3, 2); w_local_set(b, 4);
        w_loop(b, WT_VOID);
            w_local_get(b, 3); w_local_get(b, 4); w_i32_ge_u(b);
            w_if(b, WT_VOID); w_i32_const(b, 0); w_return(b); w_end(b);
            w_local_get(b, 3); w_i32_load(b, 16);
            w_if(b, WT_VOID); w_collection_match(b, rt); w_end(b);
            big_step(b, 3, 24); w_br(b, 0);
        w_end(b);
        w_unreachable(b);
    w_end(b);
    w_local_get(b, 0); w_i32_load(b, 44); w_i32_eqz(b);
    w_if(b, WT_VOID);
        w_local_get(b, 0); w_local_get(b, 0); w_i32_load(b, 28); w_i32_const(b, 2); w_i32_shl(b); w_call(b, rt.fn_alloc); w_i32_store(b, 44);
        w_i32_const(b, 0); w_local_set(b, 4);
        w_loop(b, WT_VOID);
            big_step(b, 4, 1);
            w_local_get(b, 3); w_i32_load(b, 16);
            w_if(b, WT_VOID); w_collection_link(b, 0, 3, 4, 6); w_end(b);
            big_step(b, 3, 24);
            w_local_get(b, 4); w_local_get(b, 2); w_i32_lt_u(b); w_br_if(b, 0);
        w_end(b);
    w_end(b);
    w_collection_hash(b, rt, 1); w_local_set(b, 5);
    w_local_get(b, 0); w_i32_load(b, 44);
    w_local_get(b, 5); w_i32_const(b, 1); w_i32_shr_u(b);
    w_local_get(b, 0); w_i32_load(b, 28); w_i32_const(b, 1); w_i32_sub(b); w_i32_and(b);
    w_i32_const(b, 2); w_i32_shl(b); w_i32_add(b); w_i32_load(b, 0); w_local_set(b, 4);
    w_local_get(b, 0); w_i32_load(b, 32); w_i32_const(b, 24); w_i32_sub(b); w_local_set(b, 6);
    w_block(b, WT_VOID); w_loop(b, WT_VOID);
        w_local_get(b, 4); w_i32_eqz(b); w_br_if(b, 1);
        w_collection_entry(b, 6, 4); w_local_tee(b, 3); w_i32_load(b, 16); w_local_get(b, 5); w_i32_eq(b);
        w_if(b, WT_VOID); w_collection_match(b, rt); w_end(b);
        w_local_get(b, 3); w_i32_load(b, 20); w_local_set(b, 4); w_br(b, 0);
    w_end(b); w_end(b);
    w_i32_const(b, 0);
    wm_set_func_body(wm, rt.fn_collection_find, 6, 1, 0, b[..]);

    // (collection, key, value): add a key that is not there yet. When the
    // store is full the live entries move to a new one, so a collection that
    // keeps adding and deleting stays as large as it needs to be. The old
    // store remains for cursors into it and points to the new one.
    // Locals 3 length, 4 entry, 5 capacity, 6 new store, 7 target, 8 end.
    b.clear();
    w_collection_key(b, 1);
    w_local_get(b, 0); w_i32_load(b, 24); w_local_tee(b, 3); w_local_get(b, 0); w_i32_load(b, 28); w_local_tee(b, 5); w_i32_eq(b);
    w_if(b, WT_VOID);
        w_local_get(b, 5);
        w_local_get(b, 0); w_i32_load(b, 36); w_i32_const(b, 1); w_i32_shl(b); w_local_get(b, 5); w_i32_gt_u(b);
        w_i32_shl(b); w_local_set(b, 5);
        w_local_get(b, 5); w_i32_const(b, 24); w_i32_mul(b); w_call(b, rt.fn_alloc); w_local_tee(b, 6); w_local_set(b, 7);
        w_local_get(b, 0); w_i32_load(b, 32); w_local_set(b, 4);
        w_collection_entry(b, 4, 3); w_local_set(b, 8);
        w_local_get(b, 0); w_i32_load(b, 36); w_local_get(b, 3); w_i32_eq(b);
        w_if(b, WT_VOID);
            w_local_get(b, 6); w_local_get(b, 4); w_local_get(b, 8); w_local_get(b, 4); w_i32_sub(b); w_memory_copy(b);
        w_else(b);
            w_loop(b, WT_VOID);
                w_local_get(b, 4); w_i32_load(b, 16);
                w_if(b, WT_VOID);
                    for k in 3 { w_local_get(b, 7); w_local_get(b, 4); w_i64_load(b, k * 8); w_i64_store(b, k * 8); }
                    big_step(b, 7, 24);
                w_end(b);
                big_step(b, 4, 24); w_local_get(b, 4); w_local_get(b, 8); w_i32_lt_u(b); w_br_if(b, 0);
            w_end(b);
        w_end(b);
        w_local_get(b, 0); w_i32_load(b, 0); w_local_tee(b, 4); w_i32_const(b, OK_WEAK_MAP); w_i32_eq(b);
        w_local_get(b, 4); w_i32_const(b, OK_WEAK_SET); w_i32_eq(b); w_i32_or(b);
        w_if(b, WT_VOID); w_gc_kind(b, 6, GC_WEAK_TABLE);
        w_else(b); w_local_get(b, 0); w_i32_load(b, 32); w_local_get(b, 6); w_i32_store(b, 0); w_end(b);
        w_local_get(b, 0); w_local_get(b, 6); w_i32_store(b, 32);
        w_local_get(b, 0); w_local_get(b, 5); w_i32_store(b, 28);
        w_local_get(b, 0); w_i32_const(b, 0); w_i32_store(b, 44);
        w_local_get(b, 0); w_i32_load(b, 36); w_local_set(b, 3);
    w_end(b);
    w_local_get(b, 0); w_i32_load(b, 32); w_local_set(b, 4); w_collection_entry(b, 4, 3); w_local_tee(b, 4);
    w_local_get(b, 1); w_i64_store(b, 0);
    w_local_get(b, 4); w_local_get(b, 2); w_i64_store(b, 8);
    w_local_get(b, 4); w_collection_hash(b, rt, 1); w_i32_store(b, 16);
    big_step(b, 3, 1);
    w_local_get(b, 0); w_local_get(b, 3); w_i32_store(b, 24);
    w_local_get(b, 0); w_local_get(b, 0); w_i32_load(b, 36); w_i32_const(b, 1); w_i32_add(b); w_i32_store(b, 36);
    w_local_get(b, 0); w_i32_load(b, 44);
    w_if(b, WT_VOID); w_collection_link(b, 0, 4, 3, 5); w_end(b);
    wm_set_func_body(wm, rt.fn_collection_insert, 6, 0, 0, b[..]);

    // (method, collection, key, value) -> result. The method is one of get,
    // set, has and delete of Map, or add, has and delete of Set.
    b.clear();
    // 4 entry
    w_local_get(b, 0); w_i32_const(b, BI_SET_ADD); w_i32_ge_u(b);
    w_if(b, WT_VOID);
        w_collection_key(b, 2); w_local_get(b, 2); w_local_set(b, 3);
        w_local_get(b, 0); w_i32_const(b, BI_SET_ADD - BI_MAP_SET); w_i32_sub(b); w_local_set(b, 0);
    w_end(b);
    w_local_get(b, 1); w_local_get(b, 2); w_call(b, rt.fn_collection_find); w_local_set(b, 4);
    w_bi_case(b, BI_MAP_GET);
        w_local_get(b, 4); w_if(b, WT_I64); w_local_get(b, 4); w_i64_load(b, 8); w_else(b); w_i64_const(b, JS_UNDEF); w_end(b); w_return(b);
    w_end(b);
    w_bi_case(b, BI_MAP_SET);
        w_local_get(b, 4);
        w_if(b, WT_VOID); w_local_get(b, 4); w_local_get(b, 3); w_i64_store(b, 8);
        w_else(b); w_local_get(b, 1); w_local_get(b, 2); w_local_get(b, 3); w_call(b, rt.fn_collection_insert); w_end(b);
        w_local_get(b, 1); w_i64_extend_i32_u(b); w_i64_const(b, TAG_OBJ); w_i64_or(b); w_return(b);
    w_end(b);
    w_local_get(b, 4); w_i32_eqz(b); w_if(b, WT_VOID); w_i64_const(b, JS_FALSE); w_return(b); w_end(b);
    w_bi_case(b, BI_MAP_DELETE); w_collection_delete(b, 1, 4); w_end(b);
    w_i64_const(b, JS_TRUE);
    wm_set_func_body(wm, rt.fn_collection_call, 1, 0, 0, b[..]);

    // (iterator) -> next entry or 0. +24 index, +32 collection, +36 store.
    // Locals 1 collection, 2 index, 3 store, 4 entry, 5 live entries.
    b.clear();
    w_local_get(b, 0); w_i32_load(b, 32); w_local_tee(b, 1); w_i32_eqz(b);
    w_if(b, WT_VOID); w_i32_const(b, 0); w_return(b); w_end(b);
    w_local_get(b, 0); w_i32_load(b, 24); w_local_set(b, 2);
    w_local_get(b, 0); w_i32_load(b, 36); w_local_set(b, 3);
    w_block(b, WT_VOID); w_loop(b, WT_VOID);
        w_local_get(b, 3); w_local_get(b, 1); w_i32_load(b, 32); w_i32_eq(b); w_br_if(b, 1);
        // Only entries that were live moved to the next store.
        w_i32_const(b, 0); w_local_set(b, 5); w_local_get(b, 3); w_local_set(b, 4);
        w_block(b, WT_VOID); w_loop(b, WT_VOID);
            w_local_get(b, 2); w_i32_eqz(b); w_br_if(b, 1);
            w_local_get(b, 5); w_local_get(b, 4); w_i32_load(b, 16); w_i32_const(b, 0); w_i32_ne(b); w_i32_add(b); w_local_set(b, 5);
            big_step(b, 4, 24); big_step(b, 2, -1); w_br(b, 0);
        w_end(b); w_end(b);
        w_local_get(b, 5); w_local_set(b, 2);
        w_local_get(b, 3); w_i32_load(b, 0); w_local_set(b, 3); w_br(b, 0);
    w_end(b); w_end(b);
    w_local_get(b, 0); w_local_get(b, 3); w_i32_store(b, 36);
    w_collection_entry(b, 3, 2); w_local_set(b, 4);
    w_block(b, WT_VOID); w_loop(b, WT_VOID);
        w_local_get(b, 2); w_local_get(b, 1); w_i32_load(b, 24); w_i32_ge_u(b); w_br_if(b, 1);
        big_step(b, 2, 1);
        w_local_get(b, 4); w_i32_load(b, 16);
        w_if(b, WT_VOID); w_local_get(b, 0); w_local_get(b, 2); w_i32_store(b, 24); w_local_get(b, 4); w_return(b); w_end(b);
        big_step(b, 4, 24); w_br(b, 0);
    w_end(b); w_end(b);
    w_local_get(b, 0); w_i32_const(b, 0); w_i32_store(b, 32);
    w_local_get(b, 0); w_i32_const(b, 0); w_i32_store(b, 36);
    w_i32_const(b, 0);
    wm_set_func_body(wm, rt.fn_collection_seek, 5, 0, 0, b[..]);
}

fn emit_no_collections(wm: WasmModule&, rt: const RtPlan&) {
    var dead: u8[>..] = [];
    w_unreachable(dead);
    for id in rt.fn_collection_find .. rt.fn_collection_seek + 1 { wm_set_func_body(wm, id, 0, 0, 0, dead[..]); }
}

fn w_collection_delete(b: u8[>..]&, ptr: i64, entry: i64) {
    w_local_get(b, entry); w_i64_const(b, 0); w_i64_store(b, 0);
    w_local_get(b, entry); w_i64_const(b, 0); w_i64_store(b, 8);
    w_local_get(b, entry); w_i32_const(b, 0); w_i32_store(b, 16);
    w_local_get(b, ptr); w_local_get(b, ptr); w_i32_load(b, 36); w_i32_const(b, 1); w_i32_sub(b); w_i32_store(b, 36);
}

// A new iterator over the collection at `ptr`, of the kind in its method id.
fn w_collection_cursor(b: u8[>..]&, rt: const RtPlan&, ptr: i64, cursor: i64) {
    w_local_get(b, cursor); w_local_get(b, ptr); w_i32_store(b, 32);
    w_local_get(b, cursor); w_local_get(b, ptr); w_i32_load(b, 32); w_i32_store(b, 36);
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
        // The callback can change the collection, so it needs a real cursor.
        w_i32_const(b, 0); w_call(b, rt.fn_new_obj); w_i32_wrap_i64(b); w_local_set(b, 5);
        w_collection_cursor(b, rt, 9, 5);
        w_block(b, WT_VOID); w_loop(b, WT_VOID);
            w_local_get(b, 5); w_call(b, rt.fn_collection_seek); w_local_tee(b, 13); w_i32_eqz(b); w_br_if(b, 1);
            w_global_get(b, rt.g_arg_sp); w_local_tee(b, 11);
            w_local_get(b, 13); w_i64_load(b, 8); w_i64_store(b, 0);
            w_local_get(b, 11); w_local_get(b, 13); w_i64_load(b, 0); w_i64_store(b, 8);
            w_local_get(b, 11); w_local_get(b, 1); w_i64_store(b, 16);
            w_local_get(b, 11); w_i32_const(b, 24); w_i32_add(b); w_global_set(b, rt.g_arg_sp);
            w_local_get(b, 15); w_local_get(b, 16); w_local_get(b, 11); w_i32_const(b, 3); w_i64_const(b, JS_UNDEF);
            w_call(b, rt.fn_call); w_drop(b);
            w_local_get(b, 11); w_global_set(b, rt.g_arg_sp);
            w_br(b, 0);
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
    w_collection_key(b, 15);
    w_local_get(b, 6); w_i32_const(b, OK_SET); w_i32_eq(b);
    w_local_get(b, 6); w_i32_const(b, OK_WEAK_SET); w_i32_eq(b); w_i32_or(b);
    w_if(b, WT_VOID); w_local_get(b, 15); w_local_set(b, 16); w_end(b);
    w_local_get(b, 9); w_local_get(b, 15); w_call(b, rt.fn_collection_find); w_local_set(b, 13);
    w_bi_case(b, BI_MAP_HAS);
        w_local_get(b, 13); w_if(b, WT_I64); w_i64_const(b, JS_TRUE); w_else(b); w_i64_const(b, JS_FALSE); w_end(b); w_return(b);
    w_end(b);
    w_bi_case(b, BI_MAP_DELETE);
        w_local_get(b, 13); w_i32_eqz(b);
        w_if(b, WT_VOID); w_i64_const(b, JS_FALSE); w_return(b); w_end(b);
        w_collection_delete(b, 9, 13);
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
        w_local_get(b, 9); w_local_get(b, 15); w_call(b, rt.fn_collection_find); w_local_set(b, 13);
    w_end(b);
    w_local_get(b, 13); w_i32_eqz(b);
    w_if(b, WT_VOID);
        w_local_get(b, 9); w_local_get(b, 15); w_local_get(b, 16); w_call(b, rt.fn_collection_insert);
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
        w_i32_const(b, 0); w_call(b, rt.fn_new_obj); w_i32_wrap_i64(b); w_local_set(b, 5);
        w_collection_cursor(b, rt, 9, 5);
        w_block(b, WT_VOID); w_loop(b, WT_VOID);
            w_local_get(b, 5); w_call(b, rt.fn_collection_seek); w_local_tee(b, 13); w_i32_eqz(b); w_br_if(b, 1);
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
    w_collection_guard(b, rt);
    w_is_op(b, BI_SET_UNION); w_is_op(b, BI_SET_SYMMETRIC); w_i32_or(b);
    w_if(b, WT_VOID); w_copy_set(b, rt); w_end(b);
    w_block(b, WT_VOID); w_loop(b, WT_VOID);
        w_collection_step(b, rt, true);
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
        w_collection_guard(b, rt);
        w_i32_const(b, 0); w_local_set(b, 5);
        w_block(b, WT_VOID); w_loop(b, WT_VOID);
            w_collection_step(b, rt, true);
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
