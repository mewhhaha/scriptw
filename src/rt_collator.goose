// ECMA-402 Collator. Store resolved options in a private record, never in
// observable properties. The compare getter caches one bound function.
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

const COLL_ACCENT: i64 = 1;
const COLL_CASE: i64 = 2;
const COLL_UPPER: i64 = 4;
const COLL_NUMERIC: i64 = 8;
const COLL_PUNCT: i64 = 16;
const COLL_UMLAUT: i64 = 32;

fn coll_option_bit(b: u8[>..]&, bit: i64) {
    w_if(b, WT_VOID); w_local_get(b, 10); w_i32_const(b, bit); w_i32_or(b); w_local_set(b, 10); w_end(b);
}

fn coll_extensions(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&) {
    // Match whole collation names in the service's space-delimited list.
    w_push_static_str(b, wm, rt, m, " "); w_local_get(b, 17); loc_alias(b, rt, 9);
    w_call(b, rt.fn_str_concat); w_push_static_str(b, wm, rt, m, " "); w_call(b, rt.fn_str_concat); w_local_set(b, 29);
    let fields: i64[3] = [56, 80, 88];
    let keys: const u8[:][3] = ["co", "kf", "kn"];
    let opts: i64[3] = [23, 25, 24];
    for k in 3 {
        let dst = opts[k];
        w_local_get(b, 5); w_i64_load(b, fields[k]); w_local_set(b, 26);
        if k == 0 {
            for j in 2 {
                let v = if j == 0 { 26 } else { dst };
                let none = if j == 0 { 0 } else { JS_UNDEF };
                w_local_get(b, v); w_i64_const(b, none); w_i64_ne(b);
                w_if(b, WT_VOID);
                    w_local_get(b, 29); w_i32_wrap_i64(b);
                    w_push_static_str(b, wm, rt, m, " "); w_local_get(b, v); w_call(b, rt.fn_str_concat);
                    w_push_static_str(b, wm, rt, m, " "); w_call(b, rt.fn_str_concat); w_i32_wrap_i64(b);
                    w_i32_const(b, 0); w_call(b, rt.fn_str_index_of); w_i32_const(b, -1); w_i32_eq(b);
                    loc_match(b, wm, rt, m, 20, "search"); w_i32_or(b);
                    w_if(b, WT_VOID); w_i64_const(b, none); w_local_set(b, v); w_end(b);
                w_end(b);
            }
        }
        w_block(b, WT_VOID);
            w_local_get(b, 26); w_i64_eqz(b); w_br_if(b, 0);
            if k == 1 {
                loc_match(b, wm, rt, m, 26, "upper"); loc_match(b, wm, rt, m, 26, "lower"); w_i32_or(b);
                loc_match(b, wm, rt, m, 26, "false"); w_i32_or(b); w_i32_eqz(b); w_br_if(b, 0);
            }
            w_local_get(b, dst); w_i64_const(b, JS_UNDEF); w_i64_eq(b);
            w_if(b, WT_VOID); w_local_get(b, 26); w_local_set(b, dst); w_end(b);
            w_local_get(b, 26); w_local_get(b, dst);
            if k == 2 { w_i64_ne(b); } else { w_call(b, rt.fn_seq); w_i32_eqz(b); }
            w_br_if(b, 0);
            w_local_get(b, 27); w_push_static_str(b, wm, rt, m, keys[k]); w_call(b, rt.fn_loc_join);
            if k == 2 {
                w_local_get(b, 26); w_i64_const(b, JS_TRUE); w_i64_eq(b);
                w_if(b, WT_I64); w_i64_const(b, 0); w_else(b); w_push_static_str(b, wm, rt, m, "false"); w_end(b);
            } else { w_local_get(b, 26); }
            w_call(b, rt.fn_loc_join); w_local_set(b, 27);
        w_end(b);
    }
    w_local_get(b, 27); w_i64_eqz(b); w_i32_eqz(b);
    w_if(b, WT_VOID);
        w_local_get(b, 17); w_push_static_str(b, wm, rt, m, "u"); w_call(b, rt.fn_loc_join);
        w_local_get(b, 27); w_call(b, rt.fn_loc_join); w_local_set(b, 17);
    w_end(b);
    intl_default(b, wm, rt, m, 23, "default"); intl_default(b, wm, rt, m, 25, "false");
    w_local_get(b, 24); w_i64_const(b, JS_UNDEF); w_i64_eq(b);
    w_if(b, WT_VOID); w_i64_const(b, JS_FALSE); w_local_set(b, 24); w_end(b);
}

