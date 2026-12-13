// ECMAScript Date. WASI Preview 1 exposes a clock but no local timezone.
// Use UTC for local civil time. Internal timestamps are clipped milliseconds.
import std;
import model;
import wasm_enc;
import rt_layout;
import rt_core;
import rt_obj;
import rt_collection;

// 21 timestamp, 24..30 year, zero-based month, day, hour, minute, second,
// millisecond, 31 weekday. Split days into March-based 400-year cycles.
// Shifting 1000 cycles forward keeps divisions unsigned even at -1e8 days.
fn w_date_split(b: u8[>..]&) {
    w_local_get(b, 21); w_f64_const(b, 86400000.0); w_f64_div(b); w_f64_floor(b); w_local_set(b, 22);
    w_local_get(b, 21); w_local_get(b, 22); w_f64_const(b, 86400000.0); w_f64_mul(b); w_f64_sub(b);
    w_i32_trunc_sat_f64_u(b); w_local_set(b, 5);
    for k in 4 {
        let scale = if k == 0 { 3600000 } else if k == 1 { 60000 } else if k == 2 { 1000 } else { 1 };
        w_local_get(b, 5); w_i32_const(b, scale); w_i32_div_u(b); w_f64_convert_i32_u(b); w_local_set(b, 27 + k);
        w_local_get(b, 5); w_i32_const(b, scale); w_i32_rem_u(b); w_local_set(b, 5);
    }
    w_local_get(b, 22); w_i32_trunc_sat_f64_s(b); w_i32_const(b, 146097000); w_i32_add(b); w_local_tee(b, 5);
    w_i32_const(b, 4); w_i32_add(b); w_i32_const(b, 7); w_i32_rem_u(b); w_f64_convert_i32_u(b); w_local_set(b, 31);
    w_local_get(b, 5); w_i32_const(b, 719468); w_i32_add(b); w_local_tee(b, 5);
    w_i32_const(b, 146097); w_i32_div_u(b); w_local_set(b, 6);
    w_local_get(b, 5); w_i32_const(b, 146097); w_i32_rem_u(b); w_local_set(b, 5);
    // Year within a cycle, correcting for the terminal leap day.
    w_local_get(b, 5); w_local_get(b, 5); w_i32_const(b, 1460); w_i32_div_u(b); w_i32_sub(b);
    w_local_get(b, 5); w_i32_const(b, 36524); w_i32_div_u(b); w_i32_add(b);
    w_local_get(b, 5); w_i32_const(b, 146096); w_i32_div_u(b); w_i32_sub(b);
    w_i32_const(b, 365); w_i32_div_u(b); w_local_set(b, 7);
    w_local_get(b, 5); w_local_get(b, 7); w_i32_const(b, 365); w_i32_mul(b); w_i32_sub(b);
    w_local_get(b, 7); w_i32_const(b, 4); w_i32_div_u(b); w_i32_sub(b);
    w_local_get(b, 7); w_i32_const(b, 100); w_i32_div_u(b); w_i32_add(b); w_local_tee(b, 5);
    w_i32_const(b, 5); w_i32_mul(b); w_i32_const(b, 2); w_i32_add(b); w_i32_const(b, 153); w_i32_div_u(b); w_local_set(b, 8);
    w_local_get(b, 5); w_local_get(b, 8); w_i32_const(b, 153); w_i32_mul(b); w_i32_const(b, 2); w_i32_add(b);
    w_i32_const(b, 5); w_i32_div_u(b); w_i32_sub(b); w_i32_const(b, 1); w_i32_add(b); w_f64_convert_i32_u(b); w_local_set(b, 26);
    w_local_get(b, 8); w_i32_const(b, 2); w_i32_add(b); w_i32_const(b, 12); w_i32_rem_u(b); w_f64_convert_i32_u(b); w_local_set(b, 25);
    w_local_get(b, 6); w_i32_const(b, 1000); w_i32_sub(b); w_i32_const(b, 400); w_i32_mul(b);
    w_local_get(b, 7); w_i32_add(b); w_local_get(b, 8); w_i32_const(b, 10); w_i32_ge_u(b);
    w_i32_add(b); w_f64_convert_i32_s(b); w_local_set(b, 24);
}

fn w_date_clip(b: u8[>..]&) {
    w_local_get(b, 21); w_f64_abs(b); w_f64_const(b, 8640000000000000.0); w_f64_le(b);
    w_if(b, WT_F64); w_local_get(b, 21); w_f64_trunc(b); w_f64_const(b, 0.0); w_f64_add(b);
    w_else(b); w_f64_const(b, 0.0 / 0.0); w_end(b); w_local_set(b, 21);
}

