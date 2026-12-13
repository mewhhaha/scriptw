// Zoned timestamps carry the original zone ID alongside epoch nanoseconds.
import std;
import rt_calendar;
import model;
import wasm_enc;
import rt_layout;
import rt_core;
import rt_obj;
import rt_collection;
import rt_bigint;
import rt_date;
import rt_instant;

const UTC_ZONE: i64 = 1440;

fn w_zone_code(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&) {
    w_block(b, WT_VOID);
        w_is_objlike_local(b, 16); w_is_op(b, BI_INSTANT_ZONED); w_is_op(b, BI_ZONE_WITH_ZONE); w_i32_or(b);
        w_is_op(b, BI_PLAIN_ZONE); w_i32_or(b); w_is_op(b, BI_PLAIN_REFERENCE); w_i32_or(b); w_is_op(b, BI_PLAIN_ZONED_BAG); w_i32_or(b); w_i32_and(b);
        w_if(b, WT_VOID);
            w_local_get(b, 16); w_i32_wrap_i64(b); w_i32_load(b, 0); w_i32_const(b, OK_ZONED); w_i32_eq(b);
            w_if(b, WT_VOID); w_local_get(b, 16); w_i32_wrap_i64(b); w_i32_load(b, 28); w_local_set(b, 14); w_br(b, 2); w_end(b);
        w_end(b);
        w_has_tag_local(b, 16, TAG_STR); w_i32_eqz(b);
        w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Expected time zone identifier"); w_end(b);
        w_bi_case(b, BI_ZONE_CTOR);
            w_local_get(b, 16); w_i32_wrap_i64(b); w_i32_load(b, 0); w_i32_const(b, 6); w_i32_gt_u(b);
            w_local_get(b, 16); w_i32_wrap_i64(b); w_i32_load8_u(b, 8); w_i32_const(b, 58); w_i32_lt_u(b); w_i32_and(b);
            w_if(b, WT_VOID); big_error(b, wm, rt, m, 3, "Unsupported time zone identifier"); w_end(b);
        w_end(b);
        w_local_get(b, 16); w_call(b, rt.fn_zone_offset); w_local_tee(b, 22); w_local_get(b, 22); w_f64_ne(b);
        w_if(b, WT_VOID); big_error(b, wm, rt, m, 3, "Invalid or unavailable time zone"); w_end(b);
        w_local_get(b, 22); w_i32_trunc_sat_f64_s(b); w_local_set(b, 14);
    w_end(b);
}

fn w_ctor_calendar(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&, arg: i64) {
    w_bi_arg(b, arg); w_local_tee(b, 16); w_i64_const(b, JS_UNDEF); w_i64_ne(b);
    w_if(b, WT_VOID);
        w_has_tag_local(b, 16, TAG_STR); w_i32_eqz(b);
        w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Expected calendar identifier"); w_end(b);
        w_i32_const(b, BI_STR_TO_LOWER); w_local_get(b, 16); w_local_get(b, 2); w_i32_const(b, 0);
        w_i64_const(b, JS_UNDEF); w_call(b, rt.fn_call_builtin); w_local_set(b, 16);
        cal_lookup(b, wm, rt, m, 16); cal_is(b, -1); w_if(b, WT_VOID); big_error(b, wm, rt, m, 3, "Unsupported calendar"); w_end(b);
    w_end(b);
}

fn w_zone_text(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&) {
    w_local_get(b, 11); w_i32_const(b, UTC_ZONE); w_i32_ge_s(b); w_is_op(b, BI_ZONE_OFFSET); w_i32_eqz(b); w_i32_and(b);
    w_if(b, WT_I64); w_local_get(b, 11); w_call(b, rt.fn_zone_name);
    w_else(b);
        w_i32_const(b, MEM_TMP_BUF); w_local_set(b, 5); instant_offset_text(b, true);
        w_i32_const(b, MEM_TMP_BUF); w_local_get(b, 5); w_i32_const(b, MEM_TMP_BUF); w_i32_sub(b); w_call(b, rt.fn_str_alloc);
    w_end(b);
}

