// ECMA-402 DateTimeFormat. Locale negotiation and original zone identity
// are retained separately from the calendar and zone used for arithmetic.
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
import rt_calendar;
import rt_timezone;
import rt_instant;
import rt_date;

fn dt_name(idx: i64) -> const u8[:] {
    let names: const u8[:][19] = ["locale", "calendar", "numberingSystem", "timeZone", "hourCycle", "hour12",
        "weekday", "era", "year", "month", "day", "dayPeriod", "hour", "minute", "second", "fractionalSecondDigits",
        "timeZoneName", "dateStyle", "timeStyle"];
    return names[idx];
}

fn dt_zone_name(wm: WasmModule&, rt: RtPlan&) {
    var b: u8[>..] = [];
    w_local_get(b, 0); w_i32_const(b, 1440); w_i32_ge_s(b);
    w_if(b, WT_VOID); w_local_get(b, 0); w_call(b, rt.fn_zone_name); w_return(b); w_end(b);
    w_local_get(b, 0); w_i32_const(b, 60); w_i32_mul(b); w_local_set(b, 14);
    rx_const(b, 5, MEM_TMP_BUF); instant_offset_text(b, true);
    w_i32_const(b, MEM_TMP_BUF); w_i32_const(b, 6); w_call(b, rt.fn_str_alloc);
    wm_set_func_body(wm, rt.fn_dtf_zone, 14, 6, 9, b[..]);
}

fn dt_zone(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&) {
    intl_get(b, wm, rt, m, "timeZone", 22);
    w_if(b, WT_VOID);
        w_local_get(b, 22); rx_string(b, wm, rt, m, 22);
        w_local_get(b, 22); w_i32_wrap_i64(b); w_local_tee(b, 10); w_i32_load8_u(b, 8); w_local_set(b, 11);
        rx_eq(b, 11, 43); rx_eq(b, 11, 45); w_i32_or(b);
        w_if(b, WT_VOID);
            w_local_get(b, 10); w_i32_load(b, 0); w_i32_const(b, 6); w_i32_gt_u(b);
            w_if(b, WT_VOID); big_error(b, wm, rt, m, 3, "Invalid offset"); w_end(b);
            w_local_get(b, 22); w_call(b, rt.fn_zone_offset); w_local_tee(b, 50); w_local_get(b, 50); w_f64_ne(b);
            w_if(b, WT_VOID); big_error(b, wm, rt, m, 3, "Invalid offset"); w_end(b);
            w_local_get(b, 50); w_i32_trunc_sat_f64_s(b); w_local_set(b, 10);
        w_else(b);
            rx_add(b, 10, 8); rx_add(b, 10, 8); w_local_get(b, 10); w_i32_load(b, 0); w_i32_add(b);
            w_call(b, rt.fn_zone_lookup); w_local_tee(b, 10); w_i32_eqz(b);
            w_if(b, WT_VOID); big_error(b, wm, rt, m, 3, "Unknown time zone"); w_end(b);
        w_end(b);
        w_local_get(b, 8); w_i32_const(b, 1); w_i32_store(b, 164);
    w_else(b); rx_const(b, 10, 1440); w_end(b);
    rx_store(b, 8, 152, 10); w_local_get(b, 10); w_call(b, rt.fn_dtf_zone); w_local_set(b, 22);
}

fn dt_choose_calendar(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&, value: i64) {
    w_block(b, WT_VOID);
    for j in CAL_COUNT + 2 {
        let id = calendar_input_id(j);
        loc_match(b, wm, rt, m, value, calendar_input_name(j));
        w_if(b, WT_VOID);
            w_local_get(b, 8); w_i32_const(b, id); w_i32_store(b, 156);
            w_push_static_str(b, wm, rt, m, calendar_name(id)); w_local_set(b, 20); w_br(b, 1);
        w_end(b);
    }
    w_end(b);
}

fn dt_locale(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&) {
    intl_match(b, wm, rt, m, 19, false);
    w_local_get(b, 17); loc_alias(b, rt, 19); w_local_set(b, 38);
    w_local_get(b, 8); w_local_get(b, 38); w_i64_store(b, 168);
    w_local_get(b, 8); w_local_get(b, 17); w_call(b, rt.fn_loc_parts); w_i64_load(b, 16); w_i64_store(b, 184);
    w_push_static_str(b, wm, rt, m, "gregory"); w_local_set(b, 20);
    w_local_get(b, 8); w_i32_const(b, CAL_GREGORY); w_i32_store(b, 156);
    w_local_get(b, 38); w_i32_const(b, 0); w_call(b, rt.fn_loc_field); w_local_set(b, 40);
    dt_choose_calendar(b, wm, rt, m, 40);
    w_local_get(b, 17); loc_alias(b, rt, 10); w_local_tee(b, 21); w_i64_eqz(b);
    w_if(b, WT_VOID); w_push_static_str(b, wm, rt, m, "latn"); w_local_set(b, 21); w_end(b);
    for k in 2 {
        let dst = if k == 0 { 20 } else { 21 };
        for j in 2 {
            if j == 0 {
                w_local_get(b, 5); w_i64_load(b, if k == 0 { 48 } else { 96 }); w_local_tee(b, 40); w_i64_eqz(b); w_i32_eqz(b);
                w_if(b, WT_VOID);
            } else {
                intl_get(b, wm, rt, m, dt_name(k + 1), 40); w_if(b, WT_VOID);
                w_local_get(b, 40); w_i32_const(b, if k == 0 { 5 } else { 11 }); w_call(b, rt.fn_loc_option); w_local_set(b, 40);
            }
            if k == 0 { dt_choose_calendar(b, wm, rt, m, 40); }
            else {
                w_local_get(b, 40); loc_alias(b, rt, 11); w_i64_eqz(b); w_i32_eqz(b);
                w_if(b, WT_VOID); w_local_get(b, 40); w_local_set(b, dst); w_end(b);
            }
            w_end(b);
        }
    }
    w_local_get(b, 8); w_local_get(b, 21); loc_alias(b, rt, 11); w_i64_store(b, 176);
    intl_boolean(b, wm, rt, m, "hour12", 24);
    let hours: const u8[:][4] = ["h11","h12","h23","h24"];
    intl_choice(b, wm, rt, m, "hourCycle", hours[..], 23);
    nf_undefined(b, 24);
    w_if(b, WT_VOID);
        nf_undefined(b, 23); w_if(b, WT_VOID);
            w_local_get(b, 38); w_i32_const(b, 1); w_call(b, rt.fn_loc_field); w_local_set(b, 23);
            w_local_get(b, 5); w_i64_load(b, 72); w_local_tee(b, 40); w_i64_eqz(b); w_i32_eqz(b);
            w_if(b, WT_VOID);
                for name in hours {
                    loc_match(b, wm, rt, m, 40, name); w_if(b, WT_VOID); w_local_get(b, 40); w_local_set(b, 23); w_end(b);
                }
            w_end(b);
        w_end(b);
    w_else(b);
        w_local_get(b, 38); w_i32_const(b, 7); w_i32_const(b, 8);
        w_local_get(b, 24); w_i64_const(b, JS_TRUE); w_i64_eq(b); w_select(b); w_call(b, rt.fn_loc_field); w_local_set(b, 23);
    w_end(b);
    let fields: i64[3] = [48,72,96];
    let opts: i64[3] = [20,23,21];
    let keys: const u8[:][3] = ["ca","hc","nu"];
    for k in 3 {
        w_local_get(b, 5); w_i64_load(b, fields[k]); w_local_get(b, opts[k]); w_call(b, rt.fn_seq);
        if k == 1 { nf_undefined(b, 24); w_i32_and(b); }
        w_if(b, WT_VOID);
            w_local_get(b, 39); w_push_static_str(b, wm, rt, m, keys[k]); w_call(b, rt.fn_loc_join);
            w_local_get(b, opts[k]); w_call(b, rt.fn_loc_join); w_local_set(b, 39);
        w_end(b);
    }
    w_local_get(b, 39); w_i64_eqz(b); w_i32_eqz(b); w_if(b, WT_VOID);
        w_local_get(b, 17); w_push_static_str(b, wm, rt, m, "u"); w_call(b, rt.fn_loc_join);
        w_local_get(b, 39); w_call(b, rt.fn_loc_join); w_local_set(b, 17);
    w_end(b);
    w_i64_const(b, JS_TRUE); w_i64_const(b, JS_FALSE);
    loc_match(b, wm, rt, m, 23, "h11"); loc_match(b, wm, rt, m, 23, "h12"); w_i32_or(b); w_select(b); w_local_set(b, 24);
    dt_zone(b, wm, rt, m);
}

