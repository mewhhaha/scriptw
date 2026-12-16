// Temporal.Instant stores an exact BigInt timestamp. Keep milliseconds
// and the nonnegative sub-millisecond remainder for calendar conversion.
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

fn w_ns_scale(b: u8[>..]&, rt: const RtPlan&, amount: i64) {
    w_i64_const(b, amount); w_call(b, rt.fn_bigint_from_i64); w_i32_wrap_i64(b);
}

fn w_instant_check(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&) {
    w_if(b, WT_VOID); big_error(b, wm, rt, m, 3, "Instant outside the supported time range"); w_end(b);
}

fn w_ms_to_ns(b: u8[>..]&, rt: const RtPlan&) {
    w_i64_trunc_sat_f64_s(b); w_call(b, rt.fn_bigint_from_i64); w_i32_wrap_i64(b);
    w_ns_scale(b, rt, 1000000); w_call(b, rt.fn_big_mul); w_big_tag(b);
}

// The bound exceeds i64. Compare magnitudes as integers before converting
// the quotient to binary64, where every valid millisecond fits exactly.
fn w_timestamp_new(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&, zoned: bool) {
    w_big_ptr(b, 15); w_local_set(b, 5);
    w_local_get(b, 5); w_local_set(b, 6); big_abs(b, rt, 6);
    w_local_get(b, 6); w_ns_scale(b, rt, 8640000000000000); w_ns_scale(b, rt, 1000000);
    w_call(b, rt.fn_big_mul); w_call(b, rt.fn_big_cmp); w_i32_const(b, 0); w_i32_gt_s(b); w_instant_check(b, wm, rt, m);
    w_global_get(b, if zoned { rt.g_zoned_proto } else { rt.g_instant_proto }); w_local_set(b, 9);
    w_bi_case(b, if zoned { BI_ZONE_CTOR } else { BI_INSTANT_CTOR });
        w_constructor_proto(b, wm, rt, m, 4, 16, if zoned { rt.g_zoned_proto } else { rt.g_instant_proto }); w_local_set(b, 9);
    w_end(b);
    if zoned { cal_alloc(b, rt); }
    else { w_local_get(b, 9); w_call(b, rt.fn_new_obj); }
    w_local_tee(b, 19); w_i32_wrap_i64(b); w_local_set(b, 9);
    w_local_get(b, 9); w_i32_const(b, if zoned { OK_ZONED } else { OK_INSTANT }); w_i32_store(b, 0);
    if zoned { w_local_get(b, 9); w_local_get(b, 14); w_i32_store(b, 28); }
    w_local_get(b, 9); w_local_get(b, 15); w_i64_store(b, 32);
    w_ns_scale(b, rt, 1000000); w_local_set(b, 6);
    w_local_get(b, 5); w_local_get(b, 6); w_i32_const(b, 0); w_call(b, rt.fn_big_divmod);
    w_call(b, rt.fn_big_double); w_local_set(b, 21);
    w_local_get(b, 5); w_local_get(b, 6); w_i32_const(b, 1); w_call(b, rt.fn_big_divmod);
    w_call(b, rt.fn_big_double); w_i32_trunc_sat_f64_s(b); w_local_tee(b, 7); w_i32_const(b, 0); w_i32_lt_s(b);
    w_if(b, WT_VOID);
        w_local_get(b, 21); w_f64_const(b, 1.0); w_f64_sub(b); w_local_set(b, 21);
        w_local_get(b, 7); w_i32_const(b, 1000000); w_i32_add(b); w_local_set(b, 7);
    w_end(b);
    w_local_get(b, 9); w_local_get(b, 7); w_i32_store(b, 24);
    w_local_get(b, 9); w_local_get(b, 21); w_f64_store(b, 40);
    w_local_get(b, 19); w_return(b);
}

fn emit_instant_methods(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&) {
    w_local_get(b, 0); w_i32_const(b, BI_INSTANT_JSON); w_i32_sub(b); w_i32_const(b, BI_INSTANT_ROUND - BI_INSTANT_JSON); w_i32_le_u(b);
    w_if(b, WT_VOID);
        for i in 5 { w_local_get(b, i); }
        w_call(b, rt.fn_instant_format); w_return(b);
    w_end(b);
    w_local_get(b, 0); w_i32_const(b, BI_INSTANT_DATE); w_i32_sub(b); w_i32_const(b, BI_INSTANT_EQUALS - BI_INSTANT_DATE); w_i32_le_u(b);
    w_if(b, WT_VOID);
        w_local_get(b, 0); w_i32_const(b, BI_INSTANT_FROM); w_i32_ge_u(b);
        w_if(b, WT_VOID);
            w_bi_case(b, BI_INSTANT_EQUALS);
                w_collection_brand(b, wm, rt, m, OK_INSTANT);
                w_local_get(b, 9); w_i64_load(b, 32); w_local_set(b, 20);
                w_bi_arg(b, 0); w_local_set(b, 15);
            w_else(b);
                w_bi_arg(b, 0); w_local_set(b, 15); w_to_instant_ns(b, wm, rt, m);
                w_bi_case(b, BI_INSTANT_FROM); w_timestamp_new(b, wm, rt, m, false); w_end(b);
                w_local_get(b, 15); w_local_set(b, 20); w_bi_arg(b, 1); w_local_set(b, 15);
            w_end(b);
            w_to_instant_ns(b, wm, rt, m);
            w_big_ptr(b, 20); w_big_ptr(b, 15); w_call(b, rt.fn_big_cmp); w_local_set(b, 5);
            w_bi_case(b, BI_INSTANT_EQUALS);
                w_local_get(b, 5); w_if(b, WT_I64); w_i64_const(b, JS_FALSE); w_else(b); w_i64_const(b, JS_TRUE); w_end(b); w_return(b);
            w_end(b);
            w_local_get(b, 5); w_i32_const(b, 0); w_i32_gt_s(b); w_local_get(b, 5); w_i32_const(b, 0); w_i32_lt_s(b);
            w_i32_sub(b); w_f64_convert_i32_s(b); w_call(b, rt.fn_box_f64); w_return(b);
        w_end(b);
        w_bi_case(b, BI_INSTANT_VALUE); w_type_error(b, wm, rt, m, "Cannot coerce a Temporal.Instant"); w_end(b);
        w_is_op(b, BI_INSTANT_MS); w_is_op(b, BI_INSTANT_NS); w_i32_or(b);
        w_if(b, WT_VOID);
            w_collection_brand(b, wm, rt, m, OK_INSTANT);
            w_bi_case(b, BI_INSTANT_MS); w_local_get(b, 9); w_f64_load(b, 40); w_call(b, rt.fn_box_f64); w_return(b); w_end(b);
            w_local_get(b, 9); w_i64_load(b, 32); w_return(b);
        w_end(b);
        w_is_op(b, BI_INSTANT_DATE); w_is_op(b, BI_INSTANT_FROM_MS); w_i32_or(b);
        w_if(b, WT_VOID);
            w_is_op(b, BI_INSTANT_DATE);
            w_if(b, WT_F64); w_collection_brand(b, wm, rt, m, OK_DATE); w_local_get(b, 9); w_f64_load(b, 32);
            w_else(b); w_bi_arg(b, 0); w_call(b, rt.fn_to_num); w_end(b); w_local_set(b, 21);
            w_local_get(b, 21); w_f64_abs(b); w_f64_const(b, 8640000000000000.0); w_f64_gt(b);
            w_local_get(b, 21); w_f64_trunc(b); w_local_get(b, 21); w_f64_ne(b); w_i32_or(b); w_instant_check(b, wm, rt, m);
            w_local_get(b, 21); w_ms_to_ns(b, rt); w_local_set(b, 15);
        w_else(b);
            w_is_op(b, BI_INSTANT_CTOR); w_local_get(b, 4); w_i64_const(b, JS_UNDEF); w_i64_eq(b); w_i32_and(b);
            w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Temporal.Instant requires new"); w_end(b);
            w_bi_arg(b, 0); w_i32_const(b, 0); w_call(b, rt.fn_big_convert); w_local_set(b, 15);
        w_end(b);
        w_timestamp_new(b, wm, rt, m, false);
    w_end(b);
}

