// Numeric algorithms emitted into standalone Wasm. These helpers share the
// builtin dispatcher locals and use the same numeric ABI as JS operators.
import model;
import wasm_enc;
import rt_layout;
import rt_core;
import rt_obj;
import rt_bigint;
import rt_collection;

fn math_return(b: u8[>..]&, rt: const RtPlan&) {
    w_call(b, rt.fn_box_f64); w_return(b);
}

// A finite double is an integer multiple of 2^-1074. Each sign gets a
// 2160-bit magnitude, enough for 2098 input bits plus 53 bits of carry.
// Accumulation allocates no new limbs per input. The final subtraction
// and normalization use the ordinary BigInt representation.
fn math_sum(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&) {
    w_bi_case(b, BI_MATH_SUM);
    w_bi_arg(b, 0); w_local_set(b, 15);
    w_get_collection_iterator(b, wm, rt, m);
    for j in 2 { w_i32_const(b, 270); w_call(b, rt.fn_big_new); w_local_set(b, 5 + j); }
    w_i64_const(b, 0); w_local_set(b, 15);
    w_f64_const(b, 0.0); w_local_set(b, 21);
    w_i32_const(b, 0); w_local_set(b, 9);
    w_block(b, WT_VOID); w_loop(b, WT_VOID);
        w_collection_step(b, wm, rt, m);
        w_block(b, WT_VOID);
            w_block(b, WT_I64); w_try_table_catch(b, WT_VOID, rt.tag_js_exn, 0);
                w_local_get(b, 15); w_i64_const(b, 9007199254740991); w_i64_eq(b);
                w_if(b, WT_VOID); big_error(b, wm, rt, m, 3, "Too many summands"); w_end(b);
                w_is_num_local(b, 20); w_i32_eqz(b);
                w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Expected a number"); w_end(b);
            w_end(b); w_br(b, 1); w_end(b);
            w_close_on_throw(b, wm, rt, m, 17);
        w_end(b); // successful iterator value
        w_local_get(b, 15); w_i64_const(b, 1); w_i64_add(b); w_local_set(b, 15);
        w_local_get(b, 20); w_i64_const(b, 1); w_i64_const(b, 63); w_i64_shl(b); w_i64_eq(b); w_br_if(b, 0);
        w_i32_const(b, 1); w_local_set(b, 9);
        w_local_get(b, 20); w_i64_const(b, 52); w_i64_shr_u(b); w_i32_wrap_i64(b);
        w_i32_const(b, 2047); w_i32_and(b); w_local_tee(b, 7); w_i32_const(b, 2047); w_i32_eq(b);
        w_if(b, WT_VOID);
            // Accumulate infinities and NaNs separately. Continue validating
            // every value even when the numeric result is already determined.
            w_local_get(b, 21); w_local_get(b, 20); w_f64_reinterpret_i64(b); w_f64_add(b); w_local_set(b, 21);
            w_br(b, 1);
        w_end(b);
        w_local_get(b, 20); w_i64_const(b, 4503599627370495); w_i64_and(b); w_local_set(b, 16);
        w_local_get(b, 7); w_if(b, WT_VOID);
            big_step(b, 7, -1);
            w_local_get(b, 16); w_i64_const(b, 4503599627370496); w_i64_or(b); w_local_set(b, 16);
        w_end(b);
        w_local_get(b, 6); w_local_get(b, 5); w_local_get(b, 20); w_i64_const(b, 0); w_i64_lt_s(b); w_select(b);
        w_local_get(b, 7); w_i32_const(b, 3); w_i32_shr_u(b); w_i32_add(b); w_local_set(b, 8);
        w_local_get(b, 16); w_local_get(b, 7); w_i32_const(b, 7); w_i32_and(b); w_i64_extend_i32_u(b); w_i64_shl(b); w_local_set(b, 16);
        w_loop(b, WT_VOID);
            w_local_get(b, 8); w_local_get(b, 8); w_i32_load8_u(b, 8); w_i64_extend_i32_u(b);
            w_local_get(b, 16); w_i64_add(b); w_local_tee(b, 16); w_i32_wrap_i64(b); w_i32_store8(b, 8);
            big_step(b, 8, 1);
            w_local_get(b, 16); w_i64_const(b, 8); w_i64_shr_u(b); w_local_tee(b, 16); w_i64_eqz(b); w_i32_eqz(b); w_br_if(b, 0);
        w_end(b);
    w_br(b, 0); w_end(b); w_end(b);

    w_local_get(b, 9); w_i32_eqz(b);
    w_if(b, WT_VOID); w_f64_const(b, 0.0); w_f64_neg(b); math_return(b, rt); w_end(b);
    w_local_get(b, 21); w_f64_const(b, 0.0); w_f64_ne(b);
    w_if(b, WT_VOID); w_local_get(b, 21); math_return(b, rt); w_end(b);
    for j in 2 {
        w_local_get(b, 5 + j); w_i32_const(b, 270); w_i32_const(b, 0); w_call(b, rt.fn_big_norm);
    }
    w_call(b, rt.fn_big_sub); w_local_set(b, 5);
    big_sign(b, 5); w_local_set(b, 13); big_abs(b, rt, 5);
    // Keep eight leading bytes plus a sticky bit. The unsigned conversion
    // rounds once to nearest-even. Small subnormal sums are exact.
    big_len(b, 5); w_i32_const(b, 8); w_i32_gt_u(b);
    w_if(b, WT_I32); big_len(b, 5); w_i32_const(b, 8); w_i32_sub(b);
    w_else(b); w_i32_const(b, 0); w_end(b); w_local_set(b, 7);
    w_i32_const(b, 0); w_local_set(b, 12);
    w_i32_const(b, 0); w_local_set(b, 14);
    big_loop(b, 14, 7);
        big_at(b, 5, 14); w_i32_load8_u(b, 8); w_local_get(b, 12); w_i32_or(b); w_local_set(b, 12);
    big_next(b, 14);
    big_len(b, 5); w_i32_const(b, 8); w_i32_lt_u(b);
    w_if(b, WT_I64);
        w_i64_const(b, 0); w_local_set(b, 16);
        big_len(b, 5); w_local_set(b, 8);
        big_loop(b, 14, 8);
            big_at(b, 5, 14); w_i32_load8_u(b, 8); w_i64_extend_i32_u(b);
            w_local_get(b, 14); w_i32_const(b, 3); w_i32_shl(b); w_i64_extend_i32_u(b); w_i64_shl(b);
            w_local_get(b, 16); w_i64_or(b); w_local_set(b, 16);
        big_next(b, 14);
        w_local_get(b, 16);
    w_else(b); big_at(b, 5, 7); w_i64_load(b, 8); w_end(b);
    w_local_get(b, 12); w_i32_eqz(b); w_i32_eqz(b); w_i64_extend_i32_u(b); w_i64_or(b);
    w_f64_convert_i64_u(b); w_f64_const(b, 4503599627370496.0); w_f64_div(b);
    w_local_get(b, 7); w_i32_const(b, 256); w_i32_ge_u(b);
    w_if(b, WT_F64); w_f64_const(b, 1.0 / 0.0);
    w_else(b);
        w_local_get(b, 7); w_i32_const(b, 3); w_i32_shl(b); w_i32_const(b, 1); w_i32_add(b);
        w_i64_extend_i32_u(b); w_i64_const(b, 52); w_i64_shl(b); w_f64_reinterpret_i64(b);
    w_end(b); w_f64_mul(b);
    w_f64_const(b, -1.0); w_f64_const(b, 1.0); w_local_get(b, 13); w_select(b);
    w_f64_copysign(b); math_return(b, rt);
    w_end(b);
}

