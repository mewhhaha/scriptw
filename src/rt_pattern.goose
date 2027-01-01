// RegExp pattern construction and matching. Positions and captures are
// UTF-16 offsets. In Unicode mode a non-BMP scalar occupies two positions
// and its second position is marked so searches cannot start there.
import std;
import model;
import wasm_enc;
import rt_layout;
import rt_core;
import rt_obj;
import rt_bigint;
import unicode_data;

const RX_DOT: i64 = -3;
const RX_BEGIN: i64 = -4;
const RX_END: i64 = -5;
const RX_OPEN: i64 = -6;
const RX_CLOSE: i64 = -7;
const RX_ALT: i64 = -8;
const RX_CLASS: i64 = -9;
const RX_BOUNDARY: i64 = -10;
const RX_NONBOUNDARY: i64 = -11;
const RX_REF: i64 = -12;
const RX_BUFFER_START: i64 = -13;
const RX_BUFFER_END: i64 = -14;
const RX_FINAL_LINE: i64 = -15;
const RX_DIGIT: i64 = -20;
const RX_WORD: i64 = -22;
const RX_SPACE: i64 = -24;
const RX_NODE: i64 = 64;
// The pattern header is followed by the first-scalar screen: its state at
// +64 and one bit per ASCII scalar at +72. The nodes start after it.
const RX_SCREEN: i64 = 64;
const RX_SCREEN_BITS: i64 = 72;
const RX_HEADER: i64 = 96;
// The number of the function that matches the pattern, see rx_native.goose.
const RX_NATIVE: i64 = 20;
// The latest property table of the pattern, which links to the one before.
// Atoms hold negated addresses, and the collector cannot follow those.
const RX_TABLES: i64 = 24;
const RX_SCREEN_READY: i64 = 1;
const RX_SCREEN_SET: i64 = 2;      // a match must start with a listed scalar
const RX_SCREEN_WIDE: i64 = 4;     // non-ASCII scalars are listed as well
const RX_SCREEN_START: i64 = 8;    // a match must start at index zero
// A class node has no group fields. It keeps its ASCII members there,
// filled in by the first match that reaches it.
const RX_CLASS_READY: i64 = 20;
const RX_CLASS_BITS: i64 = 40;
const RX_BACKWARD: i64 = 256; // Internal direction bit, scoped like an inline modifier.
const RX_MAX_INPUT_BYTES: i64 = 268435440;

fn rx_eq(b: u8[>..]&, loc: i64, v: i64) {
    w_local_get(b, loc); w_i32_const(b, v); w_i32_eq(b);
}

fn rx_between(b: u8[>..]&, loc: i64, first: i64, last: i64) {
    w_local_get(b, loc); w_i32_const(b, first); w_i32_sub(b);
    w_i32_const(b, last - first); w_i32_le_u(b);
}

fn rx_add(b: u8[>..]&, loc: i64, v: i64) {
    w_local_get(b, loc); w_i32_const(b, v); w_i32_add(b);
}

fn rx_step(b: u8[>..]&, loc: i64, v: i64) {
    rx_add(b, loc, v); w_local_set(b, loc);
}

fn rx_const(b: u8[>..]&, loc: i64, v: i64) {
    w_i32_const(b, v); w_local_set(b, loc);
}

fn rx_store(b: u8[>..]&, ptr: i64, off: i64, value: i64) {
    w_local_get(b, ptr); w_local_get(b, value); w_i32_store(b, off);
}

fn rx_init(b: u8[>..]&, ptr: i64, off: i64, value: i64) {
    w_local_get(b, ptr); w_i32_const(b, value); w_i32_store(b, off);
}

fn rx_load(b: u8[>..]&, ptr: i64, off: i64, dst: i64) {
    w_local_get(b, ptr); w_i32_load(b, off); w_local_set(b, dst);
}

fn rx_at(b: u8[>..]&, ptr: i64, index: i64) {
    w_local_get(b, ptr); w_local_get(b, index); w_i32_const(b, 2); w_i32_shl(b); w_i32_add(b);
}

fn rx_peek(b: u8[>..]&, ptr: i64, off: i64, code: i64) {
    w_local_get(b, ptr); w_i32_load(b, off); w_i32_const(b, code); w_i32_eq(b);
}

fn emit_rx_units(wm: WasmModule&, rt: RtPlan&, m: Model&) {
    var b: u8[>..] = [];
    // 0 string, 1 full Unicode, 2..7 WTF-8 decoder, 8 buffer
    rx_load(b, 0, 0, 2);
    w_local_get(b, 2); w_i32_const(b, RX_MAX_INPUT_BYTES); w_i32_gt_u(b);
    w_if(b, WT_VOID); big_error(b, wm, rt, m, 3, "RegExp input too large"); w_end(b);
    rx_add(b, 2, 8); w_i32_const(b, 2); w_i32_shl(b); w_call(b, rt.fn_alloc); w_local_tee(b, 8);
    w_i32_const(b, 4); w_i32_add(b); w_local_set(b, 4);
    w_block(b, WT_VOID); w_loop(b, WT_VOID);
        // Copy eight plain characters at a time.
        w_local_get(b, 3); w_i32_const(b, 8); w_i32_add(b); w_local_get(b, 2); w_i32_le_u(b);
        w_if(b, WT_VOID);
            w_local_get(b, 0); w_local_get(b, 3); w_i32_add(b); w_i64_load(b, 8); w_i64_const(b, 0x8080808080808080 as! i64); w_i64_and(b); w_i64_eqz(b);
            w_if(b, WT_VOID);
                w_local_get(b, 0); w_local_get(b, 3); w_i32_add(b); w_local_set(b, 5);
                for i in 8 { w_local_get(b, 4); w_local_get(b, 5); w_i32_load8_u(b, 8 + i); w_i32_store(b, i * 4); }
                rx_step(b, 4, 32); rx_step(b, 3, 8); w_br(b, 2);
            w_end(b);
        w_end(b);
        w_local_get(b, 3); w_local_get(b, 2); w_i32_ge_u(b); w_br_if(b, 1);
        w_local_get(b, 0); w_local_get(b, 3); w_i32_add(b); w_i32_load8_u(b, 8); w_local_tee(b, 5);
        w_i32_const(b, 128); w_i32_lt_u(b);
        w_if(b, WT_VOID);
            rx_store(b, 4, 0, 5); rx_step(b, 4, 4); rx_step(b, 3, 1); w_br(b, 1);
        w_end(b);
        w_read_wtf8(b);
        w_local_get(b, 5); w_i32_const(b, 65536); w_i32_ge_u(b);
        w_if(b, WT_VOID);
            w_local_get(b, 4); w_local_get(b, 5); w_i32_const(b, 10); w_i32_shr_u(b);
            w_i32_const(b, 0xd7c0); w_i32_add(b); w_i32_store(b, 0); rx_step(b, 4, 4);
            w_local_get(b, 5); w_i32_const(b, 1023); w_i32_and(b); w_i32_const(b, 0xdc00); w_i32_or(b); w_local_set(b, 5);
        w_end(b);
        w_local_get(b, 1); w_i32_eqz(b); w_i32_eqz(b);
        rx_between(b, 5, 0xdc00, 0xdfff); w_i32_and(b);
        w_if(b, WT_VOID);
            rx_add(b, 4, -4); w_i32_load(b, 0); w_local_set(b, 6);
            rx_between(b, 6, 0xd800, 0xdbff);
            w_if(b, WT_VOID);
                rx_add(b, 4, -4); w_combine_surrogates(b, 6, 5); w_i32_store(b, 0); rx_const(b, 5, -2);
            w_end(b);
        w_end(b);
        rx_store(b, 4, 0, 5); rx_step(b, 4, 4); w_br(b, 0);
    w_end(b); w_end(b);
    for k in 6 { rx_init(b, 4, k * 4, -1); }
    w_local_get(b, 8); w_local_get(b, 4); w_local_get(b, 8); w_i32_sub(b);
    w_i32_const(b, 2); w_i32_shr_u(b); w_i32_const(b, 1); w_i32_sub(b); w_i32_store(b, 0);
    w_local_get(b, 8);
    wm_set_func_body(wm, rt.fn_rx_units, 7, 0, 0, b[..]);
}

// The view of a text is a buffer of its units, or the address of an ASCII
// text plus one. Both start with the length.
fn rx_view_len(b: u8[>..]&, view: i64) {
    w_local_get(b, view); w_i32_const(b, -2); w_i32_and(b); w_i32_load(b, 0);
}

fn emit_rx_slice(wm: WasmModule&, rt: const RtPlan&) {
    var b: u8[>..] = [];
    // 0 buffer, 1 start, 2 end, 3 output, 4 cursor, 5 scalar, 6 low
    rx_view_len(b, 0); w_local_tee(b, 3); w_local_get(b, 2); w_i32_lt_u(b);
    w_if(b, WT_VOID); w_local_get(b, 3); w_local_set(b, 2); w_end(b);
    w_local_get(b, 1); w_local_get(b, 2); w_i32_ge_u(b);
    w_if(b, WT_VOID); w_i32_const(b, 0); w_i32_const(b, 0); w_call(b, rt.fn_str_alloc); w_return(b); w_end(b);
    w_local_get(b, 0); w_i32_const(b, 1); w_i32_and(b);
    w_if(b, WT_VOID); rx_add(b, 0, -1); w_local_get(b, 1); w_local_get(b, 2); w_return_call(b, rt.fn_str_slice); w_end(b);
    w_local_get(b, 2); w_local_get(b, 1); w_i32_sub(b); w_i32_const(b, 3); w_i32_mul(b);
    w_call(b, rt.fn_alloc); w_local_tee(b, 3); w_local_set(b, 4);
    w_block(b, WT_VOID); w_loop(b, WT_VOID);
        w_local_get(b, 1); w_local_get(b, 2); w_i32_ge_u(b); w_br_if(b, 1);
        rx_at(b, 0, 1); w_i32_load(b, 4); w_local_set(b, 5); rx_step(b, 1, 1);
        w_local_get(b, 5); w_i32_const(b, 128); w_i32_lt_u(b);
        w_if(b, WT_VOID); w_local_get(b, 4); w_local_get(b, 5); w_i32_store8(b, 0); rx_step(b, 4, 1); w_br(b, 1); w_end(b);
        rx_eq(b, 5, -2); w_br_if(b, 0);
        rx_between(b, 5, 0xd800, 0xdbff); w_local_get(b, 1); w_local_get(b, 2); w_i32_lt_u(b); w_i32_and(b);
        w_if(b, WT_VOID);
            rx_at(b, 0, 1); w_i32_load(b, 4); w_local_set(b, 6);
            rx_between(b, 6, 0xdc00, 0xdfff);
            w_if(b, WT_VOID); w_combine_surrogates(b, 5, 6); w_local_set(b, 5); rx_step(b, 1, 1); w_end(b);
        w_end(b);
        w_local_get(b, 4); w_local_get(b, 5); w_call(b, rt.fn_encode_point); w_local_set(b, 4);
        w_br(b, 0);
    w_end(b); w_end(b);
    w_local_get(b, 3); w_local_get(b, 4); w_local_get(b, 3); w_i32_sub(b); w_call(b, rt.fn_str_alloc);
    wm_set_func_body(wm, rt.fn_rx_slice, 4, 0, 0, b[..]);
}

// Pattern header: state size, capture count, root, capture list, flags.
// Nodes contain the atom, next sibling, minimum, maximum, lazy, group
// slot, next alternative, flags, capture number, size of nested group
// slots, assertion kind, parent, name, next capture, class and inversion.
// Parsing locals: 0 pattern, 1 flags, 2 unit buffer, 3 cursor, 4 header,
// 5 node, 6 group, 7 state bytes, 8 captures, 9 capture tail, 10 code.
fn rx_take(b: u8[>..]&, dst: i64) {
    rx_load(b, 3, 0, dst); rx_step(b, 3, 4);
    rx_peek(b, 3, 0, -2); w_if(b, WT_VOID); rx_step(b, 3, 4); w_end(b);
}

fn rx_decimal(b: u8[>..]&, dst: i64) {
    rx_const(b, dst, 0);
    w_block(b, WT_VOID); w_loop(b, WT_VOID);
        rx_load(b, 3, 0, 17); rx_between(b, 17, 48, 57); w_i32_eqz(b); w_br_if(b, 1);
        w_local_get(b, dst); w_i32_const(b, 100000000); w_i32_lt_u(b);
        w_if(b, WT_VOID);
            w_local_get(b, dst); w_i32_const(b, 10); w_i32_mul(b); rx_add(b, 17, -48); w_i32_add(b); w_local_set(b, dst);
        w_end(b);
        rx_step(b, 3, 4); w_br(b, 0);
    w_end(b); w_end(b);
}

fn rx_quantifier(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&) {
    rx_load(b, 3, 0, 11);
    w_block(b, WT_VOID);
        rx_eq(b, 11, 42); rx_eq(b, 11, 43); w_i32_or(b); rx_eq(b, 11, 63); w_i32_or(b);
        w_if(b, WT_VOID);
            w_local_get(b, 5); rx_eq(b, 11, 43); w_i32_store(b, 8);
            rx_eq(b, 11, 63); w_i32_eqz(b); w_if(b, WT_VOID); rx_init(b, 5, 12, 2147483647); w_end(b);
        w_else(b);
            rx_eq(b, 11, 123); w_i32_eqz(b); w_br_if(b, 1);
            rx_load(b, 3, 4, 12); rx_between(b, 12, 48, 57); w_i32_eqz(b); w_br_if(b, 1);
            w_local_get(b, 3); w_local_set(b, 14); rx_step(b, 3, 4); rx_decimal(b, 12);
            w_local_get(b, 12); w_local_set(b, 13);
            rx_peek(b, 3, 0, 44);
            w_if(b, WT_VOID);
                rx_step(b, 3, 4); rx_load(b, 3, 0, 11); rx_between(b, 11, 48, 57);
                w_if(b, WT_VOID); rx_decimal(b, 13); w_else(b); rx_const(b, 13, 2147483647); w_end(b);
            w_end(b);
            rx_peek(b, 3, 0, 125); w_i32_eqz(b);
            w_if(b, WT_VOID); w_local_get(b, 14); w_local_set(b, 3); w_br(b, 2); w_end(b);
            w_local_get(b, 12); w_local_get(b, 13); w_i32_gt_u(b);
            w_if(b, WT_VOID); big_error(b, wm, rt, m, 4, "Invalid repetition range"); w_end(b);
            rx_store(b, 5, 8, 12); rx_store(b, 5, 12, 13);
        w_end(b);
        rx_load(b, 5, 0, 11);
        rx_eq(b, 11, RX_BEGIN); rx_eq(b, 11, RX_END); w_i32_or(b);
        rx_between(b, 11, RX_FINAL_LINE, RX_BUFFER_START); w_i32_or(b);
        rx_eq(b, 11, RX_BOUNDARY); w_i32_or(b); rx_eq(b, 11, RX_NONBOUNDARY); w_i32_or(b);
        w_local_get(b, 5); w_i32_load(b, 40); w_i32_eqz(b); w_i32_eqz(b);
        // Lookbehind is never quantifiable, even without u or v.
        w_local_get(b, 1); w_i32_const(b, 96 | RX_BACKWARD); w_i32_and(b);
        w_i32_eqz(b); w_i32_eqz(b); w_i32_and(b); w_i32_or(b);
        w_if(b, WT_VOID); big_error(b, wm, rt, m, 4, "Invalid quantified assertion"); w_end(b);
        rx_step(b, 3, 4);
        rx_peek(b, 3, 0, 63); w_if(b, WT_VOID); rx_step(b, 3, 4); rx_init(b, 5, 16, 1); w_end(b);
    w_end(b);
}

