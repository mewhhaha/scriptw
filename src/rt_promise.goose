// Static Promise operations. A capability keeps the constructor-supplied
// resolve, reject and result object together. Element closures retain the
// capability after the synchronous iterator loop has returned.
import std;
import model;
import wasm_enc;
import rt_layout;
import rt_core;
import rt_obj;
import rt_collection;
import rt_bigint;

// Capability (i32 local 8): resolve +0, reject +8, promise +16, results
// +24, remaining +32, operation +36. Element (i32 local 9): capability
// +0, already-called +4, ordinal +8, key +16.
fn promise_callback(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&, op: i64, capture: i64) {
    w_i32_const(b, 0); w_i32_const(b, 0); w_i32_const(b, if op == BI_CAPABILITY_EXECUTOR { 2 } else if op >= BI_FINALLY_VALUE { 0 } else { 1 });
    w_i32_const(b, op); w_call(b, rt.fn_new_fn); w_local_tee(b, 26); w_i32_wrap_i64(b); w_local_set(b, 10);
    w_local_get(b, 10); w_i32_const(b, OF_NO_CTOR); w_i32_store(b, 20);
    w_local_get(b, 10); w_local_get(b, capture); w_i64_extend_i32_u(b); w_i64_store(b, 40);
    w_local_get(b, 10); w_push_static_str_atom(b, wm, rt, m, ATOM_NAME);
    w_push_static_str_atom(b, wm, rt, m, ATOM_EMPTY); w_i32_const(b, PDF_CONFIG); w_call(b, rt.fn_prop_def_raw);
    w_local_get(b, 26);
}

// Arguments are written above the current call frame at local 11.
fn promise_args(b: u8[>..]&, rt: const RtPlan&, count: i64) {
    w_local_get(b, 11); w_i32_const(b, count * 8); w_i32_add(b); w_global_set(b, rt.g_arg_sp);
}

fn promise_call(b: u8[>..]&, rt: const RtPlan&, receiver: i64, count: i64) {
    promise_args(b, rt, count);
    if receiver == 0 { w_i64_const(b, JS_UNDEF); } else { w_local_get(b, receiver); }
    w_local_get(b, 11); w_i32_const(b, count); w_i64_const(b, JS_UNDEF);
    w_call(b, rt.fn_call); w_local_get(b, 11); w_global_set(b, rt.g_arg_sp);
}

fn promise_settle(b: u8[>..]&, rt: const RtPlan&, offset: i64, value: i64) {
    w_local_get(b, 11); w_local_get(b, value); w_i64_store(b, 0);
    w_local_get(b, 8); w_i64_load(b, offset); promise_call(b, rt, 0, 1); w_drop(b);
}

fn promise_capability(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&) {
    w_i32_const(b, 40); w_call(b, rt.fn_alloc); w_local_set(b, 8);
    for k in 2 { w_local_get(b, 8); w_i64_const(b, JS_UNDEF); w_i64_store(b, k * 8); }
    w_local_get(b, 11); promise_callback(b, wm, rt, m, BI_CAPABILITY_EXECUTOR, 8); w_i64_store(b, 0);
    promise_args(b, rt, 1);
    w_local_get(b, 8); w_local_get(b, 1); w_i64_const(b, JS_UNDEF); w_local_get(b, 11);
    w_i32_const(b, 1); w_local_get(b, 1); w_call(b, rt.fn_new); w_i64_store(b, 16);
    w_local_get(b, 11); w_global_set(b, rt.g_arg_sp);
    for k in 2 {
        w_local_get(b, 8); w_i64_load(b, k * 8); w_local_set(b, 16);
        w_has_tag_local(b, 16, TAG_FN); w_i32_eqz(b);
        w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Expected callable promise resolving functions"); w_end(b);
    }
}

fn promise_record_field(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&, obj: i64, key: const u8[:], value: i64, attrs: i64) {
    w_local_get(b, obj); w_i32_wrap_i64(b); w_push_static_str(b, wm, rt, m, key);
    w_local_get(b, value); w_i32_const(b, attrs); w_call(b, rt.fn_prop_def_raw);
}

