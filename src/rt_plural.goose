// ECMA-402 plural rules. The operands are derived from the same rounded
// decimal coefficient as NumberFormat, preserving visible trailing zeros.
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

fn pr_name(k: i64) -> const u8[:] {
    let names: const u8[:][6] = ["zero","one","two","few","many","other"];
    return names[k];
}

// All CLDR moduli divide a million. Retain the low six digits and a
// separate high sentinel so tests against small integers stay exact.
fn pr_operand(b: u8[>..]&, integer: bool) {
    rx_const(b, 9, 0); rx_const(b, 10, 0);
    if integer { w_local_get(b, 4); w_i32_const(b, 0); w_i32_gt_s(b); w_if(b, WT_VOID); }
    big_loop(b, 9, if integer { 4 } else { 6 });
        w_local_get(b, 9);
        if !integer { w_local_get(b, 4); w_i32_add(b); }
        w_local_tee(b, 11); w_local_get(b, 5); w_i32_lt_u(b);
        w_if(b, WT_I32); w_local_get(b, 3); w_local_get(b, 11); w_i32_add(b); w_i32_load8_u(b, 0);
        w_else(b); w_i32_const(b, 0); w_end(b); w_local_set(b, 11);
        w_local_get(b, 10); w_i32_const(b, 10); w_i32_mul(b); w_local_get(b, 11); w_i32_add(b);
        w_local_tee(b, 10); w_i32_const(b, 1000000); w_i32_ge_u(b);
        w_if(b, WT_VOID);
            w_local_get(b, 10); w_i32_const(b, 1000000); w_i32_rem_u(b); w_i32_const(b, 1000000); w_i32_add(b); w_local_set(b, 10);
        w_end(b);
        if !integer {
            w_local_get(b, 11); w_if(b, WT_VOID); rx_store(b, 2, 16, 10); w_end(b);
        }
    big_next(b, 9);
    if integer { w_end(b); }
    rx_store(b, 2, if integer { 4 } else { 12 }, 10);
}

// Each category has one or more alternatives. Each relation in an
// alternative must hold. The operands are n, i, v, f, t and e in order.
fn emit_plural_category(wm: WasmModule&, rt: const RtPlan&) {
    var b: u8[>..] = [];
    w_local_get(b, 0); w_i32_load(b, 16); w_if(b, WT_VOID); w_i32_const(b, 5); w_return(b); w_end(b);
    w_i32_const(b, 24); w_call(b, rt.fn_alloc); w_local_set(b, 2);
    rx_load(b, 0, 0, 3); rx_load(b, 0, 4, 4); rx_load(b, 0, 8, 5); rx_load(b, 0, 28, 6);
    // CLDR applies the exponent before computing i, n, v, f and t.
    // For example, 1.5c6 has i = 1500000 and v = 0.
    rx_load(b, 0, 20, 7); rx_store(b, 2, 20, 7);
    w_local_get(b, 4); w_local_get(b, 7); w_i32_add(b); w_local_set(b, 4);
    w_local_get(b, 6); w_local_get(b, 7); w_i32_sub(b); w_local_tee(b, 6); w_i32_const(b, 0); w_i32_lt_s(b);
    w_if(b, WT_VOID); rx_const(b, 6, 0); w_end(b);
    rx_store(b, 2, 8, 6);
    pr_operand(b, true); pr_operand(b, false);
    rx_load(b, 2, 4, 8); rx_store(b, 2, 0, 8);
    w_loop(b, WT_VOID);
        w_local_get(b, 1); w_i32_load8_u(b, 0); w_local_tee(b, 3); w_i32_const(b, 5); w_i32_eq(b);
        w_if(b, WT_VOID); w_i32_const(b, 5); w_return(b); w_end(b);
        w_local_get(b, 1); w_i32_load8_u(b, 1); w_local_set(b, 4); rx_step(b, 1, 2);
        rx_const(b, 5, 0); rx_const(b, 6, 1);
        big_loop(b, 5, 4);
            w_local_get(b, 2); w_local_get(b, 1); w_i32_load8_u(b, 0); w_local_tee(b, 7); w_i32_add(b);
            w_i32_load(b, 0); w_local_set(b, 8);
            rx_load(b, 1, 3, 9); w_local_get(b, 9); w_if(b, WT_VOID);
                w_local_get(b, 8); w_local_get(b, 9); w_i32_rem_u(b); w_local_set(b, 8);
            w_end(b);
            // A non-integral n cannot be in an integer range.
            rx_eq(b, 7, 0); w_local_get(b, 2); w_i32_load(b, 12); w_i32_eqz(b); w_i32_eqz(b); w_i32_and(b);
            w_if(b, WT_VOID); rx_const(b, 8, -1); w_end(b);
            w_local_get(b, 1); w_i32_load8_u(b, 1); w_local_set(b, 9);
            w_local_get(b, 1); w_i32_load8_u(b, 2); w_local_set(b, 10); rx_step(b, 1, 7);
            rx_const(b, 11, 0); rx_const(b, 12, 0);
            big_loop(b, 11, 10);
                w_local_get(b, 8); w_local_get(b, 1); w_i32_load(b, 0); w_i32_ge_u(b);
                w_local_get(b, 8); w_local_get(b, 1); w_i32_load(b, 4); w_i32_le_u(b); w_i32_and(b);
                w_local_get(b, 12); w_i32_or(b); w_local_set(b, 12); rx_step(b, 1, 8);
            big_next(b, 11);
            w_local_get(b, 12); w_local_get(b, 9); w_i32_ne(b); w_local_get(b, 6); w_i32_and(b); w_local_set(b, 6);
        big_next(b, 5);
        w_local_get(b, 6); w_if(b, WT_VOID); w_local_get(b, 3); w_return(b); w_end(b);
        w_br(b, 0);
    w_end(b);
    w_i32_const(b, 5);
    wm_set_func_body(wm, rt.fn_plural_category, 11, 0, 0, b[..]);
}

