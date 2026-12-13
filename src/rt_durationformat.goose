// ECMA-402 DurationFormat uses Temporal's validated duration record.
// Options through fractionalDigits occupy the first 24 slots. The list
// pattern, width, last displayed unit and clock separator follow them.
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
import rt_instant;
import rt_listformat;

fn df_name(k: i64) -> const u8[:] {
    let names: const u8[:][24] = ["locale","numberingSystem","style",
        "years","yearsDisplay","months","monthsDisplay","weeks","weeksDisplay","days","daysDisplay",
        "hours","hoursDisplay","minutes","minutesDisplay","seconds","secondsDisplay",
        "milliseconds","millisecondsDisplay","microseconds","microsecondsDisplay","nanoseconds","nanosecondsDisplay","fractionalDigits"];
    return names[k];
}

fn df_unit(k: i64) -> const u8[:] {
    let units: const u8[:][10] = ["year","month","week","day","hour","minute","second","millisecond","microsecond","nanosecond"];
    return units[k];
}

fn df_numeric(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&, value: i64) {
    loc_match(b, wm, rt, m, value, "numeric"); loc_match(b, wm, rt, m, value, "2-digit"); w_i32_or(b);
}

fn df_options(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&) {
    let styles: const u8[:][4] = ["long","short","narrow","digital"];
    let sizes: const u8[:][5] = ["long","short","narrow","numeric","2-digit"];
    let displays: const u8[:][2] = ["always","auto"];
    w_local_get(b, 17); loc_alias(b, rt, 23); w_local_set(b, 44);
    w_local_get(b, 17); loc_alias(b, rt, 19); w_local_set(b, 45);
    nf_preferences(b, wm, rt, m);
    intl_choice(b, wm, rt, m, "style", styles[..], 21); intl_default(b, wm, rt, m, 21, "short");
    w_local_get(b, 8); w_local_get(b, 17); w_i64_store(b, 0);
    w_local_get(b, 8); w_local_get(b, 20); w_i64_store(b, 8);
    w_local_get(b, 8); w_local_get(b, 21); w_i64_store(b, 16);
    loc_match(b, wm, rt, m, 21, "digital"); w_local_set(b, 5);
    w_local_get(b, 44); w_i64_eqz(b); w_if(b, WT_VOID);
        w_push_static_str(b, wm, rt, m, "en"); loc_alias(b, rt, 23); w_local_set(b, 44);
    w_end(b);
    w_local_get(b, 8); w_local_get(b, 44); loc_alias(b, rt, 24); w_i64_store(b, 192);
    w_local_get(b, 8); w_local_get(b, 45); w_i64_eqz(b);
    w_if(b, WT_I64); w_push_static_str(b, wm, rt, m, ":");
    w_else(b); w_local_get(b, 45); w_i32_const(b, 4); w_call(b, rt.fn_loc_field); w_end(b);
    w_i64_store(b, 208);
    for j in 4 {
        loc_match(b, wm, rt, m, 21, styles[j]); w_if(b, WT_VOID);
            w_local_get(b, 8); w_i32_const(b, if j == 3 { 28 } else { 24 + j * 4 }); w_i32_store(b, 200);
        w_end(b);
    }
    rx_const(b, 6, 0); rx_const(b, 7, 9);
    for k in 10 {
        let slot = 3 + 2 * k;
        let n = if k < 4 { 3 } else if k < 7 { 5 } else { 4 };
        intl_choice(b, wm, rt, m, df_name(slot), sizes[0..n], 22);
        nf_undefined(b, 22); w_local_tee(b, 10); w_if(b, WT_VOID);
            w_local_get(b, 5); w_local_get(b, 6); w_i32_or(b);
            w_if(b, WT_VOID);
                w_push_static_str(b, wm, rt, m, if k < 4 { "short" } else { "numeric" }); w_local_set(b, 22);
                if k >= 4 && k <= 6 { rx_const(b, 10, 0); }
            w_else(b); w_local_get(b, 21); w_local_set(b, 22); w_end(b);
        w_end(b);
        df_numeric(b, wm, rt, m, 22); w_local_set(b, 11);
        if k >= 7 {
            w_local_get(b, 11); w_if(b, WT_VOID);
                rx_const(b, 10, 1);
                rx_eq(b, 7, 9); w_if(b, WT_VOID); rx_const(b, 7, k - 1); w_end(b);
            w_end(b);
        }
        intl_choice(b, wm, rt, m, df_name(slot + 1), displays[..], 23);
        nf_undefined(b, 23); w_if(b, WT_VOID);
            w_push_static_str(b, wm, rt, m, "auto"); w_push_static_str(b, wm, rt, m, "always");
            w_local_get(b, 10); w_select(b); w_local_set(b, 23);
        w_end(b);
        if k >= 7 {
            loc_match(b, wm, rt, m, 23, "always"); w_local_get(b, 11); w_i32_and(b);
            w_if(b, WT_VOID); big_error(b, wm, rt, m, 3, "Fractional unit cannot display separately"); w_end(b);
        }
        w_local_get(b, 6); w_if(b, WT_VOID);
            rx_eq(b, 11, 0); w_if(b, WT_VOID); big_error(b, wm, rt, m, 3, "Expected numeric duration unit"); w_end(b);
            if k == 5 || k == 6 { w_push_static_str(b, wm, rt, m, "2-digit"); w_local_set(b, 22); }
        w_end(b);
        w_local_get(b, 11); w_local_set(b, 6);
        for j in 2 { w_local_get(b, 8); w_local_get(b, 22 + j); w_i64_store(b, (slot + j) * 8); }
    }
    rx_store(b, 8, 204, 7);
    intl_get(b, wm, rt, m, "fractionalDigits", 22); w_drop(b); nf_integer(b, wm, rt, m, 22, 0, 9);
    w_local_get(b, 8); w_local_get(b, 22); w_i64_store(b, 184);
}