fn emit_collator(wm: WasmModule&, rt: RtPlan&, m: Model&) {
    emit_coll_key(wm, rt, m); emit_coll_compare(wm, rt);
    var b: u8[>..] = [];
    w_bi_case(b, BI_COLLATOR_SUPPORTED);
        intl_arguments(b, wm, rt, m); intl_match(b, wm, rt, m, 9, true);
    w_end(b);
    w_bi_case(b, BI_COLLATOR_CTOR);
        intl_create(b, wm, rt, m, rt.g_collator_proto, OK_COLLATOR, 64);
        intl_arguments(b, wm, rt, m);
        let usage: const u8[:][2] = ["sort", "search"];
        intl_choice(b, wm, rt, m, "usage", usage[..], 20); intl_default(b, wm, rt, m, 20, "sort");
        intl_match(b, wm, rt, m, 9, false);
        intl_get(b, wm, rt, m, "collation", 23);
        w_if(b, WT_VOID);
            w_local_get(b, 23); w_i32_const(b, 6); w_call(b, rt.fn_loc_option); w_local_set(b, 23);
        w_end(b);
        intl_boolean(b, wm, rt, m, "numeric", 24);
        let cases: const u8[:][3] = ["upper", "lower", "false"];
        intl_choice(b, wm, rt, m, "caseFirst", cases[..], 25);
        w_local_get(b, 17); w_call(b, rt.fn_loc_parts); w_i64_load(b, 16); w_local_set(b, 28);
        coll_extensions(b, wm, rt, m);
        let senses: const u8[:][4] = ["base", "accent", "case", "variant"];
        intl_choice(b, wm, rt, m, "sensitivity", senses[..], 21); intl_default(b, wm, rt, m, 21, "variant");
        intl_boolean(b, wm, rt, m, "ignorePunctuation", 22);
        w_local_get(b, 22); w_i64_const(b, JS_UNDEF); w_i64_eq(b);
        w_if(b, WT_VOID);
            w_i64_const(b, JS_TRUE); w_i64_const(b, JS_FALSE); loc_match(b, wm, rt, m, 28, "th"); w_select(b); w_local_set(b, 22);
        w_end(b);
        for k in 7 {
            w_local_get(b, 8); w_local_get(b, if k == 0 { 17 } else { 19 + k }); w_i64_store(b, k * 8);
        }
        for k in 4 {
            loc_match(b, wm, rt, m, 21, senses[k]);
            w_if(b, WT_VOID); rx_const(b, 10, k); w_end(b);
        }
        loc_match(b, wm, rt, m, 25, "upper"); coll_option_bit(b, COLL_UPPER);
        w_local_get(b, 24); w_i64_const(b, JS_TRUE); w_i64_eq(b); coll_option_bit(b, COLL_NUMERIC);
        w_local_get(b, 22); w_i64_const(b, JS_TRUE); w_i64_eq(b); coll_option_bit(b, COLL_PUNCT);
        loc_match(b, wm, rt, m, 28, "de"); loc_match(b, wm, rt, m, 20, "search");
        loc_match(b, wm, rt, m, 23, "phonebk"); w_i32_or(b); w_i32_and(b); coll_option_bit(b, COLL_UMLAUT);
        rx_store(b, 8, 56, 10); w_local_get(b, 19); w_return(b);
    w_end(b);
    w_collection_brand(b, wm, rt, m, OK_COLLATOR);
    rx_load(b, 9, 24, 8);
    w_bi_case(b, BI_COLLATOR_RESOLVED);
        let names: const u8[:][7] = ["locale", "usage", "sensitivity", "ignorePunctuation", "collation", "numeric", "caseFirst"];
        w_global_get(b, rt.g_obj_proto); w_call(b, rt.fn_new_obj); w_local_set(b, 19);
        for k in 7 {
            w_local_get(b, 8); w_i64_load(b, 8 * k); w_local_set(b, 18);
            loc_data_field(b, wm, rt, m, names[k], 18);
        }
        w_local_get(b, 19); w_return(b);
    w_end(b);
    w_bi_case(b, BI_COLLATOR_COMPARE); intl_bound(b, wm, rt, m, BI_COLLATOR_BOUND, 2); w_end(b);
    for k in 2 { w_bi_arg(b, k); rx_string(b, wm, rt, m, 15 + k); }
    for k in 2 { w_local_get(b, 15 + k); w_i32_wrap_i64(b); }
    w_local_get(b, 8); w_i32_load(b, 56); w_call(b, rt.fn_collator_cmp); w_f64_convert_i32_s(b); w_call(b, rt.fn_box_f64);
    wm_set_func_body(wm, rt.fn_collator, 10, 15, 0, b[..]);
}