fn pr_rule(b: u8[>..]&, rt: const RtPlan&, profile: i64, ordinal: i64) {
    // Two masks and the 6 x 6 range matrix precede the rule keys.
    rx_add(b, profile, 38); w_i64_extend_i32_u(b); w_local_get(b, ordinal); w_call(b, rt.fn_loc_field);
    loc_alias(b, rt, 26); w_i32_wrap_i64(b); w_i32_const(b, 8); w_i32_add(b);
}

fn pr_options(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&) {
    let types: const u8[:][2] = ["cardinal","ordinal"];
    let notations: const u8[:][4] = ["standard","scientific","engineering","compact"];
    let widths: const u8[:][2] = ["short","long"];
    intl_choice(b, wm, rt, m, "type", types[..], 20); intl_default(b, wm, rt, m, 20, "cardinal");
    nf_choice(b, wm, rt, m, 33, notations[..], 0);
    nf_choice(b, wm, rt, m, 34, widths[..], 0);
    loc_match(b, wm, rt, m, 33, "compact"); w_i32_eqz(b);
    w_if(b, WT_VOID); w_i64_const(b, JS_UNDEF); w_local_set(b, 34); w_end(b);
    w_push_static_str(b, wm, rt, m, "decimal"); w_local_set(b, 21);
    nf_digits(b, wm, rt, m);
    for j in 20 {
        w_local_get(b, 8); w_local_get(b, 20 + j); w_i64_store(b, (j + 1) * 8);
    }
    w_local_get(b, 8); w_local_get(b, 17); loc_alias(b, rt, 14); w_i64_store(b, 168);
    w_local_get(b, 17); loc_alias(b, rt, 25); w_i32_wrap_i64(b); w_local_set(b, 6);
    loc_match(b, wm, rt, m, 20, "ordinal"); w_local_set(b, 7);
    w_local_get(b, 8); pr_rule(b, rt, 6, 7); w_i32_store(b, 176);
    w_local_get(b, 8); w_local_get(b, 6); w_local_get(b, 7); w_i32_add(b); w_i32_load8_u(b, 8); w_i32_store(b, 180);
    w_local_get(b, 8); rx_add(b, 6, 10); w_i32_store(b, 184);
}