fn promise_kind(b: u8[>..]&, op: i64) {
    w_local_get(b, 8); w_i32_load(b, 36); w_i32_const(b, op); w_i32_eq(b);
}

fn promise_keyed(b: u8[>..]&) {
    promise_kind(b, BI_PROMISE_ALL_KEYED); promise_kind(b, BI_PROMISE_SETTLED_KEYED); w_i32_or(b);
}

// The extra reference held by the loop prevents synchronous thenables
// from completing the result until the entire input has been consumed.
fn promise_release(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&) {
    w_local_get(b, 8); w_local_get(b, 8); w_i32_load(b, 32); w_i32_const(b, 1); w_i32_sub(b);
    w_local_tee(b, 10); w_i32_store(b, 32);
    w_local_get(b, 10); w_i32_eqz(b);
    w_if(b, WT_VOID);
        w_local_get(b, 8); w_i64_load(b, 24); w_local_set(b, 19);
        promise_kind(b, BI_PROMISE_ANY);
        w_if(b, WT_VOID);
            w_global_get(b, rt.g_aggregate_proto); w_call(b, rt.fn_new_obj); w_local_set(b, 16);
            promise_record_field(b, wm, rt, m, 16, "errors", 19, PDF_CONFIG | PDF_WRITABLE);
            promise_settle(b, rt, 8, 16);
        w_else(b); promise_settle(b, rt, 0, 19); w_end(b);
    w_end(b);
}

fn promise_element_result(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&) {
    w_local_get(b, 1); w_i32_wrap_i64(b); w_local_tee(b, 9); w_i32_load(b, 4);
    w_if(b, WT_VOID); w_i64_const(b, JS_UNDEF); w_return(b); w_end(b);
    w_local_get(b, 9); w_i32_const(b, 1); w_i32_store(b, 4);
    w_local_get(b, 9); w_i32_load(b, 0); w_local_set(b, 8);
    w_bi_arg(b, 0); w_local_set(b, 20);
    promise_kind(b, BI_PROMISE_ALL_SETTLED); promise_kind(b, BI_PROMISE_SETTLED_KEYED); w_i32_or(b);
    w_if(b, WT_VOID);
        w_global_get(b, rt.g_obj_proto); w_call(b, rt.fn_new_obj); w_local_set(b, 16);
        w_is_op(b, BI_ELEMENT_FULFILLED);
        w_if(b, WT_I64); w_push_static_str(b, wm, rt, m, "fulfilled");
        w_else(b); w_push_static_str(b, wm, rt, m, "rejected"); w_end(b); w_local_set(b, 15);
        promise_record_field(b, wm, rt, m, 16, "status", 15, PDF_DEFAULT);
        w_is_op(b, BI_ELEMENT_FULFILLED);
        w_if(b, WT_VOID); promise_record_field(b, wm, rt, m, 16, "value", 20, PDF_DEFAULT);
        w_else(b); promise_record_field(b, wm, rt, m, 16, "reason", 20, PDF_DEFAULT); w_end(b);
        w_local_get(b, 16); w_local_set(b, 20);
    w_end(b);
    promise_keyed(b);
    w_if(b, WT_VOID);
        w_local_get(b, 8); w_i32_load(b, 24); w_local_get(b, 9); w_i64_load(b, 16);
        w_local_get(b, 20); w_i32_const(b, PDF_DEFAULT); w_call(b, rt.fn_prop_def_raw);
    w_else(b);
        w_local_get(b, 8); w_i32_load(b, 24); w_local_get(b, 9); w_i32_load(b, 8);
        w_local_get(b, 20); w_call(b, rt.fn_arr_set);
    w_end(b);
    promise_release(b, wm, rt, m);
    w_i64_const(b, JS_UNDEF); w_return(b);
}

