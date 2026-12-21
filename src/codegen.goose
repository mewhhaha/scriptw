// WebAssembly 3.0 + WASI Preview 1 code generator for Scriptw.
// Compiles optimized Spec/Lowering IR directly into standalone WebAssembly binaries
// (no interpreter or VM embedded; minimal ~180B WASI fast path for pure constant programs).
import std;
import ast;
import generator;
import binary;
import model;
import resolve;
import ir;
import wasm_enc;
import chunks;
import outline;
import rt_layout;
import rt_core;
import rt_gc;
import rt_agents;
import rt_embed;
import rt_math;
import rt_obj;
import rt_shadow;
import rt_bytes;
import rt_bigint;
import rt_extra;
import rt_regex;
import rt_uri;
import rt_unicode;
import rt_replace;
import rt_pattern;
import rt_builtins;
import rt_utf8;
import rt_date;
import rt_calendar;
import rt_instant;
import rt_zoned;
import rt_timezone;
import rt_locale;
import rt_collator;
import rt_numberformat;
import rt_listformat;
import rt_plural;
import rt_relative;
import rt_durationformat;
import rt_displaynames;
import rt_segmenter;
import rt_datetimeformat;
import rt_duration;
import rt_promise;
import rt_dispose;
import rt_from;
import rt_module;
import rt_plain;

// Check every body, including nested functions and statically linked
// modules. These instructions cannot read methods or observably look up
// Unicode, regular expression, time zone or locale services. Embedded
// scripts expose arbitrary globals to the host, so only modules qualify.
fn cg_closed_scalars(m: const Model&, ir: const IrModule&, embedded: bool) -> bool {
    if embedded && !ir.is_module { return false; }
    var globals: bool[>..] = [];
    for op in ir.ops {
        let c = op.code;
        if c == IR_GLOBAL_DECL {
            if globals.len == 0 { globals.resize(m.atoms.len, false); }
            // A var declaration alone need not replace a builtin.
            if model_atom_bytes(m, op.a) == "RegExp" { return false; }
            globals[op.a] = true;
            continue;
        }
        if c == IR_GLOBAL_GET || c == IR_GLOBAL_SET {
            if op.a < 0 || op.a >= globals.len || !globals[op.a] { return false; }
            continue;
        }
        if ir.is_module && (c == IR_MODULE_REGISTER || c == IR_MODULE_EXPORT ||
            c == IR_MODULE_GET || c == IR_MODULE_LOAD || c == IR_MODULE_READY) { continue; }
        if (c >= IR_NOP && c <= IR_BIGINT) || c == IR_TDZ_VAL || c == IR_POP || c == IR_DUP ||
           (c >= IR_LOCAL_GET && c <= IR_CHECK_TDZ) || c == IR_ARG_GET || c == IR_ARG_COUNT ||
           (c >= IR_ADD && c <= IR_GE) || (c >= IR_NEG && c <= IR_DEC_VAL) ||
           c == IR_CLOSURE || c == IR_BORROW_ARROW || c == IR_CLOSURE_ENV || c == IR_CALL_DIRECT || (c == IR_CALL && op.b > 0) || c == IR_CALLEE || c == IR_GEN_START ||
           c == IR_PRINT_STR_LIT || c == IR_PRINT_ARGS || (c >= IR_BLOCK && c <= IR_RETURN) { continue; }
        return false;
    }
    return true;
}

// The shared builtin dispatcher still calls the same signatures. Keep
// their slots and make a violated reachability assumption trap immediately.
fn cg_unused_services(wm: WasmModule&, first: i64, last: i64) {
    var dead: u8[>..] = [];
    w_unreachable(dead);
    for i in last - first + 1 {
        wm_set_func_body(wm, first + i, 0, 0, 0, dead[..]);
    }
}

// Detect whether the module can use the zero-runtime minimal WASI fast path.
fn cg_is_minimal_wasi(ir: const IrModule&) -> bool {
    if ir.funcs.len != 1 && ir.empty_constructors != 1 { return false; }
    if (ir.needs & (~NEED_WASI_WRITE)) != 0 { return false; }
    let f = ir.funcs[0];
    for i in f.ops_len {
        let c = ir.ops[f.ops_start + i].code;
        if c != IR_NOP && c != IR_UNDEF && c != IR_POP && c != IR_PRINT_STR_LIT && c != IR_RETURN {
            return false;
        }
    }
    return true;
}

// Emit an ultra-small standalone WASI module containing only `fd_write`, linear memory, and `_start`.
fn cg_emit_minimal_wasi(m: const Model&, ir: const IrModule&, out: u8[>..]&) {
    var wm = WasmModule {};
    var rt = RtPlan {};
    var p_fd: u8[4] = [WT_I32, WT_I32, WT_I32, WT_I32];
    var r_i32: u8[1] = [WT_I32];
    var empty: u8[0] = [];
    let ty_fd_write = wm_add_type(wm, p_fd[..], r_i32[..]);
    let ty_void = wm_add_type(wm, empty[..], empty[..]);
    let imp_fd_write = wm_add_import_func(wm, "wasi_snapshot_preview1", "fd_write", ty_fd_write);
    let fn_start = wm_reserve_func(wm, ty_void);
    wm_add_export(wm, "memory", DESC_MEM, 0);
    wm_add_export(wm, "_start", DESC_FUNC, fn_start);

    var b: u8[>..] = [];
    let f = ir.funcs[0];
    for i in f.ops_len {
        let op = ir.ops[f.ops_start + i];
        if op.code == IR_PRINT_STR_LIT {
            let ptr, len = rt_static_print_line(wm, rt, m, op.a);
            w_i32_const(b, MEM_IOV_PTR); w_i32_const(b, ptr); w_i32_store(b, 0);
            w_i32_const(b, MEM_IOV_LEN); w_i32_const(b, len); w_i32_store(b, 0);
            w_i32_const(b, 1); w_i32_const(b, MEM_IOV_PTR); w_i32_const(b, 1); w_i32_const(b, MEM_NWRITTEN);
            w_call(b, imp_fd_write);
            w_drop(b);
        }
    }
    wm_set_func_body(wm, fn_start, 0, 0, 0, b[..]);
    wm.min_pages = (rt.data_end + 65535) >> 16;
    if wm.min_pages < 1 { wm.min_pages = 1; }
    wm_emit(wm, out);
}

// Helper: emit inline argument spill for calls with `argc` arguments on top of Wasm stack.
// Expects stack: [...callee, (this/new_target), arg0..argN-1]
// Check the entire outgoing argument list before writing any values.
// The recursion depth limit alone does not bound wide calls.
fn cg_arg_window(b: u8[>..]&, rt: const RtPlan&, argc: i64) {
    if argc == 0 { w_global_get(b, rt.g_arg_sp); return; }
    w_i32_const(b, argc); w_call(b, rt.fn_arg_window);
}

// Pops argN-1..arg0 into [sp .. sp + argc*8 - 8] using scratch i32 local `loc_sp` and i64 `loc_tmp`.
fn cg_spill_args(b: u8[>..]&, rt: const RtPlan&, argc: i64, loc_sp: i64, loc_tmp: i64) {
    cg_arg_window(b, rt, argc); w_local_set(b, loc_sp);
    var k: i64 = argc;
    while k > 0 {
        k -= 1;
        w_local_set(b, loc_tmp);
        w_local_get(b, loc_sp);
        w_local_get(b, loc_tmp);
        w_i64_store(b, k * 8);
    }
}

// Emit inline NaN-boxed canonicalization for an f64 value on top of Wasm stack -> i64 JSVal using scratch f64 local `loc_f`.
fn cg_inline_box_f64(b: u8[>..]&, loc_f: i64) {
    w_local_tee(b, loc_f);
    w_local_get(b, loc_f);
    w_f64_eq(b);
    w_if(b, WT_I64);
        w_local_get(b, loc_f);
        w_i64_reinterpret_f64(b);
    w_else(b);
        w_i64_const(b, CANON_NAN);
    w_end(b);
}

// Emit inline fast-path numeric arithmetic (op_kind: 0=add, 1=sub, 2=mul, 3=div), falling back to `slow_fn`.
fn cg_inline_arith(b: u8[>..]&, T0: i64, T1: i64, F0: i64, op_kind: i64, slow_fn: i64, owner: i64, append_fn: i64) {
    w_local_set(b, T1);
    w_local_set(b, T0);
    w_is_num_local(b, T0);
    w_is_num_local(b, T1);
    w_i32_and(b);
    w_if(b, WT_I64);
        w_local_get(b, T0); w_f64_reinterpret_i64(b);
        w_local_get(b, T1); w_f64_reinterpret_i64(b);
        if op_kind == 0 { w_f64_add(b); }
        else if op_kind == 1 { w_f64_sub(b); }
        else if op_kind == 2 { w_f64_mul(b); }
        else { w_f64_div(b); }
        cg_inline_box_f64(b, F0);
    w_else(b);
        if owner >= 0 {
            w_has_tag_local(b, T0, TAG_STR);
            w_if(b, WT_I64);
                w_local_get(b, T0); w_local_get(b, T1); w_local_get(b, owner);
                w_call(b, append_fn);
                w_i32_const(b, 1); w_local_set(b, owner);
            w_else(b);
        }
        w_local_get(b, T0);
        w_local_get(b, T1);
        w_call(b, slow_fn);
        if owner >= 0 { w_end(b); }
    w_end(b);
}

// Comparisons produce i32 until a JavaScript value is required.
fn cg_inline_cmp_i32(b: u8[>..]&, rt: const RtPlan&, T0: i64, T1: i64, cmp_kind: i64) {
    w_local_set(b, T1);
    w_local_set(b, T0);
    w_is_num_local(b, T0);
    w_is_num_local(b, T1);
    w_i32_and(b);
    w_if(b, WT_I32);
        w_local_get(b, T0); w_f64_reinterpret_i64(b);
        w_local_get(b, T1); w_f64_reinterpret_i64(b);
        if cmp_kind == IR_LT { w_f64_lt(b); }
        else if cmp_kind == IR_LE { w_f64_le(b); }
        else if cmp_kind == IR_GT { w_f64_gt(b); }
        else if cmp_kind == IR_GE { w_f64_ge(b); }
        else if cmp_kind == IR_SEQ { w_f64_eq(b); }
        else { w_f64_ne(b); }
    w_else(b);
        w_local_get(b, T0);
        w_local_get(b, T1);
        if cmp_kind == IR_LT { w_call(b, rt.fn_lt); cg_primitive(b, rt, JS_TRUE); w_i64_eq(b); }
        else if cmp_kind == IR_LE { w_call(b, rt.fn_le); cg_primitive(b, rt, JS_TRUE); w_i64_eq(b); }
        else if cmp_kind == IR_GT { w_call(b, rt.fn_gt); cg_primitive(b, rt, JS_TRUE); w_i64_eq(b); }
        else if cmp_kind == IR_GE { w_call(b, rt.fn_ge); cg_primitive(b, rt, JS_TRUE); w_i64_eq(b); }
        else if cmp_kind == IR_SEQ { w_call(b, rt.fn_seq); }
        else { w_call(b, rt.fn_seq); w_i32_eqz(b); }
    w_end(b);
}

// These frequently used NaN-boxed values cost nine bytes per literal.
// Immutable globals give them two-byte references and require no GC roots.
fn cg_primitive(b: u8[>..]&, rt: const RtPlan&, value: i64) {
    w_global_get(b, rt.g_primitive_base + (value - JS_UNDEF));
}

// A slot is relative to the current realm's property table. Validate
// bounds, identity and attributes again after mutation or a realm switch.
// Misses run the ordinary lookup, including accessors and missing names.
fn cg_global_read(b: u8[>..]&, rt: const RtPlan&, key: i64, cache: i64, entry: i64) {
    w_block(b, WT_I64);
        w_global_get(b, cache); w_global_get(b, rt.g_global_obj); w_i32_load(b, 12); w_i32_lt_u(b);
        w_if(b, WT_VOID);
            w_global_get(b, rt.g_global_obj); w_i32_load(b, 8);
            w_global_get(b, cache); w_i32_const(b, PROP_ENTRY_SIZE); w_i32_mul(b); w_i32_add(b);
            w_local_tee(b, entry); w_i64_load(b, 0); w_i64_const(b, key); w_i64_eq(b);
            w_local_get(b, entry); w_i32_load(b, 32); w_i32_const(b, PDF_DELETED | PDF_ACCESSOR); w_i32_and(b); w_i32_eqz(b);
            w_i32_and(b);
            w_if(b, WT_VOID);
                w_local_get(b, entry); w_i64_load(b, 8); w_br(b, 2);
            w_end(b);
        w_end(b);
        w_global_get(b, rt.g_global_obj); w_i64_const(b, key);
        w_call(b, rt.fn_prop_find_own); w_local_tee(b, entry);
        w_if(b, WT_VOID);
            w_local_get(b, entry); w_i32_load(b, 32); w_i32_const(b, PDF_ACCESSOR); w_i32_and(b); w_i32_eqz(b);
            w_if(b, WT_VOID);
                w_local_get(b, entry); w_global_get(b, rt.g_global_obj); w_i32_load(b, 8); w_i32_sub(b);
                w_i32_const(b, PROP_ENTRY_SIZE); w_i32_div_u(b); w_global_set(b, cache);
                w_local_get(b, entry); w_i64_load(b, 8); w_br(b, 2);
            w_end(b);
        w_end(b);
        w_i64_const(b, key); w_call(b, rt.fn_global_get);
    w_end(b);
}

// Inline ToBoolean returning i32 (0/1), avoiding fn_to_bool calls for
// booleans, nullish, numbers, strings, and (outside test_host) objects.
fn cg_inline_to_bool(b: u8[>..]&, rt: const RtPlan&, T0: i64, F0: i64, invert: bool) {
    w_local_set(b, T0);
    w_block(b, WT_I32);
        // Booleans / nullish: JS_TRUE -> 1, (v - JS_UNDEF) <=_u 2 -> 0
        w_local_get(b, T0); cg_primitive(b, rt, JS_TRUE); w_i64_eq(b);
        w_if(b, WT_VOID); w_i32_const(b, 1); w_br(b, 1); w_end(b);
        w_local_get(b, T0); cg_primitive(b, rt, JS_UNDEF); w_i64_sub(b);
        w_i64_const(b, 2); w_i64_le_u(b);
        w_if(b, WT_VOID); w_i32_const(b, 0); w_br(b, 1); w_end(b);
        // Numbers: v <_u TAG_PRIM -> (f != 0.0) & (f == f)
        w_is_num_local(b, T0);
        w_if(b, WT_VOID);
            w_local_get(b, T0); w_f64_reinterpret_i64(b); w_local_tee(b, F0);
            w_f64_const(b, 0.0); w_f64_ne(b);
            w_local_get(b, F0); w_local_get(b, F0); w_f64_eq(b);
            w_i32_and(b); w_br(b, 1);
        w_end(b);
        // Strings: len != 0
        w_has_tag_local(b, T0, TAG_STR);
        w_if(b, WT_VOID);
            w_local_get(b, T0); w_i32_wrap_i64(b); w_i32_load(b, 0); w_i32_const(b, 0); w_i32_ne(b);
            w_br(b, 1);
        w_end(b);
        if !rt.test_host {
            // Objects, arrays, functions, symbols are always truthy without HTMLDDA.
            w_local_get(b, T0); w_i64_const(b, TAG_OBJ); w_i64_ge_u(b);
            w_local_get(b, T0); w_i64_const(b, TAG_BIG); w_i64_lt_u(b); w_i32_and(b);
            w_if(b, WT_VOID); w_i32_const(b, 1); w_br(b, 1); w_end(b);
        }
        w_local_get(b, T0); w_call(b, rt.fn_to_bool);
    w_end(b);
    if invert { w_i32_eqz(b); }
}

// Register-only fast dispatch for verified unbound same-realm intrinsics
// inside small-arity call adapters, avoiding arg_window, arg_stack spills,
// fn_call, and fn_call_builtin. Any guard miss falls through cleanly.
fn cg_adapter_fast_builtins(b: u8[>..]&, rt: const RtPlan&, argc: i64, sp: i64) {
    if rt.fn_call_builtin < 0 { return; }
    let p1 = sp + 1;
    let p2 = sp + 2;
    let p3 = sp + 3;
    let p4 = sp + 4;
    let p5 = sp + 5;
    let v0 = sp + 6;
    let v1 = sp + 7;
    let f0 = sp + 8;

    w_block(b, WT_VOID);
        w_has_tag_local(b, 0, TAG_FN); w_i32_eqz(b); w_br_if(b, 0);
        w_local_get(b, 0); w_i32_wrap_i64(b); w_local_tee(b, p1);
        w_i32_load(b, 0); w_i32_const(b, OK_FN); w_i32_ne(b); w_br_if(b, 0);
        w_local_get(b, p1); w_i32_load(b, 20); w_i32_const(b, OF_BOUND); w_i32_and(b); w_br_if(b, 0);
        if rt.g_realm >= 0 {
            w_local_get(b, p1); w_i32_load(b, 52); w_global_get(b, rt.g_realm); w_i32_ne(b); w_br_if(b, 0);
        }
        w_local_get(b, p1); w_i32_load(b, 36); w_local_tee(b, p2); w_i32_eqz(b); w_br_if(b, 0);

        if argc == 0 {
            // String.prototype.trim()
            if rt.fn_space_width >= 0 && rt.fn_str_slice >= 0 {
                w_local_get(b, p2); w_i32_const(b, BI_STR_TRIM); w_i32_eq(b);
                w_if(b, WT_VOID);
                    w_has_tag_local(b, 1, TAG_STR); w_i32_eqz(b); w_br_if(b, 1);
                    w_local_get(b, 1); w_i32_wrap_i64(b); w_local_tee(b, p1);
                    w_i32_load(b, 0); w_local_tee(b, p5); w_i32_eqz(b);
                    w_if(b, WT_VOID); w_local_get(b, 1); w_return(b); w_end(b);
                    w_local_get(b, p1); w_i32_load8_u(b, 8); w_local_tee(b, p3);
                    w_i32_const(b, 32); w_i32_gt_u(b); w_local_get(b, p3); w_i32_const(b, 128); w_i32_lt_u(b); w_i32_and(b);
                    w_local_get(b, p1); w_local_get(b, p5); w_i32_add(b); w_i32_load8_u(b, 7); w_local_tee(b, p3);
                    w_i32_const(b, 32); w_i32_gt_u(b); w_i32_and(b);
                    w_local_get(b, p3); w_i32_const(b, 128); w_i32_lt_u(b); w_i32_and(b);
                    w_if(b, WT_VOID); w_local_get(b, 1); w_return(b); w_end(b);
                    w_i32_const(b, 0); w_local_set(b, p4);
                    w_trim_bounds(b, rt, p1, p4, p5, p3, true, true);
                    w_local_get(b, p4); w_i32_eqz(b);
                    w_local_get(b, p5); w_local_get(b, p1); w_i32_load(b, 0); w_i32_eq(b); w_i32_and(b);
                    w_if(b, WT_VOID); w_local_get(b, 1); w_return(b); w_end(b);
                    w_local_get(b, p1); w_local_get(b, p4); w_local_get(b, p5); w_call(b, rt.fn_str_slice); w_return(b);
                w_end(b);
            }
            // String.prototype.toLowerCase() ASCII fast path
            w_local_get(b, p2); w_i32_const(b, BI_STR_TO_LOWER); w_i32_eq(b);
            w_if(b, WT_VOID);
                w_has_tag_local(b, 1, TAG_STR); w_i32_eqz(b); w_br_if(b, 1);
                w_local_get(b, 1); w_i32_wrap_i64(b); w_local_tee(b, p1);
                w_i32_load(b, 0); w_local_set(b, p3);
                w_i32_const(b, 0); w_local_set(b, p4);
                w_i32_const(b, 0); w_local_set(b, p5);
                w_block(b, WT_VOID); w_loop(b, WT_VOID);
                    w_local_get(b, p4); w_local_get(b, p3); w_i32_ge_u(b); w_br_if(b, 1);
                    w_local_get(b, p1); w_local_get(b, p4); w_i32_add(b); w_i32_load8_u(b, 8); w_local_tee(b, sp);
                    w_i32_const(b, 128); w_i32_ge_u(b); w_br_if(b, 3);
                    w_local_get(b, sp); w_i32_const(b, 65); w_i32_sub(b); w_i32_const(b, 25); w_i32_le_u(b);
                    w_if(b, WT_VOID); w_i32_const(b, 1); w_local_set(b, p5); w_end(b);
                    w_local_get(b, p4); w_i32_const(b, 1); w_i32_add(b); w_local_set(b, p4); w_br(b, 0);
                w_end(b); w_end(b);
                w_local_get(b, p5); w_i32_eqz(b);
                w_if(b, WT_VOID); w_local_get(b, 1); w_return(b); w_end(b);
                w_local_get(b, p3); w_i32_const(b, 8); w_i32_add(b); w_call(b, rt.fn_alloc);
                w_local_tee(b, p5); w_local_get(b, p3); w_i32_store(b, 0);
                w_i32_const(b, 0); w_local_set(b, p4);
                w_block(b, WT_VOID); w_loop(b, WT_VOID);
                    w_local_get(b, p4); w_local_get(b, p3); w_i32_ge_u(b); w_br_if(b, 1);
                    w_local_get(b, p1); w_local_get(b, p4); w_i32_add(b); w_i32_load8_u(b, 8); w_local_set(b, sp);
                    w_local_get(b, p5); w_local_get(b, p4); w_i32_add(b);
                    w_local_get(b, sp); w_i32_const(b, 32); w_i32_or(b);
                    w_local_get(b, sp);
                    w_local_get(b, sp); w_i32_const(b, 65); w_i32_sub(b); w_i32_const(b, 25); w_i32_le_u(b);
                    w_select(b); w_i32_store8(b, 8);
                    w_local_get(b, p4); w_i32_const(b, 1); w_i32_add(b); w_local_set(b, p4); w_br(b, 0);
                w_end(b); w_end(b);
                w_local_get(b, p5); w_i64_extend_i32_u(b); w_i64_const(b, TAG_STR); w_i64_or(b); w_return(b);
            w_end(b);
        } else if argc == 1 {
            // String(x) without `new`
            w_local_get(b, p2); w_i32_const(b, BI_STR_CTOR); w_i32_eq(b);
            w_if(b, WT_VOID);
                w_has_tag_local(b, 2, TAG_STR);
                w_if(b, WT_VOID); w_local_get(b, 2); w_return(b); w_end(b);
                if rt.fn_num_to_str >= 0 {
                    w_is_num_local(b, 2);
                    w_if(b, WT_VOID); w_local_get(b, 2); w_f64_reinterpret_i64(b); w_call(b, rt.fn_num_to_str); w_return(b); w_end(b);
                }
                w_br(b, 1);
            w_end(b);
            // String.prototype.indexOf(needle)
            if rt.fn_str_index_of >= 0 && rt.fn_ascii >= 0 {
                w_local_get(b, p2); w_i32_const(b, BI_STR_INDEX_OF); w_i32_eq(b);
                w_if(b, WT_VOID);
                    w_has_tag_local(b, 1, TAG_STR); w_i32_eqz(b); w_br_if(b, 1);
                    w_has_tag_local(b, 2, TAG_STR); w_i32_eqz(b); w_br_if(b, 1);
                    w_local_get(b, 1); w_i32_wrap_i64(b); w_local_set(b, p1);
                    w_local_get(b, 2); w_i32_wrap_i64(b); w_local_tee(b, p3);
                    w_i32_load(b, 0); w_i32_const(b, 1); w_i32_eq(b);
                    w_if(b, WT_VOID);
                        w_local_get(b, p3); w_i32_load8_u(b, 8); w_local_tee(b, sp);
                        w_i32_const(b, 128); w_i32_lt_u(b);
                        w_if(b, WT_VOID);
                            w_local_get(b, p1); w_i32_load(b, 0); w_local_set(b, p4);
                            w_i32_const(b, 0); w_local_set(b, p5);
                            w_block(b, WT_VOID); w_loop(b, WT_VOID);
                                w_local_get(b, p5); w_local_get(b, p4); w_i32_ge_u(b); w_br_if(b, 1);
                                w_local_get(b, p1); w_local_get(b, p5); w_i32_add(b); w_i32_load8_u(b, 8); w_local_tee(b, p2);
                                w_local_get(b, sp); w_i32_eq(b);
                                w_if(b, WT_VOID); w_local_get(b, p5); w_f64_convert_i32_u(b); w_i64_reinterpret_f64(b); w_return(b); w_end(b);
                                w_local_get(b, p2); w_i32_const(b, 128); w_i32_ge_u(b); w_br_if(b, 5);
                                w_local_get(b, p5); w_i32_const(b, 1); w_i32_add(b); w_local_set(b, p5); w_br(b, 0);
                            w_end(b); w_end(b);
                            w_f64_const(b, -1.0); w_i64_reinterpret_f64(b); w_return(b);
                        w_end(b);
                    w_end(b);
                    w_local_get(b, p1); w_call(b, rt.fn_ascii); w_i32_eqz(b); w_br_if(b, 1);
                    w_local_get(b, p1); w_local_get(b, p3); w_i32_const(b, 0); w_call(b, rt.fn_str_index_of);
                    w_f64_convert_i32_s(b); w_i64_reinterpret_f64(b); w_return(b);
                w_end(b);
            }
            // String.prototype.slice(start)
            if rt.fn_str_slice >= 0 && rt.fn_ascii >= 0 {
                w_local_get(b, p2); w_i32_const(b, BI_STR_SLICE); w_i32_eq(b);
                w_if(b, WT_VOID);
                    w_has_tag_local(b, 1, TAG_STR); w_i32_eqz(b); w_br_if(b, 1);
                    w_is_num_local(b, 2); w_i32_eqz(b); w_br_if(b, 1);
                    w_local_get(b, 1); w_i32_wrap_i64(b); w_local_tee(b, p1);
                    w_call(b, rt.fn_ascii); w_i32_eqz(b); w_br_if(b, 1);
                    w_local_get(b, p1); w_local_get(b, 2); w_f64_reinterpret_i64(b); w_i32_trunc_sat_f64_s(b);
                    w_local_get(b, p1); w_i32_load(b, 0); w_call(b, rt.fn_str_slice); w_return(b);
                w_end(b);
            }
            // String.prototype.startsWith / endsWith
            if rt.fn_ascii >= 0 {
                rx_between(b, p2, BI_STR_STARTS_WITH, BI_STR_ENDS_WITH);
                w_if(b, WT_VOID);
                    w_has_tag_local(b, 1, TAG_STR); w_i32_eqz(b); w_br_if(b, 1);
                    w_has_tag_local(b, 2, TAG_STR); w_i32_eqz(b); w_br_if(b, 1);
                    w_local_get(b, 2); w_i32_wrap_i64(b); w_local_tee(b, p3);
                    w_call(b, rt.fn_ascii); w_i32_eqz(b); w_br_if(b, 1);
                    w_local_get(b, p3); w_i32_load(b, 0); w_local_tee(b, p4);
                    w_local_get(b, 1); w_i32_wrap_i64(b); w_local_tee(b, p1); w_i32_load(b, 0); w_local_tee(b, p5);
                    w_i32_gt_u(b); w_if(b, WT_VOID); cg_primitive(b, rt, JS_FALSE); w_return(b); w_end(b);
                    w_local_get(b, p2); w_i32_const(b, BI_STR_ENDS_WITH); w_i32_eq(b);
                    w_if(b, WT_VOID);
                        w_local_get(b, p1); w_local_get(b, p5); w_local_get(b, p4); w_i32_sub(b); w_i32_add(b); w_local_set(b, p1);
                    w_end(b);
                    w_loop(b, WT_VOID);
                        w_local_get(b, p4); w_i32_eqz(b); w_if(b, WT_VOID); cg_primitive(b, rt, JS_TRUE); w_return(b); w_end(b);
                        w_local_get(b, p1); w_i32_load8_u(b, 8); w_local_get(b, p3); w_i32_load8_u(b, 8); w_i32_ne(b);
                        w_if(b, WT_VOID); cg_primitive(b, rt, JS_FALSE); w_return(b); w_end(b);
                        w_local_get(b, p1); w_i32_const(b, 1); w_i32_add(b); w_local_set(b, p1);
                        w_local_get(b, p3); w_i32_const(b, 1); w_i32_add(b); w_local_set(b, p3);
                        w_local_get(b, p4); w_i32_const(b, 1); w_i32_sub(b); w_local_set(b, p4); w_br(b, 0);
                    w_end(b);
                w_end(b);
            }
            // decodeURIComponent(s)
            if rt.fn_uri >= 0 {
                w_local_get(b, p2); w_i32_const(b, BI_DECODE_URI_COMP); w_i32_eq(b);
                w_if(b, WT_VOID);
                    w_has_tag_local(b, 2, TAG_STR); w_i32_eqz(b); w_br_if(b, 1);
                    w_local_get(b, 2); w_i32_wrap_i64(b); w_local_get(b, p2); w_call(b, rt.fn_uri); w_return(b);
                w_end(b);
            }
            // Array.isArray(x)
            w_local_get(b, p2); w_i32_const(b, BI_ARR_IS_ARRAY); w_i32_eq(b);
            w_if(b, WT_VOID);
                w_has_tag_local(b, 2, TAG_ARR);
                w_if(b, WT_VOID);
                    w_local_get(b, 2); w_i32_wrap_i64(b); w_i32_load(b, 0); w_i32_const(b, OK_ARR); w_i32_ne(b); w_br_if(b, 2);
                    cg_primitive(b, rt, JS_TRUE); w_return(b);
                w_end(b);
                w_has_tag_local(b, 2, TAG_OBJ);
                w_if(b, WT_VOID);
                    w_local_get(b, 2); w_i32_wrap_i64(b); w_i32_load(b, 0); w_i32_const(b, OK_PROXY); w_i32_eq(b); w_br_if(b, 2);
                w_end(b);
                cg_primitive(b, rt, JS_FALSE); w_return(b);
            w_end(b);
            // Number.isInteger(x) / Number.isFinite(x) / Number.isNaN(x)
            rx_between(b, p2, BI_NUM_IS_NAN, BI_NUM_IS_INTEGER);
            w_if(b, WT_VOID);
                w_is_num_local(b, 2); w_i32_eqz(b);
                w_if(b, WT_VOID); cg_primitive(b, rt, JS_FALSE); w_return(b); w_end(b);
                w_local_get(b, 2); w_f64_reinterpret_i64(b); w_local_set(b, f0);
                w_local_get(b, p2); w_i32_const(b, BI_NUM_IS_NAN); w_i32_eq(b);
                w_if(b, WT_I32);
                    w_local_get(b, f0); w_local_get(b, f0); w_f64_ne(b);
                w_else(b);
                    w_local_get(b, f0); w_local_get(b, f0); w_f64_sub(b); w_f64_const(b, 0.0); w_f64_eq(b);
                    w_local_get(b, p2); w_i32_const(b, BI_NUM_IS_INTEGER); w_i32_eq(b);
                    w_if(b, WT_I32);
                        w_local_get(b, f0); w_f64_trunc(b); w_local_get(b, f0); w_f64_eq(b);
                    w_else(b);
                        w_i32_const(b, 1);
                    w_end(b);
                    w_i32_and(b);
                w_end(b);
                w_if(b, WT_I64); cg_primitive(b, rt, JS_TRUE); w_else(b); cg_primitive(b, rt, JS_FALSE); w_end(b);
                w_return(b);
            w_end(b);
            // Number(x) without `new`
            if rt.fn_str_to_num >= 0 {
                w_local_get(b, p2); w_i32_const(b, BI_NUM_CTOR); w_i32_eq(b);
                w_if(b, WT_VOID);
                    w_is_num_local(b, 2);
                    w_if(b, WT_VOID); w_local_get(b, 2); w_return(b); w_end(b);
                    w_has_tag_local(b, 2, TAG_STR); w_i32_eqz(b); w_br_if(b, 1);
                    w_local_get(b, 2); w_i32_wrap_i64(b); w_call(b, rt.fn_str_to_num);
                    cg_inline_box_f64(b, f0); w_return(b);
                w_end(b);
            }
            // Math.floor(x) / Math.ceil(x) / Math.trunc(x) / Math.abs(x)
            w_local_get(b, p2); w_i32_const(b, BI_MATH_FLOOR); w_i32_eq(b);
            w_if(b, WT_VOID);
                w_is_num_local(b, 2); w_i32_eqz(b); w_br_if(b, 1);
                w_local_get(b, 2); w_f64_reinterpret_i64(b); w_f64_floor(b); cg_inline_box_f64(b, f0); w_return(b);
            w_end(b);
            w_local_get(b, p2); w_i32_const(b, BI_MATH_ABS); w_i32_eq(b);
            w_if(b, WT_VOID);
                w_is_num_local(b, 2); w_i32_eqz(b); w_br_if(b, 1);
                w_local_get(b, 2); w_f64_reinterpret_i64(b); w_f64_abs(b); cg_inline_box_f64(b, f0); w_return(b);
            w_end(b);
            // JSON.parse(s) without reviver
            if rt.fn_json_parse_inner >= 0 {
                w_local_get(b, p2); w_i32_const(b, BI_JSON_PARSE); w_i32_eq(b);
                w_if(b, WT_VOID);
                    w_has_tag_local(b, 2, TAG_STR); w_i32_eqz(b); w_br_if(b, 1);
                    w_local_get(b, 2); w_i32_wrap_i64(b); w_local_tee(b, p1); w_i32_load(b, 0); w_local_set(b, p3);
                    w_i32_const(b, MEM_JSON_CURSOR); w_i32_const(b, 0); w_i32_store(b, 0);
                    w_i32_const(b, MEM_JSON_CURSOR); w_i64_const(b, 0); w_i64_store(b, 8);
                    w_i32_const(b, MEM_JSON_CURSOR); w_i64_const(b, 0); w_i64_store(b, 16);
                    w_local_get(b, p1); w_i32_const(b, MEM_JSON_CURSOR); w_i32_const(b, 0);
                    w_call(b, rt.fn_json_parse_inner); w_local_set(b, v0);
                    w_i32_const(b, MEM_JSON_CURSOR); w_i32_load(b, 0); w_local_set(b, p4);
                    w_block(b, WT_VOID); w_loop(b, WT_VOID);
                        w_local_get(b, p4); w_local_get(b, p3); w_i32_ge_u(b); w_br_if(b, 1);
                        w_local_get(b, p1); w_local_get(b, p4); w_i32_add(b); w_i32_load8_u(b, 8); w_local_tee(b, p5);
                        w_i32_const(b, 32); w_i32_eq(b);
                        w_local_get(b, p5); w_i32_const(b, 9); w_i32_eq(b); w_i32_or(b);
                        w_local_get(b, p5); w_i32_const(b, 10); w_i32_eq(b); w_i32_or(b);
                        w_local_get(b, p5); w_i32_const(b, 13); w_i32_eq(b); w_i32_or(b);
                        w_i32_eqz(b); w_br_if(b, 1);
                        w_local_get(b, p4); w_i32_const(b, 1); w_i32_add(b); w_local_set(b, p4); w_br(b, 0);
                    w_end(b); w_end(b);
                    w_i32_const(b, MEM_JSON_CURSOR); w_i64_const(b, 0); w_i64_store(b, 16);
                    w_local_get(b, p4); w_local_get(b, p3); w_i32_lt_u(b); w_br_if(b, 1);
                    w_local_get(b, v0); w_return(b);
                w_end(b);
            }
            // Map.prototype.get(str) for small maps
            if rt.collections && rt.fn_str_eq >= 0 {
                w_local_get(b, p2); w_i32_const(b, BI_MAP_GET); w_i32_eq(b);
                w_if(b, WT_VOID);
                    w_has_tag_local(b, 1, TAG_OBJ); w_i32_eqz(b); w_br_if(b, 1);
                    w_local_get(b, 1); w_i32_wrap_i64(b); w_local_tee(b, p1); w_i32_load(b, 0);
                    w_i32_const(b, OK_MAP); w_i32_ne(b); w_br_if(b, 1);
                    w_local_get(b, p1); w_i32_load(b, 24); w_local_tee(b, p3);
                    w_i32_const(b, 8); w_i32_gt_u(b); w_br_if(b, 1);
                    w_has_tag_local(b, 2, TAG_STR); w_i32_eqz(b); w_br_if(b, 1);
                    w_local_get(b, p1); w_i32_load(b, 32); w_local_set(b, p4);
                    w_block(b, WT_VOID); w_loop(b, WT_VOID);
                        w_local_get(b, p3); w_i32_eqz(b); w_br_if(b, 1);
                        w_local_get(b, p4); w_i32_load(b, 16);
                        w_local_get(b, p4); w_i64_load(b, 0); w_local_set(b, v1);
                        w_has_tag_local(b, v1, TAG_STR); w_i32_and(b);
                        w_if(b, WT_VOID);
                            w_local_get(b, 2); w_i32_wrap_i64(b);
                            w_local_get(b, v1); w_i32_wrap_i64(b); w_call(b, rt.fn_str_eq);
                            w_if(b, WT_VOID); w_local_get(b, p4); w_i64_load(b, 8); w_return(b); w_end(b);
                        w_end(b);
                        w_local_get(b, p4); w_i32_const(b, 24); w_i32_add(b); w_local_set(b, p4);
                        w_local_get(b, p3); w_i32_const(b, 1); w_i32_sub(b); w_local_set(b, p3); w_br(b, 0);
                    w_end(b); w_end(b);
                    cg_primitive(b, rt, JS_UNDEF); w_return(b);
                w_end(b);
            }
        } else if argc == 2 {
            // Object.hasOwn(obj, str_key)
            w_local_get(b, p2); w_i32_const(b, BI_OBJ_HAS_OWN); w_i32_eq(b);
            w_if(b, WT_VOID);
                w_has_tag_local(b, 2, TAG_OBJ); w_i32_eqz(b); w_br_if(b, 1);
                w_has_tag_local(b, 3, TAG_STR); w_i32_eqz(b); w_br_if(b, 1);
                w_local_get(b, 2); w_i32_wrap_i64(b); w_local_tee(b, p1); w_i32_load(b, 0); w_br_if(b, 1);
                if rt.fn_record_slot >= 0 {
                    w_local_get(b, p1); w_i32_load(b, 20); w_i32_const(b, OF_RECORD); w_i32_and(b);
                    w_if(b, WT_VOID);
                        w_local_get(b, p1); w_local_get(b, 3); w_call(b, rt.fn_record_slot);
                        w_if(b, WT_I64); cg_primitive(b, rt, JS_TRUE); w_else(b); cg_primitive(b, rt, JS_FALSE); w_end(b);
                        w_return(b);
                    w_end(b);
                }
                w_local_get(b, p1); w_local_get(b, 3); w_call(b, rt.fn_prop_find_own);
                w_if(b, WT_I64); cg_primitive(b, rt, JS_TRUE); w_else(b); cg_primitive(b, rt, JS_FALSE); w_end(b);
                w_return(b);
            w_end(b);
            // String.prototype.slice(start, end)
            if rt.fn_str_slice >= 0 && rt.fn_ascii >= 0 {
                w_local_get(b, p2); w_i32_const(b, BI_STR_SLICE); w_i32_eq(b);
                w_if(b, WT_VOID);
                    w_has_tag_local(b, 1, TAG_STR); w_i32_eqz(b); w_br_if(b, 1);
                    w_is_num_local(b, 2); w_i32_eqz(b); w_br_if(b, 1);
                    w_is_num_local(b, 3); w_i32_eqz(b); w_br_if(b, 1);
                    w_local_get(b, 1); w_i32_wrap_i64(b); w_local_tee(b, p1);
                    w_call(b, rt.fn_ascii); w_i32_eqz(b); w_br_if(b, 1);
                    w_local_get(b, p1);
                    w_local_get(b, 2); w_f64_reinterpret_i64(b); w_i32_trunc_sat_f64_s(b);
                    w_local_get(b, 3); w_f64_reinterpret_i64(b); w_i32_trunc_sat_f64_s(b);
                    w_call(b, rt.fn_str_slice); w_return(b);
                w_end(b);
            }
            // Math.min(a, b) / Math.max(a, b)
            w_local_get(b, p2); w_i32_const(b, BI_MATH_MIN); w_i32_eq(b);
            w_if(b, WT_VOID);
                w_is_num_local(b, 2); w_i32_eqz(b); w_br_if(b, 1);
                w_is_num_local(b, 3); w_i32_eqz(b); w_br_if(b, 1);
                w_local_get(b, 2); w_f64_reinterpret_i64(b);
                w_local_get(b, 3); w_f64_reinterpret_i64(b);
                w_f64_min(b); cg_inline_box_f64(b, f0); w_return(b);
            w_end(b);
            w_local_get(b, p2); w_i32_const(b, BI_MATH_MAX); w_i32_eq(b);
            w_if(b, WT_VOID);
                w_is_num_local(b, 2); w_i32_eqz(b); w_br_if(b, 1);
                w_is_num_local(b, 3); w_i32_eqz(b); w_br_if(b, 1);
                w_local_get(b, 2); w_f64_reinterpret_i64(b);
                w_local_get(b, 3); w_f64_reinterpret_i64(b);
                w_f64_max(b); cg_inline_box_f64(b, f0); w_return(b);
            w_end(b);
        }
    w_end(b);
}

