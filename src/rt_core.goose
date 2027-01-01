// Core compiled Wasm runtime helpers: allocator, WASI I/O, number/string conversions,
// JS arithmetic/bitwise/comparison/math operations, and error throwing.
import std;
import model;
import ir;
import wasm_enc;
import rt_layout;

// Emit inline check: is i64 local `loc` a number? Leaves i32 (0/1).
fn w_is_num_local(b: u8[>..]&, loc: i64) {
    w_local_get(b, loc);
    w_i64_const(b, TAG_PRIM);
    w_i64_lt_u(b);
}

// A signed shift extracts the tag as a small negative constant. The
// payload may contain any bits, including an interior heap pointer.
fn w_has_tag_local(b: u8[>..]&, loc: i64, tag: i64) {
    w_local_get(b, loc);
    w_i64_const(b, 48); w_i64_shr_s(b);
    w_i64_const(b, tag >> 48); w_i64_eq(b);
}

// Consume a value and push whether it is a text with an owner's mark.
fn w_marked_text(b: u8[>..]&) {
    w_i64_const(b, 32); w_i64_shr_u(b); w_i32_wrap_i64(b); w_i32_const(b, (TAG_STR | STR_OWNED) >> 32); w_i32_sub(b);
    w_i32_const(b, 2); w_i32_lt_u(b);
}

// Object, array and function tags are contiguous. Subtraction makes
// both ends of this interval testable with one unsigned comparison.
fn w_is_objlike_local(b: u8[>..]&, loc: i64) {
    w_local_get(b, loc);
    w_i64_const(b, 48); w_i64_shr_s(b);
    w_i64_const(b, TAG_OBJ >> 48); w_i64_sub(b);
    w_i64_const(b, (TAG_FN - TAG_OBJ) >> 48); w_i64_le_u(b);
}

// rt_alloc(size: i32) -> i32: 8-byte aligned bump allocator growing linear memory on demand, zero-filled.
fn emit_rt_alloc(wm: WasmModule&, rt: const RtPlan&) {
    var b: u8[>..] = [];
    // param 0: size; local 1: ptr, local 2: end_ptr, local 3: cur_bytes, local 4: need_pages
    w_local_get(b, 0); w_i32_const(b, -8); w_i32_gt_u(b);
    w_if(b, WT_VOID); w_unreachable(b); w_end(b);
    // aligned = (size + 7) & -8
    w_local_get(b, 0); w_i32_const(b, 7); w_i32_add(b); w_i32_const(b, -8); w_i32_and(b);
    w_local_set(b, 0);
    w_global_get(b, rt.g_heap_ptr); w_local_tee(b, 1);
    w_local_get(b, 0); w_i32_add(b); w_local_tee(b, 2);
    w_local_get(b, 1); w_i32_lt_u(b);
    w_if(b, WT_VOID); w_unreachable(b); w_end(b);
    w_local_get(b, 2);
    w_memory_size(b); w_i32_const(b, 16); w_i32_shl(b); w_local_tee(b, 3);
    w_i32_gt_u(b);
    w_if(b, WT_VOID);
        // need_pages = ((end_ptr - cur_bytes) + 65535) >> 16; grow at least 4 pages to amortize
        w_local_get(b, 2); w_local_get(b, 3); w_i32_sub(b);
        w_i32_const(b, 65535); w_i32_add(b); w_i32_const(b, 16); w_i32_shr_u(b);
        w_local_tee(b, 4);
        w_i32_const(b, 4); w_i32_lt_u(b);
        w_if(b, WT_VOID);
            w_i32_const(b, 4); w_local_set(b, 4);
        w_end(b);
        w_local_get(b, 4); w_memory_grow(b);
        w_i32_const(b, -1); w_i32_eq(b);
        w_if(b, WT_VOID); w_unreachable(b); w_end(b);
    w_end(b);
    w_local_get(b, 2); w_global_set(b, rt.g_heap_ptr);
    w_gc_update_trip(b, rt, 3, 4);
    // Fresh Wasm memory is already zeroed. Track the furthest raw
    // allocation across scratch rewinds and GC sweeps. Embedded hosts
    // can restore an older snapshot over used pages, so always clear there.
    if rt.g_heap_high >= 0 {
        w_local_get(b, 1); w_global_get(b, rt.g_heap_high); w_i32_lt_u(b);
        w_if(b, WT_VOID);
    }
    w_local_get(b, 1); w_i32_const(b, 0); w_local_get(b, 0); w_memory_fill(b);
    if rt.g_heap_high >= 0 {
        w_end(b);
        w_local_get(b, 2); w_global_get(b, rt.g_heap_high); w_i32_gt_u(b);
        w_if(b, WT_VOID); w_local_get(b, 2); w_global_set(b, rt.g_heap_high); w_end(b);
    }
    w_local_get(b, 1);
    wm_set_func_body(wm, rt.fn_alloc_raw, 4, 0, 0, b[..]);
}

// rt_write_bytes(ptr: i32, len: i32) -> void (fd = 1) and rt_write_stderr (fd = 2).
fn emit_rt_write(wm: WasmModule&, rt: const RtPlan&, fidx: i64, fd: i64) {
    var b: u8[>..] = [];
    w_i32_const(b, MEM_IOV_PTR); w_local_get(b, 0); w_i32_store(b, 0);
    w_i32_const(b, MEM_IOV_LEN); w_local_get(b, 1); w_i32_store(b, 0);
    w_i32_const(b, fd); w_i32_const(b, MEM_IOV_PTR); w_i32_const(b, 1); w_i32_const(b, MEM_NWRITTEN);
    w_call(b, rt.imp_fd_write); w_drop(b);
    wm_set_func_body(wm, fidx, 0, 0, 0, b[..]);
}

// rt_box_f64(x: f64) -> i64: canonicalizes NaN so negative NaNs never collide with NaN-box tags!
fn emit_rt_box_f64(wm: WasmModule&, rt: const RtPlan&) {
    var b: u8[>..] = [];
    w_local_get(b, 0); w_local_get(b, 0); w_f64_ne(b);
    w_if(b, WT_I64);
        w_i64_const(b, CANON_NAN);
    w_else(b);
        w_local_get(b, 0); w_i64_reinterpret_f64(b);
    w_end(b);
    wm_set_func_body(wm, rt.fn_box_f64, 0, 0, 0, b[..]);
}

// rt_to_bool(v: i64) -> i32 (0 or 1).
// The host supplies one callable exotic per realm. Test the intrinsic
// itself so that proxies and bound functions keep ordinary semantics.
fn w_is_html_dda(b: u8[>..]&, value: i64) {
    w_has_tag_local(b, value, TAG_FN);
    w_if(b, WT_I32);
        w_local_get(b, value); w_i32_wrap_i64(b); w_i32_load(b, 0); w_i32_const(b, OK_FN); w_i32_eq(b);
        w_local_get(b, value); w_i32_wrap_i64(b); w_i32_load(b, 36); w_i32_const(b, BI_HTML_DDA); w_i32_eq(b); w_i32_and(b);
    w_else(b); w_i32_const(b, 0); w_end(b);
}

fn emit_rt_to_bool(wm: WasmModule&, rt: const RtPlan&) {
    var b: u8[>..] = [];
    // param 0: v; local 1 (f64): x
    w_is_num_local(b, 0);
    w_if(b, WT_VOID);
        w_local_get(b, 0); w_f64_reinterpret_i64(b); w_local_tee(b, 1);
        w_local_get(b, 1); w_f64_eq(b); // not NaN
        w_local_get(b, 1); w_f64_const(b, 0.0); w_f64_ne(b); // not +/-0
        w_i32_and(b);
        w_return(b);
    w_end(b);
    w_local_get(b, 0); w_i64_const(b, JS_TRUE); w_i64_eq(b);
    w_if(b, WT_VOID); w_i32_const(b, 1); w_return(b); w_end(b);
    w_local_get(b, 0); w_i64_const(b, JS_FALSE); w_i64_le_s(b); // undef, null, false
    w_if(b, WT_VOID); w_i32_const(b, 0); w_return(b); w_end(b);
    w_has_tag_local(b, 0, TAG_STR);
    w_if(b, WT_VOID);
        // Non-empty string is truthy!
        w_local_get(b, 0); w_i32_wrap_i64(b); w_i32_load(b, 0); w_i32_const(b, 0); w_i32_ne(b);
        w_return(b);
    w_end(b);
    w_has_tag_local(b, 0, TAG_BIG);
    w_if(b, WT_VOID);
        w_local_get(b, 0); w_i32_wrap_i64(b); w_i64_load(b, 0); w_i64_const(b, 0); w_i64_ne(b);
        w_return(b);
    w_end(b);
    if rt.test_host {
        w_is_html_dda(b, 0); w_if(b, WT_VOID); w_i32_const(b, 0); w_return(b); w_end(b);
    }
    w_i32_const(b, 1);
    wm_set_func_body(wm, rt.fn_to_bool, 0, 0, 1, b[..]);
}

// ECMAScript WhiteSpace and LineTerminator, encoded as UTF-8. Return the
// number of bytes consumed, or zero. Internal strings use byte offsets.
fn emit_rt_space_width(wm: WasmModule&, rt: const RtPlan&) {
    var b: u8[>..] = [];
    // 0 = address, 1 = remaining bytes, 2 = packed bytes
    w_local_get(b, 0); w_i32_load8_u(b, 0); w_local_tee(b, 2);
    w_i32_const(b, 128); w_i32_lt_u(b);
    w_if(b, WT_VOID);
        w_local_get(b, 2); w_i32_const(b, 9); w_i32_sub(b); w_i32_const(b, 4); w_i32_le_u(b);
        w_local_get(b, 2); w_i32_const(b, 32); w_i32_eq(b); w_i32_or(b); w_return(b);
    w_end(b);
    w_local_get(b, 1); w_i32_const(b, 2); w_i32_lt_u(b);
    w_if(b, WT_VOID); w_i32_const(b, 0); w_return(b); w_end(b);
    w_local_get(b, 2); w_i32_const(b, 8); w_i32_shl(b); w_local_get(b, 0); w_i32_load8_u(b, 1); w_i32_or(b);
    w_local_tee(b, 2); w_i32_const(b, 0xC2A0); w_i32_eq(b);
    w_if(b, WT_VOID); w_i32_const(b, 2); w_return(b); w_end(b);
    w_local_get(b, 1); w_i32_const(b, 3); w_i32_lt_u(b);
    w_if(b, WT_VOID); w_i32_const(b, 0); w_return(b); w_end(b);
    w_local_get(b, 2); w_i32_const(b, 8); w_i32_shl(b); w_local_get(b, 0); w_i32_load8_u(b, 2); w_i32_or(b);
    w_local_tee(b, 2); w_i32_const(b, 0xE28080); w_i32_sub(b); w_i32_const(b, 10); w_i32_le_u(b);
    let spaces: i64[7] = [0xE19A80, 0xE280A8, 0xE280A9, 0xE280AF, 0xE2819F, 0xE38080, 0xEFBBBF];
    for space in spaces {
        w_local_get(b, 2); w_i32_const(b, space); w_i32_eq(b); w_i32_or(b);
    }
    w_i32_const(b, 3); w_i32_mul(b);
    wm_set_func_body(wm, rt.fn_space_width, 1, 0, 0, b[..]);
}

fn w_trim_bounds(b: u8[>..]&, rt: const RtPlan&, ptr: i64, first: i64, end: i64, tmp: i64, left: bool, right: bool) {
    if left {
        w_block(b, WT_VOID); w_loop(b, WT_VOID);
            w_local_get(b, first); w_local_get(b, end); w_i32_ge_u(b); w_br_if(b, 1);
            w_local_get(b, ptr); w_i32_const(b, 8); w_i32_add(b); w_local_get(b, first); w_i32_add(b);
            w_local_get(b, end); w_local_get(b, first); w_i32_sub(b); w_call(b, rt.fn_space_width);
            w_local_tee(b, tmp); w_i32_eqz(b); w_br_if(b, 1);
            w_local_get(b, first); w_local_get(b, tmp); w_i32_add(b); w_local_set(b, first); w_br(b, 0);
        w_end(b); w_end(b);
    }
    if right {
        w_block(b, WT_VOID); w_loop(b, WT_VOID);
            w_local_get(b, first); w_local_get(b, end); w_i32_ge_u(b); w_br_if(b, 1);
            w_local_get(b, end); w_local_set(b, tmp);
            w_loop(b, WT_VOID);
                w_local_get(b, tmp); w_i32_const(b, 1); w_i32_sub(b); w_local_tee(b, tmp);
                w_local_get(b, ptr); w_i32_add(b); w_i32_load8_u(b, 8);
                w_i32_const(b, 192); w_i32_and(b); w_i32_const(b, 128); w_i32_eq(b);
                w_local_get(b, tmp); w_local_get(b, first); w_i32_gt_u(b); w_i32_and(b); w_br_if(b, 0);
            w_end(b);
            w_local_get(b, ptr); w_i32_const(b, 8); w_i32_add(b); w_local_get(b, tmp); w_i32_add(b);
            w_local_get(b, end); w_local_get(b, tmp); w_i32_sub(b); w_call(b, rt.fn_space_width);
            w_i32_eqz(b); w_br_if(b, 1);
            w_local_get(b, tmp); w_local_set(b, end); w_br(b, 0);
        w_end(b); w_end(b);
    }
}

// Match the exact eight UTF-8 bytes of Infinity. Callers check that
// the input contains at least eight bytes after any optional sign.
fn w_infinity_prefix(b: u8[>..]&, ptr: i64, pos: i64) {
    w_local_get(b, ptr); w_local_get(b, pos); w_i32_add(b); w_i64_load(b, 8);
    w_i64_const(b, 8751735898823355977); w_i64_eq(b);
}

