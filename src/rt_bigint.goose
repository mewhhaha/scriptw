// BigInt payloads are immutable after normalization. The header stores the byte
// count and infinite sign extension (0 or 255). Bytes at +8 are little-endian
// two's complement, without redundant sign bytes. Thus both 0 and -1 have
// length zero. Internal arithmetic takes raw i32 pointers, JS uses TAG_BIG.
import std;
import model;
import ir;
import wasm_enc;
import rt_layout;
import rt_core;

fn big_step(b: u8[>..]&, loc: i64, delta: i64) {
    w_local_get(b, loc); w_i32_const(b, delta); w_i32_add(b); w_local_set(b, loc);
}
fn big_len(b: u8[>..]&, loc: i64) { w_local_get(b, loc); w_i32_load(b, 0); }
fn big_sign(b: u8[>..]&, loc: i64) { w_local_get(b, loc); w_i32_load(b, 4); }
fn big_at(b: u8[>..]&, ptr: i64, idx: i64) {
    w_local_get(b, ptr); w_local_get(b, idx); w_i32_add(b);
}
fn big_read(b: u8[>..]&, ptr: i64, idx: i64) {
    w_local_get(b, idx); big_len(b, ptr); w_i32_lt_u(b);
    w_if(b, WT_I32); big_at(b, ptr, idx); w_i32_load8_u(b, 8);
    w_else(b); big_sign(b, ptr); w_end(b);
}
fn big_loop(b: u8[>..]&, idx: i64, limit: i64) {
    w_block(b, WT_VOID); w_loop(b, WT_VOID);
    w_local_get(b, idx); w_local_get(b, limit); w_i32_ge_u(b); w_br_if(b, 1);
}
fn big_next(b: u8[>..]&, idx: i64) {
    big_step(b, idx, 1); w_br(b, 0); w_end(b); w_end(b);
}
fn big_error(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&, kind: i64, msg: const u8[:]) {
    w_i32_const(b, kind); w_push_static_str(b, wm, rt, m, msg); w_call(b, rt.fn_throw_err);
}
fn big_abs(b: u8[>..]&, rt: const RtPlan&, loc: i64) {
    big_sign(b, loc);
    w_if(b, WT_VOID); w_local_get(b, loc); w_call(b, rt.fn_big_neg); w_local_set(b, loc); w_end(b);
}
fn big_signed(b: u8[>..]&, rt: const RtPlan&, ptr: i64, neg: i64) {
    w_local_get(b, neg);
    w_if(b, WT_I32); w_local_get(b, ptr); w_call(b, rt.fn_big_neg);
    w_else(b); w_local_get(b, ptr); w_end(b);
}

fn emit_big_storage(wm: WasmModule&, rt: RtPlan&, m: Model&) {
    // Limit a single allocation before doing any size arithmetic. Reserve
    // padding so small magnitudes can always be read as a u32.
    {
        var b: u8[>..] = [];
        w_local_get(b, 0); w_i32_const(b, 16777216); w_i32_gt_u(b);
        w_if(b, WT_VOID); big_error(b, wm, rt, m, 3, "BigInt too large"); w_end(b);
        w_local_get(b, 0); w_i32_const(b, 12); w_i32_add(b); w_call(b, rt.fn_alloc);
        wm_set_func_body(wm, rt.fn_big_new, 0, 0, 0, b[..]);
    }
    {
        var b: u8[>..] = [];
        // normalize(ptr, used, extension) -> ptr
        w_block(b, WT_VOID); w_loop(b, WT_VOID);
            w_local_get(b, 1); w_i32_eqz(b); w_br_if(b, 1);
            big_at(b, 0, 1); w_i32_load8_u(b, 7); w_local_get(b, 2); w_i32_ne(b); w_br_if(b, 1);
            big_step(b, 1, -1); w_br(b, 0);
        w_end(b); w_end(b);
        w_local_get(b, 0); w_local_get(b, 1); w_i32_store(b, 0);
        w_local_get(b, 0); w_local_get(b, 2); w_i32_store(b, 4);
        w_local_get(b, 0);
        wm_set_func_body(wm, rt.fn_big_norm, 0, 0, 0, b[..]);
    }
    {
        var b: u8[>..] = [];
        w_i32_const(b, 8); w_call(b, rt.fn_big_new); w_local_tee(b, 1);
        w_local_get(b, 0); w_i64_store(b, 8);
        w_local_get(b, 1); w_i32_const(b, 8);
        w_local_get(b, 0); w_i64_const(b, 56); w_i64_shr_u(b); w_i32_wrap_i64(b);
        w_i32_const(b, 7); w_i32_shr_u(b); w_i32_const(b, 255); w_i32_mul(b);
        w_call(b, rt.fn_big_norm); w_big_tag(b);
        wm_set_func_body(wm, rt.fn_bigint_from_i64, 1, 0, 0, b[..]);
    }
    {
        var b: u8[>..] = [];
        // Negate without mutating an existing JS value.
        w_i32_const(b, 0); w_call(b, rt.fn_big_new);
        w_local_get(b, 0); w_call(b, rt.fn_big_sub);
        wm_set_func_body(wm, rt.fn_big_neg, 0, 0, 0, b[..]);
    }
    {
        var b: u8[>..] = [];
        // Compare high bytes first. More bytes means smaller for negatives.
        big_sign(b, 1); big_sign(b, 0); w_i32_sub(b); w_local_tee(b, 2);
        w_if(b, WT_VOID); w_local_get(b, 2); w_return(b); w_end(b);
        big_len(b, 0); big_len(b, 1); w_i32_sub(b); w_local_tee(b, 2);
        w_if(b, WT_VOID);
            w_local_get(b, 2); big_sign(b, 0);
            w_if(b, WT_I32); w_i32_const(b, -1); w_else(b); w_i32_const(b, 1); w_end(b);
            w_i32_mul(b); w_return(b);
        w_end(b);
        big_len(b, 0); w_local_set(b, 2);
        w_block(b, WT_VOID); w_loop(b, WT_VOID);
            w_local_get(b, 2); w_i32_eqz(b); w_br_if(b, 1);
            big_step(b, 2, -1);
            big_at(b, 0, 2); w_i32_load8_u(b, 8);
            big_at(b, 1, 2); w_i32_load8_u(b, 8); w_i32_sub(b); w_local_tee(b, 3);
            w_if(b, WT_VOID); w_local_get(b, 3); w_return(b); w_end(b);
            w_br(b, 0);
        w_end(b); w_end(b);
        w_i32_const(b, 0);
        wm_set_func_body(wm, rt.fn_big_cmp, 2, 0, 0, b[..]);
    }
}