fn promise_subscribe(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&) {
    // Resolve is obtained once from the constructor and called for every input.
    w_local_get(b, 11); w_local_get(b, 20); w_i64_store(b, 0);
    w_local_get(b, 16); promise_call(b, rt, 1, 1); w_local_set(b, 21);
    w_local_get(b, 8); w_i64_load(b, 0); w_local_set(b, 22);
    w_local_get(b, 8); w_i64_load(b, 8); w_local_set(b, 23);
    w_is_op(b, BI_PROMISE_RACE); w_i32_eqz(b);
    w_if(b, WT_VOID);
        w_i32_const(b, 24); w_call(b, rt.fn_alloc); w_local_set(b, 9);
        w_local_get(b, 9); w_local_get(b, 8); w_i32_store(b, 0);
        w_local_get(b, 9); w_i32_const(b, 0); w_i32_store(b, 4);
        w_local_get(b, 9); w_local_get(b, 5); w_i32_store(b, 8);
        w_local_get(b, 9); w_local_get(b, 25); w_i64_store(b, 16);
        w_local_get(b, 8); w_local_get(b, 8); w_i32_load(b, 32); w_i32_const(b, 1); w_i32_add(b); w_i32_store(b, 32);
        promise_keyed(b);
        w_if(b, WT_VOID);
            w_local_get(b, 19); w_i32_wrap_i64(b); w_local_get(b, 25); w_i64_const(b, JS_UNDEF);
            w_i32_const(b, PDF_DEFAULT); w_call(b, rt.fn_prop_def_raw);
        w_else(b); w_local_get(b, 19); w_i64_const(b, JS_UNDEF); w_call(b, rt.fn_arr_push); w_drop(b); w_end(b);
        w_is_op(b, BI_PROMISE_ANY); w_i32_eqz(b);
        w_if(b, WT_VOID); promise_callback(b, wm, rt, m, BI_ELEMENT_FULFILLED, 9); w_local_set(b, 22); w_end(b);
        w_is_op(b, BI_PROMISE_ANY); w_is_op(b, BI_PROMISE_ALL_SETTLED); w_i32_or(b);
        w_is_op(b, BI_PROMISE_SETTLED_KEYED); w_i32_or(b);
        w_if(b, WT_VOID); promise_callback(b, wm, rt, m, BI_ELEMENT_REJECTED, 9); w_local_set(b, 23); w_end(b);
    w_end(b);
    w_local_get(b, 21); w_push_static_str(b, wm, rt, m, "then"); w_call(b, rt.fn_prop_get);
    for k in 2 { w_local_get(b, 11); w_local_get(b, 22 + k); w_i64_store(b, k * 8); }
    promise_call(b, rt, 21, 2); w_drop(b);
}

