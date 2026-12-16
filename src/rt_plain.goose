// ISO civil values use local milliseconds and a sub-millisecond remainder.
// There is no implicit time zone conversion. PlainTime uses 1970-01-01
// internally and PlainDate is normalized to midnight.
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
import rt_zoned;
import rt_timezone;

// A bare time may not also be an ISO month-day or year-month. Inspect
// the numeric prefix without consuming it. An explicit T disambiguates it.
fn w_plain_time_prefix(b: u8[>..]&) {
    w_local_get(b, 5); w_local_set(b, 2);
    w_block(b, WT_VOID); w_loop(b, WT_VOID);
        instant_digit(b); w_i32_eqz(b); w_br_if(b, 1);
        w_local_get(b, 3); w_i32_const(b, 10); w_i32_mul(b); date_peek(b);
        w_i32_add(b); w_i32_const(b, 48); w_i32_sub(b); w_local_set(b, 3);
        date_advance(b, 1); big_step(b, 4, 1);
        w_local_get(b, 4); w_i32_const(b, 6); w_i32_ge_u(b); w_br_if(b, 1);
        date_is(b, 45); w_if(b, WT_VOID); w_local_get(b, 4); w_local_set(b, 11); date_advance(b, 1); w_end(b);
        w_br(b, 0);
    w_end(b); w_end(b);
    date_is(b, 91); w_local_get(b, 5); w_local_get(b, 6); w_i32_eq(b); w_i32_or(b);
    w_if(b, WT_VOID);
        w_local_get(b, 3); w_i32_const(b, 100); w_i32_rem_u(b); w_local_set(b, 9);
        w_local_get(b, 4); w_i32_const(b, 6); w_i32_eq(b);
        w_local_get(b, 11); w_i32_const(b, 2); w_i32_ne(b); w_i32_and(b);
        w_if(b, WT_VOID);
            w_local_get(b, 9); w_i32_const(b, 1); w_i32_sub(b); w_i32_const(b, 12); w_i32_lt_u(b); date_reject(b);
        w_end(b);
        w_local_get(b, 4); w_i32_const(b, 4); w_i32_eq(b);
        w_local_get(b, 9); w_i32_eqz(b); w_i32_eqz(b); w_i32_and(b);
        w_if(b, WT_VOID);
            w_local_get(b, 3); w_i32_const(b, 100); w_i32_div_u(b); w_i32_const(b, 1); w_i32_sub(b);
            w_local_tee(b, 3); w_i32_const(b, 12); w_i32_lt_u(b);
            w_if(b, WT_VOID);
                w_f64_const(b, 2000.0); w_local_set(b, 24);
                w_local_get(b, 3); w_f64_convert_i32_u(b); w_local_set(b, 25);
                w_local_get(b, 9); w_f64_convert_i32_u(b); w_local_set(b, 26);
                w_invalid_day(b); w_i32_eqz(b); date_reject(b);
            w_end(b);
        w_end(b);
    w_end(b);
    w_local_get(b, 2); w_local_set(b, 5);
}

fn w_plain_time_input(b: u8[>..]&) {
    // Look for a date-time separator before the first annotation.
    w_local_get(b, 5); w_local_set(b, 2);
    w_block(b, WT_VOID); w_loop(b, WT_VOID);
        instant_digit(b); date_is(b, 45); w_i32_or(b); date_is(b, 43); w_i32_or(b); w_i32_eqz(b); w_br_if(b, 1);
        date_advance(b, 1); w_br(b, 0);
    w_end(b); w_end(b);
    date_is(b, 84); date_is(b, 116); w_i32_or(b); date_is(b, 32); w_i32_or(b);
    w_if(b, WT_VOID);
        w_local_get(b, 5); w_local_get(b, 2); w_i32_ne(b);
        w_if(b, WT_VOID);
            w_local_get(b, 2); w_local_set(b, 5); instant_date(b);
            date_is(b, 84); date_is(b, 116); w_i32_or(b); date_is(b, 32); w_i32_or(b); w_i32_eqz(b); date_reject(b);
        w_else(b); date_is(b, 32); date_reject(b); w_end(b);
        date_advance(b, 1);
    w_else(b);
        w_local_get(b, 2); w_local_set(b, 5); w_plain_time_prefix(b);
    w_end(b);
    w_f64_const(b, 1970.0); w_local_set(b, 24); w_f64_const(b, 0.0); w_local_set(b, 25);
    w_f64_const(b, 1.0); w_local_set(b, 26); instant_time(b, false);
}

fn emit_plain_parse(wm: WasmModule&, rt: const RtPlan&) {
    var b: u8[>..] = [];
    w_local_get(b, 0); w_i32_wrap_i64(b); w_local_tee(b, 5); w_i32_load(b, 0);
    date_advance(b, 8); w_local_get(b, 5); w_i32_add(b); w_local_set(b, 6);
    // A calendar parsed from a time keeps its annotation. PlainTime
    // itself ignores calendar annotations.
    w_local_get(b, 1); w_i32_load(b, 4); w_i32_const(b, OK_PLAIN_TIME); w_i32_eq(b);
    w_local_get(b, 1); w_i32_load(b, 4); w_i32_const(b, -1); w_i32_eq(b); w_i32_or(b);
    w_if(b, WT_VOID);
        w_plain_time_input(b);
    w_else(b);
        // A calendar property accepts either short form. PlainMonthDay
        // and PlainYearMonth only accept their own short form or a full date.
        w_local_get(b, 1); w_i32_load(b, 4); w_local_tee(b, 3); w_i32_eqz(b);
        w_local_get(b, 3); w_i32_const(b, OK_MONTH_DAY); w_i32_ge_u(b); w_i32_or(b);
        w_if(b, WT_VOID);
            w_local_get(b, 5); w_local_set(b, 2);
            w_block(b, WT_VOID); w_loop(b, WT_VOID);
                w_local_get(b, 5); w_local_get(b, 6); w_i32_eq(b); date_is(b, 91); w_i32_or(b); w_br_if(b, 1);
                date_advance(b, 1); w_br(b, 0);
            w_end(b); w_end(b);
            w_local_get(b, 5); w_local_get(b, 2); w_i32_sub(b); w_local_set(b, 4);
            w_local_get(b, 2); w_local_set(b, 5);
        w_end(b);
        w_block(b, WT_VOID);
            w_local_get(b, 3); w_i32_const(b, OK_YEAR_MONTH); w_i32_ne(b);
            w_local_get(b, 4); w_i32_const(b, 4); w_i32_ge_u(b); w_i32_and(b);
            w_if(b, WT_VOID);
                w_local_get(b, 5); w_i32_load8_u(b, 0); w_i32_const(b, 45); w_i32_eq(b);
                w_local_get(b, 5); w_i32_load8_u(b, 1); w_i32_const(b, 45); w_i32_eq(b); w_i32_and(b);
                w_if(b, WT_VOID);
                    date_advance(b, 2); big_step(b, 4, -2);
                    w_local_get(b, 4); w_i32_const(b, 5); w_i32_gt_u(b); date_reject(b);
                w_end(b);
                w_local_get(b, 4); w_i32_const(b, 5); w_i32_le_u(b);
                w_if(b, WT_VOID);
                    w_f64_const(b, 1.0); w_local_set(b, 36);
                    w_f64_const(b, 1972.0); w_local_set(b, 24);
                    date_read(b, 25, 2, 2, 12);
                    date_is(b, 45); w_if(b, WT_VOID); date_advance(b, 1); w_end(b);
                    date_read(b, 26, 2, 2, 31); w_invalid_day(b); date_reject(b); w_br(b, 2);
                w_end(b);
            w_end(b);
            w_local_get(b, 3); w_i32_const(b, OK_MONTH_DAY); w_i32_ne(b);
            w_local_get(b, 4); date_sign(b);
            w_if(b, WT_I32); w_i32_const(b, 9); w_else(b); w_i32_const(b, 6); w_end(b);
            w_i32_sub(b); w_i32_const(b, 1); w_i32_le_u(b); w_i32_and(b);
            w_if(b, WT_VOID);
                w_f64_const(b, 1.0); w_local_set(b, 36);
                date_read_year(b, true); date_is(b, 45); w_if(b, WT_VOID); date_advance(b, 1); w_end(b);
                date_read(b, 25, 2, 2, 12); w_f64_const(b, 1.0); w_local_set(b, 26); w_br(b, 1);
            w_end(b);
            instant_date(b);
            date_is(b, 84); date_is(b, 116); w_i32_or(b); date_is(b, 32); w_i32_or(b);
            w_if(b, WT_VOID);
                date_advance(b, 1); instant_time(b, false);
                // Calendar input accepts an instant. Plain dates and times
                // still reject a UTC designator.
                w_local_get(b, 1); w_i32_load(b, 4); w_i32_eqz(b);
                date_is(b, 90); date_is(b, 122); w_i32_or(b); w_i32_and(b);
                w_if(b, WT_VOID); date_advance(b, 1); w_end(b);
            w_else(b); date_sign(b); date_reject(b); w_end(b);
        w_end(b);
    w_end(b);
    date_sign(b);
    w_if(b, WT_VOID); date_advance(b, 1); instant_time(b, true); w_end(b);
    instant_annotations(b, true, false);
    // A reduced date omits the ISO reference year or day required to
    // interpret a different calendar. Full ISO reference dates are valid.
    w_local_get(b, 36); w_f64_const(b, 0.0); w_f64_ne(b);
    w_local_get(b, 1); w_i32_load(b, 20); w_i32_const(b, CAL_ISO); w_i32_ne(b); w_i32_and(b); date_reject(b);
    // ISO month-day ignores even an out-of-range reference year. Other
    // calendars must validate the supplied ISO date before conversion.
    w_local_get(b, 1); w_i32_load(b, 4); w_i32_const(b, OK_MONTH_DAY); w_i32_eq(b);
    w_local_get(b, 1); w_i32_load(b, 20); w_i32_const(b, CAL_ISO); w_i32_eq(b); w_i32_and(b);
    w_if(b, WT_VOID); w_f64_const(b, 1972.0); w_local_set(b, 24); w_end(b);
    w_local_get(b, 5); w_local_get(b, 6); w_i32_ne(b); date_reject(b);
    w_local_get(b, 30); w_f64_const(b, 1000000.0); w_f64_div(b); w_f64_floor(b); w_local_set(b, 23);
    w_local_get(b, 1); w_local_get(b, 30); w_local_get(b, 23); w_f64_const(b, 1000000.0); w_f64_mul(b); w_f64_sub(b);
    w_i32_trunc_sat_f64_u(b); w_i32_store(b, 0);
    w_local_get(b, 23); w_local_set(b, 30); w_civil_join(b);
    w_local_get(b, 21);
    wm_set_func_body(wm, rt.fn_plain_parse, 13, 6, 16, b[..]);
}

