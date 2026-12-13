// Shared ECMA-402 built-ins. Time zone enumeration and Temporal use the
// same table of primary identifiers, independently of transition sharing.
import model;
import wasm_enc;
import rt_layout;
import rt_core;
import rt_obj;
import rt_bigint;
import rt_calendar;
import intl_data;
import zone_data;

fn intl_values(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&, key: const u8[:], values: const u8[:]) {
    w_local_get(b, 15); w_push_static_str(b, wm, rt, m, key); w_call(b, rt.fn_seq);
    w_if(b, WT_VOID);
        let start = rt_static_str(wm, rt, m, values) + 8;
        w_i32_const(b, start); w_local_tee(b, 5); w_local_set(b, 6);
        w_loop(b, WT_VOID);
            w_local_get(b, 6); w_i32_const(b, start + values.len); w_i32_eq(b);
            w_local_get(b, 6); w_i32_load8_u(b, 0); w_i32_const(b, 32); w_i32_eq(b); w_i32_or(b);
            w_if(b, WT_VOID);
                w_local_get(b, 19); w_local_get(b, 5); w_local_get(b, 6); w_local_get(b, 5); w_i32_sub(b);
                w_call(b, rt.fn_str_alloc); w_call(b, rt.fn_arr_push); w_drop(b);
                w_local_get(b, 6); w_i32_const(b, 1); w_i32_add(b); w_local_set(b, 5);
            w_end(b);
            w_local_get(b, 6); w_i32_const(b, 1); w_i32_add(b); w_local_tee(b, 6);
            w_i32_const(b, start + values.len); w_i32_le_u(b); w_br_if(b, 0);
        w_end(b);
        w_local_get(b, 19); w_return(b);
    w_end(b);
}

fn emit_intl_methods(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&) {
    w_local_get(b, 0); w_i32_const(b, BI_LOCALE_CTOR); w_i32_sub(b); w_i32_const(b, BI_LOCALE_LAST - BI_LOCALE_CTOR); w_i32_le_u(b);
    w_if(b, WT_VOID); for i in 5 { w_local_get(b, i); } w_call(b, rt.fn_locale); w_return(b); w_end(b);
    w_bi_case(b, BI_INTL_CANON); w_bi_arg(b, 0); w_call(b, rt.fn_loc_list); w_return(b); w_end(b);
    w_bi_case(b, BI_INTL_VALUES);
        w_bi_arg(b, 0); w_i32_const(b, 2); w_call(b, rt.fn_to_prim); w_local_set(b, 15);
        w_has_tag_local(b, 15, TAG_SYM); w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Unexpected symbol"); w_end(b);
        w_local_get(b, 15); w_call(b, rt.fn_to_str); w_local_set(b, 15);
        w_i32_const(b, 16); w_call(b, rt.fn_new_arr); w_local_set(b, 19);
        w_local_get(b, 15); w_push_static_str(b, wm, rt, m, "timeZone"); w_call(b, rt.fn_seq);
        w_if(b, WT_VOID);
            w_i32_const(b, 0); w_local_set(b, 5);
            w_loop(b, WT_VOID);
                // UTC has the first code but sorts after most other names.
                w_local_get(b, 5); w_i32_const(b, ZONE_UTC_RANK); w_i32_eq(b);
                w_if(b, WT_I32); w_i32_const(b, 1440);
                w_else(b);
                    w_local_get(b, 5); w_i32_const(b, 1440); w_i32_add(b);
                    w_local_get(b, 5); w_i32_const(b, ZONE_UTC_RANK); w_i32_lt_u(b); w_i32_add(b);
                w_end(b);
                w_local_tee(b, 6); w_call(b, rt.fn_zone_primary); w_local_get(b, 6); w_i32_eq(b);
                w_if(b, WT_VOID);
                    w_local_get(b, 19); w_local_get(b, 6); w_call(b, rt.fn_zone_name); w_call(b, rt.fn_arr_push); w_drop(b);
                w_end(b);
                w_local_get(b, 5); w_i32_const(b, 1); w_i32_add(b); w_local_tee(b, 5);
                w_i32_const(b, ZONE_COUNT); w_i32_lt_u(b); w_br_if(b, 0);
            w_end(b);
            w_local_get(b, 19); w_return(b);
        w_end(b);
        w_local_get(b, 15); w_push_static_str(b, wm, rt, m, "calendar"); w_call(b, rt.fn_seq);
        w_if(b, WT_VOID);
            let order: i64[CAL_COUNT] = [CAL_BUDDHIST, CAL_CHINESE, CAL_COPTIC, CAL_DANGI, CAL_ETHIOAA, CAL_ETHIOPIC,
                CAL_GREGORY, CAL_HEBREW, CAL_INDIAN, CAL_CIVIL, CAL_TBLA, CAL_UMALQURA, CAL_ISO, CAL_JAPANESE, CAL_PERSIAN, CAL_ROC];
            for id in order {
                w_local_get(b, 19); w_push_static_str(b, wm, rt, m, calendar_name(id)); w_call(b, rt.fn_arr_push); w_drop(b);
            }
            w_local_get(b, 19); w_return(b);
        w_end(b);
        intl_values(b, wm, rt, m, "currency", INTL_CURRENCY);
        intl_values(b, wm, rt, m, "collation", INTL_COLLATION);
        intl_values(b, wm, rt, m, "unit", INTL_UNIT);
        intl_values(b, wm, rt, m, "numberingSystem", INTL_NUMBERINGSYSTEM);
        big_error(b, wm, rt, m, 3, "Unknown internationalization key");
    w_end(b);
}