fn w_normalize_month(b: u8[>..]&) {
    w_local_get(b, 25); w_f64_const(b, 12.0); w_f64_div(b); w_f64_floor(b); w_local_set(b, 22);
    w_local_get(b, 25); w_local_get(b, 22); w_f64_const(b, 12.0); w_f64_mul(b); w_f64_sub(b); w_local_set(b, 25);
    w_local_get(b, 24); w_local_get(b, 22); w_f64_add(b); w_local_set(b, 24);
}

// MakeDay and MakeTime. Normalize months before applying the leap-year
// correction. Other overflows carry naturally through the millisecond sum.
fn w_civil_join(b: u8[>..]&) {
    for k in 7 { w_local_get(b, 24 + k); w_f64_trunc(b); w_local_set(b, 24 + k); }
    w_normalize_month(b);
    w_local_get(b, 25); w_f64_const(b, 2.0); w_f64_lt(b);
    w_if(b, WT_VOID);
        w_local_get(b, 24); w_f64_const(b, 1.0); w_f64_sub(b); w_local_set(b, 24);
        w_local_get(b, 25); w_f64_const(b, 12.0); w_f64_add(b); w_local_set(b, 25);
    w_end(b);
    w_local_get(b, 24); w_f64_const(b, 365.0); w_f64_mul(b);
    for k in 3 {
        w_local_get(b, 24); w_f64_const(b, if k == 0 { 4.0 } else if k == 1 { 100.0 } else { 400.0 });
        w_f64_div(b); w_f64_floor(b);
        if k == 1 { w_f64_sub(b); } else { w_f64_add(b); }
    }
    w_local_get(b, 25); w_f64_const(b, 2.0); w_f64_sub(b); w_f64_const(b, 153.0); w_f64_mul(b);
    w_f64_const(b, 2.0); w_f64_add(b); w_f64_const(b, 5.0); w_f64_div(b); w_f64_floor(b); w_f64_add(b);
    w_f64_const(b, 719469.0); w_f64_sub(b); w_local_get(b, 26); w_f64_add(b);
    w_f64_const(b, 86400000.0); w_f64_mul(b);
    w_local_get(b, 27); w_f64_const(b, 3600000.0); w_f64_mul(b);
    w_local_get(b, 28); w_f64_const(b, 60000.0); w_f64_mul(b); w_f64_add(b);
    w_local_get(b, 29); w_f64_const(b, 1000.0); w_f64_mul(b); w_f64_add(b);
    w_local_get(b, 30); w_f64_add(b); w_f64_add(b); w_local_set(b, 21);
}

fn w_date_join(b: u8[>..]&) {
    w_civil_join(b); w_date_clip(b);
}

fn w_date_legacy_year(b: u8[>..]&) {
    w_local_get(b, 24); w_f64_trunc(b); w_local_tee(b, 24); w_f64_const(b, 0.0); w_f64_ge(b);
    w_local_get(b, 24); w_f64_const(b, 99.0); w_f64_le(b); w_i32_and(b);
    w_if(b, WT_VOID); w_local_get(b, 24); w_f64_const(b, 1900.0); w_f64_add(b); w_local_set(b, 24); w_end(b);
}

fn w_date_arguments(b: u8[>..]&, rt: const RtPlan&, start: i64, count: i64) {
    for k in count {
        if k != 0 { w_local_get(b, 3); w_i32_const(b, k); w_i32_gt_u(b); w_if(b, WT_VOID); }
        w_bi_arg(b, k); w_call(b, rt.fn_to_num); w_local_set(b, 24 + start + k);
        if k != 0 { w_end(b); }
    }
}

