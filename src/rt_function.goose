// Function objects, and own properties made on first use.
import std;
import wasm_enc;
import ast;
import rt_layout;
import rt_core;

// Most functions are only ever called. A new function therefore holds just
// its header: how to enter its code @23 (see invoke.goose), the table slot @24, environment @28, arity @32, builtin id
// @36, name @48 and realm @52. Builtins add their source name @56.
// OF_LAZY_FN marks a function whose length, name and prototype have not
// been made. Its property count is zero and the capacity field holds one
// of these kinds. The first lookup that can see such a property makes them
// all, in the order in which they would have been defined.
const LAZY_LENGTH: i64 = 1;
const LAZY_NAMED: i64 = 2;
const LAZY_ORDINARY: i64 = 3;
const LAZY_SLOPPY: i64 = 4;
const LAZY_GENERATOR: i64 = 5;
const LAZY_ASYNC_GENERATOR: i64 = 6;
const FN_NAME: i64 = 48;
// A bound function keeps its target at 28, the bound receiver at 40 and its
// arguments at 48, so the name of its target takes the table slot.
const BOUND_NAME: i64 = 24;

// Return 0 from the caller when a lazy function cannot own the key.
fn w_lazy_function_find(b: u8[>..]&, rt: const RtPlan&, obj: i64, key: i64) {
    w_local_get(b, obj); w_i32_load(b, 20); w_i32_const(b, OF_LAZY_FN); w_i32_and(b);
    w_if(b, WT_VOID);
        w_local_get(b, obj); w_local_get(b, key); w_call(b, rt.fn_lazy_own); w_i32_eqz(b);
        w_if(b, WT_VOID); w_i32_const(b, 0); w_return(b); w_end(b);
    w_end(b);
}

// Use this before reading or changing the table of a possible function.
fn w_expand_function(b: u8[>..]&, rt: const RtPlan&, obj: i64) {
    w_local_get(b, obj); w_i32_load(b, 20); w_i32_const(b, OF_LAZY_FN); w_i32_and(b);
    w_if(b, WT_VOID); w_local_get(b, obj); w_call(b, rt.fn_expand_function); w_end(b);
}

// Push an intrinsic of the realm in which the function was created.
fn w_function_realm(b: u8[>..]&, rt: const RtPlan&, realm: i64, intrinsic: i64) {
    w_local_get(b, realm); w_global_get(b, rt.g_realm); w_i32_eq(b);
    w_if(b, WT_I32); w_global_get(b, intrinsic);
    w_else(b); w_local_get(b, realm); w_i32_load(b, (intrinsic - rt.g_global_obj) * 4);
    w_end(b);
}

// Write one own data property. The caller pushes the value.
fn w_function_entry(b: u8[>..]&, table: i64, value: i64, slot: i64, key: i64, flags: i64) {
    w_local_set(b, value);
    let at = slot * PROP_ENTRY_SIZE;
    w_local_get(b, table); w_i64_const(b, TAG_STR | key); w_i64_store(b, at);
    w_local_get(b, table); w_local_get(b, value); w_i64_store(b, at + 8);
    w_local_get(b, table); w_i64_const(b, flags); w_i64_store(b, at + PROP_FLAGS);
}