fn w_plain_kind(b: u8[>..]&, kind: i64) {
    w_local_get(b, 12); w_i32_const(b, kind); w_i32_eq(b);
}

fn w_plain_brand(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&) {
    w_has_tag_local(b, 1, TAG_OBJ);
    w_if(b, WT_I32);
        w_local_get(b, 1); w_i32_wrap_i64(b); w_local_tee(b, 9); w_i32_load(b, 0); w_local_get(b, 12); w_i32_ne(b);
    w_else(b); w_i32_const(b, 1); w_end(b);
    w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Incompatible Temporal receiver"); w_end(b);
}

fn w_plain_midnight(b: u8[>..]&) {
    w_local_get(b, 21); w_f64_const(b, 86400000.0); w_f64_div(b); w_f64_floor(b);
    w_f64_const(b, 86400000.0); w_f64_mul(b);
}

fn w_plain_range(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&) {
    w_plain_kind(b, OK_YEAR_MONTH);
    w_if(b, WT_I32);
        w_local_get(b, 21); w_f64_const(b, -8640001641600000.0); w_f64_ge(b);
        w_local_get(b, 21); w_f64_const(b, 8640001555200000.0); w_f64_lt(b); w_i32_and(b); w_i32_eqz(b);
    w_else(b);
        w_local_get(b, 21); w_f64_const(b, -8640000086400000.0); w_f64_ge(b);
        w_local_get(b, 21); w_f64_const(b, 8640000086400000.0); w_f64_lt(b); w_i32_and(b); w_i32_eqz(b);
        w_plain_kind(b, OK_PLAIN_DATETIME); w_local_get(b, 21); w_f64_const(b, -8640000086400000.0); w_f64_eq(b);
        w_i32_and(b); w_local_get(b, 34); w_f64_const(b, 0.0); w_f64_eq(b); w_i32_and(b); w_i32_or(b);
    w_end(b);
    w_instant_check(b, wm, rt, m);
}

fn w_plain_new(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&) {
    w_plain_kind(b, OK_PLAIN_DATE); w_plain_partial(b); w_i32_or(b);
    w_if(b, WT_VOID);
        w_plain_midnight(b); w_local_set(b, 21); w_f64_const(b, 0.0); w_local_set(b, 34);
        w_plain_partial(b);
        w_if(b, WT_VOID);
            // Preserve explicit reference fields on constructor calls and copies.
            w_is_op(b, BI_PLAIN_CTOR); w_i32_eqz(b); w_local_get(b, 18); w_i64_eqz(b); w_i32_and(b);
            w_if(b, WT_VOID);
                w_plain_range(b, wm, rt, m); cal_split(b, rt, 37);
                w_plain_kind(b, OK_MONTH_DAY); cal_arithmetic(b, 37); w_i32_and(b);
                w_if(b, WT_VOID);
                    w_local_get(b, 37); w_i32_trunc_sat_f64_u(b);
                    cal_lunar(b, 37); w_if(b, WT_I32); cal_code(b, rt, 37);
                    w_else(b); w_local_get(b, 25); w_i32_trunc_sat_f64_u(b); w_i32_const(b, 1); w_i32_add(b); w_end(b);
                    cal_reference(b, rt);
                w_else(b);
                    w_plain_kind(b, OK_MONTH_DAY);
                    w_if(b, WT_VOID); w_f64_const(b, 1972.0); w_local_set(b, 24);
                    w_else(b); w_f64_const(b, 1.0); w_local_set(b, 26); w_end(b);
                    cal_join(b, rt, 37);
                w_end(b);
            w_end(b);
            w_global_get(b, rt.g_month_day); w_global_get(b, rt.g_year_month); w_plain_kind(b, OK_MONTH_DAY); w_select(b); w_local_set(b, 9);
        w_else(b); w_global_get(b, rt.g_plain_date); w_local_set(b, 9); w_end(b);
    w_else(b);
        w_plain_kind(b, OK_PLAIN_TIME);
        w_if(b, WT_VOID);
            w_local_get(b, 21); w_plain_midnight(b); w_f64_sub(b); w_local_set(b, 21);
            w_global_get(b, rt.g_plain_time); w_local_set(b, 9);
        w_else(b); w_global_get(b, rt.g_plain_datetime); w_local_set(b, 9); w_end(b);
    w_end(b);
    w_bi_case(b, BI_PLAIN_REFERENCE);
        // Keep the clock and instant for every zoned reference. Midnight
        // at a fixed offset can fall outside the representable range.
        w_local_get(b, 20); w_i64_eqz(b);
        w_if(b, WT_VOID);
            w_i32_const(b, OK_PLAIN_DATE); w_local_set(b, 12);
        w_else(b);
            w_local_get(b, 20); w_i32_wrap_i64(b); w_i32_const(b, 1440); w_i32_sub(b); w_local_set(b, 14);
            w_local_get(b, 17); w_i64_eqz(b);
            w_if(b, WT_F64);
                w_local_get(b, 14); w_local_get(b, 21); w_i32_const(b, 0); w_call(b, rt.fn_zone_wall);
            w_else(b);
                w_local_get(b, 21); w_local_get(b, 36); w_f64_const(b, 1000000.0); w_f64_div(b); w_f64_sub(b); w_local_set(b, 35);
                zone_offset_ms(b, rt, 14, 35); w_f64_const(b, 1000000.0); w_f64_mul(b);
                w_local_get(b, 36); w_f64_ne(b); w_instant_check(b, wm, rt, m);
                w_local_get(b, 35);
            w_end(b);
            w_local_tee(b, 35); w_f64_abs(b); w_f64_const(b, 8640000000000000.0); w_f64_gt(b); w_instant_check(b, wm, rt, m);
            w_local_get(b, 35); w_f64_const(b, 8640000000000000.0); w_f64_eq(b);
            w_local_get(b, 34); w_f64_const(b, 0.0); w_f64_gt(b); w_i32_and(b); w_instant_check(b, wm, rt, m);
        w_end(b);
        w_local_get(b, 34); w_local_set(b, 33);
        w_local_get(b, 20); w_i64_eqz(b);
        w_if(b, WT_VOID);
            w_plain_midnight(b); w_local_set(b, 21); w_f64_const(b, 0.0); w_local_set(b, 34);
        w_end(b);
    w_end(b);
    w_plain_range(b, wm, rt, m);
    w_bi_case(b, BI_PLAIN_REFERENCE); w_i32_const(b, OK_PLAIN_DATETIME); w_local_set(b, 12); w_end(b);
    w_bi_case(b, BI_PLAIN_CTOR);
        w_local_get(b, 4); w_push_static_str_atom(b, wm, rt, m, ATOM_PROTOTYPE); w_call(b, rt.fn_prop_get); w_local_set(b, 16);
        w_is_objlike_local(b, 16); w_if(b, WT_VOID); w_local_get(b, 16); w_i32_wrap_i64(b); w_local_set(b, 9); w_end(b);
    w_end(b);
    w_plain_kind(b, OK_PLAIN_TIME); w_if(b, WT_VOID); w_f64_const(b, 0.0); w_local_set(b, 37); w_end(b);
    cal_alloc(b, rt); w_local_tee(b, 19); w_i32_wrap_i64(b); w_local_set(b, 9);
    w_local_get(b, 9); w_local_get(b, 12); w_i32_store(b, 0);
    w_local_get(b, 9); w_local_get(b, 34); w_i32_trunc_sat_f64_u(b); w_i32_store(b, 24);
    w_bi_case(b, BI_PLAIN_REFERENCE);
        w_local_get(b, 9); w_local_get(b, 20); w_i32_wrap_i64(b); w_i32_store(b, 28);
        w_local_get(b, 20); w_i64_eqz(b); w_i32_eqz(b);
        w_if(b, WT_VOID);
            w_local_get(b, 9); w_local_get(b, 35); w_ms_to_ns(b, rt); w_i32_wrap_i64(b);
            w_local_get(b, 33); w_i64_trunc_sat_f64_s(b); w_call(b, rt.fn_bigint_from_i64); w_i32_wrap_i64(b);
            w_call(b, rt.fn_big_add); w_big_tag(b); w_i64_store(b, 32);
        w_end(b);
    w_end(b);
    w_local_get(b, 9); w_local_get(b, 21); w_f64_store(b, 40);
    w_local_get(b, 19); w_return(b);
}

fn w_plain_number(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&, field: i64) {
    w_local_get(b, 15); w_call(b, rt.fn_to_num); w_f64_trunc(b); w_local_tee(b, field);
    w_f64_abs(b); w_f64_const(b, 1.7976931348623157e308); w_f64_le(b); w_i32_eqz(b); w_instant_check(b, wm, rt, m);
}

fn w_plain_join(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&) {
    let limits: i64[8] = [12, 31, 23, 59, 59, 999, 999, 999];
    for j in 8 {
        w_local_get(b, 13); w_i32_eqz(b);
        w_if(b, WT_VOID);
            w_local_get(b, 25 + j); w_f64_const(b, if j < 2 { 1.0 } else { 0.0 }); w_f64_max(b);
            if j == 0 { cal_months(b, rt, 37); } else { w_f64_const(b, limits[j] as f64); } w_f64_min(b); w_local_set(b, 25 + j);
        w_end(b);
        w_local_get(b, 25 + j); w_f64_const(b, if j < 2 { 1.0 } else { 0.0 }); w_f64_lt(b);
        w_local_get(b, 25 + j); if j == 0 { cal_months(b, rt, 37); } else { w_f64_const(b, limits[j] as f64); } w_f64_gt(b); w_i32_or(b);
        w_instant_check(b, wm, rt, m);
    }
    w_local_get(b, 25); w_f64_const(b, 1.0); w_f64_sub(b); w_local_set(b, 25);
    w_plain_regulate_day(b, wm, rt, m, 37);
    // ISO month-days always use the leap reference year.
    w_plain_kind(b, OK_MONTH_DAY); w_is_op(b, BI_PLAIN_CTOR); w_i32_eqz(b); w_i32_and(b);
    cal_arithmetic(b, 37); w_i32_eqz(b); w_i32_and(b);
    w_if(b, WT_VOID); w_f64_const(b, 1972.0); w_local_set(b, 24); w_end(b);
    w_local_get(b, 31); w_f64_const(b, 1000.0); w_f64_mul(b); w_local_get(b, 32); w_f64_add(b); w_local_set(b, 34);
    cal_join(b, rt, 37);
}