// One extra byte absorbs the carry or borrow, the next is pure sign.
fn emit_big_binary(wm: WasmModule&, rt: const RtPlan&, fid: i64, op: i64) {
    var b: u8[>..] = [];
    // 0,1 operands, 2 size, 3 result, 4 index, 5 carry, 6 digit
    big_len(b, 0); big_len(b, 1); big_len(b, 0); big_len(b, 1); w_i32_gt_u(b); w_select(b);
    w_i32_const(b, 2); w_i32_add(b); w_local_tee(b, 2); w_call(b, rt.fn_big_new); w_local_set(b, 3);
    big_loop(b, 4, 2);
        big_at(b, 3, 4); big_read(b, 0, 4); big_read(b, 1, 4);
        if op == IR_ADD { w_i32_add(b); }
        else if op == IR_SUB { w_i32_sub(b); }
        else if op == IR_BAND { w_i32_and(b); }
        else if op == IR_BOR { w_i32_or(b); }
        else { w_i32_xor(b); }
        if op == IR_ADD || op == IR_SUB {
            w_local_get(b, 5); w_i32_add(b); w_local_tee(b, 6);
            w_i32_const(b, 8); w_i32_shr_s(b); w_local_set(b, 5); w_local_get(b, 6);
        }
        w_i32_store8(b, 8);
    big_next(b, 4);
    w_local_get(b, 3); w_local_get(b, 2); big_at(b, 3, 2); w_i32_load8_u(b, 7); w_call(b, rt.fn_big_norm);
    wm_set_func_body(wm, fid, 5, 0, 0, b[..]);
}

fn emit_big_mul(wm: WasmModule&, rt: const RtPlan&) {
    var b: u8[>..] = [];
    // 2 sign, 3/4 lengths, 5 product, 6/7 indices, 8 carry, 9 output address
    big_sign(b, 0); big_sign(b, 1); w_i32_xor(b); w_local_set(b, 2);
    big_abs(b, rt, 0); big_abs(b, rt, 1);
    big_len(b, 0); w_local_tee(b, 3); big_len(b, 1); w_local_tee(b, 4);
    w_i32_add(b); w_call(b, rt.fn_big_new); w_local_set(b, 5);
    big_loop(b, 6, 3);
        w_i32_const(b, 0); w_local_set(b, 7);
        w_i32_const(b, 0); w_local_set(b, 8);
        big_loop(b, 7, 4);
            big_at(b, 5, 6); w_local_get(b, 7); w_i32_add(b); w_local_tee(b, 9);
            w_local_get(b, 9); w_i32_load8_u(b, 8); w_local_get(b, 8); w_i32_add(b);
            big_at(b, 0, 6); w_i32_load8_u(b, 8); big_at(b, 1, 7); w_i32_load8_u(b, 8);
            w_i32_mul(b); w_i32_add(b); w_local_tee(b, 8); w_i32_store8(b, 8);
            w_local_get(b, 8); w_i32_const(b, 8); w_i32_shr_u(b); w_local_set(b, 8);
        big_next(b, 7);
        big_at(b, 5, 6); w_local_get(b, 4); w_i32_add(b); w_local_get(b, 8); w_i32_store8(b, 8);
    big_next(b, 6);
    w_local_get(b, 5); w_local_get(b, 3); w_local_get(b, 4); w_i32_add(b);
    w_i32_const(b, 0); w_call(b, rt.fn_big_norm); w_local_set(b, 5);
    big_signed(b, rt, 5, 2);
    wm_set_func_body(wm, rt.fn_big_mul, 8, 0, 0, b[..]);
}

// Binary long division. Keep the remainder in one mutable scratch buffer,
// with room for one more bit than the divisor. Quotients truncate toward zero.
fn emit_big_divmod(wm: WasmModule&, rt: RtPlan&, m: Model&) {
    var b: u8[>..] = [];
    // 0 dividend, 1 divisor, 2 want remainder, 3 sign, 4 quotient, 5 remainder
    // 6 bit index, 7 remainder capacity, 8 carry, 9 index, 10 digit, 11 byte index
    big_sign(b, 0); w_local_set(b, 3);
    w_local_get(b, 2); w_i32_eqz(b);
    w_if(b, WT_VOID); w_local_get(b, 3); big_sign(b, 1); w_i32_xor(b); w_local_set(b, 3); w_end(b);
    big_abs(b, rt, 0); big_abs(b, rt, 1);
    big_len(b, 1); w_i32_eqz(b);
    w_if(b, WT_VOID); big_error(b, wm, rt, m, 3, "BigInt division by zero"); w_end(b);
    big_len(b, 0); w_call(b, rt.fn_big_new); w_local_set(b, 4);
    big_len(b, 1); w_i32_const(b, 1); w_i32_add(b); w_local_tee(b, 7);
    w_call(b, rt.fn_big_new); w_local_set(b, 5);
    big_len(b, 0); w_i32_const(b, 3); w_i32_shl(b); w_local_set(b, 6);
    w_block(b, WT_VOID); w_loop(b, WT_VOID);
        w_local_get(b, 6); w_i32_eqz(b); w_br_if(b, 1);
        big_step(b, 6, -1);
        w_local_get(b, 6); w_i32_const(b, 3); w_i32_shr_u(b); w_local_set(b, 11);
        big_at(b, 0, 11); w_i32_load8_u(b, 8);
        w_local_get(b, 6); w_i32_const(b, 7); w_i32_and(b); w_i32_shr_u(b);
        w_i32_const(b, 1); w_i32_and(b); w_local_set(b, 8);
        w_i32_const(b, 0); w_local_set(b, 9);
        big_loop(b, 9, 7);
            big_at(b, 5, 9); big_at(b, 5, 9); w_i32_load8_u(b, 8);
            w_i32_const(b, 1); w_i32_shl(b); w_local_get(b, 8); w_i32_or(b);
            w_local_tee(b, 10); w_i32_store8(b, 8);
            w_local_get(b, 10); w_i32_const(b, 8); w_i32_shr_u(b); w_local_set(b, 8);
        big_next(b, 9);
        w_local_get(b, 5); w_local_get(b, 7); w_i32_const(b, 0); w_call(b, rt.fn_big_norm);
        w_local_get(b, 1); w_call(b, rt.fn_big_cmp); w_i32_const(b, 0); w_i32_ge_s(b);
        w_if(b, WT_VOID);
            w_i32_const(b, 0); w_local_set(b, 9);
            big_loop(b, 9, 7);
                big_at(b, 5, 9); big_at(b, 5, 9); w_i32_load8_u(b, 8);
                big_read(b, 1, 9); w_i32_sub(b); w_local_get(b, 8); w_i32_add(b);
                w_local_tee(b, 10); w_i32_store8(b, 8);
                w_local_get(b, 10); w_i32_const(b, 8); w_i32_shr_s(b); w_local_set(b, 8);
            big_next(b, 9);
            big_at(b, 4, 11); big_at(b, 4, 11); w_i32_load8_u(b, 8);
            w_i32_const(b, 1); w_local_get(b, 6); w_i32_const(b, 7); w_i32_and(b);
            w_i32_shl(b); w_i32_or(b); w_i32_store8(b, 8);
        w_end(b);
        w_br(b, 0);
    w_end(b); w_end(b);
    w_local_get(b, 2);
    w_if(b, WT_I32); w_local_get(b, 5); w_local_get(b, 7); w_i32_const(b, 0); w_call(b, rt.fn_big_norm);
    w_else(b); w_local_get(b, 4); big_len(b, 0); w_i32_const(b, 0); w_call(b, rt.fn_big_norm);
    w_end(b); w_local_set(b, 4);
    big_signed(b, rt, 4, 3);
    wm_set_func_body(wm, rt.fn_big_divmod, 9, 0, 0, b[..]);
}