fn w_date_primitives(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&) {
    w_bi_case(b, BI_DATE_PRIMITIVE);
        w_is_objlike_local(b, 1); w_i32_eqz(b);
        w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Invalid Date conversion receiver"); w_end(b);
        w_bi_arg(b, 0); w_local_tee(b, 15); w_push_static_str(b, wm, rt, m, "number"); w_call(b, rt.fn_seq); w_local_set(b, 5);
        w_local_get(b, 15); w_push_static_str(b, wm, rt, m, "string"); w_call(b, rt.fn_seq);
        w_local_get(b, 15); w_push_static_str(b, wm, rt, m, "default"); w_call(b, rt.fn_seq); w_i32_or(b);
        w_local_get(b, 5); w_i32_or(b); w_i32_eqz(b);
        w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Invalid primitive hint"); w_end(b);
        for k in 2 {
            w_local_get(b, 1); w_local_get(b, 5); w_i32_const(b, k); w_i32_ne(b);
            w_if(b, WT_I64); w_push_static_str_atom(b, wm, rt, m, ATOM_VALUE_OF);
            w_else(b); w_push_static_str_atom(b, wm, rt, m, ATOM_TO_STRING); w_end(b);
            w_call(b, rt.fn_prop_get); w_local_set(b, 15);
            w_has_tag_local(b, 15, TAG_FN);
            w_if(b, WT_VOID);
                w_local_get(b, 15); w_call_no_args(b, rt, 1); w_local_set(b, 15);
                w_is_objlike_local(b, 15); w_i32_eqz(b); w_if(b, WT_VOID); w_local_get(b, 15); w_return(b); w_end(b);
            w_end(b);
        }
        w_type_error(b, wm, rt, m, "Cannot convert to primitive");
    w_end(b);
    w_bi_case(b, BI_DATE_JSON);
        w_local_get(b, 1); w_i64_const(b, JS_NULL); w_i64_eq(b);
        w_local_get(b, 1); w_i64_const(b, JS_UNDEF); w_i64_eq(b); w_i32_or(b);
        w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Invalid Date conversion receiver"); w_end(b);
        w_builtin_one(b, rt, BI_OBJ_CTOR, 1, 11); w_local_set(b, 16);
        w_local_get(b, 16); w_i32_const(b, 1); w_call(b, rt.fn_to_prim); w_local_set(b, 15);
        w_is_num_local(b, 15);
        w_if(b, WT_VOID);
            w_local_get(b, 15); w_f64_reinterpret_i64(b); w_f64_abs(b); w_f64_const(b, 1.0 / 0.0); w_f64_lt(b); w_i32_eqz(b);
            w_if(b, WT_VOID); w_i64_const(b, JS_NULL); w_return(b); w_end(b);
        w_end(b);
        w_local_get(b, 16); w_push_static_str(b, wm, rt, m, "toISOString"); w_call(b, rt.fn_prop_get);
        w_call_no_args(b, rt, 16); w_return(b);
    w_end(b);
}

fn w_date_construct(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&) {
    w_is_op(b, BI_DATE_CTOR); w_is_op(b, BI_DATE_UTC); w_i32_or(b);
    w_if(b, WT_VOID);
        w_is_op(b, BI_DATE_CTOR); w_local_get(b, 4); w_i64_const(b, JS_UNDEF); w_i64_eq(b); w_i32_and(b); w_local_set(b, 14);
        w_block(b, WT_VOID);
            w_is_op(b, BI_DATE_CTOR); w_local_get(b, 3); w_i32_eqz(b); w_i32_and(b); w_local_get(b, 14); w_i32_or(b);
            w_if(b, WT_VOID);
                w_i32_const(b, 0); w_i64_const(b, 1000000); w_i32_const(b, MEM_CLOCK_OUT); w_call(b, rt.imp_clock_time_get); w_drop(b);
                w_i32_const(b, MEM_CLOCK_OUT); w_i64_load(b, 0); w_i64_const(b, 1000000); w_i64_div_u(b);
                w_f64_convert_i64_u(b); w_local_set(b, 21); w_br(b, 1);
            w_end(b);
            w_is_op(b, BI_DATE_CTOR); w_local_get(b, 3); w_i32_const(b, 1); w_i32_eq(b); w_i32_and(b);
            w_if(b, WT_VOID);
                w_bi_arg(b, 0); w_local_set(b, 15);
                w_is_objlike_local(b, 15);
                w_if(b, WT_VOID);
                    w_local_get(b, 15); w_i32_wrap_i64(b); w_i32_load(b, 0); w_i32_const(b, OK_DATE); w_i32_eq(b);
                    w_if(b, WT_VOID); w_local_get(b, 15); w_i32_wrap_i64(b); w_f64_load(b, 32); w_local_set(b, 21); w_br(b, 3); w_end(b);
                    w_local_get(b, 15); w_i32_const(b, 0); w_call(b, rt.fn_to_prim); w_local_set(b, 15);
                w_end(b);
                w_has_tag_local(b, 15, TAG_STR);
                w_if(b, WT_F64); w_local_get(b, 15); w_call(b, rt.fn_date_parse);
                w_else(b); w_local_get(b, 15); w_call(b, rt.fn_to_num); w_end(b);
                w_local_set(b, 21); w_date_clip(b); w_br(b, 1);
            w_end(b);
            w_f64_const(b, 1.0); w_local_set(b, 26);
            w_date_arguments(b, rt, 0, 7); w_date_legacy_year(b); w_date_join(b);
        w_end(b);
        w_bi_case(b, BI_DATE_UTC); w_local_get(b, 21); w_call(b, rt.fn_box_f64); w_return(b); w_end(b);
        w_local_get(b, 14); w_i32_eqz(b);
        w_if(b, WT_VOID);
            w_local_get(b, 4); w_push_static_str_atom(b, wm, rt, m, ATOM_PROTOTYPE); w_call(b, rt.fn_prop_get); w_local_set(b, 15);
            w_is_objlike_local(b, 15);
            w_if(b, WT_I32); w_local_get(b, 15); w_i32_wrap_i64(b); w_else(b); w_default_prototype(b, rt, 4, rt.g_date_proto); w_end(b);
            w_call(b, rt.fn_new_obj); w_local_tee(b, 19); w_i32_wrap_i64(b); w_local_tee(b, 9);
            w_i32_const(b, OK_DATE); w_i32_store(b, 0);
            w_local_get(b, 9); w_local_get(b, 21); w_f64_store(b, 32);
            w_local_get(b, 19); w_return(b);
        w_end(b);
        w_i32_const(b, BI_DATE_STRING); w_local_set(b, 0);
    w_else(b);
        w_collection_brand(b, wm, rt, m, OK_DATE);
        w_local_get(b, 9); w_f64_load(b, 32); w_local_set(b, 21);
    w_end(b);
}