fn dt_components(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&) {
    let widths: const u8[:][3] = ["narrow","short","long"];
    let sizes: const u8[:][2] = ["numeric","2-digit"];
    let months: const u8[:][5] = ["numeric","2-digit","narrow","short","long"];
    let zones: const u8[:][6] = ["short","long","shortOffset","longOffset","shortGeneric","longGeneric"];
    let matchers: const u8[:][2] = ["basic","best fit"];
    let styles: const u8[:][4] = ["full","long","medium","short"];
    for j in 11 {
        let k = 6 + j;
        if k == 6 || k == 7 || k == 11 { intl_choice(b, wm, rt, m, dt_name(k), widths[..], k + 19); }
        else if k == 9 { intl_choice(b, wm, rt, m, dt_name(k), months[..], 28); }
        else if k == 15 {
            intl_get(b, wm, rt, m, dt_name(k), 34); w_drop(b);
            nf_integer(b, wm, rt, m, 34, 1, 3);
        } else if k == 16 { intl_choice(b, wm, rt, m, dt_name(k), zones[..], 35); }
        else { intl_choice(b, wm, rt, m, dt_name(k), sizes[..], k + 19); }
    }
    intl_choice(b, wm, rt, m, "formatMatcher", matchers[..], 18);
    intl_choice(b, wm, rt, m, "dateStyle", styles[..], 36);
    intl_choice(b, wm, rt, m, "timeStyle", styles[..], 37);
    nf_undefined(b, 36); nf_undefined(b, 37); w_i32_and(b);
    w_if(b, WT_VOID);
        // Era and zone names alone do not suppress the default fields.
        nf_undefined(b, 25);
        for j in 8 { nf_undefined(b, 27 + j); w_i32_and(b); }
        w_if(b, WT_VOID);
            w_local_get(b, 8); w_i32_const(b, 1); w_i32_store(b, 160);
            for j in 3 { w_push_static_str(b, wm, rt, m, "numeric"); w_local_set(b, 27 + j); }
        w_end(b);
        // The Date convenience methods require defaults for their own half
        // even when the caller supplied fields from the other half.
        for j in 2 {
            w_is_op(b, BI_DATE_LOCALE_DATE + j);
            if j == 0 { nf_undefined(b, 25); w_i32_and(b); }
            else { nf_undefined(b, 30); nf_undefined(b, 34); w_i32_and(b); w_i32_and(b); }
            for k in 3 { nf_undefined(b, 27 + j * 4 + k); w_i32_and(b); }
            w_if(b, WT_VOID);
                for k in 3 { w_push_static_str(b, wm, rt, m, "numeric"); w_local_set(b, 27 + j * 4 + k); }
            w_end(b);
        }
        nf_undefined(b, 32); w_i32_eqz(b); w_if(b, WT_VOID);
            nf_undefined(b, 31); nf_undefined(b, 33); w_i32_and(b); w_i32_eqz(b);
            w_if(b, WT_VOID); w_push_static_str(b, wm, rt, m, "2-digit"); w_local_set(b, 32); w_end(b);
            nf_undefined(b, 33); w_i32_eqz(b); w_if(b, WT_VOID);
                w_push_static_str(b, wm, rt, m, "2-digit"); w_local_set(b, 33);
            w_end(b);
        w_end(b);
    w_else(b);
        nf_undefined(b, 25);
        for j in 10 { nf_undefined(b, 26 + j); w_i32_and(b); }
        w_i32_eqz(b); w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Cannot mix styles and components"); w_end(b);
    w_end(b);
    for k in 19 {
        w_local_get(b, 8); w_local_get(b, if k == 0 { 17 } else { k + 19 }); w_i64_store(b, k * 8);
    }
    w_local_get(b, 8); w_local_get(b, 38); w_i32_const(b, 9); w_call(b, rt.fn_loc_field);
    loc_alias(b, rt, 20); w_i64_store(b, 200);
}

fn dt_present(b: u8[>..]&, ptr: i64, k: i64) {
    w_local_get(b, ptr); w_i64_load(b, k * 8); w_i64_const(b, JS_UNDEF); w_i64_ne(b);
}

fn emit_date_format(wm: WasmModule&, rt: RtPlan&, m: Model&) {
    dt_zone_name(wm, rt); dt_project(wm, rt, m); dt_value(wm, rt, m); dt_emit(wm, rt, m);
    var b: u8[>..] = [];
    w_bi_case(b, BI_DTF_SUPPORTED);
        intl_arguments(b, wm, rt, m); intl_match(b, wm, rt, m, 19, true);
    w_end(b);
    w_local_get(b, 0); w_i32_const(b, BI_DTF_CTOR); w_i32_le_u(b);
    w_if(b, WT_VOID);
        dt_receiver(b, wm, rt, m);
        intl_create(b, wm, rt, m, rt.g_dtf_proto, OK_DATE_FORMAT, 208);
        intl_arguments(b, wm, rt, m);
        dt_locale(b, wm, rt, m); dt_components(b, wm, rt, m);
        w_bi_case(b, BI_DTF_CTOR);
            intl_chain(b, wm, rt, m, true, OK_DATE_FORMAT, rt.g_dtf_proto); w_local_get(b, 19); w_return(b);
        w_end(b);
        dt_localize(b, wm, rt, m);
    w_end(b);
    w_is_op(b, BI_DTF_FORMAT); w_is_op(b, BI_DTF_RESOLVED); w_i32_or(b);
    w_if(b, WT_VOID); intl_chain(b, wm, rt, m, false, OK_DATE_FORMAT, rt.g_dtf_proto); w_end(b);
    w_collection_brand(b, wm, rt, m, OK_DATE_FORMAT); rx_load(b, 9, 24, 8);
    w_bi_case(b, BI_DTF_RESOLVED);
        w_global_get(b, rt.g_obj_proto); w_call(b, rt.fn_new_obj); w_local_set(b, 19);
        for k in 19 {
            w_local_get(b, 8); w_i64_load(b, k * 8); w_local_set(b, 18);
            nf_undefined(b, 18); w_i32_eqz(b);
            if k == 4 || k == 5 { dt_present(b, 8, 12); dt_present(b, 8, 18); w_i32_or(b); w_i32_and(b); }
            w_if(b, WT_VOID); loc_data_field(b, wm, rt, m, dt_name(k), 18); w_end(b);
        }
        w_local_get(b, 19); w_return(b);
    w_end(b);
    w_bi_case(b, BI_DTF_FORMAT); intl_bound(b, wm, rt, m, BI_DTF_BOUND, 1); w_end(b);
    for k in 5 { w_local_get(b, k); } w_call(b, rt.fn_dtf_value);
    wm_set_func_body(wm, rt.fn_dtf, 10, 35, 1, b[..]);
}

