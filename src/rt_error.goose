// ECMAScript errors share an internal brand, independent of prototype.
// ErrorData stores a byte count and frame buffer at offsets 24 and 28.
import std;
import model;
import wasm_enc;
import rt_layout;
import rt_core;
import rt_obj;
import rt_collection;
import rt_regex;

fn error_brand(b: u8[>..]&, value: i64) {
    w_has_tag_local(b, value, TAG_OBJ);
    w_if(b, WT_I32);
        w_local_get(b, value); w_i32_wrap_i64(b); w_i32_load(b, 0); w_i32_const(b, OK_ERR); w_i32_eq(b);
    w_else(b); w_i32_const(b, 0); w_end(b);
}

fn error_field(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&, key: const u8[:], value: i64) {
    w_local_get(b, 10); w_push_static_str(b, wm, rt, m, key); w_local_get(b, value);
    w_i32_const(b, PDF_WRITABLE | PDF_CONFIG); w_call(b, rt.fn_prop_def_raw);
}

fn error_stack(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&) {
    w_bi_case(b, BI_ERR_STACK_GET);
        w_is_objlike_local(b, 1); w_i32_eqz(b);
        w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Invalid stack receiver"); w_end(b);
        error_brand(b, 1); w_i32_eqz(b);
        w_if(b, WT_VOID); w_i64_const(b, JS_UNDEF); w_return(b); w_end(b);
        w_local_get(b, 1); w_i32_wrap_i64(b); w_local_tee(b, 9); w_i32_load(b, 24); w_local_set(b, 5);
        w_local_get(b, 9); w_i32_load(b, 28); w_local_set(b, 6);
        w_push_static_str_atom(b, wm, rt, m, ATOM_EMPTY); w_local_set(b, 15);
        w_block(b, WT_VOID); w_loop(b, WT_VOID);
            w_local_get(b, 5); w_i32_eqz(b); w_br_if(b, 1);
            w_local_get(b, 15); w_push_static_str(b, wm, rt, m, "    at "); w_call(b, rt.fn_str_concat);
            w_local_get(b, 6); w_local_get(b, 5); w_i32_const(b, 4); w_i32_sub(b); w_local_tee(b, 5); w_i32_add(b);
            w_i32_load(b, 0); w_i64_extend_i32_u(b); w_i64_const(b, TAG_STR); w_i64_or(b); w_call(b, rt.fn_str_concat);
            w_push_static_str(b, wm, rt, m, "\n"); w_call(b, rt.fn_str_concat); w_local_set(b, 15); w_br(b, 0);
        w_end(b); w_end(b); w_local_get(b, 15); w_return(b);
    w_end(b);
    w_bi_case(b, BI_ERR_STACK_SET);
        w_is_objlike_local(b, 1); w_i32_eqz(b);
        w_local_get(b, 1); w_i32_wrap_i64(b); w_global_get(b, rt.g_err_proto); w_i32_eq(b); w_i32_or(b);
        w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Invalid stack receiver"); w_end(b);
        w_bi_arg(b, 0); w_local_set(b, 15);
        w_has_tag_local(b, 15, TAG_STR); w_i32_eqz(b);
        w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Expected string stack value"); w_end(b);
        w_push_static_str(b, wm, rt, m, "stack"); w_local_set(b, 16);
        w_builtin_pair(b, rt, BI_OBJ_GET_OWN_DESC, 1, 16, 11); w_i64_const(b, JS_UNDEF); w_i64_eq(b);
        w_if(b, WT_VOID);
            w_i32_const(b, 0); w_call(b, rt.fn_new_obj); w_local_tee(b, 17); w_i32_wrap_i64(b); w_local_set(b, 10);
            error_field(b, wm, rt, m, "value", 15);
            w_i64_const(b, JS_TRUE); w_local_set(b, 18);
            error_field(b, wm, rt, m, "enumerable", 18); error_field(b, wm, rt, m, "configurable", 18);
            error_field(b, wm, rt, m, "writable", 18);
            w_global_get(b, rt.g_arg_sp); w_local_set(b, 11);
            for k in 3 {
                w_local_get(b, 11); w_local_get(b, if k == 0 { 1 } else { 15 + k }); w_i64_store(b, 8 * k);
            }
            w_local_get(b, 11); w_i32_const(b, 24); w_i32_add(b); w_global_set(b, rt.g_arg_sp);
            w_i32_const(b, BI_OBJ_DEFINE_PROP); w_i64_const(b, JS_UNDEF); w_local_get(b, 11); w_i32_const(b, 3); w_i64_const(b, JS_UNDEF);
            w_call(b, rt.fn_call_builtin); w_drop(b); w_local_get(b, 11); w_global_set(b, rt.g_arg_sp);
        w_else(b);
            w_local_get(b, 1); w_local_get(b, 16); w_local_get(b, 15); w_i32_const(b, 1); w_call(b, rt.fn_prop_set); w_drop(b);
        w_end(b);
        w_i64_const(b, JS_UNDEF); w_return(b);
    w_end(b);
}

