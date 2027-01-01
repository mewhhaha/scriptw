// The scriptw:utf8 module operates directly on the realm's strings and
// byte views. No user callbacks, host ABI or temporary UTF-16 arrays.
import std;
import model;
import wasm_enc;
import rt_layout;
import rt_core;
import rt_obj;
import rt_bigint;
import rt_foreign;
import rt_buffer;

// Skip complete ASCII words even in mixed text. Keep the final partial
// word and all multi-byte sequences on the scalar path.
fn utf8_skip_ascii(b: u8[>..]&) {
    w_local_get(b, 8); w_local_get(b, 2); w_i32_sub(b); w_i32_const(b, 8); w_i32_ge_u(b);
    w_if(b, WT_VOID);
        w_local_get(b, 2); w_i64_load(b, 0); w_i64_const(b, -9187201950435737472); w_i64_and(b);
        w_i64_eqz(b); w_if(b, WT_VOID); big_step(b, 2, 8); w_br(b, 2); w_end(b);
    w_end(b);
}

// The realm stores WTF-8. Copy unchanged spans and only transcode the
// three-byte surrogate encodings. Each replacement takes three bytes,
// and a pair of adjacent halves shrinks to four bytes.
fn emit_utf8_encode(wm: WasmModule&, rt: const RtPlan&) -> i64 {
    let func = wm_reserve_func(wm, rt.ty_i32_i32_i32);
    var b: u8[>..] = [];
    // 0 string, 1 output, 2 cursor, 3 code point, 4 span,
    // 7 write cursor, 8 end, 9 span length. Return the written length.
    w_local_get(b, 1); w_local_set(b, 7);
    w_local_get(b, 0); w_i32_const(b, 8); w_i32_add(b); w_local_tee(b, 2); w_local_set(b, 4);
    w_local_get(b, 2); w_local_get(b, 0); w_i32_load(b, 0); w_i32_add(b); w_local_set(b, 8);
    w_block(b, WT_VOID); w_loop(b, WT_VOID);
        w_local_get(b, 8); w_local_get(b, 2); w_i32_sub(b); w_i32_const(b, 3); w_i32_lt_u(b); w_br_if(b, 1);
        utf8_skip_ascii(b);
        w_local_get(b, 2); w_i32_load16_u(b, 0); w_i32_const(b, 0xe0ff); w_i32_and(b); w_i32_const(b, 0xa0ed); w_i32_ne(b);
        w_if(b, WT_VOID); big_step(b, 2, 1); w_br(b, 1); w_end(b);
        utf8_span(b);
        w_i32_const(b, 0xfffd); w_local_set(b, 3);
        w_local_get(b, 8); w_local_get(b, 2); w_i32_sub(b); w_i32_const(b, 6); w_i32_ge_u(b);
        w_if(b, WT_VOID);
            w_local_get(b, 2); w_i32_load8_u(b, 1); w_i32_const(b, 0xb0); w_i32_lt_u(b);
            w_local_get(b, 2); w_i32_load16_u(b, 3); w_i32_const(b, 0xf0ff); w_i32_and(b); w_i32_const(b, 0xb0ed); w_i32_eq(b);
            w_i32_and(b); w_if(b, WT_VOID);
                w_surrogate_pair(b, 2, 2, 3); w_local_set(b, 3); big_step(b, 2, 3);
            w_end(b);
        w_end(b);
        w_local_get(b, 7); w_local_get(b, 3); w_call(b, rt.fn_encode_point); w_local_set(b, 7);
        big_step(b, 2, 3); w_local_get(b, 2); w_local_set(b, 4); w_br(b, 0);
    w_end(b); w_end(b);
    w_local_get(b, 8); w_local_set(b, 2); utf8_span(b);
    w_local_get(b, 7); w_local_get(b, 1); w_i32_sub(b);
    wm_set_func_body(wm, func, 8, 0, 0, b[..]);
    return func;
}