fn coll_flag(b: u8[>..]&, bit: i64) {
    w_local_get(b, 1); w_i32_const(b, bit); w_i32_and(b);
}

fn coll_weight(b: u8[>..]&, val: i64) {
    w_local_get(b, 4); w_i32_const(b, val); w_i32_store(b, 0); rx_step(b, 4, 4);
}

fn coll_digit_run(b: u8[>..]&) {
    // Encode the significant length ahead of the digits. No conversion
    // through Number, including for runs longer than 53 bits of precision.
    w_local_get(b, 5); w_local_set(b, 11);
    rx_const(b, 12, 0);
    big_loop(b, 5, 2);
        rx_at(b, 0, 5); w_i32_load(b, 4); w_local_set(b, 13);
        rx_between(b, 13, 48, 57); w_i32_eqz(b); w_br_if(b, 1);
        rx_eq(b, 13, 48); rx_eq(b, 12, 0); w_i32_and(b);
        w_if(b, WT_VOID); rx_step(b, 11, 1); w_else(b); rx_step(b, 12, 1); w_end(b);
    big_next(b, 5);
    coll_weight(b, 50);
    w_local_get(b, 4); rx_add(b, 12, 2); w_i32_store(b, 0); rx_step(b, 4, 4);
    big_loop(b, 11, 5);
        w_local_get(b, 4); rx_at(b, 0, 11); w_i32_load(b, 4); w_i32_store(b, 0); rx_step(b, 4, 4);
    big_next(b, 11);
    rx_step(b, 5, -1);
}