// Read a signed shift count with saturation. Negative counts reverse direction.
fn emit_big_shift(wm: WasmModule&, rt: const RtPlan&) {
    var b: u8[>..] = [];
    // 0 value, 1 count, 2 right, 3 distance, 4 size, 5 result, 6 dst, 7 src, 8 offset
    w_local_get(b, 2); big_sign(b, 1); w_i32_eqz(b); w_i32_eqz(b); w_i32_xor(b); w_local_set(b, 2);
    big_abs(b, rt, 1);
    w_local_get(b, 0); w_i64_load(b, 0); w_i64_eqz(b);
    w_if(b, WT_VOID); w_local_get(b, 0); w_return(b); w_end(b);
    w_i32_const(b, 134217728); w_local_set(b, 3);
    big_len(b, 1); w_i32_const(b, 4); w_i32_le_u(b);
    w_local_get(b, 1); w_i32_load(b, 8); w_local_get(b, 3); w_i32_lt_u(b); w_i32_and(b);
    w_if(b, WT_VOID); w_local_get(b, 1); w_i32_load(b, 8); w_local_set(b, 3); w_end(b);
    // src bit for output bit zero = distance for right, -distance for left.
    w_local_get(b, 2); w_i32_eqz(b);
    w_if(b, WT_VOID); w_i32_const(b, 0); w_local_get(b, 3); w_i32_sub(b); w_local_set(b, 3); w_end(b);
    w_local_get(b, 3); w_i32_const(b, 7); w_i32_and(b); w_local_set(b, 8);
    w_local_get(b, 3); w_i32_const(b, 3); w_i32_shr_s(b); w_local_set(b, 7);
    big_len(b, 0); w_local_get(b, 7); w_i32_sub(b); w_local_tee(b, 4);
    w_i32_const(b, 0); w_i32_lt_s(b);
    w_if(b, WT_VOID); w_i32_const(b, 0); w_local_set(b, 4); w_end(b);
    w_local_get(b, 4); w_call(b, rt.fn_big_new); w_local_set(b, 5);
    big_loop(b, 6, 4);
        big_at(b, 5, 6);
        for k in 2 {
            w_local_get(b, 7); w_i32_const(b, 0); w_i32_lt_s(b);
            w_if(b, WT_I32); w_i32_const(b, 0); w_else(b); big_read(b, 0, 7); w_end(b);
            if k == 0 { big_step(b, 7, 1); }
        }
        w_i32_const(b, 8); w_i32_shl(b); w_i32_or(b); w_local_get(b, 8); w_i32_shr_u(b);
        w_i32_store8(b, 8);
    big_next(b, 6);
    w_local_get(b, 5); w_local_get(b, 4); big_sign(b, 0); w_call(b, rt.fn_big_norm);
    wm_set_func_body(wm, rt.fn_big_shift, 6, 0, 0, b[..]);
}

fn emit_big_pow(wm: WasmModule&, rt: RtPlan&, m: Model&) {
    var b: u8[>..] = [];
    // 0 base, 1 exponent, 2 remaining exponent, 3 accumulator
    big_sign(b, 1);
    w_if(b, WT_VOID); big_error(b, wm, rt, m, 3, "Negative BigInt exponent"); w_end(b);
    w_i64_const(b, 1); w_call(b, rt.fn_bigint_from_i64); w_i32_wrap_i64(b); w_local_set(b, 3);
    big_len(b, 1); w_i32_eqz(b);
    w_if(b, WT_VOID); w_local_get(b, 3); w_return(b); w_end(b);
    // 0, 1 and -1 admit arbitrarily large exponents.
    big_len(b, 0); w_i32_eqz(b);
    w_if(b, WT_VOID);
        big_sign(b, 0); w_local_get(b, 1); w_i32_load8_u(b, 8); w_i32_const(b, 1);
        w_i32_and(b); w_i32_eqz(b); w_i32_and(b);
        w_if(b, WT_VOID); w_local_get(b, 3); w_return(b); w_end(b);
        w_local_get(b, 0); w_return(b);
    w_end(b);
    w_local_get(b, 0); w_local_get(b, 3); w_call(b, rt.fn_big_cmp); w_i32_eqz(b);
    w_if(b, WT_VOID); w_local_get(b, 3); w_return(b); w_end(b);
    big_len(b, 1); w_i32_const(b, 4); w_i32_gt_u(b);
    w_local_get(b, 1); w_i32_load(b, 8); w_local_tee(b, 2); w_i32_const(b, 134217728); w_i32_ge_u(b); w_i32_or(b);
    w_if(b, WT_VOID); big_error(b, wm, rt, m, 3, "BigInt too large"); w_end(b);
    w_block(b, WT_VOID); w_loop(b, WT_VOID);
        w_local_get(b, 2); w_i32_const(b, 1); w_i32_and(b);
        w_if(b, WT_VOID); w_local_get(b, 3); w_local_get(b, 0); w_call(b, rt.fn_big_mul); w_local_set(b, 3); w_end(b);
        w_local_get(b, 2); w_i32_const(b, 1); w_i32_shr_u(b); w_local_tee(b, 2); w_i32_eqz(b); w_br_if(b, 1);
        w_local_get(b, 0); w_local_get(b, 0); w_call(b, rt.fn_big_mul); w_local_set(b, 0); w_br(b, 0);
    w_end(b); w_end(b);
    w_local_get(b, 3);
    wm_set_func_body(wm, rt.fn_big_pow, 2, 0, 0, b[..]);
}

// asIntN/asUintN copy the low bits and sign-extend the partial byte.
fn emit_big_narrow(wm: WasmModule&, rt: const RtPlan&) {
    var b: u8[>..] = [];
    // 0 ptr, 1 width, 2 signed, 3 size, 4 result, 5 index, 6 sign, 7 last, 8 mask
    w_local_get(b, 1); big_len(b, 0); w_i32_const(b, 3); w_i32_shl(b); w_i32_gt_u(b);
    w_local_get(b, 2); big_sign(b, 0); w_i32_eqz(b); w_i32_or(b); w_i32_and(b);
    w_if(b, WT_VOID); w_local_get(b, 0); w_return(b); w_end(b);
    w_local_get(b, 1); w_i32_const(b, 1); w_i32_sub(b); w_i32_const(b, 3); w_i32_shr_u(b);
    w_i32_const(b, 1); w_i32_add(b); w_local_set(b, 3);
    w_local_get(b, 1); w_i32_eqz(b);
    w_if(b, WT_VOID); w_i32_const(b, 0); w_call(b, rt.fn_big_new); w_return(b); w_end(b);
    w_local_get(b, 3); w_call(b, rt.fn_big_new); w_local_set(b, 4);
    big_loop(b, 5, 3);
        big_at(b, 4, 5); big_read(b, 0, 5); w_local_tee(b, 7); w_i32_store8(b, 8);
    big_next(b, 5);
    w_i32_const(b, 1); w_local_get(b, 1); w_i32_const(b, 1); w_i32_sub(b); w_i32_const(b, 7);
    w_i32_and(b); w_i32_shl(b); w_local_set(b, 8);
    w_local_get(b, 7); w_local_get(b, 8); w_i32_and(b); w_i32_eqz(b); w_i32_eqz(b); w_local_get(b, 2); w_i32_and(b);
    w_if(b, WT_VOID); w_i32_const(b, 255); w_local_set(b, 6); w_end(b);
    big_at(b, 4, 3); w_local_get(b, 7); w_local_get(b, 6); w_i32_xor(b);
    w_local_get(b, 8); w_i32_const(b, 2); w_i32_mul(b); w_i32_const(b, 1); w_i32_sub(b);
    w_i32_and(b); w_local_get(b, 6); w_i32_xor(b); w_i32_store8(b, 7);
    w_local_get(b, 4); w_local_get(b, 3); w_local_get(b, 6); w_call(b, rt.fn_big_norm);
    wm_set_func_body(wm, rt.fn_big_narrow, 6, 0, 0, b[..]);
}

