// Short ways for built-in methods whose work is small next to the way to it.
// A call by the name of such a method tests whether that is what it found.
import std;
import model;
import wasm_enc;
import rt_layout;
import rt_core;
import rt_obj;
import rt_array;

// The builtin with a short way for a call by this name, or -1.
fn direct_builtin(rt: const RtPlan&, name: const u8[:], argc: i64) -> i64 {
    if rt.fn_call_builtin < 0 { return -1; }
    if argc == 1 && name == "indexOf" { return BI_ARR_INDEX_OF; }
    if argc == 1 && name == "includes" { return BI_ARR_INCLUDES; }
    if argc <= 2 && name == "slice" { return BI_ARR_SLICE; }
    if argc == 0 && name == "pop" { return BI_ARR_POP; }
    if argc == 0 && name == "shift" { return BI_ARR_SHIFT; }
    if (argc == 1 || argc == 2) && name == "set" && rt.g_tarr_first >= 0 { return BI_TARR_SET; }
    if name == "call" && rt.fn_active_function < 0 && (argc == 2 && rt.fn_record_slot >= 0 || argc >= 1 && argc <= rt.call_adapters.len && rt.call_adapters[argc - 1] >= 0) { return BI_FN_CALL; }
    if argc == 2 && name == "apply" && rt.fn_active_function < 0 { return BI_FN_APPLY; }
    if argc == 1 && name == "hasOwnProperty" && rt.fn_record_slot >= 0 { return BI_OBJ_PROTO_HAS_OWN; }
    return -1;
}

