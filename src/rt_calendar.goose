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
import rt_date;
import calendar_data;

const CAL_ISO: i64 = 0;
const CAL_GREGORY: i64 = 1;
const CAL_BUDDHIST: i64 = 2;
const CAL_ROC: i64 = 3;
const CAL_JAPANESE: i64 = 4;
const CAL_COPTIC: i64 = 5;
const CAL_ETHIOPIC: i64 = 6;
const CAL_ETHIOAA: i64 = 7;
const CAL_CIVIL: i64 = 8;
const CAL_TBLA: i64 = 9;
const CAL_INDIAN: i64 = 10;
const CAL_PERSIAN: i64 = 11;
const CAL_UMALQURA: i64 = 12;
const CAL_HEBREW: i64 = 13;
const CAL_CHINESE: i64 = 14;
const CAL_DANGI: i64 = 15;
const CAL_COUNT: i64 = 16;

fn calendar_name(id: i64) -> const u8[:] {
    let names: const u8[:][CAL_COUNT] = ["iso8601", "gregory", "buddhist", "roc", "japanese",
        "coptic", "ethiopic", "ethioaa", "islamic-civil", "islamic-tbla", "indian", "persian", "islamic-umalqura", "hebrew", "chinese", "dangi"];
    return names[id];
}

// Calendar aliases are accepted in both identifiers and annotations,
// but are never emitted by calendarId or string conversion.
fn calendar_input_name(index: i64) -> const u8[:] {
    if index == CAL_COUNT { return "islamicc"; }
    if index == CAL_COUNT + 1 { return "ethiopic-amete-alem"; }
    return calendar_name(index);
}

