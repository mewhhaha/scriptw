// Runtime operations for class and member decorators. The compiler picks
// the application order and saves per-class initializer lists in closures.
import model;
import wasm_enc;
import rt_layout;
import rt_core;
import rt_obj;

fn decorator_property(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&, name: const u8[:], arg: i64) {
    w_local_get(b, 9); w_push_static_str(b, wm, rt, m, name); w_bi_arg(b, arg);
    w_i32_const(b, PDF_DEFAULT); w_call(b, rt.fn_prop_def_raw);
}

// The callback captures a property key or initializer list independently
// of its call receiver. Local 10 retains the callback pointer.
fn decorator_callback(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&, obj: i64, name: const u8[:], bi: i64) {
    w_i32_const(b, 0); w_i32_const(b, 0); w_i32_const(b, if bi == BI_ACCESS_SET { 2 } else { 1 });
    w_i32_const(b, bi); w_call(b, rt.fn_new_fn); w_local_tee(b, 17); w_i32_wrap_i64(b); w_local_set(b, 10);
    w_local_get(b, 10); w_i32_const(b, OF_LAZY_FN | OF_NO_CTOR); w_i32_store(b, 20);
    w_local_get(b, 10); w_bi_arg(b, if bi == BI_ADD_INITIALIZER { 8 } else { 5 }); w_i64_store(b, 40);
    w_local_get(b, 10); w_push_static_str_atom(b, wm, rt, m, ATOM_NAME);
    w_push_static_str(b, wm, rt, m, name); w_i32_const(b, PDF_CONFIG); w_call(b, rt.fn_prop_def_raw);
    w_local_get(b, obj); w_push_static_str(b, wm, rt, m, name); w_local_get(b, 17);
    w_i32_const(b, PDF_DEFAULT); w_call(b, rt.fn_prop_def_raw);
}

fn decorator_kind(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&, kind: const u8[:]) {
    w_bi_arg(b, 3); w_i32_wrap_i64(b);
    w_i32_const(b, rt_static_str(wm, rt, m, kind)); w_call(b, rt.fn_str_eq);
}