fn df_option(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&, name: const u8[:], value: i64) {
    w_local_get(b, 15); w_i32_wrap_i64(b); w_push_static_str(b, wm, rt, m, name);
    w_local_get(b, value); w_i32_const(b, PDF_DEFAULT); w_call(b, rt.fn_prop_def_raw);
}

// Format a single unit with a null-prototype options bag. Keep the
// literal inside a unit distinct from separators between units.
fn df_item(wm: WasmModule&, rt: RtPlan&, m: Model&) {
    var b: u8[>..] = [];
    w_i32_const(b, 0); w_call(b, rt.fn_new_obj); w_local_set(b, 15);
    w_local_get(b, 2); w_i64_load(b, 0); w_local_set(b, 16);
    w_local_get(b, 2); w_i64_load(b, 8); w_local_set(b, 17);
    df_option(b, wm, rt, m, "numberingSystem", 17);
    w_local_get(b, 2); w_local_get(b, 0); w_i32_const(b, 4); w_i32_shl(b); w_i32_add(b); w_i64_load(b, 24); w_local_set(b, 18);
    df_numeric(b, wm, rt, m, 18); w_if(b, WT_VOID);
        w_i64_const(b, JS_FALSE); w_local_set(b, 17); df_option(b, wm, rt, m, "useGrouping", 17);
        loc_match(b, wm, rt, m, 18, "2-digit"); w_if(b, WT_VOID);
            nf_set_int(b, 17, 2); df_option(b, wm, rt, m, "minimumIntegerDigits", 17);
        w_end(b);
    w_else(b);
        w_push_static_str(b, wm, rt, m, "unit"); w_local_set(b, 17); df_option(b, wm, rt, m, "style", 17);
        df_option(b, wm, rt, m, "unit", 4); df_option(b, wm, rt, m, "unitDisplay", 18);
    w_end(b);
    w_local_get(b, 3); w_if(b, WT_VOID);
        w_local_get(b, 2); w_i64_load(b, 184); w_local_set(b, 17);
        nf_undefined(b, 17); w_if(b, WT_VOID); nf_set_int(b, 17, 9);
        w_else(b); df_option(b, wm, rt, m, "minimumFractionDigits", 17); w_end(b);
        df_option(b, wm, rt, m, "maximumFractionDigits", 17);
        w_push_static_str(b, wm, rt, m, "trunc"); w_local_set(b, 17); df_option(b, wm, rt, m, "roundingMode", 17);
    w_end(b);
    w_builtin_pair(b, rt, BI_NF_CTOR, 16, 15, 5); w_i32_wrap_i64(b); w_i32_load(b, 24); w_local_set(b, 6);
    w_i32_const(b, 1); w_i32_const(b, 4); w_call(b, rt.fn_new_arr);
    w_local_get(b, 6); w_local_get(b, 1); w_call(b, rt.fn_nf_decimal); w_local_get(b, 6); w_call(b, rt.fn_nf_round);
    w_i64_const(b, 0); w_call(b, rt.fn_nf_emit); w_local_set(b, 19);
    w_arraylike_length(b, wm, rt, m, 19); w_local_set(b, 7); rx_const(b, 5, 0);
    big_loop(b, 5, 7);
        w_dense_item(b, 19, 5); w_i32_wrap_i64(b); w_push_static_str(b, wm, rt, m, "unit");
        w_local_get(b, 4); w_i32_const(b, PDF_DEFAULT); w_call(b, rt.fn_prop_def_raw);
    big_next(b, 5);
    w_local_get(b, 19);
    wm_set_func_body(wm, rt.fn_df_item, 10, 5, 0, b[..]);
}