// Return the one-based day of the year. Use the same calendar equation
// even when January is outside Date's clip range.
fn w_ordinal_date(b: u8[>..]&) {
    w_local_get(b, 22); w_f64_const(b, 719163.0); w_f64_add(b);
    w_local_get(b, 24); w_f64_const(b, 1.0); w_f64_sub(b); w_local_tee(b, 23);
    w_f64_const(b, 365.0); w_f64_mul(b); w_f64_sub(b);
    for k in 3 {
        w_local_get(b, 23); w_f64_const(b, if k == 0 { 4.0 } else if k == 1 { 100.0 } else { 400.0 });
        w_f64_div(b); w_f64_floor(b);
        if k == 1 { w_f64_add(b); } else { w_f64_sub(b); }
    }
}

fn w_civil_fields(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&) {
    cal_is(b, CAL_ISO); w_i32_eqz(b); w_if(b, WT_VOID);
        w_is_op(b, BI_ZONE_YEAROFWEEK); w_is_op(b, BI_ZONE_WEEKOFYEAR); w_i32_or(b);
        w_if(b, WT_VOID); w_i64_const(b, JS_UNDEF); w_return(b); w_end(b);
    w_end(b);
    cal_split(b, rt, 37); cal_fields(b, wm, rt, m); cal_regular_fields(b, rt);
    for k in 7 {
        if k == 0 { continue; }
        w_bi_case(b, BI_ZONE_YEAR + k);
            w_local_get(b, 24 + k);
            if k == 1 { w_f64_const(b, 1.0); w_f64_add(b); }
            w_call(b, rt.fn_box_f64); w_return(b);
        w_end(b);
    }
    for k in 2 {
        w_bi_case(b, BI_ZONE_MICROSECOND + k);
            w_local_get(b, 34); w_i32_trunc_sat_f64_u(b); w_i32_const(b, 1000);
            if k == 0 { w_i32_div_u(b); } else { w_i32_rem_u(b); }
            w_f64_convert_i32_u(b); w_call(b, rt.fn_box_f64); w_return(b);
        w_end(b);
    }
    w_bi_case(b, BI_ZONE_MONTHCODE);
        cal_lunar(b, 37);
        w_if(b, WT_VOID);
            cal_code(b, rt, 37); w_local_tee(b, 9); w_i32_const(b, 15); w_i32_and(b);
            w_i32_const(b, 1); w_i32_sub(b); w_f64_convert_i32_u(b); w_local_set(b, 25);
            w_i32_const(b, MEM_TMP_BUF); w_local_set(b, 5); w_date_char(b, 77); w_date_digits(b, 25, 2);
            w_local_get(b, 9); w_i32_const(b, 16); w_i32_and(b); w_if(b, WT_VOID); w_date_char(b, 76); w_end(b);
            w_i32_const(b, MEM_TMP_BUF); w_local_get(b, 5); w_i32_const(b, MEM_TMP_BUF); w_i32_sub(b); w_call(b, rt.fn_str_alloc); w_return(b);
        w_end(b);
        w_i32_const(b, MEM_TMP_BUF); w_local_set(b, 5); w_date_char(b, 77); w_date_digits(b, 25, 2);
        w_i32_const(b, MEM_TMP_BUF); w_i32_const(b, 3); w_call(b, rt.fn_str_alloc); w_return(b);
    w_end(b);
    w_bi_case(b, BI_ZONE_MONTHSINYEAR); w_f64_const(b, 12.0); w_call(b, rt.fn_box_f64); w_return(b); w_end(b);
    w_bi_case(b, BI_ZONE_DAYSINWEEK); w_f64_const(b, 7.0); w_call(b, rt.fn_box_f64); w_return(b); w_end(b);
    w_local_get(b, 31); w_f64_const(b, 0.0); w_f64_eq(b);
    w_if(b, WT_VOID); w_f64_const(b, 7.0); w_local_set(b, 31); w_end(b);
    w_bi_case(b, BI_ZONE_DAYOFWEEK); w_local_get(b, 31); w_call(b, rt.fn_box_f64); w_return(b); w_end(b);
    w_bi_case(b, BI_ZONE_DAYOFYEAR); w_ordinal_date(b); w_call(b, rt.fn_box_f64); w_return(b); w_end(b);
    w_is_op(b, BI_ZONE_YEAROFWEEK); w_is_op(b, BI_ZONE_WEEKOFYEAR); w_i32_or(b);
    w_if(b, WT_VOID);
        // The Thursday in this ISO week determines the year and week.
        w_local_get(b, 22); w_f64_const(b, 4.0); w_f64_add(b); w_local_get(b, 31); w_f64_sub(b);
        w_f64_const(b, 86400000.0); w_f64_mul(b); w_local_set(b, 21); w_date_split(b);
        w_bi_case(b, BI_ZONE_YEAROFWEEK); w_local_get(b, 24); w_call(b, rt.fn_box_f64); w_return(b); w_end(b);
        w_ordinal_date(b); w_f64_const(b, 7.0); w_f64_div(b); w_f64_ceil(b); w_call(b, rt.fn_box_f64); w_return(b);
    w_end(b);
    w_local_get(b, 24); w_i32_trunc_sat_f64_s(b); w_local_set(b, 7);
    w_local_get(b, 7); w_i32_const(b, 4); w_i32_rem_s(b); w_i32_eqz(b);
    w_local_get(b, 7); w_i32_const(b, 100); w_i32_rem_s(b); w_i32_const(b, 0); w_i32_ne(b);
    w_local_get(b, 7); w_i32_const(b, 400); w_i32_rem_s(b); w_i32_eqz(b); w_i32_or(b); w_i32_and(b); w_local_set(b, 6);
    w_bi_case(b, BI_ZONE_INLEAPYEAR);
        w_local_get(b, 6); w_if(b, WT_I64); w_i64_const(b, JS_TRUE); w_else(b); w_i64_const(b, JS_FALSE); w_end(b); w_return(b);
    w_end(b);
    w_bi_case(b, BI_ZONE_DAYSINYEAR);
        w_local_get(b, 6); w_i32_const(b, 365); w_i32_add(b); w_f64_convert_i32_u(b); w_call(b, rt.fn_box_f64); w_return(b);
    w_end(b);
    w_bi_case(b, BI_ZONE_DAYSINMONTH);
        w_local_get(b, 25); w_i32_trunc_sat_f64_u(b); w_local_tee(b, 8); w_i32_const(b, 1); w_i32_eq(b);
        w_if(b, WT_I32); w_local_get(b, 6); w_i32_const(b, 28); w_i32_add(b);
        w_else(b);
            w_i32_const(b, 30); w_i32_const(b, 2773); w_local_get(b, 8); w_i32_shr_u(b); w_i32_const(b, 1); w_i32_and(b); w_i32_add(b);
        w_end(b);
        w_f64_convert_i32_u(b); w_call(b, rt.fn_box_f64); w_return(b);
    w_end(b);
}

