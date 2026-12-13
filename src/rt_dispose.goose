// DisposableStack and AsyncDisposableStack use the ordinary object header.
// +24 disposed flag, +28 LIFO list, +32 pending error, +40 result promise.
// Each entry holds next, invocation mode, value and cached method.
import std;
import model;
import wasm_enc;
import rt_layout;
import rt_core;
import rt_obj;
import rt_collection;
import rt_bigint;
import rt_pattern;
import rt_promise;
import rt_extra;
import rt_error;

const DISPOSE_RECEIVER: i64 = 0;
const DISPOSE_ADOPT: i64 = 1;
const DISPOSE_DEFER: i64 = 2;
const DISPOSE_FALLBACK: i64 = 3;
const DISPOSE_EMPTY: i64 = 4;
const DISPOSE_SYNC: i64 = 8;

fn stack_new(b: u8[>..]&, rt: const RtPlan&, kind: i64) {
    w_call(b, rt.fn_new_obj); w_local_tee(b, 19); w_i32_wrap_i64(b); w_local_set(b, 10);
    rx_init(b, 10, 0, kind);
    w_local_get(b, 10); w_i64_const(b, JS_HOLE); w_i64_store(b, 32);
}

fn stack_register(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&, async_stack: bool) {
    w_bi_arg(b, 0); w_local_set(b, 15);
    w_bi_case(b, BI_STACK_USE);
        w_local_get(b, 15); w_i64_const(b, JS_NULL); w_i64_eq(b);
        w_local_get(b, 15); w_i64_const(b, JS_UNDEF); w_i64_eq(b); w_i32_or(b);
        w_if(b, WT_VOID);
        if async_stack {
            rx_const(b, 5, DISPOSE_EMPTY); w_i64_const(b, JS_UNDEF); w_local_set(b, 16);
        } else { w_local_get(b, 15); w_return(b); }
        w_else(b);
        w_is_objlike_local(b, 15); w_i32_eqz(b);
        w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Expected disposable object"); w_end(b);
        rx_const(b, 5, DISPOSE_RECEIVER);
        if async_stack {
            w_local_get(b, 15); w_i64_const(b, TAG_SYM | SYM_ASYNC_DISPOSE); w_call(b, rt.fn_prop_get); w_local_set(b, 16);
            w_has_method(b, wm, rt, m, 16); w_i32_eqz(b);
            w_if(b, WT_VOID); rx_const(b, 5, DISPOSE_FALLBACK);
        }
        w_local_get(b, 15); w_i64_const(b, TAG_SYM | SYM_DISPOSE); w_call(b, rt.fn_prop_get); w_local_set(b, 16);
        if async_stack { w_end(b); }
        w_end(b);
    w_else(b);
        w_bi_case(b, BI_STACK_ADOPT); rx_const(b, 5, DISPOSE_ADOPT); w_bi_arg(b, 1); w_local_set(b, 16);
        w_else(b);
            rx_const(b, 5, DISPOSE_DEFER); w_local_get(b, 15); w_local_set(b, 16); w_i64_const(b, JS_UNDEF); w_local_set(b, 15);
        w_end(b);
    w_end(b);
    w_has_tag_local(b, 16, TAG_FN); w_i32_eqz(b); rx_eq(b, 5, DISPOSE_EMPTY); w_i32_eqz(b); w_i32_and(b);
    w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Expected callable disposer"); w_end(b);
    if async_stack { rx_init(b, 9, 0, OK_ASYNC_STACK); }
    else { rx_step(b, 5, DISPOSE_SYNC); }
    w_i32_const(b, 24); w_call(b, rt.fn_alloc); w_local_tee(b, 8);
    w_local_get(b, 9); w_i32_load(b, 28); w_i32_store(b, 0);
    rx_store(b, 8, 4, 5);
    w_local_get(b, 8); w_local_get(b, 15); w_i64_store(b, 8);
    w_local_get(b, 8); w_local_get(b, 16); w_i64_store(b, 16);
    rx_store(b, 9, 28, 8);
    w_local_get(b, 15); w_return(b);
}

