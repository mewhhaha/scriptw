// DisplayNames validates identifiers before attempting a localized lookup.
// The canonical identifier is also the fallback when the name is absent.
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

fn dn_code(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&) {
    w_bi_arg(b, 0); rx_string(b, wm, rt, m, 15);
    w_local_get(b, 8); w_i64_load(b, 16); w_local_set(b, 16);
    loc_match(b, wm, rt, m, 16, "language"); w_if(b, WT_VOID);
        w_local_get(b, 15); w_call(b, rt.fn_loc_canon); w_local_tee(b, 15); w_call(b, rt.fn_loc_parts); w_i64_load(b, 8);
        w_local_get(b, 15); w_call(b, rt.fn_seq); w_i32_eqz(b);
        w_if(b, WT_VOID); big_error(b, wm, rt, m, 3, "Language code contains an extension"); w_end(b);
    w_end(b);
    loc_match(b, wm, rt, m, 16, "calendar"); w_if(b, WT_VOID);
        w_local_get(b, 15); w_i32_const(b, 5); w_call(b, rt.fn_loc_option); w_local_set(b, 15);
        w_push_static_str(b, wm, rt, m, "ca"); w_local_get(b, 15); w_call(b, rt.fn_loc_join); loc_alias(b, rt, 2);
        w_local_tee(b, 17); w_i64_eqz(b); w_i32_eqz(b); w_if(b, WT_VOID);
            w_local_get(b, 17); w_i32_wrap_i64(b); w_local_tee(b, 5); w_i32_load(b, 0); w_i32_const(b, 3); w_i32_gt_u(b);
            w_if(b, WT_VOID);
                rx_add(b, 5, 11); w_local_get(b, 5); w_i32_load(b, 0); w_i32_const(b, 3); w_i32_sub(b);
                w_call(b, rt.fn_str_alloc); w_local_set(b, 15);
            w_end(b);
        w_end(b);
    w_end(b);
    loc_match(b, wm, rt, m, 16, "dateTimeField"); w_if(b, WT_VOID);
        let fields: const u8[:][12] = ["era","year","quarter","month","weekOfYear","weekday","day","dayPeriod","hour","minute","second","timeZoneName"];
        w_block(b, WT_VOID);
        for name in fields { loc_match(b, wm, rt, m, 15, name); w_br_if(b, 0); }
        big_error(b, wm, rt, m, 3, "Invalid date-time field");
        w_end(b);
    w_end(b);
    for j in 2 {
        loc_match(b, wm, rt, m, 16, if j == 0 { "script" } else { "region" }); w_if(b, WT_VOID);
            w_local_get(b, 15); w_i32_const(b, 2 + j); w_call(b, rt.fn_loc_option); w_local_set(b, 15);
            if j == 0 {
                w_push_static_str(b, wm, rt, m, "und"); w_local_get(b, 15); w_call(b, rt.fn_loc_join);
                w_call(b, rt.fn_loc_canon); w_call(b, rt.fn_loc_parts); w_i64_load(b, 24); w_local_set(b, 15);
            }
        w_end(b);
    }
    loc_match(b, wm, rt, m, 16, "currency"); w_if(b, WT_VOID);
        w_local_get(b, 15); w_i32_wrap_i64(b); w_local_tee(b, 5); w_i32_load(b, 0); w_i32_const(b, 3); w_i32_ne(b);
        for j in 3 {
            w_local_get(b, 5); w_i32_load8_u(b, 8 + j); w_i32_const(b, 32); w_i32_or(b);
            w_i32_const(b, 97); w_i32_sub(b); w_i32_const(b, 25); w_i32_gt_u(b); w_i32_or(b);
        }
        w_if(b, WT_VOID); big_error(b, wm, rt, m, 3, "Invalid currency code"); w_end(b);
    w_end(b);
    loc_match(b, wm, rt, m, 16, "region"); loc_match(b, wm, rt, m, 16, "currency"); w_i32_or(b);
    w_if(b, WT_VOID);
        w_i32_const(b, BI_STR_TO_UPPER); w_local_get(b, 15); w_local_get(b, 2); w_i32_const(b, 0);
        w_i64_const(b, JS_UNDEF); w_call(b, rt.fn_call_builtin); w_local_set(b, 15);
    w_end(b);
}