// Month-days and year-months retain a reference ISO date. Constructors
// can specify it explicitly, conversions use 1972 or the first of the month.
fn w_partial_ctor(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&) {
    w_plain_kind(b, OK_MONTH_DAY);
    w_if(b, WT_VOID);
        for k in 2 { w_bi_arg(b, k); w_local_set(b, 15); w_plain_number(b, wm, rt, m, 25 + k); }
        w_f64_const(b, 1972.0); w_local_set(b, 24);
    w_else(b);
        for k in 2 { w_bi_arg(b, k); w_local_set(b, 15); w_plain_number(b, wm, rt, m, 24 + k); }
        w_f64_const(b, 1.0); w_local_set(b, 26);
    w_end(b);
    w_ctor_calendar(b, wm, rt, m, 2);
    w_bi_arg(b, 3); w_local_tee(b, 15); w_i64_const(b, JS_UNDEF); w_i64_ne(b);
    w_if(b, WT_VOID);
        w_plain_kind(b, OK_MONTH_DAY);
        w_if(b, WT_VOID); w_plain_number(b, wm, rt, m, 24);
        w_else(b); w_plain_number(b, wm, rt, m, 26); w_end(b);
    w_end(b);
}

fn w_plain_partial(b: u8[>..]&) {
    w_local_get(b, 12); w_i32_const(b, OK_MONTH_DAY); w_i32_ge_u(b);
}

fn w_plain_has_time(b: u8[>..]&) {
    w_plain_kind(b, OK_PLAIN_TIME); w_plain_kind(b, OK_PLAIN_DATETIME); w_i32_or(b);
}

fn w_partial_date(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&) {
    w_bi_arg(b, 0); w_local_set(b, 16);
    w_is_objlike_local(b, 16); w_i32_eqz(b);
    w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Expected date fields"); w_end(b);
    cal_split(b, rt, 37); cal_save_code(b, rt);
    w_plain_kind(b, OK_MONTH_DAY);
    w_if(b, WT_VOID);
        w_plain_era_fields(b, wm, rt, m);
        w_local_get(b, 16); w_push_static_str(b, wm, rt, m, "year"); w_call(b, rt.fn_prop_get);
        w_local_tee(b, 15); w_i64_const(b, JS_UNDEF); w_i64_ne(b);
        w_if(b, WT_VOID); w_plain_number(b, wm, rt, m, 24); cal_year(b, true); w_local_set(b, 24);
        w_else(b);
            w_local_get(b, 40); w_f64_const(b, 0.0); w_f64_eq(b);
            w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Missing year"); w_end(b);
        w_end(b);
        w_plain_resolve_era(b, wm, rt, m);
        cal_lunar(b, 37); w_if(b, WT_VOID); cal_apply_code(b, rt); w_local_set(b, 25); w_end(b);
    w_else(b);
        w_local_get(b, 16); w_push_static_str(b, wm, rt, m, "day"); w_call(b, rt.fn_prop_get);
        w_local_tee(b, 15); w_i64_const(b, JS_UNDEF); w_i64_eq(b);
        w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Missing date field"); w_end(b);
        w_plain_number(b, wm, rt, m, 26);
        w_local_get(b, 26); w_f64_const(b, 1.0); w_f64_lt(b); w_instant_check(b, wm, rt, m);
        w_local_get(b, 26); w_f64_const(b, 31.0); w_f64_min(b); w_local_set(b, 26);
    w_end(b);
    w_plain_regulate_day(b, wm, rt, m, 37); cal_join(b, rt, 37);
}

fn w_plain_ctor(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&) {
    w_local_get(b, 4); w_i64_const(b, JS_UNDEF); w_i64_eq(b);
    w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Temporal constructor requires new"); w_end(b);
    w_plain_partial(b); w_if(b, WT_VOID); w_partial_ctor(b, wm, rt, m);
    w_else(b);
        w_plain_kind(b, OK_PLAIN_TIME);
        w_if(b, WT_VOID);
            w_f64_const(b, 1970.0); w_local_set(b, 24);
            w_f64_const(b, 1.0); w_local_set(b, 25); w_f64_const(b, 1.0); w_local_set(b, 26);
        w_else(b);
            for k in 3 { w_bi_arg(b, k); w_local_set(b, 15); w_plain_number(b, wm, rt, m, 24 + k); }
            w_plain_kind(b, OK_PLAIN_DATE);
            w_if(b, WT_VOID); w_ctor_calendar(b, wm, rt, m, 3); w_end(b);
        w_end(b);
        w_plain_kind(b, OK_PLAIN_DATE); w_i32_eqz(b);
        w_if(b, WT_VOID);
            for k in 6 {
                w_plain_kind(b, OK_PLAIN_TIME); w_if(b, WT_I64); w_bi_arg(b, k); w_else(b); w_bi_arg(b, k + 3); w_end(b);
                w_local_tee(b, 15); w_i64_const(b, JS_UNDEF); w_i64_ne(b);
                w_if(b, WT_VOID); w_plain_number(b, wm, rt, m, 27 + k); w_end(b);
            }
            w_plain_kind(b, OK_PLAIN_DATETIME); w_if(b, WT_VOID); w_ctor_calendar(b, wm, rt, m, 9); w_end(b);
        w_end(b);
    w_end(b);
    // Constructor arguments are ISO fields regardless of calendar.
    w_i32_const(b, 1); w_local_set(b, 13);
    w_local_get(b, 37); w_f64_const(b, 0.0); w_local_set(b, 37);
    w_plain_join(b, wm, rt, m);
    w_local_set(b, 37);
}

fn w_plain_read(b: u8[>..]&) {
    cal_read(b, 9);
    w_local_get(b, 9); w_f64_load(b, 40); w_local_set(b, 21);
    w_local_get(b, 9); w_i32_load(b, 24); w_f64_convert_i32_u(b); w_local_set(b, 34);
}

fn w_plain_calendar(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&) {
    w_has_tag_local(b, 15, TAG_OBJ);
    w_if(b, WT_VOID);
        w_local_get(b, 15); w_i32_wrap_i64(b); w_i32_load(b, 0); w_local_set(b, 5);
        w_local_get(b, 5); w_i32_const(b, OK_ZONED); w_i32_eq(b);
        for k in 5 {
            if k != 2 { w_local_get(b, 5); w_i32_const(b, OK_PLAIN_DATE + k); w_i32_eq(b); w_i32_or(b); }
        }
        w_if(b, WT_VOID); w_local_get(b, 15); w_i32_wrap_i64(b); w_local_set(b, 5); cal_read(b, 5); cal_string(b, wm, rt, m); w_local_set(b, 15); w_end(b);
    w_end(b);
    w_has_tag_local(b, 15, TAG_STR); w_i32_eqz(b);
    w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Expected calendar identifier"); w_end(b);
    w_i32_const(b, BI_STR_TO_LOWER); w_local_get(b, 15); w_local_get(b, 2); w_i32_const(b, 0);
    w_i64_const(b, JS_UNDEF); w_call(b, rt.fn_call_builtin); w_local_set(b, 15);
    cal_lookup(b, wm, rt, m, 15); cal_is(b, -1);
    w_if(b, WT_VOID);
        w_f64_const(b, 0.0); w_local_set(b, 37);
        w_i32_const(b, MEM_TMP_BUF); w_i32_const(b, 0); w_i32_store(b, 4);
        w_local_get(b, 15); w_i32_const(b, MEM_TMP_BUF); w_call(b, rt.fn_plain_parse);
        w_local_tee(b, 35); w_local_get(b, 35); w_f64_ne(b);
        w_if(b, WT_VOID);
            w_i32_const(b, MEM_TMP_BUF); w_i32_const(b, -1); w_i32_store(b, 4);
            w_local_get(b, 15); w_i32_const(b, MEM_TMP_BUF); w_call(b, rt.fn_plain_parse);
            w_local_tee(b, 35); w_local_get(b, 35); w_f64_ne(b);
            w_if(b, WT_VOID); big_error(b, wm, rt, m, 3, "Unsupported calendar"); w_end(b);
        w_end(b);
        w_i32_const(b, MEM_TMP_BUF); w_i32_load(b, 20); w_f64_convert_i32_u(b); w_local_set(b, 37);
    w_end(b);
}

fn w_plain_updating(b: u8[>..]&) {
    w_is_op(b, BI_PLAIN_WITH); w_is_op(b, BI_PLAIN_ZONED_WITH); w_i32_or(b);
}

fn w_is_zoned_bag(b: u8[>..]&) {
    w_is_op(b, BI_PLAIN_ZONED_BAG); w_is_op(b, BI_PLAIN_ZONED_WITH); w_i32_or(b);
}

// A relativeTo bag uses the date-time field order, including offset
// before second and timeZone before year. Keep the separately supplied
// offset (17) and zone (20) across field access and numeric coercion.
fn w_reference_fields(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&, offset: bool) {
    w_is_op(b, BI_PLAIN_REFERENCE); w_is_op(b, BI_PLAIN_ZONED_BAG); w_i32_or(b);
    if offset { w_is_op(b, BI_PLAIN_ZONED_WITH); w_i32_or(b); }
    w_if(b, WT_VOID);
        if offset {
            instant_option(b, wm, rt, m, "offset");
            w_if(b, WT_VOID);
                w_i32_const(b, 1); w_local_set(b, 11);
                w_local_get(b, 15); w_i32_const(b, 2); w_call(b, rt.fn_to_prim); w_local_set(b, 17);
                w_has_tag_local(b, 17, TAG_STR); w_i32_eqz(b);
                w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Expected an offset string"); w_end(b);
                // Reject malformed syntax immediately, defer matching the
                // zone until all fields and options have been observed.
                w_local_get(b, 17); w_call(b, rt.fn_offset_ns); w_local_tee(b, 36); w_local_get(b, 36);
                w_f64_ne(b); w_instant_check(b, wm, rt, m);
            w_end(b);
        } else {
            instant_option(b, wm, rt, m, "timeZone");
            w_if(b, WT_VOID);
                w_local_get(b, 16); w_local_get(b, 14);
                w_local_get(b, 15); w_local_set(b, 16); w_zone_code(b, wm, rt, m);
                w_local_get(b, 14); w_i32_const(b, 1440); w_i32_add(b); w_i64_extend_i32_u(b); w_local_set(b, 20);
                w_local_set(b, 14); w_local_set(b, 16);
            w_else(b);
                w_bi_case(b, BI_PLAIN_ZONED_BAG); w_type_error(b, wm, rt, m, "Missing time zone"); w_end(b);
            w_end(b);
        }
    w_end(b);
}