// rt_str_to_num(str_ptr: i32) -> f64: ECMAScript ToNumber on strings.
fn emit_rt_str_to_num(wm: WasmModule&, rt: const RtPlan&) {
    var b: u8[>..] = [];
    // param 0: ptr; locals i32: 1=len, 2=i, 3=c, 4=neg, 5=has_digits, 6=exp_neg, 7=exp_val, 8=base
    // locals f64: 12=val, 13=scale
    w_local_get(b, 0); w_i32_load(b, 0); w_local_set(b, 1);
    w_i32_const(b, 0); w_local_set(b, 2);
    w_trim_bounds(b, rt, 0, 2, 1, 3, true, true);
    // Empty or whitespace-only string -> +0.0
    w_local_get(b, 2); w_local_get(b, 1); w_i32_ge_u(b);
    w_if(b, WT_VOID); w_f64_const(b, 0.0); w_return(b); w_end(b);

    // Optional sign.
    w_local_get(b, 0); w_local_get(b, 2); w_i32_add(b); w_i32_load8_u(b, 8); w_local_tee(b, 3);
    w_i32_const(b, 45); w_i32_eq(b); // '-'
    w_if(b, WT_VOID);
        w_i32_const(b, 1); w_local_set(b, 4);
        w_local_get(b, 2); w_i32_const(b, 1); w_i32_add(b); w_local_set(b, 2);
    w_else(b);
        w_local_get(b, 3); w_i32_const(b, 43); w_i32_eq(b); // '+'
        w_if(b, WT_VOID);
            w_local_get(b, 2); w_i32_const(b, 1); w_i32_add(b); w_local_set(b, 2);
        w_end(b);
    w_end(b);

    w_local_get(b, 2); w_local_get(b, 1); w_i32_ge_u(b);
    w_if(b, WT_VOID); w_f64_const(b, 0.0 / 0.0); w_return(b); w_end(b);

    w_local_get(b, 1); w_local_get(b, 2); w_i32_sub(b); w_i32_const(b, 8); w_i32_eq(b);
    w_if(b, WT_VOID);
        w_infinity_prefix(b, 0, 2);
        w_if(b, WT_VOID);
            w_local_get(b, 4);
            w_if(b, WT_F64); w_f64_const(b, -1.0 / 0.0);
            w_else(b); w_f64_const(b, 1.0 / 0.0);
            w_end(b);
            w_return(b);
        w_end(b);
    w_end(b);

    // Both signs are forbidden before non-decimal prefixes.
    w_local_get(b, 3); w_i32_const(b, 43); w_i32_ne(b);
    w_local_get(b, 4); w_i32_eqz(b); w_i32_and(b);
    w_local_get(b, 2); w_i32_const(b, 2); w_i32_add(b); w_local_get(b, 1); w_i32_lt_u(b);
    w_i32_and(b);
    w_if(b, WT_VOID);
        w_local_get(b, 0); w_local_get(b, 2); w_i32_add(b); w_i32_load8_u(b, 8); w_i32_const(b, 48); w_i32_eq(b);
        w_if(b, WT_VOID);
            w_local_get(b, 0); w_local_get(b, 2); w_i32_add(b); w_i32_load8_u(b, 9); w_local_tee(b, 3);
            w_i32_const(b, 120); w_i32_eq(b); w_local_get(b, 3); w_i32_const(b, 88); w_i32_eq(b); w_i32_or(b);
            w_if(b, WT_VOID); w_i32_const(b, 16); w_local_set(b, 8); w_end(b);
            w_local_get(b, 3); w_i32_const(b, 98); w_i32_eq(b); w_local_get(b, 3); w_i32_const(b, 66); w_i32_eq(b); w_i32_or(b);
            w_if(b, WT_VOID); w_i32_const(b, 2); w_local_set(b, 8); w_end(b);
            w_local_get(b, 3); w_i32_const(b, 111); w_i32_eq(b); w_local_get(b, 3); w_i32_const(b, 79); w_i32_eq(b); w_i32_or(b);
            w_if(b, WT_VOID); w_i32_const(b, 8); w_local_set(b, 8); w_end(b);
            w_local_get(b, 8);
            w_if(b, WT_VOID);
                w_local_get(b, 2); w_i32_const(b, 2); w_i32_add(b); w_local_set(b, 2);
                w_f64_const(b, 0.0); w_local_set(b, 12);
                w_block(b, WT_VOID);
                w_loop(b, WT_VOID);
                    w_local_get(b, 2); w_local_get(b, 1); w_i32_ge_u(b); w_br_if(b, 1);
                    w_local_get(b, 0); w_local_get(b, 2); w_i32_add(b); w_i32_load8_u(b, 8); w_local_tee(b, 3);
                    w_i32_const(b, 48); w_i32_ge_u(b); w_local_get(b, 3); w_i32_const(b, 57); w_i32_le_u(b); w_i32_and(b);
                    w_if(b, WT_I32); w_local_get(b, 3); w_i32_const(b, 48); w_i32_sub(b);
                    w_else(b);
                        w_local_get(b, 3); w_i32_const(b, 97); w_i32_ge_u(b); w_local_get(b, 3); w_i32_const(b, 102); w_i32_le_u(b); w_i32_and(b);
                        w_if(b, WT_I32); w_local_get(b, 3); w_i32_const(b, 87); w_i32_sub(b);
                        w_else(b);
                            w_local_get(b, 3); w_i32_const(b, 65); w_i32_ge_u(b); w_local_get(b, 3); w_i32_const(b, 70); w_i32_le_u(b); w_i32_and(b);
                            w_if(b, WT_I32); w_local_get(b, 3); w_i32_const(b, 55); w_i32_sub(b);
                            w_else(b); w_i32_const(b, 99);
                            w_end(b);
                        w_end(b);
                    w_end(b);
                    w_local_tee(b, 3); w_local_get(b, 8); w_i32_ge_u(b);
                    w_if(b, WT_VOID); w_f64_const(b, 0.0 / 0.0); w_return(b); w_end(b);
                    w_local_get(b, 12); w_local_get(b, 8); w_f64_convert_i32_s(b); w_f64_mul(b);
                    w_local_get(b, 3); w_f64_convert_i32_s(b); w_f64_add(b); w_local_set(b, 12);
                    w_local_get(b, 2); w_i32_const(b, 1); w_i32_add(b); w_local_set(b, 2);
                    w_br(b, 0);
                w_end(b); w_end(b);
                w_local_get(b, 12); w_return(b);
            w_end(b);
        w_end(b);
    w_end(b);

    // Collect significant digits before applying the exponent, avoiding
    // double rounding for inputs such as 1.1e-1. Every binary64 midpoint has
    // fewer than 800 significant decimal digits. Keep a sticky digit beyond.
    // 8=decimal scale, 9=temporary string, 10=used digits, 11=sticky,
    // 12=unsigned result, 13=power of ten
    w_i32_const(b, 816); w_call(b, rt.fn_alloc_raw); w_local_set(b, 9);
    for part in 2 {
        if part == 1 {
            w_block(b, WT_VOID);
            w_local_get(b, 2); w_local_get(b, 1); w_i32_ge_u(b); w_br_if(b, 0);
            w_local_get(b, 0); w_local_get(b, 2); w_i32_add(b); w_i32_load8_u(b, 8); w_i32_const(b, 46); w_i32_ne(b); w_br_if(b, 0);
            w_local_get(b, 2); w_i32_const(b, 1); w_i32_add(b); w_local_set(b, 2);
        }
        w_block(b, WT_VOID); w_loop(b, WT_VOID);
            w_local_get(b, 2); w_local_get(b, 1); w_i32_ge_u(b); w_br_if(b, 1);
            w_local_get(b, 0); w_local_get(b, 2); w_i32_add(b); w_i32_load8_u(b, 8); w_i32_const(b, 48); w_i32_sub(b);
            w_local_tee(b, 3); w_i32_const(b, 9); w_i32_gt_u(b); w_br_if(b, 1);
            w_i32_const(b, 1); w_local_set(b, 5);
            w_local_get(b, 2); w_i32_const(b, 1); w_i32_add(b); w_local_set(b, 2);
            if part == 1 { w_local_get(b, 8); w_i32_const(b, 1); w_i32_sub(b); w_local_set(b, 8); }
            w_local_get(b, 3); w_local_get(b, 10); w_i32_or(b); w_i32_eqz(b); w_br_if(b, 0);
            w_local_get(b, 10); w_i32_const(b, 800); w_i32_ge_u(b);
            w_if(b, WT_VOID);
                w_local_get(b, 11); w_local_get(b, 3); w_i32_or(b); w_local_set(b, 11);
                w_local_get(b, 8); w_i32_const(b, 1); w_i32_add(b); w_local_set(b, 8); w_br(b, 1);
            w_end(b);
            w_local_get(b, 9); w_local_get(b, 10); w_i32_add(b); w_local_get(b, 3); w_i32_const(b, 48); w_i32_add(b); w_i32_store8(b, 8);
            w_local_get(b, 10); w_i32_const(b, 1); w_i32_add(b); w_local_set(b, 10);
            w_local_get(b, 12); w_f64_const(b, 10.0); w_f64_mul(b);
            w_local_get(b, 3); w_f64_convert_i32_u(b); w_f64_add(b); w_local_set(b, 12);
            w_br(b, 0);
        w_end(b); w_end(b);
        if part == 1 { w_end(b); }
    }
    w_local_get(b, 5); w_i32_eqz(b);
    w_if(b, WT_VOID); w_local_get(b, 9); w_heap_rewind(b, rt); w_f64_const(b, 0.0 / 0.0); w_return(b); w_end(b);

    // Optional exponent.
    w_local_get(b, 2); w_local_get(b, 1); w_i32_lt_u(b);
    w_if(b, WT_VOID);
        w_local_get(b, 0); w_local_get(b, 2); w_i32_add(b); w_i32_load8_u(b, 8); w_local_tee(b, 3);
        w_i32_const(b, 101); w_i32_eq(b); w_local_get(b, 3); w_i32_const(b, 69); w_i32_eq(b); w_i32_or(b);
        w_if(b, WT_VOID);
            w_local_get(b, 2); w_i32_const(b, 1); w_i32_add(b); w_local_set(b, 2);
            w_local_get(b, 2); w_local_get(b, 1); w_i32_lt_u(b);
            w_if(b, WT_VOID);
                w_local_get(b, 0); w_local_get(b, 2); w_i32_add(b); w_i32_load8_u(b, 8); w_local_tee(b, 3);
                w_i32_const(b, 45); w_i32_eq(b);
                w_if(b, WT_VOID);
                    w_i32_const(b, 1); w_local_set(b, 6);
                    w_local_get(b, 2); w_i32_const(b, 1); w_i32_add(b); w_local_set(b, 2);
                w_else(b);
                    w_local_get(b, 3); w_i32_const(b, 43); w_i32_eq(b);
                    w_if(b, WT_VOID);
                        w_local_get(b, 2); w_i32_const(b, 1); w_i32_add(b); w_local_set(b, 2);
                    w_end(b);
                w_end(b);
            w_end(b);
            w_i32_const(b, 0); w_local_set(b, 5);
            w_block(b, WT_VOID);
            w_loop(b, WT_VOID);
                w_local_get(b, 2); w_local_get(b, 1); w_i32_ge_u(b); w_br_if(b, 1);
                w_local_get(b, 0); w_local_get(b, 2); w_i32_add(b); w_i32_load8_u(b, 8); w_local_tee(b, 3);
                w_i32_const(b, 48); w_i32_ge_u(b); w_local_get(b, 3); w_i32_const(b, 57); w_i32_le_u(b); w_i32_and(b);
                w_i32_eqz(b); w_br_if(b, 1);
                w_i32_const(b, 1); w_local_set(b, 5);
                w_local_get(b, 7); w_i32_const(b, 100000000); w_i32_lt_u(b);
                w_if(b, WT_VOID);
                w_local_get(b, 7); w_i32_const(b, 10); w_i32_mul(b);
                w_local_get(b, 3); w_i32_const(b, 48); w_i32_sub(b); w_i32_add(b); w_local_set(b, 7); w_end(b);
                w_local_get(b, 2); w_i32_const(b, 1); w_i32_add(b); w_local_set(b, 2);
                w_br(b, 0);
            w_end(b); w_end(b);
            w_local_get(b, 5); w_i32_eqz(b);
            w_if(b, WT_VOID); w_local_get(b, 9); w_heap_rewind(b, rt); w_f64_const(b, 0.0 / 0.0); w_return(b); w_end(b);
        w_end(b);
    w_end(b);
    w_local_get(b, 2); w_local_get(b, 1); w_i32_ne(b);
    w_if(b, WT_VOID); w_local_get(b, 9); w_heap_rewind(b, rt); w_f64_const(b, 0.0 / 0.0); w_return(b); w_end(b);
    w_local_get(b, 10);
    w_if(b, WT_VOID);
        w_local_get(b, 8); w_local_get(b, 6);
        w_if(b, WT_I32); w_i32_const(b, 0); w_local_get(b, 7); w_i32_sub(b);
        w_else(b); w_local_get(b, 7); w_end(b);
        w_i32_add(b); w_local_set(b, 8);
        // Up to 15 digits and powers through 10^22 are exactly representable.
        w_local_get(b, 10); w_i32_const(b, 15); w_i32_le_u(b);
        w_local_get(b, 8); w_i32_const(b, 22); w_i32_add(b); w_i32_const(b, 44); w_i32_le_u(b); w_i32_and(b);
        w_if(b, WT_VOID);
            w_f64_const(b, 1.0); w_local_set(b, 13);
            w_local_get(b, 8); w_i32_const(b, 0); w_i32_lt_s(b); w_local_tee(b, 6);
            w_if(b, WT_VOID); w_i32_const(b, 0); w_local_get(b, 8); w_i32_sub(b); w_local_set(b, 8); w_end(b);
            w_block(b, WT_VOID); w_loop(b, WT_VOID);
                w_local_get(b, 8); w_i32_eqz(b); w_br_if(b, 1);
                w_local_get(b, 13); w_f64_const(b, 10.0); w_f64_mul(b); w_local_set(b, 13);
                w_local_get(b, 8); w_i32_const(b, 1); w_i32_sub(b); w_local_set(b, 8); w_br(b, 0);
            w_end(b); w_end(b);
            w_local_get(b, 6);
            w_if(b, WT_F64); w_local_get(b, 12); w_local_get(b, 13); w_f64_div(b);
            w_else(b); w_local_get(b, 12); w_local_get(b, 13); w_f64_mul(b); w_end(b);
            w_local_set(b, 12);
        w_else(b);
            w_local_get(b, 11);
            w_if(b, WT_VOID);
                w_local_get(b, 9); w_i32_const(b, 49); w_i32_store8(b, 808);
                w_i32_const(b, 801); w_local_set(b, 10);
                w_local_get(b, 8); w_i32_const(b, 1); w_i32_sub(b); w_local_set(b, 8);
            w_end(b);
            w_local_get(b, 9); w_local_get(b, 10); w_i32_store(b, 0);
            w_local_get(b, 9); w_local_get(b, 8); w_call(b, rt.fn_decimal_double); w_local_set(b, 12);
        w_end(b);
    w_end(b);
    w_local_get(b, 9); w_heap_rewind(b, rt);
    w_local_get(b, 4);
    w_if(b, WT_F64); w_local_get(b, 12); w_f64_neg(b);
    w_else(b); w_local_get(b, 12);
    w_end(b);
    wm_set_func_body(wm, rt.fn_str_to_num, 11, 0, 2, b[..]);

}

