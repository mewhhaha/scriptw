// Shared ECMA-402 built-ins. Time zone enumeration and Temporal use the
// same table of primary identifiers, independently of transition sharing.
import model;
import wasm_enc;
import rt_layout;
import rt_core;
import rt_obj;
import rt_bigint;
import rt_calendar;
import rt_regex;
import rt_locale;
import rt_collection;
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
    w_is_op(b, BI_DATE_LOCALE); w_is_op(b, BI_DATE_LOCALE_DATE); w_i32_or(b); w_is_op(b, BI_DATE_LOCALE_TIME); w_i32_or(b);
    w_is_op(b, BI_INSTANT_LOCALE); w_i32_or(b); w_is_op(b, BI_ZONE_LOCALE); w_i32_or(b);
    for k in 5 { w_is_op(b, BI_PLAIN_LOCALE + k * PLAIN_STRIDE); w_i32_or(b); }
    w_if(b, WT_VOID); for i in 5 { w_local_get(b, i); } w_call(b, rt.fn_dtf); w_return(b); w_end(b);
    w_local_get(b, 0); w_i32_const(b, BI_LF_CTOR); w_i32_sub(b); w_i32_const(b, BI_LF_PARTS - BI_LF_CTOR); w_i32_le_u(b);
    w_if(b, WT_VOID); for i in 5 { w_local_get(b, i); } w_call(b, rt.fn_lf); w_return(b); w_end(b);
    w_local_get(b, 0); w_i32_const(b, BI_PR_CTOR); w_i32_sub(b); w_i32_const(b, BI_PR_RANGE - BI_PR_CTOR); w_i32_le_u(b);
    w_if(b, WT_VOID); for i in 5 { w_local_get(b, i); } w_call(b, rt.fn_pr); w_return(b); w_end(b);
    w_local_get(b, 0); w_i32_const(b, BI_RTF_CTOR); w_i32_sub(b); w_i32_const(b, BI_RTF_PARTS - BI_RTF_CTOR); w_i32_le_u(b);
    w_if(b, WT_VOID); for i in 5 { w_local_get(b, i); } w_call(b, rt.fn_rtf); w_return(b); w_end(b);
    w_bi_case(b, BI_DURATION_LOCALE);
        for i in 5 { w_local_get(b, i); } w_call(b, rt.fn_df); w_return(b);
    w_end(b);
    w_local_get(b, 0); w_i32_const(b, BI_DF_CTOR); w_i32_sub(b); w_i32_const(b, BI_DF_PARTS - BI_DF_CTOR); w_i32_le_u(b);
    w_if(b, WT_VOID); for i in 5 { w_local_get(b, i); } w_call(b, rt.fn_df); w_return(b); w_end(b);
    w_local_get(b, 0); w_i32_const(b, BI_DN_CTOR); w_i32_sub(b); w_i32_const(b, BI_DN_OF - BI_DN_CTOR); w_i32_le_u(b);
    w_if(b, WT_VOID); for i in 5 { w_local_get(b, i); } w_call(b, rt.fn_dn); w_return(b); w_end(b);
    w_local_get(b, 0); w_i32_const(b, BI_SEG_CTOR); w_i32_sub(b); w_i32_const(b, BI_SEG_NEXT - BI_SEG_CTOR); w_i32_le_u(b);
    w_if(b, WT_VOID); for i in 5 { w_local_get(b, i); } w_call(b, rt.fn_seg); w_return(b); w_end(b);
    w_local_get(b, 0); w_i32_const(b, BI_DTF_CTOR); w_i32_sub(b); w_i32_const(b, BI_DTF_RANGE_PARTS - BI_DTF_CTOR); w_i32_le_u(b);
    w_if(b, WT_VOID); for i in 5 { w_local_get(b, i); } w_call(b, rt.fn_dtf); w_return(b); w_end(b);
    w_local_get(b, 0); w_i32_const(b, BI_NF_CTOR); w_i32_sub(b); w_i32_const(b, BI_NF_RANGE_PARTS - BI_NF_CTOR); w_i32_le_u(b);
    w_if(b, WT_VOID); for i in 5 { w_local_get(b, i); } w_call(b, rt.fn_nf); w_return(b); w_end(b);
    w_local_get(b, 0); w_i32_const(b, BI_COLLATOR_CTOR); w_i32_sub(b); w_i32_const(b, BI_COLLATOR_BOUND - BI_COLLATOR_CTOR); w_i32_le_u(b);
    w_if(b, WT_VOID); for i in 5 { w_local_get(b, i); } w_call(b, rt.fn_collator); w_return(b); w_end(b);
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