fn emit_rt_date(wm: WasmModule&, rt: RtPlan&, m: Model&) {
    var b: u8[>..] = [];
    emit_date_parse(wm, rt, m);
    w_bi_case(b, BI_DATE_PARSE);
        w_bi_arg(b, 0); w_local_set(b, 15);
        w_has_tag_local(b, 15, TAG_SYM); w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Cannot parse a Symbol"); w_end(b);
        w_local_get(b, 15); w_call(b, rt.fn_to_str); w_call(b, rt.fn_date_parse); w_call(b, rt.fn_box_f64); w_return(b);
    w_end(b);
    w_date_primitives(b, wm, rt, m);
    w_date_construct(b, wm, rt, m);
    w_bi_case(b, BI_DATE_GET_TIME); w_local_get(b, 21); w_call(b, rt.fn_box_f64); w_return(b); w_end(b);
    w_block(b, WT_VOID);
        w_bi_case(b, BI_DATE_SET_TIME);
            w_bi_arg(b, 0); w_call(b, rt.fn_to_num); w_local_set(b, 21); w_date_clip(b); w_br(b, 1);
        w_end(b);
        w_local_get(b, 21); w_local_get(b, 21); w_f64_ne(b); w_local_tee(b, 12);
        w_if(b, WT_VOID);
            w_is_op(b, BI_DATE_SET_YEAR); w_is_op(b, BI_DATE_SET_LEGACY); w_i32_or(b);
            w_if(b, WT_VOID); w_i32_const(b, 0); w_local_set(b, 12); w_f64_const(b, 0.0); w_local_set(b, 21);
            w_else(b);
                w_bi_case(b, BI_DATE_ISO);
                    w_i32_const(b, 3); w_push_static_str(b, wm, rt, m, "Invalid time value"); w_call(b, rt.fn_throw_err);
                w_end(b);
                w_local_get(b, 0); w_i32_const(b, BI_DATE_STRING); w_i32_ge_u(b);
                w_if(b, WT_VOID); w_push_static_str(b, wm, rt, m, "Invalid Date"); w_return(b); w_end(b);
                w_local_get(b, 0); w_i32_const(b, BI_DATE_SET_YEAR); w_i32_sub(b);
                w_i32_const(b, BI_DATE_SET_MS - BI_DATE_SET_YEAR); w_i32_gt_u(b);
                w_if(b, WT_VOID); w_i64_const(b, CANON_NAN); w_return(b); w_end(b);
            w_end(b);
        w_end(b);
        w_date_split(b);
        w_date_format(b, wm, rt, m);
        for k in 8 {
            w_bi_case(b, BI_DATE_GET_YEAR + k); w_local_get(b, 24 + k); w_call(b, rt.fn_box_f64); w_return(b); w_end(b);
        }
        w_bi_case(b, BI_DATE_GET_LEGACY); w_local_get(b, 24); w_f64_const(b, 1900.0); w_f64_sub(b); w_call(b, rt.fn_box_f64); w_return(b); w_end(b);
        w_bi_case(b, BI_DATE_OFFSET); w_i64_const(b, 0); w_return(b); w_end(b);
        w_bi_case(b, BI_DATE_SET_LEGACY); w_date_arguments(b, rt, 0, 1); w_date_legacy_year(b); w_end(b);
        for k in 7 {
            w_bi_case(b, BI_DATE_SET_YEAR + k);
                w_date_arguments(b, rt, k, if k < 3 { 3 - k } else { 7 - k });
            w_end(b);
        }
        w_local_get(b, 12); w_if(b, WT_VOID); w_i64_const(b, CANON_NAN); w_return(b); w_end(b);
        w_date_join(b);
    w_end(b);
    w_local_get(b, 9); w_local_get(b, 21); w_f64_store(b, 32);
    w_local_get(b, 21); w_call(b, rt.fn_box_f64);
    wm_set_func_body(wm, rt.fn_date, 10, 6, 11, b[..]);
}