// Inside a call adapter (callee 0, receiver 1, arguments from 2) and a block
// for everything else. `ptr` has the record of the callee, a function of
// this realm.
fn w_direct(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, bi: i64, argc: i64, ptr: i64, scratch: i64, value: i64) {
    w_local_get(b, ptr); w_i32_load(b, 36); w_i32_const(b, bi); w_i32_ne(b); w_br_if(b, 0);
    w_local_get(b, ptr); w_i32_load(b, 0); w_i32_const(b, OK_FN); w_i32_ne(b); w_br_if(b, 0);
    w_local_get(b, ptr); w_i32_load(b, 20); w_i32_const(b, OF_BOUND); w_i32_and(b); w_br_if(b, 0);
    if bi == BI_OBJ_PROTO_HAS_OWN {
        w_own_field(b, rt, 1, 2, scratch);
        return;
    }
    if bi == BI_TARR_SET {
        // The offset is a whole number, or left out.
        w_local_get(b, 1); w_local_get(b, 2);
        if argc == 1 { w_i32_const(b, 0); }
        else {
            w_local_get(b, 3); w_f64_reinterpret_i64(b); w_i32_trunc_sat_f64_s(b); w_local_tee(b, scratch); w_f64_convert_i32_s(b);
            w_local_get(b, 3); w_f64_reinterpret_i64(b); w_f64_ne(b); w_br_if(b, 0);
            w_local_get(b, scratch);
        }
        w_call(b, view_set(wm, rt)); w_i32_eqz(b); w_br_if(b, 0);
        w_i64_const(b, JS_UNDEF); w_return(b);
        return;
    }
    if bi == BI_FN_CALL {
        if argc == 2 && rt.fn_record_slot >= 0 {
            // hasOwnProperty.call(object, name)
            w_block(b, WT_VOID);
                w_has_tag_local(b, 1, TAG_FN); w_i32_eqz(b); w_br_if(b, 0);
                w_local_get(b, 1); w_i32_wrap_i64(b); w_local_tee(b, scratch); w_i32_load(b, 36); w_i32_const(b, BI_OBJ_PROTO_HAS_OWN); w_i32_ne(b); w_br_if(b, 0);
                w_local_get(b, scratch); w_i32_load(b, 0); w_i32_const(b, OK_FN); w_i32_ne(b); w_br_if(b, 0);
                w_local_get(b, scratch); w_i32_load(b, 20); w_i32_const(b, OF_BOUND); w_i32_and(b); w_br_if(b, 0);
                w_own_field(b, rt, 2, 3, scratch);
            w_end(b);
        }
        if rt.call_adapters[argc - 1] < 0 { w_br(b, 0); return; }
        for i in argc + 1 { w_local_get(b, 1 + i); }
        w_return_call(b, rt.call_adapters[argc - 1]);
        return;
    }
    if bi == BI_FN_APPLY {
        for i in 3 { w_local_get(b, 1 + i); }
        w_call(b, dense_apply(wm, rt)); w_local_tee(b, value);
        w_i64_const(b, JS_HOLE); w_i64_eq(b); w_br_if(b, 0);
        w_local_get(b, value); w_return(b);
        return;
    }
    if bi == BI_ARR_POP || bi == BI_ARR_SHIFT {
        w_local_get(b, 1); w_i32_const(b, if bi == BI_ARR_SHIFT { 1 } else { 0 }); w_call(b, dense_take(wm, rt)); w_local_tee(b, value);
        w_i64_const(b, JS_HOLE); w_i64_eq(b); w_br_if(b, 0);
        w_local_get(b, value); w_return(b);
        return;
    }
    if bi == BI_ARR_SLICE {
        w_local_get(b, 1);
        for i in 2 {
            if i >= argc { w_i32_const(b, if i == 0 { 0 } else { 2147483647 }); continue; }
            w_local_get(b, 2 + i); w_f64_reinterpret_i64(b); w_i32_trunc_sat_f64_s(b);
        }
        for i in argc {
            // Only whole numbers.
            w_local_get(b, 2 + i); w_f64_reinterpret_i64(b); w_local_get(b, 2 + i); w_f64_reinterpret_i64(b); w_i32_trunc_sat_f64_s(b); w_f64_convert_i32_s(b); w_f64_eq(b);
            if i > 0 { w_i32_and(b); }
        }
        if argc == 0 { w_i32_const(b, 1); }
        w_call(b, dense_slice(wm, rt)); w_local_tee(b, value);
        w_i64_eqz(b); w_br_if(b, 0);
        w_local_get(b, value); w_return(b);
        return;
    }
    w_has_tag_local(b, 1, TAG_ARR); w_i32_eqz(b); w_br_if(b, 0);
    w_local_get(b, 1); w_i32_wrap_i64(b); w_local_get(b, 2); w_call(b, dense_find(wm, rt)); w_local_tee(b, scratch);
    w_i32_const(b, -2); w_i32_eq(b); w_br_if(b, 0);
    if bi == BI_ARR_INCLUDES { w_i64_const(b, JS_TRUE); w_i64_const(b, JS_FALSE); w_local_get(b, scratch); w_i32_const(b, 0); w_i32_ge_s(b); w_select(b); }
    else { w_local_get(b, scratch); w_f64_convert_i32_s(b); w_i64_reinterpret_f64(b); }
    w_return(b);
}

// Return whether a compact object has this field, or leave the block.
fn w_own_field(b: u8[>..]&, rt: const RtPlan&, object: i64, name: i64, ptr: i64) {
    w_has_tag_local(b, object, TAG_OBJ); w_i32_eqz(b); w_br_if(b, 0);
    w_has_tag_local(b, name, TAG_STR); w_i32_eqz(b); w_br_if(b, 0);
    w_local_get(b, object); w_i32_wrap_i64(b); w_local_tee(b, ptr); w_i32_load(b, 0); w_br_if(b, 0);
    w_local_get(b, ptr); w_i32_load(b, 20); w_i32_const(b, OF_RECORD); w_i32_and(b); w_i32_eqz(b); w_br_if(b, 0);
    if rt.g_enum_at >= 0 {
        // Loops over the names of an object ask for the last one they got.
        w_global_get(b, rt.g_enum_at); w_local_get(b, ptr); w_i32_load(b, 12); w_i32_const(b, 3); w_i32_shl(b); w_i32_lt_u(b);
        w_if(b, WT_VOID);
            w_local_get(b, ptr); w_i32_load(b, 24); w_global_get(b, rt.g_enum_at); w_i32_add(b); w_i64_load(b, 8); w_local_get(b, name); w_i64_eq(b);
            w_if(b, WT_VOID); w_i64_const(b, JS_TRUE); w_return(b); w_end(b);
        w_end(b);
    }
    w_i64_const(b, JS_TRUE); w_i64_const(b, JS_FALSE);
    w_local_get(b, ptr); w_local_get(b, name); w_call(b, rt.fn_record_slot); w_select(b); w_return(b);
}