fn promise_collect(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&) {
    w_local_get(b, 1); w_push_static_str(b, wm, rt, m, "resolve"); w_call(b, rt.fn_prop_get); w_local_set(b, 16);
    w_has_tag_local(b, 16, TAG_FN); w_i32_eqz(b);
    w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Expected callable Promise.resolve"); w_end(b);
    w_local_get(b, 8); w_i32_const(b, 1); w_i32_store(b, 32);
    w_local_get(b, 8); w_local_get(b, 0); w_i32_store(b, 36);
    promise_keyed(b); w_local_tee(b, 12);
    w_if(b, WT_VOID);
        w_is_objlike_local(b, 15); w_i32_eqz(b);
        w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Expected a promise dictionary"); w_end(b);
        w_builtin_one(b, rt, BI_REFLECT_OWN_KEYS, 15, 11); w_local_tee(b, 24); w_i32_wrap_i64(b); w_i32_load(b, 24); w_local_set(b, 6);
        w_i32_const(b, 0); w_call(b, rt.fn_new_obj); w_local_set(b, 19);
    w_else(b);
        w_get_collection_iterator(b, wm, rt, m);
        w_i32_const(b, 4); w_call(b, rt.fn_new_arr); w_local_set(b, 19);
    w_end(b);
    w_local_get(b, 8); w_local_get(b, 19); w_i64_store(b, 24);
    w_block(b, WT_VOID); w_loop(b, WT_VOID);
        w_local_get(b, 12);
        w_if(b, WT_VOID);
            w_local_get(b, 5); w_local_get(b, 6); w_i32_ge_u(b); w_br_if(b, 2);
            w_dense_item(b, 24, 5); w_local_set(b, 25); big_step(b, 5, 1);
            w_local_get(b, 11); w_local_get(b, 25); w_i64_store(b, 0); promise_args(b, rt, 1);
            w_i32_const(b, BI_OBJ_PROTO_PROP_ENUM); w_local_get(b, 15); w_local_get(b, 11);
            w_i32_const(b, 1); w_i64_const(b, JS_UNDEF); w_call(b, rt.fn_call_builtin);
            w_local_get(b, 11); w_global_set(b, rt.g_arg_sp); w_i64_const(b, JS_TRUE); w_i64_ne(b); w_br_if(b, 1);
            w_local_get(b, 15); w_local_get(b, 25); w_call(b, rt.fn_prop_get); w_local_set(b, 20);
        w_else(b);
            // IteratorStepValue marks the iterator done if next, done or
            // value throws. Only errors after a successful step close it.
            w_i32_const(b, 0); w_local_set(b, 14);
            w_block(b, WT_VOID);
                w_collection_step(b, wm, rt, m);
                w_i32_const(b, 1); w_local_set(b, 14);
            w_end(b);
        w_end(b);
        w_local_get(b, 14); w_local_get(b, 12); w_i32_or(b); w_i32_eqz(b); w_br_if(b, 1);
        w_block(b, WT_I64); w_try_table_catch(b, WT_VOID, rt.tag_js_exn, 0);
            promise_subscribe(b, wm, rt, m);
            w_local_get(b, 12); w_i32_eqz(b);
            w_if(b, WT_VOID); big_step(b, 5, 1); w_end(b);
        w_end(b); w_br(b, 1); w_end(b);
        w_local_set(b, 21);
        w_local_get(b, 12);
        w_if(b, WT_VOID); w_local_get(b, 21); w_throw(b, rt.tag_js_exn); w_end(b);
        w_local_get(b, 21); w_close_on_throw(b, wm, rt, m, 17);
    w_end(b); w_end(b);
    w_is_op(b, BI_PROMISE_RACE); w_i32_eqz(b);
    w_if(b, WT_VOID); promise_release(b, wm, rt, m); w_end(b);
}

// SpeciesConstructor. Only the intrinsic default can use the internal
// allocation path. All user constructors receive a capability executor.
fn promise_species(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&) {
    w_global_get(b, rt.g_promise_ctor); w_i64_extend_i32_u(b); w_i64_const(b, TAG_FN); w_i64_or(b); w_local_set(b, 18);
    w_local_get(b, 1); w_push_static_str_atom(b, wm, rt, m, ATOM_CONSTRUCTOR); w_call(b, rt.fn_prop_get);
    w_local_tee(b, 16); w_i64_const(b, JS_UNDEF); w_i64_ne(b);
    w_if(b, WT_VOID);
        w_is_objlike_local(b, 16); w_i32_eqz(b);
        w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Invalid promise constructor"); w_end(b);
        w_local_get(b, 16); w_i64_const(b, TAG_SYM | SYM_SPECIES); w_call(b, rt.fn_prop_get);
        w_local_tee(b, 16); w_i64_const(b, JS_UNDEF); w_i64_ne(b);
        w_local_get(b, 16); w_i64_const(b, JS_NULL); w_i64_ne(b); w_i32_and(b);
        w_if(b, WT_VOID);
            w_has_tag_local(b, 16, TAG_FN); w_i32_eqz(b);
            w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Invalid promise species"); w_end(b);
            w_local_get(b, 16); w_i32_wrap_i64(b); w_i32_load(b, 20); w_i32_const(b, OF_NO_CTOR); w_i32_and(b);
            w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Invalid promise species"); w_end(b);
            w_local_get(b, 16); w_local_set(b, 18);
        w_end(b);
    w_end(b);
}

