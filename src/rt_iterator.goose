// Synchronous iterator intrinsics and direct iterator records.
import std;
import model;
import wasm_enc;
import rt_layout;
import rt_core;
import rt_obj;
import rt_collection;

// The builtin dispatcher holds the iteration value in 17 and done in 18.
fn w_make_iterator_result(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&) {
    w_global_get(b, rt.g_obj_proto); w_call(b, rt.fn_new_obj); w_local_tee(b, 19); w_i32_wrap_i64(b); w_local_set(b, 10);
    w_local_get(b, 10); w_push_static_str_atom(b, wm, rt, m, ATOM_VALUE); w_local_get(b, 17); w_i32_const(b, PDF_DEFAULT); w_call(b, rt.fn_prop_def_raw);
    w_local_get(b, 10); w_push_static_str_atom(b, wm, rt, m, ATOM_DONE); w_local_get(b, 18); w_i32_const(b, PDF_DEFAULT); w_call(b, rt.fn_prop_def_raw);
}

fn w_iterator_result(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&) {
    w_make_iterator_result(b, wm, rt, m);
    w_local_get(b, 19); w_return(b);
}

fn w_iterator_ctor(b: u8[>..]&, rt: const RtPlan&) {
    w_global_get(b, rt.g_iterator_ctor); w_i64_extend_i32_u(b); w_i64_const(b, TAG_FN); w_i64_or(b);
}

fn w_require_iter_object(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&, loc: i64) {
    w_is_objlike_local(b, loc); w_i32_eqz(b);
    w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Expected an iterator object"); w_end(b);
}

fn w_direct_iterator(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&, strings: bool) {
    w_is_objlike_local(b, 17);
    if strings { w_has_tag_local(b, 17, TAG_STR); w_i32_or(b); }
    w_i32_eqz(b); w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Expected an iterable"); w_end(b);
    w_local_get(b, 17); w_i64_const(b, TAG_SYM | SYM_ITERATOR); w_call(b, rt.fn_prop_get); w_local_set(b, 18);
    w_has_method(b, wm, rt, m, 18);
    w_if(b, WT_VOID); w_local_get(b, 18); w_call_no_args(b, rt, 17); w_local_set(b, 17); w_end(b);
    w_require_iter_object(b, wm, rt, m, 17);
    w_local_get(b, 17); w_push_static_str_atom(b, wm, rt, m, ATOM_NEXT); w_call(b, rt.fn_prop_get); w_local_set(b, 18);
}

