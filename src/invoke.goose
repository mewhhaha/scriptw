// Entering compiled functions. A function with at most three parameters that
// reads nothing else about its call takes its environment, its receiver and
// its arguments as Wasm parameters. Every function object says how to enter
// its code, so calls of unknown functions don't go through memory either.
import std;
import model;
import wasm_enc;
import ast;
import ir;
import rt_layout;
import rt_core;
import rt_obj;

// The byte at FN_ENTRY of a function object, above its OF_ flags: zero for
// code that takes an argument vector, and everything that isn't compiled
// code of its own. Otherwise one more than the number of parameters.
const FN_ENTRY: i64 = 23;
// A class constructor, which only `new` and `super` may enter.
const ENTRY_CLASS: i64 = 8;
const ENTRY_ARITY: i64 = 7;
// wtime passes up to five numbers in registers: the environment, the receiver
// and three arguments.
const ENTRY_ARITIES: i64 = 4;

fn rt_entry(ir: const IrModule&, fid: i64, arity: i64) -> i64 {
    return arity + 1 + (if (ir.funcs[fid].flags & FN_CONSTRUCTOR) != 0 { ENTRY_CLASS } else { 0 });
}

// What the closure makers take: the table slot above the entry kind.
fn rt_closure_code(rt: const RtPlan&, fid: i64) -> i64 {
    return (rt.js_table_slots[fid] << 8) | rt.js_entries[fid];
}

// Leave the arguments from locals on the stack. Missing ones are undefined
// and nobody can see the ones too many.
fn w_entry_args(b: u8[>..]&, arity: i64, argc: i64, args: i64) {
    for i in arity { if i < argc { w_local_get(b, args + i); } else { w_i64_const(b, JS_UNDEF); } }
}

// Leave for the block `fail` levels up unless the function at `ptr` can be
// entered from here. `entry` receives its kind.
fn w_entry_guard(b: u8[>..]&, rt: const RtPlan&, ptr: i64, fail: i64) {
    // A try that hides its errors needs fn_call to reset its flag.
    if rt.g_catch_silent >= 0 { w_global_get(b, rt.g_catch_silent); w_br_if(b, fail); }
    if rt.g_realm >= 0 { w_local_get(b, ptr); w_i32_load(b, 52); w_global_get(b, rt.g_realm); w_i32_ne(b); w_br_if(b, fail); }
}

// Parameter counts, most frequent first. wtime compiles comparisons to fewer
// instructions than a br_table.
const ENTRY_ORDER: i64[4] = [1, 2, 0, 3];

// Whether the entry kind in a local stands for this number of parameters.
fn w_entry_is(b: u8[>..]&, entry: i64, arity: i64) { w_local_get(b, entry); w_i32_const(b, arity + 1); w_i32_eq(b); }

// Inside fn_call: enter the compiled function at `ptr` with its parameters
// (1 receiver, 2 vector, 3 length, 4 new target), or go on.
fn w_invoke(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&, ptr: i64, entry: i64) {
    if !rt.entries { return; }
    w_local_get(b, ptr); w_i32_load8_u(b, FN_ENTRY); w_local_tee(b, entry);
    w_if(b, WT_VOID);
        if rt.class_entries {
            w_local_get(b, entry); w_i32_const(b, ENTRY_CLASS); w_i32_ge_u(b);
            w_local_get(b, 4); w_i64_const(b, JS_UNDEF); w_i64_eq(b); w_i32_and(b);
            w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Class constructor requires new"); w_end(b);
            w_local_get(b, entry); w_i32_const(b, ENTRY_ARITY); w_i32_and(b); w_local_set(b, entry);
        }
        for arity in ENTRY_ORDER {
            w_entry_is(b, entry, arity);
            w_if(b, WT_VOID);
                if arity > 0 {
                    w_local_get(b, 3); w_i32_const(b, arity); w_i32_ge_u(b);
                    w_if(b, WT_VOID);
                        w_local_get(b, ptr); w_i32_load(b, 28); w_local_get(b, 1);
                        for i in arity { w_local_get(b, 2); w_i64_load(b, i * 8); }
                        w_local_get(b, ptr); w_i32_load(b, 24); w_return_call_indirect(b, rt.ty_entries[arity], 0);
                    w_end(b);
                }
                w_local_get(b, ptr); w_i32_load(b, 28); w_local_get(b, 1);
                for i in arity {
                    if i == arity - 1 { w_i64_const(b, JS_UNDEF); continue; }
                    w_local_get(b, 3); w_i32_const(b, i); w_i32_gt_u(b);
                    w_if(b, WT_I64); w_local_get(b, 2); w_i64_load(b, i * 8);
                    w_else(b); w_i64_const(b, JS_UNDEF); w_end(b);
                }
                w_local_get(b, ptr); w_i32_load(b, 24); w_return_call_indirect(b, rt.ty_entries[arity], 0);
            w_end(b);
        }
        w_unreachable(b);
    w_end(b);
}

