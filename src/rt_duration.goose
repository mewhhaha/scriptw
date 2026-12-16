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
import rt_date;
import rt_calendar;
import rt_plain;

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

// Consume a signed ISO duration. A fractional time field must be last.
// Extend the fraction to nine digits before scaling to avoid a binary64
// fraction losing a nanosecond (e.g. PT0.999999999H).
fn w_duration_parse(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&) {
    w_local_get(b, 16); w_i32_wrap_i64(b); w_local_tee(b, 5); w_i32_load(b, 0);
    date_advance(b, 8); w_local_get(b, 5); w_i32_add(b); w_local_set(b, 6);
    date_is(b, 45); w_local_tee(b, 13); date_is(b, 43); w_i32_or(b);
    w_if(b, WT_VOID); date_advance(b, 1); w_end(b);
    date_peek(b); w_i32_const(b, 32); w_i32_or(b); w_i32_const(b, 112); w_i32_ne(b); w_duration_range(b, wm, rt, m);
    date_advance(b, 1);
    // 7 = first allowed unit, 8 = time part, 9 = fraction length,
    // 10 = field index. Require at least one field after P and after T.
    w_block(b, WT_VOID); w_loop(b, WT_VOID);
        date_is(b, 84); date_is(b, 116); w_i32_or(b);
        w_if(b, WT_VOID);
            w_local_get(b, 8); w_duration_range(b, wm, rt, m);
            w_i32_const(b, 1); w_local_set(b, 8); w_i32_const(b, 4); w_local_set(b, 7); date_advance(b, 1);
        w_end(b);
        instant_digit(b); w_i32_eqz(b); w_duration_range(b, wm, rt, m);
        w_f64_const(b, 0.0); w_local_set(b, 21);
        w_loop(b, WT_VOID);
            w_local_get(b, 21); w_f64_const(b, 10.0); w_f64_mul(b);
            date_peek(b); w_i32_const(b, 48); w_i32_sub(b); w_f64_convert_i32_u(b); w_f64_add(b); w_local_set(b, 21);
            date_advance(b, 1); instant_digit(b); w_br_if(b, 0);
        w_end(b);
        w_local_get(b, 21); w_f64_const(b, 9007199254740992.0); w_f64_ge(b); w_duration_range(b, wm, rt, m);
        date_is(b, 46); date_is(b, 44); w_i32_or(b);
        w_if(b, WT_VOID);
            w_local_get(b, 8); w_i32_eqz(b); w_duration_range(b, wm, rt, m);
            date_advance(b, 1); instant_digit(b); w_i32_eqz(b); w_duration_range(b, wm, rt, m);
            w_loop(b, WT_VOID);
                w_local_get(b, 12); w_i32_const(b, 10); w_i32_mul(b); w_local_set(b, 12);
                instant_digit(b); w_if(b, WT_VOID);
                    w_local_get(b, 12); date_peek(b); w_i32_add(b); w_i32_const(b, 48); w_i32_sub(b); w_local_set(b, 12);
                    date_advance(b, 1);
                w_end(b);
                w_local_get(b, 9); w_i32_const(b, 1); w_i32_add(b); w_local_tee(b, 9); w_i32_const(b, 9); w_i32_lt_u(b); w_br_if(b, 0);
            w_end(b);
        w_end(b);
        date_peek(b); w_i32_const(b, 32); w_i32_or(b); w_local_set(b, 11);
        w_i32_const(b, 7); w_local_set(b, 10);
        let letters: i64[7] = [121, 109, 119, 100, 104, 109, 115];
        for k in 7 {
            w_local_get(b, 11); w_i32_const(b, letters[k]); w_i32_eq(b);
            w_local_get(b, 8); if k < 4 { w_i32_eqz(b); } w_i32_and(b);
            w_if(b, WT_VOID); w_i32_const(b, k); w_local_set(b, 10); w_local_get(b, 21); w_local_set(b, 22 + k); w_end(b);
        }
        w_local_get(b, 10); w_i32_const(b, 7); w_i32_eq(b);
        w_local_get(b, 10); w_local_get(b, 7); w_i32_lt_u(b); w_i32_or(b); w_duration_range(b, wm, rt, m);
        w_local_get(b, 10); w_i32_const(b, 1); w_i32_add(b); w_local_set(b, 7);
        date_advance(b, 1);
        w_local_get(b, 5); w_local_get(b, 6); w_i32_eq(b); w_br_if(b, 1);
        w_local_get(b, 9); w_duration_range(b, wm, rt, m); w_br(b, 0);
    w_end(b); w_end(b);
    w_local_get(b, 9); w_if(b, WT_VOID);
        w_local_get(b, 12); w_f64_convert_i32_u(b);
        w_local_get(b, 10); w_i32_const(b, 4); w_i32_eq(b);
        w_if(b, WT_F64); w_f64_const(b, 3600.0);
        w_else(b);
            w_f64_const(b, 60.0); w_f64_const(b, 1.0); w_local_get(b, 10); w_i32_const(b, 5); w_i32_eq(b); w_select(b);
        w_end(b);
        w_f64_mul(b); w_local_set(b, 21);
        for k in 5 {
            let divisor = if k == 0 { 60000000000.0 } else if k == 1 { 1000000000.0 } else if k == 2 { 1000000.0 } else if k == 3 { 1000.0 } else { 1.0 };
            w_local_get(b, 10); w_i32_const(b, k + 5); w_i32_lt_u(b);
            w_if(b, WT_VOID);
                w_local_get(b, 21); w_f64_const(b, divisor); w_f64_div(b); w_f64_floor(b); w_local_set(b, 27 + k);
                w_local_get(b, 21); w_local_get(b, 27 + k); w_f64_const(b, divisor); w_f64_mul(b); w_f64_sub(b); w_local_set(b, 21);
            w_end(b);
        }
    w_end(b);
    w_local_get(b, 13); w_if(b, WT_VOID);
        for k in 10 { w_local_get(b, 22 + k); w_f64_neg(b); w_local_set(b, 22 + k); }
    w_end(b);
}

fn w_duration_bag(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&) {
    let names: const u8[:][10] = ["years", "months", "weeks", "days", "hours", "minutes", "seconds", "milliseconds", "microseconds", "nanoseconds"];
    let order: i64[10] = [3, 4, 8, 7, 5, 1, 9, 6, 2, 0];
    w_bi_arg(b, 0); w_local_set(b, 16);
    w_has_tag_local(b, 16, TAG_STR); w_is_op(b, BI_DURATION_FROM); w_i32_and(b);
    w_if(b, WT_VOID); w_duration_parse(b, wm, rt, m);
    w_else(b);
        w_is_objlike_local(b, 16); w_i32_eqz(b);
        w_if(b, WT_VOID);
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
    w_end(b);
}

fn w_duration_limit(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&) {
    w_local_get(b, 7); w_local_set(b, 5); big_abs(b, rt, 5);
    w_local_get(b, 5); w_ns_scale(b, rt, 9007199254740992); w_ns_scale(b, rt, 1000000000);
    w_call(b, rt.fn_big_mul); w_call(b, rt.fn_big_cmp); w_i32_const(b, 0); w_i32_ge_s(b); w_duration_range(b, wm, rt, m);
}

// Balance an exact signed nanosecond count (local 7), starting at the
// largest requested unit (local 10). Division truncates towards zero.
fn w_duration_balance(b: u8[>..]&, rt: const RtPlan&) {
    let scale: i64[6] = [86400000000000, 3600000000000, 60000000000, 1000000000, 1000000, 1000];
    for k in 6 {
        w_local_get(b, 10); w_i32_const(b, 3 + k); w_i32_le_u(b);
        w_if(b, WT_VOID);
            w_ns_scale(b, rt, scale[k]); w_local_set(b, 5);
            w_local_get(b, 7); w_local_get(b, 5); w_i32_const(b, 0); w_call(b, rt.fn_big_divmod);
            w_call(b, rt.fn_big_double); w_local_set(b, 25 + k);
            w_local_get(b, 7); w_local_get(b, 5); w_i32_const(b, 1); w_call(b, rt.fn_big_divmod); w_local_set(b, 7);
        w_end(b);
    }
    w_local_get(b, 7); w_call(b, rt.fn_big_double); w_local_set(b, 31);
}

fn w_duration_arithmetic(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&) {
    w_bi_arg(b, 0); w_local_set(b, 15);
    w_builtin_one(b, rt, BI_DURATION_FROM, 15, 11); w_i32_wrap_i64(b); w_local_tee(b, 13); w_i32_load(b, 24); w_local_set(b, 14);
    w_i32_const(b, 9); w_local_set(b, 10);
    for k in 9 {
        let field = 8 - k;
        w_local_get(b, 8); w_f64_load(b, field * 8); w_f64_const(b, 0.0); w_f64_ne(b);
        w_local_get(b, 14); w_f64_load(b, field * 8); w_f64_const(b, 0.0); w_f64_ne(b); w_i32_or(b);
        if field < 3 { w_duration_range(b, wm, rt, m); }
        else { w_if(b, WT_VOID); w_i32_const(b, field); w_local_set(b, 10); w_end(b); }
    }
    w_is_op(b, BI_DURATION_ADD);
    w_if(b, WT_I32);
        w_local_get(b, 9); w_i32_load(b, 32); w_local_get(b, 13); w_i32_load(b, 32); w_call(b, rt.fn_big_add);
    w_else(b);
        w_local_get(b, 9); w_i32_load(b, 32); w_local_get(b, 13); w_i32_load(b, 32); w_call(b, rt.fn_big_sub);
    w_end(b);
    w_local_set(b, 7); w_duration_limit(b, wm, rt, m);
    w_duration_balance(b, rt);
}

// Write an unsigned component. Non-fractional units fit in 53 bits.
fn w_duration_digits(b: u8[>..]&, field: i64) {
    w_local_get(b, field); w_f64_abs(b); w_i64_trunc_sat_f64_s(b); w_local_set(b, 15);
    w_i64_const(b, 1); w_local_set(b, 16);
    w_block(b, WT_VOID); w_loop(b, WT_VOID);
        w_local_get(b, 16); w_i64_const(b, 10); w_i64_mul(b); w_local_tee(b, 17); w_local_get(b, 15); w_i64_gt_u(b); w_br_if(b, 1);
        w_local_get(b, 17); w_local_set(b, 16); w_br(b, 0);
    w_end(b); w_end(b);
    w_loop(b, WT_VOID);
        w_local_get(b, 5); w_local_get(b, 15); w_local_get(b, 16); w_i64_div_u(b); w_i32_wrap_i64(b);
        w_i32_const(b, 48); w_i32_add(b); w_i32_store8(b, 0); date_advance(b, 1);
        w_local_get(b, 15); w_local_get(b, 16); w_i64_rem_u(b); w_local_set(b, 15);
        w_local_get(b, 16); w_i64_const(b, 10); w_i64_div_u(b); w_local_tee(b, 16); w_i64_eqz(b); w_i32_eqz(b); w_br_if(b, 0);
    w_end(b);
}

