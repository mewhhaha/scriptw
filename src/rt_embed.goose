// Host entry points use the same object layout, call path and job queue
// as commands. The native wtime-aot library ABI accepts one scalar per call.
import model;
import rt_foreign;
import ir;
import wasm_enc;
import rt_layout;
import rt_core;
import rt_agents;
import rt_module;

fn drain_jobs(b: u8[>..]&, rt: const RtPlan&) {
    // Timer delivery belongs to the host checkpoint, never a nested
    // await. An indefinite async wait alone does not keep a command alive.
    w_loop(b, WT_VOID);
        agent_pump(b, rt);
        w_call(b, rt.fn_promise_drain);
        if rt.host_async {
            // Complete one owned operation, then drain its reactions
            // before delivering another. Nested awaits never block here.
            w_global_get(b, rt.g_host_head); w_if(b, WT_VOID);
                w_global_get(b, rt.g_host_head); w_i32_load(b, 4); w_i64_const(b, JS_UNDEF);
                w_global_get(b, rt.g_arg_sp); w_i32_const(b, 0); w_i64_const(b, JS_UNDEF);
                w_call(b, rt.fn_call_builtin); w_drop(b); w_br(b, 1);
            w_end(b);
        }
        w_global_get(b, rt.g_wait_head);
        w_if(b, WT_VOID);
            w_i32_const(b, BI_ATOMIC_TICK); w_i64_const(b, JS_UNDEF);
            w_global_get(b, rt.g_arg_sp); w_i32_const(b, 0); w_i64_const(b, JS_UNDEF);
            w_call(b, rt.fn_call_builtin); w_i64_const(b, JS_TRUE); w_i64_eq(b); w_br_if(b, 1);
        w_end(b);
    w_end(b);
}

fn embed_imports(wm: WasmModule&, rt: RtPlan&, m: const Model&, write_type: i64, exit_type: i64, clock_type: i64) {
    let output = wm_add_import_func(wm, "scriptw", "stdout", rt.ty_i64_i64);
    let error = wm_add_import_func(wm, "scriptw", "stderr", rt.ty_i64_i64);
    let clock = wm_add_import_func(wm, "scriptw", "clock", rt.ty_i64_i64);
    foreign_imports(wm, rt, m);
    rt.imp_fd_write = wm_reserve_func(wm, write_type);
    rt.imp_proc_exit = wm_reserve_func(wm, exit_type);
    rt.imp_clock_time_get = wm_reserve_func(wm, clock_type);
    // The internal write helper supplies one iovec. Its two little-endian
    // words already have the ABI layout of a packed (pointer,length) pair.
    var b: u8[>..] = [];
    w_local_get(b, 3);
    w_local_get(b, 0); w_i32_const(b, 1); w_i32_eq(b);
    w_if(b, WT_I64); w_local_get(b, 1); w_i64_load(b, 0); w_call(b, output);
    w_else(b); w_local_get(b, 1); w_i64_load(b, 0); w_call(b, error); w_end(b);
    w_i32_wrap_i64(b); w_i32_store(b, 0); w_i32_const(b, 0);
    wm_set_func_body(wm, rt.imp_fd_write, 0, 0, 0, b[..]);
    // An unsuccessful entry must discard the instance, never exit the host.
    b.clear(); w_unreachable(b);
    wm_set_func_body(wm, rt.imp_proc_exit, 0, 0, 0, b[..]);
    b.clear();
    w_local_get(b, 2); w_local_get(b, 0); w_i64_extend_i32_u(b); w_call(b, clock);
    w_i64_store(b, 0); w_i32_const(b, 0);
    wm_set_func_body(wm, rt.imp_clock_time_get, 0, 0, 0, b[..]);
}

fn embed_require_fresh(b: u8[>..]&, rt: const RtPlan&) {
    w_global_get(b, rt.g_heap_ptr);
    w_if(b, WT_VOID); w_unreachable(b); w_end(b);
}

