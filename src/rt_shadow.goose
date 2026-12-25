// Crossing a ShadowRealm boundary copies primitives and creates fresh
// non-constructible wrappers for functions. Objects cannot cross it.
import std;
import model;
import wasm_enc;
import rt_layout;
import rt_core;
import rt_obj;

fn emit_shadow_value(wm: WasmModule&, rt: RtPlan&, m: Model&) {
    var b: u8[>..] = [];
    // 0 target, 1 wrapper pointer, 2 saved sp, 3 wrapper, 4 metadata
    w_is_objlike_local(b, 0); w_i32_eqz(b);
    w_if(b, WT_VOID); w_local_get(b, 0); w_return(b); w_end(b);
    w_has_tag_local(b, 0, TAG_FN); w_i32_eqz(b);
    w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Cannot transfer an object between realms"); w_end(b);
    w_global_get(b, rt.g_arg_sp); w_local_set(b, 2);
    w_block(b, WT_I64); w_try_table_catch(b, WT_VOID, rt.tag_js_exn, 0);
        w_i32_const(b, 0); w_i32_const(b, 0); w_i32_const(b, 0); w_i32_const(b, BI_SHADOW_WRAP);
        w_call(b, rt.fn_new_fn); w_local_tee(b, 3); w_i32_wrap_i64(b); w_local_set(b, 1);
        w_local_get(b, 1); w_i32_const(b, OF_LAZY_FN | OF_NO_CTOR); w_i32_store(b, 20);
        w_local_get(b, 1); w_local_get(b, 0); w_i64_store(b, 40);
        // CopyNameAndLength checks ownership before Get. With a callable
        // proxy both steps are observable and can fail independently.
        w_push_static_str_atom(b, wm, rt, m, ATOM_LENGTH); w_local_set(b, 4);
        w_builtin_pair(b, rt, BI_OBJ_HAS_OWN, 0, 4, 2); w_i64_const(b, JS_TRUE); w_i64_eq(b);
        w_if(b, WT_VOID);
            w_local_get(b, 0); w_local_get(b, 4); w_call(b, rt.fn_prop_get); w_local_set(b, 4);
            w_is_num_local(b, 4); w_if(b, WT_VOID);
                w_local_get(b, 4); w_f64_reinterpret_i64(b); w_f64_const(b, 0.0); w_f64_gt(b);
                w_if(b, WT_VOID);
                    w_local_get(b, 1); w_push_static_str_atom(b, wm, rt, m, ATOM_LENGTH);
                    w_local_get(b, 4); w_f64_reinterpret_i64(b); w_f64_trunc(b); w_call(b, rt.fn_box_f64);
                    w_i32_const(b, PDF_CONFIG); w_call(b, rt.fn_prop_def_raw);
                w_end(b);
            w_end(b);
        w_end(b);
        w_local_get(b, 0); w_push_static_str_atom(b, wm, rt, m, ATOM_NAME); w_call(b, rt.fn_prop_get); w_local_set(b, 4);
        w_local_get(b, 1); w_push_static_str_atom(b, wm, rt, m, ATOM_NAME);
        w_has_tag_local(b, 4, TAG_STR); w_if(b, WT_I64); w_local_get(b, 4);
        w_else(b); w_push_static_str_atom(b, wm, rt, m, ATOM_EMPTY); w_end(b);
        w_i32_const(b, PDF_CONFIG); w_call(b, rt.fn_prop_def_raw);
        w_local_get(b, 3); w_return(b);
    w_end(b); w_unreachable(b); w_end(b); w_drop(b);
    w_local_get(b, 2); w_global_set(b, rt.g_arg_sp);
    w_type_error(b, wm, rt, m, "Unable to wrap function"); w_unreachable(b);
    wm_set_func_body(wm, rt.fn_shadow_value, 2, 2, 0, b[..]);
}

fn emit_shadow_call(wm: WasmModule&, rt: RtPlan&, m: Model&) {
    var b: u8[>..] = [];
    // 0 target, 1 receiver, 2 argv, 3 argc, 4 newTarget, 5 realm,
    // 6 saved sp, 7 index, 8 transferred arguments
    w_global_get(b, rt.g_realm); w_local_set(b, 5);
    w_global_get(b, rt.g_arg_sp); w_local_set(b, 6);
    w_block(b, WT_I64); w_try_table_catch(b, WT_VOID, rt.tag_js_exn, 0);
        w_local_get(b, 0); w_i32_wrap_i64(b); w_call(b, rt.fn_function_realm); w_call(b, rt.fn_enter_realm);
        w_local_get(b, 3); w_i32_const(b, 3); w_i32_shl(b); w_call(b, rt.fn_alloc); w_local_set(b, 8);
        w_block(b, WT_VOID); w_loop(b, WT_VOID);
            w_local_get(b, 7); w_local_get(b, 3); w_i32_ge_u(b); w_br_if(b, 1);
            for k in 2 {
                w_local_get(b, if k == 0 { 8 } else { 2 }); w_local_get(b, 7); w_i32_const(b, 3); w_i32_shl(b); w_i32_add(b);
            }
            w_i64_load(b, 0); w_call(b, rt.fn_shadow_value); w_i64_store(b, 0);
            w_local_get(b, 7); w_i32_const(b, 1); w_i32_add(b); w_local_set(b, 7); w_br(b, 0);
        w_end(b); w_end(b);
        w_local_get(b, 0); w_local_get(b, 1); w_call(b, rt.fn_shadow_value);
        w_local_get(b, 8); w_local_get(b, 3); w_i64_const(b, JS_UNDEF); w_call(b, rt.fn_call);
        w_local_get(b, 5); w_call(b, rt.fn_enter_realm);
        w_call(b, rt.fn_shadow_value); w_return(b);
    w_end(b); w_unreachable(b); w_end(b); w_drop(b);
    w_local_get(b, 6); w_global_set(b, rt.g_arg_sp);
    w_local_get(b, 5); w_call(b, rt.fn_enter_realm);
    w_type_error(b, wm, rt, m, "ShadowRealm call failed"); w_unreachable(b);
    wm_set_func_body(wm, rt.fn_shadow_call, 4, 0, 0, b[..]);
}
