// Compiled Wasm runtime helpers for JSON, RegExp, and Promise + microtask queue.
import std;
import model;
import ir;
import wasm_enc;
import rt_layout;
import rt_core;
import rt_obj;

// ---------------------------------------------------------------------------
// JSON.stringify & JSON.parse
// ---------------------------------------------------------------------------

// Emit scalar serialization and the recursive JSON walks.
fn emit_rt_json_stringify(wm: WasmModule&, rt: RtPlan&, m: Model&) {
    var b: u8[>..] = [];
    // param 0: v
    // locals i32: 1=ptr, 2=len, 3=i, 4=c, 5=buffer, 6=out, 7=temp. f64: 8=x
    w_local_get(b, 0); w_i64_const(b, JS_UNDEF); w_i64_eq(b);
    w_has_tag_local(b, 0, TAG_FN); w_i32_or(b);
    w_has_tag_local(b, 0, TAG_SYM); w_i32_or(b);
    w_if(b, WT_VOID); w_i64_const(b, JS_UNDEF); w_return(b); w_end(b);
    w_local_get(b, 0); w_i64_const(b, JS_NULL); w_i64_eq(b);
    w_if(b, WT_VOID); w_push_static_str(b, wm, rt, m, "null"); w_return(b); w_end(b);
    w_local_get(b, 0); w_i64_const(b, JS_TRUE); w_i64_eq(b);
    w_if(b, WT_VOID); w_push_static_str(b, wm, rt, m, "true"); w_return(b); w_end(b);
    w_local_get(b, 0); w_i64_const(b, JS_FALSE); w_i64_eq(b);
    w_if(b, WT_VOID); w_push_static_str(b, wm, rt, m, "false"); w_return(b); w_end(b);
    // Number: NaN and +/-Infinity become "null".
    w_is_num_local(b, 0);
    w_if(b, WT_VOID);
        w_local_get(b, 0); w_f64_reinterpret_i64(b); w_local_tee(b, 8);
        w_local_get(b, 8); w_f64_sub(b); w_f64_const(b, 0.0); w_f64_ne(b); // NaN or Inf!
        w_if(b, WT_VOID); w_push_static_str(b, wm, rt, m, "null"); w_return(b); w_end(b);
        w_local_get(b, 8); w_call(b, rt.fn_num_to_str); w_return(b);
    w_end(b);
    // QuoteJSONString. Allocate for the worst case (six bytes per input
    // byte) once. A lone surrogate is represented internally as WTF-8.
    w_has_tag_local(b, 0, TAG_STR);
    w_if(b, WT_VOID);
        w_local_get(b, 0); w_i32_wrap_i64(b); w_local_tee(b, 1); w_i32_load(b, 0); w_local_set(b, 2);
        w_local_get(b, 2); w_i32_const(b, 6); w_i32_mul(b); w_i32_const(b, 2); w_i32_add(b);
        w_call(b, rt.fn_alloc); w_local_tee(b, 5); w_i32_const(b, 34); w_i32_store8(b, 0);
        w_local_get(b, 5); w_i32_const(b, 1); w_i32_add(b); w_local_set(b, 6);
        w_block(b, WT_VOID); w_loop(b, WT_VOID);
            w_local_get(b, 3); w_local_get(b, 2); w_i32_ge_u(b); w_br_if(b, 1);
            w_local_get(b, 1); w_local_get(b, 3); w_i32_add(b); w_i32_load8_u(b, 8); w_local_set(b, 4);
            json_advance(b);
            w_local_get(b, 4); w_i32_const(b, 237); w_i32_eq(b);
            w_local_get(b, 3); w_i32_const(b, 1); w_i32_add(b); w_local_get(b, 2); w_i32_lt_u(b); w_i32_and(b);
            w_if(b, WT_VOID);
                w_local_get(b, 1); w_local_get(b, 3); w_i32_add(b); w_i32_load8_u(b, 8); w_local_tee(b, 7); w_i32_const(b, 160); w_i32_ge_u(b);
                w_if(b, WT_VOID);
                    json_advance(b);
                    w_local_get(b, 7); w_i32_const(b, 63); w_i32_and(b); w_i32_const(b, 6); w_i32_shl(b);
                    w_local_get(b, 1); w_local_get(b, 3); w_i32_add(b); w_i32_load8_u(b, 8); w_i32_const(b, 63); w_i32_and(b); w_i32_or(b);
                    w_i32_const(b, 0xd000); w_i32_or(b); w_local_set(b, 4);
                    json_advance(b);
                w_end(b);
            w_end(b);
            w_i32_const(b, 0); w_local_set(b, 7);
            var special: i64[7] = [8, 9, 10, 12, 13, 34, 92];
            var escaped: i64[7] = [98, 116, 110, 102, 114, 34, 92];
            for i in 7 {
                w_local_get(b, 4); w_i32_const(b, special[i]); w_i32_eq(b);
                w_if(b, WT_VOID); w_i32_const(b, escaped[i]); w_local_set(b, 7); w_end(b);
            }
            w_local_get(b, 7);
            w_if(b, WT_VOID);
                w_local_get(b, 6); w_i32_const(b, 92); w_i32_store8(b, 0);
                w_local_get(b, 6); w_local_get(b, 7); w_i32_store8(b, 1);
                w_local_get(b, 6); w_i32_const(b, 2); w_i32_add(b); w_local_set(b, 6);
            w_else(b);
                w_local_get(b, 4); w_i32_const(b, 32); w_i32_lt_u(b);
                w_local_get(b, 4); w_i32_const(b, 255); w_i32_gt_u(b); w_i32_or(b);
                w_if(b, WT_VOID);
                    w_local_get(b, 6); w_i32_const(b, 92); w_i32_store8(b, 0);
                    w_local_get(b, 6); w_i32_const(b, 117); w_i32_store8(b, 1);
                    for i in 4 {
                        w_local_get(b, 6); w_i32_const(b, rt_static_str(wm, rt, m, "0123456789abcdef"));
                        w_local_get(b, 4); w_i32_const(b, (3 - i) * 4); w_i32_shr_u(b); w_i32_const(b, 15); w_i32_and(b);
                        w_i32_add(b); w_i32_load8_u(b, 8); w_i32_store8(b, i + 2);
                    }
                    w_local_get(b, 6); w_i32_const(b, 6); w_i32_add(b); w_local_set(b, 6);
                w_else(b);
                    w_local_get(b, 6); w_local_get(b, 4); w_i32_store8(b, 0);
                    w_local_get(b, 6); w_i32_const(b, 1); w_i32_add(b); w_local_set(b, 6);
                w_end(b);
            w_end(b);
            w_br(b, 0);
        w_end(b); w_end(b);
        w_local_get(b, 6); w_i32_const(b, 34); w_i32_store8(b, 0);
        w_local_get(b, 5); w_local_get(b, 6); w_local_get(b, 5); w_i32_sub(b);
        w_i32_const(b, 1); w_i32_add(b); w_call(b, rt.fn_str_alloc); w_return(b);
    w_end(b);
    w_i64_const(b, JS_UNDEF);
    wm_set_func_body(wm, rt.fn_json_scalar, 7, 0, 1, b[..]);
    emit_json_options(wm, rt, m);
    emit_json_walk(wm, rt, m, false);
    emit_json_walk(wm, rt, m, true);
}

// Each walk carries its own state so callbacks can recursively call JSON APIs.
// Frame: parent +0, container +8, callback +16, optional key list +24,
// gap +32, indentation +40. Only ancestors participate in cycle detection.
fn json_unbox(b: u8[>..]&, rt: const RtPlan&, loc: i64, tmp: i64, key: bool) {
    w_has_tag_local(b, loc, TAG_OBJ);
    w_if(b, WT_VOID);
        w_local_get(b, loc); w_i32_wrap_i64(b); w_i32_load(b, 0); w_i32_const(b, OK_PRIM_WRAP); w_i32_eq(b);
        w_if(b, WT_VOID);
            w_local_get(b, loc); w_i32_wrap_i64(b); w_i64_load(b, 32); w_local_set(b, tmp);
            w_is_num_local(b, tmp);
            w_if(b, WT_VOID);
                w_local_get(b, loc);
                if key { w_call(b, rt.fn_to_str); }
                else { w_call(b, rt.fn_to_num); w_call(b, rt.fn_box_f64); }
                w_local_set(b, loc);
            w_else(b);
                w_has_tag_local(b, tmp, TAG_STR);
                w_if(b, WT_VOID); w_local_get(b, loc); w_call(b, rt.fn_to_str); w_local_set(b, loc);
                w_else(b); w_local_get(b, tmp); w_local_set(b, loc); w_end(b);
            w_end(b);
        w_end(b);
    w_end(b);
}

// Initialize the root frame and snapshot a replacer list once, before
// converting space. Non-string and non-number entries are ignored.
fn emit_json_options(wm: WasmModule&, rt: RtPlan&, m: Model&) {
    var b: u8[>..] = [];
    // 0 replacer, 1 space, 2 frame, 3 sp, 4 len, 5 i, 6 j, 7 list, 8 item, 9 tmp
    w_i32_const(b, 48); w_call(b, rt.fn_alloc); w_local_tee(b, 2);
    w_local_get(b, 0); w_i64_store(b, 16);
    w_i64_const(b, JS_UNDEF); w_local_set(b, 7);
    w_has_tag_local(b, 0, TAG_FN); w_i32_eqz(b);
    w_if(b, WT_VOID);
        w_builtin_one(b, rt, BI_ARR_IS_ARRAY, 0, 3); w_i64_const(b, JS_TRUE); w_i64_eq(b);
        w_if(b, WT_VOID);
            w_i32_const(b, 4); w_call(b, rt.fn_new_arr); w_local_set(b, 7);
            w_arraylike_length(b, wm, rt, m, 0); w_local_set(b, 4);
            w_block(b, WT_VOID); w_loop(b, WT_VOID);
                w_local_get(b, 5); w_local_get(b, 4); w_i32_ge_u(b); w_br_if(b, 1);
                w_local_get(b, 0); w_local_get(b, 5); w_f64_convert_i32_u(b); w_call(b, rt.fn_num_to_str);
                w_call(b, rt.fn_prop_get); w_local_set(b, 8);
                w_local_get(b, 5); w_i32_const(b, 1); w_i32_add(b); w_local_set(b, 5);
                json_unbox(b, rt, 8, 9, true);
                w_is_num_local(b, 8); w_has_tag_local(b, 8, TAG_STR); w_i32_or(b); w_i32_eqz(b); w_br_if(b, 0);
                w_local_get(b, 8); w_call(b, rt.fn_to_str); w_local_set(b, 8);
                w_i32_const(b, 0); w_local_set(b, 6);
                w_block(b, WT_VOID); w_loop(b, WT_VOID);
                    w_local_get(b, 6); w_local_get(b, 7); w_i32_wrap_i64(b); w_i32_load(b, 24); w_i32_ge_u(b); w_br_if(b, 1);
                    w_dense_item(b, 7, 6); w_local_get(b, 8); w_call(b, rt.fn_seq); w_br_if(b, 2);
                    w_local_get(b, 6); w_i32_const(b, 1); w_i32_add(b); w_local_set(b, 6); w_br(b, 0);
                w_end(b); w_end(b);
                w_local_get(b, 7); w_local_get(b, 8); w_call(b, rt.fn_arr_push); w_drop(b); w_br(b, 0);
            w_end(b); w_end(b);
        w_end(b);
    w_end(b);
    w_local_get(b, 2); w_local_get(b, 7); w_i64_store(b, 24);
    json_unbox(b, rt, 1, 9, false);
    w_local_get(b, 2); w_push_static_str(b, wm, rt, m, ""); w_i64_store(b, 40);
    w_local_get(b, 2);
    w_is_num_local(b, 1);
    w_if(b, WT_I64);
        w_push_static_str(b, wm, rt, m, "          "); w_i32_wrap_i64(b); w_i32_const(b, 0);
        w_local_get(b, 1); w_f64_reinterpret_i64(b); w_f64_const(b, 10.0); w_f64_min(b);
        w_i32_trunc_sat_f64_u(b); w_call(b, rt.fn_str_slice);
    w_else(b);
        w_has_tag_local(b, 1, TAG_STR);
        w_if(b, WT_I64);
            w_local_get(b, 1); w_i32_wrap_i64(b); w_i32_const(b, 0); w_i32_const(b, 10); w_call(b, rt.fn_str_slice);
        w_else(b); w_push_static_str(b, wm, rt, m, ""); w_end(b);
    w_end(b);
    w_i64_store(b, 32);
    w_local_get(b, 2);
    wm_set_func_body(wm, rt.fn_json_options, 5, 3, 0, b[..]);
}