// Decode hex digits at the pattern cursor. Width 0 denotes a braced
// escape. Leading zeroes never count against the Unicode scalar limit.
fn rx_hex_digits(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&) {
    rx_const(b, 19, 0); rx_const(b, 20, 0);
    w_block(b, WT_VOID); w_loop(b, WT_VOID);
        rx_at(b, 3, 20); w_i32_load(b, 0); w_local_set(b, 21);
        rx_between(b, 21, 48, 57);
        w_if(b, WT_I32); rx_add(b, 21, -48);
        w_else(b);
            w_local_get(b, 21); w_i32_const(b, 32); w_i32_or(b); w_local_set(b, 21);
            rx_between(b, 21, 97, 102); w_i32_eqz(b); w_br_if(b, 2); rx_add(b, 21, -87);
        w_end(b);
        w_local_get(b, 19); w_i32_const(b, 4); w_i32_shl(b); w_i32_or(b); w_local_tee(b, 19);
        w_i32_const(b, 1114111); w_i32_gt_u(b);
        w_if(b, WT_VOID); big_error(b, wm, rt, m, 4, "Unicode escape out of range"); w_end(b);
        rx_step(b, 20, 1); w_local_get(b, 20); w_local_get(b, 18); w_i32_ne(b); w_br_if(b, 0);
    w_end(b); w_end(b);
}

fn rx_hex_escape(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&, dst: i64, name: bool) {
    w_i32_const(b, 2); w_i32_const(b, 4); rx_eq(b, dst, 120); w_select(b); w_local_set(b, 18);
    if name { rx_const(b, 26, 1); }
    else { w_local_get(b, 1); w_i32_const(b, 96); w_i32_and(b); w_i32_eqz(b); w_i32_eqz(b); w_local_set(b, 26); }
    rx_eq(b, dst, 117); rx_peek(b, 3, 0, 123); w_i32_and(b); w_local_get(b, 26); w_i32_and(b);
    w_if(b, WT_VOID); rx_const(b, 18, 0); rx_step(b, 3, 4); w_end(b);
    rx_hex_digits(b, wm, rt, m);
    rx_eq(b, 18, 0);
    w_if(b, WT_VOID);
        rx_at(b, 3, 20); w_i32_load(b, 0); w_i32_const(b, 125); w_i32_ne(b);
        w_local_get(b, 20); w_i32_eqz(b); w_i32_or(b);
        w_if(b, WT_VOID); big_error(b, wm, rt, m, 4, "Invalid Unicode escape"); w_end(b);
        rx_step(b, 3, 4);
    w_else(b);
        w_local_get(b, 20); w_local_get(b, 18); w_i32_ne(b);
        w_if(b, WT_VOID);
            w_local_get(b, 26); w_if(b, WT_VOID); big_error(b, wm, rt, m, 4, "Incomplete hex escape"); w_end(b);
            if !name { w_br(b, 3); }
        w_end(b);
    w_end(b);
    rx_at(b, 3, 20); w_local_set(b, 3); w_local_get(b, 19); w_local_set(b, dst);
    // Only two adjacent fixed-width Unicode escapes form one scalar.
    rx_between(b, dst, 0xd800, 0xdbff); rx_eq(b, 18, 4); w_i32_and(b);
    w_local_get(b, 26); w_i32_and(b); rx_peek(b, 3, 0, 92); w_i32_and(b); rx_peek(b, 3, 4, 117); w_i32_and(b);
    w_if(b, WT_VOID);
        rx_step(b, 3, 8); rx_hex_digits(b, wm, rt, m);
        rx_eq(b, 20, 4); rx_between(b, 19, 0xdc00, 0xdfff); w_i32_and(b);
        w_if(b, WT_VOID); w_combine_surrogates(b, dst, 19); w_local_set(b, dst); rx_step(b, 3, 16);
        w_else(b); rx_step(b, 3, -8); w_end(b);
    w_end(b);
}

// Decode group names into the already consumed part of the private
// pattern buffer. Resolve non-ASCII identifier classes once per pattern.
fn rx_name(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&) {
    rx_step(b, 3, 4); w_local_get(b, 3); w_local_tee(b, 15); w_local_set(b, 22);
    w_block(b, WT_VOID); w_loop(b, WT_VOID);
        rx_peek(b, 3, 0, 62); w_br_if(b, 1);
        rx_peek(b, 3, 0, -1); w_if(b, WT_VOID); big_error(b, wm, rt, m, 4, "Unterminated group name"); w_end(b);
        rx_take(b, 23);
        rx_eq(b, 23, 92);
        w_if(b, WT_VOID);
            rx_peek(b, 3, 0, 117); w_i32_eqz(b);
            w_if(b, WT_VOID); big_error(b, wm, rt, m, 4, "Invalid escape in group name"); w_end(b);
            rx_take(b, 23); rx_hex_escape(b, wm, rt, m, 23, true);
        w_else(b);
            rx_between(b, 23, 0xd800, 0xdbff);
            w_if(b, WT_VOID);
                rx_load(b, 3, 0, 24); rx_between(b, 24, 0xdc00, 0xdfff);
                w_if(b, WT_VOID); w_combine_surrogates(b, 23, 24); w_local_set(b, 23); rx_step(b, 3, 4); w_end(b);
            w_end(b);
        w_end(b);
        w_local_get(b, 22); w_local_get(b, 15); w_i32_ne(b); w_local_set(b, 24);
        w_local_get(b, 23); w_i32_const(b, 128); w_i32_lt_u(b);
        w_if(b, WT_I32);
            rx_between(b, 23, 65, 90); rx_between(b, 23, 97, 122); w_i32_or(b);
            rx_eq(b, 23, 95); w_i32_or(b); rx_eq(b, 23, 36); w_i32_or(b);
            rx_between(b, 23, 48, 57); w_local_get(b, 24); w_i32_and(b); w_i32_or(b);
        w_else(b);
            w_local_get(b, 24); w_if(b, WT_VOID);
            for k in 2 {
                if k == 1 { w_else(b); }
                let key: const u8[:] = if k == 0 { "ID_Continue" } else { "ID_Start" };
                let off = 32 + k * 4;
                rx_load(b, 4, off, 25); w_local_get(b, 25); w_i32_eqz(b);
                w_if(b, WT_VOID);
                    w_i32_const(b, rt_static_str(wm, rt, m, key)); w_i32_const(b, 0); w_call(b, rt.fn_rx_units); w_local_set(b, 25);
                    rx_add(b, 25, 4); rx_add(b, 25, (key.len + 1) * 4); w_call(b, rt.fn_rx_property); w_local_set(b, 25);
                    rx_store(b, 4, off, 25);
                w_end(b);
            }
            w_end(b);
            w_i32_const(b, 0); w_local_get(b, 25); w_i32_sub(b); w_local_get(b, 23); w_call(b, rt.fn_rx_member);
            rx_between(b, 23, 0x200c, 0x200d); w_local_get(b, 24); w_i32_and(b); w_i32_or(b);
        w_end(b);
        w_i32_eqz(b); w_if(b, WT_VOID); big_error(b, wm, rt, m, 4, "Invalid capture name"); w_end(b);
        // Preserve the two-unit width. The slice encoder reserves
        // three bytes per UTF-16 unit, including continuation slots.
        rx_store(b, 22, 0, 23); rx_step(b, 22, 4);
        w_local_get(b, 23); w_i32_const(b, 65536); w_i32_ge_u(b);
        w_if(b, WT_VOID); rx_init(b, 22, 0, -2); rx_step(b, 22, 4); w_end(b);
        w_br(b, 0);
    w_end(b); w_end(b);
    w_local_get(b, 22); w_local_get(b, 15); w_i32_eq(b);
    w_if(b, WT_VOID); big_error(b, wm, rt, m, 4, "Empty capture name"); w_end(b);
    w_local_get(b, 5); w_local_get(b, 2);
    for k in 2 {
        w_local_get(b, if k == 0 { 15 } else { 22 }); w_local_get(b, 2); w_i32_sub(b);
        w_i32_const(b, 2); w_i32_shr_u(b); w_i32_const(b, 1); w_i32_sub(b);
    }
    w_call(b, rt.fn_rx_slice); w_i32_wrap_i64(b); w_i32_store(b, 48); rx_step(b, 3, 4);
}

// Read a character or character-class escape. Negative atom values
// describe predicates. Positive values are literal Unicode scalars.
fn rx_escape_atom(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&, dst: i64, in_class: bool) {
    rx_take(b, dst);
    rx_eq(b, dst, 92);
    w_if(b, WT_VOID);
        rx_peek(b, 3, 0, -1); w_if(b, WT_VOID); big_error(b, wm, rt, m, 4, "Trailing backslash"); w_end(b);
        rx_take(b, dst);
        w_block(b, WT_VOID);
            rx_eq(b, dst, 112); rx_eq(b, dst, 80); w_i32_or(b);
            w_local_get(b, 1); w_i32_const(b, 96); w_i32_and(b); w_i32_eqz(b); w_i32_eqz(b); w_i32_and(b);
            w_if(b, WT_VOID);
                rx_peek(b, 3, 0, 123); w_i32_eqz(b);
                w_if(b, WT_VOID); big_error(b, wm, rt, m, 4, "Expected Unicode property"); w_end(b);
                rx_step(b, 3, 4); w_local_get(b, 3); w_local_set(b, 18);
                w_block(b, WT_VOID); w_loop(b, WT_VOID);
                    rx_peek(b, 3, 0, 125); w_br_if(b, 1);
                    rx_peek(b, 3, 0, -1); w_if(b, WT_VOID); big_error(b, wm, rt, m, 4, "Unterminated Unicode property"); w_end(b);
                    rx_step(b, 3, 4); w_br(b, 0);
                w_end(b); w_end(b);
                w_local_get(b, 18); w_local_get(b, 3); w_call(b, rt.fn_rx_property); w_local_set(b, 18);
                w_local_get(b, 18); w_local_get(b, 18); w_i32_load(b, 0); w_i32_const(b, 3); w_i32_shl(b); w_i32_add(b);
                w_local_get(b, 4); w_i32_load(b, RX_TABLES); w_i32_store(b, 8);
                rx_store(b, 4, RX_TABLES, 18);
                w_local_get(b, 18); w_i32_load(b, 4);
                w_if(b, WT_VOID);
                    w_local_get(b, 1); w_i32_const(b, 64); w_i32_and(b); w_i32_eqz(b);
                    rx_eq(b, dst, 80); w_i32_or(b);
                    if in_class { w_local_get(b, 5); w_i32_load(b, 60); w_i32_or(b); }
                    w_if(b, WT_VOID); big_error(b, wm, rt, m, 4, "Invalid property of strings"); w_end(b);
                    w_local_get(b, 5); w_local_get(b, 5); w_i32_load(b, 36);
                    w_local_get(b, 18); w_i32_load(b, 4); w_i32_or(b); w_i32_store(b, 36);
                w_end(b);
                w_i32_const(b, 0); w_local_get(b, 18);
                rx_eq(b, dst, 80); w_i32_or(b); w_i32_sub(b); w_local_set(b, dst);
                rx_step(b, 3, 4); w_br(b, 1);
            w_end(b);
            rx_eq(b, dst, 99); w_if(b, WT_VOID);
                rx_load(b, 3, 0, 18); rx_between(b, 18, 65, 90); rx_between(b, 18, 97, 122); w_i32_or(b);
                if in_class {
                    rx_between(b, 18, 48, 57); rx_eq(b, 18, 95); w_i32_or(b);
                    w_local_get(b, 1); w_i32_const(b, 96); w_i32_and(b); w_i32_eqz(b); w_i32_and(b); w_i32_or(b);
                }
                w_if(b, WT_VOID);
                    w_local_get(b, 18); w_i32_const(b, 31); w_i32_and(b); w_local_set(b, dst);
                    rx_step(b, 3, 4); w_br(b, 2);
                w_end(b);
                // Invalid legacy control escapes match a literal backslash,
                // leaving the c available to the following atom or range.
                w_local_get(b, 1); w_i32_const(b, 96); w_i32_and(b); w_i32_eqz(b);
                w_if(b, WT_VOID); rx_const(b, dst, 92); rx_step(b, 3, -4); w_br(b, 2); w_end(b);
            w_end(b);
            w_local_get(b, 1); w_i32_const(b, 96); w_i32_and(b); w_if(b, WT_VOID);
                rx_eq(b, dst, 48); rx_load(b, 3, 0, 18); rx_between(b, 18, 48, 57); w_i32_and(b);
                if in_class { rx_eq(b, dst, 66); w_i32_or(b); }
                w_if(b, WT_VOID); big_error(b, wm, rt, m, 4, "Invalid class or numeric escape"); w_end(b);
            w_end(b);
            // Parse the full decimal first. In non-Unicode mode an
            // out-of-range reference falls back to at most three octal
            // digits (at most two when the leading digit exceeds 3).
            rx_between(b, dst, 48, 57);
            w_local_get(b, 1); w_i32_const(b, 96); w_i32_and(b); w_i32_eqz(b); w_i32_and(b);
            w_if(b, WT_VOID);
                if !in_class {
                    rx_eq(b, dst, 48); w_i32_eqz(b);
                    w_if(b, WT_VOID);
                        w_local_get(b, 3); w_local_set(b, 33);
                        rx_step(b, 3, -4); rx_decimal(b, 12);
                        w_local_get(b, 12); w_local_get(b, 32); w_i32_le_u(b);
                        w_if(b, WT_VOID);
                            rx_store(b, 5, 32, 12); rx_const(b, dst, RX_REF); w_br(b, 3);
                        w_end(b);
                        w_local_get(b, 33); w_local_set(b, 3);
                    w_end(b);
                }
                rx_between(b, dst, 56, 57); w_br_if(b, 1);
                rx_step(b, dst, -48);
                for i in 2 {
                    rx_load(b, 3, 0, 18); rx_between(b, 18, 48, 55); w_i32_eqz(b); w_br_if(b, 1);
                    if i == 1 { w_local_get(b, dst); w_i32_const(b, 31); w_i32_gt_u(b); w_br_if(b, 1); }
                    w_local_get(b, dst); w_i32_const(b, 3); w_i32_shl(b); rx_add(b, 18, -48); w_i32_or(b);
                    w_local_set(b, dst); rx_step(b, 3, 4);
                }
                w_br(b, 1);
            w_end(b);
            let esc: const u8[:] = "dDwWsSbBfnrtv0";
            let values: i64[14] = [RX_DIGIT,RX_DIGIT-1,RX_WORD,RX_WORD-1,RX_SPACE,RX_SPACE-1,RX_BOUNDARY,RX_NONBOUNDARY,12,10,13,9,11,0];
            for k in 14 {
                rx_eq(b, dst, esc[k]); w_if(b, WT_VOID);
                    rx_const(b, dst, if in_class && k == 6 { 8 } else if in_class && k == 7 { 66 } else { values[k] }); w_br(b, 1);
                w_end(b);
            }
            if !in_class {
                rx_between(b, dst, 49, 57); w_if(b, WT_VOID);
                    rx_step(b, 3, -4); rx_decimal(b, 12); rx_store(b, 5, 32, 12);
                    w_local_get(b, 12); w_local_get(b, 4); w_i32_load(b, 40); w_i32_gt_u(b);
                    w_if(b, WT_VOID); rx_store(b, 4, 40, 12); w_end(b);
                    rx_const(b, dst, RX_REF); w_br(b, 1);
                w_end(b);
                rx_eq(b, dst, 107);
                w_local_get(b, 1); w_i32_const(b, 96); w_i32_and(b); w_local_get(b, 4); w_i32_load(b, 28);
                w_i32_or(b); w_i32_eqz(b); w_i32_eqz(b); w_i32_and(b);
                w_if(b, WT_VOID);
                    rx_peek(b, 3, 0, 60); w_i32_eqz(b);
                    w_if(b, WT_VOID); big_error(b, wm, rt, m, 4, "Expected capture name"); w_end(b);
                    rx_name(b, wm, rt, m); rx_const(b, dst, RX_REF);
                    rx_load(b, 4, 44, 18); rx_store(b, 5, 52, 18); rx_store(b, 4, 44, 5); w_br(b, 1);
                w_end(b);
            }
            rx_eq(b, dst, 120); rx_eq(b, dst, 117); w_i32_or(b);
            w_if(b, WT_VOID);
                rx_hex_escape(b, wm, rt, m, dst, false); w_br(b, 1);
            w_end(b);
            w_local_get(b, 1); w_i32_const(b, 96); w_i32_and(b);
            w_if(b, WT_VOID);
                for c in "^$\\.*+?()[]{}|/" { rx_eq(b, dst, c); w_br_if(b, 1); }
                if !in_class {
                    let assertions: i64[3] = [RX_BUFFER_START, RX_BUFFER_END, RX_FINAL_LINE];
                    for i in 3 {
                        rx_eq(b, dst, "AzZ"[i]); w_if(b, WT_VOID);
                            rx_const(b, dst, assertions[i]); w_br(b, 2);
                        w_end(b);
                    }
                }
                if in_class {
                    rx_eq(b, dst, 45); w_br_if(b, 1);
                    w_local_get(b, 1); w_i32_const(b, 64); w_i32_and(b); w_if(b, WT_VOID);
                        for c in "&!#%,:;<=>@\x60~" { rx_eq(b, dst, c); w_br_if(b, 2); }
                    w_end(b);
                }
                big_error(b, wm, rt, m, 4, "Invalid Unicode identity escape");
            w_end(b);
        w_end(b);
    w_else(b);
        if !in_class {
            rx_eq(b, dst, 46); w_if(b, WT_VOID); rx_const(b, dst, RX_DOT); w_end(b);
            rx_eq(b, dst, 94); w_if(b, WT_VOID); rx_const(b, dst, RX_BEGIN); w_end(b);
            rx_eq(b, dst, 36); w_if(b, WT_VOID); rx_const(b, dst, RX_END); w_end(b);
        }
    w_end(b);
}