// The start of a call adapter with the callee in 0, the receiver in 1 and
// the arguments after it: enter compiled code directly. The block around it
// ends before the general call. 
fn w_adapter_entry(b: u8[>..]&, rt: const RtPlan&, argc: i64, ptr: i64, entry: i64, scratch: i64) {
    if !rt.entries { return; }
    w_has_tag_local(b, 0, TAG_FN); w_i32_eqz(b); w_br_if(b, 0);
    w_local_get(b, 0); w_i32_wrap_i64(b); w_local_tee(b, ptr); w_i32_load8_u(b, FN_ENTRY); w_local_tee(b, entry);
    w_if(b, WT_VOID);
        w_entry_guard(b, rt, ptr, 1);
        w_record_call(b, rt, ptr, scratch, argc, 2);
        for pass in 2 {
            for arity in ENTRY_ORDER {
                if (arity == argc) != (pass == 0) { continue; }
                w_entry_is(b, entry, arity);
                w_if(b, WT_VOID); w_adapter_enter(b, rt, arity, argc, ptr); w_end(b);
            }
        }
        w_br(b, 1);
    w_end(b);
}

fn w_adapter_enter(b: u8[>..]&, rt: const RtPlan&, arity: i64, argc: i64, ptr: i64) {
    w_local_get(b, ptr); w_i32_load(b, 28); w_local_get(b, 1);
    w_entry_args(b, arity, argc, 2);
    w_local_get(b, ptr); w_i32_load(b, 24); w_return_call_indirect(b, rt.ty_entries[arity], 0);
}

// (pointer of the new target) -> instance with its prototype and layout, or 0
// if `new` has to look closer.
fn rt_instance(wm: WasmModule&, rt: RtPlan&, m: Model&) -> i64 {
    if rt.fn_instance >= 0 { return rt.fn_instance; }
    let params: u8[1] = [WT_I32];
    let result: u8[1] = [WT_I64];
    rt.fn_instance = wm_reserve_func(wm, wm_add_type(wm, params[..], result[..]));
    var b: u8[>..] = [];
    // 1 property; 2 prototype
    w_block(b, WT_VOID);
        // See fn_new: the prototype is the third property.
        w_local_get(b, 0); w_i32_load(b, 12); w_i32_const(b, 3); w_i32_lt_u(b); w_br_if(b, 0);
        w_local_get(b, 0); w_i32_load(b, 8); w_local_tee(b, 1); w_i64_load(b, 2 * PROP_ENTRY_SIZE);
        w_push_static_str_atom(b, wm, rt, m, ATOM_PROTOTYPE); w_i64_ne(b); w_br_if(b, 0);
        w_local_get(b, 1); w_i32_load(b, 2 * PROP_ENTRY_SIZE + PROP_FLAGS); w_i32_const(b, PDF_ACCESSOR | PDF_DELETED); w_i32_and(b); w_br_if(b, 0);
        w_local_get(b, 1); w_i64_load(b, 2 * PROP_ENTRY_SIZE + 8); w_local_set(b, 2);
        w_is_objlike_local(b, 2); w_i32_eqz(b); w_br_if(b, 0);
        w_local_get(b, 2); w_i32_wrap_i64(b);
        if rt.shape_root_count > 0 {
            w_local_get(b, 0); w_i32_load(b, 24); w_i32_const(b, SHAPE_ROOT_BYTES); w_i32_mul(b);
            w_i32_const(b, rt.shape_roots - rt.shape_root_slot * SHAPE_ROOT_BYTES); w_i32_add(b);
            w_return_call(b, rt.fn_new_shaped);
        } else { w_return_call(b, rt.fn_new_obj); }
    w_end(b);
    w_i64_const(b, 0);
    wm_set_func_body(wm, rt.fn_instance, 1, 1, 0, b[..]);
    return rt.fn_instance;
}

