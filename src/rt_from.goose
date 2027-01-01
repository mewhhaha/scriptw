// Array.from, Array.of and Array.fromAsync share result construction,
// element definition and iterator protocol checks. The async variant
// suspends on the next step, an array-like item, a mapping result or close.
import std;
import model;
import wasm_enc;
import rt_layout;
import rt_core;
import rt_obj;
import rt_array;
import rt_collection;
import rt_promise;
import rt_extra;

// i32 locals: index 5, length 6, iterable 7, async 8, continuation 9,
// scratch 10, saved argument stack 11, custom constructor 12, close 13,
// async-from-sync 14 (the guard of a synchronous iterator). Values: input/iterator 15, method 16, item 17,
// descriptor 18, output 19, scratch 20, mapper 21, receiver 22,
// outer promise 23, original error 24, next 25, callback 26.
fn from_return(b: u8[>..]&) {
    w_is_op(b, BI_ARR_FROM_ASYNC);
    w_if(b, WT_I64); w_local_get(b, 23); w_else(b); w_i64_const(b, JS_UNDEF); w_end(b);
    w_return(b);
}

fn from_await(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&, fulfilled: i64, rejected: i64) {
    w_call(b, rt.fn_promise_resolve_val);
    w_local_get(b, 9); w_local_get(b, 5); w_i32_store(b, 52);
    promise_callback(b, wm, rt, m, fulfilled, 9);
    promise_callback(b, wm, rt, m, rejected, 9);
    w_i32_const(b, 0); w_call(b, rt.fn_promise_then); w_drop(b);
    from_return(b);
}