fn emit_lazy_functions(wm: WasmModule&, rt: RtPlan&, m: Model&) {
    var b: u8[>..] = [];
    let length = rt_static_str_atom(wm, rt, m, ATOM_LENGTH);
    let name = rt_static_str_atom(wm, rt, m, ATOM_NAME);
    let prototype = rt_static_str_atom(wm, rt, m, ATOM_PROTOTYPE);
    let arguments = rt_static_str_atom(wm, rt, m, ATOM_ARGUMENTS);
    let caller = rt_static_str(wm, rt, m, "caller");

    // 0 function, 1 kind, 2 table, 3 realm, 4 prototype, 5 value
    w_local_get(b, 0); w_i32_load(b, 16); w_local_set(b, 1);
    w_local_get(b, 0); w_i32_load(b, 52); w_local_set(b, 3);
    w_local_get(b, 0); w_local_get(b, 0); w_i32_load(b, 20); w_i32_const(b, ~OF_LAZY_FN); w_i32_and(b); w_i32_store(b, 20);
    // Capacities stay powers of two for later growth.
    w_local_get(b, 0);
    w_i32_const(b, 8);
    w_i32_const(b, 4); w_i32_const(b, 2); w_local_get(b, 1); w_i32_const(b, LAZY_ORDINARY); w_i32_ge_u(b); w_select(b);
    w_local_get(b, 1); w_i32_const(b, LAZY_SLOPPY); w_i32_eq(b); w_select(b);
    w_local_tee(b, 2); w_i32_store(b, 16);
    w_local_get(b, 2); w_i32_const(b, PROP_ENTRY_SIZE); w_i32_mul(b); w_call(b, rt.fn_alloc); w_local_set(b, 2);
    w_local_get(b, 0); w_i32_load(b, 32); w_f64_convert_i32_u(b); w_i64_reinterpret_f64(b);
    w_function_entry(b, 2, 5, 0, length, PDF_CONFIG);
    w_local_get(b, 1); w_i32_const(b, LAZY_NAMED); w_i32_ge_u(b);
    w_if(b, WT_VOID);
        w_local_get(b, 0); w_i32_load(b, 20); w_i32_const(b, OF_BOUND); w_i32_and(b);
        w_if(b, WT_I64);
            w_push_static_str(b, wm, rt, m, "bound ");
            w_local_get(b, 0); w_i32_load(b, BOUND_NAME); w_i64_extend_i32_u(b); w_i64_const(b, TAG_STR); w_i64_or(b);
            w_call(b, rt.fn_str_concat);
        w_else(b);
            w_local_get(b, 0); w_i32_load(b, FN_NAME); w_i64_extend_i32_u(b); w_i64_const(b, TAG_STR); w_i64_or(b);
        w_end(b);
        w_function_entry(b, 2, 5, 1, name, PDF_CONFIG);
    w_end(b);
    w_local_get(b, 0); w_local_get(b, 2); w_i32_store(b, 8);
    w_local_get(b, 0);
    w_i32_const(b, 1); w_i32_const(b, 2); w_local_get(b, 1); w_i32_const(b, LAZY_LENGTH); w_i32_eq(b); w_select(b);
    w_i32_store(b, 12);
    w_local_get(b, 1); w_i32_const(b, LAZY_ORDINARY); w_i32_lt_u(b); w_br_if(b, 0);

    w_block(b, WT_I32);
        if rt.g_gen_proto >= 0 {
            w_local_get(b, 1); w_i32_const(b, LAZY_GENERATOR); w_i32_ge_u(b);
            w_if(b, WT_VOID);
                w_local_get(b, 1); w_i32_const(b, LAZY_GENERATOR); w_i32_eq(b);
                w_if(b, WT_I32); w_function_realm(b, rt, 3, rt.g_gen_proto);
                w_else(b); w_function_realm(b, rt, 3, rt.g_async_gen_proto); w_end(b);
                w_call(b, rt.fn_new_obj); w_i32_wrap_i64(b); w_br(b, 1);
            w_end(b);
        }
        w_function_realm(b, rt, 3, rt.g_obj_proto); w_call(b, rt.fn_new_obj); w_i32_wrap_i64(b); w_local_tee(b, 4);
        w_push_static_str_atom(b, wm, rt, m, ATOM_CONSTRUCTOR);
        w_local_get(b, 0); w_i64_extend_i32_u(b); w_i64_const(b, TAG_FN); w_i64_or(b);
        w_i32_const(b, PDF_WRITABLE | PDF_CONFIG); w_call(b, rt.fn_prop_def_raw);
        w_local_get(b, 4);
    w_end(b); w_local_set(b, 4);
    // Legacy stack inspection changes between calls. A data property must
    // be configurable while it follows a frame.
    w_local_get(b, 1); w_i32_const(b, LAZY_SLOPPY); w_i32_eq(b);
    w_if(b, WT_VOID);
        w_i64_const(b, JS_NULL); w_function_entry(b, 2, 5, 2, arguments, PDF_CONFIG | PDF_ARGUMENTS);
        w_i64_const(b, JS_NULL); w_function_entry(b, 2, 5, 3, caller, PDF_CONFIG | PDF_CALLER);
        w_local_get(b, 2); w_i32_const(b, 2 * PROP_ENTRY_SIZE); w_i32_add(b); w_local_set(b, 2);
        w_local_get(b, 0); w_i32_const(b, 4); w_i32_store(b, 12);
    w_end(b);
    w_local_get(b, 4); w_i64_extend_i32_u(b); w_i64_const(b, TAG_OBJ); w_i64_or(b);
    w_function_entry(b, 2, 5, 2, prototype, PDF_WRITABLE);
    w_local_get(b, 0); w_local_get(b, 0); w_i32_load(b, 12); w_i32_const(b, 1); w_i32_add(b); w_i32_store(b, 12);
    wm_set_func_body(wm, rt.fn_expand_function, 4, 1, 0, b[..]);

    // (function, key) -> 0 when the key is absent, or 1 after making the
    // properties. Calls look up names such as "call" on every function.
    b.clear();
    w_local_get(b, 1); w_i32_wrap_i64(b); w_i32_const(b, rt.data_end); w_i32_lt_u(b);
    for key in [length, name, prototype, arguments, caller] {
        w_local_get(b, 1); w_i64_const(b, TAG_STR | key); w_i64_ne(b); w_i32_and(b);
    }
    w_if(b, WT_VOID); w_i32_const(b, 0); w_return(b); w_end(b);
    w_local_get(b, 0); w_call(b, rt.fn_expand_function); w_i32_const(b, 1);
    wm_set_func_body(wm, rt.fn_lazy_own, 0, 0, 0, b[..]);
}