// The operands of a generic call are already in parameter order.
// Share the spill and restore sequence for repeated small arities.
// Abrupt exits unwind to the same enclosing JS stack restore as inline calls.
fn cg_call_adapter(wm: WasmModule&, rt: const RtPlan&, argc: i64, mode: i64) -> i64 {
    let params: u8[6] = [WT_I64, WT_I64, WT_I64, WT_I64, WT_I64, WT_I64];
    let result: u8[1] = [WT_I64];
    let ty = wm_add_type(wm, params[0..argc+2], result[..]);
    let id = wm_reserve_func(wm, ty);
    let sp = argc + 2;
    let fast_bi = mode == 0 && argc <= 2 && rt.fn_call_builtin >= 0;
    var b: u8[>..] = [];
    if fast_bi {
        cg_adapter_fast_builtins(b, rt, argc, sp);
    } else if mode == CALL_LINK {
        // The record is already in its final location. A cache hit
        // advances the tail without storing a second copy in a vector.
        w_block(b, WT_VOID);
            w_intrinsic_guard(b, rt, 0, sp, BI_ARR_PUSH);
            w_local_get(b, 1); w_i32_wrap_i64(b); w_local_tee(b, sp);
            w_i32_load(b, 0); w_i32_const(b, OK_BATCH); w_i32_ne(b); w_br_if(b, 0);
            w_push_prototype_guard(b, rt);
            w_local_get(b, sp); w_local_get(b, 2); w_i32_wrap_i64(b); w_i32_store(b, 28);
            w_local_get(b, sp); w_local_get(b, sp); w_i32_load(b, 24);
            w_i32_const(b, 1); w_i32_add(b); w_local_tee(b, sp+1); w_i32_store(b, 24);
            w_local_get(b, sp+1); w_f64_convert_i32_u(b); w_i64_reinterpret_f64(b); w_return(b);
        w_end(b);
        w_local_get(b, 1); w_call(b, rt.fn_batch_publish);
        w_local_get(b, 2); w_i32_wrap_i64(b); w_i32_const(b, 0); w_i32_store(b, BATCH_LINK);
    } else if mode == CALL_PUSH {
        // Keep all three evaluated operands in registers. Revalidate
        // after the argument, which may have changed the receiver.
        w_block(b, WT_VOID);
            w_intrinsic_guard(b, rt, 0, sp, BI_ARR_PUSH);
            w_dense_push_guard(b, rt, 1, sp);
            w_local_get(b, sp); w_i32_load(b, 24); w_local_tee(b, sp+1);
            w_local_get(b, sp); w_i32_load(b, 28); w_i32_lt_u(b);
            w_if(b, WT_VOID);
                w_local_get(b, sp); w_i32_load(b, 32);
                w_local_get(b, sp+1); w_i32_const(b, 3); w_i32_shl(b); w_i32_add(b);
                w_local_get(b, 2); w_i64_store(b, 0);
                w_local_get(b, sp); w_local_get(b, sp+1); w_i32_const(b, 1); w_i32_add(b); w_i32_store(b, 24);
            w_else(b);
                w_local_get(b, sp); w_local_get(b, sp+1); w_local_get(b, 2); w_call(b, rt.fn_arr_set);
            w_end(b);
            w_local_get(b, sp); w_i32_load(b, 24);
            w_f64_convert_i32_u(b); w_i64_reinterpret_f64(b); w_return(b);
        w_end(b);
        // A replaced method, inherited setter or proxy may publish either argument.
        w_cancel_batch(b, rt);
    } else if mode == CALL_STRINGIFY {
        // A method name is only a hint. Proxies, bound functions and
        // replacements can retain the argument, even on a caught throw.
        w_block(b, WT_VOID);
            w_block(b, WT_VOID);
                w_has_tag_local(b, 0, TAG_FN); w_i32_eqz(b); w_br_if(b, 0);
                w_local_get(b, 0); w_i32_wrap_i64(b); w_local_tee(b, sp);
                w_i32_load(b, 0); w_i32_const(b, OK_FN); w_i32_ne(b); w_br_if(b, 0);
                w_local_get(b, sp); w_i32_load(b, 20); w_i32_const(b, OF_BOUND); w_i32_and(b); w_br_if(b, 0);
                w_local_get(b, sp); w_i32_load(b, 36); w_i32_const(b, BI_JSON_STRINGIFY); w_i32_eq(b); w_br_if(b, 1);
            w_end(b);
            w_publish_argument(b, rt);
        w_end(b);
    }
    cg_arg_window(b, rt, argc); w_local_set(b, sp);
    for i in argc {
        w_local_get(b, sp); w_local_get(b, 2 + i); w_i64_store(b, i * 8);
    }
    if argc > 0 {
        w_local_get(b, sp); w_i32_const(b, argc * 8); w_i32_add(b); w_global_set(b, rt.g_arg_sp);
    }
    w_local_get(b, 0); w_local_get(b, 1); w_local_get(b, sp); w_i32_const(b, argc);
    cg_primitive(b, rt, JS_UNDEF); w_call(b, rt.fn_call);
    if argc > 0 { w_local_get(b, sp); w_global_set(b, rt.g_arg_sp); }
    if fast_bi {
        wm_set_func_body(wm, id, 6, 2, 1, b[..]);
    } else {
        wm_set_func_body(wm, id, if mode == CALL_PUSH || mode == CALL_LINK { 2 } else { 1 }, 0, 0, b[..]);
    }
    return id;
}

// Test the evaluated function, including its realm whenever a fast
// transfer would otherwise bypass the ordinary call dispatcher.
fn cg_fast_guard(b: u8[>..]&, rt: const RtPlan&, hint_fid: i64, T0: i64, S1: i64, S2: i64, ordinary: bool) {
    w_i32_const(b, 0); w_local_set(b, S2);
    w_has_tag_local(b, T0, TAG_FN);
    w_if(b, WT_VOID);
        w_local_get(b, T0); w_i32_wrap_i64(b); w_local_tee(b, S1);
        w_i32_load(b, 24); w_i32_const(b, rt.js_table_slots[hint_fid]); w_i32_eq(b);
        w_local_get(b, S1); w_i32_load(b, 20); w_i32_eqz(b); w_i32_and(b);
        w_local_get(b, S1); w_i32_load(b, 36); w_i32_eqz(b); w_i32_and(b);
        if ordinary {
            w_local_get(b, S1); w_i32_load(b, 0); w_i32_const(b, OK_FN); w_i32_eq(b); w_i32_and(b);
            w_local_get(b, S1); w_i32_load(b, 52); w_global_get(b, rt.g_realm); w_i32_eq(b); w_i32_and(b);
        }
        w_local_set(b, S2);
    w_end(b);
    w_local_get(b, S2);
}

// Pass the actual closure environment even when another instance of
// the same function has replaced the original binding.
fn cg_fast_arguments(b: u8[>..]&, rt: const RtPlan&, op: IrOp, ptr: i64, receiver: i64) {
    w_local_get(b, ptr); w_i32_load(b, 28);
    w_local_get(b, receiver);
    for ak in rt.js_fast_arity[op.b] {
        if ak < op.a { w_local_get(b, receiver + 1 + ak); }
        else { cg_primitive(b, rt, JS_UNDEF); }
    }
}

// Preserve evaluation order and the actual callee. A failed identity
// check passes ordinary heap values to the generic dispatch path.
fn cg_guarded_call(b: u8[>..]&, rt: const RtPlan&, ir: const IrModule&, op: IrOp, S0: i64, T0: i64, adapter: bool, checked: i64) {
    let S1 = S0 + 1;
    let S2 = S0 + 2;
    let T1 = T0 + 1;
    let T2 = T0 + 2;
    let argc = op.a;
    let hint_fid = op.b;
    if checked >= 0 {
        w_local_get(b, T0); w_i32_wrap_i64(b); w_local_set(b, S1);
        w_local_get(b, checked);
    } else { cg_fast_guard(b, rt, hint_fid, T0, S1, S2, true); }
    w_if(b, WT_I64);
        if !ir.funcs[hint_fid].is_strict {
            w_record_call(b, rt, S1, S2, argc, T2);
        }
        if op.c <= CALL_BATCH {
            let plan = ir.batches[CALL_BATCH-op.c];
            // A shorter invocation must not retain an unused suffix.
            w_local_get(b, T2); w_i32_wrap_i64(b); w_local_tee(b, S0); w_i32_load(b, 0);
            w_i32_const(b, OK_BATCH); w_i32_eq(b); w_if(b, WT_VOID);
                w_local_get(b, S0); w_i32_load(b, 28); w_i32_const(b, 0); w_i32_store(b, BATCH_LINK);
            w_end(b);
            cg_fast_guard(b, rt, plan.callback, T2+1, S0, S2, true);
            w_local_get(b, T2); w_call(b, rt.fn_batch_iterator); w_i32_and(b);
            w_i32_eqz(b); w_if(b, WT_VOID);
                w_local_get(b, T2); w_call(b, rt.fn_batch_publish);
            w_end(b);
        }
        let arrow = op.c >= CALL_BORROW_ARROW;
        let arg = T2 + op.c - (if arrow { CALL_BORROW_ARROW } else { CALL_BORROW });
        if op.c >= CALL_BORROW {
            w_local_get(b, arg); w_i32_wrap_i64(b); w_global_set(b, rt.g_borrowed);
        }
        cg_fast_arguments(b, rt, op, S1, T1);
        if adapter && op.c == 0 { w_return_call(b, rt.js_fast_funcs[hint_fid]); }
        else { w_call(b, rt.js_fast_funcs[hint_fid]); }
        if op.c <= CALL_BATCH {
            // A normal return with uninterrupted ownership releases
            // the entire previous batch to this one allocation site.
            w_global_get(b, rt.g_batch_owner); w_local_get(b, T2); w_i32_wrap_i64(b); w_i32_eq(b);
            w_if(b, WT_VOID);
                w_local_get(b, T2); w_i32_wrap_i64(b); w_global_set(b, rt.g_batch_spare);
                w_i32_const(b, 2*(CALL_BATCH-op.c)+1); w_global_set(b, rt.g_batch_owner);
            w_else(b);
                // A legacy callback argument may have published a single
                // record. Remove the private links before leaving the call.
                w_local_get(b, T2); w_call(b, rt.fn_batch_publish);
            w_end(b);
        }
        if op.c >= CALL_BORROW {
            // Only the same uninterrupted borrow may be reused.
            // Never put a mismatched or throwing call in the cache.
            w_global_get(b, rt.g_borrowed);
            w_local_get(b, arg); w_i32_wrap_i64(b); w_i32_eq(b);
            w_if(b, WT_VOID);
                w_global_get(b, rt.g_borrowed); w_global_set(b, if arrow { rt.g_spare_arrow } else { rt.g_spare_record });
                w_publish_argument(b, rt);
            w_end(b);
        }
    w_else(b);
        if op.c <= CALL_BATCH { w_local_get(b, T2); w_call(b, rt.fn_batch_publish); }
        cg_arg_window(b, rt, argc); w_local_set(b, S0);
        for ak in argc {
            w_local_get(b, S0); w_local_get(b, T2 + ak); w_i64_store(b, ak * 8);
        }
        if argc > 0 {
            w_local_get(b, S0); w_i32_const(b, argc * 8); w_i32_add(b); w_global_set(b, rt.g_arg_sp);
        }
        w_local_get(b, T0); w_local_get(b, T1); w_local_get(b, S0); w_i32_const(b, argc); cg_primitive(b, rt, JS_UNDEF);
        w_call(b, rt.fn_call);
        if argc > 0 {
            w_local_set(b, T2);
            w_local_get(b, S0); w_global_set(b, rt.g_arg_sp);
            w_local_get(b, T2);
        }
    w_end(b);
}

// Repeated calls with the same target, arity and ownership proof share
// one guard and fallback. Keep recursive calls inline.
fn cg_guarded_adapter(wm: WasmModule&, rt: RtPlan&, ir: const IrModule&, op: IrOp) -> i64 {
    let site = rt.guards[op.b];
    if site.count < 2 || site.argc != op.a || site.mode != op.c { return -1; }
    if site.id >= 0 { return site.id; }
    let params: u8[6] = [WT_I64, WT_I64, WT_I64, WT_I64, WT_I64, WT_I64];
    let result: u8[1] = [WT_I64];
    let ty = wm_add_type(wm, params[0..op.a+2], result[..]);
    let id = wm_reserve_func(wm, ty);
    var b: u8[>..] = [];
    cg_guarded_call(b, rt, ir, op, op.a+2, 0, true, -1);
    wm_set_func_body(wm, id, 3, 0, 0, b[..]);
    rt.guards[op.b].id = id;
    return id;
}

// Emit generic ty_js_fn forwarding stub for a fast-entry function `fid`.
fn cg_emit_fast_stub(wm: WasmModule&, rt: const RtPlan&, fid: i64, fast_k: i64) {
    var b: u8[>..] = [];
    // Params: 0=env(i32), 1=this(i64), 2=argv(i32), 3=argc(i32), 4=new_target(i64)
    w_local_get(b, 0);
    w_local_get(b, 1);
    for k in fast_k {
        w_i32_const(b, k);
        w_local_get(b, 3);
        w_i32_lt_u(b);
        w_if(b, WT_I64);
            w_local_get(b, 2);
            w_i64_load(b, k * 8);
        w_else(b);
            cg_primitive(b, rt, JS_UNDEF);
        w_end(b);
    }
    w_return_call(b, rt.js_fast_funcs[fid]);
    wm_set_func_body(wm, rt.js_wasm_funcs[fid], 0, 0, 0, b[..]);
}

// A cell holds one JS value. Its address is stored in an i64 JS local.
fn cg_new_cell(wm: WasmModule&, rt: const RtPlan&) -> i64 {
    let id = wm_reserve_func(wm, rt.ty_i64_i64);
    var b: u8[>..] = [];
    w_i32_const(b, 8); w_call(b, rt.fn_alloc); w_local_tee(b, 1);
    w_local_get(b, 0); w_i64_store(b, 0);
    w_local_get(b, 1); w_i64_extend_i32_u(b);
    wm_set_func_body(wm, id, 1, 0, 0, b[..]);
    return id;
}

// Share allocation and stores across sites of the same width. Pass cell
// addresses, never their contents. Each invocation gets a fresh vector.
const CAPTURE_LIMIT: i64 = 12;

fn cg_capture_helper(wm: WasmModule&, rt: const RtPlan&, count: i64) -> i64 {
    var params: u8[>..] = [];
    params.resize(count, WT_I32);
    let result: u8[1] = [WT_I32];
    let id = wm_reserve_func(wm, wm_add_type(wm, params[..], result[..]));
    var b: u8[>..] = [];
    w_i32_const(b, count * 4); w_call(b, rt.fn_alloc); w_local_set(b, count);
    for j in count {
        w_local_get(b, count); w_local_get(b, j); w_i32_store(b, j * 4);
    }
    w_local_get(b, count);
    wm_set_func_body(wm, id, 1, 0, 0, b[..]);
    return id;
}

fn cg_capture_width(rt: const RtPlan&, tf: const IrFunc&, op: IrOp) -> i64 {
    if op.b != 0 || tf.mapped_args || tf.field_key_count != 0 ||
       ((tf.flags & FN_EXPR) != 0 && tf.name_atom >= 0) ||
       tf.upval_len < 2 || tf.upval_len > CAPTURE_LIMIT || rt.capture_bytes[tf.id] != tf.upval_len * 4 { return 0; }
    return tf.upval_len;
}

// A single cell, function or environment pointer can serve as the
// environment itself. Forward the same word through nested closures.
fn cg_capture_word(b: u8[>..]&, rt: const RtPlan&, f: const IrFunc&, index: i64) {
    w_local_get(b, 0);
    if !rt.direct_capture[f.id] { w_i32_load(b, rt.capture_offsets[f.upval_start+index]); }
}

// Bind this after Construct returns, before running instance fields.
// A second super still invokes the base constructor before failing.
fn cg_bind_super(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&, f: const IrFunc&, base: i64, tmp: i64) {
    if f.super_this_uv >= 0 {
        cg_capture_word(b, rt, f, f.super_this_uv); w_i64_load(b, 0);
    } else if f.this_cell >= 0 {
        w_local_get(b, base + f.this_cell); w_i32_wrap_i64(b); w_i64_load(b, 0);
    } else if f.derived_this >= 0 { w_local_get(b, base + f.derived_this); }
    else { return; }
    cg_primitive(b, rt, JS_TDZ); w_i64_ne(b);
    w_if(b, WT_VOID);
        w_i32_const(b, 2); w_push_static_str(b, wm, rt, m, "Super constructor already called"); w_call(b, rt.fn_throw_err);
    w_end(b);
    if f.super_this_uv >= 0 || f.this_cell >= 0 {
        w_local_tee(b, tmp);
        if f.super_this_uv >= 0 { cg_capture_word(b, rt, f, f.super_this_uv); }
        else { w_local_get(b, base + f.this_cell); w_i32_wrap_i64(b); }
        w_local_get(b, tmp); w_i64_store(b, 0);
    }
}

// SetFunctionName for computed methods and public accessor pairs.
// Keys have already undergone ToPropertyKey. Symbol descriptions are
// internal data and must not invoke a user-supplied description getter.
fn cg_method_name(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&, key: i64, method: i64, tmp: i64, prefix: const u8[:]) {
    w_local_get(b, method); w_i32_wrap_i64(b); w_push_static_str_atom(b, wm, rt, m, ATOM_NAME);
    if prefix.len > 0 { w_push_static_str(b, wm, rt, m, prefix); }
    w_has_tag_local(b, key, TAG_SYM);
    w_if(b, WT_I64);
        w_global_get(b, rt.g_sym_desc); w_local_get(b, key); w_call(b, rt.fn_prop_find_own); w_i64_load(b, 8); w_local_set(b, tmp);
        w_has_tag_local(b, tmp, TAG_STR);
        w_if(b, WT_I64);
            w_push_static_str(b, wm, rt, m, "["); w_local_get(b, tmp); w_call(b, rt.fn_str_concat);
            w_push_static_str(b, wm, rt, m, "]"); w_call(b, rt.fn_str_concat);
        w_else(b); w_push_static_str(b, wm, rt, m, ""); w_end(b);
    w_else(b); w_local_get(b, key); w_end(b);
    if prefix.len > 0 { w_call(b, rt.fn_str_concat); }
    w_i32_const(b, PDF_CONFIG); w_call(b, rt.fn_prop_def_raw);
}

fn cg_key(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: const Model&, f: const IrFunc&, key: i64, base: i64) {
    if key < PRIVATE_KEY { w_push_static_str_atom(b, wm, rt, m, key); return; }
    let index = (key & (PRIVATE_KEY - 1)) >> 1;
    if (key & 1) != 0 {
        cg_capture_word(b, rt, f, index); w_i64_extend_i32_u(b);
    } else { w_local_get(b, base + index); }
    let offset = (key >> 33) * 8;
    if offset > 0 { w_i64_const(b, offset); w_i64_add(b); }
    w_i64_const(b, TAG_SYM | PRIVATE_KEY); w_i64_or(b);
}

// Reserve entries for every byte, including non-ASCII input. Only
// nonzero pointers need to be serialized into the module. Follow the
// 1024-byte pointer table with a 4-byte metadata word:
//   +1024: single_byte + 1 when exactly one byte is mapped, else 0.
fn cg_replace_map(wm: WasmModule&, rt: RtPlan&, m: const Model&, ir: const IrModule&, start: i64) -> i64 {
    let addr = rt_align8(rt.data_end);
    rt.data_end = addr + 256 * 4 + 8;
    var i = start;
    var count: i64 = 0;
    var only_byte: i64 = -1;
    var data: u8[>..] = [];
    while ir.replacements[i].byte >= 0 {
        let entry = ir.replacements[i];
        let ptr = rt_static_str_atom(wm, rt, m, entry.atom);
        data.clear();
        for j in 4 { data.push(((ptr >> (8 * j)) & 255) as! u8); }
        wm_add_data(wm, addr + entry.byte * 4, data[..]);
        count += 1;
        only_byte = entry.byte;
        i += 1;
    }
    if count == 1 {
        data.clear();
        let single_meta = only_byte + 1;
        for j in 4 { data.push(((single_meta >> (8 * j)) & 255) as! u8); }
        wm_add_data(wm, addr + 256 * 4, data[..]);
    }
    return addr;
}

// Only immutable primitives live in the data segment. Nested row
// objects and their writable element storage are allocated on each run.
fn cg_literal_data(wm: WasmModule&, rt: RtPlan&, m: Model&, ir: const IrModule&, op: IrOp) -> i64 {
    var bytes: u8[>..] = [];
    let count = if op.c == 0 { op.b } else { op.b * op.c };
    for i in count {
        let v = ir.literals[op.a + i];
        var bits = JS_HOLE;
        if v.code == IR_NUM { bits = if v.num != v.num { CANON_NAN } else { binary::bits_of_f64(v.num) as! i64 }; }
        else if v.code == IR_STR { bits = TAG_STR | rt_static_str_atom(wm, rt, m, v.atom); }
        else if v.code == IR_BOOL { bits = if v.atom == 0 { JS_FALSE } else { JS_TRUE }; }
        else if v.code == IR_NULL { bits = JS_NULL; }
        for j in 8 { bytes.push(((bits >> (j * 8)) & 255) as! u8); }
    }
    let addr = rt_align8(rt.data_end);
    wm_add_data(wm, addr, bytes[..]);
    rt.data_end = addr + bytes.len;
    return addr;
}

// Intern ordered literal keys once per module. The first two words and
// the key vector match the ordinary JSON key snapshot. The second word
// points at prequoted key tokens when all names are safe for that path.
fn cg_record_shapes(wm: WasmModule&, rt: RtPlan&, m: Model&, ir: const IrModule&) {
    if ir.record_keys.len == 0 { return; }
    rt.record_shapes.resize(ir.record_keys.len, 0);
    rt.field_shapes.resize(m.atoms.len, 0);
    rt.field_offsets.resize(m.atoms.len, 0);
    var size: i64 = 16;
    while size < ir.record_keys.len * 2 { size *= 2; }
    var buckets: i64[>..] = [];
    buckets.resize(size, -1);
    for pos in ir.ops.len {
        let op = ir.ops[pos];
        if (op.code != IR_NEW_OBJ && op.code != IR_RECORD_PAIR && op.code != IR_RECORD_CHILD && op.code != IR_PROJECT_OBJ) || op.c == 0 { continue; }
        var hash = op.c;
        for i in op.c { hash = (hash * 31 + ir.record_keys[op.b+i]) & (size - 1); }
        while buckets[hash] >= 0 {
            let prev = ir.ops[buckets[hash]];
            var same = prev.c == op.c;
            if same {
                for i in op.c {
                    if ir.record_keys[prev.b+i] != ir.record_keys[op.b+i] { same = false; break; }
                }
            }
            if same { rt.record_shapes[op.b] = rt.record_shapes[prev.b]; break; }
            hash = (hash + 1) & (size - 1);
        }
        if rt.record_shapes[op.b] != 0 { continue; }
        buckets[hash] = pos;
        // Long, escaped and possible array-index keys use the generic
        // serializer. A nonzero token pointer also certifies that a
        // lookup for toJSON must start at the prototype.
        var tokens = true;
        for i in op.c {
            let name = model_atom_bytes(m, ir.record_keys[op.b+i]);
            if name == "toJSON" || name.len > 80 { tokens = false; }
            if name.len > 0 && name[0] >= '0' && name[0] <= '9' { tokens = false; }
            for ch in name {
                if ch < 32 || ch >= 127 || ch == 34 || ch == 92 { tokens = false; break; }
            }
        }
        var bytes: u8[>..] = [];
        bytes.resize(8 + op.c * (if tokens { 16 } else { 8 }), 0);
        // The allocator reads a little-endian u32, including for
        // escaping shapes with more than 255 fields.
        for j in 4 { bytes[j] = ((op.c >> (8*j)) & 255) as! u8; }
        for i in op.c {
            let atom = ir.record_keys[op.b+i];
            let key = TAG_STR | rt_static_str_atom(wm, rt, m, atom);
            for j in 8 { bytes[8 + i*8 + j] = ((key >> (8*j)) & 255) as! u8; }
            if tokens {
                var text: u8[>..] = [];
                text.push(34); text.append(model_atom_bytes(m, atom)); text.push(34); text.push(58);
                let token = TAG_STR | rt_static_str(wm, rt, m, text[..]);
                for j in 8 { bytes[8 + (op.c+i)*8 + j] = ((token >> (8*j)) & 255) as! u8; }
            }
        }
        // The word before each shared shape holds an optional size hint.
        let addr = rt_align8(rt.data_end + (if ir.guard_stringify { 4 } else { 0 }));
        if tokens {
            let start = addr + 8 + op.c*8;
            for j in 4 { bytes[4+j] = ((start >> (8*j)) & 255) as! u8; }
        }
        wm_add_data(wm, addr, bytes[..]);
        rt.data_end = addr + bytes.len;
        rt.record_shapes[op.b] = addr;
        for i in op.c {
            let atom = ir.record_keys[op.b+i];
            // Distinguish a unique layout from a common offset across
            // layouts. Conflicting offsets retain the dynamic slot cache.
            if rt.field_shapes[atom] == 0 {
                rt.field_shapes[atom] = addr;
                rt.field_offsets[atom] = RECORD_VALUE_OFFSET + i * 8;
            } else {
                rt.field_shapes[atom] = -1;
                if rt.field_offsets[atom] != RECORD_VALUE_OFFSET + i * 8 { rt.field_offsets[atom] = 0; }
            }
        }
    }
}

// Open a result block for a guarded load or store. The caller emits
// the generic operation on a miss and closes the block. The exact flag
// check excludes frozen and sealed objects, including after RHS evaluation.
fn cg_record_access(b: u8[>..]&, rt: const RtPlan&, ir: const IrModule&, op: IrOp, receiver: i64, value: i64, ptr: i64, write: bool) -> bool {
    let atom = op.a;
    if atom < 0 || atom >= rt.field_shapes.len { return false; }
    var shape = rt.field_shapes[atom];
    var offset = rt.field_offsets[atom];
    let hint = if write { -op.c } else { op.b };
    if hint >= PROP_RECORD && shape < 0 {
        let literal = ir.ops[hint - PROP_RECORD];
        for i in literal.c {
            if ir.record_keys[literal.b+i] != atom { continue; }
            shape = rt.record_shapes[literal.b];
            offset = RECORD_VALUE_OFFSET + i * 8;
            break;
        }
    }
    if offset == 0 { return false; }
    if !write { w_local_set(b, receiver); }
    w_block(b, WT_I64); w_block(b, WT_VOID);
        w_has_tag_local(b, receiver, TAG_OBJ); w_i32_eqz(b); w_br_if(b, 0);
        w_local_get(b, receiver); w_i32_wrap_i64(b); w_local_tee(b, ptr);
        if shape > 0 {
            w_i64_load(b, 20);
            w_i64_const(b, (shape << 32) | OF_RECORD); w_i64_ne(b); w_br_if(b, 0);
        } else {
            // Different shapes agree on this offset. Check the actual
            // slot since an unrelated record may reach the same site.
            w_i32_load(b, 20); w_i32_const(b, OF_RECORD); w_i32_ne(b); w_br_if(b, 0);
            let slot = (offset - RECORD_VALUE_OFFSET) / 8;
            if slot > 0 {
                w_local_get(b, ptr); w_i32_load(b, 12); w_i32_const(b, slot); w_i32_le_u(b); w_br_if(b, 0);
            }
            w_local_get(b, ptr); w_i32_load(b, 24); w_i64_load(b, 8 + slot * 8);
            w_i64_const(b, TAG_STR | rt.atom_ptr[atom]); w_i64_ne(b); w_br_if(b, 0);
        }
        w_local_get(b, ptr);
        if write {
            w_local_get(b, value); w_i64_store(b, offset); w_local_get(b, value);
        } else { w_i64_load(b, offset); }
        w_br(b, 1);
    w_end(b);
    if !write { w_local_get(b, receiver); }
    return true;
}