// StringToBigInt returns undefined on invalid input. Comparisons consume that
// result directly, while ToBigInt raises SyntaxError.
fn emit_big_parse(wm: WasmModule&, rt: const RtPlan&) {
    var b: u8[>..] = [];
    // 0 string, 1 end, 2 pos, 3 char, 4 negative, 5 radix, 6 result, 7 used, 8 index, 9 carry
    big_len(b, 0); w_local_set(b, 1);
    w_trim_bounds(b, rt, 0, 2, 1, 3, true, true);
    w_local_get(b, 1); w_local_get(b, 2); w_i32_eq(b);
    w_if(b, WT_VOID); w_i64_const(b, 0); w_call(b, rt.fn_bigint_from_i64); w_return(b); w_end(b);
    w_i32_const(b, 10); w_local_set(b, 5);
    big_at(b, 0, 2); w_i32_load8_u(b, 8); w_local_tee(b, 3); w_i32_const(b, 45); w_i32_eq(b);
    w_local_tee(b, 4); w_local_get(b, 3); w_i32_const(b, 43); w_i32_eq(b); w_i32_or(b);
    w_if(b, WT_VOID); big_step(b, 2, 1);
    w_else(b);
        w_local_get(b, 3); w_i32_const(b, 48); w_i32_eq(b);
        w_local_get(b, 1); w_local_get(b, 2); w_i32_sub(b); w_i32_const(b, 1); w_i32_gt_u(b); w_i32_and(b);
        w_if(b, WT_VOID);
            big_at(b, 0, 2); w_i32_load8_u(b, 9); w_i32_const(b, 32); w_i32_or(b); w_local_set(b, 3);
            for k in 3 {
                w_local_get(b, 3); w_i32_const(b, if k == 0 { 120 } else if k == 1 { 98 } else { 111 }); w_i32_eq(b);
                w_if(b, WT_VOID);
                    w_i32_const(b, if k == 0 { 16 } else if k == 1 { 2 } else { 8 }); w_local_set(b, 5);
                    big_step(b, 2, 2);
                w_end(b);
            }
        w_end(b);
    w_end(b);
    w_local_get(b, 2); w_local_get(b, 1); w_i32_eq(b);
    w_if(b, WT_VOID); w_i64_const(b, JS_UNDEF); w_return(b); w_end(b);
    w_local_get(b, 1); w_local_get(b, 2); w_i32_sub(b); w_i32_const(b, 1); w_i32_add(b);
    w_i32_const(b, 1); w_i32_shr_u(b); w_call(b, rt.fn_big_new); w_local_set(b, 6);
    big_loop(b, 2, 1);
        big_at(b, 0, 2); w_i32_load8_u(b, 8); w_local_tee(b, 3); w_i32_const(b, 48); w_i32_sub(b);
        w_local_tee(b, 9); w_i32_const(b, 9); w_i32_gt_u(b);
        w_if(b, WT_VOID);
            w_local_get(b, 3); w_i32_const(b, 32); w_i32_or(b); w_i32_const(b, 97); w_i32_sub(b);
            w_local_tee(b, 9); w_i32_const(b, 5); w_i32_gt_u(b);
            w_if(b, WT_VOID); w_i64_const(b, JS_UNDEF); w_return(b); w_end(b);
            big_step(b, 9, 10);
        w_end(b);
        w_local_get(b, 9); w_local_get(b, 5); w_i32_ge_u(b);
        w_if(b, WT_VOID); w_i64_const(b, JS_UNDEF); w_return(b); w_end(b);
        w_i32_const(b, 0); w_local_set(b, 8);
        big_loop(b, 8, 7);
            big_at(b, 6, 8); big_at(b, 6, 8); w_i32_load8_u(b, 8); w_local_get(b, 5); w_i32_mul(b);
            w_local_get(b, 9); w_i32_add(b); w_local_tee(b, 9); w_i32_store8(b, 8);
            w_local_get(b, 9); w_i32_const(b, 8); w_i32_shr_u(b); w_local_set(b, 9);
        big_next(b, 8);
        w_local_get(b, 9);
        w_if(b, WT_VOID); big_at(b, 6, 7); w_local_get(b, 9); w_i32_store8(b, 8); big_step(b, 7, 1); w_end(b);
    big_next(b, 2);
    w_local_get(b, 6); w_local_get(b, 7); w_i32_store(b, 0);
    big_signed(b, rt, 6, 4); w_big_tag(b);
    wm_set_func_body(wm, rt.fn_bigint_from_str, 9, 0, 0, b[..]);
}

