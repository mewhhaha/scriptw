// ECMA-402 NumberFormat. The first 21 slots of the private record use the
// order of resolvedOptions. Undefined marks a non-applicable option.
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

fn nf_name(idx: i64) -> const u8[:] {
    let names: const u8[:][21] = ["locale", "numberingSystem", "style", "currency", "currencyDisplay", "currencySign",
        "unit", "unitDisplay", "minimumIntegerDigits", "minimumFractionDigits", "maximumFractionDigits",
        "minimumSignificantDigits", "maximumSignificantDigits", "useGrouping", "notation", "compactDisplay",
        "signDisplay", "roundingIncrement", "roundingMode", "roundingPriority", "trailingZeroDisplay"];
    return names[idx];
}

fn nf_undefined(b: u8[>..]&, value: i64) {
    w_local_get(b, value); w_i64_const(b, JS_UNDEF); w_i64_eq(b);
}

fn nf_set_int(b: u8[>..]&, dst: i64, v: i64) {
    w_f64_const(b, v as f64); w_i64_reinterpret_f64(b); w_local_set(b, dst);
}

fn nf_choice(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&, dst: i64, choices: const u8[:][:], fallback: i64) {
    intl_choice(b, wm, rt, m, nf_name(dst - 19), choices, dst);
    intl_default(b, wm, rt, m, dst, choices[fallback]);
}

// Range check before flooring. Digit getters and their conversions are
// separate steps because roundingPriority can make one pair irrelevant.
fn nf_integer(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&, dst: i64, lo: i64, hi: i64) {
    nf_undefined(b, dst); w_i32_eqz(b);
    w_if(b, WT_VOID);
        w_local_get(b, dst); w_call(b, rt.fn_to_num); w_local_tee(b, 50); w_f64_const(b, lo as f64); w_f64_ge(b);
        w_local_get(b, 50); w_f64_const(b, hi as f64); w_f64_le(b); w_i32_and(b); w_i32_eqz(b);
        w_if(b, WT_VOID); big_error(b, wm, rt, m, 3, "Number format option out of range"); w_end(b);
        w_local_get(b, 50); w_f64_floor(b); w_i64_reinterpret_f64(b); w_local_set(b, dst);
    w_end(b);
}

// Packed CLDR records consist of consecutive byte-length-prefixed strings.
fn emit_loc_field(wm: WasmModule&, rt: const RtPlan&) {
    var b: u8[>..] = [];
    w_local_get(b, 0); w_i32_wrap_i64(b); w_i32_const(b, 8); w_i32_add(b); w_local_set(b, 2);
    big_loop(b, 3, 1);
        w_local_get(b, 2); w_i32_load8_u(b, 0); rx_add(b, 2, 1); w_i32_add(b); w_local_set(b, 2);
    big_next(b, 3);
    rx_add(b, 2, 1); w_local_get(b, 2); w_i32_load8_u(b, 0); w_call(b, rt.fn_str_alloc);
    wm_set_func_body(wm, rt.fn_loc_field, 2, 0, 0, b[..]);
}

fn nf_locale(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&) {
    intl_match(b, wm, rt, m, 10, false);
    w_local_get(b, 17); loc_alias(b, rt, 14); w_local_set(b, 41);
    w_local_get(b, 17); loc_alias(b, rt, 10); w_local_set(b, 20);
    w_local_get(b, 5); w_i64_load(b, 96); w_local_tee(b, 40); w_i64_eqz(b); w_i32_eqz(b);
    w_if(b, WT_VOID);
        w_local_get(b, 40); loc_alias(b, rt, 11); w_i64_eqz(b); w_i32_eqz(b);
        w_if(b, WT_VOID); w_local_get(b, 40); w_local_set(b, 20); w_end(b);
    w_end(b);
    intl_get(b, wm, rt, m, "numberingSystem", 18);
    w_if(b, WT_VOID);
        w_local_get(b, 18); w_i32_const(b, 11); w_call(b, rt.fn_loc_option); w_local_tee(b, 18);
        loc_alias(b, rt, 11); w_i64_eqz(b); w_i32_eqz(b);
        w_if(b, WT_VOID); w_local_get(b, 18); w_local_set(b, 20); w_end(b);
    w_end(b);
    w_local_get(b, 40); w_i64_eqz(b); w_i32_eqz(b);
    w_if(b, WT_VOID);
        w_local_get(b, 40); w_local_get(b, 20); w_call(b, rt.fn_seq);
        w_if(b, WT_VOID);
            w_local_get(b, 17); w_push_static_str(b, wm, rt, m, "u-nu"); w_call(b, rt.fn_loc_join);
            w_local_get(b, 20); w_call(b, rt.fn_loc_join); w_local_set(b, 17);
        w_end(b);
    w_end(b);
    w_local_get(b, 8); w_local_get(b, 41); w_i64_store(b, 168);
    w_local_get(b, 8); w_local_get(b, 20); loc_alias(b, rt, 11); w_i64_store(b, 176);
    w_local_get(b, 8); w_local_get(b, 17); w_call(b, rt.fn_loc_parts); w_i64_load(b, 16); w_i64_store(b, 192);
}

fn nf_validate_unit(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&) {
    w_local_get(b, 25); w_i32_wrap_i64(b); w_local_tee(b, 10);
    w_i32_const(b, rt_static_str(wm, rt, m, "-per-")); w_i32_const(b, 0); w_call(b, rt.fn_str_index_of); w_local_tee(b, 11);
    w_i32_const(b, -1); w_i32_eq(b);
    w_if(b, WT_I32); w_local_get(b, 25); loc_alias(b, rt, 13); w_i64_eqz(b);
    w_else(b);
        rx_add(b, 10, 8); w_local_get(b, 11); w_call(b, rt.fn_str_alloc); loc_alias(b, rt, 13); w_i64_eqz(b);
        rx_add(b, 10, 13); w_local_get(b, 11); w_i32_add(b);
        w_local_get(b, 10); w_i32_load(b, 0); rx_add(b, 11, 5); w_i32_sub(b);
        w_call(b, rt.fn_str_alloc); loc_alias(b, rt, 13); w_i64_eqz(b); w_i32_or(b);
    w_end(b);
    w_if(b, WT_VOID); big_error(b, wm, rt, m, 3, "Unknown unit"); w_end(b);
}

fn nf_units(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&) {
    let styles: const u8[:][4] = ["decimal", "percent", "currency", "unit"];
    nf_choice(b, wm, rt, m, 21, styles[..], 0);
    intl_get(b, wm, rt, m, "currency", 22);
    w_if(b, WT_VOID);
        w_local_get(b, 22); rx_string(b, wm, rt, m, 22);
        w_local_get(b, 22); w_i32_wrap_i64(b); w_local_tee(b, 10); w_i32_load(b, 0); w_i32_const(b, 3); w_i32_ne(b);
        for j in 3 {
            w_local_get(b, 10); w_i32_load8_u(b, 8 + j); w_i32_const(b, 32); w_i32_or(b);
            w_i32_const(b, 97); w_i32_sub(b); w_i32_const(b, 25); w_i32_gt_u(b); w_i32_or(b);
        }
        w_if(b, WT_VOID); big_error(b, wm, rt, m, 3, "Invalid currency code"); w_end(b);
        w_i32_const(b, BI_STR_TO_UPPER); w_local_get(b, 22); w_local_get(b, 2); w_i32_const(b, 0);
        w_i64_const(b, JS_UNDEF); w_call(b, rt.fn_call_builtin); w_local_set(b, 22);
    w_else(b);
        loc_match(b, wm, rt, m, 21, "currency");
        w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Currency required"); w_end(b);
    w_end(b);
    let displays: const u8[:][4] = ["code", "symbol", "narrowSymbol", "name"];
    let signs: const u8[:][2] = ["standard", "accounting"];
    nf_choice(b, wm, rt, m, 23, displays[..], 1); nf_choice(b, wm, rt, m, 24, signs[..], 0);
    intl_get(b, wm, rt, m, "unit", 25);
    w_if(b, WT_VOID);
        w_local_get(b, 25); rx_string(b, wm, rt, m, 25); nf_validate_unit(b, wm, rt, m);
    w_else(b);
        loc_match(b, wm, rt, m, 21, "unit"); w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Unit required"); w_end(b);
    w_end(b);
    let units: const u8[:][3] = ["short", "narrow", "long"];
    nf_choice(b, wm, rt, m, 26, units[..], 0);
    for k in 2 {
        loc_match(b, wm, rt, m, 21, styles[2 + k]); w_i32_eqz(b);
        w_if(b, WT_VOID);
            for j in (3 - k) { w_i64_const(b, JS_UNDEF); w_local_set(b, 22 + 3 * k + j); }
        w_end(b);
    }
    let notations: const u8[:][4] = ["standard", "scientific", "engineering", "compact"];
    nf_choice(b, wm, rt, m, 33, notations[..], 0);
}