// The longest date format fits in MEM_TMP_BUF. No user calls occur
// between the first byte written and the final allocation of the string.
fn w_date_char(b: u8[>..]&, c: i64) {
    w_local_get(b, 5); w_i32_const(b, c); w_i32_store8(b, 0);
    w_local_get(b, 5); w_i32_const(b, 1); w_i32_add(b); w_local_set(b, 5);
}

fn w_date_digits(b: u8[>..]&, field: i64, width: i64) {
    w_local_get(b, field); w_f64_abs(b); w_i32_trunc_sat_f64_u(b);
    if field == 25 { w_i32_const(b, 1); w_i32_add(b); }
    w_local_set(b, 6);
    if width > 0 { w_i32_const(b, width); w_local_set(b, 7); }
    w_local_get(b, 5); w_local_get(b, 7); w_i32_add(b); w_local_set(b, 8);
    w_loop(b, WT_VOID);
        w_local_get(b, 8); w_i32_const(b, 1); w_i32_sub(b); w_local_tee(b, 8);
        w_local_get(b, 6); w_i32_const(b, 10); w_i32_rem_u(b); w_i32_const(b, 48); w_i32_add(b); w_i32_store8(b, 0);
        w_local_get(b, 6); w_i32_const(b, 10); w_i32_div_u(b); w_local_set(b, 6);
        w_local_get(b, 8); w_local_get(b, 5); w_i32_ne(b); w_br_if(b, 0);
    w_end(b);
    w_local_get(b, 5); w_local_get(b, 7); w_i32_add(b); w_local_set(b, 5);
}

fn w_date_text(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&, text: const u8[:], field: i64) {
    w_local_get(b, 5); w_i32_const(b, rt_static_str(wm, rt, m, text) + 8);
    if field > 0 {
        w_local_get(b, field); w_i32_trunc_sat_f64_u(b); w_i32_const(b, 3); w_i32_mul(b); w_i32_add(b);
    }
    let size = if field > 0 { 3 } else { text.len };
    w_i32_const(b, size); w_memory_copy(b);
    w_local_get(b, 5); w_i32_const(b, size); w_i32_add(b); w_local_set(b, 5);
}

fn w_date_year_text(b: u8[>..]&, iso: bool) {
    w_i32_const(b, 4); w_local_set(b, 7);
    w_local_get(b, 24); w_f64_const(b, 0.0); w_f64_lt(b);
    w_if(b, WT_VOID);
        w_date_char(b, 45);
        if iso { w_i32_const(b, 6); w_local_set(b, 7); }
    w_end(b);
    w_local_get(b, 24); w_f64_abs(b); w_f64_const(b, 10000.0); w_f64_ge(b);
    w_if(b, WT_VOID);
        if iso {
            w_local_get(b, 24); w_f64_const(b, 0.0); w_f64_ge(b);
            w_if(b, WT_VOID); w_date_char(b, 43); w_end(b);
            w_i32_const(b, 6); w_local_set(b, 7);
        } else {
            w_local_get(b, 24); w_f64_abs(b); w_f64_const(b, 100000.0); w_f64_ge(b); w_i32_const(b, 5); w_i32_add(b); w_local_set(b, 7);
        }
    w_end(b);
    w_date_digits(b, 24, 0);
}