// ToTemporalInstant accepts an Instant directly and otherwise calls
// ToPrimitive with a string hint. Local 15 holds the input and result.
fn w_to_instant_ns(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&) {
    w_block(b, WT_VOID);
        w_is_objlike_local(b, 15);
        w_if(b, WT_VOID);
            w_local_get(b, 15); w_i32_wrap_i64(b); w_i32_load(b, 0); w_local_tee(b, 5); w_i32_const(b, OK_INSTANT); w_i32_eq(b);
            w_local_get(b, 5); w_i32_const(b, OK_ZONED); w_i32_eq(b); w_i32_or(b);
            w_if(b, WT_VOID); w_local_get(b, 15); w_i32_wrap_i64(b); w_i64_load(b, 32); w_local_set(b, 15); w_br(b, 2); w_end(b);
            w_local_get(b, 15); w_i32_const(b, 2); w_call(b, rt.fn_to_prim); w_local_set(b, 15);
        w_end(b);
        w_has_tag_local(b, 15, TAG_STR); w_i32_eqz(b);
        w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Expected an instant string"); w_end(b);
        w_local_get(b, 15); w_i32_const(b, MEM_TMP_BUF); w_call(b, rt.fn_instant_parse); w_local_set(b, 21);
        w_local_get(b, 21); w_local_get(b, 21); w_f64_ne(b); w_instant_check(b, wm, rt, m);
        w_i32_const(b, MEM_TMP_BUF); w_i32_load(b, 0); w_local_set(b, 7);
        w_local_get(b, 21); w_ms_to_ns(b, rt); w_i32_wrap_i64(b);
        w_local_get(b, 7); w_i64_extend_i32_u(b); w_call(b, rt.fn_bigint_from_i64); w_i32_wrap_i64(b);
        w_call(b, rt.fn_big_add); w_big_tag(b); w_local_set(b, 15);
    w_end(b);
}

fn instant_digit(b: u8[>..]&) {
    date_peek(b); w_i32_const(b, 48); w_i32_sub(b); w_i32_const(b, 10); w_i32_lt_u(b);
}

// Parse either a wall clock or a signed offset, retaining nine decimal
// places. Delimiters must be present throughout or absent throughout.
fn instant_time(b: u8[>..]&, offset: bool) {
    let first = if offset { 32 } else { 27 };
    date_read(b, first, 2, 2, 23);
    date_is(b, 58); w_local_tee(b, 11); instant_digit(b); w_i32_or(b);
    w_if(b, WT_VOID);
        w_local_get(b, 11); w_if(b, WT_VOID); date_advance(b, 1); w_end(b);
        date_read(b, first + 1, 2, 2, 59);
        date_is(b, 58); instant_digit(b); w_i32_or(b);
        w_if(b, WT_VOID);
            w_local_get(b, 11); w_if(b, WT_VOID); date_expect(b, 58); w_end(b);
            date_read(b, first + 2, 2, 2, if offset { 59 } else { 60 });
            if !offset {
                w_local_get(b, 29); w_f64_const(b, 59.0); w_f64_min(b); w_local_set(b, 29);
            }
            date_is(b, 46); date_is(b, 44); w_i32_or(b);
            w_if(b, WT_VOID);
                date_advance(b, 1); date_read(b, first + 3, 1, 9, 999999999);
                w_block(b, WT_VOID); w_loop(b, WT_VOID);
                    w_local_get(b, 8); w_i32_const(b, 9); w_i32_ge_u(b); w_br_if(b, 1);
                    w_local_get(b, first + 3); w_f64_const(b, 10.0); w_f64_mul(b); w_local_set(b, first + 3);
                    big_step(b, 8, 1); w_br(b, 0);
                w_end(b); w_end(b);
            w_end(b);
        w_end(b);
    w_end(b);
}

fn w_invalid_day(b: u8[>..]&) {
    w_local_get(b, 24); w_i32_trunc_sat_f64_s(b); w_local_set(b, 7);
    w_local_get(b, 25); w_i32_trunc_sat_f64_u(b); w_local_set(b, 8);
    w_local_get(b, 26); w_i32_trunc_sat_f64_u(b);
    w_local_get(b, 8); w_i32_const(b, 1); w_i32_eq(b);
    w_if(b, WT_I32);
        w_i32_const(b, 28);
        w_local_get(b, 7); w_i32_const(b, 4); w_i32_rem_s(b); w_i32_eqz(b);
        w_local_get(b, 7); w_i32_const(b, 100); w_i32_rem_s(b); w_i32_const(b, 0); w_i32_ne(b);
        w_local_get(b, 7); w_i32_const(b, 400); w_i32_rem_s(b); w_i32_eqz(b); w_i32_or(b); w_i32_and(b); w_i32_add(b);
    w_else(b);
        w_i32_const(b, 30); w_i32_const(b, 2773); w_local_get(b, 8); w_i32_shr_u(b); w_i32_const(b, 1); w_i32_and(b); w_i32_add(b);
    w_end(b);
    w_i32_gt_u(b);
}

fn instant_letter(b: u8[>..]&, lower: bool) {
    date_peek(b);
    if !lower { w_i32_const(b, 32); w_i32_or(b); }
    w_i32_const(b, 97); w_i32_sub(b); w_i32_const(b, 26); w_i32_lt_u(b);
}