fn nf_digits(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&) {
    intl_get(b, wm, rt, m, "minimumIntegerDigits", 27);
    w_if(b, WT_VOID); nf_integer(b, wm, rt, m, 27, 1, 21); w_else(b); nf_set_int(b, 27, 1); w_end(b);
    for k in 4 { intl_get(b, wm, rt, m, nf_name(9 + k), 28 + k); w_drop(b); }
    intl_get(b, wm, rt, m, "roundingIncrement", 36);
    w_if(b, WT_VOID);
        nf_integer(b, wm, rt, m, 36, 1, 5000);
        let inc: i64[15] = [1,2,5,10,20,25,50,100,200,250,500,1000,2000,2500,5000];
        w_block(b, WT_VOID);
        for n in inc {
            w_local_get(b, 36); w_f64_reinterpret_i64(b); w_f64_const(b, n as f64); w_f64_eq(b); w_br_if(b, 0);
        }
        big_error(b, wm, rt, m, 3, "Invalid rounding increment"); w_end(b);
    w_else(b); nf_set_int(b, 36, 1); w_end(b);
    let modes: const u8[:][9] = ["ceil","floor","expand","trunc","halfCeil","halfFloor","halfExpand","halfTrunc","halfEven"];
    let priorities: const u8[:][3] = ["auto", "morePrecision", "lessPrecision"];
    let trailing: const u8[:][2] = ["auto", "stripIfInteger"];
    nf_choice(b, wm, rt, m, 37, modes[..], 6);
    nf_choice(b, wm, rt, m, 38, priorities[..], 0);
    nf_choice(b, wm, rt, m, 39, trailing[..], 0);
    // Determine the applicable precision before coercing the digit values.
    nf_undefined(b, 30); nf_undefined(b, 31); w_i32_and(b); w_i32_eqz(b); w_local_set(b, 10);
    loc_match(b, wm, rt, m, 38, "auto"); w_i32_eqz(b); w_local_set(b, 11);
    w_local_get(b, 10); w_local_get(b, 11); w_i32_or(b);
    w_if(b, WT_VOID);
        nf_integer(b, wm, rt, m, 30, 1, 21); nf_integer(b, wm, rt, m, 31, 1, 21);
        nf_undefined(b, 30); w_if(b, WT_VOID); nf_set_int(b, 30, 1); w_end(b);
        nf_undefined(b, 31); w_if(b, WT_VOID); nf_set_int(b, 31, 21); w_end(b);
        w_local_get(b, 30); w_f64_reinterpret_i64(b); w_local_get(b, 31); w_f64_reinterpret_i64(b); w_f64_gt(b);
        w_if(b, WT_VOID); big_error(b, wm, rt, m, 3, "Invalid significant digit range"); w_end(b);
    w_end(b);
    w_local_get(b, 10); w_local_get(b, 11); w_i32_eqz(b); w_i32_and(b);
    w_if(b, WT_VOID);
        w_i64_const(b, JS_UNDEF); w_local_set(b, 28); w_i64_const(b, JS_UNDEF); w_local_set(b, 29);
    w_else(b);
        loc_match(b, wm, rt, m, 33, "compact"); nf_undefined(b, 28); nf_undefined(b, 29); w_i32_and(b); w_i32_and(b);
        w_local_get(b, 11); w_i32_eqz(b); w_i32_and(b);
        w_if(b, WT_VOID);
            nf_set_int(b, 28, 0); nf_set_int(b, 29, 0); nf_set_int(b, 30, 1); nf_set_int(b, 31, 2);
            w_push_static_str(b, wm, rt, m, "morePrecision"); w_local_set(b, 38);
        w_else(b);
            nf_set_int(b, 42, 0); nf_set_int(b, 43, 3);
            loc_match(b, wm, rt, m, 21, "percent"); w_if(b, WT_VOID); nf_set_int(b, 43, 0); w_end(b);
            loc_match(b, wm, rt, m, 21, "currency"); loc_match(b, wm, rt, m, 33, "standard"); w_i32_and(b);
            w_if(b, WT_VOID);
                w_local_get(b, 22); loc_alias(b, rt, 12); w_local_tee(b, 42); w_i64_eqz(b);
                w_if(b, WT_VOID); nf_set_int(b, 42, 2);
                w_else(b); w_local_get(b, 42); w_call(b, rt.fn_to_num); w_i64_reinterpret_f64(b); w_local_set(b, 42); w_end(b);
                w_local_get(b, 42); w_local_set(b, 43);
            w_end(b);
            w_local_get(b, 36); w_f64_reinterpret_i64(b); w_f64_const(b, 1.0); w_f64_ne(b);
            w_if(b, WT_VOID); w_local_get(b, 42); w_local_set(b, 43); w_end(b);
            nf_integer(b, wm, rt, m, 28, 0, 100); nf_integer(b, wm, rt, m, 29, 0, 100);
            nf_undefined(b, 28); w_if(b, WT_VOID);
                w_local_get(b, 42); w_local_set(b, 28);
                nf_undefined(b, 29); w_i32_eqz(b); w_if(b, WT_VOID);
                    w_local_get(b, 28); w_f64_reinterpret_i64(b); w_local_get(b, 29); w_f64_reinterpret_i64(b);
                    w_f64_min(b); w_i64_reinterpret_f64(b); w_local_set(b, 28);
                w_end(b);
            w_end(b);
            nf_undefined(b, 29); w_if(b, WT_VOID);
                w_local_get(b, 28); w_f64_reinterpret_i64(b); w_local_get(b, 43); w_f64_reinterpret_i64(b);
                w_f64_max(b); w_i64_reinterpret_f64(b); w_local_set(b, 29);
            w_end(b);
            w_local_get(b, 28); w_f64_reinterpret_i64(b); w_local_get(b, 29); w_f64_reinterpret_i64(b); w_f64_gt(b);
            w_if(b, WT_VOID); big_error(b, wm, rt, m, 3, "Invalid fraction digit range"); w_end(b);
        w_end(b);
    w_end(b);
    w_local_get(b, 36); w_f64_reinterpret_i64(b); w_f64_const(b, 1.0); w_f64_ne(b);
    w_if(b, WT_VOID);
        nf_undefined(b, 30); w_i32_eqz(b);
        w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Incompatible rounding options"); w_end(b);
        w_local_get(b, 28); w_local_get(b, 29); w_i64_ne(b);
        w_if(b, WT_VOID); big_error(b, wm, rt, m, 3, "Rounding increment requires fixed precision"); w_end(b);
    w_end(b);
}