fn dt_set(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&, ptr: i64, k: i64, width: const u8[:]) {
    w_local_get(b, ptr);
    if width.len == 0 { w_i64_const(b, JS_UNDEF); } else { w_push_static_str(b, wm, rt, m, width); }
    w_i64_store(b, k * 8);
}

fn dt_receiver(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&) {
    for k in 10 {
        let op = if k < 3 { BI_DATE_LOCALE + k } else if k == 3 { BI_INSTANT_LOCALE } else if k == 4 { BI_ZONE_LOCALE } else { BI_PLAIN_LOCALE + (k - 5) * PLAIN_STRIDE };
        let kind = if k < 3 { OK_DATE } else if k == 3 { OK_INSTANT } else if k == 4 { OK_ZONED } else { OK_PLAIN_DATE + k - 5 };
        w_bi_case(b, op);
            w_collection_brand(b, wm, rt, m, kind);
            if k < 3 {
                w_local_get(b, 9); w_f64_load(b, 32); w_local_tee(b, 50); w_local_get(b, 50); w_f64_ne(b);
                w_if(b, WT_VOID); w_push_static_str(b, wm, rt, m, "Invalid Date"); w_return(b); w_end(b);
                w_local_get(b, 50); w_i64_reinterpret_f64(b); w_local_set(b, 1);
            }
        w_end(b);
    }
}

fn dt_localize(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&) {
    for k in 2 {
        w_is_op(b, BI_DATE_LOCALE_DATE + k); dt_present(b, 8, 18 - k); w_i32_and(b);
        w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Incompatible date style"); w_end(b);
    }
    for k in 5 {
        if k != 1 {
            w_is_op(b, BI_PLAIN_LOCALE + k * PLAIN_STRIDE);
            dt_present(b, 8, if k == 2 { 17 } else { 18 }); w_i32_and(b);
            w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Incompatible Temporal style"); w_end(b);
        }
    }
    w_bi_case(b, BI_ZONE_LOCALE);
        w_local_get(b, 8); w_i32_load(b, 164);
        w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "ZonedDateTime supplies the time zone"); w_end(b);
        w_local_get(b, 8); w_local_get(b, 1); w_i32_wrap_i64(b); w_i32_load(b, 28); w_i32_store(b, 152);
    w_end(b);
    w_local_get(b, 8); w_local_get(b, 0); w_i32_store(b, 192);
    w_global_get(b, rt.g_arg_sp); w_local_tee(b, 5); w_local_get(b, 1); w_i64_store(b, 0);
    rx_add(b, 5, 8); w_global_set(b, rt.g_arg_sp);
    w_i32_const(b, BI_DTF_BOUND); w_local_get(b, 19); w_local_get(b, 5); w_i32_const(b, 1); w_i64_const(b, JS_UNDEF);
    w_call(b, rt.fn_dtf_value); w_local_get(b, 5); w_global_set(b, rt.g_arg_sp); w_return(b);
}

// Project the original fields into a per-call record. Temporal values only
// expose the components they carry. Styles are expanded after negotiation.
fn dt_fields(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&) {
    rx_load(b, 2, 192, 12);
    w_local_get(b, 2); w_i32_load(b, 160);
    w_if(b, WT_VOID);
        rx_eq(b, 10, OK_INSTANT); rx_eq(b, 10, OK_PLAIN_DATETIME); w_i32_or(b);
        rx_eq(b, 10, OK_PLAIN_TIME); w_i32_or(b); rx_eq(b, 10, OK_ZONED); w_i32_or(b);
        rx_eq(b, 12, BI_DATE_LOCALE_TIME); w_i32_or(b); rx_eq(b, 12, BI_DATE_LOCALE); w_i32_or(b);
        w_if(b, WT_VOID);
            dt_set(b, wm, rt, m, 2, 12, "numeric");
            for k in 2 { dt_set(b, wm, rt, m, 2, 13 + k, "2-digit"); }
        w_end(b);
        rx_eq(b, 12, BI_DATE_LOCALE_TIME); w_if(b, WT_VOID);
            for k in 3 { dt_set(b, wm, rt, m, 2, 8 + k, ""); }
        w_end(b);
        rx_eq(b, 10, OK_ZONED); dt_present(b, 2, 16); w_i32_eqz(b); w_i32_and(b);
        w_if(b, WT_VOID); dt_set(b, wm, rt, m, 2, 16, "short"); w_end(b);
    w_end(b);
    dt_present(b, 2, 17); w_if(b, WT_VOID);
        dt_set(b, wm, rt, m, 2, 10, "numeric");
        nf_opt_is(b, wm, rt, m, 2, 17, "short");
        w_if(b, WT_VOID);
            dt_set(b, wm, rt, m, 2, 8, "2-digit"); dt_set(b, wm, rt, m, 2, 9, "numeric");
        w_else(b);
            dt_set(b, wm, rt, m, 2, 8, "numeric");
            nf_opt_is(b, wm, rt, m, 2, 17, "medium");
            w_if(b, WT_VOID); dt_set(b, wm, rt, m, 2, 9, "short");
            w_else(b); dt_set(b, wm, rt, m, 2, 9, "long"); w_end(b);
            nf_opt_is(b, wm, rt, m, 2, 17, "full");
            w_if(b, WT_VOID); dt_set(b, wm, rt, m, 2, 6, "long"); w_end(b);
        w_end(b);
    w_end(b);
    dt_present(b, 2, 18); w_if(b, WT_VOID);
        dt_set(b, wm, rt, m, 2, 12, "numeric"); dt_set(b, wm, rt, m, 2, 13, "2-digit");
        nf_opt_is(b, wm, rt, m, 2, 18, "short"); w_i32_eqz(b);
        w_if(b, WT_VOID); dt_set(b, wm, rt, m, 2, 14, "2-digit"); w_end(b);
        nf_opt_is(b, wm, rt, m, 2, 18, "long");
        w_if(b, WT_VOID); dt_set(b, wm, rt, m, 2, 16, "short"); w_end(b);
        nf_opt_is(b, wm, rt, m, 2, 18, "full");
        w_if(b, WT_VOID); dt_set(b, wm, rt, m, 2, 16, "long"); w_end(b);
    w_end(b);
    for j in 5 {
        let kind = OK_PLAIN_DATE + j;
        rx_eq(b, 10, kind); w_if(b, WT_VOID);
            for i in 11 {
                let k = 6 + i;
                if k == 16 || (kind == OK_PLAIN_TIME && k < 11) ||
                    (kind != OK_PLAIN_DATETIME && kind != OK_PLAIN_TIME && k >= 11) ||
                    (kind == OK_MONTH_DAY && k < 9) || (kind == OK_YEAR_MONTH && (k == 6 || k == 10)) {
                    dt_set(b, wm, rt, m, 2, k, "");
                }
            }
        w_end(b);
    }
    dt_present(b, 2, 6);
    for j in 10 { dt_present(b, 2, j + 7); w_i32_or(b); }
    w_i32_eqz(b); w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "No matching date fields"); w_end(b);
}