// A time zone annotation must precede all key-value annotations.
// Keep calendar presence and criticality in locals 13 and 14.
fn instant_annotations(b: u8[>..]&, plain: bool, zoned: bool) {
    if plain || zoned { w_local_get(b, 1); w_i32_const(b, CAL_ISO); w_i32_store(b, 20); }
    w_block(b, WT_VOID); w_loop(b, WT_VOID);
        date_is(b, 91); w_i32_eqz(b); w_br_if(b, 1); date_advance(b, 1);
        date_is(b, 33); w_local_tee(b, 10); w_if(b, WT_VOID); date_advance(b, 1); w_end(b);
        w_local_get(b, 5); w_local_set(b, 7);
        w_block(b, WT_VOID); w_loop(b, WT_VOID);
            date_is(b, 61); date_is(b, 93); w_i32_or(b); w_br_if(b, 1);
            instant_letter(b, false); instant_digit(b); w_i32_or(b);
            for k in 6 {
                let c = if k == 0 { 45 } else if k == 1 { 95 } else if k == 2 { 43 } else if k == 3 { 47 } else if k == 4 { 58 } else { 46 };
                date_is(b, c); w_i32_or(b);
            }
            w_i32_eqz(b); date_reject(b); date_advance(b, 1); w_br(b, 0);
        w_end(b); w_end(b);
        w_local_get(b, 7); w_local_get(b, 5); w_i32_eq(b); date_reject(b);
        date_is(b, 61);
        w_if(b, WT_VOID);
            w_local_get(b, 5); w_local_set(b, 8);
            w_local_get(b, 7); w_local_set(b, 5);
            instant_letter(b, true); date_is(b, 95); w_i32_or(b); w_i32_eqz(b); date_reject(b);
            w_loop(b, WT_VOID);
                instant_letter(b, true); date_is(b, 95); w_i32_or(b); instant_digit(b); w_i32_or(b); date_is(b, 45); w_i32_or(b);
                w_i32_eqz(b); date_reject(b); date_advance(b, 1);
                w_local_get(b, 5); w_local_get(b, 8); w_i32_lt_u(b); w_br_if(b, 0);
            w_end(b);
            w_local_get(b, 8); w_local_get(b, 7); w_i32_sub(b); w_i32_const(b, 4); w_i32_eq(b);
            w_if(b, WT_I32); w_local_get(b, 7); w_i32_load(b, 0); w_i32_const(b, 0x61632d75); w_i32_eq(b);
            w_else(b); w_i32_const(b, 0); w_end(b);
            w_if(b, WT_VOID);
                w_local_get(b, 13); w_local_get(b, 10); w_local_get(b, 14); w_i32_or(b); w_i32_and(b); date_reject(b);
                // Only the first noncritical calendar determines the date.
                // Instants and plain times ignore the calendar annotation.
                if plain || zoned {
                    w_local_get(b, 13); w_i32_eqz(b);
                    if plain {
                        w_local_get(b, 1); w_i32_load(b, 4); w_i32_const(b, OK_PLAIN_TIME); w_i32_ne(b); w_i32_and(b);
                    }
                    w_if(b, WT_VOID);
                        w_block(b, WT_VOID);
                        for index in CAL_COUNT + 2 {
                            let id = calendar_input_id(index);
                            let name = calendar_input_name(index);
                            w_block(b, WT_VOID);
                                w_local_get(b, 6); w_local_get(b, 5); w_i32_sub(b); w_i32_const(b, name.len + 2); w_i32_lt_u(b); w_br_if(b, 0);
                                for j in name.len {
                                    w_local_get(b, 5); w_i32_load8_u(b, j + 1);
                                    if name[j] >= 'a' { w_i32_const(b, 32); w_i32_or(b); }
                                    w_i32_const(b, name[j] as i64); w_i32_ne(b); w_br_if(b, 0);
                                }
                                w_local_get(b, 5); w_i32_load8_u(b, name.len + 1); w_i32_const(b, 93); w_i32_ne(b); w_br_if(b, 0);
                                w_local_get(b, 1); w_i32_const(b, id); w_i32_store(b, 20); w_br(b, 1);
                            w_end(b);
                        }
                        w_i32_const(b, 1); date_reject(b); w_end(b);
                    w_end(b);
                }
                w_i32_const(b, 1); w_local_set(b, 13); w_local_get(b, 10); w_local_set(b, 14);
            w_else(b); w_local_get(b, 10); date_reject(b); w_end(b);
            w_loop(b, WT_VOID);
                date_advance(b, 1); instant_letter(b, false); instant_digit(b); w_i32_or(b); w_i32_eqz(b); date_reject(b);
                w_block(b, WT_VOID); w_loop(b, WT_VOID);
                    instant_letter(b, false); instant_digit(b); w_i32_or(b); w_i32_eqz(b); w_br_if(b, 1);
                    date_advance(b, 1); w_br(b, 0);
                w_end(b); w_end(b);
                date_is(b, 45); w_br_if(b, 0);
            w_end(b);
        w_else(b);
            w_local_get(b, 12); date_reject(b);
            w_local_get(b, 7); w_i32_load8_u(b, 0); w_local_tee(b, 8); w_i32_const(b, 43); w_i32_eq(b);
            w_local_get(b, 8); w_i32_const(b, 45); w_i32_eq(b); w_i32_or(b);
            w_if(b, WT_VOID);
                w_local_get(b, 7); w_local_set(b, 5); date_advance(b, 1);
                date_read(b, 22, 2, 2, 23);
                date_is(b, 93); w_i32_eqz(b);
                w_if(b, WT_VOID);
                    date_is(b, 58); w_if(b, WT_VOID); date_advance(b, 1); w_end(b);
                    date_read(b, 23, 2, 2, 59);
                w_end(b);
            w_else(b);
                // Each slash-separated IANA component starts with a
                // letter, dot or underscore. Digits and signs can follow.
                w_local_get(b, 7); w_local_set(b, 5);
                w_loop(b, WT_VOID);
                    instant_letter(b, false); date_is(b, 46); w_i32_or(b); date_is(b, 95); w_i32_or(b);
                    w_i32_eqz(b); date_reject(b);
                    w_block(b, WT_VOID); w_loop(b, WT_VOID);
                        date_advance(b, 1);
                        date_is(b, 93); date_is(b, 47); w_i32_or(b); w_br_if(b, 1);
                        date_is(b, 58); date_reject(b); w_br(b, 0);
                    w_end(b); w_end(b);
                    date_is(b, 47); w_if(b, WT_VOID); date_advance(b, 1); w_br(b, 1); w_end(b);
                w_end(b);
            w_end(b);
        w_end(b);
        w_i32_const(b, 1); w_local_set(b, 12);
        date_expect(b, 93); w_br(b, 0);
    w_end(b); w_end(b);
}

fn instant_date(b: u8[>..]&) {
    date_read_year(b, true);
    date_is(b, 45); w_local_tee(b, 11); w_if(b, WT_VOID); date_advance(b, 1); w_end(b);
    date_read(b, 25, 2, 2, 12);
    w_local_get(b, 11); w_if(b, WT_VOID); date_expect(b, 45); w_end(b);
    date_read(b, 26, 2, 2, 31); w_invalid_day(b); date_reject(b);
}

