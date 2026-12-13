// A duration retains ten separate integral fields. The exact combined
// day/time length is a BigInt so validation never rounds near 2^53 seconds.
import std;
import model;
import wasm_enc;
import rt_layout;
import rt_core;
import rt_obj;
import rt_collection;
import rt_bigint;
import rt_instant;

fn w_duration_range(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&) {
    w_if(b, WT_VOID); big_error(b, wm, rt, m, 3, "Invalid duration"); w_end(b);
}

fn w_duration_field(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&, k: i64) {
    w_local_tee(b, 15); w_i64_const(b, JS_UNDEF); w_i64_ne(b);
    w_if(b, WT_VOID);
        w_i32_const(b, 1); w_local_set(b, 10);
        w_local_get(b, 15); w_call(b, rt.fn_to_num); w_local_tee(b, 21); w_f64_trunc(b); w_local_get(b, 21); w_f64_ne(b);
        w_local_get(b, 21); w_f64_abs(b); w_f64_const(b, 1.0e26); w_f64_ge(b); w_i32_or(b);
        w_duration_range(b, wm, rt, m);
        w_local_get(b, 21); w_f64_const(b, 0.0); w_f64_add(b); w_local_set(b, 22 + k);
    w_end(b);
}

fn w_duration_bag(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&) {
    let names: const u8[:][10] = ["years", "months", "weeks", "days", "hours", "minutes", "seconds", "milliseconds", "microseconds", "nanoseconds"];
    let order: i64[10] = [3, 4, 8, 7, 5, 1, 9, 6, 2, 0];
    w_bi_arg(b, 0); w_local_set(b, 16);
    w_is_objlike_local(b, 16); w_i32_eqz(b);
    w_if(b, WT_VOID);
        w_has_tag_local(b, 16, TAG_STR); w_duration_range(b, wm, rt, m);
        w_type_error(b, wm, rt, m, "Expected a duration-like object");
    w_end(b);
    w_local_get(b, 16); w_i32_wrap_i64(b); w_i32_load(b, 0); w_i32_const(b, OK_DURATION); w_i32_eq(b);
    w_is_op(b, BI_DURATION_FROM); w_i32_and(b);
    w_if(b, WT_VOID);
        w_local_get(b, 16); w_i32_wrap_i64(b); w_i32_load(b, 24); w_local_set(b, 8);
        for k in 10 { w_local_get(b, 8); w_f64_load(b, k * 8); w_local_set(b, 22 + k); }
    w_else(b);
        for k in order {
            w_local_get(b, 16); w_push_static_str(b, wm, rt, m, names[k]); w_call(b, rt.fn_prop_get);
            w_duration_field(b, wm, rt, m, k);
        }
        w_local_get(b, 10); w_i32_eqz(b);
        w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "No duration fields"); w_end(b);
    w_end(b);
}

fn w_duration_new(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&) {
    // All nonzero components must have a common sign.
    w_i32_const(b, 0); w_local_set(b, 6);
    let scale: i64[7] = [86400000000000, 3600000000000, 60000000000, 1000000000, 1000000, 1000, 1];
    w_ns_scale(b, rt, 0); w_local_set(b, 7);
    for k in 10 {
        w_local_get(b, 22 + k); w_f64_const(b, 0.0); w_f64_ne(b);
        w_if(b, WT_VOID);
            w_i32_const(b, -1); w_i32_const(b, 1); w_local_get(b, 22 + k); w_f64_const(b, 0.0); w_f64_lt(b);
            w_select(b); w_local_set(b, 5);
            w_local_get(b, 6); w_local_get(b, 5); w_i32_add(b); w_i32_eqz(b); w_duration_range(b, wm, rt, m);
            w_local_get(b, 5); w_local_set(b, 6);
            if k < 3 {
                w_local_get(b, 22 + k); w_f64_abs(b); w_f64_const(b, 4294967296.0); w_f64_ge(b);
                w_duration_range(b, wm, rt, m);
            } else {
                w_local_get(b, 7); w_local_get(b, 22 + k); w_call(b, rt.fn_big_number); w_i32_wrap_i64(b);
                if k != 9 { w_ns_scale(b, rt, scale[k - 3]); w_call(b, rt.fn_big_mul); }
                w_call(b, rt.fn_big_add); w_local_set(b, 7);
            }
        w_end(b);
    }
    w_local_get(b, 7); w_local_set(b, 5); big_abs(b, rt, 5);
    w_local_get(b, 5); w_ns_scale(b, rt, 9007199254740992); w_ns_scale(b, rt, 1000000000);
    w_call(b, rt.fn_big_mul); w_call(b, rt.fn_big_cmp); w_i32_const(b, 0); w_i32_ge_s(b); w_duration_range(b, wm, rt, m);
    w_global_get(b, rt.g_duration_proto); w_local_set(b, 9);
    w_bi_case(b, BI_DURATION_CTOR);
        w_local_get(b, 4); w_push_static_str_atom(b, wm, rt, m, ATOM_PROTOTYPE); w_call(b, rt.fn_prop_get); w_local_set(b, 16);
        w_is_objlike_local(b, 16); w_if(b, WT_VOID); w_local_get(b, 16); w_i32_wrap_i64(b); w_local_set(b, 9); w_end(b);
    w_end(b);
    w_i32_const(b, 80); w_call(b, rt.fn_alloc); w_local_set(b, 8);
    for k in 10 { w_local_get(b, 8); w_local_get(b, 22 + k); w_f64_const(b, 0.0); w_f64_add(b); w_f64_store(b, k * 8); }
    w_local_get(b, 9); w_call(b, rt.fn_new_obj); w_local_tee(b, 19); w_i32_wrap_i64(b); w_local_set(b, 9);
    w_local_get(b, 9); w_i32_const(b, OK_DURATION); w_i32_store(b, 0);
    w_local_get(b, 9); w_local_get(b, 8); w_i32_store(b, 24);
    w_local_get(b, 9); w_local_get(b, 6); w_i32_store(b, 28);
    w_local_get(b, 9); w_local_get(b, 7); w_big_tag(b); w_i64_store(b, 32);
    w_local_get(b, 19); w_return(b);
}