fn from_init(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&) {
    w_bi_case(b, BI_ARR_OF);
        w_local_get(b, 3); w_local_set(b, 6);
        w_local_get(b, 6); w_f64_convert_i32_u(b); w_local_set(b, 27);
        w_i64_const(b, JS_UNDEF); w_local_set(b, 21);
    w_else(b);
        w_bi_arg(b, 0); w_local_set(b, 15);
        w_bi_arg(b, 1); w_local_set(b, 21);
        w_bi_arg(b, 2); w_local_set(b, 22);
        w_local_get(b, 21); w_i64_const(b, JS_UNDEF); w_i64_ne(b);
        w_has_tag_local(b, 21, TAG_FN); w_i32_eqz(b); w_i32_and(b);
        w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Invalid map function"); w_end(b);
        // Array.from(items) is [...items] for anything iterable.
        w_local_get(b, 8); w_local_get(b, 21); w_i64_const(b, JS_UNDEF); w_i64_ne(b); w_i32_or(b); w_i32_eqz(b);
        w_if(b, WT_VOID); w_block(b, WT_VOID);
            w_intrinsic_guard(b, rt, 1, 10, BI_ARR_CTOR);
            w_i32_const(b, 1); w_local_set(b, 14);
            w_local_get(b, 15); w_call(b, rt.fn_array_source); w_local_tee(b, 10); w_i32_eqz(b); w_br_if(b, 0);
            w_local_get(b, 10); w_call(b, rt.fn_copy_dense); w_local_tee(b, 20); w_i64_eqz(b); w_br_if(b, 0);
            w_local_get(b, 20); w_return(b);
        w_end(b); w_end(b);
        w_local_get(b, 8);
        w_if(b, WT_VOID);
            w_local_get(b, 15); w_i64_const(b, TAG_SYM | SYM_ASYNC_ITERATOR); w_call(b, rt.fn_prop_get); w_local_set(b, 16);
            w_has_method(b, wm, rt, m, 16); w_local_set(b, 7);
        w_end(b);
        w_local_get(b, 7); w_i32_eqz(b);
        w_if(b, WT_VOID);
            w_local_get(b, 15); w_i64_const(b, TAG_SYM | SYM_ITERATOR); w_call(b, rt.fn_prop_get); w_local_set(b, 16);
            w_has_method(b, wm, rt, m, 16); w_local_set(b, 7);
            w_local_get(b, 7); w_local_get(b, 14); w_i32_and(b);
            w_if(b, WT_VOID); w_local_get(b, 15); w_local_get(b, 16); w_call(b, rt.fn_collect_iter); w_return(b); w_end(b);
            w_local_get(b, 7); w_local_get(b, 8); w_i32_and(b); w_local_set(b, 14);
        w_end(b);
        w_local_get(b, 7); w_i32_eqz(b);
        w_if(b, WT_VOID);
            w_to_object(b, wm, rt, m, 15, 11);
            w_local_get(b, 15); w_push_static_str_atom(b, wm, rt, m, ATOM_LENGTH);
            w_call(b, rt.fn_prop_get); w_call(b, rt.fn_to_num); w_f64_trunc(b);
            w_f64_const(b, 0.0); w_f64_max(b); w_f64_const(b, 9007199254740991.0); w_f64_min(b);
            w_local_tee(b, 27); w_local_get(b, 27); w_f64_ne(b);
            w_if(b, WT_VOID); w_f64_const(b, 0.0); w_local_set(b, 27); w_end(b);
            w_local_get(b, 27); w_i32_trunc_sat_f64_u(b); w_local_set(b, 6);
        w_end(b);
    w_end(b);

    // Iterable constructors receive no length argument. Array-like
    // constructors observe the original ToLength result before any Get.
    w_has_tag_local(b, 1, TAG_FN);
    w_if(b, WT_VOID);
        w_local_get(b, 1); w_i32_wrap_i64(b); w_i32_load(b, 20); w_i32_const(b, OF_NO_CTOR); w_i32_and(b); w_i32_eqz(b);
        w_local_set(b, 12);
    w_end(b);
    w_local_get(b, 12);
    w_if(b, WT_VOID);
        w_local_get(b, 11); w_local_get(b, 27); w_call(b, rt.fn_box_f64); w_i64_store(b, 0);
        promise_args(b, rt, 1);
        w_local_get(b, 1); w_i64_const(b, JS_UNDEF); w_local_get(b, 11); w_local_get(b, 7); w_i32_eqz(b); w_local_get(b, 1);
        w_call(b, rt.fn_new); w_local_set(b, 19);
        // Only the intrinsic constructor guarantees a fresh, unobservable
        // array. Custom constructors can return proxies or existing objects.
        w_local_get(b, 1); w_i32_wrap_i64(b); w_i32_load(b, 36); w_i32_const(b, BI_ARR_CTOR); w_i32_ne(b); w_local_set(b, 12);
        w_local_get(b, 11); w_global_set(b, rt.g_arg_sp);
    w_else(b);
        w_local_get(b, 27); w_call(b, rt.fn_box_f64); w_local_set(b, 20);
        w_builtin_one(b, rt, BI_ARR_CTOR, 20, 11); w_local_set(b, 19);
    w_end(b);
    w_local_get(b, 7);
    w_if(b, WT_VOID);
        w_local_get(b, 16); w_call_no_args(b, rt, 15); w_local_set(b, 15);
        w_is_objlike_local(b, 15); w_i32_eqz(b);
        w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Iterator must be an object"); w_end(b);
        w_local_get(b, 15); w_push_static_str_atom(b, wm, rt, m, ATOM_NEXT); w_call(b, rt.fn_prop_get); w_local_set(b, 25);
        w_local_get(b, 14);
        w_if(b, WT_VOID);
            w_global_get(b, rt.g_async_from_sync_proto); w_call(b, rt.fn_new_obj); w_local_tee(b, 20); w_i32_wrap_i64(b); w_local_set(b, 10);
            w_local_get(b, 10); w_i32_const(b, OK_ASYNC_FROM_SYNC); w_i32_store(b, 0);
            w_local_get(b, 10); w_local_get(b, 15); w_i64_store(b, 32);
            w_local_get(b, 10); w_local_get(b, 25); w_i64_store(b, 40);
            w_local_get(b, 20); w_local_set(b, 15);
            w_local_get(b, 15); w_push_static_str_atom(b, wm, rt, m, ATOM_NEXT); w_call(b, rt.fn_prop_get); w_local_set(b, 25);
        w_end(b);
        w_local_get(b, 8); w_i32_eqz(b);
        w_if(b, WT_VOID); w_local_get(b, 25); w_local_get(b, 15); w_call(b, rt.fn_iter_guard); w_local_set(b, 14); w_end(b);
    w_end(b);
}