fn emit_instant_parse(wm: WasmModule&, rt: const RtPlan&, zoned: bool) {
    var b: u8[>..] = [];
    // Return milliseconds and write the remaining nanoseconds to argument 1.
    w_local_get(b, 0); w_i32_wrap_i64(b); w_local_tee(b, 5); w_i32_load(b, 0);
    date_advance(b, 8); w_local_get(b, 5); w_i32_add(b); w_local_set(b, 6);
    instant_date(b);
    date_is(b, 84); date_is(b, 116); w_i32_or(b); date_is(b, 32); w_i32_or(b);
    w_if(b, WT_VOID); date_advance(b, 1); instant_time(b, false);
    w_else(b);
        if zoned { date_is(b, 91); w_i32_eqz(b); date_reject(b); w_local_get(b, 1); w_i32_const(b, 4); w_i32_store(b, 24); }
        else { w_f64_const(b, 0.0 / 0.0); w_return(b); }
    w_end(b);
    date_sign(b);
    w_if(b, WT_VOID);
        if zoned { w_local_get(b, 5); w_f64_convert_i32_u(b); w_local_set(b, 38); }
        date_advance(b, 1); instant_time(b, true);
        if zoned {
            // An offset containing seconds must match exactly, even :00.
            w_local_get(b, 5); w_f64_convert_i32_u(b); w_local_get(b, 38); w_f64_sub(b); w_local_set(b, 38);
            // Matching a candidate offset (reject or prefer) requires
            // computing the epoch day of the unadjusted wall time first.
            // Use and ignore can apply their chosen offset directly.
            w_local_get(b, 1); w_i32_load(b, 16); w_i32_const(b, 1); w_i32_sub(b); w_i32_const(b, 1); w_i32_gt_u(b);
            w_if(b, WT_VOID);
                w_local_get(b, 24); w_f64_const(b, -271821.0); w_f64_eq(b);
                w_local_get(b, 25); w_f64_const(b, 3.0); w_f64_eq(b); w_i32_and(b);
                w_local_get(b, 26); w_f64_const(b, 19.0); w_f64_eq(b); w_i32_and(b); date_reject(b);
            w_end(b);
            // Non-use policies start with wall time. Keep a supplied
            // candidate in seconds for the reject/prefer round trip.
            w_local_get(b, 1); w_i32_load(b, 16); w_i32_const(b, 1); w_i32_ne(b);
            w_if(b, WT_VOID);
                w_local_get(b, 32); w_f64_const(b, 3600.0); w_f64_mul(b);
                w_local_get(b, 33); w_f64_const(b, 60.0); w_f64_mul(b); w_f64_add(b);
                w_local_get(b, 34); w_f64_add(b); w_local_get(b, 35); w_f64_const(b, 1000000000.0); w_f64_div(b); w_f64_add(b);
                w_local_get(b, 10); w_if(b, WT_F64); w_f64_const(b, -1.0); w_else(b); w_f64_const(b, 1.0); w_end(b);
                w_f64_mul(b); w_local_set(b, 37);
                w_f64_const(b, 1.0); w_f64_const(b, 2.0); w_local_get(b, 1); w_i32_load(b, 16);
                w_i32_const(b, 2); w_i32_eq(b); w_select(b); w_local_set(b, 36);
            w_else(b);
        }
        for k in 4 {
            w_local_get(b, 27 + k); w_local_get(b, 32 + k); w_local_get(b, 10);
            w_if(b, WT_F64); w_f64_const(b, 1.0); w_else(b); w_f64_const(b, -1.0); w_end(b);
            w_f64_mul(b); w_f64_add(b); w_local_set(b, 27 + k);
        }
        if zoned { w_end(b); }
    w_else(b);
        date_is(b, 90); date_is(b, 122); w_i32_or(b);
        w_if(b, WT_VOID); date_advance(b, 1);
        w_else(b);
            if zoned {
                w_f64_const(b, 1.0); w_local_set(b, 36);
            } else { w_f64_const(b, 0.0 / 0.0); w_return(b); }
        w_end(b);
    w_end(b);
    if zoned { date_is(b, 91); w_i32_eqz(b); date_reject(b); }
    instant_annotations(b, false, zoned);
    w_local_get(b, 5); w_local_get(b, 6); w_i32_ne(b); date_reject(b);
    w_local_get(b, 30); w_f64_const(b, 1000000.0); w_f64_div(b); w_f64_floor(b); w_local_set(b, 23);
    w_local_get(b, 1); w_local_get(b, 30); w_local_get(b, 23); w_f64_const(b, 1000000.0); w_f64_mul(b); w_f64_sub(b);
    w_i32_trunc_sat_f64_u(b); w_i32_store(b, 0);
    w_local_get(b, 23); w_local_set(b, 30); w_civil_join(b);
    if zoned {
        w_local_get(b, 36); w_f64_const(b, 0.0); w_f64_ne(b);
        w_if(b, WT_VOID);
            w_local_get(b, 1); w_i32_load(b, 8); w_local_set(b, 5);
            w_local_get(b, 36); w_f64_const(b, 2.0); w_f64_eq(b);
            w_if(b, WT_VOID);
                // Try offsets in chronological order. A backwards shift
                // of less than one minute can make both candidates match.
                for side in 2 {
                    w_local_get(b, 5); w_local_get(b, 21);
                    w_f64_const(b, if side == 0 { -86400000.0 } else { 86400000.0 }); w_f64_add(b);
                    w_i32_const(b, 0); w_call(b, rt.fn_zone_query); w_local_tee(b, 22); w_local_get(b, 37); w_f64_eq(b);
                    // ISO strings may carry the nearest whole minute to an LMT offset.
                    w_local_get(b, 22); w_f64_abs(b); w_f64_const(b, 30.0); w_f64_add(b); w_f64_const(b, 60.0);
                    w_f64_div(b); w_f64_floor(b); w_f64_const(b, 60.0); w_f64_mul(b);
                    w_local_get(b, 22); w_f64_const(b, 0.0); w_f64_lt(b);
                    w_if(b, WT_F64); w_f64_const(b, -1.0); w_else(b); w_f64_const(b, 1.0); w_end(b);
                    w_f64_mul(b); w_local_get(b, 37); w_f64_eq(b);
                    w_local_get(b, 38); w_f64_const(b, 6.0); w_f64_le(b); w_i32_and(b); w_i32_or(b);
                    w_local_get(b, 5); w_local_get(b, 21); w_local_get(b, 22); w_f64_const(b, 1000.0); w_f64_mul(b);
                    w_f64_sub(b); w_local_tee(b, 23); w_i32_const(b, 0); w_call(b, rt.fn_zone_query);
                    w_local_get(b, 22); w_f64_eq(b); w_i32_and(b);
                    w_if(b, WT_VOID); w_local_get(b, 23); w_local_set(b, 21); w_br(b, 2); w_end(b);
                }
                w_local_get(b, 1); w_i32_load(b, 16); w_i32_eqz(b); date_reject(b);
            w_end(b);
            w_local_get(b, 5); w_local_get(b, 21); w_local_get(b, 1); w_i32_load(b, 24); w_call(b, rt.fn_zone_wall); w_local_set(b, 21);
        w_end(b);
    }
    w_date_clip(b);
    w_local_get(b, 21); w_f64_const(b, 8640000000000000.0); w_f64_eq(b);
    w_local_get(b, 1); w_i32_load(b, 0); w_i32_eqz(b); w_i32_eqz(b); w_i32_and(b); date_reject(b);
    w_local_get(b, 21);
    wm_set_func_body(wm, if zoned { rt.fn_zoned_parse } else { rt.fn_instant_parse }, 13, 6, 18, b[..]);
}

