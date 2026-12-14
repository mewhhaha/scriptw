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

// Host buffers occupy reserved linear-memory pages. Hardware atomic RMW
// operations return the original element even if another agent immediately
// writes it. All coercions have already completed at this point.
fn atomic_shared_access(b: u8[>..]&, rt: const RtPlan&) {
    for k in 4 {
        w_local_get(b, 6); w_i32_const(b, 1 << k); w_i32_eq(b);
        w_if(b, WT_VOID);
        // Wasm has seven lanes per RMW family. Use the zero-extending
        // i64 lanes for 8/16/32-bit payloads, and full i64 for BigInt.
        let lane = if k == 3 { 1 } else { k+4 };
        for j in 9 {
            w_bi_case(b, BI_ATOMIC_ADD+j);
                w_local_get(b, 10);
                if j != 7 { w_local_get(b, 17); }
                if j == 6 { w_local_get(b, 18); }
                let op = if j == 7 { 0x10 + lane } else { 0x1e + (if j == 8 { 5 } else { j }) * 7 + lane };
                b.push(0xfe); wb_u32(b, op); wb_u32(b, k); wb_u32(b, 0);
                w_local_set(b, 20);
            w_end(b);
        }
        w_bi_case(b, BI_ATOMIC_STORE); w_local_get(b, 16); w_return(b); w_end(b);
        if k == 3 {
            w_i32_const(b, 8); w_call(b, rt.fn_big_new); w_local_tee(b, 8);
            w_local_get(b, 20); w_i64_store(b, 8);
            w_local_get(b, 8); w_i32_const(b, 8);
            w_i32_const(b, 255); w_i32_const(b, 0);
            w_local_get(b, 12); w_i32_const(b, TAK_BIG_I64); w_i32_eq(b);
            w_local_get(b, 20); w_i64_const(b, 0); w_i64_lt_s(b); w_i32_and(b); w_select(b);
            w_call(b, rt.fn_big_norm); w_big_tag(b); w_return(b);
        } else {
            let signed = if k == 0 { TAK_I8 } else if k == 1 { TAK_I16 } else { TAK_I32 };
            w_local_get(b, 12); w_i32_const(b, signed); w_i32_eq(b);
            w_if(b, WT_F64);
                w_local_get(b, 20); w_i32_wrap_i64(b);
                if k < 2 {
                    let shift = 32 - (8 << k);
                    w_i32_const(b, shift); w_i32_shl(b); w_i32_const(b, shift); w_i32_shr_s(b);
                }
                w_f64_convert_i32_s(b);
            w_else(b); w_local_get(b, 20); w_i32_wrap_i64(b); w_f64_convert_i32_u(b); w_end(b);
            w_call(b, rt.fn_box_f64); w_return(b);
        }
        w_end(b);
    }
    w_unreachable(b);
}

fn atomic_in_region(b: u8[>..]&, h: HostBinding) {
    w_local_get(b, 10); w_i32_const(b, h.offset); w_i32_sub(b);
    w_i32_const(b, h.length); w_i32_lt_u(b);
}