fn emit_iterator_methods(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&) {
    emit_iterator_consumers(b, wm, rt, m);
    w_bi_case(b, BI_IT_CTOR);
        w_local_get(b, 4); w_i64_const(b, JS_UNDEF); w_i64_eq(b);
        w_local_get(b, 4); w_iterator_ctor(b, rt); w_i64_eq(b); w_i32_or(b);
        w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Iterator is an abstract constructor"); w_end(b);
        w_local_get(b, 4); w_push_static_str_atom(b, wm, rt, m, ATOM_PROTOTYPE); w_call(b, rt.fn_prop_get); w_local_set(b, 15);
        w_is_objlike_local(b, 15);
        w_if(b, WT_I32); w_local_get(b, 15); w_i32_wrap_i64(b);
        w_else(b); w_global_get(b, rt.g_iterator_proto); w_end(b);
        w_call(b, rt.fn_new_obj); w_return(b);
    w_end(b);
    w_bi_case(b, BI_IT_GET_CTOR); w_iterator_ctor(b, rt); w_return(b); w_end(b);
    w_bi_case(b, BI_IT_GET_TAG); w_push_static_str(b, wm, rt, m, "Iterator"); w_return(b); w_end(b);
    w_is_op(b, BI_IT_SET_CTOR); w_is_op(b, BI_IT_SET_TAG); w_i32_or(b);
    w_if(b, WT_VOID);
        w_require_iter_object(b, wm, rt, m, 1);
        w_local_get(b, 1); w_i32_wrap_i64(b); w_local_tee(b, 9); w_global_get(b, rt.g_iterator_proto); w_i32_eq(b);
        w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Cannot overwrite Iterator prototype accessor"); w_end(b);
        w_is_op(b, BI_IT_SET_CTOR); w_if(b, WT_I64); w_push_static_str_atom(b, wm, rt, m, ATOM_CONSTRUCTOR);
        w_else(b); w_i64_const(b, TAG_SYM | SYM_TO_STRING_TAG); w_end(b); w_local_set(b, 16);
        w_builtin_pair(b, rt, BI_OBJ_GET_OWN_DESC, 1, 16, 11); w_i64_const(b, JS_UNDEF); w_i64_eq(b);
        w_if(b, WT_VOID);
            w_local_get(b, 9); w_i32_load(b, 20); w_i32_const(b, OF_NO_EXT); w_i32_and(b);
            w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Non-extensible iterator"); w_end(b);
            w_local_get(b, 9); w_local_get(b, 16); w_bi_arg(b, 0); w_i32_const(b, PDF_DEFAULT); w_call(b, rt.fn_prop_def_raw);
        w_else(b);
            w_local_get(b, 1); w_local_get(b, 16); w_bi_arg(b, 0); w_i32_const(b, 1); w_call(b, rt.fn_prop_set); w_drop(b);
        w_end(b);
        w_i64_const(b, JS_UNDEF); w_return(b);
    w_end(b);
    w_bi_case(b, BI_IT_DISPOSE);
        w_local_get(b, 1); w_push_static_str(b, wm, rt, m, "return"); w_call(b, rt.fn_prop_get); w_local_set(b, 15);
        w_has_method(b, wm, rt, m, 15);
        w_if(b, WT_VOID); w_local_get(b, 15); w_call_no_args(b, rt, 1); w_drop(b); w_end(b);
        w_i64_const(b, JS_UNDEF); w_return(b);
    w_end(b);
    w_bi_case(b, BI_IT_FROM);
        w_bi_arg(b, 0); w_local_set(b, 17); w_direct_iterator(b, wm, rt, m, true);
        w_local_get(b, 17); w_iterator_ctor(b, rt); w_call(b, rt.fn_instanceof); w_i64_const(b, JS_TRUE); w_i64_eq(b);
        w_if(b, WT_VOID); w_local_get(b, 17); w_return(b); w_end(b);
        w_global_get(b, rt.g_wrap_iter_proto); w_call(b, rt.fn_new_obj); w_local_tee(b, 19); w_i32_wrap_i64(b); w_local_set(b, 9);
        w_local_get(b, 9); w_i32_const(b, OK_ITER_WRAP); w_i32_store(b, 0);
        w_local_get(b, 9); w_local_get(b, 17); w_i64_store(b, 32);
        w_local_get(b, 9); w_local_get(b, 18); w_i64_store(b, 40);
        w_local_get(b, 19); w_return(b);
    w_end(b);
    w_is_op(b, BI_IT_WRAP_NEXT); w_is_op(b, BI_IT_WRAP_RETURN); w_i32_or(b);
    w_if(b, WT_VOID);
        w_collection_brand(b, wm, rt, m, OK_ITER_WRAP);
        w_local_get(b, 9); w_i64_load(b, 32); w_local_set(b, 17);
        w_bi_case(b, BI_IT_WRAP_NEXT);
            w_local_get(b, 9); w_i64_load(b, 40); w_call_no_args(b, rt, 17); w_return(b);
        w_end(b);
        w_local_get(b, 17); w_push_static_str(b, wm, rt, m, "return"); w_call(b, rt.fn_prop_get); w_local_set(b, 18);
        w_has_method(b, wm, rt, m, 18);
        w_if(b, WT_VOID); w_local_get(b, 18); w_call_no_args(b, rt, 17); w_return(b); w_end(b);
        w_i64_const(b, JS_UNDEF); w_local_set(b, 17); w_i64_const(b, JS_TRUE); w_local_set(b, 18); w_iterator_result(b, wm, rt, m);
    w_end(b);
}

// IteratorClose for a normal completion. A throwing return or an invalid
// result replaces the completion. For throws use w_close_on_throw instead.
fn w_iterator_close(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&, iter: i64) {
    w_local_get(b, iter); w_push_static_str(b, wm, rt, m, "return"); w_call(b, rt.fn_prop_get); w_local_set(b, 15);
    w_has_method(b, wm, rt, m, 15);
    w_if(b, WT_VOID);
        w_local_get(b, 15); w_call_no_args(b, rt, iter); w_local_set(b, 15);
        w_require_iter_object(b, wm, rt, m, 15);
    w_end(b);
}

fn w_iter_try(b: u8[>..]&, rt: const RtPlan&) {
    w_global_get(b, rt.g_arg_sp); w_local_set(b, 11);
    w_block(b, WT_VOID); w_block(b, WT_I64); w_try_table_catch(b, WT_VOID, rt.tag_js_exn, 0);
}

fn w_iter_end(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&) {
    w_end(b); w_br(b, 1); w_end(b);
    w_close_on_throw(b, wm, rt, m, 17);
    w_end(b);
}