// Parse a time zone, optionally supplied as a date-time string.
// Return its zone code, or NaN for an invalid identifier.
fn emit_zone_offset(wm: WasmModule&, rt: RtPlan&, m: Model&) {
    var b: u8[>..] = [];
    w_local_get(b, 0); w_i32_wrap_i64(b); w_local_tee(b, 5); w_i32_load(b, 0);
    date_advance(b, 8); w_local_get(b, 5); w_i32_add(b); w_local_set(b, 6);
    w_local_get(b, 6); w_local_get(b, 5); w_i32_sub(b); w_i32_const(b, 7); w_i32_gt_u(b);
    instant_digit(b); date_sign(b); w_i32_or(b); w_i32_and(b);
    w_if(b, WT_VOID);
        date_read_year(b, true); date_is(b, 45); w_local_tee(b, 11); w_if(b, WT_VOID); date_advance(b, 1); w_end(b);
        date_read(b, 25, 2, 2, 12);
        w_local_get(b, 11); w_if(b, WT_VOID); date_expect(b, 45); w_end(b);
        date_read(b, 26, 2, 2, 31); w_invalid_day(b); date_reject(b);
        date_is(b, 84); date_is(b, 116); w_i32_or(b); date_is(b, 32); w_i32_or(b);
        w_if(b, WT_VOID); date_advance(b, 1); instant_time(b, false); w_end(b);
        w_local_get(b, 5); w_local_set(b, 12);
        date_sign(b);
        w_if(b, WT_VOID); date_advance(b, 1); instant_time(b, true);
        w_else(b);
            date_is(b, 90); date_is(b, 122); w_i32_or(b);
            w_if(b, WT_VOID); date_advance(b, 1); w_end(b);
        w_end(b);
        date_is(b, 91);
        w_if(b, WT_VOID);
            date_advance(b, 1); date_is(b, 33); w_if(b, WT_VOID); date_advance(b, 1); w_end(b);
            w_i32_const(b, 1); w_local_set(b, 13);
        w_else(b); w_local_get(b, 12); w_local_set(b, 5); w_end(b);
    w_end(b);
    // ZonedDateTime requires an annotation. A bare zone identifier
    // remains valid in a timeZone option.
    w_i32_const(b, MEM_TMP_BUF); w_local_get(b, 13); w_i32_store(b, 4);
    date_sign(b);
    w_if(b, WT_VOID);
        date_advance(b, 1); date_read(b, 22, 2, 2, 23);
        date_is(b, 58); instant_digit(b); w_i32_or(b);
        w_if(b, WT_VOID);
            date_is(b, 58); w_if(b, WT_VOID); date_advance(b, 1); w_end(b);
            date_read(b, 23, 2, 2, 59);
        w_end(b);
        w_local_get(b, 22); w_f64_const(b, 60.0); w_f64_mul(b); w_local_get(b, 23); w_f64_add(b); w_local_set(b, 21);
        w_local_get(b, 10); w_if(b, WT_VOID); w_local_get(b, 21); w_f64_neg(b); w_local_set(b, 21); w_end(b);
    w_else(b);
        w_local_get(b, 12); w_i32_eqz(b); w_i32_eqz(b); w_local_get(b, 13); w_i32_eqz(b); w_i32_and(b);
        date_is(b, 90); date_is(b, 122); w_i32_or(b); w_i32_and(b);
        w_if(b, WT_VOID); date_advance(b, 1); w_f64_const(b, 1440.0); w_local_set(b, 21);
        w_else(b);
            w_local_get(b, 5); w_local_set(b, 7);
            w_block(b, WT_VOID); w_loop(b, WT_VOID);
                w_local_get(b, 5); w_local_get(b, 6); w_i32_ge_u(b); w_br_if(b, 1);
                date_is(b, 93); w_br_if(b, 1); date_advance(b, 1); w_br(b, 0);
            w_end(b); w_end(b);
            w_local_get(b, 7); w_local_get(b, 5); w_call(b, rt.fn_zone_lookup); w_local_tee(b, 7); w_i32_eqz(b); date_reject(b);
            w_local_get(b, 7); w_f64_convert_i32_u(b); w_local_set(b, 21);
        w_end(b);
    w_end(b);
    w_local_get(b, 13); w_if(b, WT_VOID);
        date_expect(b, 93);
        w_i32_const(b, 0); w_local_set(b, 13);
        instant_annotations(b, false, false);
    w_end(b);
    w_local_get(b, 5); w_local_get(b, 6); w_i32_ne(b); date_reject(b);
    w_local_get(b, 21);
    wm_set_func_body(wm, rt.fn_zone_offset, 14, 6, 15, b[..]);

    // Offset syntax allows seconds and fractions even when a zone
    // identifier cannot contain them. The exact count fits in 47 bits.
    b.clear();
    w_local_get(b, 0); w_i32_wrap_i64(b); w_local_tee(b, 5); w_i32_load(b, 0);
    date_advance(b, 8); w_local_get(b, 5); w_i32_add(b); w_local_set(b, 6);
    date_sign(b); w_i32_eqz(b); date_reject(b); date_advance(b, 1); instant_time(b, true);
    w_local_get(b, 5); w_local_get(b, 6); w_i32_ne(b); date_reject(b);
    w_local_get(b, 32); w_f64_const(b, 60.0); w_f64_mul(b); w_local_get(b, 33); w_f64_add(b);
    w_f64_const(b, 60.0); w_f64_mul(b); w_local_get(b, 34); w_f64_add(b);
    w_f64_const(b, 1000000000.0); w_f64_mul(b); w_local_get(b, 35); w_f64_add(b);
    w_f64_const(b, -1.0); w_f64_const(b, 1.0); w_local_get(b, 10); w_select(b); w_f64_mul(b);
    wm_set_func_body(wm, rt.fn_offset_ns, 14, 6, 15, b[..]);
}

fn instant_option(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&, key: const u8[:]) {
    w_local_get(b, 16); w_push_static_str(b, wm, rt, m, key); w_call(b, rt.fn_prop_get);
    w_local_tee(b, 15); w_i64_const(b, JS_UNDEF); w_i64_ne(b);
}