fn w_date_format(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&) {
    w_local_get(b, 0); w_i32_const(b, BI_DATE_ISO); w_i32_ge_u(b);
    w_if(b, WT_VOID);
        w_i32_const(b, MEM_TMP_BUF); w_local_set(b, 5);
        w_bi_case(b, BI_DATE_ISO);
            w_date_year_text(b, true); w_date_char(b, 45); w_date_digits(b, 25, 2); w_date_char(b, 45);
            w_date_digits(b, 26, 2); w_date_char(b, 84);
        w_else(b);
            w_is_op(b, BI_DATE_TIME_STR); w_is_op(b, BI_DATE_LOCALE_TIME); w_i32_or(b); w_i32_eqz(b);
            w_if(b, WT_VOID);
                w_date_text(b, wm, rt, m, "SunMonTueWedThuFriSat", 31);
                w_bi_case(b, BI_DATE_UTC_STR); w_date_char(b, 44); w_date_char(b, 32); w_date_digits(b, 26, 2); w_end(b);
                w_date_char(b, 32); w_date_text(b, wm, rt, m, "JanFebMarAprMayJunJulAugSepOctNovDec", 25);
                w_is_op(b, BI_DATE_UTC_STR); w_i32_eqz(b);
                w_if(b, WT_VOID); w_date_char(b, 32); w_date_digits(b, 26, 2); w_end(b);
                w_date_char(b, 32); w_date_year_text(b, false);
                w_is_op(b, BI_DATE_DATE_STR); w_is_op(b, BI_DATE_LOCALE_DATE); w_i32_or(b); w_i32_eqz(b);
                w_if(b, WT_VOID); w_date_char(b, 32); w_end(b);
            w_end(b);
        w_end(b);
        w_is_op(b, BI_DATE_DATE_STR); w_is_op(b, BI_DATE_LOCALE_DATE); w_i32_or(b); w_i32_eqz(b);
        w_if(b, WT_VOID);
            w_date_digits(b, 27, 2); w_date_char(b, 58); w_date_digits(b, 28, 2); w_date_char(b, 58); w_date_digits(b, 29, 2);
            w_bi_case(b, BI_DATE_ISO);
                w_date_char(b, 46); w_date_digits(b, 30, 3); w_date_char(b, 90);
            w_else(b);
                w_date_text(b, wm, rt, m, " GMT", 0);
                w_is_op(b, BI_DATE_UTC_STR); w_i32_eqz(b);
                w_if(b, WT_VOID); w_date_text(b, wm, rt, m, "+0000 (Coordinated Universal Time)", 0); w_end(b);
            w_end(b);
        w_end(b);
        w_i32_const(b, MEM_TMP_BUF); w_local_get(b, 5); w_i32_const(b, MEM_TMP_BUF); w_i32_sub(b);
        w_call(b, rt.fn_str_alloc); w_return(b);
    w_end(b);
}

// ASCII date parser. 5 cursor, 6 end. A failed parse always returns NaN.
fn date_reject(b: u8[>..]&) {
    w_if(b, WT_VOID); w_f64_const(b, 0.0 / 0.0); w_return(b); w_end(b);
}

fn date_peek(b: u8[>..]&) {
    w_local_get(b, 5); w_local_get(b, 6); w_i32_lt_u(b);
    w_if(b, WT_I32); w_local_get(b, 5); w_i32_load8_u(b, 0); w_else(b); w_i32_const(b, -1); w_end(b);
}

fn date_advance(b: u8[>..]&, n: i64) {
    w_local_get(b, 5); w_i32_const(b, n); w_i32_add(b); w_local_set(b, 5);
}

fn date_is(b: u8[>..]&, ch: i64) { date_peek(b); w_i32_const(b, ch); w_i32_eq(b); }

fn date_expect(b: u8[>..]&, ch: i64) {
    date_is(b, ch); w_i32_eqz(b); date_reject(b); date_advance(b, 1);
}