fn cg_trace_enter(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&, name: i64, legacy: bool, marker: i64) {
    // Stop ordinary recursion while there is space to construct and
    // catch a JS RangeError. Tail transfers release their frame first.
    w_global_get(b, rt.g_trace_depth); w_i32_const(b, 1024); w_i32_ge_u(b);
    w_if(b, WT_VOID);
        w_i32_const(b, 3); w_push_static_str(b, wm, rt, m, "Maximum call stack size exceeded"); w_call(b, rt.fn_throw_err);
    w_end(b);
    // A JS frame is active only while this compiled entry is running.
    // The outer handler restores depth on abrupt exits, including calls
    // caught by runtime helpers rather than a JS catch statement.
    w_global_get(b, rt.g_trace_depth); w_i32_const(b, TRACE_FRAMES); w_i32_lt_u(b);
    w_if(b, WT_VOID);
        w_global_get(b, rt.g_trace_depth); w_i32_const(b, 2); w_i32_shl(b);
        if name < 0 { w_local_get(b, 0); }
        else { w_i32_const(b, name); }
        w_i32_store(b, rt.trace_base);
        if !legacy && rt.fn_active_function >= 0 {
            // Hide strict callers and resumable or synthetic frames.
            w_global_get(b, rt.g_trace_depth); w_i32_const(b, ACTIVE_FRAME_SIZE); w_i32_mul(b);
            // Eval is not a function call. Mark its synthetic frame so
            // caller reflection skips it without bypassing strict code.
            w_i32_const(b, marker);
            w_i32_store(b, rt.frames_base);
        }
    w_end(b);
    w_global_get(b, rt.g_trace_depth); w_i32_const(b, 1); w_i32_add(b); w_global_set(b, rt.g_trace_depth);
}

// Compile one IrFunc into a Wasm function body (either generic `ty_js_fn` or direct fast-entry).
// Verify the actual instruction stream before allowing execution without
// a pressure check. Reject unknown instructions, calls, throws, memory,
// tables, globals and trapping conversions. Skip each immediate in full.
fn cg_scalar_only(code: const u8[:]) -> bool {
    var i: i64 = 0;
    while i < code.len {
        let c = code[i];
        i += 1;
        if c == 2 || c == 3 || c == 4 {
            if i == code.len || (code[i] != WT_VOID && code[i] != WT_I64) { return false; }
            i += 1;
        } else if c == 0x0C || c == 0x0D || (c >= 0x20 && c <= 0x22) || c == 0x41 || c == 0x42 {
            while i < code.len && code[i] >= 128 { i += 1; }
            i += 1;
        } else if c == 0x44 { i += 8; }
        else if c == 0xFC && i < code.len && code[i] == 2 { i += 1; }
        else if c == 5 || c == 11 || c == 0x1A || c == 0x45 || c == 0x52 || c == 0x54 ||
                (c >= 0x61 && c <= 0x66) || (c >= 0x71 && c <= 0x76) || c == 0x9A ||
                (c >= 0xA0 && c <= 0xA3) || c == 0xB7 || c == 0xBD || c == 0xBF { continue; }
        else { return false; }
    }
    return i == code.len;
}

fn cg_number_segment(b: u8[>..]&, ir: const IrModule&, start: i64, end: i64, base: i64, bits: bool) {
    for j in end-start {
        let op = ir.ops[start+j];
        let c = op.code;
        if c == IR_LOCAL_GET { w_local_get(b, base + op.a); }
        else if c == IR_LOCAL_SET { w_local_set(b, base + op.a); }
        else if c == IR_LOCAL_TEE { w_local_tee(b, base + op.a); }
        else if c == IR_NUM {
            if bits { w_i32_const(b, op.num as! i64); }
            else { w_f64_const(b, op.num); }
        } else if c == IR_POP { w_drop(b); }
        else if c == IR_NEG { w_f64_neg(b); }
        else if c == IR_INC_VAL { w_f64_const(b, 1.0); w_f64_add(b); }
        else if c == IR_DEC_VAL { w_f64_const(b, 1.0); w_f64_sub(b); }
        else if c == IR_ADD { w_f64_add(b); }
        else if c == IR_SUB { w_f64_sub(b); }
        else if c == IR_MUL { w_f64_mul(b); }
        else if c == IR_DIV { w_f64_div(b); }
        else if c == IR_SHL { w_i32_shl(b); }
        else if c == IR_SAR { w_i32_shr_s(b); }
        else if c == IR_SHR { w_i32_shr_u(b); }
        else if c == IR_BAND { w_i32_and(b); }
        else if c == IR_BOR { w_i32_or(b); }
        else if c == IR_BXOR { w_i32_xor(b); }
        else if c == IR_LT { w_f64_lt(b); }
        else if c == IR_LE { w_f64_le(b); }
        else if c == IR_GT { w_f64_gt(b); }
        else if c == IR_GE { w_f64_ge(b); }
        else if c != IR_POS && c != IR_TO_NUM && c != IR_CHECK_TDZ && c != IR_NOP {
            // Force rejection by cg_scalar_only if the planner is extended.
            w_unreachable(b);
        }
    }
}

fn cg_number_loop(b: u8[>..]&, ir: const IrModule&, at: i64, p: NumberLoop, js: i64, ints: i64, floats: i64,
                  owner_base: i64, owners: const i64[:]) {
    w_block(b, WT_VOID);
    for j in 16 {
        let mask = 1 << j;
        if (p.inputs & mask) == 0 { continue; }
        w_is_num_local(b, js+j); w_i32_eqz(b); w_br_if(b, 0);
        w_local_get(b, js+j); w_f64_reinterpret_i64(b);
        if (p.bits & mask) != 0 {
            // Exact roundtrip excludes -0, fractions and unsigned overflow.
            w_i32_trunc_sat_f64_s(b); w_local_tee(b, ints+j);
            w_f64_convert_i32_s(b); w_i64_reinterpret_f64(b);
            w_local_get(b, js+j); w_i64_ne(b); w_br_if(b, 0);
        } else { w_local_set(b, floats+j); }
    }
    cg_number_segment(b, ir, at+1, p.test+1, floats, false);
    w_i32_eqz(b); w_br_if(b, 1); // zero trips leave every JS slot untouched
    w_loop(b, WT_VOID);
        cg_number_segment(b, ir, p.test+5, p.body_end, if p.bits != 0 { ints } else { floats }, p.bits != 0);
        cg_number_segment(b, ir, p.body_end+1, p.latch, floats, false);
        cg_number_segment(b, ir, at+1, p.test+1, floats, false);
        w_br_if(b, 0);
    w_end(b);
    for j in 16 {
        if (p.writes & (1 << j)) == 0 { continue; }
        if (p.bits & (1 << j)) != 0 {
            w_local_get(b, ints+j); w_f64_convert_i32_s(b); w_i64_reinterpret_f64(b);
        } else {
            w_local_get(b, floats+j); cg_inline_box_f64(b, floats-1);
        }
        w_local_set(b, js+j);
        if owners.len > 0 && owners[j] >= 0 {
            w_i32_const(b, 0); w_local_set(b, owner_base + owners[j]);
        }
    }
    w_br(b, 1); // successful clone skips the original loop
    w_end(b);
}

fn cg_cyclic_read(b: u8[>..]&, rt: RtPlan&, ir: const IrModule&, f: IrFunc, at: i64, p: NumberLoop,
                  js: i64, index: i64, rows: i64, acc: i64, owner_base: i64, owners: const i64[:]) {
    let counter = ir.ops[at+1].a;
    let sum = ir.ops[p.test+5].a;
    let period = max(p.row_mask, p.key_mask)+1;
    w_block(b, WT_VOID);
    w_local_get(b, js+counter); w_i64_const(b, 0); w_i64_ne(b); w_br_if(b, 0);
    w_is_num_local(b, js+sum); w_i32_eqz(b); w_br_if(b, 0);
    let sources: i64[2] = [p.rows, p.keys];
    for j in sources.len {
        let op = ir.ops[sources[j]];
        if op.code == IR_LOCAL_GET { w_local_get(b, js+op.a); }
        else if ir.capture_modes[f.upval_start+op.a] == CAP_VALUE {
            w_local_get(b, 0); w_i64_load(b, rt.capture_offsets[f.upval_start+op.a]);
        } else {
            cg_capture_word(b, rt, f, op.a); w_i64_load(b, 0);
        }
        w_local_set(b, rows+j);
    }

    // Only Numbers enter this per-instance buffer. No probe allocates or
    // reenters JS, so all sites can share it. A miss leaves JS locals intact.
    if rt.cyclic_scratch == 0 {
        rt.cyclic_scratch = rt_align8(rt.data_end);
        rt.data_end = rt.cyclic_scratch + MAX_CYCLE*8;
    }
    w_i32_const(b, 0); w_local_set(b, index);
    w_loop(b, WT_VOID);
        w_local_get(b, index); w_i32_const(b, 3); w_i32_shl(b);
        w_project_read(b, rt, rows, rows+1, index, p.row_mask, p.key_mask, index+1, rows+2, index+2);
        w_i64_store(b, rt.cyclic_scratch);
        w_local_get(b, index); w_i32_const(b, 1); w_i32_add(b); w_local_tee(b, index);
        w_i32_const(b, period); w_i32_lt_u(b); w_br_if(b, 0);
    w_end(b);

    // Replay each addition in source order, including the last partial
    // cycle. Summing a cycle once and multiplying would change rounding.
    w_local_get(b, js+sum); w_f64_reinterpret_i64(b); w_local_set(b, acc);
    w_i32_const(b, p.trips / period); w_local_set(b, index);
    w_loop(b, WT_VOID);
        w_local_get(b, acc);
        for j in period {
            w_i32_const(b, 0); w_f64_load(b, rt.cyclic_scratch+8*j); w_f64_add(b);
        }
        w_local_set(b, acc);
        w_local_get(b, index); w_i32_const(b, 1); w_i32_sub(b); w_local_tee(b, index); w_br_if(b, 0);
    w_end(b);
    w_local_get(b, acc);
    for j in p.trips % period {
        w_i32_const(b, 0); w_f64_load(b, rt.cyclic_scratch+8*j); w_f64_add(b);
    }
    cg_inline_box_f64(b, acc); w_local_set(b, js+sum);
    w_f64_const(b, p.trips as! f64); w_i64_reinterpret_f64(b); w_local_set(b, js+counter);
    if owners.len > 0 {
        for slot in [sum, counter] {
            if owners[slot] >= 0 { w_i32_const(b, 0); w_local_set(b, owner_base+owners[slot]); }
        }
    }
    w_br(b, 1);
    w_end(b);
}

fn cg_loop_report(p: NumberLoop, func: i64, offset: i64, size: i64, reason: i64) {
    var out: u8[>..] = [];
    let scope = if p.trips > 0 { "cyclic-read" } else { "guarded-for" };
    format(out, "{\"scope\":\"", scope, "\",\"start\":", p.start, ",\"end\":", p.end);
    format(out, ",\"function\":", func, ",\"offset\":", offset, ",\"bytes\":", size);
    if size > 0 {
        out.append(",\"allocation\":\"none\",\"collection\":\"none\",\"fallback\":\"generic\"");
    } else {
        out.append(",\"blocker\":\"");
        if reason == -1 { out.append("control flow or 96-op budget"); }
        else if reason == -2 { out.append("local budget"); }
        else if reason == -3 { out.append("suspension"); }
        else if reason == -4 { out.append("byte budget"); }
        else if reason == -5 { out.append("uncertified instruction"); }
        else { out.append(ir_op_name(reason)); }
        out.append("\"");
    }
    out.append("}\n");
    write_stderr(out[..]);
}

fn cg_literal_size(fields: i64) -> i64 {
    return RECORD_VALUE_OFFSET + (if fields > 0 { 8*(fields+1) } else { 0 });
}

fn cg_init_record(b: u8[>..]&, rt: const RtPlan&, op: IrOp, ptr: i64) {
    w_local_get(b, ptr); w_global_get(b, rt.g_obj_proto); w_i32_store(b, 4);
    if op.c > 0 {
        w_local_get(b, ptr); w_i32_const(b, op.c); w_i32_store(b, 12);
        w_local_get(b, ptr); w_i32_const(b, op.c+1); w_i32_store(b, 16);
        w_local_get(b, ptr); w_i32_const(b, OF_RECORD); w_i32_store(b, 20);
        w_local_get(b, ptr); w_i32_const(b, rt.record_shapes[op.b]); w_i32_store(b, 24);
    }
}

fn cg_batch_start(b: u8[>..]&, rt: const RtPlan&, op: IrOp, S0: i64) {
    // Only an idle checkout of this exact site has matching
    // record shapes. Reentry gets an independent sentinel.
    w_block(b, WT_VOID);
        w_global_get(b, rt.g_batch_owner); w_i32_const(b, 2*op.b-1); w_i32_eq(b);
        w_if(b, WT_VOID);
            w_global_get(b, rt.g_batch_spare); w_local_tee(b, S0);
            w_i32_load(b, 4); w_global_get(b, rt.g_arr_proto); w_i32_eq(b); w_br_if(b, 1);
        w_end(b);
        w_i32_const(b, 48); w_call(b, rt.fn_alloc); w_local_set(b, S0);
        w_local_get(b, S0); w_i32_const(b, OK_BATCH); w_i32_store(b, 0);
        w_local_get(b, S0); w_global_get(b, rt.g_arr_proto); w_i32_store(b, 4);
    w_end(b);
    w_local_get(b, S0); w_global_set(b, rt.g_batch_owner);
    w_i32_const(b, 0); w_global_set(b, rt.g_batch_spare);
    w_local_get(b, S0); w_i32_const(b, 0); w_i32_store(b, 24);
    w_local_get(b, S0); w_local_get(b, S0); w_i32_store(b, 28);
    w_local_get(b, S0); w_i64_extend_i32_u(b); w_i64_const(b, TAG_ARR); w_i64_or(b);
}

// Reuse a pair only while its batch is private. After publication every
// iteration allocates independent records for the ordinary call.
fn cg_batch_pair(b: u8[>..]&, rt: const RtPlan&, ir: const IrModule&, op: IrOp, js_loc_base: i64,
                 S0: i64, S1: i64, S2: i64) {
    let batch = ir.batches[-1-op.a];
    w_block(b, WT_VOID); w_block(b, WT_VOID);
        w_local_get(b, js_loc_base + batch.array); w_i32_wrap_i64(b); w_local_tee(b, S1);
        w_i32_load(b, 0); w_i32_const(b, OK_BATCH); w_i32_ne(b); w_br_if(b, 0);
        w_local_get(b, S1); w_i32_load(b, 28); w_i32_load(b, BATCH_LINK);
        w_local_tee(b, S0); w_br_if(b, 1);
    w_end(b);
        // The initializer overwrites every field. The shape
        // and prototype are invariant across private checkouts.
        let child = ir.ops[batch.child];
        w_alloc_pair(b, rt, cg_literal_size(op.c), cg_literal_size(child.c), S0);
        cg_init_record(b, rt, op, S0);
        w_local_get(b, S0); w_i32_const(b, cg_literal_size(op.c)+8); w_i32_add(b); w_local_set(b, S2);
        cg_init_record(b, rt, child, S2);
        // Link a new node before initialization. Only the
        // subsequent successful push commits it to the count.
        w_local_get(b, S1); w_i32_load(b, 0); w_i32_const(b, OK_BATCH); w_i32_eq(b);
        w_if(b, WT_VOID);
            w_local_get(b, S1); w_i32_load(b, 28); w_local_get(b, S0); w_i32_store(b, BATCH_LINK);
        w_end(b);
    w_end(b);
}

// A published batch continues through ordinary IteratorStepValue at the
// next index. Keep the actual iterator live for abrupt completion.
fn cg_iter_step(b: u8[>..]&, rt: const RtPlan&, op: IrOp, js_loc_base: i64, S0: i64, T0: i64) {
    let T1 = T0+1;
    let S1 = S0+1;
    let S2 = S0+2;
    if op.c == 1 {
        w_local_set(b, T1); w_local_set(b, T0);
        w_block(b, WT_I32); w_block(b, WT_VOID);
            w_local_get(b, js_loc_base + op.b); w_i32_wrap_i64(b); w_local_tee(b, S0); w_i32_eqz(b); w_br_if(b, 0);
            w_local_get(b, S0); w_i32_load(b, 0); w_i32_const(b, OK_BATCH); w_i32_ne(b); w_br_if(b, 0);
            w_local_get(b, T1); w_i32_wrap_i64(b); w_local_tee(b, S1);
            w_i32_load(b, 24); w_local_tee(b, S2); w_local_get(b, S0); w_i32_load(b, 24); w_i32_ge_u(b);
            w_if(b, WT_VOID);
                w_local_get(b, S1); w_i64_const(b, JS_UNDEF); w_i64_store(b, 32);
                w_i32_const(b, 1); w_br(b, 2);
            w_end(b);
            w_local_get(b, S1); w_local_get(b, S2); w_i32_const(b, 1); w_i32_add(b); w_i32_store(b, 24);
            w_local_get(b, S0); w_local_get(b, S0); w_i32_load(b, 28);
            w_i32_load(b, BATCH_LINK); w_local_tee(b, S1); w_i32_store(b, 28);
            w_local_get(b, S1); w_i64_extend_i32_u(b); w_i64_const(b, TAG_OBJ); w_i64_or(b);
            w_local_set(b, js_loc_base + op.a);
            w_i32_const(b, 0); w_br(b, 1);
        w_end(b);
        w_local_get(b, T0); w_local_get(b, T1);
    }
    w_local_get(b, js_loc_base + op.b); w_i32_wrap_i64(b);
    w_call(b, rt.fn_iter_step); w_local_tee(b, js_loc_base + op.a);
    w_i64_const(b, JS_HOLE); w_i64_eq(b);
    if op.c == 1 { w_end(b); }
}

fn cg_split_end(b: u8[>..]&, offsets: i64, index: i64) {
    w_local_get(b, offsets);
    if index > 0 { w_i64_const(b, index*16); w_i64_shr_u(b); }
    w_i32_wrap_i64(b); w_i32_const(b, 65535); w_i32_and(b);
}