fn embed_require_idle(b: u8[>..]&, rt: const RtPlan&, input: i64) {
    w_global_get(b, rt.g_heap_ptr); w_i32_eqz(b);
    w_global_get(b, input); w_i32_or(b);
    w_if(b, WT_VOID); w_unreachable(b); w_end(b);
}

fn embed_export(wm: WasmModule&, name: const u8[:], signature: i64, words: i64, values: i64, b: const u8[:]) {
    let id = wm_reserve_func(wm, signature);
    wm_set_func_body(wm, id, words, values, 0, b);
    wm_add_export(wm, name, DESC_FUNC, id);
}

// Save the mutable globals alongside memory, after all JS functions have
// allocated their caches. The function table is immutable. A fresh or idle
// instance already has the correct code and restores without running JS.
fn embed_snapshot(wm: WasmModule&, rt: RtPlan&, input: i64, result: i64, size_type: i64) {
    let base = rt_align8(rt.data_end);
    rt.data_end = base + wm.globals.len * 8;
    var save: u8[>..] = [];
    var load: u8[>..] = [];
    embed_require_idle(save, rt, input);
    w_global_get(save, rt.g_wait_head);
    w_if(save, WT_VOID); w_i64_const(save, 0); w_return(save); w_end(save);
    w_i64_const(save, JS_UNDEF); w_global_set(save, result);
    // A worker can restore the same image between calls. It cannot
    // replace a live invocation, reserved input or cleanup callback.
    w_global_get(load, input); w_global_get(load, rt.g_trace_depth); w_i32_or(load);
    w_global_get(load, rt.g_gc_running); w_i32_or(load);
    w_if(load, WT_VOID); w_unreachable(load); w_end(load);
    for i in wm.globals.len {
        let g = wm.globals[i];
        if !g.mutable { continue; }
        w_i32_const(save, base); w_global_get(save, i);
        w_i32_const(load, base);
        if g.valtype == WT_I32 {
            w_i32_store(save, i * 8); w_i32_load(load, i * 8);
        } else {
            w_i64_store(save, i * 8); w_i64_load(load, i * 8);
        }
        w_global_set(load, i);
    }
    w_global_get(save, rt.g_heap_ptr); w_i64_extend_i32_u(save);
    embed_export(wm, "scriptw_save", size_type, 0, 0, save[..]);
    embed_export(wm, "scriptw_restore", rt.ty_void_void, 0, 0, load[..]);
}