// Reject what a derived constructor must not return.
fn rt_constructed(wm: WasmModule&, rt: RtPlan&, m: Model&) -> i64 {
    if rt.fn_constructed >= 0 { return rt.fn_constructed; }
    rt.fn_constructed = wm_reserve_func(wm, rt.ty_i64_i64);
    var b: u8[>..] = [];
    w_local_get(b, 0); w_call(b, rt.fn_check_tdz); w_drop(b);
    w_type_error(b, wm, rt, m, "Invalid derived constructor return");
    w_local_get(b, 0);
    wm_set_func_body(wm, rt.fn_constructed, 0, 0, 0, b[..]);
    return rt.fn_constructed;
}

// (constructor, arguments...) -> object, for `new` with few arguments, or
// (constructor, new target, arguments...) -> object, for `super`.
fn emit_new_adapter(wm: WasmModule&, rt: RtPlan&, m: Model&, argc: i64, super: bool) {
    let id = if super { rt.super_adapters[argc] } else { rt.new_adapters[argc] };
    if id < 0 { return; }
    var b: u8[>..] = [];
    let args: i64 = if super { 2 } else { 1 };
    let target: i64 = args - 1;
    let ptr = args + argc;
    let entry = ptr + 1;
    let scratch = ptr + 2;
    let object = ptr + 3;
    let result = ptr + 4;
    if rt.entries {
        w_block(b, WT_VOID);
            w_has_tag_local(b, 0, TAG_FN); w_i32_eqz(b); w_br_if(b, 0);
            w_local_get(b, 0); w_i32_wrap_i64(b); w_local_set(b, ptr);
            // Classes that don't say how they are made are made by their parent.
            w_loop(b, WT_VOID);
                w_local_get(b, ptr); w_i32_load(b, 20); w_local_tee(b, scratch); w_i32_const(b, OF_PASS); w_i32_and(b);
                w_if(b, WT_VOID);
                    w_local_get(b, ptr); w_i32_load(b, 4); w_local_tee(b, ptr); w_br_if(b, 1); w_br(b, 2);
                w_end(b);
            w_end(b);
            w_local_get(b, scratch); w_i32_const(b, 24); w_i32_shr_u(b); w_local_tee(b, entry); w_i32_eqz(b); w_br_if(b, 0);
            w_entry_guard(b, rt, ptr, 0);
            w_local_get(b, scratch); w_i32_const(b, OF_NO_CTOR); w_i32_and(b); w_br_if(b, 0);
            w_local_get(b, entry); w_i32_const(b, ENTRY_ARITY); w_i32_and(b); w_local_set(b, entry);
            if rt.derived_entries {
                // A derived class makes its object in super.
                w_local_get(b, scratch); w_i32_const(b, OF_DERIVED); w_i32_and(b);
                w_if(b, WT_VOID);
                    w_record_call(b, rt, ptr, scratch, argc, args);
                    w_new_enter(b, rt, argc, ptr, entry, target, args); w_local_set(b, result);
                    w_is_objlike_local(b, result);
                    w_if(b, WT_VOID); w_local_get(b, result); w_return(b); w_end(b);
                    w_local_get(b, result); w_return_call(b, rt_constructed(wm, rt, m));
                w_end(b);
            }
            if super {
                w_has_tag_local(b, target, TAG_FN); w_i32_eqz(b); w_br_if(b, 0);
                w_local_get(b, target); w_i32_wrap_i64(b); w_local_tee(b, scratch); w_i32_load(b, 0); w_i32_const(b, OK_FN); w_i32_ne(b); w_br_if(b, 0);
                w_local_get(b, scratch); w_i32_load(b, 36); w_br_if(b, 0);
                if rt.shape_root_count > 0 {
                    w_local_get(b, scratch); w_i32_load(b, 24); w_i32_const(b, rt.shape_root_slot); w_i32_sub(b); w_i32_const(b, rt.shape_root_count); w_i32_ge_u(b); w_br_if(b, 0);
                }
                w_local_get(b, scratch);
            } else { w_local_get(b, 0); w_i32_wrap_i64(b); }
            w_call(b, rt_instance(wm, rt, m)); w_local_tee(b, object); w_i64_eqz(b); w_br_if(b, 0);
            w_record_call(b, rt, ptr, scratch, argc, args);
            w_new_enter(b, rt, argc, ptr, entry, object, args);
            w_local_tee(b, result); w_i64_const(b, JS_UNDEF); w_i64_eq(b);
            w_if(b, WT_VOID); w_local_get(b, object); w_return(b); w_end(b);
            w_local_get(b, result); w_local_get(b, object); w_is_objlike_local(b, result); w_select(b); w_return(b);
        w_end(b);
    }
    w_arg_window(b, rt, argc); w_local_set(b, scratch);
    for i in argc { w_local_get(b, scratch); w_local_get(b, args + i); w_i64_store(b, i * 8); }
    if argc > 0 { w_local_get(b, scratch); w_i32_const(b, argc * 8); w_i32_add(b); w_global_set(b, rt.g_arg_sp); }
    w_local_get(b, 0); w_i64_const(b, JS_UNDEF); w_local_get(b, scratch); w_i32_const(b, argc); w_local_get(b, target);
    w_call(b, rt.fn_new);
    if argc > 0 { w_local_get(b, scratch); w_global_set(b, rt.g_arg_sp); }
    wm_set_func_body(wm, id, 3, 2, 0, b[..]);
}