fn pr_resolved(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&) {
    w_global_get(b, rt.g_obj_proto); w_call(b, rt.fn_new_obj); w_local_set(b, 19);
    let order: i64[14] = [0,1,14,15,8,9,10,11,12,-1,17,18,19,20];
    for k in order {
        if k == -1 {
            w_i32_const(b, 6); w_call(b, rt.fn_new_arr); w_local_set(b, 18);
            for j in 6 {
                w_local_get(b, 8); w_i32_load(b, 180); w_i32_const(b, 1 << j); w_i32_and(b);
                w_if(b, WT_VOID);
                    w_local_get(b, 18); w_push_static_str(b, wm, rt, m, pr_name(j)); w_call(b, rt.fn_arr_push); w_drop(b);
                w_end(b);
            }
            loc_data_field(b, wm, rt, m, "pluralCategories", 18);
        } else {
            w_local_get(b, 8); w_i64_load(b, 8 * k); w_local_set(b, 18);
            nf_undefined(b, 18); w_i32_eqz(b);
            w_if(b, WT_VOID); loc_data_field(b, wm, rt, m, if k == 1 { "type" } else { nf_name(k) }, 18); w_end(b);
        }
    }
    w_local_get(b, 19); w_return(b);
}

fn emit_plural(wm: WasmModule&, rt: RtPlan&, m: Model&) {
    emit_plural_category(wm, rt);
    var b: u8[>..] = [];
    intl_service(b, wm, rt, m, BI_PR_CTOR, rt.g_pr_proto, OK_PR, 192, 25);
        pr_options(b, wm, rt, m); w_local_get(b, 19); w_return(b);
    w_end(b);
    w_collection_brand(b, wm, rt, m, OK_PR); rx_load(b, 9, 24, 8);
    w_bi_case(b, BI_PR_RESOLVED); pr_resolved(b, wm, rt, m); w_end(b);
    w_bi_arg(b, 0); w_local_set(b, 15);
    w_bi_case(b, BI_PR_RANGE);
        w_bi_arg(b, 1); w_local_set(b, 16);
        nf_undefined(b, 15); nf_undefined(b, 16); w_i32_or(b);
        w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Missing range endpoint"); w_end(b);
        for k in 2 { w_local_get(b, 15 + k); w_call(b, rt.fn_nf_decimal); w_local_set(b, 5 + k); }
        for k in 2 {
            w_local_get(b, 5 + k); w_i32_load(b, 16); w_i32_const(b, 1); w_i32_eq(b);
            w_if(b, WT_VOID); big_error(b, wm, rt, m, 3, "NaN range endpoint"); w_end(b);
            w_local_get(b, 5 + k); w_local_get(b, 8); w_call(b, rt.fn_nf_round);
            w_local_get(b, 8); w_i32_load(b, 176); w_call(b, rt.fn_plural_category); w_local_set(b, 5 + k);
        }
        w_local_get(b, 8); w_i32_load(b, 184); w_local_get(b, 5); w_i32_const(b, 6); w_i32_mul(b); w_i32_add(b);
        w_local_get(b, 6); w_i32_add(b); w_i32_load8_u(b, 0); w_local_set(b, 5);
    w_else(b);
        w_local_get(b, 15); w_call(b, rt.fn_to_num); w_call(b, rt.fn_box_f64); w_call(b, rt.fn_nf_decimal);
        w_local_get(b, 8); w_call(b, rt.fn_nf_round); w_local_get(b, 8); w_i32_load(b, 176);
        w_call(b, rt.fn_plural_category); w_local_set(b, 5);
    w_end(b);
    for j in 5 {
        rx_eq(b, 5, j); w_if(b, WT_VOID); w_push_static_str(b, wm, rt, m, pr_name(j)); w_return(b); w_end(b);
    }
    w_push_static_str(b, wm, rt, m, "other");
    wm_set_func_body(wm, rt.fn_pr, 10, 35, 1, b[..]);
}