// For the Gregorian family, a corresponding ISO year is determined
// before constraining the day. A named Japanese era can cross the
// actual transition date, so derive the resulting era from the date.
fn w_plain_era_fields(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&) {
    cal_is(b, CAL_ISO); cal_is(b, CAL_CHINESE); w_i32_or(b); cal_is(b, CAL_DANGI); w_i32_or(b); w_i32_eqz(b);
    w_if(b, WT_VOID);
        w_local_get(b, 16); w_push_static_str(b, wm, rt, m, "era"); w_call(b, rt.fn_prop_get);
        w_local_tee(b, 15); w_i64_const(b, JS_UNDEF); w_i64_ne(b);
        w_if(b, WT_VOID);
            w_local_get(b, 15); w_i32_const(b, 2); w_call(b, rt.fn_to_prim); w_local_set(b, 15);
            w_has_tag_local(b, 15, TAG_STR); w_i32_eqz(b);
            w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Expected string era"); w_end(b);
            w_f64_const(b, -1.0); w_local_set(b, 38);
            let labels: const u8[:][5] = ["ce","bce","be","roc","broc"];
            for k in 10 {
                let name = if k < 5 { labels[k] } else { cal_japanese_name(k - 5) };
                if k < 2 { cal_is(b, CAL_GREGORY); cal_is(b, CAL_JAPANESE); w_i32_or(b); }
                else if k == 2 { cal_is(b, CAL_BUDDHIST); }
                else if k < 5 { cal_is(b, CAL_ROC); }
                else { cal_is(b, CAL_JAPANESE); }
                instant_is(b, wm, rt, m, name);
                if k < 2 { instant_is(b, wm, rt, m, if k == 0 { "ad" } else { "bc" }); w_i32_or(b); }
                w_i32_and(b);
                w_if(b, WT_VOID); w_f64_const(b, (k + 1) as f64); w_local_set(b, 38); w_end(b);
            }
            let extra: const u8[:][6] = ["am", "aa", "ah", "bh", "shaka", "ap"];
            for k in 6 {
                if k == 0 { cal_is(b, CAL_COPTIC); cal_is(b, CAL_ETHIOPIC); w_i32_or(b); cal_is(b, CAL_HEBREW); w_i32_or(b); }
                else if k == 1 { cal_is(b, CAL_ETHIOPIC); cal_is(b, CAL_ETHIOAA); w_i32_or(b); }
                else if k < 4 { cal_is(b, CAL_CIVIL); cal_is(b, CAL_TBLA); w_i32_or(b); cal_is(b, CAL_UMALQURA); w_i32_or(b); }
                else { cal_is(b, if k == 4 { CAL_INDIAN } else { CAL_PERSIAN }); }
                instant_is(b, wm, rt, m, extra[k]); w_i32_and(b);
                w_if(b, WT_VOID); w_f64_const(b, (k + 11) as f64); w_local_set(b, 38); w_end(b);
            }
        w_end(b);
        w_local_get(b, 16); w_push_static_str(b, wm, rt, m, "eraYear"); w_call(b, rt.fn_prop_get);
        w_local_tee(b, 15); w_i64_const(b, JS_UNDEF); w_i64_ne(b);
        w_if(b, WT_VOID);
            w_plain_number(b, wm, rt, m, 39); w_f64_const(b, 1.0); w_local_set(b, 40);
        w_end(b);
    w_end(b);
}

fn w_plain_resolve_era(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&) {
    w_local_get(b, 38); w_f64_const(b, 0.0); w_f64_ne(b);
    w_local_get(b, 40); w_f64_const(b, 0.0); w_f64_ne(b); w_i32_ne(b);
    w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "era and eraYear must be supplied together"); w_end(b);
    w_local_get(b, 40); w_f64_const(b, 0.0); w_f64_ne(b);
    w_if(b, WT_VOID);
        w_local_get(b, 38); w_f64_const(b, 0.0); w_f64_lt(b);
        w_if(b, WT_VOID); big_error(b, wm, rt, m, 3, "Unknown era for calendar"); w_end(b);
        w_local_get(b, 24); w_local_set(b, 41);
        w_local_get(b, 38); w_f64_const(b, 2.0); w_f64_eq(b);
        w_local_get(b, 38); w_f64_const(b, 5.0); w_f64_eq(b); w_i32_or(b);
        w_local_get(b, 38); w_f64_const(b, 14.0); w_f64_eq(b); w_i32_or(b);
        w_if(b, WT_F64); w_f64_const(b, 1.0); w_local_get(b, 39); w_f64_sub(b);
        w_else(b); w_local_get(b, 39); w_end(b); w_local_set(b, 24);
        for k in 5 {
            w_local_get(b, 38); w_f64_const(b, (k + 6) as f64); w_f64_eq(b);
            w_if(b, WT_VOID);
                w_local_get(b, 24); w_f64_const(b, cal_japanese_base(k) as f64); w_f64_add(b); w_local_set(b, 24);
            w_end(b);
        }
        cal_is(b, CAL_ETHIOPIC); w_local_get(b, 38); w_f64_const(b, 12.0); w_f64_eq(b); w_i32_and(b);
        w_if(b, WT_VOID); w_local_get(b, 24); w_f64_const(b, 5500.0); w_f64_sub(b); w_local_set(b, 24); w_end(b);
        cal_year(b, true); w_local_set(b, 24);
        w_local_get(b, 15); w_i64_const(b, JS_UNDEF); w_i64_ne(b);
        w_local_get(b, 41); w_local_get(b, 24); w_f64_ne(b); w_i32_and(b);
        w_if(b, WT_VOID); big_error(b, wm, rt, m, 3, "Year conflicts with era"); w_end(b);
        w_i32_const(b, 1); w_local_set(b, 11);
    w_end(b);
}