fn dt_project(wm: WasmModule&, rt: RtPlan&, m: Model&) {
    var b: u8[>..] = [];
    w_local_get(b, 2); w_i32_load(b, 156); w_f64_convert_i32_u(b); w_local_set(b, 37);
    w_block(b, WT_VOID);
        w_has_tag_local(b, 1, TAG_OBJ);
        w_if(b, WT_VOID);
            w_local_get(b, 1); w_i32_wrap_i64(b); w_local_tee(b, 9); w_i32_load(b, 0); w_local_set(b, 10);
            rx_eq(b, 10, OK_ZONED); w_if(b, WT_VOID);
                w_local_get(b, 2); w_i32_load(b, 192); w_i32_const(b, BI_ZONE_LOCALE); w_i32_ne(b);
                w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Unexpected ZonedDateTime"); w_end(b);
            w_end(b);
            rx_add(b, 10, -OK_PLAIN_DATE); w_i32_const(b, 4); w_i32_le_u(b);
            rx_eq(b, 10, OK_ZONED); w_i32_or(b);
            w_if(b, WT_VOID);
                rx_load(b, 9, 48, 11);
                w_local_get(b, 11); w_f64_convert_i32_u(b); w_local_get(b, 37); w_f64_ne(b);
                rx_eq(b, 11, CAL_ISO); w_i32_eqz(b); rx_eq(b, 10, OK_YEAR_MONTH); w_i32_or(b);
                rx_eq(b, 10, OK_MONTH_DAY); w_i32_or(b); w_i32_and(b);
                w_if(b, WT_VOID); big_error(b, wm, rt, m, 3, "Incompatible calendars"); w_end(b);
                w_local_get(b, 9); w_f64_load(b, 40); w_local_set(b, 21); w_br(b, 2);
            w_end(b);
            rx_eq(b, 10, OK_INSTANT);
            w_if(b, WT_VOID); w_local_get(b, 9); w_f64_load(b, 40); w_local_set(b, 21); w_br(b, 2); w_end(b);
        w_end(b);
        rx_const(b, 10, 0);
        nf_undefined(b, 1);
        w_if(b, WT_VOID);
            w_i32_const(b, 0); w_i64_const(b, 1000000); w_i32_const(b, MEM_CLOCK_OUT); w_call(b, rt.imp_clock_time_get); w_drop(b);
            w_i32_const(b, MEM_CLOCK_OUT); w_i64_load(b, 0); w_i64_const(b, 1000000); w_i64_div_u(b);
            w_f64_convert_i64_u(b); w_local_set(b, 21);
        w_else(b);
            w_local_get(b, 1); w_call(b, rt.fn_to_num); w_local_set(b, 21); w_date_clip(b);
            w_local_get(b, 21); w_local_get(b, 21); w_f64_ne(b);
            w_if(b, WT_VOID); big_error(b, wm, rt, m, 3, "Invalid date"); w_end(b);
        w_end(b);
    w_end(b);
    dt_fields(b, wm, rt, m);
    w_local_get(b, 10); w_i32_const(b, OK_PLAIN_DATE); w_i32_lt_u(b);
    w_if(b, WT_VOID);
        rx_load(b, 2, 152, 11); zone_offset_ms(b, rt, 11, 21); w_local_set(b, 23);
        w_local_get(b, 3); w_local_get(b, 23); w_f64_const(b, 60000.0); w_f64_div(b); w_i32_trunc_sat_f64_s(b); w_i32_store(b, 32);
        w_local_get(b, 21); w_local_get(b, 23); w_f64_add(b); w_local_set(b, 21);
    w_end(b);
    cal_split(b, rt, 37); cal_year(b, false); w_local_set(b, 24);
    dt_calendar_fields(b, wm, rt, m);
    for k in 8 {
        w_local_get(b, 3); w_local_get(b, 24 + k); w_i32_trunc_sat_f64_s(b); w_i32_store(b, k * 4);
    }
    w_local_get(b, 10); w_i64_extend_i32_u(b);
    wm_set_func_body(wm, rt.fn_dtf_project, 10, 6, 17, b[..]);
}

// Format unsigned integers using the locale's digit repertoire. The
// decimal bytes consumed by nf_run are values 0..9, not ASCII.
fn dt_number(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&, k: i64) {
    rx_const(b, 10, MEM_TMP_BUF + 12); rx_const(b, 11, MEM_TMP_BUF + 12);
    w_loop(b, WT_VOID);
        rx_step(b, 10, -1);
        w_local_get(b, 10); w_local_get(b, 6); w_i32_const(b, 10); w_i32_rem_u(b); w_i32_store8(b, 0);
        rx_step(b, 7, -1);
        w_local_get(b, 6); w_i32_const(b, 10); w_i32_div_u(b); w_local_tee(b, 6);
        w_local_get(b, 7); w_i32_const(b, 0); w_i32_gt_s(b); w_i32_or(b); w_br_if(b, 0);
    w_end(b);
    if k == 8 {
        w_local_get(b, 22); w_i32_const(b, CAL_CHINESE); w_i32_ge_u(b);
        w_if(b, WT_VOID); nf_run(b, wm, rt, m, "relatedYear"); dt_year_name(b, wm, rt, m);
        w_else(b); nf_run(b, wm, rt, m, "year"); w_end(b);
    } else { nf_run(b, wm, rt, m, if k == 15 { "fractionalSecond" } else { dt_name(k) }); }
}

fn dt_label(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&, k: i64) {
    w_local_get(b, 2); w_i64_load(b, 200);
    w_local_get(b, 6); w_i32_const(b, 42); w_i32_const(b, 21); w_i32_const(b, 0);
    nf_opt_is(b, wm, rt, m, 2, k, "short"); w_select(b);
    nf_opt_is(b, wm, rt, m, 2, k, "long"); w_select(b); w_i32_add(b);
    w_call(b, rt.fn_loc_field); nf_part(b, wm, rt, m, dt_name(k));
}