// A newly thrown error takes precedence over the pending completion.
// JS_HOLE is internal, so throwing undefined is distinguishable from success.
fn stack_failure(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&) {
    w_local_get(b, 9); w_i64_load(b, 32); w_local_tee(b, 17); w_i64_const(b, JS_HOLE); w_i64_ne(b);
    w_if(b, WT_VOID);
        w_global_get(b, rt.g_suppressed_proto); stack_new_error(b, rt);
        error_field(b, wm, rt, m, "error", 15); error_field(b, wm, rt, m, "suppressed", 17);
        w_local_get(b, 19); w_local_set(b, 15);
    w_end(b);
    w_local_get(b, 9); w_local_get(b, 15); w_i64_store(b, 32);
}

fn stack_new_error(b: u8[>..]&, rt: const RtPlan&) {
    w_call(b, rt.fn_new_obj); w_local_tee(b, 19); w_i32_wrap_i64(b); w_local_set(b, 10);
    w_error_data(b, rt, 10);
}

fn stack_invoke(b: u8[>..]&, rt: const RtPlan&) {
    w_local_get(b, 8); w_i32_load(b, 4); w_local_tee(b, 6);
    w_i32_const(b, 7); w_i32_and(b); w_local_set(b, 5);
    w_local_get(b, 8); w_i64_load(b, 8); w_local_set(b, 15);
    w_local_get(b, 8); w_i64_load(b, 16);
    rx_eq(b, 5, DISPOSE_ADOPT);
    w_if(b, WT_I64);
        w_local_get(b, 11); w_local_get(b, 15); w_i64_store(b, 0); promise_args(b, rt, 1);
        w_i64_const(b, JS_UNDEF);
    w_else(b); w_local_get(b, 15); w_end(b);
    w_local_get(b, 11); rx_eq(b, 5, DISPOSE_ADOPT); w_i64_const(b, JS_UNDEF); w_call(b, rt.fn_call);
    w_local_get(b, 11); w_global_set(b, rt.g_arg_sp);
}

// Await a value, then continue with the same linked list and completion.
// State 3 means a nullish resource still needs a turn. State 5 records
// that an earlier async operation already supplied one.
fn stack_await(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&) {
    rx_init(b, 9, 24, 5);
    promise_callback(b, wm, rt, m, BI_DISPOSE_RESUME, 9);
    promise_callback(b, wm, rt, m, BI_DISPOSE_REJECT, 9);
    w_i32_const(b, 0); w_call(b, rt.fn_promise_then); w_drop(b);
    w_local_get(b, 20); w_return(b);
}

fn stack_drain(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&, async_stack: bool) {
    w_block(b, WT_VOID); w_loop(b, WT_VOID);
        w_local_get(b, 9); w_i32_load(b, 28); w_local_tee(b, 8); w_i32_eqz(b); w_br_if(b, 1);
        if async_stack {
            rx_load(b, 8, 4, 6);
            rx_eq(b, 6, DISPOSE_EMPTY);
            w_if(b, WT_VOID);
                w_local_get(b, 9); w_local_get(b, 8); w_i32_load(b, 0); w_i32_store(b, 28);
                rx_peek(b, 9, 24, 1); w_if(b, WT_VOID); rx_init(b, 9, 24, 3); w_end(b);
                w_br(b, 1);
            w_end(b);
            rx_peek(b, 9, 24, 3); rx_eq(b, 6, DISPOSE_SYNC); w_i32_and(b);
            w_if(b, WT_VOID);
                w_i64_const(b, JS_UNDEF); w_call(b, rt.fn_promise_resolve_val); stack_await(b, wm, rt, m);
            w_end(b);
        }
        w_local_get(b, 9); w_local_get(b, 8); w_i32_load(b, 0); w_i32_store(b, 28);
        w_block(b, WT_I64); w_try_table_catch(b, WT_VOID, rt.tag_js_exn, 0);
            stack_invoke(b, rt);
            if async_stack {
                w_local_set(b, 16);
                rx_eq(b, 6, DISPOSE_SYNC); w_br_if(b, 2);
                rx_eq(b, 5, DISPOSE_FALLBACK);
                w_if(b, WT_I64); w_i64_const(b, JS_UNDEF); w_else(b); w_local_get(b, 16); w_end(b);
                w_call(b, rt.fn_promise_resolve_val); stack_await(b, wm, rt, m);
            } else { w_drop(b); w_br(b, 2); }
        w_end(b); w_unreachable(b); w_end(b);
        w_local_set(b, 15); w_local_get(b, 11); w_global_set(b, rt.g_arg_sp);
        if async_stack {
            rx_eq(b, 5, DISPOSE_FALLBACK);
            w_if(b, WT_VOID); w_local_get(b, 15); w_call(b, rt.fn_promise_reject_val); stack_await(b, wm, rt, m); w_end(b);
        }
        stack_failure(b, wm, rt, m); w_br(b, 0);
    w_end(b); w_end(b);
    if async_stack {
        rx_peek(b, 9, 24, 3); w_if(b, WT_VOID);
            w_i64_const(b, JS_UNDEF); w_call(b, rt.fn_promise_resolve_val); stack_await(b, wm, rt, m);
        w_end(b);
    }
    w_local_get(b, 9); w_i64_load(b, 32); w_local_tee(b, 15); w_i64_const(b, JS_HOLE); w_i64_ne(b);
    w_if(b, WT_VOID);
        if async_stack {
            w_local_get(b, 9); w_i64_load(b, 40); w_i32_wrap_i64(b); w_local_set(b, 8);
            rx_init(b, 8, 24, 2); w_local_get(b, 8); w_local_get(b, 15); w_i64_store(b, 32);
            w_schedule_reactions(b, rt, 8, 10, 7, 5);
        } else { w_local_get(b, 15); w_throw(b, rt.tag_js_exn); }
    if async_stack {
        w_else(b);
        w_local_get(b, 9); w_i64_load(b, 40); w_i64_const(b, JS_UNDEF); w_call(b, rt.fn_promise_fulfill); w_drop(b);
    }
    w_end(b);
    if async_stack { w_local_get(b, 20); } else { w_i64_const(b, JS_UNDEF); }
    w_return(b);
}