// (array, value) -> index, -1 if it isn't there, -2 if only the builtin can tell.
fn dense_find(wm: WasmModule&, rt: RtPlan&) -> i64 {
    if rt.fn_dense_find >= 0 { return rt.fn_dense_find; }
    let params: u8[2] = [WT_I32, WT_I64];
    let result: u8[1] = [WT_I32];
    rt.fn_dense_find = wm_reserve_func(wm, wm_add_type(wm, params[..], result[..]));
    var b: u8[>..] = [];
    // 2 address, 3 end, 4 first; 5 item; 6 value as a number
    w_block(b, WT_VOID);
        w_local_get(b, 0); w_i32_load(b, 0); w_i32_const(b, OK_ARR); w_i32_ne(b); w_br_if(b, 0);
        w_local_get(b, 0); w_i32_load(b, 12); w_local_get(b, 0); w_i32_load(b, 36); w_i32_or(b); w_br_if(b, 0);
        w_local_get(b, 1); w_i64_const(b, CANON_NAN); w_i64_eq(b); w_br_if(b, 0);
        w_has_tag_local(b, 1, TAG_BIG); w_br_if(b, 0);
        w_local_get(b, 0); w_i32_load(b, 32); w_local_tee(b, 2); w_local_tee(b, 4);
        w_local_get(b, 0); w_i32_load(b, 24); w_i32_const(b, 3); w_i32_shl(b); w_i32_add(b); w_local_set(b, 3);
        for kind in 3 {
            // Numbers, texts and everything that is only equal to itself.
            if kind == 0 { w_local_get(b, 1); w_f64_reinterpret_i64(b); w_local_tee(b, 6); w_local_get(b, 6); w_f64_eq(b); }
            else if kind == 1 { w_has_tag_local(b, 1, TAG_STR); }
            if kind < 2 { w_if(b, WT_VOID); }
            w_loop(b, WT_VOID);
                let out = if kind < 2 { 2 } else { 1 };
                w_local_get(b, 2); w_local_get(b, 3); w_i32_ge_u(b);
                w_if(b, WT_VOID); w_i32_const(b, -1); w_return(b); w_end(b);
                w_local_get(b, 2); w_i64_load(b, 0); w_local_set(b, 5);
                if kind == 0 { w_local_get(b, 5); w_f64_reinterpret_i64(b); w_local_get(b, 6); w_f64_eq(b); }
                else { w_local_get(b, 5); w_local_get(b, 1); w_i64_eq(b); }
                if kind == 1 {
                    w_if(b, WT_I32); w_i32_const(b, 1);
                    w_else(b);
                        w_has_tag_local(b, 5, TAG_STR);
                        w_if(b, WT_I32);
                            w_local_get(b, 5); w_i32_wrap_i64(b); w_i32_load(b, 0); w_local_get(b, 1); w_i32_wrap_i64(b); w_i32_load(b, 0); w_i32_eq(b);
                            w_if(b, WT_I32); w_local_get(b, 5); w_i32_wrap_i64(b); w_local_get(b, 1); w_i32_wrap_i64(b); w_call(b, rt.fn_str_eq); w_else(b); w_i32_const(b, 0); w_end(b);
                        w_else(b); w_i32_const(b, 0); w_end(b);
                    w_end(b);
                }
                w_if(b, WT_VOID); w_local_get(b, 2); w_local_get(b, 4); w_i32_sub(b); w_i32_const(b, 3); w_i32_shr_u(b); w_return(b); w_end(b);
                w_local_get(b, 5); w_i64_const(b, JS_HOLE); w_i64_eq(b); w_br_if(b, out);
                w_local_get(b, 2); w_i32_const(b, 8); w_i32_add(b); w_local_set(b, 2); w_br(b, 0);
            w_end(b);
            if kind < 2 { w_end(b); }
        }
    w_end(b);
    w_i32_const(b, -2);
    wm_set_func_body(wm, rt.fn_dense_find, 3, 1, 1, b[..]);
    return rt.fn_dense_find;
}