// The two finally handlers capture [onFinally, constructor]. Each
// invocation makes a separate thunk for the original value or reason.
fn promise_cleanup(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&) {
    w_local_get(b, 1); w_i32_wrap_i64(b); w_local_set(b, 9);
    w_bi_case(b, BI_FINALLY_VALUE); w_local_get(b, 9); w_i64_load(b, 0); w_return(b); w_end(b);
    w_bi_case(b, BI_FINALLY_THROW); w_local_get(b, 9); w_i64_load(b, 0); w_throw(b, rt.tag_js_exn); w_end(b);
    w_local_get(b, 9); w_i64_load(b, 0); promise_call(b, rt, 0, 0); w_local_set(b, 16);
    w_local_get(b, 11); w_local_get(b, 16); w_i64_store(b, 0); promise_args(b, rt, 1);
    w_i32_const(b, BI_PROMISE_RESOLVE); w_local_get(b, 9); w_i64_load(b, 8);
    w_local_get(b, 11); w_i32_const(b, 1); w_i64_const(b, JS_UNDEF); w_call(b, rt.fn_promise_static);
    w_local_set(b, 17); w_local_get(b, 11); w_global_set(b, rt.g_arg_sp);
    w_i32_const(b, 8); w_call(b, rt.fn_alloc); w_local_tee(b, 9); w_local_get(b, 15); w_i64_store(b, 0);
    w_local_get(b, 17); w_push_static_str(b, wm, rt, m, "then"); w_call(b, rt.fn_prop_get);
    w_local_get(b, 11); w_is_op(b, BI_FINALLY_FULFILLED);
    w_if(b, WT_I64); promise_callback(b, wm, rt, m, BI_FINALLY_VALUE, 9);
    w_else(b); promise_callback(b, wm, rt, m, BI_FINALLY_THROW, 9); w_end(b);
    w_i64_store(b, 0); promise_call(b, rt, 17, 1); w_return(b);
}

fn promise_prototype(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&) {
    w_bi_case(b, BI_PROMISE_CATCH);
        w_i64_const(b, JS_UNDEF); w_local_set(b, 16); w_local_get(b, 15); w_local_set(b, 17);
    w_else(b);
        w_is_objlike_local(b, 1); w_i32_eqz(b);
        w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Expected promise object"); w_end(b);
        w_bi_case(b, BI_PROMISE_THEN);
            w_local_get(b, 1); w_i32_wrap_i64(b); w_i32_load(b, 0); w_i32_const(b, OK_PROMISE); w_i32_ne(b);
            w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Incompatible Promise receiver"); w_end(b);
        w_end(b);
        promise_species(b, wm, rt, m);
        w_bi_case(b, BI_PROMISE_THEN);
            w_local_get(b, 1); w_local_set(b, 19);
            w_local_get(b, 18); w_i32_wrap_i64(b); w_global_get(b, rt.g_promise_ctor); w_i32_ne(b);
            w_if(b, WT_VOID); w_local_get(b, 18); w_local_set(b, 1); promise_capability(b, wm, rt, m); w_end(b);
            w_local_get(b, 19); w_local_get(b, 15); w_bi_arg(b, 1); w_local_get(b, 8);
            w_call(b, rt.fn_promise_then); w_return(b);
        w_end(b);
        w_has_tag_local(b, 15, TAG_FN);
        w_if(b, WT_VOID);
            w_i32_const(b, 16); w_call(b, rt.fn_alloc); w_local_tee(b, 9); w_local_get(b, 15); w_i64_store(b, 0);
            w_local_get(b, 9); w_local_get(b, 18); w_i64_store(b, 8);
            for k in 2 { promise_callback(b, wm, rt, m, BI_FINALLY_FULFILLED + k, 9); w_local_set(b, 16 + k); }
        w_else(b);
            w_local_get(b, 15); w_local_set(b, 16); w_local_get(b, 15); w_local_set(b, 17);
        w_end(b);
    w_end(b);
    // catch and finally are generic, including an observable then getter.
    w_local_get(b, 1); w_push_static_str(b, wm, rt, m, "then"); w_call(b, rt.fn_prop_get);
    for k in 2 { w_local_get(b, 11); w_local_get(b, 16 + k); w_i64_store(b, k * 8); }
    promise_call(b, rt, 1, 2); w_return(b);
}

