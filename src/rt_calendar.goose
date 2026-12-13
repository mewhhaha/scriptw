// Calendar-bearing objects extend the ordinary 48-byte header with a
// calendar identifier at +48. The instant or civil date is always ISO.
// In plain and zoned methods local 37 holds the identifier across calls.
import std;
import model;
import wasm_enc;
import rt_layout;
import rt_core;
import rt_obj;
import rt_collection;
import rt_bigint;

const CAL_ISO: i64 = 0;
const CAL_GREGORY: i64 = 1;
const CAL_BUDDHIST: i64 = 2;
const CAL_ROC: i64 = 3;
const CAL_JAPANESE: i64 = 4;
const CAL_COUNT: i64 = 5;

fn calendar_name(id: i64) -> const u8[:] {
    let names: const u8[:][5] = ["iso8601", "gregory", "buddhist", "roc", "japanese"];
    return names[id];
}

fn cal_is(b: u8[>..]&, id: i64) {
    w_local_get(b, 37); w_f64_const(b, id as f64); w_f64_eq(b);
}

fn cal_read(b: u8[>..]&, ptr: i64) {
    w_local_get(b, ptr); w_i32_load(b, 48); w_f64_convert_i32_u(b); w_local_set(b, 37);
}

fn cal_alloc(b: u8[>..]&, rt: const RtPlan&) {
    w_i32_const(b, 56); w_call(b, rt.fn_alloc); w_local_tee(b, 6);
    w_local_get(b, 9); w_i32_store(b, 4);
    w_local_get(b, 6); w_local_get(b, 37); w_i32_trunc_sat_f64_u(b); w_i32_store(b, 48);
    w_local_get(b, 6); w_i64_extend_i32_u(b); w_i64_const(b, TAG_OBJ); w_i64_or(b);
}

// The input string has already been converted to ASCII lowercase.
fn cal_lookup(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&, value: i64) {
    w_f64_const(b, -1.0); w_local_set(b, 37);
    w_block(b, WT_VOID);
    for id in CAL_COUNT {
        w_local_get(b, value); w_push_static_str(b, wm, rt, m, calendar_name(id)); w_call(b, rt.fn_seq);
        w_if(b, WT_VOID); w_f64_const(b, id as f64); w_local_set(b, 37); w_br(b, 1); w_end(b);
    }
    w_end(b);
}

fn cal_string(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&) {
    w_push_static_str(b, wm, rt, m, calendar_name(CAL_ISO));
    for k in CAL_COUNT - 1 {
        w_push_static_str(b, wm, rt, m, calendar_name(k + 1));
        cal_is(b, k + 1); w_i32_eqz(b); w_select(b);
    }
}

fn cal_suffix(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&) {
    w_if(b, WT_I64); w_push_static_str(b, wm, rt, m, "[!u-ca=");
    w_else(b); w_push_static_str(b, wm, rt, m, "[u-ca="); w_end(b);
    cal_string(b, wm, rt, m); w_call(b, rt.fn_str_concat);
    w_push_static_str(b, wm, rt, m, "]"); w_call(b, rt.fn_str_concat);
}

fn cal_year(b: u8[>..]&, to_iso: bool) {
    w_local_get(b, 24);
    w_f64_const(b, 543.0); w_f64_const(b, -1911.0); w_f64_const(b, 0.0);
    cal_is(b, CAL_ROC); w_select(b); cal_is(b, CAL_BUDDHIST); w_select(b);
    if to_iso { w_f64_sub(b); } else { w_f64_add(b); }
}

fn cal_era(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&, label: const u8[:], before: bool, base: i64) {
    w_bi_case(b, BI_ZONE_ERA); w_push_static_str(b, wm, rt, m, label); w_return(b); w_end(b);
    if before { w_f64_const(b, 1.0); }
    cal_year(b, false);
    if base != 0 { w_f64_const(b, base as f64); w_f64_sub(b); }
    if before { w_f64_sub(b); }
    w_call(b, rt.fn_box_f64); w_return(b);
}

fn cal_japanese_name(index: i64) -> const u8[:] {
    let eras: const u8[:][5] = ["reiwa", "heisei", "showa", "taisho", "meiji"];
    return eras[index];
}

fn cal_japanese_base(index: i64) -> i64 {
    let bases: i64[5] = [2018, 1988, 1925, 1911, 1867];
    return bases[index];
}

// Civil fields 24..26 hold ISO year, zero-based month, day.
fn cal_fields(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&) {
    w_bi_case(b, BI_ZONE_CALENDARID); cal_string(b, wm, rt, m); w_return(b); w_end(b);
    w_bi_case(b, BI_ZONE_YEAR); cal_year(b, false); w_call(b, rt.fn_box_f64); w_return(b); w_end(b);
    w_is_op(b, BI_ZONE_ERA); w_is_op(b, BI_ZONE_ERAYEAR); w_i32_or(b);
    w_if(b, WT_VOID);
        cal_is(b, CAL_ISO); w_if(b, WT_VOID); w_i64_const(b, JS_UNDEF); w_return(b); w_end(b);
        cal_is(b, CAL_BUDDHIST); w_if(b, WT_VOID); cal_era(b, wm, rt, m, "be", false, 0); w_end(b);
        cal_is(b, CAL_ROC); w_if(b, WT_VOID);
            cal_year(b, false); w_f64_const(b, 0.0); w_f64_le(b);
            w_if(b, WT_VOID); cal_era(b, wm, rt, m, "broc", true, 0); w_end(b);
            cal_era(b, wm, rt, m, "roc", false, 0);
        w_end(b);
        cal_is(b, CAL_JAPANESE); w_if(b, WT_VOID);
            // Japan's Gregorian dates begin in Meiji 6. Earlier
            // proleptic dates use CE and BCE.
            let starts: i64[5] = [20190501, 19890108, 19261225, 19120730, 18730101];
            w_local_get(b, 24); w_f64_const(b, 10000.0); w_f64_mul(b);
            w_local_get(b, 25); w_f64_const(b, 1.0); w_f64_add(b); w_f64_const(b, 100.0); w_f64_mul(b);
            w_f64_add(b); w_local_get(b, 26); w_f64_add(b); w_local_set(b, 22);
            for k in 5 {
                w_local_get(b, 22); w_f64_const(b, starts[k] as f64); w_f64_ge(b);
                w_if(b, WT_VOID); cal_era(b, wm, rt, m, cal_japanese_name(k), false, cal_japanese_base(k)); w_end(b);
            }
        w_end(b);
        w_local_get(b, 24); w_f64_const(b, 0.0); w_f64_le(b);
        w_if(b, WT_VOID); cal_era(b, wm, rt, m, "bce", true, 0); w_end(b);
        cal_era(b, wm, rt, m, "ce", false, 0);
    w_end(b);
}