// (value, whether the first item) -> the item that left the array, or a hole
// if only the builtin can do it.
fn dense_take(wm: WasmModule&, rt: RtPlan&) -> i64 {
    if rt.fn_dense_take >= 0 { return rt.fn_dense_take; }
    let params: u8[2] = [WT_I64, WT_I32];
    let result: u8[1] = [WT_I64];
    rt.fn_dense_take = wm_reserve_func(wm, wm_add_type(wm, params[..], result[..]));
    var b: u8[>..] = [];
    // 2 array, 3 length, 4 address; 5 item
    w_block(b, WT_VOID);
        w_dense_push_guard(b, rt, 0, 2);
        w_local_get(b, 2); w_i32_load(b, 24); w_local_tee(b, 3); w_i32_eqz(b);
        w_if(b, WT_VOID); w_i64_const(b, JS_UNDEF); w_return(b); w_end(b);
        w_local_get(b, 2); w_i32_load(b, 32); w_local_set(b, 4);
        w_local_get(b, 3); w_i32_const(b, 1); w_i32_sub(b); w_local_set(b, 3);
        w_local_get(b, 1);
        w_if(b, WT_I64); w_local_get(b, 4); w_i64_load(b, 0);
        w_else(b); w_local_get(b, 4); w_local_get(b, 3); w_i32_const(b, 3); w_i32_shl(b); w_i32_add(b); w_i64_load(b, 0); w_end(b);
        w_local_tee(b, 5); w_i64_const(b, JS_HOLE); w_i64_eq(b); w_br_if(b, 0);
        w_local_get(b, 1);
        w_if(b, WT_VOID);
            w_local_get(b, 4); w_local_get(b, 4); w_i32_const(b, 8); w_i32_add(b); w_local_get(b, 3); w_i32_const(b, 3); w_i32_shl(b); w_memory_copy(b);
        w_end(b);
        w_local_get(b, 2); w_local_get(b, 3); w_i32_store(b, 24);
        w_local_get(b, 5); w_return(b);
    w_end(b);
    w_i64_const(b, JS_HOLE);
    wm_set_func_body(wm, rt.fn_dense_take, 3, 1, 0, b[..]);
    return rt.fn_dense_take;
}

// (view, source, offset) -> whether it has copied a view of the same kind.
fn view_set(wm: WasmModule&, rt: RtPlan&) -> i64 {
    if rt.fn_view_set >= 0 { return rt.fn_view_set; }
    let params: u8[3] = [WT_I64, WT_I64, WT_I32];
    let result: u8[1] = [WT_I32];
    rt.fn_view_set = wm_reserve_func(wm, wm_add_type(wm, params[..], result[..]));
    var b: u8[>..] = [];
    // 3 view, 4 source, 5 its length, 6 element kind
    w_block(b, WT_VOID);
        for side in 2 {
            w_has_tag_local(b, side, TAG_OBJ); w_i32_eqz(b); w_br_if(b, 0);
            w_local_get(b, side); w_i32_wrap_i64(b); w_local_tee(b, 3 + side); w_i32_load(b, 0); w_i32_const(b, OK_TARR); w_i32_ne(b); w_br_if(b, 0);
            w_local_get(b, 3 + side); w_i32_load(b, 40); w_i32_load(b, 20);
            w_i32_const(b, OF_DETACHED | OF_RESIZABLE | OF_SHARED | OF_IMMUTABLE); w_i32_and(b); w_br_if(b, 0);
        }
        w_local_get(b, 3); w_i32_load(b, 28); w_local_tee(b, 6); w_local_get(b, 4); w_i32_load(b, 28); w_i32_ne(b); w_br_if(b, 0);
        w_local_get(b, 3); w_i32_load(b, 24); w_local_get(b, 2); w_i32_lt_u(b); w_br_if(b, 0);
        w_local_get(b, 3); w_i32_load(b, 24); w_local_get(b, 2); w_i32_sub(b); w_local_get(b, 4); w_i32_load(b, 24); w_local_tee(b, 5); w_i32_lt_u(b); w_br_if(b, 0);
        w_local_get(b, 6); w_i32_const(b, TAK_U8); w_i32_ne(b);
        w_if(b, WT_VOID);
            w_typed_shift(b, 6); w_local_set(b, 6);
            w_local_get(b, 2); w_local_get(b, 6); w_i32_shl(b); w_local_set(b, 2);
            w_local_get(b, 5); w_local_get(b, 6); w_i32_shl(b); w_local_set(b, 5);
        w_end(b);
        w_local_get(b, 3); w_i32_load(b, 32); w_local_get(b, 2); w_i32_add(b); w_local_get(b, 4); w_i32_load(b, 32); w_local_get(b, 5); w_memory_copy(b);
        w_i32_const(b, 1); w_return(b);
    w_end(b);
    w_i32_const(b, 0);
    wm_set_func_body(wm, rt.fn_view_set, 4, 0, 0, b[..]);
    return rt.fn_view_set;
}