// Return the width of one scalar, or the negative length of the
// malformed prefix. Leave the first noncontinuation for the next step.
fn emit_utf8_step(wm: WasmModule&, rt: const RtPlan&) -> i64 {
    let func = wm_reserve_func(wm, rt.ty_i32_i32_i32);
    var b: u8[>..] = [];
    // 0 address, 1 remaining bytes, 2 lead, 3 continuation.
    w_local_get(b, 0); w_i32_load8_u(b, 0); w_local_tee(b, 2); w_i32_const(b, 128); w_i32_lt_u(b);
    w_if(b, WT_VOID); w_i32_const(b, 1); w_return(b); w_end(b);
    w_decode_range(b, 2, 0xc2, 0xf4); w_i32_eqz(b);
    w_if(b, WT_VOID); w_i32_const(b, -1); w_return(b); w_end(b);
    for i in 3 {
        let n = i + 1;
        w_local_get(b, 1); w_i32_const(b, n); w_i32_le_u(b);
        w_if(b, WT_VOID); w_i32_const(b, -n); w_return(b); w_end(b);
        w_local_get(b, 0); w_i32_load8_u(b, n); w_local_set(b, 3);
        w_decode_range(b, 3, 0x80, 0xbf); w_i32_eqz(b);
        if i == 0 {
            // Exclude overlong forms, surrogate encodings and > U+10FFFF.
            let leads: i64[4] = [0xe0, 0xed, 0xf0, 0xf4];
            for j in 4 {
                w_local_get(b, 2); w_i32_const(b, leads[j]); w_i32_eq(b);
                w_local_get(b, 3); w_i32_const(b, if j < 2 { 0xa0 } else { 0x90 });
                if j % 2 == 0 { w_i32_lt_u(b); } else { w_i32_ge_u(b); }
                w_i32_and(b); w_i32_or(b);
            }
        }
        w_if(b, WT_VOID); w_i32_const(b, -n); w_return(b); w_end(b);
        if i < 2 {
            w_local_get(b, 2); w_i32_const(b, if i == 0 { 0xe0 } else { 0xf0 }); w_i32_lt_u(b);
            w_if(b, WT_VOID); w_i32_const(b, n+1); w_return(b); w_end(b);
        }
    }
    w_i32_const(b, 4);
    wm_set_func_body(wm, func, 2, 0, 0, b[..]);
    return func;
}

fn utf8_span(b: u8[>..]&) {
    w_local_get(b, 2); w_local_get(b, 4); w_i32_sub(b); w_local_set(b, 9);
    w_local_get(b, 7); w_local_get(b, 4); w_local_get(b, 9); w_memory_copy(b);
    w_local_get(b, 7); w_local_get(b, 9); w_i32_add(b); w_local_set(b, 7);
}

// Allocate a private result for the visible byte range. Leave the data
// address on the stack and in local 2, and the string header in local 10.
fn utf8_output(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&) {
    w_local_get(b, 1); w_i32_const(b, 0x7fffffff); w_i32_gt_u(b);
    w_if(b, WT_VOID); big_error(b, wm, rt, m, 3, "String too large"); w_end(b);
    w_local_get(b, 1); w_i32_const(b, 8); w_i32_add(b); w_call(b, rt.fn_alloc_text); w_local_tee(b, 10);
    w_local_get(b, 1); w_i32_store(b, 0);
    w_local_get(b, 10); w_i32_const(b, 8); w_i32_add(b); w_local_tee(b, 2);
}

fn emit_utf8_strict(wm: WasmModule&, rt: RtPlan&, m: Model&, step: i64) -> i64 {
    let func = wm_reserve_func(wm, rt.ty_i32_i32_i32);
    var b: u8[>..] = [];
    utf8_output(b, wm, rt, m);
    w_local_get(b, 0); w_local_get(b, 1); w_memory_copy(b);
    w_local_get(b, 2); w_local_get(b, 1); w_i32_add(b); w_local_set(b, 8);
    w_block(b, WT_VOID); w_loop(b, WT_VOID);
        w_local_get(b, 2); w_local_get(b, 8); w_i32_ge_u(b); w_br_if(b, 1);
        utf8_skip_ascii(b);
        w_local_get(b, 2); w_local_get(b, 8); w_local_get(b, 2); w_i32_sub(b); w_call(b, step);
        w_local_tee(b, 3); w_i32_const(b, 0); w_i32_lt_s(b);
        w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Invalid UTF-8 sequence"); w_end(b);
        w_local_get(b, 2); w_local_get(b, 3); w_i32_add(b); w_local_set(b, 2); w_br(b, 0);
    w_end(b); w_end(b);
    w_local_get(b, 10);
    wm_set_func_body(wm, func, 9, 0, 0, b[..]);
    return func;
}