fn w_plain_bag(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&) {
    let names: const u8[:][9] = ["year", "month", "day", "hour", "minute", "second", "millisecond", "microsecond", "nanosecond"];
    let order: i64[9] = [2, 3, 7, 6, 4, 1, 8, 5, 0];
    w_plain_updating(b); w_if(b, WT_VOID);
        // Reject Temporal instances before observing calendar and timeZone.
        w_is_objlike_local(b, 16); w_i32_eqz(b);
        w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Expected partial fields"); w_end(b);
        w_local_get(b, 16); w_i32_wrap_i64(b); w_i32_load(b, 0); w_local_tee(b, 5);
        w_i32_const(b, OK_PLAIN_DATE); w_i32_sub(b); w_i32_const(b, 5); w_i32_lt_u(b);
        w_local_get(b, 5); w_i32_const(b, OK_ZONED); w_i32_eq(b); w_i32_or(b);
        w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Expected partial fields"); w_end(b);
        for k in 2 {
            w_local_get(b, 16);
            if k == 0 { w_push_static_str(b, wm, rt, m, "calendar"); } else { w_push_static_str(b, wm, rt, m, "timeZone"); }
            w_call(b, rt.fn_prop_get); w_i64_const(b, JS_UNDEF); w_i64_ne(b);
            w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Unexpected calendar or time zone"); w_end(b);
        }
        cal_split(b, rt, 37); cal_save_code(b, rt); w_local_get(b, 25); w_f64_const(b, 1.0); w_f64_add(b); w_local_set(b, 25);
        w_local_get(b, 34); w_f64_const(b, 1000.0); w_f64_div(b); w_f64_floor(b); w_local_set(b, 31);
        w_local_get(b, 34); w_local_get(b, 31); w_f64_const(b, 1000.0); w_f64_mul(b); w_f64_sub(b); w_local_set(b, 32);
        w_plain_kind(b, OK_YEAR_MONTH); w_if(b, WT_VOID); w_f64_const(b, 1.0); w_local_set(b, 26); w_end(b);
        w_plain_kind(b, OK_MONTH_DAY); cal_arithmetic(b, 37); w_i32_eqz(b); w_i32_and(b);
        w_if(b, WT_VOID); w_f64_const(b, 1972.0); w_local_set(b, 24); w_end(b);
    w_else(b);
        w_plain_kind(b, OK_PLAIN_TIME);
        w_if(b, WT_VOID);
            w_f64_const(b, 1970.0); w_local_set(b, 24);
            w_f64_const(b, 1.0); w_local_set(b, 25); w_f64_const(b, 1.0); w_local_set(b, 26);
        w_else(b);
            w_local_get(b, 16); w_push_static_str(b, wm, rt, m, "calendar"); w_call(b, rt.fn_prop_get);
            w_local_tee(b, 15); w_i64_const(b, JS_UNDEF); w_i64_ne(b);
            w_if(b, WT_VOID);
                w_plain_calendar(b, wm, rt, m);
            w_end(b);
        w_end(b);
        w_plain_kind(b, OK_YEAR_MONTH); w_if(b, WT_VOID); w_f64_const(b, 1.0); w_local_set(b, 26); w_end(b);
    w_end(b);
    for k in order {
        if k < 3 {
            w_plain_kind(b, OK_PLAIN_TIME); w_i32_eqz(b);
            if k == 2 { w_plain_kind(b, OK_YEAR_MONTH); w_i32_eqz(b); w_i32_and(b); }
        } else { w_plain_has_time(b); }
        w_if(b, WT_VOID);
            w_local_get(b, 16); w_push_static_str(b, wm, rt, m, names[k]); w_call(b, rt.fn_prop_get);
            w_local_tee(b, 15); w_i64_const(b, JS_UNDEF); w_i64_ne(b);
            w_if(b, WT_VOID);
                w_plain_number(b, wm, rt, m, 24 + k);
                if k == 0 {
                    cal_year(b, true); w_local_set(b, 24);
                    // An ISO month-day needs only the leap-year cycle,
                    // even when the input year cannot fit in an i32.
                    w_plain_kind(b, OK_MONTH_DAY); cal_is(b, CAL_ISO); w_i32_and(b);
                    w_if(b, WT_VOID);
                        w_local_get(b, 24); w_f64_const(b, 400.0); w_call(b, rt.fn_fmod_f64); w_local_set(b, 24);
                    w_end(b);
                }
                if k == 1 { w_i32_const(b, 1); w_local_set(b, 10); }
                if k == 1 || k == 2 {
                    w_local_get(b, 24 + k); w_f64_const(b, 1.0); w_f64_lt(b); w_instant_check(b, wm, rt, m);
                }
                w_i32_const(b, 1); w_local_set(b, 11);
            w_else(b);
                w_plain_updating(b); w_i32_eqz(b);
                if k == 0 {
                    w_plain_kind(b, OK_MONTH_DAY); w_local_get(b, 10); w_i32_and(b);
                    cal_is(b, CAL_ISO); w_i32_eqz(b); w_i32_and(b); w_i32_or(b);
                }
                w_if(b, WT_VOID);
                    if k == 0 {
                        w_local_get(b, 40); w_f64_const(b, 0.0); w_f64_eq(b);
                        w_if(b, WT_VOID);
                        w_plain_kind(b, OK_MONTH_DAY);
                        w_if(b, WT_VOID);
                            cal_is(b, CAL_ISO); w_i32_eqz(b); w_local_get(b, 10); w_i32_and(b);
                            w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Month requires a calendar year"); w_end(b);
                            w_f64_const(b, 1972.0); w_local_set(b, 24);
                            w_f64_const(b, 1.0); w_local_set(b, 44);
                        w_else(b); w_type_error(b, wm, rt, m, "Missing year"); w_end(b);
                        w_end(b);
                    }
                    if k == 2 { w_type_error(b, wm, rt, m, "Missing day"); }
                w_end(b);
            w_end(b);
            if k == 8 || k == 5 { w_reference_fields(b, wm, rt, m, k == 8); }
            if k == 1 {
                w_local_get(b, 16); w_push_static_str(b, wm, rt, m, "monthCode"); w_call(b, rt.fn_prop_get);
                w_local_tee(b, 15); w_i64_const(b, JS_UNDEF); w_i64_ne(b);
                w_if(b, WT_VOID);
                    w_i32_const(b, 1); w_local_set(b, 11);
                    w_plain_updating(b); w_local_get(b, 10); w_i32_eqz(b); w_i32_and(b);
                    w_if(b, WT_VOID); w_f64_const(b, 0.0); w_local_set(b, 25); w_end(b);
                    w_local_get(b, 15); w_i32_const(b, 2); w_call(b, rt.fn_to_prim); w_local_set(b, 15);
                    w_has_tag_local(b, 15, TAG_STR); w_i32_eqz(b);
                    w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Expected string month code"); w_end(b);
                    w_local_get(b, 15); w_i32_wrap_i64(b); w_local_tee(b, 5); w_i32_load(b, 0); w_local_tee(b, 14);
                    w_i32_const(b, 4); w_i32_eq(b);
                    w_if(b, WT_VOID);
                        w_local_get(b, 5); w_i32_load8_u(b, 11); w_i32_const(b, 76); w_i32_ne(b); w_instant_check(b, wm, rt, m);
                    w_else(b);
                        w_local_get(b, 14); w_i32_const(b, 3); w_i32_ne(b); w_instant_check(b, wm, rt, m);
                    w_end(b);
                    w_local_get(b, 5); w_i32_load8_u(b, 8); w_i32_const(b, 77); w_i32_ne(b); w_instant_check(b, wm, rt, m);
                    for j in 2 {
                        w_local_get(b, 5); w_i32_load8_u(b, 9 + j); w_i32_const(b, 48); w_i32_sub(b); w_local_tee(b, 6 + j);
                        w_i32_const(b, 9); w_i32_gt_u(b); w_instant_check(b, wm, rt, m);
                    }
                    w_local_get(b, 6); w_i32_const(b, 10); w_i32_mul(b); w_local_get(b, 7); w_i32_add(b); w_f64_convert_i32_u(b); w_local_set(b, 23);
                w_else(b);
                    w_local_get(b, 25); w_f64_const(b, 0.0); w_f64_eq(b);
                    w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Missing month"); w_end(b);
                w_end(b);
            }
        w_end(b);
        if k == 2 { w_plain_era_fields(b, wm, rt, m); }
        if k == 0 { w_plain_resolve_era(b, wm, rt, m); }
    }
    w_local_get(b, 11); w_i32_eqz(b); w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Missing Temporal fields"); w_end(b);
    // Zoned options reuse local 10 for the offset policy. Preserve the
    // presence of an explicit month before reading those options.
    w_local_get(b, 10); w_f64_convert_i32_u(b); w_local_set(b, 43);
    w_is_zoned_bag(b);
    w_if(b, WT_VOID); w_zoned_options(b, wm, rt, m, false);
    w_else(b); w_plain_overflow(b, wm, rt, m); w_end(b);
    // Validate non-ISO years before reducing a month-day to its reference year.
    cal_is(b, CAL_ISO); w_i32_eqz(b); w_local_get(b, 24); w_f64_abs(b);
    w_f64_const(b, 400000.0); w_f64_gt(b); w_i32_and(b); w_instant_check(b, wm, rt, m);
    // Without a year a month code identifies a reference date directly.
    // The ordinal is only meaningful after selecting that calendar year.
    w_local_get(b, 44); w_f64_const(b, 0.0); w_f64_ne(b); cal_arithmetic(b, 37); w_i32_and(b);
    w_if(b, WT_VOID);
        w_local_get(b, 23); w_f64_const(b, 13.0); w_f64_gt(b); w_instant_check(b, wm, rt, m);
        w_local_get(b, 37); w_i32_trunc_sat_f64_u(b);
        w_local_get(b, 23); w_i32_trunc_sat_f64_u(b);
        w_local_get(b, 14); w_i32_const(b, 4); w_i32_eq(b); w_i32_const(b, 4); w_i32_shl(b); w_i32_or(b);
        cal_reference(b, rt);
        w_i64_const(b, 1); w_local_set(b, 18);
    w_else(b);
    // Check calendar suitability only after converting all required fields.
    w_local_get(b, 14); w_if(b, WT_VOID);
        cal_lunar(b, 37);
        w_if(b, WT_VOID);
            w_local_get(b, 23); w_f64_const(b, 12.0); w_f64_gt(b); w_instant_check(b, wm, rt, m);
            w_local_get(b, 23); w_f64_const(b, 16.0); w_f64_const(b, 0.0);
            w_local_get(b, 14); w_i32_const(b, 4); w_i32_eq(b); w_select(b); w_f64_add(b); w_local_set(b, 42);
            cal_apply_code(b, rt); w_f64_const(b, 1.0); w_f64_add(b); w_local_set(b, 23);
        w_else(b);
            w_local_get(b, 14); w_i32_const(b, 4); w_i32_eq(b); w_instant_check(b, wm, rt, m);
        w_end(b);
        w_local_get(b, 23); cal_months(b, rt, 37); w_f64_gt(b); w_local_get(b, 23); w_f64_const(b, 1.0); w_f64_lt(b);
        w_i32_or(b); w_instant_check(b, wm, rt, m);
        w_local_get(b, 25); w_f64_const(b, 0.0); w_f64_ne(b); w_local_get(b, 25); w_local_get(b, 23); w_f64_ne(b); w_i32_and(b);
        w_instant_check(b, wm, rt, m); w_local_get(b, 23); w_local_set(b, 25);
    w_else(b);
        w_local_get(b, 42); w_f64_const(b, 0.0); w_f64_ne(b); w_local_get(b, 43); w_f64_const(b, 0.0); w_f64_eq(b); w_i32_and(b);
        w_if(b, WT_VOID); cal_apply_code(b, rt); w_f64_const(b, 1.0); w_f64_add(b); w_local_set(b, 25); w_end(b);
    w_end(b);
    w_plain_join(b, wm, rt, m);
    w_end(b);
}

// A bracketed time zone precedes any key-value annotations. Route these
// strings through ZonedDateTime so Z, the numeric offset and the zone are
// reconciled before choosing the local date.
fn w_reference_string(b: u8[>..]&, rt: const RtPlan&) {
    w_local_get(b, 16); w_i32_wrap_i64(b); w_local_tee(b, 5); w_i32_load(b, 0);
    date_advance(b, 8); w_local_get(b, 5); w_i32_add(b); w_local_set(b, 6);
    w_block(b, WT_VOID);
        for k in 2 {
            w_loop(b, WT_VOID);
                w_local_get(b, 5); w_local_get(b, 6); w_i32_ge_u(b); w_br_if(b, 1);
                if k == 1 { date_is(b, 61); w_br_if(b, 1); }
                date_is(b, if k == 0 { 91 } else { 93 }); date_advance(b, 1); w_i32_eqz(b); w_br_if(b, 0);
            w_end(b);
        }
        w_builtin_one(b, rt, BI_ZONE_FROM, 16, 11); w_local_set(b, 16);
    w_end(b);
}

fn w_plain_from(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&) {
    w_bi_arg(b, 0); w_local_set(b, 16);
    w_is_op(b, BI_PLAIN_REFERENCE); w_has_tag_local(b, 16, TAG_STR); w_i32_and(b);
    w_if(b, WT_VOID); w_reference_string(b, rt); w_end(b);
    w_has_tag_local(b, 16, TAG_STR);
    w_if(b, WT_VOID);
        w_i32_const(b, MEM_TMP_BUF); w_local_get(b, 12); w_i32_store(b, 4);
        w_local_get(b, 16); w_i32_const(b, MEM_TMP_BUF); w_call(b, rt.fn_plain_parse); w_local_set(b, 21);
        w_i32_const(b, MEM_TMP_BUF); w_i32_load(b, 20); w_f64_convert_i32_u(b); w_local_set(b, 37);
        w_local_get(b, 21); w_local_get(b, 21); w_f64_ne(b); w_instant_check(b, wm, rt, m);
        w_i32_const(b, MEM_TMP_BUF); w_i32_load(b, 0); w_f64_convert_i32_u(b); w_local_set(b, 34);
        w_plain_overflow(b, wm, rt, m);
    w_else(b);
        w_is_objlike_local(b, 16); w_i32_eqz(b);
        w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Expected ISO string or object"); w_end(b);
        w_local_get(b, 16); w_i32_wrap_i64(b); w_local_tee(b, 9); w_i32_load(b, 0); w_local_set(b, 10);
        w_local_get(b, 10); w_local_get(b, 12); w_i32_eq(b); w_local_tee(b, 5); w_i64_extend_i32_u(b); w_local_set(b, 18);
        w_local_get(b, 5);
        w_local_get(b, 10); w_i32_const(b, OK_PLAIN_DATETIME); w_i32_eq(b); w_i32_or(b);
        w_local_get(b, 10); w_i32_const(b, OK_PLAIN_DATE); w_i32_eq(b); w_plain_kind(b, OK_PLAIN_DATETIME); w_i32_and(b); w_i32_or(b);
        w_local_get(b, 10); w_i32_const(b, OK_ZONED); w_i32_eq(b); w_i32_or(b);
        w_if(b, WT_VOID);
            w_plain_read(b);
            w_local_get(b, 10); w_i32_const(b, OK_ZONED); w_i32_eq(b);
            w_if(b, WT_VOID);
                w_local_get(b, 9); w_i32_load(b, 28); w_local_tee(b, 14); w_i32_const(b, UTC_ZONE); w_i32_ne(b);
                w_local_get(b, 14); w_i32_const(b, 1440); w_i32_add(b); w_i64_extend_i32_u(b); w_local_set(b, 20);
                w_if(b, WT_VOID);
                    w_local_get(b, 21); zone_offset_ms(b, rt, 14, 21); w_local_tee(b, 36);
                    w_f64_add(b); w_local_set(b, 21);
                    w_local_get(b, 36); w_f64_const(b, 1000000.0); w_f64_mul(b); w_local_set(b, 36);
                    w_i64_const(b, 1); w_local_set(b, 17);
                w_end(b);
            w_end(b);
            w_plain_overflow(b, wm, rt, m);
        w_else(b); w_plain_bag(b, wm, rt, m); w_end(b);
    w_end(b);
}

fn w_plain_convert(b: u8[>..]&, rt: const RtPlan&, arg: i64) {
    w_bi_arg(b, arg); w_local_set(b, 15);
    for k in 5 {
        w_plain_kind(b, OK_PLAIN_DATE + k);
        w_if(b, WT_VOID); w_builtin_one(b, rt, BI_PLAIN_FROM + k * PLAIN_STRIDE, 15, 11); w_local_set(b, 16); w_end(b);
    }
}