// (table index, environment, arity, builtin id) -> function. Negative ids
// request generators (-1), async generators (-2), async functions (-3),
// and -5 a sloppy ordinary function.
fn emit_rt_new_fn(wm: WasmModule&, rt: RtPlan&, m: Model&) {
    var b: u8[>..] = [];
    // 4 function, 5 kind, 6 flags
    w_i32_const(b, 64); w_i32_const(b, 56); w_local_get(b, 3); w_i32_const(b, 0); w_i32_gt_s(b); w_select(b);
    w_call(b, rt.fn_alloc); w_local_set(b, 4);
    w_local_get(b, 4); w_i32_const(b, OK_FN); w_i32_store(b, 0);
    w_local_get(b, 4); w_local_get(b, 0); w_i32_const(b, 8); w_i32_shr_u(b); w_i32_store(b, 24);
    w_local_get(b, 4); w_local_get(b, 1); w_i32_store(b, 28);
    w_local_get(b, 4); w_local_get(b, 2); w_i32_store(b, 32);
    w_local_get(b, 4); w_global_get(b, rt.g_realm); w_i32_store(b, 52);
    w_local_get(b, 4); w_i32_const(b, rt_static_str_atom(wm, rt, m, ATOM_EMPTY)); w_i32_store(b, FN_NAME);
    w_i32_const(b, OF_LAZY_FN); w_local_set(b, 6);
    w_block(b, WT_VOID);
        w_local_get(b, 3); w_i32_const(b, 0); w_i32_gt_s(b);
        w_if(b, WT_VOID);
            w_local_get(b, 4); w_local_get(b, 3); w_i32_store(b, 36);
            w_i32_const(b, LAZY_LENGTH); w_local_set(b, 5); w_br(b, 1);
        w_end(b);
        w_i32_const(b, LAZY_ORDINARY); w_local_set(b, 5);
        w_local_get(b, 3); w_i32_eqz(b); w_br_if(b, 0);
        w_i32_const(b, LAZY_SLOPPY); w_local_set(b, 5);
        w_local_get(b, 3); w_i32_const(b, -5); w_i32_eq(b); w_br_if(b, 0);
        w_i32_const(b, OF_LAZY_FN | OF_GENERATOR | OF_NO_CTOR); w_local_set(b, 6);
        w_i32_const(b, LAZY_NAMED); w_local_set(b, 5);
        w_local_get(b, 3); w_i32_const(b, -3); w_i32_eq(b);
        w_if(b, WT_VOID); w_local_get(b, 4); w_global_get(b, rt.g_async_fn_proto); w_i32_store(b, 4); w_br(b, 1); w_end(b);
        w_local_get(b, 4);
        w_global_get(b, rt.g_async_gen_fn_proto); w_global_get(b, rt.g_gen_fn_proto);
        w_local_get(b, 3); w_i32_const(b, -2); w_i32_eq(b); w_select(b); w_i32_store(b, 4);
        // -1 selects LAZY_GENERATOR and -2 LAZY_ASYNC_GENERATOR.
        w_i32_const(b, LAZY_GENERATOR - 1); w_local_get(b, 3); w_i32_sub(b); w_local_set(b, 5);
    w_end(b);
    w_local_get(b, 4); w_i32_load(b, 4); w_i32_eqz(b);
    w_if(b, WT_VOID); w_local_get(b, 4); w_global_get(b, rt.g_fn_proto); w_i32_store(b, 4); w_end(b);
    w_local_get(b, 4); w_local_get(b, 5); w_i32_store(b, 16);
    w_local_get(b, 4); w_local_get(b, 6); w_local_get(b, 0); w_i32_const(b, 24); w_i32_shl(b); w_i32_or(b); w_i32_store(b, 20);
    w_local_get(b, 4); w_i64_extend_i32_u(b); w_i64_const(b, TAG_FN); w_i64_or(b);
    wm_set_func_body(wm, rt.fn_new_fn, 3, 0, 0, b[..]);
}