fn emit_utf8_decode(wm: WasmModule&, rt: RtPlan&, m: Model&, step: i64) -> i64 {
    let func = wm_reserve_func(wm, rt.ty_i32_i32_i32);
    var b: u8[>..] = [];
    // 0 data, 1 length, 2 cursor, 3 width, 4 span, 5 output length,
    // 6 output, 7 write cursor, 8 end, 9 span length, 10 original.
    // Copy once before validation, even for shared views. Valid UTF-8
    // including a leading BOM can be published as a string immediately.
    utf8_output(b, wm, rt, m);
    w_local_get(b, 0); w_local_get(b, 1); w_memory_copy(b);
    w_local_get(b, 2); w_local_set(b, 0);
    w_local_get(b, 2); w_local_get(b, 1); w_i32_add(b); w_local_set(b, 8);
    w_local_get(b, 1); w_local_set(b, 5);
    // Size on the first pass. Only malformed input needs a second pass.
    for pass in 2 {
        w_local_get(b, 0); w_local_tee(b, 2); w_local_set(b, 4);
        w_block(b, WT_VOID); w_loop(b, WT_VOID);
            w_local_get(b, 2); w_local_get(b, 8); w_i32_ge_u(b); w_br_if(b, 1);
            utf8_skip_ascii(b);
            w_local_get(b, 2); w_local_get(b, 8); w_local_get(b, 2); w_i32_sub(b); w_call(b, step);
            w_local_tee(b, 3); w_i32_const(b, 0); w_i32_lt_s(b);
            w_if(b, WT_VOID);
                if pass == 0 {
                    w_i32_const(b, 1); w_local_set(b, 6);
                    w_local_get(b, 5); w_i32_const(b, 3); w_i32_add(b); w_local_get(b, 3); w_i32_add(b);
                    w_local_tee(b, 5); w_i32_const(b, 0); w_i32_lt_s(b);
                    w_if(b, WT_VOID); big_error(b, wm, rt, m, 3, "String too large"); w_end(b);
                } else {
                    utf8_span(b);
                    w_local_get(b, 7); w_i32_const(b, 0xfffd); w_call(b, rt.fn_encode_point); w_local_set(b, 7);
                }
                w_local_get(b, 2); w_local_get(b, 3); w_i32_sub(b); w_local_tee(b, 2); w_local_set(b, 4);
            w_else(b);
                w_local_get(b, 2); w_local_get(b, 3); w_i32_add(b); w_local_set(b, 2);
            w_end(b); w_br(b, 0);
        w_end(b); w_end(b);
        if pass == 0 {
            w_local_get(b, 6); w_i32_eqz(b);
            w_if(b, WT_VOID); w_local_get(b, 10); w_return(b); w_end(b);
            w_local_get(b, 5); w_i32_const(b, 8); w_i32_add(b); w_call(b, rt.fn_alloc_text); w_local_tee(b, 6);
            w_local_get(b, 5); w_i32_store(b, 0);
            w_local_get(b, 6); w_i32_const(b, 8); w_i32_add(b); w_local_set(b, 7);
        }
    }
    utf8_span(b); w_local_get(b, 6);
    wm_set_func_body(wm, func, 9, 0, 0, b[..]);
    return func;
}

// Require an exact unsigned byte index. No user coercions can detach
// or resize the backing buffer between the checks and the copy.
fn utf8_index(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&, arg: i64, dest: i64) {
    w_bi_arg(b, arg); w_local_set(b, 16);
    w_is_num_local(b, 16); w_i32_eqz(b);
    w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Expected a numeric byte index"); w_end(b);
    w_local_get(b, 16); w_f64_reinterpret_i64(b); w_local_tee(b, 21);
    w_i32_trunc_sat_f64_u(b); w_local_tee(b, dest); w_f64_convert_i32_u(b); w_local_get(b, 21); w_f64_ne(b);
    w_if(b, WT_VOID); buffer_range_error(b, wm, rt, m); w_end(b);
}