// (value, start, end, whether these are right) -> a copy, or 0 if only the
// builtin can make it.
fn dense_slice(wm: WasmModule&, rt: RtPlan&) -> i64 {
    if rt.fn_dense_slice >= 0 { return rt.fn_dense_slice; }
    let params: u8[4] = [WT_I64, WT_I32, WT_I32, WT_I32];
    let result: u8[1] = [WT_I64];
    rt.fn_dense_slice = wm_reserve_func(wm, wm_add_type(wm, params[..], result[..]));
    var b: u8[>..] = [];
    // 4 array, 5 length, 6, 7 scratch; 8 scratch, 9 result
    w_block(b, WT_VOID);
        w_local_get(b, 3); w_i32_eqz(b); w_br_if(b, 0);
        w_dense_push_guard(b, rt, 0, 4);
        w_plain_species_guard(b, rt, 6, 7, 8);
        w_local_get(b, 4); w_i32_load(b, 24); w_local_set(b, 5);
        for i in 2 {
            // Negative positions count from the end.
            w_local_get(b, 1 + i); w_i32_const(b, 0); w_i32_lt_s(b);
            w_if(b, WT_VOID);
                w_local_get(b, 1 + i); w_local_get(b, 5); w_i32_add(b); w_local_tee(b, 6); w_i32_const(b, 0); w_local_get(b, 6); w_i32_const(b, 0); w_i32_gt_s(b); w_select(b); w_local_set(b, 1 + i);
            w_else(b);
                w_local_get(b, 1 + i); w_local_get(b, 5); w_local_get(b, 1 + i); w_local_get(b, 5); w_i32_lt_u(b); w_select(b); w_local_set(b, 1 + i);
            w_end(b);
        }
        w_local_get(b, 2); w_local_get(b, 1); w_i32_sub(b); w_i32_const(b, 0); w_local_get(b, 2); w_local_get(b, 1); w_i32_gt_u(b); w_select(b); w_local_tee(b, 5);
        w_call(b, rt.fn_new_arr); w_local_tee(b, 9); w_i32_wrap_i64(b); w_local_tee(b, 6); w_local_get(b, 5); w_i32_store(b, 24);
        w_local_get(b, 6); w_i32_load(b, 32);
        w_local_get(b, 4); w_i32_load(b, 32); w_local_get(b, 1); w_i32_const(b, 3); w_i32_shl(b); w_i32_add(b);
        w_local_get(b, 5); w_i32_const(b, 3); w_i32_shl(b); w_memory_copy(b);
        w_local_get(b, 9); w_return(b);
    w_end(b);
    w_i64_const(b, 0);
    wm_set_func_body(wm, rt.fn_dense_slice, 4, 2, 0, b[..]);
    return rt.fn_dense_slice;
}