// Sum at nanosecond precision before constructing a decimal with a power
// of ten scale. A binary64 division here can change the last digit.
fn df_fraction(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&, k: i64) {
    w_ns_scale(b, rt, 0); w_local_set(b, 13);
    for j in 10 - k {
        w_local_get(b, 13);
        if j != 0 { w_ns_scale(b, rt, 1000); w_call(b, rt.fn_big_mul); }
        w_local_get(b, 7); w_f64_load(b, (j + k) * 8); w_f64_abs(b); w_call(b, rt.fn_big_number); w_i32_wrap_i64(b);
        w_call(b, rt.fn_big_add); w_local_set(b, 13);
    }
    w_local_get(b, 13); w_big_tag(b); w_call(b, rt.fn_to_str);
    w_push_static_str(b, wm, rt, m, if k == 6 { "e-9" } else if k == 7 { "e-6" } else { "e-3" });
    w_call(b, rt.fn_str_concat); w_local_set(b, 15);
    w_local_get(b, 9); w_if(b, WT_VOID);
        w_push_static_str(b, wm, rt, m, "-"); w_local_get(b, 15); w_call(b, rt.fn_str_concat); w_local_set(b, 15);
    w_end(b);
}

fn df_collect(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&) {
    // At most ten lists of parts, each with a flag for whether it
    // continues a digital time. A minus sign belongs to the first only.
    rx_load(b, 8, 204, 12);
    w_i32_const(b, 160); w_call(b, rt.fn_alloc); w_local_set(b, 10);
    rx_const(b, 5, 0); rx_const(b, 6, 0); rx_const(b, 11, 0);
    for k in 10 {
        w_block(b, WT_VOID);
            w_local_get(b, 12); w_i32_const(b, k); w_i32_lt_u(b); w_br_if(b, 0);
            w_local_get(b, 7); w_f64_load(b, k * 8); w_f64_abs(b); w_local_tee(b, 50); w_f64_const(b, 0.0); w_f64_ne(b);
            nf_opt_is(b, wm, rt, m, 8, 4 + k * 2, "always"); w_i32_or(b);
            if k == 5 {
                nf_opt_is(b, wm, rt, m, 8, 16, "always");
                for j in 4 {
                    w_local_get(b, 7); w_f64_load(b, 48 + j * 8); w_f64_const(b, 0.0); w_f64_ne(b); w_i32_or(b);
                }
                w_local_get(b, 6); w_i32_and(b); w_i32_or(b);
            }
            if k >= 6 && k < 9 {
                w_i32_const(b, 0);
                for j in 9 - k {
                    w_local_get(b, 7); w_f64_load(b, (k + j + 1) * 8); w_f64_const(b, 0.0); w_f64_ne(b); w_i32_or(b);
                }
                rx_eq(b, 12, k); w_i32_and(b); w_i32_or(b);
            }
            w_i32_eqz(b); w_br_if(b, 0);
            w_local_get(b, 50); w_f64_neg(b); w_local_get(b, 50); w_local_get(b, 9); w_select(b);
            w_call(b, rt.fn_box_f64); w_local_set(b, 15);
            rx_const(b, 14, 0);
            if k >= 6 && k < 9 {
                rx_eq(b, 12, k); w_local_tee(b, 14); w_if(b, WT_VOID); df_fraction(b, wm, rt, m, k); w_end(b);
            }
            w_local_get(b, 10); w_local_get(b, 5); w_i32_const(b, 4); w_i32_shl(b); w_i32_add(b); w_local_set(b, 13);
            rx_store(b, 13, 8, 6);
            w_local_get(b, 13); w_i32_const(b, k); w_local_get(b, 15); w_local_get(b, 8); w_local_get(b, 14);
            w_push_static_str(b, wm, rt, m, df_unit(k)); w_call(b, rt.fn_df_item); w_i64_store(b, 0);
            rx_const(b, 9, 0); rx_step(b, 5, 1);
            rx_eq(b, 6, 0); w_if(b, WT_VOID); rx_step(b, 11, 1); w_end(b);
            w_local_get(b, 8); w_i64_load(b, 24 + k * 16); w_local_set(b, 16);
            df_numeric(b, wm, rt, m, 16); w_local_set(b, 6);
        w_end(b);
    }
}