// Each class stores its operands in source order. Operand words are low,
// high, next, operator (union/intersection/subtraction), nested class,
// and the scalar count for a string operand. A nested class records
// its parent at +20 so parsing uses no recursive calls.
fn rx_class_operand(b: u8[>..]&, rt: const RtPlan&) {
    w_i32_const(b, 24); w_call(b, rt.fn_alloc); w_local_set(b, 13);
    rx_load(b, 5, 48, 14); w_local_get(b, 14);
    w_if(b, WT_VOID); rx_store(b, 14, 8, 13);
    w_else(b); rx_store(b, 5, 56, 13); w_end(b);
    rx_store(b, 5, 48, 13); rx_store(b, 13, 12, 28); rx_const(b, 28, 0);
}

fn rx_class_open(b: u8[>..]&, quoted: bool) {
    rx_init(b, 5, 0, RX_CLASS); rx_step(b, 3, if quoted { 12 } else { 4 });
    if !quoted {
        rx_peek(b, 3, 0, 94); w_if(b, WT_VOID); rx_init(b, 5, 60, 1); rx_step(b, 3, 4); w_end(b);
    }
}

// Decode each ClassStringDisjunction alternative into its already
// consumed source units. Single scalars use normal range matching.
fn rx_class_strings(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&) {
    rx_class_open(b, true);
    w_block(b, WT_VOID); w_loop(b, WT_VOID);
        rx_class_operand(b, rt);
        w_local_get(b, 3); w_local_set(b, 29); rx_const(b, 30, 0);
        w_block(b, WT_VOID); w_loop(b, WT_VOID);
            rx_peek(b, 3, 0, 125); rx_peek(b, 3, 0, 124); w_i32_or(b); w_br_if(b, 1);
            rx_peek(b, 3, 0, -1); w_if(b, WT_VOID); big_error(b, wm, rt, m, 4, "Unterminated class string"); w_end(b);
            rx_escape_atom(b, wm, rt, m, 11, true);
            w_local_get(b, 11); w_i32_const(b, 0); w_i32_lt_s(b);
            w_if(b, WT_VOID); big_error(b, wm, rt, m, 4, "Invalid class string character"); w_end(b);
            rx_at(b, 29, 30); w_local_get(b, 11); w_i32_store(b, 0); rx_step(b, 30, 1); w_br(b, 0);
        w_end(b); w_end(b);
        rx_eq(b, 30, 1);
        w_if(b, WT_VOID); rx_store(b, 13, 0, 11); rx_store(b, 13, 4, 11);
        w_else(b);
            rx_store(b, 13, 0, 29); rx_add(b, 30, 1); w_local_set(b, 14); rx_store(b, 13, 20, 14);
            rx_init(b, 5, 36, 128);
            w_local_get(b, 30); w_local_get(b, 5); w_i32_load(b, 32); w_i32_gt_u(b);
            w_if(b, WT_VOID); rx_store(b, 5, 32, 30); w_end(b);
        w_end(b);
        rx_peek(b, 3, 0, 125); w_br_if(b, 1); rx_step(b, 3, 4); w_br(b, 0);
    w_end(b); w_end(b);
}

fn rx_class(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&) {
    rx_class_open(b, false);
    rx_const(b, 27, 0); rx_const(b, 28, 0);
    w_local_get(b, 1); w_i32_const(b, 64); w_i32_and(b); w_local_set(b, 31);
    w_block(b, WT_VOID); w_loop(b, WT_VOID);
        rx_peek(b, 3, 0, -1); w_if(b, WT_VOID); big_error(b, wm, rt, m, 4, "Unterminated character class"); w_end(b);
        w_block(b, WT_VOID);
            rx_peek(b, 3, 0, 93); w_br_if(b, 0);
            w_local_get(b, 31); w_if(b, WT_VOID);
                for k in 2 {
                    let op = if k == 0 { 38 } else { 45 };
                    rx_peek(b, 3, 0, op); rx_peek(b, 3, 4, op); w_i32_and(b);
                    w_if(b, WT_VOID); rx_const(b, 28, k + 1); rx_step(b, 3, 8); w_br(b, 3); w_end(b);
                }
                rx_peek(b, 3, 0, 92); rx_peek(b, 3, 4, 113); w_i32_and(b); rx_peek(b, 3, 8, 123); w_i32_and(b); w_local_set(b, 29);
                rx_peek(b, 3, 0, 91); w_local_get(b, 29); w_i32_or(b);
                w_if(b, WT_VOID);
                    rx_step(b, 27, 1); w_local_get(b, 27); w_i32_const(b, 256); w_i32_gt_u(b);
                    w_if(b, WT_VOID); big_error(b, wm, rt, m, 3, "RegExp class nesting limit"); w_end(b);
                    rx_class_operand(b, rt);
                    w_i32_const(b, RX_NODE); w_call(b, rt.fn_alloc); w_local_set(b, 14);
                    rx_store(b, 13, 16, 14); rx_store(b, 14, 20, 5); w_local_get(b, 14); w_local_set(b, 5);
                    w_local_get(b, 29); w_if(b, WT_VOID); rx_class_strings(b, wm, rt, m); w_br(b, 3); w_end(b);
                    rx_class_open(b, false); w_br(b, 3);
                w_end(b);
            w_end(b);
            rx_escape_atom(b, wm, rt, m, 11, true);
            w_local_get(b, 11); w_local_set(b, 12);
            rx_peek(b, 3, 0, 45); rx_peek(b, 3, 4, 93); w_i32_eqz(b); w_i32_and(b);
            rx_peek(b, 3, 4, -1); w_i32_eqz(b); w_i32_and(b);
            rx_peek(b, 3, 4, 45); w_i32_eqz(b); w_local_get(b, 31); w_i32_eqz(b); w_i32_or(b); w_i32_and(b);
            w_if(b, WT_VOID);
                rx_step(b, 3, 4); rx_escape_atom(b, wm, rt, m, 12, true);
                w_local_get(b, 1); w_i32_const(b, 96); w_i32_and(b);
                w_if(b, WT_VOID);
                    w_local_get(b, 11); w_local_get(b, 12); w_i32_or(b); w_i32_const(b, 0); w_i32_lt_s(b);
                    w_if(b, WT_VOID); big_error(b, wm, rt, m, 4, "Invalid class range endpoint"); w_end(b);
                w_end(b);
                // Legacy class escapes at either end of a range turn
                // the dash into its own literal union operand.
                w_local_get(b, 11); w_local_get(b, 12); w_i32_or(b); w_i32_const(b, 0); w_i32_lt_s(b);
                w_if(b, WT_VOID);
                    rx_class_operand(b, rt); rx_store(b, 13, 0, 11); rx_store(b, 13, 4, 11);
                    rx_class_operand(b, rt); rx_init(b, 13, 0, 45); rx_init(b, 13, 4, 45);
                    w_local_get(b, 12); w_local_set(b, 11);
                w_end(b);
                w_local_get(b, 11); w_local_get(b, 12); w_i32_gt_s(b);
                w_if(b, WT_VOID); big_error(b, wm, rt, m, 4, "Reversed character range"); w_end(b);
            w_end(b);
            rx_class_operand(b, rt); rx_store(b, 13, 0, 11); rx_store(b, 13, 4, 12); w_br(b, 1);
        w_end(b);
        rx_step(b, 3, 4); w_local_get(b, 27); w_i32_eqz(b); w_br_if(b, 1);
        rx_step(b, 27, -1); rx_load(b, 5, 20, 14);
        w_local_get(b, 14); w_local_get(b, 14); w_i32_load(b, 36); w_local_get(b, 5); w_i32_load(b, 36); w_i32_or(b); w_i32_store(b, 36);
        rx_load(b, 5, 32, 11); w_local_get(b, 11); w_local_get(b, 14); w_i32_load(b, 32); w_i32_gt_u(b);
        w_if(b, WT_VOID); rx_store(b, 14, 32, 11); w_end(b);
        w_local_get(b, 14); w_local_set(b, 5); w_br(b, 0);
    w_end(b); w_end(b);
}

// Named groups can share a name if a common ancestor separates them
// into distinct alternatives. +60 records the parent's current branch
// at the time the group is opened, before the next sibling is known.
fn rx_unique_name(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&) {
    rx_load(b, 4, 12, 14);
    w_block(b, WT_VOID); w_loop(b, WT_VOID);
        w_local_get(b, 14); w_i32_eqz(b); w_br_if(b, 1);
        w_block(b, WT_VOID);
            w_local_get(b, 14); w_i32_load(b, 48); w_i32_eqz(b); w_br_if(b, 0);
            w_local_get(b, 14); w_i32_load(b, 48); w_local_get(b, 5); w_i32_load(b, 48);
            w_call(b, rt.fn_str_eq); w_i32_eqz(b); w_br_if(b, 0);
            w_local_get(b, 14); w_local_set(b, 18); w_local_get(b, 5); w_local_set(b, 19);
            // Parents precede children in the node arena. Walk the later
            // parent up until the groups share the same enclosing group.
            w_loop(b, WT_VOID);
                rx_load(b, 18, 44, 20); rx_load(b, 19, 44, 21);
                w_local_get(b, 20); w_local_get(b, 21); w_i32_eq(b);
                w_if(b, WT_VOID);
                    w_local_get(b, 18); w_i32_load(b, 60); w_local_get(b, 19); w_i32_load(b, 60); w_i32_ne(b);
                    w_br_if(b, 2); big_error(b, wm, rt, m, 4, "Duplicate capture group name");
                w_end(b);
                w_local_get(b, 20); w_local_get(b, 21); w_i32_gt_u(b);
                w_if(b, WT_VOID); w_local_get(b, 20); w_local_set(b, 18);
                w_else(b); w_local_get(b, 21); w_local_set(b, 19); w_end(b);
                w_br(b, 0);
            w_end(b);
        w_end(b);
        rx_load(b, 14, 52, 14); w_br(b, 0);
    w_end(b); w_end(b);
}