// (callee, receiver, argument) -> buffer. The intrinsic accepts only a
// primitive string, so no user code can run between the guards and Get.
// A replaced getter may expose the view itself and must see a real view.
fn emit_encode_buffer(wm: WasmModule&, rt: RtPlan&, m: Model&) {
    var b: u8[>..] = [];
    w_block(b, WT_VOID);
        w_intrinsic_guard(b, rt, 0, 3, BI_UTF8_ENCODE);
        w_has_tag_local(b, 2, TAG_STR); w_i32_eqz(b); w_br_if(b, 0);
        w_global_get(b, rt.g_tarr_first + TAK_U8 - 1); w_local_tee(b, 3);
        w_i32_load(b, 12); w_global_get(b, rt.g_u8_keys); w_i32_ne(b); w_br_if(b, 0);
        w_local_get(b, 3); w_i32_load(b, 4); w_global_get(b, rt.g_tarr_proto); w_i32_ne(b); w_br_if(b, 0);
        w_global_get(b, rt.g_tarr_proto); w_push_static_str(b, wm, rt, m, "buffer");
        w_call(b, rt.fn_prop_find_own); w_local_tee(b, 3); w_i32_eqz(b); w_br_if(b, 0);
        w_local_get(b, 3); w_i32_load(b, PROP_FLAGS); w_i32_const(b, PDF_ACCESSOR); w_i32_and(b); w_i32_eqz(b); w_br_if(b, 0);
        w_local_get(b, 3); w_i64_load(b, 8); w_local_set(b, 8);
        w_intrinsic_guard(b, rt, 8, 3, BI_TARR_BUFFER);
        w_local_get(b, 2); w_i32_wrap_i64(b); w_local_tee(b, 3);
        w_local_get(b, 3); w_i32_load(b, 0); w_call(b, rt.fn_alloc); w_local_tee(b, 6);
        w_call(b, rt.fn_utf8_encode); w_local_set(b, 7);
        w_owned_buffer(b, rt, 8, 3); w_local_get(b, 8); w_return(b);
    w_end(b);
    w_local_get(b, 0); w_local_get(b, 1); w_local_get(b, 2); w_call(b, rt.call_adapters[1]);
    w_push_static_str(b, wm, rt, m, "buffer"); w_call(b, rt.fn_prop_get);
    wm_set_func_body(wm, rt.fn_encode_buffer, 5, 1, 0, b[..]);
}

fn emit_utf8_methods(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&) {
    let encode = emit_utf8_encode(wm, rt);
    let step = emit_utf8_step(wm, rt);
    let decode = emit_utf8_decode(wm, rt, m, step);
    rt.fn_utf8_strict = emit_utf8_strict(wm, rt, m, step);
    rt.fn_utf8_encode = encode; rt.fn_utf8_decode = decode;
    w_bi_case(b, BI_UTF8_ENCODE);
        w_bi_arg(b, 0); w_local_set(b, 15);
        w_has_tag_local(b, 15, TAG_STR); w_i32_eqz(b);
        w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Expected String"); w_end(b);
        w_local_get(b, 15); w_i32_wrap_i64(b); w_local_tee(b, 6);
        w_local_get(b, 6); w_i32_load(b, 0); w_call(b, rt.fn_alloc); w_local_tee(b, 6);
        w_call(b, encode); w_local_set(b, 7);
        w_byte_result(b, rt); w_return(b);
    w_end(b);
    w_bi_case(b, BI_UTF8_RANGE);
        w_bi_arg(b, 0); w_local_set(b, 15);
        buffer_brand(b, wm, rt, m, 15, 9, OK_ABUF); buffer_attached(b, wm, rt, m);
        utf8_index(b, wm, rt, m, 1, 6); utf8_index(b, wm, rt, m, 2, 7);
        // Compare by subtraction so a wrapped offset + length cannot pass.
        w_local_get(b, 6); w_local_get(b, 9); w_i32_load(b, 24); w_local_tee(b, 8); w_i32_gt_u(b);
        w_local_get(b, 7); w_local_get(b, 8); w_local_get(b, 6); w_i32_sub(b); w_i32_gt_u(b); w_i32_or(b);
        w_if(b, WT_VOID); buffer_range_error(b, wm, rt, m); w_end(b);
        w_local_get(b, 9); w_i32_load(b, 28); w_local_get(b, 6); w_i32_add(b); w_local_get(b, 7); w_call(b, decode);
        w_i64_extend_i32_u(b); w_i64_const(b, TAG_STR); w_i64_or(b); w_return(b);
    w_end(b);
    for bi in [BI_UTF8_DECODE, BI_UTF8_STRICT] {
        w_bi_case(b, bi);
            w_bi_arg(b, 0); w_local_set(b, 15); w_byte_view(b, wm, rt, m);
            w_local_get(b, 6); w_i32_load(b, 32); w_local_get(b, 7);
            w_call(b, if bi == BI_UTF8_STRICT { rt.fn_utf8_strict } else { decode });
            w_i64_extend_i32_u(b); w_i64_const(b, TAG_STR); w_i64_or(b); w_return(b);
        w_end(b);
    }
}
