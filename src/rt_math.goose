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