// Keep the low-order terms when exp(x) is close to one or 1+x rounds
// to one. The inverse hyperbolic functions use the same corrections.
fn emit_math_deltas(wm: WasmModule&, rt: const RtPlan&) {
    {
        var b: u8[>..] = [];
        w_local_get(b, 0); w_f64_abs(b); w_f64_const(b, 0.5); w_f64_le(b);
        w_if(b, WT_F64);
            w_f64_const(b, 1.0);
            for j in 15 {
                w_local_get(b, 0); w_f64_mul(b); w_f64_const(b, (16 - j) as! f64); w_f64_div(b);
                w_f64_const(b, 1.0); w_f64_add(b);
            }
            w_local_get(b, 0); w_f64_mul(b);
        w_else(b);
            w_local_get(b, 0); w_call(b, rt.fn_exp_f64); w_f64_const(b, 1.0); w_f64_sub(b);
        w_end(b);
        wm_set_func_body(wm, rt.fn_expm1, 0, 0, 0, b[..]);
    }
    {
        var b: u8[>..] = [];
        // Avoid losing x to the rounding of 1+x near zero. The first
        // omitted term at |x| <= 1/4 is smaller than 2^-64.
        w_local_get(b, 0); w_f64_abs(b); w_f64_const(b, 0.25); w_f64_le(b);
        w_if(b, WT_VOID);
            w_local_get(b, 0); w_local_get(b, 0); w_local_get(b, 0); w_f64_mul(b);
            w_f64_const(b, 1.0 / 32.0);
            for j in 30 {
                w_local_get(b, 0); w_f64_neg(b); w_f64_mul(b);
                w_f64_const(b, 1.0 / ((31-j) as! f64)); w_f64_add(b);
            }
            w_f64_mul(b); w_f64_sub(b); w_return(b);
        w_end(b);
        w_local_get(b, 0); w_f64_const(b, 1.0); w_f64_add(b); w_local_tee(b, 1);
        w_f64_const(b, 1.0); w_f64_eq(b);
        w_if(b, WT_VOID); w_local_get(b, 0); w_return(b); w_end(b);
        w_local_get(b, 1); w_call(b, rt.fn_log_f64);
        w_local_get(b, 1); w_f64_const(b, 0.0); w_f64_gt(b);
        w_local_get(b, 1); w_f64_const(b, 1.0 / 0.0); w_f64_lt(b); w_i32_and(b);
        w_if(b, WT_F64);
            w_local_get(b, 0); w_local_get(b, 1); w_f64_const(b, 1.0); w_f64_sub(b); w_f64_sub(b);
            w_local_get(b, 1); w_f64_div(b);
        w_else(b); w_f64_const(b, 0.0); w_end(b);
        w_f64_add(b);
        wm_set_func_body(wm, rt.fn_log1p, 0, 0, 1, b[..]);
    }
}