fn emit_big_format(wm: WasmModule&, rt: RtPlan&, m: Model&) {
    var b: u8[>..] = [];
    // 0 value, 1 radix, 2 sign, 3 size, 4 copy, 5 end, 6 pos, 7 index, 8 remainder
    big_sign(b, 0); w_local_set(b, 2); big_abs(b, rt, 0);
    big_len(b, 0); w_local_tee(b, 3); w_i32_eqz(b);
    w_if(b, WT_VOID); w_push_static_str(b, wm, rt, m, "0"); w_return(b); w_end(b);
    w_local_get(b, 3); w_call(b, rt.fn_alloc); w_local_tee(b, 4);
    w_local_get(b, 0); w_i32_const(b, 8); w_i32_add(b); w_local_get(b, 3); w_memory_copy(b);
    w_local_get(b, 3); w_i32_const(b, 3); w_i32_shl(b); w_i32_const(b, 1); w_i32_add(b);
    w_local_tee(b, 5); w_call(b, rt.fn_alloc); w_local_get(b, 5); w_i32_add(b); w_local_tee(b, 5); w_local_set(b, 6);
    w_loop(b, WT_VOID);
        w_i32_const(b, 0); w_local_set(b, 8);
        w_local_get(b, 3); w_local_set(b, 7);
        w_loop(b, WT_VOID);
            big_step(b, 7, -1);
            big_at(b, 4, 7); w_local_get(b, 8); w_i32_const(b, 8); w_i32_shl(b);
            big_at(b, 4, 7); w_i32_load8_u(b, 0); w_i32_or(b); w_local_tee(b, 8);
            w_local_get(b, 1); w_i32_div_u(b); w_i32_store8(b, 0);
            w_local_get(b, 8); w_local_get(b, 1); w_i32_rem_u(b); w_local_set(b, 8);
            w_local_get(b, 7); w_br_if(b, 0);
        w_end(b);
        big_step(b, 6, -1);
        w_local_get(b, 6); w_local_get(b, 8); w_i32_const(b, 48); w_i32_const(b, 87);
        w_local_get(b, 8); w_i32_const(b, 10); w_i32_lt_u(b); w_select(b); w_i32_add(b); w_i32_store8(b, 0);
        big_at(b, 4, 3); w_i32_const(b, 1); w_i32_sub(b); w_i32_load8_u(b, 0); w_i32_eqz(b);
        w_if(b, WT_VOID); big_step(b, 3, -1); w_end(b);
        w_local_get(b, 3); w_br_if(b, 0);
    w_end(b);
    w_local_get(b, 2);
    w_if(b, WT_VOID); big_step(b, 6, -1); w_local_get(b, 6); w_i32_const(b, 45); w_i32_store8(b, 0); w_end(b);
    w_local_get(b, 6); w_local_get(b, 5); w_local_get(b, 6); w_i32_sub(b); w_call(b, rt.fn_str_alloc);
    wm_set_func_body(wm, rt.fn_bigint_to_str, 7, 0, 0, b[..]);
}

fn emit_big_number(wm: WasmModule&, rt: RtPlan&, m: Model&) {
    var b: u8[>..] = [];
    // Extract the exact bytes of an integral double, including numbers > 2^64.
    // 0 number, 1 sign, 2 result, 3 length, 4 quotient
    w_local_get(b, 0); w_local_get(b, 0); w_f64_trunc(b); w_f64_sub(b); w_f64_const(b, 0.0); w_f64_ne(b);
    w_if(b, WT_VOID); big_error(b, wm, rt, m, 3, "BigInt requires a finite integer"); w_end(b);
    w_local_get(b, 0); w_f64_const(b, 0.0); w_f64_lt(b); w_local_set(b, 1);
    w_local_get(b, 0); w_f64_abs(b); w_local_set(b, 0);
    w_i32_const(b, 128); w_call(b, rt.fn_big_new); w_local_set(b, 2);
    w_block(b, WT_VOID); w_loop(b, WT_VOID);
        w_local_get(b, 0); w_f64_const(b, 0.0); w_f64_eq(b); w_br_if(b, 1);
        big_at(b, 2, 3); w_local_get(b, 0);
        w_local_get(b, 0); w_f64_const(b, 256.0); w_f64_div(b); w_f64_trunc(b); w_local_tee(b, 4);
        w_f64_const(b, 256.0); w_f64_mul(b); w_f64_sub(b); w_i32_trunc_sat_f64_u(b); w_i32_store8(b, 8);
        big_step(b, 3, 1); w_local_get(b, 4); w_local_set(b, 0); w_br(b, 0);
    w_end(b); w_end(b);
    w_local_get(b, 2); w_local_get(b, 3); w_i32_store(b, 0);
    big_signed(b, rt, 2, 1); w_big_tag(b);
    wm_set_func_body(wm, rt.fn_big_number, 3, 0, 1, b[..]);
}

fn emit_big_convert(wm: WasmModule&, rt: RtPlan&, m: Model&) {
    var b: u8[>..] = [];
    // ToBigInt(value, allowNumber). Only the BigInt function permits numbers.
    w_local_get(b, 0); w_i32_const(b, 1); w_call(b, rt.fn_to_prim); w_local_set(b, 0);
    w_has_tag_local(b, 0, TAG_BIG);
    w_if(b, WT_VOID); w_local_get(b, 0); w_return(b); w_end(b);
    w_has_tag_local(b, 0, TAG_STR);
    w_if(b, WT_VOID);
        w_local_get(b, 0); w_i32_wrap_i64(b); w_call(b, rt.fn_bigint_from_str); w_local_tee(b, 0);
        w_i64_const(b, JS_UNDEF); w_i64_eq(b);
        w_if(b, WT_VOID); big_error(b, wm, rt, m, 4, "Invalid BigInt string"); w_end(b);
        w_local_get(b, 0); w_return(b);
    w_end(b);
    w_local_get(b, 0); w_i64_const(b, JS_TRUE); w_i64_eq(b);
    w_local_get(b, 0); w_i64_const(b, JS_FALSE); w_i64_eq(b); w_i32_or(b);
    w_is_num_local(b, 0); w_local_get(b, 1); w_i32_and(b); w_i32_or(b);
    w_if(b, WT_VOID); w_local_get(b, 0); w_call(b, rt.fn_to_num); w_call(b, rt.fn_big_number); w_return(b); w_end(b);
    big_error(b, wm, rt, m, 1, "Cannot convert value to BigInt"); w_unreachable(b);
    wm_set_func_body(wm, rt.fn_big_convert, 0, 0, 0, b[..]);
}

// Compare a BigInt with another primitive. INT_MIN denotes unordered. Compare
// the truncated double exactly, then break a tie using its fractional part.
fn emit_big_compare(wm: WasmModule&, rt: const RtPlan&) {
    var b: u8[>..] = [];
    w_has_tag_local(b, 1, TAG_STR);
    w_if(b, WT_VOID); w_local_get(b, 1); w_i32_wrap_i64(b); w_call(b, rt.fn_bigint_from_str); w_local_set(b, 1); w_end(b);
    w_has_tag_local(b, 1, TAG_BIG);
    w_if(b, WT_VOID); w_big_ptr(b, 0); w_big_ptr(b, 1); w_call(b, rt.fn_big_cmp); w_return(b); w_end(b);
    w_local_get(b, 1); w_call(b, rt.fn_to_num); w_local_tee(b, 3); w_local_get(b, 3); w_f64_ne(b);
    w_if(b, WT_VOID); w_i32_const(b, -2147483648); w_return(b); w_end(b);
    w_local_get(b, 3); w_local_get(b, 3); w_f64_sub(b); w_f64_const(b, 0.0); w_f64_ne(b);
    w_if(b, WT_VOID);
        w_i32_const(b, -1); w_i32_const(b, 1); w_local_get(b, 3); w_f64_const(b, 0.0); w_f64_gt(b); w_select(b); w_return(b);
    w_end(b);
    w_big_ptr(b, 0); w_local_get(b, 3); w_f64_trunc(b); w_call(b, rt.fn_big_number); w_i32_wrap_i64(b);
    w_call(b, rt.fn_big_cmp); w_local_tee(b, 2);
    w_if(b, WT_VOID); w_local_get(b, 2); w_return(b); w_end(b);
    w_local_get(b, 3); w_local_get(b, 3); w_f64_trunc(b); w_f64_lt(b);
    w_local_get(b, 3); w_local_get(b, 3); w_f64_trunc(b); w_f64_gt(b); w_i32_sub(b);
    wm_set_func_body(wm, rt.fn_big_compare, 1, 0, 1, b[..]);
}