fn emit_decorators(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&) {
    w_bi_case(b, BI_ADD_INITIALIZER);
        w_bi_arg(b, 0); w_local_set(b, 15);
        w_has_tag_local(b, 15, TAG_FN); w_i32_eqz(b);
        w_local_get(b, 1); w_i64_const(b, JS_UNDEF); w_i64_eq(b); w_i32_or(b);
        w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Invalid or late decorator initializer"); w_end(b);
        w_local_get(b, 1); w_local_get(b, 15); w_call(b, rt.fn_arr_push); w_drop(b);
        w_i64_const(b, JS_UNDEF); w_return(b);
    w_end(b);
    w_bi_case(b, BI_ACCESS_HAS);
        w_local_get(b, 1); w_bi_arg(b, 0); w_call(b, rt.fn_in); w_return(b);
    w_end(b);
    w_bi_case(b, BI_ACCESS_GET);
        w_bi_arg(b, 0); w_local_get(b, 1); w_call(b, rt.fn_prop_get); w_return(b);
    w_end(b);
    w_bi_case(b, BI_ACCESS_SET);
        w_bi_arg(b, 0); w_local_get(b, 1); w_bi_arg(b, 1); w_i32_const(b, 1);
        w_call(b, rt.fn_prop_set); w_drop(b); w_i64_const(b, JS_UNDEF); w_return(b);
    w_end(b);

    // Field transforms are collected in reverse source order. Extra
    // initializers run in registration order and receive no arguments.
    for pass in 2 {
        w_bi_case(b, if pass == 0 { BI_RUN_EXTRAS } else { BI_RUN_TRANSFORMS });
            w_bi_arg(b, 0); w_local_set(b, 15);
            w_bi_arg(b, 2); w_local_tee(b, 16); w_i32_wrap_i64(b); w_i32_load(b, 24); w_local_set(b, 8);
            w_global_get(b, rt.g_arg_sp); w_local_set(b, 11);
            w_i32_const(b, 0); w_local_set(b, 5);
            w_block(b, WT_VOID); w_loop(b, WT_VOID);
                w_local_get(b, 5); w_local_get(b, 8); w_i32_ge_u(b); w_br_if(b, 1);
                if pass == 1 {
                    w_local_get(b, 11); w_local_get(b, 15); w_i64_store(b, 0);
                    w_local_get(b, 11); w_i32_const(b, 8); w_i32_add(b); w_global_set(b, rt.g_arg_sp);
                    w_local_get(b, 8); w_local_get(b, 5); w_i32_sub(b); w_i32_const(b, 1); w_i32_sub(b); w_local_set(b, 6);
                }
                w_dense_item(b, 16, if pass == 0 { 5 } else { 6 });
                w_bi_arg(b, 1); w_local_get(b, 11); w_i32_const(b, pass); w_i64_const(b, JS_UNDEF); w_call(b, rt.fn_call);
                if pass == 1 { w_local_set(b, 15); w_local_get(b, 11); w_global_set(b, rt.g_arg_sp); }
                else { w_drop(b); }
                w_local_get(b, 5); w_i32_const(b, 1); w_i32_add(b); w_local_set(b, 5); w_br(b, 0);
            w_end(b); w_end(b);
            w_local_get(b, 15); w_return(b);
        w_end(b);
    }
    w_bi_case(b, BI_DECORATE);
        w_global_get(b, rt.g_obj_proto); w_call(b, rt.fn_new_obj); w_local_tee(b, 15); w_i32_wrap_i64(b); w_local_set(b, 9);
        decorator_property(b, wm, rt, m, "kind", 3);
        decorator_property(b, wm, rt, m, "name", 4);
        w_bi_arg(b, 6); w_i64_const(b, JS_UNDEF); w_i64_ne(b);
        w_if(b, WT_VOID);
            decorator_property(b, wm, rt, m, "static", 6);
            decorator_property(b, wm, rt, m, "private", 7);
            w_global_get(b, rt.g_obj_proto); w_call(b, rt.fn_new_obj); w_local_tee(b, 16); w_i32_wrap_i64(b); w_local_set(b, 12);
            decorator_callback(b, wm, rt, m, 12, "has", BI_ACCESS_HAS);
            decorator_kind(b, wm, rt, m, "setter"); w_i32_eqz(b);
            w_if(b, WT_VOID); decorator_callback(b, wm, rt, m, 12, "get", BI_ACCESS_GET); w_end(b);
            decorator_kind(b, wm, rt, m, "setter"); decorator_kind(b, wm, rt, m, "field"); w_i32_or(b);
            w_if(b, WT_VOID); decorator_callback(b, wm, rt, m, 12, "set", BI_ACCESS_SET); w_end(b);
            w_local_get(b, 9); w_push_static_str(b, wm, rt, m, "access"); w_local_get(b, 16);
            w_i32_const(b, PDF_DEFAULT); w_call(b, rt.fn_prop_def_raw);
        w_end(b);
        decorator_callback(b, wm, rt, m, 9, "addInitializer", BI_ADD_INITIALIZER);
        w_global_get(b, rt.g_arg_sp); w_local_tee(b, 11); w_bi_arg(b, 0); w_i64_store(b, 0);
        w_local_get(b, 11); w_local_get(b, 15); w_i64_store(b, 8);
        w_local_get(b, 11); w_i32_const(b, 16); w_i32_add(b); w_global_set(b, rt.g_arg_sp);
        w_block(b, WT_VOID);
            w_block(b, WT_I64); w_try_table_catch(b, WT_VOID, rt.tag_js_exn, 0);
                w_bi_arg(b, 1); w_bi_arg(b, 2); w_local_get(b, 11); w_i32_const(b, 2); w_i64_const(b, JS_UNDEF);
                w_call(b, rt.fn_call); w_local_set(b, 18);
            w_end(b); w_br(b, 1); w_end(b);
            w_local_get(b, 10); w_i64_const(b, JS_UNDEF); w_i64_store(b, 40);
            w_local_get(b, 11); w_global_set(b, rt.g_arg_sp); w_throw(b, rt.tag_js_exn);
        w_end(b);
        w_local_get(b, 10); w_i64_const(b, JS_UNDEF); w_i64_store(b, 40);
        w_local_get(b, 11); w_global_set(b, rt.g_arg_sp);
        w_local_get(b, 18); w_i64_const(b, JS_UNDEF); w_i64_eq(b);
        w_if(b, WT_VOID); w_bi_arg(b, 0); w_return(b); w_end(b);
        w_has_tag_local(b, 18, TAG_FN); w_i32_eqz(b);
        w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Decorator must return a function or undefined"); w_end(b);
        w_bi_arg(b, 9); w_i64_const(b, JS_UNDEF); w_i64_ne(b);
        w_if(b, WT_VOID);
            w_bi_arg(b, 9); w_local_get(b, 18); w_call(b, rt.fn_arr_push); w_drop(b);
            w_i64_const(b, JS_UNDEF); w_return(b);
        w_end(b);
        w_local_get(b, 18); w_return(b);
    w_end(b);
}