// Store only the state which survives a suspension. Each await updates
// the index separately, with the original error saved only during close.
fn from_frame(b: u8[>..]&, save: bool) {
    let values: i64[6] = [23, 15, 25, 21, 22, 19];
    for i in 6 {
        w_local_get(b, 9);
        if save { w_local_get(b, values[i]); w_i64_store(b, i*8); }
        else { w_i64_load(b, i*8); w_local_set(b, values[i]); }
    }
    let ints: i64[4] = [6, 5, 7, 12];
    for i in 4 {
        w_local_get(b, 9);
        if save { w_local_get(b, ints[i]); w_i32_store(b, 48+i*4); }
        else { w_i32_load(b, 48+i*4); w_local_set(b, ints[i]); }
    }
}

fn from_step(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&) {
    w_block(b, WT_VOID); w_loop(b, WT_VOID);
        w_is_op(b, BI_FROM_MAPPED); w_i32_eqz(b);
        w_if(b, WT_VOID);
            w_local_get(b, 7);
            w_if(b, WT_VOID);
                w_local_get(b, 8);
                w_if(b, WT_VOID);
                    w_is_op(b, BI_FROM_NEXT); w_i32_eqz(b);
                    w_if(b, WT_VOID);
                        w_local_get(b, 25); w_call_no_args(b, rt, 15);
                        from_await(b, wm, rt, m, BI_FROM_NEXT, BI_FROM_REJECT);
                    w_end(b);
                    w_is_objlike_local(b, 17); w_i32_eqz(b);
                    w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Invalid iterator result"); w_end(b);
                    w_local_get(b, 17); w_push_static_str_atom(b, wm, rt, m, ATOM_DONE); w_call(b, rt.fn_prop_get);
                    w_call(b, rt.fn_to_bool); w_br_if(b, 4);
                    w_local_get(b, 17); w_push_static_str_atom(b, wm, rt, m, ATOM_VALUE); w_call(b, rt.fn_prop_get); w_local_set(b, 17);
                w_else(b);
                    w_local_get(b, 25); w_local_get(b, 15); w_local_get(b, 14); w_call(b, rt.fn_iter_step); w_local_tee(b, 17);
                    w_i64_const(b, JS_HOLE); w_i64_eq(b); w_br_if(b, 4);
                w_end(b);
                w_i32_const(b, 1); w_local_set(b, 13);
            w_else(b);
                w_local_get(b, 5); w_local_get(b, 6); w_i32_ge_u(b); w_br_if(b, 3);
                w_bi_case(b, BI_ARR_OF);
                    w_local_get(b, 2); w_local_get(b, 5); w_i32_const(b, 3); w_i32_shl(b); w_i32_add(b); w_i64_load(b, 0); w_local_set(b, 17);
                w_else(b);
                    w_is_op(b, BI_FROM_ITEM); w_i32_eqz(b);
                    w_if(b, WT_VOID);
                        w_local_get(b, 15); w_local_get(b, 5); w_f64_convert_i32_u(b); w_call(b, rt.fn_box_f64); w_call(b, rt.fn_prop_get); w_local_set(b, 17);
                        w_local_get(b, 8); w_if(b, WT_VOID);
                            w_local_get(b, 17); from_await(b, wm, rt, m, BI_FROM_ITEM, BI_FROM_REJECT);
                        w_end(b);
                    w_end(b);
                w_end(b);
            w_end(b);
            w_local_get(b, 21); w_i64_const(b, JS_UNDEF); w_i64_ne(b);
            w_if(b, WT_VOID);
                w_local_get(b, 11); w_local_get(b, 17); w_i64_store(b, 0);
                w_local_get(b, 11); w_local_get(b, 5); w_f64_convert_i32_u(b); w_call(b, rt.fn_box_f64); w_i64_store(b, 8);
                w_local_get(b, 21); promise_call(b, rt, 22, 2); w_local_set(b, 17);
                w_local_get(b, 8); w_if(b, WT_VOID);
                    w_local_get(b, 17); from_await(b, wm, rt, m, BI_FROM_MAPPED, BI_FROM_MAP_ERROR);
                w_end(b);
            w_end(b);
        w_end(b);
        w_local_get(b, 7); w_local_set(b, 13);
        w_array_result_item(b, rt, 5, 17);
        w_i32_const(b, 0); w_local_set(b, 13);
        w_local_get(b, 5); w_i32_const(b, 1); w_i32_add(b); w_local_set(b, 5);
        // Keep callback entries distinct from the original invocation
        // so only the caller receives the outer promise.
        w_local_get(b, 8); w_if(b, WT_VOID); w_i32_const(b, 0); w_local_set(b, 0); w_end(b);
        w_br(b, 0);
    w_end(b); w_end(b);
    w_array_set_length(b, wm, rt, m, 19, 5);
}