fn rx_open_group(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&) {
    rx_init(b, 5, 0, RX_OPEN); rx_store(b, 5, 20, 7); rx_step(b, 7, 16);
    rx_store(b, 5, 44, 6); rx_load(b, 6, 4, 14); rx_store(b, 5, 60, 14);
    // The open group temporarily holds the tail of its alternatives in
    // +4. Closing the group replaces that with its next sibling.
    rx_store(b, 5, 4, 5); w_local_get(b, 5); w_local_set(b, 6);
    rx_step(b, 3, 4); rx_const(b, 12, 1);
    rx_peek(b, 3, 0, 63);
    w_if(b, WT_VOID);
        rx_step(b, 3, 4); rx_const(b, 12, 0);
        w_block(b, WT_VOID);
            rx_peek(b, 3, 0, 60); rx_peek(b, 3, 4, 33); rx_peek(b, 3, 4, 61); w_i32_or(b); w_i32_eqz(b); w_i32_and(b);
            w_if(b, WT_VOID); rx_const(b, 12, 1); rx_name(b, wm, rt, m); rx_unique_name(b, wm, rt, m); w_br(b, 1); w_end(b);
            rx_peek(b, 3, 0, 60); w_local_tee(b, 13);
            w_if(b, WT_VOID); rx_step(b, 3, 4); w_end(b);
            rx_peek(b, 3, 0, 61); rx_peek(b, 3, 0, 33); w_i32_or(b);
            w_if(b, WT_VOID);
                w_local_get(b, 1); w_i32_const(b, -1 - RX_BACKWARD); w_i32_and(b);
                w_local_get(b, 13); w_i32_const(b, RX_BACKWARD); w_i32_mul(b); w_i32_or(b); w_local_set(b, 1);
                w_local_get(b, 5); rx_peek(b, 3, 0, 33); w_i32_const(b, 1); w_i32_add(b); w_i32_store(b, 40);
                rx_step(b, 3, 4); w_br(b, 1);
            w_end(b);
            // Inline modifiers apply until the matching closing parenthesis.
            rx_const(b, 13, 0); rx_const(b, 14, 0);
            w_block(b, WT_VOID); w_loop(b, WT_VOID);
                rx_peek(b, 3, 0, 58); w_br_if(b, 1);
                rx_peek(b, 3, 0, 45); w_if(b, WT_VOID);
                    w_local_get(b, 13); w_if(b, WT_VOID); big_error(b, wm, rt, m, 4, "Duplicate modifier separator"); w_end(b);
                    rx_const(b, 13, 1); rx_step(b, 3, 4); w_br(b, 1);
                w_end(b);
                let modifiers: const u8[:] = "ims";
                for k in 3 {
                    rx_peek(b, 3, 0, modifiers[k]);
                    w_if(b, WT_VOID);
                        let mask = 2 << k;
                        w_local_get(b, 14); w_i32_const(b, mask); w_i32_and(b);
                        w_if(b, WT_VOID); big_error(b, wm, rt, m, 4, "Duplicate RegExp modifier"); w_end(b);
                        w_local_get(b, 14); w_i32_const(b, mask); w_i32_or(b); w_local_set(b, 14);
                        w_local_get(b, 13); w_if(b, WT_VOID);
                            w_local_get(b, 1); w_i32_const(b, -1 - mask); w_i32_and(b); w_local_set(b, 1);
                        w_else(b);
                            w_local_get(b, 1); w_i32_const(b, mask); w_i32_or(b); w_local_set(b, 1);
                        w_end(b);
                        rx_step(b, 3, 4); w_br(b, 1);
                    w_end(b);
                }
                big_error(b, wm, rt, m, 4, "Invalid RegExp group");
            w_end(b); w_end(b); rx_step(b, 3, 4);
            w_local_get(b, 13); w_local_get(b, 14); w_i32_eqz(b); w_i32_and(b);
            w_if(b, WT_VOID); big_error(b, wm, rt, m, 4, "Missing RegExp modifier"); w_end(b);
        w_end(b);
    w_end(b);
    w_local_get(b, 12); w_if(b, WT_VOID);
        rx_step(b, 8, 1); rx_store(b, 5, 32, 8);
        w_local_get(b, 9); w_if(b, WT_VOID); rx_store(b, 9, 52, 5);
        w_else(b); rx_store(b, 4, 12, 5); w_end(b);
        w_local_get(b, 5); w_local_set(b, 9);
    w_end(b);
}

// Finalize each branch independently. Lookbehind evaluates terms in
// reverse order, while alternatives and capture numbers stay in source
// order. Nested groups already have their own entry and next sibling.
fn rx_finish_branch(b: u8[>..]&) {
    rx_load(b, 6, 4, 11); rx_add(b, 11, RX_NODE); w_local_set(b, 12);
    w_local_get(b, 1); w_i32_const(b, RX_BACKWARD); w_i32_and(b);
    w_if(b, WT_VOID);
        w_local_get(b, 5); w_local_set(b, 13);
        w_block(b, WT_VOID); w_loop(b, WT_VOID);
            w_local_get(b, 12); w_local_get(b, 5); w_i32_eq(b); w_br_if(b, 1);
            rx_load(b, 12, 4, 14); rx_store(b, 12, 4, 13);
            w_local_get(b, 12); w_local_set(b, 13); w_local_get(b, 14); w_local_set(b, 12); w_br(b, 0);
        w_end(b); w_end(b);
        w_local_get(b, 13); w_local_set(b, 12);
    w_end(b);
    rx_store(b, 11, 56, 12);
}

// A braced Unicode escape consumes a single atom even with millions
// of leading zeroes. Compact that padding in the private decoder buffer
// before sizing the node arena. The externally visible source is untouched.
fn rx_compact_escapes(b: u8[>..]&) {
    w_local_get(b, 2); w_i32_load(b, 0); w_i32_const(b, 4096); w_i32_ge_u(b);
    w_local_get(b, 1); w_i32_const(b, 96); w_i32_and(b); w_i32_eqz(b); w_i32_eqz(b); w_i32_and(b);
    w_if(b, WT_VOID);
        w_local_get(b, 3); w_local_tee(b, 11); w_local_set(b, 13);
        w_block(b, WT_VOID); w_loop(b, WT_VOID);
            rx_peek(b, 11, 0, -1); w_br_if(b, 1);
            rx_peek(b, 11, 0, 92); rx_peek(b, 11, 4, -1); w_i32_eqz(b); w_i32_and(b);
            w_if(b, WT_VOID);
                rx_peek(b, 11, 4, 117); rx_peek(b, 11, 8, 123); w_i32_and(b);
                w_if(b, WT_VOID);
                    w_local_get(b, 13); w_local_get(b, 11); w_i32_const(b, 12); w_memory_copy(b);
                    rx_step(b, 11, 12); rx_step(b, 13, 12);
                    // Leave at least one zero, including in an all-zero escape.
                    w_block(b, WT_VOID); w_loop(b, WT_VOID);
                        rx_peek(b, 11, 0, 48); rx_peek(b, 11, 4, 48); w_i32_and(b); w_i32_eqz(b); w_br_if(b, 1);
                        rx_step(b, 11, 4); w_br(b, 0);
                    w_end(b); w_end(b);
                    w_br(b, 2);
                w_end(b);
                // Copy escaped backslashes in pairs.
                w_local_get(b, 13); w_local_get(b, 11); w_i64_load(b, 0); w_i64_store(b, 0);
                rx_step(b, 11, 8); rx_step(b, 13, 8); w_br(b, 1);
            w_end(b);
            w_local_get(b, 13); w_local_get(b, 11); w_i32_load(b, 0); w_i32_store(b, 0);
            rx_step(b, 11, 4); rx_step(b, 13, 4); w_br(b, 0);
        w_end(b); w_end(b);
        for k in 6 { rx_init(b, 13, k * 4, -1); }
        w_local_get(b, 2); w_local_get(b, 13); w_local_get(b, 3); w_i32_sub(b);
        w_i32_const(b, 2); w_i32_shr_u(b); w_i32_store(b, 0);
    w_end(b);
}

fn emit_rx_compile(wm: WasmModule&, rt: RtPlan&, m: Model&) {
    var b: u8[>..] = [];
    w_local_get(b, 0); w_local_get(b, 1); w_i32_const(b, 96); w_i32_and(b);
    w_call(b, rt.fn_rx_units); w_local_set(b, 2); rx_add(b, 2, 4); w_local_set(b, 3);
    rx_compact_escapes(b);
    w_local_get(b, 2); w_i32_load(b, 0); w_i32_const(b, 4194304); w_i32_gt_u(b);
    w_if(b, WT_VOID); big_error(b, wm, rt, m, 3, "RegExp pattern too large"); w_end(b);
    w_local_get(b, 2); w_i32_load(b, 0); w_i32_const(b, 5); w_i32_add(b);
    w_i32_const(b, RX_NODE); w_i32_mul(b); w_call(b, rt.fn_alloc); w_local_set(b, 4);
    // Local 32 counts captures, including forward references. It
    // disambiguates decimal references from legacy octal escapes.
    // In a legacy pattern without named groups, backslash-k is an
    // identity escape. Look ahead for declarations, including forward
    // references, while excluding escaped parentheses and classes.
    w_local_get(b, 3); w_local_set(b, 11);
    w_block(b, WT_VOID); w_loop(b, WT_VOID);
        rx_peek(b, 11, 0, -1); w_br_if(b, 1);
        rx_peek(b, 11, 0, 92); rx_peek(b, 11, 4, -1); w_i32_eqz(b); w_i32_and(b);
        w_if(b, WT_VOID); rx_step(b, 11, 8); w_br(b, 1); w_end(b);
        rx_peek(b, 11, 0, 91); w_if(b, WT_VOID); rx_const(b, 12, 1); w_end(b);
        rx_peek(b, 11, 0, 93); w_if(b, WT_VOID); rx_const(b, 12, 0); w_end(b);
        rx_peek(b, 11, 0, 40); w_local_get(b, 12); w_i32_eqz(b); w_i32_and(b);
        w_if(b, WT_VOID);
            rx_peek(b, 11, 4, 63); rx_peek(b, 11, 8, 60); w_i32_and(b);
            rx_peek(b, 11, 12, 61); rx_peek(b, 11, 12, 33); w_i32_or(b); w_i32_eqz(b); w_i32_and(b);
            w_if(b, WT_VOID); rx_init(b, 4, 28, 1); rx_step(b, 32, 1);
            w_else(b);
                rx_peek(b, 11, 4, 63); w_i32_eqz(b);
                w_if(b, WT_VOID); rx_step(b, 32, 1); w_end(b);
            w_end(b);
        w_end(b);
        rx_step(b, 11, 4); w_br(b, 0);
    w_end(b); w_end(b);
    rx_add(b, 4, RX_HEADER); w_local_set(b, 6); rx_store(b, 4, 8, 6); rx_store(b, 4, 16, 1);
    rx_init(b, 6, 0, RX_OPEN); rx_store(b, 6, 4, 6); rx_init(b, 6, 20, 16);
    rx_init(b, 6, 8, 1); rx_init(b, 6, 12, 1); rx_const(b, 7, 32);
    rx_add(b, 6, RX_NODE); w_local_set(b, 5);
    w_block(b, WT_VOID); w_loop(b, WT_VOID);
        rx_init(b, 5, 8, 1); rx_init(b, 5, 12, 1); rx_store(b, 5, 28, 1);
        w_local_get(b, 5); rx_add(b, 5, RX_NODE); w_i32_store(b, 4);
        rx_load(b, 3, 0, 10);
        rx_eq(b, 10, 40); w_if(b, WT_VOID);
            rx_open_group(b, wm, rt, m); rx_step(b, 5, RX_NODE); w_br(b, 1);
        w_end(b);
        rx_eq(b, 10, 124); w_if(b, WT_VOID);
            rx_finish_branch(b);
            rx_init(b, 5, 0, RX_ALT); rx_store(b, 5, 44, 6);
            rx_load(b, 6, 4, 11); rx_store(b, 11, 24, 5); rx_store(b, 6, 4, 5);
            rx_step(b, 3, 4); rx_step(b, 5, RX_NODE); w_br(b, 1);
        w_end(b);
        rx_eq(b, 10, 41); rx_eq(b, 10, -1); w_i32_or(b);
        w_if(b, WT_VOID);
            rx_finish_branch(b);
            rx_init(b, 5, 0, RX_CLOSE); rx_store(b, 5, 44, 6);
            w_local_get(b, 6); rx_add(b, 5, RX_NODE); w_i32_store(b, 4);
            w_local_get(b, 6); w_local_get(b, 7); w_local_get(b, 6); w_i32_load(b, 20); w_i32_sub(b); w_i32_store(b, 36);
            rx_load(b, 6, 44, 11);
            w_local_get(b, 11); w_i32_eqz(b); rx_eq(b, 10, -1); w_i32_ne(b);
            w_if(b, WT_VOID); big_error(b, wm, rt, m, 4, "Unmatched RegExp parenthesis"); w_end(b);
            rx_eq(b, 10, -1); w_br_if(b, 2);
            w_local_get(b, 5); w_local_set(b, 16); w_local_get(b, 6); w_local_set(b, 5);
            rx_load(b, 5, 44, 6); rx_step(b, 3, 4);
            rx_quantifier(b, wm, rt, m); rx_load(b, 5, 28, 1);
            w_local_get(b, 16); w_local_set(b, 5);
        w_else(b);
            rx_eq(b, 10, 91);
            w_if(b, WT_VOID); rx_class(b, wm, rt, m);
            w_else(b);
                rx_eq(b, 10, 123); w_if(b, WT_VOID);
                    rx_init(b, 5, 0, RX_BEGIN); rx_quantifier(b, wm, rt, m);
                w_end(b);
                rx_eq(b, 10, 123); rx_eq(b, 10, 125); w_i32_or(b); rx_eq(b, 10, 93); w_i32_or(b);
                w_local_get(b, 1); w_i32_const(b, 96); w_i32_and(b); w_i32_eqz(b); w_i32_eqz(b); w_i32_and(b);
                w_if(b, WT_VOID); big_error(b, wm, rt, m, 4, "Unescaped RegExp delimiter"); w_end(b);
                rx_eq(b, 10, 42); rx_eq(b, 10, 43); w_i32_or(b); rx_eq(b, 10, 63); w_i32_or(b);
                w_if(b, WT_VOID); big_error(b, wm, rt, m, 4, "Nothing to repeat"); w_end(b);
                rx_escape_atom(b, wm, rt, m, 10, false); rx_store(b, 5, 0, 10);
            w_end(b);
            rx_quantifier(b, wm, rt, m);
        w_end(b);
        rx_step(b, 5, RX_NODE); w_br(b, 0);
    w_end(b); w_end(b);
    w_local_get(b, 1); w_i32_const(b, 96); w_i32_and(b);
    w_if(b, WT_VOID);
        w_local_get(b, 4); w_i32_load(b, 40); w_local_get(b, 8); w_i32_gt_u(b);
        w_if(b, WT_VOID); big_error(b, wm, rt, m, 4, "Invalid decimal escape"); w_end(b);
    w_end(b);
    // Resolve named references after all captures have been parsed.
    // Validate even references on paths that will never be executed.
    rx_load(b, 4, 44, 11);
    w_block(b, WT_VOID); w_loop(b, WT_VOID);
        w_local_get(b, 11); w_i32_eqz(b); w_br_if(b, 1);
        rx_load(b, 4, 12, 12);
        w_block(b, WT_VOID); w_loop(b, WT_VOID);
            w_local_get(b, 12); w_i32_eqz(b);
            w_if(b, WT_VOID); big_error(b, wm, rt, m, 4, "Unknown capture name"); w_end(b);
            rx_load(b, 12, 48, 13);
            w_local_get(b, 13); w_if(b, WT_VOID);
                w_local_get(b, 13); w_local_get(b, 11); w_i32_load(b, 48); w_call(b, rt.fn_str_eq); w_br_if(b, 2);
            w_end(b);
            rx_load(b, 12, 52, 12); w_br(b, 0);
        w_end(b); w_end(b);
        rx_load(b, 11, 52, 11); w_br(b, 0);
    w_end(b); w_end(b);
    // Store a required ASCII prefix as a short byte string in the
    // unused tail of the pattern header. Only a single top-level branch
    // with mandatory literal atoms can prove a miss. Stop at variable
    // repetition, or before letters when case folding is enabled.
    rx_load(b, 4, 8, 11);
    w_local_get(b, 11); w_i32_load(b, 24); w_i32_eqz(b);
    w_if(b, WT_VOID);
        rx_load(b, 11, 56, 11); rx_const(b, 12, 0);
        w_block(b, WT_VOID); w_loop(b, WT_VOID);
            rx_load(b, 11, 0, 13);
            w_local_get(b, 13); w_i32_const(b, 127); w_i32_gt_u(b); w_br_if(b, 1);
            w_local_get(b, 11); w_i32_load(b, 8); w_i32_eqz(b); w_br_if(b, 1);
            w_local_get(b, 11); w_i32_load(b, 28); w_i32_const(b, 2); w_i32_and(b);
            w_if(b, WT_VOID); w_local_get(b, 13); w_i32_const(b, 65); w_i32_ge_u(b); w_br_if(b, 2); w_end(b);
            w_local_get(b, 4); w_local_get(b, 12); w_i32_add(b); w_local_get(b, 13); w_i32_store8(b, 56);
            rx_step(b, 12, 1); rx_eq(b, 12, 8); w_br_if(b, 1);
            rx_peek(b, 11, 12, 1); w_i32_eqz(b); w_br_if(b, 1);
            rx_load(b, 11, 4, 11); w_br(b, 0);
        w_end(b); w_end(b);
        rx_store(b, 4, 48, 12);
    w_end(b);
    rx_store(b, 4, 0, 7); rx_store(b, 4, 4, 8); w_local_get(b, 4);
    wm_set_func_body(wm, rt.fn_rx_compile, 32, 0, 0, b[..]);
}

