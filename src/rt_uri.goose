// ECMAScript URI codecs and Annex B escape/unescape. The string payload
// is WTF-8. URI percent escapes always represent well-formed UTF-8 bytes,
// whereas escape/unescape operate on individual UTF-16 code units.
import std;
import model;
import wasm_enc;
import rt_layout;
import rt_core;
import rt_bigint;
import rt_obj;
import rt_regex;

// 0 string pointer, 1 operation, 2 byte length, 3 read cursor, 4 write
// pointer, 5 scalar, 6-7 scratch for w_read_wtf8, 8 output string.
fn uri_op(b: u8[>..]&, id: i64) {
    w_local_get(b, 1); w_i32_const(b, id); w_i32_eq(b);
}

fn uri_reject(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&) {
    w_if(b, WT_VOID); big_error(b, wm, rt, m, 5, "URI malformed"); w_end(b);
}

fn uri_member(b: u8[>..]&, chars: const u8[:]) {
    for k in chars.len {
        w_local_get(b, 5); w_i32_const(b, chars[k]); w_i32_eq(b);
        if k != 0 { w_i32_or(b); }
    }
}

fn uri_percent(b: u8[>..]&, digits: i64) {
    w_local_get(b, 4); w_i32_const(b, 37); w_i32_store8(b, 0);
    if digits == 4 { w_local_get(b, 4); w_i32_const(b, 117); w_i32_store8(b, 1); }
    let prefix = if digits == 4 { 2 } else { 1 };
    for k in digits {
        w_local_get(b, 4); w_local_get(b, 9); w_i32_const(b, 4 * (digits - k - 1)); w_i32_shr_u(b);
        w_i32_const(b, 15); w_i32_and(b); w_local_tee(b, 10);
        w_i32_const(b, 48); w_i32_const(b, 55); w_local_get(b, 10); w_i32_const(b, 10); w_i32_lt_u(b);
        w_select(b); w_i32_add(b); w_i32_store8(b, prefix + k);
    }
    big_step(b, 4, digits + prefix);
}

fn uri_encode(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&) {
    w_read_wtf8(b);
    w_decode_range(b, 5, 65, 90); w_decode_range(b, 5, 97, 122); w_i32_or(b);
    w_decode_range(b, 5, 48, 57); w_i32_or(b);
    uri_op(b, BI_ESCAPE); w_if(b, WT_I32); uri_member(b, "@*_+-./");
    w_else(b);
        uri_member(b, "-_.!~*'()");
        uri_op(b, BI_ENCODE_URI); uri_member(b, ";/?:@&=+$,#"); w_i32_and(b); w_i32_or(b);
    w_end(b); w_i32_or(b);
    w_if(b, WT_VOID);
        w_local_get(b, 4); w_local_get(b, 5); w_i32_store8(b, 0); big_step(b, 4, 1); w_br(b, 1);
    w_end(b);
    uri_op(b, BI_ESCAPE);
    w_if(b, WT_VOID);
        w_local_get(b, 5); w_i32_const(b, 65536); w_i32_ge_u(b);
        w_if(b, WT_VOID);
            w_local_get(b, 5); w_i32_const(b, 10); w_i32_shr_u(b); w_i32_const(b, 0xd7c0); w_i32_add(b); w_local_set(b, 9);
            uri_percent(b, 4);
            w_local_get(b, 5); w_i32_const(b, 1023); w_i32_and(b); w_i32_const(b, 0xdc00); w_i32_or(b); w_local_set(b, 5);
        w_end(b);
        w_local_get(b, 5); w_local_tee(b, 9); w_i32_const(b, 256); w_i32_lt_u(b);
        w_if(b, WT_VOID); uri_percent(b, 2); w_else(b); uri_percent(b, 4); w_end(b); w_br(b, 1);
    w_end(b);
    // Adjacent surrogate halves may come from two separately built strings.
    w_decode_range(b, 5, 0xd800, 0xdbff);
    w_if(b, WT_VOID);
        w_local_get(b, 5); w_local_set(b, 11);
        w_local_get(b, 3); w_local_get(b, 2); w_i32_ge_u(b); uri_reject(b, wm, rt, m);
        w_read_wtf8(b); w_decode_range(b, 5, 0xdc00, 0xdfff); w_i32_eqz(b); uri_reject(b, wm, rt, m);
        w_local_get(b, 11); w_i32_const(b, 0xd7c0); w_i32_sub(b); w_i32_const(b, 10); w_i32_shl(b);
        w_local_get(b, 5); w_i32_const(b, 1023); w_i32_and(b); w_i32_or(b); w_local_set(b, 5);
    w_end(b);
    w_decode_range(b, 5, 0xdc00, 0xdfff); uri_reject(b, wm, rt, m);
    w_i32_const(b, MEM_TMP_BUF); w_local_tee(b, 6); w_local_get(b, 5); w_call(b, rt.fn_encode_point); w_local_set(b, 7);
    w_loop(b, WT_VOID);
        w_local_get(b, 6); w_i32_load8_u(b, 0); w_local_set(b, 9); uri_percent(b, 2);
        big_step(b, 6, 1); w_local_get(b, 6); w_local_get(b, 7); w_i32_lt_u(b); w_br_if(b, 0);
    w_end(b);
}

