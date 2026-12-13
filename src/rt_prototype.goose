// Object.prototype operations share the descriptor and prototype paths
// used by the static Object methods, including observable proxy traps.
import model;
import wasm_enc;
import rt_layout;
import rt_core;
import rt_obj;

fn require_receiver(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&, value: i64) {
    w_local_get(b, value); w_i64_const(b, JS_NULL); w_i64_eq(b);
    w_local_get(b, value); w_i64_const(b, JS_UNDEF); w_i64_eq(b); w_i32_or(b);
    w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Cannot convert undefined or null to object"); w_end(b);
}

fn proxy_check_proto(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&, proto: i64) {
    w_local_get(b, 10); w_i64_load(b, 32); w_local_set(b, 17);
    w_builtin_one(b, rt, BI_OBJ_IS_EXTENSIBLE, 17, 11); w_i64_const(b, JS_FALSE); w_i64_eq(b);
    w_if(b, WT_VOID);
        w_builtin_one(b, rt, BI_OBJ_GET_PROTO, 17, 11); w_local_get(b, proto); w_i64_ne(b);
        w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Cannot report a different prototype for a non-extensible target"); w_end(b);
    w_end(b);
}

fn legacy_define(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&, key: const u8[:]) {
    // A null prototype keeps inherited descriptor fields out of the
    // conversion. DefineProperty exposes a fresh descriptor to proxies.
    w_i32_const(b, 0); w_call(b, rt.fn_new_obj); w_local_set(b, 18);
    let fields: const u8[:][3] = [key, "enumerable", "configurable"];
    for i in 3 {
        w_local_get(b, 18); w_i32_wrap_i64(b); w_push_static_str(b, wm, rt, m, fields[i]);
        if i == 0 { w_local_get(b, 17); } else { w_i64_const(b, JS_TRUE); }
        w_i32_const(b, PDF_DEFAULT); w_call(b, rt.fn_prop_def_raw);
    }
    w_global_get(b, rt.g_arg_sp); w_local_set(b, 11);
    w_local_get(b, 11); w_local_get(b, 15); w_i64_store(b, 0);
    w_local_get(b, 11); w_local_get(b, 16); w_i64_store(b, 8);
    w_local_get(b, 11); w_local_get(b, 18); w_i64_store(b, 16);
    w_local_get(b, 11); w_i32_const(b, 24); w_i32_add(b); w_global_set(b, rt.g_arg_sp);
    w_i32_const(b, BI_OBJ_DEFINE_PROP); w_i64_const(b, JS_UNDEF); w_local_get(b, 11); w_i32_const(b, 3); w_i64_const(b, JS_UNDEF);
    w_call(b, rt.fn_call_builtin); w_drop(b);
    w_local_get(b, 11); w_global_set(b, rt.g_arg_sp);
}

fn legacy_lookup(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&, key: const u8[:]) {
    w_block(b, WT_VOID); w_loop(b, WT_VOID);
        w_builtin_pair(b, rt, BI_OBJ_GET_OWN_DESC, 15, 16, 11); w_local_tee(b, 17);
        w_i64_const(b, JS_UNDEF); w_i64_ne(b);
        w_if(b, WT_VOID);
            // A data property shadows any accessor higher in the chain.
            w_local_get(b, 17); w_i32_wrap_i64(b); w_push_static_str(b, wm, rt, m, key);
            w_call(b, rt.fn_prop_find_own); w_local_tee(b, 9); w_i32_eqz(b); w_br_if(b, 2);
            w_local_get(b, 9); w_i64_load(b, 8); w_return(b);
        w_end(b);
        w_builtin_one(b, rt, BI_OBJ_GET_PROTO, 15, 11); w_local_tee(b, 15);
        w_i64_const(b, JS_NULL); w_i64_ne(b); w_br_if(b, 0);
    w_end(b); w_end(b);
}

fn emit_object_prototype(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&) {
    w_bi_case(b, BI_PROTO_GET);
        w_builtin_one(b, rt, BI_OBJ_GET_PROTO, 1, 11); w_return(b);
    w_end(b);
    w_bi_case(b, BI_PROTO_SET);
        require_receiver(b, wm, rt, m, 1);
        w_bi_arg(b, 0); w_local_set(b, 16);
        w_is_objlike_local(b, 16); w_local_get(b, 16); w_i64_const(b, JS_NULL); w_i64_eq(b); w_i32_or(b);
        w_is_objlike_local(b, 1); w_i32_and(b);
        w_if(b, WT_VOID); w_builtin_pair(b, rt, BI_OBJ_SET_PROTO, 1, 16, 11); w_drop(b); w_end(b);
        w_i64_const(b, JS_UNDEF); w_return(b);
    w_end(b);
    for j in 4 {
        w_bi_case(b, BI_LEGACY_ACCESSOR + j);
            require_receiver(b, wm, rt, m, 1);
            w_builtin_one(b, rt, BI_OBJ_CTOR, 1, 11); w_local_set(b, 15);
            if j < 2 {
                w_bi_arg(b, 1); w_local_set(b, 17);
                w_has_tag_local(b, 17, TAG_FN); w_i32_eqz(b);
                w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Expected a callable accessor"); w_end(b);
            }
            w_bi_arg(b, 0); w_local_set(b, 16); w_property_key(b, rt, 16);
            let key = if (j & 1) == 0 { "get" } else { "set" };
            if j < 2 { legacy_define(b, wm, rt, m, key); }
            else { legacy_lookup(b, wm, rt, m, key); }
            w_i64_const(b, JS_UNDEF); w_return(b);
        w_end(b);
    }
    w_bi_case(b, BI_OBJ_PROTO_IS_PROTO_OF);
        w_bi_arg(b, 0); w_local_set(b, 15);
        w_is_objlike_local(b, 15); w_i32_eqz(b);
        w_if(b, WT_VOID); w_i64_const(b, JS_FALSE); w_return(b); w_end(b);
        require_receiver(b, wm, rt, m, 1);
        w_loop(b, WT_VOID);
            w_builtin_one(b, rt, BI_OBJ_GET_PROTO, 15, 11); w_local_tee(b, 15);
            w_i64_const(b, JS_NULL); w_i64_eq(b);
            w_if(b, WT_VOID); w_i64_const(b, JS_FALSE); w_return(b); w_end(b);
            w_local_get(b, 1); w_local_get(b, 15); w_i64_ne(b); w_br_if(b, 0);
        w_end(b);
        w_i64_const(b, JS_TRUE); w_return(b);
    w_end(b);
}