fn df_render(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&) {
    w_is_op(b, BI_DF_PARTS); w_local_tee(b, 0);
    w_if(b, WT_I64); w_i32_const(b, 8); w_call(b, rt.fn_new_arr);
    w_else(b); w_push_static_str_atom(b, wm, rt, m, ATOM_EMPTY); w_end(b); w_local_set(b, 1);
    w_i64_const(b, 0); w_local_set(b, 4);
    w_local_get(b, 8); w_i64_load(b, 192); w_local_set(b, 21); rx_load(b, 8, 200, 6);
    rx_const(b, 7, 0); rx_const(b, 12, 0);
    big_loop(b, 7, 5);
        w_local_get(b, 10); w_i32_load(b, 8); w_if(b, WT_VOID);
            w_local_get(b, 8); w_i64_load(b, 208); nf_part(b, wm, rt, m, "literal");
        w_else(b);
            w_local_get(b, 12); w_if(b, WT_VOID);
                lf_separator(b, rt, 21, 6, 12, 11);
                w_local_tee(b, 22); w_i32_wrap_i64(b); w_i32_load(b, 0);
                w_if(b, WT_VOID); w_local_get(b, 22); nf_part(b, wm, rt, m, "literal"); w_end(b);
            w_end(b);
            rx_step(b, 12, 1);
        w_end(b);
        w_local_get(b, 10); w_i64_load(b, 0); w_local_set(b, 19);
        w_arraylike_length(b, wm, rt, m, 19); w_local_set(b, 14); rx_const(b, 13, 0);
        big_loop(b, 13, 14);
            w_dense_item(b, 19, 13); w_local_set(b, 18);
            w_local_get(b, 0); w_if(b, WT_VOID);
                w_local_get(b, 1); w_local_get(b, 18); w_call(b, rt.fn_arr_push); w_drop(b);
            w_else(b);
                w_local_get(b, 1); nf_range_value(b, wm, rt, m, 18, "value"); w_call(b, rt.fn_str_concat); w_local_set(b, 1);
            w_end(b);
        big_next(b, 13);
        rx_step(b, 10, 16);
    big_next(b, 7);
    w_local_get(b, 1);
}

fn emit_durationformat(wm: WasmModule&, rt: RtPlan&, m: Model&) {
    df_item(wm, rt, m);
    var b: u8[>..] = [];
    w_bi_case(b, BI_DF_SUPPORTED);
        intl_arguments(b, wm, rt, m); intl_match(b, wm, rt, m, 10, true);
    w_end(b);
    w_is_op(b, BI_DURATION_LOCALE); w_is_op(b, BI_DF_CTOR); w_i32_or(b);
    w_if(b, WT_VOID);
        w_bi_case(b, BI_DURATION_LOCALE);
            w_collection_brand(b, wm, rt, m, OK_DURATION); w_local_get(b, 9); w_local_set(b, 12);
        w_else(b);
            nf_undefined(b, 4); w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "DurationFormat requires new"); w_end(b);
        w_end(b);
        intl_create(b, wm, rt, m, rt.g_df_proto, OK_DF, 216);
        intl_arguments(b, wm, rt, m); w_is_objlike_local(b, 16); w_i32_eqz(b);
        w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Expected options object"); w_end(b);
        intl_match(b, wm, rt, m, 10, false); df_options(b, wm, rt, m);
        w_bi_case(b, BI_DF_CTOR); w_local_get(b, 19); w_return(b); w_end(b);
    w_else(b);
        w_collection_brand(b, wm, rt, m, OK_DF); rx_load(b, 9, 24, 8);
        w_bi_case(b, BI_DF_RESOLVED);
            w_global_get(b, rt.g_obj_proto); w_call(b, rt.fn_new_obj); w_local_set(b, 19);
            for k in 24 {
                w_local_get(b, 8); w_i64_load(b, k * 8); w_local_set(b, 18);
                nf_undefined(b, 18); w_i32_eqz(b); w_if(b, WT_VOID);
                    loc_data_field(b, wm, rt, m, df_name(k), 18);
                w_end(b);
            }
            w_local_get(b, 19); w_return(b);
        w_end(b);
        w_bi_arg(b, 0); w_local_set(b, 15); w_builtin_one(b, rt, BI_DURATION_FROM, 15, 11);
        w_i32_wrap_i64(b); w_local_set(b, 12);
    w_end(b);
    rx_load(b, 12, 24, 7); w_local_get(b, 12); w_i32_load(b, 28); w_i32_const(b, 0); w_i32_lt_s(b); w_local_set(b, 9);
    df_collect(b, wm, rt, m); df_render(b, wm, rt, m);
    wm_set_func_body(wm, rt.fn_df, 10, 35, 1, b[..]);
}