// Walk locals: callback 12, receiver supplied by caller, key 1, value 10.
// toJSON takes the key alone. The reviver also gets a fresh context object.
fn json_callback(b: u8[>..]&, rt: const RtPlan&, receiver: i64, argc: i64) {
    w_global_get(b, rt.g_arg_sp); w_local_tee(b, 3); w_local_get(b, 1); w_i64_store(b, 0);
    if argc >= 2 { w_local_get(b, 3); w_local_get(b, 10); w_i64_store(b, 8); }
    if argc == 3 { w_local_get(b, 3); w_local_get(b, 16); w_i64_store(b, 16); }
    w_local_get(b, 3); w_i32_const(b, argc * 8); w_i32_add(b); w_global_set(b, rt.g_arg_sp);
    w_local_get(b, 12); w_local_get(b, receiver); w_local_get(b, 3); w_i32_const(b, argc); w_i64_const(b, JS_UNDEF);
    w_call(b, rt.fn_call); w_local_get(b, 3); w_global_set(b, rt.g_arg_sp);
}

fn json_indent(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&, frame: i64) {
    w_local_get(b, 9);
    w_if(b, WT_VOID);
        w_local_get(b, 15); w_push_static_str(b, wm, rt, m, "\n"); w_call(b, rt.fn_str_concat);
        w_local_get(b, frame); w_i64_load(b, 40); w_call(b, rt.fn_str_concat); w_local_set(b, 15);
    w_end(b);
}

// Emit separate pre-order serialization and post-order internalization walks.
// Snapshot keys (or array length) before visiting children. Read each value
// when reached so an earlier callback can modify later siblings.
fn emit_json_walk(wm: WasmModule&, rt: RtPlan&, m: Model&, revive: bool) {
    var b: u8[>..] = [];
    let fid = if revive { rt.fn_json_revive } else { rt.fn_json_stringify };
    // 0 holder, 1 key, 2 frame. i32: 3 scratch, 4 child frame, 5 array,
    // 6 len, 7 index, 8 emitted count or parse record, 9 pretty. i64: 10 value, 11 keys,
    // 12 hook, 13 child key, 14 result, 15 text, 16 context.
    w_local_get(b, 0); w_local_get(b, 1); w_call(b, rt.fn_prop_get); w_local_set(b, 10);
    if revive {
        // The root frame points directly to its record. Child frames point
        // to the parent's record, which may be absent after a replacement.
        w_local_get(b, 2); w_i32_load(b, 4); w_local_set(b, 8);
        w_local_get(b, 2); w_i32_load(b, 0);
        w_if(b, WT_VOID);
            w_local_get(b, 8); w_local_get(b, 1); w_call(b, rt.fn_prop_find_own); w_local_tee(b, 8);
            w_if(b, WT_VOID); w_local_get(b, 8); w_i32_load(b, 8); w_local_set(b, 8); w_end(b);
        w_end(b);
        w_local_get(b, 8);
        w_if(b, WT_VOID);
            w_local_get(b, 8); w_i64_load(b, 32); w_local_get(b, 10); w_i64_ne(b);
            w_if(b, WT_VOID);
                w_has_tag_local(b, 10, TAG_STR); w_local_get(b, 8); w_i64_load(b, 32);
                w_local_get(b, 10); w_call(b, rt.fn_seq); w_i32_and(b); w_i32_eqz(b);
                w_if(b, WT_VOID); w_i32_const(b, 0); w_local_set(b, 8); w_end(b);
            w_end(b);
        w_end(b);
    }
    if !revive {
        w_is_objlike_local(b, 10); w_has_tag_local(b, 10, TAG_BIG); w_i32_or(b);
        w_if(b, WT_VOID);
            w_local_get(b, 10); w_push_static_str(b, wm, rt, m, "toJSON"); w_call(b, rt.fn_prop_get); w_local_set(b, 12);
            w_has_tag_local(b, 12, TAG_FN);
            w_if(b, WT_VOID); json_callback(b, rt, 10, 1); w_local_set(b, 10); w_end(b);
        w_end(b);
        w_local_get(b, 2); w_i64_load(b, 16); w_local_set(b, 12);
        w_has_tag_local(b, 12, TAG_FN);
        w_if(b, WT_VOID); json_callback(b, rt, 0, 2); w_local_set(b, 10); w_end(b);
        json_unbox(b, rt, 10, 12, false);
        w_has_tag_local(b, 10, TAG_OBJ);
        w_if(b, WT_VOID);
            w_local_get(b, 10); w_i32_wrap_i64(b); w_i32_load(b, 0); w_i32_const(b, OK_RAW_JSON); w_i32_eq(b);
            w_if(b, WT_VOID); w_local_get(b, 10); w_i32_wrap_i64(b); w_i64_load(b, 32); w_return(b); w_end(b);
        w_end(b);
        w_has_tag_local(b, 10, TAG_BIG);
        w_if(b, WT_VOID);
            w_i32_const(b, 1); w_push_static_str(b, wm, rt, m, "Cannot serialize BigInt"); w_call(b, rt.fn_throw_err);
        w_end(b);
        w_has_tag_local(b, 10, TAG_FN);
        w_if(b, WT_VOID); w_i64_const(b, JS_UNDEF); w_return(b); w_end(b);
    }
    w_is_objlike_local(b, 10);
    w_if(b, WT_VOID);
        if !revive {
            w_local_get(b, 2); w_local_set(b, 3);
            w_block(b, WT_VOID); w_loop(b, WT_VOID);
                w_local_get(b, 3); w_i32_load(b, 0); w_i32_eqz(b); w_br_if(b, 1);
                w_local_get(b, 3); w_i64_load(b, 8); w_local_get(b, 10); w_i64_eq(b);
                w_if(b, WT_VOID);
                    w_i32_const(b, 1); w_push_static_str(b, wm, rt, m, "Circular JSON structure"); w_call(b, rt.fn_throw_err);
                w_end(b);
                w_local_get(b, 3); w_i32_load(b, 0); w_local_set(b, 3); w_br(b, 0);
            w_end(b); w_end(b);
        }
        w_i32_const(b, 48); w_call(b, rt.fn_alloc); w_local_tee(b, 4);
        w_local_get(b, 2); w_i32_const(b, 48); w_memory_copy(b);
        w_local_get(b, 4); w_local_get(b, 2); w_i32_store(b, 0);
        w_local_get(b, 4); w_local_get(b, 10); w_i64_store(b, 8);
        if revive { w_local_get(b, 4); w_local_get(b, 8); w_i32_store(b, 4); }
        w_builtin_one(b, rt, BI_ARR_IS_ARRAY, 10, 3); w_i64_const(b, JS_TRUE); w_i64_eq(b); w_local_tee(b, 5);
        w_if(b, WT_VOID);
            w_arraylike_length(b, wm, rt, m, 10); w_local_set(b, 6);
        w_else(b);
            w_local_get(b, 2); w_i64_load(b, 24); w_local_set(b, 11);
            w_has_tag_local(b, 11, TAG_ARR); w_i32_eqz(b);
            w_if(b, WT_VOID); w_builtin_one(b, rt, BI_OBJ_KEYS, 10, 3); w_local_set(b, 11); w_end(b);
            w_local_get(b, 11); w_i32_wrap_i64(b); w_i32_load(b, 24); w_local_set(b, 6);
        w_end(b);
        if !revive {
            w_local_get(b, 2); w_i64_load(b, 32); w_i32_wrap_i64(b); w_i32_load(b, 0); w_local_tee(b, 9);
            w_if(b, WT_VOID);
                w_local_get(b, 4); w_local_get(b, 2); w_i64_load(b, 40); w_local_get(b, 2); w_i64_load(b, 32);
                w_call(b, rt.fn_str_concat); w_i64_store(b, 40);
            w_end(b);
            w_push_static_str(b, wm, rt, m, "["); w_push_static_str(b, wm, rt, m, "{"); w_local_get(b, 5); w_select(b); w_local_set(b, 15);
        }
        w_block(b, WT_VOID); w_loop(b, WT_VOID);
            w_local_get(b, 7); w_local_get(b, 6); w_i32_ge_u(b); w_br_if(b, 1);
            w_local_get(b, 5);
            w_if(b, WT_I64); w_local_get(b, 7); w_f64_convert_i32_u(b); w_call(b, rt.fn_num_to_str);
            w_else(b); w_dense_item(b, 11, 7); w_end(b); w_local_set(b, 13);
            w_local_get(b, 10); w_local_get(b, 13); w_local_get(b, 4); w_call(b, fid); w_local_set(b, 14);
            w_local_get(b, 7); w_i32_const(b, 1); w_i32_add(b); w_local_set(b, 7);
            if revive {
                // Both deletion and CreateDataProperty fail silently when an
                // earlier callback has made this property non-configurable.
                w_local_get(b, 10); w_i32_wrap_i64(b); w_local_get(b, 13); w_call(b, rt.fn_prop_find_own); w_local_tee(b, 3);
                w_if(b, WT_VOID);
                    w_local_get(b, 3); w_i32_load(b, 32); w_i32_const(b, PDF_CONFIG); w_i32_and(b); w_i32_eqz(b); w_br_if(b, 1);
                w_end(b);
            }
            w_local_get(b, 14); w_i64_const(b, JS_UNDEF); w_i64_eq(b);
            if revive {
                w_if(b, WT_VOID);
                    w_local_get(b, 10); w_local_get(b, 13); w_call(b, rt.fn_prop_del); w_drop(b);
                w_else(b);
                    // Proxies observe CreateDataProperty via [[DefineOwnProperty]].
                    w_local_get(b, 10); w_i32_wrap_i64(b); w_i32_load(b, 0); w_i32_const(b, OK_PROXY); w_i32_eq(b);
                    w_if(b, WT_VOID);
                        w_global_get(b, rt.g_obj_proto); w_call(b, rt.fn_new_obj); w_local_set(b, 16);
                        w_local_get(b, 16); w_i32_wrap_i64(b); w_push_static_str_atom(b, wm, rt, m, ATOM_VALUE);
                        w_local_get(b, 14); w_i32_const(b, PDF_DEFAULT); w_call(b, rt.fn_prop_def_raw);
                        for k in 3 {
                            w_local_get(b, 16); w_i32_wrap_i64(b);
                            if k == 0 { w_push_static_str(b, wm, rt, m, "writable"); }
                            else if k == 1 { w_push_static_str(b, wm, rt, m, "enumerable"); }
                            else { w_push_static_str(b, wm, rt, m, "configurable"); }
                            w_i64_const(b, JS_TRUE); w_i32_const(b, PDF_DEFAULT); w_call(b, rt.fn_prop_def_raw);
                        }
                        w_global_get(b, rt.g_arg_sp); w_local_tee(b, 3); w_local_get(b, 10); w_i64_store(b, 0);
                        w_local_get(b, 3); w_local_get(b, 13); w_i64_store(b, 8);
                        w_local_get(b, 3); w_local_get(b, 16); w_i64_store(b, 16);
                        w_local_get(b, 3); w_i32_const(b, 24); w_i32_add(b); w_global_set(b, rt.g_arg_sp);
                        w_i32_const(b, BI_REFLECT_DEF_PROP); w_i64_const(b, JS_UNDEF); w_local_get(b, 3); w_i32_const(b, 3);
                        w_i64_const(b, JS_UNDEF); w_call(b, rt.fn_call_builtin); w_drop(b);
                        w_local_get(b, 3); w_global_set(b, rt.g_arg_sp);
                        w_br(b, 2);
                    w_end(b);
                    w_local_get(b, 5);
                    w_if(b, WT_VOID);
                        w_local_get(b, 10); w_local_get(b, 13); w_local_get(b, 14); w_i32_const(b, 0);
                        w_call(b, rt.fn_prop_set); w_drop(b);
                    w_else(b);
                        w_local_get(b, 10); w_i32_wrap_i64(b); w_local_get(b, 13); w_local_get(b, 14);
                        w_i32_const(b, PDF_DEFAULT); w_call(b, rt.fn_prop_def_raw);
                    w_end(b);
                w_end(b);
            } else {
                w_if(b, WT_VOID);
                    w_local_get(b, 5); w_i32_eqz(b); w_br_if(b, 1);
                    w_push_static_str(b, wm, rt, m, "null"); w_local_set(b, 14);
                w_end(b);
                w_local_get(b, 8);
                w_if(b, WT_VOID);
                    w_local_get(b, 15); w_push_static_str(b, wm, rt, m, ","); w_call(b, rt.fn_str_concat); w_local_set(b, 15);
                w_end(b);
                w_i32_const(b, 1); w_local_set(b, 8);
                json_indent(b, wm, rt, m, 4);
                w_local_get(b, 5); w_i32_eqz(b);
                w_if(b, WT_VOID);
                    w_local_get(b, 15); w_local_get(b, 13); w_call(b, rt.fn_json_scalar); w_call(b, rt.fn_str_concat);
                    w_push_static_str(b, wm, rt, m, ": "); w_push_static_str(b, wm, rt, m, ":"); w_local_get(b, 9); w_select(b);
                    w_call(b, rt.fn_str_concat); w_local_set(b, 15);
                w_end(b);
                w_local_get(b, 15); w_local_get(b, 14); w_call(b, rt.fn_str_concat); w_local_set(b, 15);
            }
            w_br(b, 0);
        w_end(b); w_end(b);
        if !revive {
            w_local_get(b, 8); w_if(b, WT_VOID); json_indent(b, wm, rt, m, 2); w_end(b);
            w_local_get(b, 15); w_push_static_str(b, wm, rt, m, "]"); w_push_static_str(b, wm, rt, m, "}");
            w_local_get(b, 5); w_select(b); w_call(b, rt.fn_str_concat); w_return(b);
        }
    w_end(b);
    if revive {
        w_global_get(b, rt.g_obj_proto); w_call(b, rt.fn_new_obj); w_local_set(b, 16);
        w_local_get(b, 2); w_i64_load(b, 16); w_local_set(b, 12);
        w_local_get(b, 8);
        w_if(b, WT_VOID);
            w_is_objlike_local(b, 10); w_i32_eqz(b);
            w_if(b, WT_VOID);
                w_local_get(b, 16); w_i32_wrap_i64(b); w_push_static_str(b, wm, rt, m, "source");
                w_local_get(b, 8); w_i64_load(b, 40); w_i32_const(b, PDF_DEFAULT); w_call(b, rt.fn_prop_def_raw);
            w_end(b);
        w_end(b);
        json_callback(b, rt, 0, 3);
    } else {
        w_local_get(b, 10); w_call(b, rt.fn_json_scalar);
    }
    wm_set_func_body(wm, fid, 7, 7, 0, b[..]);
}