// Name bytes are followed by zero or one string argument. Keep the return
// value in a traced global across job checkpoints, including forced GC.
fn embed_invoke(wm: WasmModule&, rt: RtPlan&, m: Model&, ir: const IrModule&, input: i64, length: i64, result: i64) {
    var b: u8[>..] = [];
    // 0=name length (high bit means no argument), 1=sp, 2=name length,
    // 3=status, 4=promise pointer, 5=value, 6=callee
    w_local_get(b, 0); w_i32_const(b, 0x7fffffff); w_i32_and(b); w_local_tee(b, 2);
    w_global_get(b, length); w_i32_gt_u(b);
    w_global_get(b, input); w_i32_eqz(b); w_i32_or(b);
    w_if(b, WT_VOID); w_unreachable(b); w_end(b);
    w_global_get(b, rt.g_arg_sp); w_local_set(b, 1);
    w_block(b, WT_VOID);
    w_block(b, WT_I64);
    w_try_table_catch(b, WT_VOID, rt.tag_js_exn, 0);
        if ir.is_module {
            w_module_ptr(b, rt, ir.entry_unit * MODULE_SIZE); w_i64_load(b, 0);
        } else {
            w_global_get(b, rt.g_global_obj); w_i64_extend_i32_u(b); w_i64_const(b, TAG_OBJ); w_i64_or(b);
        }
        w_global_get(b, input); w_local_get(b, 2); w_call(b, rt.fn_str_alloc);
        w_call(b, rt.fn_prop_get); w_local_set(b, 6);
        w_local_get(b, 0); w_i32_const(b, 0); w_i32_ge_s(b);
        w_if(b, WT_VOID);
            w_local_get(b, 1);
            w_global_get(b, input); w_local_get(b, 2); w_i32_add(b);
            w_global_get(b, length); w_local_get(b, 2); w_i32_sub(b);
            w_call(b, rt.fn_str_alloc); w_i64_store(b, 0);
            w_local_get(b, 1); w_i32_const(b, 8); w_i32_add(b); w_global_set(b, rt.g_arg_sp);
        w_end(b);
        w_local_get(b, 6); w_i64_const(b, JS_UNDEF); w_local_get(b, 1);
        w_local_get(b, 0); w_i32_const(b, 0); w_i32_ge_s(b);
        w_i64_const(b, JS_UNDEF); w_call(b, rt.fn_call); w_global_set(b, result);
        w_local_get(b, 1); w_global_set(b, rt.g_arg_sp);
        drain_jobs(b, rt);
        w_global_get(b, result); w_local_set(b, 5);
        w_is_objlike_local(b, 5);
        w_if(b, WT_VOID);
            w_local_get(b, 5); w_i32_wrap_i64(b); w_local_tee(b, 4); w_i32_load(b, 0);
            w_i32_const(b, OK_PROMISE); w_i32_eq(b);
            w_if(b, WT_VOID);
                w_local_get(b, 4); w_i32_load(b, 24); w_i32_eqz(b);
                w_if(b, WT_VOID);
                    w_i32_const(b, 2); w_local_set(b, 3);
                    w_push_static_str(b, wm, rt, m, "Promise is still pending"); w_local_set(b, 5);
                w_else(b);
                    w_local_get(b, 5); w_call(b, rt.fn_await); w_local_set(b, 5);
                w_end(b);
            w_end(b);
        w_end(b);
        w_local_get(b, 5); w_call(b, rt.fn_to_str); w_global_set(b, result);
    w_end(b);
    w_br(b, 1);
    w_end(b);
    w_local_set(b, 5);
    w_i32_const(b, 1); w_local_set(b, 3);
    w_local_get(b, 1); w_global_set(b, rt.g_arg_sp);
    w_i32_const(b, 0); w_global_set(b, rt.g_trace_depth);
    // User conversion of a thrown value can itself throw.
    w_block(b, WT_VOID);
    w_block(b, WT_I64);
    w_try_table_catch(b, WT_VOID, rt.tag_js_exn, 0);
        w_local_get(b, 5); w_call(b, rt.fn_to_str); w_global_set(b, result);
    w_end(b);
    w_br(b, 1);
    w_end(b);
    w_drop(b); w_push_static_str(b, wm, rt, m, "Unprintable exception"); w_global_set(b, result);
    w_end(b);
    w_end(b);
    w_local_get(b, 1); w_global_set(b, rt.g_arg_sp);
    w_i32_const(b, 0); w_global_set(b, rt.g_trace_depth);
    w_i32_const(b, 0); w_global_set(b, input);
    w_i32_const(b, 0); w_global_set(b, length);
    drain_jobs(b, rt);
    w_local_get(b, 3);
    embed_export(wm, "scriptw_call", rt.ty_i32_i32, 4, 2, b[..]);
}