fn emit_rt_bigint(wm: WasmModule&, rt: RtPlan&, m: Model&) {
    emit_big_storage(wm, rt, m);
    emit_decimal_digits(wm, rt);
    emit_decimal_double(wm, rt);
    emit_big_binary(wm, rt, rt.fn_big_add, IR_ADD);
    emit_big_binary(wm, rt, rt.fn_big_sub, IR_SUB);
    emit_big_binary(wm, rt, rt.fn_big_and, IR_BAND);
    emit_big_binary(wm, rt, rt.fn_big_or, IR_BOR);
    emit_big_binary(wm, rt, rt.fn_big_xor, IR_BXOR);
    emit_big_mul(wm, rt);
    emit_big_divmod(wm, rt, m);
    emit_big_shift(wm, rt);
    emit_big_pow(wm, rt, m);
    emit_big_narrow(wm, rt);
    emit_big_parse(wm, rt);
    emit_big_format(wm, rt, m);
    emit_big_number(wm, rt, m);
    emit_big_double(wm, rt);
    emit_big_convert(wm, rt, m);
    emit_big_compare(wm, rt);
}

// For Number(bigint), keep eight leading bytes plus a sticky bit. At least
// four low bits are then discarded by the single correctly rounded conversion.
fn emit_big_double(wm: WasmModule&, rt: const RtPlan&) {
    var b: u8[>..] = [];
    // 0 ptr, 1 sign, 2 remaining, 3 count, 4 significand, 5 scale
    big_sign(b, 0); w_local_set(b, 1); big_abs(b, rt, 0);
    big_len(b, 0); w_local_set(b, 2);
    w_f64_const(b, 1.0); w_local_set(b, 5);
    w_block(b, WT_VOID); w_loop(b, WT_VOID);
        w_local_get(b, 2); w_i32_eqz(b); w_br_if(b, 1);
        big_step(b, 2, -1);
        w_local_get(b, 3); w_i32_const(b, 8); w_i32_lt_u(b);
        w_if(b, WT_VOID);
            w_local_get(b, 4); w_i64_const(b, 8); w_i64_shl(b);
            big_at(b, 0, 2); w_i32_load8_u(b, 8); w_i64_extend_i32_u(b); w_i64_or(b); w_local_set(b, 4);
        w_else(b);
            big_at(b, 0, 2); w_i32_load8_u(b, 8);
            w_if(b, WT_VOID); w_local_get(b, 4); w_i64_const(b, 1); w_i64_or(b); w_local_set(b, 4); w_end(b);
            w_local_get(b, 5); w_f64_const(b, 256.0); w_f64_mul(b); w_local_set(b, 5);
        w_end(b);
        big_step(b, 3, 1); w_br(b, 0);
    w_end(b); w_end(b);
    w_local_get(b, 4); w_f64_convert_i64_u(b);
    w_local_get(b, 1);
    w_if(b, WT_F64); w_local_get(b, 5); w_f64_neg(b); w_else(b); w_local_get(b, 5); w_end(b);
    w_f64_mul(b);
    wm_set_func_body(wm, rt.fn_big_double, 3, 1, 1, b[..]);
}

// Generate the shortest decimal for a positive finite double. Track exact
// distances to the two binary rounding boundaries (Dragon4). The caller's
// approximate decimal exponent is corrected before emitting any digits.
// No JS calls or heap references escape this computation, so all temporary
// BigInts can be reclaimed together. Only the decimal bytes survive.
fn decimal_scale(b: u8[>..]&, rt: const RtPlan&, loc: i64, factor: i64, shift: bool) {
    w_local_get(b, loc); w_local_get(b, factor);
    if shift { w_i32_const(b, 0); w_call(b, rt.fn_big_shift); }
    else { w_call(b, rt.fn_big_mul); }
    w_local_set(b, loc);
}
fn decimal_small(b: u8[>..]&, rt: const RtPlan&, n: i64) {
    w_i64_const(b, n); w_call(b, rt.fn_bigint_from_i64); w_i32_wrap_i64(b);
}