// The cursor stores the current offset, a capture flag, and the most recent
// parse record. Only a parse with a reviver allocates records. Each record
// contains the original value (+32), its primitive source (+40) and child
// records keyed by property name. Duplicate names replace earlier records.
fn emit_json_parse_record(wm: WasmModule&, rt: const RtPlan&) {
    var b: u8[>..] = [];
    // 0 input, 1 cursor, 2 record ptr, 3 result
    w_local_get(b, 1); w_i32_load(b, 4);
    w_if(b, WT_VOID);
        w_i32_const(b, 0); w_call(b, rt.fn_new_obj); w_i32_wrap_i64(b); w_local_set(b, 2);
    w_end(b);
    w_local_get(b, 0); w_local_get(b, 1); w_local_get(b, 2); w_call(b, rt.fn_json_parse_inner); w_local_set(b, 3);
    w_local_get(b, 2);
    w_if(b, WT_VOID);
        w_local_get(b, 2); w_local_get(b, 3); w_i64_store(b, 32);
        w_is_objlike_local(b, 3); w_i32_eqz(b);
        w_if(b, WT_VOID);
            w_local_get(b, 2); w_local_get(b, 0); w_local_get(b, 1); w_i32_load(b, 16);
            w_local_get(b, 1); w_i32_load(b, 0); w_call(b, rt.fn_str_slice); w_i64_store(b, 40);
        w_end(b);
        w_local_get(b, 1); w_local_get(b, 2); w_i64_extend_i32_u(b); w_i64_const(b, TAG_OBJ); w_i64_or(b); w_i64_store(b, 8);
    w_end(b);
    w_local_get(b, 3);
    wm_set_func_body(wm, rt.fn_json_parse, 1, 1, 0, b[..]);
}

fn json_save_child(b: u8[>..]&, rt: const RtPlan&, array: bool) {
    w_local_get(b, 7);
    w_if(b, WT_VOID);
        w_local_get(b, 7);
        if array {
            w_local_get(b, 8); w_i32_wrap_i64(b); w_i32_load(b, 24); w_i32_const(b, 1);
            w_i32_sub(b); w_f64_convert_i32_u(b); w_call(b, rt.fn_num_to_str);
        } else { w_local_get(b, 9); }
        w_local_get(b, 1); w_i64_load(b, 8); w_i32_const(b, PDF_DEFAULT); w_call(b, rt.fn_prop_def_raw);
    w_end(b);
}

fn json_syntax_error(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&) {
    w_i32_const(b, 4); w_push_static_str(b, wm, rt, m, "Invalid JSON token"); w_call(b, rt.fn_throw_err);
}

// JSON number grammar. Peek returns -1 at end of input.
fn json_peek(b: u8[>..]&) {
    w_local_get(b, 3); w_local_get(b, 2); w_i32_lt_u(b);
    w_if(b, WT_I32); w_local_get(b, 0); w_local_get(b, 3); w_i32_add(b); w_i32_load8_u(b, 8);
    w_else(b); w_i32_const(b, -1); w_end(b);
}
fn json_advance(b: u8[>..]&) {
    w_local_get(b, 3); w_i32_const(b, 1); w_i32_add(b); w_local_set(b, 3);
}
fn json_digits(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&) {
    w_local_get(b, 3); w_local_set(b, 6);
    w_block(b, WT_VOID); w_loop(b, WT_VOID);
        json_peek(b); w_i32_const(b, 48); w_i32_sub(b); w_i32_const(b, 9); w_i32_gt_u(b); w_br_if(b, 1);
        json_advance(b); w_br(b, 0);
    w_end(b); w_end(b);
    w_local_get(b, 3); w_local_get(b, 6); w_i32_eq(b);
    w_if(b, WT_VOID); json_syntax_error(b, wm, rt, m); w_end(b);
}

fn json_keyword(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&, word: const u8[:], value: i64) {
    w_local_get(b, 4); w_i32_const(b, word[0] as! i64); w_i32_eq(b);
    w_if(b, WT_VOID);
        for i in word.len {
            if i > 0 {
                json_peek(b); w_i32_const(b, word[i] as! i64); w_i32_ne(b);
                w_if(b, WT_VOID); json_syntax_error(b, wm, rt, m); w_end(b);
            }
            json_advance(b);
        }
        w_local_get(b, 1); w_local_get(b, 3); w_i32_store(b, 0);
        w_i64_const(b, value); w_return(b);
    w_end(b);
}

// JSONWhitespace is exactly space, tab, LF or CR.
fn json_skip_space(b: u8[>..]&) {
    w_block(b, WT_VOID);
    w_loop(b, WT_VOID);
        w_local_get(b, 3); w_local_get(b, 2); w_i32_ge_u(b); w_br_if(b, 1);
        w_local_get(b, 0); w_local_get(b, 3); w_i32_add(b); w_i32_load8_u(b, 8); w_local_tee(b, 4);
        w_i32_const(b, 32); w_i32_eq(b);
        w_local_get(b, 4); w_i32_const(b, 9); w_i32_eq(b); w_i32_or(b);
        w_local_get(b, 4); w_i32_const(b, 10); w_i32_eq(b); w_i32_or(b);
        w_local_get(b, 4); w_i32_const(b, 13); w_i32_eq(b); w_i32_or(b);
        w_i32_eqz(b); w_br_if(b, 1);
        w_local_get(b, 3); w_i32_const(b, 1); w_i32_add(b); w_local_set(b, 3);
        w_br(b, 0);
    w_end(b); w_end(b);
}