// rt_to_prim(v: i64, hint: i32) -> i64: ECMAScript ToPrimitive (hint: 0=default, 1=number, 2=string).
fn emit_rt_to_prim(wm: WasmModule&, rt: RtPlan&, m: Model&) {
    var b: u8[>..] = [];
    // params: 0=v, 1=hint; local i32: 2=sp; locals i64: 3=method, 4=res, 5=hint_str
    w_is_objlike_local(b, 0); w_i32_eqz(b);
    w_if(b, WT_VOID); w_local_get(b, 0); w_return(b); w_end(b);

    if rt.g_arr_proto >= 0 {
        // An ordinary array of an untouched realm becomes its joined
        // elements, whatever the hint. A single primitive is its own text.
        w_block(b, WT_VOID);
            w_has_tag_local(b, 0, TAG_ARR); w_i32_eqz(b); w_br_if(b, 0);
            w_global_get(b, rt.g_intrinsic_dirty); w_br_if(b, 0);
            w_local_get(b, 0); w_i32_wrap_i64(b); w_local_tee(b, 2); w_i32_load(b, 0); w_i32_const(b, OK_ARR); w_i32_ne(b); w_br_if(b, 0);
            w_local_get(b, 2); w_i32_load(b, 12); w_br_if(b, 0);
            w_local_get(b, 2); w_i32_load(b, 4); w_global_get(b, rt.g_arr_proto); w_i32_ne(b); w_br_if(b, 0);
            w_local_get(b, 2); w_i32_load(b, 24); w_i32_const(b, 1); w_i32_eq(b); w_local_get(b, 2); w_i32_load(b, 36); w_i32_eqz(b); w_i32_and(b);
            w_if(b, WT_VOID);
                w_local_get(b, 2); w_i32_load(b, 32); w_i64_load(b, 0); w_local_set(b, 3); w_is_objlike_local(b, 3); w_i32_eqz(b);
                w_local_get(b, 3); w_i64_const(b, JS_UNDEF); w_i64_ne(b); w_i32_and(b);
                w_local_get(b, 3); w_i64_const(b, JS_NULL); w_i64_ne(b); w_i32_and(b);
                w_local_get(b, 3); w_i64_const(b, JS_HOLE); w_i64_ne(b); w_i32_and(b);
                w_has_tag_local(b, 3, TAG_SYM); w_i32_eqz(b); w_i32_and(b);
                w_if(b, WT_VOID); w_local_get(b, 3); w_call(b, rt.fn_to_str); w_return(b); w_end(b);
            w_end(b);
            w_local_get(b, 0); w_push_static_str(b, wm, rt, m, "join"); w_call(b, rt.fn_prop_get);
            w_local_get(b, 0); w_global_get(b, rt.g_arg_sp); w_i32_const(b, 0); w_i64_const(b, JS_UNDEF); w_call(b, rt.fn_call); w_return(b);
        w_end(b);
    }

    // 1. Check exotic [Symbol.toPrimitive] method!
    w_local_get(b, 0); w_i64_const(b, TAG_SYM | SYM_TO_PRIMITIVE);
    w_call(b, rt.fn_prop_get); w_local_set(b, 3);
    w_local_get(b, 3); w_i64_const(b, JS_UNDEF); w_i64_ne(b);
    w_local_get(b, 3); w_i64_const(b, JS_NULL); w_i64_ne(b); w_i32_and(b);
    w_if(b, WT_VOID);
        w_has_tag_local(b, 3, TAG_FN); w_i32_eqz(b);
        w_if(b, WT_VOID);
            w_i32_const(b, 1); w_push_static_str(b, wm, rt, m, "Symbol.toPrimitive is not a function");
            w_call(b, rt.fn_throw_err);
        w_end(b);
        w_local_get(b, 1); w_i32_const(b, 1); w_i32_eq(b);
        w_if(b, WT_I64); w_push_static_str(b, wm, rt, m, "number");
        w_else(b);
            w_local_get(b, 1); w_i32_const(b, 2); w_i32_eq(b);
            w_if(b, WT_I64); w_push_static_str(b, wm, rt, m, "string");
            w_else(b); w_push_static_str(b, wm, rt, m, "default");
            w_end(b);
        w_end(b);
        w_local_set(b, 5);
        w_global_get(b, rt.g_arg_sp); w_local_tee(b, 2);
        w_local_get(b, 5); w_i64_store(b, 0);
        w_local_get(b, 2); w_i32_const(b, 8); w_i32_add(b); w_global_set(b, rt.g_arg_sp);
        w_local_get(b, 3); w_local_get(b, 0); w_local_get(b, 2); w_i32_const(b, 1); w_i64_const(b, JS_UNDEF);
        w_call(b, rt.fn_call); w_local_set(b, 4);
        w_local_get(b, 2); w_global_set(b, rt.g_arg_sp);
        w_is_objlike_local(b, 4);
        w_if(b, WT_VOID);
            w_i32_const(b, 1); w_push_static_str(b, wm, rt, m, "Cannot convert object to primitive value");
            w_call(b, rt.fn_throw_err);
        w_end(b);
        w_local_get(b, 4); w_return(b);
    w_end(b);

    // 2. OrdinaryToPrimitive: hint == 2 ("string") tries toString then valueOf; else valueOf then toString.
    // First method name -> local 5
    w_local_get(b, 1); w_i32_const(b, 2); w_i32_eq(b);
    w_if(b, WT_I64); w_push_static_str_atom(b, wm, rt, m, ATOM_TO_STRING);
    w_else(b); w_push_static_str_atom(b, wm, rt, m, ATOM_VALUE_OF);
    w_end(b);
    w_local_set(b, 5);
    w_local_get(b, 0); w_local_get(b, 5); w_call(b, rt.fn_prop_get); w_local_set(b, 3);
    w_has_tag_local(b, 3, TAG_FN);
    w_if(b, WT_VOID);
        w_local_get(b, 3); w_local_get(b, 0); w_global_get(b, rt.g_arg_sp); w_i32_const(b, 0); w_i64_const(b, JS_UNDEF);
        w_call(b, rt.fn_call); w_local_set(b, 4);
        w_is_objlike_local(b, 4); w_i32_eqz(b);
        w_if(b, WT_VOID); w_local_get(b, 4); w_return(b); w_end(b);
    w_end(b);

    // Second method name -> local 5
    w_local_get(b, 1); w_i32_const(b, 2); w_i32_eq(b);
    w_if(b, WT_I64); w_push_static_str_atom(b, wm, rt, m, ATOM_VALUE_OF);
    w_else(b); w_push_static_str_atom(b, wm, rt, m, ATOM_TO_STRING);
    w_end(b);
    w_local_set(b, 5);
    w_local_get(b, 0); w_local_get(b, 5); w_call(b, rt.fn_prop_get); w_local_set(b, 3);
    w_has_tag_local(b, 3, TAG_FN);
    w_if(b, WT_VOID);
        w_local_get(b, 3); w_local_get(b, 0); w_global_get(b, rt.g_arg_sp); w_i32_const(b, 0); w_i64_const(b, JS_UNDEF);
        w_call(b, rt.fn_call); w_local_set(b, 4);
        w_is_objlike_local(b, 4); w_i32_eqz(b);
        w_if(b, WT_VOID); w_local_get(b, 4); w_return(b); w_end(b);
    w_end(b);

    w_i32_const(b, 1); w_push_static_str(b, wm, rt, m, "Cannot convert object to primitive value");
    w_call(b, rt.fn_throw_err);
    w_i64_const(b, JS_UNDEF);
    wm_set_func_body(wm, rt.fn_to_prim, 1, 3, 0, b[..]);
}

// rt_to_num(v: i64) -> f64: ECMAScript ToNumber.
fn emit_rt_to_num(wm: WasmModule&, rt: RtPlan&, m: Model&) {
    var b: u8[>..] = [];
    // param 0: v
    w_is_num_local(b, 0);
    w_if(b, WT_VOID); w_local_get(b, 0); w_f64_reinterpret_i64(b); w_return(b); w_end(b);
    // Objects convert via ToPrimitive(v, "number") first!
    w_is_objlike_local(b, 0);
    w_if(b, WT_VOID);
        w_local_get(b, 0); w_i32_const(b, 1); w_call(b, rt.fn_to_prim);
        w_call(b, rt.fn_to_num); w_return(b);
    w_end(b);
    w_local_get(b, 0); w_i64_const(b, JS_UNDEF); w_i64_eq(b);
    w_if(b, WT_VOID); w_f64_const(b, 0.0 / 0.0); w_return(b); w_end(b);
    w_local_get(b, 0); w_i64_const(b, JS_NULL); w_i64_eq(b);
    w_local_get(b, 0); w_i64_const(b, JS_FALSE); w_i64_eq(b); w_i32_or(b);
    w_if(b, WT_VOID); w_f64_const(b, 0.0); w_return(b); w_end(b);
    w_local_get(b, 0); w_i64_const(b, JS_TRUE); w_i64_eq(b);
    w_if(b, WT_VOID); w_f64_const(b, 1.0); w_return(b); w_end(b);
    w_has_tag_local(b, 0, TAG_STR);
    w_if(b, WT_VOID);
        w_local_get(b, 0); w_i32_wrap_i64(b); w_call(b, rt.fn_str_to_num); w_return(b);
    w_end(b);
    w_has_tag_local(b, 0, TAG_SYM);
    w_has_tag_local(b, 0, TAG_BIG); w_i32_or(b);
    w_if(b, WT_VOID);
        if rt.fn_throw_err >= 0 {
            w_i32_const(b, 1); // TypeError
            w_push_static_str(b, wm, rt, m, "Cannot convert Symbol or BigInt to a number");
            w_call(b, rt.fn_throw_err);
        }
        w_f64_const(b, 0.0 / 0.0); w_return(b);
    w_end(b);
    w_f64_const(b, 0.0 / 0.0);
    wm_set_func_body(wm, rt.fn_to_num, 0, 0, 0, b[..]);
}

// Fixed notation for binary64 magnitudes in [1e-6, 2^52). Let x=m/2^e
// where m includes the hidden bit. Except at powers of two, adjacent
// values have equal spacing. Find the shortest decimal in that interval.
fn short_fraction(b: u8[>..]&, powers: i64) {
    // 2 decimal places k, 3 numerator n, 4 significand m, 9 magnitude,
    // 5 binary shift t, 6 five=5^k, 7 residual r, 8 correction, 10 unit.
    w_local_get(b, 9); w_f64_const(b, 0.000001); w_f64_lt(b);
    w_if(b, WT_VOID); w_i32_const(b, 0); w_return(b); w_end(b);
    w_local_get(b, 9); w_i64_reinterpret_f64(b); w_i64_const(b, 4503599627370495); w_i64_and(b);
    w_local_tee(b, 4); w_i64_eqz(b);
    w_if(b, WT_VOID); w_i32_const(b, 0); w_return(b); w_end(b);
    w_local_get(b, 4); w_i64_const(b, 4503599627370496); w_i64_or(b); w_local_set(b, 4);

    // k=floor(e log10(2)). The fixed-point approximation has the same
    // floor for every e from 1 through 72. At most one integer fits the
    // scaled interval at k, and at least one must fit at k+1.
    w_i64_const(b, 1075); w_local_get(b, 9); w_i64_reinterpret_f64(b);
    w_i64_const(b, 52); w_i64_shr_u(b); w_i64_sub(b); w_local_tee(b, 5);
    w_i32_wrap_i64(b); w_i32_const(b, 1233); w_i32_mul(b); w_i32_const(b, 12); w_i32_shr_u(b); w_local_set(b, 2);
    w_local_get(b, 5); w_local_get(b, 2); w_i64_extend_i32_u(b); w_i64_sub(b); w_local_set(b, 5);
    w_local_get(b, 2); w_i32_const(b, 3); w_i32_shl(b); w_i64_load(b, powers); w_local_set(b, 6);
    w_i64_const(b, 1); w_local_get(b, 5); w_i64_shl(b); w_f64_convert_i64_u(b); w_local_set(b, 10);

    // x*10^k = m*5^k / 2^t. The product may be wide. Its difference
    // from n*2^t is smaller than 2^t (t <= 51), so the low word gives
    // the exact signed error. Correct double rounding at the midpoint.
    w_local_get(b, 4); w_f64_convert_i64_u(b); w_local_get(b, 6); w_f64_convert_i64_u(b); w_f64_mul(b);
    w_local_get(b, 10); w_f64_div(b); w_f64_nearest(b); w_i64_trunc_sat_f64_s(b); w_local_set(b, 3);
    w_local_get(b, 4); w_local_get(b, 6); w_i64_mul(b);
    w_local_get(b, 3); w_local_get(b, 5); w_i64_shl(b); w_i64_sub(b); w_local_tee(b, 7);
    w_f64_convert_i64_s(b); w_local_get(b, 10); w_f64_div(b); w_f64_nearest(b); w_i64_trunc_sat_f64_s(b); w_local_set(b, 8);
    w_local_get(b, 3); w_local_get(b, 8); w_i64_add(b); w_local_set(b, 3);
    w_local_get(b, 7); w_local_get(b, 8); w_local_get(b, 5); w_i64_shl(b); w_i64_sub(b); w_local_tee(b, 7);
    w_f64_convert_i64_s(b); w_f64_abs(b); w_f64_const(b, 2.0); w_f64_mul(b);
    w_local_get(b, 6); w_f64_convert_i64_u(b); w_f64_gt(b);
    w_if(b, WT_VOID);
        // 5^k is odd, so equality at the previous boundary was impossible.
        // 10*n is even, making ties-to-even on the remainder sufficient.
        w_local_get(b, 3); w_i64_const(b, 10); w_i64_mul(b);
        w_local_get(b, 7); w_f64_convert_i64_s(b); w_f64_const(b, 10.0); w_f64_mul(b);
        w_local_get(b, 10); w_f64_div(b); w_f64_nearest(b); w_i64_trunc_sat_f64_s(b);
        w_i64_add(b); w_local_set(b, 3);
        w_local_get(b, 2); w_i32_const(b, 1); w_i32_add(b); w_local_set(b, 2);
    w_else(b);
        // A shorter representation on a coarser grid must have
        // trailing zeros. Strip blocks first for short decimals.
        for group in [4, 1] {
            let divisor: i64 = if group == 4 { 10000 } else { 10 };
            w_block(b, WT_VOID); w_loop(b, WT_VOID);
                w_local_get(b, 2); w_i32_const(b, group); w_i32_lt_u(b); w_br_if(b, 1);
                w_local_get(b, 3); w_i64_const(b, divisor); w_i64_div_u(b); w_local_tee(b, 4);
                w_i64_const(b, divisor); w_i64_mul(b); w_local_get(b, 3); w_i64_ne(b); w_br_if(b, 1);
                w_local_get(b, 4); w_local_set(b, 3);
                w_local_get(b, 2); w_i32_const(b, group); w_i32_sub(b); w_local_set(b, 2);
                w_br(b, 0);
            w_end(b); w_end(b);
        }
    w_end(b);
}

// Write a short ordinary decimal backwards into caller-owned space.
// Return the first byte, or zero to request the full interval algorithm.
// No precision or exponential formatting requests use this helper.
fn emit_short_decimal(wm: WasmModule&, rt: RtPlan&) {
    let powers = rt_align8(rt.data_end);
    var table: u8[>..] = [];
    var power: i64 = 1;
    for i in 22 {
        for j in 8 { table.push(((power >> (8 * j)) & 255) as! u8); }
        power *= 5;
    }
    wm_add_data(wm, powers, table[..]); rt.data_end = powers + table.len;
    var b: u8[>..] = [];
    // 0 value, 1 end/cursor, 2 fractional digits, 3 significand,
    // 4 quotient, 9 magnitude. At most 22 places plus "-0.".
    w_local_get(b, 0); w_f64_abs(b); w_local_tee(b, 9);
    w_f64_const(b, 9007199254740991.0); w_f64_le(b); w_i32_eqz(b);
    w_if(b, WT_VOID); w_i32_const(b, 0); w_return(b); w_end(b);
    w_local_get(b, 9); w_f64_trunc(b); w_local_get(b, 9); w_f64_ne(b);
    w_if(b, WT_VOID);
        short_fraction(b, powers);
    w_else(b);
        w_local_get(b, 9); w_i64_trunc_sat_f64_s(b); w_local_set(b, 3);
    w_end(b);
    w_loop(b, WT_VOID);
        w_local_get(b, 3); w_i64_const(b, 10); w_i64_div_u(b); w_local_set(b, 4);
        w_local_get(b, 1); w_i32_const(b, 1); w_i32_sub(b); w_local_tee(b, 1);
        w_local_get(b, 3); w_i32_wrap_i64(b); w_local_get(b, 4); w_i32_wrap_i64(b);
        w_i32_const(b, 10); w_i32_mul(b); w_i32_sub(b); w_i32_const(b, '0'); w_i32_add(b); w_i32_store8(b, 0);
        w_local_get(b, 4); w_local_set(b, 3);
        w_local_get(b, 2);
        w_if(b, WT_VOID);
            w_local_get(b, 2); w_i32_const(b, 1); w_i32_sub(b); w_local_tee(b, 2); w_br_if(b, 1);
            w_local_get(b, 1); w_i32_const(b, 1); w_i32_sub(b); w_local_tee(b, 1);
            w_i32_const(b, '.'); w_i32_store8(b, 0); w_br(b, 1);
        w_end(b);
        w_local_get(b, 3); w_i64_eqz(b); w_i32_eqz(b); w_br_if(b, 0);
    w_end(b);
    w_local_get(b, 0); w_f64_const(b, 0.0); w_f64_lt(b);
    w_if(b, WT_VOID);
        w_local_get(b, 1); w_i32_const(b, 1); w_i32_sub(b); w_local_tee(b, 1);
        w_i32_const(b, '-'); w_i32_store8(b, 0);
    w_end(b);
    w_local_get(b, 1);
    wm_set_func_body(wm, rt.fn_short_decimal, 1, 6, 2, b[..]);
}