fn cg_emit_func_body(wm: WasmModule&, rt: RtPlan&, m: Model&, ir: const IrModule&, fid: i64, is_fast: bool, fast_k: i64) {
    let f = ir.funcs[fid];
    var b: u8[>..] = [];

    let is_gen = (f.flags & (FN_GEN | FN_ASYNC)) != 0;
    var plan = GenPlan {};
    if is_gen { gen_plan(plan, ir, f); }
    // Only simultaneously active try bodies need separate saved
    // stack pointers. A catch restores the pointer before any JS runs.
    var try_depth: i64 = 0;
    var try_count: i64 = 0;
    var uses_this = false;
    var checkpoint = false;
    var spills: WasmSpan[>..] = [];
    var has_region = false;
    // Each accumulator gets a private ownership bit in this activation.
    // Suspended frames use ordinary addition so no bit needs spilling.
    var owners: i64[>..] = [];
    var callback_site: i64 = -1;
    var owner_count: i64 = 0;
    var ints: i64 = 0;
    var floats: i64 = 0;
    var budget: i64 = 2048;
    for i in f.ops_len {
        let op = ir.ops[f.ops_start + i];
        let c = op.code;
        if c == IR_ITER_GUARD && op.b > 0 { callback_site = op.b; }
        if c == IR_LOOP && op.b != 0 { checkpoint = true; }
        if c == IR_LOOP && op.c > 0 {
            let p = ir.number_loops[op.c-1];
            if p.latch > 0 {
                for j in 16 {
                    if (p.used & (1 << j)) == 0 { continue; }
                    if (p.bits & (1 << j)) != 0 { ints = max(ints, j+1); }
                    else { floats = max(floats, j+1); }
                }
            } else if p.trips == 0 && ir.explain {
                cg_loop_report(p, if is_fast { rt.js_fast_funcs[fid] } else { rt.js_wasm_funcs[fid] }, -1, 0, p.blocker);
            }
        }
        if !is_gen && c == IR_ADD && op.a > 0 {
            if owners.len == 0 { owners.resize(f.local_count, -1); }
            if owners[op.a - 1] < 0 {
                owners[op.a - 1] = owner_count;
                owner_count += 1;
            }
        }
        if ir.ops[f.ops_start + i].code == IR_THIS { uses_this = true; }
        if ir.ops[f.ops_start + i].code == IR_TRY_BEGIN {
            try_depth += 1;
            if try_depth > try_count { try_count = try_depth; }
        } else if ir.ops[f.ops_start + i].code == IR_TRY_CATCH {
            try_depth -= 1;
        }
    }

    let param_count: i64 = if is_fast { 2 + fast_k } else { 5 };
    let S0: i64 = param_count + 0;
    let S1: i64 = param_count + 1;
    let S2: i64 = param_count + 2;
    let S3: i64 = param_count + 3;
    // Structured catches in a resumable body must not overwrite GEN_SP.
    let try_sp_base: i64 = if is_gen { GEN_SP + 1 } else { param_count + 6 };
    let floor = try_sp_base + try_count;
    let owner_base = floor + (if checkpoint { 1 } else { 0 });
    let callback_ok = owner_base + owner_count + ints;
    let num_i32_locals = callback_ok + (if callback_site >= 0 { 1 } else { 0 }) - param_count;
    if checkpoint {
        if rt.gc_roots == 0 {
            rt.gc_roots = rt_align8(rt.data_end);
            rt.data_end = rt.gc_roots + ir.gc_root_count * 4;
        }
        // Retain every allocation that could be held by a suspended
        // caller, including values on its opaque Wasm operand stack.
        w_global_get(b, rt.g_heap_ptr); w_local_set(b, floor);
    }

    // i64 locals start right after i32 locals:
    //   i64_base + 0..5 = scratch T0..T5
    //   i64_base + 6 .. i64_base + 6 + f.local_count - 1 = JS local slots 0..f.local_count-1
    let i64_base: i64 = param_count + num_i32_locals;
    let T0: i64 = i64_base + 0;
    let T1: i64 = i64_base + 1;
    let T2: i64 = i64_base + 2;
    let T3: i64 = i64_base + 3;
    let js_loc_base: i64 = i64_base + 6;
    let num_i64_locals: i64 = 6 + f.local_count + plan.max_depth;
    let F0: i64 = i64_base + num_i64_locals;

    let legacy = fid > 0 && !f.is_strict && (f.flags & (FN_EVAL | FN_METHOD | FN_CONSTRUCTOR | FN_GEN | FN_ASYNC | FN_ARROW)) == 0;
    let name = if fid == 0 { rt_static_str(wm, rt, m, "<script>") }
               else if f.name_atom > 0 { rt_static_str_atom(wm, rt, m, f.name_atom) }
               else { rt_static_str(wm, rt, m, "<anonymous>") };
    let marker: i64 = if (f.flags & FN_EVAL) != 0 && !f.is_strict { -1 } else { 0 };
    if rt.fn_trace_enter >= 0 && !is_fast && !legacy && marker == 0 {
        w_i32_const(b, name); w_call(b, rt.fn_trace_enter);
    } else {
        cg_trace_enter(b, wm, rt, m, name, legacy, marker);
    }
    w_block(b, WT_I64); w_try_table_catch(b, WT_VOID, rt.tag_js_exn, 0);

    if (f.flags & FN_CONSTRUCTOR) != 0 {
        w_local_get(b, 4); cg_primitive(b, rt, JS_UNDEF); w_i64_eq(b);
        w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Class constructor requires new"); w_end(b);
    }
    // Only slots that may be read before their first store need a JS
    // value on entry. Scalar replacements always have a dominating store.
    let count = if f.init_count < 0 { f.local_count } else { f.init_count };
    for j in count {
        let slot = if f.init_count < 0 { j } else { ir.init_slots[f.init_start+j] };
        cg_primitive(b, rt, JS_UNDEF);
        w_local_set(b, js_loc_base + slot);
    }

    // OrdinaryCallBindThis boxes a primitive only once per sloppy call.
    // Functions that never observe this pay no cost.
    if fid > 0 && uses_this && !f.is_strict && (f.flags & FN_ARROW) == 0 {
        w_local_get(b, 1); cg_primitive(b, rt, JS_UNDEF); w_i64_eq(b);
        w_local_get(b, 1); cg_primitive(b, rt, JS_NULL); w_i64_eq(b); w_i32_or(b);
        w_if(b, WT_VOID);
            w_global_get(b, rt.g_global_obj); w_i64_extend_i32_u(b); w_i64_const(b, TAG_OBJ); w_i64_or(b); w_local_set(b, 1);
        w_else(b);
            w_is_objlike_local(b, 1); w_i32_eqz(b);
            w_if(b, WT_VOID); w_builtin_one(b, rt, BI_OBJ_CTOR, 1, S0); w_local_set(b, 1); w_end(b);
        w_end(b);
    }
    let resume_start = b.len;
    var saves: GenSave[>..] = [];
    var try_catch_stack: i64[>..] = [];

    var replacement_end: i64 = -1;
    var split_local: i64 = -1;
    var i: i64 = 0;
    while i < f.ops_len {
        let op = ir.ops[f.ops_start + i];
        let c = op.code;
        i += 1;

        if is_gen {
            let pt = plan.points[i - 1];
            if pt.block_id >= 0 { gen_enter_block(b, rt, pt, js_loc_base + f.local_count); }
            // Resumable backedges dispatch to the block *after* IR_LOOP.
            // Only spill at an empty block entry, never across a yield.
            if checkpoint && i > 1 && pt.block_id >= 0 && pt.depth == 0 {
                let prev = ir.ops[f.ops_start + i - 2];
                if prev.code == IR_LOOP && prev.b != 0 {
                    w_gc_checkpoint(b, rt, floor, js_loc_base, f.local_count, GEN_FRAME);
                }
            }
            if pt.dispatch {
                gen_terminate(b, wm, rt, m, plan, ir, f, i - 1, js_loc_base, saves);
                continue;
            }
        }
        // Each successful replacement returns another primitive string.
        // No JS executes between pairs, so one guard covers the whole chain.
        if !is_gen && replacement_end < 0 && c == IR_LOCAL_TEE && op.b > 0 {
            let guard_fn = if op.c >= 0 && ir.replacements[op.c].replace_all { rt.fn_replace_all_guard } else { rt.fn_split_join_guard };
            w_local_tee(b, T0); w_call(b, guard_fn);
            if op.c < -1 {
                let plan = ir.splits[-2-op.c];
                split_local = js_loc_base + plan.local;
                w_if(b, WT_I64);
                    w_local_get(b, T0); w_i32_wrap_i64(b);
                    w_i32_const(b, model_atom_bytes(m, ir.ops[f.ops_start+i+2].a)[0]);
                    w_i32_const(b, plan.last); w_call(b, rt.fn_split_offsets);
                w_else(b); w_i64_const(b, 0); w_end(b);
                w_local_tee(b, T1); w_i64_const(b, 0); w_i64_ne(b);
            }
            w_if(b, WT_I64);
                if op.c < -1 {
                    w_local_get(b, T1); w_local_set(b, split_local); w_local_get(b, T0);
                } else if op.c < 0 {
                    // A literal ASCII separator cannot overlap a WTF-8 sequence.
                    // On a miss the existing immutable input is the first field.
                    let sep = ir.ops[f.ops_start + i + 2].a;
                    w_local_get(b, T0); w_i32_wrap_i64(b);
                    w_i32_const(b, rt_static_str_atom(wm, rt, m, sep));
                    w_i32_const(b, 0); w_call(b, rt.fn_str_index_of); w_local_tee(b, S0);
                    w_i32_const(b, -1); w_i32_eq(b);
                    w_if(b, WT_I64); w_local_get(b, T0);
                    w_else(b);
                        w_local_get(b, T0); w_i32_wrap_i64(b); w_i32_const(b, 0);
                        w_local_get(b, S0); w_call(b, rt.fn_str_slice);
                    w_end(b);
                } else {
                    w_local_get(b, T0);
                    w_i32_const(b, cg_replace_map(wm, rt, m, ir, op.c));
                    w_call(b, rt.fn_replace_map);
                }
                replacement_end = i - 1 + op.b;
            w_else(b);
                w_local_get(b, T0);
        }
        // An ordinary read may publish a prefix. A write may install an
        // aliased value. This also handles reads and writes inside the RHS.
        if owners.len > 0 && ((c == IR_LOCAL_GET || c == IR_LOCAL_SET) && op.b == 0 ||
           c == IR_LOCAL_TEE) && owners[op.a] >= 0 {
            w_i32_const(b, 0); w_local_set(b, owner_base + owners[op.a]);
        }
        if c == IR_RESUME_KIND {
            w_local_get(b, 4); w_i32_wrap_i64(b); w_i32_load(b, 32); w_i32_const(b, op.a); w_i32_eq(b);
        } else if c == IR_RESUME_VALUE {
            w_local_get(b, 4); w_i32_wrap_i64(b); w_i64_load(b, 40);
        } else if c == IR_NOP {
            // nothing
        } else if c == IR_UNDEF {
            cg_primitive(b, rt, JS_UNDEF);
        } else if c == IR_NULL {
            cg_primitive(b, rt, JS_NULL);
        } else if c == IR_BOOL {
            cg_primitive(b, rt, if op.a != 0 { JS_TRUE } else { JS_FALSE });
        } else if c == IR_NUM {
            if op.num != op.num {
                w_i64_const(b, CANON_NAN);
            } else {
                let bits: u64 = binary::bits_of_f64(op.num);
                w_i64_const(b, bits as! i64);
            }
        } else if c == IR_STR {
            cg_key(b, wm, rt, m, f, op.a, js_loc_base);
        } else if c == IR_BIGINT {
            let ptr = rt_static_str_atom(wm, rt, m, op.a);
            w_i32_const(b, ptr);
            w_call(b, rt.fn_bigint_from_str);
        } else if c == IR_REGEX {
            w_push_static_str_atom(b, wm, rt, m, op.a);
            w_push_static_str_atom(b, wm, rt, m, op.b);
            w_call(b, rt.fn_regex_new);
        } else if c == IR_TDZ_VAL {
            cg_primitive(b, rt, JS_TDZ);
        } else if c == IR_POP {
            w_drop(b);
        } else if c == IR_SWAP {
            w_local_set(b, T0); w_local_set(b, T1);
            w_local_get(b, T0); w_local_get(b, T1);
        } else if c == IR_DUP {
            w_local_tee(b, T0);
            w_local_get(b, T0);
        } else if c == IR_LOCAL_GET {
            w_local_get(b, js_loc_base + op.a);
        } else if c == IR_LOCAL_SET {
            w_local_set(b, js_loc_base + op.a);
        } else if c == IR_LOCAL_TEE {
            w_local_tee(b, js_loc_base + op.a);
        } else if c == IR_MODULE_READY {
            // The host passes a nonzero argc only when linking a new
            // realm. Create its fresh module cells without executing main.
            w_local_get(b, 3); w_if(b, WT_VOID);
                w_trace_leave(b, rt); cg_primitive(b, rt, JS_UNDEF); w_return(b);
            w_end(b);
        } else if c >= IR_MODULE_REGISTER && c <= IR_MODULE_DATA {
            emit_module_op(b, wm, rt, m, op, S1, T0);
        } else if c == IR_CELL_NEW && op.a == 0 && op.b == 0 && rt.fn_new_cell >= 0 {
            w_call(b, rt.fn_new_cell);
        } else if c == IR_CELL_NEW {
            w_local_set(b, T0);
            if op.a > 0 {
                w_module_ptr(b, rt, rt.module_cells + (op.a-1)*8);
            } else {
                w_i32_const(b, if op.b > 0 { 8 * op.b } else { 8 });
                w_call(b, rt.fn_alloc);
            }
            w_local_tee(b, S1);
            w_local_get(b, T0);
            w_i64_store(b, 0);
            w_local_get(b, S1);
            w_i64_extend_i32_u(b);
        } else if c == IR_CELL_GET {
            w_local_get(b, js_loc_base + op.a);
            w_i32_wrap_i64(b);
            w_i64_load(b, 0);
        } else if c == IR_CELL_SET {
            w_local_set(b, T0);
            w_local_get(b, js_loc_base + op.a);
            w_i32_wrap_i64(b);
            w_local_get(b, T0);
            w_i64_store(b, 0);
        } else if c == IR_UPVAL_GET {
            let mode = ir.capture_modes[f.upval_start+op.a];
            if mode == CAP_VALUE {
                w_local_get(b, 0); w_i64_load(b, rt.capture_offsets[f.upval_start+op.a]);
            } else { cg_capture_word(b, rt, f, op.a); }
            if mode == CAP_CELL { w_i64_load(b, 0); }
            else if mode != CAP_VALUE {
                w_i64_extend_i32_u(b);
                if mode == CAP_FUNCTION {
                    if rt.g_function_tag < 0 { rt.g_function_tag = wm_add_global_i64(wm, false, TAG_FN); }
                    w_global_get(b, rt.g_function_tag); w_i64_or(b);
                }
            }
        } else if c == IR_UPVAL_SET {
            w_local_set(b, T0);
            cg_capture_word(b, rt, f, op.a);
            w_local_get(b, T0);
            w_i64_store(b, 0);
        } else if c == IR_CHECK_TDZ {
            w_local_tee(b, T0);
            cg_primitive(b, rt, JS_TDZ);
            w_i64_eq(b);
            w_if(b, WT_VOID);
                w_local_get(b, T0);
                w_call(b, rt.fn_check_tdz);
                w_drop(b);
            w_end(b);
            w_local_get(b, T0);
        } else if c == IR_GLOBAL_GET {
            let slot = rt.atom_glob_cache[op.a];
            if slot.reader >= 0 { w_call(b, slot.reader); }
            else if slot.cache >= 0 {
                let key = TAG_STR | rt_static_str_atom(wm, rt, m, op.a);
                cg_global_read(b, rt, key, slot.cache, S1);
            } else {
                w_push_static_str_atom(b, wm, rt, m, op.a);
                w_call(b, rt.fn_global_get);
            }
        } else if c == IR_GLOBAL_HAS {
            if rt.g_script_scope >= 0 {
                w_global_get(b, rt.g_script_scope); w_push_static_str_atom(b, wm, rt, m, op.a); w_call(b, rt.fn_prop_find_own);
                w_if(b, WT_I64); cg_primitive(b, rt, JS_TRUE); w_else(b);
            }
            w_push_static_str_atom(b, wm, rt, m, op.a);
            w_global_get(b, rt.g_global_obj); w_i64_extend_i32_u(b); w_i64_const(b, TAG_OBJ); w_i64_or(b);
            w_call(b, rt.fn_in);
            if rt.g_script_scope >= 0 { w_end(b); }
        } else if c == IR_GLOBAL_SET {
            w_local_set(b, T0);
            w_push_static_str_atom(b, wm, rt, m, op.a);
            w_local_get(b, T0);
            w_i32_const(b, op.b);
            w_call(b, rt.fn_global_set);
        } else if c == IR_GLOBAL_DECL {
            if fid == 0 && ir.unit_count > 0 { w_local_get(b, 3); w_i32_eqz(b); w_if(b, WT_VOID); }
            w_push_static_str_atom(b, wm, rt, m, op.a);
            w_call(b, rt.fn_global_decl);
            if fid == 0 && ir.unit_count > 0 { w_end(b); }
        } else if c == IR_GLOBAL_TYPEOF {
            w_push_static_str_atom(b, wm, rt, m, op.a);
            w_call(b, rt.fn_global_typeof);
        } else if c == IR_GLOBAL_DEL {
            if rt.g_script_scope >= 0 {
                w_global_get(b, rt.g_script_scope); w_push_static_str_atom(b, wm, rt, m, op.a); w_call(b, rt.fn_prop_find_own);
                w_if(b, WT_I64); cg_primitive(b, rt, JS_FALSE); w_else(b);
            }
            w_global_get(b, rt.g_global_obj);
            w_i64_extend_i32_u(b);
            w_i64_const(b, TAG_OBJ);
            w_i64_or(b);
            w_push_static_str_atom(b, wm, rt, m, op.a);
            w_call(b, rt.fn_prop_del);
            if rt.g_script_scope >= 0 { w_end(b); }
        } else if c == IR_THIS {
            w_local_get(b, 1);
        } else if c == IR_NEW_TARGET {
            if is_gen { cg_primitive(b, rt, JS_UNDEF); }
            else { w_local_get(b, 4); }
        } else if c == IR_ARG_GET {
            if is_fast {
                w_local_get(b, 2 + op.a);
            } else {
                w_i32_const(b, op.a);
                w_local_get(b, 3);
                w_i32_lt_u(b);
                w_if(b, WT_I64);
                    w_local_get(b, 2);
                    w_i64_load(b, op.a * 8);
                w_else(b);
                    cg_primitive(b, rt, JS_UNDEF);
                w_end(b);
            }
        } else if c == IR_ARG_COUNT {
            w_local_get(b, 3);
            w_f64_convert_i32_u(b);
            w_call(b, rt.fn_box_f64);
        } else if c == IR_REST_ARR {
            let start_idx: i64 = op.a;
            w_local_get(b, 3);
            w_i32_const(b, start_idx);
            w_i32_gt_u(b);
            w_if(b, WT_I32);
                w_local_get(b, 3); w_i32_const(b, start_idx); w_i32_sub(b);
            w_else(b);
                w_i32_const(b, 0);
            w_end(b);
            w_local_tee(b, S1);
            w_call(b, rt.fn_new_arr);
            w_local_set(b, T0);
            w_i32_const(b, 0);
            w_local_set(b, S0);
            w_block(b, WT_VOID);
            w_loop(b, WT_VOID);
                w_local_get(b, S0); w_local_get(b, S1); w_i32_ge_u(b); w_br_if(b, 1);
                w_local_get(b, T0);
                w_local_get(b, 2);
                w_local_get(b, S0); w_i32_const(b, start_idx); w_i32_add(b);
                w_i32_const(b, 3); w_i32_shl(b); w_i32_add(b);
                w_i64_load(b, 0);
                w_call(b, rt.fn_arr_push);
                w_drop(b);
                w_local_get(b, S0); w_i32_const(b, 1); w_i32_add(b); w_local_set(b, S0);
                w_br(b, 0);
            w_end(b);
            w_end(b);
            w_local_get(b, T0);
        } else if c == IR_WITH_OBJECT {
            w_local_tee(b, T0); cg_primitive(b, rt, JS_NULL); w_i64_eq(b);
            w_local_get(b, T0); cg_primitive(b, rt, JS_UNDEF); w_i64_eq(b); w_i32_or(b);
            w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Invalid with receiver"); w_end(b);
            w_builtin_one(b, rt, BI_OBJ_CTOR, T0, S0);
        } else if c == IR_WITH_HAS {
            // ObjectEnvironmentRecord.HasBinding checks membership before
            // consulting Symbol.unscopables. Both may invoke user code.
            w_local_set(b, T0);
            w_push_static_str_atom(b, wm, rt, m, op.a); w_local_get(b, T0); w_call(b, rt.fn_in);
            cg_primitive(b, rt, JS_TRUE); w_i64_eq(b);
            w_if(b, WT_I32);
                w_local_get(b, T0); w_i64_const(b, TAG_SYM | SYM_UNSCOPABLES); w_call(b, rt.fn_prop_get);
                w_local_set(b, T1); w_is_objlike_local(b, T1);
                w_if(b, WT_I32);
                    w_local_get(b, T1); w_push_static_str_atom(b, wm, rt, m, op.a);
                    w_call(b, rt.fn_prop_get); w_call(b, rt.fn_to_bool); w_i32_eqz(b);
                w_else(b); w_i32_const(b, 1); w_end(b);
            w_else(b); w_i32_const(b, 0); w_end(b);
        } else if c == IR_MAP_ARG {
            w_local_set(b, T0);
            w_local_get(b, 3); w_i32_const(b, op.a); w_i32_gt_u(b);
            w_if(b, WT_VOID);
                w_local_get(b, T0); w_i32_wrap_i64(b);
                w_f64_const(b, op.a as! f64); w_call(b, rt.fn_num_to_str);
                w_call(b, rt.fn_prop_find_own);
                w_local_get(b, js_loc_base + op.b); w_i32_wrap_i64(b); w_i32_store(b, PROP_ARG_CELL);
            w_end(b);
        } else if c == IR_ARGUMENTS_OBJ {
            // Arguments exotic object: TAG_OBJ with kind=OK_ARGS (not an Array!) + indexed props + length.
            w_global_get(b, rt.g_obj_proto);
            w_call(b, rt.fn_new_obj);
            w_local_tee(b, T0);
            w_i32_wrap_i64(b);
            w_local_tee(b, S1);
            w_i32_const(b, OK_ARGS); w_i32_store(b, 0);
            if f.mapped_args {
                w_local_get(b, S1); w_push_static_str(b, wm, rt, m, "callee");
                w_local_get(b, 0); w_i64_load(b, rt.capture_bytes[f.id] + 8);
                w_i32_const(b, PDF_WRITABLE | PDF_CONFIG); w_call(b, rt.fn_prop_def_raw);
            } else {
                for j in 2 {
                    w_local_get(b, S1); w_push_static_str(b, wm, rt, m, "callee");
                    w_global_get(b, rt.g_throw_type_error); w_i64_extend_i32_u(b); w_i64_const(b, TAG_FN); w_i64_or(b);
                    w_i32_const(b, PDF_ACCESSOR | (j << 31)); w_call(b, rt.fn_prop_def_raw);
                }
            }
            w_argument_elements(b, wm, rt, m, S1, 2, 3, S0);
            w_local_get(b, T0);
        } else if c == IR_ADD {
            let owner = if !is_gen && op.a > 0 { owner_base + owners[op.a - 1] } else { -1 };
            cg_inline_arith(b, T0, T1, F0, 0, rt.fn_add, owner, rt.fn_str_append);
        } else if c == IR_SUB {
            cg_inline_arith(b, T0, T1, F0, 1, rt.fn_sub, -1, -1);
        } else if c == IR_MUL {
            cg_inline_arith(b, T0, T1, F0, 2, rt.fn_mul, -1, -1);
        } else if c == IR_DIV {
            cg_inline_arith(b, T0, T1, F0, 3, rt.fn_div, -1, -1);
        } else if c == IR_MOD {
            // Inline fast path for non-negative u32 integer remainder, using
            // a single mask for power-of-two divisors and i32.rem_u otherwise.
            w_local_set(b, T1); w_local_set(b, T0);
            w_block(b, WT_I64);
                w_block(b, WT_VOID);
                    w_local_get(b, T0); w_i64_const(b, 0); w_i64_lt_s(b); w_br_if(b, 0);
                    w_local_get(b, T1); w_i64_const(b, 0); w_i64_le_s(b); w_br_if(b, 0);
                    w_local_get(b, T0); w_f64_reinterpret_i64(b); w_local_tee(b, F0);
                    w_i32_trunc_sat_f64_u(b); w_local_tee(b, S0); w_f64_convert_i32_u(b);
                    w_local_get(b, F0); w_f64_ne(b); w_br_if(b, 0);
                    w_local_get(b, T1); w_f64_reinterpret_i64(b); w_local_tee(b, F0);
                    w_i32_trunc_sat_f64_u(b); w_local_tee(b, S1); w_f64_convert_i32_u(b);
                    w_local_get(b, F0); w_f64_ne(b); w_br_if(b, 0);
                    w_local_get(b, S1); w_local_get(b, S1); w_i32_const(b, 1); w_i32_sub(b); w_local_tee(b, S2); w_i32_and(b); w_i32_eqz(b);
                    w_if(b, WT_I32);
                        w_local_get(b, S0); w_local_get(b, S2); w_i32_and(b);
                    w_else(b);
                        w_local_get(b, S0); w_local_get(b, S1); w_i32_rem_u(b);
                    w_end(b);
                    w_f64_convert_i32_u(b); w_i64_reinterpret_f64(b); w_br(b, 1);
                w_end(b);
                w_local_get(b, T0); w_local_get(b, T1); w_call(b, rt.fn_mod);
            w_end(b);
        } else if c == IR_EXP {
            w_call(b, rt.fn_exp);
        } else if c >= IR_SHL && c <= IR_BXOR {
            let helpers: i64[6] = [rt.fn_shl, rt.fn_sar, rt.fn_shr, rt.fn_band, rt.fn_bor, rt.fn_bxor];
            let kind = c - IR_SHL;
            let rhs = ir.ops[f.ops_start + i - 2];
            let literal = rhs.code == IR_NUM && rhs.num > -9223372036854775808.0 && rhs.num < 9223372036854775808.0;
            w_local_set(b, T1); w_local_set(b, T0);
            w_bit_guard(b, T0);
            if !literal && rhs.code != IR_SHR { w_bit_guard(b, T1); w_i32_and(b); }
            w_if(b, WT_I64);
                w_bit_operand(b, T0); w_bit_operand(b, T1); w_bit_result(b, kind);
            w_else(b);
                w_local_get(b, T0); w_local_get(b, T1); w_call(b, helpers[kind]);
            w_end(b);
        } else if c >= IR_EQ && c <= IR_GE {
            if c == IR_EQ || c == IR_NE {
                w_call(b, rt.fn_eq);
                if c == IR_NE { w_i32_eqz(b); }
            } else if c == IR_SEQ || c == IR_SNE {
                // A literal non-number rules out the inline numeric path.
                // String equality still compares contents across allocations.
                let rhs = ir.ops[f.ops_start + i - 2].code;
                if rhs == IR_STR || rhs == IR_BOOL || rhs == IR_NULL || rhs == IR_UNDEF {
                    if rhs == IR_STR {
                        // Fast pointer-identity check before falling back to fn_str_eq.
                        w_local_set(b, T1); w_local_tee(b, T0); w_local_get(b, T1); w_i64_eq(b);
                        w_if(b, WT_I32);
                            w_i32_const(b, 1);
                        w_else(b);
                            w_has_tag_local(b, T0, TAG_STR);
                            w_if(b, WT_I32);
                                w_local_get(b, T0); w_i32_wrap_i64(b); w_local_get(b, T1); w_i32_wrap_i64(b);
                                w_call(b, rt.fn_str_eq);
                            w_else(b);
                                w_i32_const(b, 0);
                            w_end(b);
                        w_end(b);
                    } else { w_i64_eq(b); }
                    if c == IR_SNE { w_i32_eqz(b); }
                } else { cg_inline_cmp_i32(b, rt, T0, T1, c); }
            } else {
                cg_inline_cmp_i32(b, rt, T0, T1, c);
            }
            // Loop exits branch on the negated condition. Negate the
            // result, not the relation, to preserve unordered comparisons.
            if i < f.ops_len && ir.ops[f.ops_start + i].code == IR_NOT {
                w_i32_eqz(b);
                i += 1;
            }
            if i < f.ops_len && ir.ops[f.ops_start + i].code == IR_TO_BOOL {
                i += 1;
            } else {
                w_if(b, WT_I64); cg_primitive(b, rt, JS_TRUE); w_else(b); cg_primitive(b, rt, JS_FALSE); w_end(b);
            }
        } else if c == IR_IN {
            w_call(b, rt.fn_in);
        } else if c == IR_INSTANCEOF {
            w_call(b, rt.fn_instanceof);
        } else if c == IR_NEG {
            w_i32_const(b, 1); w_call(b, rt.fn_to_prim); w_local_set(b, T0);
            w_has_tag_local(b, T0, TAG_BIG);
            w_if(b, WT_I64); w_big_ptr(b, T0); w_call(b, rt.fn_big_neg); w_big_tag(b);
            w_else(b);
                w_local_get(b, T0); w_call(b, rt.fn_to_num); w_f64_neg(b); w_call(b, rt.fn_box_f64);
            w_end(b);
        } else if c == IR_TO_NUM {
            // Update expressions require ToNumeric before saving the old value.
            w_local_set(b, T0); w_is_num_local(b, T0);
            w_if(b, WT_I64); w_local_get(b, T0);
            w_else(b);
                w_local_get(b, T0); w_i32_const(b, 1); w_call(b, rt.fn_to_prim); w_local_set(b, T0);
                w_has_tag_local(b, T0, TAG_BIG);
                w_if(b, WT_I64); w_local_get(b, T0);
                w_else(b); w_local_get(b, T0); w_call(b, rt.fn_to_num); w_call(b, rt.fn_box_f64); w_end(b);
            w_end(b);
        } else if c == IR_POS {
            w_call(b, rt.fn_to_num); w_call(b, rt.fn_box_f64);
        } else if c == IR_NOT {
            if i < f.ops_len && ir.ops[f.ops_start + i].code == IR_TO_BOOL {
                i += 1;
                cg_inline_to_bool(b, rt, T0, F0, true);
            } else {
                cg_inline_to_bool(b, rt, T0, F0, false);
                w_if(b, WT_I64); cg_primitive(b, rt, JS_FALSE); w_else(b); cg_primitive(b, rt, JS_TRUE); w_end(b);
            }
        } else if c == IR_BITNOT {
            w_i32_const(b, 1); w_call(b, rt.fn_to_prim); w_local_set(b, T0);
            w_has_tag_local(b, T0, TAG_BIG);
            w_if(b, WT_I64);
                w_big_ptr(b, T0); w_i64_const(b, -1); w_call(b, rt.fn_bigint_from_i64);
                w_i32_wrap_i64(b); w_call(b, rt.fn_big_xor); w_big_tag(b);
            w_else(b);
                w_local_get(b, T0);
                w_call(b, rt.fn_to_num);
                w_f64_to_i32_es(b, rt);
                w_i32_const(b, -1); w_i32_xor(b);
                w_f64_convert_i32_s(b);
                w_call(b, rt.fn_box_f64);
            w_end(b);
        } else if c == IR_TYPEOF {
            w_call(b, rt.fn_typeof);
        } else if c == IR_TO_BOOL {
            cg_inline_to_bool(b, rt, T0, F0, false);
        } else if c == IR_IS_NULLISH {
            w_local_tee(b, T0);
            cg_primitive(b, rt, JS_UNDEF); w_i64_eq(b);
            w_local_get(b, T0);
            cg_primitive(b, rt, JS_NULL); w_i64_eq(b);
            w_i32_or(b);
        } else if c == IR_IS_UNDEF {
            cg_primitive(b, rt, JS_UNDEF);
            w_i64_eq(b);
        } else if c == IR_TO_STR {
            rx_string(b, wm, rt, m, T0); w_local_get(b, T0);
        } else if c == IR_INC_VAL || c == IR_DEC_VAL {
            let delta: i64 = if c == IR_INC_VAL { 1 } else { -1 };
            let fdelta: f64 = if c == IR_INC_VAL { 1.0 } else { -1.0 };
            w_local_set(b, T0);
            w_is_num_local(b, T0);
            w_if(b, WT_I64);
                w_local_get(b, T0); w_f64_reinterpret_i64(b);
                w_f64_const(b, fdelta); w_f64_add(b);
                cg_inline_box_f64(b, F0);
            w_else(b);
                w_has_tag_local(b, T0, TAG_BIG);
                w_if(b, WT_I64);
                    w_big_ptr(b, T0); w_i64_const(b, delta); w_call(b, rt.fn_bigint_from_i64);
                    w_i32_wrap_i64(b); w_call(b, rt.fn_big_add); w_big_tag(b);
                w_else(b);
                    w_local_get(b, T0);
                    w_call(b, rt.fn_to_num);
                    w_f64_const(b, fdelta);
                    w_f64_add(b);
                    w_call(b, rt.fn_box_f64);
                w_end(b);
            w_end(b);
        } else if c == IR_PROJECT_OBJ {
            // The initializer stores its fields in private locals.
        } else if c == IR_PROJECT_CALL {
            let plan = ir.projections[op.c];
            w_local_set(b, T1); w_local_set(b, T0);
            cg_fast_guard(b, rt, op.b, T0, S1, S2, true);
            w_global_get(b, rt.g_trace_depth); w_i32_const(b, 1024); w_i32_lt_u(b); w_i32_and(b);
            w_if(b, WT_I64);
                w_local_get(b, js_loc_base + plan.result);
            w_else(b);
                w_local_get(b, T0); w_local_get(b, T1);
                let outer = ir.ops[plan.outer];
                w_i32_const(b, rt.record_shapes[outer.b]); w_call(b, rt.fn_new_literal);
                for j in outer.c {
                    if j == plan.child_slot {
                        let child = ir.ops[plan.child];
                        if child.c == 0 { w_global_get(b, rt.g_obj_proto); w_call(b, rt.fn_new_obj); }
                        else {
                            w_i32_const(b, rt.record_shapes[child.b]); w_call(b, rt.fn_new_literal);
                            for k in child.c {
                                w_local_get(b, js_loc_base + plan.base+outer.c+k); w_call(b, rt.fn_literal_field);
                            }
                        }
                    } else { w_local_get(b, js_loc_base + plan.base+j); }
                    w_call(b, rt.fn_literal_field);
                }
                w_call(b, rt.call_adapters[1]);
            w_end(b);
        } else if c == IR_RECORD_PAIR || c == IR_RECORD_CHILD {
            if c == IR_RECORD_PAIR && op.a < 0 {
                cg_batch_pair(b, rt, ir, op, js_loc_base, S0, S1, S2);
            } else if c == IR_RECORD_PAIR {
                w_alloc_pair(b, rt, cg_literal_size(op.c), cg_literal_size(op.a), S0);
                cg_init_record(b, rt, op, S0);
            } else {
                let fields = if op.a < 0 { -1-op.a } else { op.a };
                w_local_tee(b, T0); w_local_get(b, T0); w_i32_wrap_i64(b);
                w_i32_const(b, cg_literal_size(fields)+8); w_i32_add(b); w_local_set(b, S0);
                if op.a >= 0 { cg_init_record(b, rt, op, S0); }
            }
            w_local_get(b, S0); w_i64_extend_i32_u(b); w_i64_const(b, TAG_OBJ); w_i64_or(b);
        } else if c == IR_NEW_OBJ {
            if op.a == 0 { w_global_get(b, rt.g_obj_proto); w_call(b, rt.fn_new_obj); }
            else {
                w_i32_const(b, rt.record_shapes[op.b]);
                w_call(b, if op.a < 0 { rt.fn_borrow_literal } else { rt.fn_new_literal });
            }
        } else if c == IR_TEMPLATE {
            // Template identity belongs to a syntactic site, including
            // when several closures execute code for the same site.
            var site: i64 = -1;
            if op.c == 0 {
                site = wm_add_global_i64(wm, true, 0);
                w_global_get(b, site);
            } else {
                cg_capture_word(b, rt, f, op.c - 1); w_i64_load(b, 0);
            }
            w_local_tee(b, T0); w_i64_eqz(b);
            w_if(b, WT_VOID);
                for part in 2 {
                    w_i32_const(b, op.b); w_call(b, rt.fn_new_arr);
                    for k in op.b {
                        let atom = ir.template_atoms[op.a + k * 2 + part];
                        if atom < 0 { cg_primitive(b, rt, JS_UNDEF); }
                        else { w_push_static_str_atom(b, wm, rt, m, atom); }
                        w_call(b, rt.fn_arr_push);
                    }
                    w_local_set(b, T0 + part);
                }
                w_local_get(b, T0); w_i32_wrap_i64(b); w_push_static_str(b, wm, rt, m, "raw");
                w_local_get(b, T1); w_i32_const(b, 0); w_call(b, rt.fn_prop_def_raw);
                for part in 2 {
                    w_local_get(b, T0 + part); w_i32_wrap_i64(b);
                    w_i32_const(b, OF_FROZEN | OF_SEALED | OF_NO_EXT | OF_LENGTH_LOCKED); w_i32_store(b, 20);
                }
                if op.c == 0 { w_local_get(b, T0); w_global_set(b, site); }
                else {
                    cg_capture_word(b, rt, f, op.c - 1);
                    w_local_get(b, T0); w_i64_store(b, 0);
                }
            w_end(b);
            w_local_get(b, T0);
        } else if c == IR_LITERAL_ARRAY {
            let data = cg_literal_data(wm, rt, m, ir, op);
            w_i32_const(b, op.b); w_call(b, rt.fn_new_arr); w_local_tee(b, T0);
            w_i32_wrap_i64(b); w_local_tee(b, S0); w_i32_const(b, op.b); w_i32_store(b, 24);
            w_local_get(b, S0); w_i32_load(b, 32);
            if op.c == 0 {
                w_i32_const(b, data); w_i32_const(b, op.b * 8); w_memory_copy(b);
            } else {
                w_local_set(b, S0);
                w_i32_const(b, data); w_local_set(b, S1);
                w_loop(b, WT_VOID);
                    w_local_get(b, S0); w_i32_const(b, op.c); w_call(b, rt.fn_new_arr);
                    w_local_tee(b, T1); w_i64_store(b, 0);
                    w_local_get(b, T1); w_i32_wrap_i64(b); w_local_tee(b, S2); w_i32_const(b, op.c); w_i32_store(b, 24);
                    w_local_get(b, S2); w_i32_load(b, 32); w_local_get(b, S1); w_i32_const(b, op.c * 8); w_memory_copy(b);
                    w_local_get(b, S0); w_i32_const(b, 8); w_i32_add(b); w_local_set(b, S0);
                    w_local_get(b, S1); w_i32_const(b, op.c * 8); w_i32_add(b); w_local_tee(b, S1);
                    w_i32_const(b, data + op.b * op.c * 8); w_i32_lt_u(b); w_br_if(b, 0);
                w_end(b);
            }
            w_local_get(b, T0);
        } else if c == IR_NEW_ARR {
            if op.b > 0 {
                cg_batch_start(b, rt, op, S0);
            } else if op.b < 0 {
                // Tagged non-numbers are NaNs. Saturating conversion never
                // coerces objects, and excessive estimates use normal growth.
                w_local_get(b, js_loc_base + op.c); w_f64_reinterpret_i64(b);
                w_local_get(b, js_loc_base - 1 - op.b); w_f64_reinterpret_i64(b);
                w_f64_sub(b); w_i32_trunc_sat_f64_u(b); w_local_tee(b, S0);
                w_i32_const(b, 0); w_local_get(b, S0); w_i32_const(b, 4096); w_i32_le_u(b); w_select(b);
                w_call(b, rt.fn_new_arr);
            } else if op.c > 0 {
                let input = js_loc_base + op.c-1;
                w_block(b, WT_I32); w_block(b, WT_VOID);
                    w_has_tag_local(b, input, TAG_ARR); w_i32_eqz(b); w_br_if(b, 0);
                    w_local_get(b, input); w_i32_wrap_i64(b); w_local_tee(b, S0);
                    w_i32_load(b, 0); w_i32_const(b, OK_BATCH); w_i32_ne(b); w_br_if(b, 0);
                    w_local_get(b, S0); w_i32_load(b, 24); w_local_tee(b, S0);
                    w_i32_const(b, 256); w_local_get(b, S0); w_i32_const(b, 256); w_i32_lt_u(b); w_select(b);
                    w_br(b, 1);
                w_end(b); w_i32_const(b, 0); w_end(b);
                w_call(b, rt.fn_new_arr);
            } else {
                w_i32_const(b, op.a); w_call(b, rt.fn_new_arr);
            }
        } else if c == IR_ARR_PUSH {
            w_call(b, rt.fn_arr_push);
        } else if c == IR_ARR_HOLE {
            w_i64_const(b, JS_HOLE);
            w_call(b, rt.fn_arr_push);
        } else if c == IR_ARR_SPREAD {
            w_call(b, rt.fn_arr_spread);
        } else if (c == IR_PROP_GET && op.b < 0) || (c == IR_ELEM_GET && op.c < 0) {
            let length = c == IR_PROP_GET;
            let offsets = js_loc_base - 1 - (if length { op.b } else { op.c });
            if !length { w_local_set(b, T1); }
            w_local_set(b, T0);
            w_local_get(b, offsets); w_i64_eqz(b);
            w_if(b, WT_I64);
                w_local_get(b, T0);
                if length { cg_key(b, wm, rt, m, f, op.a, js_loc_base); }
                else { w_local_get(b, T1); }
                w_call(b, rt.fn_prop_get);
            w_else(b);
                if length {
                    w_local_get(b, offsets); w_i64_const(b, 48); w_i64_shr_u(b);
                    w_i32_wrap_i64(b); w_f64_convert_i32_u(b); w_i64_reinterpret_f64(b);
                } else {
                    w_local_get(b, T0); w_i32_wrap_i64(b);
                    if op.a == 0 { w_i32_const(b, 0); }
                    else {
                        cg_split_end(b, offsets, op.a-1);
                        w_i32_const(b, 1); w_i32_add(b);
                    }
                    cg_split_end(b, offsets, op.a); w_call(b, rt.fn_str_slice);
                }
            w_end(b);
        } else if c == IR_PROP_GET && op.c != 0 {
            // GetBindingValue checks HasProperty again after unscopables.
            // A proxy or getter may have deleted the binding by now.
            w_local_set(b, T0);
            w_push_static_str_atom(b, wm, rt, m, op.a); w_local_get(b, T0); w_call(b, rt.fn_in);
            cg_primitive(b, rt, JS_TRUE); w_i64_eq(b);
            w_if(b, WT_I64);
                w_local_get(b, T0); w_push_static_str_atom(b, wm, rt, m, op.a); w_call(b, rt.fn_prop_get);
            w_else(b);
                if f.is_strict {
                    w_i32_const(b, 2); w_push_static_str_atom(b, wm, rt, m, op.a); w_call(b, rt.fn_throw_err);
                }
                cg_primitive(b, rt, JS_UNDEF);
            w_end(b);
        } else if c == IR_PROP_GET && op.a == ATOM_LENGTH {
            if op.b == PROP_ARRAY {
                w_i32_wrap_i64(b); w_local_set(b, S0); w_array_length(b, S0);
                w_f64_convert_i32_u(b); w_i64_reinterpret_f64(b);
            } else if op.b == PROP_STRING {
                w_local_set(b, T0); w_string_length(b, rt, T0);
                w_f64_convert_i32_u(b); w_i64_reinterpret_f64(b);
            } else { w_call(b, rt.fn_length_get); }
        } else if c == IR_PROP_GET && rt.fn_get_push >= 0 && op.a < PRIVATE_KEY && model_atom_bytes(m, op.a) == "push" {
            if op.b == 1 {
                w_local_set(b, T0);
                w_block(b, WT_I64); w_block(b, WT_VOID);
                    w_local_get(b, T0); w_i32_wrap_i64(b); w_i32_load(b, 0);
                    w_i32_const(b, OK_BATCH); w_i32_ne(b); w_br_if(b, 0);
                    w_global_get(b, rt.g_arr_proto); w_i32_load(b, 8); w_global_get(b, rt.g_push_offset); w_i32_add(b);
                    w_local_tee(b, S0); w_i32_load(b, 32); w_i32_const(b, PDF_ACCESSOR | PDF_DELETED); w_i32_and(b); w_br_if(b, 0);
                    w_local_get(b, S0); w_i64_load(b, 8); w_br(b, 1);
                w_end(b);
                    w_local_get(b, T0); w_call(b, rt.fn_get_push);
                w_end(b);
            } else { w_call(b, rt.fn_get_push); }
        } else if c == IR_PROP_GET {
            let shaped = cg_record_access(b, rt, ir, op, T0, T1, S0, false);
            cg_key(b, wm, rt, m, f, op.a, js_loc_base);
            var cached = false;
            if op.a < PRIVATE_KEY && op.a != ATOM_LENGTH {
                let key = model_atom_bytes(m, op.a);
                cached = key.len > 0 && (key[0] < '0' || key[0] > '9');
            }
            if cached {
                // Store only a slot number. Never retain a JS heap pointer.
                let slot = (rt.data_end + 3) & (~3);
                rt.data_end = slot + 4;
                w_i32_const(b, slot);
                if rt.fn_byte_length_get >= 0 && model_atom_bytes(m, op.a) == "byteLength" {
                    w_call(b, rt.fn_byte_length_get);
                } else { w_call(b, rt.fn_cached_get); }
            } else { w_call(b, rt.fn_prop_get); }
            if shaped { w_end(b); }
        } else if c == IR_PROP_SET {
            w_local_set(b, T1);
            w_local_set(b, T0);
            let shaped = op.c <= 0 && cg_record_access(b, rt, ir, op, T0, T1, S0, true);
            if op.c > 0 {
                cg_key(b, wm, rt, m, f, op.a, js_loc_base); w_local_get(b, T0); w_call(b, rt.fn_in);
                if op.b != 0 {
                    cg_primitive(b, rt, JS_FALSE); w_i64_eq(b);
                    w_if(b, WT_VOID); w_i32_const(b, 2); cg_key(b, wm, rt, m, f, op.a, js_loc_base); w_call(b, rt.fn_throw_err); w_end(b);
                } else { w_drop(b); }
            }
            w_local_get(b, T0);
            cg_key(b, wm, rt, m, f, op.a, js_loc_base);
            w_local_get(b, T1);
            w_i32_const(b, op.b);
            w_call(b, rt.fn_prop_set);
            if shaped { w_end(b); }
        } else if c == IR_PROP_DEL || c == IR_ELEM_DEL {
            if c == IR_PROP_DEL { w_push_static_str_atom(b, wm, rt, m, op.a); }
            w_call(b, rt.fn_prop_del);
            if ir.funcs[fid].is_strict {
                w_local_tee(b, T0); cg_primitive(b, rt, JS_FALSE); w_i64_eq(b);
                w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Cannot delete property"); w_end(b);
                w_local_get(b, T0);
            }
        } else if c == IR_ELEM_GET {
            let reader = if op.b == 1 { cg_index_reader(wm, rt) } else { rt.fn_prop_get };
            if op.b == 1 {
                w_local_set(b, T1); w_local_set(b, T0);
                w_block(b, WT_I64);
                    w_block(b, WT_VOID);
                        w_has_tag_local(b, T0, TAG_ARR); w_i32_eqz(b); w_br_if(b, 0);
                        w_local_get(b, T1); w_f64_reinterpret_i64(b); w_local_tee(b, F0);
                        w_i32_trunc_sat_f64_u(b); w_local_tee(b, S1); w_f64_convert_i32_u(b);
                        w_local_get(b, F0); w_f64_ne(b); w_br_if(b, 0);
                        w_local_get(b, T0); w_i32_wrap_i64(b); w_local_tee(b, S0);
                        w_i32_load(b, 0); w_i32_const(b, OK_ARR); w_i32_ne(b); w_br_if(b, 0);
                        w_local_get(b, S1); w_local_get(b, S0); w_i32_load(b, 24); w_i32_ge_u(b); w_br_if(b, 0);
                        w_local_get(b, S0); w_i32_load(b, 32);
                        w_local_get(b, S1); w_i32_const(b, 3); w_i32_shl(b); w_i32_add(b);
                        w_i64_load(b, 0); w_local_tee(b, T2);
                        w_i64_const(b, JS_HOLE); w_i64_eq(b); w_br_if(b, 0);
                        w_local_get(b, T2); w_br(b, 1);
                    w_end(b);
                    w_local_get(b, T0); w_local_get(b, T1); w_call(b, reader);
                w_end(b);
            } else {
                w_call(b, reader);
            }
        } else if c == IR_ELEM_SET {
            w_i32_const(b, op.b);
            w_call(b, rt.fn_prop_set);
        } else if (c == IR_DEF_PROP || c == IR_DEF_ELEM) && op.b == 2 {
            if c == IR_DEF_PROP {
                w_local_set(b, T1); w_push_static_str_atom(b, wm, rt, m, op.a); w_local_get(b, T1);
            }
            w_call(b, rt.fn_create_data);
        } else if c == IR_DEF_PROP && op.a >= PRIVATE_KEY {
            w_local_set(b, T1);
            cg_key(b, wm, rt, m, f, op.a, js_loc_base);
            w_local_get(b, T1);
            w_i32_const(b, if op.b == 1 { PDF_PRIVATE_METHOD } else { 0 });
            w_call(b, rt.fn_define_private);
        } else if c == IR_DEF_PROP && op.c == 1 && op.b < 0 {
            w_local_set(b, T1); w_local_tee(b, T0); w_i32_wrap_i64(b);
            w_local_get(b, T1); w_i64_store(b, RECORD_VALUE_OFFSET+8*(-1-op.b));
            w_local_get(b, T0);
        } else if c == IR_DEF_PROP && op.c == 1 {
            w_call(b, rt.fn_literal_field);
        } else if c == IR_DEF_PROP {
            w_local_set(b, T1);
            w_local_tee(b, T0);
            w_i32_wrap_i64(b);
            cg_key(b, wm, rt, m, f, op.a, js_loc_base);
            w_local_get(b, T1);
            w_i32_const(b, if op.b == 1 { PDF_WRITABLE | PDF_CONFIG } else { PDF_DEFAULT });
            w_call(b, rt.fn_prop_def_raw);
            w_local_get(b, T0);
        } else if c == IR_DEF_ELEM {
            w_local_set(b, T2); // val
            w_local_set(b, T1); // key
            w_local_set(b, T0); // obj
            w_property_key(b, rt, T1);
            if (op.b == 1 && op.c != 2) || op.c == 1 { cg_method_name(b, wm, rt, m, T1, T2, T3, ""); }
            if op.b == 1 {
                w_local_get(b, T0); w_i32_wrap_i64(b); w_local_get(b, T1); w_call(b, rt.fn_prop_find_own); w_local_tee(b, S2);
                w_if(b, WT_VOID);
                    w_local_get(b, S2); w_i32_load(b, 32); w_i32_const(b, PDF_CONFIG); w_i32_and(b); w_i32_eqz(b);
                    w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Cannot redefine method"); w_end(b);
                w_end(b);
            }
            w_local_get(b, T0); w_i32_wrap_i64(b);
            w_local_get(b, T1);
            w_local_get(b, T2);
            w_i32_const(b, if op.b == 1 { PDF_WRITABLE | PDF_CONFIG } else { PDF_DEFAULT });
            w_call(b, rt.fn_prop_def_raw);
            w_local_get(b, T0);
        } else if c == IR_DEF_ACCESSOR {
            // op.a: 0=getter, 1=setter; stack [obj, key, fn] -> [obj]
            w_local_set(b, T2); // fn
            w_local_set(b, T1); // key
            w_local_set(b, T0); // obj
            w_property_key(b, rt, T1);
            if op.b != 2 && op.c == 0 { cg_method_name(b, wm, rt, m, T1, T2, T3, if op.a == 0 { "get " } else { "set " }); }
            w_local_get(b, T0); w_i32_wrap_i64(b); w_local_tee(b, S1);
            if op.b == 2 {
                w_local_get(b, S1); w_i32_load(b, 20); w_i32_const(b, OF_NO_EXT); w_i32_and(b);
                w_local_get(b, S1); w_i32_load(b, 0); w_i32_const(b, OK_MODULE); w_i32_eq(b); w_i32_or(b);
                w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Cannot add private accessor"); w_end(b);
            }
            w_local_get(b, T1);
            w_call(b, rt.fn_prop_find_own);
            w_local_tee(b, S2);
            w_i32_eqz(b);
            w_if(b, WT_VOID);
                w_local_get(b, S1); w_local_get(b, T1); cg_primitive(b, rt, JS_UNDEF);
                w_i32_const(b, if op.b == 2 { PDF_ACCESSOR } else if op.b == 1 { PDF_ACCESSOR | PDF_CONFIG } else { PDF_ACCESSOR | PDF_ENUM | PDF_CONFIG });
                w_call(b, rt.fn_prop_def_raw);
                w_local_get(b, S1); w_local_get(b, T1);
                w_call(b, rt.fn_prop_find_own);
                w_local_set(b, S2);
            w_end(b);
            if op.b == 2 {
                w_local_get(b, S2); w_i64_load(b, if op.a == 0 { 16 } else { 24 }); cg_primitive(b, rt, JS_UNDEF); w_i64_ne(b);
                w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Duplicate private accessor"); w_end(b);
            }
            if op.b != 2 {
                w_local_get(b, S2); w_i32_load(b, 32); w_i32_const(b, PDF_CONFIG); w_i32_and(b); w_i32_eqz(b);
                w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Cannot redefine accessor"); w_end(b);
                w_local_get(b, S2); w_i32_load(b, 32); w_i32_const(b, PDF_ACCESSOR); w_i32_and(b); w_i32_eqz(b);
                w_if(b, WT_VOID);
                    for i in 3 { w_local_get(b, S2); cg_primitive(b, rt, JS_UNDEF); w_i64_store(b, 8 + 8*i); }
                w_end(b);
                w_local_get(b, S2); w_i32_const(b, if op.b == 1 { PDF_ACCESSOR | PDF_CONFIG } else { PDF_ACCESSOR | PDF_ENUM | PDF_CONFIG }); w_i32_store(b, 32);
            }
            // Store getter (offset 16) or setter (offset 24).
            w_local_get(b, S2);
            w_local_get(b, T2);
            if op.a == 0 {
                w_i64_store(b, 16);
            } else {
                w_i64_store(b, 24);
            }
            w_local_get(b, T0);
        } else if c == IR_OBJ_SPREAD {
            cg_primitive(b, rt, JS_UNDEF); w_i32_const(b, 0); w_call(b, rt.fn_copy_properties);
        } else if c == IR_SET_PROTO {
            w_local_set(b, T1); // proto
            w_local_set(b, T0); // obj
            w_is_objlike_local(b, T0);
            w_if(b, WT_VOID);
                w_local_get(b, T1); cg_primitive(b, rt, JS_NULL); w_i64_eq(b);
                w_if(b, WT_VOID);
                    w_local_get(b, T0); w_i32_wrap_i64(b); w_i32_const(b, 0); w_i32_store(b, 4);
                w_else(b);
                    w_is_objlike_local(b, T1);
                    w_if(b, WT_VOID);
                        w_local_get(b, T0); w_i32_wrap_i64(b); w_local_get(b, T1); w_i32_wrap_i64(b); w_i32_store(b, 4);
                    w_end(b);
                w_end(b);
            w_end(b);
            w_local_get(b, T0);
        } else if c == IR_HOME_OBJECT || c == IR_CALLEE {
            w_local_get(b, 0); w_i64_load(b, rt.capture_bytes[f.id]);
        } else if c == IR_SET_RECEIVER {
            cg_spill_args(b, rt, 4, S0, T0);
            w_local_get(b, S0); w_i32_const(b, 32); w_i32_add(b); w_global_set(b, rt.g_arg_sp);
            w_i32_const(b, BI_REFLECT_SET); cg_primitive(b, rt, JS_UNDEF);
            w_local_get(b, S0); w_i32_const(b, 4); cg_primitive(b, rt, JS_UNDEF); w_call(b, rt.fn_call_builtin);
            w_local_get(b, S0); w_global_set(b, rt.g_arg_sp);
            if op.a != 0 {
                cg_primitive(b, rt, JS_FALSE); w_i64_eq(b);
                w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Super property assignment rejected"); w_end(b);
            } else { w_drop(b); }
            w_local_get(b, S0); w_i64_load(b, 16);
        } else if c == IR_GET_RECEIVER {
            w_call(b, rt.fn_get_receiver);
        } else if c == IR_GET_PROTO {
            w_local_set(b, T0);
            w_is_objlike_local(b, T0);
            w_if(b, WT_I64);
                w_local_get(b, T0); w_i32_wrap_i64(b); w_i32_load(b, 4); w_local_set(b, S1);
                w_prototype_value(b, S1);
            w_else(b);
                cg_primitive(b, rt, JS_NULL);
            w_end(b);
        } else if c == IR_RESOURCE_BEGIN || c == IR_RESOURCE_ADD || c == IR_RESOURCE_END {
            let count = if c == IR_RESOURCE_BEGIN { 0 } else if c == IR_RESOURCE_ADD { 1 } else { 2 };
            let bi = if c == IR_RESOURCE_BEGIN { BI_RESOURCE_BEGIN } else if c == IR_RESOURCE_END { BI_RESOURCE_END } else if op.a == RESOURCE_ASYNC { BI_RESOURCE_USE_ASYNC } else { BI_RESOURCE_USE };
            cg_spill_args(b, rt, count, S0, T0);
            if count > 0 { w_local_set(b, T1); }
            w_local_get(b, S0); w_i32_const(b, count * 8); w_i32_add(b); w_global_set(b, rt.g_arg_sp);
            w_i32_const(b, bi);
            if count > 0 { w_local_get(b, T1); } else { cg_primitive(b, rt, JS_UNDEF); }
            w_local_get(b, S0); w_i32_const(b, count); cg_primitive(b, rt, JS_UNDEF); w_call(b, rt.fn_stack);
            w_local_get(b, S0); w_global_set(b, rt.g_arg_sp);
        } else if c == IR_ENUM_BEGIN {
            w_call(b, rt.fn_enum_begin);
        } else if c == IR_ENUM_NEXT {
            w_call(b, rt.fn_enum_next);
        } else if c == IR_ITER_GUARD {
            w_call(b, rt.fn_iter_guard); w_i64_extend_i32_u(b);
            if op.b > 0 {
                // Cache only eligibility. The call still takes its environment
                // from the actual closure and records arguments on each entry.
                cg_fast_guard(b, rt, ir.ops[op.b].b, js_loc_base + op.a, S1, S2, true);
                w_local_set(b, callback_ok);
            }
        } else if c == IR_ITER_STEP {
            cg_iter_step(b, rt, op, js_loc_base, S0, T0);
        } else if c == IR_GET_ITERATOR {
            if op.a != 0 {
                w_local_tee(b, T0); w_i64_const(b, TAG_SYM | SYM_ASYNC_ITERATOR); w_call(b, rt.fn_prop_get); w_local_set(b, T1);
                w_has_method(b, wm, rt, m, T1); w_i32_eqz(b); w_local_tee(b, S1);
                w_if(b, WT_VOID);
                    w_local_get(b, T0); w_i64_const(b, TAG_SYM | SYM_ITERATOR); w_call(b, rt.fn_prop_get); w_local_set(b, T1);
                w_end(b);
            } else {
                w_local_tee(b, T0); w_i64_const(b, TAG_SYM | SYM_ITERATOR); w_call(b, rt.fn_prop_get); w_local_set(b, T1);
            }
            w_has_method(b, wm, rt, m, T1);
            w_if(b, WT_I64);
                w_local_get(b, T1); w_local_get(b, T0); w_global_get(b, rt.g_arg_sp); w_i32_const(b, 0); cg_primitive(b, rt, JS_UNDEF);
                w_call(b, rt.fn_call);
            w_else(b);
                w_type_error(b, wm, rt, m, "Value is not iterable"); cg_primitive(b, rt, JS_UNDEF);
            w_end(b);
            w_local_set(b, T0); w_is_objlike_local(b, T0); w_i32_eqz(b);
            w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Iterator must be an object"); w_end(b);
            if op.a != 0 {
                w_local_get(b, S1);
                w_if(b, WT_VOID);
                    w_global_get(b, rt.g_async_from_sync_proto); w_call(b, rt.fn_new_obj);
                    w_local_tee(b, T1); w_i32_wrap_i64(b); w_local_tee(b, S1); w_i32_const(b, OK_ASYNC_FROM_SYNC); w_i32_store(b, 0);
                    w_local_get(b, S1); w_local_get(b, T0); w_i64_store(b, 32);
                    w_local_get(b, S1); w_local_get(b, T0); w_push_static_str_atom(b, wm, rt, m, ATOM_NEXT); w_call(b, rt.fn_prop_get); w_i64_store(b, 40);
                    w_local_get(b, T1); w_local_set(b, T0);
                w_end(b);
            }
            w_local_get(b, T0);
        } else if c == IR_REQUIRE_OBJECT {
            w_local_set(b, T0); w_is_objlike_local(b, T0); w_i32_eqz(b);
            w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Iterator result must be an object"); w_end(b);
            w_local_get(b, T0);
        } else if c == IR_ITER_TO_ARR {
            w_call(b, rt.fn_iter_to_arr);
        } else if c == IR_ARR_SLICE {
            w_i32_const(b, op.a);
            w_call(b, rt.fn_arr_slice);
        } else if c == IR_OBJ_REST {
            w_local_set(b, T1); w_local_set(b, T0);
            w_global_get(b, rt.g_obj_proto); w_call(b, rt.fn_new_obj);
            w_local_get(b, T0); w_local_get(b, T1); w_i32_const(b, 0); w_call(b, rt.fn_copy_properties);
        } else if c == IR_PROPERTY_KEY {
            w_local_set(b, T0);
            if op.a == 0 {
                w_property_key(b, rt, T0);
            } else {
                // Leave nullish base errors to GetValue, before coercion.
                // Primitive keys can still use the dense numeric fast path.
                let base = js_loc_base + op.a - 1;
                w_is_objlike_local(b, T0);
                w_if(b, WT_VOID);
                    w_local_get(b, base); cg_primitive(b, rt, JS_NULL); w_i64_ne(b);
                    w_local_get(b, base); cg_primitive(b, rt, JS_UNDEF); w_i64_ne(b); w_i32_and(b);
                    w_if(b, WT_VOID); w_property_key(b, rt, T0); w_end(b);
                w_end(b);
            }
            w_local_get(b, T0);
        } else if c == IR_AGENT_YIELD {
            w_global_get(b, rt.g_agent); w_if(b, WT_I64);
                w_global_get(b, rt.g_agent); w_call(b, rt.fn_promise_new); w_local_tee(b, T0); w_i64_store(b, 32);
                w_local_get(b, T0);
            w_else(b); cg_primitive(b, rt, JS_UNDEF); w_end(b);
        } else if c == IR_EVAL_ENV {
            w_i32_const(b, 0); w_call(b, rt.fn_new_obj);
            w_local_tee(b, T0); w_i32_wrap_i64(b); w_i32_const(b, OF_EVAL_ENV); w_i32_store(b, 20);
            w_local_get(b, T0);
        } else if c == IR_ENV_THIS {
            w_local_set(b, T0);
            w_has_tag_local(b, T0, TAG_OBJ);
            w_if(b, WT_VOID);
                w_local_get(b, T0); w_i32_wrap_i64(b); w_i32_load(b, 20); w_i32_const(b, OF_EVAL_ENV); w_i32_and(b);
                w_if(b, WT_VOID); cg_primitive(b, rt, JS_UNDEF); w_local_set(b, T0); w_end(b);
            w_end(b);
            w_local_get(b, T0);
        } else if c == IR_SCRIPT_LEXICAL {
            if op.c != 0 {
                w_global_get(b, rt.g_script_scope); w_push_static_str_atom(b, wm, rt, m, op.a); w_call(b, rt.fn_prop_find_own);
                w_global_get(b, rt.g_global_obj); w_push_static_str_atom(b, wm, rt, m, op.a); w_call(b, rt.fn_prop_find_own);
                w_local_tee(b, S0); w_if(b, WT_I32);
                    w_local_get(b, S0); w_i32_load(b, 32); w_i32_const(b, PDF_CONFIG); w_i32_and(b); w_i32_eqz(b);
                w_else(b); w_i32_const(b, 0); w_end(b);
                w_i32_or(b);
                w_if(b, WT_VOID);
                    w_i32_const(b, 4); w_push_static_str(b, wm, rt, m, "Restricted global declaration"); w_call(b, rt.fn_throw_err);
                w_end(b);
            } else {
                w_global_get(b, rt.g_script_scope); w_push_static_str_atom(b, wm, rt, m, op.a); cg_primitive(b, rt, JS_TDZ);
                w_i32_const(b, if op.b == 1 { 0 } else { PDF_WRITABLE }); w_call(b, rt.fn_prop_def_raw);
            }
        } else if c == IR_EVAL_DECLARE {
            w_i32_wrap_i64(b); w_local_set(b, S0);
            w_local_get(b, S0); w_push_static_str_atom(b, wm, rt, m, op.a); w_call(b, rt.fn_prop_find_own); w_local_set(b, S1);
            if (op.b & 2) != 0 {
                if rt.g_script_scope >= 0 {
                    w_global_get(b, rt.g_script_scope); w_push_static_str_atom(b, wm, rt, m, op.a); w_call(b, rt.fn_prop_find_own);
                    w_if(b, WT_VOID);
                        w_i32_const(b, 4); w_push_static_str(b, wm, rt, m, "Duplicate global declaration"); w_call(b, rt.fn_throw_err);
                    w_end(b);
                }
                w_local_get(b, S1); w_i32_eqz(b);
                w_if(b, WT_VOID);
                    w_local_get(b, S0); w_i32_load(b, 20); w_i32_const(b, OF_NO_EXT); w_i32_and(b);
                    w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Cannot declare binding on non-extensible global object"); w_end(b);
                if (op.b & 1) != 0 {
                w_else(b);
                    // Non-configurable functions require an enumerable,
                    // writable data descriptor. Do not invoke accessors.
                    w_local_get(b, S1); w_i32_load(b, 32); w_local_tee(b, S2); w_i32_const(b, PDF_CONFIG); w_i32_and(b); w_i32_eqz(b);
                    w_local_get(b, S2); w_i32_const(b, PDF_WRITABLE | PDF_ENUM | PDF_ACCESSOR); w_i32_and(b);
                    w_i32_const(b, PDF_WRITABLE | PDF_ENUM); w_i32_ne(b); w_i32_and(b);
                    w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Cannot declare global function"); w_end(b);
                }
                w_end(b);
            } else {
                w_local_get(b, S1); w_i32_eqz(b);
                if (op.b & 1) != 0 {
                    w_local_get(b, S1); w_if(b, WT_I32);
                        w_local_get(b, S1); w_i32_load(b, 32); w_i32_const(b, PDF_CONFIG); w_i32_and(b);
                    w_else(b); w_i32_const(b, 0); w_end(b);
                    w_i32_or(b);
                }
                w_if(b, WT_VOID);
                    w_local_get(b, S0); w_push_static_str_atom(b, wm, rt, m, op.a);
                    cg_primitive(b, rt, JS_UNDEF); w_i32_const(b, if op.c == 0 { PDF_DEFAULT } else { PDF_WRITABLE | PDF_ENUM });
                    w_call(b, rt.fn_prop_def_raw);
                w_end(b);
            }
        } else if c == IR_SOURCE_MATCH {
            var intrinsic = rt.g_intrinsic_eval;
            if op.a == SOURCE_APPLY { intrinsic = rt.g_intrinsic_apply; }
            if op.a == SOURCE_REFLECT_APPLY { intrinsic = rt.g_intrinsic_reflect_apply; }
            if op.a == SOURCE_CONSTRUCT { intrinsic = rt.g_intrinsic_construct; }
            if op.a == SOURCE_CALL { intrinsic = rt.g_intrinsic_call; }
            if op.a == SOURCE_FUNCTION { intrinsic = rt.g_intrinsic_function; }
            if op.a == SOURCE_GENERATOR { intrinsic = rt.g_intrinsic_gen; }
            if op.a == SOURCE_ASYNC { intrinsic = rt.g_intrinsic_async; }
            if op.a == SOURCE_ASYNC_GENERATOR { intrinsic = rt.g_intrinsic_async_gen; }
            if op.a == SOURCE_SHADOW { intrinsic = rt.g_intrinsic_evaluate; }
            if op.a == SOURCE_SCRIPT { intrinsic = rt.g_intrinsic_script; }
            if op.b <= 0 {
                w_global_get(b, intrinsic);
                w_i64_extend_i32_u(b); w_i64_const(b, TAG_FN); w_i64_or(b);
                if op.b < 0 { w_i64_ne(b); } else { w_i64_eq(b); }
            } else {
                // Check the intrinsic in the target function's original
                // realm. A Proxy or bound function is an ordinary call.
                w_local_set(b, T0);
                w_has_tag_local(b, T0, TAG_FN);
                w_if(b, WT_I32);
                    w_local_get(b, T0); w_i32_wrap_i64(b); w_local_tee(b, S0); w_i32_load(b, 0);
                    w_i32_const(b, OK_FN); w_i32_eq(b);
                    w_if(b, WT_I32);
                        w_local_get(b, S0); w_local_get(b, S0); w_i32_load(b, 52);
                        w_i32_load(b, (intrinsic - rt.g_global_obj) * 4); w_i32_eq(b);
                    w_else(b); w_i32_const(b, 0); w_end(b);
                w_else(b); w_i32_const(b, 0); w_end(b);
            }
            if op.c > 0 {
                // Invalid newTarget takes the ordinary Reflect.construct
                // path, including the realm of the resulting TypeError.
                let nt = js_loc_base + op.c - 1;
                w_has_tag_local(b, nt, TAG_FN);
                w_if(b, WT_I32);
                    w_local_get(b, nt); w_i32_wrap_i64(b); w_i32_load(b, 20);
                    w_i32_const(b, OF_NO_CTOR); w_i32_and(b); w_i32_eqz(b);
                w_else(b); w_i32_const(b, 0); w_end(b);
                w_i32_and(b);
            }
        } else if c == IR_EVAL_REGISTER {
            w_local_set(b, T0);
            w_global_get(b, rt.g_eval_callbacks); w_push_static_str_atom(b, wm, rt, m, op.a);
            w_local_get(b, T0); w_i32_const(b, 0); w_call(b, rt.fn_prop_def_raw);
        } else if c == IR_EVAL_UNMATCHED {
            if op.a >= 0 {
                w_has_tag_local(b, js_loc_base + op.a, TAG_STR);
                w_if(b, WT_VOID); w_call(b, rt.fn_throw_unsupported_eval); w_end(b);
            } else { w_call(b, rt.fn_throw_unsupported_eval); w_unreachable(b); }
        } else if c == IR_SOURCE_UNIT {
            // The fragments are ASCII. Check both verbatim, then require
            // exactly one UTF-16 unit between them and a set bit for it.
            let prefix = model_atom_bytes(m, op.a).len;
            let suffix = model_atom_bytes(m, op.b).len;
            let mask = rt_static_str_atom(wm, rt, m, op.c);
            w_local_set(b, T0);
            w_has_tag_local(b, T0, TAG_STR);
            w_if(b, WT_I32);
                w_local_get(b, T0); w_i32_wrap_i64(b); w_local_tee(b, S0);
                w_i32_const(b, -1); w_call(b, rt.fn_utf16_at);
                w_i32_const(b, prefix+suffix+1); w_i32_eq(b);
                w_if(b, WT_I32);
                    w_local_get(b, S0); w_i32_const(b, 0); w_i32_const(b, prefix);
                    w_call(b, rt.fn_str_slice); w_i32_wrap_i64(b);
                    w_i32_const(b, rt_static_str_atom(wm, rt, m, op.a)); w_call(b, rt.fn_str_eq);
                    if suffix > 0 {
                        w_local_get(b, S0); w_i32_const(b, -suffix); w_local_get(b, S0); w_i32_load(b, 0);
                        w_call(b, rt.fn_str_slice); w_i32_wrap_i64(b);
                        w_i32_const(b, rt_static_str_atom(wm, rt, m, op.b)); w_call(b, rt.fn_str_eq);
                        w_i32_and(b);
                    }
                    w_local_get(b, S0); w_i32_const(b, prefix); w_call(b, rt.fn_utf16_at);
                    w_local_tee(b, S1); w_i32_const(b, 3); w_i32_shr_u(b); w_i32_load8_u(b, mask+8);
                    w_local_get(b, S1); w_i32_const(b, 7); w_i32_and(b); w_i32_shr_u(b);
                    w_i32_and(b);
                w_else(b); w_i32_const(b, 0); w_end(b);
            w_else(b); w_i32_const(b, 0); w_end(b);
        } else if c == IR_SOURCE_REGEX {
            w_i32_wrap_i64(b); w_i32_const(b, 1); w_i32_const(b, -1); w_call(b, rt.fn_str_slice);
            w_push_static_str_atom(b, wm, rt, m, 0);
            w_call(b, rt.fn_regex_new);
        } else if c == IR_SOURCE_HASH {
            w_call(b, rt.fn_collection_hash); w_i32_const(b, op.a); w_i32_and(b); w_i64_extend_i32_u(b);
        } else if c == IR_SOURCE_BUCKET {
            w_i64_const(b, op.a); w_i64_eq(b);
        } else if c == IR_BOUND_TARGET {
            w_local_set(b, T0);
            w_has_tag_local(b, T0, TAG_FN);
            w_if(b, WT_I64);
                w_local_get(b, T0); w_i32_wrap_i64(b); w_local_tee(b, S0); w_i32_load(b, 0);
                w_i32_const(b, OK_FN); w_i32_eq(b);
                w_local_get(b, S0); w_i32_load(b, 20); w_i32_const(b, OF_BOUND); w_i32_and(b);
                w_i32_eqz(b); w_i32_eqz(b); w_i32_and(b);
                w_if(b, WT_I64);
                    w_local_get(b, S0); w_i32_load(b, 48); w_i32_load(b, 24); w_i32_const(b, op.a); w_i32_eq(b);
                    w_if(b, WT_I64);
                        w_local_get(b, S0); w_i32_load(b, 28); w_i64_extend_i32_u(b); w_i64_const(b, TAG_FN); w_i64_or(b);
                    w_else(b); cg_primitive(b, rt, JS_UNDEF); w_end(b);
                w_else(b); cg_primitive(b, rt, JS_UNDEF); w_end(b);
            w_else(b); cg_primitive(b, rt, JS_UNDEF); w_end(b);
        } else if c == IR_BOUND_ARGS {
            w_i32_wrap_i64(b); w_i32_load(b, 48); w_i64_extend_i32_u(b); w_i64_const(b, TAG_ARR); w_i64_or(b);
        } else if c == IR_SOURCE_LIST {
            w_local_set(b, T0);
            if op.a != 0 {
                w_local_get(b, T0); cg_primitive(b, rt, JS_NULL); w_i64_eq(b);
                w_local_get(b, T0); cg_primitive(b, rt, JS_UNDEF); w_i64_eq(b); w_i32_or(b);
                w_if(b, WT_VOID);
                    w_i32_const(b, 0); w_call(b, rt.fn_new_arr); w_local_set(b, T0);
                w_end(b);
            }
            w_argument_length(b, wm, rt, m, T0, S0);
            w_collect_arguments(b, rt, T0, S0, S1, T1);
            w_local_get(b, T1);
        } else if c == IR_SOURCE_STRINGS {
            w_local_tee(b, T1); w_i32_wrap_i64(b); w_i32_load(b, 24); w_local_set(b, S0);
            // All argument reads precede the constructor's ToString
            // conversions. Only mutate our private dense snapshot.
            w_local_get(b, T1); w_i32_wrap_i64(b); w_i32_load(b, 32); w_local_set(b, S2);
            // Reflect.apply(call, ctor, [receiver, ...args]) must
            // preserve the receiver without calling its toString.
            if op.a != 0 {
                w_local_get(b, S0); w_if(b, WT_VOID);
                    rx_step(b, S0, -1); rx_step(b, S2, 8);
                w_end(b);
            }
            w_block(b, WT_VOID); w_loop(b, WT_VOID);
                w_local_get(b, S0); w_i32_eqz(b); w_br_if(b, 1);
                w_local_get(b, S2); w_i64_load(b, 0); rx_string(b, wm, rt, m, T0);
                w_local_get(b, S2); w_local_get(b, T0); w_i64_store(b, 0);
                w_local_get(b, S2); w_i32_const(b, 8); w_i32_add(b); w_local_set(b, S2);
                w_local_get(b, S0); w_i32_const(b, 1); w_i32_sub(b); w_local_set(b, S0);
                w_br(b, 0);
            w_end(b); w_end(b);
            w_local_get(b, T1);
        } else if c == IR_LIST_ARG {
            w_i32_wrap_i64(b); w_local_tee(b, S0); w_i32_load(b, 24);
            if op.a < 0 {
                w_f64_convert_i32_u(b); w_call(b, rt.fn_box_f64);
            } else {
                w_i32_const(b, op.a); w_i32_gt_u(b);
                w_if(b, WT_I64); w_local_get(b, S0); w_i32_load(b, 32); w_i64_load(b, op.a * 8);
                w_else(b); cg_primitive(b, rt, JS_UNDEF); w_end(b);
            }
        } else if c == IR_SOURCE_PROTO {
            // CreateDynamicFunction parses before reading the prototype.
            // The new closure is still private until this Get succeeds.
            let nt = js_loc_base + op.b;
            let protos: i64[4] = [rt.g_fn_proto, rt.g_async_fn_proto, rt.g_gen_fn_proto, rt.g_async_gen_fn_proto];
            w_local_get(b, js_loc_base + op.c); w_i32_wrap_i64(b);
            w_constructor_proto(b, wm, rt, m, nt, T0, protos[op.a - SOURCE_FUNCTION]);
            w_i32_store(b, 4);
        } else if c == IR_SOURCE_ENTER {
            w_global_get(b, rt.g_realm); w_i64_extend_i32_u(b);
            if op.a == SOURCE_SHADOW {
                let recv = js_loc_base + op.c;
                w_has_tag_local(b, recv, TAG_OBJ);
                w_if(b, WT_I32);
                    w_local_get(b, recv); w_i32_wrap_i64(b); w_i32_load(b, 0);
                    w_i32_const(b, OK_SHADOW_REALM); w_i32_ne(b);
                w_else(b); w_i32_const(b, 1); w_end(b);
                w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Incompatible ShadowRealm receiver"); w_end(b);
                w_local_get(b, recv); w_i32_wrap_i64(b); w_i32_load(b, 24);
            } else {
                w_local_get(b, js_loc_base + op.b); w_i32_wrap_i64(b); w_i32_load(b, 52);
            }
            w_call(b, rt.fn_enter_realm);
        } else if c == IR_SOURCE_RESTORE {
            w_i32_wrap_i64(b); w_call(b, rt.fn_enter_realm);
        } else if c == IR_SHADOW_VALUE {
            w_call(b, rt.fn_shadow_value);
        } else if c == IR_REALM_GLOBAL {
            w_global_get(b, rt.g_global_obj); w_i64_extend_i32_u(b); w_i64_const(b, TAG_OBJ); w_i64_or(b);
        } else if c == IR_AGENT_START {
            let count = op.a + 2;
            cg_spill_args(b, rt, count, S0, T0);
            w_local_set(b, T1); w_local_set(b, T0);
            w_local_get(b, S0); w_i32_const(b, count * 8); w_i32_add(b); w_global_set(b, rt.g_arg_sp);
            w_has_tag_local(b, T0, TAG_FN);
            w_if(b, WT_I32);
                w_local_get(b, T0); w_i32_wrap_i64(b); w_local_tee(b, S1);
                w_i32_load(b, 0); w_i32_const(b, OK_FN); w_i32_eq(b);
                w_local_get(b, S1); w_i32_load(b, 36); w_i32_const(b, BI_AGENT_START); w_i32_eq(b); w_i32_and(b);
            w_else(b); w_i32_const(b, 0); w_end(b);
            w_if(b, WT_I64);
                w_i32_const(b, BI_AGENT_LINKED); w_local_get(b, T1);
                w_local_get(b, S0); w_i32_const(b, count); cg_primitive(b, rt, JS_UNDEF); w_call(b, rt.fn_call_builtin);
            w_else(b);
                w_local_get(b, T0); w_local_get(b, T1); w_local_get(b, S0);
                w_i32_const(b, 1); cg_primitive(b, rt, JS_UNDEF); w_call(b, rt.fn_call);
            w_end(b);
            w_local_get(b, S0); w_global_set(b, rt.g_arg_sp);
        } else if c == IR_DECORATE || c == IR_INITIALIZERS {
            let count = if c == IR_DECORATE { 10 } else { 3 };
            let bi = if c == IR_DECORATE { BI_DECORATE } else if op.a == 1 { BI_RUN_TRANSFORMS } else { BI_RUN_EXTRAS };
            cg_spill_args(b, rt, count, S0, T0);
            w_local_get(b, S0); w_i32_const(b, count * 8); w_i32_add(b); w_global_set(b, rt.g_arg_sp);
            w_i32_const(b, bi); cg_primitive(b, rt, JS_UNDEF); w_local_get(b, S0); w_i32_const(b, count); cg_primitive(b, rt, JS_UNDEF);
            w_call(b, rt.fn_call_builtin); w_local_get(b, S0); w_global_set(b, rt.g_arg_sp);
        } else if c == IR_SET_FIELD_KEY {
            let ctor = ir.funcs[op.c];
            w_local_set(b, T0);
            w_local_get(b, js_loc_base + op.b); w_i32_wrap_i64(b); w_i32_load(b, 28);
            w_local_get(b, T0); w_i64_store(b, field_key_offset(rt, ctor, op.a));
        } else if c == IR_FIELD_KEY {
            w_local_get(b, 0); w_i64_load(b, field_key_offset(rt, f, op.a));
        } else if c == IR_CLOSURE || c == IR_BORROW_ARROW || c == IR_CLOSURE_ENV {
            let tf = ir.funcs[op.a];
            // The slot after the upvalues records the class home object.
            // new.target may be a further subclass and cannot stand in for it.
            // Named function expressions bind the function itself. They
            // never also have a method home object.
            let self_binding = (tf.flags & FN_EXPR) != 0 && tf.name_atom >= 0;
            let extra = if tf.mapped_args { 16 } else if op.b == 0 && !self_binding { 0 } else { 8 };
            let has_env = tf.upval_len != 0 || extra != 0;
            if c != IR_CLOSURE_ENV { w_i32_const(b, rt.js_table_slots[op.a]); }
            if has_env {
                let helper = rt.capture_helpers[cg_capture_width(rt, tf, op)];
                let inline_vector = !rt.direct_capture[op.a] && helper < 0;
                if inline_vector {
                    w_i32_const(b, rt.capture_bytes[tf.id] + extra + tf.field_key_count * 8);
                    w_call(b, rt.fn_alloc);
                    w_local_set(b, S2);
                }
                for u in tf.upval_len {
                    let uv = ir.upvals[tf.upval_start + u];
                    if inline_vector { w_local_get(b, S2); }
                    if ir.capture_modes[tf.upval_start+u] == CAP_VALUE {
                        if uv.from_local { w_local_get(b, js_loc_base + uv.parent_idx); }
                        else {
                            w_local_get(b, 0); w_i64_load(b, rt.capture_offsets[f.upval_start+uv.parent_idx]);
                        }
                        w_i64_store(b, rt.capture_offsets[tf.upval_start+u]);
                        continue;
                    }
                    if uv.parent_idx < 0 {
                        w_i32_const(b, 8); w_call(b, rt.fn_alloc); w_local_tee(b, S0);
                        w_i64_const(b, 0); w_i64_store(b, 0); w_local_get(b, S0);
                    } else if uv.from_local {
                        w_local_get(b, js_loc_base + uv.parent_idx);
                        w_i32_wrap_i64(b);
                    } else {
                        cg_capture_word(b, rt, f, uv.parent_idx);
                    }
                    if inline_vector { w_i32_store(b, rt.capture_offsets[tf.upval_start+u]); }
                }
                if inline_vector { w_local_get(b, S2); }
                else if helper >= 0 { w_call(b, helper); }
                // A direct cell is already on the stack.
            }
            if !has_env { w_i32_const(b, 0); }
            if c == IR_CLOSURE_ENV {
                // Extend even the null pointer. An i64 literal in a local
                // makes Liftoff spill it again at each exception edge.
                w_i64_extend_i32_u(b);
                continue;
            }
            w_i32_const(b, tf.arity);
            let simple = (tf.flags & (FN_GEN | FN_ASYNC | FN_CONSTRUCTOR)) == 0;
            let method = simple && (tf.flags & (FN_METHOD | FN_ARROW)) != 0;
            let ordinary = simple && !method && tf.is_strict;
            let name = if op.c > 0 { op.c - 1 } else if tf.name_atom >= 0 { tf.name_atom } else { ATOM_EMPTY };
            if method || ordinary {
                w_i32_const(b, rt_static_str_atom(wm, rt, m, if op.c < 0 { ATOM_EMPTY } else { name }));
                if ordinary {
                    if rt.fn_new_ordinary < 0 {
                        rt.fn_new_ordinary = wm_reserve_func(wm, rt.ty_new_fn);
                        emit_new_ordinary(wm, rt, m);
                    }
                    w_call(b, rt.fn_new_ordinary);
                } else {
                    w_call(b, if c == IR_BORROW_ARROW { rt.fn_borrow_arrow } else { rt.fn_new_method });
                }
            } else {
                if (tf.flags & FN_GEN) != 0 {
                    w_i32_const(b, if (tf.flags & FN_ASYNC) != 0 { -2 } else { -1 });
                } else if (tf.flags & FN_ASYNC) != 0 { w_i32_const(b, -3); }
                else if !tf.is_strict && (tf.flags & FN_CONSTRUCTOR) == 0 { w_i32_const(b, -5); }
                else { w_i32_const(b, 0); }
                w_call(b, rt.fn_new_fn);
            }
            if extra != 0 {
                w_local_set(b, T0);
                w_local_get(b, S2);
                if op.b <= 0 { w_local_get(b, T0); }
                else { w_local_get(b, js_loc_base + op.b - 1); }
                w_i64_store(b, rt.capture_bytes[tf.id]);
                if tf.mapped_args {
                    w_local_get(b, S2); w_local_get(b, T0); w_i64_store(b, rt.capture_bytes[tf.id] + 8);
                }
                w_local_get(b, T0);
            }
            if op.c < 0 {
                w_local_set(b, T0);
                cg_method_name(b, wm, rt, m, js_loc_base - op.c - 1, T0, T1, "");
                w_local_get(b, T0);
            } else if !method && !ordinary && name != ATOM_EMPTY {
                w_local_tee(b, T0); w_i32_wrap_i64(b);
                w_push_static_str_atom(b, wm, rt, m, ATOM_NAME);
                w_push_static_str_atom(b, wm, rt, m, name);
                w_i32_const(b, PDF_CONFIG);
                w_call(b, rt.fn_prop_def_raw);
                w_local_get(b, T0);
            }
        } else if c == IR_ARRAY_CALL {
            if op.a == 1 { cg_primitive(b, rt, JS_UNDEF); }
            w_i32_const(b, rt.js_table_slots[op.b]);
            w_i32_const(b, ir.funcs[op.b].arity);
            w_i32_const(b, op.a);
            w_call(b, rt.fn_callback_call);
        } else if c == IR_CALL_DIRECT {
            // The callee is the captured environment. Preserve the JS entry
            // and trace frame, including proper tail transfer in strict code.
            var k = op.a;
            while k > 0 {
                k -= 1;
                w_local_set(b, T2 + k);
            }
            w_local_set(b, T1);
            w_i32_wrap_i64(b); w_local_get(b, T1);
            for j in rt.js_fast_arity[op.b] {
                if j < op.a { w_local_get(b, T2+j); }
                else { cg_primitive(b, rt, JS_UNDEF); }
            }
            if op.c == 1 && (f.flags & FN_CONSTRUCTOR) == 0 && try_catch_stack.len == 0 {
                w_trace_leave(b, rt); w_return_call(b, rt.js_fast_funcs[op.b]);
            } else { w_call(b, rt.js_fast_funcs[op.b]); }
        } else if (c == IR_CALL || c == IR_CALL_SPREAD) && op.c == 1 &&
                (f.flags & (FN_GEN | FN_ASYNC | FN_CONSTRUCTOR)) == 0 && try_catch_stack.len == 0 {
            // Budget the extra guard for recursive strict calls only.
            // Pop the already evaluated values once. A miss reconstructs
            // the same operand stack for the ordinary tail snapshot.
            if c == IR_CALL && is_fast && f.is_strict && op.b == fid && op.a > 0 && op.a <= fast_k {
                for j in op.a + 2 { w_local_set(b, T0 + op.a + 1 - j); }
                cg_fast_guard(b, rt, fid, T0, S1, S2, true);
                w_if(b, WT_VOID);
                    cg_fast_arguments(b, rt, op, S1, T1);
                    w_trace_leave(b, rt); w_return_call(b, rt.js_fast_funcs[fid]);
                w_end(b);
                for j in op.a + 2 { w_local_get(b, T0 + j); }
            }
            // A tail call has no caller left to pop an argument vector.
            // Use an independent snapshot, just as for spread calls.
            if c == IR_CALL {
                if op.a == 0 { w_i32_const(b, 0); }
                else {
                    w_i32_const(b, op.a * 8); w_call(b, rt.fn_alloc); w_local_set(b, S0);
                    var k = op.a;
                    while k > 0 {
                        k -= 1;
                        w_local_set(b, T0); w_local_get(b, S0); w_local_get(b, T0); w_i64_store(b, k * 8);
                    }
                    w_local_get(b, S0);
                }
                w_i32_const(b, op.a);
            } else {
                w_i32_wrap_i64(b); w_local_tee(b, S0); w_i32_load(b, 32);
                w_local_get(b, S0); w_i32_load(b, 24);
            }
            cg_primitive(b, rt, JS_UNDEF);
            w_trace_leave(b, rt); w_return_call(b, rt.fn_call);
        } else if c == IR_CALL {
            let argc = op.a;
            let hint_fid = op.b;
            if hint_fid > 0 && hint_fid < rt.js_fast_funcs.len && rt.js_fast_funcs[hint_fid] >= 0 && argc <= rt.js_fast_arity[hint_fid] {
                let checked = if f.ops_start + i - 1 == callback_site { callback_ok } else { -1 };
                let shared = if checked < 0 && fid != hint_fid { cg_guarded_adapter(wm, rt, ir, op) } else { -1 };
                if shared >= 0 { w_call(b, shared); }
                else {
                    var k: i64 = argc;
                    while k > 0 {
                        k -= 1;
                        w_local_set(b, T2 + k);
                    }
                    w_local_set(b, T1); // this_val
                    w_local_set(b, T0); // callee
                    cg_guarded_call(b, rt, ir, op, S0, T0, false, checked);
                }
            } else if op.c == CALL_BUFFER {
                w_call(b, rt.fn_encode_buffer);
            } else if op.c == CALL_LINK {
                w_call(b, rt.fn_batch_append);
            } else if op.c == CALL_PUSH {
                w_call(b, rt.fn_checked_push);
            } else if op.c == CALL_STRINGIFY {
                w_call(b, rt.fn_checked_stringify);
            } else if argc < rt.call_adapters.len && rt.call_adapters[argc] >= 0 {
                w_call(b, rt.call_adapters[argc]);
            } else {
                cg_spill_args(b, rt, argc, S0, T0);
                w_local_set(b, T1); // this_val
                w_local_set(b, T0); // callee
                if argc > 0 {
                    w_local_get(b, S0); w_i32_const(b, argc * 8); w_i32_add(b); w_global_set(b, rt.g_arg_sp);
                }
                w_local_get(b, T0);
                w_local_get(b, T1);
                w_local_get(b, S0);
                w_i32_const(b, argc);
                cg_primitive(b, rt, JS_UNDEF);
                w_call(b, rt.fn_call);
                if argc > 0 {
                    w_local_set(b, T2);
                    w_local_get(b, S0); w_global_set(b, rt.g_arg_sp);
                    w_local_get(b, T2);
                }
            }
        } else if c == IR_CALL_SPREAD {
            cg_primitive(b, rt, JS_UNDEF);
            w_call(b, rt.fn_call_spread);
        } else if c == IR_NEW {
            let argc = op.a;
            cg_spill_args(b, rt, argc, S0, T0);
            w_local_set(b, T0); // callee
            if argc > 0 {
                w_local_get(b, S0); w_i32_const(b, argc * 8); w_i32_add(b); w_global_set(b, rt.g_arg_sp);
            }
            w_local_get(b, T0);
            cg_primitive(b, rt, JS_UNDEF);
            w_local_get(b, S0);
            w_i32_const(b, argc);
            w_local_get(b, T0);
            w_call(b, rt.fn_new);
            if argc > 0 {
                w_local_set(b, T2);
                w_local_get(b, S0); w_global_set(b, rt.g_arg_sp);
                w_local_get(b, T2);
            }
        } else if c == IR_NEW_SPREAD {
            w_local_set(b, T1); // args_arr
            w_local_tee(b, T0); // callee
            cg_primitive(b, rt, JS_UNDEF);
            w_local_get(b, T1);
            w_local_get(b, T0);
            w_call(b, rt.fn_new_spread);
        } else if c == IR_CLASS_INIT {
            w_call(b, rt.fn_class_init);
        } else if c == IR_SUPER_CALL {
            let argc = op.a;
            cg_spill_args(b, rt, argc, S0, T0);
            w_local_set(b, T1); // new_target
            w_local_set(b, T0); // super_ctor
            if argc > 0 {
                w_local_get(b, S0); w_i32_const(b, argc * 8); w_i32_add(b); w_global_set(b, rt.g_arg_sp);
            }
            w_local_get(b, T0);
            cg_primitive(b, rt, JS_UNDEF);
            w_local_get(b, S0);
            w_i32_const(b, argc);
            w_local_get(b, T1);
            w_call(b, rt.fn_new);
            if argc > 0 {
                w_local_set(b, T2);
                w_local_get(b, S0); w_global_set(b, rt.g_arg_sp);
                w_local_get(b, T2);
            }
            cg_bind_super(b, wm, rt, m, f, js_loc_base, T0);
        } else if c == IR_SUPER_CALL_SPREAD {
            w_local_set(b, T2); // args_arr
            w_local_set(b, T1); // new_target
            w_local_set(b, T0); // super_ctor
            w_local_get(b, T0);
            cg_primitive(b, rt, JS_UNDEF);
            w_local_get(b, T2);
            w_local_get(b, T1);
            w_call(b, rt.fn_new_spread);
            cg_bind_super(b, wm, rt, m, f, js_loc_base, T0);
        } else if c == IR_PRINT_STR_LIT {
            let ptr, len = rt_static_print_line(wm, rt, m, op.a);
            w_i32_const(b, ptr);
            w_i32_const(b, len);
            w_call(b, rt.fn_write_bytes);
        } else if c == IR_PRINT_ARGS {
            let argc = op.a;
            let sp_ptr = rt_static_str(wm, rt, m, " ");
            let nl_ptr = rt_static_str(wm, rt, m, "\n");
            if argc == 0 {
                w_i32_const(b, nl_ptr + 8); w_i32_const(b, 1); w_call(b, rt.fn_write_bytes);
            } else {
                cg_spill_args(b, rt, argc, S0, T0);
                w_local_get(b, S0); w_i32_const(b, argc * 8); w_i32_add(b); w_global_set(b, rt.g_arg_sp);
                for k in argc {
                    if k > 0 {
                        w_i32_const(b, sp_ptr + 8); w_i32_const(b, 1); w_call(b, rt.fn_write_bytes);
                    }
                    w_local_get(b, S0); w_i64_load(b, k * 8);
                    w_call(b, rt.fn_print_val);
                }
                w_i32_const(b, nl_ptr + 8); w_i32_const(b, 1); w_call(b, rt.fn_write_bytes);
                w_local_get(b, S0); w_global_set(b, rt.g_arg_sp);
            }
            cg_primitive(b, rt, JS_UNDEF);
        } else if c == IR_BLOCK {
            w_block(b, WT_VOID);
        } else if c == IR_LOOP {
            if op.c > 0 && (ir.number_loops[op.c-1].latch > 0 || ir.number_loops[op.c-1].trips > 0) {
                let p = ir.number_loops[op.c-1];
                let start = b.len;
                var reason: i64 = -4;
                if budget > 0 {
                    if p.trips > 0 {
                        emit_prop_scan(wm, rt);
                        cg_cyclic_read(b, rt, ir, f, f.ops_start+i-1, p, js_loc_base, S0, T0, F0, owner_base, owners[..]);
                        if b.len - start > budget { b.resize(start, 0); }
                    } else {
                        cg_number_loop(b, ir, f.ops_start + i - 1, p, js_loc_base, owner_base + owner_count, F0+1, owner_base, owners[..]);
                        if b.len - start > min(budget, 512) { b.resize(start, 0); }
                        else if !cg_scalar_only(b[start..]) { reason = -5; b.resize(start, 0); }
                    }
                    budget -= b.len - start;
                }
                if b.len > start { has_region = true; }
                if ir.explain {
                    cg_loop_report(p, if is_fast { rt.js_fast_funcs[fid] } else { rt.js_wasm_funcs[fid] }, start, b.len-start, reason);
                }
            }
            w_loop(b, WT_VOID);
            if op.b != 0 && (!is_gen || plan.points[i-1].depth == 0) {
                let start = b.len;
                w_gc_checkpoint(b, rt, floor, js_loc_base, f.local_count, if is_gen { GEN_FRAME } else { -1 });
                if !is_gen { spills.push(WasmSpan { start: start, len: b.len-start }); }
            }
        } else if c == IR_IF {
            w_if(b, WT_VOID);
        } else if c == IR_IF_VAL {
            w_if(b, WT_I64);
        } else if c == IR_ELSE {
            w_else(b);
        } else if c == IR_END {
            w_end(b);
        } else if c == IR_BR {
            w_br(b, op.a);
        } else if c == IR_BR_IF {
            w_br_if(b, op.a);
        } else if c == IR_TRY_BEGIN {
            let sp_loc = try_sp_base + try_catch_stack.len;
            try_catch_stack.push(op.a);
            w_global_get(b, rt.g_arg_sp);
            w_local_set(b, sp_loc);
            w_block(b, WT_VOID);
            w_block(b, WT_I64);
            w_try_table_catch(b, WT_VOID, rt.tag_js_exn, 0);
        } else if c == IR_TRY_CATCH {
            let catch_local = try_catch_stack[try_catch_stack.len - 1];
            try_catch_stack.pop();
            let sp_loc = try_sp_base + try_catch_stack.len;
            w_end(b); // end try_table
            w_br(b, 1); // skip catch -> jump to end of outer block
            w_end(b); // end catch block (caught JSVal is on stack)
            w_local_set(b, js_loc_base + catch_local);
            w_local_get(b, sp_loc);
            w_global_set(b, rt.g_arg_sp);
            // IteratorClose can expose the iterator to a return getter.
            // Publish before the lookup, keeping its current index.
            if op.c > 0 { w_local_get(b, js_loc_base + op.c-1); w_call(b, rt.fn_batch_publish); }
        } else if c == IR_TRY_END {
            w_end(b); // end outer block
        } else if c == IR_THROW {
            w_throw(b, rt.tag_js_exn);
        } else if c == IR_THROW_ERR {
            w_i32_const(b, op.b);
            w_push_static_str_atom(b, wm, rt, m, op.a);
            w_call(b, rt.fn_throw_err);
        } else if c == IR_RETURN {
            if f.derived_this >= 0 {
                // Forward the uninitialized marker as well as primitive
                // results. Construct validates them outside the JS body.
                w_local_tee(b, T0);
                if f.this_cell >= 0 { w_local_get(b, js_loc_base + f.this_cell); w_i32_wrap_i64(b); w_i64_load(b, 0); }
                else { w_local_get(b, js_loc_base + f.derived_this); }
                w_local_get(b, T0); cg_primitive(b, rt, JS_UNDEF); w_i64_ne(b); w_select(b);
            }
            w_trace_leave(b, rt); w_return(b);
        } else if c == IR_AWAIT {
            w_call(b, rt.fn_await);
        } else if c == IR_PROMISE_RESOLVE {
            w_call(b, rt.fn_promise_resolve_val);
        } else if c == IR_PROMISE_REJECT {
            w_call(b, rt.fn_promise_reject_val);
        }
        if i == replacement_end {
            // Clear only after a successful slow call. A caught exception
            // leaves both the previous local and its offsets untouched.
            if split_local >= 0 { w_i64_const(b, 0); w_local_set(b, split_local); split_local = -1; }
            w_end(b);
            replacement_end = -1;
        }
    }

    if is_gen { w_end(b); w_end(b); }
    if is_gen || f.ops_len == 0 || ir.ops[f.ops_start + f.ops_len - 1].code != IR_RETURN {
        w_trace_leave(b, rt); cg_primitive(b, rt, JS_UNDEF); w_return(b);
    }
    w_end(b); w_unreachable(b); w_end(b);
    w_trace_leave(b, rt); w_throw(b, rt.tag_js_exn);
    let target_fidx = if is_fast { rt.js_fast_funcs[fid] } else { rt.js_wasm_funcs[fid] };
    // Certified scalar loops have already published exact byte offsets.
    if is_gen {
        gen_frame_layout(b, rt, plan, js_loc_base, f.local_count, resume_start, saves[..]);
    } else if !has_region {
        let arms = rt.outlines.len;
        if b.len >= 16384 {
            let layout = ArmLayout {
                fid: fid, target: target_fidx, params: param_count, i64_base: i64_base,
                roots: js_loc_base, floats: F0, total: F0+1+floats, floor: floor,
            };
            outline_returns(wm, rt, layout, b, spills[..]);
        }
        // Repeated checkpoints duplicate root saves even in small bodies.
        // Outlining replaces byte ranges and generates its own compact spills.
        if arms == rt.outlines.len && spills.len > 1 {
            gc_trim_spills(b, rt, floor, js_loc_base, f.local_count, spills[..]);
        }
    }
    wm_set_func_body(wm, target_fidx, num_i32_locals, num_i64_locals, 1 + floats, b[..]);
}