fn w_plain_compare(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&) {
    w_bi_case(b, BI_PLAIN_COMPARE);
        w_plain_convert(b, rt, 0); w_local_get(b, 16); w_local_set(b, 1);
        w_plain_convert(b, rt, 1);
    w_else(b);
        w_plain_brand(b, wm, rt, m); w_plain_convert(b, rt, 0);
    w_end(b);
    w_local_get(b, 1); w_i32_wrap_i64(b); w_local_set(b, 9); w_plain_read(b);
    w_local_get(b, 16); w_i32_wrap_i64(b); w_local_tee(b, 9); w_f64_load(b, 40); w_local_set(b, 22);
    w_local_get(b, 21); w_local_get(b, 22); w_f64_eq(b);
    w_if(b, WT_VOID);
        w_local_get(b, 34); w_local_set(b, 21); w_local_get(b, 9); w_i32_load(b, 24); w_f64_convert_i32_u(b); w_local_set(b, 22);
    w_end(b);
    w_bi_case(b, BI_PLAIN_EQUALS);
        w_i64_const(b, JS_TRUE); w_i64_const(b, JS_FALSE); w_local_get(b, 21); w_local_get(b, 22); w_f64_eq(b);
        w_local_get(b, 9); w_i32_load(b, 48); w_f64_convert_i32_u(b); w_local_get(b, 37); w_f64_eq(b); w_i32_and(b); w_select(b); w_return(b);
    w_end(b);
    w_local_get(b, 21); w_local_get(b, 22); w_f64_gt(b); w_local_get(b, 21); w_local_get(b, 22); w_f64_lt(b);
    w_i32_sub(b); w_f64_convert_i32_s(b); w_call(b, rt.fn_box_f64); w_return(b);
}

fn w_plain_clock_options(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&) {
    // The shared rounding code uses 12 for the rounding mode.
    w_local_get(b, 12); w_i64_extend_i32_u(b); w_local_set(b, 20);
    w_i32_const(b, 0); w_local_set(b, 12);
    instant_options(b, wm, rt, m, BI_PLAIN_STRING);
    w_local_get(b, 10); w_i32_const(b, -4); w_i32_eq(b);
    w_if(b, WT_VOID);
        w_local_get(b, 4); w_i64_const(b, JS_UNDEF); w_i64_ne(b);
        w_if(b, WT_VOID);
            w_local_get(b, 32); w_f64_const(b, 1.0); w_f64_ne(b); w_instant_check(b, wm, rt, m);
            w_local_get(b, 4); w_i32_wrap_i64(b); w_local_tee(b, 5); w_i32_load(b, 28); w_local_set(b, 14);
            w_local_get(b, 9); w_f64_load(b, 40); w_local_set(b, 21);
            w_zoned_day_bounds(b, wm, rt, m);
            // Compare elapsed time to the actual day length in nanoseconds.
            w_local_get(b, 5); w_f64_load(b, 40); w_local_get(b, 24); w_f64_sub(b); w_f64_const(b, 1000000.0); w_f64_mul(b);
            w_local_get(b, 5); w_i32_load(b, 24); w_f64_convert_i32_u(b); w_f64_add(b); w_local_set(b, 34);
            w_local_get(b, 25); w_local_get(b, 24); w_f64_sub(b); w_f64_const(b, 1000000.0); w_f64_mul(b); w_local_set(b, 33);
            w_local_get(b, 25); w_local_get(b, 24);
            w_local_get(b, 12); w_i32_const(b, 1); w_i32_eq(b);
            w_if(b, WT_I32); w_local_get(b, 34); w_f64_const(b, 0.0); w_f64_ne(b);
            w_else(b);
                w_local_get(b, 12); w_i32_const(b, 2); w_i32_ge_u(b);
                w_local_get(b, 34); w_f64_const(b, 2.0); w_f64_mul(b); w_local_tee(b, 34); w_local_get(b, 33); w_f64_gt(b);
                w_local_get(b, 34); w_local_get(b, 33); w_f64_eq(b); w_local_get(b, 12); w_i32_const(b, 2); w_i32_eq(b);
                w_i32_and(b); w_i32_or(b); w_i32_and(b);
            w_end(b);
            w_select(b); w_ms_to_ns(b, rt); w_local_set(b, 15); w_timestamp_new(b, wm, rt, m, true);
        w_end(b);
    w_end(b);
    instant_round(b, wm, rt, m, true);
    w_local_get(b, 4); w_i64_const(b, JS_UNDEF); w_i64_ne(b);
    w_if(b, WT_VOID);
        w_local_get(b, 4); w_i32_wrap_i64(b); w_local_tee(b, 5); w_i32_load(b, 28); w_local_set(b, 14);
        w_local_get(b, 5); w_f64_load(b, 40); w_local_set(b, 22);
        w_local_get(b, 21); zone_offset_ms(b, rt, 14, 22); w_f64_sub(b); w_local_set(b, 22);
        w_local_get(b, 22); zone_offset_ms(b, rt, 14, 22); w_f64_add(b); w_local_get(b, 21); w_f64_eq(b);
        w_if(b, WT_VOID);
            w_local_get(b, 22); w_ms_to_ns(b, rt); w_i32_wrap_i64(b);
            w_local_get(b, 34); w_i64_trunc_sat_f64_s(b); w_call(b, rt.fn_bigint_from_i64); w_i32_wrap_i64(b);
            w_call(b, rt.fn_big_add); w_big_tag(b); w_local_set(b, 15); w_timestamp_new(b, wm, rt, m, true);
        w_end(b);
        w_zoned_from_wall(b, wm, rt, m);
    w_end(b);
    w_local_get(b, 20); w_i32_wrap_i64(b); w_local_set(b, 12);
    w_plain_range(b, wm, rt, m);
}

fn w_plain_text(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&) {
    w_i32_const(b, -1); w_local_set(b, 10);
    cal_is(b, CAL_ISO); w_i32_eqz(b); w_local_set(b, 13);
    w_bi_case(b, BI_PLAIN_STRING);
        w_plain_kind(b, OK_PLAIN_TIME); w_i32_eqz(b);
        w_if(b, WT_VOID);
            w_bi_arg(b, 0); w_local_tee(b, 16); w_i64_const(b, JS_UNDEF); w_i64_ne(b);
            w_if(b, WT_VOID);
                w_is_objlike_local(b, 16); w_i32_eqz(b);
                w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Expected Temporal options"); w_end(b);
                instant_option(b, wm, rt, m, "calendarName");
                w_if(b, WT_VOID);
                    instant_str(b, wm, rt, m);
                    w_block(b, WT_VOID);
                        instant_is(b, wm, rt, m, "auto"); w_br_if(b, 0);
                        instant_is(b, wm, rt, m, "never"); w_if(b, WT_VOID); w_i32_const(b, 0); w_local_set(b, 13); w_br(b, 1); w_end(b);
                        instant_is(b, wm, rt, m, "always"); w_if(b, WT_VOID); w_i32_const(b, 1); w_local_set(b, 13); w_br(b, 1); w_end(b);
                        instant_is(b, wm, rt, m, "critical"); w_if(b, WT_VOID); w_i32_const(b, 2); w_local_set(b, 13); w_br(b, 1); w_end(b);
                        big_error(b, wm, rt, m, 3, "Invalid calendarName");
                    w_end(b);
                w_end(b);
            w_end(b);
        w_end(b);
        w_plain_has_time(b);
        w_if(b, WT_VOID); w_plain_clock_options(b, wm, rt, m); w_end(b);
    w_end(b);
    w_date_split(b); w_i32_const(b, MEM_TMP_BUF); w_local_set(b, 5);
    w_plain_kind(b, OK_PLAIN_TIME); w_i32_eqz(b);
    w_if(b, WT_VOID);
        w_plain_kind(b, OK_MONTH_DAY); w_i32_eqz(b); w_local_get(b, 13); w_i32_or(b); cal_is(b, CAL_ISO); w_i32_eqz(b); w_i32_or(b);
        w_if(b, WT_VOID); w_date_year_text(b, true); w_date_char(b, 45); w_end(b);
        w_date_digits(b, 25, 2);
        w_plain_kind(b, OK_YEAR_MONTH); w_i32_eqz(b); w_local_get(b, 13); w_i32_or(b); cal_is(b, CAL_ISO); w_i32_eqz(b); w_i32_or(b);
        w_if(b, WT_VOID); w_date_char(b, 45); w_date_digits(b, 26, 2); w_end(b);
    w_end(b);
    w_plain_kind(b, OK_PLAIN_DATETIME); w_if(b, WT_VOID); w_date_char(b, 84); w_end(b);
    w_plain_has_time(b);
    w_if(b, WT_VOID); instant_clock_text(b); w_end(b);
    w_i32_const(b, MEM_TMP_BUF); w_local_get(b, 5); w_i32_const(b, MEM_TMP_BUF); w_i32_sub(b);
    w_call(b, rt.fn_str_alloc); w_local_set(b, 15);
    w_local_get(b, 13); w_if(b, WT_VOID);
        w_local_get(b, 15); w_local_get(b, 13); w_i32_const(b, 2); w_i32_eq(b);
        cal_suffix(b, wm, rt, m);
        w_call(b, rt.fn_str_concat); w_return(b);
    w_end(b);
    w_local_get(b, 15); w_return(b);
}

// Read overflow after converting the duration. PlainTime has no options.
fn w_plain_overflow(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&) {
    w_bi_arg(b, 1); w_local_tee(b, 16); w_i64_const(b, JS_UNDEF); w_i64_ne(b);
    w_if(b, WT_VOID);
        w_is_objlike_local(b, 16); w_i32_eqz(b);
        w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Expected Temporal options"); w_end(b);
        instant_option(b, wm, rt, m, "overflow");
        w_if(b, WT_VOID);
            instant_str(b, wm, rt, m); instant_is(b, wm, rt, m, "reject"); w_local_tee(b, 13);
            instant_is(b, wm, rt, m, "constrain"); w_i32_or(b); w_i32_eqz(b);
            w_if(b, WT_VOID); big_error(b, wm, rt, m, 3, "Invalid overflow"); w_end(b);
        w_end(b);
    w_end(b);
}

// Month and year have already been balanced. At most three days can
// overflow a month after adding years and months to a valid ISO date.
fn w_plain_regulate_day(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&, id: i64) {
    cal_arithmetic(b, id);
    w_if(b, WT_VOID);
        w_local_get(b, 26); cal_length(b, rt, id, false); w_f64_gt(b);
        w_if(b, WT_VOID);
            w_local_get(b, 13); w_instant_check(b, wm, rt, m);
            cal_length(b, rt, id, false); w_local_set(b, 26);
        w_end(b);
    w_else(b);
        w_block(b, WT_VOID); w_loop(b, WT_VOID);
            w_invalid_day(b); w_i32_eqz(b); w_br_if(b, 1);
            w_local_get(b, 13); w_instant_check(b, wm, rt, m);
            w_local_get(b, 26); w_f64_const(b, 1.0); w_f64_sub(b); w_local_set(b, 26);
            w_br(b, 0);
        w_end(b); w_end(b);
    w_end(b);
}