// The same shared pages can have different virtual addresses in two
// instances. Key wait queues by the host backing and relative offset.
fn atomic_host_wait(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&, notify: bool) {
    for i in m.hosts.len {
        let h = m.hosts[i];
        if h.length == 0 { continue; }
        atomic_in_region(b, h); w_if(b, WT_VOID);
            w_i32_const(b, 32); w_call(b, rt.fn_alloc); w_local_tee(b, 13);
            w_local_get(b, 10); w_i32_store(b, 0);
            w_local_get(b, 13); w_local_get(b, if notify { 14 } else { 6 }); w_i32_store(b, 4);
            if notify {
                w_i64_const(b, 4 << 32);
            } else {
                w_local_get(b, 13); w_local_get(b, 17); w_i64_store(b, 8);
                w_local_get(b, 13); w_local_get(b, 22); w_f64_store(b, 16);
                w_i64_const(b, 3 << 32); w_i64_const(b, 5 << 32); w_is_op(b, BI_ATOMIC_WAIT); w_select(b);
            }
            w_local_get(b, 13); w_i64_extend_i32_u(b); w_i64_or(b); w_call(b, rt.host_imports[i]); w_i32_wrap_i64(b);
            if notify { buffer_result(b, rt); }
            else {
                w_local_tee(b, 8); w_i32_const(b, 3); w_i32_eq(b);
                w_if(b, WT_VOID);
                    // The host arbitrates the deadline. Keep a NaN for
                    // indefinite waits so they alone never block a job.
                    w_local_get(b, 22); w_f64_const(b, 1.7976931348623157e308); w_f64_gt(b);
                    w_if(b, WT_VOID); w_f64_const(b, 0.0); w_f64_const(b, 0.0); w_f64_div(b); w_local_set(b, 22); w_end(b);
                    atomic_enqueue(b, wm, rt, m);
                w_end(b);
                w_local_get(b, 8); w_i32_eqz(b);
                w_if(b, WT_I64); w_push_static_str(b, wm, rt, m, "ok");
                w_else(b);
                    w_push_static_str(b, wm, rt, m, "not-equal"); w_push_static_str(b, wm, rt, m, "timed-out");
                    w_local_get(b, 8); w_i32_const(b, 1); w_i32_eq(b); w_select(b);
                w_end(b);
                atomic_wait_result(b, wm, rt, m, false);
            }
        w_end(b);
    }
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
    w_bi_case(b, BI_ATOMIC_TICK); atomic_deliver(b, wm, rt, m, true); w_end(b);
    atomic_validate(b, wm, rt, m);
    w_bi_case(b, BI_ATOMIC_NOTIFY);
        w_bi_arg(b, 2); w_local_tee(b, 16); w_i64_const(b, JS_UNDEF); w_i64_eq(b);
        w_if(b, WT_I32); w_i32_const(b, -1);
        w_else(b); w_local_get(b, 16); w_call(b, rt.fn_to_num); w_i32_trunc_sat_f64_u(b); w_end(b); w_local_set(b, 14);
        w_local_get(b, 11); w_i32_const(b, OF_SHARED); w_i32_and(b); w_i32_eqz(b);
        w_if(b, WT_VOID); w_i64_const(b, 0); w_return(b); w_end(b);
        atomic_address(b, wm, rt, m);
        if wm.shared { atomic_host_wait(b, wm, rt, m, true); }
        atomic_deliver(b, wm, rt, m, false);
    w_end(b);
    w_is_op(b, BI_ATOMIC_WAIT); w_is_op(b, BI_ATOMIC_WAIT_ASYNC); w_i32_or(b);
    w_if(b, WT_VOID); atomic_wait(b, wm, rt, m); w_end(b);
    w_is_op(b, BI_ATOMIC_LOAD); w_i32_eqz(b);
    w_if(b, WT_VOID);
        atomic_value(b, rt, 2, 17);
        w_bi_case(b, BI_ATOMIC_CAS); atomic_value(b, rt, 3, 18); w_end(b);
    w_end(b);
    atomic_address(b, wm, rt, m);
    if wm.shared {
        w_local_get(b, 11); w_i32_const(b, OF_SHARED); w_i32_and(b);
        w_if(b, WT_VOID); atomic_shared_access(b, rt); w_end(b);
    }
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

// Wait records form a FIFO shared by views of the same memory. A record
// contains next, absolute byte address, promise and monotonic deadline.
// The raw address is stable because buffers reserve their maximum capacity.
fn atomic_clock(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&) {
    w_i32_const(b, 1); w_i64_const(b, 1); w_i32_const(b, MEM_CLOCK_OUT); w_call(b, rt.imp_clock_time_get);
    w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Monotonic clock unavailable"); w_end(b);
    w_i32_const(b, MEM_CLOCK_OUT); w_i64_load(b, 0); w_f64_convert_i64_u(b);
}

fn atomic_wait_result(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&, pending: bool) {
    w_local_set(b, 19);
    w_bi_case(b, BI_ATOMIC_WAIT); w_local_get(b, 19); w_return(b); w_end(b);
    w_global_get(b, rt.g_obj_proto); w_call(b, rt.fn_new_obj); w_local_tee(b, 18); w_i32_wrap_i64(b); w_local_set(b, 13);
    w_local_get(b, 13); w_push_static_str(b, wm, rt, m, "async");
    w_i64_const(b, if pending { JS_TRUE } else { JS_FALSE }); w_i32_const(b, PDF_DEFAULT); w_call(b, rt.fn_prop_def_raw);
    w_local_get(b, 13); w_push_static_str(b, wm, rt, m, "value");
    w_local_get(b, 19); w_i32_const(b, PDF_DEFAULT); w_call(b, rt.fn_prop_def_raw);
    w_local_get(b, 18); w_return(b);
}

fn atomic_wait(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&) {
    atomic_value(b, rt, 2, 17);
    w_bi_arg(b, 3); w_call(b, rt.fn_to_num); w_local_set(b, 22);
    if !rt.can_block {
        w_bi_case(b, BI_ATOMIC_WAIT); w_type_error(b, wm, rt, m, "Agent cannot suspend"); w_end(b);
    }
    atomic_address(b, wm, rt, m);
    if wm.shared { atomic_host_wait(b, wm, rt, m, false); }
    atomic_load_bits(b);
    atomic_matches(b); w_i32_eqz(b);
    w_if(b, WT_VOID);
        w_push_static_str(b, wm, rt, m, "not-equal"); atomic_wait_result(b, wm, rt, m, false);
    w_end(b);
    w_local_get(b, 22); w_f64_const(b, 0.0); w_f64_le(b);
    w_if(b, WT_VOID);
        w_push_static_str(b, wm, rt, m, "timed-out"); atomic_wait_result(b, wm, rt, m, false);
    w_end(b);
    // Undefined and NaN mean infinity. Use NaN for an indefinite deadline.
    w_local_get(b, 22); w_f64_const(b, 1000000.0); w_f64_mul(b);
    atomic_clock(b, wm, rt, m); w_f64_add(b); w_local_tee(b, 22);
    w_f64_const(b, 1.7976931348623157e308); w_f64_gt(b);
    w_if(b, WT_VOID); w_f64_const(b, 0.0); w_f64_const(b, 0.0); w_f64_div(b); w_local_set(b, 22); w_end(b);
    w_is_op(b, BI_ATOMIC_WAIT);
    if rt.g_agent >= 0 {
        // A linked worker's blocking call suspends its compiled callback
        // on the same FIFO as waitAsync, leaving other agents runnable.
        w_global_get(b, rt.g_agent); w_i32_eqz(b); w_i32_and(b);
    }
    w_if(b, WT_VOID);
        // At a synchronous top-level wait only a finite timer can progress.
        w_local_get(b, 22); w_local_get(b, 22); w_f64_ne(b);
        w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Indefinite blocking requires a second agent"); w_end(b);
        w_loop(b, WT_VOID);
            atomic_clock(b, wm, rt, m); w_local_get(b, 22); w_f64_lt(b); w_br_if(b, 0);
        w_end(b);
        w_push_static_str(b, wm, rt, m, "timed-out"); w_return(b);
    w_end(b);
    w_i32_const(b, if rt.g_agent >= 0 { 32 } else { 24 }); w_call(b, rt.fn_alloc); w_local_set(b, 13);
    atomic_enqueue(b, wm, rt, m);
}

fn atomic_enqueue(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&) {
    w_local_get(b, 13); w_i32_const(b, 0); w_i32_store(b, 0);
    if rt.g_agent >= 0 { w_local_get(b, 13); w_global_get(b, rt.g_microtasks); w_i32_store(b, 24); }
    w_local_get(b, 13); w_local_get(b, 10); w_i32_store(b, 4);
    w_local_get(b, 13); w_call(b, rt.fn_promise_new); w_local_tee(b, 19); w_i64_store(b, 8);
    w_local_get(b, 13); w_local_get(b, 22); w_f64_store(b, 16);
    w_global_get(b, rt.g_wait_tail); w_if(b, WT_VOID);
        w_global_get(b, rt.g_wait_tail); w_local_get(b, 13); w_i32_store(b, 0);
    w_else(b); w_local_get(b, 13); w_global_set(b, rt.g_wait_head); w_end(b);
    w_local_get(b, 13); w_global_set(b, rt.g_wait_tail);
    w_local_get(b, 19); atomic_wait_result(b, wm, rt, m, true);
}

fn atomic_deliver(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&, tick: bool) {
    w_global_get(b, rt.g_wait_head); w_local_set(b, 5);
    w_i32_const(b, 0); w_local_set(b, 6); // previous
    w_i32_const(b, 0); w_local_set(b, 7); // notified
    w_i32_const(b, 0); w_local_set(b, 8); // pending timers or new jobs
    atomic_clock(b, wm, rt, m); w_local_set(b, 21);
    w_block(b, WT_VOID); w_loop(b, WT_VOID);
        w_local_get(b, 5); w_i32_eqz(b); w_br_if(b, 1);
        w_local_get(b, 5); w_i32_load(b, 0); w_local_set(b, 9);
        w_local_get(b, 5); w_f64_load(b, 16); w_local_tee(b, 22);
        w_local_get(b, 21); w_f64_le(b); w_local_tee(b, 13);
        if wm.shared {
            w_local_set(b, 11);
            w_local_get(b, 5); w_i32_load(b, 4); w_local_set(b, 12);
            for i in m.hosts.len {
                let h = m.hosts[i];
                if h.length == 0 { continue; }
                w_local_get(b, 12); w_i32_const(b, h.offset); w_i32_sub(b);
                w_i32_const(b, h.length); w_i32_lt_u(b);
                w_if(b, WT_VOID);
                    if tick {
                        w_local_get(b, 5); w_i64_extend_i32_u(b); w_i64_const(b, 6 << 32); w_i64_or(b);
                        w_call(b, rt.host_imports[i]); w_i32_wrap_i64(b); w_local_tee(b, 11);
                        w_i32_const(b, 2); w_i32_eq(b); w_local_set(b, 13);
                        w_local_get(b, 11); w_i32_const(b, 3); w_i32_ne(b); w_local_set(b, 11);
                    } else { w_i32_const(b, 0); w_local_set(b, 11); }
                w_end(b);
            }
            w_local_get(b, 11);
        }
        if !tick {
            w_local_get(b, 7); w_local_get(b, 14); w_i32_lt_u(b);
            w_local_get(b, 5); w_i32_load(b, 4); w_local_get(b, 10); w_i32_eq(b); w_i32_and(b); w_i32_or(b);
        }
        w_if(b, WT_VOID);
            w_local_get(b, 6); w_if(b, WT_VOID);
                w_local_get(b, 6); w_local_get(b, 9); w_i32_store(b, 0);
            w_else(b); w_local_get(b, 9); w_global_set(b, rt.g_wait_head); w_end(b);
            w_local_get(b, 9); w_i32_eqz(b);
            w_if(b, WT_VOID); w_local_get(b, 6); w_global_set(b, rt.g_wait_tail); w_end(b);
            w_local_get(b, 5); w_i64_load(b, 8);
            w_local_get(b, 13); w_if(b, WT_I64); w_push_static_str(b, wm, rt, m, "timed-out");
            w_else(b); big_step(b, 7, 1); w_push_static_str(b, wm, rt, m, "ok"); w_end(b);
            if rt.g_agent >= 0 {
                w_global_get(b, rt.g_microtasks); w_local_set(b, 12);
                w_local_get(b, 5); w_i32_load(b, 24); w_global_set(b, rt.g_microtasks);
            }
            w_call(b, rt.fn_promise_fulfill); w_drop(b);
            if rt.g_agent >= 0 { w_local_get(b, 12); w_global_set(b, rt.g_microtasks); }
            w_i32_const(b, 1); w_local_set(b, 8);
        w_else(b);
            w_local_get(b, 5); w_local_set(b, 6);
            w_local_get(b, 22); w_local_get(b, 22); w_f64_eq(b);
            w_if(b, WT_VOID); w_i32_const(b, 1); w_local_set(b, 8); w_end(b);
        w_end(b);
        w_local_get(b, 9); w_local_set(b, 5); w_br(b, 0);
    w_end(b); w_end(b);
    if tick {
        w_i64_const(b, JS_TRUE); w_i64_const(b, JS_FALSE); w_local_get(b, 8); w_select(b); w_return(b);
    } else {
        w_local_get(b, 7); buffer_result(b, rt);
    }
}