// Services reserve 15 for the canonical locale list, 16 for options, 17
// for the matched base name and 5 for the requested locale's parts.
fn intl_arguments(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&) {
    w_bi_arg(b, 0); w_call(b, rt.fn_loc_list); w_local_set(b, 15);
    w_bi_arg(b, 1); w_local_tee(b, 16); w_i64_const(b, JS_NULL); w_i64_eq(b);
    w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Invalid Intl options"); w_end(b);
    w_local_get(b, 16); w_i64_const(b, JS_UNDEF); w_i64_eq(b);
    w_if(b, WT_VOID); w_i32_const(b, 0); w_call(b, rt.fn_new_obj); w_local_set(b, 16); w_end(b);
}

fn intl_get(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&, key: const u8[:], dst: i64) {
    w_local_get(b, 16); w_push_static_str(b, wm, rt, m, key); w_call(b, rt.fn_prop_get);
    w_local_tee(b, dst); w_i64_const(b, JS_UNDEF); w_i64_ne(b);
}

fn intl_choice(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&, key: const u8[:], choices: const u8[:][:], dst: i64) {
    intl_get(b, wm, rt, m, key, dst);
    w_if(b, WT_VOID);
        w_local_get(b, dst); rx_string(b, wm, rt, m, dst);
        w_block(b, WT_VOID);
        for choice in choices {
            loc_match(b, wm, rt, m, dst, choice); w_br_if(b, 0);
        }
        big_error(b, wm, rt, m, 3, "Invalid Intl option");
        w_end(b);
    w_end(b);
}

fn intl_boolean(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&, key: const u8[:], dst: i64) {
    intl_get(b, wm, rt, m, key, dst);
    w_if(b, WT_VOID);
        w_i64_const(b, JS_TRUE); w_i64_const(b, JS_FALSE); w_local_get(b, dst); w_call(b, rt.fn_to_bool);
        w_select(b); w_local_set(b, dst);
    w_end(b);
}

fn intl_default(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&, value: i64, fallback: const u8[:]) {
    w_local_get(b, value); w_i64_const(b, JS_UNDEF); w_i64_eq(b);
    w_if(b, WT_VOID); w_push_static_str(b, wm, rt, m, fallback); w_local_set(b, value); w_end(b);
}

fn intl_match(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&, group: i64, supported: bool) {
    let choices: const u8[:][2] = ["lookup", "best fit"];
    intl_choice(b, wm, rt, m, "localeMatcher", choices[..], 18);
    if supported { w_i32_const(b, 4); w_call(b, rt.fn_new_arr); w_local_set(b, 19); }
    w_arraylike_length(b, wm, rt, m, 15); w_local_set(b, 6);
    w_i32_const(b, 0); w_local_set(b, 7);
    big_loop(b, 7, 6);
        w_local_get(b, 15); w_local_get(b, 7); w_f64_convert_i32_u(b); w_call(b, rt.fn_box_f64);
        w_call(b, rt.fn_prop_get); w_local_tee(b, 18); w_call(b, rt.fn_loc_parts); w_local_tee(b, 5);
        w_i64_load(b, 8); w_i32_const(b, group); w_call(b, rt.fn_loc_lookup); w_local_tee(b, 17);
        w_i64_eqz(b); w_i32_eqz(b);
        if supported {
            w_if(b, WT_VOID); w_local_get(b, 19); w_local_get(b, 18); w_call(b, rt.fn_arr_push); w_drop(b); w_end(b);
        } else { w_br_if(b, 1); }
    big_next(b, 7);
    if supported {
        w_local_get(b, 19); w_return(b);
    } else {
        w_local_get(b, 17); w_i64_eqz(b);
        w_if(b, WT_VOID);
            w_push_static_str(b, wm, rt, m, "en-US"); w_local_tee(b, 17); w_call(b, rt.fn_loc_parts); w_local_set(b, 5);
        w_end(b);
    }
}

fn intl_create(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&, proto: i64, kind: i64, size: i64) {
    w_global_get(b, proto); w_local_set(b, 9);
    w_local_get(b, 4); w_i64_const(b, JS_UNDEF); w_i64_ne(b);
    w_if(b, WT_VOID);
        w_local_get(b, 4); w_push_static_str_atom(b, wm, rt, m, ATOM_PROTOTYPE); w_call(b, rt.fn_prop_get); w_local_set(b, 18);
        w_is_objlike_local(b, 18); w_if(b, WT_VOID); w_local_get(b, 18); w_i32_wrap_i64(b); w_local_set(b, 9); w_end(b);
    w_end(b);
    w_local_get(b, 9); w_call(b, rt.fn_new_obj); w_local_tee(b, 19); w_i32_wrap_i64(b); w_local_tee(b, 9);
    w_i32_const(b, kind); w_i32_store(b, 0);
    w_local_get(b, 9); w_i32_const(b, size); w_call(b, rt.fn_alloc); w_local_tee(b, 8); w_i32_store(b, 24);
}