// Read a bounded number of digits with no sign. Preserve only the first
// three fractional digits and pad shorter fractions to milliseconds.
fn date_read(b: u8[>..]&, field: i64, min: i64, max: i64, limit: i64) {
    w_i32_const(b, 0); w_local_set(b, 7);
    w_i32_const(b, 0); w_local_set(b, 8);
    w_block(b, WT_VOID); w_loop(b, WT_VOID);
        if max != 0 { w_local_get(b, 8); w_i32_const(b, max); w_i32_ge_u(b); w_br_if(b, 1); }
        date_peek(b); w_i32_const(b, 48); w_i32_sub(b); w_local_tee(b, 9); w_i32_const(b, 9); w_i32_gt_u(b); w_br_if(b, 1);
        if max == 0 { w_local_get(b, 8); w_i32_const(b, 3); w_i32_lt_u(b); w_if(b, WT_VOID); }
        w_local_get(b, 7); w_i32_const(b, 10); w_i32_mul(b); w_local_get(b, 9); w_i32_add(b); w_local_set(b, 7);
        if max == 0 { w_end(b); }
        date_advance(b, 1); w_local_get(b, 8); w_i32_const(b, 1); w_i32_add(b); w_local_set(b, 8); w_br(b, 0);
    w_end(b); w_end(b);
    w_local_get(b, 8); w_i32_const(b, min); w_i32_lt_u(b); date_reject(b);
    if min == 1 && max == 2 {
        w_local_get(b, 13); w_local_get(b, 8); w_i32_const(b, 1); w_i32_eq(b); w_i32_or(b); w_local_set(b, 13);
    }
    if max == 0 {
        for k in 2 {
            w_local_get(b, 8); w_i32_const(b, k + 1); w_i32_le_u(b);
            w_if(b, WT_VOID); w_local_get(b, 7); w_i32_const(b, 10); w_i32_mul(b); w_local_set(b, 7); w_end(b);
        }
    }
    w_local_get(b, 7); w_i32_const(b, limit); w_i32_gt_u(b); date_reject(b);
    if field == 25 || field == 26 { w_local_get(b, 7); w_i32_eqz(b); date_reject(b); }
    w_local_get(b, 7);
    if field == 25 { w_i32_const(b, 1); w_i32_sub(b); }
    w_f64_convert_i32_u(b); w_local_set(b, field);
}

fn date_sign(b: u8[>..]&) {
    date_is(b, 45); w_local_tee(b, 10); date_is(b, 43); w_i32_or(b);
}

fn date_read_year(b: u8[>..]&, iso: bool) {
    date_sign(b); w_if(b, WT_VOID);
        date_advance(b, 1); date_read(b, 24, if iso { 6 } else { 4 }, 6, 999999);
        w_local_get(b, 10); w_if(b, WT_VOID);
            w_local_get(b, 7); w_i32_eqz(b); date_reject(b);
            w_local_get(b, 24); w_f64_neg(b); w_local_set(b, 24);
        w_end(b);
    w_else(b); date_read(b, 24, 4, if iso { 4 } else { 6 }, 999999); w_end(b);
}

fn date_read_time(b: u8[>..]&, width: i64) {
    date_read(b, 27, width, 2, 24); date_expect(b, 58); date_read(b, 28, width, 2, 59);
    date_is(b, 58);
    w_if(b, WT_VOID);
        date_advance(b, 1); date_read(b, 29, width, 2, 59);
        date_is(b, 46); w_if(b, WT_VOID); date_advance(b, 1); date_read(b, 30, 1, 0, 999); w_end(b);
    w_end(b);
    w_local_get(b, 27); w_f64_const(b, 24.0); w_f64_eq(b);
    w_if(b, WT_VOID);
        w_local_get(b, 28); w_local_get(b, 29); w_f64_add(b); w_local_get(b, 30); w_f64_add(b);
        w_f64_const(b, 0.0); w_f64_ne(b); date_reject(b);
    w_end(b);
}

fn date_read_zone(b: u8[>..]&) {
    date_sign(b);
    w_if(b, WT_VOID);
        date_advance(b, 1); date_read(b, 22, 2, 2, 23);
        // The space-separated form also accepts a bare hour offset.
        w_local_get(b, 12); w_local_get(b, 5); w_local_get(b, 6); w_i32_eq(b); w_i32_and(b); w_i32_eqz(b);
        w_if(b, WT_VOID);
            date_is(b, 58); w_if(b, WT_VOID); date_advance(b, 1); w_end(b);
            date_read(b, 23, 2, 2, 59);
        w_end(b);
        w_local_get(b, 28); w_local_get(b, 22); w_f64_const(b, 60.0); w_f64_mul(b);
        w_local_get(b, 23); w_f64_add(b); w_local_get(b, 10);
        w_if(b, WT_F64); w_f64_const(b, 1.0); w_else(b); w_f64_const(b, -1.0); w_end(b);
        w_f64_mul(b); w_f64_add(b); w_local_set(b, 28);
    w_else(b);
        date_is(b, 90); date_is(b, 122); w_i32_or(b);
        w_if(b, WT_VOID); date_advance(b, 1); w_end(b);
    w_end(b);
}

