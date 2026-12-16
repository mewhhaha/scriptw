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
    define_from_descriptor(b, rt);
}

// Receiver 15, key 16 and descriptor 18.
fn define_from_descriptor(b: u8[>..]&, rt: const RtPlan&) {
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

// SetIntegrityLevel and TestIntegrityLevel on proxies cannot inspect
// backing slots. Each step may run user code and mutate later keys.
fn exotic_integrity(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&, freeze: bool, test: bool) {
    if test {
        // Dense elements are not in the property table. Holes have no
        // descriptors and an array's length is itself a data property.
        w_has_tag_local(b, 15, TAG_ARR); w_if(b, WT_VOID);
            w_local_get(b, 15); w_i32_wrap_i64(b); w_local_tee(b, 9); w_i32_load(b, 20); w_local_set(b, 10);
            if freeze {
                w_local_get(b, 10); w_i32_const(b, OF_LENGTH_LOCKED | OF_FROZEN); w_i32_and(b); w_i32_eqz(b);
                w_if(b, WT_VOID); w_i64_const(b, JS_FALSE); w_return(b); w_end(b);
            }
            w_local_get(b, 10); w_i32_const(b, if freeze { OF_FROZEN } else { OF_SEALED }); w_i32_and(b); w_i32_eqz(b);
            w_if(b, WT_VOID);
                w_i32_const(b, 0); w_local_set(b, 5);
                w_block(b, WT_VOID); w_loop(b, WT_VOID);
                    w_local_get(b, 5); w_local_get(b, 9); w_i32_load(b, 24); w_i32_ge_u(b); w_br_if(b, 1);
                    w_dense_item(b, 15, 5); w_i64_const(b, JS_HOLE); w_i64_ne(b);
                    w_if(b, WT_VOID); w_i64_const(b, JS_FALSE); w_return(b); w_end(b);
                    w_local_get(b, 5); w_i32_const(b, 1); w_i32_add(b); w_local_set(b, 5); w_br(b, 0);
                w_end(b); w_end(b);
            w_end(b);
        w_end(b);
    }
    // PreventExtensions runs first. A nonempty integer-indexed view
    // then rejects the first request to make an element nonconfigurable.
    w_local_get(b, 15); w_i32_wrap_i64(b); w_i32_load(b, 0); w_i32_const(b, OK_TARR); w_i32_eq(b);
    w_if(b, WT_VOID);
        if !test { w_builtin_one(b, rt, BI_OBJ_PREVENT_EXT, 15, 11); w_drop(b); }
        w_local_get(b, 15); w_i32_wrap_i64(b); w_call(b, rt.fn_typed_length); w_i32_const(b, 0); w_i32_gt_s(b);
        w_if(b, WT_VOID);
            if test { w_i64_const(b, JS_FALSE); w_return(b); }
            else { w_type_error(b, wm, rt, m, "Cannot change typed array element attributes"); }
        w_end(b);
    w_end(b);
    w_local_get(b, 15); w_i32_wrap_i64(b); w_i32_load(b, 0); w_i32_const(b, OK_PROXY); w_i32_eq(b);
    w_if(b, WT_VOID);
        if test {
            w_builtin_one(b, rt, BI_OBJ_IS_EXTENSIBLE, 15, 11); w_i64_const(b, JS_TRUE); w_i64_eq(b);
            w_if(b, WT_VOID); w_i64_const(b, JS_FALSE); w_return(b); w_end(b);
        } else {
            w_builtin_one(b, rt, BI_OBJ_PREVENT_EXT, 15, 11); w_drop(b);
        }
        w_builtin_one(b, rt, BI_REFLECT_OWN_KEYS, 15, 11); w_local_tee(b, 19);
        w_i32_wrap_i64(b); w_i32_load(b, 24); w_local_set(b, 8);
        w_i32_const(b, 0); w_local_set(b, 5);
        w_block(b, WT_VOID); w_loop(b, WT_VOID);
            w_local_get(b, 5); w_local_get(b, 8); w_i32_ge_u(b); w_br_if(b, 1);
            w_dense_item(b, 19, 5); w_local_set(b, 16);
            w_local_get(b, 5); w_i32_const(b, 1); w_i32_add(b); w_local_set(b, 5);
            if freeze || test {
                w_builtin_pair(b, rt, BI_OBJ_GET_OWN_DESC, 15, 16, 11); w_local_tee(b, 17);
                w_i64_const(b, JS_UNDEF); w_i64_eq(b); w_br_if(b, 0);
            }
            if test {
                for j in (if freeze { 2 } else { 1 }) {
                    w_local_get(b, 17); w_i32_wrap_i64(b);
                    w_push_static_str(b, wm, rt, m, if j == 0 { "configurable" } else { "writable" });
                    w_call(b, rt.fn_prop_find_own); w_local_tee(b, 9);
                    w_if(b, WT_VOID);
                        w_local_get(b, 9); w_i64_load(b, 8); w_i64_const(b, JS_TRUE); w_i64_eq(b);
                        w_if(b, WT_VOID); w_i64_const(b, JS_FALSE); w_return(b); w_end(b);
                    w_end(b);
                }
            } else {
                w_i32_const(b, 0); w_call(b, rt.fn_new_obj); w_local_set(b, 18);
                w_local_get(b, 18); w_i32_wrap_i64(b); w_push_static_str(b, wm, rt, m, "configurable");
                w_i64_const(b, JS_FALSE); w_i32_const(b, PDF_DEFAULT); w_call(b, rt.fn_prop_def_raw);
                if freeze {
                    w_local_get(b, 17); w_i32_wrap_i64(b); w_push_static_str_atom(b, wm, rt, m, ATOM_VALUE);
                    w_call(b, rt.fn_prop_find_own); w_if(b, WT_VOID);
                        w_local_get(b, 18); w_i32_wrap_i64(b); w_push_static_str(b, wm, rt, m, "writable");
                        w_i64_const(b, JS_FALSE); w_i32_const(b, PDF_DEFAULT); w_call(b, rt.fn_prop_def_raw);
                    w_end(b);
                }
                define_from_descriptor(b, rt);
            }
            w_br(b, 0);
        w_end(b); w_end(b);
        if test { w_i64_const(b, JS_TRUE); } else { w_local_get(b, 15); }
        w_return(b);
    w_end(b);
}
