// RelativeTimeFormat shares NumberFormat's rounding, localized digits,
// grouping and parts, and the cardinal rules used by PluralRules.
import model;
import wasm_enc;
import rt_layout;
import rt_core;
import rt_obj;
import rt_collection;
import rt_bigint;
import rt_regex;
import rt_pattern;
import rt_intl;
import rt_locale;
import rt_numberformat;
import rt_plural;

fn rtf_options(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&) {
    let styles: const u8[:][3] = ["long","short","narrow"];
    let numeric: const u8[:][2] = ["always","auto"];
    w_local_get(b, 8); w_local_get(b, 17); loc_alias(b, rt, 27); w_i64_store(b, 40);
    w_local_get(b, 17); w_i32_const(b, 25); w_call(b, rt.fn_loc_lookup); w_local_tee(b, 18); w_i64_eqz(b);
    w_if(b, WT_VOID); w_push_static_str(b, wm, rt, m, "en"); w_local_set(b, 18); w_end(b);
    w_local_get(b, 18); loc_alias(b, rt, 25); w_i32_wrap_i64(b); w_local_set(b, 6);
    rx_const(b, 7, 0); w_local_get(b, 8); pr_rule(b, rt, 6, 7); w_i32_store(b, 48);
    nf_preferences(b, wm, rt, m);
    intl_choice(b, wm, rt, m, "style", styles[..], 21); intl_default(b, wm, rt, m, 21, "long");
    intl_choice(b, wm, rt, m, "numeric", numeric[..], 22); intl_default(b, wm, rt, m, 22, "always");
    let values: i64[4] = [17,21,22,20];
    for k in 4 { w_local_get(b, 8); w_local_get(b, values[k]); w_i64_store(b, k * 8); }
    for k in 3 {
        loc_match(b, wm, rt, m, 21, styles[k]); w_if(b, WT_VOID);
            w_local_get(b, 8); w_i32_const(b, k * 8); w_i32_store(b, 36);
        w_end(b);
    }
    w_i32_const(b, 0); w_call(b, rt.fn_new_obj); w_local_set(b, 18);
    w_local_get(b, 18); w_i32_wrap_i64(b); w_push_static_str(b, wm, rt, m, "numberingSystem");
    w_local_get(b, 20); w_i32_const(b, PDF_DEFAULT); w_call(b, rt.fn_prop_def_raw);
    w_local_get(b, 8); w_builtin_pair(b, rt, BI_NF_CTOR, 17, 18, 5);
    w_i32_wrap_i64(b); w_i32_load(b, 24); w_i32_store(b, 32);
}

fn rtf_unit(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&) {
    w_bi_arg(b, 0); w_call(b, rt.fn_to_num); w_local_set(b, 50);
    w_bi_arg(b, 1); rx_string(b, wm, rt, m, 16);
    w_local_get(b, 50); w_f64_abs(b); w_f64_const(b, 1.7976931348623157e308); w_f64_le(b); w_i32_eqz(b);
    w_if(b, WT_VOID); big_error(b, wm, rt, m, 3, "Non-finite relative time"); w_end(b);
    let singular: const u8[:][8] = ["second","minute","hour","day","week","month","quarter","year"];
    let plural: const u8[:][8] = ["seconds","minutes","hours","days","weeks","months","quarters","years"];
    w_block(b, WT_VOID);
    for j in 8 {
        loc_match(b, wm, rt, m, 16, singular[j]); loc_match(b, wm, rt, m, 16, plural[j]); w_i32_or(b);
        w_if(b, WT_VOID);
            w_push_static_str(b, wm, rt, m, singular[j]); w_local_set(b, 16);
            w_local_get(b, 8); w_i64_load(b, 40); w_local_get(b, 8); w_i32_load(b, 36); w_i32_const(b, j); w_i32_add(b);
            w_call(b, rt.fn_loc_field); loc_alias(b, rt, 28); w_local_set(b, 17);
            w_br(b, 1);
        w_end(b);
    }
    big_error(b, wm, rt, m, 3, "Invalid relative time unit"); w_end(b);
}

fn rtf_literal(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&, value: i64, done: bool) {
    w_local_get(b, value); w_i32_wrap_i64(b); w_i32_load(b, 0); w_if(b, WT_VOID);
        w_local_get(b, value); nf_part(b, wm, rt, m, "literal");
        if done { w_local_get(b, 1); w_return(b); }
    w_end(b);
}