fn dt_date_part(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&, k: i64) {
    dt_present(b, 2, k); w_if(b, WT_VOID);
        w_local_get(b, 5); w_if(b, WT_VOID);
            rx_eq(b, 5, 6); w_if(b, WT_VOID); nf_literal(b, wm, rt, m, ", ");
            w_else(b);
                w_local_get(b, 17); w_if(b, WT_VOID);
                    if k == 8 {
                        w_push_static_str(b, wm, rt, m, ", "); w_push_static_str(b, wm, rt, m, " ");
                        rx_eq(b, 5, 10); w_local_get(b, 18); w_i32_and(b); w_select(b); nf_part(b, wm, rt, m, "literal");
                    } else { nf_literal(b, wm, rt, m, " "); }
                w_else(b); nf_profile(b, rt, 3); nf_part(b, wm, rt, m, "literal"); w_end(b);
            w_end(b);
        w_end(b);
        rx_load(b, 3, (k - 8) * 4, 6);
        if k == 9 { w_local_get(b, 17); w_local_get(b, 23); w_i32_or(b);
            w_if(b, WT_VOID); dt_month_name(b, wm, rt, m); w_else(b); rx_step(b, 6, 1); }
        if k == 8 {
            w_local_get(b, 6); w_i32_const(b, 0); w_i32_le_s(b); w_if(b, WT_VOID);
                w_i32_const(b, 1); w_local_get(b, 6); w_i32_sub(b); w_local_set(b, 6);
            w_end(b);
        }
        rx_const(b, 7, 1);
        nf_opt_is(b, wm, rt, m, 2, k, "2-digit"); w_if(b, WT_VOID);
            rx_const(b, 7, 2);
            if k == 8 { w_local_get(b, 6); w_i32_const(b, 100); w_i32_rem_u(b); w_local_set(b, 6); }
        w_end(b);
        dt_number(b, wm, rt, m, k);
        if k == 9 { w_end(b); }
        rx_const(b, 5, k);
    w_end(b);
}

fn dt_date(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&) {
    dt_present(b, 2, 6); w_if(b, WT_VOID);
        rx_load(b, 3, 28, 6); rx_step(b, 6, 12); dt_label(b, wm, rt, m, 6); rx_const(b, 5, 6);
    w_end(b);
    nf_opt_is(b, wm, rt, m, 2, 9, "narrow"); nf_opt_is(b, wm, rt, m, 2, 9, "short"); w_i32_or(b);
    nf_opt_is(b, wm, rt, m, 2, 9, "long"); w_i32_or(b); w_local_set(b, 17);
    nf_profile(b, rt, 2); w_i32_wrap_i64(b); w_local_tee(b, 19); w_i32_load8_u(b, 8); w_i32_const(b, 109); w_i32_eq(b); w_local_set(b, 18);
    rx_const(b, 20, 0);
    w_loop(b, WT_VOID);
        w_local_get(b, 19); w_local_get(b, 20); w_i32_add(b); w_i32_load8_u(b, 8); w_local_set(b, 21);
        let letters: i64[3] = [121, 109, 100];
        for i in 3 {
            rx_eq(b, 21, letters[i]); w_if(b, WT_VOID); dt_date_part(b, wm, rt, m, 8 + i); w_end(b);
        }
        rx_step(b, 20, 1); w_local_get(b, 20); w_i32_const(b, 3); w_i32_lt_u(b); w_br_if(b, 0);
    w_end(b);
    dt_present(b, 2, 7); w_if(b, WT_VOID);
        w_local_get(b, 5); w_if(b, WT_VOID); nf_literal(b, wm, rt, m, " "); w_end(b);
        w_i32_const(b, 19); w_local_get(b, 3); w_i32_load(b, 0); w_i32_const(b, 0); w_i32_gt_s(b); w_i32_add(b); w_local_set(b, 6);
        w_local_get(b, 3); w_i64_load(b, 40); w_local_tee(b, 27); w_i64_eqz(b);
        w_if(b, WT_VOID); dt_label(b, wm, rt, m, 7);
        w_else(b); w_local_get(b, 27); nf_part(b, wm, rt, m, "era"); w_end(b); rx_const(b, 5, 7);
    w_end(b);
}

fn dt_period(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&) {
    dt_present(b, 2, 12);
    w_if(b, WT_I32); w_local_get(b, 2); w_i64_load(b, 40); w_i64_const(b, JS_TRUE); w_i64_eq(b);
    w_else(b); dt_present(b, 2, 11); w_end(b);
    w_if(b, WT_VOID);
        w_local_get(b, 5); w_if(b, WT_VOID); nf_literal(b, wm, rt, m, " "); w_end(b);
        rx_load(b, 3, 12, 6);
        dt_present(b, 2, 11); nf_opt_is(b, wm, rt, m, 2, 23, "en"); w_i32_and(b);
        w_if(b, WT_I64);
            w_push_static_str(b, wm, rt, m, "at night"); w_local_set(b, 27);
            let hours: i64[4] = [6,12,18,21];
            let periods: const u8[:][4] = ["in the morning","in the afternoon","in the evening","at night"];
            for i in 4 {
                w_local_get(b, 6); w_i32_const(b, hours[i]); w_i32_ge_u(b);
                w_if(b, WT_VOID); w_push_static_str(b, wm, rt, m, periods[i]); w_local_set(b, 27); w_end(b);
            }
            rx_eq(b, 6, 12); w_local_get(b, 3); w_i32_load(b, 16); w_i32_eqz(b); w_i32_and(b);
            w_if(b, WT_VOID);
                w_push_static_str(b, wm, rt, m, "n"); w_push_static_str(b, wm, rt, m, "noon");
                nf_opt_is(b, wm, rt, m, 2, 11, "narrow"); w_select(b); w_local_set(b, 27);
            w_end(b);
            w_local_get(b, 27);
        w_else(b);
            w_local_get(b, 2); w_i64_load(b, 168); w_i32_const(b, 5); w_local_get(b, 6); w_i32_const(b, 12); w_i32_ge_u(b); w_i32_add(b);
            w_call(b, rt.fn_loc_field);
        w_end(b);
        nf_part(b, wm, rt, m, "dayPeriod"); rx_const(b, 5, 11);
    w_end(b);
}