fn nf_display(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&) {
    let displays: const u8[:][2] = ["short", "long"];
    nf_choice(b, wm, rt, m, 34, displays[..], 0);
    loc_match(b, wm, rt, m, 33, "compact");
    w_if(b, WT_VOID); w_push_static_str(b, wm, rt, m, "min2"); w_local_set(b, 32);
    w_else(b);
        w_i64_const(b, JS_UNDEF); w_local_set(b, 34); w_push_static_str(b, wm, rt, m, "auto"); w_local_set(b, 32);
    w_end(b);
    intl_get(b, wm, rt, m, "useGrouping", 18);
    w_if(b, WT_VOID);
        w_block(b, WT_VOID);
            w_local_get(b, 18); w_call(b, rt.fn_to_bool); w_i32_eqz(b);
            w_if(b, WT_VOID); w_i64_const(b, JS_FALSE); w_local_set(b, 32); w_br(b, 1); w_end(b);
            w_local_get(b, 18); w_i64_const(b, JS_TRUE); w_i64_eq(b);
            w_if(b, WT_VOID); w_push_static_str(b, wm, rt, m, "always"); w_local_set(b, 32); w_br(b, 1); w_end(b);
            w_local_get(b, 18); rx_string(b, wm, rt, m, 18);
            loc_match(b, wm, rt, m, 18, "true"); loc_match(b, wm, rt, m, 18, "false"); w_i32_or(b); w_br_if(b, 0);
            loc_match(b, wm, rt, m, 18, "auto"); loc_match(b, wm, rt, m, 18, "always"); w_i32_or(b);
            loc_match(b, wm, rt, m, 18, "min2"); w_i32_or(b); w_i32_eqz(b);
            w_if(b, WT_VOID); big_error(b, wm, rt, m, 3, "Invalid grouping option"); w_end(b);
            w_local_get(b, 18); w_local_set(b, 32);
        w_end(b);
    w_end(b);
    let signs: const u8[:][5] = ["auto", "always", "never", "exceptZero", "negative"];
    nf_choice(b, wm, rt, m, 35, signs[..], 0);
}

// Legacy callable constructors use OrdinaryHasInstance, independently of
// Symbol.hasInstance. Only resolvedOptions and the format getter unwrap.
fn nf_chain(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&, create: bool) {
    w_block(b, WT_VOID);
        w_is_objlike_local(b, 1); w_i32_eqz(b); w_br_if(b, 0);
        if create { nf_undefined(b, 4); w_i32_eqz(b); w_br_if(b, 0); }
        else {
            w_local_get(b, 1); w_i32_wrap_i64(b); w_i32_load(b, 0); w_i32_const(b, OK_NUMBER_FORMAT); w_i32_eq(b); w_br_if(b, 0);
        }
        w_local_get(b, 1); w_local_set(b, 18);
        w_loop(b, WT_VOID);
            w_builtin_one(b, rt, BI_OBJ_GET_PROTO, 18, 12); w_local_tee(b, 18); w_i64_const(b, JS_NULL); w_i64_eq(b); w_br_if(b, 1);
            w_local_get(b, 18); w_i32_wrap_i64(b); w_global_get(b, rt.g_nf_proto); w_i32_ne(b); w_br_if(b, 0);
        w_end(b);
        if create {
            w_local_get(b, 1); w_i32_wrap_i64(b); w_local_tee(b, 9); w_i32_load(b, 20); w_i32_const(b, OF_NO_EXT); w_i32_and(b);
            w_local_get(b, 9); w_i64_const(b, TAG_SYM | SYM_INTL_FALLBACK); w_call(b, rt.fn_prop_find_own); w_i32_or(b);
            w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Cannot initialize legacy formatter"); w_end(b);
            w_local_get(b, 9); w_i64_const(b, TAG_SYM | SYM_INTL_FALLBACK); w_local_get(b, 19);
            w_i32_const(b, 0); w_call(b, rt.fn_prop_def_raw); w_local_get(b, 1); w_return(b);
        } else {
            w_local_get(b, 1); w_i64_const(b, TAG_SYM | SYM_INTL_FALLBACK); w_call(b, rt.fn_prop_get); w_local_set(b, 1);
        }
    w_end(b);
}

fn emit_number_format(wm: WasmModule&, rt: RtPlan&, m: Model&) {
    emit_loc_field(wm, rt); emit_nf_decimal(wm, rt, m); emit_nf_round(wm, rt, m); emit_nf_render(wm, rt, m);
    var b: u8[>..] = [];
    w_bi_case(b, BI_NF_SUPPORTED);
        intl_arguments(b, wm, rt, m); intl_match(b, wm, rt, m, 10, true);
    w_end(b);
    w_bi_case(b, BI_NF_CTOR);
        intl_create(b, wm, rt, m, rt.g_nf_proto, OK_NUMBER_FORMAT, 208);
        intl_arguments(b, wm, rt, m);
        nf_locale(b, wm, rt, m); nf_units(b, wm, rt, m); nf_digits(b, wm, rt, m); nf_display(b, wm, rt, m);
        for k in 21 {
            w_local_get(b, 8); w_local_get(b, if k == 0 { 17 } else { k + 19 }); w_i64_store(b, k * 8);
        }
        nf_chain(b, wm, rt, m, true); w_local_get(b, 19); w_return(b);
    w_end(b);
    w_is_op(b, BI_NF_FORMAT); w_is_op(b, BI_NF_RESOLVED); w_i32_or(b);
    w_if(b, WT_VOID); nf_chain(b, wm, rt, m, false); w_end(b);
    w_collection_brand(b, wm, rt, m, OK_NUMBER_FORMAT); rx_load(b, 9, 24, 8);
    w_bi_case(b, BI_NF_RESOLVED);
        w_global_get(b, rt.g_obj_proto); w_call(b, rt.fn_new_obj); w_local_set(b, 19);
        for k in 21 {
            w_local_get(b, 8); w_i64_load(b, k * 8); w_local_set(b, 18);
            nf_undefined(b, 18); w_i32_eqz(b);
            w_if(b, WT_VOID); loc_data_field(b, wm, rt, m, nf_name(k), 18); w_end(b);
        }
        w_local_get(b, 19); w_return(b);
    w_end(b);
    w_bi_case(b, BI_NF_FORMAT); intl_bound(b, wm, rt, m, BI_NF_BOUND, 1); w_end(b);
    for k in 5 { w_local_get(b, k); } w_call(b, rt.fn_nf_render);
    wm_set_func_body(wm, rt.fn_nf, 10, 35, 1, b[..]);
}