fn w_plain_add(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&) {
    w_bi_arg(b, 0); w_local_set(b, 15);
    w_builtin_one(b, rt, BI_DURATION_FROM, 15, 11); w_i32_wrap_i64(b); w_local_tee(b, 9); w_i32_load(b, 24); w_local_set(b, 14);
    w_plain_kind(b, OK_PLAIN_TIME); w_i32_eqz(b);
    w_if(b, WT_VOID); w_plain_overflow(b, wm, rt, m); w_end(b);
    w_plain_kind(b, OK_YEAR_MONTH);
    w_if(b, WT_VOID);
        for k in 8 {
            w_local_get(b, 14); w_f64_load(b, (k + 2) * 8); w_f64_const(b, 0.0); w_f64_ne(b);
            w_if(b, WT_VOID); big_error(b, wm, rt, m, 3, "Year-month arithmetic requires years and months"); w_end(b);
        }
        cal_split(b, rt, 37); cal_save_code(b, rt);
        w_local_get(b, 24); w_f64_const(b, -271821.0); w_f64_eq(b);
        w_local_get(b, 25); w_f64_const(b, 3.0); w_f64_eq(b); w_i32_and(b);
        w_instant_check(b, wm, rt, m);
        for k in 2 {
            w_local_get(b, 24 + k); w_local_get(b, 14); w_f64_load(b, k * 8);
            w_f64_const(b, -1.0); w_f64_const(b, 1.0); w_is_op(b, BI_PLAIN_SUBTRACT); w_select(b);
            w_f64_mul(b); w_f64_add(b); w_local_set(b, 24 + k);
            if k == 0 {
                cal_lunar(b, 37); w_if(b, WT_VOID); cal_apply_code(b, rt); w_local_set(b, 25); w_end(b);
            }
        }
        w_f64_const(b, 1.0); w_local_set(b, 26); cal_balance(b, rt, 37); cal_join(b, rt, 37); w_br(b, 2);
    w_end(b);
    w_local_get(b, 9); w_i32_load(b, 32); w_local_set(b, 7);
    w_bi_case(b, BI_PLAIN_SUBTRACT); w_local_get(b, 7); w_call(b, rt.fn_big_neg); w_local_set(b, 7); w_end(b);
    // A zoned duration applies calendar fields in local time, then adds
    // elapsed clock nanoseconds to the resolved instant. Calendar-free
    // additions preserve which side of a repeated hour the receiver is on.
    w_local_get(b, 4); w_i64_const(b, JS_UNDEF); w_i64_ne(b);
    w_if(b, WT_VOID);
        w_local_get(b, 14); w_f64_load(b, 24); w_call(b, rt.fn_big_number); w_i32_wrap_i64(b);
        w_ns_scale(b, rt, 86400000000000); w_call(b, rt.fn_big_mul); w_local_set(b, 6);
        w_bi_case(b, BI_PLAIN_SUBTRACT); w_local_get(b, 6); w_call(b, rt.fn_big_neg); w_local_set(b, 6); w_end(b);
        w_local_get(b, 7); w_local_get(b, 6); w_call(b, rt.fn_big_sub); w_i64_extend_i32_u(b); w_local_set(b, 18);
        w_local_get(b, 6); w_local_set(b, 7);
        w_local_get(b, 4); w_i32_wrap_i64(b); w_i32_load(b, 28);
        w_local_get(b, 4); w_i32_wrap_i64(b); w_i32_load(b, 0); w_i32_const(b, OK_PLAIN_DATETIME); w_i32_eq(b);
        w_i32_const(b, 1440); w_i32_mul(b); w_i32_sub(b); w_i64_extend_i32_u(b); w_local_set(b, 19);
        for k in 4 {
            w_local_get(b, 14); w_f64_load(b, k * 8); w_f64_const(b, 0.0); w_f64_eq(b);
            if k != 0 { w_i32_and(b); }
        }
        w_if(b, WT_VOID);
            w_local_get(b, 4); w_i32_wrap_i64(b); w_i32_load(b, 32); w_local_get(b, 18); w_i32_wrap_i64(b);
            w_call(b, rt.fn_big_add); w_big_tag(b); w_local_set(b, 15);
            w_local_get(b, 19); w_i32_wrap_i64(b); w_local_set(b, 14);
            w_timestamp_new(b, wm, rt, m, true);
        w_end(b);
    w_end(b);
    // Split only after adding the wall clock in integer nanoseconds.
    w_local_get(b, 7); w_local_get(b, 21); w_plain_midnight(b); w_f64_sub(b); w_ms_to_ns(b, rt); w_i32_wrap_i64(b);
    w_call(b, rt.fn_big_add); w_local_get(b, 34); w_i64_trunc_sat_f64_s(b); w_call(b, rt.fn_bigint_from_i64);
    w_i32_wrap_i64(b); w_call(b, rt.fn_big_add); w_local_set(b, 7);
    w_ns_scale(b, rt, 86400000000000); w_local_set(b, 6);
    w_local_get(b, 7); w_local_get(b, 6); w_i32_const(b, 0); w_call(b, rt.fn_big_divmod); w_call(b, rt.fn_big_double); w_local_set(b, 35);
    w_f64_const(b, 0.0); w_local_set(b, 34);
    w_plain_kind(b, OK_PLAIN_DATE); w_i32_eqz(b);
    w_if(b, WT_VOID);
        w_local_get(b, 7); w_local_get(b, 6); w_i32_const(b, 1); w_call(b, rt.fn_big_divmod); w_call(b, rt.fn_big_double);
        w_local_tee(b, 34); w_f64_const(b, 0.0); w_f64_lt(b);
        w_if(b, WT_VOID);
            w_local_get(b, 34); w_f64_const(b, 86400000000000.0); w_f64_add(b); w_local_set(b, 34);
            w_local_get(b, 35); w_f64_const(b, 1.0); w_f64_sub(b); w_local_set(b, 35);
        w_end(b);
    w_end(b);
    w_plain_kind(b, OK_PLAIN_TIME);
    w_if(b, WT_VOID); w_f64_const(b, 0.0); w_local_set(b, 21);
    w_else(b);
        cal_split(b, rt, 37); cal_save_code(b, rt);
        for k in 3 {
            w_local_get(b, if k == 2 { 35 } else { 24 + k }); w_local_get(b, 14); w_f64_load(b, k * 8);
            if k == 2 { w_f64_const(b, 7.0); w_f64_mul(b); }
            w_f64_const(b, -1.0); w_f64_const(b, 1.0); w_is_op(b, BI_PLAIN_SUBTRACT); w_select(b);
            w_f64_mul(b); w_f64_add(b); w_local_set(b, if k == 2 { 35 } else { 24 + k });
            if k == 0 {
                cal_lunar(b, 37); w_if(b, WT_VOID); cal_apply_code(b, rt); w_local_set(b, 25); w_end(b);
            }
        }
        cal_balance(b, rt, 37);
        w_plain_regulate_day(b, wm, rt, m, 37);
        w_local_get(b, 26); w_local_get(b, 35); w_f64_add(b); w_local_set(b, 26);
        for k in 4 { w_f64_const(b, 0.0); w_local_set(b, 27 + k); }
        cal_join(b, rt, 37);
    w_end(b);
    w_local_get(b, 34); w_f64_const(b, 1000000.0); w_f64_div(b); w_f64_floor(b); w_local_set(b, 23);
    w_local_get(b, 21); w_local_get(b, 23); w_f64_add(b); w_local_set(b, 21);
    w_local_get(b, 34); w_local_get(b, 23); w_f64_const(b, 1000000.0); w_f64_mul(b); w_f64_sub(b); w_local_set(b, 34);
    w_local_get(b, 4); w_i64_const(b, JS_UNDEF); w_i64_ne(b);
    w_if(b, WT_VOID);
        w_local_get(b, 19); w_i32_wrap_i64(b); w_local_tee(b, 14);
        w_local_get(b, 21); w_i32_const(b, 0); w_call(b, rt.fn_zone_wall); w_ms_to_ns(b, rt); w_i32_wrap_i64(b);
        w_local_get(b, 34); w_i64_trunc_sat_f64_s(b); w_call(b, rt.fn_bigint_from_i64); w_i32_wrap_i64(b);
        w_call(b, rt.fn_big_add); w_local_get(b, 18); w_i32_wrap_i64(b); w_call(b, rt.fn_big_add); w_big_tag(b);
        w_local_set(b, 15); w_timestamp_new(b, wm, rt, m, true);
    w_end(b);
}

// WASI realtime reports nanoseconds since the Unix epoch. Convert only
// the millisecond quotient to binary64 so the remainder stays exact.
fn w_now(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&) {
    w_bi_case(b, BI_NOW_ZONE_ID); w_push_static_str(b, wm, rt, m, "UTC"); w_return(b); w_end(b);
    w_i32_const(b, UTC_ZONE); w_local_set(b, 14);
    w_is_op(b, BI_NOW_INSTANT); w_i32_eqz(b);
    w_if(b, WT_VOID);
        w_bi_arg(b, 0); w_local_tee(b, 16); w_i64_const(b, JS_UNDEF); w_i64_ne(b);
        w_if(b, WT_VOID); w_zone_code(b, wm, rt, m); w_end(b);
    w_end(b);
    w_i32_const(b, 0); w_i64_const(b, 1); w_i32_const(b, MEM_CLOCK_OUT); w_call(b, rt.imp_clock_time_get);
    w_if(b, WT_VOID); big_error(b, wm, rt, m, 3, "Realtime clock unavailable"); w_end(b);
    w_i32_const(b, MEM_CLOCK_OUT); w_i64_load(b, 0); w_local_set(b, 17);
    w_is_op(b, BI_NOW_INSTANT); w_is_op(b, BI_NOW_ZONED); w_i32_or(b);
    w_if(b, WT_VOID);
        w_local_get(b, 17); w_call(b, rt.fn_bigint_from_i64); w_local_set(b, 15);
        w_bi_case(b, BI_NOW_INSTANT); w_timestamp_new(b, wm, rt, m, false);
        w_else(b); w_timestamp_new(b, wm, rt, m, true); w_end(b);
    w_end(b);
    w_local_get(b, 17); w_i64_const(b, 1000000); w_i64_div_u(b); w_f64_convert_i64_u(b); w_local_set(b, 21);
    w_local_get(b, 17); w_i64_const(b, 1000000); w_i64_rem_u(b); w_f64_convert_i64_u(b); w_local_set(b, 34);
    w_local_get(b, 14); w_i32_const(b, UTC_ZONE); w_i32_ne(b);
    w_if(b, WT_VOID);
        w_local_get(b, 21); zone_offset_ms(b, rt, 14, 21);
        w_f64_add(b); w_local_set(b, 21);
    w_end(b);
    w_local_get(b, 0); w_i32_const(b, BI_NOW_DATE - OK_PLAIN_DATE); w_i32_sub(b); w_local_set(b, 12);
}