// (function, receiver, array) -> the result of the call, or a hole if only the
// builtin can do it.
fn dense_apply(wm: WasmModule&, rt: RtPlan&) -> i64 {
    if rt.fn_dense_apply >= 0 { return rt.fn_dense_apply; }
    let params: u8[3] = [WT_I64, WT_I64, WT_I64];
    let result: u8[1] = [WT_I64];
    rt.fn_dense_apply = wm_reserve_func(wm, wm_add_type(wm, params[..], result[..]));
    var b: u8[>..] = [];
    // 3 array, 4 window, 5 items left, 6 from, 7 to; 8 item
    w_block(b, WT_VOID);
        w_has_tag_local(b, 0, TAG_FN); w_i32_eqz(b); w_br_if(b, 0);
        w_has_tag_local(b, 2, TAG_ARR); w_i32_eqz(b); w_br_if(b, 0);
        w_local_get(b, 2); w_i32_wrap_i64(b); w_local_tee(b, 3); w_i32_load(b, 0); w_i32_const(b, OK_ARR); w_i32_ne(b); w_br_if(b, 0);
        w_local_get(b, 3); w_i32_load(b, 36); w_br_if(b, 0);
        w_local_get(b, 3); w_i32_load(b, 24); w_local_tee(b, 5); w_i32_const(b, 32); w_i32_gt_u(b); w_br_if(b, 0);
        w_local_get(b, 5); w_call(b, rt.fn_arg_window); w_local_tee(b, 4); w_local_set(b, 7);
        w_local_get(b, 3); w_i32_load(b, 32); w_local_set(b, 6);
        w_dense_copy(b, 6, 7, 5, 8); w_br_if(b, 0);
        w_local_get(b, 7); w_global_set(b, rt.g_arg_sp);
        w_local_get(b, 0); w_local_get(b, 1); w_local_get(b, 4); w_local_get(b, 3); w_i32_load(b, 24); w_i64_const(b, JS_UNDEF); w_call(b, rt.fn_call);
        w_local_get(b, 4); w_global_set(b, rt.g_arg_sp); w_return(b);
    w_end(b);
    w_i64_const(b, JS_HOLE);
    wm_set_func_body(wm, rt.fn_dense_apply, 5, 1, 0, b[..]);
    return rt.fn_dense_apply;
}

// (array, argv, count) -> the array with these values at its end.
fn rt_arg_append(wm: WasmModule&, rt: RtPlan&) -> i64 {
    if rt.fn_arg_append >= 0 { return rt.fn_arg_append; }
    let params: u8[3] = [WT_I64, WT_I32, WT_I32];
    let result: u8[1] = [WT_I64];
    rt.fn_arg_append = wm_reserve_func(wm, wm_add_type(wm, params[..], result[..]));
    var b: u8[>..] = [];
    // 3 array, 4 new length, 5 to
    w_local_get(b, 2); w_i32_eqz(b); w_if(b, WT_VOID); w_local_get(b, 0); w_return(b); w_end(b);
    w_local_get(b, 0); w_i32_wrap_i64(b); w_local_tee(b, 3); w_i32_load(b, 24); w_local_get(b, 2); w_i32_add(b); w_local_tee(b, 4);
    w_local_get(b, 3); w_i32_load(b, 28); w_i32_gt_u(b);
    w_if(b, WT_VOID);
        // Writing behind the end makes room for everything in between.
        w_local_get(b, 3); w_local_get(b, 4); w_i32_const(b, 1); w_i32_sub(b); w_i64_const(b, JS_UNDEF); w_call(b, rt.fn_arr_set);
    w_end(b);
    w_local_get(b, 3); w_local_get(b, 4); w_i32_store(b, 24);
    w_local_get(b, 3); w_i32_load(b, 32); w_local_get(b, 4); w_local_get(b, 2); w_i32_sub(b); w_i32_const(b, 3); w_i32_shl(b); w_i32_add(b); w_local_set(b, 5);
    w_loop(b, WT_VOID);
        w_local_get(b, 5); w_local_get(b, 1); w_i64_load(b, 0); w_i64_store(b, 0);
        w_local_get(b, 5); w_i32_const(b, 8); w_i32_add(b); w_local_set(b, 5);
        w_local_get(b, 1); w_i32_const(b, 8); w_i32_add(b); w_local_set(b, 1);
        w_local_get(b, 2); w_i32_const(b, 1); w_i32_sub(b); w_local_tee(b, 2); w_br_if(b, 0);
    w_end(b);
    w_local_get(b, 0);
    wm_set_func_body(wm, rt.fn_arg_append, 3, 0, 0, b[..]);
    return rt.fn_arg_append;
}