// Decimal record: first digit, decimal point relative to that digit,
// significant length, sign, special (1 NaN, 2 infinity), exponent,
// zero flag and minimum fractional display width. Digits are bytes 0..9.
fn emit_nf_decimal(wm: WasmModule&, rt: RtPlan&, m: Model&) {
    var b: u8[>..] = [];
    w_local_get(b, 0); w_i32_const(b, 1); w_call(b, rt.fn_to_prim); w_local_set(b, 0);
    w_i32_const(b, 40); w_call(b, rt.fn_alloc); w_local_set(b, 1);
    w_has_tag_local(b, 0, TAG_BIG);
    w_if(b, WT_VOID);
        w_local_get(b, 0); w_call(b, rt.fn_to_str); w_i32_wrap_i64(b); w_local_set(b, 2);
    w_else(b);
        // Conversion classifies non-finite numbers and validates string
        // syntax. Retain the original decimal digits for string inputs.
        w_local_get(b, 0); w_call(b, rt.fn_to_num); w_local_tee(b, 16); w_local_get(b, 16); w_f64_ne(b);
        w_if(b, WT_VOID); w_local_get(b, 1); w_i32_const(b, 1); w_i32_store(b, 16); w_local_get(b, 1); w_return(b); w_end(b);
        w_local_get(b, 1); w_local_get(b, 16); w_i64_reinterpret_f64(b); w_i64_const(b, 63); w_i64_shr_u(b);
        w_i32_wrap_i64(b); w_i32_store(b, 12);
        w_local_get(b, 16); w_f64_abs(b); w_f64_const(b, 1.0 / 0.0); w_f64_eq(b);
        w_if(b, WT_VOID); w_local_get(b, 1); w_i32_const(b, 2); w_i32_store(b, 16); w_local_get(b, 1); w_return(b); w_end(b);
        w_block(b, WT_VOID);
            w_has_tag_local(b, 0, TAG_STR);
            w_if(b, WT_VOID);
                w_local_get(b, 0); w_i32_wrap_i64(b); w_local_tee(b, 2); w_i32_load(b, 0); w_local_set(b, 4);
                w_trim_bounds(b, rt, 2, 3, 4, 5, true, true);
                w_local_get(b, 3); w_local_get(b, 4); w_i32_lt_u(b);
                w_if(b, WT_VOID);
                    w_local_get(b, 2); w_local_get(b, 3); w_i32_add(b); w_i32_load8_u(b, 9);
                    w_i32_const(b, 32); w_i32_or(b); w_local_set(b, 5);
                    rx_eq(b, 5, 120); rx_eq(b, 5, 98); w_i32_or(b); rx_eq(b, 5, 111); w_i32_or(b); w_i32_eqz(b); w_br_if(b, 2);
                w_end(b);
            w_end(b);
            rx_const(b, 3, 0); rx_const(b, 4, 0);
            w_local_get(b, 16); w_f64_abs(b); w_call(b, rt.fn_num_to_str); w_i32_wrap_i64(b); w_local_set(b, 2);
        w_end(b);
    w_end(b);
    rx_eq(b, 4, 0); w_if(b, WT_VOID); rx_load(b, 2, 0, 4); w_end(b);
    // Headroom for shifts down to the smallest binary64 subnormal, and
    // tail room for a padded integer, a carry, and 100 fraction digits.
    rx_add(b, 4, 1024); w_call(b, rt.fn_alloc); w_i32_const(b, 480); w_i32_add(b); w_local_set(b, 6);
    big_loop(b, 3, 4);
        w_local_get(b, 2); w_local_get(b, 3); w_i32_add(b); w_i32_load8_u(b, 8); w_local_set(b, 5);
        rx_between(b, 5, 48, 57);
        w_if(b, WT_VOID);
            w_local_get(b, 10); w_if(b, WT_VOID);
                w_local_get(b, 11); w_i32_const(b, 100000000); w_i32_lt_u(b);
                w_if(b, WT_VOID);
                    w_local_get(b, 11); w_i32_const(b, 10); w_i32_mul(b); rx_add(b, 5, -48); w_i32_add(b); w_local_set(b, 11);
                w_end(b);
            w_else(b);
                rx_eq(b, 9, 0); w_if(b, WT_VOID); rx_step(b, 7, 1); w_end(b);
                rx_eq(b, 8, 0); rx_eq(b, 5, 48); w_i32_and(b);
                w_if(b, WT_VOID); rx_step(b, 7, -1);
                w_else(b);
                    w_local_get(b, 6); w_local_get(b, 8); w_i32_add(b); rx_add(b, 5, -48); w_i32_store8(b, 0); rx_step(b, 8, 1);
                w_end(b);
            w_end(b);
        w_else(b);
            rx_eq(b, 5, 46); w_if(b, WT_VOID); rx_const(b, 9, 1); w_end(b);
            rx_eq(b, 5, 69); rx_eq(b, 5, 101); w_i32_or(b); w_if(b, WT_VOID); rx_const(b, 10, 1); w_end(b);
            rx_eq(b, 5, 45); w_if(b, WT_VOID);
                w_local_get(b, 10); w_if(b, WT_VOID); rx_const(b, 12, 1);
                w_else(b); w_local_get(b, 1); w_i32_const(b, 1); w_i32_store(b, 12); w_end(b);
            w_end(b);
        w_end(b);
    big_next(b, 3);
    w_local_get(b, 7); w_local_get(b, 11); w_i32_add(b);
    w_local_get(b, 7); w_local_get(b, 11); w_i32_sub(b); rx_eq(b, 12, 0); w_select(b); w_local_set(b, 7);
    rx_eq(b, 8, 0); w_local_get(b, 7); w_i32_const(b, -324); w_i32_lt_s(b); w_i32_or(b);
    w_if(b, WT_VOID);
        rx_const(b, 7, 1); rx_const(b, 8, 1); w_local_get(b, 6); w_i32_const(b, 0); w_i32_store8(b, 0);
    w_end(b);
    w_local_get(b, 7); rx_add(b, 4, 310); w_i32_gt_s(b);
    w_if(b, WT_VOID); w_local_get(b, 1); w_i32_const(b, 2); w_i32_store(b, 16); w_end(b);
    rx_store(b, 1, 0, 6); rx_store(b, 1, 4, 7); rx_store(b, 1, 8, 8);
    w_local_get(b, 1);
    wm_set_func_body(wm, rt.fn_nf_decimal, 15, 0, 1, b[..]);
}

fn nf_opt_int(b: u8[>..]&, record: i64, slot: i64) {
    w_local_get(b, record); w_f64_load(b, slot * 8); w_i32_trunc_sat_f64_u(b);
}

fn nf_opt_is(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&, record: i64, slot: i64, text: const u8[:]) {
    w_local_get(b, record); w_i64_load(b, slot * 8); w_push_static_str(b, wm, rt, m, text); w_call(b, rt.fn_seq);
}

fn nf_scale(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&) {
    w_local_get(b, 2); w_i32_load8_u(b, 0); w_i32_eqz(b);
    w_if(b, WT_VOID); rx_const(b, 21, 1);
    w_else(b);
        nf_opt_is(b, wm, rt, m, 1, 2, "percent"); w_if(b, WT_VOID); rx_step(b, 3, 2); w_end(b);
        nf_opt_is(b, wm, rt, m, 1, 14, "scientific"); w_if(b, WT_VOID); rx_const(b, 20, 1); w_end(b);
        nf_opt_is(b, wm, rt, m, 1, 14, "engineering"); w_if(b, WT_VOID); rx_const(b, 20, 3); w_end(b);
        nf_opt_is(b, wm, rt, m, 1, 14, "compact"); w_if(b, WT_VOID);
            w_local_get(b, 3); w_i32_const(b, 3); w_i32_gt_s(b); w_if(b, WT_VOID);
                w_local_get(b, 1); w_i64_load(b, 168);
                w_i32_const(b, 13); w_i32_const(b, 12); nf_opt_is(b, wm, rt, m, 1, 15, "long"); w_select(b);
                w_call(b, rt.fn_loc_field);
                rx_add(b, 3, -1); w_i32_const(b, 14); w_local_get(b, 3); w_i32_const(b, 15); w_i32_le_s(b); w_select(b);
                w_f64_convert_i32_u(b); w_call(b, rt.fn_num_to_str); w_call(b, rt.fn_loc_join); loc_alias(b, rt, 16);
                w_local_tee(b, 25); w_i64_eqz(b); w_i32_eqz(b);
                w_if(b, WT_VOID);
                    w_local_get(b, 25); w_i32_const(b, 0); w_call(b, rt.fn_loc_field); w_call(b, rt.fn_to_num);
                    w_i32_trunc_sat_f64_u(b); w_local_set(b, 6);
                    w_local_get(b, 0); w_local_get(b, 25); w_i64_store(b, 32);
                    w_local_get(b, 3); w_local_get(b, 6); w_i32_sub(b); w_local_set(b, 3);
                w_end(b);
            w_end(b);
        w_end(b);
        w_local_get(b, 20); w_if(b, WT_VOID);
            rx_add(b, 3, -1); w_f64_convert_i32_s(b); w_local_get(b, 20); w_f64_convert_i32_u(b); w_f64_div(b); w_f64_floor(b);
            w_i32_trunc_sat_f64_s(b); w_local_get(b, 20); w_i32_mul(b); w_local_set(b, 6);
            w_local_get(b, 3); w_local_get(b, 6); w_i32_sub(b); w_local_set(b, 3);
        w_end(b);
    w_end(b);
}