// Lookup the next scalar with the same Canonicalize result. Most case
// pairs are contiguous runs or alternating upper/lower code points.
fn emit_rx_case(wm: WasmModule&, rt: RtPlan&) {
    var b: u8[>..] = [];
    var table: u8[>..] = [];
    unicode_fold_unicode(table);
    let offset = rt_align8(rt.data_end);
    let split = table.len;
    unicode_fold_legacy(table);
    wm_add_data(wm, offset, table[..]);
    rt.data_end = rt_align8(offset + table.len);
    w_local_get(b, 1); w_i32_const(b, 96); w_i32_and(b);
    w_if(b, WT_VOID); rx_const(b, 2, offset); rx_const(b, 4, split / 12);
    w_else(b); rx_const(b, 2, offset + split); rx_const(b, 4, (table.len - split) / 12); w_end(b);
    w_block(b, WT_VOID); w_loop(b, WT_VOID);
        w_local_get(b, 3); w_local_get(b, 4); w_i32_ge_u(b); w_br_if(b, 1);
        w_local_get(b, 3); w_local_get(b, 4); w_i32_add(b); w_i32_const(b, 1); w_i32_shr_u(b); w_local_set(b, 5);
        w_local_get(b, 2); w_local_get(b, 5); w_i32_const(b, 12); w_i32_mul(b); w_i32_add(b); w_local_set(b, 6);
        rx_load(b, 6, 0, 7);
        w_local_get(b, 0); w_local_get(b, 7); w_i32_lt_u(b);
        w_if(b, WT_VOID); w_local_get(b, 5); w_local_set(b, 4); w_br(b, 1); w_end(b);
        w_local_get(b, 0); w_local_get(b, 6); w_i32_load(b, 4); w_i32_gt_u(b);
        w_if(b, WT_VOID); rx_add(b, 5, 1); w_local_set(b, 3); w_br(b, 1); w_end(b);
        rx_load(b, 6, 8, 8); rx_eq(b, 8, -2147483648);
        w_if(b, WT_VOID);
            w_local_get(b, 0); w_local_get(b, 7); w_i32_sub(b); w_i32_const(b, 1); w_i32_xor(b);
            w_local_get(b, 7); w_i32_add(b); w_return(b);
        w_end(b);
        w_local_get(b, 0); w_local_get(b, 8); w_i32_add(b); w_return(b);
    w_end(b); w_end(b);
    w_local_get(b, 0);
    wm_set_func_body(wm, rt.fn_rx_case, 7, 0, 0, b[..]);
}

fn rx_word(b: u8[>..]&, c: i64, flags: i64) {
    rx_between(b, c, 48, 57); rx_between(b, c, 65, 90); w_i32_or(b);
    rx_between(b, c, 97, 122); w_i32_or(b); rx_eq(b, c, 95); w_i32_or(b);
    // The only non-ASCII characters folding into the ASCII word set.
    rx_eq(b, c, 0x17f); rx_eq(b, c, 0x212a); w_i32_or(b);
    w_local_get(b, flags); w_i32_const(b, 2); w_i32_and(b); w_i32_eqz(b); w_i32_eqz(b); w_i32_and(b);
    w_local_get(b, flags); w_i32_const(b, 96); w_i32_and(b); w_i32_eqz(b); w_i32_eqz(b); w_i32_and(b); w_i32_or(b);
}

fn rx_line(b: u8[>..]&, c: i64) {
    rx_eq(b, c, 10); rx_eq(b, c, 13); w_i32_or(b); rx_between(b, c, 8232, 8233); w_i32_or(b);
}

fn rx_in_range(b: u8[>..]&, c: i64, lo: i64, hi: i64) {
    w_local_get(b, c); w_local_get(b, lo); w_i32_ge_u(b);
    w_local_get(b, c); w_local_get(b, hi); w_i32_le_u(b); w_i32_and(b);
}

// Combine a single operand with the accumulated set membership.
fn rx_class_combine(b: u8[>..]&, item: i64, found: i64, result: i64) {
    rx_peek(b, item, 12, 0);
    w_if(b, WT_I32); w_local_get(b, result); w_local_get(b, found); w_i32_or(b);
    w_else(b);
        w_local_get(b, result); w_local_get(b, found); rx_peek(b, item, 12, 2); w_i32_xor(b); w_i32_and(b);
    w_end(b); w_local_set(b, result);
}

// Longer strings use the same operators as scalars. A candidate is
// identified by a span of input units and its Unicode trie terminal.
fn emit_rx_set(wm: WasmModule&, rt: const RtPlan&) {
    var b: u8[>..] = [];
    // 0 node, 1 begin, 2 end, 3 terminal, 4 flags, 5 item, 6 result,
    // 7 found, 8 operand, 9 cursor, 10 length+1, 11..14 comparison
    rx_load(b, 0, 56, 5);
    w_block(b, WT_VOID); w_loop(b, WT_VOID);
        w_local_get(b, 5); w_i32_eqz(b); w_br_if(b, 1);
        rx_const(b, 7, 0);
        w_block(b, WT_VOID);
            rx_load(b, 5, 16, 8);
            w_local_get(b, 8); w_if(b, WT_VOID);
                w_local_get(b, 8); for k in 4 { w_local_get(b, k + 1); }
                w_call(b, rt.fn_rx_set); w_local_set(b, 7); w_br(b, 1);
            w_end(b);
            rx_load(b, 5, 0, 8); rx_load(b, 5, 20, 10);
            w_local_get(b, 10); w_i32_eqz(b); w_if(b, WT_VOID);
                w_local_get(b, 8); w_i32_const(b, -25); w_i32_ge_s(b); w_br_if(b, 1);
                w_i32_const(b, 0); w_local_get(b, 8); w_i32_sub(b); w_i32_const(b, -2); w_i32_and(b);
                w_i32_load(b, 4); w_local_get(b, 3); w_i32_and(b); w_i32_eqz(b); w_i32_eqz(b); w_local_set(b, 7);
                w_br(b, 1);
            w_end(b);
            w_local_get(b, 1); w_local_set(b, 9);
            w_block(b, WT_VOID); w_loop(b, WT_VOID);
                rx_step(b, 10, -1); w_local_get(b, 10); w_i32_eqz(b); w_br_if(b, 1);
                w_local_get(b, 9); w_local_get(b, 2); w_i32_ge_u(b); w_br_if(b, 2);
                rx_load(b, 8, 0, 11); rx_step(b, 8, 4); rx_load(b, 9, 0, 12); rx_step(b, 9, 4);
                rx_peek(b, 9, 0, -2); w_if(b, WT_VOID); rx_step(b, 9, 4); w_end(b);
                w_local_get(b, 11); w_local_get(b, 12); w_i32_eq(b); w_br_if(b, 0);
                w_local_get(b, 4); w_i32_const(b, 2); w_i32_and(b); w_i32_eqz(b); w_br_if(b, 2);
                w_local_get(b, 11); w_local_set(b, 13);
                w_loop(b, WT_VOID);
                    w_local_get(b, 13); w_local_get(b, 4); w_call(b, rt.fn_rx_case); w_local_tee(b, 13);
                    w_local_get(b, 12); w_i32_eq(b); w_br_if(b, 1);
                    w_local_get(b, 13); w_local_get(b, 11); w_i32_ne(b); w_br_if(b, 0);
                w_end(b); w_br(b, 2);
            w_end(b); w_end(b);
            w_local_get(b, 9); w_local_get(b, 2); w_i32_eq(b); w_local_set(b, 7);
        w_end(b);
        rx_class_combine(b, 5, 7, 6); rx_load(b, 5, 8, 5); w_br(b, 0);
    w_end(b); w_end(b);
    w_local_get(b, 6);
    wm_set_func_body(wm, rt.fn_rx_set, 9, 0, 0, b[..]);
}

// Match one scalar against a literal, dot or a list of ranges.
fn emit_rx_atom(wm: WasmModule&, rt: const RtPlan&) {
    var b: u8[>..] = [];
    // 0 node, 1 scalar, 2 flags, 3 lo, 4 hi, 5 range, 6 invert, 7 result
    rx_load(b, 0, 0, 3);
    rx_eq(b, 3, RX_DOT); w_if(b, WT_VOID);
        rx_line(b, 1); w_i32_eqz(b); w_local_get(b, 2); w_i32_const(b, 8); w_i32_and(b); w_i32_or(b); w_return(b);
    w_end(b);
    rx_eq(b, 3, RX_CLASS); w_if(b, WT_VOID);
        rx_load(b, 0, 56, 5); rx_load(b, 0, 60, 6);
        w_local_get(b, 5); w_i32_eqz(b); w_if(b, WT_VOID); w_local_get(b, 6); w_return(b); w_end(b);
    w_end(b);
    w_block(b, WT_VOID); w_loop(b, WT_VOID);
        w_block(b, WT_VOID);
            w_local_get(b, 5); w_if(b, WT_VOID);
                w_local_get(b, 5); w_i32_load(b, 16);
                w_if(b, WT_VOID);
                    w_local_get(b, 5); w_i32_load(b, 16); w_local_get(b, 1); w_local_get(b, 2);
                    w_call(b, rt.fn_rx_atom); w_local_set(b, 7); w_br(b, 2);
                w_end(b);
                w_local_get(b, 5); w_i32_load(b, 20);
                w_if(b, WT_VOID); rx_const(b, 7, 0); w_br(b, 2); w_end(b);
            w_end(b);
            w_local_get(b, 5);
            w_if(b, WT_VOID); rx_load(b, 5, 0, 3); rx_load(b, 5, 4, 4);
            w_else(b); w_local_get(b, 3); w_local_set(b, 4); w_end(b);
            w_local_get(b, 3); w_i32_const(b, 0); w_i32_lt_s(b);
            w_if(b, WT_VOID);
                w_local_get(b, 3); w_i32_const(b, -25); w_i32_lt_s(b);
                w_if(b, WT_VOID);
                    // In v-mode complement the folded set. In u-mode
                    // complement each member before closing over case.
                    w_local_get(b, 3); w_i32_const(b, 1); w_i32_and(b);
                    w_local_get(b, 2); w_i32_const(b, 64); w_i32_and(b); w_i32_eqz(b); w_i32_eqz(b); w_i32_and(b); w_local_set(b, 9);
                    w_local_get(b, 1); w_local_set(b, 8);
                    w_block(b, WT_VOID); w_loop(b, WT_VOID);
                        w_local_get(b, 3); w_local_get(b, 8); w_call(b, rt.fn_rx_member); w_local_tee(b, 7);
                        w_local_get(b, 9); w_i32_ne(b); w_br_if(b, 1);
                        w_local_get(b, 2); w_i32_const(b, 2); w_i32_and(b); w_i32_eqz(b); w_br_if(b, 1);
                        w_local_get(b, 8); w_local_get(b, 2); w_call(b, rt.fn_rx_case); w_local_tee(b, 8);
                        w_local_get(b, 1); w_i32_ne(b); w_br_if(b, 0);
                    w_end(b); w_end(b);
                w_else(b);
                rx_between(b, 3, RX_DIGIT - 1, RX_DIGIT);
                w_if(b, WT_I32); rx_between(b, 1, 48, 57);
                w_else(b);
                    rx_between(b, 3, RX_WORD - 1, RX_WORD);
                    w_if(b, WT_I32); rx_word(b, 1, 2);
                    w_else(b);
                        rx_between(b, 1, 9, 13); rx_between(b, 1, 8192, 8202); w_i32_or(b);
                        let space: i64[9] = [32,160,5760,8232,8233,8239,8287,12288,65279];
                        for v in space { rx_eq(b, 1, v); w_i32_or(b); }
                    w_end(b);
                w_end(b);
                w_local_get(b, 3); w_i32_const(b, 1); w_i32_and(b); w_i32_xor(b); w_local_set(b, 7);
                w_end(b);
            w_else(b);
                w_local_get(b, 1); w_local_set(b, 8);
                w_block(b, WT_VOID); w_loop(b, WT_VOID);
                    rx_in_range(b, 8, 3, 4); w_local_tee(b, 7); w_br_if(b, 1);
                    w_local_get(b, 2); w_i32_const(b, 2); w_i32_and(b); w_i32_eqz(b); w_br_if(b, 1);
                    w_local_get(b, 8); w_local_get(b, 2); w_call(b, rt.fn_rx_case); w_local_tee(b, 8);
                    w_local_get(b, 1); w_i32_ne(b); w_br_if(b, 0);
                w_end(b); w_end(b);
            w_end(b);
        w_end(b);
        w_local_get(b, 5); w_i32_eqz(b); w_if(b, WT_VOID); w_local_get(b, 7); w_return(b); w_end(b);
        rx_class_combine(b, 5, 7, 10);
        rx_load(b, 5, 8, 5); w_local_get(b, 5); w_br_if(b, 0);
    w_end(b); w_end(b);
    w_local_get(b, 10); w_local_get(b, 6); w_i32_xor(b);
    wm_set_func_body(wm, rt.fn_rx_atom, 8, 0, 0, b[..]);
}