fn w_zoned_from_wall(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&) {
    w_local_get(b, 14); w_local_get(b, 21); w_local_get(b, 45); w_i32_trunc_sat_f64_u(b);
    w_call(b, rt.fn_zone_wall); w_local_tee(b, 21); w_local_get(b, 21); w_f64_ne(b); w_instant_check(b, wm, rt, m);
    w_local_get(b, 21); w_ms_to_ns(b, rt); w_i32_wrap_i64(b);
    w_local_get(b, 34); w_i64_trunc_sat_f64_s(b); w_call(b, rt.fn_bigint_from_i64); w_i32_wrap_i64(b);
    w_call(b, rt.fn_big_add); w_big_tag(b); w_local_set(b, 15);
    w_timestamp_new(b, wm, rt, m, true);
}

// Read disambiguation, offset and overflow in order after the fields.
// Local 10 selects reject (0), use (1), ignore (2), prefer (3).
// Local 45 selects the wall-time disambiguation policy.
fn w_zoned_options(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&, disambiguation_only: bool) {
    w_i32_const(b, 3); w_i32_const(b, 0); w_is_op(b, BI_PLAIN_ZONED_WITH); w_select(b); w_local_set(b, 10);
    w_bi_arg(b, 1); w_local_tee(b, 16); w_i64_const(b, JS_UNDEF); w_i64_ne(b);
    w_if(b, WT_VOID);
        w_is_objlike_local(b, 16); w_i32_eqz(b);
        w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Expected Temporal options object"); w_end(b);
        instant_option(b, wm, rt, m, "disambiguation");
        w_if(b, WT_VOID);
            instant_str(b, wm, rt, m);
            w_block(b, WT_VOID);
                let choices: const u8[:][4] = ["compatible", "earlier", "later", "reject"];
                for k in 4 {
                    instant_is(b, wm, rt, m, choices[k]);
                    w_if(b, WT_VOID); w_f64_const(b, k as f64); w_local_set(b, 45); w_br(b, 1); w_end(b);
                }
                big_error(b, wm, rt, m, 3, "Invalid disambiguation");
            w_end(b);
        w_end(b);
        if disambiguation_only { w_end(b); return; }
        instant_option(b, wm, rt, m, "offset");
        w_if(b, WT_VOID);
            instant_str(b, wm, rt, m);
            w_block(b, WT_VOID);
                let choices: const u8[:][4] = ["reject", "use", "ignore", "prefer"];
                for k in 4 {
                    instant_is(b, wm, rt, m, choices[k]);
                    w_if(b, WT_VOID); w_i32_const(b, k); w_local_set(b, 10); w_br(b, 1); w_end(b);
                }
                big_error(b, wm, rt, m, 3, "Invalid offset option");
            w_end(b);
        w_end(b);
        instant_option(b, wm, rt, m, "overflow");
        w_if(b, WT_VOID);
            instant_str(b, wm, rt, m); instant_is(b, wm, rt, m, "reject"); w_local_tee(b, 13);
            instant_is(b, wm, rt, m, "constrain"); w_i32_or(b); w_i32_eqz(b);
            w_if(b, WT_VOID); big_error(b, wm, rt, m, 3, "Invalid overflow"); w_end(b);
        w_end(b);
    w_end(b);
}