fn emit_from(wm: WasmModule&, rt: RtPlan&, m: Model&) {
    var b: u8[>..] = [];
    w_global_get(b, rt.g_arg_sp); w_local_set(b, 11);
    w_local_get(b, 0); w_i32_const(b, BI_ARR_FROM_ASYNC); w_i32_ge_u(b); w_local_set(b, 8);
    w_block(b, WT_I64); w_try_table_catch(b, WT_VOID, rt.tag_js_exn, 0);
        w_local_get(b, 0); w_i32_const(b, BI_FROM_NEXT); w_i32_lt_u(b);
        w_if(b, WT_VOID);
            w_local_get(b, 8); w_if(b, WT_VOID);
                w_call(b, rt.fn_promise_new); w_local_set(b, 23);
                w_i32_const(b, 72); w_call(b, rt.fn_alloc); w_local_set(b, 9);
            w_end(b);
            from_init(b, wm, rt, m);
            w_local_get(b, 8); w_if(b, WT_VOID); from_frame(b, true); w_end(b);
        w_else(b);
            w_local_get(b, 1); w_i32_wrap_i64(b); w_local_set(b, 9);
            from_frame(b, false);
            w_bi_arg(b, 0); w_local_set(b, 17);
            w_bi_case(b, BI_FROM_CLOSED);
                w_local_get(b, 9); w_i64_load(b, 64); w_throw(b, rt.tag_js_exn);
            w_end(b);
            w_bi_case(b, BI_FROM_MAP_ERROR);
                w_local_get(b, 7); w_local_set(b, 13);
                w_local_get(b, 17); w_throw(b, rt.tag_js_exn);
            w_end(b);
            w_bi_case(b, BI_FROM_REJECT); w_local_get(b, 17); w_throw(b, rt.tag_js_exn); w_end(b);
        w_end(b);
        from_step(b, wm, rt, m);
        w_local_get(b, 8);
        w_if(b, WT_VOID);
            w_local_get(b, 23); w_local_get(b, 19); w_call(b, rt.fn_promise_fulfill); w_drop(b);
            from_return(b);
        w_end(b);
        w_local_get(b, 19); w_return(b);
    w_end(b); w_unreachable(b); w_end(b);
    w_local_set(b, 24); w_local_get(b, 11); w_global_set(b, rt.g_arg_sp);
    w_local_get(b, 13);
    w_if(b, WT_VOID);
        w_local_get(b, 8); w_i32_eqz(b);
        w_if(b, WT_VOID); w_local_get(b, 24); w_close_on_throw(b, wm, rt, m, 15); w_end(b);
        // AsyncIteratorClose preserves the original throw completion even
        // when return itself throws or its result rejects.
        w_block(b, WT_I64); w_try_table_catch(b, WT_VOID, rt.tag_js_exn, 0);
            w_local_get(b, 15); w_push_static_str(b, wm, rt, m, "return"); w_call(b, rt.fn_prop_get); w_local_set(b, 16);
            w_has_method(b, wm, rt, m, 16);
            w_if(b, WT_VOID);
                w_local_get(b, 9); w_local_get(b, 24); w_i64_store(b, 64);
                w_local_get(b, 16); w_call_no_args(b, rt, 15);
                from_await(b, wm, rt, m, BI_FROM_CLOSED, BI_FROM_CLOSED);
            w_end(b);
        w_end(b); w_i64_const(b, JS_UNDEF); w_end(b); w_drop(b);
        w_local_get(b, 11); w_global_set(b, rt.g_arg_sp);
    w_end(b);
    w_local_get(b, 8); w_i32_eqz(b);
    w_if(b, WT_VOID); w_local_get(b, 24); w_throw(b, rt.tag_js_exn); w_end(b);
    w_local_get(b, 23); w_i32_wrap_i64(b); w_local_set(b, 10);
    w_local_get(b, 10); w_i32_const(b, 2); w_i32_store(b, 24);
    w_local_get(b, 10); w_local_get(b, 24); w_i64_store(b, 32);
    w_schedule_reactions(b, rt, 10, 7, 6, 5);
    from_return(b);
    wm_set_func_body(wm, rt.fn_from, 10, 12, 1, b[..]);
}