// Recursive-descent JSON parser helper: rt_json_parse(str_ptr: i32, pos_ptr: i32) -> i64
// Uses linear-memory i32 cursor at pos_ptr!
fn emit_rt_json_parse(wm: WasmModule&, rt: RtPlan&, m: Model&) {
    var b: u8[>..] = [];
    emit_json_parse_record(wm, rt);
    // params: 0=str_ptr, 1=pos_ptr, 2=record. Save record in local 7,
    // reusing 2 for input length.
    w_local_get(b, 2); w_local_set(b, 7);
    // locals i32: 2=len, 3=pos, 4=c, 5=start, 6=buf_len
    // locals i64: 8=res, 9=key, 10=val
    w_local_get(b, 0); w_i32_load(b, 0); w_local_set(b, 2);
    w_local_get(b, 1); w_i32_load(b, 0); w_local_set(b, 3);
    json_skip_space(b);

    w_local_get(b, 3); w_local_get(b, 2); w_i32_ge_u(b);
    w_if(b, WT_VOID);
        w_i32_const(b, 4); w_push_static_str(b, wm, rt, m, "Unexpected end of JSON input");
        w_call(b, rt.fn_throw_err);
    w_end(b);
    w_local_get(b, 0); w_local_get(b, 3); w_i32_add(b); w_i32_load8_u(b, 8); w_local_set(b, 4);

    w_local_get(b, 1); w_local_get(b, 3); w_i32_store(b, 16);
    // String "..."
    w_local_get(b, 4); w_i32_const(b, 34); w_i32_eq(b);
    w_if(b, WT_VOID);
        w_local_get(b, 3); w_i32_const(b, 1); w_i32_add(b); w_local_set(b, 3);
        w_push_static_str(b, wm, rt, m, ""); w_local_set(b, 8);
        w_block(b, WT_VOID);
        w_loop(b, WT_VOID);
            w_local_get(b, 3); w_local_get(b, 2); w_i32_ge_u(b);
            w_if(b, WT_VOID);
                w_i32_const(b, 4); w_push_static_str(b, wm, rt, m, "Unterminated JSON string");
                w_call(b, rt.fn_throw_err);
            w_end(b);
            w_local_get(b, 0); w_local_get(b, 3); w_i32_add(b); w_i32_load8_u(b, 8); w_local_tee(b, 4);
            w_i32_const(b, 34); w_i32_eq(b);
            w_if(b, WT_VOID);
                w_local_get(b, 3); w_i32_const(b, 1); w_i32_add(b); w_local_set(b, 3);
                w_br(b, 2);
            w_end(b);
            w_local_get(b, 4); w_i32_const(b, 92); w_i32_eq(b);
            w_if(b, WT_VOID);
                w_local_get(b, 3); w_i32_const(b, 1); w_i32_add(b); w_local_set(b, 3);
                w_local_get(b, 3); w_local_get(b, 2); w_i32_ge_u(b);
                w_if(b, WT_VOID); w_i32_const(b, 4); w_push_static_str(b, wm, rt, m, "Unterminated JSON escape"); w_call(b, rt.fn_throw_err); w_end(b);
                w_local_get(b, 0); w_local_get(b, 3); w_i32_add(b); w_i32_load8_u(b, 8); w_local_set(b, 4);
                // Handle \uXXXX (4 hex digits)
                w_local_get(b, 4); w_i32_const(b, 117); w_i32_eq(b);
                w_if(b, WT_VOID);
                    w_local_get(b, 3); w_i32_const(b, 4); w_i32_add(b); w_local_get(b, 2); w_i32_ge_u(b);
                    w_if(b, WT_VOID); w_i32_const(b, 4); w_push_static_str(b, wm, rt, m, "Invalid JSON unicode escape"); w_call(b, rt.fn_throw_err); w_end(b);
                    w_i32_const(b, 0); w_local_set(b, 6); // codepoint accumulator
                    w_i32_const(b, 1); w_local_set(b, 5); // k = 1..4
                    w_block(b, WT_VOID); w_loop(b, WT_VOID);
                        w_local_get(b, 5); w_i32_const(b, 4); w_i32_gt_u(b); w_br_if(b, 1);
                        w_local_get(b, 0); w_local_get(b, 3); w_local_get(b, 5); w_i32_add(b); w_i32_add(b); w_i32_load8_u(b, 8); w_local_tee(b, 4);
                        w_i32_const(b, 48); w_i32_ge_u(b); w_local_get(b, 4); w_i32_const(b, 57); w_i32_le_u(b); w_i32_and(b);
                        w_if(b, WT_I32); w_local_get(b, 4); w_i32_const(b, 48); w_i32_sub(b);
                        w_else(b);
                            w_local_get(b, 4); w_i32_const(b, 32); w_i32_or(b); w_local_tee(b, 4);
                            w_i32_const(b, 97); w_i32_ge_u(b); w_local_get(b, 4); w_i32_const(b, 102); w_i32_le_u(b); w_i32_and(b);
                            w_if(b, WT_I32); w_local_get(b, 4); w_i32_const(b, 87); w_i32_sub(b);
                            w_else(b);
                                w_i32_const(b, 4); w_push_static_str(b, wm, rt, m, "Invalid hex digit in JSON unicode escape");
                                w_call(b, rt.fn_throw_err); w_i32_const(b, 0);
                            w_end(b);
                        w_end(b);
                        w_local_get(b, 6); w_i32_const(b, 4); w_i32_shl(b); w_i32_or(b); w_local_set(b, 6);
                        w_local_get(b, 5); w_i32_const(b, 1); w_i32_add(b); w_local_set(b, 5);
                        w_br(b, 0);
                    w_end(b); w_end(b);
                    // Encode codepoint (local 6) as UTF-8 in MEM_TMP_BUF!
                    w_local_get(b, 6); w_i32_const(b, 0x80); w_i32_lt_u(b);
                    w_if(b, WT_I32);
                        w_i32_const(b, MEM_TMP_BUF); w_local_get(b, 6); w_i32_store8(b, 0);
                        w_i32_const(b, 1);
                    w_else(b);
                        w_local_get(b, 6); w_i32_const(b, 0x800); w_i32_lt_u(b);
                        w_if(b, WT_I32);
                            w_i32_const(b, MEM_TMP_BUF); w_i32_const(b, 0xC0); w_local_get(b, 6); w_i32_const(b, 6); w_i32_shr_u(b); w_i32_or(b); w_i32_store8(b, 0);
                            w_i32_const(b, MEM_TMP_BUF); w_i32_const(b, 0x80); w_local_get(b, 6); w_i32_const(b, 0x3F); w_i32_and(b); w_i32_or(b); w_i32_store8(b, 1);
                            w_i32_const(b, 2);
                        w_else(b);
                            w_i32_const(b, MEM_TMP_BUF); w_i32_const(b, 0xE0); w_local_get(b, 6); w_i32_const(b, 12); w_i32_shr_u(b); w_i32_or(b); w_i32_store8(b, 0);
                            w_i32_const(b, MEM_TMP_BUF); w_i32_const(b, 0x80); w_local_get(b, 6); w_i32_const(b, 6); w_i32_shr_u(b); w_i32_const(b, 0x3F); w_i32_and(b); w_i32_or(b); w_i32_store8(b, 1);
                            w_i32_const(b, MEM_TMP_BUF); w_i32_const(b, 0x80); w_local_get(b, 6); w_i32_const(b, 0x3F); w_i32_and(b); w_i32_or(b); w_i32_store8(b, 2);
                            w_i32_const(b, 3);
                        w_end(b);
                    w_end(b);
                    w_local_set(b, 5);
                    w_local_get(b, 8); w_i32_const(b, MEM_TMP_BUF); w_local_get(b, 5); w_call(b, rt.fn_str_alloc);
                    w_call(b, rt.fn_str_concat); w_local_set(b, 8);
                    w_local_get(b, 3); w_i32_const(b, 5); w_i32_add(b); w_local_set(b, 3);
                w_else(b);
                    w_local_get(b, 8);
                    w_local_get(b, 4); w_i32_const(b, 110); w_i32_eq(b); // \n
                    w_if(b, WT_I64); w_push_static_str(b, wm, rt, m, "\n");
                    w_else(b);
                        w_local_get(b, 4); w_i32_const(b, 114); w_i32_eq(b); // \r
                        w_if(b, WT_I64); w_push_static_str(b, wm, rt, m, "\r");
                        w_else(b);
                            w_local_get(b, 4); w_i32_const(b, 116); w_i32_eq(b); // \t
                            w_if(b, WT_I64); w_push_static_str(b, wm, rt, m, "\t");
                            w_else(b);
                                w_local_get(b, 4); w_i32_const(b, 98); w_i32_eq(b); // \b
                                w_if(b, WT_I64); w_i32_const(b, MEM_TMP_BUF); w_i32_const(b, 8); w_i32_store8(b, 0); w_i32_const(b, MEM_TMP_BUF); w_i32_const(b, 1); w_call(b, rt.fn_str_alloc);
                                w_else(b);
                                    w_local_get(b, 4); w_i32_const(b, 102); w_i32_eq(b); // \f
                                    w_if(b, WT_I64); w_i32_const(b, MEM_TMP_BUF); w_i32_const(b, 12); w_i32_store8(b, 0); w_i32_const(b, MEM_TMP_BUF); w_i32_const(b, 1); w_call(b, rt.fn_str_alloc);
                                    w_else(b);
                                        w_local_get(b, 4); w_i32_const(b, 34); w_i32_eq(b);
                                        w_local_get(b, 4); w_i32_const(b, 92); w_i32_eq(b); w_i32_or(b);
                                        w_local_get(b, 4); w_i32_const(b, 47); w_i32_eq(b); w_i32_or(b);
                                        w_if(b, WT_I64);
                                            w_local_get(b, 0); w_i32_const(b, 8); w_i32_add(b); w_local_get(b, 3); w_i32_add(b);
                                            w_i32_const(b, 1); w_call(b, rt.fn_str_alloc);
                                        w_else(b);
                                            w_i32_const(b, 4); w_push_static_str(b, wm, rt, m, "Invalid JSON escape character");
                                            w_call(b, rt.fn_throw_err); w_push_static_str(b, wm, rt, m, "");
                                        w_end(b);
                                    w_end(b);
                                w_end(b);
                            w_end(b);
                        w_end(b);
                    w_end(b);
                    w_call(b, rt.fn_str_concat); w_local_set(b, 8);
                    w_local_get(b, 3); w_i32_const(b, 1); w_i32_add(b); w_local_set(b, 3);
                w_end(b);
            w_else(b);
                // Unescaped control characters < 0x20 are illegal in JSON strings!
                w_local_get(b, 4); w_i32_const(b, 32); w_i32_lt_u(b);
                w_if(b, WT_VOID);
                    w_i32_const(b, 4); w_push_static_str(b, wm, rt, m, "Unescaped control character in JSON string");
                    w_call(b, rt.fn_throw_err);
                w_end(b);
                w_local_get(b, 3); w_local_set(b, 5);
                w_block(b, WT_VOID);
                w_loop(b, WT_VOID);
                    w_local_get(b, 3); w_local_get(b, 2); w_i32_ge_u(b); w_br_if(b, 1);
                    w_local_get(b, 0); w_local_get(b, 3); w_i32_add(b); w_i32_load8_u(b, 8); w_local_tee(b, 4);
                    w_i32_const(b, 34); w_i32_eq(b); w_local_get(b, 4); w_i32_const(b, 92); w_i32_eq(b); w_i32_or(b);
                    w_local_get(b, 4); w_i32_const(b, 32); w_i32_lt_u(b); w_i32_or(b);
                    w_br_if(b, 1);
                    w_local_get(b, 3); w_i32_const(b, 1); w_i32_add(b); w_local_set(b, 3);
                    w_br(b, 0);
                w_end(b); w_end(b);
                w_local_get(b, 8);
                w_local_get(b, 0); w_i32_const(b, 8); w_i32_add(b); w_local_get(b, 5); w_i32_add(b);
                w_local_get(b, 3); w_local_get(b, 5); w_i32_sub(b);
                w_call(b, rt.fn_str_alloc);
                w_call(b, rt.fn_str_concat); w_local_set(b, 8);
            w_end(b);
            w_br(b, 0);
        w_end(b); w_end(b);
        w_local_get(b, 1); w_local_get(b, 3); w_i32_store(b, 0);
        w_local_get(b, 8); w_return(b);
    w_end(b);

    // Array [...]
    w_local_get(b, 4); w_i32_const(b, 91); w_i32_eq(b);
    w_if(b, WT_VOID);
        w_local_get(b, 3); w_i32_const(b, 1); w_i32_add(b); w_local_set(b, 3);
        w_i32_const(b, 4); w_call(b, rt.fn_new_arr); w_local_set(b, 8);
        // Skip ws
        json_skip_space(b);
        w_local_get(b, 3); w_local_get(b, 2); w_i32_lt_u(b);
        w_if(b, WT_VOID);
            w_local_get(b, 0); w_local_get(b, 3); w_i32_add(b); w_i32_load8_u(b, 8); w_i32_const(b, 93); w_i32_eq(b);
            w_if(b, WT_VOID);
                w_local_get(b, 1); w_local_get(b, 3); w_i32_const(b, 1); w_i32_add(b); w_i32_store(b, 0);
                w_local_get(b, 8); w_return(b);
            w_end(b);
        w_end(b);
        w_block(b, WT_VOID);
        w_loop(b, WT_VOID);
            w_local_get(b, 1); w_local_get(b, 3); w_i32_store(b, 0);
            w_local_get(b, 8); w_local_get(b, 0); w_local_get(b, 1); w_call(b, rt.fn_json_parse);
            w_call(b, rt.fn_arr_push); w_drop(b);
            json_save_child(b, rt, true);
            w_local_get(b, 1); w_i32_load(b, 0); w_local_set(b, 3);
            json_skip_space(b);
            w_local_get(b, 3); w_local_get(b, 2); w_i32_lt_u(b);
            w_if(b, WT_VOID);
                w_local_get(b, 0); w_local_get(b, 3); w_i32_add(b); w_i32_load8_u(b, 8); w_local_tee(b, 4);
                w_i32_const(b, 44); w_i32_eq(b);
                w_if(b, WT_VOID); w_local_get(b, 3); w_i32_const(b, 1); w_i32_add(b); w_local_set(b, 3); w_br(b, 2); w_end(b);
                w_local_get(b, 4); w_i32_const(b, 93); w_i32_eq(b);
                w_if(b, WT_VOID); w_local_get(b, 3); w_i32_const(b, 1); w_i32_add(b); w_local_set(b, 3); w_br(b, 3); w_end(b);
            w_end(b);
            w_i32_const(b, 4); w_push_static_str(b, wm, rt, m, "Expected ',' or ']' in JSON array");
            w_call(b, rt.fn_throw_err);
        w_end(b); w_end(b);
        w_local_get(b, 1); w_local_get(b, 3); w_i32_store(b, 0);
        w_local_get(b, 8); w_return(b);
    w_end(b);

    // Object {...}
    w_local_get(b, 4); w_i32_const(b, 123); w_i32_eq(b);
    w_if(b, WT_VOID);
        w_local_get(b, 3); w_i32_const(b, 1); w_i32_add(b); w_local_set(b, 3);
        w_global_get(b, rt.g_obj_proto); w_call(b, rt.fn_new_obj); w_local_set(b, 8);
        json_skip_space(b);
        w_local_get(b, 3); w_local_get(b, 2); w_i32_lt_u(b);
        w_if(b, WT_VOID);
            w_local_get(b, 0); w_local_get(b, 3); w_i32_add(b); w_i32_load8_u(b, 8); w_i32_const(b, 125); w_i32_eq(b);
            w_if(b, WT_VOID);
                w_local_get(b, 1); w_local_get(b, 3); w_i32_const(b, 1); w_i32_add(b); w_i32_store(b, 0);
                w_local_get(b, 8); w_return(b);
            w_end(b);
        w_end(b);
        w_block(b, WT_VOID);
        w_loop(b, WT_VOID);
            w_local_get(b, 1); w_local_get(b, 3); w_i32_store(b, 0);
            w_local_get(b, 0); w_local_get(b, 1); w_call(b, rt.fn_json_parse); w_local_set(b, 9);
            w_has_tag_local(b, 9, TAG_STR); w_i32_eqz(b);
            w_if(b, WT_VOID); json_syntax_error(b, wm, rt, m); w_end(b);
            w_local_get(b, 1); w_i32_load(b, 0); w_local_set(b, 3);
            json_skip_space(b);
            w_local_get(b, 3); w_local_get(b, 2); w_i32_ge_u(b);
            w_if(b, WT_VOID); w_i32_const(b, 4); w_push_static_str(b, wm, rt, m, "Expected ':' in JSON object"); w_call(b, rt.fn_throw_err); w_end(b);
            w_local_get(b, 0); w_local_get(b, 3); w_i32_add(b); w_i32_load8_u(b, 8); w_i32_const(b, 58); w_i32_ne(b);
            w_if(b, WT_VOID); w_i32_const(b, 4); w_push_static_str(b, wm, rt, m, "Expected ':' in JSON object"); w_call(b, rt.fn_throw_err); w_end(b);
            w_local_get(b, 1); w_local_get(b, 3); w_i32_const(b, 1); w_i32_add(b); w_i32_store(b, 0);
            w_local_get(b, 0); w_local_get(b, 1); w_call(b, rt.fn_json_parse); w_local_set(b, 10);
            json_save_child(b, rt, false);
            w_local_get(b, 8); w_i32_wrap_i64(b); w_local_get(b, 9); w_local_get(b, 10); w_i32_const(b, PDF_DEFAULT);
            w_call(b, rt.fn_prop_def_raw);
            w_local_get(b, 1); w_i32_load(b, 0); w_local_set(b, 3);
            json_skip_space(b);
            w_local_get(b, 3); w_local_get(b, 2); w_i32_lt_u(b);
            w_if(b, WT_VOID);
                w_local_get(b, 0); w_local_get(b, 3); w_i32_add(b); w_i32_load8_u(b, 8); w_local_tee(b, 4);
                w_i32_const(b, 44); w_i32_eq(b);
                w_if(b, WT_VOID); w_local_get(b, 3); w_i32_const(b, 1); w_i32_add(b); w_local_set(b, 3); w_br(b, 2); w_end(b);
                w_local_get(b, 4); w_i32_const(b, 125); w_i32_eq(b);
                w_if(b, WT_VOID); w_local_get(b, 3); w_i32_const(b, 1); w_i32_add(b); w_local_set(b, 3); w_br(b, 3); w_end(b);
            w_end(b);
            w_i32_const(b, 4); w_push_static_str(b, wm, rt, m, "Expected ',' or '}' in JSON object");
            w_call(b, rt.fn_throw_err);
        w_end(b); w_end(b);
        w_local_get(b, 1); w_local_get(b, 3); w_i32_store(b, 0);
        w_local_get(b, 8); w_return(b);
    w_end(b);

    json_keyword(b, wm, rt, m, "true", JS_TRUE);
    json_keyword(b, wm, rt, m, "false", JS_FALSE);
    json_keyword(b, wm, rt, m, "null", JS_NULL);

    w_local_get(b, 3); w_local_set(b, 5);
    json_peek(b); w_i32_const(b, 45); w_i32_eq(b);
    w_if(b, WT_VOID); json_advance(b); w_end(b);
    json_peek(b); w_i32_const(b, 48); w_i32_eq(b);
    w_if(b, WT_VOID); json_advance(b); w_else(b); json_digits(b, wm, rt, m); w_end(b);
    json_peek(b); w_i32_const(b, 46); w_i32_eq(b);
    w_if(b, WT_VOID); json_advance(b); json_digits(b, wm, rt, m); w_end(b);
    json_peek(b); w_i32_const(b, 32); w_i32_or(b); w_i32_const(b, 101); w_i32_eq(b);
    w_if(b, WT_VOID);
        json_advance(b); json_peek(b); w_local_tee(b, 4); w_i32_const(b, 43); w_i32_eq(b);
        w_local_get(b, 4); w_i32_const(b, 45); w_i32_eq(b); w_i32_or(b);
        w_if(b, WT_VOID); json_advance(b); w_end(b);
        json_digits(b, wm, rt, m);
    w_end(b);
    w_local_get(b, 1); w_local_get(b, 3); w_i32_store(b, 0);
    w_local_get(b, 0); w_i32_const(b, 8); w_i32_add(b); w_local_get(b, 5); w_i32_add(b);
    w_local_get(b, 3); w_local_get(b, 5); w_i32_sub(b);
    w_call(b, rt.fn_str_alloc);
    w_i32_wrap_i64(b); w_call(b, rt.fn_str_to_num); w_call(b, rt.fn_box_f64);
    wm_set_func_body(wm, rt.fn_json_parse_inner, 5, 3, 0, b[..]);
}