fn w_zoned_bag_call(b: u8[>..]&, rt: const RtPlan&, op: i64) {
    w_i32_const(b, op + PLAIN_STRIDE);
    for k in 4 { w_local_get(b, k + 1); }
    w_call(b, rt.fn_plain); w_return(b);
}

// Compare instants first. Equality additionally requires the same
// time zone identifier (UTC and +00:00 identify distinct zones).
fn w_zoned_compare(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&) {
    w_bi_case(b, BI_ZONE_EQUALS);
        w_collection_brand(b, wm, rt, m, OK_ZONED);
        w_local_get(b, 1); w_local_set(b, 18); w_bi_arg(b, 0); w_local_set(b, 15);
    w_else(b);
        w_bi_arg(b, 0); w_local_set(b, 15); w_builtin_one(b, rt, BI_ZONE_FROM, 15, 11); w_local_set(b, 18);
        w_bi_arg(b, 1); w_local_set(b, 15);
    w_end(b);
    w_builtin_one(b, rt, BI_ZONE_FROM, 15, 11); w_local_set(b, 19);
    for k in 2 { w_local_get(b, 18 + k); w_i32_wrap_i64(b); w_i32_load(b, 32); }
    w_call(b, rt.fn_big_cmp); w_local_set(b, 5);
    w_bi_case(b, BI_ZONE_EQUALS);
        w_i64_const(b, JS_TRUE); w_i64_const(b, JS_FALSE);
        for k in 2 { w_local_get(b, 18 + k); w_i32_wrap_i64(b); w_i32_load(b, 28); w_call(b, rt.fn_zone_primary); }
        w_i32_eq(b); w_local_get(b, 5); w_i32_eqz(b); w_i32_and(b);
        for k in 2 { w_local_get(b, 18 + k); w_i32_wrap_i64(b); w_i32_load(b, 48); }
        w_i32_eq(b); w_i32_and(b); w_select(b); w_return(b);
    w_end(b);
    w_local_get(b, 5); w_i32_const(b, 0); w_i32_gt_s(b); w_local_get(b, 5); w_i32_const(b, 0); w_i32_lt_s(b);
    w_i32_sub(b); w_f64_convert_i32_s(b); w_call(b, rt.fn_box_f64); w_return(b);
}