fn dt_clock(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&) {
    dt_present(b, 2, 11); for i in 4 { dt_present(b, 2, 12 + i); w_i32_or(b); }
    w_local_get(b, 5); w_i32_eqz(b); w_i32_eqz(b); w_i32_and(b);
    w_if(b, WT_VOID);
        nf_opt_is(b, wm, rt, m, 2, 17, "long"); nf_opt_is(b, wm, rt, m, 2, 17, "full"); w_i32_or(b);
        nf_opt_is(b, wm, rt, m, 2, 9, "long"); w_i32_or(b);
        nf_opt_is(b, wm, rt, m, 2, 23, "en"); w_i32_and(b);
        w_if(b, WT_VOID); nf_literal(b, wm, rt, m, " at "); w_else(b); nf_literal(b, wm, rt, m, ", "); w_end(b);
        rx_const(b, 5, 0);
    w_end(b);
    for j in 4 {
        let k = 12 + j;
        dt_present(b, 2, k); w_if(b, WT_VOID);
            if j != 0 {
                w_local_get(b, 5); w_if(b, WT_VOID);
                    if k == 15 {
                        w_push_static_str(b, wm, rt, m, "٫"); w_push_static_str(b, wm, rt, m, ".");
                        nf_opt_is(b, wm, rt, m, 2, 2, "arab"); nf_opt_is(b, wm, rt, m, 2, 2, "arabext");
                        w_i32_or(b); w_select(b); nf_part(b, wm, rt, m, "literal");
                    }
                    else { nf_profile(b, rt, 4); nf_part(b, wm, rt, m, "literal"); }
                w_end(b);
            }
            rx_load(b, 3, 12 + j * 4, 6);
            if k == 15 {
                nf_opt_int(b, 2, 15); w_local_set(b, 7);
                w_local_get(b, 6); w_i32_const(b, 100); w_i32_const(b, 10); w_i32_const(b, 1);
                rx_eq(b, 7, 2); w_select(b); rx_eq(b, 7, 1); w_select(b); w_i32_div_u(b); w_local_set(b, 6);
            } else {
                w_i32_const(b, 1); nf_opt_is(b, wm, rt, m, 2, k, "2-digit"); w_i32_add(b); w_local_set(b, 7);
                if k == 12 {
                    w_local_get(b, 2); w_i64_load(b, 40); w_i64_const(b, JS_TRUE); w_i64_eq(b);
                    w_if(b, WT_VOID);
                        w_local_get(b, 6); w_i32_const(b, 12); w_i32_rem_u(b); w_local_tee(b, 6); w_i32_eqz(b);
                        nf_opt_is(b, wm, rt, m, 2, 4, "h12"); w_i32_and(b); w_if(b, WT_VOID); rx_const(b, 6, 12); w_end(b);
                    w_else(b);
                        dt_present(b, 2, 13); w_if(b, WT_VOID); rx_const(b, 7, 2); w_end(b);
                        rx_eq(b, 6, 0); nf_opt_is(b, wm, rt, m, 2, 4, "h24"); w_i32_and(b); w_if(b, WT_VOID); rx_const(b, 6, 24); w_end(b);
                    w_end(b);
                }
            }
            dt_number(b, wm, rt, m, k); rx_const(b, 5, k);
        w_end(b);
    }
    dt_period(b, wm, rt, m);
}

fn dt_emit(wm: WasmModule&, rt: RtPlan&, m: Model&) {
    var b: u8[>..] = [];
    w_local_get(b, 2); w_i64_load(b, 176); w_i32_wrap_i64(b); w_local_tee(b, 12); w_i32_load(b, 0);
    w_i32_const(b, 10); w_i32_div_u(b); w_local_set(b, 13); rx_step(b, 12, 8);
    rx_load(b, 2, 156, 22); rx_load(b, 3, 36, 23);
    dt_date(b, wm, rt, m); dt_clock(b, wm, rt, m);
    dt_present(b, 2, 16); w_if(b, WT_VOID);
        w_local_get(b, 5); w_if(b, WT_VOID); nf_literal(b, wm, rt, m, " "); w_end(b);
        rx_load(b, 3, 32, 6);
        w_local_get(b, 2); w_i32_load(b, 152); w_call(b, rt.fn_zone_primary); w_i32_const(b, 1440); w_i32_eq(b);
        nf_opt_is(b, wm, rt, m, 2, 16, "shortOffset"); nf_opt_is(b, wm, rt, m, 2, 16, "longOffset"); w_i32_or(b); w_i32_eqz(b); w_i32_and(b);
        w_if(b, WT_I64);
            w_push_static_str(b, wm, rt, m, "Coordinated Universal Time"); w_push_static_str(b, wm, rt, m, "UTC");
            nf_opt_is(b, wm, rt, m, 2, 16, "long"); w_select(b);
        w_else(b);
            dt_zone_label(b, wm, rt, m);
        w_end(b);
        nf_part(b, wm, rt, m, "timeZoneName");
    w_end(b);
    w_local_get(b, 1); wm_set_func_body(wm, rt.fn_dtf_emit, 20, 3, 0, b[..]);
}