fn instant_str(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&) {
    w_has_tag_local(b, 15, TAG_SYM); w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Invalid Temporal option"); w_end(b);
    w_local_get(b, 15); w_call(b, rt.fn_to_str); w_local_set(b, 15);
}

fn instant_is(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&, value: const u8[:]) {
    w_local_get(b, 15); w_push_static_str(b, wm, rt, m, value); w_call(b, rt.fn_seq);
}

fn instant_mode(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&, name: const u8[:], code: i64) {
    instant_is(b, wm, rt, m, name);
    w_if(b, WT_VOID); w_i32_const(b, code); w_local_set(b, 12); w_br(b, 1); w_end(b);
}

fn instant_unit(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&, name: const u8[:], digits: i64, size: f64) {
    var plural: u8[>..] = [];
    plural.append(name); plural.push(115);
    instant_is(b, wm, rt, m, name); instant_is(b, wm, rt, m, plural[..]); w_i32_or(b);
    w_if(b, WT_VOID);
        w_f64_const(b, size); w_local_set(b, 33);
        w_i32_const(b, digits); w_local_set(b, 10); w_br(b, 1);
    w_end(b);
}

fn instant_fraction_option(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&, scratch: i64) {
    instant_option(b, wm, rt, m, "fractionalSecondDigits");
    w_if(b, WT_VOID);
        w_is_num_local(b, 15);
        w_if(b, WT_VOID);
            w_local_get(b, 15); w_f64_reinterpret_i64(b); w_local_tee(b, scratch); w_f64_const(b, 0.0); w_f64_ge(b);
            w_local_get(b, scratch); w_f64_const(b, 10.0); w_f64_lt(b); w_i32_and(b); w_i32_eqz(b);
            w_if(b, WT_VOID); big_error(b, wm, rt, m, 3, "Invalid fractional precision"); w_end(b);
            w_local_get(b, scratch); w_i32_trunc_sat_f64_u(b); w_local_tee(b, 10); w_local_set(b, 5);
            w_block(b, WT_VOID); w_loop(b, WT_VOID);
                w_local_get(b, 5); w_i32_const(b, 9); w_i32_ge_u(b); w_br_if(b, 1);
                w_local_get(b, 33); w_f64_const(b, 10.0); w_f64_mul(b); w_local_set(b, 33);
                big_step(b, 5, 1); w_br(b, 0);
            w_end(b); w_end(b);
        w_else(b);
            instant_str(b, wm, rt, m); instant_is(b, wm, rt, m, "auto"); w_i32_eqz(b);
            w_if(b, WT_VOID); big_error(b, wm, rt, m, 3, "Invalid fractional precision"); w_end(b);
        w_end(b);
    w_end(b);
}

// Calendar and zone annotations each have a normal, hidden and
// critical representation. Read their options around the clock fields
// in the order specified by ZonedDateTime.prototype.toString.
fn w_zoned_display(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&, option: const u8[:], loc: i64) {
    instant_option(b, wm, rt, m, option);
    w_if(b, WT_VOID);
        instant_str(b, wm, rt, m);
        w_block(b, WT_VOID);
            instant_is(b, wm, rt, m, "auto"); w_br_if(b, 0);
            instant_is(b, wm, rt, m, "never");
            w_if(b, WT_VOID);
                if loc == 13 { w_i32_const(b, 2); w_local_set(b, 13); }
                if loc == 18 { w_i64_const(b, 0); w_local_set(b, 18); }
                if loc == 19 { w_i64_const(b, 1); w_local_set(b, 19); }
                w_br(b, 1);
            w_end(b);
            if loc == 18 {
                instant_is(b, wm, rt, m, "always");
                w_if(b, WT_VOID); w_i64_const(b, 1); w_local_set(b, loc); w_br(b, 1); w_end(b);
            }
            if loc != 13 {
                instant_is(b, wm, rt, m, "critical");
                w_if(b, WT_VOID); w_i64_const(b, 2); w_local_set(b, loc); w_br(b, 1); w_end(b);
            }
            big_error(b, wm, rt, m, 3, "Invalid Temporal display option");
        w_end(b);
    w_end(b);
}