fn emit_displaynames(wm: WasmModule&, rt: RtPlan&, m: Model&) {
    var b: u8[>..] = [];
    let styles: const u8[:][3] = ["long","short","narrow"];
    let types: const u8[:][6] = ["language","script","region","calendar","dateTimeField","currency"];
    let fallback: const u8[:][2] = ["code","none"];
    let language: const u8[:][2] = ["dialect","standard"];
    let fields: const u8[:][5] = ["locale","style","type","fallback","languageDisplay"];
    intl_service(b, wm, rt, m, BI_DN_CTOR, rt.g_dn_proto, OK_DN, 48, 29);
        intl_choice(b, wm, rt, m, "style", styles[..], 20); intl_default(b, wm, rt, m, 20, "long");
        intl_choice(b, wm, rt, m, "type", types[..], 21); nf_undefined(b, 21);
        w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Display name type is required"); w_end(b);
        intl_choice(b, wm, rt, m, "fallback", fallback[..], 22); intl_default(b, wm, rt, m, 22, "code");
        intl_choice(b, wm, rt, m, "languageDisplay", language[..], 23); intl_default(b, wm, rt, m, 23, "dialect");
        loc_match(b, wm, rt, m, 21, "language"); w_i32_eqz(b);
        w_if(b, WT_VOID); w_i64_const(b, JS_UNDEF); w_local_set(b, 23); w_end(b);
        for k in 4 { w_local_get(b, 8); w_local_get(b, 20 + k); w_i64_store(b, 8 + 8 * k); }
        w_local_get(b, 8); w_local_get(b, 17); loc_alias(b, rt, 29); w_i64_store(b, 40);
        w_local_get(b, 19); w_return(b);
    w_end(b);
    w_collection_brand(b, wm, rt, m, OK_DN); rx_load(b, 9, 24, 8);
    w_bi_case(b, BI_DN_RESOLVED);
        w_global_get(b, rt.g_obj_proto); w_call(b, rt.fn_new_obj); w_local_set(b, 19);
        for k in 5 {
            w_local_get(b, 8); w_i64_load(b, 8 * k); w_local_set(b, 18);
            nf_undefined(b, 18); w_i32_eqz(b); w_if(b, WT_VOID); loc_data_field(b, wm, rt, m, fields[k], 18); w_end(b);
        }
        w_local_get(b, 19); w_return(b);
    w_end(b);
    dn_code(b, wm, rt, m);
    w_local_get(b, 15); w_local_get(b, 16); w_call(b, rt.fn_loc_join); loc_alias(b, rt, 30); w_local_tee(b, 17); w_i64_eqz(b); w_i32_eqz(b);
    w_if(b, WT_VOID);
        for k in 3 {
            nf_opt_is(b, wm, rt, m, 8, 1, styles[k]); w_if(b, WT_VOID); rx_const(b, 6, k); w_end(b);
        }
        nf_opt_is(b, wm, rt, m, 8, 4, "standard"); w_if(b, WT_VOID); rx_step(b, 6, 3); w_end(b);
        w_local_get(b, 8); w_i64_load(b, 40); w_i32_wrap_i64(b); w_i32_load8_u(b, 8);
        w_i32_const(b, 1); w_i32_sub(b); w_local_set(b, 7);
        w_local_get(b, 17); w_local_get(b, 6); w_local_get(b, 7); w_i32_add(b); w_call(b, rt.fn_loc_field); w_local_tee(b, 18); w_i32_wrap_i64(b);
        w_i32_load(b, 0); w_if(b, WT_VOID); w_local_get(b, 18); w_return(b); w_end(b);
        w_local_get(b, 17); w_local_get(b, 7); w_call(b, rt.fn_loc_field); w_local_tee(b, 18);
        w_i32_wrap_i64(b); w_i32_load(b, 0); w_if(b, WT_VOID); w_local_get(b, 18); w_return(b); w_end(b);
    w_end(b);
    w_local_get(b, 15); w_i64_const(b, JS_UNDEF); nf_opt_is(b, wm, rt, m, 8, 3, "code"); w_select(b);
    wm_set_func_body(wm, rt.fn_dn, 10, 9, 0, b[..]);
}
