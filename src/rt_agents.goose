// Cooperative agents for the test host. Each linked entry owns an
// independent global environment and job queue. Shared buffer wrappers
// refer to the same reserved byte storage in the module's linear memory.
// Worker record: next +0, realm +4, jobs +8, left +12, receiver +16,
// result promise +24, suspended loop +32. Reports are a separate FIFO of [next, string].
import model;
import wasm_enc;
import rt_layout;
import rt_core;
import rt_obj;
import rt_buffer;

fn agent_append(b: u8[>..]&, head: i64, tail: i64, ptr: i64) {
    w_local_get(b, ptr); w_i32_const(b, 0); w_i32_store(b, 0);
    w_global_get(b, tail); w_if(b, WT_VOID);
        w_global_get(b, tail); w_local_get(b, ptr); w_i32_store(b, 0);
    w_else(b); w_local_get(b, ptr); w_global_set(b, head); w_end(b);
    w_local_get(b, ptr); w_global_set(b, tail);
}

fn agent_save(b: u8[>..]&, rt: const RtPlan&) {
    w_i32_const(b, 0); w_local_set(b, 14);
    w_global_get(b, rt.g_realm); w_local_set(b, 6);
    w_global_get(b, rt.g_microtasks); w_local_set(b, 7);
    w_global_get(b, rt.g_arg_sp); w_local_set(b, 11);
    w_block(b, WT_VOID); w_block(b, WT_I64); w_try_table_catch(b, WT_VOID, rt.tag_js_exn, 0);
}

fn agent_restore(b: u8[>..]&, rt: const RtPlan&) {
    w_end(b); w_br(b, 1); w_end(b);
    w_local_set(b, 20); w_i32_const(b, 1); w_local_set(b, 14);
    w_end(b);
    w_local_get(b, 11); w_global_set(b, rt.g_arg_sp);
    w_local_get(b, 6); w_call(b, rt.fn_enter_realm);
    w_local_get(b, 7); w_global_set(b, rt.g_microtasks);
    w_i32_const(b, 0); w_global_set(b, rt.g_agent);
    w_local_get(b, 14); w_if(b, WT_VOID); w_local_get(b, 20); w_throw(b, rt.tag_js_exn); w_end(b);
}

// Entry parameters stand for complete decimal literals. Reject code,
// identifiers and arbitrary token fragments instead of evaluating them.
fn agent_parameters(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&) {
    w_i32_const(b, 2); w_local_set(b, 5);
    w_block(b, WT_VOID); w_loop(b, WT_VOID);
        w_local_get(b, 5); w_local_get(b, 3); w_i32_ge_u(b); w_br_if(b, 1);
        w_local_get(b, 2); w_local_get(b, 5); w_i32_const(b, 3); w_i32_shl(b); w_i32_add(b); w_local_tee(b, 8);
        w_i64_load(b, 0); w_local_tee(b, 15); w_i32_wrap_i64(b); w_local_tee(b, 9); w_i32_load(b, 0); w_local_set(b, 10);
        w_local_get(b, 9); w_local_get(b, 10); w_i32_add(b); w_i32_load8_u(b, 7);
        w_i32_const(b, 110); w_i32_eq(b); w_local_set(b, 12);
        w_local_get(b, 10); w_local_get(b, 12); w_i32_sub(b); w_local_set(b, 10);
        w_local_get(b, 9); w_i32_load8_u(b, 8); w_i32_const(b, 45); w_i32_eq(b); w_local_set(b, 13);
        w_local_get(b, 13); w_local_get(b, 10); w_i32_ge_u(b);
        w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Expected a numeric worker parameter"); w_end(b);
        w_loop(b, WT_VOID);
            w_local_get(b, 9); w_local_get(b, 13); w_i32_add(b); w_i32_load8_u(b, 8);
            w_i32_const(b, 48); w_i32_sub(b); w_i32_const(b, 9); w_i32_gt_u(b);
            w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Expected a numeric worker parameter"); w_end(b);
            w_local_get(b, 13); w_i32_const(b, 1); w_i32_add(b); w_local_tee(b, 13);
            w_local_get(b, 10); w_i32_lt_u(b); w_br_if(b, 0);
        w_end(b);
        w_local_get(b, 8);
        w_local_get(b, 12); w_if(b, WT_I64);
            w_local_get(b, 9); w_i32_const(b, 0); w_local_get(b, 10); w_call(b, rt.fn_str_slice);
            w_i32_wrap_i64(b); w_call(b, rt.fn_bigint_from_str);
        w_else(b); w_local_get(b, 15); w_call(b, rt.fn_to_num); w_call(b, rt.fn_box_f64); w_end(b);
        w_i64_store(b, 0);
        w_local_get(b, 5); w_i32_const(b, 1); w_i32_add(b); w_local_set(b, 5); w_br(b, 0);
    w_end(b); w_end(b);
}