// Read one percent-encoded unit. A malformed sequence is literal text in
// unescape and a URIError in the URI decoders. No truncated read is made.
fn uri_hex(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&, digits: i64, legacy: bool) {
    if legacy { w_decode_hex(b, wm, rt, digits); return; }
    w_block(b, WT_VOID); w_block(b, WT_VOID);
        w_decode_hex(b, wm, rt, digits); w_br(b, 1);
    w_end(b);
        big_error(b, wm, rt, m, 5, "URI malformed");
    w_end(b);
}

fn uri_decode(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&) {
    uri_hex(b, wm, rt, m, 2, false);
    uri_op(b, BI_DECODE_URI);
    w_if(b, WT_VOID);
        uri_member(b, ";/?:@&=+$,#");
        w_if(b, WT_VOID);
            // Preserve reserved escapes, including the case of their digits.
            w_local_get(b, 4); w_local_get(b, 0); w_local_get(b, 3); w_i32_add(b); w_i32_const(b, 5); w_i32_add(b);
            w_i32_const(b, 3); w_memory_copy(b); big_step(b, 4, 3); w_br(b, 4);
        w_end(b);
    w_end(b);
    w_local_get(b, 5); w_i32_const(b, 128); w_i32_ge_u(b);
    w_if(b, WT_VOID);
        w_decode_range(b, 5, 0xc2, 0xf4); w_i32_eqz(b); uri_reject(b, wm, rt, m);
        w_i32_const(b, 1); w_local_get(b, 5); w_i32_const(b, 224); w_i32_ge_u(b); w_i32_add(b);
        w_local_get(b, 5); w_i32_const(b, 240); w_i32_ge_u(b); w_i32_add(b); w_local_tee(b, 7); w_local_set(b, 11);
        w_local_get(b, 5); w_i32_const(b, 63); w_local_get(b, 7); w_i32_shr_u(b); w_i32_and(b); w_local_set(b, 9);
        w_loop(b, WT_VOID);
            w_local_get(b, 3); w_local_get(b, 2); w_i32_ge_u(b); uri_reject(b, wm, rt, m);
            w_local_get(b, 0); w_local_get(b, 3); w_i32_add(b); w_i32_load8_u(b, 8); w_i32_const(b, 37); w_i32_ne(b);
            uri_reject(b, wm, rt, m); uri_hex(b, wm, rt, m, 2, false);
            w_decode_range(b, 5, 128, 191); w_i32_eqz(b); uri_reject(b, wm, rt, m);
            w_local_get(b, 9); w_i32_const(b, 6); w_i32_shl(b); w_local_get(b, 5); w_i32_const(b, 63); w_i32_and(b);
            w_i32_or(b); w_local_set(b, 9); big_step(b, 7, -1); w_local_get(b, 7); w_br_if(b, 0);
        w_end(b);
        w_local_get(b, 9); w_local_tee(b, 5); w_i32_const(b, 0x10ffff); w_i32_gt_u(b);
        w_decode_range(b, 5, 0xd800, 0xdfff); w_i32_or(b);
        for k in 2 {
            w_local_get(b, 11); w_i32_const(b, k + 2); w_i32_eq(b);
            w_local_get(b, 5); w_i32_const(b, if k == 0 { 2048 } else { 65536 }); w_i32_lt_u(b);
            w_i32_and(b); w_i32_or(b);
        }
        uri_reject(b, wm, rt, m);
    w_end(b);
}