// The unrounded coefficient is in radix ten. All permitted increments
// divide 10^4. A remainder modulo twice the increment also captures the
// parity of the preceding multiple, needed for half-even ties.
fn nf_remainder(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&) {
    w_local_get(b, 2); w_local_get(b, 4); w_i32_add(b); w_local_set(b, 23);
    w_local_get(b, 2); w_local_get(b, 7); w_i32_add(b); w_local_set(b, 16);
    rx_add(b, 16, -5); w_local_set(b, 17);
    big_loop(b, 17, 16);
        w_local_get(b, 11); w_i32_const(b, 10); w_i32_mul(b); w_local_get(b, 17); w_i32_load8_u(b, 0); w_i32_add(b);
        w_local_set(b, 11);
    big_next(b, 17);
    w_local_get(b, 11); w_local_get(b, 8); w_i32_div_u(b); w_i32_const(b, 1); w_i32_and(b); w_local_set(b, 22);
    w_local_get(b, 11); w_local_get(b, 8); w_i32_rem_u(b); w_local_set(b, 11);
    w_local_get(b, 16); w_i32_load8_u(b, 0); w_local_set(b, 12);
    rx_add(b, 16, 1); w_local_set(b, 17);
    w_local_get(b, 2); w_local_get(b, 4); w_i32_add(b); w_local_set(b, 18);
    big_loop(b, 17, 18);
        w_local_get(b, 17); w_i32_load8_u(b, 0); w_local_tee(b, 13); w_br_if(b, 1);
    big_next(b, 17);
    w_local_get(b, 11); w_local_get(b, 12); w_i32_or(b); w_local_get(b, 13); w_i32_or(b);
    w_if(b, WT_VOID);
        w_local_get(b, 11); w_i32_const(b, 10); w_i32_mul(b); w_local_get(b, 12); w_i32_add(b);
        w_local_get(b, 8); w_i32_const(b, 5); w_i32_mul(b); w_i32_sub(b); w_local_set(b, 14);
        w_local_get(b, 13); w_i32_eqz(b); w_i32_eqz(b); rx_eq(b, 14, 0); w_i32_and(b);
        w_if(b, WT_VOID); rx_const(b, 14, 1); w_end(b);
        w_local_get(b, 1); w_i64_load(b, 144); w_local_set(b, 25);
        w_block(b, WT_VOID);
            let modes: const u8[:][4] = ["ceil", "floor", "expand", "trunc"];
            let ties: const u8[:][4] = ["halfCeil", "halfFloor", "halfExpand", "halfTrunc"];
            for k in 4 {
                loc_match(b, wm, rt, m, 25, modes[k]); rx_eq(b, 14, 0); loc_match(b, wm, rt, m, 25, ties[k]);
                w_i32_and(b); w_i32_or(b);
                w_if(b, WT_VOID);
                    if k == 0 { rx_eq(b, 5, 0); w_local_set(b, 19); }
                    if k == 1 { w_local_get(b, 5); w_local_set(b, 19); }
                    if k == 2 { rx_const(b, 19, 1); }
                    w_br(b, 1);
                w_end(b);
            }
            w_local_get(b, 14); w_i32_const(b, 0); w_i32_gt_s(b); rx_eq(b, 14, 0); w_local_get(b, 22);
            w_i32_and(b); w_i32_or(b); w_local_set(b, 19);
        w_end(b);
        w_local_get(b, 19); w_local_get(b, 8); w_i32_mul(b); w_local_get(b, 11); w_i32_sub(b); w_local_set(b, 15);
        w_local_get(b, 16); w_local_set(b, 17);
        w_block(b, WT_VOID); w_loop(b, WT_VOID);
            rx_eq(b, 15, 0); w_br_if(b, 1); rx_step(b, 17, -1);
            w_local_get(b, 17); w_i32_load8_u(b, 0); rx_add(b, 15, 10000); w_i32_add(b); w_local_set(b, 18);
            w_local_get(b, 17); w_local_get(b, 18); w_i32_const(b, 10); w_i32_rem_u(b); w_i32_store8(b, 0);
            w_local_get(b, 18); w_i32_const(b, 10); w_i32_div_u(b); w_i32_const(b, 1000); w_i32_sub(b); w_local_set(b, 15);
            w_br(b, 0);
        w_end(b); w_end(b);
        w_local_get(b, 17); w_local_get(b, 2); w_i32_lt_u(b);
        w_if(b, WT_VOID);
            w_local_get(b, 3); w_local_get(b, 2); w_i32_add(b); w_local_get(b, 17); w_i32_sub(b); w_local_set(b, 3);
            w_local_get(b, 17); w_local_set(b, 2);
        w_end(b);
    w_end(b);
    // Clear discarded digits before the output step pads the coefficient.
    w_local_get(b, 23); w_local_set(b, 18);
    w_local_get(b, 18); w_local_get(b, 16); w_i32_gt_u(b);
    w_if(b, WT_VOID);
        w_local_get(b, 16); w_i32_const(b, 0); w_local_get(b, 18); w_local_get(b, 16); w_i32_sub(b); w_memory_fill(b);
    w_end(b);
    w_block(b, WT_VOID); w_loop(b, WT_VOID);
        w_local_get(b, 16); w_local_get(b, 2); w_i32_le_u(b); w_br_if(b, 1);
        rx_add(b, 16, -1); w_i32_load8_u(b, 0); w_br_if(b, 1); rx_step(b, 16, -1); w_br(b, 0);
    w_end(b); w_end(b);
    w_local_get(b, 16); w_local_get(b, 2); w_i32_le_u(b);
    w_if(b, WT_VOID); rx_const(b, 3, 1); rx_const(b, 4, 1); rx_const(b, 21, 1);
    w_else(b); w_local_get(b, 16); w_local_get(b, 2); w_i32_sub(b); w_local_set(b, 4); w_end(b);
}

fn emit_nf_round(wm: WasmModule&, rt: RtPlan&, m: Model&) {
    var b: u8[>..] = [];
    w_local_get(b, 0); w_i32_load(b, 16); w_if(b, WT_VOID); w_local_get(b, 0); w_return(b); w_end(b);
    for k in 4 { rx_load(b, 0, k * 4, k + 2); }
    nf_scale(b, wm, rt, m);
    nf_opt_int(b, 1, 17); w_local_set(b, 8);
    w_local_get(b, 3); nf_opt_int(b, 1, 10); w_i32_add(b); w_local_set(b, 7);
    w_local_get(b, 1); w_i64_load(b, 96); w_i64_const(b, JS_UNDEF); w_i64_ne(b);
    w_if(b, WT_VOID);
        nf_opt_int(b, 1, 12); w_local_set(b, 9);
        nf_opt_is(b, wm, rt, m, 1, 19, "auto");
        w_local_get(b, 9); w_local_get(b, 7); w_i32_ge_s(b); nf_opt_is(b, wm, rt, m, 1, 19, "morePrecision");
        w_i32_eq(b); w_i32_or(b); w_local_tee(b, 10);
        w_if(b, WT_VOID); w_local_get(b, 9); w_local_set(b, 7); w_end(b);
    w_end(b);
    nf_remainder(b, wm, rt, m);
    w_local_get(b, 20); w_i32_eqz(b); w_i32_eqz(b); w_local_get(b, 3); w_local_get(b, 20); w_i32_gt_s(b); w_i32_and(b);
    w_if(b, WT_VOID);
        w_local_get(b, 6); w_local_get(b, 20); w_i32_add(b); w_local_set(b, 6);
        w_local_get(b, 3); w_local_get(b, 20); w_i32_sub(b); w_local_set(b, 3);
    w_end(b);
    w_local_get(b, 10); w_if(b, WT_I32); nf_opt_int(b, 1, 11); w_local_get(b, 3); w_i32_sub(b);
    w_else(b); nf_opt_int(b, 1, 9); w_end(b); w_local_set(b, 9);
    w_local_get(b, 4); w_local_get(b, 3); w_i32_sub(b); w_local_tee(b, 11); w_local_get(b, 9); w_i32_gt_s(b);
    w_if(b, WT_VOID); w_local_get(b, 11); w_local_set(b, 9); w_end(b);
    w_local_get(b, 9); w_i32_const(b, 0); w_i32_lt_s(b);
    w_local_get(b, 11); w_i32_const(b, 0); w_i32_le_s(b); nf_opt_is(b, wm, rt, m, 1, 20, "stripIfInteger");
    w_i32_and(b); w_i32_or(b); w_if(b, WT_VOID); rx_const(b, 9, 0); w_end(b);
    for k in 3 { rx_store(b, 0, k * 4, k + 2); }
    rx_store(b, 0, 20, 6); rx_store(b, 0, 24, 21); rx_store(b, 0, 28, 9);
    w_local_get(b, 0); wm_set_func_body(wm, rt.fn_nf_round, 23, 1, 0, b[..]);
}