fn error_builtins(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&) {
    error_stack(b, wm, rt, m);
    w_bi_case(b, BI_ERR_IS_ERROR);
        w_bi_arg(b, 0); w_local_set(b, 15);
        w_i64_const(b, JS_TRUE); w_i64_const(b, JS_FALSE); error_brand(b, 15); w_select(b); w_return(b);
    w_end(b);
    w_bi_case(b, BI_ERR_TO_STRING);
        w_is_objlike_local(b, 1); w_i32_eqz(b);
        w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Invalid Error receiver"); w_end(b);
        for k in 2 {
            w_local_get(b, 1); w_push_static_str_atom(b, wm, rt, m, if k == 0 { ATOM_NAME } else { ATOM_MESSAGE });
            w_call(b, rt.fn_prop_get); w_local_tee(b, 15 + k); w_i64_const(b, JS_UNDEF); w_i64_eq(b);
            w_if(b, WT_VOID);
                if k == 0 { w_push_static_str(b, wm, rt, m, "Error"); }
                else { w_push_static_str_atom(b, wm, rt, m, ATOM_EMPTY); }
                w_local_set(b, 15 + k);
            w_else(b); w_local_get(b, 15 + k); rx_string(b, wm, rt, m, 15 + k); w_end(b);
        }
        for k in 2 {
            w_local_get(b, 15 + k); w_i32_wrap_i64(b); w_i32_load(b, 0); w_i32_eqz(b);
            w_if(b, WT_VOID); w_local_get(b, 16 - k); w_return(b); w_end(b);
        }
        w_local_get(b, 15); w_push_static_str(b, wm, rt, m, ": "); w_call(b, rt.fn_str_concat);
        w_local_get(b, 16); w_call(b, rt.fn_str_concat); w_return(b);
    w_end(b);
    w_local_get(b, 0); w_i32_const(b, BI_ERR_CTOR); w_i32_sub(b); w_i32_const(b, 6); w_i32_le_u(b);
    w_is_op(b, BI_SUPPRESSED_ERROR); w_i32_or(b); w_is_op(b, BI_AGGREGATE_ERROR); w_i32_or(b);
    w_if(b, WT_VOID);
        let protos: i64[7] = [rt.g_err_proto, rt.g_type_err_proto, rt.g_ref_err_proto, rt.g_range_err_proto, rt.g_syntax_err_proto, rt.g_uri_err_proto, rt.g_eval_err_proto];
        for i in 7 { w_bi_case(b, BI_ERR_CTOR + i); w_global_get(b, protos[i]); w_local_set(b, 9); w_end(b); }
        w_bi_case(b, BI_AGGREGATE_ERROR); w_global_get(b, rt.g_aggregate_proto); w_local_set(b, 9); w_end(b);
        w_bi_case(b, BI_SUPPRESSED_ERROR); w_global_get(b, rt.g_suppressed_proto); w_local_set(b, 9); w_end(b);
        w_has_tag_local(b, 4, TAG_FN);
        w_if(b, WT_VOID);
            w_local_get(b, 4); w_push_static_str_atom(b, wm, rt, m, ATOM_PROTOTYPE); w_call(b, rt.fn_prop_get); w_local_set(b, 15);
            w_is_objlike_local(b, 15); w_if(b, WT_VOID); w_local_get(b, 15); w_i32_wrap_i64(b); w_local_set(b, 9); w_end(b);
        w_end(b);
        w_local_get(b, 9); w_call(b, rt.fn_new_obj); w_local_tee(b, 19); w_i32_wrap_i64(b); w_local_set(b, 10);
        w_error_data(b, rt, 10);
        w_bi_arg(b, 0); w_local_set(b, 16);
        w_bi_arg(b, 1); w_local_set(b, 17);
        w_bi_case(b, BI_AGGREGATE_ERROR);
            w_local_get(b, 17); w_local_set(b, 16); w_bi_arg(b, 2); w_local_set(b, 17);
        w_end(b);
        w_bi_case(b, BI_SUPPRESSED_ERROR); w_bi_arg(b, 2); w_local_set(b, 16); w_end(b);
        w_local_get(b, 16); w_i64_const(b, JS_UNDEF); w_i64_ne(b);
        w_if(b, WT_VOID);
            w_local_get(b, 16); rx_string(b, wm, rt, m, 16); error_field(b, wm, rt, m, "message", 16);
        w_end(b);
        w_bi_case(b, BI_SUPPRESSED_ERROR);
            w_bi_arg(b, 0); w_local_set(b, 16); error_field(b, wm, rt, m, "error", 16);
            error_field(b, wm, rt, m, "suppressed", 17);
        w_else(b);
            w_is_objlike_local(b, 17);
            w_if(b, WT_VOID);
                w_push_static_str(b, wm, rt, m, "cause"); w_local_get(b, 17); w_call(b, rt.fn_in); w_i64_const(b, JS_TRUE); w_i64_eq(b);
                w_if(b, WT_VOID);
                    w_local_get(b, 17); w_push_static_str(b, wm, rt, m, "cause"); w_call(b, rt.fn_prop_get); w_local_set(b, 16);
                    error_field(b, wm, rt, m, "cause", 16);
                w_end(b);
            w_end(b);
            w_bi_case(b, BI_AGGREGATE_ERROR);
                w_bi_arg(b, 0); w_call(b, rt.fn_iter_to_arr); w_local_set(b, 16); error_field(b, wm, rt, m, "errors", 16);
            w_end(b);
        w_end(b);
        w_local_get(b, 19); w_return(b);
    w_end(b);
}