// Lambert's continued fractions. Form the correction to x first,
// preserving signed zero and the leading bits of small arguments.
fn math_tanh_small(b: u8[>..]&, rt: const RtPlan&, inverse: bool) {
    w_local_get(b, 22); w_f64_const(b, if inverse { 0.5 } else { 1.0 }); w_f64_le(b);
    w_if(b, WT_VOID);
        w_local_get(b, 21); w_local_get(b, 21); w_f64_mul(b); w_local_set(b, 23);
        w_local_get(b, 21); w_local_get(b, 21); w_local_get(b, 23);
        let levels: i64 = if inverse { 16 } else { 10 };
        w_f64_const(b, (2*levels + 1) as! f64); w_local_set(b, 22);
        for j in levels - 1 {
            let k = levels - j;
            w_f64_const(b, (2*k - 1) as! f64); w_local_get(b, 23);
            if inverse { w_f64_const(b, (k*k) as! f64); w_f64_mul(b); }
            w_local_get(b, 22); w_f64_div(b);
            if inverse { w_f64_sub(b); } else { w_f64_add(b); }
            w_local_set(b, 22);
        }
        w_local_get(b, 22); w_local_get(b, 23);
        if inverse { w_f64_sub(b); } else { w_f64_add(b); }
        w_f64_div(b); w_f64_mul(b);
        if inverse { w_f64_add(b); } else { w_f64_sub(b); }
        w_local_get(b, 21); w_f64_copysign(b); math_return(b, rt);
    w_end(b);
}