// The text of the whole number in local n, which is below 10^8. All digits
// are made at once: two halves of four, then pairs, then single ones.
fn w_whole_text(b: u8[>..]&, rt: const RtPlan&, n: i64, w: i64, v: i64, len: i64, ptr: i64, size: i64) {
    w_local_get(b, n); w_i32_const(b, 10); w_i32_lt_u(b);
    w_if(b, WT_VOID);
        w_local_get(b, n); w_i32_const(b, '0'); w_i32_add(b); w_local_set(b, n);
        w_char_str(b, rt, n, ptr); w_return(b);
    w_end(b);
    w_local_get(b, n); w_i32_const(b, 10000); w_i32_div_u(b); w_local_tee(b, len); w_i64_extend_i32_u(b);
    w_local_get(b, n); w_local_get(b, len); w_i32_const(b, 10000); w_i32_mul(b); w_i32_sub(b); w_i64_extend_i32_u(b);
    w_i64_const(b, 32); w_i64_shl(b); w_i64_or(b); w_local_tee(b, w);
    w_local_get(b, w); w_i64_const(b, 10486); w_i64_mul(b); w_i64_const(b, 20); w_i64_shr_u(b); w_i64_const(b, 0x7f0000007f); w_i64_and(b); w_local_tee(b, v);
    w_i64_const(b, 100); w_i64_mul(b); w_i64_sub(b); w_i64_const(b, 16); w_i64_shl(b); w_local_get(b, v); w_i64_or(b); w_local_tee(b, w);
    w_local_get(b, w); w_i64_const(b, 103); w_i64_mul(b); w_i64_const(b, 10); w_i64_shr_u(b); w_i64_const(b, 0x000f000f000f000f); w_i64_and(b); w_local_tee(b, v);
    w_i64_const(b, 10); w_i64_mul(b); w_i64_sub(b); w_i64_const(b, 8); w_i64_shl(b); w_local_get(b, v); w_i64_or(b); w_local_tee(b, w);
    // The first digit is the lowest byte. Shift leading zeros out.
    w_i64_ctz(b); w_i64_const(b, 56); w_i64_and(b); w_local_set(b, v);
    w_local_get(b, w); w_i64_const(b, 0x3030303030303030); w_i64_or(b); w_local_get(b, v); w_i64_shr_u(b); w_local_set(b, w);
    w_i32_const(b, 8); w_local_get(b, v); w_i32_wrap_i64(b); w_i32_const(b, 3); w_i32_shr_u(b); w_i32_sub(b); w_local_set(b, len);
    if rt.gc_idx > 0 {
        w_global_get(b, rt.g_run_limit); w_global_get(b, rt.g_run_ptr); w_local_tee(b, ptr); w_i32_sub(b); w_i32_const(b, 24); w_i32_ge_u(b);
        w_if(b, WT_VOID);
            w_local_get(b, ptr); w_i32_const(b, 24); w_i32_add(b); w_global_set(b, rt.g_run_ptr);
            w_local_get(b, ptr); w_i64_const(b, 24); w_i64_store(b, 0);
            w_local_get(b, ptr); w_local_get(b, len); w_i32_store(b, 8);
            w_local_get(b, ptr); w_local_get(b, len); w_i32_const(b, 3); w_i32_shl(b); w_i32_const(b, STR_FLAG_ASCII | STR_FLAG_JSON_CLEAN | STR_FLAG_UTF16_LEN); w_i32_or(b); w_i32_store(b, 12);
            w_local_get(b, ptr); w_local_get(b, w); w_i64_store(b, 16);
            w_i32_const(b, 24); w_local_set(b, size);
            w_gc_idx_range(b, rt, ptr, size, n, len);
            w_local_get(b, ptr); w_i32_const(b, 8); w_i32_add(b); w_i64_extend_i32_u(b); w_i64_const(b, TAG_STR); w_i64_or(b); w_return(b);
        w_end(b);
    }
    w_i32_const(b, MEM_NUM_BUF); w_local_get(b, w); w_i64_store(b, 0);
    w_i32_const(b, MEM_NUM_BUF); w_local_get(b, len); w_return_call(b, rt.fn_str_alloc);
}