fn w_iter_string(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&, loc: i64) {
    w_has_tag_local(b, loc, TAG_SYM);
    w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Cannot convert a Symbol to a string"); w_end(b);
    w_local_get(b, loc); w_call(b, rt.fn_to_str);
}

fn w_iter_callback(b: u8[>..]&, rt: const RtPlan&, reduce: bool) {
    w_local_get(b, 11); w_local_set(b, 14);
    if reduce {
        w_bi_case(b, BI_IT_REDUCE);
            w_local_get(b, 11); w_local_get(b, 19); w_i64_store(b, 0);
            w_local_get(b, 11); w_i32_const(b, 8); w_i32_add(b); w_local_set(b, 14);
        w_end(b);
    }
    w_local_get(b, 14); w_local_get(b, 20); w_i64_store(b, 0);
    w_local_get(b, 14); w_local_get(b, 21); w_call(b, rt.fn_box_f64); w_i64_store(b, 8);
    w_local_get(b, 14); w_i32_const(b, 16); w_i32_add(b); w_global_set(b, rt.g_arg_sp);
    w_local_get(b, 16); w_i64_const(b, JS_UNDEF); w_local_get(b, 11); w_i32_const(b, 2);
    if reduce { w_is_op(b, BI_IT_REDUCE); w_i32_add(b); }
    w_i64_const(b, JS_UNDEF); w_call(b, rt.fn_call); w_local_set(b, 15);
    w_local_get(b, 11); w_global_set(b, rt.g_arg_sp);
}

fn w_iter_increment(b: u8[>..]&) {
    w_local_get(b, 21); w_f64_const(b, 1.0); w_f64_add(b); w_local_set(b, 21);
}