// ---------------------------------------------------------------------------
// RegExp (compiled Wasm matcher: literals, ., ^, $, \d\w\s, [...], [^...], *, +, ?, |, flags g/i)
// ---------------------------------------------------------------------------

// rt_regex_new(pat_val: i64, flags_val: i64) -> i64 (TAG_OBJ kind=OK_REGEXP)
fn emit_rt_regex_new(wm: WasmModule&, rt: RtPlan&, m: Model&) {
    var b: u8[>..] = [];
    // params: 0=pat, 1=flags; locals i32: 2=ptr, 3=fp, 4=flen, 5=i, 6=c, 7=fmask; local i64: 8=obj, 9=ps, 10=fs
    // Copy an existing pattern and its original flags without invoking
    // RegExp.prototype.toString, which would add literal delimiters.
    w_has_tag_local(b, 0, TAG_OBJ);
    w_if(b, WT_VOID);
        w_local_get(b, 0); w_i32_wrap_i64(b); w_local_tee(b, 2); w_i32_load(b, 0); w_i32_const(b, OK_REGEXP); w_i32_eq(b);
        w_if(b, WT_VOID);
            w_local_get(b, 1); w_i64_const(b, JS_UNDEF); w_i64_eq(b);
            w_if(b, WT_VOID);
                w_local_get(b, 2); w_i32_load(b, 36); w_i64_extend_i32_u(b); w_i64_const(b, TAG_STR); w_i64_or(b); w_local_set(b, 1);
            w_end(b);
            w_local_get(b, 2); w_i32_load(b, 24); w_i64_extend_i32_u(b); w_i64_const(b, TAG_STR); w_i64_or(b); w_local_set(b, 0);
        w_end(b);
    w_end(b);
    w_local_get(b, 0); w_i64_const(b, JS_UNDEF); w_i64_eq(b);
    w_if(b, WT_VOID); w_push_static_str(b, wm, rt, m, ""); w_local_set(b, 0); w_end(b);
    w_local_get(b, 0); w_call(b, rt.fn_to_str); w_local_set(b, 9);
    w_local_get(b, 1); w_i64_const(b, JS_UNDEF); w_i64_eq(b);
    w_if(b, WT_I64); w_push_static_str(b, wm, rt, m, "");
    w_else(b); w_local_get(b, 1); w_call(b, rt.fn_to_str);
    w_end(b);
    w_local_set(b, 10);
    w_local_get(b, 10); w_i32_wrap_i64(b); w_local_tee(b, 3); w_i32_load(b, 0); w_local_set(b, 4);
    w_i32_const(b, 0); w_local_set(b, 5);
    w_block(b, WT_VOID);
    w_loop(b, WT_VOID);
        w_local_get(b, 5); w_local_get(b, 4); w_i32_ge_u(b); w_br_if(b, 1);
        w_local_get(b, 3); w_local_get(b, 5); w_i32_add(b); w_i32_load8_u(b, 8); w_local_tee(b, 6);
        w_i32_const(b, 103); w_i32_eq(b); w_if(b, WT_VOID); w_local_get(b, 7); w_i32_const(b, 1); w_i32_or(b); w_local_set(b, 7); w_end(b);
        w_local_get(b, 6); w_i32_const(b, 105); w_i32_eq(b); w_if(b, WT_VOID); w_local_get(b, 7); w_i32_const(b, 2); w_i32_or(b); w_local_set(b, 7); w_end(b);
        w_local_get(b, 6); w_i32_const(b, 109); w_i32_eq(b); w_if(b, WT_VOID); w_local_get(b, 7); w_i32_const(b, 4); w_i32_or(b); w_local_set(b, 7); w_end(b);
        w_local_get(b, 6); w_i32_const(b, 115); w_i32_eq(b); w_if(b, WT_VOID); w_local_get(b, 7); w_i32_const(b, 8); w_i32_or(b); w_local_set(b, 7); w_end(b);
        w_local_get(b, 5); w_i32_const(b, 1); w_i32_add(b); w_local_set(b, 5);
        w_br(b, 0);
    w_end(b); w_end(b);
    w_global_get(b, rt.g_regex_proto); w_call(b, rt.fn_new_obj); w_local_tee(b, 8);
    w_i32_wrap_i64(b); w_local_set(b, 2);
    w_local_get(b, 2); w_i32_const(b, OK_REGEXP); w_i32_store(b, 0);
    w_local_get(b, 2); w_local_get(b, 9); w_i32_wrap_i64(b); w_i32_store(b, 24);
    w_local_get(b, 2); w_local_get(b, 7); w_i32_store(b, 28);
    w_local_get(b, 2); w_i32_const(b, 0); w_i32_store(b, 32);
    w_local_get(b, 2); w_local_get(b, 10); w_i32_wrap_i64(b); w_i32_store(b, 36);
    w_local_get(b, 2); w_push_static_str(b, wm, rt, m, "source");
    w_local_get(b, 9); w_i32_wrap_i64(b); w_i32_load(b, 0);
    w_if(b, WT_I64); w_local_get(b, 9); w_else(b); w_push_static_str(b, wm, rt, m, "(?:)"); w_end(b);
    w_i32_const(b, PDF_CONFIG); w_call(b, rt.fn_prop_def_raw);
    w_local_get(b, 2); w_push_static_str(b, wm, rt, m, "flags"); w_local_get(b, 10); w_i32_const(b, PDF_CONFIG); w_call(b, rt.fn_prop_def_raw);
    w_local_get(b, 8);
    wm_set_func_body(wm, rt.fn_regex_new, 6, 3, 0, b[..]);
}