// Emit `_start` entry point after all data segments have stabilized.
fn cg_emit_start(wm: WasmModule&, rt: RtPlan&, m: Model&, ir: const IrModule&, embedded: bool) {
    // Allocate static error-reporting strings BEFORE locking down data_end / arg_stack_base / heap_start!
    let uncaught_ptr = rt_static_str(wm, rt, m, "Uncaught ");
    let nl_ptr = rt_static_str(wm, rt, m, "\n");
    let fallback_ptr = rt_static_str(wm, rt, m, "[object Object]");

    let overflow_ptr = rt_static_str(wm, rt, m, "Maximum call stack size exceeded");
    rt.arg_stack_base = rt_align16(rt.data_end + 1024);
    rt.heap_start = rt_align16(rt.arg_stack_base + 65536);

    // Keep headroom for builtin scratch arguments and exception creation.
    var window: u8[>..] = [];
    w_global_get(window, rt.g_arg_sp); w_local_tee(window, 1);
    w_i32_const(window, rt.heap_start - 1024); w_i32_gt_u(window);
    w_local_get(window, 0); w_i32_const(window, rt.heap_start - 1024);
    w_local_get(window, 1); w_i32_sub(window); w_i32_const(window, 3); w_i32_shr_u(window);
    w_i32_gt_u(window); w_i32_or(window);
    w_if(window, WT_VOID);
        w_i32_const(window, 3); w_i64_const(window, TAG_STR | overflow_ptr); w_call(window, rt.fn_throw_err);
    w_end(window);
    w_local_get(window, 1);
    wm_set_func_body(wm, rt.fn_arg_window, 1, 0, 0, window[..]);

    var b: u8[>..] = [];
    if embedded { embed_require_fresh(b, rt); }
    b.append(rt.static_fills[..]);
    // locals i32: 0=sptr; locals i64: 1=exn, 2=sval
    w_i32_const(b, rt.arg_stack_base); w_global_set(b, rt.g_arg_sp);
    w_i32_const(b, rt.heap_start); w_global_set(b, rt.g_gc_end);
    w_i32_const(b, rt.heap_start); w_global_set(b, rt.g_heap_ptr);
    w_call(b, rt.fn_init_realm);

    // Run top-level script & drain promise microtasks inside top-level exception catcher!
    w_block(b, WT_VOID);
    w_block(b, WT_I64);
    w_try_table_catch(b, WT_VOID, rt.tag_js_exn, 0);
        w_i32_const(b, 0); // env
        // Strict scripts retain global this. Only modules start with undefined.
        if ir.is_module {
            w_i64_const(b, JS_UNDEF);
        } else {
            w_global_get(b, rt.g_global_obj); w_i64_extend_i32_u(b); w_i64_const(b, TAG_OBJ); w_i64_or(b);
        }
        w_global_get(b, rt.g_arg_sp); // argv
        w_i32_const(b, 0);            // argc
        w_i64_const(b, JS_UNDEF);     // new_target
        w_call(b, rt.js_wasm_funcs[0]);
        w_drop(b);
        if rt.promises { drain_jobs(b, rt); }
        if ir.entry_unit > 0 {
            w_module_ptr(b, rt, ir.entry_unit * MODULE_SIZE); w_i32_load(b, 48); w_local_tee(b, 0);
            w_if(b, WT_VOID);
                w_local_get(b, 0); w_i32_load(b, 24); w_i32_const(b, 2); w_i32_eq(b);
                w_if(b, WT_VOID); w_local_get(b, 0); w_i64_load(b, 32); w_throw(b, rt.tag_js_exn); w_end(b);
                w_local_get(b, 0); w_i32_load(b, 24); w_i32_eqz(b);
                w_if(b, WT_VOID); w_i32_const(b, 13); w_call(b, rt.imp_proc_exit); w_end(b);
            w_end(b);
        }
    w_end(b);
    w_br(b, 1); // normal completion -> exit cleanly
    w_end(b);   // caught uncaught JS exception on stack!
    w_local_set(b, 1);
    // Reset arg_sp in case exception unwound mid-call.
    w_i32_const(b, rt.arg_stack_base); w_global_set(b, rt.g_arg_sp);
    w_i32_const(b, uncaught_ptr + 8); w_i32_const(b, 9); w_call(b, rt.fn_write_stderr);
    // Safely stringify caught exception (fallback if toString itself throws).
    w_block(b, WT_VOID);
    w_block(b, WT_I64);
    w_try_table_catch(b, WT_VOID, rt.tag_js_exn, 0);
        w_local_get(b, 1); w_call(b, rt.fn_to_str); w_local_set(b, 2);
    w_end(b);
    w_br(b, 1);
    w_end(b);
    w_drop(b);
    w_i64_const(b, TAG_STR | fallback_ptr); w_local_set(b, 2);
    w_end(b);
    w_local_get(b, 2); w_i32_wrap_i64(b); w_local_tee(b, 0);
    w_i32_const(b, 8); w_i32_add(b);
    w_local_get(b, 0); w_i32_load(b, 0);
    w_call(b, rt.fn_write_stderr);
    w_i32_const(b, nl_ptr + 8); w_i32_const(b, 1); w_call(b, rt.fn_write_stderr);
    w_i32_const(b, 1); w_call(b, rt.imp_proc_exit);
    w_end(b);

    wm_set_func_body(wm, rt.fn_start, 1, 2, 0, b[..]);
    wm.min_pages = ((rt.heap_start + 131072) + 65535) >> 16;
    if wm.min_pages < 4 { wm.min_pages = 4; }
}