// All eager methods acquire next once after argument validation. Only
// failures in the consumer close the source, never failures in next itself.
// 16 callback/search/separator, 17 iterator, 18 next, 19 accumulator,
// 20 item, 21 index, 22 skippedElements.
fn emit_iterator_consumers(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&) {
    w_local_get(b, 0); w_i32_const(b, BI_IT_EVERY); w_i32_sub(b); w_i32_const(b, BI_IT_JOIN - BI_IT_EVERY); w_i32_le_u(b);
    w_if(b, WT_VOID);
    w_require_iter_object(b, wm, rt, m, 1);
    w_local_get(b, 1); w_local_set(b, 17);
    w_bi_arg(b, 0); w_local_set(b, 16);
    w_bi_arg(b, 1); w_local_set(b, 19);
    w_iter_try(b, rt);
        w_local_get(b, 0); w_i32_const(b, BI_IT_REDUCE); w_i32_le_u(b);
        w_if(b, WT_VOID);
            w_has_tag_local(b, 16, TAG_FN); w_i32_eqz(b);
            w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Invalid iterator callback"); w_end(b);
        w_end(b);
        w_bi_case(b, BI_IT_ARRAY); w_i32_const(b, 4); w_call(b, rt.fn_new_arr); w_local_set(b, 19); w_end(b);
        w_bi_case(b, BI_IT_JOIN);
            w_local_get(b, 16); w_i64_const(b, JS_UNDEF); w_i64_eq(b);
            w_if(b, WT_I64); w_push_static_str(b, wm, rt, m, ",");
            w_else(b); w_iter_string(b, wm, rt, m, 16); w_end(b); w_local_set(b, 16);
            w_push_static_str(b, wm, rt, m, ""); w_local_set(b, 19);
        w_end(b);
        w_bi_case(b, BI_IT_INCLUDES);
            w_local_get(b, 19); w_i64_const(b, JS_UNDEF); w_i64_ne(b);
            w_if(b, WT_VOID);
                w_is_num_local(b, 19); w_i32_eqz(b);
                w_local_get(b, 19); w_f64_reinterpret_i64(b); w_local_tee(b, 22); w_f64_trunc(b); w_local_get(b, 22); w_f64_ne(b); w_i32_or(b);
                w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Invalid skipped element count"); w_end(b);
                w_local_get(b, 22); w_f64_const(b, 0.0); w_f64_lt(b);
                w_local_get(b, 22); w_f64_const(b, 9007199254740991.0); w_f64_gt(b);
                w_local_get(b, 22); w_f64_const(b, 1.0 / 0.0); w_f64_ne(b); w_i32_and(b); w_i32_or(b);
                w_if(b, WT_VOID); w_i32_const(b, 3); w_push_static_str(b, wm, rt, m, "Skipped element count out of range"); w_call(b, rt.fn_throw_err); w_end(b);
            w_end(b);
        w_end(b);
    w_iter_end(b, wm, rt, m);
    w_local_get(b, 17); w_push_static_str_atom(b, wm, rt, m, ATOM_NEXT); w_call(b, rt.fn_prop_get); w_local_set(b, 18);
    w_is_op(b, BI_IT_REDUCE); w_local_get(b, 3); w_i32_const(b, 2); w_i32_lt_u(b); w_i32_and(b); w_local_set(b, 5);
    w_block(b, WT_VOID); w_loop(b, WT_VOID);
        w_collection_step(b, wm, rt, m);
        w_bi_case(b, BI_IT_ARRAY);
            w_local_get(b, 19); w_local_get(b, 20); w_call(b, rt.fn_arr_push); w_drop(b); w_br(b, 1);
        w_end(b);
        w_bi_case(b, BI_IT_INCLUDES);
            w_local_get(b, 21); w_local_get(b, 22); w_f64_ge(b);
            w_if(b, WT_VOID);
                w_local_get(b, 16); w_local_get(b, 20); w_call(b, rt.fn_seq);
                w_local_get(b, 16); w_i64_const(b, CANON_NAN); w_i64_eq(b);
                w_local_get(b, 20); w_i64_const(b, CANON_NAN); w_i64_eq(b); w_i32_and(b); w_i32_or(b);
                w_if(b, WT_VOID); w_iterator_close(b, wm, rt, m, 17); w_i64_const(b, JS_TRUE); w_return(b); w_end(b);
            w_end(b);
            w_iter_increment(b); w_br(b, 1);
        w_end(b);
        w_local_get(b, 5);
        w_if(b, WT_VOID);
            w_i32_const(b, 0); w_local_set(b, 5); w_local_get(b, 20); w_local_set(b, 19); w_iter_increment(b); w_br(b, 1);
        w_end(b);
        w_iter_try(b, rt);
            w_bi_case(b, BI_IT_JOIN);
                w_local_get(b, 21); w_f64_const(b, 0.0); w_f64_ne(b);
                w_if(b, WT_VOID); w_local_get(b, 19); w_local_get(b, 16); w_call(b, rt.fn_str_concat); w_local_set(b, 19); w_end(b);
                w_local_get(b, 20); w_i64_const(b, JS_UNDEF); w_i64_ne(b);
                w_local_get(b, 20); w_i64_const(b, JS_NULL); w_i64_ne(b); w_i32_and(b);
                w_if(b, WT_VOID);
                    w_local_get(b, 19); w_iter_string(b, wm, rt, m, 20); w_call(b, rt.fn_str_concat); w_local_set(b, 19);
                w_end(b);
            w_else(b); w_iter_callback(b, rt, true); w_end(b);
        w_iter_end(b, wm, rt, m);
        w_bi_case(b, BI_IT_REDUCE); w_local_get(b, 15); w_local_set(b, 19); w_end(b);
        w_local_get(b, 0); w_i32_const(b, BI_IT_FIND); w_i32_le_u(b);
        w_if(b, WT_VOID);
            w_local_get(b, 15); w_call(b, rt.fn_to_bool); w_is_op(b, BI_IT_EVERY); w_i32_ne(b);
            w_if(b, WT_VOID);
                w_iterator_close(b, wm, rt, m, 17);
                w_bi_case(b, BI_IT_FIND); w_local_get(b, 20); w_return(b); w_end(b);
                w_bi_case(b, BI_IT_SOME); w_i64_const(b, JS_TRUE); w_return(b); w_end(b);
                w_i64_const(b, JS_FALSE); w_return(b);
            w_end(b);
        w_end(b);
        w_iter_increment(b); w_br(b, 0);
    w_end(b); w_end(b);
    w_local_get(b, 5); w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Reduce of empty iterator"); w_end(b);
    w_bi_case(b, BI_IT_EVERY); w_i64_const(b, JS_TRUE); w_return(b); w_end(b);
    w_is_op(b, BI_IT_SOME); w_is_op(b, BI_IT_INCLUDES); w_i32_or(b);
    w_if(b, WT_VOID); w_i64_const(b, JS_FALSE); w_return(b); w_end(b);
    w_is_op(b, BI_IT_FIND); w_is_op(b, BI_IT_EACH); w_i32_or(b);
    w_if(b, WT_VOID); w_i64_const(b, JS_UNDEF); w_return(b); w_end(b);
    w_local_get(b, 19); w_return(b);
    w_end(b);
}