fn stack_methods(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&, async_stack: bool) {
    let kind = if async_stack { OK_ASYNC_STACK } else { OK_STACK };
    let proto = if async_stack { rt.g_async_stack_proto } else { rt.g_stack_proto };
    w_bi_case(b, BI_STACK_CTOR);
        w_local_get(b, 4); w_i64_const(b, JS_UNDEF); w_i64_eq(b);
        w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Stack constructor requires new"); w_end(b);
        w_local_get(b, 4); w_push_static_str_atom(b, wm, rt, m, ATOM_PROTOTYPE); w_call(b, rt.fn_prop_get); w_local_set(b, 15);
        w_is_objlike_local(b, 15);
        w_if(b, WT_I32); w_local_get(b, 15); w_i32_wrap_i64(b);
        w_else(b);
        if rt.g_realm >= 0 {
            w_local_get(b, 4); w_i32_wrap_i64(b); w_i32_load(b, 52); w_i32_load(b, (proto - rt.g_global_obj) * 4);
        } else { w_global_get(b, proto); }
        w_end(b);
        stack_new(b, rt, kind); w_local_get(b, 19); w_return(b);
    w_end(b);
    w_collection_brand(b, wm, rt, m, kind);
    rx_load(b, 9, 24, 5);
    w_bi_case(b, BI_STACK_DISPOSED);
        w_i64_const(b, JS_TRUE); w_i64_const(b, JS_FALSE); w_local_get(b, 5); w_select(b); w_return(b);
    w_end(b);
    w_bi_case(b, BI_STACK_DISPOSE);
        w_local_get(b, 5); w_if(b, WT_VOID);
            w_i64_const(b, JS_UNDEF); if async_stack { w_call(b, rt.fn_promise_resolve_val); } w_return(b);
        w_end(b);
        rx_init(b, 9, 24, 1);
        if async_stack {
            w_local_get(b, 9); w_call(b, rt.fn_promise_new); w_local_tee(b, 20); w_i64_store(b, 40);
        }
        stack_drain(b, wm, rt, m, async_stack);
    w_end(b);
    w_local_get(b, 5); w_if(b, WT_VOID); big_error(b, wm, rt, m, 2, "Stack is disposed"); w_end(b);
    w_bi_case(b, BI_STACK_MOVE);
        w_global_get(b, proto); stack_new(b, rt, kind);
        w_local_get(b, 10); w_local_get(b, 9); w_i32_load(b, 28); w_i32_store(b, 28);
        rx_init(b, 9, 28, 0); rx_init(b, 9, 24, 1);
        w_local_get(b, 19); w_return(b);
    w_end(b);
    stack_register(b, wm, rt, m, async_stack);
}