// Test one bit of a 128-bit ASCII set. The scalar must be below 128.
fn rx_bit(b: u8[>..]&, ptr: i64, off: i64, scalar: i64) {
    w_local_get(b, ptr); w_local_get(b, scalar); w_i32_const(b, 3); w_i32_shr_u(b); w_i32_add(b); w_i32_load8_u(b, off);
    w_local_get(b, scalar); w_i32_const(b, 7); w_i32_and(b); w_i32_shr_u(b); w_i32_const(b, 1); w_i32_and(b);
}

fn rx_set_bit(b: u8[>..]&, ptr: i64, off: i64, scalar: i64) {
    w_local_get(b, ptr); w_local_get(b, scalar); w_i32_const(b, 3); w_i32_shr_u(b); w_i32_add(b);
    w_local_get(b, ptr); w_local_get(b, scalar); w_i32_const(b, 3); w_i32_shr_u(b); w_i32_add(b); w_i32_load8_u(b, off);
    w_i32_const(b, 1); w_local_get(b, scalar); w_i32_const(b, 7); w_i32_and(b); w_i32_shl(b); w_i32_or(b); w_i32_store8(b, off);
}

// Record which ASCII scalars a class node contains.
fn emit_rx_members(wm: WasmModule&, rt: const RtPlan&) {
    var b: u8[>..] = [];
    // 0 node, 1 scalar, 2 flags
    for k in 4 { rx_init(b, 0, RX_CLASS_BITS + 4 * k, 0); }
    rx_load(b, 0, 28, 2);
    w_loop(b, WT_VOID);
        w_local_get(b, 0); w_local_get(b, 1); w_local_get(b, 2); w_call(b, rt.fn_rx_atom);
        w_if(b, WT_VOID); rx_set_bit(b, 0, RX_CLASS_BITS, 1); w_end(b);
        rx_step(b, 1, 1); rx_eq(b, 1, 128); w_i32_eqz(b); w_br_if(b, 0);
    w_end(b);
    rx_init(b, 0, RX_CLASS_READY, 1);
    wm_set_func_body(wm, rt.fn_rx_members, 2, 0, 0, b[..]);
}

// Collect the scalars that can start a group, over all its branches. The
// set may be too large but never too small, so assertions add nothing and
// optional terms add to the terms after them. The result is false when a
// branch can match without reading a scalar, or is not understood here.
fn emit_rx_first(wm: WasmModule&, rt: const RtPlan&) {
    var b: u8[>..] = [];
    // 0 pattern, 1 branch, 2 depth, 3 node, 4 kind, 5 flags, 6 scalar, 7 operand
    w_local_get(b, 2); w_i32_const(b, 32); w_i32_gt_u(b);
    w_if(b, WT_VOID); w_i32_const(b, 0); w_return(b); w_end(b);
    w_loop(b, WT_VOID); // branches
        rx_load(b, 1, 56, 3);
        w_block(b, WT_VOID); w_loop(b, WT_VOID); // terms
            rx_load(b, 3, 0, 4); rx_load(b, 3, 28, 5);
            w_block(b, WT_VOID); // skipped terms
                rx_eq(b, 4, RX_OPEN);
                w_if(b, WT_VOID);
                    w_local_get(b, 3); w_i32_load(b, 40); w_br_if(b, 1);
                    w_local_get(b, 0); w_local_get(b, 3); rx_add(b, 2, 1); w_call(b, rt.fn_rx_first);
                    w_i32_eqz(b); w_if(b, WT_VOID); w_i32_const(b, 0); w_return(b); w_end(b);
                w_else(b);
                    rx_between(b, 4, RX_FINAL_LINE, RX_BUFFER_START); rx_between(b, 4, RX_NONBOUNDARY, RX_BOUNDARY); w_i32_or(b);
                    rx_between(b, 4, RX_END, RX_BEGIN); w_i32_or(b); w_br_if(b, 1);
                    rx_eq(b, 4, RX_REF); rx_between(b, 4, RX_ALT, RX_CLOSE); w_i32_or(b);
                    w_local_get(b, 3); w_i32_load(b, 36); w_i32_or(b);
                    w_if(b, WT_VOID); w_i32_const(b, 0); w_return(b); w_end(b);
                    w_block(b, WT_VOID); // non-ASCII members
                        w_block(b, WT_VOID);
                            w_local_get(b, 5); w_i32_const(b, 2); w_i32_and(b); w_br_if(b, 0);
                            w_local_get(b, 4); w_i32_const(b, 128); w_i32_lt_u(b); w_br_if(b, 1);
                            rx_eq(b, 4, RX_CLASS); w_i32_eqz(b); w_br_if(b, 0);
                            w_local_get(b, 3); w_i32_load(b, 60); w_br_if(b, 0);
                            rx_load(b, 3, 56, 7);
                            w_loop(b, WT_VOID);
                                w_local_get(b, 7); w_i32_eqz(b); w_br_if(b, 2);
                                w_local_get(b, 7); w_i32_load(b, 12); w_local_get(b, 7); w_i32_load(b, 16); w_i32_or(b);
                                w_local_get(b, 7); w_i32_load(b, 20); w_i32_or(b); w_br_if(b, 1);
                                rx_load(b, 7, 4, 6); w_local_get(b, 6); w_i32_const(b, 128); w_i32_lt_u(b);
                                rx_eq(b, 6, RX_DIGIT); w_i32_or(b); rx_eq(b, 6, RX_WORD); w_i32_or(b); w_i32_eqz(b); w_br_if(b, 1);
                                rx_load(b, 7, 8, 7); w_br(b, 0);
                            w_end(b);
                        w_end(b);
                        w_local_get(b, 0); w_local_get(b, 0); w_i32_load(b, RX_SCREEN); w_i32_const(b, RX_SCREEN_WIDE); w_i32_or(b); w_i32_store(b, RX_SCREEN);
                    w_end(b);
                    rx_const(b, 6, 0);
                    w_loop(b, WT_VOID);
                        w_local_get(b, 3); w_local_get(b, 6); w_local_get(b, 5); w_call(b, rt.fn_rx_atom);
                        w_if(b, WT_VOID); rx_set_bit(b, 0, RX_SCREEN_BITS, 6); w_end(b);
                        rx_step(b, 6, 1); rx_eq(b, 6, 128); w_i32_eqz(b); w_br_if(b, 0);
                    w_end(b);
                w_end(b);
                w_local_get(b, 3); w_i32_load(b, 8); w_br_if(b, 2);
            w_end(b);
            rx_load(b, 3, 4, 3); w_br(b, 0);
        w_end(b); w_end(b);
        rx_load(b, 1, 24, 1); w_local_get(b, 1); w_br_if(b, 0);
    w_end(b);
    w_i32_const(b, 1);
    wm_set_func_body(wm, rt.fn_rx_first, 5, 0, 0, b[..]);
}

// Leave the state of the first-scalar screen of a pattern in dst. It is
// computed by the first match, because most patterns of a program that
// starts up are never used.
fn rx_screen(b: u8[>..]&, rt: const RtPlan&, pattern: i64, dst: i64, tmp: i64) {
    rx_load(b, pattern, RX_SCREEN, dst);
    w_local_get(b, dst); w_i32_eqz(b);
    w_if(b, WT_VOID);
        w_local_get(b, pattern);
        w_local_get(b, pattern); w_local_get(b, pattern); w_i32_load(b, 8); w_i32_const(b, 0); w_call(b, rt.fn_rx_first);
        w_i32_const(b, 1); w_i32_shl(b); // RX_SCREEN_SET
        w_local_get(b, pattern); w_i32_load(b, RX_SCREEN); w_i32_or(b); w_i32_const(b, RX_SCREEN_READY); w_i32_or(b);
        // Every branch starts with an assertion for the start of the input.
        w_i32_const(b, RX_SCREEN_START);
        rx_load(b, pattern, 8, dst);
        w_loop(b, WT_VOID);
            rx_load(b, dst, 56, tmp); rx_peek(b, tmp, 0, RX_BEGIN);
            w_local_get(b, tmp); w_i32_load(b, 28); w_i32_const(b, 4); w_i32_and(b); w_i32_eqz(b); w_i32_and(b);
            w_if(b, WT_VOID);
                rx_load(b, dst, 24, dst); w_local_get(b, dst); w_br_if(b, 1);
                rx_const(b, tmp, 0);
            w_end(b);
        w_end(b);
        w_i32_const(b, 0); w_local_get(b, tmp); w_i32_eqz(b); w_select(b);
        w_i32_or(b); w_i32_store(b, RX_SCREEN);
        rx_load(b, pattern, RX_SCREEN, dst);
    w_end(b);
}

// Whether the term in `node` must read a scalar and cannot read this one.
// A saved choice that resumes there would fail at once.
fn rx_blocked(b: u8[>..]&, node: i64, scalar: i64, kind: i64) {
    rx_load(b, node, 0, kind);
    w_local_get(b, node); w_i32_load(b, 8); w_i32_eqz(b);
    w_local_get(b, node); w_i32_load(b, 28); w_i32_const(b, 2 | RX_BACKWARD); w_i32_and(b); w_i32_or(b);
    w_if(b, WT_I32); w_i32_const(b, 0);
    w_else(b);
        w_local_get(b, kind); w_i32_const(b, 0); w_i32_ge_s(b);
        w_if(b, WT_I32); w_local_get(b, kind); w_local_get(b, scalar); w_i32_ne(b);
        w_else(b);
            rx_eq(b, kind, RX_CLASS); w_local_get(b, scalar); w_i32_const(b, 128); w_i32_lt_u(b); w_i32_and(b);
            w_if(b, WT_I32);
                w_local_get(b, node); w_i32_load(b, RX_CLASS_READY); rx_bit(b, node, RX_CLASS_BITS, scalar); w_i32_gt_u(b);
            w_else(b); w_i32_const(b, 0); w_end(b);
        w_end(b);
    w_end(b);
}

// The matcher invokes no JS while choices are live. Each choice snapshots
// one fixed-size state record in the existing bump allocator. Popping it
// restores captures and releases that record, including abandoned paths.
// State: resume node +0, index +4, repeat count +8, branch mode +12,
// then 16 bytes per group (start, end, outer repeats, assertion mark).
// Locals: 0 pattern, 1 input, 2 start, 3 state, 4 size, 5 node, 6 pos,
// 7 count, 8 resume mode, 9 kind, 10 flags, 11 slot, 12 temporary,
// 13 choice, 14..19 scratch, 20 choice base, 21 length, 22 step budget,
// 32 first-scalar screen, 33 scratch, 35..37 heap index of a choice.
fn rx_save(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&, mode: i64) {
    w_global_get(b, rt.g_heap_ptr); w_local_get(b, 20); w_i32_sub(b);
    w_i32_const(b, 67108864); w_i32_ge_u(b);
    w_if(b, WT_VOID); big_error(b, wm, rt, m, 3, "RegExp backtracking limit exceeded"); w_end(b);
    // Backtrack frames must be contiguous. Keep a valid heap header
    // even if an exception unwinds the matcher before a normal pop.
    rx_add(b, 4, 8); w_call(b, rt.fn_alloc_raw); w_local_tee(b, 13);
    rx_add(b, 4, 8); w_i32_store(b, 0);
    if rt.gc_idx > 0 { rx_add(b, 4, 8); w_local_set(b, 35); w_gc_idx_range(b, rt, 13, 35, 36, 37); }
    rx_add(b, 13, 8); w_local_tee(b, 13);
    w_local_get(b, 3); w_local_get(b, 4); w_memory_copy(b);
    if mode == 1 { rx_store(b, 13, 0, 5); rx_store(b, 13, 8, 7); }
    else {
        w_local_get(b, 13); w_local_get(b, 5); w_i32_load(b, if mode == 2 { 24 } else { 4 }); w_i32_store(b, 0);
        rx_init(b, 13, 8, 0);
    }
    rx_store(b, 13, 4, 6); rx_init(b, 13, 12, mode);
}

fn rx_slot(b: u8[>..]&, group: i64) {
    w_local_get(b, 3); w_local_get(b, group); w_i32_load(b, 20); w_i32_add(b); w_local_set(b, 11);
}