fn math_extended(b: u8[>..]&, rt: const RtPlan&) {
    w_bi_case(b, BI_MATH_F16ROUND);
        w_bi_arg(b, 0); w_call(b, rt.fn_to_num); w_local_set(b, 21);
        w_pack_half(b, 21, 22); w_unpack_half_bits(b); math_return(b, rt);
    w_end(b);
    w_bi_case(b, BI_MATH_EXPM1);
        w_bi_arg(b, 0); w_call(b, rt.fn_to_num); w_call(b, rt.fn_expm1); math_return(b, rt);
    w_end(b);
    w_bi_case(b, BI_MATH_LOG1P);
        w_bi_arg(b, 0); w_call(b, rt.fn_to_num); w_call(b, rt.fn_log1p); math_return(b, rt);
    w_end(b);
    for j in 2 {
        w_bi_case(b, if j == 0 { BI_MATH_SINH } else { BI_MATH_COSH });
            w_bi_arg(b, 0); w_call(b, rt.fn_to_num); w_local_tee(b, 21); w_f64_abs(b); w_local_tee(b, 22);
            w_f64_const(b, 700.0); w_f64_gt(b);
            w_if(b, WT_F64);
                w_local_get(b, 22); w_f64_const(b, 0.5); w_f64_mul(b); w_call(b, rt.fn_exp_f64); w_local_tee(b, 23);
                w_f64_const(b, 0.5); w_f64_mul(b); w_local_get(b, 23); w_f64_mul(b);
            w_else(b);
                if j == 0 {
                    // Odd series avoids amplification of expm1 rounding.
                    w_local_get(b, 22); w_f64_const(b, 1.0); w_f64_le(b);
                    w_if(b, WT_VOID);
                        w_local_get(b, 22); w_local_get(b, 22); w_f64_mul(b); w_local_set(b, 23);
                        w_local_get(b, 21); w_local_get(b, 21); w_f64_const(b, 1.0);
                        for k in 9 {
                            let n = 19 - k*2;
                            w_local_get(b, 23); w_f64_mul(b); w_f64_const(b, (n*(n-1)) as! f64); w_f64_div(b);
                            if n > 3 { w_f64_const(b, 1.0); w_f64_add(b); }
                        }
                        w_f64_mul(b); w_f64_add(b); math_return(b, rt);
                    w_end(b);
                    w_local_get(b, 22); w_call(b, rt.fn_expm1); w_local_tee(b, 23);
                    w_local_get(b, 23); w_local_get(b, 23); w_f64_const(b, 1.0); w_f64_add(b);
                } else {
                    w_local_get(b, 22); w_call(b, rt.fn_exp_f64); w_local_tee(b, 23);
                    w_f64_const(b, 1.0); w_local_get(b, 23);
                }
                w_f64_div(b); w_f64_add(b); w_f64_const(b, 0.5); w_f64_mul(b);
            w_end(b);
            if j == 0 { w_local_get(b, 21); w_f64_copysign(b); }
            math_return(b, rt);
        w_end(b);
        w_bi_case(b, if j == 0 { BI_MATH_ASINH } else { BI_MATH_ACOSH });
            w_bi_arg(b, 0); w_call(b, rt.fn_to_num); w_local_tee(b, 21);
            if j == 0 { w_f64_abs(b); }
            w_local_tee(b, 22); w_f64_const(b, 1.0e16); w_f64_gt(b);
            w_if(b, WT_F64);
                w_local_get(b, 22); w_call(b, rt.fn_log_f64); w_f64_const(b, 0.6931471805599453); w_f64_add(b);
            w_else(b);
                if j == 0 {
                    w_local_get(b, 22);
                    w_local_get(b, 22); w_local_get(b, 22); w_f64_mul(b); w_local_tee(b, 23);
                    w_local_get(b, 23); w_f64_const(b, 1.0); w_f64_add(b); w_f64_sqrt(b);
                    w_f64_const(b, 1.0); w_f64_add(b); w_f64_div(b);
                } else {
                    w_local_get(b, 22); w_f64_const(b, 1.0); w_f64_lt(b);
                    w_if(b, WT_VOID); w_f64_const(b, 0.0 / 0.0); math_return(b, rt); w_end(b);
                    w_local_get(b, 22); w_f64_const(b, 1.0); w_f64_sub(b); w_local_tee(b, 23);
                    w_local_get(b, 23); w_local_get(b, 22); w_f64_const(b, 1.0); w_f64_add(b); w_f64_mul(b); w_f64_sqrt(b);
                }
                w_f64_add(b); w_call(b, rt.fn_log1p);
            w_end(b);
            if j == 0 { w_local_get(b, 21); w_f64_copysign(b); }
            math_return(b, rt);
        w_end(b);
    }
    w_bi_case(b, BI_MATH_TANH);
        w_bi_arg(b, 0); w_call(b, rt.fn_to_num); w_local_tee(b, 21); w_f64_abs(b); w_local_set(b, 22);
        math_tanh_small(b, rt, false);
        w_f64_const(b, 1.0); w_f64_const(b, 2.0); w_local_get(b, 22);
        w_f64_const(b, 2.0); w_f64_mul(b); w_call(b, rt.fn_exp_f64);
        w_f64_const(b, 1.0); w_f64_add(b); w_f64_div(b); w_f64_sub(b);
        w_local_get(b, 21); w_f64_copysign(b); math_return(b, rt);
    w_end(b);
    w_bi_case(b, BI_MATH_ATANH);
        w_bi_arg(b, 0); w_call(b, rt.fn_to_num); w_local_tee(b, 21); w_f64_abs(b); w_local_set(b, 22);
        math_tanh_small(b, rt, true);
        w_local_get(b, 22);
        w_f64_const(b, 2.0); w_f64_mul(b);
        w_f64_const(b, 1.0); w_local_get(b, 22); w_f64_sub(b); w_f64_div(b);
        w_call(b, rt.fn_log1p); w_f64_const(b, 0.5); w_f64_mul(b);
        w_local_get(b, 21); w_f64_copysign(b); math_return(b, rt);
    w_end(b);
}