// Enter the constructor at `ptr` with the value in `receiver`.
fn w_new_enter(b: u8[>..]&, rt: const RtPlan&, argc: i64, ptr: i64, entry: i64, receiver: i64, args: i64) {
    w_block(b, WT_I64);
        for pass in 2 {
            for arity in ENTRY_ORDER {
                if (arity == argc) != (pass == 0) { continue; }
                w_entry_is(b, entry, arity);
                w_if(b, WT_VOID);
                    w_local_get(b, ptr); w_i32_load(b, 28); w_local_get(b, receiver);
                    w_entry_args(b, arity, argc, args);
                    w_local_get(b, ptr); w_i32_load(b, 24); w_call_indirect(b, rt.ty_entries[arity], 0);
                    w_br(b, 1);
                w_end(b);
            }
        }
        w_unreachable(b);
    w_end(b);
}

// fn_call for a call in tail position, which also leaves the trace frame of the
// caller. Compiled code takes over the caller's place. A builtin needs a place
// of its own on the stack and may call back, so the frame counts until it
// returns: otherwise `f = () => [1].map(f)` would never reach the limit.
fn rt_tail_call(wm: WasmModule&, rt: RtPlan&) -> i64 {
    if rt.fn_tail_call < 0 { rt.fn_tail_call = wm_reserve_func(wm, rt.ty_call); }
    return rt.fn_tail_call;
}