fn w_zoned_transition(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&) {
    w_bi_arg(b, 0); w_local_set(b, 16);
    w_has_tag_local(b, 16, TAG_STR);
    w_if(b, WT_VOID); w_local_get(b, 16); w_local_set(b, 15);
    w_else(b);
        w_is_objlike_local(b, 16); w_i32_eqz(b);
        w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Expected transition options"); w_end(b);
        instant_option(b, wm, rt, m, "direction"); w_i32_eqz(b);
        w_if(b, WT_VOID); big_error(b, wm, rt, m, 3, "Missing transition direction"); w_end(b);
        instant_str(b, wm, rt, m);
    w_end(b);
    instant_is(b, wm, rt, m, "next"); instant_is(b, wm, rt, m, "previous"); w_i32_or(b); w_i32_eqz(b);
    w_if(b, WT_VOID); big_error(b, wm, rt, m, 3, "Invalid transition direction"); w_end(b);
    instant_is(b, wm, rt, m, "previous"); w_local_set(b, 5);
    w_local_get(b, 9); w_i32_load(b, 28); w_local_tee(b, 14);
    w_local_get(b, 9); w_f64_load(b, 40);
    w_local_get(b, 9); w_i32_load(b, 24); w_i32_eqz(b); w_i32_eqz(b); w_local_get(b, 5); w_i32_and(b);
    w_f64_convert_i32_u(b); w_f64_add(b);
    w_i32_const(b, -1); w_i32_const(b, 1); w_local_get(b, 5); w_select(b); w_call(b, rt.fn_zone_query);
    w_local_tee(b, 21); w_f64_abs(b); w_f64_const(b, 8640000000000000.0); w_f64_le(b); w_i32_eqz(b);
    w_if(b, WT_VOID); w_i64_const(b, JS_NULL); w_return(b); w_end(b);
    w_local_get(b, 21); w_ms_to_ns(b, rt); w_local_set(b, 15); w_timestamp_new(b, wm, rt, m, true);
}

// Local 21 holds wall time and 14 the zone code. Even midnight can be
// skipped, so resolve the first instant of each date independently.
fn w_zoned_day_bounds(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&) {
    w_local_get(b, 21); w_f64_const(b, 86400000.0); w_f64_div(b); w_f64_floor(b);
    w_f64_const(b, 86400000.0); w_f64_mul(b); w_local_set(b, 22);
    for k in 2 {
        w_local_get(b, 14); w_local_get(b, 22);
        if k == 1 { w_f64_const(b, 86400000.0); w_f64_add(b); }
        w_i32_const(b, 4); w_call(b, rt.fn_zone_wall); w_local_tee(b, 24 + k);
        w_f64_abs(b); w_f64_const(b, 8640000000000000.0); w_f64_gt(b); w_instant_check(b, wm, rt, m);
    }
}