// The host offers idle time only after copying the response. Leave timers,
// outstanding waits and explicit requests to their normal checkpoints.
fn embed_maintenance(wm: WasmModule&, rt: const RtPlan&, input: i64, result: i64, collect: i64) {
    var b: u8[>..] = [];
    embed_require_idle(b, rt, input);
    w_global_get(b, result); w_i64_const(b, JS_UNDEF); w_i64_eq(b);
    w_global_get(b, rt.g_wait_head); w_i32_or(b);
    w_global_get(b, rt.g_gc_running); w_i32_or(b);
    w_global_get(b, rt.g_trace_depth); w_i32_or(b);
    if rt.host_async { w_global_get(b, rt.g_host_head); w_i32_or(b); }
    w_if(b, WT_VOID); w_i32_const(b, 0); w_return(b); w_end(b);

    // Idle hosts reclaim a large request's garbage a quarter early.
    w_gc_charge(b, rt); w_local_tee(b, 0);
    w_gc_job_limit(b, rt); w_gc_job_limit(b, rt); w_i32_const(b, 2); w_i32_shr_u(b); w_i32_sub(b); w_i32_lt_u(b);
    w_if(b, WT_VOID); w_i32_const(b, 0); w_return(b); w_end(b);
    // At the normal limit any call qualifies. Below it, require a large
    // increase since reserve. Subtract from the checked charge so a reset
    // (-1 as unsigned) can never look like a large allocation.
    w_local_get(b, 0); w_gc_job_limit(b, rt); w_i32_ge_u(b);
    w_global_get(b, rt.g_gc_call_start);
    w_local_get(b, 0); w_gc_job_limit(b, rt); w_i32_const(b, 2); w_i32_shr_u(b); w_i32_sub(b); w_i32_le_u(b); w_i32_or(b);
    w_if(b, WT_I32); w_call(b, collect); w_i32_const(b, 1);
    w_else(b); w_i32_const(b, 0); w_end(b);
    var empty: u8[0] = [];
    var status: u8[1] = [WT_I32];
    let signature = wm_add_type(wm, empty[..], status[..]);
    embed_export(wm, "scriptw_maintain", signature, 1, 0, b[..]);
}

fn emit_embedded(wm: WasmModule&, rt: RtPlan&, m: Model&, ir: const IrModule&, size_type: i64) {
    let input = wm_add_global_i32(wm, true, 0);
    let length = wm_add_global_i32(wm, true, 0);
    let result = wm_add_global_i64(wm, true, JS_UNDEF);
    var b: u8[>..] = [];
    embed_require_idle(b, rt, input);
    w_i64_const(b, JS_UNDEF); w_global_set(b, result);
    w_i32_const(b, 1); w_global_set(b, rt.g_gc_requested);
    w_call(b, rt.fn_gc_collect); drain_jobs(b, rt);
    let collect = wm_reserve_func(wm, rt.ty_void_void);
    wm_set_func_body(wm, collect, 0, 0, 0, b[..]);
    wm_add_export(wm, "scriptw_collect", DESC_FUNC, collect);
    embed_maintenance(wm, rt, input, result, collect);

    b.clear();
    w_global_get(b, rt.g_gc_count);
    embed_export(wm, "scriptw_gc_count", size_type, 0, 0, b[..]);

    b.clear();
    embed_require_idle(b, rt, input);
    w_local_get(b, 0); w_i32_const(b, 0x3fffffff); w_i32_gt_u(b);
    w_if(b, WT_VOID); w_unreachable(b); w_end(b);
    w_i64_const(b, JS_UNDEF); w_global_set(b, result);
    // A long-lived host can submit many synchronous jobs without ever
    // creating a Promise. Check the allocation budget between requests.
    w_gc_due(b, rt); w_global_get(b, rt.g_gc_requested); w_i32_or(b);
    w_if(b, WT_VOID); w_call(b, rt.fn_gc_collect); drain_jobs(b, rt); w_end(b);
    w_gc_charge(b, rt); w_global_set(b, rt.g_gc_call_start);
    w_local_get(b, 0); w_global_set(b, length);
    w_local_get(b, 0); w_i32_const(b, 1); w_i32_add(b); w_call(b, rt.fn_alloc);
    w_global_set(b, input); w_global_get(b, input);
    embed_export(wm, "scriptw_reserve", rt.ty_i32_i32, 0, 0, b[..]);

    embed_invoke(wm, rt, m, ir, input, length, result);
    b.clear();
    w_global_get(b, result); w_i64_const(b, JS_UNDEF); w_i64_eq(b);
    w_if(b, WT_VOID); w_unreachable(b); w_end(b);
    w_global_get(b, result); w_i32_wrap_i64(b); w_i32_load(b, 0); w_i64_extend_i32_u(b);
    w_i64_const(b, 32); w_i64_shl(b);
    w_global_get(b, result); w_i32_wrap_i64(b); w_i32_const(b, 8); w_i32_add(b);
    w_i64_extend_i32_u(b); w_i64_or(b);
    embed_export(wm, "scriptw_result", size_type, 0, 0, b[..]);
    embed_snapshot(wm, rt, input, result, size_type);
}