// Shared decimal formatting for String(number) and Number methods.
fn emit_rt_num_to_str(wm: WasmModule&, rt: RtPlan&, m: Model&) {
    emit_short_decimal(wm, rt);
    var b: u8[>..] = [];
    w_local_get(b, 0); w_i32_trunc_sat_f64_u(b); w_local_tee(b, 1); w_f64_convert_i32_u(b); w_local_get(b, 0); w_f64_eq(b);
    w_local_get(b, 1); w_i32_const(b, 100000000); w_i32_lt_u(b); w_i32_and(b);
    w_if(b, WT_VOID); w_whole_text(b, rt, 1, 5, 6, 2, 3, 4); w_end(b);
    // Memoize only results from the immutable short string pool. A
    // collision there returns a heap string that GC or rewind may recycle.
    // The full binary64 key must match. Both signs of zero returned above.
    let cache = rt_align8(rt.data_end);
    let slots: i64 = 128;
    rt.data_end = cache + slots * 16;
    w_local_get(b, 0); w_i64_reinterpret_f64(b); w_local_tee(b, 5);
    w_i64_const(b, 0x517cc1b727220a95); w_i64_mul(b); w_i64_const(b, 53); w_i64_shr_u(b);
    w_i32_wrap_i64(b); w_i32_const(b, (slots - 1) * 16); w_i32_and(b); w_i32_const(b, cache); w_i32_add(b);
    w_local_tee(b, 2); w_i64_load(b, 0); w_local_get(b, 5); w_i64_eq(b);
    w_if(b, WT_VOID); w_local_get(b, 2); w_i64_load(b, 8); w_return(b); w_end(b);
    w_local_get(b, 0); w_i32_const(b, MEM_NUM_BUF + 64); w_call(b, rt.fn_short_decimal); w_local_tee(b, 1);
    w_if(b, WT_VOID);
        w_local_get(b, 1); w_i32_const(b, MEM_NUM_BUF + 64); w_local_get(b, 1); w_i32_sub(b);
        w_call(b, rt.fn_str_alloc); w_local_tee(b, 6); w_i32_wrap_i64(b); w_i32_const(b, cache); w_i32_lt_u(b);
        w_if(b, WT_VOID);
            w_local_get(b, 2); w_local_get(b, 5); w_i64_store(b, 0);
            w_local_get(b, 2); w_local_get(b, 6); w_i64_store(b, 8);
        w_end(b);
        w_local_get(b, 6); w_return(b);
    w_end(b);
    w_local_get(b, 0); w_i32_const(b, 0); w_i32_const(b, 0); w_call(b, rt.fn_num_format);
    wm_set_func_body(wm, rt.fn_num_to_str, 4, 2, 0, b[..]);
    b.clear();
    // 0 value, 1 precision (0 shortest, positive significant digits,
    // negative -(fraction digits+1)), 2 force exponential notation.
    // Save options before reusing 1 as the output cursor and 2 as sign.
    w_local_get(b, 1); w_local_set(b, 5);
    w_local_get(b, 2); w_local_set(b, 6);
    w_i32_const(b, 0); w_local_set(b, 2);
    // locals i32: 3=exp, 4=ndig, 7=i
    // locals i64: 8=iv, 9=tmp64
    // locals f64: 10=ax, 11=scaled
    // NaN
    w_local_get(b, 0); w_local_get(b, 0); w_f64_ne(b);
    w_if(b, WT_VOID); w_push_static_str(b, wm, rt, m, "NaN"); w_return(b); w_end(b);
    // Zero (+/-0 -> "0" for ordinary conversion)
    w_local_get(b, 0); w_f64_const(b, 0.0); w_f64_eq(b);
    w_local_get(b, 5); w_local_get(b, 6); w_i32_or(b); w_i32_eqz(b); w_i32_and(b);
    w_if(b, WT_VOID); w_push_static_str(b, wm, rt, m, "0"); w_return(b); w_end(b);
    // +/-Infinity
    w_local_get(b, 0); w_f64_const(b, 1.0 / 0.0); w_f64_eq(b);
    w_if(b, WT_VOID); w_push_static_str(b, wm, rt, m, "Infinity"); w_return(b); w_end(b);
    w_local_get(b, 0); w_f64_const(b, -1.0 / 0.0); w_f64_eq(b);
    w_if(b, WT_VOID); w_push_static_str(b, wm, rt, m, "-Infinity"); w_return(b); w_end(b);

    // Sign.
    w_local_get(b, 0); w_f64_const(b, 0.0); w_f64_lt(b);
    w_if(b, WT_VOID);
        w_i32_const(b, 1); w_local_set(b, 2);
        w_local_get(b, 0); w_f64_neg(b); w_local_set(b, 10);
    w_else(b);
        w_local_get(b, 0); w_local_set(b, 10);
    w_end(b);

    w_local_get(b, 10); w_f64_const(b, 0.0); w_f64_eq(b);
    w_if(b, WT_VOID);
        w_i32_const(b, MEM_TMP_BUF); w_i32_const(b, 48); w_i32_store8(b, 0);
        w_i32_const(b, 1); w_local_set(b, 4);
    w_else(b);
        // General floating-point formatting: normalize ax into [1.0, 10.0), track base-10 exponent `exp`.
        w_i32_const(b, 0); w_local_set(b, 3);
        w_local_get(b, 10); w_local_set(b, 11);
        w_block(b, WT_VOID);
        w_loop(b, WT_VOID);
            w_local_get(b, 11); w_f64_const(b, 1e16); w_f64_lt(b); w_br_if(b, 1);
            w_local_get(b, 11); w_f64_const(b, 1e16); w_f64_div(b); w_local_set(b, 11);
            w_local_get(b, 3); w_i32_const(b, 16); w_i32_add(b); w_local_set(b, 3);
            w_br(b, 0);
        w_end(b); w_end(b);
        w_block(b, WT_VOID);
        w_loop(b, WT_VOID);
            w_local_get(b, 11); w_f64_const(b, 10.0); w_f64_lt(b); w_br_if(b, 1);
            w_local_get(b, 11); w_f64_const(b, 10.0); w_f64_div(b); w_local_set(b, 11);
            w_local_get(b, 3); w_i32_const(b, 1); w_i32_add(b); w_local_set(b, 3);
            w_br(b, 0);
        w_end(b); w_end(b);
        w_block(b, WT_VOID);
        w_loop(b, WT_VOID);
            w_local_get(b, 11); w_f64_const(b, 1e-16); w_f64_ge(b); w_br_if(b, 1);
            w_local_get(b, 11); w_f64_const(b, 1e16); w_f64_mul(b); w_local_set(b, 11);
            w_local_get(b, 3); w_i32_const(b, 16); w_i32_sub(b); w_local_set(b, 3);
            w_br(b, 0);
        w_end(b); w_end(b);
        w_block(b, WT_VOID);
        w_loop(b, WT_VOID);
            w_local_get(b, 11); w_f64_const(b, 1.0); w_f64_ge(b); w_br_if(b, 1);
            w_local_get(b, 11); w_f64_const(b, 10.0); w_f64_mul(b); w_local_set(b, 11);
            w_local_get(b, 3); w_i32_const(b, 1); w_i32_sub(b); w_local_set(b, 3);
            w_br(b, 0);
        w_end(b); w_end(b);

        // Correct the estimate and generate the requested decimal digits.
        w_local_get(b, 10); w_i64_reinterpret_f64(b); w_local_get(b, 3); w_local_get(b, 5); w_call(b, rt.fn_decimal_digits);
        w_local_tee(b, 8); w_i32_wrap_i64(b); w_local_set(b, 4);
        w_local_get(b, 8); w_i64_const(b, 32); w_i64_shr_s(b); w_i32_wrap_i64(b); w_local_set(b, 3);

    w_end(b);
    // Pad zeros after a decimal carry or when the value itself is zero.
    w_local_get(b, 5);
    w_if(b, WT_VOID);
        w_local_get(b, 3); w_local_get(b, 5); w_i32_sub(b); w_local_get(b, 5);
        w_local_get(b, 5); w_i32_const(b, 0); w_i32_lt_s(b); w_select(b); w_local_set(b, 7);
        w_local_get(b, 7); w_local_get(b, 4); w_i32_gt_s(b);
        w_if(b, WT_VOID);
            w_i32_const(b, MEM_TMP_BUF); w_local_get(b, 4); w_i32_add(b); w_i32_const(b, 48);
            w_local_get(b, 7); w_local_get(b, 4); w_i32_sub(b); w_memory_fill(b);
            w_local_get(b, 7); w_local_set(b, 4);
        w_end(b);
    w_end(b);

    // Format into MEM_NUM_BUF starting at pos = MEM_NUM_BUF.
    w_i32_const(b, MEM_NUM_BUF); w_local_set(b, 1);
    w_local_get(b, 2);
    w_if(b, WT_VOID);
        w_local_get(b, 1); w_i32_const(b, 45); w_i32_store8(b, 0);
        w_local_get(b, 1); w_i32_const(b, 1); w_i32_add(b); w_local_set(b, 1);
    w_end(b);

    // toPrecision uses the requested precision as the upper exponent limit.
    w_local_get(b, 3); w_i32_const(b, -6); w_i32_ge_s(b);
    w_local_get(b, 3); w_local_get(b, 5); w_i32_const(b, 21); w_local_get(b, 5); w_select(b);
    w_i32_lt_s(b); w_i32_and(b);
    w_local_get(b, 5); w_i32_const(b, 0); w_i32_lt_s(b); w_i32_or(b);
    w_local_get(b, 6); w_i32_eqz(b); w_i32_and(b);
    w_if(b, WT_VOID);
        w_local_get(b, 3); w_i32_const(b, 0); w_i32_ge_s(b);
        w_if(b, WT_VOID);
            // exp >= 0: emit int digits (exp+1), then optional '.' + rest.
            w_i32_const(b, 0); w_local_set(b, 7);
            w_block(b, WT_VOID);
            w_loop(b, WT_VOID);
                w_local_get(b, 7); w_local_get(b, 3); w_i32_gt_s(b); w_br_if(b, 1);
                w_local_get(b, 1);
                w_local_get(b, 7); w_local_get(b, 4); w_i32_lt_s(b);
                w_if(b, WT_I32);
                    w_i32_const(b, MEM_TMP_BUF); w_local_get(b, 7); w_i32_add(b); w_i32_load8_u(b, 0);
                w_else(b);
                    w_i32_const(b, 48);
                w_end(b);
                w_i32_store8(b, 0);
                w_local_get(b, 1); w_i32_const(b, 1); w_i32_add(b); w_local_set(b, 1);
                w_local_get(b, 7); w_i32_const(b, 1); w_i32_add(b); w_local_set(b, 7);
                w_br(b, 0);
            w_end(b); w_end(b);
            w_local_get(b, 7); w_local_get(b, 4); w_i32_lt_s(b);
            w_if(b, WT_VOID);
                w_local_get(b, 1); w_i32_const(b, 46); w_i32_store8(b, 0);
                w_local_get(b, 1); w_i32_const(b, 1); w_i32_add(b); w_local_set(b, 1);
                w_block(b, WT_VOID);
                w_loop(b, WT_VOID);
                    w_local_get(b, 7); w_local_get(b, 4); w_i32_ge_s(b); w_br_if(b, 1);
                    w_local_get(b, 1);
                    w_i32_const(b, MEM_TMP_BUF); w_local_get(b, 7); w_i32_add(b); w_i32_load8_u(b, 0);
                    w_i32_store8(b, 0);
                    w_local_get(b, 1); w_i32_const(b, 1); w_i32_add(b); w_local_set(b, 1);
                    w_local_get(b, 7); w_i32_const(b, 1); w_i32_add(b); w_local_set(b, 7);
                    w_br(b, 0);
                w_end(b); w_end(b);
            w_end(b);
        w_else(b);
            // -6 <= exp < 0: "0." + (-exp - 1) zeros + digits
            w_local_get(b, 1); w_i32_const(b, 48); w_i32_store8(b, 0);
            w_local_get(b, 1); w_i32_const(b, 46); w_i32_store8(b, 1);
            w_local_get(b, 1); w_i32_const(b, 2); w_i32_add(b); w_local_set(b, 1);
            w_i32_const(b, -1); w_local_get(b, 3); w_i32_sub(b); w_local_set(b, 7);
            w_block(b, WT_VOID);
            w_loop(b, WT_VOID);
                w_local_get(b, 7); w_i32_const(b, 0); w_i32_le_s(b); w_br_if(b, 1);
                w_local_get(b, 1); w_i32_const(b, 48); w_i32_store8(b, 0);
                w_local_get(b, 1); w_i32_const(b, 1); w_i32_add(b); w_local_set(b, 1);
                w_local_get(b, 7); w_i32_const(b, 1); w_i32_sub(b); w_local_set(b, 7);
                w_br(b, 0);
            w_end(b); w_end(b);
            w_i32_const(b, 0); w_local_set(b, 7);
            w_block(b, WT_VOID);
            w_loop(b, WT_VOID);
                w_local_get(b, 7); w_local_get(b, 4); w_i32_ge_s(b); w_br_if(b, 1);
                w_local_get(b, 1);
                w_i32_const(b, MEM_TMP_BUF); w_local_get(b, 7); w_i32_add(b); w_i32_load8_u(b, 0);
                w_i32_store8(b, 0);
                w_local_get(b, 1); w_i32_const(b, 1); w_i32_add(b); w_local_set(b, 1);
                w_local_get(b, 7); w_i32_const(b, 1); w_i32_add(b); w_local_set(b, 7);
                w_br(b, 0);
            w_end(b); w_end(b);
        w_end(b);
    w_else(b);
        // Scientific notation: d0 [. d1..] e[+-]exp
        w_local_get(b, 1); w_i32_const(b, MEM_TMP_BUF); w_i32_load8_u(b, 0); w_i32_store8(b, 0);
        w_local_get(b, 1); w_i32_const(b, 1); w_i32_add(b); w_local_set(b, 1);
        w_local_get(b, 4); w_i32_const(b, 1); w_i32_gt_s(b);
        w_if(b, WT_VOID);
            w_local_get(b, 1); w_i32_const(b, 46); w_i32_store8(b, 0);
            w_local_get(b, 1); w_i32_const(b, 1); w_i32_add(b); w_local_set(b, 1);
            w_i32_const(b, 1); w_local_set(b, 7);
            w_block(b, WT_VOID);
            w_loop(b, WT_VOID);
                w_local_get(b, 7); w_local_get(b, 4); w_i32_ge_s(b); w_br_if(b, 1);
                w_local_get(b, 1);
                w_i32_const(b, MEM_TMP_BUF); w_local_get(b, 7); w_i32_add(b); w_i32_load8_u(b, 0);
                w_i32_store8(b, 0);
                w_local_get(b, 1); w_i32_const(b, 1); w_i32_add(b); w_local_set(b, 1);
                w_local_get(b, 7); w_i32_const(b, 1); w_i32_add(b); w_local_set(b, 7);
                w_br(b, 0);
            w_end(b); w_end(b);
        w_end(b);
        w_local_get(b, 1); w_i32_const(b, 101); w_i32_store8(b, 0); // 'e'
        w_local_get(b, 1); w_i32_const(b, 1); w_i32_add(b); w_local_set(b, 1);
        w_local_get(b, 3); w_i32_const(b, 0); w_i32_lt_s(b);
        w_if(b, WT_VOID);
            w_local_get(b, 1); w_i32_const(b, 45); w_i32_store8(b, 0);
            w_i32_const(b, 0); w_local_get(b, 3); w_i32_sub(b); w_local_set(b, 3);
        w_else(b);
            w_local_get(b, 1); w_i32_const(b, 43); w_i32_store8(b, 0);
        w_end(b);
        w_local_get(b, 1); w_i32_const(b, 1); w_i32_add(b); w_local_set(b, 1);
        // Format positive exponent digits via reverse into MEM_TMP_BUF+32..
        w_i32_const(b, MEM_TMP_BUF + 48); w_local_set(b, 6);
        w_block(b, WT_VOID);
        w_loop(b, WT_VOID);
            w_local_get(b, 6); w_i32_const(b, 1); w_i32_sub(b); w_local_set(b, 6);
            w_local_get(b, 6); w_local_get(b, 3); w_i32_const(b, 10); w_i32_rem_u(b);
            w_i32_const(b, 48); w_i32_add(b); w_i32_store8(b, 0);
            w_local_get(b, 3); w_i32_const(b, 10); w_i32_div_u(b); w_local_set(b, 3);
            w_local_get(b, 3); w_i32_eqz(b); w_br_if(b, 1);
            w_br(b, 0);
        w_end(b); w_end(b);
        w_block(b, WT_VOID);
        w_loop(b, WT_VOID);
            w_local_get(b, 6); w_i32_const(b, MEM_TMP_BUF + 48); w_i32_ge_u(b); w_br_if(b, 1);
            w_local_get(b, 1); w_local_get(b, 6); w_i32_load8_u(b, 0); w_i32_store8(b, 0);
            w_local_get(b, 1); w_i32_const(b, 1); w_i32_add(b); w_local_set(b, 1);
            w_local_get(b, 6); w_i32_const(b, 1); w_i32_add(b); w_local_set(b, 6);
            w_br(b, 0);
        w_end(b); w_end(b);
    w_end(b);

    w_i32_const(b, MEM_NUM_BUF);
    w_local_get(b, 1); w_i32_const(b, MEM_NUM_BUF); w_i32_sub(b);
    w_call(b, rt.fn_str_alloc);
    wm_set_func_body(wm, rt.fn_num_format, 5, 2, 2, b[..]);

    // rt_num_to_radix(val: f64, radix: i32) -> i64 (TAG_STR) for finite non-base-10 radix in [2..36].
    // Uses static BSS scratch (2304 B, 0 bytes in Wasm, immune to GC) so base-2 outputs up to 1077 B
    // (e.g. -5e-324, Number.MAX_VALUE) never overflow MEM_NUM_BUF and match V8 DoubleToRadixCString!
    let rbuf = rt_align8(rt.data_end);
    let rmid = rbuf + 1152;
    rt.data_end = rbuf + 2304;
    b.clear();
    // params: 0=val(f64), 1=radix(i32)
    // extra i32 (6): 2=neg, 3=int_ptr, 4=frac_ptr, 5=digit, 6=max_char, 7=tmp_i32
    // extra i64 (1): 8=bits
    // extra f64 (5): 9=integer, 10=fraction, 11=delta, 12=fradix, 13=rem
    w_local_get(b, 0); w_f64_const(b, 0.0); w_f64_eq(b);
    w_if(b, WT_VOID); w_push_static_str(b, wm, rt, m, "0"); w_return(b); w_end(b);
    w_local_get(b, 0); w_f64_const(b, 0.0); w_f64_lt(b);
    w_if(b, WT_VOID);
        w_i32_const(b, 1); w_local_set(b, 2);
        w_local_get(b, 0); w_f64_neg(b); w_local_set(b, 0);
    w_end(b);
    w_local_get(b, 1); w_f64_convert_i32_u(b); w_local_set(b, 12);
    w_local_get(b, 0); w_f64_floor(b); w_local_tee(b, 9);
    w_local_get(b, 0); w_local_get(b, 9); w_f64_sub(b); w_local_set(b, 10);
    w_drop(b);
    // delta = max(5e-324, 0.5 * (nextDouble(val) - val))
    w_local_get(b, 0); w_i64_reinterpret_f64(b); w_i64_const(b, 1); w_i64_add(b); w_f64_reinterpret_i64(b);
    w_local_get(b, 0); w_f64_sub(b); w_f64_const(b, 0.5); w_f64_mul(b); w_local_tee(b, 11);
    w_i64_const(b, 1); w_f64_reinterpret_i64(b); w_f64_lt(b);
    w_if(b, WT_VOID); w_i64_const(b, 1); w_f64_reinterpret_i64(b); w_local_set(b, 11); w_end(b);
    w_i32_const(b, rmid); w_local_tee(b, 3); w_local_set(b, 4);
    w_local_get(b, 1); w_i32_const(b, 10); w_i32_le_u(b);
    w_if(b, WT_I32); w_local_get(b, 1); w_i32_const(b, 47); w_i32_add(b);
    w_else(b); w_local_get(b, 1); w_i32_const(b, 86); w_i32_add(b); w_end(b);
    w_local_set(b, 6);
    // Fractional part (forwards from rmid: '.' at rmid, digits at rmid+1..frac_ptr).
    w_local_get(b, 10); w_local_get(b, 11); w_f64_ge(b);
    w_if(b, WT_VOID);
        w_local_get(b, 4); w_i32_const(b, 46); w_i32_store8(b, 0);
        w_local_get(b, 4); w_i32_const(b, 1); w_i32_add(b); w_local_set(b, 4);
        w_block(b, WT_VOID); w_loop(b, WT_VOID);
            w_local_get(b, 10); w_local_get(b, 12); w_f64_mul(b); w_local_tee(b, 10);
            w_i32_trunc_sat_f64_u(b); w_local_set(b, 5);
            w_local_get(b, 11); w_local_get(b, 12); w_f64_mul(b); w_local_set(b, 11);
            w_local_get(b, 4);
            w_local_get(b, 5); w_local_get(b, 5); w_i32_const(b, 10); w_i32_lt_u(b);
            w_if(b, WT_I32); w_i32_const(b, 48); w_else(b); w_i32_const(b, 87); w_end(b);
            w_i32_add(b); w_i32_store8(b, 0);
            w_local_get(b, 4); w_i32_const(b, 1); w_i32_add(b); w_local_set(b, 4);
            w_local_get(b, 10); w_local_get(b, 5); w_f64_convert_i32_u(b); w_f64_sub(b); w_local_set(b, 10);
            // Round half-to-even when fraction + delta > 1.0
            w_local_get(b, 10); w_f64_const(b, 0.5); w_f64_gt(b);
            w_local_get(b, 10); w_f64_const(b, 0.5); w_f64_eq(b);
            w_local_get(b, 5); w_i32_const(b, 1); w_i32_and(b); w_i32_and(b);
            w_i32_or(b);
            w_local_get(b, 10); w_local_get(b, 11); w_f64_add(b); w_f64_const(b, 1.0); w_f64_gt(b);
            w_i32_and(b);
            w_if(b, WT_VOID);
                w_block(b, WT_VOID); w_loop(b, WT_VOID);
                    w_local_get(b, 4); w_i32_const(b, 1); w_i32_sub(b); w_local_tee(b, 4);
                    w_i32_const(b, rmid); w_i32_eq(b);
                    w_if(b, WT_VOID);
                        w_local_get(b, 9); w_f64_const(b, 1.0); w_f64_add(b); w_local_set(b, 9);
                        w_br(b, 2);
                    w_end(b);
                    w_local_get(b, 4); w_i32_load8_u(b, 0); w_local_tee(b, 7);
                    w_local_get(b, 6); w_i32_ne(b);
                    w_if(b, WT_VOID);
                        w_local_get(b, 4);
                        w_local_get(b, 7); w_i32_const(b, 57); w_i32_eq(b);
                        w_if(b, WT_I32); w_i32_const(b, 97);
                        w_else(b); w_local_get(b, 7); w_i32_const(b, 1); w_i32_add(b); w_end(b);
                        w_i32_store8(b, 0);
                        w_local_get(b, 4); w_i32_const(b, 1); w_i32_add(b); w_local_set(b, 4);
                        w_br(b, 2);
                    w_end(b);
                    w_br(b, 0);
                w_end(b); w_end(b);
                w_br(b, 2);
            w_end(b);
            w_local_get(b, 10); w_local_get(b, 11); w_f64_lt(b);
            w_local_get(b, 4); w_i32_const(b, rbuf + 2300); w_i32_ge_u(b); w_i32_or(b);
            w_br_if(b, 1);
            w_br(b, 0);
        w_end(b); w_end(b);
    w_end(b);
    // Integer part (backwards from rmid): trailing '0's while integer/radix >= 2^53, then exact fmod.
    w_block(b, WT_VOID); w_loop(b, WT_VOID);
        w_local_get(b, 9); w_local_get(b, 12); w_f64_div(b); w_local_tee(b, 13);
        w_f64_const(b, 9007199254740992.0); w_f64_ge(b); w_i32_eqz(b); w_br_if(b, 1);
        w_local_get(b, 13); w_local_set(b, 9);
        w_local_get(b, 3); w_i32_const(b, rbuf + 8); w_i32_gt_u(b);
        w_if(b, WT_VOID);
            w_local_get(b, 3); w_i32_const(b, 1); w_i32_sub(b); w_local_tee(b, 3);
            w_i32_const(b, 48); w_i32_store8(b, 0);
        w_end(b);
        w_br(b, 0);
    w_end(b); w_end(b);
    w_block(b, WT_VOID); w_loop(b, WT_VOID);
        w_local_get(b, 9); w_local_get(b, 12); w_call(b, rt.fn_fmod_f64); w_local_tee(b, 13);
        w_i32_trunc_sat_f64_u(b); w_local_set(b, 5);
        w_local_get(b, 3); w_i32_const(b, rbuf + 8); w_i32_gt_u(b);
        w_if(b, WT_VOID);
            w_local_get(b, 3); w_i32_const(b, 1); w_i32_sub(b); w_local_tee(b, 3);
            w_local_get(b, 5); w_local_get(b, 5); w_i32_const(b, 10); w_i32_lt_u(b);
            w_if(b, WT_I32); w_i32_const(b, 48); w_else(b); w_i32_const(b, 87); w_end(b);
            w_i32_add(b); w_i32_store8(b, 0);
        w_end(b);
        w_local_get(b, 9); w_local_get(b, 13); w_f64_sub(b); w_local_get(b, 12); w_f64_div(b); w_local_tee(b, 9);
        w_f64_const(b, 0.0); w_f64_gt(b); w_i32_eqz(b); w_br_if(b, 1);
        w_br(b, 0);
    w_end(b); w_end(b);
    w_local_get(b, 2);
    w_if(b, WT_VOID);
        w_local_get(b, 3); w_i32_const(b, 1); w_i32_sub(b); w_local_tee(b, 3);
        w_i32_const(b, 45); w_i32_store8(b, 0);
    w_end(b);
    w_local_get(b, 3);
    w_local_get(b, 4); w_local_get(b, 3); w_i32_sub(b);
    w_call(b, rt.fn_str_alloc);
    wm_set_func_body(wm, rt.fn_num_to_radix, 6, 1, 5, b[..]);
}

// rt_to_str(v: i64) -> i64 (TAG_STR).
fn emit_rt_to_str(wm: WasmModule&, rt: RtPlan&, m: Model&) {
    var b: u8[>..] = [];
    // param 0: v; locals i32: 1=ptr, 2=len, 3=i; locals i64: 4=acc, 5=item
    w_has_tag_local(b, 0, TAG_STR);
    w_if(b, WT_VOID); w_local_get(b, 0); w_return(b); w_end(b);
    w_is_num_local(b, 0);
    w_if(b, WT_VOID);
        w_local_get(b, 0); w_f64_reinterpret_i64(b); w_call(b, rt.fn_num_to_str); w_return(b);
    w_end(b);
    w_local_get(b, 0); w_i64_const(b, JS_UNDEF); w_i64_eq(b);
    w_if(b, WT_VOID); w_push_static_str(b, wm, rt, m, "undefined"); w_return(b); w_end(b);
    w_local_get(b, 0); w_i64_const(b, JS_NULL); w_i64_eq(b);
    w_if(b, WT_VOID); w_push_static_str(b, wm, rt, m, "null"); w_return(b); w_end(b);
    w_local_get(b, 0); w_i64_const(b, JS_TRUE); w_i64_eq(b);
    w_if(b, WT_VOID); w_push_static_str(b, wm, rt, m, "true"); w_return(b); w_end(b);
    w_local_get(b, 0); w_i64_const(b, JS_FALSE); w_i64_eq(b);
    w_if(b, WT_VOID); w_push_static_str(b, wm, rt, m, "false"); w_return(b); w_end(b);
    w_has_tag_local(b, 0, TAG_BIG);
    w_if(b, WT_VOID);
        if rt.fn_bigint_to_str >= 0 {
            w_big_ptr(b, 0); w_i32_const(b, 10); w_call(b, rt.fn_bigint_to_str); w_return(b);
        }
        w_push_static_str(b, wm, rt, m, "0"); w_return(b);
    w_end(b);
    w_has_tag_local(b, 0, TAG_SYM);
    w_if(b, WT_VOID);
        w_global_get(b, rt.g_sym_desc); w_local_get(b, 0); w_call(b, rt.fn_prop_find_own); w_local_tee(b, 1);
        w_if(b, WT_VOID);
            w_local_get(b, 1); w_i64_load(b, 8); w_local_set(b, 5);
            w_has_tag_local(b, 5, TAG_STR);
            w_if(b, WT_VOID);
                w_push_static_str(b, wm, rt, m, "Symbol("); w_local_get(b, 5); w_call(b, rt.fn_str_concat);
                w_push_static_str(b, wm, rt, m, ")"); w_call(b, rt.fn_str_concat); w_return(b);
            w_end(b);
        w_end(b);
        w_push_static_str(b, wm, rt, m, "Symbol()"); w_return(b);
    w_end(b);
    if rt.fn_prop_get >= 0 {
        w_is_objlike_local(b, 0);
        w_if(b, WT_VOID);
            // OrdinaryToPrimitive must try valueOf if toString is absent or
            // returns an object. Preserve the string hint for @@toPrimitive.
            w_local_get(b, 0); w_i32_const(b, 2); w_call(b, rt.fn_to_prim);
            // Only a direct Symbol may use the descriptive conversion
            // in String(symbol) or a host diagnostic. A Symbol produced
            // by an object's conversion always makes ToString abrupt.
            w_local_set(b, 0); w_has_tag_local(b, 0, TAG_SYM);
            w_if(b, WT_VOID);
                w_i32_const(b, 1); w_push_static_str(b, wm, rt, m, "Cannot convert a Symbol value to a string");
                w_call(b, rt.fn_throw_err);
            w_end(b);
            w_local_get(b, 0); w_call(b, rt.fn_to_str); w_return(b);
        w_end(b);
    }
    w_push_static_str(b, wm, rt, m, "[object Object]");
    wm_set_func_body(wm, rt.fn_to_str, 3, 2, 0, b[..]);
}