// Accumulator 1 holds the output string or parts array. Both paths use
// exactly the same part boundaries. Parameter 4 is the optional range source.
fn nf_part(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&, kind: const u8[:]) {
    w_local_set(b, 25);
    w_local_get(b, 0);
    w_if(b, WT_VOID);
        w_global_get(b, rt.g_obj_proto); w_call(b, rt.fn_new_obj); w_local_set(b, 26);
        w_local_get(b, 26); w_i32_wrap_i64(b); w_push_static_str(b, wm, rt, m, "type");
        w_push_static_str(b, wm, rt, m, kind); w_i32_const(b, PDF_DEFAULT); w_call(b, rt.fn_prop_def_raw);
        w_local_get(b, 26); w_i32_wrap_i64(b); w_push_static_str(b, wm, rt, m, "value");
        w_local_get(b, 25); w_i32_const(b, PDF_DEFAULT); w_call(b, rt.fn_prop_def_raw);
        w_local_get(b, 4); w_i64_eqz(b); w_i32_eqz(b);
        w_if(b, WT_VOID);
            w_local_get(b, 26); w_i32_wrap_i64(b); w_push_static_str(b, wm, rt, m, "source");
            w_local_get(b, 4); w_i32_const(b, PDF_DEFAULT); w_call(b, rt.fn_prop_def_raw);
        w_end(b);
        w_local_get(b, 1); w_local_get(b, 26); w_call(b, rt.fn_arr_push); w_drop(b);
    w_else(b);
        w_local_get(b, 1); w_local_get(b, 25); w_call(b, rt.fn_str_concat); w_local_set(b, 1);
    w_end(b);
}

fn nf_profile(b: u8[>..]&, rt: const RtPlan&, slot: i64) {
    w_local_get(b, 2); w_i64_load(b, 168); w_i32_const(b, slot); w_call(b, rt.fn_loc_field);
}

fn nf_layout(b: u8[>..]&, slot: i64) {
    w_local_get(b, 5); w_i32_load8_u(b, 8 + slot); w_i32_const(b, 48); w_i32_sub(b);
}

fn nf_literal(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&, s: const u8[:]) {
    w_push_static_str(b, wm, rt, m, s); nf_part(b, wm, rt, m, "literal");
}

fn nf_sign(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&) {
    w_block(b, WT_VOID);
        nf_opt_is(b, wm, rt, m, 2, 16, "never"); w_br_if(b, 0);
        rx_load(b, 3, 24, 6);
        w_local_get(b, 3); w_i32_load(b, 16); w_i32_const(b, 1); w_i32_eq(b); w_local_get(b, 6); w_i32_or(b); w_local_set(b, 6);
        nf_opt_is(b, wm, rt, m, 2, 16, "exceptZero"); w_local_get(b, 6); w_i32_and(b); w_br_if(b, 0);
        w_local_get(b, 3); w_i32_load(b, 12);
        w_if(b, WT_VOID);
            nf_opt_is(b, wm, rt, m, 2, 16, "negative"); w_local_get(b, 6); w_i32_and(b); w_br_if(b, 1);
            nf_opt_is(b, wm, rt, m, 2, 2, "currency");
            w_if(b, WT_VOID);
                nf_opt_is(b, wm, rt, m, 2, 5, "accounting"); nf_layout(b, 3); w_i32_eqz(b); w_i32_and(b);
                w_if(b, WT_VOID); rx_const(b, 23, 1); nf_literal(b, wm, rt, m, "("); w_br(b, 3); w_end(b);
            w_end(b);
            nf_profile(b, rt, 4); nf_part(b, wm, rt, m, "minusSign");
        w_else(b);
            nf_opt_is(b, wm, rt, m, 2, 16, "always"); nf_opt_is(b, wm, rt, m, 2, 16, "exceptZero"); w_i32_or(b);
            w_if(b, WT_VOID); nf_profile(b, rt, 5); nf_part(b, wm, rt, m, "plusSign"); w_end(b);
        w_end(b);
    w_end(b);
}

fn nf_affixes(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&, after: bool) {
    for k in 2 {
        nf_opt_is(b, wm, rt, m, 2, 2, if k == 0 { "currency" } else { "percent" });
        nf_layout(b, 3 + k * 2); if !after { w_i32_eqz(b); } w_i32_and(b);
        w_if(b, WT_VOID);
            nf_layout(b, 4 + k * 2); w_local_set(b, 6);
            if k == 0 {
                w_local_get(b, 2); w_i64_load(b, 24); w_local_set(b, 27);
                nf_opt_is(b, wm, rt, m, 2, 4, "code");
                w_if(b, WT_VOID); rx_const(b, 6, 1);
                w_else(b);
                    nf_profile(b, rt, 1); w_local_get(b, 27); w_call(b, rt.fn_loc_join); loc_alias(b, rt, 15);
                    w_local_tee(b, 28); w_i64_eqz(b); w_if(b, WT_VOID);
                        w_local_get(b, 27); loc_alias(b, rt, 15); w_local_set(b, 28);
                    w_end(b);
                    w_local_get(b, 28); w_i64_eqz(b);
                    w_if(b, WT_VOID); rx_const(b, 6, 1);
                    w_else(b);
                        w_local_get(b, 28); nf_opt_is(b, wm, rt, m, 2, 4, "narrowSymbol"); w_call(b, rt.fn_loc_field); w_local_set(b, 27);
                    w_end(b);
                w_end(b);
            } else { nf_profile(b, rt, 6); w_local_set(b, 27); }
            if after { w_local_get(b, 6); w_if(b, WT_VOID); nf_literal(b, wm, rt, m, " "); w_end(b); }
            w_local_get(b, 27); nf_part(b, wm, rt, m, if k == 0 { "currency" } else { "percentSign" });
            if !after { w_local_get(b, 6); w_if(b, WT_VOID); nf_literal(b, wm, rt, m, " "); w_end(b); }
        w_end(b);
    }
}

// Write [10,11) as localized digits. All ten digits of a CLDR numbering
// system have the same encoded length, including non-BMP systems.
fn nf_run(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&, kind: const u8[:]) {
    w_local_get(b, 11); w_local_get(b, 10); w_i32_sub(b); w_local_get(b, 13); w_i32_mul(b); w_local_tee(b, 14);
    w_call(b, rt.fn_alloc); w_local_tee(b, 15); w_local_set(b, 16);
    big_loop(b, 10, 11);
        w_local_get(b, 16); w_local_get(b, 12); w_local_get(b, 10); w_i32_load8_u(b, 0); w_local_get(b, 13); w_i32_mul(b);
        w_i32_add(b); w_local_get(b, 13); w_memory_copy(b);
        w_local_get(b, 16); w_local_get(b, 13); w_i32_add(b); w_local_set(b, 16);
    big_next(b, 10);
    w_local_get(b, 15); w_local_get(b, 14); w_call(b, rt.fn_str_alloc); nf_part(b, wm, rt, m, kind);
}

fn nf_separator(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&, group: bool) {
    nf_opt_is(b, wm, rt, m, 2, 1, "arab"); nf_opt_is(b, wm, rt, m, 2, 1, "arabext"); w_i32_or(b);
    w_if(b, WT_I64); w_push_static_str(b, wm, rt, m, if group { "٬" } else { "٫" });
    w_else(b); nf_profile(b, rt, if group { 3 } else { 2 }); w_end(b);
    nf_part(b, wm, rt, m, if group { "group" } else { "decimal" });
}