// Primary weights compare letters, secondary weights distinguish combining
// marks, and tertiary weights distinguish case. Normalization is shared
// with String.prototype.normalize. Zero terminates a key, one a level.
fn emit_coll_key(wm: WasmModule&, rt: RtPlan&, m: Model&) {
    var b: u8[>..] = [];
    w_local_get(b, 0); w_i32_const(b, 1); w_call(b, rt.fn_normalize); w_i32_const(b, 1);
    w_call(b, rt.fn_rx_units); w_local_tee(b, 0); w_i32_load(b, 0); w_local_tee(b, 2);
    w_i32_const(b, 0x3ffffff); w_i32_gt_u(b);
    w_if(b, WT_VOID); big_error(b, wm, rt, m, 3, "Collation input too large"); w_end(b);
    // Primary weights take at most three words per scalar. Each additional
    // level needs at most one more word per scalar.
    w_local_get(b, 2); w_i32_const(b, 20); w_i32_mul(b); w_i32_const(b, 16); w_i32_add(b);
    w_call(b, rt.fn_alloc); w_local_tee(b, 3); w_local_set(b, 4);
    for level in 3 {
        if level != 0 { coll_flag(b, level); w_if(b, WT_VOID); coll_weight(b, 1); }
        rx_const(b, 5, 0);
        big_loop(b, 5, 2);
            rx_at(b, 0, 5); w_i32_load(b, 4); w_local_set(b, 6);
            w_block(b, WT_VOID);
                rx_eq(b, 6, -2); rx_eq(b, 6, 0); w_i32_or(b); w_br_if(b, 0);
                coll_flag(b, COLL_PUNCT); w_if(b, WT_VOID);
                    rx_between(b, 6, 9, 13); rx_between(b, 6, 32, 47); w_i32_or(b);
                    rx_between(b, 6, 58, 64); w_i32_or(b); rx_between(b, 6, 91, 96); w_i32_or(b);
                    rx_between(b, 6, 123, 126); w_i32_or(b); rx_between(b, 6, 0x2000, 0x206f); w_i32_or(b);
                    w_br_if(b, 1);
                w_end(b);
                w_local_get(b, 6); w_lazy_table(b, rt, rt.case_table, rt.uc_context); w_call(b, rt.fn_unicode_lookup);
                w_i32_const(b, 8); w_i32_shr_u(b); w_local_set(b, 7);
                if level == 1 {
                    w_local_get(b, 4); rx_add(b, 6, 3); w_i32_const(b, 2); w_local_get(b, 7); w_select(b);
                    w_i32_store(b, 0); rx_step(b, 4, 4);
                } else {
                    if level == 0 {
                        coll_flag(b, COLL_UMLAUT); w_if(b, WT_VOID);
                            rx_eq(b, 6, 0x308); rx_eq(b, 9, 97); rx_eq(b, 9, 111); w_i32_or(b);
                            rx_eq(b, 9, 117); w_i32_or(b); w_i32_and(b);
                            w_if(b, WT_VOID); coll_weight(b, 103); w_end(b);
                        w_end(b);
                    }
                    w_local_get(b, 7); w_br_if(b, 0);
                    w_local_get(b, 6); w_lazy_table(b, rt, rt.case_table, rt.uc_lower); w_call(b, rt.fn_unicode_lookup); w_local_tee(b, 8);
                    w_i32_const(b, 0x110000); w_i32_ge_s(b); w_if(b, WT_VOID); rx_const(b, 8, 0); w_end(b);
                    w_local_get(b, 6); w_local_get(b, 8); w_i32_add(b); w_local_set(b, 9);
                    if level == 0 {
                        coll_flag(b, COLL_NUMERIC); w_if(b, WT_VOID);
                            rx_between(b, 6, 48, 57);
                            w_if(b, WT_VOID); coll_digit_run(b); w_br(b, 2); w_end(b);
                        w_end(b);
                        w_local_get(b, 4); rx_add(b, 9, 2); w_i32_store(b, 0);
                    } else {
                        w_local_get(b, 4); rx_eq(b, 8, 0); coll_flag(b, COLL_UPPER); w_i32_eqz(b);
                        w_i32_xor(b); w_i32_const(b, 2); w_i32_add(b); w_i32_store(b, 0);
                    }
                    rx_step(b, 4, 4);
                }
            w_end(b);
        big_next(b, 5);
        if level != 0 { w_end(b); }
    }
    coll_weight(b, 0); w_local_get(b, 3);
    wm_set_func_body(wm, rt.fn_collator_key, 12, 0, 0, b[..]);
}