// rt_print_val(v: i64) -> void: prints stringified value via WASI fd_write (no newline).
fn emit_rt_print_val(wm: WasmModule&, rt: const RtPlan&) {
    var b: u8[>..] = [];
    // param 0: v; local 1 (i32): ptr
    w_local_get(b, 0); w_call(b, rt.fn_to_str); w_i32_wrap_i64(b); w_local_tee(b, 1);
    w_i32_const(b, 8); w_i32_add(b);
    w_local_get(b, 1); w_i32_load(b, 0);
    w_call(b, rt.fn_write_bytes);
    wm_set_func_body(wm, rt.fn_print_val, 1, 0, 0, b[..]);
}

// rt_typeof(v: i64) -> i64 (TAG_STR).
fn emit_rt_typeof(wm: WasmModule&, rt: RtPlan&, m: Model&) {
    var b: u8[>..] = [];
    w_is_num_local(b, 0);
    w_if(b, WT_VOID); w_push_static_str(b, wm, rt, m, "number"); w_return(b); w_end(b);
    w_local_get(b, 0); w_i64_const(b, JS_UNDEF); w_i64_eq(b);
    w_if(b, WT_VOID); w_push_static_str(b, wm, rt, m, "undefined"); w_return(b); w_end(b);
    w_local_get(b, 0); w_i64_const(b, JS_NULL); w_i64_eq(b);
    w_if(b, WT_VOID); w_push_static_str(b, wm, rt, m, "object"); w_return(b); w_end(b);
    w_local_get(b, 0); w_i64_const(b, JS_FALSE); w_i64_eq(b);
    w_local_get(b, 0); w_i64_const(b, JS_TRUE); w_i64_eq(b); w_i32_or(b);
    w_if(b, WT_VOID); w_push_static_str(b, wm, rt, m, "boolean"); w_return(b); w_end(b);
    w_has_tag_local(b, 0, TAG_STR);
    w_if(b, WT_VOID); w_push_static_str(b, wm, rt, m, "string"); w_return(b); w_end(b);
    if rt.test_host {
        w_is_html_dda(b, 0); w_if(b, WT_VOID); w_push_static_str(b, wm, rt, m, "undefined"); w_return(b); w_end(b);
    }
    w_has_tag_local(b, 0, TAG_FN);
    w_if(b, WT_VOID); w_push_static_str(b, wm, rt, m, "function"); w_return(b); w_end(b);
    w_has_tag_local(b, 0, TAG_SYM);
    w_if(b, WT_VOID); w_push_static_str(b, wm, rt, m, "symbol"); w_return(b); w_end(b);
    w_has_tag_local(b, 0, TAG_BIG);
    w_if(b, WT_VOID); w_push_static_str(b, wm, rt, m, "bigint"); w_return(b); w_end(b);
    w_push_static_str(b, wm, rt, m, "object");
    wm_set_func_body(wm, rt.fn_typeof, 0, 0, 0, b[..]);
}

// Pure-Wasm IEEE-754 math helpers: fmod, exp, log, pow, sin, cos, atan!
fn emit_rt_fmod_f64(wm: WasmModule&, rt: const RtPlan&) {
    var b: u8[>..] = [];
    // Work on magnitudes and restore the dividend sign, including -0.
    w_local_get(b, 0); w_f64_abs(b); w_local_set(b, 2);
    w_local_get(b, 1); w_f64_abs(b); w_local_set(b, 3);
    w_local_get(b, 2); w_f64_const(b, 1.0 / 0.0); w_f64_lt(b);
    w_local_get(b, 3); w_f64_const(b, 0.0); w_f64_gt(b); w_i32_and(b); w_i32_eqz(b);
    w_if(b, WT_VOID); w_f64_const(b, 0.0 / 0.0); w_return(b); w_end(b);
    w_local_get(b, 2); w_local_get(b, 3); w_f64_lt(b);
    w_if(b, WT_VOID); w_local_get(b, 0); w_return(b); w_end(b);

    // Integer operands are common, including ToInt32 modulo 2^32.
    w_local_get(b, 2); w_f64_const(b, 18446744073709551616.0); w_f64_lt(b);
    for j in 2 {
        w_local_get(b, 2 + j); w_f64_trunc(b); w_local_get(b, 2 + j); w_f64_eq(b); w_i32_and(b);
    }
    w_if(b, WT_F64);
        w_local_get(b, 2); w_f64_const(b, 4294967296.0); w_f64_lt(b);
        w_if(b, WT_F64);
            w_local_get(b, 2); w_i32_trunc_sat_f64_u(b);
            w_local_get(b, 3); w_i32_trunc_sat_f64_u(b);
            w_i32_rem_u(b); w_f64_convert_i32_u(b);
        w_else(b);
            w_local_get(b, 2); w_i64_trunc_sat_f64_u(b); w_local_get(b, 3); w_i64_trunc_sat_f64_u(b);
            w_i64_rem_u(b); w_f64_convert_i64_u(b);
        w_end(b);
    w_else(b);
        // Binary long division keeps each subtraction exact. Computing
        // trunc(x/y)*y would lose low bits or overflow for tiny divisors.
        w_local_get(b, 3); w_local_set(b, 4);
        w_block(b, WT_VOID); w_loop(b, WT_VOID);
            w_local_get(b, 4); w_f64_const(b, 2.0); w_f64_mul(b); w_local_get(b, 2); w_f64_gt(b); w_br_if(b, 1);
            w_local_get(b, 4); w_f64_const(b, 2.0); w_f64_mul(b); w_local_set(b, 4); w_br(b, 0);
        w_end(b); w_end(b);
        w_block(b, WT_VOID); w_loop(b, WT_VOID);
            w_local_get(b, 2); w_local_get(b, 4); w_f64_ge(b);
            w_if(b, WT_VOID); w_local_get(b, 2); w_local_get(b, 4); w_f64_sub(b); w_local_set(b, 2); w_end(b);
            w_local_get(b, 4); w_local_get(b, 3); w_f64_eq(b); w_br_if(b, 1);
            w_local_get(b, 4); w_f64_const(b, 0.5); w_f64_mul(b); w_local_set(b, 4); w_br(b, 0);
        w_end(b); w_end(b);
        w_local_get(b, 2);
    w_end(b);
    w_local_get(b, 0); w_f64_copysign(b);
    wm_set_func_body(wm, rt.fn_fmod_f64, 0, 0, 3, b[..]);
}

fn emit_rt_exp_f64(wm: WasmModule&, rt: const RtPlan&) {
    var b: u8[>..] = [];
    // param 0: x; locals i32: 1=k; locals f64: 2=r, 3=term, 4=sum, 5=scale
    // Range reduction: x = k*ln(2) + r, |r| <= ln(2)/2; Taylor series for exp(r); scale by 2^k via bit manipulation!
    w_local_get(b, 0); w_local_get(b, 0); w_f64_ne(b);
    w_if(b, WT_VOID); w_f64_const(b, 0.0 / 0.0); w_return(b); w_end(b);
    w_local_get(b, 0); w_f64_const(b, 709.782712893384); w_f64_gt(b);
    w_if(b, WT_VOID); w_f64_const(b, 1.0 / 0.0); w_return(b); w_end(b);
    w_local_get(b, 0); w_f64_const(b, -745.1332191019412); w_f64_lt(b);
    w_if(b, WT_VOID); w_f64_const(b, 0.0); w_return(b); w_end(b);
    w_local_get(b, 0); w_f64_const(b, 1.4426950408889634); w_f64_mul(b); w_f64_nearest(b); w_i32_trunc_sat_f64_s(b); w_local_set(b, 1);
    // Split ln(2) so the product with the high part is exact.
    w_local_get(b, 0); w_local_get(b, 1); w_f64_convert_i32_s(b);
    w_f64_const(b, 0.6931471803691238); w_f64_mul(b); w_f64_sub(b); w_local_tee(b, 3);
    w_local_get(b, 1); w_f64_convert_i32_s(b); w_f64_const(b, 1.9082149292705877e-10);
    w_f64_mul(b); w_local_tee(b, 5); w_f64_sub(b); w_local_set(b, 2);
    // Keep 1 + high and its rounding residual separate from the
    // quadratic tail. Fold the low part of k*log(2) into that tail.
    w_f64_const(b, 1.0); w_local_get(b, 3); w_f64_add(b); w_local_tee(b, 4);
    w_local_get(b, 3); w_local_get(b, 4); w_f64_const(b, 1.0); w_f64_sub(b); w_f64_sub(b);
    w_local_get(b, 5); w_f64_sub(b);
    w_f64_const(b, 1.0);
    for j in 12 {
        w_local_get(b, 2); w_f64_mul(b); w_f64_const(b, 14 - j); w_f64_div(b);
        w_f64_const(b, 1.0); w_f64_add(b);
    }
    w_local_get(b, 2); w_local_get(b, 2); w_f64_mul(b); w_f64_mul(b);
    w_f64_const(b, 0.5); w_f64_mul(b); w_f64_add(b); w_f64_add(b);
    w_local_set(b, 4);
    w_local_get(b, 1); w_i32_const(b, 1024); w_i32_eq(b);
    w_if(b, WT_VOID);
        w_local_get(b, 4); w_f64_const(b, 2.0); w_f64_mul(b); w_local_set(b, 4);
        w_i32_const(b, 1023); w_local_set(b, 1);
    w_end(b);
    // Scale by 2^k (split if k < -1022).
    w_local_get(b, 1); w_i32_const(b, -1022); w_i32_lt_s(b);
    w_if(b, WT_VOID);
        w_local_get(b, 4); w_f64_const(b, 2.2250738585072014e-308); w_f64_mul(b); w_local_set(b, 4);
        w_local_get(b, 1); w_i32_const(b, 1022); w_i32_add(b); w_local_set(b, 1);
    w_end(b);
    w_local_get(b, 1); w_i32_const(b, 1023); w_i32_add(b); w_i64_extend_i32_u(b);
    w_i64_const(b, 52); w_i64_shl(b); w_f64_reinterpret_i64(b);
    w_local_get(b, 4); w_f64_mul(b);
    wm_set_func_body(wm, rt.fn_exp_f64, 1, 0, 4, b[..]);
}

fn emit_rt_log_f64(wm: WasmModule&, rt: const RtPlan&, base: i64, fid: i64) {
    var b: u8[>..] = [];
    // param 0: x; locals i32: 1=e; locals i64: 2=bits; locals f64: 3=m, 4=y, 5=y2, 6=m-1
    w_local_get(b, 0); w_f64_const(b, 0.0); w_f64_lt(b);
    w_if(b, WT_VOID); w_f64_const(b, 0.0 / 0.0); w_return(b); w_end(b);
    w_local_get(b, 0); w_f64_const(b, 0.0); w_f64_eq(b);
    w_if(b, WT_VOID); w_f64_const(b, -1.0 / 0.0); w_return(b); w_end(b);
    w_local_get(b, 0); w_f64_const(b, 1.0 / 0.0); w_f64_eq(b);
    w_if(b, WT_VOID); w_f64_const(b, 1.0 / 0.0); w_return(b); w_end(b);
    w_local_get(b, 0); w_local_get(b, 0); w_f64_ne(b);
    w_if(b, WT_VOID); w_f64_const(b, 0.0 / 0.0); w_return(b); w_end(b);

    // Scale subnormals first, then compensate their exponent.
    w_local_get(b, 0); w_f64_const(b, 2.2250738585072014e-308); w_f64_lt(b);
    w_if(b, WT_VOID);
        w_local_get(b, 0); w_f64_const(b, 4503599627370496.0); w_f64_mul(b); w_local_set(b, 0);
        w_i32_const(b, -52); w_local_set(b, 1);
    w_end(b);
    // Extract exponent & normalize mantissa to [sqrt(0.5), sqrt(2)].
    w_local_get(b, 0); w_i64_reinterpret_f64(b); w_local_tee(b, 2);
    w_i64_const(b, 52); w_i64_shr_u(b); w_i32_wrap_i64(b); w_i32_const(b, 1023); w_i32_sub(b); w_local_get(b, 1); w_i32_add(b); w_local_set(b, 1);
    w_local_get(b, 2); w_i64_const(b, 4503599627370495); w_i64_and(b);
    w_i64_const(b, 4607182418800017408); w_i64_or(b); // exponent = 1023 -> [1, 2)
    w_f64_reinterpret_i64(b); w_local_tee(b, 3);
    w_f64_const(b, 1.4142135623730951); w_f64_gt(b);
    w_if(b, WT_VOID);
        w_local_get(b, 3); w_f64_const(b, 0.5); w_f64_mul(b); w_local_set(b, 3);
        w_local_get(b, 1); w_i32_const(b, 1); w_i32_add(b); w_local_set(b, 1);
    w_end(b);
    // y = (m - 1) / (m + 1); ln(m) = 2 * (y + y^3/3 + y^5/5 + ...)
    w_local_get(b, 3); w_f64_const(b, 1.0); w_f64_sub(b);
    w_local_get(b, 3); w_f64_const(b, 1.0); w_f64_add(b);
    w_f64_div(b); w_local_tee(b, 4);
    w_local_get(b, 4); w_f64_mul(b); w_local_set(b, 5);
    // With f = m-1 and y = f/(2+f), 2*y = f - y*f.
    // Keep the leading f exact and evaluate only the correction in y.
    w_local_get(b, 3); w_f64_const(b, 1.0); w_f64_sub(b); w_local_tee(b, 6);
    w_local_get(b, 4); w_local_get(b, 6);
    w_f64_const(b, 2.0 / 23.0);
    for j in 10 {
        w_local_get(b, 5); w_f64_mul(b); w_f64_const(b, 2.0 / (21 - j*2)); w_f64_add(b);
    }
    w_local_get(b, 5); w_f64_mul(b); w_f64_sub(b); w_f64_mul(b); w_f64_sub(b);
    if base == 2 {
        w_f64_const(b, 1.4426950408889634); w_f64_mul(b);
        w_local_get(b, 1); w_f64_convert_i32_s(b); w_f64_add(b);
    } else {
        if base == 10 { w_f64_const(b, 0.4342944819032518); w_f64_mul(b); }
        for j in 2 {
            w_local_get(b, 1); w_f64_convert_i32_s(b);
            if base == 10 { w_f64_const(b, if j == 0 { 3.6942390771589308e-13 } else { 0.30102999566361177 }); }
            else { w_f64_const(b, if j == 0 { 1.9082149292705877e-10 } else { 0.6931471803691238 }); }
            w_f64_mul(b); w_f64_add(b);
        }
    }
    wm_set_func_body(wm, fid, 1, 1, 4, b[..]);
}