fn w_zoned_derive(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&) {
    w_bi_case(b, BI_ZONE_WITH); w_zoned_bag_call(b, rt, BI_PLAIN_ZONED_WITH); w_end(b);
    w_bi_case(b, BI_ZONE_WITH_ZONE);
        w_bi_arg(b, 0); w_local_set(b, 16); w_zone_code(b, wm, rt, m);
        w_local_get(b, 9); w_i64_load(b, 32); w_local_set(b, 15);
        w_timestamp_new(b, wm, rt, m, true);
    w_end(b);
    w_bi_case(b, BI_ZONE_TRANSITION); w_zoned_transition(b, wm, rt, m); w_end(b);
    w_bi_case(b, BI_ZONE_DATE); w_builtin_one(b, rt, BI_PLAIN_FROM, 1, 11); w_return(b); w_end(b);
    w_bi_case(b, BI_ZONE_TIME); w_builtin_one(b, rt, BI_PLAIN_FROM + 2 * PLAIN_STRIDE, 1, 11); w_return(b); w_end(b);
    w_builtin_one(b, rt, BI_PLAIN_FROM + PLAIN_STRIDE, 1, 11); w_local_set(b, 18);
    w_bi_case(b, BI_ZONE_DATETIME); w_local_get(b, 18); w_return(b); w_end(b);
    w_local_get(b, 9); w_i32_load(b, 28); w_local_set(b, 14);
    // Only the private call into fn_plain passes a zoned receiver
    // through the unused newTarget slot for arithmetic and rounding.
    w_local_get(b, 0); w_i32_const(b, BI_ZONE_ADD); w_i32_sub(b); w_i32_const(b, 2); w_i32_le_u(b);
    w_if(b, WT_VOID); w_local_get(b, 1); w_local_set(b, 4); w_end(b);
    let civil: i64[7] = [BI_PLAIN_ADD, BI_PLAIN_SUBTRACT, BI_PLAIN_ROUND, BI_PLAIN_WITH, BI_PLAIN_CAL, BI_PLAIN_CLOCK, BI_PLAIN_CLOCK];
    w_block(b, WT_VOID);
    for k in 7 {
        if civil[k] == BI_PLAIN_WITH { continue; }
        w_bi_case(b, BI_ZONE_ADD + k);
            w_i32_const(b, civil[k] + PLAIN_STRIDE); w_local_set(b, 5);
            if k == 6 { w_i32_const(b, 0); w_local_set(b, 3); }
            if k == 5 || k == 6 {
                w_bi_arg(b, 0); w_i64_const(b, JS_UNDEF); w_i64_eq(b);
                w_if(b, WT_VOID); w_f64_const(b, 4.0); w_local_set(b, 45); w_end(b);
            }
            w_br(b, 1);
        w_end(b);
    }
    w_end(b);
    w_local_get(b, 5); w_local_get(b, 18); w_local_get(b, 2); w_local_get(b, 3); w_local_get(b, 4);
    w_call(b, rt.fn_plain); w_local_set(b, 18);
    w_local_get(b, 4); w_i64_const(b, JS_UNDEF); w_i64_ne(b);
    w_if(b, WT_VOID); w_local_get(b, 18); w_return(b); w_end(b);
    w_local_get(b, 18); w_i32_wrap_i64(b); w_local_tee(b, 9); w_f64_load(b, 40); w_local_set(b, 21);
    w_local_get(b, 9); w_i32_load(b, 24); w_f64_convert_i32_u(b); w_local_set(b, 34);
    cal_read(b, 9); w_zoned_from_wall(b, wm, rt, m);
}