// Skip one uninterrupted span of ordinary ASCII. The first percent or
// non-ASCII byte must be decoded. A borrow in the zero-byte test can
// only flag a later byte, so the first set bit always gives a safe cut.
fn uri_plain_span(b: u8[>..]&) {
    w_local_get(b, 3); w_local_set(b, 9); big_step(b, 3, 1);
    w_block(b, WT_VOID); w_loop(b, WT_VOID);
        w_local_get(b, 2); w_local_get(b, 3); w_i32_sub(b); w_i32_const(b, 8); w_i32_lt_u(b); w_br_if(b, 1);
        w_local_get(b, 0); w_local_get(b, 3); w_i32_add(b); w_i64_load(b, 8);
        w_i64_const(b, 0x2525252525252525); w_i64_xor(b); w_local_tee(b, 13);
        w_i64_const(b, 0x0101010101010101); w_i64_sub(b); w_local_get(b, 13); w_i64_or(b);
        w_i64_const(b, -9187201950435737472); w_i64_and(b); w_i64_ctz(b);
        w_i32_wrap_i64(b); w_i32_const(b, 3); w_i32_shr_u(b); w_local_set(b, 6);
        w_local_get(b, 3); w_local_get(b, 6); w_i32_add(b); w_local_set(b, 3);
        w_local_get(b, 6); w_i32_const(b, 8); w_i32_eq(b); w_br_if(b, 0);
    w_end(b); w_end(b);
    w_block(b, WT_VOID); w_loop(b, WT_VOID);
        w_local_get(b, 3); w_local_get(b, 2); w_i32_ge_u(b); w_br_if(b, 1);
        w_local_get(b, 0); w_local_get(b, 3); w_i32_add(b); w_i32_load8_u(b, 8); w_local_tee(b, 5);
        w_i32_const(b, 37); w_i32_eq(b); w_br_if(b, 1);
        w_local_get(b, 5); w_i32_const(b, 128); w_i32_ge_u(b); w_br_if(b, 1);
        big_step(b, 3, 1); w_br(b, 0);
    w_end(b); w_end(b);
}

fn uri_decode_alloc(b: u8[>..]&, rt: const RtPlan&) {
    w_local_get(b, 2); w_i32_const(b, 8); w_i32_add(b); w_call(b, rt.fn_alloc_text);
    w_local_tee(b, 8); w_i32_const(b, 8); w_i32_add(b); w_local_set(b, 4);
}