fn w_duration_text(b: u8[>..]&, rt: const RtPlan&) {
    // ISO output preserves years through minutes as stored. Only the
    // subsecond components carry into seconds.
    w_ns_scale(b, rt, 0); w_local_set(b, 7);
    let scale: i64[4] = [1000000000, 1000000, 1000, 1];
    for k in 4 {
        w_local_get(b, 7); w_local_get(b, 28 + k); w_f64_abs(b); w_call(b, rt.fn_big_number); w_i32_wrap_i64(b);
        w_ns_scale(b, rt, scale[k]); w_call(b, rt.fn_big_mul); w_call(b, rt.fn_big_add); w_local_set(b, 7);
    }
    w_ns_scale(b, rt, 1000000000); w_local_set(b, 6);
    w_local_get(b, 7); w_local_get(b, 6); w_i32_const(b, 0); w_call(b, rt.fn_big_divmod); w_call(b, rt.fn_big_double); w_local_set(b, 28);
    w_local_get(b, 7); w_local_get(b, 6); w_i32_const(b, 1); w_call(b, rt.fn_big_divmod); w_call(b, rt.fn_big_double); w_local_set(b, 29);
    w_i32_const(b, MEM_TMP_BUF); w_local_set(b, 5);
    w_i32_const(b, 0); w_local_set(b, 14);
    for k in 8 {
        w_local_get(b, 22 + k); w_f64_const(b, 0.0); w_f64_ne(b);
        w_if(b, WT_VOID); w_i32_const(b, 1); w_local_set(b, 14); w_end(b);
    }
    w_local_get(b, 9); w_i32_load(b, 28); w_i32_const(b, 0); w_i32_lt_s(b); w_local_get(b, 14); w_i32_and(b);
    w_if(b, WT_VOID); w_date_char(b, 45); w_end(b);
    w_date_char(b, 80);
    let letters: i64[6] = [89, 77, 87, 68, 72, 77];
    for k in 6 {
        w_local_get(b, 22 + k); w_f64_const(b, 0.0); w_f64_ne(b);
        w_if(b, WT_VOID);
            if k >= 4 {
                w_local_get(b, 10); w_i32_eqz(b); w_if(b, WT_VOID); w_date_char(b, 84); w_end(b);
                w_i32_const(b, 1); w_local_set(b, 10);
            }
            w_duration_digits(b, 22 + k); w_date_char(b, letters[k]);
        w_end(b);
    }
    w_local_get(b, 14); w_i32_eqz(b);
    w_local_get(b, 13); w_i32_const(b, -1); w_i32_ne(b); w_i32_or(b);
    w_local_get(b, 28); w_local_get(b, 29); w_f64_add(b); w_f64_const(b, 0.0); w_f64_ne(b); w_i32_or(b);
    w_if(b, WT_VOID);
        w_local_get(b, 10); w_i32_eqz(b); w_if(b, WT_VOID); w_date_char(b, 84); w_end(b);
        w_duration_digits(b, 28);
        w_local_get(b, 29); w_f64_const(b, 0.0); w_f64_ne(b);
        w_local_get(b, 13); w_i32_const(b, 0); w_i32_gt_s(b); w_i32_or(b);
        w_if(b, WT_VOID);
            w_date_char(b, 46); w_date_digits(b, 29, 9);
            w_local_get(b, 13); w_i32_const(b, 0); w_i32_gt_s(b);
            w_if(b, WT_VOID);
                w_local_get(b, 5); w_i32_const(b, 9); w_i32_sub(b); w_local_get(b, 13); w_i32_add(b); w_local_set(b, 5);
            w_else(b);
                w_block(b, WT_VOID); w_loop(b, WT_VOID);
                    w_local_get(b, 5); w_i32_const(b, 1); w_i32_sub(b); w_i32_load8_u(b, 0); w_i32_const(b, 48); w_i32_ne(b); w_br_if(b, 1);
                    date_advance(b, -1); w_br(b, 0);
                w_end(b); w_end(b);
            w_end(b);
        w_end(b);
        w_date_char(b, 83);
    w_end(b);
    w_i32_const(b, MEM_TMP_BUF); w_local_get(b, 5); w_i32_const(b, MEM_TMP_BUF); w_i32_sub(b); w_call(b, rt.fn_str_alloc); w_return(b);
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
    w_duration_limit(b, wm, rt, m);
    w_global_get(b, rt.g_duration_proto); w_local_set(b, 9);
    w_bi_case(b, BI_DURATION_CTOR);
        w_constructor_proto(b, wm, rt, m, 4, 16, rt.g_duration_proto); w_local_set(b, 9);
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

fn w_duration_options(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&) {
    w_is_objlike_local(b, 16); w_i32_eqz(b);
    w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Expected duration options"); w_end(b);
    instant_option(b, wm, rt, m, "relativeTo");
    w_if(b, WT_VOID);
        w_is_objlike_local(b, 15); w_has_tag_local(b, 15, TAG_STR); w_i32_or(b); w_i32_eqz(b);
        w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Expected a reference date"); w_end(b);
        // Normalize the reference once, retaining the epoch for zoned arithmetic.
        w_builtin_one(b, rt, BI_PLAIN_REFERENCE + PLAIN_STRIDE, 15, 11); w_local_set(b, 19);
    w_end(b);
}

fn w_duration_unit(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&) {
    w_block(b, WT_VOID);
        instant_unit(b, wm, rt, m, "day", 3, 86400000000000.0);
        instant_unit(b, wm, rt, m, "hour", 4, 3600000000000.0);
        instant_unit(b, wm, rt, m, "minute", 5, 60000000000.0);
        instant_unit(b, wm, rt, m, "second", 6, 1000000000.0);
        instant_unit(b, wm, rt, m, "millisecond", 7, 1000000.0);
        instant_unit(b, wm, rt, m, "microsecond", 8, 1000.0);
        instant_unit(b, wm, rt, m, "nanosecond", 9, 1.0);
        big_error(b, wm, rt, m, 3, "Expected a fixed-length duration unit");
    w_end(b);
}

// Round a signed nanosecond amount using the exact quotient and remainder.
// 7 amount, 10 largest unit, 12 mode, 32 increment, 33 ns per unit.
fn w_duration_round_ns(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&) {
    // The BigInt sign extension is 0 or 255. Convert it to a mode offset.
    big_sign(b, 7); w_i32_const(b, 1); w_i32_and(b); w_local_set(b, 11); big_abs(b, rt, 7);
    w_local_get(b, 32); w_call(b, rt.fn_big_number); w_i32_wrap_i64(b);
    w_local_get(b, 33); w_call(b, rt.fn_big_number); w_i32_wrap_i64(b); w_call(b, rt.fn_big_mul); w_local_set(b, 6);
    w_local_get(b, 7); w_local_get(b, 6); w_i32_const(b, 0); w_call(b, rt.fn_big_divmod); w_local_set(b, 5);
    w_local_get(b, 7); w_local_get(b, 6); w_i32_const(b, 1); w_call(b, rt.fn_big_divmod); w_local_set(b, 7);
    big_len(b, 7);
    w_if(b, WT_VOID);
        // Translate directed modes to rounding on the unsigned magnitude.
        for k in 4 {
            w_local_get(b, 12); w_i32_const(b, 5 + k); w_i32_eq(b);
            w_if(b, WT_VOID);
                w_local_get(b, 11); if k == 1 || k == 3 { w_i32_eqz(b); }
                if k >= 2 { w_i32_const(b, 2); w_i32_add(b); }
                w_local_set(b, 12);
            w_end(b);
        }
        w_local_get(b, 12); w_i32_const(b, 2); w_i32_ge_u(b);
        w_if(b, WT_VOID);
            w_local_get(b, 7); w_local_get(b, 7); w_call(b, rt.fn_big_add); w_local_get(b, 6); w_call(b, rt.fn_big_cmp); w_local_tee(b, 7);
            w_if(b, WT_VOID); w_local_get(b, 7); w_i32_const(b, 0); w_i32_gt_s(b); w_local_set(b, 12);
            w_else(b);
                w_local_get(b, 12); w_i32_const(b, 4); w_i32_eq(b);
                w_if(b, WT_VOID);
                    big_len(b, 5); w_if(b, WT_I32); w_local_get(b, 5); w_i32_load8_u(b, 8); w_i32_const(b, 1); w_i32_and(b);
                    w_else(b); w_i32_const(b, 0); w_end(b); w_local_set(b, 12);
                w_else(b); w_local_get(b, 12); w_i32_const(b, 2); w_i32_eq(b); w_local_set(b, 12); w_end(b);
            w_end(b);
        w_end(b);
        w_local_get(b, 12);
        w_if(b, WT_VOID); w_local_get(b, 5); w_ns_scale(b, rt, 1); w_call(b, rt.fn_big_add); w_local_set(b, 5); w_end(b);
    w_end(b);
    big_signed(b, rt, 5, 11); w_local_get(b, 6); w_call(b, rt.fn_big_mul); w_local_set(b, 7);
    w_duration_limit(b, wm, rt, m);
}

fn w_duration_round_mode(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&) {
    instant_option(b, wm, rt, m, "roundingMode");
    w_if(b, WT_VOID);
        instant_str(b, wm, rt, m);
        w_block(b, WT_VOID);
            instant_mode(b, wm, rt, m, "trunc", 0); instant_mode(b, wm, rt, m, "expand", 1);
            instant_mode(b, wm, rt, m, "halfExpand", 2); instant_mode(b, wm, rt, m, "halfTrunc", 3);
            instant_mode(b, wm, rt, m, "halfEven", 4);
            instant_mode(b, wm, rt, m, "floor", 5); instant_mode(b, wm, rt, m, "ceil", 6);
            instant_mode(b, wm, rt, m, "halfCeil", 7); instant_mode(b, wm, rt, m, "halfFloor", 8);
            big_error(b, wm, rt, m, 3, "Unknown rounding mode");
        w_end(b);
    w_end(b);
}

fn w_difference_unit(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&, year_month: bool) {
    if !year_month { w_relative_unit(b, wm, rt, m); return; }
    w_block(b, WT_VOID);
        instant_unit(b, wm, rt, m, "year", 1, 12.0);
        instant_unit(b, wm, rt, m, "month", 2, 1.0);
        big_error(b, wm, rt, m, 3, "Expected years or months");
    w_end(b);
}

fn w_duration_round_options(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&, difference: bool, year_month: bool) {
    w_f64_const(b, 1.0); w_local_set(b, 32);
    w_i64_const(b, JS_UNDEF); w_local_set(b, 17);
    if difference {
        w_bi_arg(b, 1); w_local_tee(b, 16); w_i64_const(b, JS_UNDEF); w_i64_eq(b);
        w_if(b, WT_VOID); w_i64_const(b, JS_UNDEF); w_local_set(b, 18);
    } else {
        w_i32_const(b, -1); w_local_set(b, 14);
        w_i32_const(b, 2); w_local_set(b, 12);
        w_bi_arg(b, 0); w_local_set(b, 16);
        w_has_tag_local(b, 16, TAG_STR);
        w_if(b, WT_VOID); w_local_get(b, 16); w_local_set(b, 18);
    }
    w_else(b);
        w_is_objlike_local(b, 16); w_i32_eqz(b);
        w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Expected rounding options"); w_end(b);
        instant_option(b, wm, rt, m, "largestUnit"); w_if(b, WT_VOID); instant_str(b, wm, rt, m); w_local_get(b, 15); w_local_set(b, 17); w_end(b);
        if !difference { w_duration_options(b, wm, rt, m); }
        instant_option(b, wm, rt, m, "roundingIncrement");
        w_if(b, WT_VOID);
            w_local_get(b, 15); w_call(b, rt.fn_to_num); w_f64_trunc(b); w_local_tee(b, 32);
            w_f64_const(b, 1.0); w_f64_ge(b); w_local_get(b, 32); w_f64_const(b, 1000000000.0); w_f64_le(b); w_i32_and(b); w_i32_eqz(b);
            w_duration_range(b, wm, rt, m);
        w_end(b);
        w_duration_round_mode(b, wm, rt, m);
        instant_option(b, wm, rt, m, "smallestUnit"); w_if(b, WT_VOID); instant_str(b, wm, rt, m); w_end(b);
        w_local_get(b, 15); w_local_set(b, 18);
    w_end(b);
    w_local_get(b, 17); w_i64_const(b, JS_UNDEF); w_i64_ne(b);
    w_if(b, WT_VOID);
        w_local_get(b, 17); w_local_set(b, 15); instant_is(b, wm, rt, m, "auto"); w_i32_eqz(b);
        w_if(b, WT_VOID);
            w_difference_unit(b, wm, rt, m, year_month);
            w_local_get(b, 10); w_local_set(b, 14);
        w_end(b);
    w_end(b);
    w_local_get(b, 18); w_i64_const(b, JS_UNDEF); w_i64_eq(b);
    w_if(b, WT_VOID);
        if year_month {
            w_i32_const(b, 2); w_local_set(b, 10); w_f64_const(b, 1.0); w_local_set(b, 33);
        } else if difference {
            w_local_get(b, 11); w_i32_const(b, OK_PLAIN_DATE); w_i32_eq(b);
            w_if(b, WT_VOID); w_i32_const(b, 3); w_local_set(b, 10); w_f64_const(b, 86400000000000.0); w_local_set(b, 33);
            w_else(b); w_i32_const(b, 9); w_local_set(b, 10); w_f64_const(b, 1.0); w_local_set(b, 33); w_end(b);
        } else {
            w_local_get(b, 17); w_i64_const(b, JS_UNDEF); w_i64_eq(b); w_duration_range(b, wm, rt, m);
            w_i32_const(b, 9); w_local_set(b, 10); w_f64_const(b, 1.0); w_local_set(b, 33);
        }
    w_else(b);
        w_local_get(b, 18); w_local_set(b, 15);
        w_difference_unit(b, wm, rt, m, year_month);
    w_end(b);
    w_local_get(b, 14); w_local_get(b, 10); w_i32_gt_s(b); w_duration_range(b, wm, rt, m);
    if year_month { return; }
    w_local_get(b, 10); w_i32_const(b, 3); w_i32_gt_u(b);
    w_if(b, WT_VOID);
        w_local_get(b, 10); w_i32_const(b, 4); w_i32_eq(b);
        w_if(b, WT_I32); w_i32_const(b, 24);
        w_else(b); w_i32_const(b, 60); w_i32_const(b, 1000); w_local_get(b, 10); w_i32_const(b, 7); w_i32_lt_u(b); w_select(b); w_end(b);
        w_local_set(b, 6);
        w_local_get(b, 32); w_i32_trunc_sat_f64_u(b); w_local_tee(b, 5); w_local_get(b, 6); w_i32_ge_u(b);
        w_local_get(b, 6); w_local_get(b, 5); w_i32_rem_u(b); w_i32_or(b); w_duration_range(b, wm, rt, m);
    w_end(b);
}

// Calendar rounding uses the exact fractional progress between the two
// boundaries. Include the whole interval count so halfEven sees its parity.
fn w_interval_numerator(b: u8[>..]&, rt: const RtPlan&) {
    w_local_get(b, 36); w_call(b, rt.fn_big_number); w_i32_wrap_i64(b);
    w_local_get(b, 33); w_call(b, rt.fn_big_number); w_i32_wrap_i64(b);
    w_call(b, rt.fn_big_mul); w_local_get(b, 7); w_call(b, rt.fn_big_add); w_local_set(b, 7);
}

// Convert an anniversary on the local timeline into epoch nanoseconds.
// Adding zero preserves the exact instant even on the later side of a fold.
fn w_zoned_anchor(b: u8[>..]&, rt: const RtPlan&, wall: i64) {
    w_local_get(b, wall); w_local_get(b, 19); w_i32_wrap_i64(b); w_f64_load(b, 40); w_f64_eq(b);
    w_if(b, WT_I32); w_local_get(b, 19); w_i32_wrap_i64(b); w_i32_load(b, 32);
    w_else(b);
        w_local_get(b, 19); w_i32_wrap_i64(b); w_i32_load(b, 28); w_i32_const(b, 1440); w_i32_sub(b);
        w_local_get(b, wall); w_i32_const(b, 0); w_call(b, rt.fn_zone_wall); w_ms_to_ns(b, rt); w_i32_wrap_i64(b);
        w_local_get(b, 19); w_i32_wrap_i64(b); w_i32_load(b, 24); w_i64_extend_i32_u(b);
        w_call(b, rt.fn_bigint_from_i64); w_i32_wrap_i64(b); w_call(b, rt.fn_big_add);
    w_end(b);
}

// Resolve adjacent dates at the original wall clock, never by advancing
// the already shifted instant in a gap. 49 starts the interval, 50 is
// the sign, 51 the count, 52 the remaining day's length, 7 the remainder.
fn w_zoned_days(b: u8[>..]&, rt: const RtPlan&) {
    w_f64_const(b, -1.0); w_f64_const(b, 1.0); big_sign(b, 7); w_select(b); w_local_set(b, 50);
    w_local_get(b, 18); w_i32_wrap_i64(b); w_f64_load(b, 40); w_f64_const(b, 86400000.0); w_f64_div(b); w_f64_floor(b);
    w_local_get(b, 49); w_f64_const(b, 86400000.0); w_f64_div(b); w_f64_floor(b); w_f64_sub(b); w_local_set(b, 51);
    w_local_get(b, 51); w_local_get(b, 50); w_f64_mul(b); w_f64_const(b, 0.0); w_f64_lt(b);
    w_if(b, WT_VOID); w_f64_const(b, 0.0); w_local_set(b, 51); w_end(b);
    w_block(b, WT_VOID); w_loop(b, WT_VOID);
        w_local_get(b, 49); w_local_get(b, 51); w_f64_const(b, 86400000.0); w_f64_mul(b); w_f64_add(b); w_local_set(b, 53);
        w_zoned_anchor(b, rt, 53); w_local_set(b, 6);
        w_local_get(b, 18); w_i32_wrap_i64(b); w_i32_load(b, 32); w_local_get(b, 6); w_call(b, rt.fn_big_sub); w_local_set(b, 7);
        w_local_get(b, 51); w_f64_const(b, 0.0); w_f64_eq(b); w_br_if(b, 1);
        w_local_get(b, 7); w_call(b, rt.fn_big_double); w_local_get(b, 50); w_f64_mul(b);
        w_f64_const(b, 0.0); w_f64_ge(b);
        // Two calendar decompositions may land on the same instant at
        // the end of a gap. Do not overshoot the requested local clock.
        big_len(b, 7); w_i32_eqz(b);
        w_local_get(b, 53); w_local_get(b, 18); w_i32_wrap_i64(b); w_f64_load(b, 40); w_f64_sub(b);
        w_local_get(b, 50); w_f64_mul(b); w_f64_const(b, 0.0); w_f64_gt(b); w_i32_and(b);
        w_i32_eqz(b); w_i32_and(b); w_br_if(b, 1);
        w_local_get(b, 51); w_local_get(b, 50); w_f64_sub(b); w_local_set(b, 51); w_br(b, 0);
    w_end(b); w_end(b);
    w_local_get(b, 53); w_local_get(b, 50); w_f64_const(b, 86400000.0); w_f64_mul(b); w_f64_add(b); w_local_set(b, 53);
    w_zoned_anchor(b, rt, 53); w_local_get(b, 6); w_call(b, rt.fn_big_sub); w_call(b, rt.fn_big_double);
    w_f64_abs(b); w_f64_const(b, 1.0); w_f64_max(b); w_local_set(b, 52);
}

// 10 smallest unit, 14 largest, 18 endpoint, 19 reference. Use whole
// months only when requested. Weeks never appear between months and days
// unless they are the smallest requested unit.
fn w_relative_round(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&) {
    w_local_get(b, 14); w_local_get(b, 10); w_i32_ne(b);
    w_local_get(b, 10); w_i32_const(b, 3); w_i32_le_u(b); w_i32_and(b);
    w_local_get(b, 32); w_f64_const(b, 1.0); w_f64_gt(b); w_i32_and(b);
    w_is_op(b, BI_DURATION_ROUND); w_i32_and(b);
    w_duration_range(b, wm, rt, m);
    w_reference_calendar(b, 19);
    w_local_get(b, 33); w_local_set(b, 39);
    w_local_get(b, 19); w_i32_wrap_i64(b); w_f64_load(b, 40); w_local_set(b, 49);
    w_local_get(b, 14); w_i32_const(b, 2); w_i32_lt_u(b);
    w_if(b, WT_VOID);
        w_local_get(b, 10); w_i32_const(b, 2); w_i32_lt_u(b);
        w_if(b, WT_F64); w_local_get(b, 33); w_local_get(b, 32); w_f64_mul(b);
        w_else(b); w_f64_const(b, 1.0); w_end(b); w_local_tee(b, 33); w_local_set(b, 40);
        w_calendar_interval(b, wm, rt, m);
        w_local_get(b, 10); w_i32_const(b, 2); w_i32_lt_u(b);
        w_if(b, WT_VOID);
            w_interval_numerator(b, rt);
            w_f64_const(b, 1.0); w_local_set(b, 32);
            w_local_get(b, 33); w_local_set(b, 39);
        w_end(b);
    w_else(b);
        w_difference_input(b, rt, 18, true); w_difference_input(b, rt, 19, true);
        w_call(b, rt.fn_big_sub); w_local_set(b, 7);
    w_end(b);
    // Keep the exact, immutable pre-rounding remainder. An unrounded
    // span equal to a constrained anniversary does not carry.
    w_local_get(b, 7); w_f64_convert_i32_u(b); w_local_set(b, 41);
    w_local_get(b, 33); w_local_set(b, 35);
    w_local_get(b, 39); w_local_set(b, 33);
    // Zoned days are counted separately from the wall clock. In
    // particular, they cannot affect halfEven's quotient parity.
    w_i32_const(b, 0); w_local_set(b, 13);
    w_named_reference(b, 19); w_local_get(b, 14); w_i32_const(b, 3); w_i32_le_u(b); w_i32_and(b);
    w_local_get(b, 10); w_i32_const(b, 3); w_i32_ge_u(b); w_i32_and(b);
    w_if(b, WT_VOID);
        w_zoned_days(b, rt);
        w_local_get(b, 10); w_i32_const(b, 3); w_i32_eq(b);
        w_if(b, WT_VOID);
            w_local_get(b, 36); w_local_get(b, 51); w_local_set(b, 36);
            w_local_get(b, 52); w_local_set(b, 33); w_interval_numerator(b, rt); w_local_set(b, 36);
        w_end(b);
    w_else(b);
        w_reference_zoned(b); w_local_get(b, 14); w_i32_const(b, 3); w_i32_le_u(b); w_i32_and(b);
        w_local_get(b, 10); w_i32_const(b, 3); w_i32_gt_u(b); w_i32_and(b);
        w_if(b, WT_VOID);
            w_ns_scale(b, rt, 86400000000000); w_local_set(b, 5);
            w_local_get(b, 7); w_local_get(b, 5); w_i32_const(b, 0); w_call(b, rt.fn_big_divmod);
            w_local_get(b, 5); w_call(b, rt.fn_big_mul); w_local_set(b, 13);
            w_local_get(b, 7); w_local_get(b, 13); w_call(b, rt.fn_big_sub); w_local_set(b, 7);
        w_end(b);
    w_end(b);
    w_local_get(b, 7); w_f64_convert_i32_u(b); w_local_set(b, 55);
    w_local_get(b, 12); w_f64_convert_i32_u(b); w_local_set(b, 54);
    w_duration_round_ns(b, wm, rt, m);
    w_local_get(b, 52); w_f64_const(b, 0.0); w_f64_gt(b);
    w_if(b, WT_VOID);
        w_local_get(b, 10); w_i32_const(b, 3); w_i32_eq(b);
        w_if(b, WT_VOID);
            w_local_get(b, 7); w_call(b, rt.fn_big_double); w_local_get(b, 52); w_f64_div(b); w_f64_nearest(b); w_local_set(b, 51);
            w_ns_scale(b, rt, 0); w_local_set(b, 7);
        w_else(b);
            w_local_get(b, 7); w_call(b, rt.fn_big_double); w_f64_abs(b); w_local_get(b, 52); w_f64_ge(b);
            w_local_get(b, 7); w_local_get(b, 55); w_i32_trunc_sat_f64_u(b); w_call(b, rt.fn_big_cmp); w_i32_eqz(b); w_i32_eqz(b);
            w_i32_and(b);
            w_if(b, WT_VOID);
                w_local_get(b, 51); w_local_get(b, 50); w_f64_add(b); w_local_set(b, 51);
                w_local_get(b, 7); w_local_get(b, 52); w_local_get(b, 50); w_f64_mul(b);
                w_call(b, rt.fn_big_number); w_i32_wrap_i64(b); w_call(b, rt.fn_big_sub); w_local_set(b, 7);
                w_local_get(b, 54); w_i32_trunc_sat_f64_u(b); w_local_set(b, 12);
                w_duration_round_ns(b, wm, rt, m);
            w_end(b);
        w_end(b);
    w_end(b);
    w_local_get(b, 13); w_if(b, WT_VOID);
        w_local_get(b, 7); w_local_get(b, 13); w_call(b, rt.fn_big_add); w_local_set(b, 7);
    w_end(b);
    for k in 10 { w_f64_const(b, 0.0); w_local_set(b, 22 + k); }
    w_local_get(b, 14); w_i32_const(b, 2); w_i32_lt_u(b);
    w_if(b, WT_VOID);
        w_local_get(b, 10); w_i32_const(b, 2); w_i32_lt_u(b);
        w_if(b, WT_VOID);
            w_local_get(b, 7); w_call(b, rt.fn_big_double); w_local_get(b, 33); w_f64_div(b);
            w_f64_nearest(b); w_local_get(b, 40); w_f64_mul(b); w_local_set(b, 36);
            w_ns_scale(b, rt, 0); w_local_set(b, 7);
        w_else(b);
            // Rounding days or sub-day units can carry into the next month.
            w_local_get(b, 10); w_i32_const(b, 2); w_i32_ne(b);
            w_local_get(b, 7); w_call(b, rt.fn_big_double); w_f64_abs(b); w_local_get(b, 35); w_f64_ge(b); w_i32_and(b);
            w_local_get(b, 7); w_local_get(b, 41); w_i32_trunc_sat_f64_u(b); w_call(b, rt.fn_big_cmp); w_i32_eqz(b);
            w_temporal_difference_op(b); w_i32_and(b); w_i32_eqz(b); w_i32_and(b);
            w_if(b, WT_VOID);
                w_local_get(b, 36); w_local_get(b, 37); w_f64_add(b); w_local_set(b, 36);
                w_ns_scale(b, rt, 0); w_local_set(b, 7);
            w_end(b);
        w_end(b);
        w_local_get(b, 14); w_i32_eqz(b);
        w_if(b, WT_VOID);
            w_local_get(b, 36); cal_fixed_months(b, 42); w_f64_div(b); w_f64_trunc(b); w_local_set(b, 22);
        w_end(b);
        w_local_get(b, 36); w_local_get(b, 22); cal_fixed_months(b, 42); w_f64_mul(b); w_f64_sub(b); w_local_set(b, 23);
        cal_lunar(b, 42); w_local_get(b, 14); w_i32_eqz(b); w_i32_and(b);
        w_if(b, WT_VOID); w_local_get(b, 36); w_local_set(b, 23); w_lunar_years(b, rt); w_end(b);
    w_end(b);
    w_local_get(b, 14); w_i32_const(b, 2); w_i32_eq(b);
    w_local_get(b, 10); w_i32_const(b, 2); w_i32_eq(b); w_i32_or(b);
    w_if(b, WT_VOID);
        w_ns_scale(b, rt, 604800000000000); w_local_set(b, 5);
        w_local_get(b, 7); w_local_get(b, 5); w_i32_const(b, 0); w_call(b, rt.fn_big_divmod);
        w_call(b, rt.fn_big_double); w_local_set(b, 24);
        w_local_get(b, 7); w_local_get(b, 5); w_i32_const(b, 1); w_call(b, rt.fn_big_divmod); w_local_set(b, 7);
    w_end(b);
    w_local_get(b, 52); w_f64_const(b, 0.0); w_f64_gt(b);
    w_if(b, WT_VOID);
        w_local_get(b, 51); w_local_set(b, 25);
        w_local_get(b, 14); w_i32_const(b, 2); w_i32_eq(b);
        w_if(b, WT_VOID);
            w_local_get(b, 51); w_f64_const(b, 7.0); w_f64_div(b); w_f64_trunc(b); w_local_set(b, 24);
            w_local_get(b, 51); w_local_get(b, 24); w_f64_const(b, 7.0); w_f64_mul(b); w_f64_sub(b); w_local_set(b, 25);
        w_end(b);
        w_i32_const(b, 4); w_local_set(b, 10);
    w_else(b); w_local_get(b, 14); w_local_set(b, 10); w_end(b);
    w_duration_balance(b, rt);
}

fn w_duration_round(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&) {
    w_duration_round_options(b, wm, rt, m, false, false);
    w_local_get(b, 14); w_i32_const(b, -1); w_i32_eq(b);
    w_if(b, WT_VOID);
        w_local_get(b, 10); w_local_set(b, 14);
        for k in 9 {
            let field = 8 - k;
            w_local_get(b, 8); w_f64_load(b, field * 8); w_f64_const(b, 0.0); w_f64_ne(b);
            w_local_get(b, 10); w_i32_const(b, field); w_i32_gt_u(b); w_i32_and(b);
            w_if(b, WT_VOID); w_i32_const(b, field); w_local_set(b, 14); w_end(b);
        }
    w_end(b);
    w_local_get(b, 19); w_i64_eqz(b);
    w_if(b, WT_VOID);
        w_local_get(b, 14); w_i32_const(b, 3); w_i32_lt_u(b); w_duration_range(b, wm, rt, m);
        for k in 3 {
            w_local_get(b, 8); w_f64_load(b, k * 8); w_f64_const(b, 0.0); w_f64_ne(b); w_duration_range(b, wm, rt, m);
        }
        w_local_get(b, 14); w_local_set(b, 10);
        w_local_get(b, 9); w_i32_load(b, 32); w_local_set(b, 7);
        w_duration_round_ns(b, wm, rt, m); w_duration_balance(b, rt);
    w_else(b);
        w_reference_endpoint(b, wm, rt, m);
    w_end(b);
}

// Precision formatting only balances when a rounding step is requested.
fn w_duration_precision(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&) {
    w_i32_const(b, -1); w_local_set(b, 13);
    w_block(b, WT_VOID);
        w_is_op(b, BI_DURATION_STRING); w_i32_eqz(b); w_br_if(b, 0);
        w_bi_arg(b, 0); w_local_tee(b, 16); w_i64_const(b, JS_UNDEF); w_i64_eq(b); w_br_if(b, 0);
        w_is_objlike_local(b, 16); w_i32_eqz(b);
        w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Expected precision options"); w_end(b);
        w_f64_const(b, 1.0); w_local_set(b, 32);
        w_f64_const(b, 1.0); w_local_set(b, 33);
        w_i32_const(b, -1); w_local_set(b, 10);
        instant_fraction_option(b, wm, rt, m, 21);
        w_duration_round_mode(b, wm, rt, m);
        instant_option(b, wm, rt, m, "smallestUnit");
        w_if(b, WT_VOID);
            instant_str(b, wm, rt, m); w_duration_unit(b, wm, rt, m);
            w_local_get(b, 10); w_i32_const(b, 6); w_i32_lt_u(b); w_duration_range(b, wm, rt, m);
            w_local_get(b, 10); w_i32_const(b, 6); w_i32_sub(b); w_i32_const(b, 3); w_i32_mul(b); w_local_set(b, 10);
        w_end(b);
        w_local_get(b, 10); w_local_tee(b, 13); w_i32_const(b, 9); w_i32_ge_u(b); w_br_if(b, 0);
        w_i32_const(b, 6); w_local_set(b, 10);
        for k in 6 {
            w_local_get(b, 27 - k); w_f64_const(b, 0.0); w_f64_ne(b);
            w_if(b, WT_VOID); w_i32_const(b, if k < 2 { 5 - k } else { 3 }); w_local_set(b, 10); w_end(b);
        }
        w_local_get(b, 9); w_i32_load(b, 32); w_local_set(b, 7);
        w_duration_round_ns(b, wm, rt, m);
        w_duration_balance(b, rt);
    w_end(b);
    w_i32_const(b, 0); w_local_set(b, 10);
}

fn w_named_reference(b: u8[>..]&, obj: i64) {
    w_local_get(b, obj); w_i32_wrap_i64(b); w_i32_load(b, 28); w_i32_const(b, 2880); w_i32_gt_u(b);
}

// A private projection retains its wall time for calendar arithmetic
// and exact epoch nanoseconds for elapsed time across transitions.
fn w_project_reference(b: u8[>..]&, rt: const RtPlan&, source: i64, dest: i64) {
    w_builtin_one(b, rt, BI_PLAIN_FROM + PLAIN_STRIDE, source, 11); w_local_tee(b, dest); w_i32_wrap_i64(b);
    w_local_get(b, source); w_i32_wrap_i64(b); w_i32_load(b, 28); w_i32_const(b, 1440); w_i32_add(b); w_i32_store(b, 28);
    w_local_get(b, dest); w_i32_wrap_i64(b); w_local_get(b, source); w_i32_wrap_i64(b); w_i64_load(b, 32); w_i64_store(b, 32);
}

// Add a duration to the normalized reference using the intrinsic PlainDateTime
// operation. User overrides of add and the duration accessors must not run.
fn w_reference_add(b: u8[>..]&, rt: const RtPlan&, arg: i64) {
    w_global_get(b, rt.g_arg_sp); w_local_tee(b, 11); w_local_get(b, arg); w_i64_store(b, 0);
    w_local_get(b, 11); w_i32_const(b, 8); w_i32_add(b); w_global_set(b, rt.g_arg_sp);
    w_i32_const(b, BI_PLAIN_ADD + PLAIN_STRIDE); w_local_get(b, 19); w_local_get(b, 11);
    w_i32_const(b, 1); w_local_get(b, 19); w_i64_const(b, JS_UNDEF); w_named_reference(b, 19); w_select(b);
    w_call(b, rt.fn_plain); w_local_set(b, 18);
    w_local_get(b, 11); w_global_set(b, rt.g_arg_sp);
    w_named_reference(b, 19); w_if(b, WT_VOID);
        w_local_get(b, 18); w_local_set(b, 15); w_project_reference(b, rt, 15, 18);
    w_end(b);
    w_local_get(b, 18);
}

fn w_reference_zoned(b: u8[>..]&) {
    w_local_get(b, 19); w_i32_wrap_i64(b); w_i32_load(b, 28); w_i32_eqz(b); w_i32_eqz(b);
}

// The minimum plain date is valid but midnight there is outside the
// PlainDateTime interval. An empty duration needs no such conversion.
fn w_reference_endpoint(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&) {
    w_local_get(b, 9); w_i32_load(b, 28); w_i32_eqz(b);
    w_if(b, WT_VOID);
        w_bi_case(b, BI_DURATION_TOTAL);
            w_reference_zoned(b); w_local_get(b, 10); w_i32_const(b, 3); w_i32_eq(b); w_i32_and(b); w_i32_eqz(b);
            w_if(b, WT_VOID); w_f64_const(b, 0.0); w_call(b, rt.fn_box_f64); w_return(b); w_end(b);
        w_end(b);
        w_local_get(b, 19); w_local_set(b, 18);
    w_else(b);
        w_local_get(b, 19); w_i32_wrap_i64(b); w_f64_load(b, 40);
        w_f64_const(b, -8640000086400000.0); w_f64_eq(b); w_duration_range(b, wm, rt, m);
        w_reference_add(b, rt, 1); w_local_set(b, 18);
    w_end(b);
    w_reference_zoned(b);
    w_if(b, WT_VOID);
        w_difference_input(b, rt, 18, true); w_difference_input(b, rt, 19, true);
        w_call(b, rt.fn_big_sub); w_local_get(b, 19); w_i32_wrap_i64(b); w_i32_load(b, 32);
        w_call(b, rt.fn_big_add); w_local_set(b, 5);
        // Rounding a wall-clock duration into days needs the end of
        // the final day, even if the duration is zero.
        w_is_op(b, BI_DURATION_ROUND); w_local_get(b, 14); w_i32_const(b, 3); w_i32_le_u(b); w_i32_and(b);
        w_local_get(b, 10); w_i32_const(b, 3); w_i32_gt_u(b); w_i32_and(b);
        w_local_get(b, 10); w_i32_const(b, 9); w_i32_ne(b); w_local_get(b, 32); w_f64_const(b, 1.0); w_f64_ne(b);
        w_i32_or(b); w_i32_and(b);
        w_is_op(b, BI_DURATION_TOTAL); w_local_get(b, 10); w_i32_const(b, 3); w_i32_eq(b); w_i32_and(b); w_i32_or(b);
        w_if(b, WT_VOID);
            // The adjacent day lies in the direction of travel, measured
            // from the original clock time rather than local midnight.
            w_local_get(b, 5); w_local_get(b, 19); w_i32_wrap_i64(b); w_i32_load(b, 32);
            w_call(b, rt.fn_big_sub); w_local_set(b, 7);
            w_local_get(b, 5); w_local_get(b, 7); w_ns_scale(b, rt, 86400000000000);
            w_i32_const(b, 1); w_call(b, rt.fn_big_divmod); w_call(b, rt.fn_big_sub);
            w_ns_scale(b, rt, 86400000000000); w_local_set(b, 6);
            big_sign(b, 7); w_if(b, WT_VOID); w_local_get(b, 6); w_call(b, rt.fn_big_neg); w_local_set(b, 6); w_end(b);
            w_local_get(b, 6); w_call(b, rt.fn_big_add); w_local_set(b, 6); big_abs(b, rt, 6);
            w_local_get(b, 6); w_ns_scale(b, rt, 8640000000000000); w_ns_scale(b, rt, 1000000); w_call(b, rt.fn_big_mul);
            w_call(b, rt.fn_big_cmp); w_i32_const(b, 0); w_i32_gt_s(b); w_duration_range(b, wm, rt, m);
        w_end(b);
        big_abs(b, rt, 5);
        w_local_get(b, 5); w_ns_scale(b, rt, 8640000000000000); w_ns_scale(b, rt, 1000000); w_call(b, rt.fn_big_mul);
        w_call(b, rt.fn_big_cmp); w_i32_const(b, 0); w_i32_gt_s(b); w_duration_range(b, wm, rt, m);
    w_end(b);
}

// Duration arithmetic already uses 37 for the direction of a span.
// Keep the reference calendar in 42 throughout the boundary search.
fn w_reference_calendar(b: u8[>..]&, obj: i64) {
    w_local_get(b, obj); w_i32_wrap_i64(b); w_i32_load(b, 48); w_f64_convert_i32_u(b); w_local_set(b, 42);
    w_local_get(b, 33); w_f64_const(b, 12.0); w_f64_eq(b);
    w_if(b, WT_VOID); cal_fixed_months(b, 42); w_local_set(b, 33); w_end(b);
}

// The linear month index includes leap months in all preceding years.
// Save the original year, code, index and ordinal in 43..46 for the
// final decomposition of a month difference into years and months.
fn w_month_base(b: u8[>..]&, rt: const RtPlan&) {
    w_local_get(b, 42); w_f64_const(b, CAL_HEBREW as f64); w_f64_eq(b);
    w_if(b, WT_F64);
        w_local_get(b, 24); w_i32_trunc_sat_f64_s(b); hebrew_months(b); w_f64_convert_i32_s(b);
    w_else(b);
        w_local_get(b, 42); w_f64_const(b, CAL_CHINESE as f64); w_f64_ge(b);
        w_if(b, WT_F64);
            // Count new moons relative to January 2000, including spans
            // that cross from the table to the mean lunar calendar.
            w_local_get(b, 42); w_i32_trunc_sat_f64_u(b); w_local_get(b, 24); w_i32_trunc_sat_f64_s(b);
            w_i32_const(b, 0); w_call(b, rt.fn_cal_start); w_f64_convert_i32_s(b);
            w_f64_const(b, 10963.0); w_f64_sub(b); w_f64_const(b, 86400000.0); w_f64_mul(b);
            w_f64_const(b, 2551442876.0); w_f64_div(b); w_f64_nearest(b);
        w_else(b);
            w_local_get(b, 24); cal_fixed_months(b, 42); w_f64_mul(b);
        w_end(b);
    w_end(b);
}

fn w_month_index(b: u8[>..]&, rt: const RtPlan&, date: i64, save: bool) {
    w_local_get(b, date); w_i32_wrap_i64(b); w_f64_load(b, 40); w_local_set(b, 21); cal_split(b, rt, 42);
    w_month_base(b, rt); w_local_get(b, 25); w_f64_add(b);
    if save {
        w_local_tee(b, 45);
        w_local_get(b, 24); w_local_set(b, 43);
        w_local_get(b, 25); w_local_set(b, 46);
        cal_lunar(b, 42); w_if(b, WT_VOID);
            cal_code(b, rt, 42); w_f64_convert_i32_u(b); w_local_set(b, 44);
        w_end(b);
    }
}

// Order M05, M05L, M06 independently of a particular year's ordinal.
fn w_code_order(b: u8[>..]&, code: i64) {
    w_local_get(b, code); w_i32_trunc_sat_f64_u(b); w_i32_const(b, 15); w_i32_and(b);
    w_i32_const(b, 1); w_i32_shl(b);
    w_local_get(b, code); w_i32_trunc_sat_f64_u(b); w_i32_const(b, 4); w_i32_shr_u(b); w_i32_add(b);
    w_f64_convert_i32_u(b);
}

fn w_lunar_years(b: u8[>..]&, rt: const RtPlan&) {
    // Input 23 is a directed number of whole months. Find the last
    // anniversary reached, then measure from its constrained month.
    w_local_get(b, 43); w_local_set(b, 24);
    w_local_get(b, 46); w_local_get(b, 23); w_f64_add(b); w_local_set(b, 25);
    cal_balance(b, rt, 42);
    cal_code(b, rt, 42); w_f64_convert_i32_u(b); w_local_set(b, 47);
    w_f64_const(b, -1.0); w_f64_const(b, 1.0);
    w_local_get(b, 23); w_f64_const(b, 0.0); w_f64_lt(b); w_select(b); w_local_set(b, 48);
    w_code_order(b, 47); w_code_order(b, 44); w_f64_sub(b); w_local_get(b, 48); w_f64_mul(b);
    w_f64_const(b, 0.0); w_f64_lt(b);
    w_if(b, WT_VOID); w_local_get(b, 24); w_local_get(b, 48); w_f64_sub(b); w_local_set(b, 24); w_end(b);
    w_local_get(b, 24); w_local_get(b, 43); w_f64_sub(b); w_local_set(b, 22);
    w_local_get(b, 23); w_local_get(b, 45); w_f64_add(b);
    w_month_base(b, rt);
    w_local_get(b, 42); w_i32_trunc_sat_f64_u(b); w_local_get(b, 24); w_i32_trunc_sat_f64_s(b);
    w_local_get(b, 44); w_i32_trunc_sat_f64_u(b); w_call(b, rt.fn_cal_map); w_f64_convert_i32_u(b); w_f64_add(b);
    w_f64_sub(b); w_local_set(b, 23);
    w_f64_const(b, 0.0); w_local_set(b, 24); w_f64_const(b, 0.0); w_local_set(b, 25);
}

// Bracket endpoint 18 between consecutive whole years or months from
// reference 19. Always constrain from the original day, so Jan 31 plus
// two months reaches Mar 31 even when the first boundary is Feb 28.
// 33 = months per unit, 36 = whole units, 37 = direction, 38 = anchor ms.
fn w_calendar_interval(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&) {
    w_month_index(b, rt, 18, false); w_local_get(b, 26); w_local_set(b, 41);
    w_month_index(b, rt, 19, true); w_f64_sub(b);
    w_local_get(b, 33); w_f64_div(b); w_f64_trunc(b); w_local_set(b, 36);
    // When retaining days, compare the original day numbers before
    // constraining the anniversary. A Jan 29 start has not reached
    // a whole month on Feb 28. Only constrain the selected anchor.
    w_temporal_difference_op(b);
    w_local_get(b, 10); w_i32_const(b, 2); w_i32_ge_u(b); w_i32_and(b);
    w_local_get(b, 36); w_f64_const(b, 0.0); w_f64_gt(b); w_i32_and(b);
    w_local_get(b, 26); w_local_get(b, 41); w_f64_gt(b); w_i32_and(b);
    w_if(b, WT_VOID); w_local_get(b, 36); w_f64_const(b, 1.0); w_f64_sub(b); w_local_set(b, 36); w_end(b);
    w_f64_const(b, -1.0); w_f64_const(b, 1.0);
    w_difference_input(b, rt, 18, true); w_difference_input(b, rt, 19, true);
    w_call(b, rt.fn_big_cmp); w_i32_const(b, 0); w_i32_lt_s(b); w_select(b); w_local_set(b, 37);
    w_local_get(b, 18); w_i32_wrap_i64(b); w_f64_load(b, 40); w_local_set(b, 35);
    w_i32_const(b, 0); w_local_set(b, 13);
    w_i32_const(b, 0); w_local_set(b, 11);
    w_block(b, WT_VOID); w_loop(b, WT_VOID);
        w_local_get(b, 19); w_i32_wrap_i64(b); w_f64_load(b, 40); w_local_set(b, 21); cal_split(b, rt, 42);
        w_local_get(b, 25); w_local_get(b, 36); w_local_get(b, 33); w_f64_mul(b); w_f64_add(b); w_local_set(b, 25);
        cal_balance(b, rt, 42); w_plain_regulate_day(b, wm, rt, m, 42); cal_join(b, rt, 42);
        w_local_get(b, 11); w_br_if(b, 1);
        // A month boundary retains the receiver's submillisecond digits.
        // Compare those separately when the millisecond timestamps coincide.
        w_local_get(b, 21); w_local_get(b, 35); w_f64_eq(b);
        w_if(b, WT_F64);
            w_local_get(b, 19); w_i32_wrap_i64(b); w_i32_load(b, 24);
            w_local_get(b, 18); w_i32_wrap_i64(b); w_i32_load(b, 24); w_i32_sub(b); w_f64_convert_i32_s(b);
        w_else(b); w_local_get(b, 21); w_local_get(b, 35); w_f64_sub(b); w_end(b);
        w_local_get(b, 37); w_f64_mul(b); w_f64_const(b, 0.0); w_f64_gt(b);
        // During a fold the two clock readings can be ordered oppositely
        // to the actual instants. Zero months still denotes the receiver.
        w_local_get(b, 36); w_f64_const(b, 0.0); w_f64_ne(b); w_i32_and(b);
        w_if(b, WT_VOID);
            w_local_get(b, 36); w_local_get(b, 37); w_f64_sub(b); w_local_set(b, 36);
        w_else(b);
            w_local_get(b, 21); w_local_set(b, 38);
            w_local_get(b, 36); w_local_get(b, 37); w_f64_add(b); w_local_set(b, 36);
            w_i32_const(b, 1); w_local_set(b, 11);
        w_end(b);
        w_br(b, 0);
    w_end(b); w_end(b);
    w_is_op(b, BI_DURATION_TOTAL); w_local_get(b, 10); w_i32_const(b, 2); w_i32_lt_u(b); w_i32_or(b);
    w_if(b, WT_VOID);
        w_local_get(b, 21); w_f64_const(b, -8640000086400000.0); w_f64_lt(b);
        w_local_get(b, 21); w_f64_const(b, 8640000086400000.0); w_f64_ge(b); w_i32_or(b); w_duration_range(b, wm, rt, m);
    w_end(b);
    w_local_get(b, 36); w_local_get(b, 37); w_f64_sub(b); w_local_set(b, 36);
    w_named_reference(b, 19);
    w_if(b, WT_VOID);
        w_local_get(b, 38); w_local_set(b, 49);
        w_zoned_anchor(b, rt, 38); w_local_set(b, 6);
        w_zoned_anchor(b, rt, 21); w_local_get(b, 6); w_call(b, rt.fn_big_sub);
        w_call(b, rt.fn_big_double); w_f64_abs(b); w_local_set(b, 33);
        w_difference_input(b, rt, 18, true); w_local_get(b, 6); w_call(b, rt.fn_big_sub); w_local_set(b, 7);
    w_else(b);
    w_local_get(b, 21); w_local_get(b, 38); w_f64_sub(b); w_f64_abs(b);
    w_f64_const(b, 1000000.0); w_f64_mul(b); w_local_set(b, 33);
    w_difference_input(b, rt, 18, true); w_local_get(b, 38); w_ms_to_ns(b, rt); w_i32_wrap_i64(b);
    w_local_get(b, 19); w_i32_wrap_i64(b); w_i32_load(b, 24); w_i64_extend_i32_u(b);
    w_call(b, rt.fn_bigint_from_i64); w_i32_wrap_i64(b); w_call(b, rt.fn_big_add);
    w_call(b, rt.fn_big_sub); w_local_set(b, 7);
    w_end(b);
}

fn w_relative_unit(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&) {
    w_block(b, WT_VOID);
        instant_unit(b, wm, rt, m, "year", 0, 12.0);
        instant_unit(b, wm, rt, m, "month", 1, 1.0);
        instant_unit(b, wm, rt, m, "week", 2, 604800000000000.0);
        w_duration_unit(b, wm, rt, m);
    w_end(b);
}

fn w_duration_total(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&) {
    w_bi_arg(b, 0); w_local_set(b, 16);
    w_has_tag_local(b, 16, TAG_STR);
    w_if(b, WT_VOID); w_local_get(b, 16); w_local_set(b, 15);
    w_else(b);
        w_duration_options(b, wm, rt, m);
        instant_option(b, wm, rt, m, "unit"); w_i32_eqz(b);
        w_if(b, WT_VOID); big_error(b, wm, rt, m, 3, "Missing duration unit"); w_end(b);
        instant_str(b, wm, rt, m);
    w_end(b);
    w_local_get(b, 19); w_i64_eqz(b);
    w_if(b, WT_VOID);
        w_duration_unit(b, wm, rt, m);
        for k in 3 {
            w_local_get(b, 8); w_f64_load(b, k * 8); w_f64_const(b, 0.0); w_f64_ne(b); w_duration_range(b, wm, rt, m);
        }
        w_local_get(b, 9); w_i32_load(b, 32); w_local_set(b, 7);
    w_else(b);
        w_relative_unit(b, wm, rt, m);
        w_reference_endpoint(b, wm, rt, m);
        w_local_get(b, 10); w_i32_const(b, 2); w_i32_lt_u(b);
        w_if(b, WT_VOID);
            w_reference_calendar(b, 19);
            w_calendar_interval(b, wm, rt, m);
            w_interval_numerator(b, rt);
        w_else(b);
            w_difference_input(b, rt, 18, true); w_difference_input(b, rt, 19, true);
            w_call(b, rt.fn_big_sub); w_local_set(b, 7);
            w_named_reference(b, 19); w_local_get(b, 10); w_i32_const(b, 3); w_i32_eq(b); w_i32_and(b);
            w_if(b, WT_VOID);
                w_local_get(b, 19); w_i32_wrap_i64(b); w_f64_load(b, 40); w_local_set(b, 49);
                w_zoned_days(b, rt);
                w_local_get(b, 51); w_local_set(b, 36); w_local_get(b, 52); w_local_set(b, 33); w_interval_numerator(b, rt);
            w_end(b);
        w_end(b);
    w_end(b);
    // Keep at least 64 significant bits even for 1 ns / 366 days.
    // Append a sticky bit for the remainder before rounding to binary64.
    big_sign(b, 7); w_local_set(b, 11); big_abs(b, rt, 7);
    w_local_get(b, 33); w_call(b, rt.fn_big_number); w_i32_wrap_i64(b); w_local_set(b, 6);
    w_ns_scale(b, rt, 1152921504606846976); w_local_set(b, 5);
    w_local_get(b, 7); w_local_get(b, 5); w_local_get(b, 5); w_call(b, rt.fn_big_mul);
    w_call(b, rt.fn_big_mul); w_local_set(b, 7);
    w_local_get(b, 7); w_local_get(b, 6); w_i32_const(b, 0); w_call(b, rt.fn_big_divmod);
    w_ns_scale(b, rt, 2); w_call(b, rt.fn_big_mul); w_local_set(b, 5);
    w_local_get(b, 7); w_local_get(b, 6); w_i32_const(b, 1); w_call(b, rt.fn_big_divmod); w_i32_load(b, 0);
    w_if(b, WT_VOID); w_local_get(b, 5); w_ns_scale(b, rt, 1); w_call(b, rt.fn_big_add); w_local_set(b, 5); w_end(b);
    big_signed(b, rt, 5, 11); w_call(b, rt.fn_big_double);
    w_f64_const(b, 1152921504606846976.0); w_f64_div(b); w_f64_const(b, 2305843009213693952.0); w_f64_div(b);
    w_call(b, rt.fn_box_f64); w_return(b);
}

fn w_duration_compare(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&) {
    for k in 2 {
        w_bi_arg(b, k); w_local_set(b, 15); w_builtin_one(b, rt, BI_DURATION_FROM, 15, 11);
        w_i32_wrap_i64(b); w_local_tee(b, 5 + k); w_i32_load(b, 24); w_local_set(b, 7 + k);
    }
    w_bi_arg(b, 2); w_local_tee(b, 16); w_i64_const(b, JS_UNDEF); w_i64_ne(b);
    w_if(b, WT_VOID); w_duration_options(b, wm, rt, m); w_end(b);
    // Identical field lists compare equal even if there is no reference
    // date to resolve their calendar units.
    w_block(b, WT_VOID);
        for k in 10 {
            w_local_get(b, 7); w_f64_load(b, k * 8); w_local_get(b, 8); w_f64_load(b, k * 8); w_f64_ne(b); w_br_if(b, 0);
        }
        w_f64_const(b, 0.0); w_call(b, rt.fn_box_f64); w_return(b);
    w_end(b);
    // Comparisons of two clock-only durations use exact elapsed time,
    // even if adding either one to the reference would exceed the limits.
    w_i32_const(b, 1); w_local_set(b, 10);
    for j in 2 {
        for k in 4 {
            w_local_get(b, 10); w_local_get(b, 7 + j); w_f64_load(b, k * 8); w_f64_const(b, 0.0); w_f64_eq(b);
            w_i32_and(b); w_local_set(b, 10);
        }
    }
    w_local_get(b, 10); w_if(b, WT_VOID); w_i64_const(b, 0); w_local_set(b, 19); w_end(b);
    w_local_get(b, 19); w_i64_eqz(b);
    w_if(b, WT_VOID);
        for k in 3 {
            for j in 2 {
                w_local_get(b, 7 + j); w_f64_load(b, k * 8); w_f64_const(b, 0.0); w_f64_ne(b); w_duration_range(b, wm, rt, m);
            }
        }
        for k in 2 { w_local_get(b, 5 + k); w_i32_load(b, 32); w_local_set(b, 7 + k); }
    w_else(b);
        for k in 2 {
            w_local_get(b, 5 + k); w_i64_extend_i32_u(b); w_i64_const(b, TAG_OBJ); w_i64_or(b); w_local_set(b, 15);
            w_reference_add(b, rt, 15); w_local_set(b, 18);
            w_difference_input(b, rt, 18, true); w_local_set(b, 7 + k);
        }
    w_end(b);
    w_local_get(b, 7); w_local_get(b, 8); w_call(b, rt.fn_big_cmp); w_local_set(b, 5);
    w_local_get(b, 5); w_i32_const(b, 0); w_i32_gt_s(b); w_local_get(b, 5); w_i32_const(b, 0); w_i32_lt_s(b);
    w_i32_sub(b); w_f64_convert_i32_s(b); w_call(b, rt.fn_box_f64); w_return(b);
}

fn w_year_month_op(b: u8[>..]&) {
    w_is_op(b, BI_PLAIN_SINCE + 4 * PLAIN_STRIDE); w_is_op(b, BI_PLAIN_UNTIL + 4 * PLAIN_STRIDE); w_i32_or(b);
}

// Year-month differences are integral counts of calendar months. Neither
// reference days nor a time zone enter the subtraction.
fn w_year_month_difference(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&) {
    w_collection_brand(b, wm, rt, m, OK_YEAR_MONTH);
    w_reference_calendar(b, 1);
    w_bi_arg(b, 0); w_local_set(b, 15);
    w_builtin_one(b, rt, BI_PLAIN_FROM + 4 * PLAIN_STRIDE, 15, 11); w_local_set(b, 18);
    w_local_get(b, 1); w_i32_wrap_i64(b); w_i32_load(b, 48);
    w_local_get(b, 18); w_i32_wrap_i64(b); w_i32_load(b, 48); w_i32_ne(b); w_duration_range(b, wm, rt, m);
    for k in 2 {
        w_month_index(b, rt, if k == 0 { 1 } else { 18 }, k == 0);
        w_i64_trunc_sat_f64_s(b); w_local_set(b, 19 + k);
    }
    w_is_op(b, BI_PLAIN_SINCE + 4 * PLAIN_STRIDE);
    w_if(b, WT_I64); w_local_get(b, 19); w_local_get(b, 20); w_i64_sub(b);
    w_else(b); w_local_get(b, 20); w_local_get(b, 19); w_i64_sub(b); w_end(b);
    w_call(b, rt.fn_bigint_from_i64); w_i32_wrap_i64(b); w_local_set(b, 7);
    for k in 10 { w_f64_const(b, 0.0); w_local_set(b, 22 + k); }
    w_duration_round_options(b, wm, rt, m, true, true);
    w_reference_calendar(b, 1);
    // Differences use the first day of each month. The earliest valid
    // year-month starts before the first representable PlainDate.
    w_local_get(b, 19); w_local_get(b, 20); w_i64_ne(b);
    w_if(b, WT_VOID);
        for k in 2 {
            w_local_get(b, 19 + k); w_i64_const(b, -271821 * 12 + 3); w_i64_eq(b);
            w_duration_range(b, wm, rt, m);
        }
        // Keep whole years separate when rounding the remaining months.
        w_local_get(b, 20); w_local_get(b, 19); w_i64_sub(b); w_local_set(b, 18);
        w_i64_const(b, 0); w_local_set(b, 17);
        w_local_get(b, 10); w_i32_const(b, 2); w_i32_eq(b);
        w_local_get(b, 14); w_i32_const(b, 2); w_i32_ne(b); w_i32_and(b);
        w_if(b, WT_VOID);
            w_local_get(b, 18); cal_fixed_months(b, 42); w_i64_trunc_sat_f64_s(b); w_i64_div_s(b); cal_fixed_months(b, 42); w_i64_trunc_sat_f64_s(b); w_i64_mul(b); w_local_set(b, 17);
            w_local_get(b, 18); cal_fixed_months(b, 42); w_i64_trunc_sat_f64_s(b); w_i64_rem_s(b); w_local_set(b, 18);
        w_end(b);
        w_local_get(b, 32); w_local_get(b, 33); w_f64_mul(b); w_i64_trunc_sat_f64_s(b); w_local_set(b, 15);
        w_local_get(b, 15); w_i64_const(b, 1); w_i64_ne(b);
        w_if(b, WT_VOID);
            // Measure the fraction between the two adjacent calendar
            // boundaries in days. Six months can span 181 to 184 days.
            w_i64_const(b, -1); w_i64_const(b, 1); w_local_get(b, 20); w_local_get(b, 19); w_i64_lt_s(b); w_select(b); w_local_set(b, 16);
            w_local_get(b, 18); w_local_get(b, 15); w_i64_div_s(b); w_local_set(b, 18);
            for k in 3 {
                if k == 0 { w_local_get(b, 20); }
                else {
                    w_local_get(b, 19); w_local_get(b, 17); w_i64_add(b);
                    w_local_get(b, 18); if k == 2 { w_local_get(b, 16); w_i64_add(b); }
                    w_local_get(b, 15); w_i64_mul(b); w_i64_add(b);
                }
                w_local_tee(b, 20); w_i64_const(b, -271821 * 12 + 4); w_i64_lt_s(b);
                w_local_get(b, 20); w_i64_const(b, 275760 * 12 + 9); w_i64_ge_s(b); w_i32_or(b);
                w_duration_range(b, wm, rt, m);
                w_f64_const(b, 0.0); w_local_set(b, 24);
                w_local_get(b, 20); w_f64_convert_i64_s(b); w_local_set(b, 25);
                w_f64_const(b, 1.0); w_local_set(b, 26); cal_balance(b, rt, 42); cal_join(b, rt, 42);
                w_local_get(b, 21); w_f64_const(b, 86400000.0); w_f64_div(b); w_local_set(b, 35 + k);
            }
            w_local_get(b, 37); w_local_get(b, 36); w_f64_sub(b); w_f64_abs(b); w_local_set(b, 33);
            w_f64_const(b, 1.0); w_local_set(b, 32);
            w_local_get(b, 18); w_f64_convert_i64_s(b); w_local_get(b, 33); w_f64_mul(b);
            w_local_get(b, 35); w_local_get(b, 36); w_f64_sub(b); w_f64_add(b); w_i64_trunc_sat_f64_s(b);
            w_i64_const(b, -1); w_i64_const(b, 1); w_is_op(b, BI_PLAIN_SINCE + 4 * PLAIN_STRIDE); w_select(b); w_i64_mul(b);
            w_call(b, rt.fn_bigint_from_i64); w_i32_wrap_i64(b); w_local_set(b, 7);
            w_duration_round_ns(b, wm, rt, m);
            w_local_get(b, 7); w_call(b, rt.fn_big_double); w_local_get(b, 33); w_f64_div(b);
            w_local_get(b, 15); w_f64_convert_i64_s(b); w_f64_mul(b);
            w_local_get(b, 17); w_f64_convert_i64_s(b);
            w_f64_const(b, -1.0); w_f64_const(b, 1.0); w_is_op(b, BI_PLAIN_SINCE + 4 * PLAIN_STRIDE); w_select(b);
            w_f64_mul(b); w_f64_add(b); w_call(b, rt.fn_big_number); w_i32_wrap_i64(b); w_local_set(b, 7);
        w_end(b);
    w_end(b);
    for k in 10 { w_f64_const(b, 0.0); w_local_set(b, 22 + k); }
    w_local_get(b, 7); w_call(b, rt.fn_big_double); w_local_set(b, 23);
    w_local_get(b, 14); w_i32_const(b, 2); w_i32_ne(b);
    w_if(b, WT_VOID);
        cal_lunar(b, 42);
        w_if(b, WT_VOID);
            w_bi_case(b, BI_PLAIN_SINCE + 4 * PLAIN_STRIDE); w_local_get(b, 23); w_f64_neg(b); w_local_set(b, 23); w_end(b);
            w_lunar_years(b, rt);
            w_bi_case(b, BI_PLAIN_SINCE + 4 * PLAIN_STRIDE);
                for k in 2 { w_local_get(b, 22+k); w_f64_neg(b); w_local_set(b, 22+k); }
            w_end(b);
        w_else(b);
            w_local_get(b, 23); cal_fixed_months(b, 42); w_f64_div(b); w_f64_trunc(b); w_local_set(b, 22);
            w_local_get(b, 23); w_local_get(b, 22); cal_fixed_months(b, 42); w_f64_mul(b); w_f64_sub(b); w_local_set(b, 23);
        w_end(b);
    w_end(b);
}

fn w_temporal_difference_op(b: u8[>..]&) {
    let ops: i64[5] = [BI_INSTANT_SINCE, BI_ZONE_SINCE, BI_PLAIN_SINCE, BI_PLAIN_SINCE + PLAIN_STRIDE, BI_PLAIN_SINCE + 2 * PLAIN_STRIDE];
    for k in 5 {
        w_is_op(b, ops[k]); w_is_op(b, ops[k] + 1); w_i32_or(b);
        if k != 0 { w_i32_or(b); }
    }
    w_year_month_op(b); w_i32_or(b);
}

// Difference and Duration.round use the same signed rounding and
// balancing rules. Inputs are signed nanoseconds. A plain value uses
// the ISO timeline without a zone, an instant uses the actual epoch.
fn w_difference_input(b: u8[>..]&, rt: const RtPlan&, loc: i64, civil: bool) {
    if civil {
        w_named_reference(b, loc); w_if(b, WT_I32);
            w_local_get(b, loc); w_i32_wrap_i64(b); w_i32_load(b, 32);
        w_else(b);
        w_local_get(b, loc); w_i32_wrap_i64(b); w_f64_load(b, 40); w_ms_to_ns(b, rt); w_i32_wrap_i64(b);
        w_local_get(b, loc); w_i32_wrap_i64(b); w_i32_load(b, 24);
        w_i64_extend_i32_u(b); w_call(b, rt.fn_bigint_from_i64); w_i32_wrap_i64(b); w_call(b, rt.fn_big_add);
        w_end(b);
    } else { w_local_get(b, loc); w_i32_wrap_i64(b); w_i32_load(b, 32); }
}

fn w_duration_difference(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&) {
    // Normalize operation, receiver and other value before accessing options.
    let ops: i64[5] = [BI_INSTANT_SINCE, BI_ZONE_SINCE, BI_PLAIN_SINCE, BI_PLAIN_SINCE + PLAIN_STRIDE, BI_PLAIN_SINCE + 2 * PLAIN_STRIDE];
    let conversions: i64[5] = [BI_INSTANT_FROM, BI_ZONE_FROM, BI_PLAIN_FROM, BI_PLAIN_FROM + PLAIN_STRIDE, BI_PLAIN_FROM + 2 * PLAIN_STRIDE];
    let kinds: i64[5] = [OK_INSTANT, OK_ZONED, OK_PLAIN_DATE, OK_PLAIN_DATETIME, OK_PLAIN_TIME];
    w_block(b, WT_VOID);
    for k in 5 {
        w_is_op(b, ops[k]); w_is_op(b, ops[k] + 1); w_i32_or(b);
        w_if(b, WT_VOID);
            w_collection_brand(b, wm, rt, m, kinds[k]);
            w_bi_arg(b, 0); w_local_set(b, 15);
            w_builtin_one(b, rt, conversions[k], 15, 11); w_local_set(b, 16);
            if k >= 1 && k <= 3 {
                w_local_get(b, 1); w_i32_wrap_i64(b); w_i32_load(b, 48);
                w_local_get(b, 16); w_i32_wrap_i64(b); w_i32_load(b, 48); w_i32_ne(b); w_duration_range(b, wm, rt, m);
            }
            w_difference_input(b, rt, 1, k >= 2); w_difference_input(b, rt, 16, k >= 2);
            w_call(b, rt.fn_big_sub); w_local_set(b, 7);
            w_is_op(b, ops[k] + 1);
            w_if(b, WT_VOID); w_local_get(b, 7); w_call(b, rt.fn_big_neg); w_local_set(b, 7); w_end(b);
            w_i32_const(b, kinds[k]); w_local_set(b, 11);
            w_local_get(b, 16); w_local_set(b, 19);
            w_br(b, 1);
        w_end(b);
    }
    w_end(b);
    w_i32_const(b, -1); w_local_set(b, 14);
    w_duration_round_options(b, wm, rt, m, true, false);
    // Dates reject clock units. Instants and times reject calendar days.
    w_local_get(b, 11); w_i32_const(b, OK_PLAIN_DATE); w_i32_eq(b);
    w_if(b, WT_VOID);
        w_local_get(b, 10); w_i32_const(b, 3); w_i32_gt_u(b); w_duration_range(b, wm, rt, m);
    w_end(b);
    w_local_get(b, 14); w_i32_const(b, -1); w_i32_eq(b);
    w_if(b, WT_VOID);
        w_local_get(b, 11); w_i32_const(b, OK_INSTANT); w_i32_eq(b);
        w_if(b, WT_VOID); w_i32_const(b, 6); w_local_set(b, 14);
        w_else(b);
            w_local_get(b, 11); w_i32_const(b, OK_PLAIN_TIME); w_i32_eq(b);
            w_local_get(b, 11); w_i32_const(b, OK_ZONED); w_i32_eq(b); w_i32_or(b);
            w_if(b, WT_VOID); w_i32_const(b, 4); w_local_set(b, 14);
            w_else(b); w_i32_const(b, 3); w_local_set(b, 14); w_end(b);
        w_end(b);
        w_local_get(b, 14); w_local_get(b, 10); w_i32_gt_u(b);
        w_if(b, WT_VOID); w_local_get(b, 10); w_local_set(b, 14); w_end(b);
    w_end(b);
    w_local_get(b, 14); w_i32_const(b, 3); w_i32_le_u(b);
    w_if(b, WT_VOID);
        w_local_get(b, 11); w_i32_const(b, OK_INSTANT); w_i32_eq(b);
        w_local_get(b, 11); w_i32_const(b, OK_PLAIN_TIME); w_i32_eq(b); w_i32_or(b); w_duration_range(b, wm, rt, m);
        w_local_get(b, 11); w_i32_const(b, OK_ZONED); w_i32_eq(b);
        w_if(b, WT_VOID);
            w_local_get(b, 9); w_i32_load(b, 28); w_call(b, rt.fn_zone_primary);
            w_local_get(b, 19); w_i32_wrap_i64(b); w_i32_load(b, 28); w_call(b, rt.fn_zone_primary);
            w_i32_ne(b); w_duration_range(b, wm, rt, m);
            // Subday rounding with a date largestUnit also consults
            // the next day. Exact nanosecond differences need no rounding.
            w_local_get(b, 10); w_i32_const(b, 3); w_i32_eq(b);
            w_local_get(b, 10); w_i32_const(b, 3); w_i32_gt_u(b);
            w_local_get(b, 10); w_i32_const(b, 9); w_i32_ne(b); w_local_get(b, 32); w_f64_const(b, 1.0); w_f64_ne(b);
            w_i32_or(b); w_i32_and(b); w_i32_or(b); big_len(b, 7); w_i32_eqz(b); w_i32_eqz(b); w_i32_and(b);
            w_if(b, WT_VOID);
                w_local_get(b, 32); w_f64_const(b, 1.0); w_local_get(b, 10); w_i32_const(b, 3); w_i32_eq(b); w_select(b);
                w_call(b, rt.fn_big_number); w_i32_wrap_i64(b);
                w_ns_scale(b, rt, 86400000000000); w_call(b, rt.fn_big_mul); w_local_set(b, 6);
                w_local_get(b, 7); w_local_set(b, 5);
                w_bi_case(b, BI_ZONE_SINCE); w_local_get(b, 5); w_call(b, rt.fn_big_neg); w_local_set(b, 5); w_end(b);
                w_local_get(b, 5); w_local_get(b, 6); w_i32_const(b, 0); w_call(b, rt.fn_big_divmod);
                w_i64_const(b, -1); w_i64_const(b, 1); big_sign(b, 5); w_select(b);
                w_call(b, rt.fn_bigint_from_i64); w_i32_wrap_i64(b); w_call(b, rt.fn_big_add);
                w_local_get(b, 6); w_call(b, rt.fn_big_mul);
                w_local_get(b, 9); w_i32_load(b, 32); w_call(b, rt.fn_big_add); w_local_set(b, 5); big_abs(b, rt, 5);
                w_local_get(b, 5); w_ns_scale(b, rt, 8640000000000000); w_ns_scale(b, rt, 1000000); w_call(b, rt.fn_big_mul);
                w_call(b, rt.fn_big_cmp); w_i32_const(b, 0); w_i32_gt_s(b); w_duration_range(b, wm, rt, m);
            w_end(b);
        w_end(b);
    w_end(b);
    w_local_get(b, 14); w_i32_const(b, 3); w_i32_lt_u(b);
    w_local_get(b, 14); w_i32_const(b, 3); w_i32_eq(b);
    w_local_get(b, 11); w_i32_const(b, OK_ZONED); w_i32_eq(b); w_i32_and(b);
    w_local_get(b, 9); w_i32_load(b, 28); w_i32_const(b, 1440); w_i32_gt_s(b); w_i32_and(b); w_i32_or(b);
    w_if(b, WT_VOID);
        // Calendar differences always start at the receiver. For since,
        // reverse directed rounding before negating the finished fields.
        w_is_op(b, BI_PLAIN_SINCE); w_is_op(b, BI_PLAIN_SINCE + PLAIN_STRIDE); w_i32_or(b);
        w_is_op(b, BI_ZONE_SINCE); w_i32_or(b); w_i64_extend_i32_u(b); w_local_set(b, 20);
        w_local_get(b, 20); w_i64_eqz(b); w_i32_eqz(b);
        w_local_get(b, 12); w_i32_const(b, 5); w_i32_ge_u(b); w_i32_and(b);
        w_if(b, WT_VOID);
            // floor/ceil and halfCeil/halfFloor are consecutive pairs.
            w_local_get(b, 12); w_i32_const(b, 5); w_i32_sub(b); w_i32_const(b, 1); w_i32_xor(b);
            w_i32_const(b, 5); w_i32_add(b); w_local_set(b, 12);
        w_end(b);
        w_local_get(b, 11); w_i32_const(b, OK_ZONED); w_i32_eq(b);
        w_if(b, WT_VOID);
            w_project_reference(b, rt, 19, 18);
            w_project_reference(b, rt, 1, 19);
        w_else(b);
            w_local_get(b, 19); w_local_set(b, 18); w_local_get(b, 1); w_local_set(b, 19);
        w_end(b);
    w_else(b);
        w_i64_const(b, 0); w_local_set(b, 19);
        w_local_get(b, 14); w_local_set(b, 10);
        w_duration_round_ns(b, wm, rt, m); w_duration_balance(b, rt);
    w_end(b);
}

fn emit_duration(wm: WasmModule&, rt: RtPlan&, m: Model&) {
    var b: u8[>..] = [];
    w_temporal_difference_op(b); w_is_op(b, BI_DURATION_ROUND); w_i32_or(b);
    w_if(b, WT_VOID);
        w_bi_case(b, BI_DURATION_ROUND);
            w_collection_brand(b, wm, rt, m, OK_DURATION);
            w_local_get(b, 9); w_i32_load(b, 24); w_local_set(b, 8);
            w_duration_round(b, wm, rt, m);
        w_else(b);
            w_year_month_op(b);
            w_if(b, WT_VOID);
                w_year_month_difference(b, wm, rt, m);
                w_i64_const(b, 0); w_local_set(b, 19);
            w_else(b); w_duration_difference(b, wm, rt, m); w_end(b);
        w_end(b);
        // Fixed differences have already been balanced. A nonzero
        // reference selects the shared calendar rounding path.
        w_local_get(b, 19); w_i64_eqz(b); w_i32_eqz(b);
        w_if(b, WT_VOID);
            w_relative_round(b, wm, rt, m);
            w_local_get(b, 20); w_i64_eqz(b); w_i32_eqz(b);
            w_if(b, WT_VOID);
                for k in 10 { w_local_get(b, 22 + k); w_f64_neg(b); w_local_set(b, 22 + k); }
            w_end(b);
        w_end(b);
        w_duration_new(b, wm, rt, m);
    w_end(b);
    w_bi_case(b, BI_DURATION_COMPARE); w_duration_compare(b, wm, rt, m); w_end(b);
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
            w_bi_case(b, BI_DURATION_TOTAL); w_duration_total(b, wm, rt, m); w_end(b);
            w_bi_case(b, BI_DURATION_SIGN); w_local_get(b, 9); w_i32_load(b, 28); w_f64_convert_i32_s(b); w_call(b, rt.fn_box_f64); w_return(b); w_end(b);
            w_bi_case(b, BI_DURATION_BLANK);
                w_i64_const(b, JS_FALSE); w_i64_const(b, JS_TRUE); w_local_get(b, 9); w_i32_load(b, 28); w_select(b); w_return(b);
            w_end(b);
            w_local_get(b, 0); w_i32_const(b, BI_DURATION_YEARS); w_i32_sub(b); w_local_tee(b, 5); w_i32_const(b, 10); w_i32_lt_u(b);
            w_if(b, WT_VOID);
                w_local_get(b, 8); w_local_get(b, 5); w_i32_const(b, 3); w_i32_shl(b); w_i32_add(b); w_f64_load(b, 0);
                w_call(b, rt.fn_box_f64); w_return(b);
            w_end(b);
            w_is_op(b, BI_DURATION_ADD); w_is_op(b, BI_DURATION_SUBTRACT); w_i32_or(b);
            w_if(b, WT_VOID); w_duration_arithmetic(b, wm, rt, m);
            w_else(b);
                for k in 10 {
                    w_local_get(b, 8); w_f64_load(b, k * 8); w_local_set(b, 22 + k);
                    w_bi_case(b, BI_DURATION_ABS); w_local_get(b, 22 + k); w_f64_abs(b); w_local_set(b, 22 + k); w_end(b);
                    w_bi_case(b, BI_DURATION_NEGATED); w_local_get(b, 22 + k); w_f64_neg(b); w_local_set(b, 22 + k); w_end(b);
                }
                w_local_get(b, 0); w_i32_const(b, BI_DURATION_JSON); w_i32_ge_u(b);
                w_if(b, WT_VOID); w_duration_precision(b, wm, rt, m); w_duration_text(b, rt); w_end(b);
            w_end(b);
        w_end(b);
        w_is_op(b, BI_DURATION_FROM); w_is_op(b, BI_DURATION_WITH); w_i32_or(b);
        w_if(b, WT_VOID); w_duration_bag(b, wm, rt, m); w_end(b);
    w_end(b);
    w_duration_new(b, wm, rt, m);
    wm_set_func_body(wm, rt.fn_duration, 10, 6, 35, b[..]);
}
