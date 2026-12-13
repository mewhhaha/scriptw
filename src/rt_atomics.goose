// The standalone WASI command owns one agent. No user code may run
// between reading and writing the element. Do all conversions first,
// then recheck the backing store in case a conversion resized it.
import std;
import model;
import wasm_enc;
import rt_layout;
import rt_core;
import rt_obj;
import rt_collection;
import rt_buffer;
import rt_bigint;

fn atomic_validate(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&) {
    w_bi_arg(b, 0); w_local_set(b, 15);
    buffer_brand(b, wm, rt, m, 15, 9, OK_TARR);
    w_local_get(b, 9); w_call(b, rt.fn_typed_length); w_local_tee(b, 8); w_i32_const(b, 0); w_i32_lt_s(b);
    w_local_get(b, 9); w_i32_load(b, 28); w_local_set(b, 12);
    w_local_get(b, 9); w_i32_load(b, 40); w_i32_load(b, 20); w_local_set(b, 11);
    w_local_get(b, 0); w_i32_const(b, BI_ATOMIC_NOTIFY); w_i32_ge_u(b);
    w_if(b, WT_I32);
        w_local_get(b, 12); w_i32_const(b, TAK_I32); w_i32_ne(b);
        w_local_get(b, 12); w_i32_const(b, TAK_BIG_I64); w_i32_ne(b); w_i32_and(b);
        w_is_op(b, BI_ATOMIC_NOTIFY); w_i32_eqz(b);
        w_local_get(b, 11); w_i32_const(b, OF_SHARED); w_i32_and(b); w_i32_eqz(b); w_i32_and(b); w_i32_or(b);
    w_else(b);
        w_local_get(b, 12); w_i32_const(b, TAK_U8C); w_i32_eq(b);
        w_local_get(b, 12); w_i32_const(b, TAK_F32); w_i32_sub(b); w_i32_const(b, 1); w_i32_le_u(b); w_i32_or(b);
        w_local_get(b, 12); w_i32_const(b, TAK_F16); w_i32_eq(b); w_i32_or(b);
        w_is_op(b, BI_ATOMIC_LOAD); w_i32_eqz(b);
        w_local_get(b, 11); w_i32_const(b, OF_IMMUTABLE); w_i32_and(b); w_i32_eqz(b); w_i32_eqz(b); w_i32_and(b); w_i32_or(b);
    w_end(b); w_i32_or(b);
    w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Invalid integer view for atomic access"); w_end(b);
    w_bi_arg(b, 1); buffer_index(b, wm, rt, m); w_local_tee(b, 5); w_local_get(b, 8); w_i32_ge_u(b);
    w_if(b, WT_VOID); buffer_range_error(b, wm, rt, m); w_end(b);
    w_typed_size(b, 12); w_local_set(b, 6);
}

// Keep the full ToIntegerOrInfinity or ToBigInt result for store.
// The other operations work modulo the element width.
fn atomic_value(b: u8[>..]&, rt: const RtPlan&, arg: i64, bits: i64) {
    w_local_get(b, 6); w_i32_const(b, 8); w_i32_eq(b);
    w_if(b, WT_VOID);
        w_bi_arg(b, arg); w_i32_const(b, 0); w_call(b, rt.fn_big_convert); w_local_tee(b, 16); w_i32_wrap_i64(b); w_local_set(b, 13);
        w_i64_const(b, 0); w_local_set(b, bits);
        w_i32_const(b, 0); w_local_set(b, 7);
        w_loop(b, WT_VOID);
            w_local_get(b, bits); big_read(b, 13, 7); w_i64_extend_i32_u(b);
            w_local_get(b, 7); w_i32_const(b, 3); w_i32_shl(b); w_i64_extend_i32_u(b);
            w_i64_shl(b); w_i64_or(b); w_local_set(b, bits);
            big_step(b, 7, 1); w_local_get(b, 7); w_i32_const(b, 8); w_i32_lt_u(b); w_br_if(b, 0);
        w_end(b);
    w_else(b);
        w_bi_arg(b, arg); w_call(b, rt.fn_to_num); w_f64_trunc(b); w_local_tee(b, 21); w_local_get(b, 21); w_f64_ne(b);
        w_if(b, WT_VOID); w_f64_const(b, 0.0); w_local_set(b, 21); w_end(b);
        w_local_get(b, 21); w_f64_const(b, 0.0); w_f64_add(b); w_call(b, rt.fn_box_f64); w_local_set(b, 16);
        w_local_get(b, 21); w_f64_to_i32_es(b, rt); w_i64_extend_i32_u(b); w_local_set(b, bits);
    w_end(b);
}

fn atomic_address(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&) {
    w_valid_typed_index(b, rt, 9, 5); w_i32_eqz(b);
    w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Atomic view changed during conversion"); w_end(b);
    w_local_get(b, 9); w_i32_load(b, 32); w_local_get(b, 5); w_local_get(b, 6); w_i32_mul(b); w_i32_add(b); w_local_set(b, 10);
}