fn calendar_input_id(index: i64) -> i64 {
    if index == CAL_COUNT { return CAL_CIVIL; }
    if index == CAL_COUNT + 1 { return CAL_ETHIOAA; }
    return index;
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
    for index in CAL_COUNT + 2 {
        let id = calendar_input_id(index);
        w_local_get(b, value); w_push_static_str(b, wm, rt, m, calendar_input_name(index)); w_call(b, rt.fn_seq);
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

fn cal_japanese_start(k: i64) -> i64 {
    let starts: i64[5] = [20190501, 19890108, 19261225, 19120730, 18730101];
    return starts[k];
}

fn cal_japanese_date(b: u8[>..]&) {
    w_local_get(b, 24); w_f64_const(b, 10000.0); w_f64_mul(b);
    w_local_get(b, 25); w_f64_const(b, 1.0); w_f64_add(b); w_f64_const(b, 100.0); w_f64_mul(b);
    w_f64_add(b); w_local_get(b, 26); w_f64_add(b); w_local_set(b, 22);
}

fn cal_japanese_base(index: i64) -> i64 {
    let bases: i64[5] = [2018, 1988, 1925, 1911, 1867];
    return bases[index];
}

// The Gregorian family shares an ISO year with an era-dependent offset.
fn cal_fields(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&) {
    w_bi_case(b, BI_ZONE_CALENDARID); cal_string(b, wm, rt, m); w_return(b); w_end(b);
    w_bi_case(b, BI_ZONE_YEAR); cal_year(b, false); w_call(b, rt.fn_box_f64); w_return(b); w_end(b);
    w_is_op(b, BI_ZONE_ERA); w_is_op(b, BI_ZONE_ERAYEAR); w_i32_or(b);
    w_if(b, WT_VOID);
        cal_is(b, CAL_ISO); w_if(b, WT_VOID); w_i64_const(b, JS_UNDEF); w_return(b); w_end(b);
        cal_is(b, CAL_CHINESE); cal_is(b, CAL_DANGI); w_i32_or(b);
        w_if(b, WT_VOID); w_i64_const(b, JS_UNDEF); w_return(b); w_end(b);
        cal_is(b, CAL_COPTIC); cal_is(b, CAL_HEBREW); w_i32_or(b); w_if(b, WT_VOID); cal_era(b, wm, rt, m, "am", false, 0); w_end(b);
        cal_is(b, CAL_ETHIOAA); w_if(b, WT_VOID); cal_era(b, wm, rt, m, "aa", false, 0); w_end(b);
        cal_is(b, CAL_ETHIOPIC); w_if(b, WT_VOID);
            w_local_get(b, 24); w_f64_const(b, 0.0); w_f64_le(b);
            w_if(b, WT_VOID); cal_era(b, wm, rt, m, "aa", false, -5500); w_end(b);
            cal_era(b, wm, rt, m, "am", false, 0);
        w_end(b);
        cal_is(b, CAL_CIVIL); cal_is(b, CAL_TBLA); w_i32_or(b); cal_is(b, CAL_UMALQURA); w_i32_or(b); w_if(b, WT_VOID);
            w_local_get(b, 24); w_f64_const(b, 0.0); w_f64_le(b);
            w_if(b, WT_VOID); cal_era(b, wm, rt, m, "bh", true, 0); w_end(b);
            cal_era(b, wm, rt, m, "ah", false, 0);
        w_end(b);
        cal_is(b, CAL_INDIAN); w_if(b, WT_VOID); cal_era(b, wm, rt, m, "shaka", false, 0); w_end(b);
        cal_is(b, CAL_PERSIAN); w_if(b, WT_VOID); cal_era(b, wm, rt, m, "ap", false, 0); w_end(b);
        cal_is(b, CAL_BUDDHIST); w_if(b, WT_VOID); cal_era(b, wm, rt, m, "be", false, 0); w_end(b);
        cal_is(b, CAL_ROC); w_if(b, WT_VOID);
            cal_year(b, false); w_f64_const(b, 0.0); w_f64_le(b);
            w_if(b, WT_VOID); cal_era(b, wm, rt, m, "broc", true, 0); w_end(b);
            cal_era(b, wm, rt, m, "roc", false, 0);
        w_end(b);
        cal_is(b, CAL_JAPANESE); w_if(b, WT_VOID);
            // Japan's Gregorian dates begin in Meiji 6. Earlier
            // proleptic dates use CE and BCE.
            cal_japanese_date(b);
            for k in 5 {
                w_local_get(b, 22); w_f64_const(b, cal_japanese_start(k) as f64); w_f64_ge(b);
                w_if(b, WT_VOID); cal_era(b, wm, rt, m, cal_japanese_name(k), false, cal_japanese_base(k)); w_end(b);
            }
        w_end(b);
        w_local_get(b, 24); w_f64_const(b, 0.0); w_f64_le(b);
        w_if(b, WT_VOID); cal_era(b, wm, rt, m, "bce", true, 0); w_end(b);
        cal_era(b, wm, rt, m, "ce", false, 0);
    w_end(b);
}

// Month boundaries are integer epoch days. Floor division also handles
// years before each calendar's epoch. The zero-based month may equal
// the number of months in the year when computing the last month's length.
fn cal_floor_div(b: u8[>..]&, divisor: i64) {
    w_f64_convert_i32_s(b); w_f64_const(b, divisor as f64); w_f64_div(b); w_f64_floor(b); w_i32_trunc_sat_f64_s(b);
}

fn cal_thirteen(b: u8[>..]&, id: i64) {
    w_local_get(b, id); w_f64_const(b, CAL_COPTIC as f64); w_f64_sub(b); w_i32_trunc_sat_f64_s(b);
    w_i32_const(b, 3); w_i32_lt_u(b);
}

fn cal_lunar(b: u8[>..]&, id: i64) {
    w_local_get(b, id); w_f64_const(b, CAL_HEBREW as f64); w_f64_ge(b);
}

fn cal_leap_ordinal(b: u8[>..]&) {
    w_i32_const(b, 13); w_i32_shr_u(b); w_i32_const(b, 15); w_i32_and(b);
}

fn cal_info(b: u8[>..]&, rt: const RtPlan&, id: i64) {
    w_local_get(b, id); w_i32_trunc_sat_f64_u(b); w_local_get(b, 24); w_i32_trunc_sat_f64_s(b); w_call(b, rt.fn_cal_info);
}

fn cal_fixed_months(b: u8[>..]&, id: i64) {
    w_f64_const(b, 13.0); w_f64_const(b, 12.0); cal_thirteen(b, id); w_select(b);
}

fn cal_months(b: u8[>..]&, rt: const RtPlan&, id: i64) {
    w_f64_const(b, 13.0); w_f64_const(b, 12.0);
    cal_lunar(b, id);
    w_if(b, WT_I32); cal_info(b, rt, id); cal_leap_ordinal(b);
    w_else(b); cal_thirteen(b, id); w_end(b); w_select(b);
}

fn cal_arithmetic(b: u8[>..]&, id: i64) {
    w_local_get(b, id); w_f64_const(b, CAL_COPTIC as f64); w_f64_ge(b);
}

// Year 1, month 1 in the Unix day scale, plus completed years.
fn cal_epoch(b: u8[>..]&, epoch: i64, year_length: i64) {
    w_i32_const(b, epoch - year_length);
    w_local_get(b, 1); w_i32_const(b, year_length); w_i32_mul(b); w_i32_add(b);
}

fn cal_table_start(b: u8[>..]&, rt: const RtPlan&, base: i64, first: i64) {
    // At +4 bit n records a 30-day month, with 29 days otherwise.
    w_lazy_table(b, rt, rt.calendar_table, base - first * 8); w_local_get(b, 1); w_i32_const(b, 3); w_i32_shl(b); w_i32_add(b); w_local_tee(b, 3);
    w_i32_load(b, 0); w_local_get(b, 2); w_i32_const(b, 29); w_i32_mul(b); w_i32_add(b);
    w_local_get(b, 3); w_i32_load(b, 4);
    w_i32_const(b, 1); w_local_get(b, 2); w_i32_shl(b); w_i32_const(b, 1); w_i32_sub(b); w_i32_and(b);
    w_i32_popcnt(b); w_i32_add(b); w_return(b);
}

// Count lunar months before Tishri, including seven insertions per
// nineteen-year cycle. Floor division is essential for earlier years.
fn hebrew_months(b: u8[>..]&) {
    w_i32_const(b, 235); w_i32_mul(b); w_i32_const(b, 234); w_i32_sub(b); cal_floor_div(b, 19);
}

fn emit_hebrew(wm: WasmModule&, rt: const RtPlan&) {
    var b: u8[>..] = [];
    // A lunar month is 29 days plus 13753 parts out of 25920.
    w_local_get(b, 0); hebrew_months(b); w_local_tee(b, 1);
    w_f64_convert_i32_s(b); w_f64_const(b, 13753.0); w_f64_mul(b);
    w_f64_const(b, 12084.0); w_f64_add(b); w_f64_const(b, 25920.0); w_f64_div(b); w_f64_floor(b);
    w_i32_trunc_sat_f64_s(b); w_local_get(b, 1); w_i32_const(b, 29); w_i32_mul(b); w_i32_add(b); w_local_tee(b, 1);
    // Postpone when the new year would fall on a forbidden weekday.
    w_local_get(b, 1); w_i32_const(b, 154000001); w_i32_add(b); w_i32_const(b, 3); w_i32_mul(b);
    w_i32_const(b, 7); w_i32_rem_u(b); w_i32_const(b, 3); w_i32_lt_u(b); w_i32_add(b);
    wm_set_func_body(wm, rt.fn_hebrew_elapsed, 1, 0, 0, b[..]);

    b.clear();
    w_local_get(b, 0); w_call(b, rt.fn_hebrew_elapsed); w_local_tee(b, 1);
    w_i32_const(b, 2092590); w_i32_sub(b);
    // The second postponement prevents 356- and 382-day years.
    w_local_get(b, 0); w_i32_const(b, 1); w_i32_add(b); w_call(b, rt.fn_hebrew_elapsed);
    w_local_get(b, 1); w_i32_sub(b); w_i32_const(b, 356); w_i32_eq(b);
    w_if(b, WT_I32); w_i32_const(b, 2);
    w_else(b);
        w_local_get(b, 1); w_local_get(b, 0); w_i32_const(b, 1); w_i32_sub(b); w_call(b, rt.fn_hebrew_elapsed);
        w_i32_sub(b); w_i32_const(b, 382); w_i32_eq(b);
    w_end(b); w_i32_add(b);
    wm_set_func_body(wm, rt.fn_hebrew_start, 1, 0, 0, b[..]);
}

// Outside the astronomical tables use the mean solar terms and lunar
// months of ICU4X's pingqi model (Unicode-3.0, THIRD-PARTY-NOTICES.md).
// Inputs are calendar, related ISO year and month (-1 for month metadata).
// Shift by full Gregorian cycles so all day divisions round toward the
// preceding midnight even at the lower end of the Temporal range.
fn emit_pingqi(wm: WasmModule&, rt: const RtPlan&) {
    let day: i64 = 86400000;
    let year: i64 = 31556952000;
    let month: i64 = 2551442876;
    let shift: i64 = 1004 * 146097;
    var b: u8[>..] = [];
    // Observatory offset before and after the table interval.
    w_local_get(b, 1); w_i32_const(b, 1900); w_i32_lt_s(b);
    w_if(b, WT_I64); w_i64_const(b, 27940000); w_i64_const(b, 30472000);
        w_local_get(b, 0); w_i32_const(b, CAL_CHINESE); w_i32_eq(b); w_select(b);
    w_else(b); w_i64_const(b, 28800000); w_i64_const(b, 32400000);
    w_local_get(b, 0); w_i32_const(b, CAL_CHINESE); w_i32_eq(b); w_select(b);
    w_end(b); w_local_set(b, 9);
    // Solstice at 1999-12-22 07:44 UTC translated to the preceding winter.
    w_local_get(b, 1); w_i64_extend_i32_s(b); w_i64_const(b, 2000); w_i64_sub(b); w_i64_const(b, year); w_i64_mul(b);
    w_i64_const(b, shift * day + 945848640000); w_i64_add(b); w_local_get(b, 9); w_i64_add(b); w_local_tee(b, 10);
    // Last moon on or before that local day. Shift the 2000-01-06
    // 18:14 UTC reference back by six million whole months for unsigned mod.
    w_i64_const(b, day); w_i64_div_u(b); w_i64_const(b, day); w_i64_mul(b);
    w_i64_const(b, day - 1); w_i64_add(b); w_local_tee(b, 11);
    w_local_get(b, 11); w_i64_const(b, shift * day + 947182440000 - 6000000 * month); w_i64_sub(b);
    w_local_get(b, 9); w_i64_sub(b); w_i64_const(b, month); w_i64_rem_u(b); w_i64_sub(b); w_local_set(b, 11);
    // 3 = solar term, 4 = leap already used, 5 = ordinal, 6 = month
    // metadata, 7 = following civil day, 8 = whether this month is leap.
    w_i32_const(b, -2); w_local_set(b, 3);
    w_loop(b, WT_VOID);
        w_local_get(b, 11); w_i64_const(b, month); w_i64_add(b); w_i64_const(b, day); w_i64_div_u(b);
        w_i32_wrap_i64(b); w_local_tee(b, 7);
        w_local_get(b, 10); w_i64_const(b, day); w_i64_div_u(b); w_i32_wrap_i64(b); w_i32_le_s(b);
        w_local_get(b, 4); w_i32_eqz(b); w_i32_and(b); w_local_set(b, 8);
        // Before month one, consume two terms and any intervening leap.
        w_local_get(b, 3); w_i32_const(b, 0); w_i32_ge_s(b);
        w_local_get(b, 3); w_i32_eqz(b); w_local_get(b, 8); w_i32_and(b); w_i32_eqz(b); w_i32_and(b);
        w_if(b, WT_VOID);
            w_local_get(b, 5); w_local_get(b, 2); w_i32_eq(b);
            w_if(b, WT_VOID);
                w_local_get(b, 11); w_i64_const(b, day); w_i64_div_u(b); w_i32_wrap_i64(b); w_i32_const(b, shift); w_i32_sub(b); w_return(b);
            w_end(b);
            w_local_get(b, 3); w_i32_const(b, 12); w_i32_eq(b); w_local_get(b, 8); w_i32_eqz(b); w_i32_and(b);
            w_if(b, WT_VOID); w_local_get(b, 6); w_return(b); w_end(b);
            w_local_get(b, 7); w_local_get(b, 11); w_i64_const(b, day); w_i64_div_u(b); w_i32_wrap_i64(b);
            w_i32_sub(b); w_i32_const(b, 30); w_i32_eq(b); w_local_get(b, 5); w_i32_shl(b);
            w_local_get(b, 6); w_i32_or(b); w_local_set(b, 6);
            w_local_get(b, 5); w_i32_const(b, 1); w_i32_add(b); w_local_set(b, 5);
            w_local_get(b, 8); w_if(b, WT_VOID);
                w_local_get(b, 5); w_i32_const(b, 13); w_i32_shl(b); w_local_get(b, 6); w_i32_or(b); w_local_set(b, 6);
            w_end(b);
        w_end(b);
        w_local_get(b, 8);
        w_if(b, WT_VOID); w_i32_const(b, 1); w_local_set(b, 4);
        w_else(b);
            w_local_get(b, 3); w_i32_const(b, 1); w_i32_add(b); w_local_set(b, 3);
            w_local_get(b, 10); w_i64_const(b, year / 12); w_i64_add(b); w_local_set(b, 10);
        w_end(b);
        w_local_get(b, 11); w_i64_const(b, month); w_i64_add(b); w_local_set(b, 11);
        w_br(b, 0);
    w_end(b); w_unreachable(b);
    wm_set_func_body(wm, rt.fn_pingqi, 6, 3, 0, b[..]);
}

// The table and mean-term model share New Year boundaries in 1601
// and 2599. Switch on those boundaries to avoid gaps at either end.
fn cal_east_asian(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&, bases: const i64[:], info: bool) {
    w_local_get(b, 0); w_i32_const(b, CAL_CHINESE); w_i32_ge_u(b);
    w_if(b, WT_VOID);
        w_local_get(b, 1); w_i32_const(b, 400000); w_i32_add(b); w_i32_const(b, 800000); w_i32_gt_u(b);
        w_if(b, WT_VOID); big_error(b, wm, rt, m, 3, "Invalid lunar year"); w_end(b);
        w_local_get(b, 1); w_i32_const(b, 1601); w_i32_sub(b); w_i32_const(b, 998); w_i32_ge_u(b);
        w_if(b, WT_VOID);
            w_local_get(b, 0); w_local_get(b, 1);
            if info { w_i32_const(b, -1); } else { w_local_get(b, 2); }
            w_call(b, rt.fn_pingqi); w_return(b);
        w_end(b);
        for i in 2 {
            w_local_get(b, 0); w_i32_const(b, CAL_CHINESE + i); w_i32_eq(b);
            w_if(b, WT_VOID);
                if info {
                    w_local_get(b, 1); w_i32_const(b, 1600); w_i32_sub(b); w_i32_const(b, 3); w_i32_shl(b);
                    w_lazy_table(b, rt, rt.calendar_table, bases[i]); w_i32_add(b); w_i32_load(b, 4); w_return(b);
                } else { cal_table_start(b, rt, bases[i], 1600); }
            w_end(b);
        }
    w_end(b);
}

fn emit_calendar(wm: WasmModule&, rt: RtPlan&, m: Model&) {
    var bytes: u8[>..] = [];
    let corrections: i64 = 0; calendar_persian(bytes);
    let uma = bytes.len; calendar_umalqura(bytes);
    emit_hebrew(wm, rt);
    let chinese = bytes.len; calendar_chinese(bytes);
    let dangi = bytes.len; calendar_dangi(bytes);
    let bases: i64[2] = [chinese, dangi];
    rt.calendar_table = rt_lazy_table(wm, rt, bytes[..]);
    var b: u8[>..] = [];
    emit_pingqi(wm, rt);
    // cal_info returns the packed month lengths and leap ordinal.
    cal_east_asian(b, wm, rt, m, bases[..], true);
    w_local_get(b, 0); w_i32_const(b, CAL_HEBREW); w_i32_eq(b);
    w_if(b, WT_VOID);
        w_local_get(b, 1); w_i32_const(b, 400000); w_i32_add(b); w_i32_const(b, 800000); w_i32_gt_u(b);
        w_if(b, WT_VOID); big_error(b, wm, rt, m, 3, "Invalid Hebrew year"); w_end(b);
        w_local_get(b, 1); w_i32_const(b, 1); w_i32_add(b); w_call(b, rt.fn_hebrew_start);
        w_local_get(b, 1); w_call(b, rt.fn_hebrew_start); w_i32_sub(b); w_local_tee(b, 2);
        w_i32_const(b, 360); w_i32_gt_s(b);
        w_if(b, WT_I32); w_i32_const(b, 2741 | (6 << 13));
        w_else(b); w_i32_const(b, 1365); w_end(b);
        // Long Cheshvan in a complete year and short Kislev in a deficient year.
        w_local_get(b, 2); w_i32_const(b, 10); w_i32_rem_u(b); w_local_tee(b, 2);
        w_i32_const(b, 5); w_i32_eq(b); w_i32_const(b, 1); w_i32_shl(b); w_i32_add(b);
        w_local_get(b, 2); w_i32_const(b, 3); w_i32_eq(b); w_i32_const(b, 2); w_i32_shl(b); w_i32_sub(b);
        w_return(b);
    w_end(b);
    w_i32_const(b, 0);
    wm_set_func_body(wm, rt.fn_cal_info, 1, 0, 0, b[..]);
    emit_cal_map(wm, rt, m);
    emit_cal_reference(wm, rt, m);
    b.clear();
    // cal_start(calendar, year, month) -> epoch day.
    cal_east_asian(b, wm, rt, m, bases[..], false);
    w_local_get(b, 1); w_i32_const(b, 400000); w_i32_add(b); w_i32_const(b, 800000); w_i32_gt_u(b);
    w_if(b, WT_VOID); w_i32_const(b, 150000000); w_return(b); w_end(b);
    w_local_get(b, 0); w_i32_const(b, CAL_HEBREW); w_i32_eq(b);
    w_if(b, WT_VOID);
        w_local_get(b, 1); w_call(b, rt.fn_hebrew_start);
        w_local_get(b, 2); w_i32_const(b, 29); w_i32_mul(b); w_i32_add(b);
        w_local_get(b, 0); w_local_get(b, 1); w_call(b, rt.fn_cal_info);
        w_i32_const(b, 1); w_local_get(b, 2); w_i32_shl(b); w_i32_const(b, 1); w_i32_sub(b); w_i32_and(b);
        w_i32_popcnt(b); w_i32_add(b); w_return(b);
    w_end(b);
    w_local_get(b, 0); w_i32_const(b, CAL_ETHIOAA); w_i32_le_u(b);
    w_if(b, WT_VOID);
        w_local_get(b, 2); w_i32_const(b, 13); w_i32_eq(b);
        w_if(b, WT_VOID);
            w_local_get(b, 1); w_i32_const(b, 1); w_i32_add(b); w_local_set(b, 1);
            w_i32_const(b, 0); w_local_set(b, 2);
        w_end(b);
        // Twelve 30-day months followed by five or six epagomenal days.
        w_i32_const(b, -615558); w_i32_const(b, -716367); w_i32_const(b, -2725242);
        w_local_get(b, 0); w_i32_const(b, CAL_ETHIOPIC); w_i32_eq(b); w_select(b);
        w_local_get(b, 0); w_i32_const(b, CAL_COPTIC); w_i32_eq(b); w_select(b);
        cal_epoch(b, 0, 365); w_i32_add(b);
        w_local_get(b, 1); w_i32_const(b, 2); w_i32_shr_s(b); w_i32_add(b);
        w_local_get(b, 2); w_i32_const(b, 30); w_i32_mul(b); w_i32_add(b); w_return(b);
    w_end(b);
    w_local_get(b, 2); w_i32_const(b, 12); w_i32_eq(b);
    w_if(b, WT_VOID);
        w_local_get(b, 1); w_i32_const(b, 1); w_i32_add(b); w_local_set(b, 1);
        w_i32_const(b, 0); w_local_set(b, 2);
    w_end(b);
    w_local_get(b, 0); w_i32_const(b, CAL_UMALQURA); w_i32_eq(b);
    w_if(b, WT_VOID);
        w_local_get(b, 1); w_i32_const(b, 1300); w_i32_sub(b); w_i32_const(b, 300); w_i32_le_u(b);
        w_if(b, WT_VOID); cal_table_start(b, rt, uma, 1300); w_end(b);
        // ICU uses the tabular civil rule outside its published range.
        w_i32_const(b, CAL_CIVIL); w_local_set(b, 0);
    w_end(b);
    w_local_get(b, 0); w_i32_const(b, CAL_TBLA); w_i32_le_u(b);
    w_if(b, WT_VOID);
        // Tabular Hijri calendars differ by a day at the epoch.
        cal_epoch(b, -492148, 354);
        w_local_get(b, 0); w_i32_const(b, CAL_TBLA); w_i32_eq(b); w_i32_sub(b);
        w_local_get(b, 1); w_i32_const(b, 11); w_i32_mul(b); w_i32_const(b, 3); w_i32_add(b);
        cal_floor_div(b, 30); w_i32_add(b);
        w_local_get(b, 2); w_i32_const(b, 59); w_i32_mul(b); w_i32_const(b, 1); w_i32_add(b);
        w_i32_const(b, 1); w_i32_shr_u(b); w_i32_add(b); w_return(b);
    w_end(b);
    w_local_get(b, 0); w_i32_const(b, CAL_INDIAN); w_i32_eq(b);
    w_if(b, WT_VOID);
        // Chaitra starts on Gregorian ordinal day 81. After that
        // variable first month, the next five months have 31 days.
        w_local_get(b, 1); w_i32_const(b, 77); w_i32_add(b); w_local_set(b, 3);
        w_local_get(b, 3); w_i32_const(b, 365); w_i32_mul(b); w_i32_const(b, 719162 - 80); w_i32_sub(b);
        w_local_get(b, 2); w_i32_eqz(b); w_i32_eqz(b); w_local_get(b, 3); w_i32_add(b); w_local_set(b, 3);
        for k in 3 {
            w_local_get(b, 3); cal_floor_div(b, if k == 0 { 4 } else if k == 1 { 100 } else { 400 });
            if k == 1 { w_i32_sub(b); } else { w_i32_add(b); }
        }
        w_local_get(b, 2); w_i32_const(b, 30); w_i32_mul(b); w_i32_add(b);
        w_local_get(b, 2); w_if(b, WT_I32);
            w_local_get(b, 2); w_i32_const(b, 1); w_i32_sub(b); w_local_set(b, 3);
            w_local_get(b, 3); w_i32_const(b, 5); w_local_get(b, 3); w_i32_const(b, 5); w_i32_lt_u(b); w_select(b);
        w_else(b); w_i32_const(b, 0); w_end(b); w_i32_add(b); w_return(b);
    w_end(b);
    // Persian solar calendar, arithmetic 33-year cycle.
    cal_epoch(b, -492268, 365);
    w_local_get(b, 1); w_i32_const(b, 8); w_i32_mul(b); w_i32_const(b, 21); w_i32_add(b);
    cal_floor_div(b, 33); w_i32_add(b);
    w_local_get(b, 1); w_i32_const(b, 4096); w_i32_lt_u(b);
    w_if(b, WT_I32);
        w_local_get(b, 1); w_i32_const(b, 3); w_i32_shr_u(b);
        w_lazy_table(b, rt, rt.calendar_table, corrections); w_i32_add(b); w_i32_load8_u(b, 0);
        w_local_get(b, 1); w_i32_const(b, 7); w_i32_and(b); w_i32_shr_u(b); w_i32_const(b, 1); w_i32_and(b);
    w_else(b); w_i32_const(b, 0); w_end(b); w_i32_sub(b);
    w_local_get(b, 2); w_i32_const(b, 30); w_i32_mul(b); w_i32_add(b);
    w_local_get(b, 2); w_i32_const(b, 6); w_local_get(b, 2); w_i32_const(b, 6); w_i32_lt_u(b); w_select(b); w_i32_add(b);
    wm_set_func_body(wm, rt.fn_cal_start, 1, 0, 0, b[..]);

    // Invert the same boundaries, first by year then by month.
    // The result packs a signed year, four month bits and five day bits.
    b.clear();
    for k in 2 {
        w_i32_const(b, if k == 0 { -400000 } else { 0 }); w_local_set(b, 2);
        w_i32_const(b, if k == 0 { 400000 } else { 13 }); w_local_set(b, 3);
        w_block(b, WT_VOID); w_loop(b, WT_VOID);
            w_local_get(b, 3); w_local_get(b, 2); w_i32_sub(b); w_i32_const(b, 1); w_i32_le_s(b); w_br_if(b, 1);
            w_local_get(b, 2); w_local_get(b, 3); w_i32_add(b); w_i32_const(b, 1); w_i32_shr_s(b); w_local_set(b, 4);
            w_local_get(b, 0);
            if k == 0 { w_local_get(b, 4); w_i32_const(b, 0); }
            else { w_local_get(b, 5); w_local_get(b, 4); }
            w_call(b, rt.fn_cal_start); w_local_get(b, 1); w_i32_le_s(b);
            w_if(b, WT_VOID); w_local_get(b, 4); w_local_set(b, 2);
            w_else(b); w_local_get(b, 4); w_local_set(b, 3); w_end(b);
            w_br(b, 0);
        w_end(b); w_end(b);
        if k == 0 { w_local_get(b, 2); w_local_set(b, 5); }
    }
    w_local_get(b, 0); w_i32_const(b, CAL_HEBREW); w_i32_ge_u(b);
    w_if(b, WT_VOID);
        w_local_get(b, 0); w_local_get(b, 5);
        w_local_get(b, 0); w_local_get(b, 5); w_call(b, rt.fn_cal_info); cal_leap_ordinal(b);
        w_i32_eqz(b); w_i32_const(b, 13); w_local_set(b, 4);
        w_local_set(b, 3); w_local_get(b, 4); w_local_get(b, 3); w_i32_sub(b); w_call(b, rt.fn_cal_start);
        w_local_get(b, 1); w_i32_le_s(b); w_if(b, WT_VOID); big_error(b, wm, rt, m, 3, "Date outside calendar table"); w_end(b);
    w_end(b);
    w_local_get(b, 5); w_i32_const(b, 9); w_i32_shl(b);
    w_local_get(b, 2); w_i32_const(b, 5); w_i32_shl(b); w_i32_or(b);
    w_local_get(b, 1); w_local_get(b, 0); w_local_get(b, 5); w_local_get(b, 2); w_call(b, rt.fn_cal_start); w_i32_sub(b);
    w_i32_const(b, 1); w_i32_add(b); w_i32_or(b);
    wm_set_func_body(wm, rt.fn_cal_decode, 4, 0, 0, b[..]);
}

// Shared Temporal civil fields are year, zero-based month, day in
// 24..26. Local 22 holds the epoch day after splitting a timestamp.
fn cal_split(b: u8[>..]&, rt: const RtPlan&, id: i64) {
    w_date_split(b);
    cal_arithmetic(b, id);
    w_if(b, WT_VOID);
        w_local_get(b, id); w_i32_trunc_sat_f64_u(b); w_local_get(b, 22); w_i32_trunc_sat_f64_s(b);
        w_call(b, rt.fn_cal_decode); w_local_tee(b, 5);
        w_i32_const(b, 9); w_i32_shr_s(b); w_f64_convert_i32_s(b); w_local_set(b, 24);
        w_local_get(b, 5); w_i32_const(b, 5); w_i32_shr_u(b); w_i32_const(b, 15); w_i32_and(b); w_f64_convert_i32_u(b); w_local_set(b, 25);
        w_local_get(b, 5); w_i32_const(b, 31); w_i32_and(b); w_f64_convert_i32_u(b); w_local_set(b, 26);
    w_end(b);
}

fn cal_boundary(b: u8[>..]&, rt: const RtPlan&, id: i64, year: bool, next: bool) {
    w_local_get(b, id); w_i32_trunc_sat_f64_u(b);
    w_local_get(b, 24); w_i32_trunc_sat_f64_s(b);
    if year && next { cal_months(b, rt, id); w_i32_trunc_sat_f64_u(b); }
    else if year { w_i32_const(b, 0); }
    else {
        w_local_get(b, 25); w_i32_trunc_sat_f64_u(b);
        if next { w_i32_const(b, 1); w_i32_add(b); }
    }
    w_call(b, rt.fn_cal_start); w_f64_convert_i32_s(b);
}

fn cal_length(b: u8[>..]&, rt: const RtPlan&, id: i64, year: bool) {
    cal_boundary(b, rt, id, year, true); cal_boundary(b, rt, id, year, false); w_f64_sub(b);
}

fn cal_balance(b: u8[>..]&, rt: const RtPlan&, id: i64) {
    cal_lunar(b, id);
    w_if(b, WT_VOID);
        // Only cross years when the duration leaves the current one.
        w_block(b, WT_VOID); w_loop(b, WT_VOID);
            w_local_get(b, 25); w_f64_const(b, 0.0); w_f64_lt(b);
            w_if(b, WT_VOID);
                w_local_get(b, 24); w_f64_const(b, 1.0); w_f64_sub(b); w_local_set(b, 24);
                w_local_get(b, 25); cal_months(b, rt, id); w_f64_add(b); w_local_set(b, 25);
            w_else(b);
                w_local_get(b, 25); cal_months(b, rt, id); w_f64_lt(b); w_br_if(b, 2);
                w_local_get(b, 25); cal_months(b, rt, id); w_f64_sub(b); w_local_set(b, 25);
                w_local_get(b, 24); w_f64_const(b, 1.0); w_f64_add(b); w_local_set(b, 24);
            w_end(b);
            w_br(b, 0);
        w_end(b); w_end(b);
    w_else(b);
    w_local_get(b, 25); cal_months(b, rt, id); w_f64_div(b); w_f64_floor(b); w_local_set(b, 22);
    w_local_get(b, 25); w_local_get(b, 22); cal_months(b, rt, id); w_f64_mul(b); w_f64_sub(b); w_local_set(b, 25);
    w_local_get(b, 24); w_local_get(b, 22); w_f64_add(b); w_local_set(b, 24);
    w_end(b);
}

fn cal_join(b: u8[>..]&, rt: const RtPlan&, id: i64) {
    cal_arithmetic(b, id);
    w_if(b, WT_VOID);
        cal_boundary(b, rt, id, false, false);
        w_local_get(b, 26); w_f64_add(b); w_f64_const(b, 1.0); w_f64_sub(b);
        w_f64_const(b, 86400000.0); w_f64_mul(b);
        for k in 4 {
            w_local_get(b, 27 + k);
            if k < 3 { w_f64_const(b, if k == 0 { 3600000.0 } else if k == 1 { 60000.0 } else { 1000.0 }); w_f64_mul(b); }
            w_f64_add(b);
        }
        w_local_set(b, 21);
    w_else(b); w_civil_join(b); w_end(b);
}

fn cal_regular_fields(b: u8[>..]&, rt: const RtPlan&) {
    cal_arithmetic(b, 37);
    w_if(b, WT_VOID);
        w_bi_case(b, BI_ZONE_MONTHSINYEAR); cal_months(b, rt, 37); w_call(b, rt.fn_box_f64); w_return(b); w_end(b);
        w_bi_case(b, BI_ZONE_DAYOFYEAR);
            w_local_get(b, 22); cal_boundary(b, rt, 37, true, false); w_f64_sub(b);
            w_f64_const(b, 1.0); w_f64_add(b); w_call(b, rt.fn_box_f64); w_return(b);
        w_end(b);
        w_bi_case(b, BI_ZONE_DAYSINMONTH); cal_length(b, rt, 37, false); w_call(b, rt.fn_box_f64); w_return(b); w_end(b);
        w_bi_case(b, BI_ZONE_DAYSINYEAR); cal_length(b, rt, 37, true); w_call(b, rt.fn_box_f64); w_return(b); w_end(b);
        w_bi_case(b, BI_ZONE_INLEAPYEAR);
            cal_lunar(b, 37); w_if(b, WT_I32);
                cal_info(b, rt, 37); cal_leap_ordinal(b);
            w_else(b);
            cal_length(b, rt, 37, true);
            w_f64_const(b, 355.0); w_f64_const(b, 366.0);
            cal_is(b, CAL_CIVIL); cal_is(b, CAL_TBLA); w_i32_or(b); cal_is(b, CAL_UMALQURA); w_i32_or(b); w_select(b); w_f64_eq(b); w_end(b);
            w_if(b, WT_I64); w_i64_const(b, JS_TRUE); w_else(b); w_i64_const(b, JS_FALSE); w_end(b); w_return(b);
        w_end(b);
    w_end(b);
}

// The low four bits carry the number in Mnn. Bit 4 means a leap month,
// bit 5 requests rejection instead of constraining a missing leap month,
// and bit 6 requests the inverse conversion from a zero-based ordinal.
fn emit_cal_map(wm: WasmModule&, rt: RtPlan&, m: Model&) {
    var b: u8[>..] = [];
    w_local_get(b, 0); w_local_get(b, 1); w_call(b, rt.fn_cal_info); cal_leap_ordinal(b); w_local_set(b, 3);
    w_local_get(b, 2); w_i32_const(b, 15); w_i32_and(b); w_local_set(b, 4);
    w_local_get(b, 2); w_i32_const(b, 64); w_i32_and(b);
    w_if(b, WT_VOID);
        w_local_get(b, 3); w_if(b, WT_VOID);
            w_local_get(b, 4); w_i32_const(b, 1); w_i32_add(b); w_local_get(b, 3); w_i32_eq(b);
            w_if(b, WT_VOID); w_local_get(b, 4); w_i32_const(b, 16); w_i32_or(b); w_return(b); w_end(b);
            w_local_get(b, 4); w_local_get(b, 3); w_i32_ge_u(b);
            w_if(b, WT_VOID); w_local_get(b, 4); w_return(b); w_end(b);
        w_end(b);
        w_local_get(b, 4); w_i32_const(b, 1); w_i32_add(b); w_return(b);
    w_end(b);
    w_local_get(b, 4); w_i32_const(b, 1); w_i32_sub(b); w_i32_const(b, 12); w_i32_ge_u(b);
    w_if(b, WT_VOID); big_error(b, wm, rt, m, 3, "Invalid lunar month code"); w_end(b);
    w_local_get(b, 2); w_i32_const(b, 16); w_i32_and(b);
    w_if(b, WT_VOID);
        w_local_get(b, 4); w_i32_const(b, 1); w_i32_add(b); w_local_get(b, 3); w_i32_eq(b);
        w_if(b, WT_VOID); w_local_get(b, 4); w_return(b); w_end(b);
        w_local_get(b, 2); w_i32_const(b, 32); w_i32_and(b);
        w_if(b, WT_VOID); big_error(b, wm, rt, m, 3, "Leap month absent"); w_end(b);
        w_local_get(b, 0); w_i32_const(b, CAL_HEBREW); w_i32_eq(b);
        w_if(b, WT_VOID);
            w_local_get(b, 4); w_i32_const(b, 5); w_i32_ne(b);
            w_if(b, WT_VOID); big_error(b, wm, rt, m, 3, "Invalid Hebrew leap month"); w_end(b);
            w_i32_const(b, 5); w_return(b);
        w_end(b);
    w_end(b);
    w_local_get(b, 4); w_i32_const(b, 1); w_i32_sub(b);
    w_local_get(b, 3); w_i32_eqz(b); w_i32_eqz(b);
    w_local_get(b, 3); w_local_get(b, 4); w_i32_le_u(b); w_i32_and(b); w_i32_add(b);
    wm_set_func_body(wm, rt.fn_cal_map, 2, 0, 0, b[..]);
}

fn cal_code(b: u8[>..]&, rt: const RtPlan&, id: i64) {
    w_local_get(b, id); w_i32_trunc_sat_f64_u(b); w_local_get(b, 24); w_i32_trunc_sat_f64_s(b);
    w_local_get(b, 25); w_i32_trunc_sat_f64_u(b); w_i32_const(b, 64); w_i32_or(b); w_call(b, rt.fn_cal_map);
}

// Local 42 retains a month code across a partial update or year shift.
fn cal_save_code(b: u8[>..]&, rt: const RtPlan&) {
    cal_lunar(b, 37);
    w_if(b, WT_VOID); cal_code(b, rt, 37); w_f64_convert_i32_u(b); w_local_set(b, 42); w_end(b);
}

fn cal_apply_code(b: u8[>..]&, rt: const RtPlan&) {
    w_local_get(b, 37); w_i32_trunc_sat_f64_u(b); w_local_get(b, 24); w_i32_trunc_sat_f64_s(b);
    w_local_get(b, 42); w_i32_trunc_sat_f64_u(b); w_local_get(b, 13); w_i32_const(b, 5); w_i32_shl(b); w_i32_or(b);
    w_call(b, rt.fn_cal_map); w_f64_convert_i32_u(b);
}

// Month-day references use the most recent matching day on or before
// 1972-12-31. For Chinese and Dangi, search the modern reference interval
// and allow the next occurrence for uncommon leap months 9, 10 and 11.
// Parameters: calendar, month code, day with bit 6 set for overflow reject.
fn emit_cal_reference(wm: WasmModule&, rt: RtPlan&, m: Model&) {
    var b: u8[>..] = [];
    w_local_get(b, 2); w_i32_const(b, 64); w_i32_and(b); w_local_set(b, 8);
    w_local_get(b, 2); w_i32_const(b, 63); w_i32_and(b); w_local_set(b, 2);
    w_local_get(b, 0); w_i32_const(b, 1095); w_call(b, rt.fn_cal_decode);
    w_i32_const(b, 9); w_i32_shr_s(b); w_local_set(b, 7);
    w_local_get(b, 0); w_i32_const(b, CAL_HEBREW); w_i32_lt_u(b);
    w_if(b, WT_VOID);
        w_local_get(b, 1); w_i32_const(b, 1); w_i32_sub(b);
        w_i32_const(b, 13); w_i32_const(b, 12); w_local_get(b, 0); w_i32_const(b, CAL_ETHIOAA); w_i32_le_u(b); w_select(b);
        w_i32_ge_u(b);
        w_if(b, WT_VOID); big_error(b, wm, rt, m, 3, "Invalid month code"); w_end(b);
    w_end(b);
    w_loop(b, WT_VOID);
        w_local_get(b, 7); w_local_set(b, 3);
        w_i32_const(b, -1); w_local_set(b, 9);
        w_block(b, WT_VOID); w_loop(b, WT_VOID);
            w_block(b, WT_VOID);
                w_local_get(b, 0); w_i32_const(b, CAL_HEBREW); w_i32_ge_u(b);
                w_if(b, WT_VOID);
                    w_local_get(b, 0); w_local_get(b, 3); w_local_get(b, 1); w_call(b, rt.fn_cal_map); w_local_set(b, 4);
                    w_local_get(b, 0); w_local_get(b, 3); w_local_get(b, 4); w_i32_const(b, 64); w_i32_or(b); w_call(b, rt.fn_cal_map);
                    w_local_get(b, 1); w_i32_ne(b); w_br_if(b, 1);
                w_else(b);
                    w_local_get(b, 1); w_i32_const(b, 1); w_i32_sub(b); w_local_set(b, 4);
                w_end(b);
                w_local_get(b, 0); w_local_get(b, 3); w_local_get(b, 4); w_call(b, rt.fn_cal_start);
                w_local_get(b, 2); w_i32_add(b); w_i32_const(b, 1); w_i32_sub(b); w_local_set(b, 5);
                w_local_get(b, 9); w_i32_const(b, 0); w_i32_lt_s(b);
                w_local_get(b, 5); w_i32_const(b, 1095); w_i32_gt_s(b); w_i32_and(b); w_br_if(b, 0);
                w_local_get(b, 0); w_local_get(b, 3); w_local_get(b, 4); w_i32_const(b, 1); w_i32_add(b); w_call(b, rt.fn_cal_start);
                w_local_get(b, 5); w_i32_gt_s(b);
                w_if(b, WT_VOID); w_local_get(b, 5); w_return(b); w_end(b);
            w_end(b);
            w_local_get(b, 3); w_local_get(b, 9); w_i32_add(b); w_local_set(b, 3);
            w_local_get(b, 3); w_local_get(b, 7); w_i32_sub(b); w_i32_const(b, -72); w_i32_lt_s(b);
            w_if(b, WT_VOID);
                w_local_get(b, 1); w_i32_const(b, 25); w_i32_sub(b); w_i32_const(b, 2); w_i32_gt_u(b); w_br_if(b, 2);
                w_local_get(b, 2); w_i32_const(b, 30); w_i32_ge_u(b); w_br_if(b, 2);
                w_i32_const(b, 1); w_local_set(b, 9);
                w_local_get(b, 7); w_i32_const(b, 1); w_i32_add(b); w_local_set(b, 3);
            w_end(b);
            w_local_get(b, 3); w_local_get(b, 7); w_i32_sub(b); w_i32_const(b, 100); w_i32_le_s(b); w_br_if(b, 0);
        w_end(b); w_end(b);
        w_local_get(b, 8); w_if(b, WT_VOID); big_error(b, wm, rt, m, 3, "No reference day for calendar"); w_end(b);
        w_local_get(b, 0); w_i32_const(b, CAL_CHINESE); w_i32_ge_u(b);
        w_local_get(b, 1); w_i32_const(b, 16); w_i32_ge_u(b); w_i32_and(b);
        w_local_get(b, 2); w_i32_const(b, 30); w_i32_le_u(b); w_i32_and(b);
        w_if(b, WT_VOID);
            w_local_get(b, 1); w_i32_const(b, 15); w_i32_and(b); w_local_set(b, 1);
        w_else(b);
            w_local_get(b, 2); w_i32_const(b, 1); w_i32_le_u(b);
            w_if(b, WT_VOID); big_error(b, wm, rt, m, 3, "Invalid calendar day"); w_end(b);
            w_local_get(b, 2); w_i32_const(b, 1); w_i32_sub(b); w_local_set(b, 2);
        w_end(b);
        w_br(b, 0);
    w_end(b); w_unreachable(b);
    wm_set_func_body(wm, rt.fn_cal_reference, 7, 0, 0, b[..]);
}

// Expects the calendar and code on the operand stack.
fn cal_reference(b: u8[>..]&, rt: const RtPlan&) {
    w_local_get(b, 26); w_f64_const(b, 32.0); w_f64_min(b); w_i32_trunc_sat_f64_u(b);
    w_local_get(b, 13); w_i32_const(b, 6); w_i32_shl(b); w_i32_or(b);
    w_call(b, rt.fn_cal_reference); w_f64_convert_i32_s(b); w_f64_const(b, 86400000.0); w_f64_mul(b);
    w_local_set(b, 21);
}