fn emit_rt_pow_f64(wm: WasmModule&, rt: const RtPlan&) {
    var b: u8[>..] = [];
    // param 0: base, param 1: exp; locals i32: 2=neg; locals f64: 3=acc
    w_local_get(b, 1); w_f64_const(b, 0.0); w_f64_eq(b);
    w_if(b, WT_VOID); w_f64_const(b, 1.0); w_return(b); w_end(b);
    w_local_get(b, 1); w_local_get(b, 1); w_f64_ne(b);
    w_if(b, WT_VOID); w_f64_const(b, 0.0 / 0.0); w_return(b); w_end(b);
    w_local_get(b, 0); w_local_get(b, 0); w_f64_ne(b);
    w_if(b, WT_VOID); w_f64_const(b, 0.0 / 0.0); w_return(b); w_end(b);
    // An infinite exponent depends only on the magnitude of the base.
    w_local_get(b, 1); w_f64_abs(b); w_f64_const(b, 1.0 / 0.0); w_f64_eq(b);
    w_if(b, WT_VOID);
        w_local_get(b, 0); w_f64_abs(b); w_f64_const(b, 1.0); w_f64_eq(b);
        w_if(b, WT_VOID); w_f64_const(b, 0.0 / 0.0); w_return(b); w_end(b);
        w_local_get(b, 0); w_f64_abs(b); w_f64_const(b, 1.0); w_f64_gt(b);
        w_local_get(b, 1); w_f64_const(b, 0.0); w_f64_gt(b); w_i32_eq(b);
        w_if(b, WT_F64); w_f64_const(b, 1.0 / 0.0); w_else(b); w_f64_const(b, 0.0); w_end(b);
        w_return(b);
    w_end(b);
    // Keep the exponent in binary64. Halving is exact for every even integer,
    // including the range beyond i32. This also preserves odd powers of -0.
    w_local_get(b, 1); w_f64_floor(b); w_local_get(b, 1); w_f64_eq(b);
    w_if(b, WT_VOID);
        w_local_get(b, 1); w_f64_const(b, 0.0); w_f64_lt(b); w_local_set(b, 2);
        // Avoid reciprocal overflow for subnormal results such as 2 ** -1074.
        w_local_get(b, 2); w_local_get(b, 1); w_f64_const(b, -1024.0); w_f64_le(b); w_i32_and(b);
        w_if(b, WT_VOID);
            w_f64_const(b, 1.0); w_local_get(b, 0); w_f64_div(b); w_local_set(b, 0);
            w_i32_const(b, 0); w_local_set(b, 2);
        w_end(b);
        w_local_get(b, 1); w_f64_abs(b); w_local_set(b, 1);
        w_f64_const(b, 1.0); w_local_set(b, 3);
        w_block(b, WT_VOID);
        w_loop(b, WT_VOID);
            w_local_get(b, 1); w_f64_const(b, 0.0); w_f64_eq(b); w_br_if(b, 1);
            w_local_get(b, 1); w_f64_const(b, 0.5); w_f64_mul(b); w_local_tee(b, 1);
            w_local_get(b, 1); w_f64_floor(b); w_local_tee(b, 1); w_f64_ne(b);
            w_if(b, WT_VOID); w_local_get(b, 3); w_local_get(b, 0); w_f64_mul(b); w_local_set(b, 3); w_end(b);
            w_local_get(b, 0); w_local_get(b, 0); w_f64_mul(b); w_local_set(b, 0);
            w_br(b, 0);
        w_end(b); w_end(b);
        w_local_get(b, 2);
        w_if(b, WT_F64); w_f64_const(b, 1.0); w_local_get(b, 3); w_f64_div(b);
        w_else(b); w_local_get(b, 3); w_end(b);
        w_return(b);
    w_end(b);
    // Fractional powers of either infinity have a positive sign.
    w_local_get(b, 0); w_f64_abs(b); w_f64_const(b, 1.0 / 0.0); w_f64_eq(b);
    w_if(b, WT_VOID);
        w_local_get(b, 1); w_f64_const(b, 0.0); w_f64_gt(b);
        w_if(b, WT_F64); w_f64_const(b, 1.0 / 0.0); w_else(b); w_f64_const(b, 0.0); w_end(b);
        w_return(b);
    w_end(b);
    // General case: exp(exp * log(base))
    w_local_get(b, 0); w_f64_const(b, 0.0); w_f64_lt(b);
    w_if(b, WT_VOID); w_f64_const(b, 0.0 / 0.0); w_return(b); w_end(b);
    w_local_get(b, 0); w_f64_const(b, 0.0); w_f64_eq(b);
    w_if(b, WT_VOID);
        w_local_get(b, 1); w_f64_const(b, 0.0); w_f64_gt(b);
        w_if(b, WT_F64); w_f64_const(b, 0.0);
        w_else(b); w_f64_const(b, 1.0 / 0.0);
        w_end(b);
        w_return(b);
    w_end(b);
    w_local_get(b, 1); w_local_get(b, 0); w_call(b, rt.fn_log_f64); w_f64_mul(b);
    w_call(b, rt.fn_exp_f64);
    wm_set_func_body(wm, rt.fn_pow_f64, 1, 0, 1, b[..]);
}

fn emit_rt_atan_f64(wm: WasmModule&, rt: const RtPlan&) {
    var b: u8[>..] = [];
    w_local_get(b, 0); w_f64_abs(b); w_f64_const(b, 1.0e-9); w_f64_lt(b);
    w_if(b, WT_VOID); w_local_get(b, 0); w_return(b); w_end(b);
    // param 0: x; locals i32: 1=neg, 2=inv; locals f64: 3=ax, 4=y, 5=y2, 6=term, 7=sum
    w_local_get(b, 0); w_f64_const(b, 0.0); w_f64_lt(b);
    w_if(b, WT_VOID);
        w_i32_const(b, 1); w_local_set(b, 1);
        w_local_get(b, 0); w_f64_neg(b); w_local_set(b, 3);
    w_else(b);
        w_local_get(b, 0); w_local_set(b, 3);
    w_end(b);
    w_local_get(b, 3); w_f64_const(b, 1.0); w_f64_gt(b);
    w_if(b, WT_VOID);
        w_i32_const(b, 1); w_local_set(b, 2);
        w_f64_const(b, 1.0); w_local_get(b, 3); w_f64_div(b); w_local_set(b, 3);
    w_end(b);
    // Half-angle identity: atan(x) = 2 * atan(x / (1 + sqrt(1 + x^2))) -> argument in [0, 0.4142]
    w_local_get(b, 3);
    w_f64_const(b, 1.0); w_f64_const(b, 1.0); w_local_get(b, 3); w_local_get(b, 3); w_f64_mul(b); w_f64_add(b); w_f64_sqrt(b); w_f64_add(b);
    w_f64_div(b); w_local_tee(b, 4);
    w_local_get(b, 4); w_f64_mul(b); w_local_set(b, 5);
    w_local_get(b, 4); w_local_set(b, 6);
    w_local_get(b, 4); w_local_set(b, 7);
    var k: i64 = 3;
    while k <= 41 {
        w_local_get(b, 6); w_local_get(b, 5); w_f64_mul(b); w_f64_neg(b); w_local_tee(b, 6);
        w_f64_const(b, k); w_f64_div(b);
        w_local_get(b, 7); w_f64_add(b); w_local_set(b, 7);
        k += 2;
    }
    w_local_get(b, 7); w_f64_const(b, 2.0); w_f64_mul(b); w_local_set(b, 7);
    w_local_get(b, 2);
    w_if(b, WT_VOID); w_f64_const(b, 1.5707963267948966); w_local_get(b, 7); w_f64_sub(b); w_local_set(b, 7); w_end(b);
    w_local_get(b, 1);
    w_if(b, WT_F64); w_local_get(b, 7); w_f64_neg(b);
    w_else(b); w_local_get(b, 7);
    w_end(b);
    wm_set_func_body(wm, rt.fn_atan_f64, 2, 0, 5, b[..]);
}

// Binary JS operators (with fast paths for numbers & BigInts & strings, plus full ToPrimitive!).
fn emit_rt_add(wm: WasmModule&, rt: RtPlan&, m: Model&) {
    var b: u8[>..] = [];
    // param 0: a, param 1: b
    // Fast path: both numbers!
    w_is_num_local(b, 0); w_is_num_local(b, 1); w_i32_and(b);
    w_if(b, WT_VOID);
        w_local_get(b, 0); w_f64_reinterpret_i64(b);
        w_local_get(b, 1); w_f64_reinterpret_i64(b);
        w_f64_add(b); w_call(b, rt.fn_box_f64); w_return(b);
    w_end(b);
    // Nothing but IR_LEAD passes a hole.
    w_local_get(b, 0); w_i64_const(b, JS_HOLE); w_i64_eq(b);
    w_if(b, WT_VOID); w_local_get(b, 1); w_return(b); w_end(b);
    // ECMAScript §13.15.3: ToPrimitive(lhs, default) then ToPrimitive(rhs, default)!
    w_is_objlike_local(b, 0);
    w_if(b, WT_VOID); w_local_get(b, 0); w_i32_const(b, 0); w_call(b, rt.fn_to_prim); w_local_set(b, 0); w_end(b);
    w_is_objlike_local(b, 1);
    w_if(b, WT_VOID); w_local_get(b, 1); w_i32_const(b, 0); w_call(b, rt.fn_to_prim); w_local_set(b, 1); w_end(b);
    // String concatenation if either primitive is a string (Symbol cannot be implicitly converted to string!).
    w_has_tag_local(b, 0, TAG_STR); w_has_tag_local(b, 1, TAG_STR); w_i32_or(b);
    w_if(b, WT_VOID);
        w_has_tag_local(b, 0, TAG_SYM); w_has_tag_local(b, 1, TAG_SYM); w_i32_or(b);
        w_if(b, WT_VOID);
            w_i32_const(b, 1); w_push_static_str(b, wm, rt, m, "Cannot convert a Symbol value to a string");
            w_call(b, rt.fn_throw_err);
        w_end(b);
        w_local_get(b, 0); w_call(b, rt.fn_to_str);
        w_local_get(b, 1); w_call(b, rt.fn_to_str);
        w_call(b, rt.fn_str_concat); w_return(b);
    w_end(b);
    // BigInt + BigInt!
    w_has_tag_local(b, 0, TAG_BIG); w_has_tag_local(b, 1, TAG_BIG); w_i32_and(b);
    w_if(b, WT_VOID);
        w_big_ptr(b, 0); w_big_ptr(b, 1); w_call(b, rt.fn_big_add); w_big_tag(b); w_return(b);
    w_end(b);
    w_local_get(b, 0); w_call(b, rt.fn_to_num);
    w_local_get(b, 1); w_call(b, rt.fn_to_num);
    w_f64_add(b); w_call(b, rt.fn_box_f64);
    wm_set_func_body(wm, rt.fn_add, 0, 0, 0, b[..]);
}

fn emit_rt_num_binop(wm: WasmModule&, rt: const RtPlan&, fidx: i64, op_kind: i64) {
    // op_kind: 0=sub, 1=mul, 2=div, 3=mod, 4=exp
    var b: u8[>..] = [];
    // Fast path: both numbers!
    w_is_num_local(b, 0); w_is_num_local(b, 1); w_i32_and(b);
    w_if(b, WT_VOID);
        w_local_get(b, 0); w_f64_reinterpret_i64(b);
        w_local_get(b, 1); w_f64_reinterpret_i64(b);
        if op_kind == 0 { w_f64_sub(b); }
        else if op_kind == 1 { w_f64_mul(b); }
        else if op_kind == 2 { w_f64_div(b); }
        else if op_kind == 3 { w_call(b, rt.fn_fmod_f64); }
        else { w_call(b, rt.fn_pow_f64); }
        w_call(b, rt.fn_box_f64); w_return(b);
    w_end(b);
    // ToPrimitive(lhs, number) then ToPrimitive(rhs, number) so objects wrapping BigInt work too!
    w_is_objlike_local(b, 0);
    w_if(b, WT_VOID); w_local_get(b, 0); w_i32_const(b, 1); w_call(b, rt.fn_to_prim); w_local_set(b, 0); w_end(b);
    // ToNumeric must finish on the left before the right object's valueOf runs.
    w_has_tag_local(b, 0, TAG_SYM);
    w_if(b, WT_VOID); w_local_get(b, 0); w_call(b, rt.fn_to_num); w_drop(b); w_end(b);
    w_is_objlike_local(b, 1);
    w_if(b, WT_VOID); w_local_get(b, 1); w_i32_const(b, 1); w_call(b, rt.fn_to_prim); w_local_set(b, 1); w_end(b);
    w_has_tag_local(b, 0, TAG_BIG); w_has_tag_local(b, 1, TAG_BIG); w_i32_and(b);
    w_if(b, WT_VOID);
        w_big_ptr(b, 0); w_big_ptr(b, 1);
        if op_kind == 0 { w_call(b, rt.fn_big_sub); }
        else if op_kind == 1 { w_call(b, rt.fn_big_mul); }
        else if op_kind == 4 { w_call(b, rt.fn_big_pow); }
        else { w_i32_const(b, op_kind - 2); w_call(b, rt.fn_big_divmod); }
        w_big_tag(b); w_return(b);
    w_end(b);
    w_local_get(b, 0); w_call(b, rt.fn_to_num);
    w_local_get(b, 1); w_call(b, rt.fn_to_num);
    if op_kind == 0 { w_f64_sub(b); }
    else if op_kind == 1 { w_f64_mul(b); }
    else if op_kind == 2 { w_f64_div(b); }
    else if op_kind == 3 { w_call(b, rt.fn_fmod_f64); }
    else { w_call(b, rt.fn_pow_f64); }
    w_call(b, rt.fn_box_f64);
    wm_set_func_body(wm, fidx, 0, 0, 0, b[..]);
}

// ToInt32 helper inline: f64 -> i32 per ECMAScript ToInt32 (mod 2^32, signed).
fn w_f64_to_i32_es(b: u8[>..]&, rt: const RtPlan&) {
    // Reduce before truncation so infinities yield NaN (then zero), and
    // values outside the signed 64-bit range retain their low bits.
    w_f64_const(b, 4294967296.0); w_call(b, rt.fn_fmod_f64);
    w_i64_trunc_sat_f64_s(b);
    w_i32_wrap_i64(b);
}

// Wasm shifts already mask the right operand to five bits.
fn w_bit_result(b: u8[>..]&, op_kind: i64) {
    if op_kind == 0 { w_i32_shl(b); w_f64_convert_i32_s(b); }
    else if op_kind == 1 { w_i32_shr_s(b); w_f64_convert_i32_s(b); }
    else if op_kind == 2 { w_i32_shr_u(b); w_f64_convert_i32_u(b); }
    else if op_kind == 3 { w_i32_and(b); w_f64_convert_i32_s(b); }
    else if op_kind == 4 { w_i32_or(b); w_f64_convert_i32_s(b); }
    else { w_i32_xor(b); w_f64_convert_i32_s(b); }
    w_i64_reinterpret_f64(b);
}

// The ordered comparison also rejects all NaN-boxed tags, NaNs and
// infinities. Truncation then wrapping preserves the low 32 bits.
fn w_bit_guard(b: u8[>..]&, slot: i64) {
    w_local_get(b, slot); w_f64_reinterpret_i64(b); w_f64_abs(b);
    w_f64_const(b, 9223372036854775808.0); w_f64_lt(b);
}

fn w_bit_operand(b: u8[>..]&, slot: i64) {
    w_local_get(b, slot); w_f64_reinterpret_i64(b);
    w_i64_trunc_f64_s(b); w_i32_wrap_i64(b);
}