fn date_read_word(b: u8[>..]&, table: i64, size: i64) {
    w_local_get(b, 6); w_local_get(b, 5); w_i32_sub(b); w_i32_const(b, 3); w_i32_lt_u(b); date_reject(b);
    w_i32_const(b, 0); w_local_set(b, 7);
    w_block(b, WT_VOID); w_loop(b, WT_VOID);
        w_local_get(b, 7); w_i32_const(b, size); w_i32_ge_u(b); date_reject(b);
        for i in 3 {
            w_i32_const(b, table + 8); w_local_get(b, 7); w_i32_const(b, 3); w_i32_mul(b); w_i32_add(b); w_i32_load8_u(b, i);
            w_local_get(b, 5); w_i32_load8_u(b, i); w_i32_eq(b);
            if i != 0 { w_i32_and(b); }
        }
        w_br_if(b, 1);
        w_local_get(b, 7); w_i32_const(b, 1); w_i32_add(b); w_local_set(b, 7); w_br(b, 0);
    w_end(b); w_end(b);
    date_advance(b, 3);
}

fn emit_date_parse(wm: WasmModule&, rt: RtPlan&, m: Model&) {
    var b: u8[>..] = [];
    w_local_get(b, 0); w_i32_wrap_i64(b); w_local_tee(b, 5); w_i32_load(b, 0);
    date_advance(b, 8); w_local_get(b, 5); w_i32_add(b); w_local_set(b, 6);
    w_f64_const(b, 1.0); w_local_set(b, 26);
    date_peek(b); w_i32_const(b, 65); w_i32_sub(b); w_i32_const(b, 25); w_i32_le_u(b);
    w_if(b, WT_VOID);
        // Parse the two English forms emitted by toString and toUTCString.
        date_read_word(b, rt_static_str(wm, rt, m, "SunMonTueWedThuFriSat"), 7);
        date_is(b, 44); w_local_tee(b, 11);
        w_if(b, WT_VOID); date_advance(b, 1); date_expect(b, 32); date_read(b, 26, 2, 2, 31); w_end(b);
        date_expect(b, 32);
        date_read_word(b, rt_static_str(wm, rt, m, "JanFebMarAprMayJunJulAugSepOctNovDec"), 12);
        w_local_get(b, 7); w_f64_convert_i32_u(b); w_local_set(b, 25);
        w_local_get(b, 11); w_i32_eqz(b);
        w_if(b, WT_VOID); date_expect(b, 32); date_read(b, 26, 2, 2, 31); w_end(b);
        date_expect(b, 32); date_read_year(b, false);
        date_is(b, 32);
        w_if(b, WT_VOID);
            date_advance(b, 1); date_read_time(b, 2); date_expect(b, 32);
            date_expect(b, 71); date_expect(b, 77); date_expect(b, 84); date_read_zone(b);
            date_is(b, 32); w_if(b, WT_VOID);
                date_advance(b, 1); date_expect(b, 40);
                w_block(b, WT_VOID); w_loop(b, WT_VOID);
                    date_is(b, 41); w_br_if(b, 1);
                    w_local_get(b, 5); w_local_get(b, 6); w_i32_ge_u(b); date_reject(b);
                    date_advance(b, 1); w_br(b, 0);
                w_end(b); w_end(b); date_advance(b, 1);
            w_end(b);
        w_end(b);
    w_else(b);
        date_read_year(b, true);
        date_is(b, 45); w_if(b, WT_VOID);
            date_advance(b, 1); date_read(b, 25, 1, 2, 12);
            date_is(b, 45); w_if(b, WT_VOID); date_advance(b, 1); date_read(b, 26, 1, 2, 31); w_end(b);
        w_end(b);
        // Local 12 distinguishes legacy space-separated timestamps.
        // Local 13 records short components, which ISO T forbids.
        date_is(b, 32); w_local_set(b, 12);
        date_is(b, 84); date_is(b, 116); w_i32_or(b); w_local_get(b, 12); w_i32_or(b);
        w_if(b, WT_VOID);
            date_advance(b, 1); date_read_time(b, 1);
            w_local_get(b, 12); w_i32_eqz(b); w_local_get(b, 13); w_i32_and(b); date_reject(b);
        w_end(b);
        date_read_zone(b);
    w_end(b);
    w_local_get(b, 5); w_local_get(b, 6); w_i32_ne(b); date_reject(b);
    w_date_join(b); w_local_get(b, 21);
    wm_set_func_body(wm, rt.fn_date_parse, 14, 6, 11, b[..]);
}