// rt_regex_exec(re_val: i64, str_val: i64) -> i64 (match array with .index or JS_NULL)
fn emit_rt_regex_exec(wm: WasmModule&, rt: RtPlan&, m: Model&) {
    var b: u8[>..] = [];
    // params: 0=re_val, 1=str_val
    // locals i32: 2=rp, 3=pat, 4=plen, 5=sp, 6=slen, 7=fmask, 8=start, 9=pi, 10=si, 11=pc, 12=sc, 13=ok, 14=q, 15=neg, 16=ci, 17=matched, 18=c_lo, 19=c_hi, 20=atom_end
    // locals i64: 21=sval, 22=arr
    w_local_get(b, 0); w_i32_wrap_i64(b); w_local_set(b, 2);
    w_local_get(b, 2); w_i32_load(b, 24); w_local_tee(b, 3); w_i32_load(b, 0); w_local_set(b, 4);
    w_local_get(b, 2); w_i32_load(b, 28); w_local_set(b, 7);
    w_local_get(b, 1); w_call(b, rt.fn_to_str); w_local_tee(b, 21);
    w_i32_wrap_i64(b); w_local_tee(b, 5); w_i32_load(b, 0); w_local_set(b, 6);

    // Starting position: lastIndex if global flag set, else 0.
    w_local_get(b, 7); w_i32_const(b, 1); w_i32_and(b);
    w_if(b, WT_I32); w_local_get(b, 2); w_i32_load(b, 32); w_else(b); w_i32_const(b, 0); w_end(b);
    w_local_set(b, 8);

    // Try matching at each start position 0..slen!
    w_block(b, WT_VOID);
    w_loop(b, WT_VOID);
        w_local_get(b, 8); w_local_get(b, 6); w_i32_gt_s(b); w_br_if(b, 1);
        w_i32_const(b, 0); w_local_set(b, 9);
        w_local_get(b, 8); w_local_set(b, 10);
        w_i32_const(b, 1); w_local_set(b, 13); // ok = 1
        // Match loop over pattern bytes.
        w_block(b, WT_VOID);
        w_loop(b, WT_VOID);
            w_local_get(b, 9); w_local_get(b, 4); w_i32_ge_u(b); w_br_if(b, 1);
            w_local_get(b, 3); w_local_get(b, 9); w_i32_add(b); w_i32_load8_u(b, 8); w_local_set(b, 11);
            // '^' start anchor
            w_local_get(b, 11); w_i32_const(b, 94); w_i32_eq(b);
            w_if(b, WT_VOID);
                w_local_get(b, 10); w_i32_const(b, 0); w_i32_ne(b);
                w_if(b, WT_VOID); w_i32_const(b, 0); w_local_set(b, 13); w_br(b, 3); w_end(b);
                w_local_get(b, 9); w_i32_const(b, 1); w_i32_add(b); w_local_set(b, 9);
                w_br(b, 1);
            w_end(b);
            // '$' end anchor
            w_local_get(b, 11); w_i32_const(b, 36); w_i32_eq(b);
            w_if(b, WT_VOID);
                w_local_get(b, 10); w_local_get(b, 6); w_i32_ne(b);
                w_if(b, WT_VOID); w_i32_const(b, 0); w_local_set(b, 13); w_br(b, 3); w_end(b);
                w_local_get(b, 9); w_i32_const(b, 1); w_i32_add(b); w_local_set(b, 9);
                w_br(b, 1);
            w_end(b);
            // Determine atom end (handle '\x' and '[...]') & optional quantifier (*, +, ?).
            w_local_get(b, 9); w_i32_const(b, 1); w_i32_add(b); w_local_set(b, 20);
            w_local_get(b, 11); w_i32_const(b, 92); w_i32_eq(b);
            w_if(b, WT_VOID); w_local_get(b, 9); w_i32_const(b, 2); w_i32_add(b); w_local_set(b, 20); w_end(b);
            w_local_get(b, 11); w_i32_const(b, 91); w_i32_eq(b);
            w_if(b, WT_VOID);
                w_local_get(b, 9); w_i32_const(b, 1); w_i32_add(b); w_local_set(b, 20);
                w_block(b, WT_VOID); w_loop(b, WT_VOID);
                    w_local_get(b, 20); w_local_get(b, 4); w_i32_ge_u(b); w_br_if(b, 1);
                    w_local_get(b, 3); w_local_get(b, 20); w_i32_add(b); w_i32_load8_u(b, 8); w_i32_const(b, 93); w_i32_eq(b);
                    w_if(b, WT_VOID); w_local_get(b, 20); w_i32_const(b, 1); w_i32_add(b); w_local_set(b, 20); w_br(b, 2); w_end(b);
                    w_local_get(b, 20); w_i32_const(b, 1); w_i32_add(b); w_local_set(b, 20); w_br(b, 0);
                w_end(b); w_end(b);
            w_end(b);
            w_i32_const(b, 0); w_local_set(b, 14); // quantifier: 0=once, 1=*, 2=+, 3=?
            w_local_get(b, 20); w_local_get(b, 4); w_i32_lt_u(b);
            w_if(b, WT_VOID);
                w_local_get(b, 3); w_local_get(b, 20); w_i32_add(b); w_i32_load8_u(b, 8); w_local_tee(b, 12);
                w_i32_const(b, 42); w_i32_eq(b); w_if(b, WT_VOID); w_i32_const(b, 1); w_local_set(b, 14); w_end(b);
                w_local_get(b, 12); w_i32_const(b, 43); w_i32_eq(b); w_if(b, WT_VOID); w_i32_const(b, 2); w_local_set(b, 14); w_end(b);
                w_local_get(b, 12); w_i32_const(b, 63); w_i32_eq(b); w_if(b, WT_VOID); w_i32_const(b, 3); w_local_set(b, 14); w_end(b);
            w_end(b);

            // Greedy repeat match loop for current atom at [9..20).
            w_i32_const(b, 0); w_local_set(b, 17); // match_count = 0
            w_block(b, WT_VOID);
            w_loop(b, WT_VOID);
                w_local_get(b, 10); w_local_get(b, 6); w_i32_ge_u(b); w_br_if(b, 1);
                w_local_get(b, 5); w_local_get(b, 10); w_i32_add(b); w_i32_load8_u(b, 8); w_local_set(b, 12);
                // Check if byte `sc` (local 12) matches atom at `pi` (local 9). Result -> local 15.
                w_i32_const(b, 0); w_local_set(b, 15);
                w_local_get(b, 11); w_i32_const(b, 46); w_i32_eq(b); // '.'
                w_if(b, WT_VOID);
                    w_local_get(b, 12); w_i32_const(b, 10); w_i32_ne(b); w_local_set(b, 15);
                w_else(b);
                    w_local_get(b, 11); w_i32_const(b, 92); w_i32_eq(b); // '\d', '\w', '\s', or escaped char
                    w_if(b, WT_VOID);
                        w_local_get(b, 3); w_local_get(b, 9); w_i32_add(b); w_i32_load8_u(b, 9); w_local_tee(b, 16);
                        w_i32_const(b, 100); w_i32_eq(b); // \d
                        w_if(b, WT_VOID);
                            w_local_get(b, 12); w_i32_const(b, 48); w_i32_ge_u(b);
                            w_local_get(b, 12); w_i32_const(b, 57); w_i32_le_u(b); w_i32_and(b); w_local_set(b, 15);
                        w_else(b);
                            w_local_get(b, 16); w_i32_const(b, 119); w_i32_eq(b); // \w
                            w_if(b, WT_VOID);
                                w_local_get(b, 12); w_i32_const(b, 48); w_i32_ge_u(b); w_local_get(b, 12); w_i32_const(b, 57); w_i32_le_u(b); w_i32_and(b);
                                w_local_get(b, 12); w_i32_const(b, 65); w_i32_ge_u(b); w_local_get(b, 12); w_i32_const(b, 90); w_i32_le_u(b); w_i32_and(b); w_i32_or(b);
                                w_local_get(b, 12); w_i32_const(b, 97); w_i32_ge_u(b); w_local_get(b, 12); w_i32_const(b, 122); w_i32_le_u(b); w_i32_and(b); w_i32_or(b);
                                w_local_get(b, 12); w_i32_const(b, 95); w_i32_eq(b); w_i32_or(b); w_local_set(b, 15);
                            w_else(b);
                                w_local_get(b, 16); w_i32_const(b, 115); w_i32_eq(b); // \s
                                w_if(b, WT_VOID);
                                    w_local_get(b, 12); w_i32_const(b, 32); w_i32_le_u(b); w_local_set(b, 15);
                                w_else(b);
                                    w_local_get(b, 12); w_local_get(b, 16); w_i32_eq(b); w_local_set(b, 15);
                                w_end(b);
                            w_end(b);
                        w_end(b);
                    w_else(b);
                        w_local_get(b, 11); w_i32_const(b, 91); w_i32_eq(b); // [...]
                        w_if(b, WT_VOID);
                            w_local_get(b, 9); w_i32_const(b, 1); w_i32_add(b); w_local_set(b, 16);
                            w_i32_const(b, 0); w_local_set(b, 19); // negated flag
                            w_local_get(b, 3); w_local_get(b, 16); w_i32_add(b); w_i32_load8_u(b, 8); w_i32_const(b, 94); w_i32_eq(b);
                            w_if(b, WT_VOID); w_i32_const(b, 1); w_local_set(b, 19); w_local_get(b, 16); w_i32_const(b, 1); w_i32_add(b); w_local_set(b, 16); w_end(b);
                            w_block(b, WT_VOID); w_loop(b, WT_VOID);
                                w_local_get(b, 16); w_local_get(b, 20); w_i32_const(b, 1); w_i32_sub(b); w_i32_ge_u(b); w_br_if(b, 1);
                                w_local_get(b, 3); w_local_get(b, 16); w_i32_add(b); w_i32_load8_u(b, 8); w_local_set(b, 18);
                                w_local_get(b, 16); w_i32_const(b, 2); w_i32_add(b); w_local_get(b, 20); w_i32_const(b, 1); w_i32_sub(b); w_i32_lt_u(b);
                                w_if(b, WT_VOID);
                                    w_local_get(b, 3); w_local_get(b, 16); w_i32_add(b); w_i32_load8_u(b, 9); w_i32_const(b, 45); w_i32_eq(b);
                                    w_if(b, WT_VOID);
                                        w_local_get(b, 12); w_local_get(b, 18); w_i32_ge_u(b);
                                        w_local_get(b, 12); w_local_get(b, 3); w_local_get(b, 16); w_i32_add(b); w_i32_load8_u(b, 10); w_i32_le_u(b);
                                        w_i32_and(b);
                                        w_if(b, WT_VOID); w_i32_const(b, 1); w_local_set(b, 15); w_end(b);
                                        w_local_get(b, 16); w_i32_const(b, 3); w_i32_add(b); w_local_set(b, 16);
                                        w_br(b, 2);
                                    w_end(b);
                                w_end(b);
                                w_local_get(b, 12); w_local_get(b, 18); w_i32_eq(b);
                                w_if(b, WT_VOID); w_i32_const(b, 1); w_local_set(b, 15); w_end(b);
                                w_local_get(b, 16); w_i32_const(b, 1); w_i32_add(b); w_local_set(b, 16);
                                w_br(b, 0);
                            w_end(b); w_end(b);
                            w_local_get(b, 19);
                            w_if(b, WT_VOID); w_local_get(b, 15); w_i32_eqz(b); w_local_set(b, 15); w_end(b);
                        w_else(b);
                            // Literal byte match (case-insensitive if flag `i` = bit 1).
                            w_local_get(b, 12); w_local_get(b, 11); w_i32_eq(b); w_local_set(b, 15);
                            w_local_get(b, 15); w_i32_eqz(b); w_local_get(b, 7); w_i32_const(b, 2); w_i32_and(b); w_i32_const(b, 0); w_i32_ne(b); w_i32_and(b);
                            w_if(b, WT_VOID);
                                w_local_get(b, 12); w_i32_const(b, 32); w_i32_or(b);
                                w_local_get(b, 11); w_i32_const(b, 32); w_i32_or(b); w_i32_eq(b);
                                w_local_get(b, 11); w_i32_const(b, 32); w_i32_or(b); w_i32_const(b, 97); w_i32_ge_u(b); w_i32_and(b);
                                w_local_get(b, 11); w_i32_const(b, 32); w_i32_or(b); w_i32_const(b, 122); w_i32_le_u(b); w_i32_and(b);
                                w_local_set(b, 15);
                            w_end(b);
                        w_end(b);
                    w_end(b);
                w_end(b);

                w_local_get(b, 15); w_i32_eqz(b); w_br_if(b, 1);
                w_local_get(b, 10); w_i32_const(b, 1); w_i32_add(b); w_local_set(b, 10);
                w_local_get(b, 17); w_i32_const(b, 1); w_i32_add(b); w_local_set(b, 17);
                // If quantifier is 0 (once) or 3 (?), stop after 1 match!
                w_local_get(b, 14); w_i32_eqz(b); w_local_get(b, 14); w_i32_const(b, 3); w_i32_eq(b); w_i32_or(b);
                w_br_if(b, 1);
                w_br(b, 0);
            w_end(b); w_end(b);

            // Verify minimum matches required: 1 for once (0) and + (2), 0 for * (1) and ? (3).
            w_local_get(b, 17); w_i32_eqz(b);
            w_local_get(b, 14); w_i32_eqz(b); w_local_get(b, 14); w_i32_const(b, 2); w_i32_eq(b); w_i32_or(b);
            w_i32_and(b);
            w_if(b, WT_VOID); w_i32_const(b, 0); w_local_set(b, 13); w_br(b, 2); w_end(b);

            w_local_get(b, 20); w_local_get(b, 14); w_i32_const(b, 0); w_i32_ne(b); w_i32_add(b); w_local_set(b, 9);
            w_br(b, 0);
        w_end(b); w_end(b);

        w_local_get(b, 13);
        w_if(b, WT_VOID);
            // Match succeeded! Update lastIndex if global, return [matched_str] with .index and .input!
            w_local_get(b, 7); w_i32_const(b, 1); w_i32_and(b);
            w_if(b, WT_VOID); w_local_get(b, 2); w_local_get(b, 10); w_i32_store(b, 32); w_end(b);
            w_i32_const(b, 2); w_call(b, rt.fn_new_arr); w_local_tee(b, 22);
            w_local_get(b, 5); w_local_get(b, 8); w_local_get(b, 10); w_call(b, rt.fn_str_slice);
            w_call(b, rt.fn_arr_push); w_drop(b);
            w_local_get(b, 22); w_i32_wrap_i64(b); w_push_static_str(b, wm, rt, m, "index");
            w_local_get(b, 8); w_f64_convert_i32_u(b); w_call(b, rt.fn_box_f64);
            w_i32_const(b, PDF_DEFAULT); w_call(b, rt.fn_prop_def_raw);
            w_local_get(b, 22); w_i32_wrap_i64(b); w_push_static_str(b, wm, rt, m, "input");
            w_local_get(b, 21); w_i32_const(b, PDF_DEFAULT); w_call(b, rt.fn_prop_def_raw);
            w_local_get(b, 22); w_return(b);
        w_end(b);

        w_local_get(b, 8); w_i32_const(b, 1); w_i32_add(b); w_local_set(b, 8);
        w_br(b, 0);
    w_end(b); w_end(b);
    w_local_get(b, 2); w_i32_const(b, 0); w_i32_store(b, 32);
    w_i64_const(b, JS_NULL);
    wm_set_func_body(wm, rt.fn_regex_exec, 19, 2, 0, b[..]);
}

