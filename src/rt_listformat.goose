// ECMA-402 list formatting. Collect the iterable before selecting the
// pattern, so abrupt iterator completion has no partial output.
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

fn lf_collect(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&) {
    w_i32_const(b, 4); w_call(b, rt.fn_new_arr); w_local_set(b, 19);
    w_bi_arg(b, 0); w_local_set(b, 15);
    nf_undefined(b, 15); w_i32_eqz(b); w_if(b, WT_VOID);
        w_get_collection_iterator(b, wm, rt, m);
        w_block(b, WT_VOID); w_loop(b, WT_VOID);
            w_collection_step(b, wm, rt, m);
            w_has_tag_local(b, 20, TAG_STR); w_i32_eqz(b); w_if(b, WT_VOID);
                w_block(b, WT_I64); w_try_table_catch(b, WT_VOID, rt.tag_js_exn, 0);
                    w_type_error(b, wm, rt, m, "Expected list of strings");
                w_end(b); w_i64_const(b, JS_UNDEF); w_end(b);
                w_close_on_throw(b, wm, rt, m, 17);
            w_end(b);
            w_local_get(b, 19); w_local_get(b, 20); w_call(b, rt.fn_arr_push); w_drop(b);
            w_br(b, 0);
        w_end(b); w_end(b);
    w_end(b);
    w_arraylike_length(b, wm, rt, m, 19); w_local_set(b, 6);
}

// Each style stores four literal strings. Use the pair for exactly two
// items and the first, interior or last separator for longer lists.
fn lf_separator(b: u8[>..]&, rt: const RtPlan&, pattern: i64, base: i64, index: i64, count: i64) {
    w_local_get(b, pattern); w_local_get(b, base);
    rx_eq(b, count, 2); w_if(b, WT_I32); w_i32_const(b, 0);
    w_else(b);
        w_i32_const(b, 3); w_i32_const(b, 1); w_i32_const(b, 2); rx_eq(b, index, 1); w_select(b);
        rx_add(b, index, 1); w_local_get(b, count); w_i32_eq(b); w_select(b);
    w_end(b); w_i32_add(b); w_call(b, rt.fn_loc_field);
}

fn emit_listformat(wm: WasmModule&, rt: RtPlan&, m: Model&) {
    var b: u8[>..] = [];
    let types: const u8[:][3] = ["conjunction","disjunction","unit"];
    let styles: const u8[:][3] = ["long","short","narrow"];
    let fields: const u8[:][3] = ["locale","type","style"];
    intl_service(b, wm, rt, m, BI_LF_CTOR, rt.g_lf_proto, OK_LF, 40, 23);
        intl_choice(b, wm, rt, m, "type", types[..], 20); intl_default(b, wm, rt, m, 20, types[0]);
        intl_choice(b, wm, rt, m, "style", styles[..], 21); intl_default(b, wm, rt, m, 21, styles[0]);
        for k in 2 {
            w_local_get(b, 8); w_local_get(b, 20 + k); w_i64_store(b, 8 + k * 8);
            for j in 2 {
                loc_match(b, wm, rt, m, 20 + k, if k == 0 { types[j + 1] } else { styles[j + 1] });
                w_if(b, WT_VOID); rx_step(b, 10, (j + 1) * (if k == 0 { 12 } else { 4 })); w_end(b);
            }
        }
        w_local_get(b, 8); w_local_get(b, 17); loc_alias(b, rt, 23); loc_alias(b, rt, 24); w_i64_store(b, 24);
        rx_store(b, 8, 32, 10);
    intl_resolve(b, wm, rt, m, BI_LF_CTOR, OK_LF, fields[..]);
    lf_collect(b, wm, rt, m);
    w_local_get(b, 8); w_i64_load(b, 24); w_local_set(b, 21); rx_load(b, 8, 32, 7);
    w_is_op(b, BI_LF_PARTS); w_local_tee(b, 0);
    w_if(b, WT_I64); w_i32_const(b, 4); w_call(b, rt.fn_new_arr);
    w_else(b); w_push_static_str_atom(b, wm, rt, m, ATOM_EMPTY); w_end(b); w_local_set(b, 1);
    w_i64_const(b, 0); w_local_set(b, 4);
    rx_const(b, 5, 0);
    big_loop(b, 5, 6);
        w_local_get(b, 5); w_if(b, WT_VOID);
            lf_separator(b, rt, 21, 7, 5, 6);
            w_local_tee(b, 22); w_i32_wrap_i64(b); w_i32_load(b, 0);
            w_if(b, WT_VOID); w_local_get(b, 22); nf_part(b, wm, rt, m, "literal"); w_end(b);
        w_end(b);
        w_dense_item(b, 19, 5); nf_part(b, wm, rt, m, "element");
    big_next(b, 5);
    w_local_get(b, 1); wm_set_func_body(wm, rt.fn_lf, 10, 12, 0, b[..]);
}