fn emit_relative(wm: WasmModule&, rt: RtPlan&, m: Model&) {
    var b: u8[>..] = [];
    let fields: const u8[:][4] = ["locale","style","numeric","numberingSystem"];
    w_bi_case(b, BI_RTF_SUPPORTED);
        intl_arguments(b, wm, rt, m); intl_match(b, wm, rt, m, 27, true);
    w_end(b);
    w_bi_case(b, BI_RTF_CTOR);
        nf_undefined(b, 4); w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "RelativeTimeFormat requires new"); w_end(b);
        intl_create(b, wm, rt, m, rt.g_rtf_proto, OK_RTF, 208);
        intl_arguments(b, wm, rt, m); intl_match(b, wm, rt, m, 27, false);
        rtf_options(b, wm, rt, m);
    intl_resolve(b, wm, rt, m, BI_RTF_CTOR, OK_RTF, fields[..]);
    rtf_unit(b, wm, rt, m);
    w_is_op(b, BI_RTF_PARTS); w_local_tee(b, 0);
    w_if(b, WT_I64); w_i32_const(b, 6); w_call(b, rt.fn_new_arr);
    w_else(b); w_push_static_str_atom(b, wm, rt, m, ATOM_EMPTY); w_end(b); w_local_set(b, 1);
    w_i64_const(b, 0); w_local_set(b, 4);
    nf_opt_is(b, wm, rt, m, 8, 2, "auto");
    w_local_get(b, 50); w_f64_abs(b); w_f64_const(b, 2.0); w_f64_le(b); w_i32_and(b);
    w_local_get(b, 50); w_local_get(b, 50); w_f64_trunc(b); w_f64_eq(b); w_i32_and(b);
    w_if(b, WT_VOID);
        w_local_get(b, 17); w_local_get(b, 50); w_i32_trunc_sat_f64_s(b); w_i32_const(b, 2); w_i32_add(b);
        w_call(b, rt.fn_loc_field); w_local_set(b, 18); rtf_literal(b, wm, rt, m, 18, true);
    w_end(b);
    rx_load(b, 8, 32, 7);
    w_local_get(b, 50); w_f64_abs(b); w_call(b, rt.fn_box_f64); w_call(b, rt.fn_nf_decimal);
    w_local_get(b, 7); w_call(b, rt.fn_nf_round); w_local_tee(b, 6);
    w_local_get(b, 8); w_i32_load(b, 48); w_call(b, rt.fn_plural_category); w_i32_const(b, 2); w_i32_mul(b);
    w_i32_const(b, 17); w_i32_const(b, 5); w_local_get(b, 50); w_i64_reinterpret_f64(b); w_i64_const(b, 0); w_i64_lt_s(b);
    w_select(b); w_i32_add(b); w_local_set(b, 5);
    w_local_get(b, 17); w_local_get(b, 5); w_call(b, rt.fn_loc_field); w_local_set(b, 18); rtf_literal(b, wm, rt, m, 18, false);
    w_local_get(b, 17); rx_add(b, 5, 1); w_call(b, rt.fn_loc_field); w_local_set(b, 18);
    loc_match(b, wm, rt, m, 18, "~"); w_if(b, WT_VOID); w_local_get(b, 1); w_return(b); w_end(b);
    w_local_get(b, 0); w_if(b, WT_VOID); w_arraylike_length(b, wm, rt, m, 1); w_local_set(b, 10); w_end(b);
    w_local_get(b, 0); w_local_get(b, 1); w_local_get(b, 7); w_local_get(b, 6); w_i64_const(b, 0);
    w_call(b, rt.fn_nf_emit); w_local_set(b, 1);
    w_local_get(b, 0); w_if(b, WT_VOID);
        w_arraylike_length(b, wm, rt, m, 1); w_local_set(b, 11);
        big_loop(b, 10, 11);
            w_dense_item(b, 1, 10); w_i32_wrap_i64(b); w_push_static_str(b, wm, rt, m, "unit");
            w_local_get(b, 16); w_i32_const(b, PDF_DEFAULT); w_call(b, rt.fn_prop_def_raw);
        big_next(b, 10);
    w_end(b);
    rtf_literal(b, wm, rt, m, 18, false);
    w_local_get(b, 1); wm_set_func_body(wm, rt.fn_rtf, 10, 35, 1, b[..]);
}