// ---------------------------------------------------------------------------
// Promise & Microtask Queue
// ---------------------------------------------------------------------------

fn w_schedule_reactions(b: u8[>..]&, rt: const RtPlan&, ptr: i64, handlers: i64, count: i64, idx: i64) {
    // Move all pending reactions onto the FIFO exactly once.
    w_local_get(b, ptr); w_i32_load(b, 28); w_local_tee(b, handlers); w_i32_load(b, 24); w_local_set(b, count);
    w_i32_const(b, 0); w_local_set(b, idx);
    w_block(b, WT_VOID);
    w_loop(b, WT_VOID);
        w_local_get(b, idx); w_local_get(b, count); w_i32_ge_u(b); w_br_if(b, 1);
        w_global_get(b, rt.g_microtasks); w_i64_extend_i32_u(b); w_i64_const(b, TAG_ARR); w_i64_or(b);
        w_local_get(b, handlers); w_i32_load(b, 32); w_local_get(b, idx); w_i32_const(b, 3); w_i32_shl(b); w_i32_add(b); w_i64_load(b, 0);
        w_call(b, rt.fn_arr_push); w_drop(b);
        w_local_get(b, idx); w_i32_const(b, 1); w_i32_add(b); w_local_set(b, idx);
        w_br(b, 0);
    w_end(b); w_end(b);
    w_local_get(b, handlers); w_i32_const(b, 0); w_i32_store(b, 24);
}