fn dt_value(wm: WasmModule&, rt: RtPlan&, m: Model&) {
    var b: u8[>..] = [];
    w_local_get(b, 1); w_i32_wrap_i64(b); w_i32_load(b, 24); w_local_set(b, 5);
    for k in 2 { w_bi_arg(b, k); w_local_set(b, 27 + k); }
    w_is_op(b, BI_DTF_RANGE); w_is_op(b, BI_DTF_RANGE_PARTS); w_i32_or(b); w_local_tee(b, 8);
    w_if(b, WT_VOID);
        nf_undefined(b, 27); nf_undefined(b, 28); w_i32_or(b);
        w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Missing range endpoint"); w_end(b);
        // ToDateTimeFormattable processes both endpoints before checking
        // their kinds, calendar compatibility or the clipped time value.
        for j in 2 {
            let v = 27 + j;
            w_block(b, WT_VOID);
                w_has_tag_local(b, v, TAG_OBJ); w_if(b, WT_VOID);
                    w_local_get(b, v); w_i32_wrap_i64(b); w_i32_load(b, 0); w_local_set(b, 11 + j);
                    rx_eq(b, 11 + j, OK_INSTANT); rx_eq(b, 11 + j, OK_ZONED); w_i32_or(b);
                    rx_add(b, 11 + j, -OK_PLAIN_DATE); w_i32_const(b, 4); w_i32_le_u(b); w_i32_or(b); w_br_if(b, 1);
                w_end(b);
                rx_const(b, 11 + j, 0); w_local_get(b, v); w_call(b, rt.fn_to_num); w_call(b, rt.fn_box_f64); w_local_set(b, v);
            w_end(b);
        }
        w_local_get(b, 11); w_local_get(b, 12); w_i32_ne(b);
        w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Different range types"); w_end(b);
    w_end(b);
    w_is_op(b, BI_DTF_PARTS); w_is_op(b, BI_DTF_RANGE_PARTS); w_i32_or(b); w_local_tee(b, 0);
    w_if(b, WT_I64); w_i32_const(b, 8); w_call(b, rt.fn_new_arr);
    w_else(b); w_push_static_str_atom(b, wm, rt, m, ATOM_EMPTY); w_end(b); w_local_set(b, 1);
    for k in 2 {
        w_i32_const(b, 256); w_call(b, rt.fn_alloc); w_local_tee(b, 6 + k);
        w_local_get(b, 5); w_i32_const(b, 208); w_memory_copy(b);
        w_local_get(b, 0); w_local_get(b, 27 + k); w_local_get(b, 6 + k); rx_add(b, 6 + k, 208);
        w_i64_const(b, 0); w_call(b, rt.fn_dtf_project); w_drop(b);
        if k == 0 {
            rx_eq(b, 8, 0); w_if(b, WT_VOID);
                w_local_get(b, 0); w_local_get(b, 1); w_local_get(b, 6); rx_add(b, 6, 208); w_i64_const(b, 0);
                w_call(b, rt.fn_dtf_emit); w_return(b);
            w_end(b);
        }
        w_i32_const(b, 1); w_i32_const(b, 8); w_call(b, rt.fn_new_arr); w_local_get(b, 6 + k);
        rx_add(b, 6 + k, 208); w_i64_const(b, 0); w_call(b, rt.fn_dtf_emit); w_local_set(b, 27 + k);
        w_arraylike_length(b, wm, rt, m, 27 + k); w_local_set(b, 9 + k);
    }
    w_push_static_str(b, wm, rt, m, "shared"); w_local_set(b, 4);
    rx_const(b, 11, 0); rx_const(b, 12, 0);
    w_local_get(b, 9); w_local_get(b, 10); w_i32_eq(b); w_if(b, WT_VOID);
        big_loop(b, 13, 9);
            for k in 2 {
                w_dense_item(b, 27 + k, 13); w_local_set(b, 29 + k);
                nf_range_value(b, wm, rt, m, 29 + k, "value");
            }
            w_call(b, rt.fn_seq); w_local_set(b, 15);
            nf_range_value(b, wm, rt, m, 29, "type"); w_local_set(b, 31);
            loc_match(b, wm, rt, m, 31, "hour"); loc_match(b, wm, rt, m, 31, "minute"); w_i32_or(b);
            loc_match(b, wm, rt, m, 31, "second"); w_i32_or(b);
            rx_eq(b, 16, 0); w_i32_and(b); w_if(b, WT_VOID);
                w_local_get(b, 13); w_local_set(b, 11); rx_const(b, 16, 1);
            w_end(b);
            rx_eq(b, 15, 0); w_br_if(b, 1);
        big_next(b, 13);
        w_local_get(b, 13); w_local_get(b, 9); w_i32_eq(b);
        w_if(b, WT_VOID);
            rx_const(b, 13, 0); w_local_get(b, 9); w_local_set(b, 14);
            nf_range_copy(b, wm, rt, m, 27, "shared"); w_local_get(b, 1); w_return(b);
        w_end(b);
        // Collapse month and year around a day interval when the month
        // is written out. Numeric dates retain both complete endpoints.
        nf_opt_is(b, wm, rt, m, 6, 9, "short"); nf_opt_is(b, wm, rt, m, 6, 9, "long"); w_i32_or(b);
        rx_eq(b, 9, 5); w_i32_and(b);
        for j in 3 { dt_present(b, 6, 8 + j); w_i32_and(b); }
        w_local_get(b, 6); w_i32_load(b, 208); w_local_get(b, 7); w_i32_load(b, 208); w_i32_eq(b); w_i32_and(b);
        w_if(b, WT_VOID);
            rx_const(b, 14, 4); w_dense_item(b, 27, 14); w_local_set(b, 29);
            nf_range_value(b, wm, rt, m, 29, "type"); w_local_set(b, 31);
            loc_match(b, wm, rt, m, 31, "year"); w_if(b, WT_VOID);
                rx_const(b, 12, 2);
                rx_eq(b, 13, 2); w_if(b, WT_VOID); rx_const(b, 11, 2); w_end(b);
            w_end(b);
        w_end(b);
    w_end(b);
    rx_const(b, 13, 0); w_local_get(b, 11); w_local_set(b, 14);
    nf_range_copy(b, wm, rt, m, 27, "shared");
    for k in 2 {
        if k == 1 { nf_literal(b, wm, rt, m, " – "); }
        w_local_get(b, 11); w_local_set(b, 13); w_local_get(b, 9 + k); w_local_get(b, 12); w_i32_sub(b); w_local_set(b, 14);
        nf_range_copy(b, wm, rt, m, 27 + k, if k == 0 { "startRange" } else { "endRange" });
    }
    w_local_get(b, 10); w_local_set(b, 14); nf_range_copy(b, wm, rt, m, 28, "shared");
    w_local_get(b, 1); wm_set_func_body(wm, rt.fn_dtf_value, 20, 8, 0, b[..]);
}

fn dt_zone_label(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&) {
    w_block(b, WT_I64);
        w_local_get(b, 2); w_i32_load(b, 152); w_call(b, rt.fn_zone_primary); w_local_tee(b, 7); w_i32_const(b, 1440); w_i32_ge_s(b);
        nf_opt_is(b, wm, rt, m, 2, 23, "en"); w_i32_and(b);
        w_if(b, WT_VOID);
            w_local_get(b, 7); w_call(b, rt.fn_zone_name); w_local_get(b, 6); w_f64_convert_i32_s(b);
            w_call(b, rt.fn_num_to_str); w_call(b, rt.fn_loc_join); loc_alias(b, rt, 21); w_local_tee(b, 27);
            w_i64_eqz(b); w_i32_eqz(b);
            w_if(b, WT_VOID);
                let widths: const u8[:][4] = ["short","long","shortGeneric","longGeneric"];
                for k in 4 {
                    nf_opt_is(b, wm, rt, m, 2, 16, widths[k]); w_if(b, WT_VOID);
                        w_local_get(b, 27); w_i32_const(b, k); w_call(b, rt.fn_loc_field); w_br(b, 3);
                    w_end(b);
                }
            w_end(b);
        w_end(b);
        w_push_static_str(b, wm, rt, m, "GMT"); w_local_set(b, 27);
        w_local_get(b, 6); w_if(b, WT_VOID);
            nf_opt_is(b, wm, rt, m, 2, 16, "longOffset"); nf_opt_is(b, wm, rt, m, 2, 16, "long"); w_i32_or(b);
            w_if(b, WT_VOID);
                w_local_get(b, 27); w_local_get(b, 6); w_call(b, rt.fn_dtf_zone); w_call(b, rt.fn_str_concat); w_local_set(b, 27);
            w_else(b);
                w_local_get(b, 27); w_push_static_str(b, wm, rt, m, "-"); w_push_static_str(b, wm, rt, m, "+");
                w_local_get(b, 6); w_i32_const(b, 0); w_i32_lt_s(b); w_select(b); w_call(b, rt.fn_str_concat);
                w_local_get(b, 6); w_i32_const(b, 60); w_i32_div_s(b); w_f64_convert_i32_s(b); w_f64_abs(b);
                w_call(b, rt.fn_num_to_str); w_call(b, rt.fn_str_concat); w_local_set(b, 27);
                w_local_get(b, 6); w_i32_const(b, 60); w_i32_rem_s(b); w_if(b, WT_VOID);
                    w_local_get(b, 27); w_local_get(b, 6); w_call(b, rt.fn_dtf_zone); w_i32_wrap_i64(b);
                    w_i32_const(b, 11); w_i32_add(b); w_i32_const(b, 3); w_call(b, rt.fn_str_alloc);
                    w_call(b, rt.fn_str_concat); w_local_set(b, 27);
                w_end(b);
            w_end(b);
        w_end(b);
        w_local_get(b, 27);
    w_end(b);
}