fn agent_start(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&) {
    agent_parameters(b, wm, rt, m);
    agent_save(b, rt);
        w_i32_const(b, 40); w_call(b, rt.fn_alloc); w_local_tee(b, 5); w_global_set(b, rt.g_agent);
        w_i32_const(b, 0); w_global_set(b, rt.g_microtasks);
        w_call(b, rt.fn_init_realm);
        w_local_get(b, 5); w_global_get(b, rt.g_realm); w_i32_store(b, 4);
        w_local_get(b, 5); w_global_get(b, rt.g_microtasks); w_i32_store(b, 8);
        // Only this fresh, unobservable closure is transferred. Source
        // functions and ordinary JS arguments never cross the boundary.
        w_bi_arg(b, 1); w_local_tee(b, 15); w_i32_wrap_i64(b); w_global_get(b, rt.g_realm); w_i32_store(b, 52);
        w_local_get(b, 15); w_i32_wrap_i64(b); w_global_get(b, rt.g_fn_proto); w_i32_store(b, 4);
        w_local_get(b, 15); w_global_get(b, rt.g_global_obj); w_i64_extend_i32_u(b); w_i64_const(b, TAG_OBJ); w_i64_or(b);
        w_local_get(b, 2); w_i32_const(b, 16); w_i32_add(b); w_local_get(b, 3); w_i32_const(b, 2); w_i32_sub(b);
        w_i64_const(b, JS_UNDEF); w_call(b, rt.fn_call); w_drop(b);
        w_call(b, rt.fn_promise_drain);
    agent_restore(b, rt);
    agent_append(b, rt.g_agents, rt.g_agent_tail, 5);
    w_i64_const(b, JS_UNDEF); w_return(b);
}

fn agent_broadcast(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&) {
    w_bi_arg(b, 0); w_local_set(b, 15);
    buffer_brand(b, wm, rt, m, 15, 9, OK_ABUF);
    w_local_get(b, 9); w_i32_load(b, 20); w_i32_const(b, OF_SHARED); w_i32_and(b); w_i32_eqz(b);
    w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Broadcast requires shared storage"); w_end(b);
    w_bi_arg(b, 1); w_call(b, rt.fn_to_num); w_f64_to_i32_es(b, rt); w_f64_convert_i32_s(b);
    w_call(b, rt.fn_box_f64); w_local_set(b, 16);
}

fn agent_run(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&) {
    w_bi_case(b, BI_AGENT_BROADCAST); agent_broadcast(b, wm, rt, m); w_end(b);
    w_global_get(b, rt.g_wait_head); w_if(b, WT_VOID);
        w_i32_const(b, BI_ATOMIC_TICK); w_i64_const(b, JS_UNDEF);
        w_global_get(b, rt.g_arg_sp); w_i32_const(b, 0); w_i64_const(b, JS_UNDEF); w_call(b, rt.fn_call_builtin); w_drop(b);
    w_end(b);
    agent_save(b, rt);
        w_global_get(b, rt.g_agents); w_local_set(b, 5);
        w_block(b, WT_VOID); w_loop(b, WT_VOID);
            w_local_get(b, 5); w_i32_eqz(b); w_br_if(b, 1);
            w_local_get(b, 5); w_i32_load(b, 12); w_i32_eqz(b);
            w_if(b, WT_VOID);
                w_local_get(b, 5); w_global_set(b, rt.g_agent);
                w_local_get(b, 5); w_i32_load(b, 4); w_call(b, rt.fn_enter_realm);
                w_local_get(b, 5); w_i32_load(b, 8); w_global_set(b, rt.g_microtasks);
                // Resume at most once per turn, even when the next
                // iteration immediately creates a new suspension.
                w_local_get(b, 5); w_i64_load(b, 32); w_local_set(b, 18);
                w_has_tag_local(b, 18, TAG_OBJ); w_if(b, WT_VOID);
                    w_local_get(b, 5); w_i64_const(b, JS_UNDEF); w_i64_store(b, 32);
                    w_local_get(b, 18); w_i64_const(b, JS_UNDEF); w_call(b, rt.fn_promise_fulfill); w_drop(b);
                w_end(b);
                w_local_get(b, 5); w_i64_load(b, 16); w_local_set(b, 17);
                w_has_tag_local(b, 17, TAG_FN);
                w_local_get(b, 0); w_i32_const(b, BI_AGENT_BROADCAST); w_i32_eq(b); w_i32_and(b);
                w_if(b, WT_VOID);
                    w_local_get(b, 5); w_i64_const(b, JS_UNDEF); w_i64_store(b, 16);
                    w_global_get(b, rt.g_sab_proto); w_call(b, rt.fn_new_obj); w_local_tee(b, 18); w_i32_wrap_i64(b); w_local_tee(b, 10);
                    w_i32_const(b, OK_ABUF); w_i32_store(b, 0);
                    for i in 4 {
                        w_local_get(b, 10); w_local_get(b, 9); w_i32_load(b, 20 + i*4); w_i32_store(b, 20 + i*4);
                    }
                    w_local_get(b, 11); w_local_get(b, 18); w_i64_store(b, 0);
                    w_local_get(b, 11); w_local_get(b, 16); w_i64_store(b, 8);
                    w_local_get(b, 11); w_i32_const(b, 16); w_i32_add(b); w_global_set(b, rt.g_arg_sp);
                    w_local_get(b, 5); w_local_get(b, 17); w_i64_const(b, JS_UNDEF);
                    w_local_get(b, 11); w_i32_const(b, 2); w_i64_const(b, JS_UNDEF);
                    w_call(b, rt.fn_call); w_i64_store(b, 24);
                    w_local_get(b, 11); w_global_set(b, rt.g_arg_sp);
                w_end(b);
                w_call(b, rt.fn_promise_drain);
                w_local_get(b, 5); w_i64_load(b, 24); w_local_set(b, 19);
                w_has_tag_local(b, 19, TAG_OBJ); w_if(b, WT_VOID);
                    w_local_get(b, 19); w_i32_wrap_i64(b); w_local_tee(b, 10); w_i32_load(b, 0); w_i32_const(b, OK_PROMISE); w_i32_eq(b);
                    w_local_get(b, 10); w_i32_load(b, 24); w_i32_const(b, 2); w_i32_eq(b); w_i32_and(b);
                    w_if(b, WT_VOID); w_local_get(b, 10); w_i64_load(b, 32); w_throw(b, rt.tag_js_exn); w_end(b);
                w_end(b);
            w_end(b);
            w_local_get(b, 5); w_i32_load(b, 0); w_local_set(b, 5); w_br(b, 0);
        w_end(b); w_end(b);
    agent_restore(b, rt);
}