// Compiled closures of known kinds. Constants fill whole words, so that a
// closure costs one allocation and seven stores.
// (see rt_closure_code, environment, arity, name address) -> function
fn emit_new_closure(wm: WasmModule&, rt: const RtPlan&, id: i64, kind: i64, flags: i64) {
    var b: u8[>..] = [];
    w_i32_const(b, 56); w_call(b, rt.fn_alloc); w_local_tee(b, 4);
    w_global_get(b, rt.g_fn_proto); w_i64_extend_i32_u(b); w_i64_const(b, 32); w_i64_shl(b); w_i64_const(b, OK_FN); w_i64_or(b); w_i64_store(b, 0);
    w_local_get(b, 4); w_i32_const(b, kind); w_i32_store(b, 16);
    // The flags, the way to enter the code and the table slot.
    w_local_get(b, 4); w_local_get(b, 0); w_i64_extend_i32_u(b); w_i64_const(b, 24); w_i64_shl(b);
    w_i64_const(b, OF_LAZY_FN | flags); w_i64_or(b); w_i64_store(b, 20);
    w_local_get(b, 4); w_local_get(b, 1); w_i32_store(b, 28);
    w_local_get(b, 4); w_local_get(b, 2); w_i32_store(b, 32);
    w_local_get(b, 4); w_local_get(b, 3); w_i32_store(b, FN_NAME);
    w_local_get(b, 4); w_global_get(b, rt.g_realm); w_i32_store(b, 52);
    w_local_get(b, 4); w_i64_extend_i32_u(b); w_i64_const(b, TAG_FN); w_i64_or(b);
    wm_set_func_body(wm, id, 1, 0, 0, b[..]);
}