fn emit_zoned(wm: WasmModule&, rt: RtPlan&, m: Model&) {
    var b: u8[>..] = [];
    w_is_op(b, BI_ZONE_COMPARE); w_is_op(b, BI_ZONE_EQUALS); w_i32_or(b);
    w_if(b, WT_VOID); w_zoned_compare(b, wm, rt, m); w_end(b);
    w_bi_case(b, BI_ZONE_FROM);
        w_bi_arg(b, 0); w_local_set(b, 16);
        w_is_objlike_local(b, 16);
        w_if(b, WT_VOID);
            w_local_get(b, 16); w_i32_wrap_i64(b); w_local_tee(b, 9); w_i32_load(b, 0); w_i32_const(b, OK_ZONED); w_i32_ne(b);
            w_if(b, WT_VOID);
                w_zoned_bag_call(b, rt, BI_PLAIN_ZONED_BAG);
            w_end(b);
            cal_read(b, 9); w_zoned_options(b, wm, rt, m, false);
            w_local_get(b, 9); w_i32_load(b, 28); w_local_set(b, 14);
            w_local_get(b, 9); w_i64_load(b, 32); w_local_set(b, 15);
        w_else(b);
            w_zone_code(b, wm, rt, m);
            w_i32_const(b, MEM_TMP_BUF); w_i32_load(b, 4); w_i32_eqz(b); w_instant_check(b, wm, rt, m);
            w_local_get(b, 16); w_local_set(b, 18);
            w_zoned_options(b, wm, rt, m, false);
            w_i32_const(b, MEM_TMP_BUF); w_local_get(b, 14); w_i32_store(b, 8);
            w_i32_const(b, MEM_TMP_BUF); w_local_get(b, 45); w_i32_trunc_sat_f64_u(b); w_i32_store(b, 24);
            w_i32_const(b, MEM_TMP_BUF); w_local_get(b, 10); w_i32_store(b, 16);
            w_local_get(b, 18); w_i32_const(b, MEM_TMP_BUF); w_call(b, rt.fn_zoned_parse); w_local_tee(b, 21);
            w_local_get(b, 21); w_f64_ne(b); w_instant_check(b, wm, rt, m);
            w_i32_const(b, MEM_TMP_BUF); w_i32_load(b, 20); w_f64_convert_i32_u(b); w_local_set(b, 37);
            w_i32_const(b, MEM_TMP_BUF); w_i32_load(b, 0); w_local_set(b, 7);
            w_local_get(b, 21); w_ms_to_ns(b, rt); w_i32_wrap_i64(b);
            w_local_get(b, 7); w_i64_extend_i32_u(b); w_call(b, rt.fn_bigint_from_i64); w_i32_wrap_i64(b);
            w_call(b, rt.fn_big_add); w_big_tag(b); w_local_set(b, 15);
        w_end(b);
        w_timestamp_new(b, wm, rt, m, true);
    w_end(b);
    w_is_op(b, BI_ZONE_CTOR); w_is_op(b, BI_INSTANT_ZONED); w_i32_or(b);
    w_if(b, WT_VOID);
        w_bi_case(b, BI_ZONE_CTOR);
            w_local_get(b, 4); w_i64_const(b, JS_UNDEF); w_i64_eq(b);
            w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Temporal.ZonedDateTime requires new"); w_end(b);
            w_bi_arg(b, 0); w_i32_const(b, 0); w_call(b, rt.fn_big_convert); w_local_set(b, 15);
            w_bi_arg(b, 1); w_local_set(b, 16); w_zone_code(b, wm, rt, m);
            w_ctor_calendar(b, wm, rt, m, 2);
        w_else(b);
            w_collection_brand(b, wm, rt, m, OK_INSTANT);
            w_local_get(b, 9); w_i64_load(b, 32); w_local_set(b, 15);
            w_bi_arg(b, 0); w_local_set(b, 16); w_zone_code(b, wm, rt, m);
        w_end(b);
        w_timestamp_new(b, wm, rt, m, true);
    w_end(b);
    w_bi_case(b, BI_ZONE_VALUE); w_type_error(b, wm, rt, m, "Cannot coerce a Temporal.ZonedDateTime"); w_end(b);
    w_collection_brand(b, wm, rt, m, OK_ZONED); cal_read(b, 9);
    w_local_get(b, 0); w_i32_const(b, BI_ZONE_DATE); w_i32_ge_u(b);
    w_if(b, WT_VOID); w_zoned_derive(b, wm, rt, m); w_end(b);
    w_bi_case(b, BI_ZONE_INSTANT);
        w_local_get(b, 9); w_i64_load(b, 32); w_local_set(b, 15);
        w_timestamp_new(b, wm, rt, m, false);
    w_end(b);
    w_bi_case(b, BI_ZONE_EPOCHNANOSECONDS); w_local_get(b, 9); w_i64_load(b, 32); w_return(b); w_end(b);
    w_local_get(b, 9); w_f64_load(b, 40); w_local_set(b, 21);
    w_bi_case(b, BI_ZONE_EPOCHMILLISECONDS); w_local_get(b, 21); w_call(b, rt.fn_box_f64); w_return(b); w_end(b);
    w_local_get(b, 9); w_i32_load(b, 24); w_f64_convert_i32_u(b); w_local_set(b, 34);
    w_local_get(b, 9); w_i32_load(b, 28); w_local_tee(b, 11); w_local_get(b, 21);
    w_i32_const(b, 0); w_call(b, rt.fn_zone_query); w_i32_trunc_sat_f64_s(b); w_local_set(b, 14);
    w_is_op(b, BI_ZONE_TIMEZONEID); w_is_op(b, BI_ZONE_OFFSET); w_i32_or(b);
    w_if(b, WT_VOID); w_zone_text(b, wm, rt, m); w_return(b); w_end(b);
    w_bi_case(b, BI_ZONE_OFFSETNANOSECONDS);
        w_local_get(b, 14); w_f64_convert_i32_s(b); w_f64_const(b, 1000000000.0); w_f64_mul(b);
        w_call(b, rt.fn_box_f64); w_return(b);
    w_end(b);
    w_local_get(b, 0); w_i32_const(b, BI_ZONE_LOCALE); w_i32_le_u(b);
    w_if(b, WT_VOID);
        w_i32_const(b, -1); w_local_set(b, 10); w_i32_const(b, 1); w_local_set(b, 13);
        cal_is(b, CAL_ISO); w_i32_eqz(b); w_i64_extend_i32_u(b); w_local_set(b, 18);
        w_bi_case(b, BI_ZONE_STRING);
            instant_options(b, wm, rt, m, BI_ZONE_STRING);
            instant_round(b, wm, rt, m, false);
            w_local_get(b, 21); w_f64_const(b, 8640000000000000.0); w_f64_gt(b); w_instant_check(b, wm, rt, m);
        w_end(b);
        w_local_get(b, 11); w_local_get(b, 21); w_i32_const(b, 0); w_call(b, rt.fn_zone_query); w_i32_trunc_sat_f64_s(b); w_local_set(b, 14);
        instant_text(b, rt); w_local_set(b, 15);
        w_local_get(b, 19); w_i64_const(b, 1); w_i64_ne(b);
        w_if(b, WT_VOID);
            w_local_get(b, 15); w_local_get(b, 19); w_i64_const(b, 2); w_i64_eq(b);
            w_if(b, WT_I64); w_push_static_str(b, wm, rt, m, "[!");
            w_else(b); w_push_static_str(b, wm, rt, m, "["); w_end(b); w_call(b, rt.fn_str_concat);
            w_zone_text(b, wm, rt, m); w_call(b, rt.fn_str_concat);
            w_push_static_str(b, wm, rt, m, "]"); w_call(b, rt.fn_str_concat); w_local_set(b, 15);
        w_end(b);
        w_local_get(b, 15); w_local_get(b, 18); w_i64_eqz(b); w_i32_eqz(b);
        w_if(b, WT_I64);
            w_local_get(b, 18); w_i64_const(b, 2); w_i64_eq(b);
            cal_suffix(b, wm, rt, m);
        w_else(b); w_push_static_str(b, wm, rt, m, ""); w_end(b);
        w_call(b, rt.fn_str_concat); w_return(b);
    w_end(b);
    w_local_get(b, 21); w_local_get(b, 14); w_f64_convert_i32_s(b); w_f64_const(b, 1000.0); w_f64_mul(b); w_f64_add(b); w_local_set(b, 21);
    w_bi_case(b, BI_ZONE_HOURSINDAY);
        w_local_get(b, 11); w_local_set(b, 14); w_zoned_day_bounds(b, wm, rt, m);
        w_local_get(b, 25); w_local_get(b, 24); w_f64_sub(b); w_f64_const(b, 3600000.0); w_f64_div(b); w_call(b, rt.fn_box_f64); w_return(b);
    w_end(b);
    w_civil_fields(b, wm, rt, m);
    w_i64_const(b, JS_UNDEF);
    wm_set_func_body(wm, rt.fn_zoned, 10, 6, 25, b[..]);
}