fn agent_pump(b: u8[>..]&, rt: const RtPlan&) {
    if rt.g_agent < 0 { return; }
    w_global_get(b, rt.g_agent); w_i32_eqz(b); w_global_get(b, rt.g_agents); w_i32_eqz(b); w_i32_eqz(b); w_i32_and(b);
    w_if(b, WT_VOID);
        w_i32_const(b, BI_AGENT_PUMP); w_i64_const(b, JS_UNDEF); w_global_get(b, rt.g_arg_sp);
        w_i32_const(b, 0); w_i64_const(b, JS_UNDEF); w_call(b, rt.fn_call_builtin); w_drop(b);
    w_end(b);
}

fn emit_agents(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&) {
    w_global_get(b, rt.g_agent);
    w_if(b, WT_VOID);
        w_bi_case(b, BI_AGENT_RECEIVE);
            w_bi_arg(b, 0); w_local_set(b, 15);
            w_has_tag_local(b, 15, TAG_FN); w_i32_eqz(b);
            w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Expected broadcast callback"); w_end(b);
            w_global_get(b, rt.g_agent); w_local_get(b, 15); w_i64_store(b, 16);
            w_i64_const(b, JS_UNDEF); w_return(b);
        w_end(b);
        w_bi_case(b, BI_AGENT_LEAVE);
            w_global_get(b, rt.g_agent); w_i32_const(b, 1); w_i32_store(b, 12);
            w_i64_const(b, JS_UNDEF); w_return(b);
        w_end(b);
        w_bi_case(b, BI_AGENT_SEND);
            w_bi_arg(b, 0); w_call(b, rt.fn_to_str); w_local_set(b, 15);
            w_i32_const(b, 16); w_call(b, rt.fn_alloc); w_local_tee(b, 5); w_local_get(b, 15); w_i64_store(b, 8);
            agent_append(b, rt.g_reports, rt.g_report_tail, 5);
            w_i64_const(b, JS_UNDEF); w_return(b);
        w_end(b);
    w_else(b);
        w_bi_case(b, BI_AGENT_LINKED); agent_start(b, wm, rt, m); w_end(b);
        w_local_get(b, 0); w_i32_const(b, BI_AGENT_BROADCAST); w_i32_eq(b);
        w_local_get(b, 0); w_i32_const(b, BI_AGENT_REPORT); w_i32_eq(b); w_i32_or(b);
        w_local_get(b, 0); w_i32_const(b, BI_AGENT_PUMP); w_i32_eq(b); w_i32_or(b);
        w_if(b, WT_VOID);
            agent_run(b, wm, rt, m);
            w_bi_case(b, BI_AGENT_REPORT);
                w_global_get(b, rt.g_reports); w_local_tee(b, 5); w_i32_eqz(b);
                w_if(b, WT_VOID); w_i64_const(b, JS_NULL); w_return(b); w_end(b);
                w_local_get(b, 5); w_i32_load(b, 0); w_global_set(b, rt.g_reports);
                w_global_get(b, rt.g_reports); w_i32_eqz(b);
                w_if(b, WT_VOID); w_i32_const(b, 0); w_global_set(b, rt.g_report_tail); w_end(b);
                w_local_get(b, 5); w_i64_load(b, 8); w_return(b);
            w_end(b);
            w_i64_const(b, JS_UNDEF); w_return(b);
        w_end(b);
    w_end(b);
}