fn intl_bound(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&, op: i64, arity: i64) {
    w_local_get(b, 9); w_i64_load(b, 32); w_local_tee(b, 19); w_i64_eqz(b);
    w_if(b, WT_VOID);
        w_i32_const(b, 0); w_i32_const(b, 0); w_i32_const(b, arity); w_i32_const(b, op);
        w_call(b, rt.fn_new_fn); w_local_tee(b, 19); w_i32_wrap_i64(b); w_local_tee(b, 10);
        w_i32_const(b, OF_NO_CTOR); w_i32_store(b, 20);
        w_local_get(b, 10); w_local_get(b, 1); w_i64_store(b, 40);
        w_local_get(b, 10); w_push_static_str_atom(b, wm, rt, m, ATOM_NAME);
        w_push_static_str_atom(b, wm, rt, m, ATOM_EMPTY); w_i32_const(b, PDF_CONFIG); w_call(b, rt.fn_prop_def_raw);
        w_local_get(b, 9); w_local_get(b, 19); w_i64_store(b, 32);
    w_end(b);
    w_local_get(b, 19); w_return(b);
}

fn w_locale_number(b: u8[>..]&, rt: const RtPlan&, value: i64) {
    w_bi_arg(b, 0); w_local_set(b, 17); w_bi_arg(b, 1); w_local_set(b, 18);
    w_builtin_pair(b, rt, BI_NF_CTOR, 17, 18, 5); w_local_set(b, 19);
    w_global_get(b, rt.g_arg_sp); w_local_tee(b, 5); w_local_get(b, value); w_i64_store(b, 0);
    w_local_get(b, 5); w_i32_const(b, 8); w_i32_add(b); w_global_set(b, rt.g_arg_sp);
    w_i32_const(b, BI_NF_BOUND); w_local_get(b, 19); w_local_get(b, 5); w_i32_const(b, 1); w_i64_const(b, JS_UNDEF);
    w_call(b, rt.fn_nf_render); w_local_get(b, 5); w_global_set(b, rt.g_arg_sp); w_return(b);
}

// Legacy callable constructors use OrdinaryHasInstance, independently of
// Symbol.hasInstance. Only resolvedOptions and the format getter unwrap.
fn intl_chain(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&, create: bool, kind: i64, proto: i64) {
    w_block(b, WT_VOID);
        w_is_objlike_local(b, 1); w_i32_eqz(b); w_br_if(b, 0);
        if create { nf_undefined(b, 4); w_i32_eqz(b); w_br_if(b, 0); }
        else {
            w_local_get(b, 1); w_i32_wrap_i64(b); w_i32_load(b, 0); w_i32_const(b, kind); w_i32_eq(b); w_br_if(b, 0);
        }
        w_local_get(b, 1); w_local_set(b, 18);
        w_loop(b, WT_VOID);
            w_builtin_one(b, rt, BI_OBJ_GET_PROTO, 18, 12); w_local_tee(b, 18); w_i64_const(b, JS_NULL); w_i64_eq(b); w_br_if(b, 1);
            w_local_get(b, 18); w_i32_wrap_i64(b); w_global_get(b, proto); w_i32_ne(b); w_br_if(b, 0);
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

// Services introduced after the legacy callable constructors take
// options through GetOptionsObject, without boxing primitive values.
fn intl_service(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&, op: i64, proto: i64, kind: i64, size: i64, group: i64) {
    w_bi_case(b, op + 1);
        intl_arguments(b, wm, rt, m); intl_match(b, wm, rt, m, group, true);
    w_end(b);
    w_bi_case(b, op);
        w_local_get(b, 4); w_i64_const(b, JS_UNDEF); w_i64_eq(b);
        w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Intl constructor requires new"); w_end(b);
        intl_create(b, wm, rt, m, proto, kind, size);
        intl_arguments(b, wm, rt, m);
        w_is_objlike_local(b, 16); w_i32_eqz(b);
        w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Expected options object"); w_end(b);
        intl_match(b, wm, rt, m, group, false);
        w_local_get(b, 8); w_local_get(b, 17); w_i64_store(b, 0);
}

fn intl_resolve(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&, op: i64, kind: i64, fields: const u8[:][:]) {
        w_local_get(b, 19); w_return(b);
    w_end(b);
    w_collection_brand(b, wm, rt, m, kind); rx_load(b, 9, 24, 8);
    w_bi_case(b, op + 2);
        w_global_get(b, rt.g_obj_proto); w_call(b, rt.fn_new_obj); w_local_set(b, 19);
        for k in fields.len {
            w_local_get(b, 8); w_i64_load(b, k * 8); w_local_set(b, 18);
            loc_data_field(b, wm, rt, m, fields[k], 18);
        }
        w_local_get(b, 19); w_return(b);
    w_end(b);
}