fn dt_calendar_fields(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&) {
    cal_lunar(b, 37); w_if(b, WT_VOID);
        cal_code(b, rt, 37); w_local_tee(b, 11); w_i32_const(b, 15); w_i32_and(b);
        w_i32_const(b, 1); w_i32_sub(b); w_f64_convert_i32_u(b); w_local_set(b, 25);
        cal_is(b, CAL_HEBREW); w_if(b, WT_VOID);
            cal_info(b, rt, 37); cal_leap_ordinal(b); w_if(b, WT_VOID);
                rx_eq(b, 11, 6); w_if(b, WT_VOID); rx_const(b, 11, 22); w_end(b);
            w_end(b);
            rx_store(b, 3, 36, 11);
        w_else(b);
            dt_set(b, wm, rt, m, 2, 7, "");
            w_local_get(b, 11); w_i32_const(b, 16); w_i32_and(b);
            w_if(b, WT_VOID); rx_store(b, 3, 36, 11); w_end(b);
        w_end(b);
    w_end(b);
    cal_is(b, CAL_JAPANESE); w_if(b, WT_VOID);
        cal_japanese_date(b);
        let names: const u8[:][5] = ["Reiwa", "Heisei", "Shōwa", "Taishō", "Meiji"];
        w_block(b, WT_VOID);
        for k in 5 {
            w_local_get(b, 22); w_f64_const(b, cal_japanese_start(k) as f64); w_f64_ge(b);
            w_if(b, WT_VOID);
                w_local_get(b, 3); w_push_static_str(b, wm, rt, m, names[k]); w_i64_store(b, 40);
                w_local_get(b, 24); w_f64_const(b, cal_japanese_base(k) as f64); w_f64_sub(b); w_local_set(b, 24);
                w_br(b, 1);
            w_end(b);
        }
        w_end(b);
    w_end(b);
    let names: const u8[:][12] = ["BE","Minguo","","AM","AM","AA","AH","AH","Śaka","AP","AH","AM"];
    for j in 12 {
        let c = j + CAL_BUDDHIST;
        if c != CAL_JAPANESE {
            cal_is(b, c); w_if(b, WT_VOID);
                w_local_get(b, 3);
                if c == CAL_ETHIOPIC || c == CAL_ROC || c == CAL_CIVIL || c == CAL_TBLA || c == CAL_UMALQURA {
                    w_local_get(b, 24); w_f64_const(b, 0.0); w_f64_le(b); w_if(b, WT_I64);
                        if c == CAL_ETHIOPIC {
                            w_local_get(b, 24); w_f64_const(b, 5500.0); w_f64_add(b); w_local_set(b, 24);
                        }
                        w_push_static_str(b, wm, rt, m, if c == CAL_ETHIOPIC { "AA" } else if c == CAL_ROC { "Before R.O.C." } else { "BH" });
                    w_else(b); w_push_static_str(b, wm, rt, m, names[j]); w_end(b);
                } else { w_push_static_str(b, wm, rt, m, names[j]); }
                w_i64_store(b, 40);
            w_end(b);
        }
    }
}

fn dt_year_name(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&) {
    nf_opt_is(b, wm, rt, m, 2, 23, "zh"); w_local_set(b, 24);
    dt_present(b, 2, 9); w_i32_eqz(b); w_local_get(b, 17); w_i32_or(b);
    w_if(b, WT_VOID);
        rx_eq(b, 24, 0); w_if(b, WT_VOID); nf_literal(b, wm, rt, m, "("); w_end(b);
        w_push_static_str(b, wm, rt, m, "zh"); w_push_static_str(b, wm, rt, m, "en"); w_local_get(b, 24); w_select(b);
        loc_alias(b, rt, 22);
        // 1984 begins the sexagenary cycle. Bias by whole cycles for BCE years.
        w_local_get(b, 3); w_i32_load(b, 0); w_i32_const(b, 600000 - 1984); w_i32_add(b); w_i32_const(b, 60); w_i32_rem_u(b);
        w_call(b, rt.fn_loc_field); nf_part(b, wm, rt, m, "yearName");
        w_local_get(b, 24); w_if(b, WT_VOID); nf_literal(b, wm, rt, m, "年"); w_else(b); nf_literal(b, wm, rt, m, ")"); w_end(b);
    w_end(b);
}

fn dt_month_name(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&) {
    w_block(b, WT_VOID);
        rx_eq(b, 22, CAL_HEBREW); w_if(b, WT_VOID);
            let months: const u8[:][14] = ["Tishri","Heshvan","Kislev","Tevet","Shevat","Adar","Nisan","Iyar","Sivan","Tamuz","Av","Elul","Adar I","Adar II"];
            for k in 14 {
                rx_eq(b, 23, if k < 12 { k + 1 } else { k + 9 });
                w_if(b, WT_VOID); w_push_static_str(b, wm, rt, m, months[k]); w_local_set(b, 27); w_end(b);
            }
            w_local_get(b, 27); nf_part(b, wm, rt, m, "month"); w_br(b, 1);
        w_end(b);
        w_local_get(b, 22); w_i32_const(b, CAL_COPTIC); w_i32_ge_u(b);
        w_if(b, WT_VOID);
            w_local_get(b, 17); w_if(b, WT_I64);
                w_local_get(b, 2); w_i64_load(b, 8); w_local_set(b, 27);
                let from_ids: i64[4] = [CAL_TBLA,CAL_UMALQURA,CAL_DANGI,CAL_ETHIOAA];
                let to_ids: i64[4] = [CAL_CIVIL,CAL_CIVIL,CAL_CHINESE,CAL_ETHIOPIC];
                for j in 4 {
                    rx_eq(b, 22, from_ids[j]); w_if(b, WT_VOID);
                        w_push_static_str(b, wm, rt, m, calendar_name(to_ids[j])); w_local_set(b, 27);
                    w_end(b);
                }
                w_local_get(b, 27); loc_alias(b, rt, 22);
                w_local_get(b, 6); w_i32_const(b, 26); w_i32_const(b, 13); w_i32_const(b, 0);
                nf_opt_is(b, wm, rt, m, 2, 9, "short"); w_select(b);
                nf_opt_is(b, wm, rt, m, 2, 9, "long"); w_select(b); w_i32_add(b); w_call(b, rt.fn_loc_field);
            w_else(b); rx_add(b, 6, 1); w_f64_convert_i32_u(b); w_call(b, rt.fn_num_to_str); w_end(b);
            w_local_set(b, 27);
            w_local_get(b, 23); w_if(b, WT_VOID);
                w_local_get(b, 27); w_push_static_str(b, wm, rt, m, "bis"); w_call(b, rt.fn_str_concat); w_local_set(b, 27);
            w_end(b);
            w_local_get(b, 27); nf_part(b, wm, rt, m, "month"); w_br(b, 1);
        w_end(b);
        dt_label(b, wm, rt, m, 9);
    w_end(b);
}