fn rx_choose(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&) {
    w_local_get(b, 5); w_i32_load(b, 24);
    w_if(b, WT_VOID); rx_save(b, wm, rt, m, 2); w_end(b);
    rx_load(b, 5, 56, 5); rx_const(b, 7, 0); rx_const(b, 8, 0);
}

fn rx_next(b: u8[>..]&) {
    rx_load(b, 5, 4, 5); rx_const(b, 7, 0);
}

fn rx_backref(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&) {
    rx_load(b, 0, 12, 14);
    w_block(b, WT_VOID); w_loop(b, WT_VOID);
        w_local_get(b, 14); w_i32_eqz(b);
        w_if(b, WT_VOID); big_error(b, wm, rt, m, 4, "Invalid capture reference"); w_end(b);
        w_local_get(b, 5); w_i32_load(b, 48);
        w_if(b, WT_I32);
            w_local_get(b, 14); w_i32_load(b, 48); w_if(b, WT_I32);
                w_local_get(b, 5); w_i32_load(b, 48); w_local_get(b, 14); w_i32_load(b, 48); w_call(b, rt.fn_str_eq);
            w_else(b); w_i32_const(b, 0); w_end(b);
        w_else(b);
            w_local_get(b, 5); w_i32_load(b, 32); w_local_get(b, 14); w_i32_load(b, 32); w_i32_eq(b);
        w_end(b);
        w_if(b, WT_VOID);
            rx_slot(b, 14); rx_load(b, 11, 0, 15); rx_load(b, 11, 4, 16);
            rx_eq(b, 16, -1); w_i32_eqz(b); w_br_if(b, 2);
            rx_const(b, 19, 1);
        w_end(b);
        rx_load(b, 14, 52, 14);
        w_local_get(b, 14); w_br_if(b, 0);
        w_local_get(b, 19); w_i32_eqz(b);
        w_if(b, WT_VOID); big_error(b, wm, rt, m, 4, "Invalid capture reference"); w_end(b);
        rx_const(b, 15, 0); rx_const(b, 16, 0);
    w_end(b); w_end(b);
    rx_const(b, 19, 0);
    w_local_get(b, 10); w_i32_const(b, RX_BACKWARD); w_i32_and(b);
    w_if(b, WT_VOID);
        w_local_get(b, 16); w_local_get(b, 15); w_i32_sub(b); w_local_tee(b, 31);
        w_local_get(b, 6); w_i32_gt_u(b); w_br_if(b, 3);
        w_local_get(b, 6); w_local_get(b, 31); w_i32_sub(b); w_local_tee(b, 31); w_local_set(b, 6);
    w_end(b);
    w_block(b, WT_VOID); w_loop(b, WT_VOID);
        w_local_get(b, 15); w_local_get(b, 16); w_i32_ge_u(b); w_br_if(b, 1);
        rx_at(b, 1, 15); w_i32_load(b, 4); w_local_set(b, 17);
        rx_at(b, 1, 6); w_i32_load(b, 4); w_local_set(b, 18);
        w_local_get(b, 10); w_i32_const(b, 2); w_i32_and(b);
        w_if(b, WT_VOID);
            w_local_get(b, 17); w_local_set(b, 12);
            w_block(b, WT_VOID); w_loop(b, WT_VOID);
                w_local_get(b, 17); w_local_get(b, 18); w_i32_eq(b); w_br_if(b, 1);
                w_local_get(b, 17); w_local_get(b, 10); w_call(b, rt.fn_rx_case); w_local_tee(b, 17);
                w_local_get(b, 12); w_i32_ne(b); w_br_if(b, 0);
            w_end(b); w_end(b);
        w_end(b);
        w_local_get(b, 17); w_local_get(b, 18); w_i32_ne(b); w_br_if(b, 4);
        rx_step(b, 15, 1); rx_step(b, 6, 1); w_br(b, 0);
    w_end(b); w_end(b);
}

// The Unicode string properties share a trie with identical suffixes
// interned together. The scalar match, if any, is the first alternative.
// Walk longer prefixes in order, saving each shorter successful match
// with its own position and repetition count for backtracking.
fn rx_strings(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&, base: i64) {
    // 15 cursor, 16 trie node, 17..19 binary search, 25 accepted end,
    // 26 mask, 27 scalar, 28 edge address, 29 terminal, 30 scalar count.
    rx_const(b, 30, 0);
    w_local_get(b, 6); w_local_set(b, 15);
    w_i32_const(b, base); w_i32_const(b, base - 2); w_i32_load16_u(b, 0); w_i32_add(b); w_local_set(b, 16);
    w_block(b, WT_VOID); w_loop(b, WT_VOID);
        w_local_get(b, 15); w_local_get(b, 21); w_i32_ge_u(b); w_br_if(b, 1);
        rx_at(b, 1, 15); w_i32_load(b, 4); w_local_set(b, 27);
        rx_const(b, 29, 0);
        w_block(b, WT_VOID);
            w_local_get(b, 16); w_i32_eqz(b); w_br_if(b, 0);
            rx_const(b, 17, 0); w_local_get(b, 16); w_i32_load16_u(b, 1); w_local_set(b, 18);
            w_block(b, WT_VOID); w_loop(b, WT_VOID);
                w_local_get(b, 17); w_local_get(b, 18); w_i32_ge_u(b); w_br_if(b, 2);
                w_local_get(b, 17); w_local_get(b, 18); w_i32_add(b); w_i32_const(b, 1); w_i32_shr_u(b); w_local_set(b, 19);
                w_local_get(b, 16); w_local_get(b, 19); w_i32_const(b, 6); w_i32_mul(b); w_i32_add(b); w_local_set(b, 28);
                w_local_get(b, 28); w_i32_load(b, 3); w_local_get(b, 27); w_i32_eq(b); w_br_if(b, 1);
                w_local_get(b, 28); w_i32_load(b, 3); w_local_get(b, 27); w_i32_lt_u(b);
                w_if(b, WT_VOID); rx_add(b, 19, 1); w_local_set(b, 17);
                w_else(b); w_local_get(b, 19); w_local_set(b, 18); w_end(b);
                w_br(b, 0);
            w_end(b); w_end(b);
            w_i32_const(b, base); w_local_get(b, 28); w_i32_load16_u(b, 7); w_i32_add(b); w_local_set(b, 29);
        w_end(b);
        w_local_get(b, 29); w_local_set(b, 16); rx_step(b, 30, 1);
        rx_step(b, 15, 1);
        w_local_get(b, 27); w_i32_const(b, 65536); w_i32_ge_u(b); w_if(b, WT_VOID); rx_step(b, 15, 1); w_end(b);
        rx_const(b, 29, 0);
        w_local_get(b, 16);
        w_if(b, WT_VOID); w_local_get(b, 16); w_i32_load8_u(b, 0); w_local_set(b, 29);
        w_else(b); w_local_get(b, 30); w_local_get(b, 5); w_i32_load(b, 32); w_i32_gt_u(b); w_br_if(b, 2); w_end(b);
        rx_eq(b, 30, 1); w_br_if(b, 0);
        rx_eq(b, 9, RX_CLASS);
        w_if(b, WT_I32);
            w_local_get(b, 5); rx_at(b, 1, 6); w_i32_const(b, 4); w_i32_add(b);
            rx_at(b, 1, 15); w_i32_const(b, 4); w_i32_add(b);
            w_local_get(b, 29); w_local_get(b, 10); w_call(b, rt.fn_rx_set);
        w_else(b); w_local_get(b, 29); w_local_get(b, 26); w_i32_and(b); w_end(b);
        w_if(b, WT_VOID);
            w_local_get(b, 25); w_if(b, WT_VOID);
                rx_save(b, wm, rt, m, 1); rx_init(b, 13, 12, 0);
                rx_store(b, 13, 4, 25); w_local_get(b, 13); rx_add(b, 7, 1); w_i32_store(b, 8);
            w_end(b);
            w_local_get(b, 15); w_local_set(b, 25);
        w_end(b);
        w_br(b, 0);
    w_end(b); w_end(b);
}