fn emit_rt_uri(wm: WasmModule&, rt: RtPlan&, m: Model&) {
    var b: u8[>..] = [];
    w_local_get(b, 0); w_i32_load(b, 0); w_local_set(b, 2);
    // At most three output bytes per input byte (a surrogate pair may
    // expand from four UTF-8 bytes to two six-character escapes).
    w_local_get(b, 2); w_i32_const(b, 0x1fffffff); w_i32_gt_u(b);
    w_if(b, WT_VOID); big_error(b, wm, rt, m, 3, "String too large"); w_end(b);
    uri_op(b, BI_ENCODE_URI); uri_op(b, BI_ENCODE_URI_COMP); w_i32_or(b); uri_op(b, BI_ESCAPE); w_i32_or(b);
    w_if(b, WT_VOID);
        w_local_get(b, 2); w_i32_const(b, 3); w_i32_mul(b);
        w_i32_const(b, 8); w_i32_add(b); w_call(b, rt.fn_alloc_text); w_local_tee(b, 8); w_i32_const(b, 8); w_i32_add(b); w_local_set(b, 4);
        w_block(b, WT_VOID); w_loop(b, WT_VOID);
            w_local_get(b, 3); w_local_get(b, 2); w_i32_ge_u(b); w_br_if(b, 1);
            uri_encode(b, wm, rt, m); w_br(b, 0);
        w_end(b); w_end(b);
    w_else(b);
        // A run of plain bytes remains borrowed until we reach an
        // escape. Dense escapes skip the word scanner entirely.
        w_block(b, WT_VOID); w_loop(b, WT_VOID);
            w_local_get(b, 3); w_local_get(b, 2); w_i32_ge_u(b); w_br_if(b, 1);
            w_local_get(b, 0); w_local_get(b, 3); w_i32_add(b); w_i32_load8_u(b, 8); w_local_tee(b, 5);
            w_i32_const(b, 37); w_i32_ne(b);
            w_local_get(b, 5); w_i32_const(b, 128); w_i32_lt_u(b); w_i32_and(b);
            w_if(b, WT_VOID);
                // Copy isolated bytes inline between two escapes.
                w_local_get(b, 8);
                w_if(b, WT_VOID);
                    w_local_get(b, 4); w_local_get(b, 5); w_i32_store8(b, 0);
                    big_step(b, 3, 1); big_step(b, 4, 1);
                    w_local_get(b, 3); w_local_get(b, 2); w_i32_ge_u(b); w_br_if(b, 3);
                    w_local_get(b, 0); w_local_get(b, 3); w_i32_add(b); w_i32_load8_u(b, 8); w_local_tee(b, 5);
                    w_i32_const(b, 37); w_i32_eq(b); w_br_if(b, 2);
                    w_local_get(b, 5); w_i32_const(b, 128); w_i32_ge_u(b); w_br_if(b, 2);
                w_end(b);
                uri_plain_span(b);
                w_local_get(b, 8); w_i32_eqz(b);
                w_if(b, WT_VOID);
                    w_local_get(b, 3); w_local_get(b, 2); w_i32_eq(b); w_br_if(b, 3);
                    uri_decode_alloc(b, rt);
                w_end(b);
                w_local_get(b, 4); w_local_get(b, 0); w_local_get(b, 9); w_i32_add(b);
                w_i32_const(b, 8); w_i32_add(b);
                w_local_get(b, 3); w_local_get(b, 9); w_i32_sub(b); w_local_tee(b, 6); w_memory_copy(b);
                w_local_get(b, 4); w_local_get(b, 6); w_i32_add(b); w_local_set(b, 4);
                w_br(b, 1);
            w_end(b);
            w_local_get(b, 8); w_i32_eqz(b);
            w_if(b, WT_VOID); uri_decode_alloc(b, rt); w_end(b);
            w_local_get(b, 5); w_i32_const(b, 37); w_i32_ne(b);
            w_if(b, WT_VOID); w_read_wtf8(b);
            w_else(b);
                uri_op(b, BI_UNESCAPE); w_if(b, WT_VOID);
                    w_block(b, WT_VOID);
                        w_local_get(b, 2); w_local_get(b, 3); w_i32_sub(b); w_i32_const(b, 2); w_i32_lt_u(b); w_br_if(b, 0);
                        w_local_get(b, 0); w_local_get(b, 3); w_i32_add(b); w_i32_load8_u(b, 9); w_i32_const(b, 117); w_i32_eq(b);
                        w_if(b, WT_VOID); w_block(b, WT_VOID);
                            uri_hex(b, wm, rt, m, 4, true); w_br(b, 3);
                        w_end(b); w_br(b, 1); w_end(b);
                        uri_hex(b, wm, rt, m, 2, true); w_br(b, 1);
                    w_end(b);
                    w_i32_const(b, 37); w_local_set(b, 5); big_step(b, 3, 1);
                w_else(b); uri_decode(b, wm, rt, m); w_end(b);
            w_end(b);
            w_decode_emit(b, rt); w_br(b, 0);
        w_end(b); w_end(b);
    w_end(b);
    w_local_get(b, 8); w_i32_eqz(b);
    w_if(b, WT_VOID);
        w_local_get(b, 0); w_i64_extend_i32_u(b); w_i64_const(b, TAG_STR); w_i64_or(b); w_return(b);
    w_end(b);
    w_decode_finish(b);
    wm_set_func_body(wm, rt.fn_uri, 11, 1, 0, b[..]);
}