// Read options in observable order. 10 precision (-1 auto, -2 minute),
// 12 rounding direction, 13 explicit zone, 14 offset minutes, 32 increment,
// 33 nanoseconds per unit. Defer unit validation until after the zone lookup.
fn instant_options(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&, string_op: i64) {
    let plain = string_op == BI_PLAIN_STRING;
    let zoned = string_op == BI_ZONE_STRING;
    let round_op = if plain { BI_PLAIN_ROUND } else { BI_INSTANT_ROUND };
    w_i32_const(b, -1); w_local_set(b, 10);
    w_f64_const(b, 1.0); w_local_set(b, 32);
    w_f64_const(b, 1.0); w_local_set(b, 33);
    w_block(b, WT_VOID);
        w_is_op(b, BI_INSTANT_JSON); w_is_op(b, BI_INSTANT_LOCALE); w_i32_or(b); w_br_if(b, 0);
        w_bi_arg(b, 0); w_local_set(b, 16);
        w_is_op(b, string_op); w_local_get(b, 16); w_i64_const(b, JS_UNDEF); w_i64_eq(b); w_i32_and(b); w_br_if(b, 0);
        w_block(b, WT_VOID);
            w_bi_case(b, round_op);
                w_i32_const(b, 2); w_local_set(b, 12);
                w_has_tag_local(b, 16, TAG_STR);
                w_if(b, WT_VOID); w_local_get(b, 16); w_local_set(b, 17); w_br(b, 2); w_end(b);
            w_end(b);
            w_is_objlike_local(b, 16); w_i32_eqz(b);
            w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Expected Temporal options object"); w_end(b);
            w_bi_case(b, round_op);
                instant_option(b, wm, rt, m, "roundingIncrement");
                w_if(b, WT_VOID);
                    w_local_get(b, 15); w_call(b, rt.fn_to_num); w_f64_trunc(b); w_local_tee(b, 32);
                    w_f64_const(b, 1.0); w_f64_ge(b); w_local_get(b, 32); w_f64_const(b, 1000000000.0); w_f64_le(b); w_i32_and(b); w_i32_eqz(b);
                    w_if(b, WT_VOID); big_error(b, wm, rt, m, 3, "Invalid rounding increment"); w_end(b);
                w_end(b);
            w_else(b);
                if zoned { w_zoned_display(b, wm, rt, m, "calendarName", 18); }
                instant_fraction_option(b, wm, rt, m, 23);
                if zoned { w_zoned_display(b, wm, rt, m, "offset", 13); }
            w_end(b);
            instant_option(b, wm, rt, m, "roundingMode");
            w_if(b, WT_VOID);
                instant_str(b, wm, rt, m);
                w_block(b, WT_VOID);
                    instant_mode(b, wm, rt, m, "floor", 0); instant_mode(b, wm, rt, m, "trunc", 0);
                    instant_mode(b, wm, rt, m, "ceil", 1); instant_mode(b, wm, rt, m, "expand", 1);
                    instant_mode(b, wm, rt, m, "halfExpand", 2); instant_mode(b, wm, rt, m, "halfCeil", 2);
                    instant_mode(b, wm, rt, m, "halfTrunc", 3); instant_mode(b, wm, rt, m, "halfFloor", 3);
                    instant_mode(b, wm, rt, m, "halfEven", 4);
                    big_error(b, wm, rt, m, 3, "Unknown rounding mode");
                w_end(b);
            w_end(b);
            instant_option(b, wm, rt, m, "smallestUnit"); w_if(b, WT_VOID); instant_str(b, wm, rt, m); w_end(b);
            w_local_get(b, 15); w_local_set(b, 17);
            if zoned { w_zoned_display(b, wm, rt, m, "timeZoneName", 19); }
            if !plain && !zoned {
                w_bi_case(b, BI_INSTANT_STRING);
                    instant_option(b, wm, rt, m, "timeZone");
                    w_if(b, WT_VOID);
                        w_has_tag_local(b, 15, TAG_STR); w_i32_eqz(b);
                        w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Expected time zone string"); w_end(b);
                        w_local_get(b, 15); w_call(b, rt.fn_zone_offset); w_local_tee(b, 22); w_local_get(b, 22); w_f64_ne(b);
                        w_if(b, WT_VOID); big_error(b, wm, rt, m, 3, "Invalid or unavailable time zone"); w_end(b);
                        w_i32_const(b, 1); w_local_set(b, 13);
                        w_local_get(b, 22); w_i32_trunc_sat_f64_s(b); w_local_set(b, 14);
                    w_end(b);
                w_end(b);
            }
        w_end(b);
        w_local_get(b, 17); w_i64_const(b, JS_UNDEF); w_i64_eq(b);
        w_if(b, WT_VOID);
            w_bi_case(b, round_op); big_error(b, wm, rt, m, 3, "Missing smallestUnit"); w_end(b);
            w_br(b, 1);
        w_end(b);
        w_local_get(b, 17); w_local_set(b, 15);
        w_block(b, WT_VOID);
            instant_unit(b, wm, rt, m, "nanosecond", 9, 1.0);
            instant_unit(b, wm, rt, m, "microsecond", 6, 1000.0);
            instant_unit(b, wm, rt, m, "millisecond", 3, 1000000.0);
            instant_unit(b, wm, rt, m, "second", 0, 1000000000.0);
            instant_unit(b, wm, rt, m, "minute", -2, 60000000000.0);
            w_is_op(b, string_op);
            w_if(b, WT_VOID); big_error(b, wm, rt, m, 3, "Invalid time precision"); w_end(b);
            instant_unit(b, wm, rt, m, "hour", -3, 3600000000000.0);
            if plain {
                w_local_get(b, 20); w_i64_const(b, OK_PLAIN_DATETIME); w_i64_eq(b);
                w_if(b, WT_VOID);
                    instant_is(b, wm, rt, m, "day"); instant_is(b, wm, rt, m, "days"); w_i32_or(b);
                    w_if(b, WT_VOID); w_i32_const(b, -4); w_local_set(b, 10); w_f64_const(b, 86400000000000.0); w_local_set(b, 33); w_br(b, 2); w_end(b);
                w_end(b);
            }
            big_error(b, wm, rt, m, 3, "Invalid time unit");
        w_end(b);
    w_end(b);
}

// Round a nonnegative offset within a UTC day. Each integer intermediate
// is at most 2 * 86400e9, so no fractional nanosecond is lost to binary64.
fn instant_round(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&, plain: bool) {
    if plain {
        // Plain time increments must divide the next larger unit and
        // cannot equal it. Rounding to a day allows exactly one day.
        w_local_get(b, 10); w_i32_const(b, -4); w_i32_eq(b);
        w_if(b, WT_VOID);
            w_local_get(b, 32); w_f64_const(b, 1.0); w_f64_ne(b); w_instant_check(b, wm, rt, m);
        w_else(b);
            w_local_get(b, 10); w_i32_const(b, -3); w_i32_eq(b);
            w_if(b, WT_I32); w_i32_const(b, 24);
            w_else(b);
                w_i32_const(b, 60); w_i32_const(b, 1000); w_local_get(b, 10); w_i32_const(b, 0); w_i32_le_s(b); w_select(b);
            w_end(b); w_local_set(b, 6);
            w_local_get(b, 32); w_i32_trunc_sat_f64_u(b); w_local_tee(b, 5); w_local_get(b, 6); w_i32_ge_u(b);
            w_local_get(b, 6); w_local_get(b, 5); w_i32_rem_u(b); w_i32_or(b); w_instant_check(b, wm, rt, m);
        w_end(b);
    }
    w_local_get(b, 32); w_local_get(b, 33); w_f64_mul(b); w_local_set(b, 33);
    w_f64_const(b, 86400000000000.0); w_local_get(b, 33); w_f64_div(b); w_local_tee(b, 32);
    w_f64_trunc(b); w_local_get(b, 32); w_f64_ne(b);
    w_if(b, WT_VOID); big_error(b, wm, rt, m, 3, "Rounding increment must divide one day"); w_end(b);
    w_local_get(b, 9); w_f64_load(b, 40); w_local_tee(b, 21); w_f64_const(b, 86400000.0); w_f64_div(b); w_f64_floor(b); w_local_set(b, 22);
    w_local_get(b, 21); w_local_get(b, 22); w_f64_const(b, 86400000.0); w_f64_mul(b); w_f64_sub(b); w_f64_const(b, 1000000.0); w_f64_mul(b);
    w_local_get(b, 9); w_i32_load(b, 24); w_f64_convert_i32_u(b); w_f64_add(b); w_local_set(b, 34);
    w_local_get(b, 34); w_local_get(b, 33); w_f64_div(b); w_f64_floor(b); w_local_set(b, 35);
    w_local_get(b, 34); w_local_get(b, 35); w_local_get(b, 33); w_f64_mul(b); w_f64_sub(b); w_local_set(b, 36);
    w_local_get(b, 12); w_i32_const(b, 1); w_i32_eq(b);
    w_if(b, WT_I32); w_local_get(b, 36); w_f64_const(b, 0.0); w_f64_ne(b);
    w_else(b);
        w_local_get(b, 12); w_i32_const(b, 2); w_i32_ge_u(b);
        w_local_get(b, 36); w_f64_const(b, 2.0); w_f64_mul(b); w_local_tee(b, 36); w_local_get(b, 33); w_f64_gt(b);
        w_local_get(b, 36); w_local_get(b, 33); w_f64_eq(b);
        w_local_get(b, 12); w_i32_const(b, 2); w_i32_eq(b);
        w_local_get(b, 12); w_i32_const(b, 4); w_i32_eq(b);
        w_local_get(b, 35); w_i64_trunc_sat_f64_s(b); w_i32_wrap_i64(b);
        if !plain {
            w_local_get(b, 22); w_i32_trunc_sat_f64_s(b); w_local_get(b, 32); w_i64_trunc_sat_f64_s(b); w_i32_wrap_i64(b); w_i32_mul(b);
            w_i32_add(b);
        }
        w_i32_const(b, 1); w_i32_and(b);
        w_i32_and(b); w_i32_or(b); w_i32_and(b); w_i32_or(b); w_i32_and(b);
    w_end(b);
    w_if(b, WT_VOID); w_local_get(b, 35); w_f64_const(b, 1.0); w_f64_add(b); w_local_set(b, 35); w_end(b);
    w_local_get(b, 35); w_local_get(b, 33); w_f64_mul(b); w_local_tee(b, 34);
    w_f64_const(b, 1000000.0); w_f64_div(b); w_f64_floor(b); w_local_set(b, 23);
    w_local_get(b, 22); w_f64_const(b, 86400000.0); w_f64_mul(b); w_local_get(b, 23); w_f64_add(b); w_local_set(b, 21);
    w_local_get(b, 34); w_local_get(b, 23); w_f64_const(b, 1000000.0); w_f64_mul(b); w_f64_sub(b); w_local_set(b, 34);
}