fn emit_promise_static(wm: WasmModule&, rt: RtPlan&, m: Model&) {
    var b: u8[>..] = [];
    // Builtin signature, i32 locals 5..14 and i64 locals 15..26.
    w_global_get(b, rt.g_arg_sp); w_local_set(b, 11);
    w_bi_case(b, BI_CAPABILITY_EXECUTOR);
        w_local_get(b, 1); w_i32_wrap_i64(b); w_local_set(b, 8);
        for k in 2 {
            w_local_get(b, 8); w_i64_load(b, k * 8); w_i64_const(b, JS_UNDEF); w_i64_ne(b);
            w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Promise capability already initialized"); w_end(b);
        }
        for k in 2 { w_local_get(b, 8); w_bi_arg(b, k); w_i64_store(b, k * 8); }
        w_i64_const(b, JS_UNDEF); w_return(b);
    w_end(b);
    w_is_op(b, BI_ELEMENT_FULFILLED); w_is_op(b, BI_ELEMENT_REJECTED); w_i32_or(b);
    w_if(b, WT_VOID); promise_element_result(b, wm, rt, m); w_end(b);
    w_bi_arg(b, 0); w_local_set(b, 15);
    w_local_get(b, 0); w_i32_const(b, BI_FINALLY_FULFILLED); w_i32_ge_u(b);
    w_if(b, WT_VOID); promise_cleanup(b, wm, rt, m); w_end(b);
    w_local_get(b, 0); w_i32_const(b, BI_PROMISE_THEN); w_i32_sub(b); w_i32_const(b, 2); w_i32_le_u(b);
    w_if(b, WT_VOID); promise_prototype(b, wm, rt, m); w_end(b);
    w_bi_case(b, BI_AGGREGATE_ERROR);
        w_global_get(b, rt.g_aggregate_proto); w_local_set(b, 9);
        w_has_tag_local(b, 4, TAG_FN);
        w_if(b, WT_VOID);
            w_local_get(b, 4); w_push_static_str_atom(b, wm, rt, m, ATOM_PROTOTYPE); w_call(b, rt.fn_prop_get); w_local_set(b, 16);
            w_is_objlike_local(b, 16); w_if(b, WT_VOID); w_local_get(b, 16); w_i32_wrap_i64(b); w_local_set(b, 9); w_end(b);
        w_end(b);
        w_local_get(b, 9); w_call(b, rt.fn_new_obj); w_local_set(b, 19);
        w_bi_arg(b, 1); w_local_tee(b, 16); w_i64_const(b, JS_UNDEF); w_i64_ne(b);
        w_if(b, WT_VOID);
            w_local_get(b, 16); w_i32_const(b, 2); w_call(b, rt.fn_to_prim); w_local_set(b, 16);
            w_has_tag_local(b, 16, TAG_SYM);
            w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Cannot convert symbol to string"); w_end(b);
            w_local_get(b, 16); w_call(b, rt.fn_to_str); w_local_set(b, 16);
            promise_record_field(b, wm, rt, m, 19, "message", 16, PDF_CONFIG | PDF_WRITABLE);
        w_end(b);
        w_bi_arg(b, 2); w_local_set(b, 17);
        w_is_objlike_local(b, 17);
        w_if(b, WT_VOID);
            w_push_static_str(b, wm, rt, m, "cause"); w_local_get(b, 17); w_call(b, rt.fn_in); w_i64_const(b, JS_TRUE); w_i64_eq(b);
            w_if(b, WT_VOID);
                w_local_get(b, 17); w_push_static_str(b, wm, rt, m, "cause"); w_call(b, rt.fn_prop_get); w_local_set(b, 16);
                promise_record_field(b, wm, rt, m, 19, "cause", 16, PDF_CONFIG | PDF_WRITABLE);
            w_end(b);
        w_end(b);
        w_local_get(b, 15); w_call(b, rt.fn_iter_to_arr); w_local_set(b, 16);
        promise_record_field(b, wm, rt, m, 19, "errors", 16, PDF_CONFIG | PDF_WRITABLE);
        w_local_get(b, 19); w_return(b);
    w_end(b);
    // Promise.try forwards a normal completion through PromiseResolve,
    // preserving the identity of promises with the same constructor.
    w_bi_case(b, BI_PROMISE_TRY);
        w_is_objlike_local(b, 1); w_i32_eqz(b);
        w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Expected a promise constructor"); w_end(b);
        w_block(b, WT_VOID);
            w_block(b, WT_I64); w_try_table_catch(b, WT_VOID, rt.tag_js_exn, 0);
                w_local_get(b, 15); w_i64_const(b, JS_UNDEF); w_local_get(b, 2); w_i32_const(b, 8); w_i32_add(b);
                w_local_get(b, 3); w_local_get(b, 3); w_i32_eqz(b); w_i32_eqz(b); w_i32_sub(b);
                w_i64_const(b, JS_UNDEF); w_call(b, rt.fn_call); w_local_set(b, 15);
                w_i32_const(b, BI_PROMISE_RESOLVE); w_local_set(b, 0); w_br(b, 2);
            w_end(b); w_unreachable(b); w_end(b);
            w_local_set(b, 15); w_local_get(b, 11); w_global_set(b, rt.g_arg_sp);
            w_i32_const(b, BI_PROMISE_REJECT); w_local_set(b, 0);
        w_end(b);
    w_end(b);
    w_bi_case(b, BI_PROMISE_RESOLVE);
        w_is_objlike_local(b, 1); w_i32_eqz(b);
        w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Expected a promise constructor"); w_end(b);
        w_has_tag_local(b, 15, TAG_OBJ);
        w_if(b, WT_VOID);
            w_local_get(b, 15); w_i32_wrap_i64(b); w_i32_load(b, 0); w_i32_const(b, OK_PROMISE); w_i32_eq(b);
            w_if(b, WT_VOID);
                w_local_get(b, 15); w_push_static_str_atom(b, wm, rt, m, ATOM_CONSTRUCTOR); w_call(b, rt.fn_prop_get);
                w_local_get(b, 1); w_i64_eq(b); w_if(b, WT_VOID); w_local_get(b, 15); w_return(b); w_end(b);
            w_end(b);
        w_end(b);
    w_end(b);
    // Construction failures are synchronous, subsequent iteration and
    // callback failures are delivered through the capability's reject.
    promise_capability(b, wm, rt, m);
    w_bi_case(b, BI_PROMISE_WITH_RESOLVERS);
        w_global_get(b, rt.g_obj_proto); w_call(b, rt.fn_new_obj); w_local_set(b, 19);
        let keys: const u8[:][3] = ["promise", "resolve", "reject"];
        for k in 3 {
            w_local_get(b, 8); w_i64_load(b, if k == 0 { 16 } else { (k - 1) * 8 }); w_local_set(b, 16);
            promise_record_field(b, wm, rt, m, 19, keys[k], 16, PDF_DEFAULT);
        }
        w_local_get(b, 19); w_return(b);
    w_end(b);
    w_block(b, WT_VOID);
        w_bi_case(b, BI_PROMISE_RESOLVE); promise_settle(b, rt, 0, 15); w_br(b, 1); w_end(b);
        w_bi_case(b, BI_PROMISE_REJECT); promise_settle(b, rt, 8, 15); w_br(b, 1); w_end(b);
        w_block(b, WT_I64); w_try_table_catch(b, WT_VOID, rt.tag_js_exn, 0);
            promise_collect(b, wm, rt, m);
        w_end(b);
        w_br(b, 1); w_end(b);
        w_local_set(b, 20); w_local_get(b, 11); w_global_set(b, rt.g_arg_sp);
        promise_settle(b, rt, 8, 20);
    w_end(b);
    w_local_get(b, 8); w_i64_load(b, 16);
    wm_set_func_body(wm, rt.fn_promise_static, 10, 12, 0, b[..]);
}