fn emit_duration(wm: WasmModule&, rt: RtPlan&, m: Model&) {
    var b: u8[>..] = [];
    w_is_op(b, BI_INSTANT_ADD); w_is_op(b, BI_INSTANT_SUBTRACT); w_i32_or(b);
    w_if(b, WT_VOID);
        w_collection_brand(b, wm, rt, m, OK_INSTANT);
        w_local_get(b, 9); w_i64_load(b, 32); w_local_set(b, 20);
        w_bi_arg(b, 0); w_local_set(b, 15);
        w_builtin_one(b, rt, BI_DURATION_FROM, 15, 11); w_i32_wrap_i64(b); w_local_tee(b, 9); w_i32_load(b, 24); w_local_set(b, 8);
        for k in 4 {
            w_local_get(b, 8); w_f64_load(b, k * 8); w_f64_const(b, 0.0); w_f64_ne(b); w_duration_range(b, wm, rt, m);
        }
        w_is_op(b, BI_INSTANT_ADD); w_if(b, WT_I32);
            w_big_ptr(b, 20); w_local_get(b, 9); w_i32_load(b, 32); w_call(b, rt.fn_big_add);
        w_else(b);
            w_big_ptr(b, 20); w_local_get(b, 9); w_i32_load(b, 32); w_call(b, rt.fn_big_sub);
        w_end(b);
        w_big_tag(b); w_local_set(b, 15); w_timestamp_new(b, wm, rt, m, false);
    w_end(b);
    w_bi_case(b, BI_DURATION_VALUE); w_type_error(b, wm, rt, m, "Cannot coerce a Temporal.Duration"); w_end(b);
    w_bi_case(b, BI_DURATION_CTOR);
        w_local_get(b, 4); w_i64_const(b, JS_UNDEF); w_i64_eq(b);
        w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Temporal.Duration requires new"); w_end(b);
        for k in 10 { w_bi_arg(b, k); w_duration_field(b, wm, rt, m, k); }
    w_else(b);
        w_is_op(b, BI_DURATION_FROM); w_i32_eqz(b);
        w_if(b, WT_VOID);
            w_collection_brand(b, wm, rt, m, OK_DURATION);
            w_local_get(b, 9); w_i32_load(b, 24); w_local_set(b, 8);
            w_bi_case(b, BI_DURATION_SIGN); w_local_get(b, 9); w_i32_load(b, 28); w_f64_convert_i32_s(b); w_call(b, rt.fn_box_f64); w_return(b); w_end(b);
            w_bi_case(b, BI_DURATION_BLANK);
                w_i64_const(b, JS_FALSE); w_i64_const(b, JS_TRUE); w_local_get(b, 9); w_i32_load(b, 28); w_select(b); w_return(b);
            w_end(b);
            w_local_get(b, 0); w_i32_const(b, BI_DURATION_YEARS); w_i32_sub(b); w_local_tee(b, 5); w_i32_const(b, 10); w_i32_lt_u(b);
            w_if(b, WT_VOID);
                w_local_get(b, 8); w_local_get(b, 5); w_i32_const(b, 3); w_i32_shl(b); w_i32_add(b); w_f64_load(b, 0);
                w_call(b, rt.fn_box_f64); w_return(b);
            w_end(b);
            for k in 10 {
                w_local_get(b, 8); w_f64_load(b, k * 8); w_local_set(b, 22 + k);
                w_bi_case(b, BI_DURATION_ABS); w_local_get(b, 22 + k); w_f64_abs(b); w_local_set(b, 22 + k); w_end(b);
                w_bi_case(b, BI_DURATION_NEGATED); w_local_get(b, 22 + k); w_f64_neg(b); w_local_set(b, 22 + k); w_end(b);
            }
        w_end(b);
        w_is_op(b, BI_DURATION_FROM); w_is_op(b, BI_DURATION_WITH); w_i32_or(b);
        w_if(b, WT_VOID); w_duration_bag(b, wm, rt, m); w_end(b);
    w_end(b);
    w_duration_new(b, wm, rt, m);
    wm_set_func_body(wm, rt.fn_duration, 10, 6, 11, b[..]);
}