fn atomic_load_bits(b: u8[>..]&) {
    for k in 4 {
        w_local_get(b, 6); w_i32_const(b, 1 << k); w_i32_eq(b);
        w_if(b, WT_VOID); w_local_get(b, 10);
            if k == 0 { w_i32_load8_u(b, 0); }
            if k == 1 { w_i32_load16_u(b, 0); }
            if k == 2 { w_i32_load(b, 0); }
            if k == 3 { w_i64_load(b, 0); } else { w_i64_extend_i32_u(b); }
            w_local_set(b, 20);
        w_end(b);
    }
}

fn atomic_matches(b: u8[>..]&) {
    w_local_get(b, 17); w_i64_const(b, -1); w_i64_const(b, 64);
    w_local_get(b, 6); w_i32_const(b, 3); w_i32_shl(b); w_i64_extend_i32_u(b); w_i64_sub(b); w_i64_shr_u(b);
    w_i64_and(b); w_local_get(b, 20); w_i64_eq(b);
}

fn emit_atomic_access(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&) {
    w_bi_case(b, BI_ATOMIC_PAUSE);
        w_bi_arg(b, 0); w_local_tee(b, 15); w_i64_const(b, JS_UNDEF); w_i64_ne(b);
        w_if(b, WT_VOID);
            w_is_num_local(b, 15); w_i32_eqz(b); w_local_get(b, 15); w_f64_reinterpret_i64(b); w_local_tee(b, 21);
            w_local_get(b, 21); w_f64_trunc(b); w_f64_ne(b); w_i32_or(b);
            w_local_get(b, 21); w_f64_abs(b); w_f64_const(b, 1.7976931348623157e308); w_f64_gt(b); w_i32_or(b);
            w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Expected integral pause count"); w_end(b);
        w_end(b); w_i64_const(b, JS_UNDEF); w_return(b);
    w_end(b);
    w_bi_case(b, BI_ATOMIC_LOCK_FREE);
        w_bi_arg(b, 0); w_call(b, rt.fn_to_num); w_f64_trunc(b); w_i32_trunc_sat_f64_u(b); w_local_set(b, 5);
        w_i64_const(b, JS_TRUE); w_i64_const(b, JS_FALSE);
        for k in 4 {
            w_local_get(b, 5); w_i32_const(b, 1 << k); w_i32_eq(b);
            if k != 0 { w_i32_or(b); }
        }
        w_select(b); w_return(b);
    w_end(b);
    atomic_validate(b, wm, rt, m);
    w_is_op(b, BI_ATOMIC_LOAD); w_i32_eqz(b);
    w_if(b, WT_VOID);
        atomic_value(b, rt, 2, 17);
        w_bi_case(b, BI_ATOMIC_CAS); atomic_value(b, rt, 3, 18); w_end(b);
    w_end(b);
    atomic_address(b, wm, rt, m);
    // Use the ordinary typed element conversion for the old JS value.
    w_local_get(b, 15); w_local_get(b, 5); w_f64_convert_i32_u(b); w_call(b, rt.fn_box_f64);
    w_call(b, rt.fn_prop_get); w_local_set(b, 19);
    w_bi_case(b, BI_ATOMIC_LOAD); w_local_get(b, 19); w_return(b); w_end(b);
    atomic_load_bits(b);
    w_bi_case(b, BI_ATOMIC_CAS);
        atomic_matches(b); w_i32_eqz(b); w_if(b, WT_VOID); w_local_get(b, 19); w_return(b); w_end(b);
        w_local_get(b, 18); w_local_set(b, 17);
    w_end(b);
    for k in 5 {
        w_bi_case(b, BI_ATOMIC_ADD + k);
            w_local_get(b, 20); w_local_get(b, 17);
            if k == 0 { w_i64_add(b); }
            if k == 1 { w_i64_sub(b); }
            if k == 2 { w_i64_and(b); }
            if k == 3 { w_i64_or(b); }
            if k == 4 { w_i64_xor(b); }
            w_local_set(b, 17);
        w_end(b);
    }
    for k in 4 {
        w_local_get(b, 6); w_i32_const(b, 1 << k); w_i32_eq(b);
        w_if(b, WT_VOID);
            w_local_get(b, 10); w_local_get(b, 17);
            if k != 3 { w_i32_wrap_i64(b); }
            if k == 0 { w_i32_store8(b, 0); }
            if k == 1 { w_i32_store16(b, 0); }
            if k == 2 { w_i32_store(b, 0); }
            if k == 3 { w_i64_store(b, 0); }
        w_end(b);
    }
    w_local_get(b, 16); w_local_get(b, 19); w_is_op(b, BI_ATOMIC_STORE); w_select(b); w_return(b);
}