fn emit_rt_bit_binop(wm: WasmModule&, rt: const RtPlan&, fidx: i64, op_kind: i64) {
    // op_kind: 0=shl, 1=sar, 2=shr, 3=band, 4=bor, 5=bxor
    var b: u8[>..] = [];
    for k in 2 {
        w_is_objlike_local(b, k);
        w_if(b, WT_VOID); w_local_get(b, k); w_i32_const(b, 1); w_call(b, rt.fn_to_prim); w_local_set(b, k); w_end(b);
        if k == 0 {
            // Complete ToNumeric(lhs) before coercing the right operand.
            w_has_tag_local(b, 0, TAG_SYM);
            w_if(b, WT_VOID); w_local_get(b, 0); w_call(b, rt.fn_to_num); w_drop(b); w_end(b);
        }
    }
    if op_kind != 2 {
        w_has_tag_local(b, 0, TAG_BIG); w_has_tag_local(b, 1, TAG_BIG); w_i32_and(b);
        w_if(b, WT_VOID);
            w_big_ptr(b, 0); w_big_ptr(b, 1);
            if op_kind < 2 { w_i32_const(b, op_kind); w_call(b, rt.fn_big_shift); }
            else if op_kind == 3 { w_call(b, rt.fn_big_and); }
            else if op_kind == 4 { w_call(b, rt.fn_big_or); }
            else { w_call(b, rt.fn_big_xor); }
            w_big_tag(b); w_return(b);
        w_end(b);
    }
    w_local_get(b, 0); w_call(b, rt.fn_to_num); w_f64_to_i32_es(b, rt);
    w_local_get(b, 1); w_call(b, rt.fn_to_num); w_f64_to_i32_es(b, rt);
    w_bit_result(b, op_kind);
    wm_set_func_body(wm, fidx, 0, 0, 0, b[..]);
}

// Strict equality `===` returning i32 (0/1).
fn emit_rt_seq(wm: WasmModule&, rt: const RtPlan&) {
    var b: u8[>..] = [];
    // Fast path: both numbers -> IEEE 754 f64.eq (handles NaN != NaN and +0 === -0!).
    w_is_num_local(b, 0); w_is_num_local(b, 1); w_i32_and(b);
    w_if(b, WT_VOID);
        w_local_get(b, 0); w_f64_reinterpret_i64(b);
        w_local_get(b, 1); w_f64_reinterpret_i64(b);
        w_f64_eq(b); w_return(b);
    w_end(b);
    // Exact bit identity (same primitive, same object ref, same symbol, same interned string).
    w_local_get(b, 0); w_local_get(b, 1); w_i64_eq(b);
    w_if(b, WT_VOID); w_i32_const(b, 1); w_return(b); w_end(b);
    // Both strings -> byte comparison.
    w_has_tag_local(b, 0, TAG_STR); w_has_tag_local(b, 1, TAG_STR); w_i32_and(b);
    w_if(b, WT_VOID);
        w_local_get(b, 0); w_i32_wrap_i64(b);
        w_local_get(b, 1); w_i32_wrap_i64(b);
        w_call(b, rt.fn_str_eq); w_return(b);
    w_end(b);
    w_has_tag_local(b, 0, TAG_BIG); w_has_tag_local(b, 1, TAG_BIG); w_i32_and(b);
    w_if(b, WT_VOID);
        w_big_ptr(b, 0); w_big_ptr(b, 1); w_call(b, rt.fn_big_cmp); w_i32_eqz(b); w_return(b);
    w_end(b);
    w_i32_const(b, 0);
    wm_set_func_body(wm, rt.fn_seq, 0, 0, 0, b[..]);
}

// Abstract equality `==` returning i32 (0/1).
fn emit_rt_eq(wm: WasmModule&, rt: const RtPlan&) {
    var b: u8[>..] = [];
    // If same tag family (both numbers, both strings, both primitives, both objects), use strict eq.
    w_is_num_local(b, 0); w_is_num_local(b, 1); w_i32_and(b);
    w_if(b, WT_VOID); w_local_get(b, 0); w_local_get(b, 1); w_call(b, rt.fn_seq); w_return(b); w_end(b);
    w_local_get(b, 0); w_i64_const(b, TAG_MASK); w_i64_and(b);
    w_local_get(b, 1); w_i64_const(b, TAG_MASK); w_i64_and(b); w_i64_eq(b);
    w_if(b, WT_VOID);
        // Check null == undefined!
        w_local_get(b, 0); w_i64_const(b, JS_UNDEF); w_i64_eq(b);
        w_local_get(b, 1); w_i64_const(b, JS_NULL); w_i64_eq(b); w_i32_and(b);
        w_local_get(b, 0); w_i64_const(b, JS_NULL); w_i64_eq(b);
        w_local_get(b, 1); w_i64_const(b, JS_UNDEF); w_i64_eq(b); w_i32_and(b);
        w_i32_or(b);
        w_if(b, WT_VOID); w_i32_const(b, 1); w_return(b); w_end(b);
        w_local_get(b, 0); w_local_get(b, 1); w_call(b, rt.fn_seq); w_return(b);
    w_end(b);
    if rt.test_host {
        for k in 2 {
            w_local_get(b, k); w_i64_const(b, JS_NULL); w_i64_eq(b);
            w_local_get(b, k); w_i64_const(b, JS_UNDEF); w_i64_eq(b); w_i32_or(b);
            w_if(b, WT_VOID); w_is_html_dda(b, 1 - k); w_return(b); w_end(b);
        }
    }
    // null or undefined against anything else -> false
    w_local_get(b, 0); w_i64_const(b, JS_NULL); w_i64_le_s(b);
    w_local_get(b, 0); w_i64_const(b, JS_UNDEF); w_i64_ge_s(b); w_i32_and(b);
    w_local_get(b, 1); w_i64_const(b, JS_NULL); w_i64_le_s(b);
    w_local_get(b, 1); w_i64_const(b, JS_UNDEF); w_i64_ge_s(b); w_i32_and(b);
    w_i32_or(b);
    w_if(b, WT_VOID); w_i32_const(b, 0); w_return(b); w_end(b);
    // Object vs Object (e.g., TAG_OBJ vs TAG_ARR) -> false
    w_is_objlike_local(b, 0); w_is_objlike_local(b, 1); w_i32_and(b);
    w_if(b, WT_VOID); w_i32_const(b, 0); w_return(b); w_end(b);
    for k in 2 {
        w_is_objlike_local(b, k);
        w_if(b, WT_VOID);
            w_local_get(b, k); w_i32_const(b, 0); w_call(b, rt.fn_to_prim);
            w_local_get(b, 1 - k); w_call(b, rt.fn_eq); w_return(b);
        w_end(b);
    }
    w_has_tag_local(b, 0, TAG_SYM); w_has_tag_local(b, 1, TAG_SYM); w_i32_or(b);
    w_if(b, WT_VOID); w_i32_const(b, 0); w_return(b); w_end(b);
    for k in 2 {
        w_has_tag_local(b, k, TAG_BIG);
        w_if(b, WT_VOID);
            w_local_get(b, k); w_local_get(b, 1 - k); w_call(b, rt.fn_big_compare); w_i32_eqz(b); w_return(b);
        w_end(b);
    }
    w_local_get(b, 0); w_call(b, rt.fn_to_num);
    w_local_get(b, 1); w_call(b, rt.fn_to_num);
    w_f64_eq(b);
    wm_set_func_body(wm, rt.fn_eq, 0, 0, 0, b[..]);
}

// Relational comparisons (<, <=, >, >=) returning JSVal (JS_TRUE / JS_FALSE).
fn emit_rt_relop(wm: WasmModule&, rt: const RtPlan&, fidx: i64, op_kind: i64) {
    // 0=lt, 1=le, 2=gt, 3=ge
    var b: u8[>..] = [];
    // Fast path: both numbers.
    w_is_num_local(b, 0); w_is_num_local(b, 1); w_i32_and(b);
    w_if(b, WT_VOID);
        w_local_get(b, 0); w_f64_reinterpret_i64(b);
        w_local_get(b, 1); w_f64_reinterpret_i64(b);
        if op_kind == 0 { w_f64_lt(b); }
        else if op_kind == 1 { w_f64_le(b); }
        else if op_kind == 2 { w_f64_gt(b); }
        else { w_f64_ge(b); }
        w_if(b, WT_I64); w_i64_const(b, JS_TRUE); w_else(b); w_i64_const(b, JS_FALSE); w_end(b);
        w_return(b);
    w_end(b);
    for k in 2 {
        w_is_objlike_local(b, k);
        w_if(b, WT_VOID); w_local_get(b, k); w_i32_const(b, 1); w_call(b, rt.fn_to_prim); w_local_set(b, k); w_end(b);
    }
    // Both strings -> lexicographical compare!
    w_has_tag_local(b, 0, TAG_STR); w_has_tag_local(b, 1, TAG_STR); w_i32_and(b);
    w_if(b, WT_VOID);
        w_local_get(b, 0); w_i32_wrap_i64(b);
        w_local_get(b, 1); w_i32_wrap_i64(b);
        w_call(b, rt.fn_str_cmp);
        w_i32_const(b, 0);
        if op_kind == 0 { w_i32_lt_s(b); }
        else if op_kind == 1 { w_i32_le_s(b); }
        else if op_kind == 2 { w_i32_gt_s(b); }
        else { w_i32_ge_s(b); }
        w_if(b, WT_I64); w_i64_const(b, JS_TRUE); w_else(b); w_i64_const(b, JS_FALSE); w_end(b);
        w_return(b);
    w_end(b);
    for k in 2 {
        w_has_tag_local(b, k, TAG_BIG);
        w_if(b, WT_VOID);
            w_local_get(b, k); w_local_get(b, 1 - k); w_call(b, rt.fn_big_compare);
            w_local_tee(b, 2); w_i32_const(b, -2147483648); w_i32_eq(b);
            w_if(b, WT_VOID); w_i64_const(b, JS_FALSE); w_return(b); w_end(b);
            if k == 0 { w_local_get(b, 2); w_i32_const(b, 0); }
            else { w_i32_const(b, 0); w_local_get(b, 2); }
            if op_kind == 0 { w_i32_lt_s(b); }
            else if op_kind == 1 { w_i32_le_s(b); }
            else if op_kind == 2 { w_i32_gt_s(b); }
            else { w_i32_ge_s(b); }
            w_if(b, WT_I64); w_i64_const(b, JS_TRUE); w_else(b); w_i64_const(b, JS_FALSE); w_end(b);
            w_return(b);
        w_end(b);
    }
    // Fallback: ToNumber compare.
    w_local_get(b, 0); w_call(b, rt.fn_to_num);
    w_local_get(b, 1); w_call(b, rt.fn_to_num);
    if op_kind == 0 { w_f64_lt(b); }
    else if op_kind == 1 { w_f64_le(b); }
    else if op_kind == 2 { w_f64_gt(b); }
    else { w_f64_ge(b); }
    w_if(b, WT_I64); w_i64_const(b, JS_TRUE); w_else(b); w_i64_const(b, JS_FALSE); w_end(b);
    wm_set_func_body(wm, fidx, 1, 0, 0, b[..]);
}

// rt_throw_err(err_kind: i32, msg_val: i64) -> void (never returns; throws tag_js_exn!).
// err_kind: 0=Error, 1=TypeError, 2=ReferenceError, 3=RangeError, 4=SyntaxError, 5=URIError, 6=EvalError
fn emit_rt_throw_err(wm: WasmModule&, rt: RtPlan&, m: Model&) {
    var b: u8[>..] = [];
    // param 0: err_kind, param 1: msg_val; local 2 (i32): proto_ptr; local 3 (i64): obj_val
    if rt.g_tmp_arena_on >= 0 {
        w_i32_const(b, 0); w_global_set(b, rt.g_tmp_arena_on);
    }
    if rt.g_run_dirty >= 0 {
        w_i32_const(b, 1); w_global_set(b, rt.g_run_dirty);
    }
    if rt.g_catch_silent >= 0 && rt.g_intrinsic_dirty >= 0 {
        w_global_get(b, rt.g_catch_silent);
        w_global_get(b, rt.g_intrinsic_dirty); w_i32_eqz(b); w_i32_and(b);
        w_local_get(b, 0); w_i32_const(b, 6); w_i32_ne(b); w_i32_and(b);
        w_if(b, WT_VOID);
            w_i64_const(b, JS_UNDEF);
            w_throw(b, rt.tag_js_exn);
        w_end(b);
    }
    if rt.fn_new_obj >= 0 {
        // Select prototype based on err_kind.
        w_global_get(b, rt.g_err_proto); w_local_set(b, 2);
        w_local_get(b, 0); w_i32_const(b, 1); w_i32_eq(b); w_if(b, WT_VOID); w_global_get(b, rt.g_type_err_proto); w_local_set(b, 2); w_end(b);
        w_local_get(b, 0); w_i32_const(b, 2); w_i32_eq(b); w_if(b, WT_VOID); w_global_get(b, rt.g_ref_err_proto); w_local_set(b, 2); w_end(b);
        w_local_get(b, 0); w_i32_const(b, 3); w_i32_eq(b); w_if(b, WT_VOID); w_global_get(b, rt.g_range_err_proto); w_local_set(b, 2); w_end(b);
        w_local_get(b, 0); w_i32_const(b, 4); w_i32_eq(b); w_if(b, WT_VOID); w_global_get(b, rt.g_syntax_err_proto); w_local_set(b, 2); w_end(b);
        w_local_get(b, 0); w_i32_const(b, 5); w_i32_eq(b); w_if(b, WT_VOID); w_global_get(b, rt.g_uri_err_proto); w_local_set(b, 2); w_end(b);
        w_local_get(b, 0); w_i32_const(b, 6); w_i32_eq(b); w_if(b, WT_VOID); w_global_get(b, rt.g_eval_err_proto); w_local_set(b, 2); w_end(b);

        w_local_get(b, 2); w_call(b, rt.fn_new_obj); w_local_set(b, 3);
        w_local_get(b, 3); w_i32_wrap_i64(b); w_local_set(b, 2); w_error_data(b, rt, 2);
        // Set .message
        w_local_get(b, 3); w_i32_wrap_i64(b);
        w_push_static_str_atom(b, wm, rt, m, ATOM_MESSAGE);
        w_local_get(b, 1); w_call(b, rt.fn_to_str);
        w_i32_const(b, PDF_WRITABLE | PDF_CONFIG);
        w_call(b, rt.fn_prop_def_raw);
        w_local_get(b, 3);
        w_throw(b, rt.tag_js_exn);
    } else {
        w_local_get(b, 1);
        w_throw(b, rt.tag_js_exn);
    }
    wm_set_func_body(wm, rt.fn_throw_err, 1, 1, 0, b[..]);
}

// rt_throw_unsupported_eval(): explicitly reports dynamic source evaluation as unsupported in standalone Wasm.
fn emit_rt_throw_unsupported_eval(wm: WasmModule&, rt: RtPlan&, m: Model&) {
    var b: u8[>..] = [];
    if rt.test_host {
        // A caught EvalError must still be reported by the conformance host.
        let msg = "UnsupportedError: dynamic source evaluation is unsupported in standalone Wasm\n";
        w_i32_const(b, rt_static_str(wm, rt, m, msg) + 8); w_i32_const(b, msg.len); w_call(b, rt.fn_write_stderr);
    }
    w_i32_const(b, 6); // EvalError
    w_push_static_str(b, wm, rt, m, "UnsupportedError: dynamic source evaluation (eval / new Function) is unsupported in standalone Wasm");
    w_call(b, rt.fn_throw_err);
    wm_set_func_body(wm, rt.fn_throw_unsupported_eval, 0, 0, 0, b[..]);
}

// rt_check_tdz(v: i64) -> i64: throws ReferenceError if v === JS_TDZ.
fn emit_rt_check_tdz(wm: WasmModule&, rt: RtPlan&, m: Model&) {
    var b: u8[>..] = [];
    w_local_get(b, 0); w_i64_const(b, JS_TDZ); w_i64_eq(b);
    w_if(b, WT_VOID);
        w_i32_const(b, 2); // ReferenceError
        w_push_static_str(b, wm, rt, m, "Cannot access lexical binding before initialization");
        w_call(b, rt.fn_throw_err);
    w_end(b);
    w_local_get(b, 0);
    wm_set_func_body(wm, rt.fn_check_tdz, 0, 0, 0, b[..]);
}

// Helper: emit inline argument spill for calls with `argc` arguments on top of Wasm stack.
// Expects stack: [...callee, (this/new_target), arg0..argN-1]
// Check the entire outgoing argument list before writing any values.
// The recursion depth limit alone does not bound wide calls.
fn w_arg_window(b: u8[>..]&, rt: const RtPlan&, argc: i64) {
    if argc == 0 { w_global_get(b, rt.g_arg_sp); return; }
    w_i32_const(b, argc); w_call(b, rt.fn_arg_window);
}