// Main WebAssembly module codegen entrypoint.
// A table slot identifies a source range even when many closures share
// that slot. Keep nested function and class text only once, omit unrelated
// top-level code, and allocate a JS string lazily on reflection.
fn cg_function_sources(wm: WasmModule&, rt: RtPlan&, m: const Model&, ir: const IrModule&, sources: WasmDataSeg[>..]&) {
    if ir.funcs.len <= 1 { return; }
    // Sort only reflected ranges. A per-source-byte offset table costs
    // eight times the input, even for files with just one function.
    var ids: i64[>..] = [];
    for i in ir.funcs.len {
        let f = ir.funcs[i];
        if f.source_end > f.source_start { ids.push(i); }
    }
    var tmp: i64[>..] = [];
    tmp.resize(ids.len, 0);
    var counts: i64[>..] = [];
    counts.resize(256, 0);
    for pass in 4 {
        let shift = pass * 8;
        if (m.src.len >> shift) == 0 { break; }
        for i in 256 { counts[i] = 0; }
        for id in ids { counts[(ir.funcs[id].source_start >> shift) & 255] += 1; }
        var cursor: i64 = 0;
        for i in 256 {
            let count = counts[i];
            counts[i] = cursor;
            cursor += count;
        }
        for id in ids {
            let digit = (ir.funcs[id].source_start >> shift) & 255;
            tmp[counts[digit]] = id;
            counts[digit] += 1;
        }
        for i in ids.len { ids[i] = tmp[i]; }
    }
    var bytes: u8[>..] = [];
    rt.function_sources = rt_align8(rt.data_end);
    bytes.resize(wm.table_funcs.len * 8, 0);
    var end: i64 = 0;
    for fid in ids {
        let f = ir.funcs[fid];
        if end < f.source_start { end = f.source_start; }
        let addr = rt.function_sources + bytes.len - (end - f.source_start);
        if end < f.source_end {
            bytes.append(m.src[end..f.source_end]);
            end = f.source_end;
        }
        let base = rt.js_table_slots[fid] * 8;
        for i in 4 {
            bytes[base + i] = ((addr >> (8 * i)) & 255) as! u8;
            bytes[base + 4 + i] = (((f.source_end - f.source_start) >> (8 * i)) & 255) as! u8;
        }
    }
    // Module initializers span their original source. Leave these bytes
    // reserved in the entry and install them with the lazy functions.
    var cursor: i64 = 0;
    for chunk in ir.chunks {
        let f = ir.funcs[chunk.last];
        let base = rt.js_table_slots[chunk.last] * 8;
        var addr: i64 = 0;
        for i in 4 { addr |= (bytes[base+i] as i64) << (8*i); }
        let count = f.source_end - f.source_start;
        if count <= 0 || addr < rt.function_sources + cursor {
            sources.push(WasmDataSeg {});
            continue;
        }
        wm_add_data(wm, rt.function_sources+cursor, bytes[cursor..addr-rt.function_sources]);
        sources.push(WasmDataSeg { offset: addr, start: f.source_start, len: count });
        cursor = addr - rt.function_sources + count;
    }
    wm_add_data(wm, rt.function_sources+cursor, bytes[cursor..]);
    rt.data_end = rt_align8(rt.function_sources + bytes.len);
}

// Keep diagnostic indices beside the actual reservations. Optional helpers
// retain their -1 sentinel when the application does not request them.
fn cg_effect_symbols(rt: const RtPlan&, ir: const IrModule&) {
    var out: u8[>..] = [];
    format(out, "{\"scope\":\"runtime\",\"symbols\":{\"start\":", rt.fn_start);
    format(out, ",\"gc_mark\":", rt.fn_gc_mark, ",\"gc_collect\":", rt.fn_gc_collect);
    format(out, ",\"alloc_raw\":", rt.fn_alloc_raw, ",\"alloc\":", rt.fn_alloc);
    format(out, ",\"to_bool\":", rt.fn_to_bool, ",\"to_prim\":", rt.fn_to_prim);
    format(out, ",\"to_num\":", rt.fn_to_num, ",\"to_str\":", rt.fn_to_str);
    format(out, ",\"num_to_str\":", rt.fn_num_to_str, ",\"str_to_num\":", rt.fn_str_to_num);
    format(out, ",\"add\":", rt.fn_add, ",\"throw_err\":", rt.fn_throw_err);
    format(out, ",\"uri\":", rt.fn_uri, ",\"split_join_guard\":", rt.fn_split_join_guard);
    format(out, ",\"replace_all_guard\":", rt.fn_replace_all_guard, ",\"replace_map\":", rt.fn_replace_map);
    format(out, ",\"str_alloc\":", rt.fn_str_alloc, ",\"str_concat\":", rt.fn_str_concat);
    format(out, ",\"str_append\":", rt.fn_str_append, ",\"str_eq\":", rt.fn_str_eq);
    format(out, ",\"str_cmp\":", rt.fn_str_cmp, ",\"str_offset\":", rt.fn_str_offset);
    format(out, ",\"str_slice\":", rt.fn_str_slice, ",\"str_index_of\":", rt.fn_str_index_of);
    format(out, ",\"new_obj\":", rt.fn_new_obj, ",\"new_literal\":", rt.fn_new_literal);
    format(out, ",\"new_record\":", rt.fn_new_record, ",\"callback_call\":", rt.fn_callback_call);
    format(out, ",\"new_arr\":", rt.fn_new_arr, ",\"prop_bucket\":", rt.fn_prop_bucket);
    format(out, ",\"prop_find_own\":", rt.fn_prop_find_own, ",\"prop_append\":", rt.fn_prop_append);
    format(out, ",\"prop_def_raw\":", rt.fn_prop_def_raw, ",\"prop_get\":", rt.fn_prop_get);
    format(out, ",\"prop_set\":", rt.fn_prop_set, ",\"prop_del\":", rt.fn_prop_del);
    format(out, ",\"new_method\":", rt.fn_new_method, ",\"new_fn\":", rt.fn_new_fn);
    format(out, ",\"new_ordinary\":", rt.fn_new_ordinary);
    format(out, ",\"call\":", rt.fn_call, ",\"new_spread\":", rt.fn_new_spread);
    format(out, ",\"json_grow\":", rt.fn_json_grow, ",\"json_write_str\":", rt.fn_json_write_str);
    format(out, ",\"json_check_record\":", rt.fn_json_check_record, ",\"json_append\":", rt.fn_json_append);
    format(out, ",\"json_plain\":", rt.fn_json_plain, ",\"json_keys\":", rt.fn_json_keys);
    format(out, ",\"json_scalar\":", rt.fn_json_scalar, ",\"json_options\":", rt.fn_json_options);
    format(out, ",\"json_revive\":", rt.fn_json_revive, ",\"json_prepare\":", rt.fn_json_prepare);
    format(out, ",\"json_stringify\":", rt.fn_json_stringify, ",\"json_string\":", rt.fn_json_string);
    format(out, ",\"json_parse_inner\":", rt.fn_json_parse_inner, ",\"json_parse\":", rt.fn_json_parse);
    format(out, ",\"rx_slice\":", rt.fn_rx_slice, ",\"promise_drain\":", rt.fn_promise_drain);
    format(out, ",\"await\":", rt.fn_await, ",\"call_builtin\":", rt.fn_call_builtin);
    format(out, ",\"arg_window\":", rt.fn_arg_window, ",\"trace_enter\":", rt.fn_trace_enter);
    format(out, ",\"short_decimal\":", rt.fn_short_decimal, ",\"fmod\":", rt.fn_fmod_f64);
    format(out, ",\"seq\":", rt.fn_seq, ",\"ascii\":", rt.fn_ascii);
    format(out, ",\"borrow_literal\":", rt.fn_borrow_literal, ",\"literal_field\":", rt.fn_literal_field);
    format(out, ",\"record_slot\":", rt.fn_record_slot, ",\"cached_get\":", rt.fn_cached_get);
    format(out, ",\"length_get\":", rt.fn_length_get);
    format(out, ",\"byte_length_get\":", rt.fn_byte_length_get);
    format(out, ",\"get_receiver\":", rt.fn_get_receiver, ",\"utf16_at\":", rt.fn_utf16_at);
    format(out, ",\"arr_set\":", rt.fn_arr_set, ",\"arr_push\":", rt.fn_arr_push);
    format(out, ",\"iter_guard\":", rt.fn_iter_guard);
    format(out, ",\"index_read\":", rt.fn_index_read, ",\"iter_step\":", rt.fn_iter_step);
    format(out, ",\"get_push\":", rt.fn_get_push);
    format(out, ",\"batch_append\":", rt.fn_batch_append, ",\"batch_publish\":", rt.fn_batch_publish);
    format(out, ",\"checked_push\":", rt.fn_checked_push);
    format(out, ",\"regex_methods\":", rt.fn_regex_methods, ",\"checked_stringify\":", rt.fn_checked_stringify);
    for argc in rt.call_adapters.len {
        if rt.call_adapters[argc] >= 0 { format(out, ",\"call_adapter.", argc, "\":", rt.call_adapters[argc]); }
    }
    out.append(rt.builtin_symbols[..]);
    format(out, ",\"box_f64\":", rt.fn_box_f64, ",\"typeof\":", rt.fn_typeof);
    format(out, ",\"eq\":", rt.fn_eq, ",\"in\":", rt.fn_in);
    format(out, ",\"instanceof\":", rt.fn_instanceof, ",\"ordinary_instanceof\":", rt.fn_ordinary_instanceof);
    format(out, ",\"collection_hash\":", rt.fn_collection_hash, ",\"encode_point\":", rt.fn_encode_point);
    format(out, ",\"encode_buffer\":", rt.fn_encode_buffer);
    format(out, ",\"utf8_encode\":", rt.fn_utf8_encode, ",\"utf8_decode\":", rt.fn_utf8_decode);
    format(out, ",\"utf8_strict\":", rt.fn_utf8_strict);
    format(out, ",\"typed_index\":", rt.fn_typed_index, ",\"typed_length\":", rt.fn_typed_length);
    format(out, ",\"own_attributes\":", rt.fn_own_attributes, ",\"index_key\":", rt.fn_index_key);
    format(out, ",\"enum_next\":", rt.fn_enum_next, ",\"prop_scan\":", rt.fn_prop_scan);
    format(out, ",\"new\":", rt.fn_new, ",\"promise_static\":", rt.fn_promise_static);
    format(out, ",\"rx_units\":", rt.fn_rx_units, ",\"rx_compile\":", rt.fn_rx_compile);
    format(out, ",\"rx_atom\":", rt.fn_rx_atom, ",\"rx_run\":", rt.fn_rx_run);
    format(out, ",\"regex_replace\":", rt.fn_regex_replace, ",\"regex_exec\":", rt.fn_regex_exec);
    // Use the same function IDs as dump-ir. A fast entry, generic entry
    // and shared call guard can all have separate native address ranges.
    for i in ir.funcs.len {
        format(out, ",\"js.", i, "\":", rt.js_wasm_funcs[i]);
        if rt.js_fast_funcs[i] >= 0 { format(out, ",\"js_fast.", i, "\":", rt.js_fast_funcs[i]); }
        if rt.guards[i].id >= 0 { format(out, ",\"guard.", i, "\":", rt.guards[i].id); }
    }
    for arm in rt.outlines {
        format(out, ",\"arm.", arm.fid, ".", arm.offset, "\":", arm.index);
    }
    // Chunk definitions preserve contiguous order after their imported functions.
    out.append("},\"chunk_first\":{");
    for i in ir.chunks.len {
        if i > 0 { out.append(","); }
        let chunk = ir.chunks[i];
        format(out, "\"", chunk.unit, "\":", rt.js_wasm_funcs[chunk.first]);
    }
    out.append("},\"chunk_arms\":{");
    for i in ir.chunks.len {
        if i > 0 { out.append(","); }
        let chunk = ir.chunks[i];
        format(out, "\"", chunk.unit, "\":[");
        var first = true;
        for arm in rt.outlines {
            if arm.fid < chunk.first || arm.fid > chunk.last { continue; }
            if !first { out.push(44); }
            first = false;
            format(out, arm.index);
        }
        out.push(93);
    }
    out.append("},\"resumable\":[");
    var comma = false;
    for i in ir.funcs.len {
        if (ir.funcs[i].flags & (FN_ASYNC | FN_GEN)) == 0 { continue; }
        if comma { out.append(","); }
        format(out, rt.js_wasm_funcs[i]);
        comma = true;
    }
    out.append("]}\n");
    write_stderr(out[..]);
}