fn nf_mantissa(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&) {
    w_local_get(b, 2); w_i64_load(b, 176); w_i32_wrap_i64(b); w_local_tee(b, 12); w_i32_load(b, 0);
    w_i32_const(b, 10); w_i32_div_u(b); w_local_set(b, 13); rx_step(b, 12, 8);
    rx_load(b, 3, 0, 6); rx_load(b, 3, 4, 7);
    w_local_get(b, 6); w_local_get(b, 7); w_i32_add(b); w_local_set(b, 8);
    nf_opt_int(b, 2, 8); w_local_tee(b, 9); w_local_get(b, 7); w_i32_lt_s(b);
    w_if(b, WT_VOID); w_local_get(b, 7); w_local_set(b, 9); w_end(b);
    w_local_get(b, 8); w_local_get(b, 9); w_i32_sub(b); w_local_tee(b, 10); w_local_set(b, 11);
    nf_layout(b, 0); w_local_set(b, 17); nf_layout(b, 1); w_local_set(b, 18);
    nf_layout(b, 2); w_local_set(b, 19);
    nf_opt_is(b, wm, rt, m, 2, 13, "min2"); w_if(b, WT_VOID); rx_const(b, 19, 2); w_end(b);
    nf_opt_is(b, wm, rt, m, 2, 13, "always"); w_if(b, WT_VOID); rx_const(b, 19, 1); w_end(b);
    w_local_get(b, 2); w_i64_load(b, 104); w_i64_const(b, JS_FALSE); w_i64_ne(b);
    w_local_get(b, 9); w_local_get(b, 17); w_local_get(b, 19); w_i32_add(b); w_i32_ge_u(b); w_i32_and(b);
    w_if(b, WT_VOID);
        // Group from the right, with a possibly different secondary width.
        w_local_get(b, 9); w_local_get(b, 17); w_i32_sub(b); w_i32_const(b, 1); w_i32_sub(b);
        w_local_get(b, 18); w_i32_rem_u(b); w_i32_const(b, 1); w_i32_add(b); w_local_set(b, 20);
        w_loop(b, WT_VOID);
            w_local_get(b, 11); w_local_get(b, 20); w_i32_add(b); w_local_set(b, 11);
            nf_run(b, wm, rt, m, "integer"); nf_separator(b, wm, rt, m, true);
            w_local_get(b, 18); w_local_set(b, 20);
            w_local_get(b, 8); w_local_get(b, 11); w_i32_sub(b); w_local_get(b, 17); w_i32_gt_u(b); w_br_if(b, 0);
        w_end(b);
    w_end(b);
    w_local_get(b, 8); w_local_set(b, 11); nf_run(b, wm, rt, m, "integer");
    w_local_get(b, 3); w_i32_load(b, 28); w_local_tee(b, 9);
    w_if(b, WT_VOID);
        nf_separator(b, wm, rt, m, false);
        w_local_get(b, 8); w_local_get(b, 9); w_i32_add(b); w_local_set(b, 11); nf_run(b, wm, rt, m, "fraction");
    w_end(b);
    nf_opt_is(b, wm, rt, m, 2, 14, "scientific"); nf_opt_is(b, wm, rt, m, 2, 14, "engineering"); w_i32_or(b);
    w_if(b, WT_VOID);
        nf_profile(b, rt, 9); nf_part(b, wm, rt, m, "exponentSeparator");
        rx_load(b, 3, 20, 6); w_local_get(b, 6); w_i32_const(b, 0); w_i32_lt_s(b);
        w_if(b, WT_VOID); nf_profile(b, rt, 4); nf_part(b, wm, rt, m, "exponentMinusSign"); w_end(b);
        w_local_get(b, 6); w_f64_convert_i32_s(b); w_f64_abs(b); w_call(b, rt.fn_num_to_str); nf_part(b, wm, rt, m, "exponentInteger");
    w_end(b);
}

fn emit_nf_render(wm: WasmModule&, rt: RtPlan&, m: Model&) {
    var b: u8[>..] = [];
    nf_profile(b, rt, 0); w_i32_wrap_i64(b); w_local_set(b, 5);
    nf_patterns(b, wm, rt, m); nf_pattern_side(b, wm, rt, m, 29, false, "unit");
    nf_sign(b, wm, rt, m); nf_affixes(b, wm, rt, m, false);
    nf_pattern_side(b, wm, rt, m, 30, false, "compact");
    rx_load(b, 3, 16, 6);
    w_local_get(b, 6); w_if(b, WT_VOID);
        rx_eq(b, 6, 1); w_if(b, WT_VOID); nf_profile(b, rt, 8); nf_part(b, wm, rt, m, "nan");
        w_else(b); nf_profile(b, rt, 7); nf_part(b, wm, rt, m, "infinity"); w_end(b);
    w_else(b); nf_mantissa(b, wm, rt, m); w_end(b);
    nf_pattern_side(b, wm, rt, m, 30, true, "compact");
    nf_affixes(b, wm, rt, m, true);
    w_local_get(b, 23); w_if(b, WT_VOID); nf_literal(b, wm, rt, m, ")"); w_end(b);
    nf_pattern_side(b, wm, rt, m, 29, true, "unit");
    nf_opt_is(b, wm, rt, m, 2, 2, "unit"); w_local_get(b, 29); w_i64_eqz(b); w_i32_and(b);
    w_if(b, WT_VOID);
        nf_literal(b, wm, rt, m, " "); w_local_get(b, 2); w_i64_load(b, 48); nf_part(b, wm, rt, m, "unit");
    w_end(b);
    w_local_get(b, 1); wm_set_func_body(wm, rt.fn_nf_emit, 20, 10, 0, b[..]);

    var r: u8[>..] = [];
    w_local_get(r, 1); w_i32_wrap_i64(r); w_i32_load(r, 24); w_local_set(r, 5);
    w_is_op(r, BI_NF_RANGE); w_is_op(r, BI_NF_RANGE_PARTS); w_i32_or(r);
    w_if(r, WT_VOID); nf_range(r, wm, rt, m); w_end(r);
    w_bi_arg(r, 0); w_call(r, rt.fn_nf_decimal); w_local_get(r, 5); w_call(r, rt.fn_nf_round); w_local_set(r, 6);
    w_is_op(r, BI_NF_PARTS); w_is_op(r, BI_NF_RANGE_PARTS); w_i32_or(r); w_local_tee(r, 7);
    w_local_get(r, 7); w_if(r, WT_I64); w_i32_const(r, 4); w_call(r, rt.fn_new_arr);
    w_else(r); w_push_static_str_atom(r, wm, rt, m, ATOM_EMPTY); w_end(r);
    w_local_get(r, 5); w_local_get(r, 6); w_i64_const(r, 0); w_call(r, rt.fn_nf_emit);
    wm_set_func_body(wm, rt.fn_nf_render, 20, 10, 0, r[..]);
}

// CLDR patterns carry a label and a separating literal on either side
// of the number. Preserve both, including prefixes before the minus sign.
fn nf_pattern_side(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&, pat: i64, suffix: bool, kind: const u8[:]) {
    w_local_get(b, pat); w_i64_eqz(b); w_i32_eqz(b);
    w_if(b, WT_VOID);
        for k in 2 {
            w_local_get(b, pat); w_i32_const(b, if suffix { 2 + k } else { k }); w_call(b, rt.fn_loc_field);
            w_local_tee(b, 31); w_i32_wrap_i64(b); w_i32_load(b, 0);
            w_if(b, WT_VOID);
                w_local_get(b, 31); nf_part(b, wm, rt, m, if (k == 1) == suffix { kind } else { "literal" });
            w_end(b);
        }
    w_end(b);
}

fn nf_patterns(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&) {
    rx_load(b, 3, 0, 6);
    w_local_get(b, 6); w_if(b, WT_VOID);
        w_local_get(b, 6); w_i32_load8_u(b, 0); w_i32_const(b, 1); w_i32_eq(b);
        w_local_get(b, 3); w_i32_load(b, 4); w_i32_const(b, 1); w_i32_eq(b); w_i32_and(b);
        w_local_get(b, 3); w_i32_load(b, 28); w_i32_eqz(b); w_i32_and(b); w_local_set(b, 7);
    w_end(b);
    w_local_get(b, 3); w_i64_load(b, 32); w_local_tee(b, 30); w_i64_eqz(b); w_i32_eqz(b);
    w_if(b, WT_VOID); w_local_get(b, 30); rx_add(b, 7, 1); w_call(b, rt.fn_loc_field); w_local_set(b, 30); w_end(b);
    nf_opt_is(b, wm, rt, m, 2, 2, "unit"); w_if(b, WT_VOID);
        w_block(b, WT_VOID);
            w_local_get(b, 2); w_i64_load(b, 48); loc_alias(b, rt, 13); w_local_tee(b, 31); w_i64_eqz(b); w_br_if(b, 0);
            w_local_get(b, 31); w_i32_wrap_i64(b); w_i32_load8_u(b, 8); w_i32_const(b, 1); w_i32_sub(b); w_local_set(b, 8);
            w_push_static_str(b, wm, rt, m, "u"); w_local_get(b, 2); w_i64_load(b, 168);
            w_i32_const(b, 16); w_i32_const(b, 15); w_i32_const(b, 14);
            nf_opt_is(b, wm, rt, m, 2, 7, "narrow"); w_select(b);
            nf_opt_is(b, wm, rt, m, 2, 7, "long"); w_select(b); w_call(b, rt.fn_loc_field);
            w_call(b, rt.fn_str_concat); loc_alias(b, rt, 17); w_i32_wrap_i64(b);
            w_local_get(b, 8); w_i32_const(b, 1); w_i32_shl(b); w_i32_add(b); w_i32_load16_u(b, 8);
            w_local_tee(b, 8); w_i32_eqz(b); w_br_if(b, 0);
            w_push_static_str(b, wm, rt, m, "p"); w_local_get(b, 8); w_f64_convert_i32_u(b); w_call(b, rt.fn_num_to_str);
            w_call(b, rt.fn_str_concat); loc_alias(b, rt, 18); w_local_get(b, 7); w_call(b, rt.fn_loc_field); w_local_set(b, 29);
        w_end(b);
    w_end(b);
}