// Offset getters retain historical seconds. ISO strings round to minutes.
fn instant_offset_text(b: u8[>..]&, exact: bool) {
    if !exact {
        w_local_get(b, 14); w_i32_const(b, -30); w_i32_const(b, 30);
        w_local_get(b, 14); w_i32_const(b, 0); w_i32_lt_s(b); w_select(b); w_i32_add(b);
        w_i32_const(b, 60); w_i32_div_s(b); w_i32_const(b, 60); w_i32_mul(b); w_local_set(b, 14);
    }
    w_local_get(b, 14); w_i32_const(b, 0); w_i32_lt_s(b);
    w_if(b, WT_VOID); w_date_char(b, 45); w_else(b); w_date_char(b, 43); w_end(b);
    w_local_get(b, 14); w_i32_const(b, 3600); w_i32_div_s(b); w_f64_convert_i32_s(b); w_local_set(b, 27);
    w_local_get(b, 14); w_i32_const(b, 60); w_i32_div_s(b); w_i32_const(b, 60); w_i32_rem_s(b); w_f64_convert_i32_s(b); w_local_set(b, 28);
    w_date_digits(b, 27, 2); w_date_char(b, 58); w_date_digits(b, 28, 2);
    if exact {
        w_local_get(b, 14); w_i32_const(b, 60); w_i32_rem_s(b); w_local_tee(b, 6);
        w_if(b, WT_VOID); w_local_get(b, 6); w_f64_convert_i32_s(b); w_local_set(b, 29);
            w_date_char(b, 58); w_date_digits(b, 29, 2);
        w_end(b);
    }
}

fn instant_clock_text(b: u8[>..]&) {
    w_date_digits(b, 27, 2); w_date_char(b, 58); w_date_digits(b, 28, 2);
    w_local_get(b, 10); w_i32_const(b, -2); w_i32_ne(b);
    w_if(b, WT_VOID);
        w_date_char(b, 58); w_date_digits(b, 29, 2);
        w_local_get(b, 10); w_if(b, WT_VOID);
            w_local_get(b, 30); w_f64_const(b, 1000000.0); w_f64_mul(b); w_local_get(b, 34); w_f64_add(b); w_local_set(b, 30);
            w_date_char(b, 46); w_date_digits(b, 30, 9);
            w_local_get(b, 10); w_i32_const(b, -1); w_i32_eq(b);
            w_if(b, WT_VOID);
                w_block(b, WT_VOID); w_loop(b, WT_VOID);
                    w_local_get(b, 5); w_i32_const(b, 1); w_i32_sub(b); w_i32_load8_u(b, 0); w_local_tee(b, 6);
                    w_i32_const(b, 46); w_i32_eq(b);
                    w_if(b, WT_VOID); big_step(b, 5, -1); w_br(b, 2); w_end(b);
                    w_local_get(b, 6); w_i32_const(b, 48); w_i32_ne(b); w_br_if(b, 1);
                    big_step(b, 5, -1); w_br(b, 0);
                w_end(b); w_end(b);
            w_else(b);
                w_local_get(b, 5); w_i32_const(b, 9); w_i32_sub(b); w_local_get(b, 10); w_i32_add(b); w_local_set(b, 5);
            w_end(b);
        w_end(b);
    w_end(b);
}

fn instant_text(b: u8[>..]&, rt: const RtPlan&) {
    w_local_get(b, 21); w_local_get(b, 14); w_f64_convert_i32_s(b); w_f64_const(b, 1000.0); w_f64_mul(b); w_f64_add(b); w_local_set(b, 21);
    w_date_split(b);
    w_i32_const(b, MEM_TMP_BUF); w_local_set(b, 5);
    w_date_year_text(b, true); w_date_char(b, 45); w_date_digits(b, 25, 2); w_date_char(b, 45);
    w_date_digits(b, 26, 2); w_date_char(b, 84);
    instant_clock_text(b);
    w_local_get(b, 13);
    w_if(b, WT_VOID);
        w_local_get(b, 13); w_i32_const(b, 1); w_i32_eq(b);
        w_if(b, WT_VOID); instant_offset_text(b, false); w_end(b);
    w_else(b); w_date_char(b, 90); w_end(b);
    w_i32_const(b, MEM_TMP_BUF); w_local_get(b, 5); w_i32_const(b, MEM_TMP_BUF); w_i32_sub(b);
    w_call(b, rt.fn_str_alloc);
}

fn emit_instant_format(wm: WasmModule&, rt: RtPlan&, m: Model&) {
    emit_zone_offset(wm, rt, m);
    var b: u8[>..] = [];
    w_collection_brand(b, wm, rt, m, OK_INSTANT);
    instant_options(b, wm, rt, m, BI_INSTANT_STRING);
    instant_round(b, wm, rt, m, false);
    w_bi_case(b, BI_INSTANT_ROUND);
        w_local_get(b, 21); w_ms_to_ns(b, rt); w_i32_wrap_i64(b);
        w_local_get(b, 34); w_i64_trunc_sat_f64_s(b); w_call(b, rt.fn_bigint_from_i64); w_i32_wrap_i64(b);
        w_call(b, rt.fn_big_add); w_big_tag(b); w_local_set(b, 15);
        w_timestamp_new(b, wm, rt, m, false);
    w_end(b);
    w_local_get(b, 14); w_local_get(b, 21); w_i32_const(b, 0); w_call(b, rt.fn_zone_query); w_i32_trunc_sat_f64_s(b); w_local_set(b, 14);
    instant_text(b, rt);
    wm_set_func_body(wm, rt.fn_instant_format, 10, 6, 16, b[..]);
}