fn emit_rt_promises(wm: WasmModule&, rt: RtPlan&, m: Model&) {
    // rt_promise_new() -> i64 (TAG_OBJ kind=OK_PROMISE, state=0 pending)
    {
        var b: u8[>..] = [];
        // local i32: 0=ptr; local i64: 1=obj, 2=arr
        w_global_get(b, rt.g_promise_proto); w_call(b, rt.fn_new_obj); w_local_tee(b, 1);
        w_i32_wrap_i64(b); w_local_set(b, 0);
        w_local_get(b, 0); w_i32_const(b, OK_PROMISE); w_i32_store(b, 0);
        w_local_get(b, 0); w_i32_const(b, 0); w_i32_store(b, 24);
        w_i32_const(b, 2); w_call(b, rt.fn_new_arr); w_local_set(b, 2);
        w_local_get(b, 0); w_local_get(b, 2); w_i32_wrap_i64(b); w_i32_store(b, 28);
        w_local_get(b, 0); w_i64_const(b, JS_UNDEF); w_i64_store(b, 32);
        w_local_get(b, 1);
        wm_set_func_body(wm, rt.fn_promise_new, 1, 2, 0, b[..]);
    }
    // Resolve a fresh promise with a value. Reading then is synchronous,
    // invoking it runs in a later PromiseResolveThenableJob.
    {
        var b: u8[>..] = [];
        // 0=promise, 1=value, 2=ptr, 3..5=scratch, 6=sp, 7=then
        w_local_get(b, 0); w_i32_wrap_i64(b); w_local_set(b, 2);
        w_global_get(b, rt.g_arg_sp); w_local_set(b, 6);
        w_block(b, WT_VOID); w_block(b, WT_I64); w_try_table_catch(b, WT_VOID, rt.tag_js_exn, 0);
            w_local_get(b, 0); w_local_get(b, 1); w_i64_eq(b);
            w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Promise cannot resolve to itself"); w_end(b);
            w_is_objlike_local(b, 1);
            w_if(b, WT_VOID);
                w_local_get(b, 1); w_push_static_str(b, wm, rt, m, "then"); w_call(b, rt.fn_prop_get); w_local_set(b, 7);
                w_has_tag_local(b, 7, TAG_FN);
                w_if(b, WT_VOID);
                    w_global_get(b, rt.g_microtasks); w_i64_extend_i32_u(b); w_i64_const(b, TAG_ARR); w_i64_or(b);
                    w_i32_const(b, 3); w_call(b, rt.fn_new_arr);
                    w_local_get(b, 0); w_call(b, rt.fn_arr_push);
                    w_local_get(b, 1); w_call(b, rt.fn_arr_push);
                    w_local_get(b, 7); w_call(b, rt.fn_arr_push);
                    w_call(b, rt.fn_arr_push); w_drop(b);
                    w_local_get(b, 0); w_return(b);
                w_end(b);
            w_end(b);
            w_local_get(b, 2); w_i32_const(b, 1); w_i32_store(b, 24);
            w_local_get(b, 2); w_local_get(b, 1); w_i64_store(b, 32);
        w_end(b); w_br(b, 1); w_end(b);
            w_local_set(b, 7); w_local_get(b, 6); w_global_set(b, rt.g_arg_sp);
            w_local_get(b, 2); w_i32_const(b, 2); w_i32_store(b, 24);
            w_local_get(b, 2); w_local_get(b, 7); w_i64_store(b, 32);
        w_end(b);
        w_schedule_reactions(b, rt, 2, 3, 4, 5);
        w_local_get(b, 0);
        wm_set_func_body(wm, rt.fn_promise_fulfill, 5, 1, 0, b[..]);
    }
    // rt_promise_resolve_val(val: i64) -> i64 (settled fulfilled promise, or pass-through if already Promise)
    {
        var b: u8[>..] = [];
        // param 0: val; local i32: 1=ptr; local i64: 2=p
        w_is_objlike_local(b, 0);
        w_if(b, WT_VOID);
            w_local_get(b, 0); w_i32_wrap_i64(b); w_i32_load(b, 0); w_i32_const(b, OK_PROMISE); w_i32_eq(b);
            w_if(b, WT_VOID);
                w_local_get(b, 0); w_push_static_str_atom(b, wm, rt, m, ATOM_CONSTRUCTOR); w_call(b, rt.fn_prop_get);
                w_global_get(b, rt.g_promise_ctor); w_i64_extend_i32_u(b); w_i64_const(b, TAG_FN); w_i64_or(b); w_i64_eq(b);
                w_if(b, WT_VOID); w_local_get(b, 0); w_return(b); w_end(b);
            w_end(b);
        w_end(b);
        w_call(b, rt.fn_promise_new); w_local_get(b, 0); w_call(b, rt.fn_promise_fulfill);
        wm_set_func_body(wm, rt.fn_promise_resolve_val, 0, 0, 0, b[..]);
    }
    // rt_promise_reject_val(err: i64) -> i64 (settled rejected promise)
    {
        var b: u8[>..] = [];
        // param 0: err; local i32: 1=ptr; local i64: 2=p
        w_call(b, rt.fn_promise_new); w_local_tee(b, 2);
        w_i32_wrap_i64(b); w_local_set(b, 1);
        w_local_get(b, 1); w_i32_const(b, 2); w_i32_store(b, 24);
        w_local_get(b, 1); w_local_get(b, 0); w_i64_store(b, 32);
        w_local_get(b, 2);
        wm_set_func_body(wm, rt.fn_promise_reject_val, 1, 1, 0, b[..]);
    }
    // rt_promise_then(prom: i64, on_ful: i64, on_rej: i64) -> i64 (chained Promise)
    {
        var b: u8[>..] = [];
        // params: 0=prom, 1=on_ful, 2=on_rej
        // locals i32: 3=pp, 4=st, 5=sp, 6=harr_ptr
        // locals i64: 7=next_p, 8=val, 9=cb, 10=res, 11=rec
        w_call(b, rt.fn_promise_new); w_local_set(b, 7);
        w_local_get(b, 0); w_i32_wrap_i64(b); w_local_tee(b, 3); w_i32_load(b, 24); w_local_set(b, 4);
        w_local_get(b, 4); w_i32_const(b, 0); w_i32_ne(b);
        w_if(b, WT_VOID);
            // Already settled: enqueue microtask record [prom, on_ful, on_rej, next_p] onto g_microtasks!
            w_i32_const(b, 4); w_call(b, rt.fn_new_arr); w_local_tee(b, 11);
            w_local_get(b, 0); w_call(b, rt.fn_arr_push);
            w_local_get(b, 1); w_call(b, rt.fn_arr_push);
            w_local_get(b, 2); w_call(b, rt.fn_arr_push);
            w_local_get(b, 7); w_call(b, rt.fn_arr_push); w_drop(b);
            w_global_get(b, rt.g_microtasks); w_i64_extend_i32_u(b); w_i64_const(b, TAG_ARR); w_i64_or(b);
            w_local_get(b, 11); w_call(b, rt.fn_arr_push); w_drop(b);
        w_else(b);
            // Pending: push handler record onto prom's handlers array.
            w_i32_const(b, 4); w_call(b, rt.fn_new_arr); w_local_tee(b, 11);
            w_local_get(b, 0); w_call(b, rt.fn_arr_push);
            w_local_get(b, 1); w_call(b, rt.fn_arr_push);
            w_local_get(b, 2); w_call(b, rt.fn_arr_push);
            w_local_get(b, 7); w_call(b, rt.fn_arr_push); w_drop(b);
            w_local_get(b, 3); w_i32_load(b, 28); w_i64_extend_i32_u(b); w_i64_const(b, TAG_ARR); w_i64_or(b);
            w_local_get(b, 11); w_call(b, rt.fn_arr_push); w_drop(b);
        w_end(b);
        w_local_get(b, 7);
        wm_set_func_body(wm, rt.fn_promise_then, 4, 5, 0, b[..]);
    }
    // rt_promise_drain() -> void: drains all queued promise microtasks until empty!
    {
        var b: u8[>..] = [];
        // locals i32: 0=qptr, 1=idx, 2=rptr, 3=pp, 4=st, 5=np, 6=sp, 7=hp, 8=hlen, 9=hi
        // locals i64: 10=rec, 11=prom, 12=on_f, 13=on_r, 14=next_p, 15=val, 16=cb, 17=res, 18=caught
        w_global_get(b, rt.g_microtasks); w_local_tee(b, 0); w_i32_eqz(b);
        w_if(b, WT_VOID); w_return(b); w_end(b);
        w_block(b, WT_VOID);
        w_loop(b, WT_VOID);
            // Read persistent queue head from qptr + 20 so re-entrant drains (e.g. await inside .then) never re-run tasks!
            w_local_get(b, 0); w_i32_load(b, 20); w_local_tee(b, 1);
            w_local_get(b, 0); w_i32_load(b, 24); w_i32_ge_u(b); w_br_if(b, 1);
            w_local_get(b, 0); w_local_get(b, 1); w_i32_const(b, 1); w_i32_add(b); w_i32_store(b, 20);
            w_local_get(b, 0); w_i32_load(b, 32); w_local_get(b, 1); w_i32_const(b, 3); w_i32_shl(b); w_i32_add(b);
            w_i64_load(b, 0); w_local_tee(b, 10); w_i32_wrap_i64(b); w_local_set(b, 2);

            w_local_get(b, 2); w_i32_load(b, 32); w_i64_load(b, 0); w_local_set(b, 11);
            w_local_get(b, 2); w_i32_load(b, 32); w_i64_load(b, 8); w_local_set(b, 12);
            // Internal await reaction [promise, async generator].
            w_local_get(b, 2); w_i32_load(b, 24); w_i32_const(b, 2); w_i32_eq(b);
            w_if(b, WT_VOID);
                w_global_get(b, rt.g_arg_sp); w_local_tee(b, 6); w_local_get(b, 11); w_i64_store(b, 0);
                w_local_get(b, 6); w_i32_const(b, 8); w_i32_add(b); w_global_set(b, rt.g_arg_sp);
                w_i32_const(b, BI_ASYNC_GEN_RESUME); w_local_get(b, 12); w_local_get(b, 6); w_i32_const(b, 1); w_i64_const(b, JS_UNDEF);
                w_call(b, rt.fn_call_builtin); w_drop(b);
                w_local_get(b, 6); w_global_set(b, rt.g_arg_sp); w_br(b, 1);
            w_end(b);
            w_local_get(b, 2); w_i32_load(b, 32); w_i64_load(b, 16); w_local_set(b, 13);
            // Thenable job [target, receiver, then]. The record holds
            // both arguments needed to create fresh resolving functions.
            w_local_get(b, 2); w_i32_load(b, 24); w_i32_const(b, 3); w_i32_eq(b);
            w_if(b, WT_VOID);
                w_i32_const(b, BI_PROMISE_THENABLE); w_local_get(b, 11);
                w_local_get(b, 2); w_i32_load(b, 32); w_i32_const(b, 8); w_i32_add(b);
                w_i32_const(b, 2); w_i64_const(b, JS_UNDEF); w_call(b, rt.fn_call_builtin); w_drop(b); w_br(b, 1);
            w_end(b);
            w_local_get(b, 2); w_i32_load(b, 32); w_i64_load(b, 24); w_local_set(b, 14);
            w_local_get(b, 11); w_i32_wrap_i64(b); w_local_tee(b, 3); w_i32_load(b, 24); w_local_set(b, 4);
            w_local_get(b, 3); w_i64_load(b, 32); w_local_set(b, 15);
            w_local_get(b, 14); w_i32_wrap_i64(b); w_local_set(b, 5);

            w_local_get(b, 4); w_i32_const(b, 1); w_i32_eq(b);
            w_if(b, WT_I64); w_local_get(b, 12); w_else(b); w_local_get(b, 13); w_end(b);
            w_local_set(b, 16);

            w_has_tag_local(b, 16, TAG_FN);
            w_if(b, WT_VOID);
                // Invoke callback inside try_table to settle next_p!
                w_block(b, WT_VOID);
                w_block(b, WT_I64);
                w_try_table_catch(b, WT_VOID, rt.tag_js_exn, 0);
                    w_global_get(b, rt.g_arg_sp); w_local_tee(b, 6);
                    w_local_get(b, 15); w_i64_store(b, 0);
                    w_local_get(b, 6); w_i32_const(b, 8); w_i32_add(b); w_global_set(b, rt.g_arg_sp);
                    w_local_get(b, 16); w_i64_const(b, JS_UNDEF); w_local_get(b, 6); w_i32_const(b, 1); w_i64_const(b, JS_UNDEF);
                    w_call(b, rt.fn_call); w_local_set(b, 17);
                    w_local_get(b, 6); w_global_set(b, rt.g_arg_sp);
                    w_local_get(b, 14); w_local_get(b, 17); w_call(b, rt.fn_promise_fulfill); w_drop(b);
                    w_br(b, 4); // next task (fulfillment scheduled any reactions)
                w_end(b); // end try_table
                w_br(b, 1);
                w_end(b); // end catch block (caught on stack)
                w_local_set(b, 18); w_local_get(b, 6); w_global_set(b, rt.g_arg_sp);
                w_local_get(b, 5); w_i32_const(b, 2); w_i32_store(b, 24);
                w_local_get(b, 5); w_local_get(b, 18); w_i64_store(b, 32);
                w_end(b); // end outer block
            w_else(b);
                // Pass through settlement to next_p!
                w_local_get(b, 5); w_local_get(b, 4); w_i32_store(b, 24);
                w_local_get(b, 5); w_local_get(b, 15); w_i64_store(b, 32);
            w_end(b);

            w_schedule_reactions(b, rt, 5, 7, 8, 9);
            w_br(b, 0);
        w_end(b); w_end(b);
        w_local_get(b, 0); w_i32_const(b, 0); w_i32_store(b, 20);
        w_local_get(b, 0); w_i32_const(b, 0); w_i32_store(b, 24);
        wm_set_func_body(wm, rt.fn_promise_drain, 10, 9, 0, b[..]);
    }
    // rt_await(v: i64) -> i64: drains microtasks; if Promise, returns fulfilled value or throws rejection!
    {
        var b: u8[>..] = [];
        // param 0: v; local i32: 1=ptr, 2=st
        w_call(b, rt.fn_promise_drain);
        w_is_objlike_local(b, 0);
        w_if(b, WT_VOID);
            w_local_get(b, 0); w_i32_wrap_i64(b); w_local_tee(b, 1); w_i32_load(b, 0); w_i32_const(b, OK_PROMISE); w_i32_eq(b);
            w_if(b, WT_VOID);
                w_local_get(b, 1); w_i32_load(b, 24); w_local_set(b, 2);
                w_local_get(b, 2); w_i32_const(b, 2); w_i32_eq(b);
                w_if(b, WT_VOID); w_local_get(b, 1); w_i64_load(b, 32); w_throw(b, rt.tag_js_exn); w_end(b);
                w_local_get(b, 1); w_i64_load(b, 32); w_return(b);
            w_end(b);
        w_end(b);
        w_local_get(b, 0);
        wm_set_func_body(wm, rt.fn_await, 2, 0, 0, b[..]);
    }
}