fn nf_range_value(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&, part: i64, key: const u8[:]) {
    w_local_get(b, part); w_push_static_str(b, wm, rt, m, key); w_call(b, rt.fn_prop_get);
}

fn nf_range_copy(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&, arr: i64, source: const u8[:]) {
    big_loop(b, 13, 14);
        w_dense_item(b, arr, 13); w_local_set(b, 29);
        w_local_get(b, 0); w_if(b, WT_VOID);
            w_local_get(b, 29); w_i32_wrap_i64(b); w_push_static_str(b, wm, rt, m, "source");
            w_push_static_str(b, wm, rt, m, source); w_i32_const(b, PDF_DEFAULT); w_call(b, rt.fn_prop_def_raw);
            w_local_get(b, 1); w_local_get(b, 29); w_call(b, rt.fn_arr_push); w_drop(b);
        w_else(b);
            w_local_get(b, 1); nf_range_value(b, wm, rt, m, 29, "value"); w_call(b, rt.fn_str_concat); w_local_set(b, 1);
        w_end(b);
    big_next(b, 13);
}

// Partition both endpoints first. Collapse matching affixes, never the
// integer or fraction itself. Equal displays use the approximate pattern.
fn nf_range(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&) {
    for k in 2 { w_bi_arg(b, k); w_local_set(b, 27 + k); }
    nf_undefined(b, 27); nf_undefined(b, 28); w_i32_or(b);
    w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Missing range endpoint"); w_end(b);
    for k in 2 { w_local_get(b, 27 + k); w_call(b, rt.fn_nf_decimal); w_local_set(b, 6 + k); }
    for k in 2 {
        w_local_get(b, 6 + k); w_i32_load(b, 16); w_i32_const(b, 1); w_i32_eq(b);
        w_if(b, WT_VOID); big_error(b, wm, rt, m, 3, "NaN range endpoint"); w_end(b);
        w_i32_const(b, 1); w_i32_const(b, 4); w_call(b, rt.fn_new_arr);
        w_local_get(b, 5); w_local_get(b, 6 + k); w_local_get(b, 5); w_call(b, rt.fn_nf_round);
        w_i64_const(b, 0); w_call(b, rt.fn_nf_emit); w_local_set(b, 27 + k);
        w_arraylike_length(b, wm, rt, m, 27 + k); w_local_set(b, 9 + k);
    }
    w_is_op(b, BI_NF_RANGE_PARTS); w_local_tee(b, 0);
    w_if(b, WT_I64); w_i32_const(b, 8); w_call(b, rt.fn_new_arr);
    w_else(b); w_push_static_str_atom(b, wm, rt, m, ATOM_EMPTY); w_end(b); w_local_set(b, 1);
    w_push_static_str(b, wm, rt, m, "shared"); w_local_set(b, 4);
    for side in 2 {
        rx_const(b, 13, 0);
        big_loop(b, 13, 9);
            w_local_get(b, 13); w_local_get(b, 10); w_i32_ge_u(b); w_br_if(b, 1);
            for k in 2 {
                if side == 0 { w_local_get(b, 13); }
                else { w_local_get(b, 9 + k); rx_add(b, 13, 1); w_i32_sub(b); }
                w_local_set(b, 14); w_dense_item(b, 27 + k, 14); w_local_set(b, 29 + k);
                nf_range_value(b, wm, rt, m, 29 + k, "type"); w_local_set(b, 31 + k);
                nf_range_value(b, wm, rt, m, 29 + k, "value"); w_local_set(b, 33 + k);
            }
            w_local_get(b, 31); w_local_get(b, 32); w_call(b, rt.fn_seq); w_i32_eqz(b); w_br_if(b, 1);
            w_local_get(b, 33); w_local_get(b, 34); w_call(b, rt.fn_seq); w_i32_eqz(b); w_br_if(b, 1);
            loc_match(b, wm, rt, m, 31, "integer"); loc_match(b, wm, rt, m, 31, "fraction"); w_i32_or(b);
            loc_match(b, wm, rt, m, 31, "infinity"); w_i32_or(b);
            w_if(b, WT_VOID); rx_const(b, 8, 1); w_end(b);
            rx_eq(b, 8, 0); w_if(b, WT_VOID); rx_step(b, 11 + side, 1); w_end(b);
        big_next(b, 13);
        if side == 0 {
            w_local_get(b, 13); w_local_get(b, 9); w_i32_eq(b); w_local_get(b, 13); w_local_get(b, 10); w_i32_eq(b); w_i32_and(b);
            w_if(b, WT_VOID);
                w_local_get(b, 5); w_i64_load(b, 168); w_i32_const(b, 10); w_call(b, rt.fn_loc_field);
                nf_part(b, wm, rt, m, "approximatelySign");
                rx_const(b, 13, 0); w_local_get(b, 9); w_local_set(b, 14);
                nf_range_copy(b, wm, rt, m, 27, "shared"); w_local_get(b, 1); w_return(b);
            w_end(b);
            rx_const(b, 8, 0);
        }
    }
    w_local_get(b, 11); w_local_get(b, 12); w_i32_add(b); w_i32_const(b, 1); w_i32_le_u(b);
    w_if(b, WT_VOID); rx_const(b, 11, 0); rx_const(b, 12, 0); w_end(b);
    rx_const(b, 13, 0); w_local_get(b, 11); w_local_set(b, 14);
    nf_range_copy(b, wm, rt, m, 27, "shared");
    w_local_get(b, 9); w_local_get(b, 12); w_i32_sub(b); w_local_set(b, 14);
    nf_range_copy(b, wm, rt, m, 27, "startRange");
    w_local_get(b, 5); w_i64_load(b, 168); w_i32_const(b, 11); w_call(b, rt.fn_loc_field); w_local_set(b, 31);
    loc_match(b, wm, rt, m, 31, "–"); w_if(b, WT_VOID);
        rx_add(b, 14, -1); w_local_set(b, 8); w_dense_item(b, 27, 8); w_local_set(b, 29);
        w_dense_item(b, 28, 11); w_local_set(b, 30);
        for k in 2 {
            nf_range_value(b, wm, rt, m, 29 + k, "type"); w_local_set(b, 32);
            loc_match(b, wm, rt, m, 32, "integer"); loc_match(b, wm, rt, m, 32, "fraction"); w_i32_or(b);
            loc_match(b, wm, rt, m, 32, "infinity"); w_i32_or(b); w_i32_eqz(b);
            w_if(b, WT_VOID); w_push_static_str(b, wm, rt, m, " – "); w_local_set(b, 31); w_end(b);
        }
    w_end(b);
    w_local_get(b, 31); nf_part(b, wm, rt, m, "literal");
    w_local_get(b, 11); w_local_set(b, 13); w_local_get(b, 10); w_local_get(b, 12); w_i32_sub(b); w_local_set(b, 14);
    nf_range_copy(b, wm, rt, m, 28, "endRange");
    w_local_get(b, 10); w_local_set(b, 14); nf_range_copy(b, wm, rt, m, 28, "shared");
    w_local_get(b, 1); w_return(b);
}