fn emit_rx_run(wm: WasmModule&, rt: RtPlan&, m: Model&) {
    var b: u8[>..] = [];
    var sequences: u8[>..] = [];
    unicode_sequences(sequences);
    let base = rt_align8(rt.data_end);
    wm_add_data(wm, base, sequences[..]);
    rt.data_end = rt_align8(base + sequences.len);
    rx_load(b, 0, 0, 4); rx_load(b, 1, 0, 21); rx_load(b, 0, 16, 23);
    w_local_get(b, 4); w_call(b, rt.fn_alloc); w_local_set(b, 3);
    w_global_get(b, rt.g_heap_ptr); w_local_set(b, 20);
    // A Unicode lastIndex inside a surrogate pair denotes the scalar
    // starting one unit earlier. Only adjust the initial search position.
    w_local_get(b, 2); w_local_get(b, 21); w_i32_lt_u(b);
    w_if(b, WT_VOID);
        rx_at(b, 1, 2); w_i32_load(b, 4); w_i32_const(b, -2); w_i32_eq(b);
        w_if(b, WT_VOID); rx_step(b, 2, -1); w_end(b);
    w_end(b);
    rx_const(b, 22, 20000000);
    rx_screen(b, rt, 0, 32, 12);
    w_block(b, WT_VOID); w_loop(b, WT_VOID); // search positions
        w_local_get(b, 2); w_local_get(b, 21); w_i32_gt_u(b); w_br_if(b, 1);
        w_local_get(b, 32); w_i32_const(b, RX_SCREEN_START); w_i32_and(b); w_i32_const(b, 0); w_local_get(b, 2); w_select(b); w_br_if(b, 1);
        w_local_get(b, 32); w_i32_const(b, RX_SCREEN_SET); w_i32_and(b);
        w_if(b, WT_VOID);
            w_loop(b, WT_VOID);
                w_local_get(b, 2); w_local_get(b, 21); w_i32_ge_u(b); w_br_if(b, 3);
                rx_at(b, 1, 2); w_i32_load(b, 4); w_local_tee(b, 14); w_i32_const(b, 128); w_i32_lt_u(b);
                w_if(b, WT_I32); rx_bit(b, 0, RX_SCREEN_BITS, 14);
                w_else(b); w_local_get(b, 32); w_i32_const(b, RX_SCREEN_WIDE); w_i32_and(b); w_end(b);
                w_i32_eqz(b);
                w_if(b, WT_VOID);
                    w_local_get(b, 23); w_i32_const(b, 128); w_i32_and(b); w_br_if(b, 4);
                    rx_step(b, 2, 1); w_br(b, 1);
                w_end(b);
            w_end(b);
        w_end(b);
        rx_at(b, 1, 2); w_i32_load(b, 4); w_i32_const(b, -2); w_i32_eq(b);
        w_if(b, WT_VOID); rx_step(b, 2, 1); w_br(b, 1); w_end(b);
        rx_load(b, 0, 8, 5); w_local_get(b, 2); w_local_set(b, 6);
        rx_const(b, 7, 0); rx_const(b, 8, 0);
        w_loop(b, WT_VOID); // retry saved choices
            w_block(b, WT_VOID); w_loop(b, WT_VOID); // try this path
                rx_step(b, 22, -1); w_local_get(b, 22); w_i32_eqz(b);
                w_if(b, WT_VOID); big_error(b, wm, rt, m, 3, "RegExp match limit exceeded"); w_end(b);
                rx_load(b, 5, 0, 9); rx_load(b, 5, 28, 10);
                rx_eq(b, 8, 2); w_if(b, WT_VOID); rx_choose(b, wm, rt, m); w_br(b, 1); w_end(b);
                rx_eq(b, 9, RX_ALT); rx_eq(b, 9, RX_CLOSE); w_i32_or(b);
                w_if(b, WT_VOID);
                    rx_load(b, 5, 44, 5); rx_slot(b, 5); rx_load(b, 11, 8, 7);
                    w_local_get(b, 5); w_i32_load(b, 40);
                    w_if(b, WT_VOID);
                        w_local_get(b, 11); w_i32_load(b, 12); w_heap_rewind(b, rt);
                        rx_peek(b, 5, 40, 2); w_br_if(b, 3);
                        rx_load(b, 11, 0, 6);
                    w_end(b);
                    // An optional zero-length iteration cannot make progress.
                    w_local_get(b, 11); w_i32_load(b, 0); w_local_get(b, 6); w_i32_eq(b);
                    w_local_get(b, 7); w_local_get(b, 5); w_i32_load(b, 8); w_i32_ge_u(b);
                    w_i32_and(b); w_br_if(b, 2);
                    rx_load(b, 11, 0, 12);
                    w_local_get(b, 12); w_local_get(b, 6); w_i32_gt_u(b);
                    w_if(b, WT_VOID); rx_store(b, 11, 4, 12); rx_store(b, 11, 0, 6);
                    w_else(b); rx_store(b, 11, 4, 6); w_end(b);
                    w_local_get(b, 5); w_i32_load(b, 44); w_i32_eqz(b);
                    w_if(b, WT_VOID); w_local_get(b, 20); w_heap_rewind(b, rt); w_local_get(b, 3); w_return(b); w_end(b);
                    rx_step(b, 7, 1); w_br(b, 1);
                w_end(b);

                // Greedy repetitions save the remainder. Lazy repetitions
                // try it first, saving the atom with a forced retry.
                w_local_get(b, 7); w_local_get(b, 5); w_i32_load(b, 12); w_i32_ge_u(b);
                w_if(b, WT_VOID); rx_next(b); w_br(b, 1); w_end(b);
                w_local_get(b, 7); w_local_get(b, 5); w_i32_load(b, 8); w_i32_ge_u(b);
                w_local_get(b, 8); w_i32_eqz(b); w_i32_and(b);
                w_if(b, WT_VOID);
                    w_block(b, WT_VOID); // the next term cannot match here
                    rx_load(b, 5, 4, 12);
                    rx_at(b, 1, 6); w_i32_load(b, 4); w_local_set(b, 14);
                    rx_blocked(b, 12, 14, 33); w_br_if(b, 0);
                    w_local_get(b, 5); w_i32_load(b, 16);
                    w_if(b, WT_VOID); rx_save(b, wm, rt, m, 1); rx_next(b); w_br(b, 3); w_end(b);
                    // A consuming scalar followed by an absolute end
                    // assertion has exactly one viable stopping position.
                    // Avoid copying every capture for every input point.
                    rx_peek(b, 12, 0, RX_END);
                    w_local_get(b, 12); w_i32_load(b, 28); w_i32_const(b, 4); w_i32_and(b); w_i32_eqz(b); w_i32_and(b);
                    rx_eq(b, 9, RX_OPEN); rx_eq(b, 9, RX_REF); w_i32_or(b); w_i32_eqz(b); w_i32_and(b);
                    w_if(b, WT_VOID);
                        w_local_get(b, 6); w_local_get(b, 21); w_i32_eq(b);
                        w_if(b, WT_VOID); rx_next(b); w_br(b, 4); w_end(b);
                    w_else(b); rx_save(b, wm, rt, m, 0); w_end(b);
                    w_end(b);
                w_end(b);
                rx_const(b, 8, 0);
                rx_eq(b, 9, RX_OPEN);
                w_if(b, WT_VOID);
                    rx_slot(b, 5);
                    w_local_get(b, 11); w_i32_const(b, 255); w_local_get(b, 5); w_i32_load(b, 36); w_memory_fill(b);
                    rx_store(b, 11, 0, 6); rx_store(b, 11, 8, 7);
                    w_local_get(b, 11); w_global_get(b, rt.g_heap_ptr); w_i32_store(b, 12);
                    rx_peek(b, 5, 40, 2); w_if(b, WT_VOID); rx_save(b, wm, rt, m, 0); w_end(b);
                    rx_choose(b, wm, rt, m); w_br(b, 1);
                w_end(b);

                // Read the adjacent characters, including the end sentinel.
                rx_at(b, 1, 6); w_i32_load(b, 4); w_local_set(b, 14);
                rx_at(b, 1, 6); w_i32_load(b, 0); w_local_set(b, 15);
                w_local_get(b, 6); w_i32_eqz(b); w_if(b, WT_VOID); rx_const(b, 15, -1); w_end(b);
                rx_eq(b, 9, RX_BEGIN); rx_eq(b, 9, RX_END); w_i32_or(b);
                w_if(b, WT_VOID);
                    w_local_get(b, 15); w_local_get(b, 14); rx_eq(b, 9, RX_BEGIN); w_select(b); w_local_set(b, 12);
                    rx_eq(b, 12, -1); rx_line(b, 12); w_local_get(b, 10); w_i32_const(b, 4); w_i32_and(b);
                    w_i32_eqz(b); w_i32_eqz(b); w_i32_and(b); w_i32_or(b); w_i32_eqz(b); w_br_if(b, 2);
                    rx_next(b); w_br(b, 1);
                w_end(b);
                // Buffer assertions are independent of multiline mode and
                // matching direction. Only the final-line form permits
                // a single trailing line terminator or CRLF sequence.
                rx_between(b, 9, RX_FINAL_LINE, RX_BUFFER_START);
                w_if(b, WT_VOID);
                    rx_eq(b, 9, RX_BUFFER_START);
                    w_if(b, WT_I32);
                        w_local_get(b, 6); w_i32_eqz(b);
                    w_else(b);
                        w_local_get(b, 21); w_local_get(b, 6); w_i32_sub(b); w_local_tee(b, 12); w_i32_eqz(b);
                        rx_eq(b, 9, RX_FINAL_LINE);
                        w_if(b, WT_I32);
                            rx_eq(b, 12, 1); rx_line(b, 14); w_i32_and(b);
                            rx_eq(b, 12, 2); rx_eq(b, 14, 13); w_i32_and(b);
                            w_if(b, WT_I32);
                                rx_at(b, 1, 6); w_i32_load(b, 8); w_i32_const(b, 10); w_i32_eq(b);
                            w_else(b); w_i32_const(b, 0); w_end(b);
                            w_i32_or(b);
                        w_else(b); w_i32_const(b, 0); w_end(b);
                        w_i32_or(b);
                    w_end(b);
                    w_i32_eqz(b); w_br_if(b, 2);
                    rx_next(b); w_br(b, 1);
                w_end(b);
                rx_eq(b, 9, RX_BOUNDARY); rx_eq(b, 9, RX_NONBOUNDARY); w_i32_or(b);
                w_if(b, WT_VOID);
                    rx_word(b, 14, 10); rx_word(b, 15, 10); w_i32_xor(b); rx_eq(b, 9, RX_BOUNDARY); w_i32_ne(b); w_br_if(b, 2);
                    rx_next(b); w_br(b, 1);
                w_end(b);
                rx_eq(b, 9, RX_REF);
                w_if(b, WT_VOID);
                    w_local_get(b, 6); w_local_set(b, 24);
                    rx_backref(b, wm, rt, m);
                    w_local_get(b, 10); w_i32_const(b, RX_BACKWARD); w_i32_and(b);
                    w_if(b, WT_VOID); w_local_get(b, 31); w_local_set(b, 6); w_end(b);
                    w_local_get(b, 6); w_local_get(b, 24); w_i32_eq(b);
                    w_if(b, WT_VOID); rx_next(b); w_br(b, 2); w_end(b);
                w_else(b);
                    w_local_get(b, 10); w_i32_const(b, RX_BACKWARD); w_i32_and(b);
                    w_if(b, WT_VOID);
                        w_local_get(b, 6); w_i32_eqz(b); w_br_if(b, 3);
                        rx_step(b, 6, -1);
                        rx_eq(b, 15, -2);
                        w_if(b, WT_VOID);
                            rx_step(b, 6, -1); rx_at(b, 1, 6); w_i32_load(b, 4); w_local_set(b, 15);
                        w_end(b);
                        w_local_get(b, 5); w_local_get(b, 15); w_local_get(b, 10); w_call(b, rt.fn_rx_atom);
                        w_i32_eqz(b); w_br_if(b, 3); rx_step(b, 7, 1); w_br(b, 2);
                    w_end(b);
                    w_local_get(b, 6); w_local_get(b, 21); w_i32_ge_u(b); w_br_if(b, 2);
                    w_local_get(b, 9); w_i32_const(b, 0); w_i32_ge_s(b); w_local_get(b, 10); w_i32_const(b, 2); w_i32_and(b); w_i32_eqz(b); w_i32_and(b);
                    w_if(b, WT_I32); w_local_get(b, 9); w_local_get(b, 14); w_i32_eq(b);
                    w_else(b);
                        rx_eq(b, 9, RX_CLASS); w_local_get(b, 14); w_i32_const(b, 128); w_i32_lt_u(b); w_i32_and(b);
                        w_if(b, WT_I32);
                            w_local_get(b, 5); w_i32_load(b, RX_CLASS_READY); w_i32_eqz(b);
                            w_if(b, WT_VOID); w_local_get(b, 5); w_call(b, rt.fn_rx_members); w_end(b);
                            rx_bit(b, 5, RX_CLASS_BITS, 14);
                        w_else(b); w_local_get(b, 5); w_local_get(b, 14); w_local_get(b, 10); w_call(b, rt.fn_rx_atom); w_end(b);
                    w_end(b);
                    w_if(b, WT_I32);
                        rx_add(b, 6, 1); w_local_get(b, 14); w_i32_const(b, 65536); w_i32_ge_u(b); w_i32_add(b);
                    w_else(b); w_i32_const(b, 0); w_end(b);
                    w_local_set(b, 25);
                    rx_load(b, 5, 36, 26);
                    w_local_get(b, 26); w_if(b, WT_VOID); rx_strings(b, wm, rt, m, base + 2); w_end(b);
                    w_local_get(b, 25); w_local_tee(b, 6); w_i32_eqz(b); w_br_if(b, 2);
                w_end(b);
                rx_step(b, 7, 1); w_br(b, 0);
            w_end(b); w_end(b);

            w_global_get(b, rt.g_heap_ptr); w_local_get(b, 20); w_i32_gt_u(b);
            w_if(b, WT_VOID);
                w_global_get(b, rt.g_heap_ptr); w_local_get(b, 4); w_i32_sub(b); w_local_tee(b, 13); w_i32_const(b, 8); w_i32_sub(b); w_heap_rewind(b, rt);
                w_local_get(b, 3); w_local_get(b, 13); w_local_get(b, 4); w_memory_copy(b);
                rx_load(b, 3, 0, 5); rx_load(b, 3, 4, 6); rx_load(b, 3, 8, 7); rx_load(b, 3, 12, 8);
                w_br(b, 1);
            w_end(b);
        w_end(b);
        w_local_get(b, 23); w_i32_const(b, 128); w_i32_and(b); w_br_if(b, 1);
        rx_step(b, 2, 1); w_br(b, 0);
    w_end(b); w_end(b);
    w_i32_const(b, 0);
    wm_set_func_body(wm, rt.fn_rx_run, 35, 0, 0, b[..]);
}

// A property table starts with a range count, followed by unsigned LEB
// gap and length pairs. Expand just the referenced property at construction
// time, then binary search its inclusive ranges for each input character.
fn rx_varint(b: u8[>..]&) {
    rx_const(b, 9, 0); rx_const(b, 10, 0);
    w_loop(b, WT_VOID);
        w_local_get(b, 2); w_i32_load8_u(b, 0); w_local_set(b, 11); rx_step(b, 2, 1);
        w_local_get(b, 11); w_i32_const(b, 127); w_i32_and(b); w_local_get(b, 10); w_i32_shl(b);
        w_local_get(b, 9); w_i32_or(b); w_local_set(b, 9);
        rx_step(b, 10, 7); w_local_get(b, 11); w_i32_const(b, 128); w_i32_and(b); w_br_if(b, 0);
    w_end(b);
}

fn emit_rx_property(wm: WasmModule&, rt: RtPlan&, m: Model&) {
    var b: u8[>..] = [];
    var bytes: u8[>..] = [];
    unicode_aliases(bytes);
    let ranges = bytes.len;
    unicode_ranges(bytes);
    let table = rt_lazy_table(wm, rt, bytes[..]);
    // 0..1 point to the first and one-past-last code unit of the name.
    w_lazy_table(b, rt, table, 0); w_local_set(b, 2);
    w_local_get(b, 1); w_local_get(b, 0); w_i32_sub(b); w_i32_const(b, 2); w_i32_shr_u(b); w_local_set(b, 1);
    w_block(b, WT_VOID); w_loop(b, WT_VOID);
        w_local_get(b, 2); w_i32_load8_u(b, 0); w_local_set(b, 3); rx_step(b, 2, 1);
        w_local_get(b, 3); w_i32_eqz(b);
        w_if(b, WT_VOID); big_error(b, wm, rt, m, 4, "Unknown Unicode property"); w_end(b);
        w_local_get(b, 1); w_local_get(b, 3); w_i32_eq(b);
        w_if(b, WT_VOID);
            rx_const(b, 4, 0);
            w_block(b, WT_VOID); w_loop(b, WT_VOID);
                w_local_get(b, 4); w_local_get(b, 3); w_i32_ge_u(b); w_br_if(b, 4);
                rx_at(b, 0, 4); w_i32_load(b, 0);
                w_local_get(b, 2); w_local_get(b, 4); w_i32_add(b); w_i32_load8_u(b, 0); w_i32_ne(b); w_br_if(b, 1);
                rx_step(b, 4, 1); w_br(b, 0);
            w_end(b); w_end(b);
        w_end(b);
        rx_add(b, 2, 4); w_local_get(b, 3); w_i32_add(b); w_local_set(b, 2); w_br(b, 0);
    w_end(b); w_end(b);
    w_local_get(b, 2); w_local_get(b, 3); w_i32_add(b); w_i32_load(b, 0); w_local_set(b, 12);
    w_local_get(b, 12); w_i32_const(b, 16777215); w_i32_and(b); w_lazy_table(b, rt, table, ranges); w_i32_add(b); w_local_set(b, 2);
    w_local_get(b, 2); w_i32_load16_u(b, 0); w_local_set(b, 3); rx_step(b, 2, 2);
    // Count, flags, one pair for each range and a link for RX_TABLES.
    w_local_get(b, 3); w_i32_const(b, 3); w_i32_shl(b); w_i32_const(b, 16); w_i32_add(b);
    w_call(b, rt.fn_alloc); w_local_set(b, 5); rx_store(b, 5, 0, 3); rx_add(b, 5, 8); w_local_set(b, 6);
    w_block(b, WT_VOID); w_loop(b, WT_VOID);
        w_local_get(b, 3); w_i32_eqz(b); w_br_if(b, 1);
        for k in 2 {
            rx_varint(b);
            w_local_get(b, 7); w_local_get(b, 9); w_i32_add(b); w_local_set(b, 7); rx_store(b, 6, k * 4, 7);
        }
        rx_step(b, 7, 1); rx_step(b, 6, 8); rx_step(b, 3, -1); w_br(b, 0);
    w_end(b); w_end(b);
    w_local_get(b, 5); w_local_get(b, 12); w_i32_const(b, 24); w_i32_shr_u(b); w_i32_store(b, 4);
    w_local_get(b, 5);
    wm_set_func_body(wm, rt.fn_rx_property, 11, 0, 0, b[..]);
}

fn emit_rx_member(wm: WasmModule&, rt: const RtPlan&) {
    var b: u8[>..] = [];
    // The negative atom encodes an aligned address and an inversion bit.
    w_local_get(b, 0); w_i32_const(b, 1); w_i32_and(b); w_local_set(b, 6);
    w_i32_const(b, 0); w_local_get(b, 0); w_i32_sub(b); w_i32_const(b, -2); w_i32_and(b); w_local_set(b, 0);
    rx_load(b, 0, 0, 3);
    w_block(b, WT_VOID); w_loop(b, WT_VOID);
        w_local_get(b, 2); w_local_get(b, 3); w_i32_ge_u(b); w_br_if(b, 1);
        w_local_get(b, 2); w_local_get(b, 3); w_i32_add(b); w_i32_const(b, 1); w_i32_shr_u(b); w_local_set(b, 4);
        w_local_get(b, 0); w_local_get(b, 4); w_i32_const(b, 3); w_i32_shl(b); w_i32_add(b); w_local_set(b, 5);
        w_local_get(b, 1); w_local_get(b, 5); w_i32_load(b, 8); w_i32_lt_u(b);
        w_if(b, WT_VOID); w_local_get(b, 4); w_local_set(b, 3); w_br(b, 1); w_end(b);
        w_local_get(b, 1); w_local_get(b, 5); w_i32_load(b, 12); w_i32_le_u(b);
        w_if(b, WT_VOID); w_local_get(b, 6); w_i32_eqz(b); w_return(b); w_end(b);
        rx_add(b, 4, 1); w_local_set(b, 2); w_br(b, 0);
    w_end(b); w_end(b);
    w_local_get(b, 6);
    wm_set_func_body(wm, rt.fn_rx_member, 5, 0, 0, b[..]);
}