// Large angles need the low bits of x * (2/pi), even when the integral
// part is hundreds of bits long. These are the little-endian bytes of
// floor(2^1281/pi), computed with Machin's formula at 430 decimal digits.
fn angle_table(wm: WasmModule&, rt: RtPlan&) -> i64 {
    let digits: const u8[160] = [
        0x1d,0x36,0xf4,0x9a,0x20,0xbc,0xcf,0xf0,0xab,0x6b,0x7b,0xfc,0x46,0x30,0x03,0x56,
        0x08,0x5d,0x8d,0x1f,0xb1,0x5f,0xfb,0x6b,0xea,0x92,0x52,0x8a,0xf7,0x39,0x07,0x3d,
        0x7b,0xf1,0xe5,0xeb,0xc7,0xba,0x27,0x75,0x2d,0xea,0x5f,0x9e,0x66,0x3f,0x46,0x4f,
        0xb7,0x09,0xcb,0x27,0xcf,0x7e,0x36,0x6d,0x1f,0x6d,0x0a,0x5a,0x8b,0x11,0x2f,0xef,
        0x0f,0x98,0x05,0xde,0xff,0x97,0xf8,0x1f,0x3b,0x28,0xf9,0xbd,0x8b,0x5f,0x84,0x9c,
        0xf4,0x39,0x53,0x83,0x39,0xd6,0x91,0x39,0x41,0x7e,0x5f,0xb4,0x26,0x70,0x9c,0xe9,
        0x84,0x44,0xbb,0x2e,0xf5,0x35,0x82,0xe8,0x3e,0xa7,0x29,0xb1,0x1c,0xeb,0x1d,0xfe,
        0x1c,0x92,0xd1,0x09,0xea,0x2e,0x49,0x06,0xe0,0xd2,0x4d,0x42,0x3a,0x6e,0x24,0xb7,
        0x61,0xc5,0xbb,0xde,0xab,0x63,0x51,0xfe,0x41,0x90,0x43,0x3c,0x99,0x95,0x62,0xdb,
        0xc0,0xdd,0x34,0xf5,0xd1,0x57,0x27,0xfc,0x29,0x15,0x44,0x4e,0x6e,0x83,0xf9,0xa2,
    ];
    let base = rt.data_end;
    // For the smallest angle on this path the window ends six bytes
    // above the top digit. Reserve zero-extension before other data.
    wm_add_data(wm, base, digits[..]); rt.data_end += 168;
    return base;
}