fn emit_decimal_digits(wm: WasmModule&, rt: const RtPlan&) {
    var b: u8[>..] = [];
    // 0 bits, 1 decimal exponent, 2 requested precision. i32: 16 heap mark, 3 binary exponent,
    // 4 remainder, 5 lower margin, 6 upper margin, 7 denominator, 8 factor,
    // 9 ten, 10 digit, 11 length, 12 even, 13 low, 14 high, 15 comparison.
    w_global_get(b, rt.g_heap_ptr); w_local_set(b, 16);
    w_local_get(b, 0); w_i64_const(b, 52); w_i64_shr_u(b); w_i32_wrap_i64(b); w_local_set(b, 3);
    w_local_get(b, 0); w_i64_const(b, 4503599627370495); w_i64_and(b); w_local_set(b, 0);
    w_local_get(b, 3);
    w_if(b, WT_VOID);
        w_local_get(b, 0); w_i64_const(b, 4503599627370496); w_i64_or(b); w_local_set(b, 0);
    w_else(b); w_i32_const(b, 1); w_local_set(b, 3); w_end(b);
    w_local_get(b, 0); w_i32_wrap_i64(b); w_i32_const(b, 1); w_i32_and(b); w_i32_eqz(b); w_local_set(b, 12);
    // Work in quarter ulps. Above the smallest normal, an exact power of
    // two has half as much room on its lower side as on its upper side.
    w_local_get(b, 0); w_i64_const(b, 2); w_i64_shl(b); w_call(b, rt.fn_bigint_from_i64); w_i32_wrap_i64(b); w_local_set(b, 4);
    decimal_small(b, rt, 1); w_local_set(b, 7);
    decimal_small(b, rt, 2); w_local_set(b, 6);
    w_local_get(b, 7); w_local_get(b, 6);
    w_local_get(b, 3); w_i32_const(b, 1); w_i32_gt_u(b);
    w_local_get(b, 0); w_i64_const(b, 4503599627370496); w_i64_eq(b); w_i32_and(b); w_select(b); w_local_set(b, 5);
    big_step(b, 3, -1077);
    w_local_get(b, 3); w_i32_const(b, 0); w_i32_lt_s(b);
    w_if(b, WT_VOID);
        w_i32_const(b, 0); w_local_get(b, 3); w_i32_sub(b); w_i64_extend_i32_u(b); w_call(b, rt.fn_bigint_from_i64); w_i32_wrap_i64(b); w_local_set(b, 8);
        decimal_scale(b, rt, 7, 8, true);
    w_else(b);
        w_local_get(b, 3); w_i64_extend_i32_u(b); w_call(b, rt.fn_bigint_from_i64); w_i32_wrap_i64(b); w_local_set(b, 8);
        for k in 3 { decimal_scale(b, rt, 4 + k, 8, true); }
    w_end(b);
    decimal_small(b, rt, 10); w_local_set(b, 9);
    w_local_get(b, 9);
    w_local_get(b, 1); w_i32_const(b, 0); w_i32_lt_s(b);
    w_if(b, WT_I32); w_i32_const(b, 0); w_local_get(b, 1); w_i32_sub(b);
    w_else(b); w_local_get(b, 1); w_end(b);
    w_i64_extend_i32_u(b); w_call(b, rt.fn_bigint_from_i64); w_i32_wrap_i64(b); w_call(b, rt.fn_big_pow); w_local_set(b, 8);
    w_local_get(b, 1); w_i32_const(b, 0); w_i32_lt_s(b);
    w_if(b, WT_VOID);
        for k in 3 { decimal_scale(b, rt, 4 + k, 8, false); }
    w_else(b); decimal_scale(b, rt, 7, 8, false); w_end(b);
    // Enforce 1 <= R/S < 10 even when the estimate rounded across a decade.
    w_block(b, WT_VOID); w_loop(b, WT_VOID);
        w_local_get(b, 4); w_local_get(b, 7); w_call(b, rt.fn_big_cmp); w_i32_const(b, 0); w_i32_ge_s(b); w_br_if(b, 1);
        for k in 3 { decimal_scale(b, rt, 4 + k, 9, false); }
        big_step(b, 1, -1); w_br(b, 0);
    w_end(b); w_end(b);
    w_block(b, WT_VOID); w_loop(b, WT_VOID);
        w_local_get(b, 4); w_local_get(b, 7); w_local_get(b, 9); w_call(b, rt.fn_big_mul); w_local_tee(b, 8);
        w_call(b, rt.fn_big_cmp); w_i32_const(b, 0); w_i32_lt_s(b); w_br_if(b, 1);
        w_local_get(b, 8); w_local_set(b, 7); big_step(b, 1, 1); w_br(b, 0);
    w_end(b); w_end(b);
    // toFixed encodes f fractional digits as -(f+1). Only convert to
    // significant digits once the exponent has been corrected. When all
    // digits are fractional and discarded, compare directly to half a unit.
    w_local_get(b, 2); w_i32_const(b, 0); w_i32_lt_s(b);
    w_if(b, WT_VOID);
        w_local_get(b, 1); w_local_get(b, 2); w_i32_sub(b); w_local_tee(b, 2);
        w_i32_const(b, 0); w_i32_le_s(b);
        w_if(b, WT_VOID);
            w_local_get(b, 2); w_i32_eqz(b);
            w_local_get(b, 4); w_local_get(b, 7); decimal_small(b, rt, 5); w_call(b, rt.fn_big_mul);
            w_call(b, rt.fn_big_cmp); w_i32_const(b, 0); w_i32_ge_s(b); w_i32_and(b); w_local_set(b, 10);
            w_i32_const(b, MEM_TMP_BUF); w_local_get(b, 10); w_i32_const(b, 48); w_i32_add(b); w_i32_store8(b, 0);
            w_local_get(b, 16); w_global_set(b, rt.g_heap_ptr);
            w_local_get(b, 1); w_i32_const(b, 1); w_i32_add(b); w_local_get(b, 10); w_i32_mul(b);
            w_i64_extend_i32_s(b); w_i64_const(b, 32); w_i64_shl(b); w_i64_const(b, 1); w_i64_or(b); w_return(b);
        w_end(b);
    w_end(b);
    w_block(b, WT_VOID); w_loop(b, WT_VOID);
        w_i32_const(b, 0); w_local_set(b, 10);
        w_block(b, WT_VOID); w_loop(b, WT_VOID);
            w_local_get(b, 4); w_local_get(b, 7); w_call(b, rt.fn_big_cmp); w_i32_const(b, 0); w_i32_lt_s(b); w_br_if(b, 1);
            w_local_get(b, 4); w_local_get(b, 7); w_call(b, rt.fn_big_sub); w_local_set(b, 4);
            big_step(b, 10, 1); w_br(b, 0);
        w_end(b); w_end(b);
        w_local_get(b, 2);
        w_if(b, WT_VOID);
            // Explicit precision rounds a tie away from zero. The same
            // carry propagation as shortest notation handles runs of nines.
            w_local_get(b, 11); w_i32_const(b, 1); w_i32_add(b); w_local_get(b, 2); w_i32_eq(b);
            w_if(b, WT_VOID);
                w_local_get(b, 4); w_local_get(b, 4); w_call(b, rt.fn_big_add); w_local_get(b, 7); w_call(b, rt.fn_big_cmp);
                w_i32_const(b, 0); w_i32_ge_s(b); w_local_set(b, 14); w_br(b, 3);
            w_end(b);
        w_else(b);
            // Even significands include both endpoints. A comparison < even
            // is therefore inclusive for even mantissas and exclusive for odd.
            w_local_get(b, 4); w_local_get(b, 5); w_call(b, rt.fn_big_cmp); w_local_get(b, 12); w_i32_lt_s(b); w_local_set(b, 13);
            w_local_get(b, 7); w_local_get(b, 4); w_local_get(b, 6); w_call(b, rt.fn_big_add);
            w_call(b, rt.fn_big_cmp); w_local_get(b, 12); w_i32_lt_s(b); w_local_set(b, 14);
            w_local_get(b, 13); w_local_get(b, 14); w_i32_or(b); w_br_if(b, 2);
        w_end(b);
        w_local_get(b, 11); w_local_get(b, 10); w_i32_const(b, 48); w_i32_add(b); w_i32_store8(b, MEM_TMP_BUF);
        big_step(b, 11, 1);
        decimal_scale(b, rt, 4, 9, false);
        w_local_get(b, 2); w_i32_eqz(b);
        w_if(b, WT_VOID); for k in 2 { decimal_scale(b, rt, 5 + k, 9, false); } w_end(b);
        w_br(b, 0);
    w_end(b); w_end(b);
    // If both candidates round-trip, choose the nearest, breaking ties to even.
    w_local_get(b, 14);
    w_if(b, WT_VOID);
        w_local_get(b, 4); w_local_get(b, 4); w_call(b, rt.fn_big_add); w_local_get(b, 7); w_call(b, rt.fn_big_cmp); w_local_set(b, 15);
        w_local_get(b, 13); w_i32_eqz(b);
        w_local_get(b, 15); w_i32_const(b, 0); w_i32_gt_s(b); w_i32_or(b);
        w_local_get(b, 15); w_i32_eqz(b); w_local_get(b, 10); w_i32_and(b); w_i32_or(b);
        w_if(b, WT_VOID);
            w_block(b, WT_VOID); w_loop(b, WT_VOID);
                w_local_get(b, 10); w_i32_const(b, 9); w_i32_ne(b); w_br_if(b, 1);
                w_local_get(b, 11); w_i32_eqz(b);
                w_if(b, WT_VOID); big_step(b, 1, 1); w_i32_const(b, 0); w_local_set(b, 10); w_br(b, 2); w_end(b);
                big_step(b, 11, -1); w_local_get(b, 11); w_i32_load8_u(b, MEM_TMP_BUF); w_i32_const(b, 48); w_i32_sub(b); w_local_set(b, 10);
                w_br(b, 0);
            w_end(b); w_end(b);
            big_step(b, 10, 1);
        w_end(b);
    w_end(b);
    w_local_get(b, 11); w_local_get(b, 10); w_i32_const(b, 48); w_i32_add(b); w_i32_store8(b, MEM_TMP_BUF);
    w_local_get(b, 16); w_global_set(b, rt.g_heap_ptr);
    w_local_get(b, 1); w_i64_extend_i32_s(b); w_i64_const(b, 32); w_i64_shl(b);
    w_local_get(b, 11); w_i32_const(b, 1); w_i32_add(b); w_i64_extend_i32_u(b); w_i64_or(b);
    wm_set_func_body(wm, rt.fn_decimal_digits, 14, 0, 0, b[..]);
}