fn emit_named_intrinsic(wm: WasmModule&, rt: RtPlan&) {
    var b: u8[>..] = [];
    // (arity, builtin id, display name, printable source name) -> address
    w_i32_const(b, 64); w_call(b, rt.fn_alloc); w_local_tee(b, 4);
    w_i32_const(b, OK_FN); w_i32_store(b, 0);
    w_local_get(b, 4); w_global_get(b, rt.g_fn_proto); w_i32_store(b, 4);
    w_local_get(b, 4); w_i32_const(b, LAZY_NAMED); w_i32_store(b, 16);
    w_local_get(b, 4); w_i32_const(b, OF_LAZY_FN | OF_NO_CTOR); w_i32_store(b, 20);
    w_local_get(b, 4); w_local_get(b, 0); w_i32_store(b, 32);
    w_local_get(b, 4); w_local_get(b, 1); w_i32_store(b, 36);
    w_local_get(b, 4); w_local_get(b, 2); w_i32_store(b, FN_NAME);
    w_local_get(b, 4); w_global_get(b, rt.g_realm); w_i32_store(b, 52);
    w_local_get(b, 4); w_local_get(b, 3); w_i64_extend_i32_u(b); w_i64_const(b, TAG_STR); w_i64_or(b); w_i64_store(b, 56);
    w_local_get(b, 4);
    wm_set_func_body(wm, rt.fn_named_intrinsic, 1, 0, 0, b[..]);

    // Arrows and methods have no prototype.
    emit_new_closure(wm, rt, rt.fn_new_method, LAZY_NAMED, OF_NO_CTOR);

    if rt.fn_borrow_arrow >= 0 {
        // Keep only an unobserved function from the same source and realm.
        // Its captures belong to the new evaluation, including loop cells.
        b.clear();
        w_block(b, WT_VOID);
            w_global_get(b, rt.g_spare_arrow); w_local_tee(b, 4); w_i32_eqz(b); w_br_if(b, 0);
            w_local_get(b, 4); w_i32_load(b, 24); w_local_get(b, 0); w_i32_const(b, 8); w_i32_shr_u(b); w_i32_ne(b); w_br_if(b, 0);
            w_local_get(b, 4); w_i32_load(b, 52); w_global_get(b, rt.g_realm); w_i32_ne(b); w_br_if(b, 0);
            w_i32_const(b, 0); w_global_set(b, rt.g_spare_arrow);
            w_local_get(b, 4); w_local_get(b, 1); w_i32_store(b, 28);
            w_local_get(b, 4); w_i64_extend_i32_u(b); w_i64_const(b, TAG_FN); w_i64_or(b); w_return(b);
        w_end(b);
        for i in 4 { w_local_get(b, i); }
        w_return_call(b, rt.fn_new_method);
        wm_set_func_body(wm, rt.fn_borrow_arrow, 1, 0, 0, b[..]);
    }

    // Ordinary methods use a single identifier for the key, display name
    // and source name. Return the function pointer for intrinsic aliases.
    b.clear();
    w_local_get(b, 0); w_local_get(b, 1); w_i64_extend_i32_u(b); w_i64_const(b, TAG_STR); w_i64_or(b);
    w_local_get(b, 2); w_local_get(b, 3); w_local_get(b, 1); w_local_get(b, 1);
    w_call(b, rt.fn_named_intrinsic); w_local_tee(b, 4); w_i64_extend_i32_u(b); w_i64_const(b, TAG_FN); w_i64_or(b);
    w_i32_const(b, PDF_WRITABLE | PDF_CONFIG); w_call(b, rt.fn_prop_append);
    w_local_get(b, 4);
    wm_set_func_body(wm, rt.fn_install_method, 1, 0, 0, b[..]);

    // Consecutive methods on a fresh intrinsic have distinct keys. Store
    // only where to find each one, together with the realm that owns it.
    b.clear();
    w_loop(b, WT_VOID);
        w_local_get(b, 0); w_local_get(b, 1); w_i32_load(b, 0); w_i64_extend_i32_u(b); w_i64_const(b, TAG_STR); w_i64_or(b);
        w_global_get(b, rt.g_realm); w_i64_extend_i32_u(b); w_i64_const(b, 32); w_i64_shl(b);
        w_local_get(b, 1); w_i64_extend_i32_u(b); w_i64_or(b);
        w_i32_const(b, PDF_WRITABLE | PDF_CONFIG | PDF_LAZY); w_call(b, rt.fn_prop_append);
        w_local_get(b, 1); w_i32_const(b, 8); w_i32_add(b); w_local_tee(b, 1);
        w_local_get(b, 2); w_i32_lt_u(b); w_br_if(b, 0);
    w_end(b);
    wm_set_func_body(wm, rt.fn_install_methods, 0, 0, 0, b[..]);

    // (property entry): make the function that a lazy entry describes.
    b.clear();
    // 1 method record, 2 realm, 3 function
    w_local_get(b, 0); w_i32_load(b, 8); w_local_set(b, 1);
    w_local_get(b, 0); w_i32_load(b, 12); w_local_set(b, 2);
    w_local_get(b, 1); w_i32_load8_u(b, 4);
    w_local_get(b, 1); w_i32_load(b, 4); w_i32_const(b, 8); w_i32_shr_u(b);
    w_local_get(b, 1); w_i32_load(b, 0); w_local_get(b, 1); w_i32_load(b, 0);
    w_call(b, rt.fn_named_intrinsic); w_local_set(b, 3);
    w_local_get(b, 2); w_global_get(b, rt.g_realm); w_i32_ne(b);
    w_if(b, WT_VOID);
        w_local_get(b, 3); w_function_realm(b, rt, 2, rt.g_fn_proto); w_i32_store(b, 4);
        w_local_get(b, 3); w_local_get(b, 2); w_i32_store(b, 52);
    w_end(b);
    if rt.g_intrinsic_dirty >= 0 {
        // Changing a builtin function is a change to the intrinsics.
        w_local_get(b, 3); w_i32_const(b, OF_LAZY_FN | OF_NO_CTOR | OF_INTRINSIC); w_i32_store(b, 20);
    }
    w_local_get(b, 0); w_local_get(b, 3); w_i64_extend_i32_u(b); w_i64_const(b, TAG_FN); w_i64_or(b); w_i64_store(b, 8);
    w_local_get(b, 0); w_local_get(b, 0); w_i32_load(b, PROP_FLAGS); w_i32_const(b, ~PDF_LAZY); w_i32_and(b); w_i32_store(b, PROP_FLAGS);
    wm_set_func_body(wm, rt.fn_lazy_method, 3, 0, 0, b[..]);
}