fn emit_stack(wm: WasmModule&, rt: RtPlan&, m: Model&) {
    var b: u8[>..] = [];
    // Builtin signature, i32 locals 5..14 and i64 locals 15..26.
    w_global_get(b, rt.g_arg_sp); w_local_set(b, 11);
    // Lexical using declarations call these intrinsics directly. User
    // replacements of the constructors and prototype methods are irrelevant.
    w_bi_case(b, BI_RESOURCE_BEGIN);
        w_i32_const(b, 0); stack_new(b, rt, OK_STACK); w_local_get(b, 19); w_return(b);
    w_end(b);
    for k in 2 {
        w_bi_case(b, BI_RESOURCE_USE + k);
            w_local_get(b, 1); w_i32_wrap_i64(b); w_local_set(b, 9); rx_const(b, 0, BI_STACK_USE);
            stack_register(b, wm, rt, m, k == 1);
        w_end(b);
    }
    w_bi_case(b, BI_RESOURCE_END);
        w_local_get(b, 1); w_i32_wrap_i64(b); w_local_set(b, 9);
        w_bi_arg(b, 0); w_f64_reinterpret_i64(b); w_f64_const(b, 2.0); w_f64_eq(b);
        w_if(b, WT_VOID); w_local_get(b, 9); w_bi_arg(b, 1); w_i64_store(b, 32); w_end(b);
        rx_init(b, 9, 24, 1);
        rx_peek(b, 9, 0, OK_ASYNC_STACK);
        w_if(b, WT_VOID);
            w_local_get(b, 9); w_call(b, rt.fn_promise_new); w_local_tee(b, 20); w_i64_store(b, 40);
            stack_drain(b, wm, rt, m, true);
        w_else(b); stack_drain(b, wm, rt, m, false); w_end(b);
    w_end(b);
    w_bi_case(b, BI_DISPOSE_IGNORE); w_i64_const(b, JS_UNDEF); w_return(b); w_end(b);
    w_is_op(b, BI_DISPOSE_RESUME); w_is_op(b, BI_DISPOSE_REJECT); w_i32_or(b);
    w_if(b, WT_VOID);
        w_local_get(b, 1); w_i32_wrap_i64(b); w_local_set(b, 9);
        w_i64_const(b, JS_UNDEF); w_local_set(b, 20);
        w_bi_case(b, BI_DISPOSE_REJECT);
            w_bi_arg(b, 0); w_local_set(b, 15); stack_failure(b, wm, rt, m);
        w_end(b);
        stack_drain(b, wm, rt, m, true);
    w_end(b);
    w_block(b, WT_I64); w_try_table_catch(b, WT_VOID, rt.tag_js_exn, 0);
        w_bi_case(b, BI_ASYNC_ITER_DISPOSE);
            w_local_get(b, 1); w_push_static_str(b, wm, rt, m, "return"); w_call(b, rt.fn_prop_get); w_local_set(b, 15);
            w_has_method(b, wm, rt, m, 15);
            w_if(b, WT_VOID);
                w_local_get(b, 15); w_call_no_args(b, rt, 1); w_call(b, rt.fn_promise_resolve_val);
                promise_callback(b, wm, rt, m, BI_DISPOSE_IGNORE, 9);
                w_i64_const(b, JS_UNDEF); w_i32_const(b, 0); w_call(b, rt.fn_promise_then); w_return(b);
            w_end(b);
            w_i64_const(b, JS_UNDEF); w_call(b, rt.fn_promise_resolve_val); w_return(b);
        w_end(b);
        w_local_get(b, 0); w_i32_const(b, BI_STACK_CTOR + STACK_ASYNC); w_i32_ge_u(b);
        w_if(b, WT_VOID);
            rx_step(b, 0, -STACK_ASYNC); rx_const(b, 14, 1); stack_methods(b, wm, rt, m, true);
        w_else(b); stack_methods(b, wm, rt, m, false); w_end(b);
    w_end(b); w_unreachable(b); w_end(b);
    w_local_set(b, 15); w_local_get(b, 11); w_global_set(b, rt.g_arg_sp);
    w_is_op(b, BI_STACK_DISPOSE); w_local_get(b, 14); w_i32_and(b); w_is_op(b, BI_ASYNC_ITER_DISPOSE); w_i32_or(b);
    w_if(b, WT_VOID); w_local_get(b, 15); w_call(b, rt.fn_promise_reject_val); w_return(b); w_end(b);
    w_local_get(b, 15); w_throw(b, rt.tag_js_exn);
    wm_set_func_body(wm, rt.fn_stack, 10, 12, 0, b[..]);
}