fn emit_coll_compare(wm: WasmModule&, rt: const RtPlan&) {
    var b: u8[>..] = [];
    // ASCII letters weigh as much as their lower case, all other characters
    // as much as their code. The first difference in case breaks a tie.
    // 3 and 4 are positions, 5 ends the shorter text, 6 and 7 characters,
    // 8 the difference in case.
    w_block(b, WT_VOID);
        w_local_get(b, 2); w_i32_const(b, COLL_NUMERIC | COLL_PUNCT); w_i32_and(b); w_br_if(b, 0);
        for k in 2 { w_local_get(b, k); w_call(b, rt.fn_ascii); w_i32_eqz(b); w_br_if(b, 0); }
        w_local_get(b, 0); w_local_set(b, 3); w_local_get(b, 1); w_local_set(b, 4); rx_const(b, 8, 0);
        rx_load(b, 0, 0, 6); rx_load(b, 1, 0, 7);
        w_local_get(b, 0); w_local_get(b, 6); w_local_get(b, 7); w_local_get(b, 6); w_local_get(b, 7); w_i32_lt_u(b); w_select(b);
        w_i32_add(b); w_local_set(b, 5);
        w_block(b, WT_VOID); w_loop(b, WT_VOID);
            w_local_get(b, 3); w_local_get(b, 5); w_i32_ge_u(b); w_br_if(b, 1);
            for k in 2 {
                w_local_get(b, 3 + k); w_i32_load8_u(b, 8); w_local_tee(b, 6 + k);
                // The general path ignores this character.
                w_i32_eqz(b); w_br_if(b, 2);
                rx_step(b, 3 + k, 1);
            }
            w_local_get(b, 6); w_local_get(b, 7); w_i32_eq(b); w_br_if(b, 0);
            for k in 2 {
                w_local_get(b, 6 + k); w_i32_const(b, 32);
                w_local_get(b, 6 + k); w_i32_const(b, 65); w_i32_sub(b); w_i32_const(b, 26); w_i32_lt_u(b); w_i32_mul(b); w_i32_add(b);
            }
            w_local_get(b, 8); w_local_get(b, 7); w_local_get(b, 6); w_i32_sub(b); w_local_get(b, 8); w_select(b); w_local_set(b, 8);
            w_local_set(b, 7); w_local_tee(b, 6); w_local_get(b, 7); w_i32_eq(b); w_br_if(b, 0);
            w_i32_const(b, -1); w_i32_const(b, 1); w_local_get(b, 6); w_local_get(b, 7); w_i32_lt_u(b); w_select(b); w_return(b);
        w_end(b); w_end(b);
        rx_load(b, 0, 0, 6); rx_load(b, 1, 0, 7);
        w_local_get(b, 6); w_local_get(b, 7); w_i32_ne(b);
        w_if(b, WT_VOID);
            w_local_get(b, 4); w_local_get(b, 3); w_local_get(b, 6); w_local_get(b, 7); w_i32_lt_u(b); w_select(b);
            w_i32_load8_u(b, 8); w_i32_eqz(b); w_br_if(b, 1);
            w_i32_const(b, -1); w_i32_const(b, 1); w_local_get(b, 6); w_local_get(b, 7); w_i32_lt_u(b); w_select(b); w_return(b);
        w_end(b);
        w_local_get(b, 2); w_i32_const(b, COLL_CASE); w_i32_and(b); w_i32_eqz(b); w_local_get(b, 8); w_i32_eqz(b); w_i32_or(b);
        w_if(b, WT_VOID); w_i32_const(b, 0); w_return(b); w_end(b);
        // A lower case letter has the larger code. It comes first unless the
        // options say otherwise.
        w_i32_const(b, 1); w_i32_const(b, -1);
        w_local_get(b, 8); w_i32_const(b, 0); w_i32_gt_s(b);
        w_local_get(b, 2); w_i32_const(b, COLL_UPPER); w_i32_and(b); w_i32_eqz(b); w_i32_eq(b);
        w_select(b); w_return(b);
    w_end(b);
    for k in 2 {
        w_local_get(b, k); w_local_get(b, 2); w_call(b, rt.fn_collator_key); w_local_set(b, k);
    }
    w_loop(b, WT_VOID);
        rx_load(b, 0, 0, 3); rx_load(b, 1, 0, 4);
        w_local_get(b, 3); w_local_get(b, 4); w_i32_ne(b);
        w_if(b, WT_VOID);
            w_i32_const(b, -1); w_i32_const(b, 1); w_local_get(b, 3); w_local_get(b, 4); w_i32_lt_u(b);
            w_select(b); w_return(b);
        w_end(b);
        rx_step(b, 0, 4); rx_step(b, 1, 4); w_local_get(b, 3); w_br_if(b, 0);
    w_end(b);
    w_i32_const(b, 0); wm_set_func_body(wm, rt.fn_collator_cmp, 6, 0, 0, b[..]);
}