// Reuse PrepareTemporalFields for a new zoned date-time and a partial
// update. Only the update begins with the receiver's local clock and zone.
fn w_plain_zoned_bag(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&) {
    w_bi_case(b, BI_PLAIN_ZONED_WITH);
        w_local_get(b, 1); w_i32_wrap_i64(b); w_local_set(b, 9); w_plain_read(b);
        w_local_get(b, 9); w_i32_load(b, 28); w_local_tee(b, 5);
        w_i32_const(b, 1440); w_i32_add(b); w_i64_extend_i32_u(b); w_local_set(b, 20);
        w_i64_const(b, 1); w_local_set(b, 17);
        w_local_get(b, 5); w_i32_const(b, UTC_ZONE); w_i32_ne(b);
        w_if(b, WT_VOID);
            w_local_get(b, 21); zone_offset_ms(b, rt, 5, 21); w_local_tee(b, 36);
            w_f64_add(b); w_local_set(b, 21);
            w_local_get(b, 36); w_f64_const(b, 1000000.0); w_f64_mul(b); w_local_set(b, 36);
        w_end(b);
    w_end(b);
    w_bi_arg(b, 0); w_local_set(b, 16); w_plain_bag(b, wm, rt, m);
    w_local_get(b, 20); w_i32_wrap_i64(b); w_i32_const(b, 1440); w_i32_sub(b); w_local_set(b, 14);
    w_local_get(b, 17); w_i64_eqz(b); w_i32_eqz(b);
    w_if(b, WT_VOID);
        w_local_get(b, 10); w_i32_const(b, 1); w_i32_sub(b); w_i32_const(b, 1); w_i32_gt_u(b);
        w_if(b, WT_VOID);
            w_local_get(b, 14); w_local_get(b, 21); w_local_get(b, 36); w_f64_const(b, 1000000.0); w_f64_div(b); w_f64_sub(b);
            w_i32_const(b, 0); w_call(b, rt.fn_zone_query); w_f64_const(b, 1000000000.0); w_f64_mul(b);
            w_local_get(b, 36); w_f64_eq(b);
            w_if(b, WT_VOID); w_i32_const(b, 1); w_local_set(b, 10);
            w_else(b); w_local_get(b, 10); w_i32_eqz(b); w_instant_check(b, wm, rt, m); w_end(b);
        w_end(b);
        w_local_get(b, 10); w_i32_const(b, 1); w_i32_eq(b);
        w_if(b, WT_VOID);
            w_local_get(b, 21); w_ms_to_ns(b, rt); w_i32_wrap_i64(b);
            w_local_get(b, 34); w_local_get(b, 36); w_f64_sub(b); w_i64_trunc_sat_f64_s(b);
            w_call(b, rt.fn_bigint_from_i64); w_i32_wrap_i64(b); w_call(b, rt.fn_big_add); w_big_tag(b); w_local_set(b, 15);
            w_timestamp_new(b, wm, rt, m, true);
        w_end(b);
    w_end(b);
    w_zoned_from_wall(b, wm, rt, m);
}

// Add a ToTemporalTime result to the local midnight in 21.
fn w_plain_apply_time(b: u8[>..]&, rt: const RtPlan&) {
    w_builtin_one(b, rt, BI_PLAIN_FROM + 2 * PLAIN_STRIDE, 15, 11); w_i32_wrap_i64(b); w_local_set(b, 9);
    w_local_get(b, 21); w_local_get(b, 9); w_f64_load(b, 40); w_f64_add(b); w_local_set(b, 21);
    w_local_get(b, 9); w_i32_load(b, 24); w_f64_convert_i32_u(b); w_local_set(b, 34);
}

fn w_plain_to_zoned(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&) {
    w_bi_arg(b, 0); w_local_set(b, 16);
    w_plain_kind(b, OK_PLAIN_DATE);
    w_if(b, WT_VOID);
        w_f64_const(b, 4.0); w_local_set(b, 45);
        // A date accepts a zone directly or a {timeZone, plainTime} bag.
        // Convert the zone before touching the optional clock getter.
        w_is_objlike_local(b, 16);
        w_if(b, WT_VOID);
            instant_option(b, wm, rt, m, "timeZone");
            w_if(b, WT_VOID);
                w_local_get(b, 16); w_local_set(b, 17);
                w_local_get(b, 15); w_local_set(b, 16); w_zone_code(b, wm, rt, m);
                w_local_get(b, 17); w_local_set(b, 16);
                instant_option(b, wm, rt, m, "plainTime");
                w_if(b, WT_VOID);
                    w_f64_const(b, 0.0); w_local_set(b, 45);
                    w_plain_apply_time(b, rt);
                    w_i32_const(b, OK_PLAIN_DATETIME); w_local_set(b, 12);
                    w_plain_range(b, wm, rt, m);
                w_end(b);
                w_br(b, 2);
            w_end(b);
        w_end(b);
        w_zone_code(b, wm, rt, m);
    w_else(b);
        w_zone_code(b, wm, rt, m);
        w_zoned_options(b, wm, rt, m, true);
    w_end(b);
    w_zoned_from_wall(b, wm, rt, m);
}

fn emit_plain(wm: WasmModule&, rt: RtPlan&, m: Model&) {
    emit_plain_parse(wm, rt);
    var b: u8[>..] = [];
    // Each operation producing a plain value leaves its local milliseconds,
    // nanosecond remainder and destination kind in 21, 34 and 12. Branch
    // out to share one copy of the range checks and allocation sequence.
    w_block(b, WT_VOID);
        w_local_get(b, 0); w_i32_const(b, BI_NOW_DATE); w_i32_ge_u(b);
        w_if(b, WT_VOID); w_now(b, wm, rt, m); w_br(b, 1); w_end(b);
        w_local_get(b, 0); w_i32_const(b, BI_PLAIN_CTOR); w_i32_sub(b); w_local_tee(b, 5);
        w_i32_const(b, PLAIN_STRIDE); w_i32_div_u(b); w_i32_const(b, OK_PLAIN_DATE); w_i32_add(b); w_local_set(b, 12);
        w_local_get(b, 5); w_i32_const(b, PLAIN_STRIDE); w_i32_rem_u(b); w_i32_const(b, BI_PLAIN_CTOR); w_i32_add(b); w_local_set(b, 0);
        w_is_zoned_bag(b);
        w_if(b, WT_VOID); w_plain_zoned_bag(b, wm, rt, m); w_end(b);
        w_is_op(b, BI_PLAIN_CTOR); w_is_op(b, BI_PLAIN_FROM); w_i32_or(b); w_is_op(b, BI_PLAIN_REFERENCE); w_i32_or(b);
        w_if(b, WT_VOID);
            w_bi_case(b, BI_PLAIN_CTOR); w_plain_ctor(b, wm, rt, m);
            w_else(b); w_plain_from(b, wm, rt, m); w_end(b);
            w_br(b, 1);
        w_end(b);
        w_is_op(b, BI_PLAIN_COMPARE); w_is_op(b, BI_PLAIN_EQUALS); w_i32_or(b);
        w_if(b, WT_VOID); w_plain_compare(b, wm, rt, m); w_end(b);
        w_bi_case(b, BI_PLAIN_VALUE); w_type_error(b, wm, rt, m, "Cannot coerce a plain Temporal value"); w_end(b);
        w_plain_brand(b, wm, rt, m); w_plain_read(b);
        w_bi_case(b, BI_PLAIN_WITH);
            w_bi_arg(b, 0); w_local_set(b, 16); w_plain_bag(b, wm, rt, m); w_br(b, 1);
        w_end(b);
        w_bi_case(b, BI_PLAIN_CAL);
            w_bi_arg(b, 0); w_local_set(b, 15); w_plain_calendar(b, wm, rt, m); w_br(b, 1);
        w_end(b);
        w_is_op(b, BI_PLAIN_ADD); w_is_op(b, BI_PLAIN_SUBTRACT); w_i32_or(b);
        w_if(b, WT_VOID); w_plain_add(b, wm, rt, m); w_br(b, 1); w_end(b);
        w_local_get(b, 0); w_i32_const(b, BI_PLAIN_LOCALE); w_i32_le_u(b);
        w_if(b, WT_VOID); w_plain_text(b, wm, rt, m); w_end(b);
        w_bi_case(b, BI_PLAIN_ROUND);
            w_plain_clock_options(b, wm, rt, m); w_br(b, 1);
        w_end(b);
        w_bi_case(b, BI_PLAIN_ZONE);
            w_plain_to_zoned(b, wm, rt, m);
        w_end(b);
        w_bi_case(b, BI_PLAIN_TO_MD); w_i32_const(b, OK_MONTH_DAY); w_local_set(b, 12); w_br(b, 1); w_end(b);
        w_bi_case(b, BI_PLAIN_TO_YM); w_i32_const(b, OK_YEAR_MONTH); w_local_set(b, 12); w_br(b, 1); w_end(b);
        w_bi_case(b, BI_PLAIN_DATE);
            w_plain_partial(b); w_if(b, WT_VOID); w_partial_date(b, wm, rt, m); w_end(b);
            w_i32_const(b, OK_PLAIN_DATE); w_local_set(b, 12);
        w_end(b);
        w_bi_case(b, BI_PLAIN_TIME); w_i32_const(b, OK_PLAIN_TIME); w_local_set(b, 12); w_end(b);
        w_is_op(b, BI_PLAIN_DATETIME); w_is_op(b, BI_PLAIN_CLOCK); w_i32_or(b);
        w_if(b, WT_VOID);
            w_plain_midnight(b); w_local_set(b, 21); w_f64_const(b, 0.0); w_local_set(b, 34);
            w_bi_arg(b, 0); w_local_tee(b, 15); w_i64_const(b, JS_UNDEF); w_i64_ne(b);
            w_if(b, WT_VOID);
                w_plain_apply_time(b, rt);
            w_end(b);
            w_i32_const(b, OK_PLAIN_DATETIME); w_local_set(b, 12); w_br(b, 1);
        w_end(b);
        w_local_get(b, 0); w_i32_const(b, BI_PLAIN_YEAR); w_i32_lt_u(b);
        w_br_if(b, 0);
        w_local_get(b, 0); w_i32_const(b, BI_PLAIN_YEAR - BI_ZONE_YEAR); w_i32_sub(b); w_local_set(b, 0);
        w_civil_fields(b, wm, rt, m); w_i64_const(b, JS_UNDEF);
        w_return(b);
    w_end(b);
    w_plain_new(b, wm, rt, m);
    wm_set_func_body(wm, rt.fn_plain, 10, 6, 25, b[..]);
}