fn big_bits(b: u8[>..]&, ptr: i64) {
    big_len(b, ptr); w_i32_const(b, 3); w_i32_shl(b); w_i32_const(b, 24); w_i32_add(b);
    w_local_get(b, ptr); big_len(b, ptr); w_i32_add(b); w_i32_load8_u(b, 7); w_i32_clz(b); w_i32_sub(b);
}

// Round a positive decimal rational to binary64 once. Scale the ratio so the
// integer quotient is its 53-bit significand (fewer bits for subnormals).
fn emit_decimal_double(wm: WasmModule&, rt: const RtPlan&) {
    var b: u8[>..] = [];
    // 0 digits, 1 decimal exponent, 2 N, 3 D, 4 binary exponent, 5 factor,
    // 6 quotient, 7 compare, 8 rounded significand
    big_len(b, 0); w_local_get(b, 1); w_i32_add(b); w_local_tee(b, 4);
    w_i32_const(b, 309); w_i32_gt_s(b);
    w_if(b, WT_VOID); w_f64_const(b, 1.0 / 0.0); w_return(b); w_end(b);
    w_local_get(b, 4); w_i32_const(b, -323); w_i32_lt_s(b);
    w_if(b, WT_VOID); w_f64_const(b, 0.0); w_return(b); w_end(b);
    w_local_get(b, 0); w_call(b, rt.fn_bigint_from_str); w_i32_wrap_i64(b); w_local_set(b, 2);
    decimal_small(b, rt, 1); w_local_set(b, 3);
    decimal_small(b, rt, 10);
    w_local_get(b, 1); w_i32_const(b, 0); w_i32_lt_s(b);
    w_if(b, WT_I32); w_i32_const(b, 0); w_local_get(b, 1); w_i32_sub(b);
    w_else(b); w_local_get(b, 1); w_end(b);
    w_i64_extend_i32_u(b); w_call(b, rt.fn_bigint_from_i64); w_i32_wrap_i64(b); w_call(b, rt.fn_big_pow); w_local_set(b, 5);
    w_local_get(b, 1); w_i32_const(b, 0); w_i32_lt_s(b);
    w_if(b, WT_VOID); w_local_get(b, 5); w_local_set(b, 3);
    w_else(b); decimal_scale(b, rt, 2, 5, false); w_end(b);
    big_bits(b, 2); big_bits(b, 3); w_i32_sub(b); w_local_set(b, 4);
    // Compare N/D with 2^e to disambiguate the bit-length estimate.
    w_local_get(b, 4); w_i32_const(b, 0); w_i32_lt_s(b);
    w_if(b, WT_I32);
        w_local_get(b, 2); w_i32_const(b, 0); w_local_get(b, 4); w_i32_sub(b);
        w_i64_extend_i32_u(b); w_call(b, rt.fn_bigint_from_i64); w_i32_wrap_i64(b); w_i32_const(b, 0);
        w_call(b, rt.fn_big_shift); w_local_get(b, 3); w_call(b, rt.fn_big_cmp);
    w_else(b);
        w_local_get(b, 2); w_local_get(b, 3);
        w_local_get(b, 4); w_i64_extend_i32_u(b); w_call(b, rt.fn_bigint_from_i64); w_i32_wrap_i64(b); w_i32_const(b, 0);
        w_call(b, rt.fn_big_shift); w_call(b, rt.fn_big_cmp);
    w_end(b);
    w_i32_const(b, 0); w_i32_lt_s(b);
    w_if(b, WT_VOID); big_step(b, 4, -1); w_end(b);
    w_local_get(b, 4); w_i32_const(b, 1023); w_i32_gt_s(b);
    w_if(b, WT_VOID); w_f64_const(b, 1.0 / 0.0); w_return(b); w_end(b);
    w_local_get(b, 4); w_i32_const(b, -1022); w_i32_lt_s(b);
    w_if(b, WT_VOID); w_i32_const(b, -1022); w_local_set(b, 4); w_end(b);
    w_local_get(b, 4); w_i32_const(b, 52); w_i32_lt_s(b);
    w_if(b, WT_VOID);
        w_i32_const(b, 52); w_local_get(b, 4); w_i32_sub(b); w_i64_extend_i32_u(b);
        w_call(b, rt.fn_bigint_from_i64); w_i32_wrap_i64(b); w_local_set(b, 5);
        decimal_scale(b, rt, 2, 5, true);
    w_else(b);
        w_local_get(b, 4); w_i32_const(b, 52); w_i32_sub(b); w_i64_extend_i32_u(b);
        w_call(b, rt.fn_bigint_from_i64); w_i32_wrap_i64(b); w_local_set(b, 5);
        decimal_scale(b, rt, 3, 5, true);
    w_end(b);
    w_local_get(b, 2); w_local_get(b, 3); w_i32_const(b, 0); w_call(b, rt.fn_big_divmod); w_local_tee(b, 6);
    w_i64_load(b, 8); w_local_set(b, 8);
    w_local_get(b, 2); w_local_get(b, 6); w_local_get(b, 3); w_call(b, rt.fn_big_mul); w_call(b, rt.fn_big_sub);
    w_local_tee(b, 2); w_local_get(b, 2); w_call(b, rt.fn_big_add); w_local_get(b, 3); w_call(b, rt.fn_big_cmp);
    w_local_tee(b, 7); w_i32_const(b, 0); w_i32_gt_s(b);
    w_local_get(b, 7); w_i32_eqz(b); w_local_get(b, 8); w_i32_wrap_i64(b); w_i32_and(b); w_i32_or(b);
    w_if(b, WT_VOID); w_local_get(b, 8); w_i64_const(b, 1); w_i64_add(b); w_local_set(b, 8); w_end(b);
    // The implicit bit and any rounding carry become part of the exponent.
    w_local_get(b, 4); w_i32_const(b, 1022); w_i32_add(b); w_i64_extend_i32_u(b);
    w_i64_const(b, 52); w_i64_shl(b); w_local_get(b, 8); w_i64_add(b); w_f64_reinterpret_i64(b);
    wm_set_func_body(wm, rt.fn_decimal_double, 6, 1, 0, b[..]);
}