fn codegen_module(m: Model&, ir: const IrModule&, out: u8[>..]&, test_host: bool, can_block: bool, embedded: bool, chunk_dir: const u8[:]) {
    if !embedded && cg_is_minimal_wasi(ir) {
        if ir.explain { write_stderr("{\"scope\":\"minimal-wasi\"}\n"); }
        cg_emit_minimal_wasi(m, ir, out);
        return;
    }

    var wm = WasmModule {};
    var rt = RtPlan {};
    rt.empty_constructors = ir.empty_constructors;

    // 1. Register function types.
    var empty: u8[0] = [];
    var p_i32: u8[1] = [WT_I32];
    var p_i64: u8[1] = [WT_I64];
    var p_f64: u8[1] = [WT_F64];
    var p_i32_i32: u8[2] = [WT_I32, WT_I32];
    var p_i32_i64: u8[2] = [WT_I32, WT_I64];
    var p_i64_i32: u8[2] = [WT_I64, WT_I32];
    var p_i64_i64: u8[2] = [WT_I64, WT_I64];
    var p_f64_f64: u8[2] = [WT_F64, WT_F64];
    var p_i32_i32_i32: u8[3] = [WT_I32, WT_I32, WT_I32];
    var p_i32_i32_i64: u8[3] = [WT_I32, WT_I32, WT_I64];
    var p_i32_i64_i32: u8[3] = [WT_I32, WT_I64, WT_I32];
    var p_i64_i64_i32: u8[3] = [WT_I64, WT_I64, WT_I32];
    var p_i64_i64_i64: u8[3] = [WT_I64, WT_I64, WT_I64];
    var p_i32x4: u8[4] = [WT_I32, WT_I32, WT_I32, WT_I32];
    var p_i32_i64_i64_i32: u8[4] = [WT_I32, WT_I64, WT_I64, WT_I32];
    var p_i64_i64_i64_i32: u8[4] = [WT_I64, WT_I64, WT_I64, WT_I32];
    var p_i64x4: u8[4] = [WT_I64, WT_I64, WT_I64, WT_I64];
    var p_js_fn: u8[5] = [WT_I32, WT_I64, WT_I32, WT_I32, WT_I64];
    var p_call: u8[5] = [WT_I64, WT_I64, WT_I32, WT_I32, WT_I64];

    rt.ty_void_void = wm_add_type(wm, empty[..], empty[..]);
    let ty_void_i64 = wm_add_type(wm, empty[..], p_i64[..]);
    let ty_i32_void = wm_add_type(wm, p_i32[..], empty[..]);
    let ty_i64_void = wm_add_type(wm, p_i64[..], empty[..]);
    rt.ty_exn_tag = ty_i64_void;
    rt.ty_i32_i32 = wm_add_type(wm, p_i32[..], p_i32[..]);
    let ty_i32_i64 = wm_add_type(wm, p_i32[..], p_i64[..]);
    let ty_i32_f64 = wm_add_type(wm, p_i32[..], p_f64[..]);
    rt.ty_i32_i32_void = wm_add_type(wm, p_i32_i32[..], empty[..]);
    let ty_i32_i64_void = wm_add_type(wm, p_i32_i64[..], empty[..]);
    rt.ty_i64_i64 = wm_add_type(wm, p_i64[..], p_i64[..]);
    rt.ty_i64_i32 = wm_add_type(wm, p_i64[..], p_i32[..]);
    rt.ty_i64_f64 = wm_add_type(wm, p_i64[..], p_f64[..]);
    rt.ty_f64_i64 = wm_add_type(wm, p_f64[..], p_i64[..]);
    rt.ty_f64_f64 = wm_add_type(wm, p_f64[..], p_f64[..]);
    rt.ty_f64_f64_f64 = wm_add_type(wm, p_f64_f64[..], p_f64[..]);
    rt.ty_i64_i64_i64 = wm_add_type(wm, p_i64_i64[..], p_i64[..]);
    rt.ty_i64_i64_i32 = wm_add_type(wm, p_i64_i64[..], p_i32[..]);
    let ty_i64_i32_i64 = wm_add_type(wm, p_i64_i32[..], p_i64[..]);
    rt.ty_i32_i32_i32 = wm_add_type(wm, p_i32_i32[..], p_i32[..]);
    let ty_i32_i32_i64 = wm_add_type(wm, p_i32_i32[..], p_i64[..]);
    rt.ty_i32_i64_i32 = wm_add_type(wm, p_i32_i64[..], p_i32[..]);
    let ty_i32_i32_i64_void = wm_add_type(wm, p_i32_i32_i64[..], empty[..]);
    let ty_i64_i64_i32_void = wm_add_type(wm, p_i64_i64_i32[..], empty[..]);
    let ty_i64_i64_i64_i64 = wm_add_type(wm, p_i64_i64_i64[..], p_i64[..]);
    let ty_i32_i32_i32_i32 = wm_add_type(wm, p_i32_i32_i32[..], p_i32[..]);
    rt.ty_str_slice = wm_add_type(wm, p_i32_i32_i32[..], p_i64[..]);
    let ty_fd_write = wm_add_type(wm, p_i32x4[..], p_i32[..]);
    let ty_clock = wm_add_type(wm, p_i32_i64_i32[..], p_i32[..]);
    rt.ty_new_fn = wm_add_type(wm, p_i32x4[..], p_i64[..]);
    rt.ty_i32_i64_i64_i32_i64 = wm_add_type(wm, p_i32_i64_i64_i32[..], empty[..]);
    rt.ty_i64_i64_i64_i32_i64 = wm_add_type(wm, p_i64_i64_i64_i32[..], p_i64[..]);
    let ty_call_spread = wm_add_type(wm, p_i64x4[..], p_i64[..]);
    rt.ty_js_fn = wm_add_type(wm, p_js_fn[..], p_i64[..]);
    rt.ty_builtin = rt.ty_js_fn;
    rt.ty_call = wm_add_type(wm, p_call[..], p_i64[..]);

    // 2. Register WASI Preview 1 imports.
    var loader: i64 = -1;
    if ir.chunks.len > 0 { loader = wm_add_import_func(wm, "scriptw:chunks", "load", rt.ty_i32_i32); }
    if embedded {
        embed_imports(wm, rt, m, ty_fd_write, ty_i32_void, ty_clock);
    } else {
        rt.imp_fd_write = wm_add_import_func(wm, "wasi_snapshot_preview1", "fd_write", ty_fd_write);
        rt.imp_proc_exit = wm_add_import_func(wm, "wasi_snapshot_preview1", "proc_exit", ty_i32_void);
        rt.imp_clock_time_get = wm_add_import_func(wm, "wasi_snapshot_preview1", "clock_time_get", ty_clock);
    }

    // 3. Register JS exception tag.
    rt.tag_js_exn = wm_add_tag(wm, rt.ty_exn_tag);

    // 4. Register runtime globals.
    rt.g_primitive_base = wm.globals.len;
    for i in JS_TDZ - JS_UNDEF + 1 {
        wm_add_global_i64(wm, false, JS_UNDEF + i);
    }
    if ir.unit_count > 0 {
        rt.has_defer = ir.has_defer;
        rt.g_module_active = wm_add_global_i32(wm, true, 0);
        rt.entry_unit = ir.entry_unit;
        rt.module_cells = ir.unit_count * MODULE_SIZE;
        rt.module_bytes = rt.module_cells + ir.module_slots * 8;
        rt.fn_module_load = wm_reserve_func(wm, ty_i32_i64);
        rt.fn_module_job = wm_reserve_func(wm, ty_i32_i64);
        let ty_import = wm_add_type(wm, p_i64_i64_i32[..], p_i64[..]);
        rt.fn_dynamic_import = wm_reserve_func(wm, ty_import);
    }
    rt.gc_bins = rt.data_end; rt.data_end += GC_BIN_BYTES;
    rt.prop_cache = rt.data_end; rt.data_end += PROP_CACHE_BYTES;
    if (ir.needs & NEED_REGEX) != 0 { rt.rx_cache = rt.data_end; rt.data_end += RX_CACHE_BYTES; }
    if ir.guard_stringify { rt.json_results = rt.data_end; rt.data_end += JSON_RESULT_SLOTS * JSON_RESULT_SIZE; }
    if (ir.needs & NEED_ACTIVE_CALLS) != 0 {
        rt.frames_base = rt.data_end; rt.data_end += TRACE_FRAMES * ACTIVE_FRAME_SIZE;
        rt.fn_active_function = wm_reserve_func(wm, ty_i32_i32_i64);
    }
    rt.trace_base = rt.data_end; rt.data_end += TRACE_FRAMES * 4;
    rt.g_trace_depth = wm_add_global_i32(wm, true, 0);
    rt.g_gc_end = wm_add_global_i32(wm, true, 0);
    if ir.batches.len > 0 {
        rt.g_batch_owner = wm_add_global_i32(wm, true, 0);
        rt.g_batch_spare = wm_add_global_i32(wm, true, 0);
    }
    if ir.borrow_records || ir.borrow_arrows { rt.g_borrowed = wm_add_global_i32(wm, true, 0); }
    if ir.borrow_records { rt.g_spare_record = wm_add_global_i32(wm, true, 0); }
    if ir.borrow_arrows { rt.g_spare_arrow = wm_add_global_i32(wm, true, 0); }
    rt.g_gc_reused = wm_add_global_i32(wm, true, 0);
    rt.g_run_ptr = wm_add_global_i32(wm, true, 0);
    rt.g_run_limit = wm_add_global_i32(wm, true, 0);
    rt.g_run_base = wm_add_global_i32(wm, true, 0);
    rt.g_gc_requested = wm_add_global_i32(wm, true, 0);
    rt.g_gc_floor = wm_add_global_i32(wm, true, 0);
    rt.g_gc_roots_end = wm_add_global_i32(wm, true, 0);
    rt.g_gc_running = wm_add_global_i32(wm, true, 0);
    rt.g_gc_work = wm_add_global_i32(wm, true, 0);
    if embedded {
        // Numeric accounting must stay outside the traced JS globals.
        rt.g_gc_call_start = wm_add_global_i32(wm, true, -1);
        rt.g_gc_count = wm_add_global_i64(wm, true, 0);
        rt.g_gc_base = wm_add_global_i32(wm, true, 0);
        rt.g_gc_minors = wm_add_global_i32(wm, true, 0);
    }
    rt.g_heap_ptr = wm_add_global_i32(wm, true, 0);
    rt.g_utf16_string = wm_add_global_i32(wm, true, 0);
    rt.g_utf16_bytes = wm_add_global_i32(wm, true, 0);
    rt.g_utf16_length = wm_add_global_i32(wm, true, 0);
    rt.g_utf16_index = wm_add_global_i32(wm, true, 0);
    rt.g_utf16_offset = wm_add_global_i32(wm, true, 0);
    if !embedded { rt.g_heap_high = wm_add_global_i32(wm, true, 0); }
    rt.g_arg_sp = wm_add_global_i32(wm, true, 0);
    rt.decorators = (ir.needs & NEED_DECORATORS) != 0;
    rt.test_host = test_host;
    if (ir.needs & NEED_SPLIT_JOIN) != 0 {
        rt.g_split_offset = wm_add_global_i32(wm, true, 0);
        rt.g_join_offset = wm_add_global_i32(wm, true, 0);
    }
    rt.g_array_keys = wm_add_global_i32(wm, true, 0);
    rt.g_arr_ctor_offset = wm_add_global_i32(wm, true, 0);
    rt.g_arr_species_offset = wm_add_global_i32(wm, true, 0);
    rt.g_object_keys = wm_add_global_i32(wm, true, 0);
    rt.g_realm = wm_add_global_i32(wm, true, 0);
    rt.fn_enter_realm = wm_reserve_func(wm, ty_i32_void);
    rt.g_global_obj = wm_add_global_i32(wm, true, 0);
    rt.g_obj_proto = wm_add_global_i32(wm, true, 0);
    rt.g_arr_proto = wm_add_global_i32(wm, true, 0);
    if (ir.needs & NEED_EVAL_CALLBACKS) != 0 { rt.g_eval_callbacks = wm_add_global_i32(wm, true, 0); }
    if (ir.needs & NEED_SCRIPT_SCOPE) != 0 { rt.g_script_scope = wm_add_global_i32(wm, true, 0); }
    rt.g_intl_fallback = wm_add_global_i32(wm, true, 0);
    rt.g_intrinsic_script = wm_add_global_i32(wm, true, 0);
    rt.g_intrinsic_evaluate = wm_add_global_i32(wm, true, 0);
    rt.g_intrinsic_call = wm_add_global_i32(wm, true, 0);
    rt.g_intrinsic_construct = wm_add_global_i32(wm, true, 0);
    rt.g_intrinsic_reflect_apply = wm_add_global_i32(wm, true, 0);
    rt.g_intrinsic_apply = wm_add_global_i32(wm, true, 0);
    rt.g_intrinsic_eval = wm_add_global_i32(wm, true, 0);
    rt.g_intrinsic_function = wm_add_global_i32(wm, true, 0);
    rt.g_intrinsic_async = wm_add_global_i32(wm, true, 0);
    rt.g_intrinsic_gen = wm_add_global_i32(wm, true, 0);
    rt.g_intrinsic_async_gen = wm_add_global_i32(wm, true, 0);
    rt.g_fn_proto = wm_add_global_i32(wm, true, 0);
    rt.g_str_proto = wm_add_global_i32(wm, true, 0);
    rt.g_sym_proto = wm_add_global_i32(wm, true, 0);
    rt.g_big_proto = wm_add_global_i32(wm, true, 0);
    rt.g_num_proto = wm_add_global_i32(wm, true, 0);
    rt.g_bool_proto = wm_add_global_i32(wm, true, 0);
    rt.g_stack_proto = wm_add_global_i32(wm, true, 0);
    rt.g_async_stack_proto = wm_add_global_i32(wm, true, 0);
    rt.g_suppressed_proto = wm_add_global_i32(wm, true, 0);
    rt.g_aggregate_proto = wm_add_global_i32(wm, true, 0);
    rt.g_err_proto = wm_add_global_i32(wm, true, 0);
    rt.g_type_err_proto = wm_add_global_i32(wm, true, 0);
    rt.g_ref_err_proto = wm_add_global_i32(wm, true, 0);
    rt.g_range_err_proto = wm_add_global_i32(wm, true, 0);
    rt.g_syntax_err_proto = wm_add_global_i32(wm, true, 0);
    rt.g_uri_err_proto = wm_add_global_i32(wm, true, 0);
    rt.g_eval_err_proto = wm_add_global_i32(wm, true, 0);
    rt.g_map_proto = wm_add_global_i32(wm, true, 0);
    rt.g_weak_map_proto = wm_add_global_i32(wm, true, 0);
    rt.g_set_proto = wm_add_global_i32(wm, true, 0);
    rt.g_weak_set_proto = wm_add_global_i32(wm, true, 0);
    rt.g_regex_state = wm_add_global_i32(wm, true, 0);
    rt.g_regex_ctor = wm_add_global_i32(wm, true, 0);
    rt.g_regex_iter_proto = wm_add_global_i32(wm, true, 0);
    rt.g_regex_proto = wm_add_global_i32(wm, true, 0);
    rt.g_promise_proto = wm_add_global_i32(wm, true, 0);
    rt.g_promise_ctor = wm_add_global_i32(wm, true, 0);
    rt.g_lf_proto = wm_add_global_i32(wm, true, 0);
    rt.g_pr_proto = wm_add_global_i32(wm, true, 0);
    rt.g_rtf_proto = wm_add_global_i32(wm, true, 0);
    rt.g_df_proto = wm_add_global_i32(wm, true, 0);
    rt.g_dn_proto = wm_add_global_i32(wm, true, 0);
    rt.g_segments_proto = wm_add_global_i32(wm, true, 0);
    rt.g_seg_iter_proto = wm_add_global_i32(wm, true, 0);
    rt.g_seg_proto = wm_add_global_i32(wm, true, 0);
    rt.g_dtf_proto = wm_add_global_i32(wm, true, 0);
    rt.g_nf_proto = wm_add_global_i32(wm, true, 0);
    rt.g_collator_proto = wm_add_global_i32(wm, true, 0);
    rt.g_locale_proto = wm_add_global_i32(wm, true, 0);
    rt.g_temporal = wm_add_global_i32(wm, true, 0);
    rt.g_zoned_proto = wm_add_global_i32(wm, true, 0);
    rt.g_duration_proto = wm_add_global_i32(wm, true, 0);
    rt.g_plain_date = wm_add_global_i32(wm, true, 0);
    rt.g_plain_datetime = wm_add_global_i32(wm, true, 0);
    rt.g_plain_time = wm_add_global_i32(wm, true, 0);
    rt.g_month_day = wm_add_global_i32(wm, true, 0);
    rt.g_year_month = wm_add_global_i32(wm, true, 0);
    rt.g_instant_proto = wm_add_global_i32(wm, true, 0);
    rt.g_date_proto = wm_add_global_i32(wm, true, 0);
    rt.g_dv_proto = wm_add_global_i32(wm, true, 0);
    rt.g_sab_proto = wm_add_global_i32(wm, true, 0);
    rt.g_module_source_proto = wm_add_global_i32(wm, true, 0);
    rt.g_binary_proto = wm_add_global_i32(wm, true, 0);
    rt.g_abuf_proto = wm_add_global_i32(wm, true, 0);
    rt.g_array_values = wm_add_global_i32(wm, true, 0);
    rt.g_throw_type_error = wm_add_global_i32(wm, true, 0);
    rt.g_gen_proto = wm_add_global_i32(wm, true, 0);
    rt.g_async_gen_proto = wm_add_global_i32(wm, true, 0);
    rt.g_async_from_sync_proto = wm_add_global_i32(wm, true, 0);
    rt.g_gen_fn_proto = wm_add_global_i32(wm, true, 0);
    rt.g_async_gen_fn_proto = wm_add_global_i32(wm, true, 0);
    rt.g_async_fn_proto = wm_add_global_i32(wm, true, 0);
    rt.g_map_iter_proto = wm_add_global_i32(wm, true, 0);
    rt.g_set_iter_proto = wm_add_global_i32(wm, true, 0);
    rt.g_string_iter_proto = wm_add_global_i32(wm, true, 0);
    rt.g_iterator_ctor = wm_add_global_i32(wm, true, 0);
    rt.g_iterator_proto = wm_add_global_i32(wm, true, 0);
    rt.g_wrap_iter_proto = wm_add_global_i32(wm, true, 0);
    rt.g_helper_proto = wm_add_global_i32(wm, true, 0);
    rt.g_array_iter_proto = wm_add_global_i32(wm, true, 0);
    rt.g_shadow_proto = wm_add_global_i32(wm, true, 0);
    if ir.unit_count > 0 { rt.g_modules = wm_add_global_i32(wm, true, 0); }
    rt.g_registry_proto = wm_add_global_i32(wm, true, 0);
    rt.g_weak_ref_proto = wm_add_global_i32(wm, true, 0);
    for i in TAK_COUNT {
        let proto = wm_add_global_i32(wm, true, 0);
        if i == 0 { rt.g_tarr_first = proto; }
    }
    rt.g_tarr_proto = wm_add_global_i32(wm, true, 0);
    rt.g_sym_registry = wm_add_global_i32(wm, true, 0);
    rt.g_sym_desc = wm_add_global_i32(wm, true, 0);
    rt.g_next_sym_id = wm_add_global_i32(wm, true, SYM_ASYNC_DISPOSE + 1);
    rt.g_rng_state = wm_add_global_i64(wm, true, 88172645463325252);
    rt.can_block = can_block;
    if test_host && (ir.needs & NEED_AGENTS) != 0 {
        rt.g_agent = wm_add_global_i32(wm, true, 0);
        rt.g_agents = wm_add_global_i32(wm, true, 0);
        rt.g_agent_tail = wm_add_global_i32(wm, true, 0);
        rt.g_reports = wm_add_global_i32(wm, true, 0);
        rt.g_report_tail = wm_add_global_i32(wm, true, 0);
    }
    if rt.host_async {
        rt.g_host_head = wm_add_global_i32(wm, true, 0);
        rt.g_host_tail = wm_add_global_i32(wm, true, 0);
    }
    rt.g_wait_head = wm_add_global_i32(wm, true, 0);
    rt.g_wait_tail = wm_add_global_i32(wm, true, 0);
    rt.g_microtasks = wm_add_global_i32(wm, true, 0);

    // 5. Reserve all runtime & compiled JS functions.
    rt.fn_start = wm_reserve_func(wm, rt.ty_void_void);
    rt.fn_alloc_raw = wm_reserve_func(wm, rt.ty_i32_i32);
    rt.fn_gc_mark = wm_reserve_func(wm, ty_i32_void);
    rt.fn_gc_collect = wm_reserve_func(wm, rt.ty_void_void);
    if ir.gc_root_count >= GC_SPILL_WIDTH { emit_gc_spill(wm, rt); }
    rt.fn_arg_window = wm_reserve_func(wm, rt.ty_i32_i32);
    rt.fn_alloc = wm_reserve_func(wm, rt.ty_i32_i32);
    rt.fn_write_bytes = wm_reserve_func(wm, rt.ty_i32_i32_void);
    rt.fn_write_stderr = wm_reserve_func(wm, rt.ty_i32_i32_void);
    rt.fn_box_f64 = wm_reserve_func(wm, rt.ty_f64_i64);
    rt.fn_to_bool = wm_reserve_func(wm, rt.ty_i64_i32);
    rt.fn_to_prim = wm_reserve_func(wm, ty_i64_i32_i64);
    rt.fn_space_width = wm_reserve_func(wm, rt.ty_i32_i32_i32);
    rt.fn_str_to_num = wm_reserve_func(wm, ty_i32_f64);
    rt.fn_to_num = wm_reserve_func(wm, rt.ty_i64_f64);
    rt.fn_num_to_str = wm_reserve_func(wm, rt.ty_f64_i64);
    var p_num_format: u8[3] = [WT_F64, WT_I32, WT_I32];
    var p_decimal_digits: u8[3] = [WT_I64, WT_I32, WT_I32];
    let ty_num_format = wm_add_type(wm, p_num_format[..], p_i64[..]);
    let ty_decimal_digits = wm_add_type(wm, p_decimal_digits[..], p_i64[..]);
    rt.fn_short_decimal = wm_reserve_func(wm, wm_add_type(wm, p_num_format[0..2], p_i32[..]));
    rt.fn_num_format = wm_reserve_func(wm, ty_num_format);
    rt.fn_decimal_digits = wm_reserve_func(wm, ty_decimal_digits);
    rt.fn_decimal_double = wm_reserve_func(wm, wm_add_type(wm, p_i32_i32[..], p_f64[..]));
    rt.fn_to_str = wm_reserve_func(wm, rt.ty_i64_i64);
    rt.fn_print_val = wm_reserve_func(wm, ty_i64_void);
    rt.fn_typeof = wm_reserve_func(wm, rt.ty_i64_i64);
    rt.fn_fmod_f64 = wm_reserve_func(wm, rt.ty_f64_f64_f64);
    rt.fn_expm1 = wm_reserve_func(wm, rt.ty_f64_f64);
    rt.fn_log1p = wm_reserve_func(wm, rt.ty_f64_f64);
    rt.fn_exp_f64 = wm_reserve_func(wm, rt.ty_f64_f64);
    rt.fn_log2 = wm_reserve_func(wm, rt.ty_f64_f64);
    rt.fn_log10 = wm_reserve_func(wm, rt.ty_f64_f64);
    rt.fn_log_f64 = wm_reserve_func(wm, rt.ty_f64_f64);
    rt.fn_pow_f64 = wm_reserve_func(wm, rt.ty_f64_f64_f64);
    let trig_args: u8[2] = [WT_F64, WT_I32];
    let trig_type = wm_add_type(wm, trig_args[..], p_f64[..]);
    rt.fn_trig = wm_reserve_func(wm, trig_type);
    rt.fn_atan_f64 = wm_reserve_func(wm, rt.ty_f64_f64);
    rt.fn_add = wm_reserve_func(wm, rt.ty_i64_i64_i64);
    rt.fn_sub = wm_reserve_func(wm, rt.ty_i64_i64_i64);
    rt.fn_mul = wm_reserve_func(wm, rt.ty_i64_i64_i64);
    rt.fn_div = wm_reserve_func(wm, rt.ty_i64_i64_i64);
    rt.fn_mod = wm_reserve_func(wm, rt.ty_i64_i64_i64);
    rt.fn_exp = wm_reserve_func(wm, rt.ty_i64_i64_i64);
    rt.fn_shl = wm_reserve_func(wm, rt.ty_i64_i64_i64);
    rt.fn_sar = wm_reserve_func(wm, rt.ty_i64_i64_i64);
    rt.fn_shr = wm_reserve_func(wm, rt.ty_i64_i64_i64);
    rt.fn_band = wm_reserve_func(wm, rt.ty_i64_i64_i64);
    rt.fn_bor = wm_reserve_func(wm, rt.ty_i64_i64_i64);
    rt.fn_bxor = wm_reserve_func(wm, rt.ty_i64_i64_i64);
    rt.fn_collection_hash = wm_reserve_func(wm, rt.ty_i64_i32);
    rt.fn_seq = wm_reserve_func(wm, rt.ty_i64_i64_i32);
    rt.fn_eq = wm_reserve_func(wm, rt.ty_i64_i64_i32);
    rt.fn_lt = wm_reserve_func(wm, rt.ty_i64_i64_i64);
    rt.fn_le = wm_reserve_func(wm, rt.ty_i64_i64_i64);
    rt.fn_gt = wm_reserve_func(wm, rt.ty_i64_i64_i64);
    rt.fn_ge = wm_reserve_func(wm, rt.ty_i64_i64_i64);
    rt.fn_throw_err = wm_reserve_func(wm, ty_i32_i64_void);
    rt.fn_throw_unsupported_eval = wm_reserve_func(wm, rt.ty_void_void);
    rt.fn_check_tdz = wm_reserve_func(wm, rt.ty_i64_i64);

    rt.fn_unicode_lookup = wm_reserve_func(wm, rt.ty_i32_i32_i32);
    rt.fn_uc_compose = wm_reserve_func(wm, rt.ty_i32_i32_i32);
    rt.fn_normalize = wm_reserve_func(wm, rt.ty_i32_i32_i32);
    rt.fn_case_context = wm_reserve_func(wm, ty_i32_i32_i32_i32);
    rt.fn_uri = wm_reserve_func(wm, ty_i32_i32_i64);
    rt.fn_utf16_at = wm_reserve_func(wm, rt.ty_i32_i32_i32);
    rt.fn_encode_point = wm_reserve_func(wm, rt.ty_i32_i32_i32);
    if (ir.needs & NEED_SPLIT_JOIN) != 0 {
        if ir.splits.len > 0 { rt.fn_split_offsets = wm_reserve_func(wm, rt.ty_str_slice); }
        rt.fn_split_join_guard = wm_reserve_func(wm, rt.ty_i64_i32);
    }
    if (ir.needs & NEED_REPLACE_ALL) != 0 {
        rt.fn_replace_all_guard = wm_reserve_func(wm, rt.ty_i64_i32);
    }
    if (ir.needs & (NEED_REPLACE_ALL | NEED_SPLIT_JOIN)) != 0 {
        rt.fn_replace_map = wm_reserve_func(wm, ty_i64_i32_i64);
    }
    rt.fn_str_alloc = wm_reserve_func(wm, ty_i32_i32_i64);
    rt.fn_str_concat = wm_reserve_func(wm, rt.ty_i64_i64_i64);
    if (ir.needs & NEED_LOCAL_APPEND) != 0 {
        rt.fn_str_append = wm_reserve_func(wm, wm_add_type(wm, p_i64_i64_i32[..], p_i64[..]));
    }
    rt.fn_str_eq = wm_reserve_func(wm, rt.ty_i32_i32_i32);
    rt.fn_str_cmp = wm_reserve_func(wm, rt.ty_i32_i32_i32);
    rt.fn_ascii = wm_reserve_func(wm, rt.ty_i32_i32);
    rt.fn_str_slice = wm_reserve_func(wm, rt.ty_str_slice);
    rt.fn_str_offset = wm_reserve_func(wm, ty_i32_i32_i32_i32);
    rt.fn_str_index_of = wm_reserve_func(wm, ty_i32_i32_i32_i32);

    rt.fn_new_obj = wm_reserve_func(wm, ty_i32_i64);
    let json = test_host || embedded || (ir.needs & NEED_JSON) != 0;
    if ir.record_keys.len > 0 {
        if ir.borrow_records { rt.fn_borrow_literal = wm_reserve_func(wm, ty_i32_i64); }
        rt.fn_new_literal = wm_reserve_func(wm, ty_i32_i64);
    }
    if ir.record_keys.len > 0 || json {
        rt.fn_literal_field = wm_reserve_func(wm, rt.ty_i64_i64_i64);
        rt.fn_record_slot = wm_reserve_func(wm, rt.ty_i32_i64_i32);
        rt.fn_expand_record = wm_reserve_func(wm, rt.ty_i32_i32_void);
    }
    rt.fn_new_record = wm_reserve_func(wm, ty_i32_i64);
    rt.fn_record_field = wm_reserve_func(wm, ty_i64_i64_i64_i64);
    rt.fn_typed_index = wm_reserve_func(wm, rt.ty_i64_i32);
    rt.fn_typed_length = wm_reserve_func(wm, rt.ty_i32_i32);
    rt.fn_prop_bucket = wm_reserve_func(wm, rt.ty_i32_i64_i32);
    rt.fn_prop_find_own = wm_reserve_func(wm, rt.ty_i32_i64_i32);
    if (ir.needs & NEED_PRIVATE_DEF) != 0 { rt.fn_define_private = wm_reserve_func(wm, rt.ty_i64_i64_i64_i32_i64); }
    rt.fn_prop_append = wm_reserve_func(wm, rt.ty_i32_i64_i64_i32_i64);
    rt.fn_prop_def_raw = wm_reserve_func(wm, rt.ty_i32_i64_i64_i32_i64);
    rt.fn_index_key = wm_reserve_func(wm, rt.ty_i32_i32);
    rt.fn_order_keys = wm_reserve_func(wm, rt.ty_i64_i64);
    rt.fn_byte_decode = wm_reserve_func(wm, rt.ty_new_fn);
    rt.fn_byte_encode = wm_reserve_func(wm, rt.ty_new_fn);
    rt.fn_create_data = wm_reserve_func(wm, ty_i64_i64_i64_i64);
    rt.fn_get_receiver = wm_reserve_func(wm, ty_i64_i64_i64_i64);
    rt.fn_proxy_check = wm_reserve_func(wm, rt.ty_i64_i64_i64_i32_i64);
    rt.fn_cached_get = wm_reserve_func(wm, wm_add_type(wm, p_i64_i64_i32[..], p_i64[..]));
    rt.fn_prop_get = wm_reserve_func(wm, rt.ty_i64_i64_i64);
    rt.fn_prop_set = wm_reserve_func(wm, rt.ty_i64_i64_i64_i32_i64);
    rt.fn_prop_del = wm_reserve_func(wm, rt.ty_i64_i64_i64);
    var species_args: u8[2] = [WT_I64, WT_F64];
    rt.fn_array_bound = wm_reserve_func(wm, rt.ty_i64_f64);
    rt.fn_array_species = wm_reserve_func(wm, wm_add_type(wm, species_args[..], p_i64_i32[..]));
    rt.fn_new_arr = wm_reserve_func(wm, ty_i32_i64);
    rt.fn_arr_resize = wm_reserve_func(wm, rt.ty_i32_i32_i32);
    rt.fn_arr_set = wm_reserve_func(wm, ty_i32_i32_i64_void);
    rt.fn_arr_push = wm_reserve_func(wm, rt.ty_i64_i64_i64);
    rt.fn_arr_slice = wm_reserve_func(wm, ty_i64_i32_i64);
    if ir.batches.len > 0 {
        rt.fn_batch_iterator = wm_reserve_func(wm, rt.ty_i64_i32);
        rt.fn_batch_publish = wm_reserve_func(wm, ty_i64_void);
    }
    rt.fn_iter_guard = wm_reserve_func(wm, rt.ty_i64_i64_i32);
    rt.fn_iter_step = wm_reserve_func(wm, wm_add_type(wm, p_i64_i64_i32[..], p_i64[..]));
    rt.fn_collect_iter = wm_reserve_func(wm, rt.ty_i64_i64_i64);
    rt.fn_iter_to_arr = wm_reserve_func(wm, rt.ty_i64_i64);
    rt.fn_arr_spread = wm_reserve_func(wm, rt.ty_i64_i64_i64);
    rt.fn_own_attributes = wm_reserve_func(wm, rt.ty_i64_i64_i32);
    rt.fn_enum_begin = wm_reserve_func(wm, rt.ty_i64_i64);
    rt.fn_enum_next = wm_reserve_func(wm, rt.ty_i64_i64);
    rt.fn_copy_properties = wm_reserve_func(wm, rt.ty_i64_i64_i64_i32_i64);
    rt.fn_in = wm_reserve_func(wm, rt.ty_i64_i64_i64);
    rt.fn_ordinary_instanceof = wm_reserve_func(wm, rt.ty_i64_i64_i64);
    rt.fn_instanceof = wm_reserve_func(wm, rt.ty_i64_i64_i64);
    if ir.borrow_arrows { rt.fn_borrow_arrow = wm_reserve_func(wm, rt.ty_new_fn); }
    rt.fn_new_method = wm_reserve_func(wm, rt.ty_new_fn);
    rt.fn_new_fn = wm_reserve_func(wm, rt.ty_new_fn);
    rt.fn_install_methods = wm_reserve_func(wm, ty_i32_i32_i32_i32);
    rt.fn_install_method = wm_reserve_func(wm, wm_add_type(wm, p_i32x4[..], p_i32[..]));
    rt.fn_named_intrinsic = wm_reserve_func(wm, wm_add_type(wm, p_i32x4[..], p_i32[..]));
    rt.fn_shadow_value = wm_reserve_func(wm, rt.ty_i64_i64);
    rt.fn_call = wm_reserve_func(wm, rt.ty_call);
    rt.fn_shadow_call = wm_reserve_func(wm, rt.ty_call);
    rt.fn_call_spread = wm_reserve_func(wm, ty_call_spread);
    rt.fn_function_realm = wm_reserve_func(wm, rt.ty_i32_i32);
    rt.fn_new = wm_reserve_func(wm, rt.ty_call);
    rt.fn_new_spread = wm_reserve_func(wm, ty_call_spread);
    rt.fn_class_init = wm_reserve_func(wm, rt.ty_i64_i64_i64);
    rt.fn_global_get = wm_reserve_func(wm, rt.ty_i64_i64);
    rt.fn_global_set = wm_reserve_func(wm, ty_i64_i64_i32_void);
    rt.fn_global_decl = wm_reserve_func(wm, ty_i64_void);
    rt.fn_global_typeof = wm_reserve_func(wm, rt.ty_i64_i64);
    rt.fn_bigint_from_i64 = wm_reserve_func(wm, rt.ty_i64_i64);
    rt.fn_bigint_from_str = wm_reserve_func(wm, ty_i32_i64);
    rt.fn_big_new = wm_reserve_func(wm, rt.ty_i32_i32);
    rt.fn_big_neg = wm_reserve_func(wm, rt.ty_i32_i32);
    rt.fn_big_cmp = wm_reserve_func(wm, rt.ty_i32_i32_i32);
    rt.fn_big_sub = wm_reserve_func(wm, rt.ty_i32_i32_i32);
    rt.fn_big_add = wm_reserve_func(wm, rt.ty_i32_i32_i32);
    rt.fn_big_and = wm_reserve_func(wm, rt.ty_i32_i32_i32);
    rt.fn_big_or = wm_reserve_func(wm, rt.ty_i32_i32_i32);
    rt.fn_big_xor = wm_reserve_func(wm, rt.ty_i32_i32_i32);
    rt.fn_big_mul = wm_reserve_func(wm, rt.ty_i32_i32_i32);
    rt.fn_big_pow = wm_reserve_func(wm, rt.ty_i32_i32_i32);
    rt.fn_big_norm = wm_reserve_func(wm, ty_i32_i32_i32_i32);
    rt.fn_big_divmod = wm_reserve_func(wm, ty_i32_i32_i32_i32);
    rt.fn_big_shift = wm_reserve_func(wm, ty_i32_i32_i32_i32);
    rt.fn_big_narrow = wm_reserve_func(wm, ty_i32_i32_i32_i32);
    rt.fn_big_number = wm_reserve_func(wm, rt.ty_f64_i64);
    rt.fn_big_double = wm_reserve_func(wm, ty_i32_f64);
    rt.fn_big_convert = wm_reserve_func(wm, ty_i64_i32_i64);
    rt.fn_big_compare = wm_reserve_func(wm, rt.ty_i64_i64_i32);
    rt.fn_bigint_to_str = wm_reserve_func(wm, ty_i32_i32_i64);

    if json {
        let ty_json_walk = wm_add_type(wm, p_i64_i64_i32[..], p_i64[..]);
        rt.fn_json_grow = wm_reserve_func(wm, rt.ty_i32_i32_i32);
        rt.fn_json_write_str = wm_reserve_func(wm, ty_i32_i32_i32_i32);
        rt.fn_json_check_record = wm_reserve_func(wm, rt.ty_i32_i32_i32);
        rt.fn_json_append = wm_reserve_func(wm, rt.ty_i64_i64_i64);
        rt.fn_json_plain = wm_reserve_func(wm, ty_json_walk);
        rt.fn_json_keys = wm_reserve_func(wm, rt.ty_i64_i32);
        rt.fn_json_scalar = wm_reserve_func(wm, ty_i64_i32_i64);
        rt.fn_json_options = wm_reserve_func(wm, rt.ty_i64_i64_i32);
        rt.fn_json_prepare = wm_reserve_func(wm, ty_json_walk);
        rt.fn_json_stringify = wm_reserve_func(wm, ty_json_walk);
        rt.fn_json_revive = wm_reserve_func(wm, ty_json_walk);
        rt.fn_json_string = wm_reserve_func(wm, wm_add_type(wm, p_i32x4[..], p_i64[..]));
        rt.fn_json_parse_inner = wm_reserve_func(wm, rt.ty_str_slice);
        rt.fn_json_parse = wm_reserve_func(wm, ty_i32_i32_i64);
    }

    rt.fn_regex_escape = wm_reserve_func(wm, ty_i32_i32_i64);
    rt.fn_regex_dispatch = wm_reserve_func(wm, rt.ty_i64_i64_i64);
    rt.fn_rx_units = wm_reserve_func(wm, rt.ty_i32_i32_i32);
    rt.fn_rx_slice = wm_reserve_func(wm, rt.ty_str_slice);
    rt.fn_rx_compile = wm_reserve_func(wm, rt.ty_i32_i32_i32);
    rt.fn_rx_case = wm_reserve_func(wm, rt.ty_i32_i32_i32);
    var p_set: u8[5] = [WT_I32, WT_I32, WT_I32, WT_I32, WT_I32];
    let ty_set = wm_add_type(wm, p_set[..], p_i32[..]);
    rt.fn_rx_set = wm_reserve_func(wm, ty_set);
    rt.fn_rx_atom = wm_reserve_func(wm, ty_i32_i32_i32_i32);
    rt.fn_rx_run = wm_reserve_func(wm, ty_i32_i32_i32_i32);
    rt.fn_rx_member = wm_reserve_func(wm, rt.ty_i32_i32_i32);
    rt.fn_rx_property = wm_reserve_func(wm, rt.ty_i32_i32_i32);
    rt.fn_regex_replace = wm_reserve_func(wm, rt.ty_builtin);
    rt.fn_repl_template = wm_reserve_func(wm, rt.ty_builtin);
    rt.fn_join_fragments = wm_reserve_func(wm, rt.ty_i64_i64);
    rt.fn_regex_methods = wm_reserve_func(wm, rt.ty_builtin);
    rt.fn_regex_new = wm_reserve_func(wm, rt.ty_i64_i64_i64);
    rt.fn_regex_exec = wm_reserve_func(wm, rt.ty_i64_i64_i64);
    rt.fn_from = wm_reserve_func(wm, rt.ty_builtin);
    rt.fn_stack = wm_reserve_func(wm, rt.ty_builtin);
    rt.fn_promise_static = wm_reserve_func(wm, rt.ty_builtin);
    rt.fn_promise_new = wm_reserve_func(wm, ty_void_i64);
    rt.fn_promise_resolve_val = wm_reserve_func(wm, rt.ty_i64_i64);
    rt.fn_promise_reject_val = wm_reserve_func(wm, rt.ty_i64_i64);
    rt.fn_promise_then = wm_reserve_func(wm, rt.ty_i64_i64_i64_i32_i64);
    rt.fn_promise_fulfill = wm_reserve_func(wm, rt.ty_i64_i64_i64);
    rt.fn_promise_drain = wm_reserve_func(wm, rt.ty_void_void);
    rt.fn_await = wm_reserve_func(wm, rt.ty_i64_i64);
    rt.fn_init_realm = wm_reserve_func(wm, rt.ty_void_void);
    let ty_instant_parse = wm_add_type(wm, p_i64_i32[..], p_f64[..]);
    rt.fn_zoned = wm_reserve_func(wm, rt.ty_builtin);
    rt.fn_duration = wm_reserve_func(wm, rt.ty_builtin);
    rt.fn_plain = wm_reserve_func(wm, rt.ty_builtin);
    // Contiguous Intl helper slots keep the shared builtin dispatch ABI
    // independent of whether the module can reach locale services.
    rt.fn_loc_max = wm_reserve_func(wm, ty_i32_i64);
    rt.fn_loc_info = wm_reserve_func(wm, rt.ty_builtin);
    rt.fn_loc_parts = wm_reserve_func(wm, rt.ty_i64_i32);
    rt.fn_loc_option = wm_reserve_func(wm, ty_i64_i32_i64);
    rt.fn_locale = wm_reserve_func(wm, rt.ty_builtin);
    rt.fn_lf = wm_reserve_func(wm, rt.ty_builtin);
    rt.fn_pr = wm_reserve_func(wm, rt.ty_builtin);
    rt.fn_rtf = wm_reserve_func(wm, rt.ty_builtin);
    rt.fn_df_item = wm_reserve_func(wm, rt.ty_builtin);
    rt.fn_df = wm_reserve_func(wm, rt.ty_builtin);
    rt.fn_dn = wm_reserve_func(wm, rt.ty_builtin);
    rt.fn_seg_step = wm_reserve_func(wm, ty_i32_i32_i32_i32);
    rt.fn_seg = wm_reserve_func(wm, rt.ty_builtin);
    rt.fn_dtf = wm_reserve_func(wm, rt.ty_builtin);
    rt.fn_dtf_zone = wm_reserve_func(wm, ty_i32_i64);
    rt.fn_dtf_value = wm_reserve_func(wm, rt.ty_builtin);
    rt.fn_dtf_project = wm_reserve_func(wm, rt.ty_builtin);
    rt.fn_dtf_emit = wm_reserve_func(wm, rt.ty_builtin);
    rt.fn_nf = wm_reserve_func(wm, rt.ty_builtin);
    rt.fn_nf_decimal = wm_reserve_func(wm, rt.ty_i64_i32);
    rt.fn_plural_category = wm_reserve_func(wm, rt.ty_i32_i32_i32);
    rt.fn_nf_round = wm_reserve_func(wm, rt.ty_i32_i32_i32);
    rt.fn_nf_emit = wm_reserve_func(wm, rt.ty_builtin);
    rt.fn_nf_render = wm_reserve_func(wm, rt.ty_builtin);
    rt.fn_loc_field = wm_reserve_func(wm, ty_i64_i32_i64);
    rt.fn_collator = wm_reserve_func(wm, rt.ty_builtin);
    rt.fn_collator_key = wm_reserve_func(wm, rt.ty_i32_i32_i32);
    rt.fn_collator_cmp = wm_reserve_func(wm, ty_i32_i32_i32_i32);
    rt.fn_loc_lookup = wm_reserve_func(wm, ty_i64_i32_i64);
    rt.fn_loc_alias = wm_reserve_func(wm, ty_i64_i32_i64);
    rt.fn_loc_join = wm_reserve_func(wm, rt.ty_i64_i64_i64);
    let insert_params: u8[3] = [WT_I32, WT_I64, WT_I64];
    rt.fn_loc_insert = wm_reserve_func(wm, wm_add_type(wm, insert_params[..], p_i32[..]));
    rt.fn_loc_finish = wm_reserve_func(wm, ty_i64_i32_i64);
    rt.fn_loc_base = wm_reserve_func(wm, ty_i32_i32_i64);
    rt.fn_loc_canon = wm_reserve_func(wm, rt.ty_i64_i64);
    rt.fn_loc_list = wm_reserve_func(wm, rt.ty_i64_i64);
    rt.fn_zone_table = wm_reserve_func(wm, rt.ty_i32_i32_i32);
    rt.fn_zone_lookup = wm_reserve_func(wm, rt.ty_i32_i32_i32);
    rt.fn_zone_primary = wm_reserve_func(wm, rt.ty_i32_i32);
    rt.fn_zone_name = wm_reserve_func(wm, ty_i32_i64);
    let zone_params: u8[3] = [WT_I32, WT_F64, WT_I32];
    let ty_zone = wm_add_type(wm, zone_params[..], p_f64[..]);
    rt.fn_zone_query = wm_reserve_func(wm, ty_zone);
    rt.fn_zone_wall = wm_reserve_func(wm, ty_zone);
    rt.fn_zone_offset = wm_reserve_func(wm, rt.ty_i64_f64);
    rt.fn_offset_ns = wm_reserve_func(wm, rt.ty_i64_f64);
    rt.fn_instant_format = wm_reserve_func(wm, rt.ty_builtin);
    rt.fn_zoned_parse = wm_reserve_func(wm, ty_instant_parse);
    rt.fn_plain_parse = wm_reserve_func(wm, ty_instant_parse);
    rt.fn_instant_parse = wm_reserve_func(wm, ty_instant_parse);
    rt.fn_hebrew_elapsed = wm_reserve_func(wm, rt.ty_i32_i32);
    rt.fn_hebrew_start = wm_reserve_func(wm, rt.ty_i32_i32);
    rt.fn_cal_reference = wm_reserve_func(wm, ty_i32_i32_i32_i32);
    rt.fn_cal_info = wm_reserve_func(wm, rt.ty_i32_i32_i32);
    rt.fn_pingqi = wm_reserve_func(wm, ty_i32_i32_i32_i32);
    rt.fn_cal_map = wm_reserve_func(wm, ty_i32_i32_i32_i32);
    rt.fn_cal_start = wm_reserve_func(wm, ty_i32_i32_i32_i32);
    rt.fn_cal_decode = wm_reserve_func(wm, rt.ty_i32_i32_i32);
    rt.fn_date_parse = wm_reserve_func(wm, rt.ty_i64_f64);
    rt.fn_date = wm_reserve_func(wm, rt.ty_builtin);
    rt.fn_call_builtin = wm_reserve_func(wm, rt.ty_builtin);

    rt.extended_globals = test_host || embedded || (ir.needs & NEED_EXTENDED_GLOBALS) != 0;
    // Reserve compiled JS functions and register all in the funcref table (ensuring table 0 is non-empty!).
    var p_fast0: u8[2] = [WT_I32, WT_I64];
    var p_fast1: u8[3] = [WT_I32, WT_I64, WT_I64];
    var p_fast2: u8[4] = [WT_I32, WT_I64, WT_I64, WT_I64];
    var p_fast3: u8[5] = [WT_I32, WT_I64, WT_I64, WT_I64, WT_I64];
    var p_fast4: u8[6] = [WT_I32, WT_I64, WT_I64, WT_I64, WT_I64, WT_I64];
    let ty_fast0 = wm_add_type(wm, p_fast0[..], p_i64[..]);
    let ty_fast1 = wm_add_type(wm, p_fast1[..], p_i64[..]);
    let ty_fast2 = wm_add_type(wm, p_fast2[..], p_i64[..]);
    let ty_fast3 = wm_add_type(wm, p_fast3[..], p_i64[..]);
    let ty_fast4 = wm_add_type(wm, p_fast4[..], p_i64[..]);

    // Each global name shares a checked slot lookup. Only functions with
    // a potential direct caller need a second, register-argument entry.
    rt.atom_glob_cache.resize(m.atoms.len, GlobalSlot {});
    var direct: bool[>..] = [];
    direct.resize(ir.funcs.len, false);
    rt.guards.resize(ir.funcs.len, GuardedCall {});
    rt.capture_offsets.resize(ir.upvals.len, 0);
    for f in ir.funcs {
        var size: i64 = 0;
        for u in f.upval_len {
            let i = f.upval_start + u;
            rt.capture_offsets[i] = size;
            size += if ir.capture_modes[i] == CAP_VALUE { 8 } else { 4 };
        }
        rt.capture_bytes.push(size);
        let self_binding = (f.flags & FN_EXPR) != 0 && f.name_atom >= 0;
        rt.direct_capture.push(size == 4 && !f.mapped_args && !self_binding && f.field_key_count == 0);
    }
    var cells: i64 = 0;
    var widths: i64[>..] = [];
    widths.resize(CAPTURE_LIMIT + 1, 0);
    var calls: i64[5] = [0, 0, 0, 0, 0];
    for op in ir.ops {
        if rt.g_script_scope < 0 && op.code == IR_GLOBAL_GET {
            rt.atom_glob_cache[op.a].reads += 1;
        }
        if op.code == IR_GLOBAL_DECL { rt.atom_glob_cache[op.a].declared = true; }
        if op.code == IR_CELL_NEW && op.a == 0 && op.b == 0 { cells += 1; }
        if op.code == IR_CLOSURE || op.code == IR_CLOSURE_ENV || op.code == IR_BORROW_ARROW {
            if op.b != 0 { rt.direct_capture[op.a] = false; }
            widths[cg_capture_width(rt, ir.funcs[op.a], op)] += 1;
        }
        if op.code == IR_PROP_GET && rt.extended_globals && op.a == ATOM_SET_KW && rt.u8_set_key == 0 {
            rt.u8_set_key = rt_static_str_atom(wm, rt, m, ATOM_SET_KW);
            if rt.g_u8_keys < 0 { rt.g_u8_keys = wm_add_global_i32(wm, true, 0); }
        }
        if op.code == IR_PROP_GET && op.a == ATOM_LENGTH && op.c == 0 && op.b >= 0 && rt.fn_length_get < 0 {
            rt.fn_length_get = wm_reserve_func(wm, rt.ty_i64_i64);
        }
        if op.code == IR_PROP_GET && rt.extended_globals && rt.fn_byte_length_get < 0 &&
           op.a < PRIVATE_KEY && model_atom_bytes(m, op.a) == "byteLength" {
            rt.fn_byte_length_get = wm_reserve_func(wm, wm_add_type(wm, p_i64_i64_i32[..], p_i64[..]));
            if rt.g_u8_keys < 0 { rt.g_u8_keys = wm_add_global_i32(wm, true, 0); }
            rt.g_byte_length_offset = wm_add_global_i32(wm, true, 0);
        }
        if op.code == IR_ARRAY_CALL && rt.fn_callback_call < 0 {
            var args: u8[7] = [WT_I64, WT_I64, WT_I64, WT_I64, WT_I32, WT_I32, WT_I32];
            rt.fn_callback_call = wm_reserve_func(wm, wm_add_type(wm, args[..], p_i64[..]));
            rt.fn_array_callbacks = wm_reserve_func(wm, rt.ty_builtin);
        }
        if op.code == IR_CALL || op.code == IR_CALL_DIRECT {
            if op.b > 0 && op.b < direct.len {
                direct[op.b] = true;
                if op.code == IR_CALL && op.c != 1 && op.a <= 4 {
                    let site = rt.guards[op.b];
                    if site.count == 0 || (site.mode == 0 && op.c >= CALL_BORROW) {
                        rt.guards[op.b] = GuardedCall { argc: op.a, mode: op.c, count: 1 };
                    } else if site.argc == op.a && site.mode == op.c {
                        rt.guards[op.b].count += 1;
                    }
                }
            } else if op.c == CALL_BUFFER {
                if rt.fn_encode_buffer < 0 {
                    rt.fn_encode_buffer = wm_reserve_func(wm, wm_add_type(wm, p_i64_i64_i64[..], p_i64[..]));
                    if rt.g_u8_keys < 0 { rt.g_u8_keys = wm_add_global_i32(wm, true, 0); }
                }
            } else if op.c == CALL_LINK {
                if rt.fn_batch_append < 0 { rt.fn_batch_append = cg_call_adapter(wm, rt, 1, CALL_LINK); }
            } else if op.c == CALL_PUSH {
                if rt.fn_checked_push < 0 { rt.fn_checked_push = cg_call_adapter(wm, rt, 1, CALL_PUSH); }
            } else if op.a <= 4 && op.c != CALL_STRINGIFY { calls[op.a] += 1; }
        }
    }
    // Amortize each helper body and signature across repeated sites.
    if cells >= 3 { rt.fn_new_cell = cg_new_cell(wm, rt); }
    rt.capture_helpers.resize(widths.len, -1);
    for width in widths.len {
        if width >= 2 && widths[width] >= 4 {
            rt.capture_helpers[width] = cg_capture_helper(wm, rt, width);
        }
    }
    for atom in rt.atom_glob_cache.len {
        let slot = rt.atom_glob_cache[atom];
        if slot.reads == 0 { continue; }
        let cache = wm_add_global_i32(wm, true, -1);
        rt.atom_glob_cache[atom].cache = cache;
        // Keep script-local globals inline for recursive direct calls.
        if slot.reads > 1 && !slot.declared {
            let reader = wm_reserve_func(wm, ty_void_i64);
            let key = TAG_STR | rt_static_str_atom(wm, rt, m, atom);
            var body: u8[>..] = [];
            cg_global_read(body, rt, key, cache, 0);
            wm_set_func_body(wm, reader, 1, 0, 0, body[..]);
            rt.atom_glob_cache[atom].reader = reader;
        }
    }
    if rt.fn_checked_push >= 0 || rt.fn_batch_append >= 0 {
        rt.g_push_offset = wm_add_global_i32(wm, true, 0);
        rt.fn_get_push = wm_reserve_func(wm, rt.ty_i64_i64);
    }
    if ir.guard_stringify { rt.fn_checked_stringify = cg_call_adapter(wm, rt, 1, CALL_STRINGIFY); }
    for argc in 5 {
        var adapter: i64 = -1;
        if calls[argc] >= 3 || (argc <= 2 && calls[argc] >= 1) || (argc == 1 && (ir.projections.len > 0 || rt.fn_encode_buffer >= 0)) { adapter = cg_call_adapter(wm, rt, argc, 0); }
        rt.call_adapters.push(adapter);
    }

    for fid in ir.funcs.len {
        let fidx = wm_reserve_func(wm, rt.ty_js_fn);
        let slot = wm_add_table_func(wm, fidx);
        rt.js_wasm_funcs.push(fidx);
        rt.js_table_slots.push(slot);
        let fk = if direct[fid] { ir_fast_arity(ir, fid) } else { -1 };
        if fk >= 0 {
            let fty = if fk == 0 { ty_fast0 } else if fk == 1 { ty_fast1 } else if fk == 2 { ty_fast2 } else if fk == 3 { ty_fast3 } else { ty_fast4 };
            let ff = wm_reserve_func(wm, fty);
            rt.js_fast_funcs.push(ff);
            rt.js_fast_arity.push(fk);
        } else {
            rt.js_fast_funcs.push(-1);
            rt.js_fast_arity.push(-1);
        }
    }

    var chunk_sources: WasmDataSeg[>..] = [];
    cg_function_sources(wm, rt, m, ir, chunk_sources);

    // Generic entries can share frame bookkeeping. Keep the prologue
    // inline on direct calls and for sites with special caller semantics.
    if ir.funcs.len > 2 {
        rt.fn_trace_enter = wm_reserve_func(wm, ty_i32_void);
        var trace: u8[>..] = [];
        cg_trace_enter(trace, wm, rt, m, -1, false, 0);
        wm_set_func_body(wm, rt.fn_trace_enter, 0, 0, 0, trace[..]);
    }

    // 6. Exports.
    wm_add_export(wm, "memory", DESC_MEM, 0);
    wm_add_export(wm, if embedded { "_initialize" } else { "_start" }, DESC_FUNC, rt.fn_start);

    // 7. Emit all runtime helper bodies.
    emit_rt_alloc(wm, rt);
    emit_rt_write(wm, rt, rt.fn_write_bytes, 1);
    emit_rt_write(wm, rt, rt.fn_write_stderr, 2);
    emit_rt_box_f64(wm, rt);
    emit_rt_to_bool(wm, rt);
    emit_rt_to_prim(wm, rt, m);
    emit_rt_space_width(wm, rt);
    emit_rt_str_to_num(wm, rt);
    emit_rt_to_num(wm, rt, m);
    // Materialize program string atoms before emitting the pre-seeded short string pool.
    for atom in ir.str_atoms { let _ = rt_static_str_atom(wm, rt, m, atom); }
    emit_rt_str_alloc(wm, rt, m);
    emit_rt_num_to_str(wm, rt, m);
    emit_rt_to_str(wm, rt, m);
    emit_rt_print_val(wm, rt);
    emit_rt_typeof(wm, rt, m);
    emit_rt_fmod_f64(wm, rt);
    emit_rt_exp_f64(wm, rt);
    rt.collections = test_host || embedded || (ir.needs & NEED_COLLECTIONS) != 0;
    rt.utf8 = (ir.needs & NEED_UTF8) != 0;
    rt.iterator_factories = test_host || embedded || (ir.needs & NEED_ITERATOR_FACTORIES) != 0;
    rt.math_global = test_host || embedded || (ir.needs & NEED_MATH) != 0;
    rt.regex = (ir.needs & NEED_REGEX) != 0;
    for f in ir.funcs {
        if (f.flags & (FN_GEN | FN_ASYNC)) != 0 { rt.generators = true; break; }
    }
    emit_rt_log_f64(wm, rt, 0, rt.fn_log_f64);
    emit_rt_pow_f64(wm, rt);
    if rt.math_global {
        emit_math_deltas(wm, rt);
        emit_rt_log_f64(wm, rt, 2, rt.fn_log2);
        emit_rt_log_f64(wm, rt, 10, rt.fn_log10);
        emit_math_trig(wm, rt);
        emit_rt_atan_f64(wm, rt);
    } else {
        cg_unused_services(wm, rt.fn_expm1, rt.fn_log1p);
        cg_unused_services(wm, rt.fn_log2, rt.fn_log10);
        cg_unused_services(wm, rt.fn_trig, rt.fn_atan_f64);
    }
    emit_rt_add(wm, rt, m);
    emit_rt_num_binop(wm, rt, rt.fn_sub, 0);
    emit_rt_num_binop(wm, rt, rt.fn_mul, 1);
    emit_rt_num_binop(wm, rt, rt.fn_div, 2);
    emit_rt_num_binop(wm, rt, rt.fn_mod, 3);
    emit_rt_num_binop(wm, rt, rt.fn_exp, 4);
    emit_rt_bit_binop(wm, rt, rt.fn_shl, 0);
    emit_rt_bit_binop(wm, rt, rt.fn_sar, 1);
    emit_rt_bit_binop(wm, rt, rt.fn_shr, 2);
    emit_rt_bit_binop(wm, rt, rt.fn_band, 3);
    emit_rt_bit_binop(wm, rt, rt.fn_bor, 4);
    emit_rt_bit_binop(wm, rt, rt.fn_bxor, 5);
    emit_rt_seq(wm, rt);
    emit_rt_eq(wm, rt);
    emit_rt_relop(wm, rt, rt.fn_lt, 0);
    emit_rt_relop(wm, rt, rt.fn_le, 1);
    emit_rt_relop(wm, rt, rt.fn_gt, 2);
    emit_rt_relop(wm, rt, rt.fn_ge, 3);
    emit_rt_throw_err(wm, rt, m);
    emit_rt_throw_unsupported_eval(wm, rt, m);
    emit_rt_check_tdz(wm, rt, m);

    if rt.fn_replace_map >= 0 { emit_rt_replacement_map(wm, rt, m); }
    rt.intl_globals = (ir.needs & NEED_INTL_GLOBALS) != 0;
    rt.date_now = rt.intl_globals || (ir.needs & NEED_DATE_NOW) != 0;
    rt.locale_methods = (ir.needs & NEED_LOCALE_METHODS) != 0;
    rt.promises = (ir.needs & NEED_PROMISES) != 0;
    if (ir.needs & NEED_UNICODE) == 0 { cg_unused_services(wm, rt.fn_unicode_lookup, rt.fn_case_context); }
    else {
        let normalize = (ir.needs & NEED_NORMALIZE) != 0;
        emit_unicode_tables(wm, rt, m, normalize);
        if !normalize { cg_unused_services(wm, rt.fn_uc_compose, rt.fn_normalize); }
    }
    emit_rt_uri(wm, rt, m);
    emit_rt_utf16_at(wm, rt);
    emit_rt_encode_point(wm, rt);
    emit_rt_str_concat(wm, rt);
    if rt.fn_str_append >= 0 { emit_rt_str_append(wm, rt, m); }
    emit_rt_str_eq(wm, rt);
    emit_rt_str_cmp(wm, rt);
    emit_ascii(wm, rt);
    emit_str_offset(wm, rt);
    emit_rt_str_slice(wm, rt, m);
    emit_rt_str_index_of(wm, rt);
    emit_rt_new_obj(wm, rt);
    emit_rt_typed_length(wm, rt);
    emit_rt_prop_bucket(wm, rt);
    if rt.fn_active_function >= 0 { emit_rt_active_function(wm, rt, m); }
    emit_rt_prop_def_raw(wm, rt);
    if rt.fn_define_private >= 0 { emit_rt_define_private(wm, rt, m); }
    emit_create_data(wm, rt, m);
    if rt.extended_globals {
        emit_byte_decode(wm, rt, m);
        emit_byte_encode(wm, rt, m);
    } else { cg_unused_services(wm, rt.fn_byte_decode, rt.fn_byte_encode); }
    emit_rt_index_key(wm, rt);
    emit_rt_typed_index(wm, rt, m);
    emit_rt_order_keys(wm, rt);
    emit_cached_get(wm, rt);
    if rt.fn_length_get >= 0 { emit_length_get(wm, rt, m); }
    if rt.fn_byte_length_get >= 0 { emit_byte_length_get(wm, rt); }
    emit_rt_prop_get(wm, rt, m);
    emit_rt_proxy_check(wm, rt, m);
    emit_rt_prop_set(wm, rt, m);
    emit_rt_prop_del(wm, rt, m);
    emit_rt_new_arr(wm, rt);
    emit_rt_arr_resize(wm, rt);
    emit_rt_arr_set(wm, rt);
    emit_rt_arr_push(wm, rt);
    emit_rt_arr_slice(wm, rt);
    emit_rt_iter_step(wm, rt, m);
    emit_rt_iter_to_arr(wm, rt, m);
    emit_rt_arr_spread(wm, rt);
    emit_rt_enumeration(wm, rt, m);
    emit_rt_copy_properties(wm, rt, m);
    emit_rt_in(wm, rt, m);
    emit_rt_instanceof(wm, rt, m);
    emit_rt_new_fn(wm, rt, m);
    emit_shadow_call(wm, rt, m);
    emit_shadow_value(wm, rt, m);
    emit_rt_call(wm, rt, m);
    emit_rt_call_spread(wm, rt);
    emit_rt_function_realm(wm, rt, m);
    emit_rt_new(wm, rt, m);
    emit_rt_new_spread(wm, rt);
    emit_rt_class_init(wm, rt, m);
    emit_rt_globals(wm, rt, m);
    emit_rt_bigint(wm, rt, m);

    if json {
        emit_rt_json_stringify(wm, rt, m);
        emit_rt_json_parse(wm, rt, m);
    }
    if (ir.needs & NEED_REGEX) == 0 && cg_closed_scalars(m, ir, embedded) {
        cg_unused_services(wm, rt.fn_regex_escape, rt.fn_regex_exec);
    } else {
        emit_rx_units(wm, rt, m);
        emit_rx_slice(wm, rt);
        // Plain split/replace and UTF-16 operations share units and slices
        // with RegExp, but do not require pattern compilation or execution.
        if rt.regex {
            emit_rt_regex_escape(wm, rt, m);
            emit_rt_regex_dispatch(wm, rt, m);
            emit_rt_regex_new(wm, rt, m);
            emit_rt_regex_exec(wm, rt, m);
            emit_rx_compile(wm, rt, m);
            emit_rx_property(wm, rt, m);
            emit_rx_member(wm, rt);
            emit_rx_case(wm, rt);
            emit_rx_atom(wm, rt);
            emit_rx_set(wm, rt);
            emit_rx_run(wm, rt, m);
        } else {
            cg_unused_services(wm, rt.fn_regex_escape, rt.fn_regex_dispatch);
            cg_unused_services(wm, rt.fn_rx_compile, rt.fn_rx_property);
            cg_unused_services(wm, rt.fn_regex_new, rt.fn_regex_exec);
        }
        emit_rt_replace(wm, rt, m);
        emit_rt_regex_methods(wm, rt, m);
    }
    if rt.promises {
        emit_rt_promises(wm, rt, m);
        emit_promise_static(wm, rt, m);
        emit_from(wm, rt, m);
    } else {
        cg_unused_services(wm, rt.fn_from, rt.fn_from);
        cg_unused_services(wm, rt.fn_promise_static, rt.fn_await);
    }
    if rt.extended_globals { emit_stack(wm, rt, m); }
    else { cg_unused_services(wm, rt.fn_stack, rt.fn_stack); }
    if ir.unit_count > 0 { emit_modules(wm, rt, m, ir); }
    emit_rt_enter_realm(wm, rt);
    emit_named_intrinsic(wm, rt, m);
    emit_rt_init_realm(wm, rt, m);
    if rt.intl_globals {
        emit_calendar(wm, rt, m);
        emit_rt_date(wm, rt, m);
        emit_instant_parse(wm, rt, false);
        emit_instant_parse(wm, rt, true);
        emit_timezone(wm, rt);
        emit_date_format(wm, rt, m);
        emit_segmenter(wm, rt, m);
        emit_displaynames(wm, rt, m);
        emit_durationformat(wm, rt, m);
        emit_relative(wm, rt, m);
        emit_plural(wm, rt, m);
        emit_listformat(wm, rt, m);
        emit_zoned(wm, rt, m);
        emit_duration(wm, rt, m);
        emit_plain(wm, rt, m);
        emit_instant_format(wm, rt, m);
    } else {
        cg_unused_services(wm, rt.fn_zoned, rt.fn_plain);
        cg_unused_services(wm, rt.fn_zone_table, rt.fn_date);
    }
    if !rt.locale_methods {
        cg_unused_services(wm, rt.fn_loc_max, rt.fn_loc_list);
    } else {
        // Number and string prototype methods can be looked up by computed
        // keys even without any reference to the Intl namespace.
        if !rt.intl_globals {
            cg_unused_services(wm, rt.fn_loc_max, rt.fn_loc_info);
            cg_unused_services(wm, rt.fn_locale, rt.fn_dtf_emit);
            emit_plural_category(wm, rt);
        }
        emit_locales(wm, rt, m);
        emit_collator(wm, rt, m);
        emit_number_format(wm, rt, m);
    }
    emit_rt_call_builtin(wm, rt, m, ir.explain);
    if rt.fn_encode_buffer >= 0 { emit_encode_buffer(wm, rt, m); }

    cg_record_shapes(wm, rt, m, ir);
    // 8. Emit all compiled JavaScript functions (fast-entry + generic wrapper when eligible).
    for fid in ir.funcs.len {
        if rt.js_fast_funcs[fid] >= 0 {
            let fk = rt.js_fast_arity[fid];
            cg_emit_func_body(wm, rt, m, ir, fid, true, fk);
            cg_emit_fast_stub(wm, rt, fid, fk);
        } else {
            cg_emit_func_body(wm, rt, m, ir, fid, false, 0);
        }
    }

    // 9. Emit `_start` last (after all static string data segments are placed!).
    if embedded { emit_embedded(wm, rt, m, ir, ty_void_i64); }
    // Include program literals in the immutable key range.
    emit_rt_record(wm, rt);
    emit_rt_prop_find_own(wm, rt, m);
    var load_error: i64 = 0;
    if loader >= 0 { load_error = TAG_STR | rt_static_str(wm, rt, m, "Module chunk was not loaded"); }
    cg_emit_start(wm, rt, m, ir, embedded);
    emit_gc(wm, rt);

    if ir.explain { cg_effect_symbols(rt, ir); }
    if loader >= 0 && !emit_chunks(wm, rt, ir, m, chunk_dir, chunk_sources[..], loader, load_error) {
        model_error(m, DIAG_INTERNAL, 0, "could not write module chunk");
        return;
    }
    // 10. Serialize final WebAssembly binary!
    wm_emit(wm, out);
}

// Constructors keep computed field keys after the home object and optional callee.
fn field_key_offset(rt: const RtPlan&, ctor: IrFunc, slot: i64) -> i64 {
    return rt.capture_bytes[ctor.id] + (if ctor.mapped_args { 16 } else { 8 }) + slot * 8;
}