// Shared sin/cos. Parameters are the angle and a quadrant offset (0/1).
fn emit_math_trig(wm: WasmModule&, rt: RtPlan&) {
    let table = angle_table(wm, rt);
    var b: u8[>..] = [];
    w_local_get(b, 0); w_f64_abs(b); w_local_tee(b, 13); w_f64_const(b, 1.0 / 0.0); w_f64_lt(b); w_i32_eqz(b);
    w_if(b, WT_VOID); w_f64_const(b, 0.0 / 0.0); w_return(b); w_end(b);
    w_local_get(b, 13); w_f64_const(b, 0.7853981633974483); w_f64_le(b);
    w_if(b, WT_VOID);
        w_local_get(b, 13); w_local_set(b, 14);
    w_else(b);
        w_local_get(b, 13); w_f64_const(b, 131072.0); w_f64_lt(b);
        w_if(b, WT_VOID);
            // The product with the leading 33 bits of pi/2 is exact.
            w_local_get(b, 13); w_f64_const(b, 0.6366197723675814); w_f64_mul(b); w_f64_nearest(b);
            w_local_tee(b, 16); w_i32_trunc_sat_f64_u(b); w_local_set(b, 2);
            w_local_get(b, 13);
            let parts: const f64[3] = [1.5707963267341256, 6.077100506303966e-11, 2.0222662487959506e-21];
            for v in parts { w_local_get(b, 16); w_f64_const(b, v); w_f64_mul(b); w_f64_sub(b); }
            w_local_set(b, 14);
        w_else(b);
            // The binary point is 1280 + 1075 - biased exponent bits
            // from the right in the product of the two integers.
            w_local_get(b, 13); w_i64_reinterpret_f64(b); w_local_set(b, 6);
            w_i32_const(b, 2355); w_local_get(b, 6); w_i64_const(b, 52); w_i64_shr_u(b);
            w_i32_wrap_i64(b); w_i32_sub(b); w_local_tee(b, 5);
            w_i32_const(b, 3); w_i32_shr_u(b); w_i32_const(b, table + 2); w_i32_add(b); w_local_tee(b, 4);
            w_i32_const(b, 26); w_i32_sub(b); w_local_set(b, 3);
            w_local_get(b, 6); w_i64_const(b, 4503599627370495); w_i64_and(b);
            w_i64_const(b, 4503599627370496); w_i64_or(b); w_local_set(b, 6);
            // Shift in one product byte per iteration. The low guard
            // bytes absorb carry uncertainty from the omitted low digits.
            big_loop(b, 3, 4);
                w_local_get(b, 3); w_i32_load8_u(b, 0); w_i64_extend_i32_u(b); w_local_get(b, 6);
                w_i64_mul(b); w_local_get(b, 7); w_i64_add(b); w_local_set(b, 7);
                for j in 3 {
                    w_local_get(b, 8 + j); w_i64_const(b, 8); w_i64_shr_u(b);
                    w_local_get(b, if j == 2 { 7 } else { 9 + j }); w_i64_const(b, 56); w_i64_shl(b);
                    w_i64_or(b); w_local_set(b, 8 + j);
                }
                w_local_get(b, 7); w_i64_const(b, 8); w_i64_shr_u(b); w_local_set(b, 7);
            big_next(b, 3);
            w_local_get(b, 5); w_i32_const(b, 7); w_i32_and(b); w_i32_const(b, 48); w_i32_add(b); w_local_set(b, 5);
            w_local_get(b, 10); w_local_get(b, 5); w_i64_extend_i32_u(b); w_i64_shr_u(b); w_i32_wrap_i64(b); w_local_set(b, 2);
            // Signed 128-bit fraction relative to the nearest quadrant.
            for j in 2 {
                w_local_get(b, 10 - j); w_i32_const(b, 64); w_local_get(b, 5); w_i32_sub(b); w_i64_extend_i32_u(b); w_i64_shl(b);
                w_local_get(b, 9 - j); w_local_get(b, 5); w_i64_extend_i32_u(b); w_i64_shr_u(b); w_i64_or(b);
                w_local_set(b, 11 + j);
            }
            w_local_get(b, 11); w_i64_const(b, 0); w_i64_lt_s(b);
            w_if(b, WT_VOID);
                big_step(b, 2, 1);
                w_i64_const(b, 0); w_local_get(b, 11); w_i64_sub(b);
                w_local_get(b, 12); w_i64_eqz(b); w_i32_eqz(b); w_i64_extend_i32_u(b); w_i64_sub(b); w_local_set(b, 11);
                w_i64_const(b, 0); w_local_get(b, 12); w_i64_sub(b); w_local_set(b, 12);
                w_f64_const(b, -1.5707963267948966); w_local_set(b, 16);
            w_else(b); w_f64_const(b, 1.5707963267948966); w_local_set(b, 16); w_end(b);
            w_local_get(b, 11); w_f64_convert_i64_u(b);
            w_local_get(b, 12); w_f64_convert_i64_u(b); w_f64_const(b, 5.421010862427522e-20); w_f64_mul(b);
            w_f64_add(b); w_f64_const(b, 5.421010862427522e-20); w_f64_mul(b);
            w_local_get(b, 16); w_f64_mul(b); w_local_set(b, 14);
        w_end(b);
    w_end(b);
    w_local_get(b, 2); w_local_get(b, 1); w_i32_add(b); w_local_set(b, 2);
    w_local_get(b, 14); w_local_get(b, 14); w_f64_mul(b); w_f64_neg(b); w_local_set(b, 15);
    w_local_get(b, 2); w_i32_const(b, 1); w_i32_and(b); w_if(b, WT_F64);
    for j in 2 {
        if j != 0 { w_else(b); }
        w_f64_const(b, 1.0);
        for i in 9 {
            let n = 18 + j - i * 2;
            w_local_get(b, 15); w_f64_mul(b); w_f64_const(b, (n * (n - 1)) as! f64); w_f64_div(b);
            w_f64_const(b, 1.0); w_f64_add(b);
        }
        if j == 1 { w_local_get(b, 14); w_f64_mul(b); }
    }
    w_end(b); w_local_set(b, 14);
    w_local_get(b, 2); w_i32_const(b, 2); w_i32_and(b); w_i32_eqz(b);
    w_local_get(b, 1); w_i32_eqz(b); w_local_get(b, 0); w_i64_reinterpret_f64(b); w_i64_const(b, 0); w_i64_lt_s(b); w_i32_and(b);
    w_i32_xor(b);
    w_if(b, WT_F64); w_local_get(b, 14); w_else(b); w_local_get(b, 14); w_f64_neg(b); w_end(b);
    wm_set_func_body(wm, rt.fn_trig, 4, 7, 4, b[..]);
}