fn emit_tail_call(wm: WasmModule&, rt: RtPlan&, m: Model&) {
    if rt.fn_tail_call < 0 { return; }
    var b: u8[>..] = [];
    // 5 function; 6 and 7 scratch; 8 result
    w_block(b, WT_VOID);
        w_plain_callee(b, rt, 0, 5);
        w_local_get(b, 5); w_i32_load(b, 36); w_i32_eqz(b);
        w_if(b, WT_VOID);
            w_trace_leave(b, rt);
            if rt.g_catch_silent >= 0 {
                w_global_get(b, rt.g_catch_silent);
                w_if(b, WT_VOID); for i in 5 { w_local_get(b, i); } w_return_call(b, rt.fn_call); w_end(b);
            }
            w_enter_plain(b, wm, rt, m);
        w_end(b);
        w_local_get(b, 5); w_i32_load(b, 36); w_local_tee(b, 6); w_i32_const(b, BI_FN_CALL); w_i32_sub(b); w_i32_const(b, BI_FN_APPLY - BI_FN_CALL); w_i32_le_u(b);
        w_if(b, WT_VOID);
            w_local_get(b, 6); w_i32_const(b, BI_FN_CALL); w_i32_eq(b);
            w_if(b, WT_VOID);
                // f.call(receiver, ...) is a call of f.
                w_plain_callee(b, rt, 1, 5);
                w_local_get(b, 5); w_i32_load(b, 36); w_br_if(b, 0);
                w_trace_leave(b, rt);
                for i in 5 { w_local_get(b, i); }
                w_return_call(b, rt.fn_call);
            w_end(b);
            if rt.fn_active_function < 0 {
                // f.apply(receiver, array)
                w_local_get(b, 6); w_i32_const(b, BI_FN_APPLY); w_i32_ne(b); w_local_get(b, 3); w_i32_const(b, 2); w_i32_ne(b); w_i32_or(b); w_br_if(b, 0);
                w_local_get(b, 1); w_local_get(b, 2); w_i64_load(b, 0); w_local_get(b, 2); w_i64_load(b, 8); w_call(b, dense_apply(wm, rt)); w_local_tee(b, 8);
                w_i64_const(b, JS_HOLE); w_i64_eq(b); w_br_if(b, 0);
                w_trace_leave(b, rt); w_local_get(b, 8); w_return(b);
            }
        w_end(b);
        if rt.fn_call_slow >= 0 {
            if rt.g_catch_silent >= 0 { w_global_get(b, rt.g_catch_silent); w_br_if(b, 0); }
            w_builtin_class(b, rt, 6); w_i32_const(b, BIC_CALL); w_i32_and(b); w_br_if(b, 0);
            w_local_get(b, 6); for i in 4 { w_local_get(b, i + 1); }
            w_call(b, rt.fn_call_builtin); w_trace_leave(b, rt); w_return(b);
        }
    w_end(b);
    for i in 5 { w_local_get(b, i); }
    w_call(b, rt.fn_call); w_trace_leave(b, rt);
    wm_set_func_body(wm, rt.fn_tail_call, 3, 1, 0, b[..]);
}

// (value, id) -> i32: whether the value is this builtin itself.
fn rt_is_builtin(wm: WasmModule&, rt: RtPlan&) -> i64 {
    if rt.fn_is_builtin >= 0 { return rt.fn_is_builtin; }
    let params: u8[2] = [WT_I64, WT_I32];
    let result: u8[1] = [WT_I32];
    rt.fn_is_builtin = wm_reserve_func(wm, wm_add_type(wm, params[..], result[..]));
    var b: u8[>..] = [];
    w_block(b, WT_VOID);
        w_plain_callee(b, rt, 0, 2);
        w_local_get(b, 2); w_i32_load(b, 36); w_local_get(b, 1); w_i32_eq(b); w_return(b);
    w_end(b);
    w_i32_const(b, 0);
    wm_set_func_body(wm, rt.fn_is_builtin, 1, 0, 0, b[..]);
    return rt.fn_is_builtin;
}
