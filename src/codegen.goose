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
import numtree;
import whole;
import textread;
import branch;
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
import rt_shape;
import rt_function;
import rt_shadow;
import rt_bytes;
import rt_bigint;
import rt_extra;
import rt_regex;
import rx_native;
import rt_uri;
import rt_unicode;
import rt_replace;
import rt_pattern;
import rt_text;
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
import invoke;
import targets;
import direct;
import fields;
import methods;
import switches;
import forin;
import receivers;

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

// Pops argN-1..arg0 into [sp .. sp + argc*8 - 8] using scratch i32 local `loc_sp` and i64 `loc_tmp`.
fn cg_spill_args(b: u8[>..]&, rt: const RtPlan&, argc: i64, loc_sp: i64, loc_tmp: i64) {
    w_arg_window(b, rt, argc); w_local_set(b, loc_sp);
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
// Every value that is not a number has the bits of a NaN, and NaNs pass through
// arithmetic. So only a result that is NaN needs a closer look at the operands.
fn cg_inline_arith(b: u8[>..]&, T0: i64, T1: i64, F0: i64, op_kind: i64, slow_fn: i64, owner: i64, append_fn: i64) {
    w_local_set(b, T1);
    w_local_tee(b, T0); w_f64_reinterpret_i64(b);
    w_local_get(b, T1); w_f64_reinterpret_i64(b);
    if op_kind == 0 { w_f64_add(b); }
    else if op_kind == 1 { w_f64_sub(b); }
    else if op_kind == 2 { w_f64_mul(b); }
    else { w_f64_div(b); }
    w_local_tee(b, F0); w_local_get(b, F0); w_f64_eq(b);
    w_if(b, WT_I64);
        w_local_get(b, F0); w_i64_reinterpret_f64(b);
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

// Read a cell whose address is on the stack and whose text may be marked as
// its own. Only the mark changes: the string itself never moves.
fn cg_shared_text(b: u8[>..]&, mode: i64, cell: i64, value: i64) {
    w_local_tee(b, cell); w_i64_load(b, 0); w_local_tee(b, value);
    if mode == CELL_PEEK {
        // Numbers never have the tag's bits, and marks never stay on them.
        w_i64_const(b, 48); w_i64_shr_u(b); w_i64_const(b, (TAG_STR >> 48) & 65535); w_i64_eq(b);
        w_if(b, WT_I64); w_local_get(b, value); w_i64_const(b, ~(STR_OWNED | STR_LENT)); w_i64_and(b);
        w_else(b); w_local_get(b, value); w_end(b);
        return;
    }
    w_marked_text(b);
    w_if(b, WT_VOID);
        // Lent a second time means that the first append never finished.
        w_local_get(b, cell);
        w_local_get(b, value); w_i64_const(b, ~(STR_OWNED | STR_LENT)); w_i64_and(b);
        if mode == CELL_LEND {
            w_local_get(b, value); w_i64_const(b, STR_OWNED); w_i64_and(b); w_i64_const(b, 1); w_i64_shl(b); w_i64_or(b);
        }
        w_i64_store(b, 0);
        w_local_get(b, value); w_i64_const(b, ~(STR_OWNED | STR_LENT)); w_i64_and(b); w_local_set(b, value);
    w_end(b);
    w_local_get(b, value);
}

// Comparisons produce i32 until a JavaScript value is required.
fn cg_inline_cmp_i32(b: u8[>..]&, rt: const RtPlan&, T0: i64, T1: i64, cmp_kind: i64) {
    w_local_set(b, T1);
    w_local_set(b, T0);
    if cmp_kind == IR_SEQ || cmp_kind == IR_SNE {
        w_is_num_local(b, T0);
        w_is_num_local(b, T1);
        w_i32_and(b);
        w_if(b, WT_I32);
            w_local_get(b, T0); w_f64_reinterpret_i64(b);
            w_local_get(b, T1); w_f64_reinterpret_i64(b);
            if cmp_kind == IR_SEQ { w_f64_eq(b); } else { w_f64_ne(b); }
        w_else(b);
            w_local_get(b, T0); w_local_get(b, T1); w_call(b, rt.fn_seq);
            if cmp_kind == IR_SNE { w_i32_eqz(b); }
        w_end(b);
        return;
    }
    // Two values of which neither this comparison nor its opposite holds are
    // not both numbers, or one is NaN.
    w_local_get(b, T0); w_f64_reinterpret_i64(b);
    w_local_get(b, T1); w_f64_reinterpret_i64(b);
    if cmp_kind == IR_LT { w_f64_lt(b); }
    else if cmp_kind == IR_LE { w_f64_le(b); }
    else if cmp_kind == IR_GT { w_f64_gt(b); }
    else { w_f64_ge(b); }
    w_if(b, WT_I32);
        w_i32_const(b, 1);
    w_else(b);
        w_local_get(b, T0); w_f64_reinterpret_i64(b);
        w_local_get(b, T1); w_f64_reinterpret_i64(b);
        if cmp_kind == IR_LT { w_f64_ge(b); }
        else if cmp_kind == IR_LE { w_f64_gt(b); }
        else if cmp_kind == IR_GT { w_f64_le(b); }
        else { w_f64_lt(b); }
        w_if(b, WT_I32);
            w_i32_const(b, 0);
        w_else(b);
            cg_order_any(b, rt, T0, T1, cmp_kind);
        w_end(b);
    w_end(b);
}

// i32: an ordering of values of any type.
fn cg_order_any(b: u8[>..]&, rt: const RtPlan&, T0: i64, T1: i64, kind: i64) {
    w_local_get(b, T0);
    w_local_get(b, T1);
    if kind == IR_LT { w_call(b, rt.fn_lt); }
    else if kind == IR_LE { w_call(b, rt.fn_le); }
    else if kind == IR_GT { w_call(b, rt.fn_gt); }
    else { w_call(b, rt.fn_ge); }
    cg_primitive(b, rt, JS_TRUE); w_i64_eq(b);
}

fn w_order(b: u8[>..]&, kind: i64) {
    if kind == IR_LT { w_f64_lt(b); } else if kind == IR_LE { w_f64_le(b); } else if kind == IR_GT { w_f64_gt(b); } else { w_f64_ge(b); }
}

fn cg_order_f64(b: u8[>..]&, T0: i64, T1: i64, kind: i64) {
    w_local_get(b, T0); w_f64_reinterpret_i64(b);
    w_local_get(b, T1); w_f64_reinterpret_i64(b);
    w_order(b, kind);
}

// Wasm blocks between here and the end of a label of the program.
fn cg_label_depth(arms: const bool[:], label: i64) -> i64 {
    var depth = label;
    for k in label + 1 { if k < arms.len && arms[arms.len - 1 - k] { depth += 1; } }
    return depth;
}

// Does the comparison before `at` only decide a jump, and have a short form?
fn cg_compare_leaf(ir: const IrModule&, f: IrFunc, p: const BranchPlan&, at: i64) -> bool {
    let k = if at < f.ops_len && ir.ops[f.ops_start + at].code == IR_NOT { at + 1 } else { at };
    if k >= f.ops_len || p.leaf_at[k] < 0 { return false; }
    return branch_short(ir, f.ops_start + at - 1);
}

// Typed arrays that the program names get their own way in loops.
fn cg_view_kinds(m: const Model&, ir: const IrModule&) -> i64 {
    var kinds: i64 = 0;
    for op in ir.ops {
        if op.code != IR_GLOBAL_GET || op.a < 0 || op.a >= PRIVATE_KEY { continue; }
        let name = model_atom_bytes(m, op.a);
        if name == "Uint8Array" || name == "TextEncoder" { kinds |= 1 << TAK_U8; }
        else if name == "Uint8ClampedArray" { kinds |= 1 << TAK_U8C; }
        else if name == "Int8Array" { kinds |= 1 << TAK_I8; }
        else if name == "Uint16Array" { kinds |= 1 << TAK_U16; }
        else if name == "Int16Array" { kinds |= 1 << TAK_I16; }
        else if name == "Uint32Array" { kinds |= 1 << TAK_U32; }
        else if name == "Int32Array" { kinds |= 1 << TAK_I32; }
        else if name == "Float32Array" { kinds |= 1 << TAK_F32; }
        else if name == "Float64Array" { kinds |= 1 << TAK_F64; }
    }
    return kinds;
}

fn cg_item_view(items: const ItemView[:], at: i64, local: i64) -> i64 {
    for k in items.len { if items[k].local == local && items[k].from < at && at < items[k].end { return k; } }
    return -1;
}

// Look at an indexed value before a loop.
fn cg_view_items(b: u8[>..]&, rt: const RtPlan&, v: ItemView, value: i64, S0: i64, S1: i64) {
    w_i64_const(b, 0); w_local_set(b, v.length);
    w_block(b, WT_VOID);
        w_has_tag_local(b, value, TAG_ARR); w_br_if(b, 0);
        w_local_get(b, value); w_i32_wrap_i64(b); w_local_set(b, S0);
        w_has_tag_local(b, value, TAG_STR);
        w_if(b, WT_VOID);
            w_local_get(b, S0); w_i32_load(b, 4); w_i32_const(b, STR_FLAG_ASCII); w_i32_and(b); w_i32_eqz(b); w_br_if(b, 1);
            w_local_get(b, S0); w_i32_const(b, 8); w_i32_add(b); w_local_set(b, v.words + VIEW_BASE);
            w_i32_const(b, VIEW_TEXT); w_local_set(b, v.words + VIEW_KIND);
            w_i32_const(b, rt.no_object); w_local_set(b, v.words + VIEW_OWNER);
            w_i32_const(b, 0); w_local_set(b, v.words + VIEW_PROTO);
            w_local_get(b, S0); w_i32_load(b, 0); w_i64_extend_i32_u(b); w_local_set(b, v.length);
        w_else(b);
            w_has_tag_local(b, value, TAG_OBJ); w_i32_eqz(b); w_br_if(b, 1);
            w_local_get(b, S0); w_i32_load(b, 0); w_i32_const(b, OK_TARR); w_i32_ne(b); w_br_if(b, 1);
            w_local_get(b, S0); w_i32_load(b, 12); w_br_if(b, 1);
            w_local_get(b, S0); w_i32_load(b, 4); w_local_tee(b, v.words + VIEW_PROTO); w_i32_eqz(b); w_br_if(b, 1);
            w_local_get(b, v.words + VIEW_PROTO); w_i32_load(b, 20); w_i32_const(b, OF_VIEW_PROTO); w_i32_and(b); w_i32_eqz(b); w_br_if(b, 1);
            w_local_get(b, S0); w_i32_load(b, 40); w_i32_load(b, 20);
            w_i32_const(b, OF_DETACHED | OF_RESIZABLE | OF_SHARED | OF_IMMUTABLE); w_i32_and(b); w_br_if(b, 1);
            w_local_get(b, S0); w_i32_load(b, 32); w_local_set(b, v.words + VIEW_BASE);
            w_local_get(b, S0); w_i32_load(b, 28); w_local_set(b, v.words + VIEW_KIND);
            w_local_get(b, S0); w_local_set(b, v.words + VIEW_OWNER);
            w_local_get(b, S0); w_i32_load(b, 24); w_i64_extend_i32_u(b); w_local_set(b, v.length);
        w_end(b);
        w_global_get(b, rt.g_detached); w_local_set(b, v.words + VIEW_STAMP);
    w_end(b);
}

// Push the address of the counted item of a view, or jump out.
fn w_view_guard(b: u8[>..]&, rt: const RtPlan&, v: ItemView, count: i64) {
    w_local_get(b, count); w_local_get(b, v.length); w_i64_ge_u(b); w_br_if(b, 0);
    w_global_get(b, rt.g_detached); w_local_get(b, v.words + VIEW_STAMP); w_i32_ne(b); w_br_if(b, 0);
}

fn view_shift(kind: i64) -> i64 {
    return if kind <= TAK_U8C { 0 } else if kind <= TAK_U16 { 1 } else if kind <= TAK_F32 { 2 } else { 3 };
}

fn w_view_address(b: u8[>..]&, v: ItemView, count: i64, shift: i64) {
    w_local_get(b, v.words + VIEW_BASE); w_local_get(b, count); w_i32_wrap_i64(b);
    if shift > 0 { w_i32_const(b, shift); w_i32_shl(b); }
    w_i32_add(b);
}

// Count with the number in `key`, or jump out if it is no index.
fn w_loose_count(b: u8[>..]&, key: i64, count: i64, number: i64) {
    w_local_get(b, key); w_f64_reinterpret_i64(b); w_local_tee(b, number); w_i32_trunc_sat_f64_u(b); w_i64_extend_i32_u(b); w_local_tee(b, count);
    w_i32_wrap_i64(b); w_f64_convert_i32_u(b); w_local_get(b, number); w_f64_ne(b); w_br_if(b, 0);
}

// Leave the counted item and jump one block out, or jump to the end of this one.
fn cg_view_read(b: u8[>..]&, rt: const RtPlan&, v: ItemView, count: i64, F0: i64, S0: i64, S1: i64) {
    w_view_guard(b, rt, v, count);
    for kind in TAK_F64 + 1 {
        if (rt.view_kinds & (1 << kind)) == 0 { continue; }
        w_local_get(b, v.words + VIEW_KIND); w_i32_const(b, kind); w_i32_eq(b);
        w_if(b, WT_VOID);
            w_view_address(b, v, count, view_shift(kind));
            if kind == TAK_I8 { w_i32_load8_s(b, 0); }
            else if kind == TAK_U8 || kind == TAK_U8C { w_i32_load8_u(b, 0); }
            else if kind == TAK_I16 { w_i32_load16_s(b, 0); }
            else if kind == TAK_U16 { w_i32_load16_u(b, 0); }
            else if kind == TAK_I32 || kind == TAK_U32 { w_i32_load(b, 0); }
            else if kind == TAK_F32 { w_f32_load(b, 0); w_f64_promote_f32(b); }
            else { w_f64_load(b, 0); }
            if kind == TAK_U32 { w_f64_convert_i32_u(b); } else if kind < TAK_F32 { w_f64_convert_i32_s(b); }
            else { w_local_tee(b, F0); w_local_get(b, F0); w_f64_ne(b); w_br_if(b, 1); w_local_get(b, F0); }
            w_i64_reinterpret_f64(b); w_br(b, 2);
        w_end(b);
    }
    w_local_get(b, v.words + VIEW_KIND); w_i32_const(b, VIEW_TEXT); w_i32_ne(b); w_br_if(b, 0);
    w_view_address(b, v, count, 0); w_i32_load8_u(b, 0); w_local_set(b, S1);
    w_char_str(b, rt, S1, S0); w_br(b, 1);
}

// The same for a store of the value in `value`.
// It comes from the operation `from`, which may be a constant.
fn cg_view_write(b: u8[>..]&, rt: const RtPlan&, v: ItemView, count: i64, value: i64, from: IrOp) {
    w_view_guard(b, rt, v, count);
    let whole = from.code == IR_NUM && from.num >= -2147483648.0 && from.num <= 2147483647.0 && from.num == (from.num as! i64);
    if !whole { w_bit_guard(b, value); w_i32_eqz(b); w_br_if(b, 0); }
    for kind in TAK_F64 + 1 {
        if (rt.view_kinds & (1 << kind)) == 0 || kind == TAK_U8C { continue; }
        w_local_get(b, v.words + VIEW_KIND); w_i32_const(b, kind); w_i32_eq(b);
        w_if(b, WT_VOID);
            let shift = view_shift(kind);
            w_view_address(b, v, count, shift);
            if kind < TAK_F32 && whole { w_i32_const(b, from.num as! i64); } else if kind < TAK_F32 { w_bit_operand(b, value); } else { w_local_get(b, value); w_f64_reinterpret_i64(b); }
            if shift == 0 { w_i32_store8(b, 0); } else if shift == 1 { w_i32_store16(b, 0); }
            else if kind < TAK_F32 { w_i32_store(b, 0); }
            else if kind == TAK_F32 { w_f32_demote_f64(b); w_f32_store(b, 0); }
            else { w_f64_store(b, 0); }
            w_local_get(b, value); w_br(b, 2);
        w_end(b);
    }
}

fn w_count_value(b: u8[>..]&, count: i64) { w_local_get(b, count); w_f64_convert_i64_s(b); w_i64_reinterpret_f64(b); }

// A store that keeps the value of a counter next to its count, for the code
// that reads values only. It goes again if there is no such code.
struct Mirror {
    start: i64 = 0,
    len: i64 = 0,
    local: i64 = 0,
}

fn w_mirror(b: u8[>..]&, mirrors: Mirror[>..]&, count: i64, js: i64, l: i64) {
    let start = b.len;
    w_count_value(b, count); w_local_set(b, js + l);
    mirrors.push(Mirror { start: start, len: b.len - start, local: l });
}

// Drop the stores that nothing reads. Checkpoints do not save counters.
fn cg_drop_mirrors(b: u8[>..]&, mirrors: const Mirror[:], spills: WasmSpan[>..]&, js: i64, locals: i64) {
    var read: bool[>..] = [];
    read.resize(locals, false);
    var pos: i64 = 0;
    while pos < b.len {
        let op = b[pos];
        let arg = wb_next(b[..], pos);
        if arg < 0 { return; }
        if op == 0x20 && arg >= js && arg < js + locals { read[arg - js] = true; }
    }
    var out: u8[>..] = [];
    var from: i64 = 0;
    var next: i64 = 0;
    for m in mirrors {
        if read[m.local] { continue; }
        while next < spills.len && spills[next].start < m.start { spills[next].start = out.len + spills[next].start - from; next += 1; }
        out.append(b[from..m.start]);
        from = m.start + m.len;
    }
    while next < spills.len { spills[next].start = out.len + spills[next].start - from; next += 1; }
    out.append(b[from..]);
    b.clear();
    b.append(out[..]);
}

// Steps of a counter whose count is on the stack.
fn cg_count_steps(b: u8[>..]&, mirrors: Mirror[>..]&, ir: const IrModule&, f: const IrFunc&, from: i64, end: i64, counts: const i64[:], js: i64) {
    var i = from;
    while i < end {
        let step = ir.ops[f.ops_start + i];
        i += 1;
        if step.code == IR_INC_VAL { w_i64_const(b, 1); w_i64_add(b); }
        else if step.code == IR_DEC_VAL { w_i64_const(b, 1); w_i64_sub(b); }
        else if step.code == IR_NUM {
            w_i64_const(b, step.num as! i64);
            if ir.ops[f.ops_start + i].code == IR_ADD { w_i64_add(b); } else { w_i64_sub(b); }
            i += 1;
        } else if step.code == IR_LOCAL_TEE || step.code == IR_LOCAL_SET {
            w_local_set(b, counts[step.a]);
            w_mirror(b, mirrors, counts[step.a], js, step.a);
            if step.code == IR_LOCAL_TEE { w_local_get(b, counts[step.a]); }
        }
    }
}

// Compare a count with the length of the value in `v`, like cg_compare_jump.
// `text` is the local of a text view, or -1.
fn cg_count_length(b: u8[>..]&, rt: const RtPlan&, count: i64, v: i64, text: i64, items: const ItemView[:], item: i64, kind: i64, want: bool, depth: i64, unchecked: bool, T0: i64, T1: i64, S0: i64, S1: i64) {
    w_block(b, WT_VOID);
        if text >= 0 && kind == IR_LT {
            // Inside the text. The rest happens once.
            w_local_get(b, count); w_local_get(b, text); w_i64_lt_u(b); w_br_if(b, if want { depth + 1 } else { 0 });
        } else if item >= 0 && kind == IR_LT {
            // The same, as long as `length` is the one that arrays inherit.
            let v = items[item];
            w_block(b, WT_VOID);
                w_local_get(b, count); w_local_get(b, v.length); w_i64_ge_u(b); w_br_if(b, 0);
                w_global_get(b, rt.g_detached); w_local_get(b, v.words + VIEW_STAMP); w_i32_xor(b);
                w_global_get(b, rt.g_intrinsic_dirty); w_i32_or(b);
                w_local_get(b, v.words + VIEW_OWNER); w_i32_load(b, 12); w_i32_or(b);
                w_local_get(b, v.words + VIEW_OWNER); w_i32_load(b, 4); w_local_get(b, v.words + VIEW_PROTO); w_i32_xor(b); w_i32_or(b);
                w_i32_eqz(b); w_br_if(b, if want { depth + 2 } else { 1 });
            w_end(b);
        }
        w_block(b, WT_VOID);
            w_local_get(b, v); w_i32_wrap_i64(b); w_local_set(b, S0);
            w_has_tag_local(b, v, TAG_ARR);
            w_if(b, WT_VOID);
                w_local_get(b, S0); w_i32_load(b, 0); w_i32_const(b, OK_ARR); w_i32_ne(b); w_br_if(b, 1);
                w_local_get(b, S0); w_i32_load(b, 24); w_local_tee(b, S1);
                w_local_get(b, S0); w_i32_load(b, 36); w_i32_lt_u(b); w_br_if(b, 1);
            w_else(b);
                w_has_tag_local(b, v, TAG_STR); w_i32_eqz(b); w_br_if(b, 1);
                w_local_get(b, S0); w_i32_load(b, 4); w_i32_const(b, STR_FLAG_ASCII); w_i32_and(b); w_i32_eqz(b); w_br_if(b, 1);
                w_local_get(b, S0); w_i32_load(b, 0); w_local_set(b, S1);
            w_end(b);
            w_local_get(b, count); w_local_get(b, S1); w_i64_extend_i32_u(b);
            if kind == IR_LT { w_i64_lt_s(b); } else if kind == IR_LE { w_i64_le_s(b); } else if kind == IR_GT { w_i64_gt_s(b); } else { w_i64_ge_s(b); }
            if want { w_br_if(b, depth + 2); w_br(b, 1); } else { w_br_if(b, 1); w_br(b, depth + 2); }
        w_end(b);
        w_local_get(b, v);
        if unchecked { w_call(b, rt.fn_check_tdz); }
        w_call(b, rt.fn_length_get); w_local_set(b, T1);
        w_local_get(b, count); w_f64_convert_i64_s(b); w_i64_reinterpret_f64(b); w_local_set(b, T0);
        cg_compare_jump(b, rt, T0, T1, kind, want, depth + 1);
    w_end(b);
}

fn cg_open_blocks(b: u8[>..]&, leaf: BranchLeaf) {
    for k in leaf.opens { w_block(b, if k > 0 || leaf.typed < 0 { WT_VOID } else if leaf.typed == 1 { WT_I32 } else { WT_I64 }); }
}

// Compare T0 with T1 and jump `depth` blocks out if the result is `want`.
fn cg_compare_jump(b: u8[>..]&, rt: const RtPlan&, T0: i64, T1: i64, kind: i64, want: bool, depth: i64) {
    if kind == IR_SEQ {
        w_block(b, WT_VOID);
            w_local_get(b, T0); w_f64_reinterpret_i64(b); w_local_get(b, T1); w_f64_reinterpret_i64(b); w_f64_eq(b);
            w_br_if(b, if want { depth + 1 } else { 0 });
            // One number here, and the two differ.
            w_is_num_local(b, T0); w_is_num_local(b, T1); w_i32_or(b);
            w_br_if(b, if want { 0 } else { depth + 1 });
            w_local_get(b, T0); w_local_get(b, T1); w_call(b, rt.fn_seq);
            if !want { w_i32_eqz(b); }
            w_br_if(b, depth + 1);
        w_end(b);
        return;
    }
    // Two values of which neither this comparison nor its opposite holds are
    // not both numbers, or one is NaN.
    let opposite = if kind == IR_LT { IR_GE } else if kind == IR_LE { IR_GT } else if kind == IR_GT { IR_LE } else { IR_LT };
    if want { cg_order_f64(b, T0, T1, kind); w_br_if(b, depth); }
    w_block(b, WT_VOID);
        if !want { cg_order_f64(b, T0, T1, kind); w_br_if(b, 0); }
        cg_order_f64(b, T0, T1, opposite); w_br_if(b, if want { 0 } else { depth + 1 });
        cg_order_any(b, rt, T0, T1, kind);
        if !want { w_i32_eqz(b); }
        w_br_if(b, depth + 1);
    w_end(b);
}

// i32: whether typeof the value in `v` is the name `atom`.
fn cg_type_test(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&, v: i64, atom: i64) {
    let name = model_atom_bytes(m, atom);
    if name == "number" { w_is_num_local(b, v); }
    else if name == "string" { w_has_tag_local(b, v, TAG_STR); }
    else if name == "symbol" { w_has_tag_local(b, v, TAG_SYM); }
    else if name == "bigint" { w_has_tag_local(b, v, TAG_BIG); }
    else if name == "boolean" {
        w_local_get(b, v); cg_primitive(b, rt, JS_FALSE); w_i64_eq(b);
        w_local_get(b, v); cg_primitive(b, rt, JS_TRUE); w_i64_eq(b); w_i32_or(b);
    } else if name == "function" {
        w_has_tag_local(b, v, TAG_FN);
        if rt.test_host { w_if(b, WT_I32); w_is_html_dda(b, v); w_i32_eqz(b); w_else(b); w_i32_const(b, 0); w_end(b); }
    } else if name == "object" {
        // The tag of arrays follows the one of other objects.
        w_local_get(b, v); w_i64_const(b, TAG_OBJ); w_i64_sub(b); w_i64_const(b, TAG_FN - TAG_OBJ); w_i64_lt_u(b);
        w_local_get(b, v); w_i64_const(b, JS_NULL); w_i64_eq(b); w_i32_or(b);
    } else if name == "undefined" {
        w_local_get(b, v); cg_primitive(b, rt, JS_UNDEF); w_i64_eq(b);
        if rt.test_host { w_if(b, WT_I32); w_i32_const(b, 1); w_else(b); w_is_html_dda(b, v); w_end(b); }
    } else { w_i32_const(b, 0); }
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
            w_local_get(b, entry); w_i32_load(b, PROP_FLAGS); w_i32_const(b, PDF_DELETED | PDF_ACCESSOR | PDF_LAZY); w_i32_and(b); w_i32_eqz(b);
            w_i32_and(b);
            w_if(b, WT_VOID);
                w_local_get(b, entry); w_i64_load(b, 8); w_br(b, 2);
            w_end(b);
        w_end(b);
        w_global_get(b, rt.g_global_obj); w_i64_const(b, key);
        w_call(b, rt.fn_prop_find_own); w_local_tee(b, entry);
        w_if(b, WT_VOID);
            w_local_get(b, entry); w_i32_load(b, PROP_FLAGS); w_i32_const(b, PDF_ACCESSOR); w_i32_and(b); w_i32_eqz(b);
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
    w_local_tee(b, T0); w_i64_const(b, TAG_STR); w_i64_lt_u(b);
    w_if(b, WT_I32);
        // Only numbers compare, and NaN and both zeros are false.
        w_local_get(b, T0); w_i64_const(b, JS_TRUE); w_i64_eq(b);
        w_local_get(b, T0); w_f64_reinterpret_i64(b); w_f64_abs(b); w_f64_const(b, 0.0); w_f64_gt(b); w_i32_or(b);
    w_else(b);
        w_local_get(b, T0); w_i64_const(b, TAG_OBJ); w_i64_lt_u(b);
        w_if(b, WT_I32);
            w_local_get(b, T0); w_i32_wrap_i64(b); w_i32_load(b, 0); w_i32_const(b, 0); w_i32_ne(b);
        w_else(b);
            if rt.test_host { w_i32_const(b, 0); }
            else { w_local_get(b, T0); w_i64_const(b, TAG_BIG); w_i64_lt_u(b); }
            w_if(b, WT_I32); w_i32_const(b, 1);
            w_else(b); w_local_get(b, T0); w_call(b, rt.fn_to_bool); w_end(b);
        w_end(b);
    w_end(b);
    if invert { w_i32_eqz(b); }
}

// Register-only fast dispatch for verified unbound same-realm intrinsics
// inside small-arity call adapters, avoiding arg_window, arg_stack spills,
// fn_call, and fn_call_builtin. Any guard miss falls through cleanly.
// The callee (p1) is an ordinary function of this realm. Enter compiled code
// or a builtin without inline body directly. Anything else falls through.
fn cg_adapter_direct(b: u8[>..]&, rt: const RtPlan&, argc: i64, sp: i64, p1: i64, p2: i64, p3: i64) {
    // A try that hides its errors needs fn_call to reset its flag.
    if rt.g_catch_silent >= 0 { w_global_get(b, rt.g_catch_silent); w_i32_eqz(b); w_if(b, WT_VOID); }
    w_builtin_class(b, rt, p2);
    w_i32_const(b, BIC_CALL + (if argc <= 2 { (BIC_ARGS as i64) << argc } else { 0 })); w_i32_and(b); w_i32_eqz(b);
    w_if(b, WT_VOID);
        w_arg_window(b, rt, argc); w_local_set(b, sp);
        for i in argc { w_local_get(b, sp); w_local_get(b, 2 + i); w_i64_store(b, i * 8); }
        if argc > 0 { w_local_get(b, sp); w_i32_const(b, argc * 8); w_i32_add(b); w_global_set(b, rt.g_arg_sp); }
        w_local_get(b, p2); w_i32_eqz(b);
        w_if(b, WT_I64);
            w_record_call(b, rt, p1, p3, argc, 2);
            w_local_get(b, p1); w_i32_load(b, 28); w_local_get(b, 1); w_local_get(b, sp); w_i32_const(b, argc);
            // See fn_call: a generator takes the function itself.
            w_local_get(b, 0); cg_primitive(b, rt, JS_UNDEF);
            w_local_get(b, p1); w_i32_load(b, 20); w_i32_const(b, OF_GENERATOR); w_i32_and(b); w_select(b);
            w_local_get(b, p1); w_i32_load(b, 24); w_call_indirect(b, rt.ty_js_fn, 0);
        w_else(b);
            w_local_get(b, p2); w_local_get(b, 1); w_local_get(b, sp); w_i32_const(b, argc); cg_primitive(b, rt, JS_UNDEF);
            w_call(b, rt.fn_call_builtin);
        w_end(b);
        if argc > 0 { w_local_get(b, sp); w_global_set(b, rt.g_arg_sp); }
        w_return(b);
    w_end(b);
    if rt.g_catch_silent >= 0 { w_end(b); }
    w_local_get(b, p2); w_i32_eqz(b); w_br_if(b, 0);
}

// get, set, has and delete of Map, add, has and delete of Set.
fn cg_adapter_collection(b: u8[>..]&, rt: const RtPlan&, argc: i64, p1: i64, p2: i64, p3: i64) {
    if !rt.collections { return; }
    w_local_get(b, p2); w_i32_const(b, BI_MAP_GET); w_i32_sub(b); w_i32_const(b, BI_SET_DELETE - BI_MAP_GET); w_i32_le_u(b);
    w_if(b, WT_VOID);
        w_i32_const(b, OK_MAP); w_i32_const(b, OK_SET);
        w_local_get(b, p2); w_i32_const(b, BI_MAP_DELETE); w_i32_le_u(b); w_select(b); w_local_set(b, p3);
        if argc == 1 {
            w_local_get(b, p2); w_i32_const(b, BI_MAP_DELETE); w_i32_gt_u(b);
            w_local_get(b, p2); w_i32_const(b, BI_SET_ADD); w_i32_lt_u(b); w_i32_and(b); w_br_if(b, 1);
        } else {
            w_local_get(b, p2); w_i32_const(b, BI_MAP_SET); w_i32_ne(b); w_br_if(b, 1);
        }
        w_has_tag_local(b, 1, TAG_OBJ); w_i32_eqz(b); w_br_if(b, 1);
        w_local_get(b, 1); w_i32_wrap_i64(b); w_local_tee(b, p1); w_i32_load(b, 0); w_local_get(b, p3); w_i32_ne(b); w_br_if(b, 1);
        w_local_get(b, p2); w_local_get(b, p1); w_local_get(b, 2);
        if argc == 2 { w_local_get(b, 3); } else { w_i64_const(b, JS_UNDEF); }
        w_return_call(b, rt.fn_collection_call);
    w_end(b);
}

fn cg_adapter_fast_builtins(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&, argc: i64, sp: i64) {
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
        w_adapter_entry(b, rt, argc, p1, p2, p3);
        w_plain_callee(b, rt, 0, p1);
        w_local_get(b, p1); w_i32_load(b, 36); w_local_set(b, p2);
        if rt.bi_class != 0 { cg_adapter_direct(b, rt, argc, sp, p1, p2, p3); }
        else { w_local_get(b, p2); w_i32_eqz(b); w_br_if(b, 0); }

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
            w_local_get(b, p2); w_i32_const(b, BI_STR_TO_LOWER); w_i32_sub(b); w_i32_const(b, BI_STR_TO_UPPER - BI_STR_TO_LOWER); w_i32_le_u(b);
            w_if(b, WT_VOID);
                w_local_get(b, 1); w_local_get(b, p2); w_i32_const(b, BI_STR_TO_UPPER); w_i32_eq(b); w_call(b, rt.fn_latin_case); w_local_tee(b, v0);
                w_i64_eqz(b); w_br_if(b, 1); w_local_get(b, v0); w_return(b);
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
                // Callable proxies also require the ordinary revocation check.
                w_is_objlike_local(b, 2);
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
                    json_check_end(b, wm, rt, m, p1, p3, p4, p5);
                    w_i32_const(b, MEM_JSON_CURSOR); w_i64_const(b, 0); w_i64_store(b, 16);
                    w_local_get(b, v0); w_return(b);
                w_end(b);
            }
            cg_adapter_collection(b, rt, argc, p1, p2, p3);
        } else if argc == 2 {
            cg_adapter_collection(b, rt, argc, p1, p2, p3);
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
fn cg_call_adapter(wm: WasmModule&, rt: RtPlan&, m: Model&, argc: i64, mode: i64) -> i64 {
    let params: u8[6] = [WT_I64, WT_I64, WT_I64, WT_I64, WT_I64, WT_I64];
    let result: u8[1] = [WT_I64];
    let ty = wm_add_type(wm, params[0..argc+2], result[..]);
    let id = wm_reserve_func(wm, ty);
    let sp = argc + 2;
    let fast_bi = mode == 0 && argc <= 2 && rt.fn_call_builtin >= 0;
    var b: u8[>..] = [];
    let direct = mode == 0 && !fast_bi && rt.bi_class != 0;
    if fast_bi {
        cg_adapter_fast_builtins(b, wm, rt, m, argc, sp);
    } else if direct {
        w_block(b, WT_VOID);
            w_adapter_entry(b, rt, argc, sp+1, sp+2, sp+3);
            w_plain_callee(b, rt, 0, sp+1);
            w_local_get(b, sp+1); w_i32_load(b, 36); w_local_set(b, sp+2);
            cg_adapter_direct(b, rt, argc, sp, sp+1, sp+2, sp+3);
        w_end(b);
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
            w_block(b, WT_VOID);
                w_block(b, WT_VOID);
                    w_block(b, WT_VOID); w_clean_push_guard(b, rt, 0, 1, sp); w_br(b, 2); w_end(b);
                    w_intrinsic_guard(b, rt, 0, sp, BI_ARR_PUSH);
                    w_dense_push_guard(b, rt, 1, sp);
                    w_br(b, 1);
                w_end(b);
                w_br(b, 1);
            w_end(b);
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
        // Objects that take the parts of a text have their own `push`.
        w_block(b, WT_VOID); w_adapter_entry(b, rt, argc, sp, sp+1, sp+2); w_end(b);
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
    w_arg_window(b, rt, argc); w_local_set(b, sp);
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
    } else if direct {
        wm_set_func_body(wm, id, 4, 0, 0, b[..]);
    } else {
        wm_set_func_body(wm, id, if mode == CALL_PUSH { 3 } else if mode == CALL_LINK { 2 } else { 1 }, 0, 0, b[..]);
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
        if rt.js_entries[hint_fid] != 0 {
            // Only closures of this function have its slot and its entry.
            w_i64_load(b, 20); w_i64_const(b, -1 << 24); w_i64_and(b);
            w_i64_const(b, (rt.js_table_slots[hint_fid] << 32) | (rt.js_entries[hint_fid] << 24)); w_i64_eq(b);
        } else {
            w_i32_load(b, 24); w_i32_const(b, rt.js_table_slots[hint_fid]); w_i32_eq(b);
            w_local_get(b, S1); w_i32_load(b, 20); w_i32_const(b, ~OF_LAZY_FN); w_i32_and(b); w_i32_eqz(b); w_i32_and(b);
            w_local_get(b, S1); w_i32_load(b, 36); w_i32_eqz(b); w_i32_and(b);
            if ordinary { w_local_get(b, S1); w_i32_load(b, 0); w_i32_const(b, OK_FN); w_i32_eq(b); w_i32_and(b); }
        }
        if ordinary {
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

// Enter the trace frame of a function that stands in place of its call.
fn cg_inlined_frame(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&, ir: const IrModule&, fid: i64, scratch: i64) {
    let atom = ir.funcs[fid].name_atom;
    cg_trace_enter(b, wm, rt, m, if atom > 0 { rt_static_str_atom(wm, rt, m, atom) } else { rt_static_str(wm, rt, m, "<anonymous>") }, false, 0, scratch);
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
        w_arg_window(b, rt, argc); w_local_set(b, S0);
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

// A call of a method takes the parameters of a call adapter. It compares the
// callee with the functions that the program stores under this name.
fn cg_named_adapter(wm: WasmModule&, rt: RtPlan&, m: const Model&, pos: i64, argc: i64) -> i64 {
    let atom = rt.call_names[pos];
    if atom < 0 || argc >= rt.call_adapters.len || rt.call_adapters[argc] < 0 { return -1; }
    let builtin = direct_builtin(rt, model_atom_bytes(m, atom), argc);
    if rt.target_first[atom] < 0 && builtin < 0 { return -1; }
    for known in rt.named_adapters { if known.atom == atom && known.argc == argc { return known.id; } }
    let id = wm_reserve_func(wm, wm.func_types[rt.call_adapters[argc] - wm.imports.len]);
    rt.named_adapters.push(NamedAdapter { atom: atom, argc: argc, id: id });
    let ptr = argc + 2;
    let scratch = argc + 3;
    let word = argc + 4;
    var b: u8[>..] = [];
    w_block(b, WT_VOID);
        w_has_tag_local(b, 0, TAG_FN); w_i32_eqz(b); w_br_if(b, 0);
        w_local_get(b, 0); w_i32_wrap_i64(b); w_local_tee(b, ptr); w_i64_load(b, 20); w_i64_const(b, -1 << 24); w_i64_and(b); w_local_set(b, word);
        w_entry_guard(b, rt, ptr, 0);
        var k = rt.target_first[atom];
        while k >= 0 {
            let fid = rt.target_fids[k];
            w_local_get(b, word); w_i64_const(b, (rt.js_table_slots[fid] << 32) | (rt.js_entries[fid] << 24)); w_i64_eq(b);
            w_if(b, WT_VOID);
                w_record_call(b, rt, ptr, scratch, argc, 2);
                w_local_get(b, ptr); w_i32_load(b, 28); w_local_get(b, 1);
                w_entry_args(b, rt.js_fast_arity[fid], argc, 2);
                w_return_call(b, rt.js_fast_funcs[fid]);
            w_end(b);
            k = rt.target_next[k];
        }
        if builtin >= 0 { w_direct(b, wm, rt, builtin, argc, ptr, scratch, word); }
    w_end(b);
    for i in argc + 2 { w_local_get(b, i); }
    w_return_call(b, rt.call_adapters[argc]);
    wm_set_func_body(wm, id, 2, 1, 0, b[..]);
    return id;
}

// Can the call at `call` read its method after its arguments? Nothing that
// computes them runs other code then.
fn cg_method_call(rt: const RtPlan&, ir: const IrModule&, f: const IrFunc&, pos: i64, whole: const bool[:]) -> i64 {
    let call = rt.method_calls[pos];
    if call < 0 || ir.ops[call].a > 3 || ir.ops[call].b > 0 || ir.ops[call].c < 0 || ir.ops[call].c > 1 { return -1; }
    let atom = ir.ops[pos].a;
    if rt.target_first[atom] < 0 || atom < rt.field_shapes.len && rt.field_shapes[atom] != 0 { return -1; }
    let receiver = ir.ops[pos - 1].a;
    for p in call - pos - 1 {
        let op = ir.ops[pos + 1 + p];
        if (op.code == IR_LOCAL_SET || op.code == IR_LOCAL_TEE) && op.a == receiver { return -1; }
        if field_quiet(op) { continue; }
        if op.code != IR_ADD && op.code != IR_SUB && op.code != IR_MUL || p < 3 { return -1; }
        for side in 2 {
            let value = ir.ops[pos - 1 + p + side];
            if value.code != IR_NUM && (value.code != IR_LOCAL_GET || value.a >= whole.len || !whole[value.a]) { return -1; }
        }
    }
    return call;
}

fn cg_tail_call(f: const IrFunc&, tries: i64) -> bool {
    return (f.flags & (FN_GEN | FN_ASYNC | FN_CONSTRUCTOR)) == 0 && tries == 0;
}

fn cg_direct_method(wm: WasmModule&, rt: RtPlan&, m: const Model&, ir: const IrModule&, f: const IrFunc&, at: i64, whole: const bool[:], tries: i64, adapter: i64&) -> bool {
    let pos = f.ops_start + at;
    if rt.fn_byte_length_get >= 0 && model_atom_bytes(m, ir.ops[pos].a) == "byteLength" { return false; }
    let call = cg_method_call(rt, ir, f, pos, whole);
    if call < 0 { return false; }
    adapter = cg_method_adapter(wm, rt, m, pos, call, ir.ops[call].a, ir.ops[call].c == 1 && cg_tail_call(f, tries), ir.ops[pos].a);
    return adapter >= 0;
}

// (receiver, arguments..., cache) -> result: find the method by the layout of
// the receiver and enter it at once if it is the function of the last time.
// A tail call gives up the frame of the caller.
fn cg_method_adapter(wm: WasmModule&, rt: RtPlan&, m: const Model&, pos: i64, call: i64, argc: i64, tail: bool, atom: i64) -> i64 {
    let named = cg_named_adapter(wm, rt, m, call, argc);
    if named < 0 { return -1; }
    for known in rt.method_adapters { if known.atom == atom && known.argc == (if tail { argc + 8 } else { argc }) { return known.id; } }
    var params: u8[>..] = [];
    for i in argc + 1 { params.push(WT_I64); }
    params.push(WT_I32);
    let result: u8[1] = [WT_I64];
    let id = wm_reserve_func(wm, wm_add_type(wm, params[..], result[..]));
    rt.method_adapters.push(NamedAdapter { atom: atom, argc: if tail { argc + 8 } else { argc }, id: id });
    let cache = argc + 1;
    let ptr = argc + 2;
    let scratch = argc + 3;
    let callee = argc + 4;
    let word = argc + 5;
    let single = rt.target_next[rt.target_first[atom]] < 0;
    var b: u8[>..] = [];
    w_block(b, WT_VOID);
        if rt.g_catch_silent >= 0 { w_global_get(b, rt.g_catch_silent); w_br_if(b, 0); }
        w_block(b, WT_VOID);
            w_block(b, WT_VOID);
                w_has_tag_local(b, 0, TAG_OBJ); w_i32_eqz(b); w_br_if(b, 0);
                w_local_get(b, 0); w_i32_wrap_i64(b); w_local_tee(b, ptr); w_i64_load(b, 20);
                w_local_get(b, cache); w_i64_load(b, 0); w_i64_const(b, OF_RECORD); w_i64_or(b); w_i64_ne(b); w_br_if(b, 0);
                w_local_get(b, ptr); w_i32_load(b, 4); w_local_get(b, cache); w_i32_load(b, 16); w_i32_ne(b); w_br_if(b, 0);
                w_local_get(b, cache); w_i32_load(b, 20); w_i32_const(b, rt.shape_state); w_i32_load(b, 4); w_i32_ne(b); w_br_if(b, 0);
                w_local_get(b, cache); w_i32_load(b, 8); w_local_tee(b, scratch); w_i32_load(b, PROP_FLAGS); w_i32_const(b, METHOD_SPECIAL); w_i32_and(b); w_br_if(b, 0);
                w_local_get(b, scratch); w_i64_load(b, 8); w_local_tee(b, callee);
                w_local_get(b, cache); w_i64_load32_u(b, METHOD_FN); w_i64_const(b, TAG_FN); w_i64_or(b); w_i64_eq(b); w_br_if(b, 1);
            w_end(b);
            w_local_get(b, 0); w_local_get(b, cache); w_call(b, method_find(wm, rt)); w_local_tee(b, callee); w_i64_eqz(b); w_br_if(b, 1);
        w_end(b);
        w_local_get(b, callee); w_i32_wrap_i64(b); w_local_set(b, ptr);
        if tail { w_trace_leave(b, rt); }
        w_record_call(b, rt, ptr, scratch, argc, 1);
        if !single { w_local_get(b, ptr); w_i32_load(b, 24); w_local_set(b, scratch); }
        var k = rt.target_first[atom];
        while k >= 0 {
            let fid = rt.target_fids[k];
            let next = rt.target_next[k];
            if next >= 0 { w_local_get(b, scratch); w_i32_const(b, rt.js_table_slots[fid]); w_i32_eq(b); w_if(b, WT_VOID); }
            w_local_get(b, ptr); w_i32_load(b, 28); w_local_get(b, 0);
            w_entry_args(b, rt.js_fast_arity[fid], argc, 1);
            w_return_call(b, rt.js_fast_funcs[fid]);
            if next >= 0 { w_end(b); }
            k = next;
        }
    w_end(b);
    w_local_get(b, 0); w_push_static_str_atom(b, wm, rt, m, atom); w_local_get(b, cache); w_call(b, rt.fn_method_get); w_local_set(b, callee);
    w_block(b, WT_VOID);
        w_has_tag_local(b, callee, TAG_FN); w_i32_eqz(b); w_br_if(b, 0);
        w_local_get(b, callee); w_i32_wrap_i64(b); w_local_tee(b, ptr); w_i64_load(b, 20); w_i64_const(b, -1 << 24); w_i64_and(b); w_local_set(b, word);
        if rt.g_realm >= 0 { w_local_get(b, ptr); w_i32_load(b, 52); w_global_get(b, rt.g_realm); w_i32_ne(b); w_br_if(b, 0); }
        k = rt.target_first[atom];
        while k >= 0 {
            let fid = rt.target_fids[k];
            w_local_get(b, word); w_i64_const(b, (rt.js_table_slots[fid] << 32) | (rt.js_entries[fid] << 24)); w_i64_eq(b);
            w_if(b, WT_VOID); w_local_get(b, 0); w_push_static_str_atom(b, wm, rt, m, atom); w_local_get(b, cache); w_local_get(b, ptr); w_call(b, method_note(wm, rt)); w_end(b);
            k = rt.target_next[k];
        }
        if tail {
            w_local_get(b, ptr); w_i32_load8_u(b, FN_ENTRY); w_i32_const(b, 1); w_i32_sub(b); w_i32_const(b, ENTRY_ARITIES); w_i32_ge_u(b); w_br_if(b, 0);
            w_local_get(b, callee); for i in argc + 1 { w_local_get(b, i); }
            w_trace_leave(b, rt); w_return_call(b, named);
        }
    w_end(b);
    w_local_get(b, callee);
    if tail {
        // See the tail calls of cg_emit_func_body.
        w_local_get(b, 0);
        if argc == 0 { w_i32_const(b, 0); }
        else {
            w_i32_const(b, argc * 8); w_call(b, rt.fn_alloc); w_local_set(b, scratch);
            for i in argc { w_local_get(b, scratch); w_local_get(b, 1 + i); w_i64_store(b, i * 8); }
            w_local_get(b, scratch);
        }
        w_i32_const(b, argc); cg_primitive(b, rt, JS_UNDEF);
        w_return_call(b, rt_tail_call(wm, rt));
    } else {
        for i in argc + 1 { w_local_get(b, i); }
        w_return_call(b, named);
    }
    wm_set_func_body(wm, id, 2, 2, 0, b[..]);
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
    let offset = (key & ~PRIVATE_METHOD_REF) >> 33;
    if offset > 0 { w_i64_const(b, offset); w_i64_add(b); }
    w_i64_const(b, TAG_SYM | PRIVATE_KEY | (if (key & PRIVATE_METHOD_REF) != 0 { PRIVATE_METHOD } else { 0 })); w_i64_or(b);
}

// Carry out the writes of a group. Their values are in the locals from `values`.
fn cg_fields(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: const Model&, ir: const IrModule&, f: const IrFunc&, group: FieldGroup, base: i64,
             receiver: i64, before: i64, values: i64, ptr: i64, entry: i64) {
    let site = rt.ic_base + rt.ic_next * IC_ENTRY_SIZE;
    rt.ic_next += FIELDS_UNITS;
    var writes: IrOp[>..] = [];
    for i in group.last - group.first + 1 {
        let op = ir.ops[f.ops_start + group.first + i];
        if field_kind(m, op) >= 0 { writes.push(op); }
    }
    var names: u8[>..] = [];
    var chain: i64 = 0;
    var private: i64 = 0;
    for k in writes.len {
        let kind = field_kind(m, writes[k]);
        if kind == FIELD_SET { chain |= 1 << k; }
        if kind == FIELD_PRIVATE { private |= 1 << k; }
    }
    for word in [writes.len, chain, private, 0] { push_le(names, word, 4); }
    for op in writes {
        let name: i64 = if op.a < PRIVATE_KEY { TAG_STR | rt_static_str_atom(wm, rt, m, op.a) } else { 0 };
        push_le(names, name, 8);
    }
    let table = rt_align8(rt.data_end);
    wm_add_data(wm, table, names[..]);
    rt.data_end = table + names.len;
    w_block(b, WT_VOID);
        w_block(b, WT_VOID);
            w_fields_entry(b, wm, rt, site, chain != 0, receiver, ptr, entry);
            for k in writes.len {
                if (private >> k & 1) == 0 { continue; }
                w_local_get(b, entry); w_i32_load(b, 12); w_local_get(b, entry); w_i32_load(b, 8); w_i32_add(b); w_i32_const(b, 8 - RECORD_VALUE_OFFSET); w_i32_add(b); w_i64_load(b, 8 * k);
                cg_key(b, wm, rt, m, f, writes[k].a, base); w_i64_ne(b); w_br_if(b, 0);
            }
            w_local_get(b, ptr); w_local_get(b, entry); w_i32_load(b, 12); w_i32_store(b, 24);
            w_local_get(b, ptr); w_local_get(b, entry); w_i32_load(b, 28); w_i32_store(b, 12);
            w_local_get(b, ptr); w_local_get(b, entry); w_i32_load(b, 8); w_i32_add(b); w_local_set(b, ptr);
            for k in writes.len { w_local_get(b, ptr); w_local_get(b, values + k); w_i64_store(b, k * 8); }
            w_br(b, 1);
        w_end(b);
        w_has_tag_local(b, receiver, TAG_OBJ);
        w_if(b, WT_I64); w_local_get(b, receiver); w_i32_wrap_i64(b); w_i64_load(b, 20); w_else(b); w_i64_const(b, 0); w_end(b);
        w_local_set(b, before);
        for k in writes.len {
            let op = writes[k];
            let kind = field_kind(m, op);
            w_local_get(b, receiver); cg_key(b, wm, rt, m, f, op.a, base); w_local_get(b, values + k);
            if kind == FIELD_SET {
                w_i32_const(b, rt.ic_base + rt.ic_next * IC_ENTRY_SIZE + (if op.b != 0 { 1 } else { 0 })); rt.ic_next += 2;
                w_call(b, rt.fn_set_cached);
            } else if kind == FIELD_DEFINE { w_call(b, rt.fn_create_data); }
            else { w_i32_const(b, 0); w_call(b, rt.fn_define_private); }
            w_drop(b);
        }
        w_local_get(b, receiver); w_i32_const(b, site); w_i32_const(b, table); w_local_get(b, before); w_call(b, fields_fill(wm, rt));
    w_end(b);
}

// Access a private field at the slot where this site found it last. The entry
// names the key as well, because a class can be evaluated more than once.
fn cg_private_access(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: const Model&, f: const IrFunc&, key: i64, base: i64,
                     recv: i64, value: i64, scratch: i64, receivers: Receivers&, at: i64, receiver_base: i64, always: bool) {
    let write = value >= 0;
    let ic = rt.ic_base + rt.ic_next * IC_ENTRY_SIZE;
    rt.ic_next += 1;
    w_block(b, WT_I64);
        if !write || (key & PRIVATE_METHOD_REF) == 0 {
            w_block(b, WT_VOID);
                let ptr = w_receiver(b, rt, receivers, at, receiver_base, recv, scratch, always); w_i64_load(b, 20);
                w_i32_const(b, ic); w_i64_load(b, 0); w_i64_const(b, OF_RECORD); w_i64_or(b); w_i64_ne(b); w_br_if(b, 0);
                let index = (key & (PRIVATE_KEY - 1)) >> 1;
                if (key & 1) != 0 { cg_capture_word(b, rt, f, index); } else { w_local_get(b, base + index); w_i32_wrap_i64(b); }
                let offset = (key & ~PRIVATE_METHOD_REF) >> 33;
                if offset > 0 { w_i32_const(b, offset); w_i32_add(b); }
                w_i32_const(b, ic); w_i32_load(b, 12); w_i32_ne(b); w_br_if(b, 0);
                w_local_get(b, ptr); w_i32_const(b, ic); w_i32_load(b, 8); w_i32_add(b);
                if write { w_local_get(b, value); w_i64_store(b, 0); w_local_get(b, value); } else { w_i64_load(b, 0); }
                w_br(b, 1);
            w_end(b);
        }
        w_local_get(b, recv); cg_key(b, wm, rt, m, f, key, base);
        if write { w_local_get(b, value); }
        w_i32_const(b, ic); w_call(b, if write { rt.fn_private_set } else { rt.fn_private_get });
    w_end(b);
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

fn cg_const_table_addr(wm: WasmModule&, rt: RtPlan&, m: Model&, ir: const IrModule&, tid: i64) -> i64 {
    if rt.const_table_ptr.len < ir.const_tables.len {
        rt.const_table_ptr.resize(ir.const_tables.len, 0);
    }
    if rt.const_table_ptr[tid] != 0 { return rt.const_table_ptr[tid]; }
    let tbl = ir.const_tables[tid];
    let cnt = tbl.rows * (if tbl.cols > 0 { tbl.cols } else { 1 });
    var vals: i64[>..] = [];
    for k in cnt {
        let v = ir.const_table_vals[tbl.val_start + k];
        var bits = JS_UNDEF;
        if v.code == IR_NUM { bits = if v.num != v.num { CANON_NAN } else { binary::bits_of_f64(v.num) as! i64 }; }
        else if v.code == IR_STR { bits = TAG_STR | rt_static_str_atom(wm, rt, m, v.a); }
        else if v.code == IR_BOOL { bits = if v.a == 0 { JS_FALSE } else { JS_TRUE }; }
        else if v.code == IR_NULL { bits = JS_NULL; }
        vals.push(bits);
    }
    var bytes: u8[>..] = [];
    for bits in vals {
        for j in 8 { bytes.push(((bits >> (j * 8)) & 255) as! u8); }
    }
    let addr = rt_align8(rt.data_end);
    wm_add_data(wm, addr, bytes[..]);
    rt.data_end = addr + bytes.len;
    rt.const_table_ptr[tid] = addr;
    return addr;
}

// Emit 1D value load or 2D static row address from an unboxed `i32` index in `idx_loc`.
fn cg_emit_const_tbl_i32(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&, ir: const IrModule&,
                         tid: i64, is_2d: bool, idx_loc: i64, guaranteed_in_bounds: bool) {
    let tbl = ir.const_tables[tid];
    let addr = cg_const_table_addr(wm, rt, m, ir, tid);
    if !guaranteed_in_bounds {
        w_local_get(b, idx_loc); w_i32_const(b, tbl.rows); w_i32_lt_u(b);
        w_if(b, WT_I64);
    }
    if is_2d {
        w_local_get(b, idx_loc);
        let stride = tbl.cols * 8;
        if stride == 8 { w_i32_const(b, 3); w_i32_shl(b); }
        else if stride == 16 { w_i32_const(b, 4); w_i32_shl(b); }
        else if stride == 32 { w_i32_const(b, 5); w_i32_shl(b); }
        else { w_i32_const(b, stride); w_i32_mul(b); }
        w_i32_const(b, addr); w_i32_add(b);
        w_i64_extend_i32_u(b); w_i64_const(b, TAG_ROW); w_i64_or(b);
    } else {
        w_local_get(b, idx_loc); w_i32_const(b, 3); w_i32_shl(b);
        w_i64_load(b, addr);
    }
    if !guaranteed_in_bounds {
        w_else(b);
            cg_primitive(b, rt, JS_UNDEF);
        w_end(b);
    }
}

fn w_swar_eq(b: u8[>..]&, word_loc: i64, byte_val: i64, tmp_loc: i64) {
    let pat: i64 = byte_val * 72340172838076673;
    w_local_get(b, word_loc);
    if pat != 0 { w_i64_const(b, pat); w_i64_xor(b); }
    w_local_tee(b, tmp_loc);
    // Carry/borrow-free per-lane HasZero: ~(((t & 0x7F..7F) + 0x7F..7F) | t | 0x7F..7F).
    // Yields 0x80 iff t[k] == 0x00 and 0x00 otherwise with zero inter-lane borrow.
    w_i64_const(b, 9187201950435737471); w_i64_and(b);
    w_i64_const(b, 9187201950435737471); w_i64_add(b);
    w_local_get(b, tmp_loc); w_i64_or(b);
    w_i64_const(b, 9187201950435737471); w_i64_or(b);
    w_i64_const(b, -1); w_i64_xor(b);
}

fn w_load_swar_word(b: u8[>..]&, str_loc: i64, pos_loc: i64, end_loc: i64, word_loc: i64, mask_loc: i64) {
    w_local_get(b, pos_loc); w_i32_const(b, 8); w_i32_add(b); w_local_get(b, end_loc); w_i32_le_u(b);
    w_if(b, WT_VOID);
        w_local_get(b, str_loc); w_local_get(b, pos_loc); w_i32_add(b); w_i64_load(b, 8); w_local_set(b, word_loc);
        w_i64_const(b, -1); w_local_set(b, mask_loc);
    w_else(b);
        w_i32_const(b, 8); w_local_get(b, end_loc); w_local_get(b, pos_loc); w_i32_sub(b); w_i32_sub(b);
        w_i32_const(b, 3); w_i32_shl(b); w_i64_extend_i32_u(b); w_local_set(b, mask_loc);
        w_local_get(b, str_loc); w_local_get(b, end_loc); w_i32_add(b); w_i64_load(b, 0);
        w_local_get(b, mask_loc); w_i64_shr_u(b); w_local_set(b, word_loc);
        w_i64_const(b, -1); w_local_get(b, mask_loc); w_i64_shr_u(b); w_local_set(b, mask_loc);
    w_end(b);
}

// Inline 1..16B Direct-TLAB prefix string allocation from `src_loc` (raw str ptr) of length `len_loc`.
// Pushes TAG_STR i64 onto stack. Propagates STR_FLAG_ASCII | STR_FLAG_JSON_CLEAN.
fn w_emit_str_prefix_alloc(b: u8[>..]&, rt: const RtPlan&, src_loc: i64, len_loc: i64,
                           S_a: i64, S_b: i64, T_a: i64, T_b: i64) {
    if rt.gc_idx > 0 && rt.g_run_ptr >= 0 && rt.g_run_limit >= 0 {
        w_block(b, WT_I64);
            w_local_get(b, len_loc); w_i32_const(b, 1); w_i32_ge_u(b);
            w_local_get(b, len_loc); w_i32_const(b, 16); w_i32_le_u(b); w_i32_and(b);
            w_global_get(b, rt.g_run_limit); w_global_get(b, rt.g_run_ptr); w_local_tee(b, S_a); w_i32_sub(b);
            w_i32_const(b, 32); w_i32_ge_u(b); w_i32_and(b);
            w_if(b, WT_VOID);
                w_local_get(b, len_loc); w_i32_const(b, 8); w_i32_le_u(b);
                w_if(b, WT_VOID);
                    // 1..8B: 24B TLAB block
                    w_local_get(b, src_loc); w_i32_load(b, 0); w_local_tee(b, S_b);
                    w_i32_const(b, 8); w_i32_ge_u(b);
                    w_if(b, WT_I64);
                        w_local_get(b, src_loc); w_i64_load(b, 8);
                    w_else(b);
                        w_local_get(b, src_loc); w_local_get(b, S_b); w_i32_add(b); w_i64_load(b, 0);
                        w_i32_const(b, 8); w_local_get(b, S_b); w_i32_sub(b);
                        w_i32_const(b, 3); w_i32_shl(b); w_i64_extend_i32_u(b); w_i64_shr_u(b);
                    w_end(b);
                    w_local_set(b, T_a);
                    w_local_get(b, S_a); w_i32_const(b, 24); w_i32_add(b); w_global_set(b, rt.g_run_ptr);
                    w_local_get(b, S_a); w_i64_const(b, 24); w_i64_store(b, 0);
                    w_local_get(b, S_a); w_i32_const(b, 1); w_i32_sub(b); w_i32_const(b, 255); w_i32_and(b);
                    w_i32_const(b, 232); w_i32_ge_u(b);
                    w_if(b, WT_VOID); w_gc_idx_const(b, rt, S_a, 24, S_b); w_end(b);
                    w_local_get(b, S_a); w_local_get(b, len_loc); w_i32_store(b, 8);
                    w_local_get(b, S_a); w_local_get(b, src_loc); w_i32_load(b, 4);
                    w_i32_const(b, STR_FLAG_ASCII | STR_FLAG_JSON_CLEAN); w_i32_and(b); w_i32_store(b, 12);
                    w_local_get(b, S_a); w_local_get(b, T_a); w_i64_store(b, 16);
                w_else(b);
                    // 9..16B: 32B TLAB block using 2 exact in-bounds overlapping 8B loads/stores!
                    w_local_get(b, src_loc); w_i64_load(b, 8); w_local_set(b, T_a);
                    w_local_get(b, src_loc); w_local_get(b, len_loc); w_i32_add(b); w_i64_load(b, 0); w_local_set(b, T_b);
                    w_local_get(b, S_a); w_i32_const(b, 32); w_i32_add(b); w_global_set(b, rt.g_run_ptr);
                    w_local_get(b, S_a); w_i64_const(b, 32); w_i64_store(b, 0);
                    w_local_get(b, S_a); w_i32_const(b, 1); w_i32_sub(b); w_i32_const(b, 255); w_i32_and(b);
                    w_i32_const(b, 224); w_i32_ge_u(b);
                    w_if(b, WT_VOID); w_gc_idx_const(b, rt, S_a, 32, S_b); w_end(b);
                    w_local_get(b, S_a); w_local_get(b, len_loc); w_i32_store(b, 8);
                    w_local_get(b, S_a); w_local_get(b, src_loc); w_i32_load(b, 4);
                    w_i32_const(b, STR_FLAG_ASCII | STR_FLAG_JSON_CLEAN); w_i32_and(b); w_i32_store(b, 12);
                    w_local_get(b, S_a); w_local_get(b, T_a); w_i64_store(b, 16);
                    w_local_get(b, S_a); w_local_get(b, len_loc); w_i32_add(b); w_local_get(b, T_b); w_i64_store(b, 8);
                w_end(b);
                w_local_get(b, S_a); w_i32_const(b, 8); w_i32_add(b);
                w_i64_extend_i32_u(b); w_i64_const(b, TAG_STR); w_i64_or(b); w_br(b, 1);
            w_end(b);
            w_local_get(b, src_loc); w_i32_const(b, 8); w_i32_add(b);
            w_local_get(b, len_loc); w_call(b, rt.fn_str_alloc);
        w_end(b);
    } else {
        w_local_get(b, src_loc); w_i32_const(b, 8); w_i32_add(b);
        w_local_get(b, len_loc); w_call(b, rt.fn_str_alloc);
    }
}

// Check if bytes at `[base_loc + base_off .. base_loc + base_off + kb.len)` equal `kb` AND trailing 2 bytes == `":`!
// Pushes i32 (0/1).
fn w_json_key_eq(b: u8[>..]&, kb: const u8[:], base_loc: i64, base_off: i64) {
    let klen = kb.len;
    w_local_get(b, base_loc); w_i32_load16_u(b, base_off + klen); w_i32_const(b, 0x3a22); w_i32_eq(b);
    if klen == 1 {
        w_local_get(b, base_loc); w_i32_load8_u(b, base_off); w_i32_const(b, kb[0]); w_i32_eq(b); w_i32_and(b);
    } else if klen == 2 {
        let w16: i64 = kb[0] | ((kb[1] as! i64) << 8);
        w_local_get(b, base_loc); w_i32_load16_u(b, base_off); w_i32_const(b, w16); w_i32_eq(b); w_i32_and(b);
    } else if klen == 3 {
        let w16: i64 = kb[1] | ((kb[2] as! i64) << 8);
        w_local_get(b, base_loc); w_i32_load8_u(b, base_off); w_i32_const(b, kb[0]); w_i32_eq(b); w_i32_and(b);
        w_local_get(b, base_loc); w_i32_load16_u(b, base_off + 1); w_i32_const(b, w16); w_i32_eq(b); w_i32_and(b);
    } else if klen == 4 {
        var w32: i64 = 0; for bi in 4 { w32 |= (kb[bi] as! i64) << (bi * 8); }
        w_local_get(b, base_loc); w_i32_load(b, base_off); w_i32_const(b, w32); w_i32_eq(b); w_i32_and(b);
    } else if klen <= 7 {
        var w0: i64 = 0; var w1: i64 = 0;
        for bi in 4 { w0 |= (kb[bi] as! i64) << (bi * 8); w1 |= (kb[klen - 4 + bi] as! i64) << (bi * 8); }
        w_local_get(b, base_loc); w_i32_load(b, base_off); w_i32_const(b, w0); w_i32_eq(b); w_i32_and(b);
        w_local_get(b, base_loc); w_i32_load(b, base_off + klen - 4); w_i32_const(b, w1); w_i32_eq(b); w_i32_and(b);
    } else if klen == 8 {
        var w64: i64 = 0; for bi in 8 { w64 |= (kb[bi] as! i64) << (bi * 8); }
        w_local_get(b, base_loc); w_i64_load(b, base_off); w_i64_const(b, w64); w_i64_eq(b); w_i32_and(b);
    } else {
        var w0: i64 = 0; var w1: i64 = 0;
        for bi in 8 { w0 |= (kb[bi] as! i64) << (bi * 8); w1 |= (kb[klen - 8 + bi] as! i64) << (bi * 8); }
        w_local_get(b, base_loc); w_i64_load(b, base_off); w_i64_const(b, w0); w_i64_eq(b); w_i32_and(b);
        w_local_get(b, base_loc); w_i64_load(b, base_off + klen - 8); w_i64_const(b, w1); w_i64_eq(b); w_i32_and(b);
    }
}

// Inline compact JSON scalar value parser (0..8B clean str into tmp_arena, 0..99 int, true/false/null),
// falling back to `fn_json_parse_val_fast`. Returns i32: 1 = parsed into `T1` & updated `S2`, 0 = bail!
fn w_json_parse_scalar_val(b: u8[>..]&, rt: const RtPlan&, S0: i64, S1: i64, S2: i64, S4: i64,
                           T0: i64, T1: i64, T2: i64, use_tmp: bool) {
    w_block(b, WT_I32); // br 0 -> result (1=ok, 0=bail)
        w_local_get(b, S0); w_local_get(b, S2); w_i32_add(b); w_i32_load8_u(b, 8); w_local_tee(b, S4);
        w_i32_const(b, 34); w_i32_eq(b);
        w_if(b, WT_VOID);
            if use_tmp {
                w_local_get(b, S2); w_i32_const(b, 9); w_i32_add(b); w_local_get(b, S1); w_i32_le_u(b);
                w_if(b, WT_VOID);
                    w_local_get(b, S0); w_local_get(b, S2); w_i32_add(b); w_i64_load(b, 9); w_local_set(b, T0);
                    w_swar_eq(b, T0, 34, T2); w_local_tee(b, T1);
                    w_i64_const(b, 0); w_i64_ne(b);
                    w_if(b, WT_VOID);
                        w_local_get(b, T1); w_i64_ctz(b); w_i32_wrap_i64(b); w_i32_const(b, 3); w_i32_shr_u(b); w_local_set(b, S4);
                        w_i64_const(b, 0); w_local_get(b, T1); w_i64_sub(b);
                        w_local_get(b, T1); w_i64_and(b); w_i64_const(b, 1); w_i64_sub(b);
                        w_local_get(b, T0); w_i64_const(b, 2314885530818453536); w_i64_sub(b);
                        w_local_get(b, T0); w_i64_or(b);
                        w_swar_eq(b, T0, 92, T2); w_i64_or(b);
                        w_i64_const(b, -9187201950435737472); w_i64_and(b);
                        w_i64_and(b); w_i64_eqz(b);
                        w_if(b, WT_VOID);
                            w_global_get(b, rt.g_tmp_ptr); w_i32_const(b, 16); w_i32_add(b);
                            w_i32_const(b, rt.tmp_arena + TMP_ARENA_BYTES); w_i32_le_u(b);
                            w_if(b, WT_VOID);
                                w_local_get(b, S2); w_local_get(b, S4); w_i32_add(b); w_i32_const(b, 2); w_i32_add(b); w_local_set(b, S2);
                                w_local_get(b, S4); w_i64_extend_i32_u(b);
                                w_i64_const(b, (STR_FLAG_ASCII | STR_FLAG_JSON_CLEAN) << 32); w_i64_or(b); w_local_set(b, T2);
                                w_global_get(b, rt.g_tmp_ptr); w_local_tee(b, S4);
                                w_i32_const(b, 16); w_i32_add(b); w_global_set(b, rt.g_tmp_ptr);
                                w_local_get(b, S4); w_local_get(b, T2); w_i64_store(b, 0);
                                w_local_get(b, S4); w_local_get(b, T0); w_i64_store(b, 8);
                                w_local_get(b, S4); w_i64_extend_i32_u(b); w_i64_const(b, TAG_STR); w_i64_or(b); w_local_set(b, T1);
                                w_i32_const(b, 1); w_br(b, 5);
                            w_end(b);
                        w_end(b);
                    w_end(b);
                w_end(b);
            }
        w_else(b);
            w_local_get(b, S4); w_i32_const(b, 48); w_i32_sub(b); w_local_tee(b, S4);
            w_i32_const(b, 9); w_i32_le_u(b);
            w_if(b, WT_VOID);
                w_local_get(b, S2); w_i32_const(b, 1); w_i32_add(b); w_local_get(b, S1); w_i32_lt_u(b);
                w_if(b, WT_VOID);
                    w_local_get(b, S0); w_local_get(b, S2); w_i32_add(b); w_i32_load8_u(b, 9); w_i64_extend_i32_u(b); w_local_tee(b, T0);
                    w_i64_const(b, 44); w_i64_eq(b); w_local_get(b, T0); w_i64_const(b, 125); w_i64_eq(b); w_i32_or(b);
                    w_if(b, WT_VOID);
                        w_local_get(b, S2); w_i32_const(b, 1); w_i32_add(b); w_local_set(b, S2);
                        w_local_get(b, S4); w_f64_convert_i32_u(b); w_i64_reinterpret_f64(b); w_local_set(b, T1);
                        w_i32_const(b, 1); w_br(b, 4);
                    w_else(b);
                        w_local_get(b, S4); w_i32_const(b, 0); w_i32_ne(b);
                        w_local_get(b, S2); w_i32_const(b, 2); w_i32_add(b); w_local_get(b, S1); w_i32_lt_u(b); w_i32_and(b);
                        w_local_get(b, T0); w_i64_const(b, 48); w_i64_sub(b); w_local_tee(b, T0); w_i64_const(b, 9); w_i64_le_u(b); w_i32_and(b);
                        w_if(b, WT_VOID);
                            w_local_get(b, S0); w_local_get(b, S2); w_i32_add(b); w_i32_load8_u(b, 10); w_i64_extend_i32_u(b); w_local_tee(b, T2);
                            w_i64_const(b, 44); w_i64_eq(b); w_local_get(b, T2); w_i64_const(b, 125); w_i64_eq(b); w_i32_or(b);
                            w_if(b, WT_VOID);
                                w_local_get(b, S2); w_i32_const(b, 2); w_i32_add(b); w_local_set(b, S2);
                                w_local_get(b, S4); w_i32_const(b, 10); w_i32_mul(b);
                                w_local_get(b, T0); w_i32_wrap_i64(b); w_i32_add(b);
                                w_f64_convert_i32_u(b); w_i64_reinterpret_f64(b); w_local_set(b, T1);
                                w_i32_const(b, 1); w_br(b, 6);
                            w_end(b);
                        w_end(b);
                    w_end(b);
                w_end(b);
            w_else(b);
                w_local_get(b, S4); w_i32_const(b, 102 - 48); w_i32_eq(b);
                w_local_get(b, S2); w_i32_const(b, 5); w_i32_add(b); w_local_get(b, S1); w_i32_le_u(b); w_i32_and(b);
                w_if(b, WT_VOID);
                    w_local_get(b, S0); w_local_get(b, S2); w_i32_add(b); w_local_tee(b, S4);
                    w_i32_load(b, 8); w_i32_const(b, 0x736c6166); w_i32_eq(b);
                    w_local_get(b, S4); w_i32_load8_u(b, 12); w_i32_const(b, 101); w_i32_eq(b); w_i32_and(b);
                    w_if(b, WT_VOID);
                        w_local_get(b, S2); w_i32_const(b, 5); w_i32_add(b); w_local_set(b, S2);
                        cg_primitive(b, rt, JS_FALSE); w_local_set(b, T1); w_i32_const(b, 1); w_br(b, 4);
                    w_end(b);
                w_else(b);
                    w_local_get(b, S4); w_i32_const(b, 116 - 48); w_i32_eq(b);
                    w_local_get(b, S2); w_i32_const(b, 4); w_i32_add(b); w_local_get(b, S1); w_i32_le_u(b); w_i32_and(b);
                    w_if(b, WT_VOID);
                        w_local_get(b, S0); w_local_get(b, S2); w_i32_add(b); w_i32_load(b, 8);
                        w_i32_const(b, 0x65757274); w_i32_eq(b);
                        w_if(b, WT_VOID);
                            w_local_get(b, S2); w_i32_const(b, 4); w_i32_add(b); w_local_set(b, S2);
                            cg_primitive(b, rt, JS_TRUE); w_local_set(b, T1); w_i32_const(b, 1); w_br(b, 5);
                        w_end(b);
                    w_else(b);
                        w_local_get(b, S4); w_i32_const(b, 110 - 48); w_i32_eq(b);
                        w_local_get(b, S2); w_i32_const(b, 4); w_i32_add(b); w_local_get(b, S1); w_i32_le_u(b); w_i32_and(b);
                        w_if(b, WT_VOID);
                            w_local_get(b, S0); w_local_get(b, S2); w_i32_add(b); w_i32_load(b, 8);
                            w_i32_const(b, 0x6c6c756e); w_i32_eq(b);
                            w_if(b, WT_VOID);
                                w_local_get(b, S2); w_i32_const(b, 4); w_i32_add(b); w_local_set(b, S2);
                                cg_primitive(b, rt, JS_NULL); w_local_set(b, T1); w_i32_const(b, 1); w_br(b, 6);
                            w_end(b);
                        w_end(b);
                    w_end(b);
                w_end(b);
            w_end(b);
        w_end(b);
        w_local_get(b, S0); w_i32_const(b, MEM_JSON_CURSOR); w_local_get(b, S2);
        w_call(b, rt.fn_json_parse_val_fast); w_local_tee(b, T1);
        w_i64_const(b, JS_HOLE); w_i64_eq(b);
        w_if(b, WT_VOID); w_i32_const(b, 0); w_br(b, 1); w_end(b);
        w_i32_const(b, MEM_JSON_CURSOR); w_i32_load(b, 0); w_local_set(b, S2);
        w_i32_const(b, 1);
    w_end(b);
}

// Inline compact JSON scalar parser for array elements (0..8B clean str into tmp_arena, 0..99 int,
// true/false/null). Never clobbers `T2` or `T3`. On success sets `T1` and advances `S2`; else `br bail_depth`.
fn w_json_parse_arr_scalar(b: u8[>..]&, rt: const RtPlan&, S0: i64, S1: i64, S2: i64, S4: i64,
                           T0: i64, T1: i64, bail_depth: i64) {
    w_block(b, WT_VOID); // val_ok (+1)
        w_local_get(b, S0); w_local_get(b, S2); w_i32_add(b); w_i32_load8_u(b, 8); w_local_tee(b, S4);
        w_i32_const(b, 34); w_i32_eq(b);
        w_if(b, WT_VOID); // +2
            w_local_get(b, S2); w_i32_const(b, 9); w_i32_add(b); w_local_get(b, S1); w_i32_le_u(b);
            w_if(b, WT_VOID); // +3
                w_local_get(b, S0); w_local_get(b, S2); w_i32_add(b); w_i64_load(b, 9); w_local_set(b, T0);
                w_swar_eq(b, T0, 34, T1); w_local_tee(b, T1);
                w_i64_const(b, 0); w_i64_ne(b);
                w_if(b, WT_VOID); // +4: 0..7B zero-reload path!
                    w_local_get(b, T1); w_i64_ctz(b); w_i32_wrap_i64(b); w_i32_const(b, 3); w_i32_shr_u(b); w_local_set(b, S4);
                    w_i64_const(b, 0); w_local_get(b, T1); w_i64_sub(b);
                    w_local_get(b, T1); w_i64_and(b); w_i64_const(b, 1); w_i64_sub(b);
                    w_local_get(b, T0); w_i64_const(b, 2314885530818453536); w_i64_sub(b);
                    w_local_get(b, T0); w_i64_or(b);
                    w_swar_eq(b, T0, 92, T1); w_i64_or(b);
                    w_i64_const(b, -9187201950435737472); w_i64_and(b);
                    w_i64_and(b); w_i64_eqz(b);
                    w_if(b, WT_VOID); // +5
                        w_global_get(b, rt.g_tmp_ptr); w_i32_const(b, 16); w_i32_add(b);
                        w_i32_const(b, rt.tmp_arena + TMP_ARENA_BYTES); w_i32_le_u(b);
                        w_if(b, WT_VOID); // +6
                            w_local_get(b, S2); w_local_get(b, S4); w_i32_add(b); w_i32_const(b, 2); w_i32_add(b); w_local_set(b, S2);
                            w_local_get(b, S4); w_i64_extend_i32_u(b);
                            w_i64_const(b, (STR_FLAG_ASCII | STR_FLAG_JSON_CLEAN) << 32); w_i64_or(b); w_local_set(b, T1);
                            w_global_get(b, rt.g_tmp_ptr); w_local_tee(b, S4);
                            w_i32_const(b, 16); w_i32_add(b); w_global_set(b, rt.g_tmp_ptr);
                            w_local_get(b, S4); w_local_get(b, T1); w_i64_store(b, 0);
                            w_local_get(b, S4); w_local_get(b, T0); w_i64_store(b, 8);
                            w_local_get(b, S4); w_i64_extend_i32_u(b); w_i64_const(b, TAG_STR); w_i64_or(b); w_local_set(b, T1);
                            w_br(b, 5); // -> val_ok
                        w_end(b);
                    w_end(b);
                w_else(b); // +4: exact 8B string
                    w_local_get(b, S2); w_i32_const(b, 10); w_i32_add(b); w_local_get(b, S1); w_i32_le_u(b);
                    w_if(b, WT_VOID); // +5
                        w_local_get(b, S0); w_local_get(b, S2); w_i32_add(b); w_i32_load8_u(b, 17); w_i32_const(b, 34); w_i32_eq(b);
                        w_local_get(b, T0); w_i64_const(b, 2314885530818453536); w_i64_sub(b);
                        w_local_get(b, T0); w_i64_or(b);
                        w_swar_eq(b, T0, 92, T1); w_i64_or(b);
                        w_i64_const(b, -9187201950435737472); w_i64_and(b); w_i64_eqz(b); w_i32_and(b);
                        w_global_get(b, rt.g_tmp_ptr); w_i32_const(b, 16); w_i32_add(b);
                        w_i32_const(b, rt.tmp_arena + TMP_ARENA_BYTES); w_i32_le_u(b); w_i32_and(b);
                        w_if(b, WT_VOID); // +6
                            w_local_get(b, S2); w_i32_const(b, 10); w_i32_add(b); w_local_set(b, S2);
                            w_global_get(b, rt.g_tmp_ptr); w_local_tee(b, S4);
                            w_i32_const(b, 16); w_i32_add(b); w_global_set(b, rt.g_tmp_ptr);
                            w_local_get(b, S4); w_i64_const(b, 8 | ((STR_FLAG_ASCII | STR_FLAG_JSON_CLEAN) << 32)); w_i64_store(b, 0);
                            w_local_get(b, S4); w_local_get(b, T0); w_i64_store(b, 8);
                            w_local_get(b, S4); w_i64_extend_i32_u(b); w_i64_const(b, TAG_STR); w_i64_or(b); w_local_set(b, T1);
                            w_br(b, 5); // -> val_ok
                        w_end(b);
                    w_end(b);
                w_end(b);
            w_end(b);
        w_else(b); // +2: 0..99 int or bool/null
            w_local_get(b, S4); w_i32_const(b, 48); w_i32_sub(b); w_local_tee(b, S4);
            w_i32_const(b, 9); w_i32_le_u(b);
            w_if(b, WT_VOID); // +3
                w_local_get(b, S2); w_i32_const(b, 1); w_i32_add(b); w_local_get(b, S1); w_i32_lt_u(b);
                w_if(b, WT_VOID); // +4
                    w_local_get(b, S0); w_local_get(b, S2); w_i32_add(b); w_i32_load8_u(b, 9); w_i64_extend_i32_u(b); w_local_tee(b, T0);
                    w_i64_const(b, 44); w_i64_eq(b); w_local_get(b, T0); w_i64_const(b, 125); w_i64_eq(b); w_i32_or(b);
                    w_if(b, WT_VOID); // +5
                        w_local_get(b, S2); w_i32_const(b, 1); w_i32_add(b); w_local_set(b, S2);
                        w_local_get(b, S4); w_f64_convert_i32_u(b); w_i64_reinterpret_f64(b); w_local_set(b, T1);
                        w_br(b, 4); // -> val_ok
                    w_else(b);
                        w_local_get(b, S4); w_i32_const(b, 0); w_i32_ne(b);
                        w_local_get(b, S2); w_i32_const(b, 2); w_i32_add(b); w_local_get(b, S1); w_i32_lt_u(b); w_i32_and(b);
                        w_local_get(b, T0); w_i64_const(b, 48); w_i64_sub(b); w_local_tee(b, T0); w_i64_const(b, 9); w_i64_le_u(b); w_i32_and(b);
                        w_if(b, WT_VOID); // +6
                            w_local_get(b, S0); w_local_get(b, S2); w_i32_add(b); w_i32_load8_u(b, 10); w_i64_extend_i32_u(b); w_local_tee(b, T1);
                            w_i64_const(b, 44); w_i64_eq(b); w_local_get(b, T1); w_i64_const(b, 125); w_i64_eq(b); w_i32_or(b);
                            w_if(b, WT_VOID); // +7
                                w_local_get(b, S2); w_i32_const(b, 2); w_i32_add(b); w_local_set(b, S2);
                                w_local_get(b, S4); w_i32_const(b, 10); w_i32_mul(b);
                                w_local_get(b, T0); w_i32_wrap_i64(b); w_i32_add(b);
                                w_f64_convert_i32_u(b); w_i64_reinterpret_f64(b); w_local_set(b, T1);
                                w_br(b, 6); // -> val_ok
                            w_end(b);
                        w_end(b);
                    w_end(b);
                w_end(b);
            w_else(b);
                w_local_get(b, S4); w_i32_const(b, 102 - 48); w_i32_eq(b);
                w_local_get(b, S2); w_i32_const(b, 5); w_i32_add(b); w_local_get(b, S1); w_i32_le_u(b); w_i32_and(b);
                w_if(b, WT_VOID); // +4
                    w_local_get(b, S0); w_local_get(b, S2); w_i32_add(b); w_local_tee(b, S4);
                    w_i32_load(b, 8); w_i32_const(b, 0x736c6166); w_i32_eq(b);
                    w_local_get(b, S4); w_i32_load8_u(b, 12); w_i32_const(b, 101); w_i32_eq(b); w_i32_and(b);
                    w_if(b, WT_VOID); // +5
                        w_local_get(b, S2); w_i32_const(b, 5); w_i32_add(b); w_local_set(b, S2);
                        cg_primitive(b, rt, JS_FALSE); w_local_set(b, T1); w_br(b, 4);
                    w_end(b);
                w_else(b);
                    w_local_get(b, S4); w_i32_const(b, 116 - 48); w_i32_eq(b);
                    w_local_get(b, S2); w_i32_const(b, 4); w_i32_add(b); w_local_get(b, S1); w_i32_le_u(b); w_i32_and(b);
                    w_if(b, WT_VOID); // +5
                        w_local_get(b, S0); w_local_get(b, S2); w_i32_add(b); w_i32_load(b, 8);
                        w_i32_const(b, 0x65757274); w_i32_eq(b);
                        w_if(b, WT_VOID); // +6
                            w_local_get(b, S2); w_i32_const(b, 4); w_i32_add(b); w_local_set(b, S2);
                            cg_primitive(b, rt, JS_TRUE); w_local_set(b, T1); w_br(b, 5);
                        w_end(b);
                    w_else(b);
                        w_local_get(b, S4); w_i32_const(b, 110 - 48); w_i32_eq(b);
                        w_local_get(b, S2); w_i32_const(b, 4); w_i32_add(b); w_local_get(b, S1); w_i32_le_u(b); w_i32_and(b);
                        w_if(b, WT_VOID); // +6
                            w_local_get(b, S0); w_local_get(b, S2); w_i32_add(b); w_i32_load(b, 8);
                            w_i32_const(b, 0x6c6c756e); w_i32_eq(b);
                            w_if(b, WT_VOID); // +7
                                w_local_get(b, S2); w_i32_const(b, 4); w_i32_add(b); w_local_set(b, S2);
                                cg_primitive(b, rt, JS_NULL); w_local_set(b, T1); w_br(b, 6);
                            w_end(b);
                        w_end(b);
                    w_end(b);
                w_end(b);
            w_end(b);
        w_end(b);
        w_br(b, bail_depth + 1); // non-inline -> L2 bail!
    w_end(b);
}

// Inline flat-struct-array parser (`[{"k0":v0,...},...]`) into packed `tmp_arena` table.
// Entry: `S2` points at `'['`, `bail_depth` is nesting depth to `L2` (`bail & restore tmp_arena`).
// Exit: `arr_ptr_w` stores table pointer with `[0] = count`, `S2` points right after `']'`.
fn w_json_parse_flat_arr(b: u8[>..]&, rt: const RtPlan&, m: const Model&, ir: const IrModule&,
                         fl: IrJsonFlat, arr_ptr_w: i64, S0: i64, S1: i64, S2: i64, S4: i64,
                         T0: i64, T1: i64, T2: i64, T3: i64, bail_depth: i64) {
    let kcnt = fl.arr_kcount;
    let tbl_bytes = 8 + 16 * kcnt * 8;
    w_global_get(b, rt.g_tmp_ptr); w_local_tee(b, S4);
    w_i32_const(b, tbl_bytes); w_i32_add(b);
    w_i32_const(b, rt.tmp_arena + TMP_ARENA_BYTES); w_i32_gt_u(b); w_br_if(b, bail_depth);
    w_local_get(b, S4); w_i64_extend_i32_u(b); w_local_set(b, arr_ptr_w);
    w_local_get(b, S4); w_i32_const(b, tbl_bytes); w_i32_add(b); w_global_set(b, rt.g_tmp_ptr);
    w_local_get(b, S2); w_i32_const(b, 1); w_i32_add(b); w_local_set(b, S2);
    w_i64_const(b, 0); w_local_set(b, T2); // (elem_seen << 32) | count
    w_block(b, WT_VOID); // arr_done (+1)
        w_local_get(b, S2); w_local_get(b, S1); w_i32_ge_u(b); w_br_if(b, bail_depth + 1);
        w_local_get(b, S0); w_local_get(b, S2); w_i32_add(b); w_i32_load8_u(b, 8);
        w_i32_const(b, 93); w_i32_eq(b); // empty `[]`
        w_if(b, WT_VOID); // +2
            w_local_get(b, S2); w_i32_const(b, 1); w_i32_add(b); w_local_set(b, S2);
            w_br(b, 1); // -> arr_done
        w_end(b);
        w_loop(b, WT_VOID); // elem_loop (+2)
            w_local_get(b, S2); w_i32_const(b, 2); w_i32_add(b); w_local_get(b, S1); w_i32_ge_u(b); w_br_if(b, bail_depth + 2);
            w_local_get(b, S0); w_local_get(b, S2); w_i32_add(b); w_i32_load16_u(b, 8);
            w_i32_const(b, 0x227b); w_i32_ne(b); w_br_if(b, bail_depth + 2); // expect `{"`
            w_local_get(b, T2); w_i32_wrap_i64(b); w_i32_const(b, 16); w_i32_ge_u(b); w_br_if(b, bail_depth + 2); // cap 16
            // Pre-fill element's `kcnt` slots with JS_UNDEF.
            w_local_get(b, arr_ptr_w); w_i32_wrap_i64(b);
            w_local_get(b, T2); w_i32_wrap_i64(b); w_i32_const(b, kcnt * 8); w_i32_mul(b);
            w_i32_add(b); w_local_set(b, S4);
            for ek in kcnt {
                w_local_get(b, S4); cg_primitive(b, rt, JS_UNDEF); w_i64_store(b, 8 + ek * 8);
            }
            w_local_get(b, S2); w_i32_const(b, 1); w_i32_add(b); w_local_set(b, S2);
            w_block(b, WT_VOID); // elem_end (+3)
                // Straight-line schema-ordered fast path (`{"k0":v0,"k1":v1,...}`).
                {
                    let kb0 = model_atom_bytes(m, ir.json_flat_keys[fl.arr_kstart]);
                    let klen0 = kb0.len;
                    w_local_get(b, S2); w_i32_const(b, klen0 + 3); w_i32_add(b);
                    w_local_get(b, S1); w_i32_lt_u(b);
                    w_if(b, WT_I32);
                        w_local_get(b, S0); w_local_get(b, S2); w_i32_add(b); w_local_set(b, S4);
                        w_json_key_eq(b, kb0, S4, 9);
                    w_else(b); w_i32_const(b, 0); w_end(b);
                    w_if(b, WT_VOID); // ordered (+4)
                        w_local_get(b, arr_ptr_w); w_i32_wrap_i64(b);
                        w_local_get(b, T2); w_i32_wrap_i64(b); w_i32_const(b, kcnt * 8); w_i32_mul(b);
                        w_i32_add(b); w_i64_extend_i32_u(b); w_local_set(b, T3);
                        w_local_get(b, S2); w_i32_const(b, klen0 + 3); w_i32_add(b); w_local_set(b, S2);
                        for ek in kcnt {
                            if ek > 0 {
                                let kbe = model_atom_bytes(m, ir.json_flat_keys[fl.arr_kstart + ek]);
                                let klene = kbe.len;
                                w_local_get(b, S2); w_i32_const(b, klene + 4); w_i32_add(b);
                                w_local_get(b, S1); w_i32_ge_u(b); w_br_if(b, bail_depth + 4);
                                w_local_get(b, S0); w_local_get(b, S2); w_i32_add(b); w_local_tee(b, S4);
                                w_i32_load16_u(b, 8); w_i32_const(b, 0x222c); w_i32_ne(b); w_br_if(b, bail_depth + 4);
                                w_json_key_eq(b, kbe, S4, 10); w_i32_eqz(b); w_br_if(b, bail_depth + 4);
                                w_local_get(b, S2); w_i32_const(b, klene + 4); w_i32_add(b); w_local_set(b, S2);
                            }
                            w_json_parse_arr_scalar(b, rt, S0, S1, S2, S4, T0, T1, bail_depth + 4);
                            w_local_get(b, T3); w_i32_wrap_i64(b); w_local_get(b, T1); w_i64_store(b, 8 + ek * 8);
                        }
                        w_local_get(b, S2); w_local_get(b, S1); w_i32_ge_u(b); w_br_if(b, bail_depth + 4);
                        w_local_get(b, S0); w_local_get(b, S2); w_i32_add(b); w_i32_load8_u(b, 8);
                        w_i32_const(b, 125); w_i32_ne(b); w_br_if(b, bail_depth + 4);
                        w_local_get(b, S2); w_i32_const(b, 1); w_i32_add(b); w_local_set(b, S2);
                        w_br(b, 1); // -> elem_end!
                    w_end(b);
                }
                w_loop(b, WT_VOID); // general any-order kv_loop (+4)
                    w_block(b, WT_VOID); // key_matched (+5)
                        w_local_get(b, S0); w_local_get(b, S2); w_i32_add(b); w_local_tee(b, S4);
                        w_i32_load8_u(b, 9); w_i64_extend_i32_u(b); w_local_set(b, T3);
                        for ek in kcnt {
                            let kb = model_atom_bytes(m, ir.json_flat_keys[fl.arr_kstart + ek]);
                            let klen = kb.len;
                            w_local_get(b, T3); w_i64_const(b, kb[0]); w_i64_eq(b);
                            w_local_get(b, S2); w_i32_const(b, klen + 3); w_i32_add(b);
                            w_local_get(b, S1); w_i32_lt_u(b); w_i32_and(b);
                            w_if(b, WT_VOID); // +6
                                w_json_key_eq(b, kb, S4, 9);
                                w_if(b, WT_VOID); // +7
                                    w_local_get(b, T2); w_i64_const(b, 1 << (32 + ek)); w_i64_and(b);
                                    w_i64_const(b, 0); w_i64_ne(b); w_br_if(b, bail_depth + 7);
                                    w_local_get(b, T2); w_i64_const(b, 1 << (32 + ek)); w_i64_or(b); w_local_set(b, T2);
                                    w_local_get(b, S2); w_i32_const(b, klen + 3); w_i32_add(b); w_local_set(b, S2);
                                    w_i64_const(b, ek); w_local_set(b, T3);
                                    w_br(b, 2); // -> key_matched
                                w_end(b);
                            w_end(b);
                        }
                        w_br(b, bail_depth + 5); // unknown key -> L2 bail
                    w_end(b);
                    w_json_parse_arr_scalar(b, rt, S0, S1, S2, S4, T0, T1, bail_depth + 4);
                    w_local_get(b, arr_ptr_w); w_i32_wrap_i64(b);
                    w_local_get(b, T2); w_i32_wrap_i64(b); w_i32_const(b, kcnt); w_i32_mul(b);
                    w_local_get(b, T3); w_i32_wrap_i64(b); w_i32_add(b);
                    w_i32_const(b, 3); w_i32_shl(b); w_i32_add(b);
                    w_local_get(b, T1); w_i64_store(b, 8);
                    w_local_get(b, S2); w_local_get(b, S1); w_i32_ge_u(b); w_br_if(b, bail_depth + 4);
                    w_local_get(b, S0); w_local_get(b, S2); w_i32_add(b); w_i32_load8_u(b, 8); w_local_tee(b, S4);
                    w_i32_const(b, 44); w_i32_eq(b); // ','
                    w_if(b, WT_VOID); // +5
                        w_local_get(b, S2); w_i32_const(b, 1); w_i32_add(b); w_local_tee(b, S2);
                        w_local_get(b, S1); w_i32_ge_u(b); w_br_if(b, bail_depth + 5);
                        w_local_get(b, S0); w_local_get(b, S2); w_i32_add(b); w_i32_load8_u(b, 8);
                        w_i32_const(b, 34); w_i32_ne(b); w_br_if(b, bail_depth + 5);
                        w_br(b, 1); // -> kv_loop
                    w_end(b);
                    w_local_get(b, S4); w_i32_const(b, 125); w_i32_eq(b); // '}'
                    w_if(b, WT_VOID); // +5
                        w_local_get(b, S2); w_i32_const(b, 1); w_i32_add(b); w_local_set(b, S2);
                        w_br(b, 2); // -> elem_end
                    w_end(b);
                    w_br(b, bail_depth + 4);
                w_end(b);
            w_end(b);
            w_local_get(b, T2); w_i32_wrap_i64(b); w_i32_const(b, 1); w_i32_add(b);
            w_i64_extend_i32_u(b); w_local_set(b, T2);
            w_local_get(b, S2); w_local_get(b, S1); w_i32_ge_u(b); w_br_if(b, bail_depth + 2);
            w_local_get(b, S0); w_local_get(b, S2); w_i32_add(b); w_i32_load8_u(b, 8); w_local_tee(b, S4);
            w_i32_const(b, 44); w_i32_eq(b); // ','
            w_if(b, WT_VOID); // +3
                w_local_get(b, S2); w_i32_const(b, 1); w_i32_add(b); w_local_set(b, S2);
                w_br(b, 1); // -> elem_loop
            w_end(b);
            w_local_get(b, S4); w_i32_const(b, 93); w_i32_eq(b); // ']'
            w_if(b, WT_VOID); // +3
                w_local_get(b, S2); w_i32_const(b, 1); w_i32_add(b); w_local_set(b, S2);
                w_br(b, 2); // -> arr_done
            w_end(b);
            w_br(b, bail_depth + 2);
        w_end(b);
    w_end(b);
    w_local_get(b, arr_ptr_w); w_i32_wrap_i64(b);
    w_local_get(b, T2); w_i32_wrap_i64(b); w_i32_store(b, 0);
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
        // The word before each shared shape holds an optional size hint,
        // and the one before that its first child (see rt_shape.goose).
        let addr = rt_align8(rt.data_end + 8);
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

// Collect the names that one function gives to objects.
fn cg_field_names(ir: const IrModule&, f: IrFunc, names: i64[>..]&) {
    for i in f.ops_len {
        let op = ir.ops[f.ops_start + i];
        if op.code == IR_DEF_PROP && op.a >= PRIVATE_KEY && names.len < SHAPE_MAX_FIELDS { names.push(-1 - names.len); }
        if (op.code != IR_PROP_SET && (op.code != IR_DEF_PROP || op.b != 2)) || op.a >= PRIVATE_KEY { continue; }
        var known = names.len >= SHAPE_MAX_FIELDS;
        for name in names { if name == op.a { known = true; break; } }
        if !known { names.push(op.a); }
    }
}

// Start every constructor with room for the names it assigns.
fn cg_shape_roots(wm: WasmModule&, rt: RtPlan&, ir: const IrModule&) {
    let first = rt.js_table_slots[0];
    for fid in ir.funcs.len { if rt.js_table_slots[fid] != first + fid { return; } }
    rt.shape_root_slot = first;
    rt.shape_root_count = ir.funcs.len;
    var links: i64[>..] = [];
    links.resize(ir.funcs.len, -1);
    for i in ir.class_links.len { links[ir.class_links[i].ctor] = i; }
    for fid in ir.funcs.len {
        let f = ir.funcs[fid];
        if fid == 0 || (f.flags & (FN_ARROW | FN_GEN | FN_ASYNC)) != 0 ||
           (f.flags & (FN_METHOD | FN_CONSTRUCTOR)) == FN_METHOD { continue; }
        var uses_this = false;
        var names: i64[>..] = [];
        for i in f.ops_len { if ir.ops[f.ops_start + i].code == IR_THIS { uses_this = true; } }
        cg_field_names(ir, f, names);
        // An instance also gets the fields of every class it extends.
        var link = links[fid];
        for depth in 8 {
            if link < 0 { break; }
            uses_this = true;
            if ir.class_links[link].initializer >= 0 { cg_field_names(ir, ir.funcs[ir.class_links[link].initializer], names); }
            let parent = ir.class_links[link].parent;
            if parent < 0 { break; }
            cg_field_names(ir, ir.funcs[parent], names);
            link = links[parent];
        }
        if !uses_this || names.len == 0 { continue; }
        var hint: u8[1] = [names.len as! u8];
        wm_add_data(wm, rt.shape_roots + fid * SHAPE_ROOT_BYTES - 4, hint[..]);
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
        let first = (hint - PROP_RECORD) >> 16;
        for i in ((hint - PROP_RECORD) & 65535) {
            if ir.record_keys[first+i] != atom { continue; }
            shape = rt.record_shapes[first];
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

fn cg_trace_enter(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&, name: i64, legacy: bool, marker: i64, depth: i64) {
    // Stop ordinary recursion while there is space to construct and
    // catch a JS RangeError. Tail transfers release their frame first.
    w_global_get(b, rt.g_trace_depth); w_local_tee(b, depth); w_i32_const(b, TRACE_DEPTH); w_i32_ge_u(b);
    w_if(b, WT_VOID);
        w_i32_const(b, 3); w_push_static_str(b, wm, rt, m, "Maximum call stack size exceeded"); w_call(b, rt.fn_throw_err);
    w_end(b);
    // A JS frame is active only while this compiled entry is running.
    // Handlers restore the depth, see wb_restore_depth for the runtime's.
    w_local_get(b, depth); w_i32_const(b, 2); w_i32_shl(b);
    if name < 0 { w_local_get(b, 0); }
    else { w_i32_const(b, name); }
    w_i32_store(b, rt.trace_base);
    if !legacy && rt.fn_active_function >= 0 {
        w_local_get(b, depth); w_i32_const(b, TRACE_FRAMES); w_i32_lt_u(b);
        w_if(b, WT_VOID);
            // Hide strict callers and resumable or synthetic frames.
            w_local_get(b, depth); w_i32_const(b, ACTIVE_FRAME_SIZE); w_i32_mul(b);
            // Eval is not a function call. Mark its synthetic frame so
            // caller reflection skips it without bypassing strict code.
            w_i32_const(b, marker);
            w_i32_store(b, rt.frames_base);
        w_end(b);
    }
    w_local_get(b, depth); w_i32_const(b, 1); w_i32_add(b); w_global_set(b, rt.g_trace_depth);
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

// The locals that arithmetic on one expression may use.
struct NumLocals {
    js: i64 = 0,
    temps: i64 = 0,
    F0: i64 = 0,
    T0: i64 = 0,
    T1: i64 = 0,
    T3: i64 = 0,
    S0: i64 = 0,
}

fn cg_num_leaf(b: u8[>..]&, rt: const RtPlan&, ir: const IrModule&, f: const IrFunc&, n: NumNode, z: NumLocals) {
    if n.temp >= 0 { w_local_get(b, z.temps + n.temp); }
    else if n.code == IR_NUM { w_i64_const(b, binary::bits_of_f64(n.num) as! i64); }
    else if n.ilocal >= 0 { w_local_get(b, n.ilocal); w_f64_convert_i32_s(b); w_i64_reinterpret_f64(b); }
    else if n.count >= 0 { w_count_value(b, n.count); }
    else if n.code == IR_LOCAL_GET { w_local_get(b, z.js + n.a); }
    else if n.code == IR_CELL_GET { w_local_get(b, z.js + n.a); w_i32_wrap_i64(b); w_i64_load(b, 0); }
    else if ir.capture_modes[f.upval_start+n.a] == CAP_VALUE { w_local_get(b, 0); w_i64_load(b, rt.capture_offsets[f.upval_start+n.a]); }
    else { cg_capture_word(b, rt, f, n.a); w_i64_load(b, 0); }
}

// The size of a divisor that is a small whole number in the program, or 0.
fn literal_divisor(op: IrOp) -> i64 {
    return if op.code == IR_NUM && op.num >= 1.0 && op.num <= 1073741824.0 && (op.num as! i64) == op.num { op.num as! i64 } else { 0 };
}

fn cg_num_trunc(b: u8[>..]&) { w_i64_trunc_f64_s(b); w_i32_wrap_i64(b); }

// Push the low 32 bits of a whole part.
recursive fn cg_num_i32(b: u8[>..]&, rt: const RtPlan&, ir: const IrModule&, f: const IrFunc&, t: const NumTree&, k: i64, z: NumLocals) {
    let n = t.nodes[k];
    let c = n.code;
    if n.ilocal >= 0 { w_local_get(b, n.ilocal); return; }
    if n.count >= 0 { w_local_get(b, n.count); w_i32_wrap_i64(b); return; }
    if c == IR_POS { cg_num_i32(b, rt, ir, f, t, n.left, z); return; }
    if c == IR_NUM && n.whole {
        let low = (n.num as! i64) & 4294967295;
        w_i32_const(b, if low >= 2147483648 { low - 4294967296 } else { low });
        return;
    }
    if num_is_bit(n) {
        cg_num_i32(b, rt, ir, f, t, n.left, z);
        if c == IR_BITNOT { w_i32_const(b, -1); w_i32_xor(b); return; }
        let r = t.nodes[n.right];
        let same = r.code == IR_NUM && r.whole && ((r.num as! i64) & 31) == 0;
        if same && (c == IR_SHL || c == IR_SAR || c == IR_SHR || r.num == 0.0 && (c == IR_BOR || c == IR_BXOR)) { return; }
        cg_num_i32(b, rt, ir, f, t, n.right, z);
        if c == IR_SHL { w_i32_shl(b); }
        else if c == IR_SAR { w_i32_shr_s(b); }
        else if c == IR_SHR { w_i32_shr_u(b); }
        else if c == IR_BAND { w_i32_and(b); }
        else if c == IR_BOR { w_i32_or(b); }
        else if c == IR_BXOR { w_i32_xor(b); }
        else { w_i32_mul(b); }
        return;
    }
    if n.whole && (c == IR_ADD || c == IR_SUB || c == IR_MUL) {
        cg_num_i32(b, rt, ir, f, t, n.left, z); cg_num_i32(b, rt, ir, f, t, n.right, z);
        if c == IR_ADD { w_i32_add(b); } else if c == IR_SUB { w_i32_sub(b); } else { w_i32_mul(b); }
        return;
    }
    if n.whole && c == IR_NEG { w_i32_const(b, 0); cg_num_i32(b, rt, ir, f, t, n.left, z); w_i32_sub(b); return; }
    cg_num_f64(b, rt, ir, f, t, k, z);
    if n.max <= 4611686018427387904.0 { cg_num_trunc(b); return; }
    w_local_tee(b, z.F0); w_f64_abs(b); w_f64_const(b, 9223372036854775808.0); w_f64_lt(b);
    w_if(b, WT_I32);
        w_local_get(b, z.F0); cg_num_trunc(b);
    w_else(b);
        w_local_get(b, z.F0); w_f64_to_i32_es(b, rt);
    w_end(b);
}

recursive fn cg_num_f64(b: u8[>..]&, rt: const RtPlan&, ir: const IrModule&, f: const IrFunc&, t: const NumTree&, k: i64, z: NumLocals) {
    let n = t.nodes[k];
    let c = n.code;
    if c == IR_NUM { w_f64_const(b, n.num); return; }
    if c == -1 { w_local_get(b, z.temps + n.temp); w_f64_reinterpret_i64(b); return; }
    if n.kind == NUM_I32 { cg_num_i32(b, rt, ir, f, t, k, z); w_f64_convert_i32_s(b); return; }
    if n.kind == NUM_U32 { cg_num_i32(b, rt, ir, f, t, k, z); w_f64_convert_i32_u(b); return; }
    if n.count >= 0 { w_local_get(b, n.count); w_f64_convert_i64_s(b); return; }
    if num_is_leaf(c) { cg_num_leaf(b, rt, ir, f, n, z); w_f64_reinterpret_i64(b); return; }
    cg_num_f64(b, rt, ir, f, t, n.left, z);
    if c == IR_NEG { w_f64_neg(b); return; }
    if c == IR_POS { return; }
    if n.right >= 0 { cg_num_f64(b, rt, ir, f, t, n.right, z); }
    if c == IR_ADD { w_f64_add(b); }
    else if c == IR_SUB { w_f64_sub(b); }
    else if c == IR_MUL { w_f64_mul(b); }
    else if c == IR_DIV { w_f64_div(b); }
    else if n.a == INTR_MATH_MIN { w_f64_min(b); }
    else if n.a == INTR_MATH_MAX { w_f64_max(b); }
    else if n.a == INTR_MATH_SQRT { w_f64_sqrt(b); }
    else if n.a == INTR_MATH_ABS { w_f64_abs(b); }
    else if n.a == INTR_MATH_FLOOR { w_f64_floor(b); }
    else if n.a == INTR_MATH_CEIL { w_f64_ceil(b); }
    else if n.a == INTR_MATH_TRUNC { w_f64_trunc(b); }
    else {
        // Half steps round up, and the result keeps the sign.
        w_local_tee(b, z.F0); w_f64_nearest(b);
        w_local_get(b, z.F0); w_local_get(b, z.F0); w_f64_nearest(b); w_f64_sub(b); w_f64_const(b, 0.5); w_f64_eq(b);
        w_f64_convert_i32_u(b); w_f64_add(b); w_local_get(b, z.F0); w_f64_copysign(b);
    }
}

// The same expression with the operators for values of any type, in order.
recursive fn cg_num_general(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, ir: const IrModule&, f: const IrFunc&, t: const NumTree&, k: i64, z: NumLocals) {
    let n = t.nodes[k];
    let c = n.code;
    if num_is_leaf(c) {
        // A temporary may hold an operand that another operand's conversion changes.
        cg_num_leaf(b, rt, ir, f, if c == -1 { n } else { NumNode { code: c, a: n.a, num: n.num, ilocal: n.ilocal, count: n.count } }, z);
        if n.tdz { w_call(b, rt.fn_check_tdz); }
        return;
    }
    cg_num_general(b, wm, rt, ir, f, t, n.left, z);
    if n.right >= 0 { cg_num_general(b, wm, rt, ir, f, t, n.right, z); }
    if c >= IR_ADD && c <= IR_DIV {
        let helpers: i64[4] = [rt.fn_add, rt.fn_sub, rt.fn_mul, rt.fn_div];
        w_call(b, helpers[c - IR_ADD]);
    } else if c >= IR_SHL && c <= IR_BXOR {
        let helpers: i64[6] = [rt.fn_shl, rt.fn_sar, rt.fn_shr, rt.fn_band, rt.fn_bor, rt.fn_bxor];
        w_call(b, helpers[c - IR_SHL]);
    } else if c == IR_NEG || c == IR_BITNOT { w_call(b, cg_num_unary(wm, rt, c)); }
    else if c == IR_POS { w_call(b, rt.fn_to_num); w_call(b, rt.fn_box_f64); }
    else {
        let two = n.right >= 0;
        if two { w_local_set(b, z.T1); }
        w_local_set(b, z.T0);
        let id = if n.a == INTR_MATH_IMUL { BI_MATH_IMUL } else if n.a == INTR_MATH_MIN { BI_MATH_MIN }
                 else if n.a == INTR_MATH_MAX { BI_MATH_MAX } else if n.a == INTR_MATH_FLOOR { BI_MATH_FLOOR }
                 else if n.a == INTR_MATH_SQRT { BI_MATH_SQRT } else if n.a == INTR_MATH_ABS { BI_MATH_ABS }
                 else if n.a == INTR_MATH_CEIL { BI_MATH_CEIL } else if n.a == INTR_MATH_TRUNC { BI_MATH_TRUNC }
                 else { BI_MATH_ROUND };
        cg_builtin_fallback(b, rt, id, -1, z.T0, if two { z.T1 } else { -1 }, if two { 2 } else { 1 }, z.S0, z.T3);
    }
}

// Shared negation (`-x`) and complement (`~x`) of any value.
fn cg_num_unary(wm: WasmModule&, rt: RtPlan&, c: i64) -> i64 {
    let made = if c == IR_NEG { rt.fn_negate } else { rt.fn_complement };
    if made >= 0 { return made; }
    let id = wm_reserve_func(wm, rt.ty_i64_i64);
    if c == IR_NEG { rt.fn_negate = id; } else { rt.fn_complement = id; }
    var b: u8[>..] = [];
    w_local_get(b, 0); w_i32_const(b, 1); w_call(b, rt.fn_to_prim); w_local_set(b, 0);
    w_has_tag_local(b, 0, TAG_BIG);
    w_if(b, WT_I64);
        w_big_ptr(b, 0);
        if c == IR_NEG { w_call(b, rt.fn_big_neg); }
        else { w_i64_const(b, -1); w_call(b, rt.fn_bigint_from_i64); w_i32_wrap_i64(b); w_call(b, rt.fn_big_xor); }
        w_big_tag(b);
    w_else(b);
        w_local_get(b, 0); w_call(b, rt.fn_to_num);
        if c == IR_NEG { w_f64_neg(b); }
        else { w_f64_to_i32_es(b, rt); w_i32_const(b, -1); w_i32_xor(b); w_f64_convert_i32_s(b); }
        w_call(b, rt.fn_box_f64);
    w_end(b);
    wm_set_func_body(wm, id, 0, 0, 0, b[..]);
    return id;
}

// Emit a planned expression. The result is a JavaScript value, or an i32 for a
// local that keeps a whole number. That one has no sign if the kind is NUM_U32.
fn cg_num_tree(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, ir: const IrModule&, f: const IrFunc&, t: const NumTree&, z: NumLocals, as_i32: bool) {
    let root = t.nodes[t.root_node];
    let result = if as_i32 { WT_I32 } else { WT_I64 };
    for k in t.inputs { w_local_set(b, z.temps + k); }
    let may_fail = root.kind == NUM_F64 && !(root.whole && root.max <= NUM_EXACT);
    if t.guarded {
        var any = false;
        for k in t.root_node + 1 {
            let n = t.nodes[k];
            if !n.bits || !num_is_leaf(n.code) || n.known { continue; }
            if n.code == IR_LOCAL_GET {
                var again = false;
                for q in k { if t.nodes[q].code == IR_LOCAL_GET && t.nodes[q].a == n.a && t.nodes[q].bits { again = true; } }
                if again { continue; }
            }
            if n.code == IR_CELL_GET || n.code == IR_UPVAL_GET {
                cg_num_leaf(b, rt, ir, f, NumNode { code: n.code, a: n.a }, z); w_local_tee(b, z.temps + n.temp);
            } else { cg_num_leaf(b, rt, ir, f, n, z); }
            w_f64_reinterpret_i64(b); w_f64_abs(b);
            if any { w_f64_add(b); }
            any = true;
        }
        w_f64_const(b, NUM_EXACT); w_f64_lt(b);
        w_if(b, if may_fail { WT_F64 } else { result });
    }
    if may_fail {
        cg_num_f64(b, rt, ir, f, t, t.root_node, z);
        if t.guarded { w_else(b); w_i64_const(b, CANON_NAN); w_f64_reinterpret_i64(b); w_end(b); }
        w_local_tee(b, z.F0); w_local_get(b, z.F0); w_f64_eq(b);
        w_if(b, result);
            w_local_get(b, z.F0);
            if as_i32 { w_i32_trunc_sat_f64_s(b); } else { w_i64_reinterpret_f64(b); }
    } else if as_i32 && root.kind != NUM_F64 { cg_num_i32(b, rt, ir, f, t, t.root_node, z); }
    else {
        cg_num_f64(b, rt, ir, f, t, t.root_node, z);
        if as_i32 { w_i32_trunc_sat_f64_s(b); } else { w_i64_reinterpret_f64(b); }
    }
    if t.guarded || may_fail {
        w_else(b);
            cg_num_general(b, wm, rt, ir, f, t, t.root_node, z);
            if as_i32 { w_f64_reinterpret_i64(b); if root.kind == NUM_U32 { w_i32_trunc_sat_f64_u(b); } else { w_i32_trunc_sat_f64_s(b); } }
        w_end(b);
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
        if j < owners.len && owners[j] >= 0 {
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
    w_f64_const(b, p.trips); w_i64_reinterpret_f64(b); w_local_set(b, js+counter);
    if owners.len > 0 {
        for slot in [sum, counter] {
            if slot < owners.len && owners[slot] >= 0 { w_i32_const(b, 0); w_local_set(b, owner_base+owners[slot]); }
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

fn cg_literal_size(fields: i64, spare: bool) -> i64 {
    return RECORD_VALUE_OFFSET + (if fields > 0 { 8*(fields + (if spare { 1 } else { 0 })) } else { 0 });
}

fn cg_init_record(b: u8[>..]&, rt: const RtPlan&, op: IrOp, ptr: i64, spare: bool) {
    // Write all 48 header bytes in 6 i64 stores so unzeroed TLAB runs stay clean.
    w_local_get(b, ptr); w_global_get(b, rt.g_obj_proto); w_i64_extend_i32_u(b); w_i64_const(b, 32); w_i64_shl(b); w_i64_store(b, 0);
    if op.c > 0 {
        let cap = op.c + (if spare { 1 } else { 0 });
        w_local_get(b, ptr); w_i64_const(b, op.c << 32); w_i64_store(b, 8);
        w_local_get(b, ptr); w_i64_const(b, (OF_RECORD << 32) | cap); w_i64_store(b, 16);
        w_local_get(b, ptr); w_i64_const(b, rt.record_shapes[op.b]); w_i64_store(b, 24);
    } else {
        w_local_get(b, ptr); w_i64_const(b, 0); w_i64_store(b, 8);
        w_local_get(b, ptr); w_i64_const(b, 0); w_i64_store(b, 16);
        w_local_get(b, ptr); w_i64_const(b, 0); w_i64_store(b, 24);
    }
    w_local_get(b, ptr); w_i64_const(b, 0); w_i64_store(b, 32);
    w_local_get(b, ptr); w_i64_const(b, 0); w_i64_store(b, 40);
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
                 S0: i64, S1: i64, S2: i64, S3: i64, spare: bool) {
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
        w_alloc_pair(b, rt, cg_literal_size(op.c, spare), cg_literal_size(child.c, spare), S0, S2, S3, if spare { 4 } else { 3 });
        cg_init_record(b, rt, op, S0, spare);
        w_local_get(b, S0); w_i32_const(b, cg_literal_size(op.c, spare)+8); w_i32_add(b); w_local_set(b, S2);
        cg_init_record(b, rt, child, S2, spare);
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
fn cg_iter_step(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&, op: IrOp, js_loc_base: i64, S0: i64, T0: i64) {
    let T1 = T0+1;
    let T2 = T0+2;
    let S1 = S0+1;
    let S2 = S0+2;
    let S3 = S0+3;
    if op.c < 0 {
        let str_loc = js_loc_base + (-1 - op.c);
        w_local_set(b, T1); w_local_set(b, T0);
        w_block(b, WT_I32); w_block(b, WT_VOID);
            w_local_get(b, js_loc_base + op.b); w_local_tee(b, T2);
            w_i64_const(b, 56); w_i64_shr_u(b); w_i32_wrap_i64(b); w_i32_eqz(b); w_br_if(b, 0);
            // T2 = (1<<56) | (sep<<48) | (end<<24) | cur
            w_local_get(b, T2); w_i32_wrap_i64(b); w_i32_const(b, 16777215); w_i32_and(b); w_local_set(b, S0); // cur
            w_local_get(b, T2); w_i64_const(b, 24); w_i64_shr_u(b); w_i32_wrap_i64(b);
            w_i32_const(b, 16777215); w_i32_and(b); w_local_set(b, S2); // end
            w_local_get(b, S0); w_local_get(b, S2); w_i32_gt_u(b);
            w_if(b, WT_VOID); w_i32_const(b, 1); w_br(b, 2); w_end(b);
            w_local_get(b, T2); w_i64_const(b, 48); w_i64_shr_u(b); w_i32_wrap_i64(b);
            w_i32_const(b, 255); w_i32_and(b); w_i64_extend_i32_u(b); w_local_set(b, T1); // sep in T1
            w_local_get(b, str_loc); w_i32_wrap_i64(b); w_local_set(b, S3); // str_ptr
            w_local_get(b, S0); w_local_set(b, S1); // p = cur
            w_block(b, WT_VOID); w_loop(b, WT_VOID);
                w_local_get(b, S1); w_local_get(b, S2); w_i32_ge_u(b); w_br_if(b, 1);
                w_local_get(b, S3); w_local_get(b, S1); w_i32_add(b); w_i32_load8_u(b, 8);
                w_local_get(b, T1); w_i32_wrap_i64(b); w_i32_eq(b); w_br_if(b, 1);
                w_local_get(b, S1); w_i32_const(b, 1); w_i32_add(b); w_local_set(b, S1); w_br(b, 0);
            w_end(b); w_end(b);
            w_local_get(b, S1); w_local_get(b, S0); w_i32_eq(b);
            w_if(b, WT_I64);
                w_push_static_str(b, wm, rt, m, "");
            w_else(b);
                w_local_get(b, S3); w_i32_const(b, 8); w_i32_add(b); w_local_get(b, S0); w_i32_add(b);
                w_local_get(b, S1); w_local_get(b, S0); w_i32_sub(b);
                w_call(b, rt.fn_str_alloc);
            w_end(b);
            w_local_set(b, js_loc_base + op.a);
            w_local_get(b, T2); w_i64_const(b, -16777216); w_i64_and(b);
            w_local_get(b, S1); w_i32_const(b, 1); w_i32_add(b); w_i64_extend_i32_u(b);
            w_i64_or(b); w_local_set(b, js_loc_base + op.b);
            w_i32_const(b, 0); w_br(b, 1);
        w_end(b);
        w_local_get(b, T0); w_local_get(b, T1);
    } else if op.c == 1 {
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
    if op.c == 1 || op.c < 0 { w_end(b); }
}

// Push the address and number of this function's own arguments from an index
// on. See opt_forward_rest for `mark`. Iteration of arrays can only have
// changed after something touched an intrinsic object.
// The list that a function would have made of its arguments.
fn cg_argument_list(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&, f: IrFunc, op: IrOp) {
    w_local_get(b, 2); w_local_get(b, 3);
    if (op.b & 1) == 0 { w_i32_const(b, op.a); w_call(b, rt.fn_rest_arr); return; }
    w_i32_const(b, 0); w_call(b, cg_new_arguments(wm, rt, m));
}

fn cg_forwarded(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&, f: IrFunc, mark: i64, S0: i64) {
    let from = if mark < 0 { -1 - mark } else { mark - 1 };
    let first = from % LIST_ARGUMENTS;
    if mark < 0 {
        w_i32_const(b, 0); w_local_set(b, S0);
        w_global_get(b, rt.g_intrinsic_dirty);
        w_if(b, WT_VOID);
            cg_argument_list(b, wm, rt, m, f, IrOp { a: first, b: from / LIST_ARGUMENTS });
            w_call(b, rt.fn_iter_to_arr); w_i32_wrap_i64(b); w_local_set(b, S0);
        w_end(b);
        w_local_get(b, S0); w_i32_load(b, 32); w_local_get(b, 2); w_i32_const(b, first * 8); w_i32_add(b); w_local_get(b, S0); w_select(b);
        w_local_get(b, S0); w_i32_load(b, 24);
    } else { w_local_get(b, 2); w_i32_const(b, first * 8); w_i32_add(b); }
    cg_argument_count(b, first);
    if mark < 0 { w_local_get(b, S0); w_select(b); }
}

// How many arguments there are from this one on.
fn cg_argument_count(b: u8[>..]&, first: i64) {
    w_local_get(b, 3);
    if first == 0 { return; }
    w_i32_const(b, first); w_i32_sub(b); w_i32_const(b, 0);
    w_local_get(b, 3); w_i32_const(b, first); w_i32_gt_u(b); w_select(b);
}

fn cg_is_dense_arr(b: u8[>..]&, rt: const RtPlan&, loc: i64, S0: i64) {
    w_has_tag_local(b, loc, TAG_ARR);
    w_if(b, WT_I32);
        w_local_get(b, loc); w_i32_wrap_i64(b); w_local_tee(b, S0);
        w_i32_load(b, 0); w_i32_const(b, OK_ARR); w_i32_eq(b);
        w_local_get(b, S0); w_i32_load(b, 4); w_global_get(b, rt.g_arr_proto); w_i32_eq(b); w_i32_and(b);
        w_local_get(b, S0); w_i32_load(b, 12); w_i32_eqz(b); w_i32_and(b);
        w_local_get(b, S0); w_i32_load(b, 24); w_local_get(b, S0); w_i32_load(b, 36); w_i32_ge_u(b); w_i32_and(b);
    w_else(b); w_i32_const(b, 0); w_end(b);
}

fn cg_split_end(b: u8[>..]&, offsets: i64, index: i64) {
    w_local_get(b, offsets);
    if index > 0 { w_i64_const(b, index*16); w_i64_shr_u(b); }
    w_i32_wrap_i64(b); w_i32_const(b, 65535); w_i32_and(b);
}

fn cg_builtin_fallback(b: u8[>..]&, rt: const RtPlan&, bi: i64, this_loc: i64, a0: i64, a1: i64, argc: i64, S0: i64, T3: i64) {
    w_arg_window(b, rt, argc); w_local_set(b, S0);
    if argc >= 1 { w_local_get(b, S0); w_local_get(b, a0); w_i64_store(b, 0); }
    if argc >= 2 { w_local_get(b, S0); w_local_get(b, a1); w_i64_store(b, 8); }
    if argc > 0 { w_local_get(b, S0); w_i32_const(b, argc * 8); w_i32_add(b); w_global_set(b, rt.g_arg_sp); }
    w_i32_const(b, bi);
    if this_loc >= 0 { w_local_get(b, this_loc); } else { cg_primitive(b, rt, JS_UNDEF); }
    w_local_get(b, S0); w_i32_const(b, argc); cg_primitive(b, rt, JS_UNDEF);
    w_call(b, rt.fn_call_builtin);
    if argc > 0 {
        w_local_set(b, T3);
        w_local_get(b, S0); w_global_set(b, rt.g_arg_sp);
        w_local_get(b, T3);
    }
}

fn cg_emit_intrinsic(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&, op: IrOp,
                     T0: i64, T1: i64, T2: i64, T3: i64, S0: i64, S1: i64, S2: i64, S3: i64, F0: i64) {
    let k = op.a;
    let ar = ir_intrinsic_arity(k);
    if ar == 3 { w_local_set(b, T2); w_local_set(b, T1); w_local_set(b, T0); }
    else if ar == 2 { w_local_set(b, T1); w_local_set(b, T0); }
    else { w_local_set(b, T0); }

    w_block(b, WT_I64);
        w_block(b, WT_VOID);
            if k == INTR_MATH_FLOOR {
                w_is_num_local(b, T0); w_i32_eqz(b); w_br_if(b, 0);
                w_local_get(b, T0); w_f64_reinterpret_i64(b); w_f64_floor(b); cg_inline_box_f64(b, F0); w_br(b, 1);
            } else if k >= INTR_MATH_SQRT && k <= INTR_MATH_ROUND {
                w_is_num_local(b, T0); w_i32_eqz(b); w_br_if(b, 0);
                w_local_get(b, T0); w_f64_reinterpret_i64(b);
                if k == INTR_MATH_SQRT { w_f64_sqrt(b); }
                else if k == INTR_MATH_ABS { w_f64_abs(b); }
                else if k == INTR_MATH_CEIL { w_f64_ceil(b); }
                else if k == INTR_MATH_TRUNC { w_f64_trunc(b); }
                else {
                    // Half steps round up, and the result keeps the sign.
                    w_f64_nearest(b); w_local_tee(b, F0);
                    w_local_get(b, T0); w_f64_reinterpret_i64(b); w_local_get(b, F0); w_f64_sub(b); w_f64_const(b, 0.5); w_f64_eq(b);
                    w_f64_convert_i32_u(b); w_f64_add(b);
                    w_local_get(b, T0); w_f64_reinterpret_i64(b); w_f64_copysign(b);
                }
                cg_inline_box_f64(b, F0); w_br(b, 1);
            } else if k == INTR_MATH_MIN || k == INTR_MATH_MAX {
                w_is_num_local(b, T0); w_i32_eqz(b); w_br_if(b, 0);
                w_is_num_local(b, T1); w_i32_eqz(b); w_br_if(b, 0);
                w_local_get(b, T0); w_f64_reinterpret_i64(b);
                w_local_get(b, T1); w_f64_reinterpret_i64(b);
                if k == INTR_MATH_MIN { w_f64_min(b); } else { w_f64_max(b); }
                cg_inline_box_f64(b, F0); w_br(b, 1);
            } else if k == INTR_MATH_IMUL {
                w_is_num_local(b, T0); w_i32_eqz(b); w_br_if(b, 0);
                w_is_num_local(b, T1); w_i32_eqz(b); w_br_if(b, 0);
                w_local_get(b, T0); w_f64_reinterpret_i64(b); w_f64_abs(b); w_f64_const(b, 2147483648.0); w_f64_lt(b); w_i32_eqz(b); w_br_if(b, 0);
                w_local_get(b, T1); w_f64_reinterpret_i64(b); w_f64_abs(b); w_f64_const(b, 2147483648.0); w_f64_lt(b); w_i32_eqz(b); w_br_if(b, 0);
                w_local_get(b, T0); w_f64_reinterpret_i64(b); w_i32_trunc_sat_f64_s(b);
                w_local_get(b, T1); w_f64_reinterpret_i64(b); w_i32_trunc_sat_f64_s(b);
                w_i32_mul(b); w_f64_convert_i32_s(b); w_i64_reinterpret_f64(b); w_br(b, 1);
            } else if k == INTR_STR_CHAR_CODE_AT {
                w_has_tag_local(b, T0, TAG_STR); w_i32_eqz(b); w_br_if(b, 0);
                w_is_num_local(b, T1); w_i32_eqz(b); w_br_if(b, 0);
                w_local_get(b, T1); w_f64_reinterpret_i64(b); w_local_tee(b, F0);
                w_f64_const(b, 0.0); w_f64_ge(b);
                w_local_get(b, F0); w_f64_const(b, 2147483647.0); w_f64_lt(b);
                w_i32_and(b); w_i32_eqz(b); w_br_if(b, 0);
                w_local_get(b, F0); w_i32_trunc_sat_f64_s(b); w_local_set(b, S1);
                w_local_get(b, T0); w_i32_wrap_i64(b); w_local_set(b, S0);
                w_local_get(b, S0); w_i32_load(b, 4); w_i32_const(b, STR_FLAG_ASCII); w_i32_and(b);
                w_if(b, WT_I64);
                    w_local_get(b, S1); w_local_get(b, S0); w_i32_load(b, 0); w_i32_lt_u(b);
                    w_if(b, WT_I64);
                        w_local_get(b, S0); w_local_get(b, S1); w_i32_add(b); w_i32_load8_u(b, 8);
                        w_f64_convert_i32_u(b); w_i64_reinterpret_f64(b);
                    w_else(b);
                        w_i64_const(b, CANON_NAN);
                    w_end(b);
                w_else(b);
                    if rt.fn_utf16_at >= 0 {
                        w_local_get(b, S0); w_local_get(b, S1); w_call(b, rt.fn_utf16_at); w_local_tee(b, S2);
                        w_i32_const(b, -1); w_i32_eq(b);
                        w_if(b, WT_I64);
                            w_i64_const(b, CANON_NAN);
                        w_else(b);
                            w_local_get(b, S2); w_f64_convert_i32_u(b); w_i64_reinterpret_f64(b);
                        w_end(b);
                    } else {
                        w_br(b, 1);
                    }
                w_end(b);
                w_br(b, 1);
            } else if k == INTR_NUM_IS_FINITE {
                // Every finite f64 has exponent != 0x7FF; every NaN/Inf AND every NaN-boxed tag has exponent == 0x7FF!
                w_local_get(b, T0); w_i64_const(b, 9218868437227405312); w_i64_and(b);
                w_i64_const(b, 9218868437227405312); w_i64_ne(b);
                w_if(b, WT_I64); cg_primitive(b, rt, JS_TRUE); w_else(b); cg_primitive(b, rt, JS_FALSE); w_end(b);
                w_br(b, 1);
            } else if k == INTR_NUM_IS_INT {
                w_local_get(b, T0); w_i64_const(b, 9218868437227405312); w_i64_and(b);
                w_i64_const(b, 9218868437227405312); w_i64_ne(b);
                w_if(b, WT_I64);
                    w_local_get(b, T0); w_f64_reinterpret_i64(b); w_local_tee(b, F0);
                    w_f64_trunc(b); w_local_get(b, F0); w_f64_eq(b);
                    w_if(b, WT_I64); cg_primitive(b, rt, JS_TRUE); w_else(b); cg_primitive(b, rt, JS_FALSE); w_end(b);
                w_else(b);
                    cg_primitive(b, rt, JS_FALSE);
                w_end(b);
                w_br(b, 1);
            } else if k == INTR_ARR_IS_ARRAY {
                w_has_tag_local(b, T0, TAG_ARR);
                w_if(b, WT_VOID);
                    w_local_get(b, T0); w_i32_wrap_i64(b); w_i32_load(b, 0); w_local_tee(b, S0);
                    w_i32_const(b, OK_ARR); w_i32_eq(b);
                    w_if(b, WT_VOID); cg_primitive(b, rt, JS_TRUE); w_br(b, 3); w_end(b);
                    w_local_get(b, S0); w_i32_const(b, OK_PROXY); w_i32_eq(b); w_br_if(b, 1);
                    cg_primitive(b, rt, JS_FALSE); w_br(b, 2);
                w_end(b);
                w_is_objlike_local(b, T0);
                w_if(b, WT_VOID);
                    w_local_get(b, T0); w_i32_wrap_i64(b); w_i32_load(b, 0);
                    w_i32_const(b, OK_PROXY); w_i32_eq(b); w_br_if(b, 1);
                w_end(b);
                cg_primitive(b, rt, JS_FALSE); w_br(b, 1);
            } else if k == INTR_NUM_CTOR {
                w_is_num_local(b, T0);
                w_if(b, WT_VOID); w_local_get(b, T0); w_br(b, 2); w_end(b);
                if rt.fn_str_to_num >= 0 {
                    w_has_tag_local(b, T0, TAG_STR); w_i32_eqz(b); w_br_if(b, 0);
                    // Inline fast parser for empty & 1..15-digit signed/unsigned ASCII integer strings (e.g. "", "2", "99", "-2", "0")!
                    w_local_get(b, T0); w_i32_wrap_i64(b); w_local_tee(b, S0); w_i32_load(b, 0); w_local_set(b, S1);
                    w_block(b, WT_VOID);
                        w_local_get(b, S1); w_i32_eqz(b);
                        w_if(b, WT_VOID); w_i64_const(b, 0); w_br(b, 3); w_end(b);
                        w_local_get(b, S1); w_i32_const(b, 15); w_i32_gt_u(b); w_br_if(b, 0);
                        w_i32_const(b, 0); w_local_set(b, S2); // pos
                        w_i64_const(b, 0); w_local_set(b, T1); // acc
                        w_i64_const(b, 0); w_local_set(b, T2); // neg
                        w_local_get(b, S0); w_i32_load8_u(b, 8); w_i32_const(b, '-'); w_i32_eq(b);
                        w_if(b, WT_VOID);
                            w_local_get(b, S1); w_i32_const(b, 1); w_i32_le_u(b); w_br_if(b, 1);
                            w_i32_const(b, 1); w_local_set(b, S2);
                            w_i64_const(b, 1); w_local_set(b, T2);
                        w_end(b);
                        w_block(b, WT_VOID); w_loop(b, WT_VOID);
                            w_local_get(b, S2); w_local_get(b, S1); w_i32_ge_u(b); w_br_if(b, 1);
                            w_local_get(b, S0); w_local_get(b, S2); w_i32_add(b); w_i32_load8_u(b, 8);
                            w_i32_const(b, '0'); w_i32_sub(b); w_local_tee(b, S3);
                            w_i32_const(b, 10); w_i32_ge_u(b); w_br_if(b, 2);
                            w_local_get(b, T1); w_i64_const(b, 10); w_i64_mul(b);
                            w_local_get(b, S3); w_i64_extend_i32_u(b); w_i64_add(b); w_local_set(b, T1);
                            w_local_get(b, S2); w_i32_const(b, 1); w_i32_add(b); w_local_set(b, S2);
                            w_br(b, 0);
                        w_end(b); w_end(b);
                        w_local_get(b, T2); w_i64_eqz(b);
                        w_if(b, WT_VOID);
                            w_local_get(b, T1); w_f64_convert_i64_s(b); w_i64_reinterpret_f64(b); w_br(b, 3);
                        w_else(b);
                            w_local_get(b, T1); w_i64_eqz(b); w_br_if(b, 1);
                            w_i64_const(b, 0); w_local_get(b, T1); w_i64_sub(b);
                            w_f64_convert_i64_s(b); w_i64_reinterpret_f64(b); w_br(b, 3);
                        w_end(b);
                    w_end(b);
                    w_local_get(b, T0); w_i32_wrap_i64(b); w_call(b, rt.fn_str_to_num);
                    cg_inline_box_f64(b, F0); w_br(b, 1);
                }
            } else if k == INTR_STR_CTOR {
                w_has_tag_local(b, T0, TAG_STR);
                w_if(b, WT_VOID); w_local_get(b, T0); w_br(b, 2); w_end(b);
                if rt.small_int_strs > 0 {
                    w_is_num_local(b, T0);
                    w_if(b, WT_VOID);
                        w_local_get(b, T0); w_f64_reinterpret_i64(b); w_local_tee(b, F0);
                        w_i32_trunc_sat_f64_u(b); w_local_tee(b, S0);
                        w_f64_convert_i32_u(b); w_local_get(b, F0); w_f64_eq(b);
                        w_local_get(b, S0); w_i32_const(b, 100); w_i32_lt_u(b); w_i32_and(b);
                        w_if(b, WT_VOID);
                            w_local_get(b, S0); w_i32_const(b, 2); w_i32_shl(b);
                            w_i32_load(b, rt.small_int_strs);
                            w_i64_extend_i32_u(b); w_i64_const(b, TAG_STR); w_i64_or(b); w_br(b, 3);
                        w_end(b);
                        w_local_get(b, F0); w_call(b, rt.fn_num_to_str); w_br(b, 2);
                    w_end(b);
                }
            } else if k == INTR_OBJ_HAS_OWN {
                w_has_tag_local(b, T0, TAG_OBJ); w_i32_eqz(b); w_br_if(b, 0);
                w_has_tag_local(b, T1, TAG_STR); w_i32_eqz(b); w_br_if(b, 0);
                w_local_get(b, T0); w_i32_wrap_i64(b); w_local_tee(b, S0); w_i32_load(b, 0); w_br_if(b, 0);
                if rt.fn_record_slot >= 0 {
                    w_local_get(b, S0); w_i32_load(b, 20); w_i32_const(b, OF_RECORD); w_i32_and(b);
                    w_if(b, WT_VOID);
                        w_local_get(b, S0); w_local_get(b, T1); w_call(b, rt.fn_record_slot);
                        w_if(b, WT_I64); cg_primitive(b, rt, JS_TRUE); w_else(b); cg_primitive(b, rt, JS_FALSE); w_end(b);
                        w_br(b, 2);
                    w_end(b);
                }
                w_local_get(b, S0); w_local_get(b, T1); w_call(b, rt.fn_prop_find_own);
                w_if(b, WT_I64); cg_primitive(b, rt, JS_TRUE); w_else(b); cg_primitive(b, rt, JS_FALSE); w_end(b);
                w_br(b, 1);
            } else if k == INTR_JSON_PARSE {
                if rt.fn_json_parse_inner >= 0 {
                    w_has_tag_local(b, T0, TAG_STR); w_i32_eqz(b); w_br_if(b, 0);
                    w_local_get(b, T0); w_i32_wrap_i64(b); w_local_tee(b, S0); w_i32_load(b, 0); w_local_set(b, S1);
                    w_i32_const(b, MEM_JSON_CURSOR); w_i32_const(b, 0); w_i32_store(b, 0);
                    w_i32_const(b, MEM_JSON_CURSOR); w_i64_const(b, 0); w_i64_store(b, 8);
                    w_i32_const(b, MEM_JSON_CURSOR); w_i64_const(b, 0); w_i64_store(b, 16);
                    let use_tmp = op.b != 0 && rt.g_tmp_arena_on >= 0 && rt.g_intrinsic_dirty >= 0;
                    if use_tmp {
                        w_global_get(b, rt.g_intrinsic_dirty); w_i32_eqz(b); w_global_set(b, rt.g_tmp_arena_on);
                    }
                    w_local_get(b, S0); w_i32_const(b, MEM_JSON_CURSOR); w_i32_const(b, 0);
                    w_call(b, rt.fn_json_parse_inner); w_local_set(b, T1);
                    if use_tmp {
                        w_i32_const(b, 0); w_global_set(b, rt.g_tmp_arena_on);
                    }
                    json_check_end(b, wm, rt, m, S0, S1, S2, S3);
                    w_i32_const(b, MEM_JSON_CURSOR); w_i64_const(b, 0); w_i64_store(b, 16);
                    w_local_get(b, T1); w_br(b, 1);
                }
            } else if k == INTR_DECODE_URI {
                if rt.fn_fast_decode_uri >= 0 {
                    w_local_get(b, T0); w_i32_const(b, op.b); w_call(b, rt.fn_fast_decode_uri);
                    w_local_tee(b, T1); w_i64_eqz(b); w_br_if(b, 0);
                    w_local_get(b, T1); w_br(b, 1);
                }
            } else if k == INTR_STR_INDEX_OF_BYTE {
                if rt.g_intrinsic_dirty >= 0 {
                    w_global_get(b, rt.g_intrinsic_dirty); w_br_if(b, 0);
                    w_has_tag_local(b, T0, TAG_STR); w_i32_eqz(b); w_br_if(b, 0);
                    w_local_get(b, T0); w_i32_wrap_i64(b); w_local_tee(b, S0); w_i32_load(b, 0); w_local_set(b, S1);
                    w_i32_const(b, 0); w_local_set(b, S2);
                    // 8-byte SWAR scan (checks both non-ASCII and target byte per 8 bytes) + tight byte tail!
                    let pat: i64 = (op.b & 127) * 72340172838076673;
                    w_block(b, WT_VOID); // br 0 -> not found
                        w_block(b, WT_VOID); // br 0 -> found at S2
                            w_block(b, WT_VOID); w_loop(b, WT_VOID);
                                w_local_get(b, S2); w_i32_const(b, 8); w_i32_add(b); w_local_get(b, S1); w_i32_gt_u(b); w_br_if(b, 1);
                                w_local_get(b, S0); w_local_get(b, S2); w_i32_add(b); w_i64_load(b, 8); w_local_tee(b, T1);
                                w_i64_const(b, -9187201950435737472); w_i64_and(b); w_i64_const(b, 0); w_i64_ne(b); w_br_if(b, 4);
                                w_local_get(b, T1); w_i64_const(b, pat); w_i64_xor(b); w_local_tee(b, T1);
                                w_i64_const(b, 72340172838076673); w_i64_sub(b);
                                w_local_get(b, T1); w_i64_const(b, -1); w_i64_xor(b); w_i64_and(b);
                                w_i64_const(b, -9187201950435737472); w_i64_and(b); w_local_tee(b, T1);
                                w_i64_const(b, 0); w_i64_ne(b);
                                w_if(b, WT_VOID);
                                    w_local_get(b, S2); w_local_get(b, T1); w_i64_ctz(b); w_i32_wrap_i64(b);
                                    w_i32_const(b, 3); w_i32_shr_u(b); w_i32_add(b); w_local_set(b, S2);
                                    w_br(b, 3);
                                w_end(b);
                                w_local_get(b, S2); w_i32_const(b, 8); w_i32_add(b); w_local_set(b, S2); w_br(b, 0);
                            w_end(b); w_end(b);
                            w_loop(b, WT_VOID);
                                w_local_get(b, S2); w_local_get(b, S1); w_i32_ge_u(b); w_br_if(b, 2);
                                w_local_get(b, S0); w_local_get(b, S2); w_i32_add(b); w_i32_load8_u(b, 8); w_local_tee(b, S3);
                                w_i32_const(b, op.b); w_i32_eq(b); w_br_if(b, 1);
                                w_local_get(b, S3); w_i32_const(b, 128); w_i32_ge_u(b); w_br_if(b, 3);
                                w_local_get(b, S2); w_i32_const(b, 1); w_i32_add(b); w_local_set(b, S2); w_br(b, 0);
                            w_end(b);
                        w_end(b);
                        w_local_get(b, S2); w_f64_convert_i32_u(b); w_i64_reinterpret_f64(b); w_br(b, 2);
                    w_end(b);
                    w_f64_const(b, -1.0); w_i64_reinterpret_f64(b); w_br(b, 1);
                }
            } else if k == INTR_STR_ENDS_WITH_BYTE {
                if rt.g_intrinsic_dirty >= 0 {
                    w_global_get(b, rt.g_intrinsic_dirty); w_br_if(b, 0);
                    w_has_tag_local(b, T0, TAG_STR); w_i32_eqz(b); w_br_if(b, 0);
                    w_local_get(b, T0); w_i32_wrap_i64(b); w_local_tee(b, S0); w_i32_load(b, 0); w_local_tee(b, S1);
                    w_if(b, WT_I64);
                        w_local_get(b, S0); w_local_get(b, S1); w_i32_add(b); w_i32_load8_u(b, 7);
                        w_i32_const(b, op.b); w_i32_eq(b);
                        w_if(b, WT_I64); cg_primitive(b, rt, JS_TRUE); w_else(b); cg_primitive(b, rt, JS_FALSE); w_end(b);
                    w_else(b);
                        cg_primitive(b, rt, JS_FALSE);
                    w_end(b);
                    w_br(b, 1);
                }
            } else if k == INTR_STR_SLICE1 {
                if rt.fn_str_slice >= 0 && rt.fn_ascii >= 0 {
                    w_has_tag_local(b, T0, TAG_STR); w_i32_eqz(b); w_br_if(b, 0);
                    w_is_num_local(b, T1); w_i32_eqz(b); w_br_if(b, 0);
                    w_local_get(b, T0); w_i32_wrap_i64(b); w_local_tee(b, S0);
                    w_call(b, rt.fn_ascii); w_i32_eqz(b); w_br_if(b, 0);
                    w_local_get(b, S0);
                    w_local_get(b, T1); w_f64_reinterpret_i64(b); w_i32_trunc_sat_f64_s(b);
                    w_local_get(b, S0); w_i32_load(b, 0);
                    w_call(b, rt.fn_str_slice); w_br(b, 1);
                }
            } else if k == INTR_STR_SLICE2 {
                if rt.fn_str_slice >= 0 && rt.fn_ascii >= 0 && rt.fn_str_alloc >= 0 {
                    w_has_tag_local(b, T0, TAG_STR); w_i32_eqz(b); w_br_if(b, 0);
                    w_is_num_local(b, T1); w_i32_eqz(b); w_br_if(b, 0);
                    w_is_num_local(b, T2); w_i32_eqz(b); w_br_if(b, 0);
                    w_local_get(b, T0); w_i32_wrap_i64(b); w_local_set(b, S0);
                    // Fast path for slice(0, -1) when the final byte is ASCII (always 1 UTF-16 unit).
                    w_local_get(b, T1); w_f64_reinterpret_i64(b); w_f64_const(b, 0.0); w_f64_eq(b);
                    w_local_get(b, T2); w_f64_reinterpret_i64(b); w_f64_const(b, -1.0); w_f64_eq(b); w_i32_and(b);
                    w_if(b, WT_VOID);
                        w_local_get(b, S0); w_i32_load(b, 0); w_local_tee(b, S1);
                        w_if(b, WT_VOID);
                            w_local_get(b, S0); w_local_get(b, S1); w_i32_add(b); w_i32_load8_u(b, 7);
                            w_i32_const(b, 128); w_i32_lt_u(b);
                            w_if(b, WT_VOID);
                                w_local_get(b, S1); w_i32_const(b, 1); w_i32_sub(b); w_local_set(b, S1);
                                w_emit_str_prefix_alloc(b, rt, S0, S1, S2, S3, T1, T2);
                                w_br(b, 4);
                            w_end(b);
                        w_else(b);
                            w_local_get(b, T0); w_br(b, 3);
                        w_end(b);
                    w_end(b);
                    w_local_get(b, S0); w_call(b, rt.fn_ascii); w_i32_eqz(b); w_br_if(b, 0);
                    w_local_get(b, S0);
                    w_local_get(b, T1); w_f64_reinterpret_i64(b); w_i32_trunc_sat_f64_s(b);
                    w_local_get(b, T2); w_f64_reinterpret_i64(b); w_i32_trunc_sat_f64_s(b);
                    w_call(b, rt.fn_str_slice); w_br(b, 1);
                }
            } else if k == INTR_STR_TRIM {
                if rt.g_intrinsic_dirty >= 0 && rt.fn_fast_str_trim >= 0 {
                    if op.b == 0 { w_global_get(b, rt.g_intrinsic_dirty); w_br_if(b, 0); }
                    w_local_get(b, T0); w_call(b, rt.fn_fast_str_trim); w_local_tee(b, T1);
                    w_i64_eqz(b); w_br_if(b, 0);
                    w_local_get(b, T1); w_br(b, 1);
                }
            } else if k == INTR_STR_HAS_NON_WS {
                if rt.g_intrinsic_dirty >= 0 {
                    w_global_get(b, rt.g_intrinsic_dirty); w_br_if(b, 0);
                    w_has_tag_local(b, T0, TAG_STR); w_i32_eqz(b); w_br_if(b, 0);
                    w_local_get(b, T0); w_i32_wrap_i64(b); w_local_tee(b, S0);
                    w_i32_load(b, 0); w_local_tee(b, S1); w_i32_eqz(b);
                    w_if(b, WT_VOID); cg_primitive(b, rt, JS_FALSE); w_br(b, 2); w_end(b);
                    w_i32_const(b, 0); w_local_set(b, S2);
                    w_block(b, WT_VOID); w_loop(b, WT_VOID);
                        w_local_get(b, S2); w_local_get(b, S1); w_i32_ge_u(b); w_br_if(b, 1);
                        w_local_get(b, S0); w_local_get(b, S2); w_i32_add(b); w_i32_load8_u(b, 8); w_local_tee(b, S3);
                        w_i32_const(b, 32); w_i32_eq(b);
                        w_local_get(b, S3); w_i32_const(b, 9); w_i32_sub(b); w_i32_const(b, 4); w_i32_le_u(b); w_i32_or(b);
                        w_if(b, WT_VOID);
                            w_local_get(b, S2); w_i32_const(b, 1); w_i32_add(b); w_local_set(b, S2);
                            w_br(b, 1);
                        w_end(b);
                        // ASCII non-whitespace (<128) or Latin-1 0xC3 (U+00C0..U+00FF, never whitespace) -> true!
                        w_local_get(b, S3); w_i32_const(b, 128); w_i32_lt_u(b);
                        w_local_get(b, S3); w_i32_const(b, 195); w_i32_eq(b); w_i32_or(b);
                        w_if(b, WT_VOID);
                            cg_primitive(b, rt, JS_TRUE); w_br(b, 4);
                        w_end(b);
                        // Other non-ASCII lead byte (could be U+00A0/U+FEFF/Unicode space): fall back to trim().
                        w_br(b, 2);
                    w_end(b); w_end(b);
                    cg_primitive(b, rt, JS_FALSE); w_br(b, 1);
                }
            } else if k == INTR_STR_TO_LOWER {
                if rt.g_intrinsic_dirty >= 0 {
                    w_global_get(b, rt.g_intrinsic_dirty); w_br_if(b, 0);
                    w_local_get(b, T0); w_i32_const(b, 0); w_call(b, rt.fn_latin_case); w_local_tee(b, T1);
                    w_i64_eqz(b); w_br_if(b, 0);
                    w_local_get(b, T1); w_br(b, 1);
                }
            } else if k == INTR_ARR_SORT0 {
                if rt.g_intrinsic_dirty >= 0 && rt.fn_str_cmp >= 0 {
                    w_global_get(b, rt.g_intrinsic_dirty); w_br_if(b, 0);
                    w_has_tag_local(b, T0, TAG_ARR); w_i32_eqz(b); w_br_if(b, 0);
                    w_local_get(b, T0); w_i32_wrap_i64(b); w_local_tee(b, S0);
                    w_i32_load(b, 0); w_i32_const(b, OK_ARR); w_i32_ne(b); w_br_if(b, 0);
                    w_local_get(b, S0); w_i32_load(b, 4); w_global_get(b, rt.g_arr_proto); w_i32_ne(b); w_br_if(b, 0);
                    w_local_get(b, S0); w_i32_load(b, 12); w_br_if(b, 0);
                    w_local_get(b, S0); w_i32_load(b, 20); w_br_if(b, 0);
                    w_local_get(b, S0); w_i32_load(b, 24); w_local_tee(b, S1);
                    w_i32_const(b, 1); w_i32_le_u(b);
                    w_if(b, WT_VOID); w_local_get(b, T0); w_br(b, 2); w_end(b);
                    w_local_get(b, S1); w_i32_const(b, 2); w_i32_ne(b); w_br_if(b, 0);
                    w_local_get(b, S0); w_i32_load(b, 28); w_i32_const(b, 2); w_i32_lt_u(b); w_br_if(b, 0);
                    w_local_get(b, S0); w_i32_load(b, 32); w_local_tee(b, S2);
                    w_i64_load(b, 0); w_local_set(b, T1);
                    w_local_get(b, S2); w_i64_load(b, 8); w_local_set(b, T2);
                    w_has_tag_local(b, T1, TAG_STR); w_has_tag_local(b, T2, TAG_STR); w_i32_and(b); w_i32_eqz(b); w_br_if(b, 0);
                    w_local_get(b, T1); w_i32_wrap_i64(b); w_local_get(b, T2); w_i32_wrap_i64(b);
                    w_call(b, rt.fn_str_cmp); w_i32_const(b, 0); w_i32_gt_s(b);
                    w_if(b, WT_VOID);
                        w_local_get(b, S2); w_local_get(b, T2); w_i64_store(b, 0);
                        w_local_get(b, S2); w_local_get(b, T1); w_i64_store(b, 8);
                    w_end(b);
                    w_local_get(b, T0); w_br(b, 1);
                }
            } else if k == INTR_MAP_GET || k == INTR_MAP_SET {
                if rt.collections {
                    w_has_tag_local(b, T0, TAG_OBJ); w_i32_eqz(b); w_br_if(b, 0);
                    w_i32_const(b, if k == INTR_MAP_GET { BI_MAP_GET } else { BI_MAP_SET });
                    w_local_get(b, T0); w_i32_wrap_i64(b); w_local_tee(b, S0);
                    w_local_get(b, T1); if k == INTR_MAP_GET { w_i64_const(b, JS_UNDEF); } else { w_local_get(b, T2); }
                    w_local_get(b, S0); w_i32_load(b, 0); w_i32_const(b, OK_MAP); w_i32_ne(b); w_br_if(b, 0);
                    w_call(b, rt.fn_collection_call); w_br(b, 1);
                }
            }
        w_end(b);
        // Slow fallback path when type guard or g_intrinsic_dirty fails.
        if k == INTR_MATH_FLOOR { cg_builtin_fallback(b, rt, BI_MATH_FLOOR, -1, T0, -1, 1, S0, T3); }
        else if k == INTR_MATH_SQRT { cg_builtin_fallback(b, rt, BI_MATH_SQRT, -1, T0, -1, 1, S0, T3); }
        else if k == INTR_MATH_ABS { cg_builtin_fallback(b, rt, BI_MATH_ABS, -1, T0, -1, 1, S0, T3); }
        else if k == INTR_MATH_CEIL { cg_builtin_fallback(b, rt, BI_MATH_CEIL, -1, T0, -1, 1, S0, T3); }
        else if k == INTR_MATH_TRUNC { cg_builtin_fallback(b, rt, BI_MATH_TRUNC, -1, T0, -1, 1, S0, T3); }
        else if k == INTR_MATH_ROUND { cg_builtin_fallback(b, rt, BI_MATH_ROUND, -1, T0, -1, 1, S0, T3); }
        else if k == INTR_MATH_MIN { cg_builtin_fallback(b, rt, BI_MATH_MIN, -1, T0, T1, 2, S0, T3); }
        else if k == INTR_MATH_MAX { cg_builtin_fallback(b, rt, BI_MATH_MAX, -1, T0, T1, 2, S0, T3); }
        else if k == INTR_MATH_IMUL { cg_builtin_fallback(b, rt, BI_MATH_IMUL, -1, T0, T1, 2, S0, T3); }
        else if k == INTR_STR_CHAR_CODE_AT { cg_builtin_fallback(b, rt, BI_STR_CHAR_CODE_AT, T0, T1, -1, 1, S0, T3); }
        else if k == INTR_NUM_IS_FINITE { cg_builtin_fallback(b, rt, BI_NUM_IS_FINITE, -1, T0, -1, 1, S0, T3); }
        else if k == INTR_NUM_IS_INT { cg_builtin_fallback(b, rt, BI_NUM_IS_INTEGER, -1, T0, -1, 1, S0, T3); }
        else if k == INTR_ARR_IS_ARRAY { cg_builtin_fallback(b, rt, BI_ARR_IS_ARRAY, -1, T0, -1, 1, S0, T3); }
        else if k == INTR_NUM_CTOR { cg_builtin_fallback(b, rt, BI_NUM_CTOR, -1, T0, -1, 1, S0, T3); }
        else if k == INTR_STR_CTOR { cg_builtin_fallback(b, rt, BI_STR_CTOR, -1, T0, -1, 1, S0, T3); }
        else if k == INTR_OBJ_HAS_OWN { cg_builtin_fallback(b, rt, BI_OBJ_HAS_OWN, -1, T0, T1, 2, S0, T3); }
        else if k == INTR_JSON_PARSE { cg_builtin_fallback(b, rt, BI_JSON_PARSE, -1, T0, -1, 1, S0, T3); }
        else if k == INTR_JSON_STRINGIFY { cg_builtin_fallback(b, rt, BI_JSON_STRINGIFY, -1, T0, -1, 1, S0, T3); }
        else if k == INTR_DECODE_URI { cg_builtin_fallback(b, rt, BI_DECODE_URI_COMP, -1, T0, -1, 1, S0, T3); }
        else if k == INTR_STR_SLICE1 { cg_builtin_fallback(b, rt, BI_STR_SLICE, T0, T1, -1, 1, S0, T3); }
        else if k == INTR_STR_SLICE2 { cg_builtin_fallback(b, rt, BI_STR_SLICE, T0, T1, T2, 2, S0, T3); }
        else if k == INTR_ARR_SLICE2 { cg_builtin_fallback(b, rt, BI_ARR_SLICE, T0, T1, T2, 2, S0, T3); }
        else if k == INTR_ARR_REDUCE2 { cg_builtin_fallback(b, rt, BI_ARR_REDUCE, T0, T1, T2, 2, S0, T3); }
        else if k == INTR_MAP_GET { cg_builtin_fallback(b, rt, BI_MAP_GET, T0, T1, -1, 1, S0, T3); }
        else if k == INTR_MAP_SET { cg_builtin_fallback(b, rt, BI_MAP_SET, T0, T1, T2, 2, S0, T3); }
        else if k == INTR_STR_TRIM && op.b != 0 {
            cg_builtin_fallback(b, rt, BI_STR_TRIM, T0, -1, -1, 0, S0, T3);
        } else if k == INTR_STR_TRIM || k == INTR_STR_HAS_NON_WS || k == INTR_STR_TO_LOWER || k == INTR_ARR_SORT0 {
            w_local_get(b, T0); w_push_static_str_atom(b, wm, rt, m, op.c); w_call(b, rt.fn_prop_get);
            w_local_get(b, T0); w_call(b, rt.call_adapters[0]);
        } else if k == INTR_STR_INDEX_OF_BYTE || k == INTR_STR_ENDS_WITH_BYTE {
            var chb: u8[1] = [op.b as! u8];
            w_local_get(b, T0); w_push_static_str_atom(b, wm, rt, m, op.c); w_call(b, rt.fn_prop_get);
            w_local_get(b, T0); w_push_static_str(b, wm, rt, m, chb[..]); w_call(b, rt.call_adapters[1]);
        } else {
            cg_primitive(b, rt, JS_UNDEF);
        }
    w_end(b);
}

// Emit fast dense array element read for `arr` in `T0` and native `i32` index in `S1`,
// falling back to `cg_index_reader` on non-dense or hole/OOB.
fn cg_emit_i32_elem_get(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, T0: i64, T2: i64, S0: i64, S1: i64, S2: i64, items: const ItemView[:], view: i64, COUNT: i64, F0: i64) {
    let reader = cg_index_reader(wm, rt);
    w_block(b, WT_I64);
        if view >= 0 {
            w_has_tag_local(b, T0, TAG_ARR); w_i32_eqz(b);
            w_if(b, WT_VOID);
                w_block(b, WT_I64); w_block(b, WT_VOID);
                    w_local_get(b, S1); w_i64_extend_i32_s(b); w_local_set(b, COUNT);
                    cg_view_read(b, rt, items[view], COUNT, F0, S0, S2);
                w_end(b); w_br(b, 1); w_end(b);
                w_br(b, 1);
            w_end(b);
        }
        w_block(b, WT_VOID);
            w_has_tag_local(b, T0, TAG_ARR); w_i32_eqz(b); w_br_if(b, 0);
            w_local_get(b, T0); w_i32_wrap_i64(b); w_local_tee(b, S0);
            w_i32_load(b, 0); w_i32_const(b, OK_ARR); w_i32_ne(b); w_br_if(b, 0);
            w_local_get(b, S1); w_local_get(b, S0); w_i32_load(b, 24); w_i32_ge_u(b); w_br_if(b, 0);
            w_local_get(b, S0); w_i32_load(b, 32);
            w_local_get(b, S1); w_i32_const(b, 3); w_i32_shl(b); w_i32_add(b);
            w_i64_load(b, 0); w_local_tee(b, T2);
            w_i64_const(b, JS_HOLE); w_i64_eq(b); w_br_if(b, 0);
            w_local_get(b, T2); w_br(b, 1);
        w_end(b);
        w_local_get(b, T0); w_local_get(b, S1); w_f64_convert_i32_s(b); w_i64_reinterpret_f64(b); w_call(b, reader);
    w_end(b);
}

// Branchless 0..99 unsigned integer append to SB (`sb_loc`, `len_loc` preloaded, `len + 2 <= cap`).
// Uses one scratch i32 `tmp` and preserves `sb_loc`, `len_loc`, and `val_loc`. Zero `w_if`, zero `idiv`!
fn cg_emit_sb_u100(b: u8[>..]&, sb_loc: i64, len_loc: i64, val_loc: i64, tmp: i64) {
    // tens = (val * 205) >> 11  (exact val / 10 for all 0..99)
    w_local_get(b, val_loc); w_i32_const(b, 205); w_i32_mul(b); w_i32_const(b, 11); w_i32_shr_u(b); w_local_set(b, tmp);
    w_local_get(b, sb_loc); w_local_get(b, len_loc); w_i32_add(b);
    // word16 = select((tens + 48) | (((val - tens*10) + 48) << 8), val + 48, tens)
    w_local_get(b, tmp); w_i32_const(b, 48); w_i32_add(b);
    w_local_get(b, val_loc); w_local_get(b, tmp); w_i32_const(b, 10); w_i32_mul(b); w_i32_sub(b);
    w_i32_const(b, 48); w_i32_add(b); w_i32_const(b, 8); w_i32_shl(b); w_i32_or(b);
    w_local_get(b, val_loc); w_i32_const(b, 48); w_i32_add(b);
    w_local_get(b, tmp); w_select(b); w_i32_store16(b, 8);
    w_local_get(b, sb_loc); w_local_get(b, len_loc);
    w_i32_const(b, 2); w_i32_const(b, 1); w_local_get(b, tmp); w_select(b);
    w_i32_add(b); w_i32_store(b, 0);
}

// Emit direct native `i32` (0..99 branchless fast path) append to `sb_loc` (mode 1), falling back to `fn_sb_push_val`.
fn cg_emit_i32_to_sb(b: u8[>..]&, rt: const RtPlan&, sb_wasm_loc: i64, val_i32: i64, S0: i64, S2: i64, S3: i64) {
    w_local_get(b, sb_wasm_loc); w_i32_wrap_i64(b); w_local_set(b, S0);
    w_block(b, WT_VOID);
        w_local_get(b, val_i32); w_i32_const(b, 100); w_i32_lt_u(b);
        w_local_get(b, S0); w_i32_load(b, 0); w_local_tee(b, S2);
        w_i32_const(b, 2); w_i32_add(b); w_local_get(b, S0); w_i32_load(b, 4); w_i32_le_u(b); w_i32_and(b);
        w_if(b, WT_VOID);
            cg_emit_sb_u100(b, S0, S2, val_i32, S3);
            w_br(b, 1);
        w_end(b);
        w_local_get(b, S0); w_local_get(b, val_i32); w_f64_convert_i32_s(b); w_i64_reinterpret_f64(b);
        w_i32_const(b, 1); w_call(b, rt.fn_sb_push_val); w_i64_extend_i32_u(b); w_local_set(b, sb_wasm_loc);
    w_end(b);
}

// Add exact decimal string length of signed i32 `val_loc` into `acc_loc` (clobbers `tmp_loc`).
fn cg_emit_add_i32_digit_len(b: u8[>..]&, val_loc: i64, acc_loc: i64, tmp_loc: i64) {
    w_local_get(b, val_loc); w_i32_const(b, 10); w_i32_lt_u(b);
    w_if(b, WT_VOID);
        w_local_get(b, acc_loc); w_i32_const(b, 1); w_i32_add(b); w_local_set(b, acc_loc);
    w_else(b);
        w_local_get(b, val_loc); w_i32_const(b, 100); w_i32_lt_u(b);
        w_if(b, WT_VOID);
            w_local_get(b, acc_loc); w_i32_const(b, 2); w_i32_add(b); w_local_set(b, acc_loc);
        w_else(b);
            w_local_get(b, val_loc); w_i32_const(b, 1000); w_i32_lt_u(b);
            w_if(b, WT_VOID);
                w_local_get(b, acc_loc); w_i32_const(b, 3); w_i32_add(b); w_local_set(b, acc_loc);
            w_else(b);
                w_local_get(b, val_loc); w_i32_const(b, 10000); w_i32_lt_u(b);
                w_if(b, WT_VOID);
                    w_local_get(b, acc_loc); w_i32_const(b, 4); w_i32_add(b); w_local_set(b, acc_loc);
                w_else(b);
                    w_local_get(b, val_loc); w_local_tee(b, tmp_loc); w_i32_const(b, 0); w_i32_lt_s(b);
                    w_if(b, WT_VOID);
                        w_local_get(b, acc_loc); w_i32_const(b, 1); w_i32_add(b); w_local_set(b, acc_loc);
                        w_i32_const(b, 0); w_local_get(b, tmp_loc); w_i32_sub(b); w_local_set(b, tmp_loc);
                    w_end(b);
                    w_loop(b, WT_VOID);
                        w_local_get(b, acc_loc); w_i32_const(b, 1); w_i32_add(b); w_local_set(b, acc_loc);
                        w_local_get(b, tmp_loc); w_i32_const(b, 10); w_i32_div_u(b); w_local_tee(b, tmp_loc);
                        w_br_if(b, 0);
                    w_end(b);
                w_end(b);
            w_end(b);
        w_end(b);
    w_end(b);
}

// Emit normal scalar UTF-16 JSON length accumulation for leaf `lloc` inside `cg_emit_json_try_len`.
// `bail_depth` is the relative Wasm branch depth to the bailout `w_block` from the current nesting level.
fn cg_emit_json_try_len_leaf(b: u8[>..]&, rt: const RtPlan&, lloc: i64, js_loc_base: i64,
                             bail_depth: i64, T0: i64, S0: i64, S1: i64, S2: i64, F0: i64) {
    w_local_get(b, js_loc_base + lloc); w_local_set(b, T0);
    w_has_tag_local(b, T0, TAG_STR);
    w_if(b, WT_VOID);
        w_local_get(b, T0); w_i32_wrap_i64(b); w_local_tee(b, S1);
        w_i32_load(b, 4); w_local_tee(b, S2);
        w_i32_const(b, STR_FLAG_ASCII | STR_FLAG_JSON_CLEAN); w_i32_and(b);
        w_i32_const(b, STR_FLAG_ASCII | STR_FLAG_JSON_CLEAN); w_i32_eq(b);
        w_if(b, WT_VOID);
            w_local_get(b, S0); w_local_get(b, S1); w_i32_load(b, 0); w_i32_add(b); w_i32_const(b, 2); w_i32_add(b); w_local_set(b, S0);
        w_else(b);
            w_local_get(b, S2); w_i32_const(b, STR_FLAG_UTF16_LEN | STR_FLAG_JSON_CLEAN); w_i32_and(b);
            w_i32_const(b, STR_FLAG_UTF16_LEN | STR_FLAG_JSON_CLEAN); w_i32_eq(b);
            w_if(b, WT_VOID);
                w_local_get(b, S0); w_local_get(b, S2); w_i32_const(b, 3); w_i32_shr_u(b); w_i32_add(b); w_i32_const(b, 2); w_i32_add(b); w_local_set(b, S0);
            w_else(b);
                w_local_get(b, S0); w_local_get(b, S1); w_call(b, rt.fn_json_str_utf16_len); w_i32_add(b); w_local_set(b, S0);
            w_end(b);
        w_end(b);
    w_else(b);
        w_is_num_local(b, T0);
        w_if(b, WT_VOID);
            w_local_get(b, T0); w_f64_reinterpret_i64(b); w_local_tee(b, F0);
            w_i32_trunc_sat_f64_s(b); w_local_tee(b, S1);
            w_f64_convert_i32_s(b); w_local_get(b, F0); w_f64_ne(b); w_br_if(b, bail_depth + 2);
            cg_emit_add_i32_digit_len(b, S1, S0, S2);
        w_else(b);
            w_local_get(b, T0); cg_primitive(b, rt, JS_TRUE); w_i64_eq(b);
            w_local_get(b, T0); cg_primitive(b, rt, JS_NULL); w_i64_eq(b); w_i32_or(b);
            w_if(b, WT_VOID);
                w_local_get(b, S0); w_i32_const(b, 4); w_i32_add(b); w_local_set(b, S0);
            w_else(b);
                w_local_get(b, T0); cg_primitive(b, rt, JS_FALSE); w_i64_eq(b);
                w_if(b, WT_VOID);
                    w_local_get(b, S0); w_i32_const(b, 5); w_i32_add(b); w_local_set(b, S0);
                w_else(b);
                    w_br(b, bail_depth + 4);
                w_end(b);
            w_end(b);
        w_end(b);
    w_end(b);
}

// Algebraic UTF-16 length projection for `IR_JSON_TRY (op.b == 1)`: computes exact `JSON.stringify(...).length`
// directly in `S0` with zero heap allocation, falling through to the slow tail before `IR_END` on bailout.
fn cg_emit_json_try_len(b: u8[>..]&, rt: const RtPlan&, m: const Model&, ir: const IrModule&,
                        op: IrOp, js_loc_base: i64, i32_opt_count: i64, i32_loc_map: const i64[:],
                        T0: i64, S0: i64, S1: i64, S2: i64, S3: i64, F0: i64) {
    let plan = ir.json_lits[op.a];
    if op.c > 0 { cg_primitive(b, rt, JS_FALSE); w_local_set(b, js_loc_base + (op.c - 1)); }
    w_block(b, WT_I64);
    if rt.g_intrinsic_dirty >= 0 && rt.fn_json_str_utf16_len >= 0 {
        w_global_get(b, rt.g_intrinsic_dirty); w_i32_eqz(b);
        w_if(b, WT_VOID);
            w_block(b, WT_VOID);
                var static_u16: i64 = 0;
                for j in plan.count + 1 {
                    static_u16 += opt_utf16_len(model_atom_bytes(m, ir.json_chunks[plan.chunk_start + j]));
                }
                w_i32_const(b, static_u16); w_local_set(b, S0);
                for j in plan.count {
                    let lloc = if plan.leaf_start >= 0 { ir.json_leaf_locs[plan.leaf_start + j] } else { plan.local_base + j };
                    if (plan.raw_len_mask & (1 << j)) != 0 {
                        // Leaf is a length-only SB i64 counter (or >= JS_UNDEF on bailout!).
                        w_local_get(b, js_loc_base + lloc); w_i64_const(b, JS_UNDEF); w_i64_ge_u(b); w_br_if(b, 0);
                        w_local_get(b, S0); w_local_get(b, js_loc_base + lloc); w_i32_wrap_i64(b); w_i32_add(b); w_local_set(b, S0);
                    } else if (plan.raw_mask & (1 << j)) != 0 {
                        // Raw SB buffer (may alias mutable `rt.str_scratch`!): bail out if JS_UNDEF,
                        // else compute exact UTF-16 length read-only via branchless 8-byte SWAR
                        // without mutating `[sb+4]` (`sb.cap`) or populating `g_utf16_string`!
                        w_local_get(b, js_loc_base + lloc); cg_primitive(b, rt, JS_UNDEF); w_i64_eq(b); w_br_if(b, 0);
                        w_local_get(b, js_loc_base + lloc); w_i32_wrap_i64(b); w_local_tee(b, S1);
                        w_i32_load(b, 0); w_local_tee(b, S2);
                        w_if(b, WT_VOID);
                            w_local_get(b, S1); w_i32_const(b, 8); w_i32_add(b); w_local_tee(b, S1);
                            w_local_get(b, S2); w_i32_add(b); w_local_set(b, S2);
                            // 8-byte SWAR loop (handles both all-ASCII and arbitrary mixed WTF-8 at 8 bytes/iter).
                            w_block(b, WT_VOID); w_loop(b, WT_VOID);
                                w_local_get(b, S1); w_i32_const(b, 8); w_i32_add(b); w_local_get(b, S2); w_i32_gt_u(b); w_br_if(b, 1);
                                w_local_get(b, S1); w_i64_load(b, 0); w_local_tee(b, T0);
                                w_i64_const(b, -9187201950435737472); w_i64_and(b); w_i64_eqz(b);
                                w_if(b, WT_VOID);
                                    w_local_get(b, S0); w_i32_const(b, 8); w_i32_add(b); w_local_set(b, S0);
                                w_else(b);
                                    // u16(8B) = 8 - popcnt(w & ~(w<<1) & 0x80...) + popcnt((w&(w<<1)) & ((w&(w<<1))<<2) & 0x80...)
                                    w_local_get(b, S0); w_i32_const(b, 8); w_i32_add(b);
                                    w_local_get(b, T0); w_local_get(b, T0); w_i64_const(b, 1); w_i64_shl(b);
                                    w_i64_const(b, -1); w_i64_xor(b); w_i64_and(b);
                                    w_i64_const(b, -9187201950435737472); w_i64_and(b);
                                    w_i64_popcnt(b); w_i32_wrap_i64(b); w_i32_sub(b);
                                    w_local_get(b, T0); w_local_get(b, T0); w_i64_const(b, 1); w_i64_shl(b);
                                    w_i64_and(b); w_local_tee(b, T0);
                                    w_local_get(b, T0); w_i64_const(b, 2); w_i64_shl(b); w_i64_and(b);
                                    w_i64_const(b, -9187201950435737472); w_i64_and(b);
                                    w_i64_popcnt(b); w_i32_wrap_i64(b); w_i32_add(b);
                                    w_local_set(b, S0);
                                w_end(b);
                                w_local_get(b, S1); w_i32_const(b, 8); w_i32_add(b); w_local_set(b, S1);
                                w_br(b, 0);
                            w_end(b); w_end(b);
                            w_block(b, WT_VOID); w_loop(b, WT_VOID);
                                w_local_get(b, S1); w_local_get(b, S2); w_i32_ge_u(b); w_br_if(b, 1);
                                w_local_get(b, S1); w_i32_load8_u(b, 0); w_local_tee(b, S3);
                                w_i32_const(b, 192); w_i32_and(b); w_i32_const(b, 128); w_i32_ne(b);
                                w_if(b, WT_VOID);
                                    w_local_get(b, S0); w_i32_const(b, 1); w_i32_add(b);
                                    w_local_get(b, S3); w_i32_const(b, 240); w_i32_ge_u(b); w_i32_add(b);
                                    w_local_set(b, S0);
                                w_end(b);
                                w_local_get(b, S1); w_i32_const(b, 1); w_i32_add(b); w_local_set(b, S1);
                                w_br(b, 0);
                            w_end(b); w_end(b);
                        w_end(b);
                    } else if (plan.sarr_mask & (1 << j)) != 0 {
                        let sbase = js_loc_base + lloc;
                        w_has_tag_local(b, sbase + 4, TAG_ARR); w_br_if(b, 0);
                        w_local_get(b, sbase + 4); w_i32_wrap_i64(b); w_local_set(b, S3);
                        w_local_get(b, S0); w_i32_const(b, 2); w_i32_add(b); w_local_set(b, S0);
                        w_local_get(b, S3); w_i32_const(b, 1); w_i32_gt_u(b);
                        w_if(b, WT_VOID);
                            w_local_get(b, S0); w_local_get(b, S3); w_i32_const(b, 1); w_i32_sub(b); w_i32_add(b); w_local_set(b, S0);
                        w_end(b);
                        for sk in 4 {
                            w_local_get(b, S3); w_i32_const(b, sk); w_i32_gt_u(b);
                            w_if(b, WT_VOID);
                                w_local_get(b, sbase + sk); w_local_set(b, T0);
                                w_has_tag_local(b, T0, TAG_STR); w_i32_eqz(b); w_br_if(b, 1);
                                w_local_get(b, T0); w_i32_wrap_i64(b); w_call(b, rt.fn_json_str_utf16_len);
                                w_local_get(b, S0); w_i32_add(b); w_local_set(b, S0);
                            w_end(b);
                        }
                    } else if (plan.trim_mask & (1 << j)) != 0 && plan.trim_flags_start >= 0 && rt.fn_json_trim_str_utf16_len >= 0 {
                        let fl = ir.json_leaf_locs[plan.trim_flags_start + j];
                        w_local_get(b, js_loc_base + fl); cg_primitive(b, rt, JS_TRUE); w_i64_eq(b);
                        w_if(b, WT_VOID);
                            w_local_get(b, js_loc_base + lloc); w_i32_wrap_i64(b);
                            w_call(b, rt.fn_json_trim_str_utf16_len); w_local_tee(b, S1);
                            w_i32_const(b, 0); w_i32_lt_s(b); w_br_if(b, 1);
                            w_local_get(b, S0); w_local_get(b, S1); w_i32_add(b); w_local_set(b, S0);
                        w_else(b);
                            cg_emit_json_try_len_leaf(b, rt, lloc, js_loc_base, 1, T0, S0, S1, S2, F0);
                        w_end(b);
                    } else if i32_opt_count > 0 && lloc < i32_loc_map.len && i32_loc_map[lloc] >= 0 {
                        cg_emit_add_i32_digit_len(b, i32_loc_map[lloc], S0, S2);
                    } else {
                        cg_emit_json_try_len_leaf(b, rt, lloc, js_loc_base, 0, T0, S0, S1, S2, F0);
                    }
                }
                if plan.raw_mask != 0 && rt.g_sb_busy >= 0 && rt.str_scratch > 0 {
                    for j in plan.count {
                        if (plan.raw_mask & (1 << j)) != 0 && (plan.raw_len_mask & (1 << j)) == 0 {
                            let lloc = if plan.leaf_start >= 0 { ir.json_leaf_locs[plan.leaf_start + j] } else { plan.local_base + j };
                            w_local_get(b, js_loc_base + lloc); w_i32_wrap_i64(b); w_i32_const(b, rt.str_scratch); w_i32_eq(b);
                            w_if(b, WT_VOID); w_i32_const(b, 0); w_global_set(b, rt.g_sb_busy); w_end(b);
                        }
                    }
                }
                if op.c > 0 { cg_primitive(b, rt, JS_TRUE); w_local_set(b, js_loc_base + (op.c - 1)); }
                w_local_get(b, S0); w_f64_convert_i32_u(b); w_i64_reinterpret_f64(b);
                w_br(b, 2);
            w_end(b);
            if plan.raw_mask != 0 && rt.g_sb_busy >= 0 && rt.str_scratch > 0 {
                for j in plan.count {
                    if (plan.raw_mask & (1 << j)) != 0 && (plan.raw_len_mask & (1 << j)) == 0 {
                        let lloc = if plan.leaf_start >= 0 { ir.json_leaf_locs[plan.leaf_start + j] } else { plan.local_base + j };
                        w_local_get(b, js_loc_base + lloc); w_i32_wrap_i64(b); w_i32_const(b, rt.str_scratch); w_i32_eq(b);
                        w_if(b, WT_VOID); w_i32_const(b, 0); w_global_set(b, rt.g_sb_busy); w_end(b);
                    }
                }
            }
        w_end(b);
    }
}

fn cg_emit_json_try(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&, ir: const IrModule&,
                    op: IrOp, is_gen: bool, js_loc_base: i64, i32_opt_count: i64, i32_loc_map: const i64[:],
                    T0: i64, T1: i64, T2: i64, S0: i64, S1: i64, S2: i64, S3: i64, S4: i64, F0: i64) {
    if op.b == 1 {
        cg_emit_json_try_len(b, rt, m, ir, op, js_loc_base, i32_opt_count, i32_loc_map, T0, S0, S1, S2, S3, F0);
        return;
    }
    let plan = ir.json_lits[op.a];
    w_block(b, WT_I64);
    if rt.g_intrinsic_dirty >= 0 && rt.fn_json_stream_val >= 0 && rt.json_scratch > 0 {
        w_global_get(b, rt.g_intrinsic_dirty); w_i32_eqz(b);
        w_if(b, WT_VOID);
            w_block(b, WT_VOID);
                // Zero-copy Direct-TLAB streaming when >= 512B remain in active TLAB!
                if !is_gen && rt.gc_idx > 0 {
                    w_global_get(b, rt.g_run_limit); w_global_get(b, rt.g_run_ptr); w_i32_sub(b); w_local_tee(b, S1);
                    w_i32_const(b, GC_BIN_MAX); w_i32_ge_u(b);
                    w_if(b, WT_VOID);
                        w_global_get(b, rt.g_run_ptr); w_i32_const(b, 8); w_i32_add(b); w_local_tee(b, S0);
                        w_i32_const(b, 0); w_i32_store(b, 0);
                        w_local_get(b, S0); w_i32_const(b, GC_BIN_MAX - 16); w_i32_store(b, 4);
                    w_else(b);
                        w_i32_const(b, rt.json_scratch); w_local_tee(b, S0); w_i32_const(b, 0); w_i32_store(b, 0);
                        w_local_get(b, S0); w_i32_const(b, JSON_SCRATCH_BYTES - 8); w_i32_store(b, 4);
                    w_end(b);
                } else {
                    w_i32_const(b, rt.json_scratch); w_local_tee(b, S0); w_i32_const(b, 0); w_i32_store(b, 0);
                    w_local_get(b, S0); w_i32_const(b, JSON_SCRATCH_BYTES - 8); w_i32_store(b, 4);
                }
                var total_max: i64 = 0;
                for j in plan.count + 1 {
                    total_max += model_atom_bytes(m, ir.json_chunks[plan.chunk_start + j]).len;
                }
                for j in plan.count {
                    if (plan.raw_mask & (1 << j)) != 0 {
                        // raw_mask ensures remaining tail capacity dynamically.
                    } else if (plan.sarr_mask & (1 << j)) != 0 {
                        total_max += 46;
                    } else {
                        total_max += 10;
                    }
                }
                let no_cap = total_max <= GC_BIN_MAX - 16;
                let cap_d: i64 = if no_cap { 0 } else { 1 };
                var rem_max = total_max;
                for j in plan.count + 1 {
                    let atom = ir.json_chunks[plan.chunk_start + j];
                    let bytes = model_atom_bytes(m, atom);
                    if bytes.len > 0 {
                        rem_max -= bytes.len;
                        w_local_get(b, S0); w_i32_load(b, 0); w_local_tee(b, S1);
                        w_i32_const(b, bytes.len); w_i32_add(b); w_local_set(b, S2);
                        if !no_cap {
                            w_local_get(b, S2); w_local_get(b, S0); w_i32_load(b, 4); w_i32_gt_u(b);
                            w_if(b, WT_VOID);
                                w_local_get(b, S0); w_local_get(b, S2); w_call(b, rt.fn_json_grow); w_local_set(b, S0);
                            w_end(b);
                        }
                        w_local_get(b, S0); w_local_get(b, S1); w_i32_add(b); w_local_set(b, S1);
                        var off: i64 = 0;
                        while off + 8 <= bytes.len {
                            var w: i64 = 0;
                            for k in 8 { w |= (bytes[off + k] as! i64) << (k * 8); }
                            w_local_get(b, S1); w_i64_const(b, w); w_i64_store(b, 8 + off);
                            off += 8;
                        }
                        while off + 4 <= bytes.len {
                            var w: i64 = 0;
                            for k in 4 { w |= (bytes[off + k] as! i64) << (k * 8); }
                            w_local_get(b, S1); w_i32_const(b, w); w_i32_store(b, 8 + off);
                            off += 4;
                        }
                        while off + 2 <= bytes.len {
                            let w: i64 = bytes[off] | ((bytes[off + 1] as! i64) << 8);
                            w_local_get(b, S1); w_i32_const(b, w); w_i32_store16(b, 8 + off);
                            off += 2;
                        }
                        while off < bytes.len {
                            w_local_get(b, S1); w_i32_const(b, bytes[off]); w_i32_store8(b, 8 + off);
                            off += 1;
                        }
                        w_local_get(b, S0); w_local_get(b, S2); w_i32_store(b, 0);
                    }
                    if j < plan.count {
                        let lloc = if plan.leaf_start >= 0 { ir.json_leaf_locs[plan.leaf_start + j] } else { plan.local_base + j };
                        if (plan.raw_mask & (1 << j)) != 0 {
                            // Leaf is an i64 SB pointer containing pre-serialized raw JSON bytes (or JS_UNDEF on bailout).
                            let tail_pad = if no_cap { rem_max } else { 0 };
                            w_local_get(b, js_loc_base + lloc); cg_primitive(b, rt, JS_UNDEF); w_i64_eq(b); w_br_if(b, 0);
                            w_local_get(b, js_loc_base + lloc); w_i32_wrap_i64(b); w_local_tee(b, S3);
                            w_i32_load(b, 0); w_local_set(b, S1); // raw_len
                            w_local_get(b, S0); w_i32_load(b, 0); w_local_tee(b, S2);
                            w_local_get(b, S1); w_i32_const(b, 7 + tail_pad); w_i32_add(b);
                            w_i32_add(b); w_local_get(b, S0); w_i32_load(b, 4); w_i32_gt_u(b);
                            w_if(b, WT_VOID);
                                w_local_get(b, S0); w_local_get(b, S2); w_local_get(b, S1); w_i32_add(b);
                                w_i32_const(b, 7 + tail_pad); w_i32_add(b);
                                w_call(b, rt.fn_json_grow); w_local_set(b, S0);
                            w_end(b);
                            w_local_get(b, S1);
                            w_if(b, WT_VOID);
                                w_local_get(b, S0); w_local_get(b, S2); w_local_get(b, S1); w_i32_add(b); w_i32_store(b, 0);
                                w_local_get(b, S0); w_i32_const(b, 8); w_i32_add(b); w_local_get(b, S2); w_i32_add(b);
                                w_local_get(b, S3); w_i32_const(b, 8); w_i32_add(b);
                                w_local_get(b, S1); w_memory_copy(b);
                            w_end(b);
                            if rt.g_sb_busy >= 0 && rt.str_scratch > 0 {
                                w_local_get(b, S3); w_i32_const(b, rt.str_scratch); w_i32_eq(b);
                                w_if(b, WT_VOID); w_i32_const(b, 0); w_global_set(b, rt.g_sb_busy); w_end(b);
                            }
                        } else if (plan.sarr_mask & (1 << j)) != 0 {
                            rem_max -= 46;
                            // Leaf is a 5-slot scalarized Array (`lloc` = sarr_base): stream directly without heap allocation!
                            let sbase = js_loc_base + lloc;
                            w_has_tag_local(b, sbase + 4, TAG_ARR);
                            w_if(b, WT_VOID);
                                w_local_get(b, S0); w_local_get(b, sbase + 4);
                                w_call(b, rt.fn_json_stream_val); w_local_tee(b, S0);
                                w_i32_eqz(b); w_br_if(b, 1);
                                if no_cap && rem_max > 0 {
                                    w_local_get(b, S0); w_i32_load(b, 0); w_i32_const(b, rem_max); w_i32_add(b); w_local_tee(b, S2);
                                    w_local_get(b, S0); w_i32_load(b, 4); w_i32_gt_u(b);
                                    w_if(b, WT_VOID);
                                        w_local_get(b, S0); w_local_get(b, S2); w_call(b, rt.fn_json_grow); w_local_set(b, S0);
                                    w_end(b);
                                }
                            w_else(b);
                                // Non-overflowed (len in 0..4): `[` + elements + `]`!
                                w_local_get(b, S0); w_i32_load(b, 0); w_local_set(b, S3);
                                if !no_cap {
                                    w_local_get(b, S3); w_i32_const(b, 46); w_i32_add(b); w_local_tee(b, S2);
                                    w_local_get(b, S0); w_i32_load(b, 4); w_i32_gt_u(b);
                                    w_if(b, WT_VOID);
                                        w_local_get(b, S0); w_local_get(b, S2); w_call(b, rt.fn_json_grow); w_local_set(b, S0);
                                    w_end(b);
                                }
                                w_local_get(b, S0); w_local_get(b, S3); w_i32_add(b); w_i32_const(b, 91); w_i32_store8(b, 8);
                                w_local_get(b, S0); w_local_get(b, S3); w_i32_const(b, 1); w_i32_add(b); w_i32_store(b, 0);
                                w_local_get(b, sbase + 4); w_i32_wrap_i64(b); w_local_set(b, S4);
                                for sk in 4 {
                                    w_local_get(b, S4); w_i32_const(b, sk); w_i32_gt_u(b);
                                    w_if(b, WT_VOID);
                                        if sk > 0 {
                                            w_local_get(b, S0); w_i32_load(b, 0); w_local_tee(b, S3);
                                            w_i32_const(b, 1); w_i32_add(b); w_local_set(b, S2);
                                            if !no_cap {
                                                w_local_get(b, S2); w_local_get(b, S0); w_i32_load(b, 4); w_i32_gt_u(b);
                                                w_if(b, WT_VOID);
                                                    w_local_get(b, S0); w_local_get(b, S2); w_call(b, rt.fn_json_grow); w_local_set(b, S0);
                                                w_end(b);
                                            }
                                            w_local_get(b, S0); w_local_get(b, S3); w_i32_add(b); w_i32_const(b, 44); w_i32_store8(b, 8);
                                            w_local_get(b, S0); w_local_get(b, S2); w_i32_store(b, 0);
                                        }
                                        w_local_get(b, sbase + sk); w_local_set(b, T0);
                                        w_block(b, WT_VOID);
                                            w_has_tag_local(b, T0, TAG_STR);
                                            w_if(b, WT_VOID);
                                                w_local_get(b, T0); w_i32_wrap_i64(b); w_local_tee(b, S1);
                                                w_i32_load(b, 0); w_local_tee(b, S2); w_i32_const(b, 8); w_i32_le_u(b);
                                                w_if(b, WT_VOID);
                                                    w_local_get(b, S0); w_i32_load(b, 0); w_local_set(b, S3);
                                                    if !no_cap {
                                                        w_local_get(b, S3); w_i32_const(b, 10); w_i32_add(b);
                                                        w_local_get(b, S0); w_i32_load(b, 4); w_i32_le_u(b);
                                                        w_if(b, WT_VOID);
                                                    }
                                                        w_local_get(b, S2); w_i32_eqz(b);
                                                        w_if(b, WT_VOID);
                                                            w_local_get(b, S0); w_local_get(b, S3); w_i32_add(b); w_i32_const(b, 0x2222); w_i32_store16(b, 8);
                                                            w_local_get(b, S0); w_local_get(b, S3); w_i32_const(b, 2); w_i32_add(b); w_i32_store(b, 0);
                                                            w_br(b, 3 + cap_d);
                                                        w_end(b);
                                                        w_local_get(b, S1); w_i64_load(b, 8); w_local_set(b, T1);
                                                        json_word_prefix(b, T1, T2, true); w_local_get(b, S2); w_i32_ge_u(b);
                                                        w_if(b, WT_VOID);
                                                            w_local_get(b, S0); w_local_get(b, S3); w_i32_add(b); w_local_tee(b, S1);
                                                            w_i32_const(b, 34); w_i32_store8(b, 8);
                                                            w_local_get(b, S1); w_local_get(b, T1); w_i64_store(b, 9);
                                                            w_local_get(b, S1); w_local_get(b, S2); w_i32_add(b); w_i32_const(b, 34); w_i32_store8(b, 9);
                                                            w_local_get(b, S0); w_local_get(b, S3); w_local_get(b, S2); w_i32_add(b); w_i32_const(b, 2); w_i32_add(b); w_i32_store(b, 0);
                                                            w_br(b, 3 + cap_d);
                                                        w_end(b);
                                                    if !no_cap { w_end(b); }
                                                w_end(b);
                                            w_end(b);
                                            w_local_get(b, S0); w_local_get(b, T0);
                                            w_call(b, rt.fn_json_stream_val); w_local_tee(b, S0);
                                            w_i32_eqz(b); w_br_if(b, 3);
                                            if no_cap {
                                                let need_after = rem_max + (3 - sk) * 11 + 1;
                                                w_local_get(b, S0); w_i32_load(b, 0); w_i32_const(b, need_after); w_i32_add(b); w_local_tee(b, S2);
                                                w_local_get(b, S0); w_i32_load(b, 4); w_i32_gt_u(b);
                                                w_if(b, WT_VOID);
                                                    w_local_get(b, S0); w_local_get(b, S2); w_call(b, rt.fn_json_grow); w_local_set(b, S0);
                                                w_end(b);
                                            }
                                        w_end(b);
                                    w_end(b);
                                }
                                w_local_get(b, S0); w_i32_load(b, 0); w_local_tee(b, S3);
                                w_i32_const(b, 1); w_i32_add(b); w_local_set(b, S2);
                                if !no_cap {
                                    w_local_get(b, S2); w_local_get(b, S0); w_i32_load(b, 4); w_i32_gt_u(b);
                                    w_if(b, WT_VOID);
                                        w_local_get(b, S0); w_local_get(b, S2); w_call(b, rt.fn_json_grow); w_local_set(b, S0);
                                    w_end(b);
                                }
                                w_local_get(b, S0); w_local_get(b, S3); w_i32_add(b); w_i32_const(b, 93); w_i32_store8(b, 8);
                                w_local_get(b, S0); w_local_get(b, S2); w_i32_store(b, 0);
                            w_end(b);
                        } else if i32_opt_count > 0 && lloc < i32_loc_map.len && i32_loc_map[lloc] >= 0 {
                            rem_max -= 10;
                            // Proven native `i32` leaf (e.g. `total`, `returned`): zero-tag branchless decimal write!
                            let i32_l = i32_loc_map[lloc];
                            w_block(b, WT_VOID);
                                w_local_get(b, i32_l); w_i32_const(b, 100); w_i32_lt_u(b);
                                if !no_cap {
                                    w_local_get(b, S0); w_i32_load(b, 0); w_local_tee(b, S3);
                                    w_i32_const(b, 2); w_i32_add(b); w_local_get(b, S0); w_i32_load(b, 4); w_i32_le_u(b); w_i32_and(b);
                                }
                                w_if(b, WT_VOID);
                                    if no_cap { w_local_get(b, S0); w_i32_load(b, 0); w_local_set(b, S3); }
                                    cg_emit_sb_u100(b, S0, S3, i32_l, S2);
                                    w_br(b, 1);
                                w_end(b);
                                if rt.fn_sb_write_u32 >= 0 {
                                    w_local_get(b, S0); w_local_get(b, i32_l);
                                    w_call(b, rt.fn_sb_write_u32); w_local_set(b, S0);
                                } else {
                                    w_local_get(b, S0); w_local_get(b, i32_l); w_f64_convert_i32_s(b); w_i64_reinterpret_f64(b);
                                    w_call(b, rt.fn_json_stream_val); w_local_tee(b, S0);
                                    w_i32_eqz(b); w_br_if(b, 1);
                                }
                                if no_cap && rem_max > 0 {
                                    w_local_get(b, S0); w_i32_load(b, 0); w_i32_const(b, rem_max); w_i32_add(b); w_local_tee(b, S2);
                                    w_local_get(b, S0); w_i32_load(b, 4); w_i32_gt_u(b);
                                    w_if(b, WT_VOID);
                                        w_local_get(b, S0); w_local_get(b, S2); w_call(b, rt.fn_json_grow); w_local_set(b, S0);
                                    w_end(b);
                                }
                            w_end(b);
                        } else {
                            rem_max -= 10;
                            // Compact inline fast scalar JSON streaming for clean strings (any length via STR_FLAG_JSON_CLEAN!), bools, and 0..99 ints!
                            w_local_get(b, js_loc_base + lloc); w_local_set(b, T0);
                            w_block(b, WT_VOID);
                                w_has_tag_local(b, T0, TAG_STR);
                                w_if(b, WT_VOID);
                                    w_local_get(b, T0); w_i32_wrap_i64(b); w_local_tee(b, S1);
                                    w_i32_load(b, 0); w_local_set(b, S2);
                                    w_local_get(b, S1); w_i32_load(b, 4); w_i32_const(b, STR_FLAG_JSON_CLEAN); w_i32_and(b);
                                    w_if(b, WT_VOID);
                                        w_local_get(b, S0); w_i32_load(b, 0); w_local_set(b, S3);
                                        w_local_get(b, S2); w_i32_const(b, 8); w_i32_le_u(b);
                                        w_if(b, WT_VOID);
                                            if !no_cap {
                                                w_local_get(b, S3); w_i32_const(b, 10); w_i32_add(b);
                                                w_local_get(b, S0); w_i32_load(b, 4); w_i32_le_u(b);
                                                w_if(b, WT_VOID);
                                            }
                                                w_local_get(b, S2); w_i32_eqz(b);
                                                w_if(b, WT_VOID);
                                                    w_local_get(b, S0); w_local_get(b, S3); w_i32_add(b); w_i32_const(b, 0x2222); w_i32_store16(b, 8);
                                                    w_local_get(b, S0); w_local_get(b, S3); w_i32_const(b, 2); w_i32_add(b); w_i32_store(b, 0);
                                                    w_br(b, 4 + cap_d);
                                                w_end(b);
                                                w_local_get(b, S0); w_local_get(b, S3); w_i32_add(b); w_local_tee(b, S4);
                                                w_i32_const(b, 34); w_i32_store8(b, 8);
                                                w_local_get(b, S4); w_local_get(b, S1); w_i64_load(b, 8); w_i64_store(b, 9);
                                                w_local_get(b, S4); w_local_get(b, S2); w_i32_add(b); w_i32_const(b, 34); w_i32_store8(b, 9);
                                                w_local_get(b, S0); w_local_get(b, S3); w_local_get(b, S2); w_i32_add(b); w_i32_const(b, 2); w_i32_add(b); w_i32_store(b, 0);
                                                w_br(b, 3 + cap_d);
                                            if !no_cap { w_end(b); }
                                        w_else(b);
                                            let slack = 2 + (if no_cap { rem_max } else { 0 });
                                            w_local_get(b, S3); w_local_get(b, S2); w_i32_add(b); w_i32_const(b, slack); w_i32_add(b);
                                            w_local_get(b, S0); w_i32_load(b, 4); w_i32_le_u(b);
                                            w_if(b, WT_VOID);
                                                w_local_get(b, S0); w_local_get(b, S3); w_i32_add(b); w_local_tee(b, S4);
                                                w_i32_const(b, 34); w_i32_store8(b, 8);
                                                w_local_get(b, S4); w_i32_const(b, 9); w_i32_add(b);
                                                w_local_get(b, S1); w_i32_const(b, 8); w_i32_add(b);
                                                w_local_get(b, S2); w_memory_copy(b);
                                                w_local_get(b, S4); w_local_get(b, S2); w_i32_add(b); w_i32_const(b, 34); w_i32_store8(b, 9);
                                                w_local_get(b, S0); w_local_get(b, S3); w_local_get(b, S2); w_i32_add(b); w_i32_const(b, 2); w_i32_add(b); w_i32_store(b, 0);
                                                w_br(b, 4);
                                            w_end(b);
                                        w_end(b);
                                    w_else(b);
                                        w_local_get(b, S2); w_i32_const(b, 8); w_i32_le_u(b);
                                        w_if(b, WT_VOID);
                                            w_local_get(b, S0); w_i32_load(b, 0); w_local_set(b, S3);
                                            if !no_cap {
                                                w_local_get(b, S3); w_i32_const(b, 10); w_i32_add(b);
                                                w_local_get(b, S0); w_i32_load(b, 4); w_i32_le_u(b);
                                                w_if(b, WT_VOID);
                                            }
                                                w_local_get(b, S2); w_i32_eqz(b);
                                                w_if(b, WT_VOID);
                                                    w_local_get(b, S0); w_local_get(b, S3); w_i32_add(b); w_i32_const(b, 0x2222); w_i32_store16(b, 8);
                                                    w_local_get(b, S0); w_local_get(b, S3); w_i32_const(b, 2); w_i32_add(b); w_i32_store(b, 0);
                                                    w_br(b, 4 + cap_d);
                                                w_end(b);
                                                w_local_get(b, S1); w_i64_load(b, 8); w_local_set(b, T1);
                                                json_word_prefix(b, T1, T2, true); w_local_get(b, S2); w_i32_ge_u(b);
                                                w_if(b, WT_VOID);
                                                    w_local_get(b, S0); w_local_get(b, S3); w_i32_add(b); w_local_tee(b, S1);
                                                    w_i32_const(b, 34); w_i32_store8(b, 8);
                                                    w_local_get(b, S1); w_local_get(b, T1); w_i64_store(b, 9);
                                                    w_local_get(b, S1); w_local_get(b, S2); w_i32_add(b); w_i32_const(b, 34); w_i32_store8(b, 9);
                                                    w_local_get(b, S0); w_local_get(b, S3); w_local_get(b, S2); w_i32_add(b); w_i32_const(b, 2); w_i32_add(b); w_i32_store(b, 0);
                                                    w_br(b, 4 + cap_d);
                                                w_end(b);
                                            if !no_cap { w_end(b); }
                                        w_end(b);
                                    w_end(b);
                                w_else(b);
                                    w_is_num_local(b, T0);
                                    w_if(b, WT_VOID);
                                        w_local_get(b, T0); w_f64_reinterpret_i64(b); w_local_tee(b, F0);
                                        w_i32_trunc_sat_f64_s(b); w_local_tee(b, S1);
                                        w_f64_convert_i32_s(b); w_local_get(b, F0); w_f64_eq(b);
                                        w_if(b, WT_VOID);
                                            w_local_get(b, S1); w_i32_const(b, 100); w_i32_lt_u(b);
                                            if !no_cap {
                                                w_local_get(b, S0); w_i32_load(b, 0); w_local_tee(b, S3);
                                                w_i32_const(b, 2); w_i32_add(b); w_local_get(b, S0); w_i32_load(b, 4); w_i32_le_u(b); w_i32_and(b);
                                            }
                                            w_if(b, WT_VOID);
                                                if no_cap { w_local_get(b, S0); w_i32_load(b, 0); w_local_set(b, S3); }
                                                cg_emit_sb_u100(b, S0, S3, S1, S2);
                                                w_br(b, 4);
                                            w_end(b);
                                            if rt.fn_sb_write_u32 >= 0 {
                                                w_local_get(b, S0); w_local_get(b, S1);
                                                w_call(b, rt.fn_sb_write_u32); w_local_set(b, S0);
                                                if no_cap && rem_max > 0 {
                                                    w_local_get(b, S0); w_i32_load(b, 0); w_i32_const(b, rem_max); w_i32_add(b); w_local_tee(b, S2);
                                                    w_local_get(b, S0); w_i32_load(b, 4); w_i32_gt_u(b);
                                                    w_if(b, WT_VOID);
                                                        w_local_get(b, S0); w_local_get(b, S2); w_call(b, rt.fn_json_grow); w_local_set(b, S0);
                                                    w_end(b);
                                                }
                                                w_br(b, 3);
                                            }
                                        w_end(b);
                                    w_else(b);
                                        w_local_get(b, T0); cg_primitive(b, rt, JS_TRUE); w_i64_eq(b);
                                        w_if(b, WT_VOID);
                                            w_local_get(b, S0); w_i32_load(b, 0); w_local_set(b, S3);
                                            if !no_cap {
                                                w_local_get(b, S3); w_i32_const(b, 4); w_i32_add(b);
                                                w_local_get(b, S0); w_i32_load(b, 4); w_i32_le_u(b);
                                                w_if(b, WT_VOID);
                                            }
                                                w_local_get(b, S0); w_local_get(b, S3); w_i32_add(b); w_i32_const(b, 0x65757274); w_i32_store(b, 8);
                                                w_local_get(b, S0); w_local_get(b, S3); w_i32_const(b, 4); w_i32_add(b); w_i32_store(b, 0);
                                                w_br(b, 3 + cap_d);
                                            if !no_cap { w_end(b); }
                                        w_else(b);
                                            w_local_get(b, T0); cg_primitive(b, rt, JS_FALSE); w_i64_eq(b);
                                            w_if(b, WT_VOID);
                                                w_local_get(b, S0); w_i32_load(b, 0); w_local_set(b, S3);
                                                if !no_cap {
                                                    w_local_get(b, S3); w_i32_const(b, 5); w_i32_add(b);
                                                    w_local_get(b, S0); w_i32_load(b, 4); w_i32_le_u(b);
                                                    w_if(b, WT_VOID);
                                                }
                                                    w_local_get(b, S0); w_local_get(b, S3); w_i32_add(b); w_local_tee(b, S2);
                                                    w_i32_const(b, 0x736c6166); w_i32_store(b, 8);
                                                    w_local_get(b, S2); w_i32_const(b, 'e'); w_i32_store8(b, 12);
                                                    w_local_get(b, S0); w_local_get(b, S3); w_i32_const(b, 5); w_i32_add(b); w_i32_store(b, 0);
                                                    w_br(b, 4 + cap_d);
                                                if !no_cap { w_end(b); }
                                            w_end(b);
                                        w_end(b);
                                    w_end(b);
                                w_end(b);
                                w_local_get(b, S0); w_local_get(b, T0);
                                w_call(b, rt.fn_json_stream_val); w_local_tee(b, S0);
                                w_i32_eqz(b); w_br_if(b, 1);
                                if no_cap && rem_max > 0 {
                                    w_local_get(b, S0); w_i32_load(b, 0); w_i32_const(b, rem_max); w_i32_add(b); w_local_tee(b, S2);
                                    w_local_get(b, S0); w_i32_load(b, 4); w_i32_gt_u(b);
                                    w_if(b, WT_VOID);
                                        w_local_get(b, S0); w_local_get(b, S2); w_call(b, rt.fn_json_grow); w_local_set(b, S0);
                                    w_end(b);
                                }
                            w_end(b);
                        }
                    }
                }
                if !is_gen && rt.gc_idx > 0 {
                    w_local_get(b, S0); w_global_get(b, rt.g_run_ptr); w_i32_const(b, 8); w_i32_add(b); w_i32_eq(b);
                    w_if(b, WT_I64);
                        w_local_get(b, S0); w_i32_load(b, 0); w_local_tee(b, S2); w_i32_eqz(b);
                        w_if(b, WT_I64);
                            if rt.g_run_dirty >= 0 { w_i32_const(b, 1); w_global_set(b, rt.g_run_dirty); }
                            w_push_static_str_atom(b, wm, rt, m, ATOM_EMPTY);
                        w_else(b);
                            w_global_get(b, rt.g_run_ptr); w_local_set(b, S1);
                            w_local_get(b, S2); w_i32_const(b, 23); w_i32_add(b); w_i32_const(b, -8); w_i32_and(b); w_local_set(b, S2);
                            w_local_get(b, S1); w_local_get(b, S2); w_i32_add(b); w_local_tee(b, S3); w_global_set(b, rt.g_run_ptr);
                            // Clear any possible 8..10B speculative SWAR/decimal overshoot past S1+S2 into next block payload!
                            w_local_get(b, S3); w_i64_const(b, 0); w_i64_store(b, 8);
                            w_local_get(b, S1); w_local_get(b, S2); w_i64_extend_i32_u(b); w_i64_store(b, 0);
                            w_local_get(b, S0); w_i32_const(b, 0); w_i32_store(b, 4);
                            w_gc_idx_range(b, rt, S1, S2, S3, S4);
                            w_local_get(b, S0); w_i64_extend_i32_u(b); w_i64_const(b, TAG_STR); w_i64_or(b);
                        w_end(b);
                    w_else(b);
                        w_local_get(b, S0); w_i32_const(b, rt.json_scratch); w_i32_eq(b);
                        w_if(b, WT_I64);
                            w_i32_const(b, rt.json_scratch + 8);
                            w_i32_const(b, rt.json_scratch); w_i32_load(b, 0);
                            w_call(b, rt.fn_str_alloc);
                        w_else(b);
                            w_local_get(b, S0); w_i32_const(b, 0); w_i32_store(b, 4);
                            w_local_get(b, S0); w_i64_extend_i32_u(b); w_i64_const(b, TAG_STR); w_i64_or(b);
                        w_end(b);
                    w_end(b);
                } else {
                    w_local_get(b, S0); w_i32_const(b, rt.json_scratch); w_i32_eq(b);
                    w_if(b, WT_I64);
                        w_i32_const(b, rt.json_scratch + 8);
                        w_i32_const(b, rt.json_scratch); w_i32_load(b, 0);
                        w_call(b, rt.fn_str_alloc);
                    w_else(b);
                        w_local_get(b, S0); w_i32_const(b, 0); w_i32_store(b, 4);
                        w_local_get(b, S0); w_i64_extend_i32_u(b); w_i64_const(b, TAG_STR); w_i64_or(b);
                    w_end(b);
                }
                w_br(b, 2);
            w_end(b);
            if !is_gen && rt.gc_idx > 0 && rt.g_run_dirty >= 0 {
                // Bailout after speculative writes into g_run_ptr + 8: mark current TLAB run dirty.
                w_i32_const(b, 1); w_global_set(b, rt.g_run_dirty);
            }
            if plan.raw_mask != 0 && rt.g_sb_busy >= 0 && rt.str_scratch > 0 {
                for j in plan.count {
                    if (plan.raw_mask & (1 << j)) != 0 {
                        let lloc = if plan.leaf_start >= 0 { ir.json_leaf_locs[plan.leaf_start + j] } else { plan.local_base + j };
                        w_local_get(b, js_loc_base + lloc); w_i32_wrap_i64(b); w_i32_const(b, rt.str_scratch); w_i32_eq(b);
                        w_if(b, WT_VOID); w_i32_const(b, 0); w_global_set(b, rt.g_sb_busy); w_end(b);
                    }
                }
            }
        w_end(b);
    }
}

fn cg_emit_sb_push_val(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&, ir: const IrModule&, op: IrOp, js_loc_base: i64,
                       T0: i64, T1: i64, T2: i64, S0: i64, S1: i64, S2: i64, S3: i64, S4: i64, F0: i64) {
    w_local_set(b, T0);
    if op.b >= 10 {
        // Length-only SB mode (`op.b`: 10=join, 11=add, 13=json_stream, 14=String(v), 15=trim(s)): accumulate UTF-16 length in `js_loc_base + op.a`.
        let sb_w = js_loc_base + op.a;
        if op.b == 13 {
            // Raw JSON stream length-only: if already bailed out (>= JS_UNDEF), skip.
            w_local_get(b, sb_w); w_i64_const(b, JS_UNDEF); w_i64_lt_u(b);
            w_if(b, WT_VOID);
                w_i32_const(b, 0); w_local_set(b, S0);
                w_has_tag_local(b, T0, TAG_STR);
                w_if(b, WT_VOID);
                    w_local_get(b, T0); w_i32_wrap_i64(b); w_local_tee(b, S1);
                    w_i32_load(b, 4); w_local_tee(b, S2);
                    w_i32_const(b, STR_FLAG_ASCII | STR_FLAG_JSON_CLEAN); w_i32_and(b);
                    w_i32_const(b, STR_FLAG_ASCII | STR_FLAG_JSON_CLEAN); w_i32_eq(b);
                    w_if(b, WT_VOID);
                        w_local_get(b, S1); w_i32_load(b, 0); w_i32_const(b, 2); w_i32_add(b); w_local_set(b, S0);
                    w_else(b);
                        w_local_get(b, S2); w_i32_const(b, STR_FLAG_UTF16_LEN | STR_FLAG_JSON_CLEAN); w_i32_and(b);
                        w_i32_const(b, STR_FLAG_UTF16_LEN | STR_FLAG_JSON_CLEAN); w_i32_eq(b);
                        w_if(b, WT_VOID);
                            w_local_get(b, S2); w_i32_const(b, 3); w_i32_shr_u(b); w_i32_const(b, 2); w_i32_add(b); w_local_set(b, S0);
                        w_else(b);
                            w_local_get(b, S1); w_call(b, rt.fn_json_str_utf16_len); w_local_set(b, S0);
                        w_end(b);
                    w_end(b);
                    w_local_get(b, sb_w); w_local_get(b, S0); w_i64_extend_i32_u(b); w_i64_add(b); w_local_set(b, sb_w);
                w_else(b);
                    w_is_num_local(b, T0);
                    w_if(b, WT_VOID);
                        w_local_get(b, T0); w_f64_reinterpret_i64(b); w_local_tee(b, F0);
                        w_i32_trunc_sat_f64_s(b); w_local_tee(b, S1);
                        w_f64_convert_i32_s(b); w_local_get(b, F0); w_f64_eq(b);
                        w_if(b, WT_VOID);
                            cg_emit_add_i32_digit_len(b, S1, S0, S2);
                            w_local_get(b, sb_w); w_local_get(b, S0); w_i64_extend_i32_u(b); w_i64_add(b); w_local_set(b, sb_w);
                        w_else(b);
                            cg_primitive(b, rt, JS_UNDEF); w_local_set(b, sb_w);
                        w_end(b);
                    w_else(b);
                        w_local_get(b, T0); cg_primitive(b, rt, JS_TRUE); w_i64_eq(b);
                        w_local_get(b, T0); cg_primitive(b, rt, JS_NULL); w_i64_eq(b); w_i32_or(b);
                        w_if(b, WT_VOID);
                            w_local_get(b, sb_w); w_i64_const(b, 4); w_i64_add(b); w_local_set(b, sb_w);
                        w_else(b);
                            w_local_get(b, T0); cg_primitive(b, rt, JS_FALSE); w_i64_eq(b);
                            w_if(b, WT_VOID);
                                w_local_get(b, sb_w); w_i64_const(b, 5); w_i64_add(b); w_local_set(b, sb_w);
                            w_else(b);
                                cg_primitive(b, rt, JS_UNDEF); w_local_set(b, sb_w);
                            w_end(b);
                        w_end(b);
                    w_end(b);
                w_end(b);
            w_end(b);
        } else if op.b == 15 {
            // Mode 15: UTF-16 length of clean `trim(TAG_STR)` (zero allocation on ASCII/Latin-1/UTF-8; exact BI_STR_TRIM fallback on exotic Unicode whitespace!).
            w_local_get(b, T0); w_i32_wrap_i64(b); w_call(b, rt.fn_str_trim_utf16_len); w_local_tee(b, S1);
            w_i32_const(b, 0); w_i32_ge_s(b);
            w_if(b, WT_VOID);
                w_local_get(b, sb_w); w_local_get(b, S1); w_i64_extend_i32_u(b); w_i64_add(b); w_local_set(b, sb_w);
            w_else(b);
                cg_builtin_fallback(b, rt, BI_STR_TRIM, T0, -1, -1, 0, S0, T2);
                w_i32_wrap_i64(b); w_i32_const(b, -1); w_call(b, rt.fn_utf16_at);
                w_i64_extend_i32_u(b); w_local_get(b, sb_w); w_i64_add(b); w_local_set(b, sb_w);
            w_end(b);
        } else if op.b == 14 {
            // Mode 14: UTF-16 length of clean `String(v)` where `!is_objlike(v)` (exact semantics for undefined/null/bool/i32/str/Symbol/BigInt/float!).
            w_block(b, WT_VOID);
                w_has_tag_local(b, T0, TAG_STR);
                w_if(b, WT_VOID);
                    w_local_get(b, T0); w_i32_wrap_i64(b); w_local_tee(b, S1);
                    w_i32_load(b, 4); w_local_tee(b, S2); w_i32_const(b, STR_FLAG_ASCII); w_i32_and(b);
                    w_if(b, WT_I32);
                        w_local_get(b, S1); w_i32_load(b, 0);
                    w_else(b);
                        w_local_get(b, S2); w_i32_const(b, STR_FLAG_UTF16_LEN); w_i32_and(b);
                        w_if(b, WT_I32);
                            w_local_get(b, S2); w_i32_const(b, 3); w_i32_shr_u(b);
                        w_else(b);
                            w_local_get(b, S1); w_i32_const(b, -1); w_call(b, rt.fn_utf16_at);
                        w_end(b);
                    w_end(b);
                    w_i64_extend_i32_u(b); w_local_get(b, sb_w); w_i64_add(b); w_local_set(b, sb_w);
                    w_br(b, 1);
                w_end(b);
                w_is_num_local(b, T0);
                w_if(b, WT_VOID);
                    w_local_get(b, T0); w_f64_reinterpret_i64(b); w_local_tee(b, F0);
                    w_i32_trunc_sat_f64_s(b); w_local_tee(b, S1);
                    w_f64_convert_i32_s(b); w_local_get(b, F0); w_f64_eq(b);
                    w_if(b, WT_VOID);
                        w_i32_const(b, 0); w_local_set(b, S0);
                        cg_emit_add_i32_digit_len(b, S1, S0, S2);
                        w_local_get(b, sb_w); w_local_get(b, S0); w_i64_extend_i32_u(b); w_i64_add(b); w_local_set(b, sb_w);
                        w_br(b, 2);
                    w_end(b);
                w_end(b);
                w_local_get(b, T0); cg_primitive(b, rt, JS_TRUE); w_i64_eq(b);
                w_local_get(b, T0); cg_primitive(b, rt, JS_NULL); w_i64_eq(b); w_i32_or(b);
                w_if(b, WT_VOID);
                    w_local_get(b, sb_w); w_i64_const(b, 4); w_i64_add(b); w_local_set(b, sb_w);
                    w_br(b, 1);
                w_end(b);
                w_local_get(b, T0); cg_primitive(b, rt, JS_FALSE); w_i64_eq(b);
                w_if(b, WT_VOID);
                    w_local_get(b, sb_w); w_i64_const(b, 5); w_i64_add(b); w_local_set(b, sb_w);
                    w_br(b, 1);
                w_end(b);
                w_local_get(b, T0); cg_primitive(b, rt, JS_UNDEF); w_i64_eq(b);
                w_if(b, WT_VOID);
                    w_local_get(b, sb_w); w_i64_const(b, 9); w_i64_add(b); w_local_set(b, sb_w);
                    w_br(b, 1);
                w_end(b);
                cg_builtin_fallback(b, rt, BI_STR_CTOR, -1, T0, -1, 1, S0, T2);
                w_i32_wrap_i64(b); w_i32_const(b, -1); w_call(b, rt.fn_utf16_at);
                w_i64_extend_i32_u(b); w_local_get(b, sb_w); w_i64_add(b); w_local_set(b, sb_w);
            w_end(b);
        } else {
            // Mode 10 (join) or 11 (add) length-only:
            w_block(b, WT_VOID);
                if op.b == 10 {
                    w_local_get(b, T0); cg_primitive(b, rt, JS_UNDEF); w_i64_eq(b);
                    w_local_get(b, T0); cg_primitive(b, rt, JS_NULL); w_i64_eq(b); w_i32_or(b);
                    w_br_if(b, 0);
                }
                w_has_tag_local(b, T0, TAG_STR);
                w_if(b, WT_VOID);
                    w_local_get(b, T0); w_i32_wrap_i64(b); w_local_tee(b, S1);
                    w_i32_load(b, 4); w_local_tee(b, S2); w_i32_const(b, STR_FLAG_ASCII); w_i32_and(b);
                    w_if(b, WT_I32);
                        w_local_get(b, S1); w_i32_load(b, 0);
                    w_else(b);
                        w_local_get(b, S2); w_i32_const(b, STR_FLAG_UTF16_LEN); w_i32_and(b);
                        w_if(b, WT_I32);
                            w_local_get(b, S2); w_i32_const(b, 3); w_i32_shr_u(b);
                        w_else(b);
                            w_local_get(b, S1); w_i32_const(b, -1); w_call(b, rt.fn_utf16_at);
                        w_end(b);
                    w_end(b);
                    w_i64_extend_i32_u(b); w_local_get(b, sb_w); w_i64_add(b); w_local_set(b, sb_w);
                    w_br(b, 1);
                w_end(b);
                w_is_num_local(b, T0);
                w_if(b, WT_VOID);
                    w_local_get(b, T0); w_f64_reinterpret_i64(b); w_local_tee(b, F0);
                    w_i32_trunc_sat_f64_s(b); w_local_tee(b, S1);
                    w_f64_convert_i32_s(b); w_local_get(b, F0); w_f64_eq(b);
                    w_if(b, WT_VOID);
                        w_i32_const(b, 0); w_local_set(b, S0);
                        cg_emit_add_i32_digit_len(b, S1, S0, S2);
                        w_local_get(b, sb_w); w_local_get(b, S0); w_i64_extend_i32_u(b); w_i64_add(b); w_local_set(b, sb_w);
                        w_br(b, 2);
                    w_end(b);
                w_end(b);
                if op.b == 11 {
                    w_is_objlike_local(b, T0);
                    w_if(b, WT_VOID);
                        w_local_get(b, T0); w_i32_const(b, 0); w_call(b, rt.fn_to_prim); w_local_set(b, T0);
                    w_end(b);
                }
                w_has_tag_local(b, T0, TAG_SYM);
                w_if(b, WT_VOID);
                    w_type_error(b, wm, rt, m, "Cannot convert a Symbol value to a string");
                w_end(b);
                w_local_get(b, T0); w_call(b, rt.fn_to_str); w_i32_wrap_i64(b);
                w_i32_const(b, -1); w_call(b, rt.fn_utf16_at);
                w_i64_extend_i32_u(b); w_local_get(b, sb_w); w_i64_add(b); w_local_set(b, sb_w);
            w_end(b);
        }
        return;
    }
    if op.b == 3 {
        // Stream JS value as JSON directly into sb_loc (compact inline fast path: 0..8B clean strings, bools, 0..99 ints!).
        w_local_get(b, js_loc_base + op.a); cg_primitive(b, rt, JS_UNDEF); w_i64_ne(b);
        w_if(b, WT_VOID);
            w_local_get(b, js_loc_base + op.a); w_i32_wrap_i64(b); w_local_set(b, S0);
            w_block(b, WT_VOID);
                w_has_tag_local(b, T0, TAG_STR);
                w_if(b, WT_VOID);
                    w_local_get(b, T0); w_i32_wrap_i64(b); w_local_tee(b, S1);
                    w_i32_load(b, 0); w_local_set(b, S2);
                    w_local_get(b, S1); w_i32_load(b, 4); w_i32_const(b, STR_FLAG_JSON_CLEAN); w_i32_and(b);
                    w_if(b, WT_VOID);
                        w_local_get(b, S0); w_i32_load(b, 0); w_local_set(b, S3);
                        w_local_get(b, S2); w_i32_const(b, 8); w_i32_le_u(b);
                        w_if(b, WT_VOID);
                            w_local_get(b, S3); w_i32_const(b, 10); w_i32_add(b);
                            w_local_get(b, S0); w_i32_load(b, 4); w_i32_le_u(b);
                            w_if(b, WT_VOID);
                                w_local_get(b, S2); w_i32_eqz(b);
                                w_if(b, WT_VOID);
                                    w_local_get(b, S0); w_local_get(b, S3); w_i32_add(b); w_i32_const(b, 0x2222); w_i32_store16(b, 8);
                                    w_local_get(b, S0); w_local_get(b, S3); w_i32_const(b, 2); w_i32_add(b); w_i32_store(b, 0);
                                    w_br(b, 5);
                                w_end(b);
                                w_local_get(b, S0); w_local_get(b, S3); w_i32_add(b); w_local_tee(b, S4);
                                w_i32_const(b, 34); w_i32_store8(b, 8);
                                w_local_get(b, S4); w_local_get(b, S1); w_i64_load(b, 8); w_i64_store(b, 9);
                                w_local_get(b, S4); w_local_get(b, S2); w_i32_add(b); w_i32_const(b, 34); w_i32_store8(b, 9);
                                w_local_get(b, S0); w_local_get(b, S3); w_local_get(b, S2); w_i32_add(b); w_i32_const(b, 2); w_i32_add(b); w_i32_store(b, 0);
                                w_br(b, 4);
                            w_end(b);
                        w_else(b);
                            w_local_get(b, S3); w_local_get(b, S2); w_i32_add(b); w_i32_const(b, 2); w_i32_add(b);
                            w_local_get(b, S0); w_i32_load(b, 4); w_i32_le_u(b);
                            w_if(b, WT_VOID);
                                w_local_get(b, S0); w_local_get(b, S3); w_i32_add(b); w_local_tee(b, S4);
                                w_i32_const(b, 34); w_i32_store8(b, 8);
                                w_local_get(b, S4); w_i32_const(b, 9); w_i32_add(b);
                                w_local_get(b, S1); w_i32_const(b, 8); w_i32_add(b);
                                w_local_get(b, S2); w_memory_copy(b);
                                w_local_get(b, S4); w_local_get(b, S2); w_i32_add(b); w_i32_const(b, 34); w_i32_store8(b, 9);
                                w_local_get(b, S0); w_local_get(b, S3); w_local_get(b, S2); w_i32_add(b); w_i32_const(b, 2); w_i32_add(b); w_i32_store(b, 0);
                                w_br(b, 4);
                            w_end(b);
                        w_end(b);
                    w_else(b);
                        w_local_get(b, S2); w_i32_const(b, 8); w_i32_le_u(b);
                        w_if(b, WT_VOID);
                            w_local_get(b, S0); w_i32_load(b, 0); w_local_tee(b, S3);
                            w_i32_const(b, 10); w_i32_add(b); w_local_get(b, S0); w_i32_load(b, 4); w_i32_le_u(b);
                            w_if(b, WT_VOID);
                                w_local_get(b, S2); w_i32_eqz(b);
                                w_if(b, WT_VOID);
                                    w_local_get(b, S0); w_local_get(b, S3); w_i32_add(b); w_i32_const(b, 0x2222); w_i32_store16(b, 8);
                                    w_local_get(b, S0); w_local_get(b, S3); w_i32_const(b, 2); w_i32_add(b); w_i32_store(b, 0);
                                    w_br(b, 5);
                                w_end(b);
                                w_local_get(b, S1); w_i64_load(b, 8); w_local_set(b, T1);
                                json_word_prefix(b, T1, T2, true); w_local_get(b, S2); w_i32_ge_u(b);
                                w_if(b, WT_VOID);
                                    w_local_get(b, S0); w_local_get(b, S3); w_i32_add(b); w_local_tee(b, S1);
                                    w_i32_const(b, 34); w_i32_store8(b, 8);
                                    w_local_get(b, S1); w_local_get(b, T1); w_i64_store(b, 9);
                                    w_local_get(b, S1); w_local_get(b, S2); w_i32_add(b); w_i32_const(b, 34); w_i32_store8(b, 9);
                                    w_local_get(b, S0); w_local_get(b, S3); w_local_get(b, S2); w_i32_add(b); w_i32_const(b, 2); w_i32_add(b); w_i32_store(b, 0);
                                    w_br(b, 5);
                                w_end(b);
                            w_end(b);
                        w_end(b);
                    w_end(b);
                w_else(b);
                    w_is_num_local(b, T0);
                    w_if(b, WT_VOID);
                        w_local_get(b, T0); w_f64_reinterpret_i64(b); w_local_tee(b, F0);
                        w_i32_trunc_sat_f64_s(b); w_local_tee(b, S1);
                        w_f64_convert_i32_s(b); w_local_get(b, F0); w_f64_eq(b);
                        w_if(b, WT_VOID);
                            w_local_get(b, S1); w_i32_const(b, 100); w_i32_lt_u(b);
                            w_local_get(b, S0); w_i32_load(b, 0); w_local_tee(b, S3);
                            w_i32_const(b, 2); w_i32_add(b); w_local_get(b, S0); w_i32_load(b, 4); w_i32_le_u(b); w_i32_and(b);
                            w_if(b, WT_VOID);
                                cg_emit_sb_u100(b, S0, S3, S1, S2);
                                w_br(b, 4);
                            w_end(b);
                            if rt.fn_sb_write_u32 >= 0 {
                                w_local_get(b, S0); w_local_get(b, S1);
                                w_call(b, rt.fn_sb_write_u32); w_i64_extend_i32_u(b); w_local_set(b, js_loc_base + op.a);
                                w_br(b, 3);
                            }
                        w_end(b);
                    w_else(b);
                        w_local_get(b, T0); cg_primitive(b, rt, JS_TRUE); w_i64_eq(b);
                        w_if(b, WT_VOID);
                            w_local_get(b, S0); w_i32_load(b, 0); w_local_tee(b, S3);
                            w_i32_const(b, 4); w_i32_add(b); w_local_get(b, S0); w_i32_load(b, 4); w_i32_le_u(b);
                            w_if(b, WT_VOID);
                                w_local_get(b, S0); w_local_get(b, S3); w_i32_add(b); w_i32_const(b, 0x65757274); w_i32_store(b, 8);
                                w_local_get(b, S0); w_local_get(b, S3); w_i32_const(b, 4); w_i32_add(b); w_i32_store(b, 0);
                                w_br(b, 4);
                            w_end(b);
                        w_else(b);
                            w_local_get(b, T0); cg_primitive(b, rt, JS_FALSE); w_i64_eq(b);
                            w_if(b, WT_VOID);
                                w_local_get(b, S0); w_i32_load(b, 0); w_local_tee(b, S3);
                                w_i32_const(b, 5); w_i32_add(b); w_local_get(b, S0); w_i32_load(b, 4); w_i32_le_u(b);
                                w_if(b, WT_VOID);
                                    w_local_get(b, S0); w_local_get(b, S3); w_i32_add(b); w_local_tee(b, S2);
                                    w_i32_const(b, 0x736c6166); w_i32_store(b, 8);
                                    w_local_get(b, S2); w_i32_const(b, 'e'); w_i32_store8(b, 12);
                                    w_local_get(b, S0); w_local_get(b, S3); w_i32_const(b, 5); w_i32_add(b); w_i32_store(b, 0);
                                    w_br(b, 5);
                                w_end(b);
                            w_end(b);
                        w_end(b);
                    w_end(b);
                w_end(b);
                w_local_get(b, S0); w_local_get(b, T0);
                w_call(b, rt.fn_json_stream_val); w_local_tee(b, S0);
                w_if(b, WT_I64);
                    w_local_get(b, S0); w_i64_extend_i32_u(b);
                w_else(b);
                    cg_primitive(b, rt, JS_UNDEF);
                w_end(b);
                w_local_set(b, js_loc_base + op.a);
            w_end(b);
        w_end(b);
    } else if op.b == 2 {
        w_local_get(b, js_loc_base + op.a); w_i32_wrap_i64(b);
        w_local_get(b, T0);
        w_i32_const(b, cg_replace_map(wm, rt, m, ir, op.c));
        w_call(b, rt.fn_sb_push_replace);
        w_i64_extend_i32_u(b); w_local_set(b, js_loc_base + op.a);
    } else if op.b == 1 {
        // Inline fast paths for TAG_STR and small integers 0..99, eliminating fn_sb_push_val calls!
        w_local_get(b, js_loc_base + op.a); w_i32_wrap_i64(b); w_local_set(b, S0);
        w_block(b, WT_VOID);
            w_has_tag_local(b, T0, TAG_STR);
            w_if(b, WT_VOID);
                w_local_get(b, T0); w_i32_wrap_i64(b); w_local_tee(b, S1); w_i32_load(b, 0); w_local_tee(b, S2);
                w_if(b, WT_VOID);
                    // Leading 0xED can be a low surrogate needing WTF-8 merge: delegate to fn_sb_push_val -> fn_sb_push_bytes!
                    w_local_get(b, S1); w_i32_load8_u(b, 8); w_i32_const(b, 0xED); w_i32_ne(b);
                    w_local_get(b, S0); w_i32_load(b, 0); w_local_tee(b, S3);
                    w_local_get(b, S2); w_i32_const(b, 7); w_i32_add(b); w_i32_const(b, -8); w_i32_and(b);
                    w_i32_add(b); w_local_get(b, S0); w_i32_load(b, 4); w_i32_le_u(b); w_i32_and(b);
                    w_if(b, WT_VOID);
                        w_local_get(b, S0); w_local_get(b, S3); w_local_get(b, S2); w_i32_add(b); w_i32_store(b, 0);
                        w_local_get(b, S0); w_i32_const(b, 8); w_i32_add(b); w_local_get(b, S3); w_i32_add(b); w_local_set(b, S0);
                        w_local_get(b, S1); w_i32_const(b, 8); w_i32_add(b); w_local_set(b, S1);
                        w_i32_const(b, 0); w_local_set(b, S3);
                        w_loop(b, WT_VOID);
                            w_local_get(b, S0); w_local_get(b, S3); w_i32_add(b);
                            w_local_get(b, S1); w_local_get(b, S3); w_i32_add(b); w_i64_load(b, 0); w_i64_store(b, 0);
                            w_local_get(b, S3); w_i32_const(b, 8); w_i32_add(b); w_local_tee(b, S3);
                            w_local_get(b, S2); w_i32_lt_u(b); w_br_if(b, 0);
                        w_end(b);
                        w_br(b, 3);
                    w_end(b);
                w_else(b);
                    w_br(b, 2);
                w_end(b);
            w_else(b);
                w_is_num_local(b, T0);
                w_if(b, WT_VOID);
                    w_local_get(b, T0); w_f64_reinterpret_i64(b); w_local_tee(b, F0);
                    w_i32_trunc_sat_f64_u(b); w_local_tee(b, S1);
                    w_f64_convert_i32_u(b); w_local_get(b, F0); w_f64_eq(b);
                    w_local_get(b, S1); w_i32_const(b, 100); w_i32_lt_u(b); w_i32_and(b);
                    w_local_get(b, S0); w_i32_load(b, 0); w_local_tee(b, S2);
                    w_i32_const(b, 2); w_i32_add(b); w_local_get(b, S0); w_i32_load(b, 4); w_i32_le_u(b); w_i32_and(b);
                    w_if(b, WT_VOID);
                        cg_emit_sb_u100(b, S0, S2, S1, S3);
                        w_br(b, 3);
                    w_end(b);
                w_end(b);
            w_end(b);
            w_local_get(b, S0); w_local_get(b, T0); w_i32_const(b, 1);
            w_call(b, rt.fn_sb_push_val); w_i64_extend_i32_u(b); w_local_set(b, js_loc_base + op.a);
        w_end(b);
    } else {
        w_local_get(b, js_loc_base + op.a); w_i32_wrap_i64(b);
        w_local_get(b, T0);
        w_i32_const(b, op.b);
        w_call(b, rt.fn_sb_push_val);
        w_i64_extend_i32_u(b); w_local_set(b, js_loc_base + op.a);
    }
}

fn cg_emit_split_kv_step(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&, ir: const IrModule&,
                         op: IrOp, js_loc_base: i64, kv_view_idx: i64, kv_view_base: i64,
                         T0: i64, T1: i64, T2: i64, T3: i64, S0: i64, S1: i64, S2: i64, S3: i64, S4: i64, S5: i64) {
    let kv = ir.split_kvs[op.a];
    w_block(b, WT_I32);
        w_local_get(b, js_loc_base + kv.cur_loc); w_local_tee(b, T0);
        w_i32_wrap_i64(b); w_i32_const(b, 16777215); w_i32_and(b); w_local_set(b, S0); // cur
        w_local_get(b, T0); w_i64_const(b, 24); w_i64_shr_u(b); w_i32_wrap_i64(b);
        w_i32_const(b, 16777215); w_i32_and(b); w_local_set(b, S1); // end
        w_local_get(b, S0); w_local_get(b, S1); w_i32_gt_u(b);
        w_if(b, WT_VOID); w_i32_const(b, 1); w_br(b, 1); w_end(b);
        // Unified Single-Word SWAR fast path + zero-reload multi-word fallback!
        // S0=cur, S1=end, S2=p, S3=eq_pos (-1 if none), S4=str_ptr, S5=flags (bit0=k_spec, bit1=v_spec)
        let use_kv_view = kv_view_idx == op.a;
        w_local_get(b, js_loc_base + kv.str_loc); w_i32_wrap_i64(b); w_local_set(b, S4);
        w_local_get(b, S0); w_local_set(b, S2);
        w_i32_const(b, -1); w_local_set(b, S3);
        w_i32_const(b, 0); w_local_set(b, S5);
        w_block(b, WT_VOID); // L1: br_done
            w_block(b, WT_VOID); // L2: br_val (found `eq_byte` before `sep` -> jump straight to Phase 2!)
                if kv.eq_byte != kv.sep && kv.plus_k == kv.plus_v {
                    // Single-Word Unified SWAR: split full-word (`S0 + 8 < S1`, zero mask!) from tail (`S0 + 8 >= S1`).
                    w_local_get(b, S0); w_local_get(b, S1); w_i32_lt_u(b);
                    w_if(b, WT_VOID); // L3
                        w_local_get(b, S0); w_i32_const(b, 8); w_i32_add(b); w_local_get(b, S1); w_i32_lt_u(b);
                        w_if(b, WT_VOID); // L4: strictly > 8B remaining (full 8B word, zero T1 mask!)
                            w_local_get(b, S4); w_local_get(b, S0); w_i32_add(b); w_i64_load(b, 8); w_local_set(b, T0);
                            w_swar_eq(b, T0, kv.sep, T3); w_local_tee(b, T3);
                            w_i64_const(b, 0); w_i64_ne(b);
                            w_if(b, WT_VOID); // L5: entire pair ends within this 8-byte word!
                                w_local_get(b, S0); w_local_get(b, T3); w_i64_ctz(b); w_i32_wrap_i64(b);
                                w_i32_const(b, 3); w_i32_shr_u(b); w_i32_add(b); w_local_set(b, S2);
                                w_i64_const(b, 0); w_local_get(b, T3); w_i64_sub(b);
                                w_local_get(b, T3); w_i64_and(b); w_i64_const(b, 1); w_i64_sub(b); w_local_set(b, T1);
                                w_swar_eq(b, T0, kv.eq_byte, T2); w_local_get(b, T1); w_i64_and(b); w_local_set(b, T2);
                                w_swar_eq(b, T0, 37, T3);
                                if kv.plus_k != 0 { w_swar_eq(b, T0, 43, T3); w_i64_or(b); }
                                w_local_get(b, T1); w_i64_and(b); w_local_set(b, T3);
                                w_local_get(b, T2); w_i64_const(b, 0); w_i64_ne(b);
                                w_if(b, WT_VOID); // L6
                                    w_local_get(b, T2); w_i64_ctz(b); w_i32_wrap_i64(b); w_i32_const(b, 3); w_i32_shr_u(b); w_local_set(b, S4);
                                    w_local_get(b, S0); w_local_get(b, S4); w_i32_add(b); w_local_set(b, S3);
                                    w_local_get(b, T3); w_i64_const(b, 0); w_i64_ne(b);
                                    w_if(b, WT_VOID); // L7
                                        w_i64_const(b, 0); w_local_get(b, T2); w_i64_sub(b);
                                        w_local_get(b, T2); w_i64_and(b); w_i64_const(b, 1); w_i64_sub(b); w_local_tee(b, T1);
                                        w_local_get(b, T3); w_i64_and(b); w_i64_const(b, 0); w_i64_ne(b);
                                        w_local_get(b, T1); w_i64_const(b, -1); w_i64_xor(b);
                                        w_local_get(b, T3); w_i64_and(b); w_i64_const(b, 0); w_i64_ne(b);
                                        w_i32_const(b, 1); w_i32_shl(b); w_i32_or(b); w_local_set(b, S5);
                                        w_local_get(b, js_loc_base + kv.str_loc); w_i32_wrap_i64(b); w_local_set(b, S4);
                                    w_else(b);
                                        if use_kv_view && kv.key_view && kv.val_view {
                                            w_local_get(b, S1); w_i64_extend_i32_u(b); w_i64_const(b, 24); w_i64_shl(b);
                                            w_local_get(b, S2); w_i32_const(b, 1); w_i32_add(b); w_i64_extend_i32_u(b);
                                            w_i64_or(b); w_local_set(b, js_loc_base + kv.cur_loc);
                                            w_local_get(b, S0); w_local_set(b, kv_view_base + 0);
                                            w_local_get(b, S4); w_local_set(b, kv_view_base + 1);
                                            w_local_get(b, S3); w_i32_const(b, 1); w_i32_add(b); w_local_tee(b, S3); w_local_set(b, kv_view_base + 2);
                                            w_local_get(b, S2); w_local_get(b, S3); w_i32_sub(b); w_local_set(b, kv_view_base + 3);
                                            w_i32_const(b, 0); w_br(b, 7); // -> L0 done!
                                        }
                                        w_local_get(b, js_loc_base + kv.str_loc); w_i32_wrap_i64(b); w_local_set(b, S4);
                                    w_end(b);
                                w_else(b);
                                    w_local_get(b, T3); w_i64_const(b, 0); w_i64_ne(b); w_local_set(b, S5);
                                w_end(b);
                                w_br(b, 4); // -> L1 br_done
                            w_else(b); // L5: `m_sep == 0 && S0 + 8 < S1` — reuse already-loaded T0!
                                w_swar_eq(b, T0, kv.eq_byte, T2); w_local_tee(b, T2);
                                w_i64_const(b, 0); w_i64_ne(b);
                                w_if(b, WT_VOID); // L6: '=' found in word 0 -> jump straight to Phase 2!
                                    w_i64_const(b, 0); w_local_get(b, T2); w_i64_sub(b);
                                    w_local_get(b, T2); w_i64_and(b); w_i64_const(b, 1); w_i64_sub(b); w_local_set(b, T1);
                                    w_swar_eq(b, T0, 37, T3);
                                    if kv.plus_k != 0 { w_swar_eq(b, T0, 43, T3); w_i64_or(b); }
                                    w_local_get(b, T1); w_i64_and(b); w_i64_const(b, 0); w_i64_ne(b); w_local_set(b, S5);
                                    w_local_get(b, S0); w_local_get(b, T2); w_i64_ctz(b); w_i32_wrap_i64(b);
                                    w_i32_const(b, 3); w_i32_shr_u(b); w_i32_add(b); w_local_tee(b, S3);
                                    w_i32_const(b, 1); w_i32_add(b); w_local_set(b, S2);
                                    w_br(b, 4); // -> L2 br_val (Phase 2!)
                                w_end(b);
                                w_swar_eq(b, T0, 37, T3);
                                if kv.plus_k != 0 { w_swar_eq(b, T0, 43, T3); w_i64_or(b); }
                                w_i64_const(b, 0); w_i64_ne(b); w_local_set(b, S5);
                                w_local_get(b, S0); w_i32_const(b, 8); w_i32_add(b); w_local_set(b, S2);
                            w_end(b);
                        w_else(b); // L4: `S0 + 8 >= S1` — last 1..8 bytes, pair guaranteed ends in this word!
                            w_i32_const(b, 8); w_local_get(b, S1); w_local_get(b, S0); w_i32_sub(b); w_i32_sub(b);
                            w_i32_const(b, 3); w_i32_shl(b); w_i64_extend_i32_u(b); w_local_set(b, T1);
                            w_local_get(b, S4); w_local_get(b, S1); w_i32_add(b); w_i64_load(b, 0);
                            w_local_get(b, T1); w_i64_shr_u(b); w_local_set(b, T0);
                            w_i64_const(b, -1); w_local_get(b, T1); w_i64_shr_u(b); w_local_set(b, T1);
                            w_swar_eq(b, T0, kv.sep, T3); w_local_get(b, T1); w_i64_and(b); w_local_tee(b, T3);
                            w_i64_const(b, 0); w_i64_ne(b);
                            w_if(b, WT_VOID);
                                w_local_get(b, S0); w_local_get(b, T3); w_i64_ctz(b); w_i32_wrap_i64(b);
                                w_i32_const(b, 3); w_i32_shr_u(b); w_i32_add(b); w_local_set(b, S2);
                                w_i64_const(b, 0); w_local_get(b, T3); w_i64_sub(b);
                                w_local_get(b, T3); w_i64_and(b); w_i64_const(b, 1); w_i64_sub(b); w_local_set(b, T1);
                            w_else(b);
                                w_local_get(b, S1); w_local_set(b, S2);
                            w_end(b);
                            w_swar_eq(b, T0, kv.eq_byte, T2); w_local_get(b, T1); w_i64_and(b); w_local_set(b, T2);
                            w_swar_eq(b, T0, 37, T3);
                            if kv.plus_k != 0 { w_swar_eq(b, T0, 43, T3); w_i64_or(b); }
                            w_local_get(b, T1); w_i64_and(b); w_local_set(b, T3);
                            w_local_get(b, T2); w_i64_const(b, 0); w_i64_ne(b);
                            w_if(b, WT_VOID); // L5
                                w_local_get(b, T2); w_i64_ctz(b); w_i32_wrap_i64(b); w_i32_const(b, 3); w_i32_shr_u(b); w_local_set(b, S4);
                                w_local_get(b, S0); w_local_get(b, S4); w_i32_add(b); w_local_set(b, S3);
                                w_local_get(b, T3); w_i64_const(b, 0); w_i64_ne(b);
                                w_if(b, WT_VOID); // L6
                                    w_i64_const(b, 0); w_local_get(b, T2); w_i64_sub(b);
                                    w_local_get(b, T2); w_i64_and(b); w_i64_const(b, 1); w_i64_sub(b); w_local_tee(b, T1);
                                    w_local_get(b, T3); w_i64_and(b); w_i64_const(b, 0); w_i64_ne(b);
                                    w_local_get(b, T1); w_i64_const(b, -1); w_i64_xor(b);
                                    w_local_get(b, T3); w_i64_and(b); w_i64_const(b, 0); w_i64_ne(b);
                                    w_i32_const(b, 1); w_i32_shl(b); w_i32_or(b); w_local_set(b, S5);
                                    w_local_get(b, js_loc_base + kv.str_loc); w_i32_wrap_i64(b); w_local_set(b, S4);
                                w_else(b);
                                    if use_kv_view && kv.key_view && kv.val_view {
                                        w_local_get(b, S1); w_i64_extend_i32_u(b); w_i64_const(b, 24); w_i64_shl(b);
                                        w_local_get(b, S2); w_i32_const(b, 1); w_i32_add(b); w_i64_extend_i32_u(b);
                                        w_i64_or(b); w_local_set(b, js_loc_base + kv.cur_loc);
                                        w_local_get(b, S0); w_local_set(b, kv_view_base + 0);
                                        w_local_get(b, S4); w_local_set(b, kv_view_base + 1);
                                        w_local_get(b, S3); w_i32_const(b, 1); w_i32_add(b); w_local_tee(b, S3); w_local_set(b, kv_view_base + 2);
                                        w_local_get(b, S2); w_local_get(b, S3); w_i32_sub(b); w_local_set(b, kv_view_base + 3);
                                        w_i32_const(b, 0); w_br(b, 6); // -> L0 done!
                                    }
                                    w_local_get(b, js_loc_base + kv.str_loc); w_i32_wrap_i64(b); w_local_set(b, S4);
                                w_end(b);
                            w_else(b);
                                w_local_get(b, T3); w_i64_const(b, 0); w_i64_ne(b); w_local_set(b, S5);
                            w_end(b);
                            w_br(b, 3); // -> L1 br_done
                        w_end(b);
                    w_else(b);
                        w_br(b, 2); // -> L1 br_done
                    w_end(b);
                }
                // Multi-word Phase 1 key scan until `sep` or `eq_byte` or `end`.
                w_block(b, WT_VOID); w_loop(b, WT_VOID);
                    w_local_get(b, S2); w_i32_const(b, 8); w_i32_add(b); w_local_get(b, S1); w_i32_gt_u(b); w_br_if(b, 1);
                    w_local_get(b, S4); w_local_get(b, S2); w_i32_add(b); w_i64_load(b, 8); w_local_set(b, T0);
                    w_swar_eq(b, T0, kv.sep, T3);
                    if kv.eq_byte != kv.sep {
                        w_swar_eq(b, T0, kv.eq_byte, T2); w_i64_or(b);
                    }
                    w_local_tee(b, T3);
                    w_i64_const(b, 0); w_i64_ne(b);
                    w_if(b, WT_VOID);
                        w_i64_const(b, 0); w_local_get(b, T3); w_i64_sub(b);
                        w_local_get(b, T3); w_i64_and(b); w_i64_const(b, 1); w_i64_sub(b); w_local_set(b, T2);
                        w_swar_eq(b, T0, 37, T1);
                        if kv.plus_k != 0 { w_swar_eq(b, T0, 43, T1); w_i64_or(b); }
                        w_local_get(b, T2); w_i64_and(b); w_i64_const(b, 0); w_i64_ne(b);
                        w_local_get(b, S5); w_i32_or(b); w_local_set(b, S5);
                        w_local_get(b, S2); w_local_get(b, T3); w_i64_ctz(b); w_i32_wrap_i64(b);
                        w_i32_const(b, 3); w_i32_shr_u(b); w_i32_add(b); w_local_set(b, S2);
                        w_local_get(b, S4); w_local_get(b, S2); w_i32_add(b); w_i32_load8_u(b, 8);
                        w_i32_const(b, kv.sep); w_i32_eq(b); w_br_if(b, 4);
                        w_local_get(b, S2); w_local_set(b, S3);
                        w_local_get(b, S2); w_i32_const(b, 1); w_i32_add(b); w_local_set(b, S2);
                        w_br(b, 3);
                    w_end(b);
                    w_swar_eq(b, T0, 37, T2);
                    if kv.plus_k != 0 { w_swar_eq(b, T0, 43, T2); w_i64_or(b); }
                    w_i64_const(b, 0); w_i64_ne(b);
                    w_local_get(b, S5); w_i32_or(b); w_local_set(b, S5);
                    w_local_get(b, S2); w_i32_const(b, 8); w_i32_add(b); w_local_set(b, S2);
                    w_br(b, 0);
                w_end(b); w_end(b);
                // Single shifted tail check (`S2 < S1`) for Phase 1
                w_local_get(b, S2); w_local_get(b, S1); w_i32_lt_u(b);
                w_if(b, WT_VOID);
                    w_i32_const(b, 8); w_local_get(b, S1); w_local_get(b, S2); w_i32_sub(b); w_i32_sub(b);
                    w_i32_const(b, 3); w_i32_shl(b); w_i64_extend_i32_u(b); w_local_set(b, T1);
                    w_local_get(b, S4); w_local_get(b, S1); w_i32_add(b); w_i64_load(b, 0);
                    w_local_get(b, T1); w_i64_shr_u(b); w_local_set(b, T0);
                    w_i64_const(b, -1); w_local_get(b, T1); w_i64_shr_u(b); w_local_set(b, T1);
                    w_swar_eq(b, T0, kv.sep, T3);
                    if kv.eq_byte != kv.sep { w_swar_eq(b, T0, kv.eq_byte, T2); w_i64_or(b); }
                    w_local_get(b, T1); w_i64_and(b); w_local_tee(b, T3);
                    w_i64_const(b, 0); w_i64_ne(b);
                    w_if(b, WT_VOID);
                        w_i64_const(b, 0); w_local_get(b, T3); w_i64_sub(b);
                        w_local_get(b, T3); w_i64_and(b); w_i64_const(b, 1); w_i64_sub(b); w_local_set(b, T2);
                        w_swar_eq(b, T0, 37, T1);
                        if kv.plus_k != 0 { w_swar_eq(b, T0, 43, T1); w_i64_or(b); }
                        w_local_get(b, T2); w_i64_and(b); w_i64_const(b, 0); w_i64_ne(b);
                        w_local_get(b, S5); w_i32_or(b); w_local_set(b, S5);
                        w_local_get(b, S2); w_local_get(b, T3); w_i64_ctz(b); w_i32_wrap_i64(b);
                        w_i32_const(b, 3); w_i32_shr_u(b); w_i32_add(b); w_local_set(b, S2);
                        w_local_get(b, S4); w_local_get(b, S2); w_i32_add(b); w_i32_load8_u(b, 8);
                        w_i32_const(b, kv.sep); w_i32_eq(b); w_br_if(b, 3);
                        w_local_get(b, S2); w_local_set(b, S3);
                        w_local_get(b, S2); w_i32_const(b, 1); w_i32_add(b); w_local_set(b, S2);
                        w_br(b, 2);
                    w_end(b);
                    w_swar_eq(b, T0, 37, T2);
                    if kv.plus_k != 0 { w_swar_eq(b, T0, 43, T2); w_i64_or(b); }
                    w_local_get(b, T1); w_i64_and(b); w_i64_const(b, 0); w_i64_ne(b);
                    w_local_get(b, S5); w_i32_or(b); w_local_set(b, S5);
                    w_local_get(b, S1); w_local_set(b, S2);
                w_end(b);
                w_br(b, 1);
            w_end(b);
            // Phase 2: value scan until `sep` or `end`.
            w_block(b, WT_VOID); w_loop(b, WT_VOID);
                w_local_get(b, S2); w_i32_const(b, 8); w_i32_add(b); w_local_get(b, S1); w_i32_gt_u(b); w_br_if(b, 1);
                w_local_get(b, S4); w_local_get(b, S2); w_i32_add(b); w_i64_load(b, 8); w_local_set(b, T0);
                w_swar_eq(b, T0, kv.sep, T3); w_local_tee(b, T3);
                w_i64_const(b, 0); w_i64_ne(b);
                w_if(b, WT_VOID);
                    w_i64_const(b, 0); w_local_get(b, T3); w_i64_sub(b);
                    w_local_get(b, T3); w_i64_and(b); w_i64_const(b, 1); w_i64_sub(b); w_local_set(b, T2);
                    w_swar_eq(b, T0, 37, T1);
                    if kv.plus_v != 0 { w_swar_eq(b, T0, 43, T1); w_i64_or(b); }
                    w_local_get(b, T2); w_i64_and(b); w_i64_const(b, 0); w_i64_ne(b);
                    w_i32_const(b, 1); w_i32_shl(b);
                    w_local_get(b, S5); w_i32_or(b); w_local_set(b, S5);
                    w_local_get(b, S2); w_local_get(b, T3); w_i64_ctz(b); w_i32_wrap_i64(b);
                    w_i32_const(b, 3); w_i32_shr_u(b); w_i32_add(b); w_local_set(b, S2);
                    w_br(b, 3);
                w_end(b);
                w_swar_eq(b, T0, 37, T2);
                if kv.plus_v != 0 { w_swar_eq(b, T0, 43, T2); w_i64_or(b); }
                w_i64_const(b, 0); w_i64_ne(b);
                w_i32_const(b, 1); w_i32_shl(b);
                w_local_get(b, S5); w_i32_or(b); w_local_set(b, S5);
                w_local_get(b, S2); w_i32_const(b, 8); w_i32_add(b); w_local_set(b, S2);
                w_br(b, 0);
            w_end(b); w_end(b);
            // Single shifted tail check (`S2 < S1`) for Phase 2
            w_local_get(b, S2); w_local_get(b, S1); w_i32_lt_u(b);
            w_if(b, WT_VOID);
                w_i32_const(b, 8); w_local_get(b, S1); w_local_get(b, S2); w_i32_sub(b); w_i32_sub(b);
                w_i32_const(b, 3); w_i32_shl(b); w_i64_extend_i32_u(b); w_local_set(b, T1);
                w_local_get(b, S4); w_local_get(b, S1); w_i32_add(b); w_i64_load(b, 0);
                w_local_get(b, T1); w_i64_shr_u(b); w_local_set(b, T0);
                w_i64_const(b, -1); w_local_get(b, T1); w_i64_shr_u(b); w_local_set(b, T1);
                w_swar_eq(b, T0, kv.sep, T3);
                w_local_get(b, T1); w_i64_and(b); w_local_tee(b, T3);
                w_i64_const(b, 0); w_i64_ne(b);
                w_if(b, WT_VOID);
                    w_i64_const(b, 0); w_local_get(b, T3); w_i64_sub(b);
                    w_local_get(b, T3); w_i64_and(b); w_i64_const(b, 1); w_i64_sub(b); w_local_set(b, T2);
                    w_swar_eq(b, T0, 37, T1);
                    if kv.plus_v != 0 { w_swar_eq(b, T0, 43, T1); w_i64_or(b); }
                    w_local_get(b, T2); w_i64_and(b); w_i64_const(b, 0); w_i64_ne(b);
                    w_i32_const(b, 1); w_i32_shl(b);
                    w_local_get(b, S5); w_i32_or(b); w_local_set(b, S5);
                    w_local_get(b, S2); w_local_get(b, T3); w_i64_ctz(b); w_i32_wrap_i64(b);
                    w_i32_const(b, 3); w_i32_shr_u(b); w_i32_add(b); w_local_set(b, S2);
                    w_br(b, 2);
                w_end(b);
                w_swar_eq(b, T0, 37, T2);
                if kv.plus_v != 0 { w_swar_eq(b, T0, 43, T2); w_i64_or(b); }
                w_local_get(b, T1); w_i64_and(b); w_i64_const(b, 0); w_i64_ne(b);
                w_i32_const(b, 1); w_i32_shl(b);
                w_local_get(b, S5); w_i32_or(b); w_local_set(b, S5);
                w_local_get(b, S1); w_local_set(b, S2);
            w_end(b);
        w_end(b);
        // Advance cursor: (end << 24) | (p + 1)
        w_local_get(b, S1); w_i64_extend_i32_u(b); w_i64_const(b, 24); w_i64_shl(b);
        w_local_get(b, S2); w_i32_const(b, 1); w_i32_add(b); w_i64_extend_i32_u(b);
        w_i64_or(b); w_local_set(b, js_loc_base + kv.cur_loc);
        // Decode key first (preserving exact URIError order), using zero-alloc views when no '%'/'+'!
        w_local_get(b, S3); w_i32_const(b, 0); w_i32_lt_s(b);
        w_if(b, WT_VOID);
            w_local_get(b, S5); w_i32_const(b, 1); w_i32_and(b); w_i32_eqz(b);
            w_if(b, WT_VOID);
                if use_kv_view && kv.key_view {
                    w_local_get(b, S0); w_local_set(b, kv_view_base + 0);
                    w_local_get(b, S2); w_local_get(b, S0); w_i32_sub(b); w_local_set(b, kv_view_base + 1);
                } else {
                    w_local_get(b, S4); w_i32_const(b, 8); w_i32_add(b); w_local_get(b, S0); w_i32_add(b);
                    w_local_get(b, S2); w_local_get(b, S0); w_i32_sub(b);
                    w_call(b, rt.fn_str_alloc); w_local_set(b, js_loc_base + kv.key_loc);
                }
            w_else(b);
                w_local_get(b, S4); w_local_get(b, S0);
                w_local_get(b, S2); w_local_get(b, S0); w_i32_sub(b);
                w_i32_const(b, kv.plus_k); w_call(b, rt.fn_decode_uri_range);
                w_local_set(b, js_loc_base + kv.key_loc);
                if use_kv_view && kv.key_view { w_i32_const(b, -1); w_local_set(b, kv_view_base + 1); }
            w_end(b);
            w_push_static_str(b, wm, rt, m, ""); w_local_set(b, js_loc_base + kv.val_loc);
            if use_kv_view && kv.val_view { w_i32_const(b, -1); w_local_set(b, kv_view_base + 3); }
        w_else(b);
            w_local_get(b, S5); w_i32_const(b, 1); w_i32_and(b); w_i32_eqz(b);
            w_if(b, WT_VOID);
                if use_kv_view && kv.key_view {
                    w_local_get(b, S0); w_local_set(b, kv_view_base + 0);
                    w_local_get(b, S3); w_local_get(b, S0); w_i32_sub(b); w_local_set(b, kv_view_base + 1);
                } else {
                    w_local_get(b, S4); w_i32_const(b, 8); w_i32_add(b); w_local_get(b, S0); w_i32_add(b);
                    w_local_get(b, S3); w_local_get(b, S0); w_i32_sub(b);
                    w_call(b, rt.fn_str_alloc); w_local_set(b, js_loc_base + kv.key_loc);
                }
            w_else(b);
                w_local_get(b, S4); w_local_get(b, S0);
                w_local_get(b, S3); w_local_get(b, S0); w_i32_sub(b);
                w_i32_const(b, kv.plus_k); w_call(b, rt.fn_decode_uri_range);
                w_local_set(b, js_loc_base + kv.key_loc);
                if use_kv_view && kv.key_view { w_i32_const(b, -1); w_local_set(b, kv_view_base + 1); }
            w_end(b);
            w_local_get(b, S5); w_i32_const(b, 2); w_i32_and(b); w_i32_eqz(b);
            w_if(b, WT_VOID);
                if use_kv_view && kv.val_view {
                    w_local_get(b, S3); w_i32_const(b, 1); w_i32_add(b); w_local_set(b, kv_view_base + 2);
                    w_local_get(b, S2); w_local_get(b, S3); w_i32_sub(b); w_i32_const(b, 1); w_i32_sub(b); w_local_set(b, kv_view_base + 3);
                } else {
                    w_local_get(b, S4); w_i32_const(b, 9); w_i32_add(b); w_local_get(b, S3); w_i32_add(b);
                    w_local_get(b, S2); w_local_get(b, S3); w_i32_sub(b); w_i32_const(b, 1); w_i32_sub(b);
                    w_call(b, rt.fn_str_alloc); w_local_set(b, js_loc_base + kv.val_loc);
                }
            w_else(b);
                w_local_get(b, S4);
                w_local_get(b, S3); w_i32_const(b, 1); w_i32_add(b);
                w_local_get(b, S2); w_local_get(b, S3); w_i32_sub(b); w_i32_const(b, 1); w_i32_sub(b);
                w_i32_const(b, kv.plus_v); w_call(b, rt.fn_decode_uri_range);
                w_local_set(b, js_loc_base + kv.val_loc);
                if use_kv_view && kv.val_view { w_i32_const(b, -1); w_local_set(b, kv_view_base + 3); }
            w_end(b);
        w_end(b);
        w_i32_const(b, 0);
    w_end(b);
}

fn cg_emit_json_flat_parse(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&, ir: const IrModule&,
                           op: IrOp, js_loc_base: i64, silent_bit: i64,
                           T0: i64, T1: i64, T2: i64, T3: i64, S0: i64, S1: i64, S2: i64, S3: i64, S4: i64, S5: i64, F0: i64) {
    let fl = ir.json_flats[op.a];
    let obj_w = js_loc_base + fl.obj_loc;
    let vbase = js_loc_base + fl.val_base;
    let save_w = vbase + fl.count;
    let has_farr = fl.arr_field >= 0 && fl.arr_ptr_loc >= 0 && fl.arr_kcount >= 1;
    let arr_ptr_w = if has_farr { js_loc_base + fl.arr_ptr_loc } else { -1 };
    w_local_tee(b, T0); w_local_set(b, save_w);
    if has_farr { w_i64_const(b, 0); w_local_set(b, arr_ptr_w); }
    w_block(b, WT_VOID); // br 0 -> done
        if rt.fn_json_parse_val_fast >= 0 && rt.g_intrinsic_dirty >= 0 {
            w_block(b, WT_VOID); // br 0 -> fallback to normal JSON.parse
                w_global_get(b, rt.g_intrinsic_dirty); w_br_if(b, 0);
                w_has_tag_local(b, T0, TAG_STR); w_i32_eqz(b); w_br_if(b, 0);
                w_local_get(b, T0); w_i32_wrap_i64(b); w_local_tee(b, S0);
                w_i32_load(b, 0); w_local_set(b, S1);
                // Instant `"null"` check
                w_local_get(b, S1); w_i32_const(b, 4); w_i32_eq(b);
                w_if(b, WT_VOID);
                    w_local_get(b, S0); w_i32_load(b, 8); w_i32_const(b, 0x6c6c756e); w_i32_eq(b);
                    w_if(b, WT_VOID);
                        cg_primitive(b, rt, JS_NULL); w_local_set(b, obj_w); w_br(b, 3);
                    w_end(b);
                w_end(b);
                // Instant `"{}"` check
                w_local_get(b, S1); w_i32_const(b, 2); w_i32_eq(b);
                w_if(b, WT_VOID);
                    w_local_get(b, S0); w_i32_load16_u(b, 8); w_i32_const(b, 0x7d7b); w_i32_eq(b);
                    w_if(b, WT_VOID);
                        for fk in fl.count { cg_primitive(b, rt, JS_UNDEF); w_local_set(b, vbase + fk); }
                        w_i64_const(b, JS_HOLE); w_local_set(b, obj_w); w_br(b, 3);
                    w_end(b);
                w_end(b);
                // Compact `{"...` object scalarized directly into Wasm locals!
                w_local_get(b, S1); w_i32_const(b, 6); w_i32_lt_u(b); w_br_if(b, 0);
                w_local_get(b, S0); w_i32_load16_u(b, 8); w_i32_const(b, 0x227b); w_i32_ne(b); w_br_if(b, 0);
                for fk in fl.count { cg_primitive(b, rt, JS_UNDEF); w_local_set(b, vbase + fk); }
                w_i32_const(b, 1); w_local_set(b, S2); // pos
                w_i32_const(b, 0); w_local_set(b, S3); // seen_mask
                let use_tmp = fl.use_tmp != 0 && rt.g_tmp_arena_on >= 0 && rt.tmp_arena > 0;
                if use_tmp {
                    w_global_get(b, rt.g_tmp_ptr); w_local_set(b, S5);
                    w_i32_const(b, 1); w_global_set(b, rt.g_tmp_arena_on);
                }
                w_block(b, WT_VOID); // L2: br 0 -> bail & restore tmp_arena
                    if !has_farr && fl.count >= 2 && fl.count <= 4 && use_tmp {
                        // Straight-line schema-ordered fast path for scalar outer objects (`{"k0":v0,"k1":v1,...}`):
                        // zero loop, zero seen_mask, zero fk dispatch, direct store into `vbase + fk`!
                        // On subset/out-of-order key at `fk`, hands off cleanly to `w_loop` with `S3 = (1<<fk)-1`!
                        w_block(b, WT_VOID); // L3: br 0 -> hand off to general outer w_loop
                            for fk in fl.count {
                                let kb = model_atom_bytes(m, ir.json_flat_keys[fl.key_start + fk]);
                                let klen = kb.len;
                                if fk == 0 {
                                    w_local_get(b, S2); w_i32_const(b, klen + 3); w_i32_add(b);
                                    w_local_get(b, S1); w_i32_ge_u(b); w_br_if(b, 0); // -> L3 general loop
                                    w_local_get(b, S0); w_local_get(b, S2); w_i32_add(b); w_local_set(b, S4);
                                    w_json_key_eq(b, kb, S4, 9); w_i32_eqz(b); w_br_if(b, 0);
                                    w_local_get(b, S2); w_i32_const(b, klen + 3); w_i32_add(b); w_local_set(b, S2);
                                } else {
                                    // Check `}` at exact EOF -> instant done! Else check `,"key":`!
                                    w_local_get(b, S2); w_local_get(b, S1); w_i32_ge_u(b); w_br_if(b, 1); // -> L2 bail
                                    w_local_get(b, S0); w_local_get(b, S2); w_i32_add(b); w_local_tee(b, S4);
                                    w_i32_load8_u(b, 8); w_local_tee(b, S3);
                                    w_i32_const(b, 125); w_i32_eq(b);
                                    w_local_get(b, S2); w_i32_const(b, 1); w_i32_add(b); w_local_get(b, S1); w_i32_eq(b); w_i32_and(b);
                                    w_if(b, WT_VOID); // L4
                                        w_i32_const(b, 0); w_global_set(b, rt.g_tmp_arena_on);
                                        w_i64_const(b, JS_HOLE); w_local_set(b, obj_w);
                                        w_br(b, 4); // -> L0 done!
                                    w_end(b);
                                    w_local_get(b, S3); w_i32_const(b, 44); w_i32_ne(b); w_br_if(b, 1); // -> L2 bail
                                    w_local_get(b, S2); w_i32_const(b, 1); w_i32_add(b); w_local_tee(b, S2);
                                    w_local_get(b, S1); w_i32_ge_u(b); w_br_if(b, 1);
                                    w_local_get(b, S0); w_local_get(b, S2); w_i32_add(b); w_local_tee(b, S4);
                                    w_i32_load8_u(b, 8); w_i32_const(b, 34); w_i32_ne(b); w_br_if(b, 1);
                                    w_local_get(b, S2); w_i32_const(b, klen + 3); w_i32_add(b);
                                    w_local_get(b, S1); w_i32_lt_u(b);
                                    w_if(b, WT_I32);
                                        w_json_key_eq(b, kb, S4, 9);
                                    w_else(b); w_i32_const(b, 0); w_end(b);
                                    w_i32_eqz(b);
                                    w_if(b, WT_VOID); // L4: out-of-order / skipped key -> check (k3, k2) swap or hand off to w_loop!
                                        if fl.count == 4 && fk == 2 {
                                            let kb3 = model_atom_bytes(m, ir.json_flat_keys[fl.key_start + 3]);
                                            let klen3 = kb3.len;
                                            w_local_get(b, S2); w_i32_const(b, klen3 + 3); w_i32_add(b);
                                            w_local_get(b, S1); w_i32_lt_u(b);
                                            w_if(b, WT_I32);
                                                w_json_key_eq(b, kb3, S4, 9);
                                            w_else(b); w_i32_const(b, 0); w_end(b);
                                            w_if(b, WT_VOID); // L5: matched k3 before k2!
                                                w_local_get(b, S2); w_i32_const(b, klen3 + 3); w_i32_add(b); w_local_set(b, S2);
                                                w_json_parse_scalar_val(b, rt, S0, S1, S2, S4, T0, T1, T2, use_tmp);
                                                w_i32_eqz(b); w_br_if(b, 3); // -> L2 bail
                                                w_local_get(b, T1); w_local_set(b, vbase + 3);
                                                w_local_get(b, S2); w_local_get(b, S1); w_i32_ge_u(b); w_br_if(b, 3);
                                                w_local_get(b, S0); w_local_get(b, S2); w_i32_add(b); w_local_tee(b, S4);
                                                w_i32_load8_u(b, 8); w_local_tee(b, S3);
                                                w_i32_const(b, 125); w_i32_eq(b);
                                                w_local_get(b, S2); w_i32_const(b, 1); w_i32_add(b); w_local_get(b, S1); w_i32_eq(b); w_i32_and(b);
                                                w_if(b, WT_VOID); // L6
                                                    w_i32_const(b, 0); w_global_set(b, rt.g_tmp_arena_on);
                                                    w_i64_const(b, JS_HOLE); w_local_set(b, obj_w);
                                                    w_br(b, 6); // -> L0 done!
                                                w_end(b);
                                                w_local_get(b, S3); w_i32_const(b, 44); w_i32_ne(b); w_br_if(b, 3);
                                                w_local_get(b, S2); w_i32_const(b, 1); w_i32_add(b); w_local_tee(b, S2);
                                                w_local_get(b, S1); w_i32_ge_u(b); w_br_if(b, 3);
                                                w_local_get(b, S0); w_local_get(b, S2); w_i32_add(b); w_local_tee(b, S4);
                                                w_i32_load8_u(b, 8); w_i32_const(b, 34); w_i32_ne(b); w_br_if(b, 3);
                                                w_local_get(b, S2); w_i32_const(b, klen + 3); w_i32_add(b);
                                                w_local_get(b, S1); w_i32_lt_u(b);
                                                w_if(b, WT_I32);
                                                    w_json_key_eq(b, kb, S4, 9);
                                                w_else(b); w_i32_const(b, 0); w_end(b);
                                                w_i32_eqz(b);
                                                w_if(b, WT_VOID); // L6: hand off to general w_loop with seen = {0,1,3}!
                                                    w_i32_const(b, 11); w_local_set(b, S3);
                                                    w_br(b, 3); // -> L3 general loop
                                                w_end(b);
                                                w_local_get(b, S2); w_i32_const(b, klen + 3); w_i32_add(b); w_local_set(b, S2);
                                                w_json_parse_scalar_val(b, rt, S0, S1, S2, S4, T0, T1, T2, use_tmp);
                                                w_i32_eqz(b); w_br_if(b, 3); // -> L2 bail
                                                w_local_get(b, T1); w_local_set(b, vbase + 2);
                                                w_local_get(b, S2); w_i32_const(b, 1); w_i32_add(b); w_local_get(b, S1); w_i32_eq(b);
                                                w_if(b, WT_VOID); // L6
                                                    w_local_get(b, S0); w_local_get(b, S2); w_i32_add(b); w_i32_load8_u(b, 8);
                                                    w_i32_const(b, 125); w_i32_eq(b);
                                                    w_if(b, WT_VOID); // L7
                                                        w_i32_const(b, 0); w_global_set(b, rt.g_tmp_arena_on);
                                                        w_i64_const(b, JS_HOLE); w_local_set(b, obj_w);
                                                        w_br(b, 7); // -> L0 done!
                                                    w_end(b);
                                                w_end(b);
                                                w_br(b, 3); // -> L2 bail
                                            w_end(b);
                                        }
                                        w_i32_const(b, (1 << fk) - 1); w_local_set(b, S3);
                                        w_br(b, 1); // -> L3 general loop
                                    w_end(b);
                                    w_local_get(b, S2); w_i32_const(b, klen + 3); w_i32_add(b); w_local_set(b, S2);
                                }
                                w_json_parse_scalar_val(b, rt, S0, S1, S2, S4, T0, T1, T2, use_tmp);
                                w_i32_eqz(b); w_br_if(b, 1); // -> L2 bail
                                w_local_get(b, T1); w_local_set(b, vbase + fk);
                            }
                            // Expect final `}` at exact EOF (or hand off to w_loop if extra/dup key so exact error runs!).
                            w_local_get(b, S2); w_i32_const(b, 1); w_i32_add(b); w_local_get(b, S1); w_i32_eq(b);
                            w_if(b, WT_VOID); // L4
                                w_local_get(b, S0); w_local_get(b, S2); w_i32_add(b); w_i32_load8_u(b, 8);
                                w_i32_const(b, 125); w_i32_eq(b);
                                w_if(b, WT_VOID); // L5
                                    w_i32_const(b, 0); w_global_set(b, rt.g_tmp_arena_on);
                                    w_i64_const(b, JS_HOLE); w_local_set(b, obj_w);
                                    w_br(b, 5); // -> L0 done!
                                w_end(b);
                            w_end(b);
                            w_br(b, 1); // -> L2 bail!
                        w_end(b);
                    } else if has_farr && fl.count == 2 && fl.arr_field == 1 && use_tmp {
                        // Straight-line fast path for `{"k0":v0,"k1":[...]}` (zero outer w_loop!).
                        w_block(b, WT_VOID); // L3: br 0 -> general outer w_loop
                            let kb0 = model_atom_bytes(m, ir.json_flat_keys[fl.key_start]);
                            let klen0 = kb0.len;
                            let kb1 = model_atom_bytes(m, ir.json_flat_keys[fl.key_start + 1]);
                            let klen1 = kb1.len;
                            w_local_get(b, S2); w_i32_const(b, klen0 + 3); w_i32_add(b);
                            w_local_get(b, S1); w_i32_ge_u(b); w_br_if(b, 0);
                            w_local_get(b, S0); w_local_get(b, S2); w_i32_add(b); w_local_set(b, S4);
                            w_json_key_eq(b, kb0, S4, 9); w_i32_eqz(b); w_br_if(b, 0);
                            w_local_get(b, S2); w_i32_const(b, klen0 + 3); w_i32_add(b); w_local_set(b, S2);
                            w_json_parse_scalar_val(b, rt, S0, S1, S2, S4, T0, T1, T2, use_tmp);
                            w_i32_eqz(b); w_br_if(b, 1); // -> L2 bail
                            w_local_get(b, T1); w_local_set(b, vbase + 0);
                            w_local_get(b, S2); w_local_get(b, S1); w_i32_ge_u(b); w_br_if(b, 1);
                            w_local_get(b, S0); w_local_get(b, S2); w_i32_add(b); w_local_tee(b, S4);
                            w_i32_load8_u(b, 8); w_local_tee(b, S3);
                            w_i32_const(b, 125); w_i32_eq(b);
                            w_local_get(b, S2); w_i32_const(b, 1); w_i32_add(b); w_local_get(b, S1); w_i32_eq(b); w_i32_and(b);
                            w_if(b, WT_VOID); // L4
                                w_i32_const(b, 0); w_global_set(b, rt.g_tmp_arena_on);
                                w_i64_const(b, JS_HOLE); w_local_set(b, obj_w);
                                w_br(b, 4); // -> L0 done!
                            w_end(b);
                            w_local_get(b, S3); w_i32_const(b, 44); w_i32_ne(b); w_br_if(b, 1);
                            w_local_get(b, S2); w_i32_const(b, 1); w_i32_add(b); w_local_tee(b, S2);
                            w_local_get(b, S1); w_i32_ge_u(b); w_br_if(b, 1);
                            w_local_get(b, S0); w_local_get(b, S2); w_i32_add(b); w_local_tee(b, S4);
                            w_i32_load8_u(b, 8); w_i32_const(b, 34); w_i32_ne(b); w_br_if(b, 1);
                            w_local_get(b, S2); w_i32_const(b, klen1 + 4); w_i32_add(b);
                            w_local_get(b, S1); w_i32_ge_u(b); w_br_if(b, 1);
                            w_json_key_eq(b, kb1, S4, 9); w_i32_eqz(b);
                            w_if(b, WT_VOID); // L4: unexpected key -> hand off to w_loop with seen = 1
                                w_i32_const(b, 1); w_local_set(b, S3);
                                w_br(b, 1); // -> L3 general loop
                            w_end(b);
                            w_local_get(b, S2); w_i32_const(b, klen1 + 3); w_i32_add(b); w_local_set(b, S2);
                            w_local_get(b, S0); w_local_get(b, S2); w_i32_add(b); w_i32_load8_u(b, 8);
                            w_i32_const(b, 91); w_i32_ne(b); w_br_if(b, 1); // not '[' -> L2 bail (normal JSON.parse)
                            w_json_parse_flat_arr(b, rt, m, ir, fl, arr_ptr_w, S0, S1, S2, S4, T0, T1, T2, T3, 1);
                            w_i64_const(b, JS_HOLE); w_local_set(b, vbase + 1);
                            w_local_get(b, S2); w_i32_const(b, 1); w_i32_add(b); w_local_get(b, S1); w_i32_eq(b);
                            w_if(b, WT_VOID); // L4
                                w_local_get(b, S0); w_local_get(b, S2); w_i32_add(b); w_i32_load8_u(b, 8);
                                w_i32_const(b, 125); w_i32_eq(b);
                                w_if(b, WT_VOID); // L5
                                    w_i32_const(b, 0); w_global_set(b, rt.g_tmp_arena_on);
                                    w_i64_const(b, JS_HOLE); w_local_set(b, obj_w);
                                    w_br(b, 5); // -> L0 done!
                                w_end(b);
                            w_end(b);
                            w_br(b, 1); // -> L2 bail!
                        w_end(b);
                    }
                    w_loop(b, WT_VOID);
                        // 1. Key match block: dispatches on i32 `b0` in S4 (zero i64 spill!), stores matched `fk` in T3 & advances S2!
                        w_block(b, WT_VOID);
                            w_local_get(b, S0); w_local_get(b, S2); w_i32_add(b); w_i32_load8_u(b, 9); w_local_set(b, S4);
                            for fk in fl.count {
                                let kb = model_atom_bytes(m, ir.json_flat_keys[fl.key_start + fk]);
                                let klen = kb.len;
                                w_local_get(b, S4); w_i32_const(b, kb[0]); w_i32_eq(b);
                                w_local_get(b, S2); w_i32_const(b, klen + 3); w_i32_add(b);
                                w_local_get(b, S1); w_i32_lt_u(b); w_i32_and(b);
                                w_if(b, WT_VOID);
                                    w_local_get(b, S0); w_local_get(b, S2); w_i32_add(b); w_local_set(b, S4);
                                    w_json_key_eq(b, kb, S4, 9);
                                    w_if(b, WT_VOID);
                                        // Reject duplicate key -> bail so RFC 8259 last-wins runs in fallback.
                                        w_local_get(b, S3); w_i32_const(b, 1 << fk); w_i32_and(b); w_br_if(b, 4);
                                        w_local_get(b, S3); w_i32_const(b, 1 << fk); w_i32_or(b); w_local_set(b, S3);
                                        w_local_get(b, S2); w_i32_const(b, klen + 3); w_i32_add(b); w_local_set(b, S2);
                                        w_i64_const(b, fk); w_local_set(b, T3);
                                        w_br(b, 2);
                                    w_end(b);
                                    w_local_get(b, S4); w_i32_load8_u(b, 9); w_local_set(b, S4);
                                w_end(b);
                            }
                            // Unknown key -> bail to normal JSON.parse!
                            w_br(b, 2);
                        w_end(b);
                        // 2. Shared inline scalar value parser (zero call for true/false/null, 0..99 ints, 0..8B clean strings!).
                        w_block(b, WT_VOID); // L4: br 0 -> value in T1, S2 updated
                            if has_farr && use_tmp {
                                w_local_get(b, S0); w_local_get(b, S2); w_i32_add(b); w_i32_load8_u(b, 8);
                                w_i32_const(b, 91); w_i32_eq(b);
                                w_local_get(b, T3); w_i64_const(b, fl.arr_field); w_i64_eq(b); w_i32_and(b);
                                w_if(b, WT_VOID); // L5
                                    w_json_parse_flat_arr(b, rt, m, ir, fl, arr_ptr_w, S0, S1, S2, S4, T0, T1, T2, T3, 3);
                                    w_i64_const(b, fl.arr_field); w_local_set(b, T3);
                                    w_i64_const(b, JS_HOLE); w_local_set(b, T1);
                                    w_br(b, 1); // -> L4 value parsed
                                w_end(b);
                            }
                            w_json_parse_scalar_val(b, rt, S0, S1, S2, S4, T0, T1, T2, use_tmp);
                            w_i32_eqz(b); w_br_if(b, 2);
                        w_end(b);
                        // 3. Store parsed value T1 into matched field local `vbase + fk` (nested if/else).
                        for fk in fl.count {
                            if fk + 1 < fl.count {
                                w_local_get(b, T3); w_i64_const(b, fk); w_i64_eq(b);
                                w_if(b, WT_VOID);
                                    w_local_get(b, T1); w_local_set(b, vbase + fk);
                                w_else(b);
                            } else {
                                w_local_get(b, T1); w_local_set(b, vbase + fk);
                            }
                        }
                        for _ in fl.count - 1 { w_end(b); }
                        // Check separator `,` or closing `}` at exact EOF!
                        w_local_get(b, S2); w_local_get(b, S1); w_i32_ge_u(b); w_br_if(b, 1);
                        w_local_get(b, S0); w_local_get(b, S2); w_i32_add(b); w_i32_load8_u(b, 8); w_local_tee(b, S4);
                        w_i32_const(b, 44); w_i32_eq(b); // ','
                        w_if(b, WT_VOID);
                            w_local_get(b, S2); w_i32_const(b, 1); w_i32_add(b); w_local_tee(b, S2);
                            w_local_get(b, S1); w_i32_ge_u(b); w_br_if(b, 2);
                            w_local_get(b, S0); w_local_get(b, S2); w_i32_add(b); w_i32_load8_u(b, 8);
                            w_i32_const(b, 34); w_i32_ne(b); w_br_if(b, 2);
                            w_br(b, 1);
                        w_end(b);
                        w_local_get(b, S4); w_i32_const(b, 125); w_i32_eq(b); // '}'
                        w_local_get(b, S2); w_i32_const(b, 1); w_i32_add(b); w_local_get(b, S1); w_i32_eq(b); w_i32_and(b);
                        w_if(b, WT_VOID);
                            if use_tmp { w_i32_const(b, 0); w_global_set(b, rt.g_tmp_arena_on); }
                            w_i64_const(b, JS_HOLE); w_local_set(b, obj_w);
                            w_br(b, 4);
                        w_end(b);
                        w_br(b, 1);
                    w_end(b);
                w_end(b);
                if use_tmp {
                    w_local_get(b, S5); w_global_set(b, rt.g_tmp_ptr);
                    w_i32_const(b, 0); w_global_set(b, rt.g_tmp_arena_on);
                }
                if has_farr { w_i64_const(b, 0); w_local_set(b, arr_ptr_w); }
            w_end(b);
        }
        // Fallback: exact normal `JSON.parse` (handles non-strings, whitespace, escapes, extra/dup keys, SyntaxError!).
        if op.b == 1 && rt.fn_json_parse_try >= 0 && rt.g_try_exn >= 0 {
                w_local_get(b, save_w);
            w_i32_const(b, fl.use_tmp);
            w_i32_const(b, silent_bit);
            w_call(b, rt.fn_json_parse_try); w_local_tee(b, T1);
            w_i64_const(b, JS_HOLE); w_i64_eq(b); w_br_if(b, 1);
            w_local_get(b, T1); w_local_set(b, obj_w);
        } else {
            w_local_get(b, save_w);
            cg_emit_intrinsic(b, wm, rt, m, IrOp { code: IR_INTRINSIC, a: INTR_JSON_PARSE, b: fl.use_tmp }, T0, T1, T2, T3, S0, S1, S2, S3, F0);
            w_local_set(b, obj_w);
        }
    w_end(b);
}

// Shorter functions start their trace frame without a call.
const INLINE_ENTER_OPS: i64 = 80;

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
    var has_prop_set = false;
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
        if c == IR_PROP_SET || c == IR_ELEM_SET { has_prop_set = true; }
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
    let S4: i64 = param_count + 4;
    let S5: i64 = param_count + 5;
    // Structured catches in a resumable body must not overwrite GEN_SP.
    let try_sp_base: i64 = if is_gen { GEN_SP + 1 } else { param_count + 6 };
    let try_silent_base: i64 = try_sp_base + try_count;
    let floor = try_silent_base + (if rt.g_catch_silent >= 0 { try_count } else { 0 });
    let owner_base = floor + (if checkpoint { 1 } else { 0 });
    let callback_ok = owner_base + owner_count + ints;
    let has_tmp_mark = f.uses_tmp_arena && rt.g_tmp_ptr >= 0;
    let func_tmp_mark = callback_ok + (if callback_site >= 0 { 1 } else { 0 });
    // Check if this function has an active zero-alloc `IrSplitKv` view plan.
    var kv_view_idx: i64 = -1;
    var kv_view_start: i64 = -1;
    var kv_view_end: i64 = -1;
    if !is_gen {
        for j in f.ops_len {
            let op = ir.ops[f.ops_start + j];
            if op.code == IR_SPLIT_KV_INIT && op.a >= 0 && op.a < ir.split_kvs.len {
                let kv = ir.split_kvs[op.a];
                if kv.key_view || kv.val_view {
                    kv_view_idx = op.a;
                    kv_view_start = j;
                    // Find matching `IR_ELSE` depth 0.
                    var k = j + 1;
                    var nd: i64 = 0;
                    while k < f.ops_len {
                        let kc = ir.ops[f.ops_start + k].code;
                        if kc == IR_BLOCK || kc == IR_LOOP || kc == IR_IF || kc == IR_IF_VAL || kc == IR_IF_CLEAN ||
                           kc == IR_JSON_TRY || kc == IR_SPLIT_INIT || kc == IR_SPLIT_KV_INIT || kc == IR_CONST_LIT || kc == IR_TRY_BEGIN { nd += 1; }
                        else if kc == IR_END || kc == IR_CONST_LIT_END || kc == IR_TRY_END { nd -= 1; }
                        else if kc == IR_ELSE && nd == 0 { kv_view_end = k; break; }
                        k += 1;
                    }
                    break;
                }
            }
        }
    }
    let kv_view_base = func_tmp_mark + (if has_tmp_mark { 1 } else { 0 });
    // kv_view_base+0 = kstart, +1 = klen (-1 if materialized), +2 = vstart, +3 = vlen (-1 if materialized)
    let i32_opt_base = kv_view_base + (if kv_view_idx >= 0 { 4 } else { 0 });
    let i32_opt_count = if !is_gen { f.i32_locals_count } else { 0 };
    let has_param_i32 = !is_gen && f.i32_param_loc >= 0;
    let param_i32_loc = i32_opt_base + i32_opt_count;
    let param_u30_loc = param_i32_loc + 1;
    var i32_loc_map: i64[>..] = [];
    var i32_is_bit: bool[>..] = [];
    if i32_opt_count > 0 {
        i32_loc_map.resize(f.local_count, -1);
        i32_is_bit.resize(f.local_count, false);
        for k in i32_opt_count {
            let raw = ir.i32_locals[f.i32_locals_start + k];
            let loc = raw & ((1 << 20) - 1);
            i32_loc_map[loc] = i32_opt_base + k;
            i32_is_bit[loc] = (raw & (1 << 20)) != 0;
        }
    }
    // A throw skips the end of the trace frames that it leaves, so every
    // handler restores the depth that its function started at. A function
    // without handlers leaves that to its callers.
    let outer_try = is_gen || has_tmp_mark;
    var has_frames = outer_try;
    for j in f.ops_len { if ir.ops[f.ops_start + j].code == IR_TRY_BEGIN { has_frames = true; break; } }
    let frame_mark = if has_frames { param_i32_loc + (if has_param_i32 { 2 } else { 0 }) } else { -1 };
    // Counters have a second local with the count as an i64. The maps are
    // needed before its place is known.
    var counts: i64[>..] = [];
    var whole: bool[>..] = [];
    if !is_gen { whole_locals(ir, f, i32_loc_map[..], whole); }
    for w in whole { if w { counts.resize(f.local_count, 0); break; } }
    for l in counts.len { if !whole[l] { counts[l] = -1; } }
    var names_of: i64[>..] = [];
    if !is_gen && rt.g_enum_at >= 0 { enum_names(ir, f, names_of); }
    var items: ItemView[>..] = [];
    var stores: i64[>..] = [];  // for the first operation of a counted key, the store that takes it
    var loose: i64[>..] = [];   // for other accesses, their view
    if counts.len > 0 || !is_gen && rt.view_kinds != 0 { item_views(ir, f, whole[..], stores, loose, items); }
    if rt.view_kinds == 0 { items.clear(); loose.clear(); }
    let item_words = param_i32_loc + (if has_param_i32 { 2 } else { 0 }) + (if has_frames { 1 } else { 0 });
    for k in items.len { items[k].words = item_words + k * VIEW_WORDS; }
    var receivers = Receivers {};
    var field_frame: i64 = -1; // the inlined function whose accesses to fields enter its frame by themselves
    if !is_gen && rt.ic_base > 0 { plan_receivers(m, ir, f, receivers); }
    let receiver_base = item_words + items.len * VIEW_WORDS;
    let num_i32_locals = receiver_base + receivers.ready.len - param_count;
    if has_tmp_mark {
        w_global_get(b, rt.g_tmp_ptr); w_local_set(b, func_tmp_mark);
    }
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
    var tree = NumTree {};
    var num_temps: i64 = 0;
    if !is_gen {
        for at in f.ops_len {
            if num_starts(ir.ops[f.ops_start + at].code) && num_plan(tree, ir, f, at, f.ops_len, i32_loc_map[..], i32_is_bit[..], counts[..], owners[..]) &&
               tree.temps > num_temps { num_temps = tree.temps; }
        }
    }
    let num_temp_base = js_loc_base + f.local_count + plan.max_depth;
    var num_i64_locals: i64 = 6 + f.local_count + plan.max_depth + num_temps;
    for l in counts.len { if whole[l] { counts[l] = i64_base + num_i64_locals; num_i64_locals += 1; } }
    let COUNT: i64 = i64_base + 4;
    var mirrors: Mirror[>..] = [];
    var views: TextView[>..] = [];
    if counts.len > 0 { text_views(ir, f, whole[..], views); }
    // Checkpoints save the other locals.
    var kept: i64[>..] = [];
    for l in counts.len { if counts[l] < 0 { kept.push(js_loc_base + l); } }
    for k in views.len { views[k].length = i64_base + num_i64_locals; num_i64_locals += 1; }
    for k in items.len { items[k].length = i64_base + num_i64_locals; num_i64_locals += 1; }
    var groups: FieldGroup[>..] = [];
    if !is_gen && rt.fn_set_cached >= 0 && rt.ic_base > 0 { field_groups(m, ir, f, groups); }
    let field_base = i64_base + num_i64_locals;
    for g in groups { num_i64_locals = max(num_i64_locals, field_base - i64_base + g.count); }
    var direct_call: i64 = -1;  // offset of a call that finds its own method
    var direct_cache: i64 = 0;
    var direct_adapter: i64 = -1;
    var group: i64 = 0;         // next group of writes
    var waiting: i64 = 0;       // writes of it so far
    var item: i64 = -1;     // index of the view of the counted operation
    var counted: i64 = -1;  // offset of the operation whose key is in COUNT
    var viewed: i64 = -1;   // the length of the text that it reads, if known
    let F0: i64 = i64_base + num_i64_locals;

    let legacy = fid > 0 && opt_is_legacy(f);
    let name = if fid == 0 { rt_static_str(wm, rt, m, "<script>") }
               else if f.name_atom > 0 { rt_static_str_atom(wm, rt, m, f.name_atom) }
               else { rt_static_str(wm, rt, m, "<anonymous>") };
    let marker: i64 = if (f.flags & FN_EVAL) != 0 && !f.is_strict { -1 } else { 0 };
    if rt.fn_trace_enter >= 0 && !(is_fast && (rt.js_hinted[fid] || f.ops_len < INLINE_ENTER_OPS)) && !legacy && marker == 0 {
        w_i32_const(b, name); w_call(b, rt.fn_trace_enter);
    } else {
        cg_trace_enter(b, wm, rt, m, name, legacy, marker, S0);
    }
    if has_frames { w_global_get(b, rt.g_trace_depth); w_local_set(b, frame_mark); }
    if outer_try { w_block(b, WT_I64); w_try_table_catch(b, WT_VOID, rt.tag_js_exn, 0); }

    if (f.flags & FN_CONSTRUCTOR) != 0 && !is_fast {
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
    var ir_block_try: i64[>..] = [];
    var branches = BranchPlan {};
    if !is_gen { branch_plan(branches, ir, f); }
    var jumps: i64 = 0;         // operands of conditions so far
    var arms: bool[>..] = [];   // for each open label, whether a block for its `else` is open

    var replacement_end: i64 = -1;
    var split_local: i64 = -1;
    var append_end: i64 = -1;
    var i: i64 = 0;
    while i < f.ops_len {
        if i == append_end { w_end(b); append_end = -1; }
        let op = ir.ops[f.ops_start + i];
        let c = op.code;
        i += 1;

        if i > 1 && branches.roles.len > 0 && branches.leaf_at[i - 2] >= 0 {
            let leaf = branches.leaves[branches.leaf_at[i - 2]];
            jumps += 1;
            if leaf.opens > 0 && branches.roles[i - 1] == BRANCH_IF {
                // The only operand, and it had no short form: a plain `if`.
                branches.roles[i - 1] = 0;
                let other = opt_find_else(ir, f.ops_start + i - 1, f.ops_start + f.ops_len);
                if other >= 0 { branches.roles[other - f.ops_start] = 0; }
            } else {
                if leaf.opens > 0 { w_local_set(b, S0); cg_open_blocks(b, leaf); w_local_get(b, S0); }
                if !leaf.jump_if { w_i32_eqz(b); }
                w_br_if(b, leaf.depth + (if leaf.outer >= 0 { cg_label_depth(arms[..], leaf.outer) } else { 0 }));
                for _ in leaf.closes { w_end(b); }
            }
        }
        if branches.roles.len > 0 && branches.roles[i - 1] != 0 && branches.roles[i - 1] != BRANCH_LEAVES {
            let role = branches.roles[i - 1];
            if role == BRANCH_IF { ir_block_try.push(try_catch_stack.len); arms.push(opt_find_else(ir, f.ops_start + i - 1, f.ops_start + f.ops_len) >= 0); }
            else if role == BRANCH_ELSE { w_br(b, 1); w_end(b); arms[arms.len - 1] = false; }
            continue;
        }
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
                gen_terminate(b, wm, rt, m, plan, ir, f, i - 1, js_loc_base, frame_mark, saves);
                continue;
            }
        }
        // Each successful replacement returns another primitive string.
        // No JS executes between pairs, so one guard covers the whole chain.
        if !is_gen && replacement_end < 0 && c == IR_LOCAL_TEE && op.b > 0 {
            let guard_fn = if op.c >= 0 && ir.replacements[op.c].replace_all { rt.fn_replace_all_guard } else { rt.fn_split_join_guard };
            if rt.g_intrinsic_dirty >= 0 {
                w_local_set(b, T0);
                w_global_get(b, rt.g_intrinsic_dirty); w_i32_eqz(b);
                w_if(b, WT_I32);
                    w_has_tag_local(b, T0, TAG_STR);
                w_else(b);
                    w_local_get(b, T0); w_call(b, guard_fn);
                w_end(b);
            } else {
                w_local_tee(b, T0); w_call(b, guard_fn);
            }
            if op.c < -1 {
                let plan = ir.splits[-2-op.c];
                let sep_b = model_atom_bytes(m, ir.ops[f.ops_start+i+2].a)[0] as! i64;
                split_local = js_loc_base + plan.local;
                w_if(b, WT_I64);
                    // Inline 8-byte SWAR `split_offsets` with S3 = bit-shift (0, 16, 32, ...) & unrolled len <= 16 fast path!
                    w_block(b, WT_I64);
                        w_local_get(b, T0); w_i32_wrap_i64(b); w_local_tee(b, S0); w_i32_load(b, 0); w_local_tee(b, S1);
                        w_i32_const(b, 32766); w_i32_gt_u(b);
                        w_if(b, WT_VOID); w_i64_const(b, 0); w_br(b, 1); w_end(b);
                        w_i32_const(b, 0); w_local_set(b, S3); // bit shift (field_count * 16)
                        w_i64_const(b, 0); w_local_set(b, T1); // packed ends
                        w_local_get(b, S1); w_i32_const(b, 16); w_i32_le_u(b);
                        w_if(b, WT_VOID);
                            // Fast unrolled 0..16B path (zero outer loop, zero S2 counter!).
                            w_local_get(b, S1); w_i32_const(b, 8); w_i32_le_u(b);
                            w_if(b, WT_VOID);
                                w_local_get(b, S1);
                                w_if(b, WT_VOID);
                                    w_i32_const(b, 8); w_local_get(b, S1); w_i32_sub(b); w_i32_const(b, 3); w_i32_shl(b);
                                    w_i64_extend_i32_u(b); w_local_set(b, T3);
                                    w_local_get(b, S0); w_local_get(b, S1); w_i32_add(b); w_i64_load(b, 0);
                                    w_local_get(b, T3); w_i64_shr_u(b); w_local_set(b, T2);
                                    w_swar_eq(b, T2, sep_b, T2);
                                    w_i64_const(b, -1); w_local_get(b, T3); w_i64_shr_u(b); w_i64_and(b); w_local_tee(b, T2);
                                    w_i64_const(b, 0); w_i64_ne(b);
                                    w_if(b, WT_VOID);
                                        w_loop(b, WT_VOID);
                                            w_local_get(b, T1);
                                            w_local_get(b, T2); w_i64_ctz(b); w_i64_const(b, 3); w_i64_shr_u(b);
                                            w_local_get(b, S3); w_i64_extend_i32_u(b); w_i64_shl(b);
                                            w_i64_const(b, 0); w_local_get(b, S3); w_i32_const(b, 48); w_i32_lt_u(b); w_select(b);
                                            w_i64_or(b); w_local_set(b, T1);
                                            w_local_get(b, S3); w_i32_const(b, 16); w_i32_add(b); w_local_set(b, S3);
                                            w_local_get(b, T2); w_local_get(b, T2); w_i64_const(b, 1); w_i64_sub(b); w_i64_and(b);
                                            w_local_tee(b, T2); w_i64_const(b, 0); w_i64_ne(b); w_br_if(b, 0);
                                        w_end(b);
                                    w_end(b);
                                w_end(b);
                            w_else(b);
                                // 9..16B: word 0 `[0..7]` + shifted word 1 `[8..S1-1]`, zero outer loop!
                                w_local_get(b, S0); w_i64_load(b, 8); w_local_set(b, T2);
                                w_swar_eq(b, T2, sep_b, T3); w_local_tee(b, T2);
                                w_i64_const(b, 0); w_i64_ne(b);
                                w_if(b, WT_VOID);
                                    w_loop(b, WT_VOID);
                                        w_local_get(b, T1);
                                        w_local_get(b, T2); w_i64_ctz(b); w_i64_const(b, 3); w_i64_shr_u(b);
                                        w_local_get(b, S3); w_i64_extend_i32_u(b); w_i64_shl(b);
                                        w_i64_const(b, 0); w_local_get(b, S3); w_i32_const(b, 48); w_i32_lt_u(b); w_select(b);
                                        w_i64_or(b); w_local_set(b, T1);
                                        w_local_get(b, S3); w_i32_const(b, 16); w_i32_add(b); w_local_set(b, S3);
                                        w_local_get(b, T2); w_local_get(b, T2); w_i64_const(b, 1); w_i64_sub(b); w_i64_and(b);
                                        w_local_tee(b, T2); w_i64_const(b, 0); w_i64_ne(b); w_br_if(b, 0);
                                    w_end(b);
                                w_end(b);
                                w_i32_const(b, 16); w_local_get(b, S1); w_i32_sub(b); w_i32_const(b, 3); w_i32_shl(b);
                                w_i64_extend_i32_u(b); w_local_set(b, T3);
                                w_local_get(b, S0); w_local_get(b, S1); w_i32_add(b); w_i64_load(b, 0);
                                w_local_get(b, T3); w_i64_shr_u(b); w_local_set(b, T2);
                                w_swar_eq(b, T2, sep_b, T2);
                                w_i64_const(b, -1); w_local_get(b, T3); w_i64_shr_u(b); w_i64_and(b); w_local_tee(b, T2);
                                w_i64_const(b, 0); w_i64_ne(b);
                                w_if(b, WT_VOID);
                                    w_loop(b, WT_VOID);
                                        w_local_get(b, T1);
                                        w_local_get(b, T2); w_i64_ctz(b); w_i64_const(b, 3); w_i64_shr_u(b);
                                        w_i64_const(b, 8); w_i64_add(b);
                                        w_local_get(b, S3); w_i64_extend_i32_u(b); w_i64_shl(b);
                                        w_i64_const(b, 0); w_local_get(b, S3); w_i32_const(b, 48); w_i32_lt_u(b); w_select(b);
                                        w_i64_or(b); w_local_set(b, T1);
                                        w_local_get(b, S3); w_i32_const(b, 16); w_i32_add(b); w_local_set(b, S3);
                                        w_local_get(b, T2); w_local_get(b, T2); w_i64_const(b, 1); w_i64_sub(b); w_i64_and(b);
                                        w_local_tee(b, T2); w_i64_const(b, 0); w_i64_ne(b); w_br_if(b, 0);
                                    w_end(b);
                                w_end(b);
                            w_end(b);
                        w_else(b);
                            w_i32_const(b, 0); w_local_set(b, S2); // cursor
                            w_block(b, WT_VOID); w_loop(b, WT_VOID);
                                w_local_get(b, S2); w_i32_const(b, 8); w_i32_add(b); w_local_get(b, S1); w_i32_gt_u(b); w_br_if(b, 1);
                                w_local_get(b, S0); w_local_get(b, S2); w_i32_add(b); w_i64_load(b, 8); w_local_set(b, T2);
                                w_swar_eq(b, T2, sep_b, T3); w_local_tee(b, T2);
                                w_i64_const(b, 0); w_i64_ne(b);
                                w_if(b, WT_VOID);
                                    w_loop(b, WT_VOID);
                                        w_local_get(b, T1);
                                        w_local_get(b, S2); w_local_get(b, T2); w_i64_ctz(b); w_i32_wrap_i64(b);
                                        w_i32_const(b, 3); w_i32_shr_u(b); w_i32_add(b); w_i64_extend_i32_u(b);
                                        w_local_get(b, S3); w_i64_extend_i32_u(b); w_i64_shl(b);
                                        w_i64_const(b, 0); w_local_get(b, S3); w_i32_const(b, 48); w_i32_lt_u(b); w_select(b);
                                        w_i64_or(b); w_local_set(b, T1);
                                        w_local_get(b, S3); w_i32_const(b, 16); w_i32_add(b); w_local_set(b, S3);
                                        w_local_get(b, T2); w_local_get(b, T2); w_i64_const(b, 1); w_i64_sub(b); w_i64_and(b);
                                        w_local_tee(b, T2); w_i64_const(b, 0); w_i64_ne(b); w_br_if(b, 0);
                                    w_end(b);
                                w_end(b);
                                w_local_get(b, S2); w_i32_const(b, 8); w_i32_add(b); w_local_set(b, S2);
                                w_br(b, 0);
                            w_end(b); w_end(b);
                            w_local_get(b, S2); w_local_get(b, S1); w_i32_lt_u(b);
                            w_if(b, WT_VOID);
                                w_i32_const(b, 8); w_local_get(b, S1); w_local_get(b, S2); w_i32_sub(b); w_i32_sub(b);
                                w_i32_const(b, 3); w_i32_shl(b); w_i64_extend_i32_u(b); w_local_set(b, T3);
                                w_local_get(b, S0); w_local_get(b, S1); w_i32_add(b); w_i64_load(b, 0);
                                w_local_get(b, T3); w_i64_shr_u(b); w_local_set(b, T2);
                                w_swar_eq(b, T2, sep_b, T2);
                                w_i64_const(b, -1); w_local_get(b, T3); w_i64_shr_u(b); w_i64_and(b); w_local_tee(b, T2);
                                w_i64_const(b, 0); w_i64_ne(b);
                                w_if(b, WT_VOID);
                                    w_loop(b, WT_VOID);
                                        w_local_get(b, T1);
                                        w_local_get(b, S2); w_local_get(b, T2); w_i64_ctz(b); w_i32_wrap_i64(b);
                                        w_i32_const(b, 3); w_i32_shr_u(b); w_i32_add(b); w_i64_extend_i32_u(b);
                                        w_local_get(b, S3); w_i64_extend_i32_u(b); w_i64_shl(b);
                                        w_i64_const(b, 0); w_local_get(b, S3); w_i32_const(b, 48); w_i32_lt_u(b); w_select(b);
                                        w_i64_or(b); w_local_set(b, T1);
                                        w_local_get(b, S3); w_i32_const(b, 16); w_i32_add(b); w_local_set(b, S3);
                                        w_local_get(b, T2); w_local_get(b, T2); w_i64_const(b, 1); w_i64_sub(b); w_i64_and(b);
                                        w_local_tee(b, T2); w_i64_const(b, 0); w_i64_ne(b); w_br_if(b, 0);
                                    w_end(b);
                                w_end(b);
                            w_end(b);
                        w_end(b);
                        w_local_get(b, T1);
                        w_local_get(b, S1); w_i64_extend_i32_u(b);
                        w_local_get(b, S3); w_i64_extend_i32_u(b); w_i64_shl(b);
                        w_i64_const(b, 0); w_local_get(b, S3); w_i32_const(b, 48); w_i32_lt_u(b); w_select(b);
                        w_i64_or(b); w_local_set(b, T1);
                        w_local_get(b, S3); w_i32_const(b, 4); w_i32_shr_u(b); w_i32_const(b, 1); w_i32_add(b); w_local_tee(b, S3);
                        w_i32_const(b, plan.last); w_i32_le_u(b);
                        w_if(b, WT_VOID); w_i64_const(b, 0); w_br(b, 1); w_end(b);
                        w_local_get(b, S3); w_i64_extend_i32_u(b); w_i64_const(b, 48); w_i64_shl(b);
                        w_local_get(b, T1); w_i64_or(b);
                    w_end(b);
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
                    let sep_bytes = model_atom_bytes(m, sep);
                    if sep_bytes.len == 1 && sep_bytes[0] < 128 && rt.fn_str_alloc >= 0 {
                        let sep_ch = sep_bytes[0] as! i64;
                        w_local_get(b, T0); w_i32_wrap_i64(b); w_local_tee(b, S0); w_i32_load(b, 0); w_local_set(b, S1);
                        w_i32_const(b, 0); w_local_set(b, S2);
                        // Zero-spill 8-byte SWAR scan (`S2 + 8 <= S1`) + single shifted tail check (`S2 < S1`)!
                        w_block(b, WT_I64);
                            w_block(b, WT_VOID); // br 0 -> found at S2
                                w_block(b, WT_VOID); w_loop(b, WT_VOID);
                                    w_local_get(b, S2); w_i32_const(b, 8); w_i32_add(b); w_local_get(b, S1); w_i32_gt_u(b); w_br_if(b, 1);
                                    w_local_get(b, S0); w_local_get(b, S2); w_i32_add(b); w_i64_load(b, 8); w_local_set(b, T1);
                                    w_swar_eq(b, T1, sep_ch, T3); w_local_tee(b, T1);
                                    w_i64_const(b, 0); w_i64_ne(b);
                                    w_if(b, WT_VOID);
                                        w_local_get(b, S2); w_local_get(b, T1); w_i64_ctz(b); w_i32_wrap_i64(b);
                                        w_i32_const(b, 3); w_i32_shr_u(b); w_i32_add(b); w_local_set(b, S2);
                                        w_br(b, 3);
                                    w_end(b);
                                    w_local_get(b, S2); w_i32_const(b, 8); w_i32_add(b); w_local_set(b, S2);
                                    w_br(b, 0);
                                w_end(b); w_end(b);
                                w_local_get(b, S2); w_local_get(b, S1); w_i32_lt_u(b);
                                w_if(b, WT_VOID);
                                    w_i32_const(b, 8); w_local_get(b, S1); w_local_get(b, S2); w_i32_sub(b); w_i32_sub(b);
                                    w_i32_const(b, 3); w_i32_shl(b); w_i64_extend_i32_u(b); w_local_set(b, T2);
                                    w_local_get(b, S0); w_local_get(b, S1); w_i32_add(b); w_i64_load(b, 0);
                                    w_local_get(b, T2); w_i64_shr_u(b); w_local_set(b, T1);
                                    w_swar_eq(b, T1, sep_ch, T3);
                                    w_i64_const(b, -1); w_local_get(b, T2); w_i64_shr_u(b); w_i64_and(b); w_local_tee(b, T1);
                                    w_i64_const(b, 0); w_i64_ne(b);
                                    w_if(b, WT_VOID);
                                        w_local_get(b, S2); w_local_get(b, T1); w_i64_ctz(b); w_i32_wrap_i64(b);
                                        w_i32_const(b, 3); w_i32_shr_u(b); w_i32_add(b); w_local_set(b, S2);
                                        w_br(b, 2);
                                    w_end(b);
                                w_end(b);
                                w_local_get(b, T0); w_br(b, 2);
                            w_end(b);
                            w_emit_str_prefix_alloc(b, rt, S0, S2, S3, S4, T1, T2);
                        w_end(b);
                    } else {
                        w_local_get(b, T0); w_i32_wrap_i64(b);
                        w_i32_const(b, rt_static_str_atom(wm, rt, m, sep));
                        w_i32_const(b, 0); w_call(b, rt.fn_str_index_of); w_local_tee(b, S0);
                        w_i32_const(b, -1); w_i32_eq(b);
                        w_if(b, WT_I64); w_local_get(b, T0);
                        w_else(b);
                            w_local_get(b, T0); w_i32_wrap_i64(b); w_i32_const(b, 0);
                            w_local_get(b, S0); w_call(b, rt.fn_str_slice);
                        w_end(b);
                    }
                } else {
                    w_local_get(b, T0);
                    w_i32_const(b, cg_replace_map(wm, rt, m, ir, op.c));
                    w_call(b, rt.fn_replace_map);
                }
                replacement_end = i - 1 + op.b;
            w_else(b);
                w_local_get(b, T0);
        }
        if counts.len > 0 && kv_view_idx < 0 && replacement_end < 0 && (c == IR_LOCAL_GET || c == IR_NUM) {
            let run = whole_run(ir, f, i - 1, whole[..]);
            let next = if run.end >= 0 && run.end < f.ops_len { ir.ops[f.ops_start + run.end] } else { IrOp {} };
            let stored = if run.end >= 0 && stores.len > 0 { stores[i - 1] } else { -1 };
            let keyed = !run.store && (stored >= 0 || next.code == IR_ELEM_GET && next.a == 0 && next.c >= 0 && next.b == 1 || next.code == IR_INTRINSIC && next.a == INTR_STR_CHAR_CODE_AT);
            let at = i - 1;
            // A count next to a length, of which only the order matters.
            var close = run.end + 1;
            var unchecked = false;
            while run.end >= 0 && close < f.ops_len && (ir.ops[f.ops_start + close].code == IR_NOP || ir.ops[f.ops_start + close].code == IR_CHECK_TDZ) {
                if ir.ops[f.ops_start + close].code == IR_CHECK_TDZ { unchecked = true; }
                close += 1;
            }
            if run.end >= 0 && !run.store && append_end < i && close + 2 < f.ops_len && next.code == IR_LOCAL_GET && (next.a >= counts.len || counts[next.a] < 0) &&
               (i32_opt_count == 0 || i32_loc_map[next.a] < 0) &&
               ir.ops[f.ops_start + close].code == IR_PROP_GET && ir.ops[f.ops_start + close].a == ATOM_LENGTH && ir.ops[f.ops_start + close].c == 0 && ir.ops[f.ops_start + close].b >= 0 &&
               ir.ops[f.ops_start + close + 1].code >= IR_LT && ir.ops[f.ops_start + close + 1].code <= IR_GE && branches.roles.len > 0 && cg_compare_leaf(ir, f, branches, close + 2) {
                if c == IR_NUM { w_i64_const(b, op.num as! i64); } else { w_local_get(b, counts[op.a]); }
                cg_count_steps(b, mirrors, ir, f, i, run.end, counts[..], js_loc_base);
                w_local_set(b, COUNT);
                let kind = ir.ops[f.ops_start + close + 1].code;
                let negated = ir.ops[f.ops_start + close + 2].code == IR_NOT;
                i = close + (if negated { 4 } else { 3 });
                let leaf = branches.leaves[branches.leaf_at[i - 1]];
                branches.leaf_at[i - 1] = -1;
                jumps += 1;
                cg_open_blocks(b, leaf);
                let depth = leaf.depth + (if leaf.outer >= 0 { cg_label_depth(arms[..], leaf.outer) } else { 0 });
                var text: i64 = -1;
                for v in views { if v.text == next.a && v.from < at && at < v.end { text = v.length; } }
                cg_count_length(b, rt, COUNT, js_loc_base + next.a, text, items[..], cg_item_view(items[..], at, next.a), kind, leaf.jump_if != negated, depth, unchecked, T0, T1, S0, S1);
                for _ in leaf.closes { w_end(b); }
                continue;
            }
            if run.end >= 0 && (append_end < i || run.end <= append_end) && (run.store || keyed) {
                if c == IR_NUM { w_i64_const(b, op.num as! i64); } else { w_local_get(b, counts[op.a]); }
                cg_count_steps(b, mirrors, ir, f, i, run.end, counts[..], js_loc_base);
                i = run.end;
                if !run.store {
                    // The value itself is only made where the short way ends.
                    if stored >= 0 {
                        stores[stored] = -3 - cg_item_view(items[..], at, view_receiver(ir, f, at, whole[..]));
                        continue;
                    }
                    w_local_set(b, COUNT);
                    counted = run.end; viewed = -1; item = -1;
                    if items.len > 0 && next.code == IR_ELEM_GET { item = cg_item_view(items[..], at, view_receiver(ir, f, at, whole[..])); }
                    if views.len > 0 && next.code == IR_INTRINSIC {
                        let text = view_receiver(ir, f, at, whole[..]);
                        for v in views { if v.text == text && v.from < at && at < v.end { viewed = v.length; } }
                    }
                }
                continue;
            }
        }
        if c == IR_LOCAL_GET && !is_gen && kv_view_idx < 0 && replacement_end < 0 && append_end < i && i >= 2 &&
           (ir.ops[f.ops_start + i - 2].code == IR_BLOCK || ir.ops[f.ops_start + i - 2].code == IR_BR_IF) {
            var cases: SwitchCase[>..] = [];
            let end = switch_cases(m, ir, f, i - 1, cases);
            if end >= 0 {
                var labels: i64[>..] = [];
                let whole = i32_opt_count > 0 && i32_loc_map[op.a] >= 0;
                let count = if op.a < counts.len { counts[op.a] } else { -1 };
                w_block(b, WT_VOID);
                if cases[0].atom >= 0 {
                    if whole || count >= 0 { w_br(b, 0); }
                    w_local_get(b, js_loc_base + op.a); w_i32_const(b, text_table(wm, rt, m, cases[..])); w_call(b, text_case(wm, rt));
                    for case in cases { labels.push(1 + cg_label_depth(arms[..], case.label)); }
                } else {
                    let low, high = case_range(cases[..]);
                    if whole { w_local_get(b, i32_loc_map[op.a]); }
                    else if count >= 0 {
                        w_local_get(b, count); w_i64_const(b, low); w_i64_lt_s(b); w_br_if(b, 0);
                        w_local_get(b, count); w_i64_const(b, high); w_i64_gt_s(b); w_br_if(b, 0);
                        w_local_get(b, count); w_i32_wrap_i64(b);
                    } else {
                        w_local_get(b, js_loc_base + op.a); w_f64_reinterpret_i64(b); w_local_tee(b, F0);
                        w_i32_trunc_sat_f64_s(b); w_local_tee(b, S0); w_f64_convert_i32_s(b); w_local_get(b, F0); w_f64_ne(b); w_br_if(b, 0);
                        w_local_get(b, S0);
                    }
                    if low != 0 { w_i32_const(b, low); w_i32_sub(b); }
                    labels.resize(high - low + 1, 0);
                    for case in cases { if labels[case.number - low] == 0 { labels[case.number - low] = 1 + cg_label_depth(arms[..], case.label); } }
                }
                w_br_table(b, labels[..], 0);
                w_end(b);
                if branches.roles.len > 0 { for k in i - 1 .. end { if branches.leaf_at[k] >= 0 { jumps += 1; } } }
                i = end;
                continue;
            }
        }
        if c == IR_LOCAL_GET && !is_gen && kv_view_idx < 0 && replacement_end < 0 && append_end < i && i + 2 < f.ops_len &&
           ir.ops[f.ops_start + i + 1].code == IR_MOD && literal_divisor(ir.ops[f.ops_start + i]) > 0 &&
           (op.a < counts.len && counts[op.a] >= 0 || i32_opt_count > 0 && i32_loc_map[op.a] >= 0) {
            // A remainder as an index never becomes a float. Where its sign
            // matters it isn't an index.
            let next = ir.ops[f.ops_start + i + 2];
            if next.code == IR_ELEM_GET && next.a == 0 && next.c >= 0 && next.b == 1 {
                let by = literal_divisor(ir.ops[f.ops_start + i]);
                if op.a < counts.len && counts[op.a] >= 0 { w_local_get(b, counts[op.a]); w_i64_const(b, by); w_i64_rem_s(b); }
                else { w_local_get(b, i32_loc_map[op.a]); w_i32_const(b, by); w_i32_rem_s(b); w_i64_extend_i32_s(b); }
                w_local_set(b, COUNT);
                i += 2;
                counted = i; viewed = -1; item = -1;
                continue;
            }
        }
        if !is_gen && kv_view_idx < 0 && replacement_end < 0 && num_starts(c) &&
           num_plan(tree, ir, f, i - 1, if append_end > i { append_end } else { f.ops_len }, i32_loc_map[..], i32_is_bit[..], counts[..], owners[..]) &&
           tree.temps <= num_temps {
            i = tree.end;
            var next = i;
            while next < f.ops_len && ir.ops[f.ops_start + next].code == IR_NOP { next += 1; }
            let set = if next < f.ops_len && next != append_end { ir.ops[f.ops_start + next] } else { IrOp {} };
            let as_i32 = set.code == IR_LOCAL_SET && set.a < i32_loc_map.len && i32_loc_map[set.a] >= 0;
            let as_count = set.code == IR_LOCAL_SET && set.a < counts.len && counts[set.a] >= 0 && tree.nodes[tree.root_node].kind != NUM_F64;
            cg_num_tree(b, wm, rt, ir, f, tree, NumLocals { js: js_loc_base, temps: num_temp_base, F0: F0, T0: T0, T1: T1, T3: T3, S0: S0 }, as_i32 || as_count);
            if as_i32 { w_local_set(b, i32_loc_map[set.a]); i = next + 1; }
            else if as_count {
                if tree.nodes[tree.root_node].kind == NUM_U32 { w_i64_extend_i32_u(b); } else { w_i64_extend_i32_s(b); }
                w_local_set(b, counts[set.a]);
                w_mirror(b, mirrors, counts[set.a], js_loc_base, set.a);
                i = next + 1;
            }
            continue;
        }
        // An ordinary read may publish a prefix. A write may install an
        // aliased value. This also handles reads and writes inside the RHS.
        if owners.len > 0 && ((c == IR_LOCAL_GET || c == IR_LOCAL_SET) && op.b == 0 ||
           c == IR_LOCAL_TEE) && owners[op.a] >= 0 {
            let kind = if c == IR_LOCAL_GET { text_read_kind(m, ir, f, i - 1) } else { 0 };
            if kind == TEXT_READ_IF_CLEAN {
                w_local_get(b, owner_base + owners[op.a]); w_global_get(b, rt.g_intrinsic_dirty); w_i32_eqz(b); w_i32_and(b);
                w_local_set(b, owner_base + owners[op.a]);
            } else if kind == 0 { w_i32_const(b, 0); w_local_set(b, owner_base + owners[op.a]); }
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
            if op.b != 0 { w_i32_const(b, op.a); }
            else { cg_primitive(b, rt, if op.a != 0 { JS_TRUE } else { JS_FALSE }); }
        } else if c == IR_NUM {
            if i32_opt_count > 0 && i + 2 < f.ops_len &&
               ir.ops[f.ops_start + i].code == IR_NUM && ir.ops[f.ops_start + i].num == 0.0 &&
               ir.ops[f.ops_start + i + 1].code == IR_BOR &&
               ir.ops[f.ops_start + i + 2].code == IR_LOCAL_SET &&
               ir.ops[f.ops_start + i + 2].a < i32_loc_map.len && i32_loc_map[ir.ops[f.ops_start + i + 2].a] >= 0 &&
               op.num == op.num && op.num >= -4503599627370496.0 && op.num <= 4503599627370496.0 &&
               (op.num as! i64) == op.num {
                // `num K; num 0.0; bor; local.set i32_dst` -> compile-time exact `ToInt32(K)`!
                let u32v = (op.num as! i64) & 4294967295;
                let s32v = if u32v >= 2147483648 { u32v - 4294967296 } else { u32v };
                w_i32_const(b, s32v);
                w_local_set(b, i32_loc_map[ir.ops[f.ops_start + i + 2].a]);
                i += 3;
            } else if i32_opt_count > 0 && i < f.ops_len && ir.ops[f.ops_start + i].code == IR_LOCAL_SET &&
               ir.ops[f.ops_start + i].a < i32_loc_map.len && i32_loc_map[ir.ops[f.ops_start + i].a] >= 0 {
                w_i32_const(b, op.num as! i64);
                w_local_set(b, i32_loc_map[ir.ops[f.ops_start + i].a]);
                i += 1;
            } else if op.num == op.num && i + 4 < f.ops_len &&
                      ir.ops[f.ops_start + i].code == IR_NUM && ir.ops[f.ops_start + i].num == ir.ops[f.ops_start + i].num &&
                      ir.ops[f.ops_start + i + 1].code == IR_LOCAL_GET &&
                      (i32_opt_count == 0 || ir.ops[f.ops_start + i + 1].a >= i32_loc_map.len || i32_loc_map[ir.ops[f.ops_start + i + 1].a] < 0) &&
                      ((ir.ops[f.ops_start + i + 2].code == IR_INTRINSIC && ir.ops[f.ops_start + i + 2].a == INTR_MATH_FLOOR &&
                        ir.ops[f.ops_start + i + 3].code == IR_INTRINSIC && ir.ops[f.ops_start + i + 3].a == INTR_MATH_MIN &&
                        ir.ops[f.ops_start + i + 4].code == IR_INTRINSIC && ir.ops[f.ops_start + i + 4].a == INTR_MATH_MAX) ||
                       (i + 5 < f.ops_len && ir.ops[f.ops_start + i + 2].code == IR_NOP &&
                        ir.ops[f.ops_start + i + 3].code == IR_INTRINSIC && ir.ops[f.ops_start + i + 3].a == INTR_MATH_FLOOR &&
                        ir.ops[f.ops_start + i + 4].code == IR_INTRINSIC && ir.ops[f.ops_start + i + 4].a == INTR_MATH_MIN &&
                        ir.ops[f.ops_start + i + 5].code == IR_INTRINSIC && ir.ops[f.ops_start + i + 5].a == INTR_MATH_MAX)) {
                // Fused `Math.max(A, Math.min(B, Math.floor(x)))`: 1 tag check + 3 unboxed f64 ops (+ direct i32 store!).
                let num_a = op.num;
                let num_b = ir.ops[f.ops_start + i].num;
                let x_loc = ir.ops[f.ops_start + i + 1].a;
                let has_nop = ir.ops[f.ops_start + i + 2].code == IR_NOP;
                i += if has_nop { 6 } else { 5 };
                var dst_i32: i64 = -1;
                if i32_opt_count > 0 {
                    var nx = i;
                    while nx < f.ops_len && ir.ops[f.ops_start + nx].code == IR_NOP { nx += 1; }
                    if nx < f.ops_len && ir.ops[f.ops_start + nx].code == IR_LOCAL_SET &&
                       ir.ops[f.ops_start + nx].a < i32_loc_map.len && i32_loc_map[ir.ops[f.ops_start + nx].a] >= 0 {
                        dst_i32 = i32_loc_map[ir.ops[f.ops_start + nx].a];
                        i = nx + 1;
                    }
                }
                w_local_get(b, js_loc_base + x_loc); w_local_set(b, T0);
                if dst_i32 >= 0 {
                    w_is_num_local(b, T0);
                    w_if(b, WT_I32);
                        w_local_get(b, T0); w_f64_reinterpret_i64(b);
                        w_f64_floor(b);
                        w_f64_const(b, num_b); w_f64_min(b);
                        w_f64_const(b, num_a); w_f64_max(b);
                        w_i32_trunc_sat_f64_s(b);
                    w_else(b);
                        cg_builtin_fallback(b, rt, BI_MATH_FLOOR, -1, T0, -1, 1, S0, T3); w_local_set(b, T1);
                        w_i64_const(b, binary::bits_of_f64(num_b) as! i64); w_local_set(b, T0);
                        cg_builtin_fallback(b, rt, BI_MATH_MIN, -1, T0, T1, 2, S0, T3); w_local_set(b, T1);
                        w_i64_const(b, binary::bits_of_f64(num_a) as! i64); w_local_set(b, T0);
                        cg_builtin_fallback(b, rt, BI_MATH_MAX, -1, T0, T1, 2, S0, T3);
                        w_f64_reinterpret_i64(b); w_i32_trunc_sat_f64_s(b);
                    w_end(b);
                    w_local_set(b, dst_i32);
                } else {
                    w_is_num_local(b, T0);
                    w_if(b, WT_I64);
                        w_local_get(b, T0); w_f64_reinterpret_i64(b);
                        w_f64_floor(b);
                        w_f64_const(b, num_b); w_f64_min(b);
                        w_f64_const(b, num_a); w_f64_max(b);
                        cg_inline_box_f64(b, F0);
                    w_else(b);
                        cg_builtin_fallback(b, rt, BI_MATH_FLOOR, -1, T0, -1, 1, S0, T3); w_local_set(b, T1);
                        w_i64_const(b, binary::bits_of_f64(num_b) as! i64); w_local_set(b, T0);
                        cg_builtin_fallback(b, rt, BI_MATH_MIN, -1, T0, T1, 2, S0, T3); w_local_set(b, T1);
                        w_i64_const(b, binary::bits_of_f64(num_a) as! i64); w_local_set(b, T0);
                        cg_builtin_fallback(b, rt, BI_MATH_MAX, -1, T0, T1, 2, S0, T3);
                    w_end(b);
                }
            } else if i < f.ops_len && ir.ops[f.ops_start + i].code == IR_ELEM_GET && ir.ops[f.ops_start + i].c >= 0 &&
                      op.num >= 0.0 && op.num <= 1048575.0 && (op.num as! i64) == op.num {
                // Direct constant-index dense array load (zero f64/trunc_sat/ucomisd overhead!).
                let k_idx = op.num as! i64;
                let eop = ir.ops[f.ops_start + i];
                let reader = if eop.b == 1 { cg_index_reader(wm, rt) } else { rt.fn_prop_get };
                let bits: u64 = binary::bits_of_f64(op.num);
                w_local_set(b, T0);
                w_block(b, WT_I64);
                    w_block(b, WT_VOID);
                        w_has_tag_local(b, T0, TAG_ARR); w_i32_eqz(b); w_br_if(b, 0);
                        w_local_get(b, T0); w_i32_wrap_i64(b); w_local_tee(b, S0);
                        w_i32_load(b, 0); w_i32_const(b, OK_ARR); w_i32_ne(b); w_br_if(b, 0);
                        w_local_get(b, S0); w_i32_load(b, 24); w_i32_const(b, k_idx); w_i32_le_u(b); w_br_if(b, 0);
                        w_local_get(b, S0); w_i32_load(b, 32); w_i64_load(b, k_idx * 8); w_local_tee(b, T2);
                        w_i64_const(b, JS_HOLE); w_i64_eq(b); w_br_if(b, 0);
                        w_local_get(b, T2); w_br(b, 1);
                    w_end(b);
                    w_local_get(b, T0); w_i64_const(b, bits as! i64); w_call(b, reader);
                w_end(b);
                i += 1;
            } else if op.num != op.num {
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
            w_i32_const(b, rx_literal(rt, op.a, op.b)); w_call(b, rt.fn_regex_literal);
        } else if c == IR_TDZ_VAL {
            if i32_opt_count > 0 && i < f.ops_len && ir.ops[f.ops_start + i].code == IR_LOCAL_SET &&
               ir.ops[f.ops_start + i].a < i32_loc_map.len && i32_loc_map[ir.ops[f.ops_start + i].a] >= 0 {
                i += 1;
            } else {
                cg_primitive(b, rt, JS_TDZ);
            }
        } else if c == IR_POP {
            w_drop(b);
        } else if c == IR_SWAP {
            w_local_set(b, T0); w_local_set(b, T1);
            w_local_get(b, T0); w_local_get(b, T1);
        } else if c == IR_DUP {
            w_local_tee(b, T0);
            w_local_get(b, T0);
        } else if c == IR_LOCAL_GET {
            var handled_kv = false;
            // Fuse consecutive constant-index array destructuring (`const [a, b] = arr` / `[a, b, c] = arr`):
            // check TAG_ARR, OK_ARR, len >= K, and load data pointer ONCE instead of K times!
            if (i32_opt_count == 0 || op.a >= i32_loc_map.len || i32_loc_map[op.a] < 0) &&
               (kv_view_idx < 0 || i <= kv_view_start || i - 1 >= kv_view_end) &&
               i + 6 < f.ops_len &&
               ir.ops[f.ops_start + i].code == IR_NUM && ir.ops[f.ops_start + i].num == 0.0 &&
               ir.ops[f.ops_start + i + 1].code == IR_ELEM_GET && ir.ops[f.ops_start + i + 1].c >= 0 &&
               ir.ops[f.ops_start + i + 2].code == IR_LOCAL_SET && ir.ops[f.ops_start + i + 2].a != op.a &&
               (i32_opt_count == 0 || ir.ops[f.ops_start + i + 2].a >= i32_loc_map.len || i32_loc_map[ir.ops[f.ops_start + i + 2].a] < 0) &&
               ir.ops[f.ops_start + i + 3].code == IR_LOCAL_GET && ir.ops[f.ops_start + i + 3].a == op.a &&
               ir.ops[f.ops_start + i + 4].code == IR_NUM && ir.ops[f.ops_start + i + 4].num == 1.0 &&
               ir.ops[f.ops_start + i + 5].code == IR_ELEM_GET && ir.ops[f.ops_start + i + 5].c >= 0 &&
               ir.ops[f.ops_start + i + 6].code == IR_LOCAL_SET && ir.ops[f.ops_start + i + 6].a != op.a &&
               (i32_opt_count == 0 || ir.ops[f.ops_start + i + 6].a >= i32_loc_map.len || i32_loc_map[ir.ops[f.ops_start + i + 6].a] < 0) {
                var cnt: i64 = 2;
                while cnt < 4 && i + cnt * 4 + 2 < f.ops_len &&
                      ir.ops[f.ops_start + i + cnt * 4 - 1].code == IR_LOCAL_GET &&
                      ir.ops[f.ops_start + i + cnt * 4 - 1].a == op.a &&
                      ir.ops[f.ops_start + i + cnt * 4].code == IR_NUM &&
                      ir.ops[f.ops_start + i + cnt * 4].num == cnt &&
                      ir.ops[f.ops_start + i + cnt * 4 + 1].code == IR_ELEM_GET &&
                      ir.ops[f.ops_start + i + cnt * 4 + 1].c >= 0 &&
                      ir.ops[f.ops_start + i + cnt * 4 + 2].code == IR_LOCAL_SET &&
                      ir.ops[f.ops_start + i + cnt * 4 + 2].a != op.a &&
                      (i32_opt_count == 0 || ir.ops[f.ops_start + i + cnt * 4 + 2].a >= i32_loc_map.len || i32_loc_map[ir.ops[f.ops_start + i + cnt * 4 + 2].a] < 0) {
                    cnt += 1;
                }
                if owners.len > 0 {
                    for dk in cnt {
                        let dloc = ir.ops[f.ops_start + i + dk * 4 + 2].a;
                        if dloc < owners.len && owners[dloc] >= 0 {
                            w_i32_const(b, 0); w_local_set(b, owner_base + owners[dloc]);
                        }
                    }
                }
                let arr_w = js_loc_base + op.a;
                w_block(b, WT_VOID);
                    w_block(b, WT_VOID);
                        w_has_tag_local(b, arr_w, TAG_ARR); w_i32_eqz(b); w_br_if(b, 0);
                        w_local_get(b, arr_w); w_i32_wrap_i64(b); w_local_tee(b, S0);
                        w_i32_load(b, 0); w_i32_const(b, OK_ARR); w_i32_ne(b); w_br_if(b, 0);
                        w_local_get(b, S0); w_i32_load(b, 24); w_i32_const(b, cnt); w_i32_lt_u(b); w_br_if(b, 0);
                        w_local_get(b, S0); w_i32_load(b, 32); w_local_set(b, S1);
                        for dk in cnt {
                            w_local_get(b, S1); w_i64_load(b, dk * 8); w_local_tee(b, T0 + dk);
                            w_i64_const(b, JS_HOLE); w_i64_eq(b); w_br_if(b, 0);
                        }
                        for dk in cnt {
                            let dloc = ir.ops[f.ops_start + i + dk * 4 + 2].a;
                            w_local_get(b, T0 + dk); w_local_set(b, js_loc_base + dloc);
                        }
                        w_br(b, 1);
                    w_end(b);
                    for dk in cnt {
                        let eop = ir.ops[f.ops_start + i + dk * 4 + 1];
                        let dloc = ir.ops[f.ops_start + i + dk * 4 + 2].a;
                        let reader = if eop.b == 1 { cg_index_reader(wm, rt) } else { rt.fn_prop_get };
                        let bits: u64 = binary::bits_of_f64(dk);
                        w_local_get(b, arr_w); w_i64_const(b, bits as! i64); w_call(b, reader);
                        w_local_set(b, js_loc_base + dloc);
                    }
                w_end(b);
                i += cnt * 4 - 1;
                handled_kv = true;
            }
            if !handled_kv && kv_view_idx >= 0 && i > kv_view_start && i - 1 < kv_view_end {
                let kv = ir.split_kvs[kv_view_idx];
                if kv.key_view && op.a == kv.key_loc {
                    // Direct zero-alloc key slice compare against <=8B literal: `local.get key_loc; [nop]; str "lit"; (seq|sne)`.
                    var q = i;
                    while q < kv_view_end && ir.ops[f.ops_start + q].code == IR_NOP { q += 1; }
                    if q + 1 < kv_view_end && ir.ops[f.ops_start + q].code == IR_STR &&
                       (ir.ops[f.ops_start + q + 1].code == IR_SEQ || ir.ops[f.ops_start + q + 1].code == IR_SNE) {
                        let lit = model_atom_bytes(m, ir.ops[f.ops_start + q].a);
                        let cmp_c = ir.ops[f.ops_start + q + 1].code;
                        i = q + 2;
                        w_local_get(b, kv_view_base + 1); w_i32_const(b, 0); w_i32_ge_s(b);
                        w_if(b, WT_I32);
                            if lit.len == 0 {
                                w_local_get(b, kv_view_base + 1); w_i32_eqz(b);
                            } else {
                                var w: u64 = 0;
                                for bk in lit.len { w |= (lit[bk] as u64) << ((8 * bk) as u64); }
                                w_local_get(b, kv_view_base + 1); w_i32_const(b, lit.len); w_i32_eq(b);
                                w_if(b, WT_I32);
                                    w_local_get(b, js_loc_base + kv.str_loc); w_i32_wrap_i64(b);
                                    w_local_get(b, kv_view_base + 0); w_i32_add(b);
                                    w_i64_load(b, lit.len);
                                    if lit.len < 8 { w_i64_const(b, (8 - lit.len) * 8); w_i64_shr_u(b); }
                                    w_i64_const(b, w as! i64); w_i64_eq(b);
                                w_else(b); w_i32_const(b, 0); w_end(b);
                            }
                        w_else(b);
                            // Fallback: materialized TAG_STR in `js_loc_base + kv.key_loc`!
                            w_local_get(b, js_loc_base + kv.key_loc); w_i32_wrap_i64(b);
                            w_i32_const(b, rt_static_str_atom(wm, rt, m, ir.ops[f.ops_start + q].a));
                            w_call(b, rt.fn_str_eq);
                        w_end(b);
                        if cmp_c == IR_SNE { w_i32_eqz(b); }
                        if i < f.ops_len && ir.ops[f.ops_start + i].code == IR_NOT { w_i32_eqz(b); i += 1; }
                        if i < f.ops_len && ir.ops[f.ops_start + i].code == IR_TO_BOOL {
                            i += 1;
                        } else {
                            w_if(b, WT_I64); cg_primitive(b, rt, JS_TRUE); w_else(b); cg_primitive(b, rt, JS_FALSE); w_end(b);
                        }
                        handled_kv = true;
                    }
                } else if kv.val_view && op.a == kv.val_loc {
                    // Check if immediately consumed by `INTR_NUM_CTOR` (`Number(value)`): parse signed int inline without allocating!
                    var q = i;
                    while q < kv_view_end && ir.ops[f.ops_start + q].code == IR_NOP { q += 1; }
                    if q < kv_view_end && ir.ops[f.ops_start + q].code == IR_INTRINSIC && ir.ops[f.ops_start + q].a == INTR_NUM_CTOR {
                        i = q + 1;
                        w_block(b, WT_I64);
                            w_block(b, WT_VOID);
                                w_local_get(b, kv_view_base + 3); w_local_tee(b, S1); w_i32_const(b, 0); w_i32_lt_s(b); w_br_if(b, 0);
                                w_local_get(b, S1); w_i32_eqz(b);
                                w_if(b, WT_VOID); w_i64_const(b, 0); w_br(b, 2); w_end(b);
                                w_local_get(b, S1); w_i32_const(b, 15); w_i32_gt_u(b); w_br_if(b, 0);
                                w_local_get(b, js_loc_base + kv.str_loc); w_i32_wrap_i64(b);
                                w_local_get(b, kv_view_base + 2); w_i32_add(b); w_local_set(b, S0); // ptr - 8
                                w_i32_const(b, 0); w_local_set(b, S2); // idx
                                w_i32_const(b, 0); w_local_set(b, S3); // neg
                                w_local_get(b, S0); w_i32_load8_u(b, 8); w_i32_const(b, '-'); w_i32_eq(b);
                                w_if(b, WT_VOID);
                                    w_local_get(b, S1); w_i32_const(b, 1); w_i32_le_u(b); w_br_if(b, 1);
                                    w_i32_const(b, 1); w_local_set(b, S2);
                                    w_i32_const(b, 1); w_local_set(b, S3);
                                w_end(b);
                                w_i64_const(b, 0); w_local_set(b, T1); // acc
                                w_block(b, WT_VOID); w_loop(b, WT_VOID);
                                    w_local_get(b, S2); w_local_get(b, S1); w_i32_ge_u(b); w_br_if(b, 1);
                                    w_local_get(b, S0); w_local_get(b, S2); w_i32_add(b); w_i32_load8_u(b, 8);
                                    w_i32_const(b, 48); w_i32_sub(b); w_local_tee(b, S4);
                                    w_i32_const(b, 9); w_i32_gt_u(b); w_br_if(b, 2);
                                    w_local_get(b, T1); w_i64_const(b, 10); w_i64_mul(b);
                                    w_local_get(b, S4); w_i64_extend_i32_u(b); w_i64_add(b); w_local_set(b, T1);
                                    w_local_get(b, S2); w_i32_const(b, 1); w_i32_add(b); w_local_set(b, S2); w_br(b, 0);
                                w_end(b); w_end(b);
                                w_local_get(b, T1); w_f64_convert_i64_u(b); w_local_tee(b, F0); w_f64_neg(b);
                                w_local_get(b, F0); w_local_get(b, S3); w_select(b);
                                w_i64_reinterpret_f64(b); w_br(b, 1);
                            w_end(b);
                            // Fallback: materialize if deferred, then call fn_str_to_num / INTR_NUM_CTOR!
                            w_local_get(b, kv_view_base + 3); w_i32_const(b, 0); w_i32_ge_s(b);
                            w_if(b, WT_VOID);
                                w_local_get(b, js_loc_base + kv.str_loc); w_i32_wrap_i64(b);
                                w_i32_const(b, 8); w_i32_add(b); w_local_get(b, kv_view_base + 2); w_i32_add(b);
                                w_local_get(b, kv_view_base + 3); w_call(b, rt.fn_str_alloc);
                                w_local_set(b, js_loc_base + kv.val_loc);
                                w_i32_const(b, -1); w_local_set(b, kv_view_base + 3);
                            w_end(b);
                            w_local_get(b, js_loc_base + kv.val_loc);
                            cg_emit_intrinsic(b, wm, rt, m, ir.ops[f.ops_start + q], T0, T1, T2, T3, S0, S1, S2, S3, F0);
                        w_end(b);
                        handled_kv = true;
                    } else if rt.fn_trim_lower_range >= 0 && q + 1 < kv_view_end &&
                              ir.ops[f.ops_start + q].code == IR_INTRINSIC && ir.ops[f.ops_start + q].a == INTR_STR_TRIM &&
                              ir.ops[f.ops_start + q + 1].code == IR_INTRINSIC && ir.ops[f.ops_start + q + 1].a == INTR_STR_TO_LOWER {
                        // Fused zero-intermediate `val.trim().toLowerCase()` directly on ASCII `kv_view`!
                        let trim_op = ir.ops[f.ops_start + q];
                        let lower_op = ir.ops[f.ops_start + q + 1];
                        i = q + 2;
                        w_local_get(b, kv_view_base + 3); w_i32_const(b, 0); w_i32_ge_s(b);
                        w_if(b, WT_I64);
                            w_local_get(b, js_loc_base + kv.str_loc); w_i32_wrap_i64(b);
                            w_local_get(b, kv_view_base + 2);
                            w_local_get(b, kv_view_base + 3);
                            w_call(b, rt.fn_trim_lower_range);
                        w_else(b);
                            w_local_get(b, js_loc_base + kv.val_loc);
                            cg_emit_intrinsic(b, wm, rt, m, trim_op, T0, T1, T2, T3, S0, S1, S2, S3, F0);
                            cg_emit_intrinsic(b, wm, rt, m, lower_op, T0, T1, T2, T3, S0, S1, S2, S3, F0);
                        w_end(b);
                        handled_kv = true;
                    } else {
                        // Lazy materialization on demand (inline 0..8B Direct-TLAB ASCII alloc -> zero fn_str_alloc)!
                        w_local_get(b, kv_view_base + 3); w_local_tee(b, S1); w_i32_const(b, 0); w_i32_ge_s(b);
                        w_if(b, WT_VOID);
                            w_block(b, WT_VOID);
                                w_local_get(b, S1); w_i32_eqz(b);
                                w_if(b, WT_VOID);
                                    w_push_static_str_atom(b, wm, rt, m, ATOM_EMPTY);
                                    w_local_set(b, js_loc_base + kv.val_loc);
                                    w_br(b, 1);
                                w_end(b);
                                if rt.gc_idx > 0 && rt.g_run_ptr >= 0 && rt.g_run_limit >= 0 {
                                    w_local_get(b, S1); w_i32_const(b, 8); w_i32_le_u(b);
                                    w_global_get(b, rt.g_run_limit); w_global_get(b, rt.g_run_ptr); w_local_tee(b, S0); w_i32_sub(b);
                                    w_i32_const(b, 24); w_i32_ge_u(b); w_i32_and(b);
                                    w_if(b, WT_VOID);
                                        // Load `S1` bytes safely into `T0`, zero-padded in lanes `S1..7`.
                                        w_local_get(b, js_loc_base + kv.str_loc); w_i32_wrap_i64(b); w_local_tee(b, S2);
                                        w_i32_load(b, 0); w_local_set(b, S3); // str_len
                                        w_local_get(b, kv_view_base + 2); w_local_tee(b, S4); // off
                                        w_i32_const(b, 8); w_i32_add(b); w_local_get(b, S3); w_i32_le_u(b);
                                        w_if(b, WT_I64);
                                            w_local_get(b, S2); w_local_get(b, S4); w_i32_add(b); w_i64_load(b, 8);
                                        w_else(b);
                                            w_local_get(b, S2); w_local_get(b, S3); w_i32_add(b); w_i64_load(b, 0);
                                            w_i32_const(b, 8); w_local_get(b, S3); w_local_get(b, S4); w_i32_sub(b); w_i32_sub(b);
                                            w_i32_const(b, 3); w_i32_shl(b); w_i64_extend_i32_u(b); w_i64_shr_u(b);
                                        w_end(b);
                                        w_i64_const(b, -1);
                                        w_i32_const(b, 8); w_local_get(b, S1); w_i32_sub(b);
                                        w_i32_const(b, 3); w_i32_shl(b); w_i64_extend_i32_u(b); w_i64_shr_u(b);
                                        w_local_tee(b, T1); w_i64_and(b); w_local_set(b, T0);
                                        // Check if all `S1` ASCII bytes are in `0x23..0x7F \ {'\\'}` -> STR_FLAG_JSON_CLEAN!
                                        w_local_get(b, T0); w_i64_const(b, 2531906049332683555); w_i64_sub(b);
                                        w_swar_eq(b, T0, 92, T2); w_i64_or(b);
                                        w_local_get(b, T1); w_i64_and(b);
                                        w_i64_const(b, -9187201950435737472); w_i64_and(b); w_i64_eqz(b);
                                        w_i32_const(b, 1); w_i32_shl(b); w_i32_const(b, STR_FLAG_ASCII); w_i32_or(b);
                                        w_i64_extend_i32_u(b); w_i64_const(b, 32); w_i64_shl(b);
                                        w_local_get(b, S1); w_i64_extend_i32_u(b); w_i64_or(b); w_local_set(b, T1);
                                        w_local_get(b, S0); w_i32_const(b, 24); w_i32_add(b); w_global_set(b, rt.g_run_ptr);
                                        w_local_get(b, S0); w_i64_const(b, 24); w_i64_store(b, 0);
                                        w_local_get(b, S0); w_i32_const(b, 1); w_i32_sub(b); w_i32_const(b, 255); w_i32_and(b);
                                        w_i32_const(b, 232); w_i32_ge_u(b);
                                        w_if(b, WT_VOID); w_gc_idx_const(b, rt, S0, 24, S2); w_end(b);
                                        w_local_get(b, S0); w_local_get(b, T1); w_i64_store(b, 8);
                                        w_local_get(b, S0); w_local_get(b, T0); w_i64_store(b, 16);
                                        w_local_get(b, S0); w_i32_const(b, 8); w_i32_add(b);
                                        w_i64_extend_i32_u(b); w_i64_const(b, TAG_STR); w_i64_or(b);
                                        w_local_set(b, js_loc_base + kv.val_loc);
                                        w_br(b, 1);
                                    w_end(b);
                                }
                                w_local_get(b, js_loc_base + kv.str_loc); w_i32_wrap_i64(b);
                                w_i32_const(b, 8); w_i32_add(b); w_local_get(b, kv_view_base + 2); w_i32_add(b);
                                w_local_get(b, S1); w_call(b, rt.fn_str_alloc);
                                w_local_tee(b, T0); w_i32_wrap_i64(b); w_i32_const(b, STR_FLAG_ASCII); w_i32_store(b, 4);
                                w_local_get(b, T0); w_local_set(b, js_loc_base + kv.val_loc);
                            w_end(b);
                            w_i32_const(b, -1); w_local_set(b, kv_view_base + 3);
                        w_end(b);
                        w_local_get(b, js_loc_base + op.a);
                        handled_kv = true;
                    }
                }
            }
            if !handled_kv {
                if i32_opt_count > 0 && op.a < i32_loc_map.len && i32_loc_map[op.a] >= 0 {
                    let i32_l = i32_loc_map[op.a];
                    let is_bit = i32_is_bit[op.a];
                    var q = i;
                    while q < f.ops_len && ir.ops[f.ops_start + q].code == IR_NOP { q += 1; }
                    var did_i32 = false;
                    // 0a. Hot raw-i32 ASCII char-scan kernel: `h <bitop> ascii_byte.at(s, idx, 1) [; num K; imul_clean] [; num 0; bor] [; local.set dst_i32]`!
                    if q + 1 < f.ops_len && ir.ops[f.ops_start + q].code == IR_ASCII_BYTE_AT &&
                       ir.ops[f.ops_start + q].c == 1 && ir.ops[f.ops_start + q].b >= 0 &&
                       ir.ops[f.ops_start + q].b < i32_loc_map.len && i32_loc_map[ir.ops[f.ops_start + q].b] >= 0 &&
                       (ir.ops[f.ops_start + q + 1].code == IR_BXOR || ir.ops[f.ops_start + q + 1].code == IR_BOR ||
                        ir.ops[f.ops_start + q + 1].code == IR_BAND) {
                        let aop = ir.ops[f.ops_start + q];
                        let bop = ir.ops[f.ops_start + q + 1].code;
                        w_local_get(b, i32_l);
                        w_local_get(b, js_loc_base + aop.a); w_i32_wrap_i64(b);
                        w_local_get(b, i32_loc_map[aop.b]); w_i32_add(b); w_i32_load8_u(b, 8);
                        if bop == IR_BXOR { w_i32_xor(b); }
                        else if bop == IR_BOR { w_i32_or(b); }
                        else { w_i32_and(b); }
                        var nq = q + 2;
                        while nq < f.ops_len && ir.ops[f.ops_start + nq].code == IR_NOP { nq += 1; }
                        if nq + 1 < f.ops_len && ir.ops[f.ops_start + nq].code == IR_NUM &&
                           ir.ops[f.ops_start + nq + 1].code == IR_INTRINSIC &&
                           ir.ops[f.ops_start + nq + 1].a == INTR_MATH_IMUL && ir.ops[f.ops_start + nq + 1].b != 0 &&
                           ir.ops[f.ops_start + nq].num == ir.ops[f.ops_start + nq].num &&
                           ir.ops[f.ops_start + nq].num >= -4503599627370496.0 && ir.ops[f.ops_start + nq].num <= 4503599627370496.0 &&
                           (ir.ops[f.ops_start + nq].num as! i64) == ir.ops[f.ops_start + nq].num {
                            let ku = (ir.ops[f.ops_start + nq].num as! i64) & 4294967295;
                            let ks = if ku >= 2147483648 { ku - 4294967296 } else { ku };
                            w_i32_const(b, ks); w_i32_mul(b);
                            nq += 2;
                            while nq < f.ops_len && ir.ops[f.ops_start + nq].code == IR_NOP { nq += 1; }
                        }
                        if nq + 1 < f.ops_len && ir.ops[f.ops_start + nq].code == IR_NUM && ir.ops[f.ops_start + nq].num == 0.0 &&
                           ir.ops[f.ops_start + nq + 1].code == IR_BOR {
                            nq += 2;
                            while nq < f.ops_len && ir.ops[f.ops_start + nq].code == IR_NOP { nq += 1; }
                        }
                        if nq < f.ops_len && ir.ops[f.ops_start + nq].code == IR_LOCAL_SET &&
                           ir.ops[f.ops_start + nq].a < i32_loc_map.len && i32_loc_map[ir.ops[f.ops_start + nq].a] >= 0 {
                            w_local_set(b, i32_loc_map[ir.ops[f.ops_start + nq].a]);
                            i = nq + 1;
                        } else {
                            w_f64_convert_i32_s(b); w_i64_reinterpret_f64(b);
                            i = nq;
                        }
                        did_i32 = true;
                    } else if q + 1 < f.ops_len && ir.ops[f.ops_start + q].code == IR_NUM &&
                              (ir.ops[f.ops_start + q + 1].code == IR_SHR || ir.ops[f.ops_start + q + 1].code == IR_BAND ||
                               ir.ops[f.ops_start + q + 1].code == IR_BOR || ir.ops[f.ops_start + q + 1].code == IR_BXOR ||
                               ir.ops[f.ops_start + q + 1].code == IR_SHL || ir.ops[f.ops_start + q + 1].code == IR_SAR) &&
                              ir.ops[f.ops_start + q].num == ir.ops[f.ops_start + q].num &&
                              ir.ops[f.ops_start + q].num >= -4503599627370496.0 && ir.ops[f.ops_start + q].num <= 4503599627370496.0 &&
                              (ir.ops[f.ops_start + q].num as! i64) == ir.ops[f.ops_start + q].num {
                        // 0b. Raw i32 bitwise op with constant: `x >>> K`, `(x & K) === 0`, `x | K`, `x ^ K`, `x << K`, `x >> K`!
                        let bop = ir.ops[f.ops_start + q + 1].code;
                        let ku = (ir.ops[f.ops_start + q].num as! i64) & 4294967295;
                        let ks = if ku >= 2147483648 { ku - 4294967296 } else { ku };
                        w_local_get(b, i32_l);
                        if bop == IR_SHR {
                            if (ku & 31) != 0 { w_i32_const(b, ku & 31); w_i32_shr_u(b); }
                            w_f64_convert_i32_u(b); w_i64_reinterpret_f64(b);
                            i = q + 2;
                        } else {
                            if bop == IR_BAND { w_i32_const(b, ks); w_i32_and(b); }
                            else if bop == IR_BOR { if ks != 0 { w_i32_const(b, ks); w_i32_or(b); } }
                            else if bop == IR_BXOR { w_i32_const(b, ks); w_i32_xor(b); }
                            else if bop == IR_SHL { if (ku & 31) != 0 { w_i32_const(b, ku & 31); w_i32_shl(b); } }
                            else { if (ku & 31) != 0 { w_i32_const(b, ku & 31); w_i32_shr_s(b); } }
                            var nq = q + 2;
                            while nq < f.ops_len && ir.ops[f.ops_start + nq].code == IR_NOP { nq += 1; }
                            if nq + 1 < f.ops_len && ir.ops[f.ops_start + nq].code == IR_NUM && ir.ops[f.ops_start + nq].num == 0.0 &&
                               (ir.ops[f.ops_start + nq + 1].code == IR_SEQ || ir.ops[f.ops_start + nq + 1].code == IR_SNE) {
                                if ir.ops[f.ops_start + nq + 1].code == IR_SEQ { w_i32_eqz(b); }
                                else { w_i32_const(b, 0); w_i32_ne(b); }
                                i = nq + 2;
                                if i < f.ops_len && ir.ops[f.ops_start + i].code == IR_NOT { w_i32_eqz(b); i += 1; }
                                if i < f.ops_len && ir.ops[f.ops_start + i].code == IR_TO_BOOL { i += 1; }
                                else { w_if(b, WT_I64); cg_primitive(b, rt, JS_TRUE); w_else(b); cg_primitive(b, rt, JS_FALSE); w_end(b); }
                            } else if nq < f.ops_len && ir.ops[f.ops_start + nq].code == IR_LOCAL_SET &&
                                      ir.ops[f.ops_start + nq].a < i32_loc_map.len && i32_loc_map[ir.ops[f.ops_start + nq].a] >= 0 {
                                w_local_set(b, i32_loc_map[ir.ops[f.ops_start + nq].a]);
                                i = nq + 1;
                            } else {
                                w_f64_convert_i32_s(b); w_i64_reinterpret_f64(b);
                                i = nq;
                            }
                        }
                        did_i32 = true;
                    } else if !is_bit && q + 6 < f.ops_len && ir.ops[f.ops_start + q].code == IR_TO_NUM &&
                       ir.ops[f.ops_start + q + 1].code == IR_LOCAL_TEE &&
                       ir.ops[f.ops_start + q + 2].code == IR_INC_VAL &&
                       ir.ops[f.ops_start + q + 3].code == IR_LOCAL_TEE &&
                       ir.ops[f.ops_start + q + 4].code == IR_LOCAL_SET && ir.ops[f.ops_start + q + 4].a == op.a &&
                       ir.ops[f.ops_start + q + 5].code == IR_LOCAL_GET && ir.ops[f.ops_start + q + 5].a == ir.ops[f.ops_start + q + 1].a &&
                       ir.ops[f.ops_start + q + 6].code == IR_POP {
                        // 1. JS `l++` statement: `to_num; local.tee T1; inc; local.tee T2; local.set l; local.get T1; pop`
                        w_local_get(b, i32_l); w_i32_const(b, 1); w_i32_add(b); w_local_set(b, i32_l);
                        i = q + 7;
                        did_i32 = true;
                    } else if !is_bit && q + 2 < f.ops_len && ir.ops[f.ops_start + q].code == IR_NUM &&
                              ir.ops[f.ops_start + q].num >= 0.0 && ir.ops[f.ops_start + q].num <= 1000.0 &&
                              (ir.ops[f.ops_start + q].num as! i64) == ir.ops[f.ops_start + q].num &&
                              ir.ops[f.ops_start + q + 1].code == IR_ADD && ir.ops[f.ops_start + q + 2].code == IR_LOCAL_SET &&
                              ir.ops[f.ops_start + q + 2].a < i32_loc_map.len && i32_loc_map[ir.ops[f.ops_start + q + 2].a] >= 0 &&
                              !i32_is_bit[ir.ops[f.ops_start + q + 2].a] {
                        // 2. `l2 = l + K` (`0 <= K <= 1000`, covers `i = i + 1`, `cnt += 1`, `t_k = i + k`)
                        let k_add = ir.ops[f.ops_start + q].num as! i64;
                        w_local_get(b, i32_l);
                        if k_add != 0 { w_i32_const(b, k_add); w_i32_add(b); }
                        w_local_set(b, i32_loc_map[ir.ops[f.ops_start + q + 2].a]);
                        i = q + 3;
                        did_i32 = true;
                    } else if q < f.ops_len && ir.ops[f.ops_start + q].code == IR_LOCAL_SET &&
                              ir.ops[f.ops_start + q].a < i32_loc_map.len && i32_loc_map[ir.ops[f.ops_start + q].a] >= 0 &&
                              (!is_bit || i32_is_bit[ir.ops[f.ops_start + q].a]) {
                        // 3. `l2 = l`
                        w_local_get(b, i32_l); w_local_set(b, i32_loc_map[ir.ops[f.ops_start + q].a]);
                        i = q + 1;
                        did_i32 = true;
                    } else if q + 1 < f.ops_len && ir.ops[f.ops_start + q].code == IR_NUM &&
                              ir.ops[f.ops_start + q + 1].code >= IR_SEQ && ir.ops[f.ops_start + q + 1].code <= IR_GE &&
                              ir.ops[f.ops_start + q].num >= -1073741824.0 && ir.ops[f.ops_start + q].num <= 1073741823.0 &&
                              (ir.ops[f.ops_start + q].num as! i64) == ir.ops[f.ops_start + q].num {
                        // 4. `l <cmp> K`
                        let cmp_c = ir.ops[f.ops_start + q + 1].code;
                        w_local_get(b, i32_l); w_i32_const(b, ir.ops[f.ops_start + q].num as! i64);
                        if cmp_c == IR_LT { w_i32_lt_s(b); }
                        else if cmp_c == IR_LE { w_i32_le_s(b); }
                        else if cmp_c == IR_GT { w_i32_gt_s(b); }
                        else if cmp_c == IR_GE { w_i32_ge_s(b); }
                        else if cmp_c == IR_SEQ { w_i32_eq(b); }
                        else { w_i32_ne(b); }
                        i = q + 2;
                        if i < f.ops_len && ir.ops[f.ops_start + i].code == IR_NOT { w_i32_eqz(b); i += 1; }
                        if i < f.ops_len && ir.ops[f.ops_start + i].code == IR_TO_BOOL { i += 1; }
                        else { w_if(b, WT_I64); cg_primitive(b, rt, JS_TRUE); w_else(b); cg_primitive(b, rt, JS_FALSE); w_end(b); }
                        did_i32 = true;
                    } else if !is_bit && q + 3 < f.ops_len && ir.ops[f.ops_start + q].code == IR_NUM &&
                              ir.ops[f.ops_start + q + 1].code == IR_ADD &&
                              ir.ops[f.ops_start + q + 2].code == IR_NUM &&
                              ir.ops[f.ops_start + q + 3].code == IR_MOD &&
                              ir.ops[f.ops_start + q].num >= -1000.0 && ir.ops[f.ops_start + q].num <= 1000.0 &&
                              (ir.ops[f.ops_start + q].num as! i64) == ir.ops[f.ops_start + q].num &&
                              ir.ops[f.ops_start + q + 2].num >= 2.0 && ir.ops[f.ops_start + q + 2].num <= 1024.0 &&
                              (ir.ops[f.ops_start + q + 2].num as! i64) == ir.ops[f.ops_start + q + 2].num {
                        // 4b. `(l + K1) % M [+ K2] [-> sb.push_val 1 | elem.get]` (e.g. unrolled `(i + k) % 3 + 1`!)
                        let k1 = ir.ops[f.ops_start + q].num as! i64;
                        let mv = ir.ops[f.ops_start + q + 2].num as! i64;
                        w_local_get(b, i32_l);
                        if k1 != 0 { w_i32_const(b, k1); w_i32_add(b); }
                        w_local_tee(b, S0); w_local_set(b, S1);
                        if mv == 3 {
                            // Fast exact `x % 3` without `idiv` for `0 <= x < 16384`.
                            w_local_get(b, S1); w_i32_const(b, 16384); w_i32_lt_u(b);
                            w_if(b, WT_I32);
                                w_local_get(b, S1);
                                w_local_get(b, S1); w_i32_const(b, 10923); w_i32_mul(b);
                                w_i32_const(b, 15); w_i32_shr_u(b); w_i32_const(b, 3); w_i32_mul(b); w_i32_sub(b);
                            w_else(b);
                                w_local_get(b, S1); w_i32_const(b, 3); w_i32_rem_s(b);
                            w_end(b);
                        } else if (mv & (mv - 1)) == 0 {
                            w_local_get(b, S1); w_i32_const(b, 0); w_i32_ge_s(b);
                            w_if(b, WT_I32);
                                w_local_get(b, S1); w_i32_const(b, mv - 1); w_i32_and(b);
                            w_else(b);
                                w_local_get(b, S1); w_i32_const(b, mv); w_i32_rem_s(b);
                            w_end(b);
                        } else {
                            w_local_get(b, S1); w_i32_const(b, mv); w_i32_rem_s(b);
                        }
                        w_local_set(b, S1);
                        i = q + 4;
                        var k2: i64 = 0;
                        var had_k2 = false;
                        if i + 1 < f.ops_len && ir.ops[f.ops_start + i].code == IR_NUM &&
                           ir.ops[f.ops_start + i + 1].code == IR_ADD &&
                           binary::bits_of_f64(ir.ops[f.ops_start + i].num) != 0x8000000000000000 &&
                           ir.ops[f.ops_start + i].num >= -1000.0 && ir.ops[f.ops_start + i].num <= 1000.0 &&
                           (ir.ops[f.ops_start + i].num as! i64) == ir.ops[f.ops_start + i].num {
                            k2 = ir.ops[f.ops_start + i].num as! i64;
                            had_k2 = true;
                            if k2 != 0 {
                                w_local_get(b, S1); w_i32_const(b, k2); w_i32_add(b); w_local_set(b, S1);
                            }
                            i += 2;
                        }
                        if i < f.ops_len && ir.ops[f.ops_start + i].code == IR_SB_PUSH_VAL && ir.ops[f.ops_start + i].b == 1 {
                            if k2 >= 0 && mv + k2 <= 10 {
                                // Fast single-digit 0..9 append when `0 <= S1 < 10` (zero mul/shr/select)!
                                let sb_w = js_loc_base + ir.ops[f.ops_start + i].a;
                                w_local_get(b, sb_w); w_i32_wrap_i64(b); w_local_set(b, S0);
                                w_block(b, WT_VOID);
                                    w_local_get(b, S1); w_i32_const(b, 10); w_i32_lt_u(b);
                                    w_local_get(b, S0); w_i32_load(b, 0); w_local_tee(b, S2);
                                    w_local_get(b, S0); w_i32_load(b, 4); w_i32_lt_u(b); w_i32_and(b);
                                    w_if(b, WT_VOID);
                                        w_local_get(b, S0); w_local_get(b, S2); w_i32_add(b);
                                        w_local_get(b, S1); w_i32_const(b, 48); w_i32_add(b); w_i32_store8(b, 8);
                                        w_local_get(b, S0); w_local_get(b, S2); w_i32_const(b, 1); w_i32_add(b); w_i32_store(b, 0);
                                        w_br(b, 1);
                                    w_end(b);
                                    w_local_get(b, S0); w_local_get(b, S1); w_f64_convert_i32_s(b); w_i64_reinterpret_f64(b);
                                    w_i32_const(b, 1); w_call(b, rt.fn_sb_push_val); w_i64_extend_i32_u(b); w_local_set(b, sb_w);
                                w_end(b);
                            } else {
                                cg_emit_i32_to_sb(b, rt, js_loc_base + ir.ops[f.ops_start + i].a, S1, S0, S2, S3);
                            }
                            i += 1;
                        } else if i < f.ops_len && ir.ops[f.ops_start + i].code == IR_ELEM_GET && ir.ops[f.ops_start + i].b == 1 {
                            w_local_set(b, T0);
                            cg_emit_i32_elem_get(b, wm, rt, T0, T2, S0, S1, S2, items[..], if loose.len > 0 { loose[i] } else { -1 }, COUNT, F0);
                            i += 1;
                        } else if !had_k2 {
                            // Preserve ECMAScript -0.0 when dividend < 0 and remainder == 0.
                            w_local_get(b, S1); w_i32_eqz(b);
                            w_local_get(b, S0); w_i32_const(b, 0); w_i32_lt_s(b);
                            w_i32_and(b);
                            w_if(b, WT_I64);
                                w_i64_const(b, -9223372036854775808);
                            w_else(b);
                                w_local_get(b, S1); w_f64_convert_i32_s(b); w_i64_reinterpret_f64(b);
                            w_end(b);
                        } else {
                            w_local_get(b, S1); w_f64_convert_i32_s(b); w_i64_reinterpret_f64(b);
                        }
                        did_i32 = true;
                    } else if !is_bit && has_param_i32 && q + 4 < f.ops_len &&
                              ir.ops[f.ops_start + q].code == IR_NUM && ir.ops[f.ops_start + q + 1].code == IR_MUL &&
                              ir.ops[f.ops_start + q + 2].code == IR_LOCAL_GET && ir.ops[f.ops_start + q + 2].a == f.i32_param_loc &&
                              ir.ops[f.ops_start + q + 3].code == IR_ADD &&
                              ir.ops[f.ops_start + q].num >= 2.0 && ir.ops[f.ops_start + q].num <= 16.0 &&
                              (ir.ops[f.ops_start + q].num as! i64) == ir.ops[f.ops_start + q].num {
                        // 4c. `arr[(i * K + seed) % M]` -> direct i32 index & dense array load (skipping NOPs)!
                        var qm_num = q + 4;
                        while qm_num < f.ops_len && ir.ops[f.ops_start + qm_num].code == IR_NOP { qm_num += 1; }
                        var qm_mod = qm_num + 1;
                        while qm_mod < f.ops_len && ir.ops[f.ops_start + qm_mod].code == IR_NOP { qm_mod += 1; }
                        var qm_get = qm_mod + 1;
                        while qm_get < f.ops_len && ir.ops[f.ops_start + qm_get].code == IR_NOP { qm_get += 1; }
                        if qm_get < f.ops_len && ir.ops[f.ops_start + qm_num].code == IR_NUM &&
                           ir.ops[f.ops_start + qm_mod].code == IR_MOD &&
                           ir.ops[f.ops_start + qm_get].code == IR_ELEM_GET && ir.ops[f.ops_start + qm_get].b == 1 &&
                           ir.ops[f.ops_start + qm_num].num >= 2.0 && ir.ops[f.ops_start + qm_num].num <= 1024.0 &&
                           (ir.ops[f.ops_start + qm_num].num as! i64) == ir.ops[f.ops_start + qm_num].num {
                            let kv = ir.ops[f.ops_start + q].num as! i64;
                            let mv = ir.ops[f.ops_start + qm_num].num as! i64;
                            w_local_set(b, T0);
                            w_local_get(b, param_u30_loc);
                            w_local_get(b, i32_l); w_i32_const(b, 1073741824 / kv); w_i32_lt_u(b); w_i32_and(b);
                            w_if(b, WT_I64);
                                w_local_get(b, i32_l); w_i32_const(b, kv); w_i32_mul(b);
                                w_local_get(b, param_i32_loc); w_i32_add(b);
                                if (mv & (mv - 1)) == 0 { w_i32_const(b, mv - 1); w_i32_and(b); }
                                else { w_i32_const(b, mv); w_i32_rem_u(b); }
                                w_local_set(b, S1);
                                cg_emit_i32_elem_get(b, wm, rt, T0, T2, S0, S1, S2, items[..], if loose.len > 0 { loose[qm_get] } else { -1 }, COUNT, F0);
                            w_else(b);
                                w_local_get(b, T0);
                                w_local_get(b, i32_l); w_f64_convert_i32_s(b); w_i64_reinterpret_f64(b);
                                let kbits: u64 = binary::bits_of_f64(kv);
                                w_i64_const(b, kbits as! i64); w_call(b, rt.fn_mul);
                                w_local_get(b, js_loc_base + f.i32_param_loc); w_call(b, rt.fn_add);
                                let mbits: u64 = binary::bits_of_f64(mv);
                                w_i64_const(b, mbits as! i64); w_call(b, rt.fn_mod);
                                w_call(b, cg_index_reader(wm, rt));
                            w_end(b);
                            i = qm_get + 1;
                            did_i32 = true;
                        }
                    } else if q < f.ops_len && ir.ops[f.ops_start + q].code == IR_LOCAL_GET {
                        let rhs_l = ir.ops[f.ops_start + q].a;
                        var q2 = q + 1;
                        while q2 < f.ops_len && ir.ops[f.ops_start + q2].code == IR_NOP { q2 += 1; }
                        if rhs_l < i32_loc_map.len && i32_loc_map[rhs_l] >= 0 && q2 < f.ops_len &&
                           (ir.ops[f.ops_start + q2].code == IR_BXOR || ir.ops[f.ops_start + q2].code == IR_BOR ||
                            ir.ops[f.ops_start + q2].code == IR_BAND) {
                            // 5a. Raw i32 `h <bitop> cc_i32 [; num K; imul_clean] [; num 0; bor] [; local.set dst_i32]`!
                            let bop = ir.ops[f.ops_start + q2].code;
                            w_local_get(b, i32_l); w_local_get(b, i32_loc_map[rhs_l]);
                            if bop == IR_BXOR { w_i32_xor(b); }
                            else if bop == IR_BOR { w_i32_or(b); }
                            else { w_i32_and(b); }
                            var nq = q2 + 1;
                            while nq < f.ops_len && ir.ops[f.ops_start + nq].code == IR_NOP { nq += 1; }
                            if nq + 1 < f.ops_len && ir.ops[f.ops_start + nq].code == IR_NUM &&
                               ir.ops[f.ops_start + nq + 1].code == IR_INTRINSIC &&
                               ir.ops[f.ops_start + nq + 1].a == INTR_MATH_IMUL && ir.ops[f.ops_start + nq + 1].b != 0 &&
                               ir.ops[f.ops_start + nq].num == ir.ops[f.ops_start + nq].num &&
                               ir.ops[f.ops_start + nq].num >= -4503599627370496.0 && ir.ops[f.ops_start + nq].num <= 4503599627370496.0 &&
                               (ir.ops[f.ops_start + nq].num as! i64) == ir.ops[f.ops_start + nq].num {
                                let ku = (ir.ops[f.ops_start + nq].num as! i64) & 4294967295;
                                let ks = if ku >= 2147483648 { ku - 4294967296 } else { ku };
                                w_i32_const(b, ks); w_i32_mul(b);
                                nq += 2;
                                while nq < f.ops_len && ir.ops[f.ops_start + nq].code == IR_NOP { nq += 1; }
                            }
                            if nq + 1 < f.ops_len && ir.ops[f.ops_start + nq].code == IR_NUM && ir.ops[f.ops_start + nq].num == 0.0 &&
                               ir.ops[f.ops_start + nq + 1].code == IR_BOR {
                                nq += 2;
                                while nq < f.ops_len && ir.ops[f.ops_start + nq].code == IR_NOP { nq += 1; }
                            }
                            if nq < f.ops_len && ir.ops[f.ops_start + nq].code == IR_LOCAL_SET &&
                               ir.ops[f.ops_start + nq].a < i32_loc_map.len && i32_loc_map[ir.ops[f.ops_start + nq].a] >= 0 {
                                w_local_set(b, i32_loc_map[ir.ops[f.ops_start + nq].a]);
                                i = nq + 1;
                            } else {
                                w_f64_convert_i32_s(b); w_i64_reinterpret_f64(b);
                                i = nq;
                            }
                            did_i32 = true;
                        } else if rhs_l < i32_loc_map.len && i32_loc_map[rhs_l] >= 0 && q2 < f.ops_len &&
                           ir.ops[f.ops_start + q2].code >= IR_SEQ && ir.ops[f.ops_start + q2].code <= IR_GE {
                            // 5. `l <cmp> l2`
                            let cmp_c = ir.ops[f.ops_start + q2].code;
                            w_local_get(b, i32_l); w_local_get(b, i32_loc_map[rhs_l]);
                            if cmp_c == IR_LT { w_i32_lt_s(b); }
                            else if cmp_c == IR_LE { w_i32_le_s(b); }
                            else if cmp_c == IR_GT { w_i32_gt_s(b); }
                            else if cmp_c == IR_GE { w_i32_ge_s(b); }
                            else if cmp_c == IR_SEQ { w_i32_eq(b); }
                            else { w_i32_ne(b); }
                            i = q2 + 1;
                            if i < f.ops_len && ir.ops[f.ops_start + i].code == IR_NOT { w_i32_eqz(b); i += 1; }
                            if i < f.ops_len && ir.ops[f.ops_start + i].code == IR_TO_BOOL { i += 1; }
                            else { w_if(b, WT_I64); cg_primitive(b, rt, JS_TRUE); w_else(b); cg_primitive(b, rt, JS_FALSE); w_end(b); }
                            did_i32 = true;
                        } else if q2 < f.ops_len && ir.ops[f.ops_start + q2].code >= IR_LT && ir.ops[f.ops_start + q2].code <= IR_GE {
                            // 5b. `i32_l <cmp> rhs_jsval` (e.g. `returned < query.limit` — avoids boxing `i32_l`!)
                            let cmp_c = ir.ops[f.ops_start + q2].code;
                            let rhs_w = js_loc_base + rhs_l;
                            w_is_num_local(b, rhs_w);
                            w_if(b, WT_I32);
                                w_local_get(b, i32_l); w_f64_convert_i32_s(b);
                                w_local_get(b, rhs_w); w_f64_reinterpret_i64(b);
                                if cmp_c == IR_LT { w_f64_lt(b); }
                                else if cmp_c == IR_LE { w_f64_le(b); }
                                else if cmp_c == IR_GT { w_f64_gt(b); }
                                else { w_f64_ge(b); }
                            w_else(b);
                                w_local_get(b, i32_l); w_f64_convert_i32_s(b); w_i64_reinterpret_f64(b);
                                w_local_get(b, rhs_w);
                                if cmp_c == IR_LT { w_call(b, rt.fn_lt); }
                                else if cmp_c == IR_LE { w_call(b, rt.fn_le); }
                                else if cmp_c == IR_GT { w_call(b, rt.fn_gt); }
                                else { w_call(b, rt.fn_ge); }
                                cg_primitive(b, rt, JS_TRUE); w_i64_eq(b);
                            w_end(b);
                            i = q2 + 1;
                            if i < f.ops_len && ir.ops[f.ops_start + i].code == IR_NOT { w_i32_eqz(b); i += 1; }
                            if i < f.ops_len && ir.ops[f.ops_start + i].code == IR_TO_BOOL { i += 1; }
                            else { w_if(b, WT_I64); cg_primitive(b, rt, JS_TRUE); w_else(b); cg_primitive(b, rt, JS_FALSE); w_end(b); }
                            did_i32 = true;
                        } else if !is_bit && rhs_l < i32_loc_map.len && i32_loc_map[rhs_l] >= 0 && !i32_is_bit[rhs_l] && q2 + 2 < f.ops_len &&
                                  ir.ops[f.ops_start + q2].code == IR_ADD && ir.ops[f.ops_start + q2 + 1].code == IR_NUM &&
                                  ir.ops[f.ops_start + q2 + 2].code == IR_MOD &&
                                  ir.ops[f.ops_start + q2 + 1].num >= 2.0 && ir.ops[f.ops_start + q2 + 1].num <= 1024.0 &&
                                  (ir.ops[f.ops_start + q2 + 1].num as! i64) == ir.ops[f.ops_start + q2 + 1].num {
                            // 6. `(l + l2) % M [+ K] [-> sb.push_val 1 | elem.get]` (e.g. `(i + j) % 3 + 1` in html!)
                            let mv = ir.ops[f.ops_start + q2 + 1].num as! i64;
                            w_local_get(b, i32_l); w_local_get(b, i32_loc_map[rhs_l]); w_i32_add(b); w_local_tee(b, S0); w_local_tee(b, S1);
                            w_i32_const(b, 0); w_i32_ge_s(b);
                            w_if(b, WT_I32);
                                w_local_get(b, S1);
                                if (mv & (mv - 1)) == 0 { w_i32_const(b, mv - 1); w_i32_and(b); }
                                else { w_i32_const(b, mv); w_i32_rem_u(b); }
                            w_else(b);
                                w_local_get(b, S1); w_i32_const(b, mv); w_i32_rem_s(b);
                            w_end(b);
                            w_local_set(b, S1);
                            i = q2 + 3;
                            var had_k2 = false;
                            if i + 1 < f.ops_len && ir.ops[f.ops_start + i].code == IR_NUM &&
                               ir.ops[f.ops_start + i + 1].code == IR_ADD &&
                               binary::bits_of_f64(ir.ops[f.ops_start + i].num) != 0x8000000000000000 &&
                               ir.ops[f.ops_start + i].num >= -1000.0 && ir.ops[f.ops_start + i].num <= 1000.0 &&
                               (ir.ops[f.ops_start + i].num as! i64) == ir.ops[f.ops_start + i].num {
                                had_k2 = true;
                                w_local_get(b, S1); w_i32_const(b, ir.ops[f.ops_start + i].num as! i64); w_i32_add(b); w_local_set(b, S1);
                                i += 2;
                            }
                            if i < f.ops_len && ir.ops[f.ops_start + i].code == IR_SB_PUSH_VAL && ir.ops[f.ops_start + i].b == 1 {
                                cg_emit_i32_to_sb(b, rt, js_loc_base + ir.ops[f.ops_start + i].a, S1, S0, S2, S3);
                                i += 1;
                            } else if i < f.ops_len && ir.ops[f.ops_start + i].code == IR_ELEM_GET && ir.ops[f.ops_start + i].b == 1 {
                                w_local_set(b, T0);
                                cg_emit_i32_elem_get(b, wm, rt, T0, T2, S0, S1, S2, items[..], if loose.len > 0 { loose[i] } else { -1 }, COUNT, F0);
                                i += 1;
                            } else if i < f.ops_len && ir.ops[f.ops_start + i].code == IR_CONST_TBL_GET {
                                let top = ir.ops[f.ops_start + i];
                                cg_emit_const_tbl_i32(b, wm, rt, m, ir, top.a, top.b != 0, S1, false);
                                i += 1;
                            } else if !had_k2 {
                                // Preserve ECMAScript -0.0 when dividend < 0 and remainder == 0.
                                w_local_get(b, S1); w_i32_eqz(b);
                                w_local_get(b, S0); w_i32_const(b, 0); w_i32_lt_s(b);
                                w_i32_and(b);
                                w_if(b, WT_I64);
                                    w_i64_const(b, -9223372036854775808);
                                w_else(b);
                                    w_local_get(b, S1); w_f64_convert_i32_s(b); w_i64_reinterpret_f64(b);
                                w_end(b);
                            } else {
                                w_local_get(b, S1); w_f64_convert_i32_s(b); w_i64_reinterpret_f64(b);
                            }
                            did_i32 = true;
                        } else if !is_bit && has_param_i32 && rhs_l == f.i32_param_loc && q2 < f.ops_len &&
                                  ir.ops[f.ops_start + q2].code == IR_ADD && ir.ops[f.ops_start + q2].a == 0 {
                            // 7. `(i + seed) % M` (skipping NOPs) OR `i + seed` -> direct `i32` when `param_u30_loc != 0`!
                            var qn = q2 + 1;
                            while qn < f.ops_len && ir.ops[f.ops_start + qn].code == IR_NOP { qn += 1; }
                            var qm = qn + 1;
                            while qm < f.ops_len && ir.ops[f.ops_start + qm].code == IR_NOP { qm += 1; }
                            if qm < f.ops_len && ir.ops[f.ops_start + qn].code == IR_NUM && ir.ops[f.ops_start + qm].code == IR_MOD &&
                               ir.ops[f.ops_start + qn].num >= 2.0 && ir.ops[f.ops_start + qn].num <= 1024.0 &&
                               (ir.ops[f.ops_start + qn].num as! i64) == ir.ops[f.ops_start + qn].num {
                                let mv = ir.ops[f.ops_start + qn].num as! i64;
                                var next_i = qm + 1;
                                while next_i < f.ops_len && ir.ops[f.ops_start + next_i].code == IR_NOP { next_i += 1; }
                                if next_i < f.ops_len && ir.ops[f.ops_start + next_i].code == IR_CONST_TBL_GET {
                                    let top = ir.ops[f.ops_start + next_i];
                                    let tbl = ir.const_tables[top.a];
                                    w_local_get(b, param_u30_loc); w_local_get(b, i32_l); w_i32_const(b, 1073741824); w_i32_lt_u(b); w_i32_and(b);
                                    w_if(b, WT_I64);
                                        w_local_get(b, i32_l); w_local_get(b, param_i32_loc); w_i32_add(b);
                                        if (mv & (mv - 1)) == 0 { w_i32_const(b, mv - 1); w_i32_and(b); }
                                        else { w_i32_const(b, mv); w_i32_rem_u(b); }
                                        w_local_set(b, S1);
                                        cg_emit_const_tbl_i32(b, wm, rt, m, ir, top.a, top.b != 0, S1, mv <= tbl.rows);
                                    w_else(b);
                                        w_local_get(b, i32_l); w_f64_convert_i32_s(b); w_i64_reinterpret_f64(b);
                                        w_local_get(b, js_loc_base + rhs_l);
                                        w_call(b, rt.fn_add);
                                        let mbits: u64 = binary::bits_of_f64(mv);
                                        w_i64_const(b, mbits as! i64);
                                        w_call(b, rt.fn_mod); w_local_set(b, T0);
                                        w_is_num_local(b, T0);
                                        w_if(b, WT_I64);
                                            w_local_get(b, T0); w_f64_reinterpret_i64(b); w_local_tee(b, F0);
                                            w_i32_trunc_sat_f64_u(b); w_local_tee(b, S1);
                                            w_f64_convert_i32_u(b); w_local_get(b, F0); w_f64_eq(b);
                                            w_if(b, WT_I64);
                                                cg_emit_const_tbl_i32(b, wm, rt, m, ir, top.a, top.b != 0, S1, false);
                                            w_else(b);
                                                if top.b != 0 { w_i64_const(b, 0); } else { cg_primitive(b, rt, JS_UNDEF); }
                                            w_end(b);
                                        w_else(b);
                                            if top.b != 0 { w_i64_const(b, 0); } else { cg_primitive(b, rt, JS_UNDEF); }
                                        w_end(b);
                                    w_end(b);
                                    i = next_i + 1;
                                    did_i32 = true;
                                } else if next_i < f.ops_len && ir.ops[f.ops_start + next_i].code == IR_ELEM_GET && ir.ops[f.ops_start + next_i].b == 1 {
                                    w_local_set(b, T0);
                                    w_local_get(b, param_u30_loc); w_local_get(b, i32_l); w_i32_const(b, 1073741824); w_i32_lt_u(b); w_i32_and(b);
                                    w_if(b, WT_I64);
                                        w_local_get(b, i32_l); w_local_get(b, param_i32_loc); w_i32_add(b);
                                        if (mv & (mv - 1)) == 0 { w_i32_const(b, mv - 1); w_i32_and(b); }
                                        else { w_i32_const(b, mv); w_i32_rem_u(b); }
                                        w_local_set(b, S1);
                                        cg_emit_i32_elem_get(b, wm, rt, T0, T2, S0, S1, S2, items[..], if loose.len > 0 { loose[next_i] } else { -1 }, COUNT, F0);
                                    w_else(b);
                                        w_local_get(b, T0);
                                        w_local_get(b, i32_l); w_f64_convert_i32_s(b); w_i64_reinterpret_f64(b);
                                        w_local_get(b, js_loc_base + rhs_l);
                                        w_call(b, rt.fn_add);
                                        let mbits: u64 = binary::bits_of_f64(mv);
                                        w_i64_const(b, mbits as! i64);
                                        w_call(b, rt.fn_mod);
                                        w_call(b, cg_index_reader(wm, rt));
                                    w_end(b);
                                    i = next_i + 1;
                                    did_i32 = true;
                                } else if next_i + 1 < f.ops_len && ir.ops[f.ops_start + next_i].code == IR_NUM &&
                                          ir.ops[f.ops_start + next_i + 1].code == IR_SEQ &&
                                          ir.ops[f.ops_start + next_i].num >= 0.0 && ir.ops[f.ops_start + next_i].num < mv &&
                                          (ir.ops[f.ops_start + next_i].num as! i64) == ir.ops[f.ops_start + next_i].num {
                                    // `(i + seed) % M === K` (e.g. json-api `(i+seed) % 8 === 5`)!
                                    let kv_num = ir.ops[f.ops_start + next_i].num as! i64;
                                    w_local_get(b, param_u30_loc); w_local_get(b, i32_l); w_i32_const(b, 1073741824); w_i32_lt_u(b); w_i32_and(b);
                                    w_if(b, WT_I32);
                                        w_local_get(b, i32_l); w_local_get(b, param_i32_loc); w_i32_add(b);
                                        if (mv & (mv - 1)) == 0 { w_i32_const(b, mv - 1); w_i32_and(b); }
                                        else { w_i32_const(b, mv); w_i32_rem_u(b); }
                                        w_i32_const(b, kv_num); w_i32_eq(b);
                                    w_else(b);
                                        w_local_get(b, i32_l); w_f64_convert_i32_s(b); w_i64_reinterpret_f64(b);
                                        w_local_get(b, js_loc_base + rhs_l); w_call(b, rt.fn_add);
                                        let mbits: u64 = binary::bits_of_f64(mv);
                                        w_i64_const(b, mbits as! i64); w_call(b, rt.fn_mod);
                                        let kbits: u64 = binary::bits_of_f64(kv_num);
                                        w_i64_const(b, kbits as! i64); w_call(b, rt.fn_seq);
                                    w_end(b);
                                    i = next_i + 2;
                                    if i < f.ops_len && ir.ops[f.ops_start + i].code == IR_NOT { w_i32_eqz(b); i += 1; }
                                    if i < f.ops_len && ir.ops[f.ops_start + i].code == IR_TO_BOOL { i += 1; }
                                    else { w_if(b, WT_I64); cg_primitive(b, rt, JS_TRUE); w_else(b); cg_primitive(b, rt, JS_FALSE); w_end(b); }
                                    did_i32 = true;
                                }
                            }
                            if !did_i32 {
                                // 7c. `i + seed` -> direct `i32.add` when `param_u30_loc && 0 <= i < 2^30` (avoids `fn_add` call and signed overflow)!
                                w_local_get(b, param_u30_loc); w_local_get(b, i32_l); w_i32_const(b, 1073741824); w_i32_lt_u(b); w_i32_and(b);
                                w_if(b, WT_I64);
                                    w_local_get(b, i32_l); w_local_get(b, param_i32_loc); w_i32_add(b);
                                    w_f64_convert_i32_s(b); w_i64_reinterpret_f64(b);
                                w_else(b);
                                    w_local_get(b, i32_l); w_f64_convert_i32_s(b); w_i64_reinterpret_f64(b);
                                    w_local_get(b, js_loc_base + rhs_l); w_call(b, rt.fn_add);
                                w_end(b);
                                i = q2 + 1;
                                did_i32 = true;
                            }
                        }
                    } else if !is_bit && q < f.ops_len && ir.ops[f.ops_start + q].code == IR_CONST_TBL_GET {
                        let top = ir.ops[f.ops_start + q];
                        cg_emit_const_tbl_i32(b, wm, rt, m, ir, top.a, top.b != 0, i32_l, false);
                        i = q + 1;
                        did_i32 = true;
                    } else if !is_bit && q < f.ops_len && ir.ops[f.ops_start + q].code == IR_ELEM_GET && ir.ops[f.ops_start + q].b == 1 {
                        // 8. `arr[l]` (e.g. `names[j]` in html!)
                        w_local_set(b, T0);
                        w_local_get(b, i32_l); w_local_set(b, S1);
                        cg_emit_i32_elem_get(b, wm, rt, T0, T2, S0, S1, S2, items[..], if loose.len > 0 { loose[q] } else { -1 }, COUNT, F0);
                        i = q + 1;
                        did_i32 = true;
                    } else if !is_bit && q < f.ops_len && ir.ops[f.ops_start + q].code == IR_SB_PUSH_VAL && ir.ops[f.ops_start + q].b == 1 {
                        // 9. `sb.push_val SB 1` of `i32` (e.g. `i`, `j` in html & `i` in router!)
                        cg_emit_i32_to_sb(b, rt, js_loc_base + ir.ops[f.ops_start + q].a, i32_l, S0, S2, S3);
                        i = q + 1;
                        did_i32 = true;
                    } else if q < f.ops_len && ir.ops[f.ops_start + q].code == IR_TO_BOOL {
                        // 10. `to_bool(l)` -> `l != 0`
                        w_local_get(b, i32_l); w_i32_const(b, 0); w_i32_ne(b);
                        i = q + 1;
                        did_i32 = true;
                    } else if q + 1 < f.ops_len && ir.ops[f.ops_start + q].code == IR_NOT && ir.ops[f.ops_start + q + 1].code == IR_TO_BOOL {
                        w_local_get(b, i32_l); w_i32_eqz(b);
                        i = q + 2;
                        did_i32 = true;
                    }
                    if !did_i32 {
                        w_local_get(b, i32_l); w_f64_convert_i32_s(b); w_i64_reinterpret_f64(b);
                    }
                } else if op.a < counts.len && counts[op.a] >= 0 {
                    if i < f.ops_len && ir.ops[f.ops_start + i].code == IR_POP { i += 1; } else { w_count_value(b, counts[op.a]); }
                } else {
                    w_local_get(b, js_loc_base + op.a);
                }
            }
        } else if c == IR_LOCAL_SET {
            if i32_opt_count > 0 && op.a < i32_loc_map.len && i32_loc_map[op.a] >= 0 {
                w_f64_reinterpret_i64(b); w_i32_trunc_sat_f64_s(b); w_local_set(b, i32_loc_map[op.a]);
            } else {
                let before = ir.ops[f.ops_start + max(i - 2, 0)].code;
                if op.a < counts.len && counts[op.a] >= 0 && before != IR_UNDEF && before != IR_TDZ_VAL {
                    w_f64_reinterpret_i64(b); w_i64_trunc_sat_f64_s(b); w_local_set(b, counts[op.a]);
                    w_mirror(b, mirrors, counts[op.a], js_loc_base, op.a);
                } else { w_local_set(b, js_loc_base + op.a); }
                if has_param_i32 && op.a == f.i32_param_loc {
                    w_is_num_local(b, js_loc_base + op.a);
                    w_if(b, WT_I32);
                        w_local_get(b, js_loc_base + op.a); w_f64_reinterpret_i64(b); w_local_tee(b, F0);
                        w_i32_trunc_sat_f64_s(b); w_local_tee(b, param_i32_loc);
                        w_f64_convert_i32_s(b); w_local_get(b, F0); w_f64_eq(b);
                        w_local_get(b, param_i32_loc); w_i32_const(b, 0); w_i32_ge_s(b); w_i32_and(b);
                        w_local_get(b, param_i32_loc); w_i32_const(b, 1073741824); w_i32_lt_s(b); w_i32_and(b);
                    w_else(b); w_i32_const(b, 0); w_end(b);
                    w_local_set(b, param_u30_loc);
                }
            }
        } else if c == IR_LOCAL_TEE {
            if op.a < counts.len && counts[op.a] >= 0 {
                w_f64_reinterpret_i64(b); w_i64_trunc_sat_f64_s(b); w_local_set(b, counts[op.a]);
                w_mirror(b, mirrors, counts[op.a], js_loc_base, op.a);
                w_count_value(b, counts[op.a]);
            } else { w_local_tee(b, js_loc_base + op.a); }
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
        } else if c == IR_CELL_NEW && op.b > 0 {
            // Draw consecutive numbers for the private names of this class.
            // They count down from the end of the address space.
            w_drop(b);
            w_i32_const(b, rt.private_names);
            w_i32_const(b, rt.private_names); w_i32_load(b, 0); w_i32_const(b, op.b); w_i32_sub(b); w_local_tee(b, S1);
            w_i32_store(b, 0); w_local_get(b, S1); w_i64_extend_i32_u(b);
        } else if c == IR_CELL_NEW {
            w_local_set(b, T0);
            if op.a > 0 {
                w_module_ptr(b, rt, rt.module_cells + (op.a-1)*8);
            } else {
                w_i32_const(b, 8);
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
            if op.b != 0 { cg_shared_text(b, op.b, S1, T0); }
            else { w_i64_load(b, 0); }
        } else if c == IR_CELL_SET {
            w_local_set(b, T0);
            w_local_get(b, js_loc_base + op.a);
            w_i32_wrap_i64(b);
            w_local_get(b, T0);
            w_i64_store(b, 0);
        } else if c == IR_UPVAL_GET || c == IR_FAR_GET {
            // The environment of this function, or of the one that an inlined method came from.
            let far = c == IR_FAR_GET;
            let at = ir.funcs[if far { op.b } else { fid }].upval_start + op.a;
            let mode = ir.capture_modes[at];
            if far { w_local_get(b, js_loc_base + op.c - 1); w_i32_wrap_i64(b); w_i32_load(b, 28); } else { w_local_get(b, 0); }
            if mode == CAP_VALUE { w_i64_load(b, rt.capture_offsets[at]); }
            else if !rt.direct_capture[if far { op.b } else { f.id }] { w_i32_load(b, rt.capture_offsets[at]); }
            if mode == CAP_CELL && op.b != 0 && !far { cg_shared_text(b, op.b, S1, T0); }
            else if mode == CAP_CELL { w_i64_load(b, 0); }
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
            if op.c == 1 && rt.g_intrinsic_dirty >= 0 {
                w_global_get(b, rt.g_global_obj); w_push_static_str_atom(b, wm, rt, m, op.a);
                w_call(b, rt.fn_prop_find_own); w_local_tee(b, S0);
                w_if(b, WT_VOID);
                    w_local_get(b, S0); w_local_get(b, S0); w_i32_load(b, PROP_FLAGS);
                    w_i32_const(b, PDF_INTRINSIC); w_i32_or(b); w_i32_store(b, PROP_FLAGS);
                w_end(b);
            }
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
        } else if c == IR_THIS && f.derived_this >= 0 {
            cg_primitive(b, rt, JS_TDZ); // the receiver is the new target here
        } else if c == IR_THIS {
            w_local_get(b, 1);
        } else if c == IR_NEW_TARGET {
            if is_gen { cg_primitive(b, rt, JS_UNDEF); }
            else { w_local_get(b, if is_fast { 1 } else { 4 }); }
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
            cg_argument_count(b, op.a);
            w_f64_convert_i32_u(b); w_i64_reinterpret_f64(b);
        } else if c == IR_ARG_ITEM {
            w_local_set(b, T0);
            w_block(b, WT_I64);
                w_block(b, WT_VOID);
                    w_local_get(b, T0); w_f64_reinterpret_i64(b); w_local_tee(b, F0);
                    w_i32_trunc_sat_f64_u(b); w_local_tee(b, S1); w_f64_convert_i32_u(b);
                    w_local_get(b, F0); w_f64_ne(b); w_br_if(b, 0);
                    w_local_get(b, S1); w_local_get(b, 3); w_i32_ge_u(b); w_br_if(b, 0);
                    if op.a > 0 { w_local_get(b, S1); w_i32_const(b, op.a); w_i32_add(b); w_local_get(b, 3); w_i32_ge_u(b); w_br_if(b, 0); }
                    w_local_get(b, 2); w_local_get(b, S1); w_i32_const(b, 3); w_i32_shl(b); w_i32_add(b); w_i64_load(b, op.a * 8); w_br(b, 1);
                w_end(b);
                cg_argument_list(b, wm, rt, m, f, op); w_local_get(b, T0); w_call(b, cg_index_reader(wm, rt));
            w_end(b);
        } else if c == IR_APPLY {
            let argc = if op.b >= 2 { 3 } else { 2 };
            for j in argc + 1 { w_local_set(b, T0 + argc - j); }
            w_local_get(b, T0); w_i32_const(b, if argc == 3 { BI_REFLECT_APPLY } else { BI_FN_APPLY }); w_call(b, rt_is_builtin(wm, rt));
            w_if(b, WT_I64);
                w_local_get(b, T0 + argc - 1); w_local_get(b, T0 + argc);
                w_local_get(b, 2); w_i32_const(b, op.a * 8); w_i32_add(b);
                cg_argument_count(b, op.a);
                cg_primitive(b, rt, JS_UNDEF);
                if op.c == 1 && cg_tail_call(f, try_catch_stack.len) { w_return_call(b, rt_tail_call(wm, rt)); }
                else { w_call(b, rt.fn_call); }
            w_else(b);
                w_i32_const(b, argc * 8); w_call(b, rt.fn_alloc); w_local_set(b, S0);
                for j in argc - 1 { w_local_get(b, S0); w_local_get(b, T0 + 2 + j); w_i64_store(b, j * 8); }
                w_local_get(b, S0); cg_argument_list(b, wm, rt, m, f, op); w_i64_store(b, (argc - 1) * 8);
                w_local_get(b, T0); w_local_get(b, T0 + 1); w_local_get(b, S0); w_i32_const(b, argc); cg_primitive(b, rt, JS_UNDEF); w_call(b, rt.fn_call);
            w_end(b);
        } else if c == IR_REST_ARR {
            // Calls that only hand the arguments on read them themselves.
            if op.b != 0 { cg_primitive(b, rt, JS_UNDEF); }
            else { w_local_get(b, 2); w_local_get(b, 3); w_i32_const(b, op.a); w_call(b, rt.fn_rest_arr); }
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
                w_local_get(b, T0); w_i32_wrap_i64(b); w_i32_load(b, 8); w_i32_const(b, op.a * PROP_ENTRY_SIZE); w_i32_add(b); w_local_tee(b, S0);
                w_local_get(b, js_loc_base + op.b); w_i32_wrap_i64(b); w_i32_store(b, PROP_ARG_CELL);
                w_mark_mapped(b, S0);
            w_end(b);
        } else if c == IR_ARGUMENTS_OBJ {
            if op.b != 0 { cg_primitive(b, rt, JS_UNDEF); continue; }
            w_local_get(b, 2); w_local_get(b, 3);
            if f.mapped_args { w_local_get(b, 0); w_i32_load(b, rt.capture_bytes[f.id] + 8); }
            else { w_i32_const(b, 0); }
            w_call(b, cg_new_arguments(wm, rt, m));
        } else if c == IR_ADD && op.b == 3 {
            // A text takes care of the whole assignment, which ends after
            // the next five operations. Other values go through them.
            let set = ir.ops[f.ops_start + i + 3];
            w_local_set(b, T1); w_local_set(b, T0);
            w_has_tag_local(b, T0, TAG_STR);
            w_if(b, WT_VOID);
                w_local_get(b, js_loc_base + op.c); w_push_static_str_atom(b, wm, rt, m, set.a);
                w_local_get(b, T0); w_local_get(b, T1); w_i32_const(b, set.b); w_call(b, rt.fn_text_append);
            w_else(b);
                w_local_get(b, T0); w_local_get(b, T1);
                cg_inline_arith(b, T0, T1, F0, 0, rt.fn_add, -1, -1);
            append_end = i + 5;
        } else if c == IR_ADD && op.b != 0 {
            // The text still is the cell's own if no read took the mark off
            // since it was lent. An object may run such a read while it is
            // converted, so it never appends in place.
            w_local_set(b, T1); w_local_set(b, T0);
            w_is_num_local(b, T0); w_is_num_local(b, T1); w_i32_and(b);
            w_if(b, WT_I64);
                w_local_get(b, T0); w_f64_reinterpret_i64(b); w_local_get(b, T1); w_f64_reinterpret_i64(b); w_f64_add(b);
                cg_inline_box_f64(b, F0);
            w_else(b);
                w_has_tag_local(b, T0, TAG_STR);
                w_if(b, WT_I64);
                    w_local_get(b, T0); w_local_get(b, T1);
                    if op.b == 1 { w_local_get(b, js_loc_base + op.c); w_i32_wrap_i64(b); }
                    else { cg_capture_word(b, rt, f, op.c); }
                    w_i64_load(b, 0); w_local_get(b, T0); w_i64_const(b, STR_LENT); w_i64_or(b); w_i64_eq(b);
                    w_is_objlike_local(b, T1); w_i32_eqz(b); w_i32_and(b);
                    w_call(b, rt.fn_str_append);
                    w_i64_const(b, STR_OWNED); w_i64_or(b);
                w_else(b);
                    w_local_get(b, T0); w_local_get(b, T1); w_call(b, rt.fn_add);
                w_end(b);
            w_end(b);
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
            let by = literal_divisor(ir.ops[f.ops_start + i - 2]);
            w_local_set(b, T1); w_local_set(b, T0);
            w_block(b, WT_I64);
                w_block(b, WT_VOID);
                    w_local_get(b, T0); w_i64_const(b, 0); w_i64_lt_s(b); w_br_if(b, 0);
                    if by > 0 {
                        w_local_get(b, T0); w_f64_reinterpret_i64(b); w_local_tee(b, F0);
                        w_i32_trunc_sat_f64_u(b); w_local_tee(b, S0); w_f64_convert_i32_u(b);
                        w_local_get(b, F0); w_f64_ne(b); w_br_if(b, 0);
                        w_local_get(b, S0);
                        if (by & (by - 1)) == 0 { w_i32_const(b, by - 1); w_i32_and(b); } else { w_i32_const(b, by); w_i32_rem_u(b); }
                        w_f64_convert_i32_u(b); w_i64_reinterpret_f64(b); w_br(b, 1);
                    } else {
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
                    }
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
            // Of a test for bits only matters whether it finds any.
            let next = if i < f.ops_len { ir.ops[f.ops_start + i] } else { IrOp {} };
            let test = if i + 1 < f.ops_len { ir.ops[f.ops_start + i + 1].code } else { 0 };
            let zero = next.code == IR_NUM && next.num == 0.0 && test >= IR_EQ && test <= IR_SNE;
            if c == IR_BAND && literal && (zero || next.code == IR_TO_BOOL || next.code == IR_NOT) {
                w_bit_guard(b, T0);
                w_if(b, WT_I32);
                    w_bit_operand(b, T0); w_bit_operand(b, T1); w_i32_and(b);
                w_else(b);
                    w_local_get(b, T0); w_local_get(b, T1); w_call(b, rt.fn_band); w_f64_reinterpret_i64(b); w_i32_trunc_sat_f64_s(b);
                w_end(b);
                var none = false;
                if zero { none = test == IR_EQ || test == IR_SEQ; i += 2; }
                if i < f.ops_len && ir.ops[f.ops_start + i].code == IR_NOT { none = !none; i += 1; }
                if none { w_i32_eqz(b); }
                if i < f.ops_len && ir.ops[f.ops_start + i].code == IR_TO_BOOL { i += 1; }
                else { w_if(b, WT_I64); cg_primitive(b, rt, JS_TRUE); w_else(b); cg_primitive(b, rt, JS_FALSE); w_end(b); }
            } else {
                w_bit_guard(b, T0);
                if !literal && rhs.code != IR_SHR { w_bit_guard(b, T1); w_i32_and(b); }
                w_if(b, WT_I64);
                    w_bit_operand(b, T0); w_bit_operand(b, T1); w_bit_result(b, kind);
                w_else(b);
                    w_local_get(b, T0); w_local_get(b, T1); w_call(b, helpers[kind]);
                w_end(b);
            }
        } else if c >= IR_SEQ && c <= IR_GE && branches.roles.len > 0 && cg_compare_leaf(ir, f, branches, i) {
            let rhs = ir.ops[f.ops_start + i - 2];
            let negated = ir.ops[f.ops_start + i].code == IR_NOT;
            i += if negated { 2 } else { 1 };
            let leaf = branches.leaves[branches.leaf_at[i - 1]];
            branches.leaf_at[i - 1] = -1;
            jumps += 1;
            w_local_set(b, T1); w_local_set(b, T0);
            cg_open_blocks(b, leaf);
            let depth = leaf.depth + (if leaf.outer >= 0 { cg_label_depth(arms[..], leaf.outer) } else { 0 });
            let want = leaf.jump_if != negated;
            if c == IR_SEQ || c == IR_SNE {
                let equal = want == (c == IR_SEQ);
                if rhs.code == IR_NUM {
                    // Anything but this number has other bits.
                    w_local_get(b, T0);
                    if rhs.num == 0.0 { w_f64_reinterpret_i64(b); w_f64_const(b, 0.0); if equal { w_f64_eq(b); } else { w_f64_ne(b); } }
                    else { w_i64_const(b, binary::bits_of_f64(rhs.num) as! i64); if equal { w_i64_eq(b); } else { w_i64_ne(b); } }
                    w_br_if(b, depth);
                } else { cg_compare_jump(b, rt, T0, T1, IR_SEQ, equal, depth); }
            } else if rhs.code == IR_NUM && rhs.num == rhs.num {
                // If the first answer is no, it stands for any number.
                if !want { w_block(b, WT_VOID); }
                w_local_get(b, T0); w_f64_reinterpret_i64(b); w_local_tee(b, F0); w_f64_const(b, rhs.num); w_order(b, c);
                w_br_if(b, if want { depth } else { 0 });
                if want { w_block(b, WT_VOID); }
                    w_local_get(b, F0); w_local_get(b, F0); w_f64_eq(b); w_br_if(b, if want { 0 } else { depth + 1 });
                    cg_order_any(b, rt, T0, T1, c);
                    if !want { w_i32_eqz(b); }
                    w_br_if(b, depth + 1);
                w_end(b);
            } else { cg_compare_jump(b, rt, T0, T1, c, want, depth); }
            for _ in leaf.closes { w_end(b); }
        } else if c >= IR_EQ && c <= IR_GE {
            let text = ir.ops[f.ops_start + i - 2].code == IR_STR;
            if (c == IR_EQ || c == IR_NE) && !text {
                let rhs = ir.ops[f.ops_start + i - 2];
                if (rhs.code == IR_NULL || rhs.code == IR_UNDEF) && !rt.test_host {
                    // Nothing else equals null or undefined, whose bits differ in the last place.
                    w_drop(b); w_i64_const(b, -2); w_i64_and(b); w_i64_const(b, JS_UNDEF); w_i64_eq(b);
                } else {
                    w_local_set(b, T1); w_local_set(b, T0);
                    w_local_get(b, T0); w_f64_reinterpret_i64(b); w_local_get(b, T1); w_f64_reinterpret_i64(b); w_f64_eq(b);
                    w_if(b, WT_I32);
                        w_i32_const(b, 1);
                    w_else(b);
                        w_is_num_local(b, T0);
                        if rhs.code != IR_NUM { w_is_num_local(b, T1); w_i32_and(b); }
                        w_if(b, WT_I32);
                            w_i32_const(b, 0);
                        w_else(b);
                            w_local_get(b, T0); w_local_get(b, T1); w_call(b, rt.fn_eq);
                        w_end(b);
                    w_end(b);
                }
                if c == IR_NE { w_i32_eqz(b); }
            } else if c == IR_SEQ || c == IR_SNE || text && c <= IR_NE {
                // A literal non-number rules out the inline numeric path.
                // String equality still compares contents across allocations.
                let rhs = ir.ops[f.ops_start + i - 2].code;
                if rhs == IR_STR || rhs == IR_BOOL || rhs == IR_NULL || rhs == IR_UNDEF {
                    if rhs == IR_STR {
                        // Fast pointer-identity + inline 0..16-byte literal compare before fn_str_eq.
                        let rhs_op = ir.ops[f.ops_start + i - 2];
                        w_local_set(b, T1); w_local_tee(b, T0); w_local_get(b, T1); w_i64_eq(b);
                        w_if(b, WT_I32);
                            w_i32_const(b, 1);
                        w_else(b);
                            w_has_tag_local(b, T0, TAG_STR);
                            w_if(b, WT_I32);
                                if rhs_op.a >= 0 && rhs_op.a < PRIVATE_KEY && model_atom_bytes(m, rhs_op.a).len <= 16 {
                                    let lit = model_atom_bytes(m, rhs_op.a);
                                    if lit.len == 0 {
                                        w_local_get(b, T0); w_i32_wrap_i64(b); w_i32_load(b, 0); w_i32_eqz(b);
                                    } else if lit.len <= 8 {
                                        var w: u64 = 0;
                                        for k in lit.len { w |= (lit[k] as u64) << ((8 * k) as u64); }
                                        w_local_get(b, T0); w_i32_wrap_i64(b); w_local_tee(b, S0);
                                        w_i32_load(b, 0); w_i32_const(b, lit.len); w_i32_eq(b);
                                        w_if(b, WT_I32);
                                            w_local_get(b, S0); w_i64_load(b, lit.len);
                                            if lit.len < 8 { w_i64_const(b, (8 - lit.len) * 8); w_i64_shr_u(b); }
                                            w_i64_const(b, w as! i64); w_i64_eq(b);
                                        w_else(b); w_i32_const(b, 0); w_end(b);
                                    } else {
                                        var w0: u64 = 0;
                                        var w1: u64 = 0;
                                        for k in 8 {
                                            w0 |= (lit[k] as u64) << ((8 * k) as u64);
                                            w1 |= (lit[lit.len - 8 + k] as u64) << ((8 * k) as u64);
                                        }
                                        w_local_get(b, T0); w_i32_wrap_i64(b); w_local_tee(b, S0);
                                        w_i32_load(b, 0); w_i32_const(b, lit.len); w_i32_eq(b);
                                        w_if(b, WT_I32);
                                            w_local_get(b, S0); w_i64_load(b, 8); w_i64_const(b, w0 as! i64); w_i64_eq(b);
                                            w_local_get(b, S0); w_i64_load(b, lit.len); w_i64_const(b, w1 as! i64); w_i64_eq(b);
                                            w_i32_and(b);
                                        w_else(b); w_i32_const(b, 0); w_end(b);
                                    }
                                } else {
                                    w_local_get(b, T0); w_i32_wrap_i64(b); w_local_get(b, T1); w_i32_wrap_i64(b);
                                    w_call(b, rt.fn_str_eq);
                                }
                            w_else(b);
                                if c <= IR_NE { w_local_get(b, T0); w_local_get(b, T1); w_call(b, rt.fn_eq); }
                                else { w_i32_const(b, 0); }
                            w_end(b);
                        w_end(b);
                    } else { w_i64_eq(b); }
                    if c == IR_SNE || c == IR_NE { w_i32_eqz(b); }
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
            let typed = if i + 1 < f.ops_len && ir.ops[f.ops_start + i].code == IR_STR && ir.ops[f.ops_start + i].a >= 0 && ir.ops[f.ops_start + i].a < PRIVATE_KEY {
                ir.ops[f.ops_start + i + 1].code
            } else { -1 };
            if typed >= IR_EQ && typed <= IR_SNE {
                // `typeof x === "name"` asks for the tag and needs no text.
                w_local_set(b, T0);
                cg_type_test(b, wm, rt, m, T0, ir.ops[f.ops_start + i].a);
                i += 2;
                if typed == IR_SNE || typed == IR_NE { w_i32_eqz(b); }
                if i < f.ops_len && ir.ops[f.ops_start + i].code == IR_NOT { w_i32_eqz(b); i += 1; }
                if i < f.ops_len && ir.ops[f.ops_start + i].code == IR_TO_BOOL { i += 1; }
                else { w_if(b, WT_I64); cg_primitive(b, rt, JS_TRUE); w_else(b); cg_primitive(b, rt, JS_FALSE); w_end(b); }
            } else { w_call(b, rt.fn_typeof); }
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
            w_local_tee(b, T0); w_i64_const(b, TAG_PRIM); w_i64_lt_u(b);
            w_if(b, WT_I64); w_local_get(b, T0); w_f64_reinterpret_i64(b); w_call(b, rt.fn_num_to_str);
            w_else(b);
                w_has_tag_local(b, T0, TAG_STR);
                w_if(b, WT_I64); w_local_get(b, T0);
                w_else(b);
                    if op.b == 1 { w_push_static_str(b, wm, rt, m, ""); w_local_get(b, T0); w_call(b, rt.fn_add); }
                    else { w_local_get(b, T0); rx_string(b, wm, rt, m, T0); w_local_get(b, T0); }
                w_end(b);
            w_end(b);
        } else if c == IR_INC_VAL || c == IR_DEC_VAL {
            let delta: i64 = if c == IR_INC_VAL { 1 } else { -1 };
            let fdelta: f64 = if c == IR_INC_VAL { 1.0 } else { -1.0 };
            w_local_tee(b, T0); w_f64_reinterpret_i64(b);
            w_f64_const(b, fdelta); w_f64_add(b);
            w_local_tee(b, F0); w_local_get(b, F0); w_f64_eq(b);
            w_if(b, WT_I64);
                w_local_get(b, F0); w_i64_reinterpret_f64(b);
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
            w_global_get(b, rt.g_trace_depth); w_i32_const(b, TRACE_DEPTH); w_i32_lt_u(b); w_i32_and(b);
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
                cg_batch_pair(b, rt, ir, op, js_loc_base, S0, S1, S2, S3, has_prop_set);
            } else if c == IR_RECORD_PAIR {
                w_alloc_pair(b, rt, cg_literal_size(op.c, has_prop_set), cg_literal_size(op.a, has_prop_set), S0, S1, S2, if has_prop_set { 4 } else { 3 });
                cg_init_record(b, rt, op, S0, has_prop_set);
            } else {
                let fields = if op.a < 0 { -1-op.a } else { op.a };
                w_local_tee(b, T0); w_local_get(b, T0); w_i32_wrap_i64(b);
                w_i32_const(b, cg_literal_size(fields, has_prop_set)+8); w_i32_add(b); w_local_set(b, S0);
                if op.a >= 0 { cg_init_record(b, rt, op, S0, has_prop_set); }
            }
            w_local_get(b, S0); w_i64_extend_i32_u(b); w_i64_const(b, TAG_OBJ); w_i64_or(b);
        } else if c == IR_NEW_OBJ {
            if op.a == 0 {
                w_global_get(b, rt.g_obj_proto);
                if rt.fn_new_shaped >= 0 { w_i32_const(b, rt_shape_root(rt)); w_call(b, rt.fn_new_shaped); }
                else { w_call(b, rt.fn_new_obj); }
            }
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
            if op.c < 0 {
                w_i32_const(b, op.a); cg_argument_count(b, -1 - op.c); w_i32_add(b); w_call(b, rt.fn_new_arr);
            } else if op.b > 0 {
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
            if i < f.ops_len && ir.ops[f.ops_start + i].code == IR_POP {
                i += 1;
                w_local_set(b, T1); w_local_tee(b, T0); w_i32_wrap_i64(b); w_local_tee(b, S0);
                w_i32_load(b, 24); w_local_tee(b, S1);
                w_local_get(b, S0); w_i32_load(b, 28); w_i32_lt_u(b);
                w_if(b, WT_VOID);
                    w_local_get(b, S0); w_i32_load(b, 32);
                    w_local_get(b, S1); w_i32_const(b, 3); w_i32_shl(b); w_i32_add(b);
                    w_local_get(b, T1); w_i64_store(b, 0);
                    w_local_get(b, S0); w_local_get(b, S1); w_i32_const(b, 1); w_i32_add(b); w_i32_store(b, 24);
                w_else(b);
                    w_local_get(b, T0); w_local_get(b, T1); w_call(b, rt.fn_arr_push); w_drop(b);
                w_end(b);
            } else {
                w_local_set(b, T1); w_local_tee(b, T0); w_i32_wrap_i64(b); w_local_tee(b, S0);
                w_i32_load(b, 24); w_local_tee(b, S1);
                w_local_get(b, S0); w_i32_load(b, 28); w_i32_lt_u(b);
                w_if(b, WT_I64);
                    w_local_get(b, S0); w_i32_load(b, 32);
                    w_local_get(b, S1); w_i32_const(b, 3); w_i32_shl(b); w_i32_add(b);
                    w_local_get(b, T1); w_i64_store(b, 0);
                    w_local_get(b, S0); w_local_get(b, S1); w_i32_const(b, 1); w_i32_add(b); w_i32_store(b, 24);
                    w_local_get(b, T0);
                w_else(b);
                    w_local_get(b, T0); w_local_get(b, T1); w_call(b, rt.fn_arr_push);
                w_end(b);
            }
        } else if c == IR_ARR_HOLE {
            w_i64_const(b, JS_HOLE);
            w_call(b, rt.fn_arr_push);
        } else if c == IR_ARR_SPREAD {
            w_call(b, rt.fn_arr_spread);
        } else if c == IR_ARG_SPREAD {
            w_local_set(b, T0);
            w_global_get(b, rt.g_intrinsic_dirty);
            w_if(b, WT_I64); w_local_get(b, T0); cg_argument_list(b, wm, rt, m, f, op); w_call(b, rt.fn_arr_spread);
            w_else(b);
                w_local_get(b, T0); w_local_get(b, 2); w_i32_const(b, op.a * 8); w_i32_add(b); cg_argument_count(b, op.a); w_call(b, rt_arg_append(wm, rt));
            w_end(b);
        } else if (c == IR_PROP_GET && op.b < 0) || (c == IR_ELEM_GET && op.c < 0) {
            let length = c == IR_PROP_GET;
            let offsets = js_loc_base - 1 - (if length { op.b } else { op.c });
            if !length && i + 1 < f.ops_len && ir.ops[f.ops_start + i].code == IR_STR &&
               ir.ops[f.ops_start + i].a >= 0 && ir.ops[f.ops_start + i].a < PRIVATE_KEY &&
               (ir.ops[f.ops_start + i + 1].code == IR_SEQ || ir.ops[f.ops_start + i + 1].code == IR_SNE) &&
               model_atom_bytes(m, ir.ops[f.ops_start + i].a).len >= 1 &&
               model_atom_bytes(m, ir.ops[f.ops_start + i].a).len <= 16 {
                // Zero-allocation comparison of `split_offsets` segment directly against a 1..16B string literal.
                let lit_atom = ir.ops[f.ops_start + i].a;
                let lit = model_atom_bytes(m, lit_atom);
                let is_sne = ir.ops[f.ops_start + i + 1].code == IR_SNE;
                i += 2;
                w_local_set(b, T1);
                w_local_set(b, T0);
                w_local_get(b, offsets); w_i64_eqz(b);
                w_if(b, WT_I32);
                    w_local_get(b, T0); w_local_get(b, T1); w_call(b, rt.fn_prop_get);
                    w_push_static_str_atom(b, wm, rt, m, lit_atom); w_call(b, rt.fn_seq);
                w_else(b);
                    if op.a == 0 { w_i32_const(b, 0); }
                    else { cg_split_end(b, offsets, op.a - 1); w_i32_const(b, 1); w_i32_add(b); }
                    w_local_set(b, S0); // start
                    cg_split_end(b, offsets, op.a); w_local_get(b, S0); w_i32_sub(b);
                    w_i32_const(b, lit.len); w_i32_eq(b);
                    w_if(b, WT_I32);
                        w_local_get(b, T0); w_i32_wrap_i64(b); w_local_get(b, S0); w_i32_add(b); w_local_set(b, S1);
                        if lit.len <= 8 {
                            var w: u64 = 0;
                            for k in lit.len { w |= (lit[k] as u64) << ((8 * k) as u64); }
                            w_local_get(b, S1); w_i64_load(b, lit.len);
                            if lit.len < 8 { w_i64_const(b, (8 - lit.len) * 8); w_i64_shr_u(b); }
                            w_i64_const(b, w as! i64); w_i64_eq(b);
                        } else {
                            var w0: u64 = 0;
                            var w1: u64 = 0;
                            for k in 8 {
                                w0 |= (lit[k] as u64) << ((8 * k) as u64);
                                w1 |= (lit[lit.len - 8 + k] as u64) << ((8 * k) as u64);
                            }
                            w_local_get(b, S1); w_i64_load(b, 8); w_i64_const(b, w0 as! i64); w_i64_eq(b);
                            w_local_get(b, S1); w_i64_load(b, lit.len); w_i64_const(b, w1 as! i64); w_i64_eq(b);
                            w_i32_and(b);
                        }
                    w_else(b); w_i32_const(b, 0); w_end(b);
                w_end(b);
                if is_sne { w_i32_eqz(b); }
                if i < f.ops_len && ir.ops[f.ops_start + i].code == IR_NOT { w_i32_eqz(b); i += 1; }
                if i < f.ops_len && ir.ops[f.ops_start + i].code == IR_TO_BOOL {
                    i += 1;
                } else {
                    w_if(b, WT_I64); cg_primitive(b, rt, JS_TRUE); w_else(b); cg_primitive(b, rt, JS_FALSE); w_end(b);
                }
            } else if length && i + 1 < f.ops_len && ir.ops[f.ops_start + i].code == IR_NUM &&
                      (ir.ops[f.ops_start + i + 1].code == IR_SEQ || ir.ops[f.ops_start + i + 1].code == IR_SNE) &&
                      ir.ops[f.ops_start + i].num >= 0.0 && ir.ops[f.ops_start + i].num <= 65535.0 &&
                      (ir.ops[f.ops_start + i].num as! i64) == ir.ops[f.ops_start + i].num {
                // Direct i32 compare for `segments.length === K` / `!== K` (avoids f64 convert + ucomisd)!
                let k_val = ir.ops[f.ops_start + i].num as! i64;
                let is_sne = ir.ops[f.ops_start + i + 1].code == IR_SNE;
                i += 2;
                w_local_set(b, T0);
                w_local_get(b, offsets); w_i64_eqz(b);
                w_if(b, WT_I32);
                    w_local_get(b, T0); cg_key(b, wm, rt, m, f, op.a, js_loc_base);
                    w_call(b, rt.fn_prop_get);
                    w_f64_const(b, k_val); w_i64_reinterpret_f64(b);
                    w_call(b, rt.fn_seq);
                w_else(b);
                    w_local_get(b, offsets); w_i64_const(b, 48); w_i64_shr_u(b); w_i32_wrap_i64(b);
                    w_i32_const(b, k_val); w_i32_eq(b);
                w_end(b);
                if is_sne { w_i32_eqz(b); }
                if i < f.ops_len && ir.ops[f.ops_start + i].code == IR_NOT { w_i32_eqz(b); i += 1; }
                if i < f.ops_len && ir.ops[f.ops_start + i].code == IR_TO_BOOL {
                    i += 1;
                } else {
                    w_if(b, WT_I64); cg_primitive(b, rt, JS_TRUE); w_else(b); cg_primitive(b, rt, JS_FALSE); w_end(b);
                }
            } else {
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
            }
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
                w_i32_wrap_i64(b); w_local_tee(b, S0);
                w_i32_load(b, 4); w_local_tee(b, S1);
                w_i32_const(b, STR_FLAG_ASCII); w_i32_and(b);
                w_if(b, WT_I32);
                    w_local_get(b, S0); w_i32_load(b, 0);
                w_else(b);
                    w_local_get(b, S1); w_i32_const(b, STR_FLAG_UTF16_LEN); w_i32_and(b);
                    w_if(b, WT_I32);
                        w_local_get(b, S1); w_i32_const(b, 3); w_i32_shr_u(b);
                    w_else(b);
                        w_local_get(b, S0); w_i32_const(b, -1); w_call(b, rt.fn_utf16_at);
                    w_end(b);
                w_end(b);
                w_f64_convert_i32_u(b); w_i64_reinterpret_f64(b);
            } else if i + 2 < f.ops_len &&
                      ir.ops[f.ops_start + i].code == IR_NUM && ir.ops[f.ops_start + i].num == 1.0 &&
                      ir.ops[f.ops_start + i + 1].code == IR_GT &&
                      ir.ops[f.ops_start + i + 2].code == IR_TO_BOOL {
                // Fast inline `str.length > 1`: for any valid WTF-8 string, byte_len >= 4 => utf16_len >= 2, byte_len <= 1 => utf16_len <= 1!
                i += 3;
                w_local_set(b, T0);
                w_block(b, WT_I32);
                    w_has_tag_local(b, T0, TAG_STR);
                    w_if(b, WT_VOID);
                        w_local_get(b, T0); w_i32_wrap_i64(b); w_i32_load(b, 0); w_local_tee(b, S0);
                        w_i32_const(b, 4); w_i32_ge_u(b);
                        w_if(b, WT_VOID); w_i32_const(b, 1); w_br(b, 2); w_end(b);
                        w_local_get(b, S0); w_i32_const(b, 1); w_i32_le_u(b);
                        w_if(b, WT_VOID); w_i32_const(b, 0); w_br(b, 2); w_end(b);
                    w_else(b);
                        w_has_tag_local(b, T0, TAG_ARR);
                        w_if(b, WT_VOID);
                            w_local_get(b, T0); w_i32_wrap_i64(b); w_local_tee(b, S0);
                            w_i32_load(b, 0); w_i32_const(b, OK_ARR); w_i32_eq(b);
                            w_if(b, WT_VOID);
                                w_array_length(b, S0);
                                w_i32_const(b, 1); w_i32_gt_u(b); w_br(b, 3);
                            w_end(b);
                        w_end(b);
                    w_end(b);
                    w_local_get(b, T0); w_call(b, rt.fn_length_get);
                    w_f64_const(b, 1.0); w_i64_reinterpret_f64(b);
                    w_call(b, rt.fn_gt); cg_primitive(b, rt, JS_TRUE); w_i64_eq(b);
                w_end(b);
            } else {
                // Fast inline `TAG_ARR` and `TAG_STR` (ASCII or memoized UTF-16 length) length lookup!
                w_local_set(b, T0);
                w_block(b, WT_I64);
                    w_has_tag_local(b, T0, TAG_ARR);
                    w_if(b, WT_VOID);
                        w_local_get(b, T0); w_i32_wrap_i64(b); w_local_tee(b, S0);
                        w_i32_load(b, 0); w_i32_const(b, OK_ARR); w_i32_eq(b);
                        w_if(b, WT_VOID);
                            w_array_length(b, S0);
                            w_f64_convert_i32_u(b); w_i64_reinterpret_f64(b); w_br(b, 2);
                        w_end(b);
                    w_else(b);
                        w_has_tag_local(b, T0, TAG_STR);
                        w_if(b, WT_VOID);
                            w_local_get(b, T0); w_i32_wrap_i64(b); w_local_tee(b, S0);
                            w_i32_load(b, 4); w_local_tee(b, S1);
                            w_i32_const(b, STR_FLAG_ASCII); w_i32_and(b);
                            w_if(b, WT_VOID);
                                w_local_get(b, S0); w_i32_load(b, 0);
                                w_f64_convert_i32_u(b); w_i64_reinterpret_f64(b); w_br(b, 3);
                            w_end(b);
                            w_local_get(b, S1); w_i32_const(b, STR_FLAG_UTF16_LEN); w_i32_and(b);
                            w_if(b, WT_VOID);
                                w_local_get(b, S1); w_i32_const(b, 3); w_i32_shr_u(b);
                                w_f64_convert_i32_u(b); w_i64_reinterpret_f64(b); w_br(b, 3);
                            w_end(b);
                        w_end(b);
                    w_end(b);
                    w_local_get(b, T0); w_call(b, rt.fn_length_get);
                w_end(b);
            }
        } else if c == IR_PROP_GET && op.a >= PRIVATE_KEY {
            w_local_set(b, T0); cg_private_access(b, wm, rt, m, f, op.a, js_loc_base, T0, -1, S0, receivers, i - 1, receiver_base, replacement_end < 0 && append_end < 0);
        } else if c == IR_PROP_SET && op.a >= PRIVATE_KEY {
            w_local_set(b, T1); w_local_set(b, T0);
            cg_private_access(b, wm, rt, m, f, op.a, js_loc_base, T0, T1, S0, receivers, i - 1, receiver_base, false);
        } else if c == IR_PROP_GET && rt.fn_get_push >= 0 && op.a < PRIVATE_KEY && model_atom_bytes(m, op.a) == "push" {
            if op.b == 1 {
                w_local_set(b, T0);
                w_block(b, WT_I64); w_block(b, WT_VOID);
                    w_local_get(b, T0); w_i32_wrap_i64(b); w_i32_load(b, 0);
                    w_i32_const(b, OK_BATCH); w_i32_ne(b); w_br_if(b, 0);
                    w_global_get(b, rt.g_arr_proto); w_i32_load(b, 8); w_global_get(b, rt.g_push_offset); w_i32_add(b);
                    w_local_tee(b, S0); w_i32_load(b, PROP_FLAGS); w_i32_const(b, PDF_ACCESSOR | PDF_DELETED); w_i32_and(b); w_br_if(b, 0);
                    w_local_get(b, S0); w_i64_load(b, 8); w_br(b, 1);
                w_end(b);
                    w_local_get(b, T0); w_call(b, rt.fn_get_push);
                w_end(b);
            } else { w_call(b, rt.fn_get_push); }
        } else if c == IR_PROP_GET {
            let framed = field_frame >= 0;
            let text = rt.fn_text_slot >= 0 && op.a < ir.text_fields.len && ir.text_fields[op.a];
            if text { w_local_tee(b, T0); }
            let shaped = cg_record_access(b, rt, ir, op, T0, T1, S0, false);
            var cached = false;
            if op.a < PRIVATE_KEY && op.a != ATOM_LENGTH {
                let key = model_atom_bytes(m, op.a);
                cached = rt_cached_name(key);
            }
            var method = false;
            var use_ic = cached && rt.ic_base > 0 && rt.fn_ic_get >= 0 && !(rt.fn_byte_length_get >= 0 && model_atom_bytes(m, op.a) == "byteLength");
            if use_ic {
                // Skip OF_RECORD inline ICs on method-call lookups (`local.tee x; prop.get; local.get x`)
                // and global namespace reads (`global.get; prop.get`), which hit prototypes/namespaces.
                if i >= 2 && i < f.ops_len {
                    let prev_op = ir.ops[f.ops_start + i - 2];
                    let next_op = ir.ops[f.ops_start + i];
                    if prev_op.code == IR_LOCAL_TEE && next_op.code == IR_LOCAL_GET && prev_op.a == next_op.a { use_ic = false; method = cached && rt.fn_method_get >= 0; }
                }
                if i >= 2 && ir.ops[f.ops_start + i - 2].code == IR_GLOBAL_GET { use_ic = false; }
            }
            if use_ic {
                let ic = rt.ic_base + rt.ic_next * IC_ENTRY_SIZE;
                rt.ic_next += 1;
                w_local_set(b, T0);
                let always = !shaped && replacement_end < 0 && append_end < 0;
                w_block(b, WT_I64);
                    w_block(b, WT_VOID);
                        let ptr = w_receiver(b, rt, receivers, i - 1, receiver_base, T0, S0, always);
                        w_i64_load(b, 20);
                        w_i32_const(b, ic); w_i64_load(b, 0);
                        w_i64_const(b, OF_RECORD); w_i64_or(b);
                        w_i64_ne(b); w_br_if(b, 0);
                        w_local_get(b, ptr); w_i32_const(b, ic); w_i32_load(b, 8); w_i32_add(b);
                        w_i64_load(b, 0); w_br(b, 1);
                    w_end(b);
                    if field_frame >= 0 { cg_inlined_frame(b, wm, rt, m, ir, field_frame, S0); }
                    w_local_get(b, T0); cg_key(b, wm, rt, m, f, op.a, js_loc_base);
                    w_i32_const(b, ic); w_call(b, if text { rt.fn_text_raw } else { rt.fn_ic_get });
                    if field_frame >= 0 { w_trace_leave(b, rt); }
                w_end(b);
            } else if method && !is_gen && direct_call < 0 && !shaped && cg_direct_method(wm, rt, m, ir, f, i - 1, whole[..], try_catch_stack.len, direct_adapter) {
                direct_call = rt.method_calls[f.ops_start + i - 1] - f.ops_start;
                direct_cache = rt.ic_base + rt.ic_next * IC_ENTRY_SIZE;
                rt.ic_next += 2;
                w_drop(b); // the call gets the receiver from its local
            } else if method && !(rt.fn_byte_length_get >= 0 && model_atom_bytes(m, op.a) == "byteLength") {
                cg_key(b, wm, rt, m, f, op.a, js_loc_base);
                w_i32_const(b, rt.ic_base + rt.ic_next * IC_ENTRY_SIZE); w_call(b, rt.fn_method_get);
                rt.ic_next += 2;
            } else {
                if framed { cg_inlined_frame(b, wm, rt, m, ir, field_frame, S0); }
                cg_key(b, wm, rt, m, f, op.a, js_loc_base);
                if cached {
                    // Store only a slot number. Never retain a JS heap pointer.
                    let slot = (rt.data_end + 3) & (~3);
                    rt.data_end = slot + 4;
                    w_i32_const(b, slot);
                    if rt.fn_byte_length_get >= 0 && model_atom_bytes(m, op.a) == "byteLength" {
                        w_call(b, rt.fn_byte_length_get);
                    } else { w_call(b, rt.fn_cached_get); }
                } else { w_call(b, rt.fn_prop_get); }
                if framed { w_trace_leave(b, rt); }
            }
            if shaped { w_end(b); }
            if text {
                // A read of the length leaves the mark on.
                let peek = i < f.ops_len && ir.ops[f.ops_start + i].code == IR_PROP_GET && ir.ops[f.ops_start + i].a == ATOM_LENGTH;
                w_local_tee(b, T1); w_marked_text(b);
                w_if(b, WT_I64);
                    if peek { w_local_get(b, T1); w_i64_const(b, ~(STR_OWNED | STR_LENT)); w_i64_and(b); }
                    else {
                        w_local_get(b, T0); cg_key(b, wm, rt, m, f, op.a, js_loc_base); w_local_get(b, T1);
                        w_i32_const(b, if op.b == PROP_LENT { 1 } else { 0 }); w_call(b, rt.fn_text_read);
                    }
                w_else(b); w_local_get(b, T1); w_end(b);
            }
        } else if group < groups.len && i > groups[group].first && field_kind(m, op) >= 0 {
            // The receiver stays as the result, which nothing uses.
            w_local_set(b, field_base + waiting);
            waiting += 1;
            if i - 1 == groups[group].last {
                assert(waiting == groups[group].count);
                w_local_tee(b, T0);
                cg_fields(b, wm, rt, m, ir, f, groups[group], js_loc_base, T0, T2, field_base, S0, S1);
                waiting = 0; group += 1;
            }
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
            var cached = false;
            if rt.fn_set_cached >= 0 && rt.ic_base > 0 && op.a < PRIVATE_KEY && op.a != ATOM_LENGTH {
                let key = model_atom_bytes(m, op.a);
                cached = rt_cached_name(key) && key != "__proto__";
            }
            // An update such as `o.n += 1` has just read the field, so a store
            // into an existing one is worth the code. Entries that add a field
            // have a shape in the upper half of the second word.
            let update = cached && op.c <= 0 && field_update(ir, f, i - 1);
            if update {
                let ic = rt.ic_base + rt.ic_next * IC_ENTRY_SIZE;
                w_block(b, WT_I64);
                w_block(b, WT_VOID);
                    let ptr = w_receiver(b, rt, receivers, i - 1, receiver_base, T0, S0, false); w_i64_load(b, 20);
                    w_i32_const(b, ic); w_i64_load(b, 0); w_i64_const(b, OF_RECORD); w_i64_or(b); w_i64_ne(b); w_br_if(b, 0);
                    w_i32_const(b, ic); w_i32_load(b, 12); w_br_if(b, 0);
                    w_local_get(b, ptr); w_i32_const(b, ic); w_i32_load(b, 8); w_i32_add(b); w_local_get(b, T1); w_i64_store(b, 0);
                    w_local_get(b, T1); w_br(b, 1);
                w_end(b);
            }
            if field_frame >= 0 { cg_inlined_frame(b, wm, rt, m, ir, field_frame, S0); }
            w_local_get(b, T0);
            cg_key(b, wm, rt, m, f, op.a, js_loc_base);
            w_local_get(b, T1);
            if cached {
                w_i32_const(b, rt.ic_base + rt.ic_next * IC_ENTRY_SIZE + (if op.b != 0 { 1 } else { 0 }));
                rt.ic_next += 2;
                w_call(b, rt.fn_set_cached);
            } else {
                w_i32_const(b, op.b);
                w_call(b, rt.fn_prop_set);
            }
            if field_frame >= 0 { w_trace_leave(b, rt); }
            if update { w_end(b); }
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
            let reader = cg_index_reader(wm, rt);
            let names = enum_state_of(ir, f, i - 1, names_of[..]);
            if names >= 0 {
                w_local_set(b, T1); w_local_set(b, T0);
                w_block(b, WT_I64);
                w_block(b, WT_VOID); w_enum_read(b, js_loc_base + names, T0, T1, S0, S1, T2); w_br(b, 1); w_end(b);
                w_local_get(b, T0); w_local_get(b, T1);
            }
            if op.b == 1 {
                if counted != i - 1 { w_local_set(b, T1); }
                w_local_set(b, T0);
                w_block(b, WT_I64);
                    w_block(b, WT_VOID);
                        let view = if counted == i - 1 { item } else if loose.len > 0 { loose[i - 1] } else { -1 };
                        if view >= 0 {
                            w_has_tag_local(b, T0, TAG_ARR); w_i32_eqz(b);
                            w_if(b, WT_VOID);
                                w_block(b, WT_I64); w_block(b, WT_VOID);
                                if counted != i - 1 { w_loose_count(b, T1, COUNT, F0); }
                                cg_view_read(b, rt, items[view], COUNT, F0, S0, S1); w_end(b); w_br(b, 2); w_end(b);
                                w_br(b, 2);
                            w_end(b);
                        } else { w_has_tag_local(b, T0, TAG_ARR); w_i32_eqz(b); w_br_if(b, 0); }
                        if counted != i - 1 {
                            w_local_get(b, T1); w_f64_reinterpret_i64(b); w_local_tee(b, F0);
                            w_i32_trunc_sat_f64_u(b); w_local_tee(b, S1); w_f64_convert_i32_u(b);
                            w_local_get(b, F0); w_f64_ne(b); w_br_if(b, 0);
                        }
                        w_local_get(b, T0); w_i32_wrap_i64(b); w_local_tee(b, S0);
                        w_i32_load(b, 0); w_i32_const(b, OK_ARR); w_i32_ne(b); w_br_if(b, 0);
                        if counted == i - 1 {
                            w_local_get(b, COUNT); w_local_get(b, S0); w_i32_load(b, 24); w_i64_extend_i32_u(b); w_i64_ge_u(b); w_br_if(b, 0);
                            w_local_get(b, COUNT); w_i32_wrap_i64(b); w_local_set(b, S1);
                        } else { w_local_get(b, S1); w_local_get(b, S0); w_i32_load(b, 24); w_i32_ge_u(b); w_br_if(b, 0); }
                        w_local_get(b, S0); w_i32_load(b, 32);
                        w_local_get(b, S1); w_i32_const(b, 3); w_i32_shl(b); w_i32_add(b);
                        w_i64_load(b, 0); w_local_tee(b, T2);
                        w_i64_const(b, JS_HOLE); w_i64_eq(b); w_br_if(b, 0);
                        w_local_get(b, T2); w_br(b, 1);
                    w_end(b);
                    w_local_get(b, T0);
                    if counted == i - 1 { w_count_value(b, COUNT); } else { w_local_get(b, T1); }
                    w_call(b, reader);
                w_end(b);
            } else {
                w_call(b, reader);
            }
            if names >= 0 { w_end(b); }
        } else if c == IR_ELEM_SET {
            if op.c == 1 && stores.len > 0 && stores[i - 1] <= -2 {
                let view = -3 - stores[i - 1];
                w_local_set(b, T2); w_local_set(b, COUNT); w_local_set(b, T0);
                w_block(b, WT_I64);
                    w_block(b, WT_VOID);
                        w_has_tag_local(b, T0, TAG_ARR); w_i32_eqz(b);
                        if view >= 0 {
                            w_if(b, WT_VOID);
                                w_block(b, WT_I64); w_block(b, WT_VOID); cg_view_write(b, rt, items[view], COUNT, T2, ir.ops[f.ops_start + i - 2]); w_end(b); w_br(b, 2); w_end(b);
                                w_br(b, 2);
                            w_end(b);
                        } else { w_br_if(b, 0); }
                        w_local_get(b, T0); w_i32_wrap_i64(b); w_local_tee(b, S0); w_i32_load(b, 0); w_i32_const(b, OK_ARR); w_i32_ne(b); w_br_if(b, 0);
                        // Neither named properties nor any restriction or intrinsic mark.
                        w_local_get(b, S0); w_i32_load(b, 12); w_local_get(b, S0); w_i32_load(b, 20); w_i32_or(b); w_br_if(b, 0);
                        w_local_get(b, COUNT); w_local_get(b, S0); w_i32_load(b, 24); w_i64_extend_i32_u(b); w_i64_ge_u(b); w_br_if(b, 0);
                        w_local_get(b, S0); w_i32_load(b, 32); w_local_get(b, COUNT); w_i32_wrap_i64(b); w_i32_const(b, 3); w_i32_shl(b); w_i32_add(b);
                        w_local_tee(b, S0); w_i64_load(b, 0); w_i64_const(b, JS_HOLE); w_i64_eq(b); w_br_if(b, 0);
                        w_local_get(b, S0); w_local_get(b, T2); w_i64_store(b, 0);
                        w_local_get(b, T2); w_br(b, 1);
                    w_end(b);
                    w_local_get(b, T0); w_count_value(b, COUNT); w_local_get(b, T2); w_i32_const(b, op.b);
                    w_call(b, cg_index_writer(wm, rt));
                w_end(b);
            } else if op.c == 1 {
                w_local_set(b, T2); w_local_set(b, T1); w_local_set(b, T0);
                w_block(b, WT_I64);
                    w_block(b, WT_VOID);
                        if loose.len > 0 && loose[i - 1] >= 0 {
                            w_has_tag_local(b, T0, TAG_ARR); w_i32_eqz(b);
                            w_if(b, WT_VOID);
                                w_block(b, WT_I64); w_block(b, WT_VOID);
                                    w_loose_count(b, T1, COUNT, F0);
                                    cg_view_write(b, rt, items[loose[i - 1]], COUNT, T2, ir.ops[f.ops_start + i - 2]);
                                w_end(b); w_br(b, 2); w_end(b);
                                w_br(b, 2);
                            w_end(b);
                        }
                        w_dense_store(b, T0, T1, T2, S0, S1, F0);
                        w_local_get(b, T2); w_br(b, 1);
                    w_end(b);
                    w_local_get(b, T0); w_local_get(b, T1); w_local_get(b, T2); w_i32_const(b, op.b);
                    w_call(b, cg_index_writer(wm, rt));
                w_end(b);
            } else {
                w_i32_const(b, op.b);
                w_call(b, cg_index_writer(wm, rt));
            }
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
                    w_local_get(b, S2); w_i32_load(b, PROP_FLAGS); w_i32_const(b, PDF_CONFIG); w_i32_and(b); w_i32_eqz(b);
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
                w_local_get(b, S2);
                if op.a == 0 { w_i64_load(b, 8); cg_primitive(b, rt, JS_UNDEF); w_i64_ne(b); } else { w_i32_load(b, PROP_SETTER); }
                w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Duplicate private accessor"); w_end(b);
            }
            if op.b != 2 {
                w_local_get(b, S2); w_i32_load(b, PROP_FLAGS); w_i32_const(b, PDF_CONFIG); w_i32_and(b); w_i32_eqz(b);
                w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Cannot redefine accessor"); w_end(b);
                w_local_get(b, S2); w_i32_load(b, PROP_FLAGS); w_i32_const(b, PDF_ACCESSOR); w_i32_and(b); w_i32_eqz(b);
                w_if(b, WT_VOID);
                    w_local_get(b, S2); cg_primitive(b, rt, JS_UNDEF); w_i64_store(b, 8);
                    w_local_get(b, S2); w_i32_const(b, 0); w_i32_store(b, PROP_SETTER);
                w_end(b);
                w_local_get(b, S2); w_i32_const(b, if op.b == 1 { PDF_ACCESSOR | PDF_CONFIG } else { PDF_ACCESSOR | PDF_ENUM | PDF_CONFIG }); w_i32_store(b, PROP_FLAGS);
            }
            if op.a == 0 { w_local_get(b, S2); w_local_get(b, T2); w_i64_store(b, 8); }
            else { w_store_setter(b, S2, T2); }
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
            if is_gen || rt.g_enum_at < 0 { w_call(b, rt.fn_enum_next); }
            else {
                w_local_set(b, T0);
                w_block(b, WT_I64);
                    w_block(b, WT_VOID);
                        w_local_get(b, T0); w_i32_wrap_i64(b); w_local_tee(b, S0); w_i32_eqz(b); w_br_if(b, 0);
                        w_enum_step(b, rt, S0, S1); w_br(b, 1);
                    w_end(b);
                    w_local_get(b, T0); w_call(b, rt.fn_enum_next);
                w_end(b);
            }
        } else if c == IR_ITER_GUARD {
            w_call(b, rt.fn_iter_guard); w_i64_extend_i32_u(b);
            if op.b > 0 {
                // Cache only eligibility. The call still takes its environment
                // from the actual closure and records arguments on each entry.
                cg_fast_guard(b, rt, ir.ops[op.b].b, js_loc_base + op.a, S1, S2, true);
                w_local_set(b, callback_ok);
            }
        } else if c == IR_ITER_STEP {
            cg_iter_step(b, wm, rt, m, op, js_loc_base, S0, T0);
        } else if c == IR_GET_ITERATOR && op.a == 0 {
            w_call(b, rt.fn_get_iterator);
        } else if c == IR_GET_ITERATOR {
            w_local_tee(b, T0); w_i64_const(b, TAG_SYM | SYM_ASYNC_ITERATOR); w_call(b, rt.fn_prop_get); w_local_set(b, T1);
            w_has_method(b, wm, rt, m, T1);
            w_if(b, WT_I64);
                w_local_get(b, T1); w_local_get(b, T0); w_global_get(b, rt.g_arg_sp); w_i32_const(b, 0); cg_primitive(b, rt, JS_UNDEF);
                w_call(b, rt.fn_call); w_local_set(b, T0);
                w_is_objlike_local(b, T0); w_i32_eqz(b);
                w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Iterator must be an object"); w_end(b);
                w_local_get(b, T0);
            w_else(b);
                w_local_get(b, T0); w_call(b, rt.fn_get_iterator); w_local_set(b, T0);
                w_global_get(b, rt.g_async_from_sync_proto); w_call(b, rt.fn_new_obj);
                w_local_tee(b, T1); w_i32_wrap_i64(b); w_local_tee(b, S1); w_i32_const(b, OK_ASYNC_FROM_SYNC); w_i32_store(b, 0);
                w_local_get(b, S1); w_local_get(b, T0); w_i64_store(b, 32);
                w_local_get(b, S1); w_local_get(b, T0); w_push_static_str_atom(b, wm, rt, m, ATOM_NEXT); w_call(b, rt.fn_prop_get); w_i64_store(b, 40);
                w_local_get(b, T1);
            w_end(b);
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
            w_global_get(b, rt.g_obj_proto);
            if rt.fn_new_shaped >= 0 { w_i32_const(b, rt_shape_root(rt)); w_call(b, rt.fn_new_shaped); }
            else { w_call(b, rt.fn_new_obj); }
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
                    w_local_get(b, S0); w_i32_load(b, PROP_FLAGS); w_i32_const(b, PDF_CONFIG); w_i32_and(b); w_i32_eqz(b);
                w_else(b); w_i32_const(b, 0); w_end(b);
                w_i32_or(b);
                w_if(b, WT_VOID);
                    w_i32_const(b, 4); w_push_static_str(b, wm, rt, m, "Restricted global declaration"); w_call(b, rt.fn_throw_err);
                w_end(b);
            } else {
                if rt.g_intrinsic_dirty >= 0 {
                    w_global_get(b, rt.g_global_obj); w_push_static_str_atom(b, wm, rt, m, op.a); w_call(b, rt.fn_prop_find_own);
                    w_if(b, WT_VOID); w_i32_const(b, 1); w_global_set(b, rt.g_intrinsic_dirty); w_end(b);
                }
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
                    w_local_get(b, S1); w_i32_load(b, PROP_FLAGS); w_local_tee(b, S2); w_i32_const(b, PDF_CONFIG); w_i32_and(b); w_i32_eqz(b);
                    w_local_get(b, S2); w_i32_const(b, PDF_WRITABLE | PDF_ENUM | PDF_ACCESSOR); w_i32_and(b);
                    w_i32_const(b, PDF_WRITABLE | PDF_ENUM); w_i32_ne(b); w_i32_and(b);
                    w_if(b, WT_VOID); w_type_error(b, wm, rt, m, "Cannot declare global function"); w_end(b);
                }
                w_end(b);
            } else {
                w_local_get(b, S1); w_i32_eqz(b);
                if (op.b & 1) != 0 {
                    w_local_get(b, S1); w_if(b, WT_I32);
                        w_local_get(b, S1); w_i32_load(b, PROP_FLAGS); w_i32_const(b, PDF_CONFIG); w_i32_and(b);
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
            if c != IR_CLOSURE_ENV { w_i32_const(b, rt_closure_code(rt, op.a)); }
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
                        emit_new_closure(wm, rt, rt.fn_new_ordinary, LAZY_ORDINARY, 0);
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
            w_i32_const(b, rt_closure_code(rt, op.b));
            w_i32_const(b, ir.funcs[op.b].arity);
            w_i32_const(b, op.a);
            w_call(b, rt.fn_callback_call);
        } else if c == IR_LEAD {
            w_local_set(b, T0);
            w_has_tag_local(b, T0, TAG_STR); w_local_set(b, S0);
            w_local_get(b, T0); w_i64_const(b, JS_HOLE); w_local_get(b, S0); w_select(b);
            w_push_static_str(b, wm, rt, m, ""); w_local_get(b, T0); w_local_get(b, S0); w_select(b);
        } else if c == IR_METHOD_IS {
            if rt.ic_base <= 0 || rt.fn_method_get < 0 || rt.js_entries[op.b] <= 0 { w_drop(b); w_i32_const(b, 0); continue; }
            let ic = rt.ic_base + rt.ic_next * IC_ENTRY_SIZE;
            rt.ic_next += 2;
            w_local_set(b, T0);
            w_block(b, WT_I32);
                w_block(b, WT_VOID);
                    let ptr = w_receiver(b, rt, receivers, i - 1, receiver_base, T0, S0, true);
                    w_method_guard(b, rt, ptr, ic, S1);
                    if op.c > 0 { w_local_get(b, S1); w_i64_load(b, 8); w_local_set(b, js_loc_base + op.c - 1); }
                    w_i32_const(b, 1); w_br(b, 1);
                w_end(b);
                w_i32_const(b, 0); w_i32_const(b, ic); w_i32_load(b, METHOD_NEVER); w_br_if(b, 0); w_drop(b);
                w_local_get(b, T0); cg_key(b, wm, rt, m, f, op.a, js_loc_base); w_i32_const(b, ic);
                w_i64_const(b, (rt.js_table_slots[op.b] << 32) | (rt.js_entries[op.b] << 24)); w_call(b, method_is(wm, rt));
                if op.c > 0 { w_local_tee(b, js_loc_base + op.c - 1); }
                w_i64_eqz(b); w_i32_eqz(b);
            w_end(b);
        } else if c == IR_FRAME {
            if op.c != 0 { field_frame = if op.b != 0 { -1 } else { op.a }; continue; }
            if op.b != 0 { w_trace_leave(b, rt); continue; }
            cg_inlined_frame(b, wm, rt, m, ir, op.a, S0);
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
        } else if c == IR_CALL && i - 1 == direct_call {
            w_i32_const(b, direct_cache);
            if op.c == 1 && cg_tail_call(f, try_catch_stack.len) { w_return_call(b, direct_adapter); }
            else { w_call(b, direct_adapter); }
            direct_call = -1;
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
            // The adapter enters compiled code as a tail call too.
            let named = if c == IR_CALL { cg_named_adapter(wm, rt, m, f.ops_start + i - 1, op.a) } else { -1 };
            if c == IR_CALL && op.a < rt.call_adapters.len && rt.call_adapters[op.a] >= 0 && rt.entries {
                for j in op.a + 2 { w_local_set(b, T0 + op.a + 1 - j); }
                w_has_tag_local(b, T0, TAG_FN);
                w_if(b, WT_VOID);
                    w_local_get(b, T0); w_i32_wrap_i64(b); w_i32_load8_u(b, FN_ENTRY); w_i32_const(b, 1); w_i32_sub(b); w_i32_const(b, ENTRY_ARITIES); w_i32_lt_u(b);
                    w_if(b, WT_VOID);
                        for j in op.a + 2 { w_local_get(b, T0 + j); }
                        w_trace_leave(b, rt); w_return_call(b, if named >= 0 { named } else { rt.call_adapters[op.a] });
                    w_end(b);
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
            } else if op.b != 0 {
                w_drop(b); cg_forwarded(b, wm, rt, m, f, op.b, S0);
            } else {
                w_i32_wrap_i64(b); w_local_tee(b, S0); w_i32_load(b, 32);
                w_local_get(b, S0); w_i32_load(b, 24);
            }
            cg_primitive(b, rt, JS_UNDEF);
            w_return_call(b, rt_tail_call(wm, rt));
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
                let named = cg_named_adapter(wm, rt, m, f.ops_start + i - 1, argc);
                w_call(b, if named >= 0 { named } else { rt.call_adapters[argc] });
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
        } else if c == IR_CALL_SPREAD && op.b != 0 {
            w_drop(b); cg_forwarded(b, wm, rt, m, f, op.b, S0); cg_primitive(b, rt, JS_UNDEF); w_call(b, rt.fn_call);
        } else if c == IR_CALL_SPREAD {
            cg_primitive(b, rt, JS_UNDEF);
            w_call(b, rt.fn_call_spread);
        } else if c == IR_NEW && op.a < rt.new_adapters.len && rt.new_adapters[op.a] >= 0 {
            w_call(b, rt.new_adapters[op.a]);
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
            if op.b != 0 { cg_forwarded(b, wm, rt, m, f, op.b, S0); w_local_get(b, T0); w_call(b, rt.fn_new); }
            else { w_local_get(b, T1); w_local_get(b, T0); w_call(b, rt.fn_new_spread); }
        } else if c == IR_CLASS_INIT {
            w_call(b, rt.fn_class_init);
            if op.b != 0 {
                w_local_tee(b, T0); w_i32_wrap_i64(b); w_local_get(b, T0); w_i32_wrap_i64(b); w_i32_load(b, 20); w_i32_const(b, OF_PASS); w_i32_or(b); w_i32_store(b, 20);
                w_local_get(b, T0);
            }
        } else if c == IR_SUPER_CALL && op.a < rt.super_adapters.len && rt.super_adapters[op.a] >= 0 {
            w_call(b, rt.super_adapters[op.a]);
            cg_bind_super(b, wm, rt, m, f, js_loc_base, T0);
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
            if op.b != 0 { cg_forwarded(b, wm, rt, m, f, op.b, S0); w_local_get(b, T1); w_call(b, rt.fn_new); }
            else { w_local_get(b, T2); w_local_get(b, T1); w_call(b, rt.fn_new_spread); }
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
            ir_block_try.push(try_catch_stack.len); arms.push(false);
            w_block(b, WT_VOID);
        } else if c == IR_LOOP {
            ir_block_try.push(try_catch_stack.len); arms.push(false);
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
            for v in items { if v.from == i - 1 { cg_view_items(b, rt, v, js_loc_base + v.local, S0, S1); } }
            for v in views {
                if v.from != i - 1 { continue; }
                w_i64_const(b, 0); w_local_set(b, v.length);
                w_has_tag_local(b, js_loc_base + v.text, TAG_STR);
                w_if(b, WT_VOID);
                    w_local_get(b, js_loc_base + v.text); w_i32_wrap_i64(b); w_local_tee(b, S0);
                    w_i32_load(b, 4); w_i32_const(b, STR_FLAG_ASCII | STR_FLAG_UTF16_LEN); w_i32_and(b); w_i32_eqz(b);
                    // Measuring a text finds out about its characters.
                    w_if(b, WT_VOID); w_local_get(b, js_loc_base + v.text); w_call(b, rt.fn_length_get); w_drop(b); w_end(b);
                    w_local_get(b, S0); w_i32_load(b, 4); w_i32_const(b, STR_FLAG_ASCII); w_i32_and(b);
                    w_if(b, WT_VOID); w_local_get(b, S0); w_i32_load(b, 0); w_i64_extend_i32_u(b); w_local_set(b, v.length); w_end(b);
                w_end(b);
            }
            w_loop(b, WT_VOID);
            if op.b != 0 && (!is_gen || plan.points[i-1].depth == 0) {
                let start = b.len;
                if counts.len == 0 { w_gc_checkpoint(b, rt, floor, js_loc_base, f.local_count, if is_gen { GEN_FRAME } else { -1 }); }
                else { w_gc_checkpoint_slots(b, rt, floor, js_loc_base, kept.len, -1, kept[..]); }
                spills.push(WasmSpan { start: start, len: b.len-start });
            }
        } else if c == IR_IF {
            ir_block_try.push(try_catch_stack.len); arms.push(false);
            w_if(b, WT_VOID);
        } else if c == IR_IF_VAL {
            ir_block_try.push(try_catch_stack.len); arms.push(false);
            w_if(b, if op.a != 0 { WT_I32 } else { WT_I64 });
        } else if c == IR_IF_CLEAN {
            ir_block_try.push(try_catch_stack.len | (1 << 20)); arms.push(false);
            if op.b == 33 {
                // Pure primitive (non-objlike) guard inside an already-clean outer guard.
                w_is_objlike_local(b, js_loc_base + op.c); w_i32_eqz(b);
            } else if op.b >= 25 && op.b <= 29 {
                // Pure split-view bounds check `(offsets >> 48) > k`, independent of `g_intrinsic_dirty`
                // since `offsets` is only non-zero when computed cleanly on immutable `src`.
                let k_idx = op.b - 25;
                w_local_get(b, js_loc_base + op.c); w_i64_const(b, 48); w_i64_shr_u(b);
                w_i32_wrap_i64(b); w_i32_const(b, k_idx); w_i32_gt_u(b);
            } else if rt.g_intrinsic_dirty >= 0 {
                w_global_get(b, rt.g_intrinsic_dirty);
                if op.b == 1 {
                    w_local_get(b, js_loc_base + op.c); w_i64_const(b, 48); w_i64_shr_u(b); w_i32_wrap_i64(b);
                    w_i32_const(b, (TAG_STR >> 48) & 65535); w_i32_sub(b); w_i32_or(b);
                }
                w_i32_eqz(b);
                if op.b == 2 {
                    if rt.g_map_proto >= 0 {
                        w_has_tag_local(b, js_loc_base + op.c, TAG_OBJ);
                        w_if(b, WT_I32);
                            w_local_get(b, js_loc_base + op.c); w_i32_wrap_i64(b); w_local_tee(b, S0);
                            w_i32_load(b, 0); w_i32_const(b, OK_MAP); w_i32_eq(b);
                            w_local_get(b, S0); w_i32_load(b, 4); w_global_get(b, rt.g_map_proto); w_i32_eq(b); w_i32_and(b);
                            w_local_get(b, S0); w_i32_load(b, 12); w_i32_eqz(b); w_i32_and(b);
                        w_else(b); w_i32_const(b, 0); w_end(b);
                        w_i32_and(b);
                    } else {
                        w_drop(b); w_i32_const(b, 0);
                    }
                } else if op.b == 3 {
                    cg_is_dense_arr(b, rt, js_loc_base + op.c, S0);
                    w_i32_and(b);
                } else if op.b == 4 {
                    let g = ir.ho_guards[op.c];
                    if g.fresh_loc >= 0 {
                        w_local_get(b, js_loc_base + g.fresh_loc); w_i64_const(b, JS_TRUE); w_i64_eq(b); w_i32_and(b);
                    }
                    if g.arr_loc >= 0 { cg_is_dense_arr(b, rt, js_loc_base + g.arr_loc, S0); w_i32_and(b); }
                    if g.inner_loc >= 0 { cg_is_dense_arr(b, rt, js_loc_base + g.inner_loc, S0); w_i32_and(b); }
                    if g.lim_loc >= 0 {
                        w_is_num_local(b, js_loc_base + g.lim_loc);
                        w_if(b, WT_I32);
                            w_local_get(b, js_loc_base + g.lim_loc); w_f64_reinterpret_i64(b);
                            w_f64_const(b, 0.0); w_f64_ge(b);
                        w_else(b); w_i32_const(b, 0); w_end(b);
                        w_i32_and(b);
                    }
                } else if op.b == 30 {
                    let fl = ir.json_flats[op.c];
                    w_local_get(b, js_loc_base + fl.obj_loc); w_i64_const(b, JS_HOLE); w_i64_eq(b);
                    w_local_get(b, js_loc_base + fl.arr_ptr_loc); w_i64_const(b, 0); w_i64_ne(b);
                    w_i32_and(b); w_i32_and(b);
                } else if op.b == 31 {
                    if rt.fn_ascii >= 0 {
                        w_has_tag_local(b, js_loc_base + op.c, TAG_STR);
                        w_if(b, WT_I32);
                            w_local_get(b, js_loc_base + op.c); w_i32_wrap_i64(b); w_local_tee(b, S0);
                            w_i32_load(b, 4); w_i32_const(b, STR_FLAG_ASCII); w_i32_and(b);
                            w_if(b, WT_I32);
                                w_i32_const(b, 1);
                            w_else(b);
                                w_local_get(b, S0); w_call(b, rt.fn_ascii);
                            w_end(b);
                        w_else(b); w_i32_const(b, 0); w_end(b);
                        w_i32_and(b);
                    } else {
                        w_drop(b); w_i32_const(b, 0);
                    }
                } else if op.b == 34 {
                    // Clean intrinsics AND `local[op.c]` is a JS Number or Boolean (exact match for V_NUM_BOOL).
                    w_is_num_local(b, js_loc_base + op.c);
                    w_local_get(b, js_loc_base + op.c); w_i64_const(b, JS_FALSE); w_i64_xor(b);
                    w_i64_const(b, 1); w_i64_le_u(b); w_i32_or(b);
                    w_i32_and(b);
                } else if op.b == 35 {
                    // Clean intrinsics AND `local[op.c]` is a non-negative safe integer (`0 <= x < 2^51`, `trunc(x) == x`).
                    w_is_num_local(b, js_loc_base + op.c);
                    w_if(b, WT_I32);
                        w_local_get(b, js_loc_base + op.c); w_f64_reinterpret_i64(b); w_local_tee(b, F0);
                        w_f64_const(b, 0.0); w_f64_ge(b);
                        w_local_get(b, F0); w_f64_const(b, 2251799813685248.0); w_f64_lt(b); w_i32_and(b);
                        w_local_get(b, F0); w_f64_trunc(b); w_local_get(b, F0); w_f64_eq(b); w_i32_and(b);
                    w_else(b);
                        w_i32_const(b, 0);
                    w_end(b);
                    w_i32_and(b);
                } else if op.b >= 5 {
                    let k_idx = op.b - 5;
                    w_local_get(b, js_loc_base + op.c); w_i64_const(b, 48); w_i64_shr_u(b);
                    w_i32_wrap_i64(b); w_i32_const(b, k_idx); w_i32_gt_u(b); w_i32_and(b);
                }
            } else {
                w_i32_const(b, 0);
            }
            w_if(b, if op.a != 0 { WT_VOID } else { WT_I64 });
        } else if c == IR_INTRINSIC {
            if op.a == INTR_STR_CTOR && rt.g_intrinsic_dirty >= 0 {
                // Discarded `String(v)` (`IR_POP` or `IR_ELSE ... IR_END; IR_POP`): for any non-object
                // primitive (including Symbol/BigInt/number/string/bool/null/undef), `String(v)` is pure
                // and never throws under clean globals — skip heap string allocation completely!
                var q_pop = i;
                while q_pop < f.ops_len && ir.ops[f.ops_start + q_pop].code == IR_NOP { q_pop += 1; }
                var discard_kind: i64 = 0; // 1 = direct IR_POP, 2 = inside if.clean then followed by IR_POP
                if q_pop < f.ops_len && ir.ops[f.ops_start + q_pop].code == IR_POP {
                    discard_kind = 1;
                } else if q_pop < f.ops_len && ir.ops[f.ops_start + q_pop].code == IR_ELSE {
                    var nd: i64 = 0;
                    var ep = q_pop + 1;
                    while ep < f.ops_len {
                        let ec = ir.ops[f.ops_start + ep].code;
                        if ec == IR_BLOCK || ec == IR_LOOP || ec == IR_IF || ec == IR_IF_VAL || ec == IR_IF_CLEAN ||
                           ec == IR_JSON_TRY || ec == IR_SPLIT_INIT || ec == IR_SPLIT_KV_INIT || ec == IR_CONST_LIT || ec == IR_TRY_BEGIN { nd += 1; }
                        else if ec == IR_END || ec == IR_CONST_LIT_END || ec == IR_TRY_END {
                            if nd == 0 { break; }
                            nd -= 1;
                        }
                        ep += 1;
                    }
                    var ap = ep + 1;
                    while ap < f.ops_len && ir.ops[f.ops_start + ap].code == IR_NOP { ap += 1; }
                    if ap < f.ops_len && ir.ops[f.ops_start + ap].code == IR_POP { discard_kind = 2; }
                }
                if discard_kind != 0 {
                    w_local_set(b, T0);
                    w_global_get(b, rt.g_intrinsic_dirty); w_is_objlike_local(b, T0); w_i32_or(b);
                    if discard_kind == 1 {
                        w_if(b, WT_VOID);
                            w_local_get(b, T0);
                            cg_emit_intrinsic(b, wm, rt, m, op, T0, T1, T2, T3, S0, S1, S2, S3, F0);
                            w_drop(b);
                        w_end(b);
                        i = q_pop + 1;
                    } else {
                        w_if(b, WT_I64);
                            w_local_get(b, T0);
                            cg_emit_intrinsic(b, wm, rt, m, op, T0, T1, T2, T3, S0, S1, S2, S3, F0);
                        w_else(b);
                            cg_primitive(b, rt, JS_UNDEF);
                        w_end(b);
                    }
                    continue;
                }
            }
            if (op.a == INTR_NUM_IS_FINITE || op.a == INTR_NUM_IS_INT) &&
               ((i < f.ops_len && ir.ops[f.ops_start + i].code == IR_TO_BOOL) ||
                (i + 1 < f.ops_len && ir.ops[f.ops_start + i].code == IR_NOT && ir.ops[f.ops_start + i + 1].code == IR_TO_BOOL)) {
                // Direct i32 `Number.isFinite` / `Number.isInteger` (+ optional `!`) + `to_bool` (zero boxing!).
                let neg = ir.ops[f.ops_start + i].code == IR_NOT;
                i += if neg { 2 } else { 1 };
                if op.a == INTR_NUM_IS_FINITE {
                    w_i64_const(b, 9218868437227405312); w_i64_and(b);
                    w_i64_const(b, 9218868437227405312);
                    if neg { w_i64_eq(b); } else { w_i64_ne(b); }
                } else {
                    w_local_tee(b, T0);
                    w_i64_const(b, 9218868437227405312); w_i64_and(b);
                    w_i64_const(b, 9218868437227405312); w_i64_ne(b);
                    w_if(b, WT_I32);
                        w_local_get(b, T0); w_f64_reinterpret_i64(b); w_local_tee(b, F0);
                        w_f64_trunc(b); w_local_get(b, F0);
                        if neg { w_f64_ne(b); } else { w_f64_eq(b); }
                    w_else(b);
                        w_i32_const(b, if neg { 1 } else { 0 });
                    w_end(b);
                }
            } else if op.a == INTR_STR_ENDS_WITH_BYTE && rt.g_intrinsic_dirty >= 0 &&
               i < f.ops_len && ir.ops[f.ops_start + i].code == IR_TO_BOOL {
                // Direct i32 `str.endsWith(ascii_byte)` + `to_bool` (avoids JS_TRUE/JS_FALSE boxing)!
                i += 1;
                w_local_set(b, T0);
                w_global_get(b, rt.g_intrinsic_dirty); w_i32_eqz(b);
                w_has_tag_local(b, T0, TAG_STR); w_i32_and(b);
                w_if(b, WT_I32);
                    w_local_get(b, T0); w_i32_wrap_i64(b); w_local_tee(b, S0); w_i32_load(b, 0); w_local_tee(b, S1);
                    w_if(b, WT_I32);
                        w_local_get(b, S0); w_local_get(b, S1); w_i32_add(b); w_i32_load8_u(b, 7);
                        w_i32_const(b, op.b); w_i32_eq(b);
                    w_else(b);
                        w_i32_const(b, 0);
                    w_end(b);
                w_else(b);
                    w_local_get(b, T0);
                    cg_emit_intrinsic(b, wm, rt, m, op, T0, T1, T2, T3, S0, S1, S2, S3, F0);
                    w_call(b, rt.fn_to_bool);
                w_end(b);
            } else if op.a == INTR_STR_INDEX_OF_BYTE && rt.g_intrinsic_dirty >= 0 && i32_opt_count > 0 &&
                      i < f.ops_len && ir.ops[f.ops_start + i].code == IR_LOCAL_SET &&
                      ir.ops[f.ops_start + i].a < i32_loc_map.len && i32_loc_map[ir.ops[f.ops_start + i].a] >= 0 {
                // Direct i32 `str.indexOf(ascii_byte) -> i32_loc` (no f64 box/unbox + tail-free SWAR when ASCII)!
                let dst_i32 = i32_loc_map[ir.ops[f.ops_start + i].a];
                i += 1;
                w_local_set(b, T0);
                w_block(b, WT_I32);
                    w_block(b, WT_VOID);
                        w_global_get(b, rt.g_intrinsic_dirty); w_br_if(b, 0);
                        w_has_tag_local(b, T0, TAG_STR); w_i32_eqz(b); w_br_if(b, 0);
                        w_local_get(b, T0); w_i32_wrap_i64(b); w_local_tee(b, S0); w_i32_load(b, 0); w_local_set(b, S1);
                        w_i32_const(b, 0); w_local_set(b, S2);
                        let is_ascii_flag_ok = true;
                        let _ = is_ascii_flag_ok;
                        w_local_get(b, S0); w_i32_load(b, 4); w_i32_const(b, STR_FLAG_ASCII); w_i32_and(b);
                        w_if(b, WT_VOID);
                            // Known ASCII string: zero high-bit checks + tail-free 8-byte SWAR!
                            w_block(b, WT_VOID); w_loop(b, WT_VOID);
                                w_local_get(b, S2); w_i32_const(b, 8); w_i32_add(b); w_local_get(b, S1); w_i32_gt_u(b); w_br_if(b, 1);
                                w_local_get(b, S0); w_local_get(b, S2); w_i32_add(b); w_i64_load(b, 8); w_local_set(b, T1);
                                w_swar_eq(b, T1, op.b & 127, T3); w_local_tee(b, T1);
                                w_i64_const(b, 0); w_i64_ne(b);
                                w_if(b, WT_VOID);
                                    w_local_get(b, S2); w_local_get(b, T1); w_i64_ctz(b); w_i32_wrap_i64(b);
                                    w_i32_const(b, 3); w_i32_shr_u(b); w_i32_add(b); w_br(b, 5);
                                w_end(b);
                                w_local_get(b, S2); w_i32_const(b, 8); w_i32_add(b); w_local_set(b, S2); w_br(b, 0);
                            w_end(b); w_end(b);
                            w_local_get(b, S2); w_local_get(b, S1); w_i32_lt_u(b);
                            w_if(b, WT_VOID);
                                w_i32_const(b, 8); w_local_get(b, S1); w_local_get(b, S2); w_i32_sub(b); w_i32_sub(b);
                                w_i32_const(b, 3); w_i32_shl(b); w_i64_extend_i32_u(b); w_local_set(b, T2);
                                w_local_get(b, S0); w_local_get(b, S1); w_i32_add(b); w_i64_load(b, 0);
                                w_local_get(b, T2); w_i64_shr_u(b); w_local_set(b, T1);
                                w_swar_eq(b, T1, op.b & 127, T3);
                                w_i64_const(b, -1); w_local_get(b, T2); w_i64_shr_u(b); w_i64_and(b); w_local_tee(b, T1);
                                w_i64_const(b, 0); w_i64_ne(b);
                                w_if(b, WT_VOID);
                                    w_local_get(b, S2); w_local_get(b, T1); w_i64_ctz(b); w_i32_wrap_i64(b);
                                    w_i32_const(b, 3); w_i32_shr_u(b); w_i32_add(b); w_br(b, 4);
                                w_end(b);
                            w_end(b);
                            w_i32_const(b, -1); w_br(b, 2);
                        w_end(b);
                    w_end(b);
                    w_local_get(b, T0);
                    cg_emit_intrinsic(b, wm, rt, m, op, T0, T1, T2, T3, S0, S1, S2, S3, F0);
                    w_f64_reinterpret_i64(b); w_i32_trunc_sat_f64_s(b);
                w_end(b);
                w_local_set(b, dst_i32);
            } else if counted == i - 1 && op.a == INTR_STR_CHAR_CODE_AT {
                w_local_set(b, T0);
                w_block(b, WT_I64);
                    w_block(b, WT_VOID);
                        if viewed >= 0 {
                            w_local_get(b, COUNT); w_local_get(b, viewed); w_i64_ge_u(b); w_br_if(b, 0);
                            w_local_get(b, T0); w_i32_wrap_i64(b); w_local_set(b, S0);
                        } else {
                            w_has_tag_local(b, T0, TAG_STR); w_i32_eqz(b); w_br_if(b, 0);
                            w_local_get(b, T0); w_i32_wrap_i64(b); w_local_tee(b, S0);
                            w_i32_load(b, 4); w_i32_const(b, STR_FLAG_ASCII); w_i32_and(b); w_i32_eqz(b); w_br_if(b, 0);
                            w_local_get(b, COUNT); w_local_get(b, S0); w_i32_load(b, 0); w_i64_extend_i32_u(b); w_i64_ge_u(b); w_br_if(b, 0);
                        }
                        w_local_get(b, S0); w_local_get(b, COUNT); w_i32_wrap_i64(b); w_i32_add(b); w_i32_load8_u(b, 8);
                        w_f64_convert_i32_u(b); w_i64_reinterpret_f64(b); w_br(b, 1);
                    w_end(b);
                    w_local_get(b, T0); w_count_value(b, COUNT);
                    cg_emit_intrinsic(b, wm, rt, m, op, T0, T1, T2, T3, S0, S1, S2, S3, F0);
                w_end(b);
            } else {
                cg_emit_intrinsic(b, wm, rt, m, op, T0, T1, T2, T3, S0, S1, S2, S3, F0);
            }
        } else if c == IR_DENSE_LEN {
            w_local_get(b, js_loc_base + op.a); w_i32_wrap_i64(b); w_local_set(b, S2);
            // Logical array length is max(dense_len [+24], sparse_len [+36]).
            w_array_length(b, S2);
            if op.b > 0 {
                w_local_tee(b, S0);
                w_local_get(b, js_loc_base + op.b - 1); w_f64_reinterpret_i64(b);
                w_i32_trunc_sat_f64_u(b); w_local_tee(b, S1);
                w_local_get(b, S0); w_local_get(b, S1); w_i32_lt_u(b); w_select(b);
            }
            if i32_opt_count > 0 && i < f.ops_len && ir.ops[f.ops_start + i].code == IR_LOCAL_SET &&
               ir.ops[f.ops_start + i].a < i32_loc_map.len && i32_loc_map[ir.ops[f.ops_start + i].a] >= 0 {
                w_local_set(b, i32_loc_map[ir.ops[f.ops_start + i].a]);
                i += 1;
            } else {
                w_f64_convert_i32_u(b); w_i64_reinterpret_f64(b);
            }
        } else if c == IR_DENSE_STEP {
            w_local_get(b, js_loc_base + op.a); w_i32_wrap_i64(b); w_local_set(b, S0);
            if i32_opt_count > 0 && op.b < i32_loc_map.len && i32_loc_map[op.b] >= 0 {
                w_local_get(b, i32_loc_map[op.b]); w_local_set(b, S1);
            } else {
                w_local_get(b, js_loc_base + op.b); w_f64_reinterpret_i64(b); w_i32_trunc_sat_f64_u(b); w_local_set(b, S1);
            }
            w_block(b, WT_I32);
                w_local_get(b, S1); w_local_get(b, S0); w_i32_load(b, 24); w_i32_lt_u(b);
                w_if(b, WT_VOID);
                    w_local_get(b, S0); w_i32_load(b, 32);
                    w_local_get(b, S1); w_i32_const(b, 3); w_i32_shl(b); w_i32_add(b);
                    w_i64_load(b, 0); w_local_tee(b, T0);
                    w_i64_const(b, JS_HOLE); w_i64_ne(b);
                    w_if(b, WT_VOID);
                        w_local_get(b, T0); w_local_set(b, js_loc_base + op.c);
                        w_i32_const(b, 1); w_br(b, 2);
                    w_end(b);
                w_end(b);
                // Cold fallback: if array gained own props/accessors, changed prototype, or globals became dirty mid-loop,
                // consult full ECMAScript HasProperty (`fn_in`) + Get (`cg_index_reader`)!
                w_local_get(b, S0); w_i32_load(b, 12);
                if rt.g_arr_proto >= 0 {
                    w_local_get(b, S0); w_i32_load(b, 4); w_global_get(b, rt.g_arr_proto); w_i32_ne(b); w_i32_or(b);
                }
                if rt.g_intrinsic_dirty >= 0 { w_global_get(b, rt.g_intrinsic_dirty); w_i32_or(b); }
                w_if(b, WT_I32);
                    w_local_get(b, S1); w_f64_convert_i32_u(b); w_i64_reinterpret_f64(b); w_local_tee(b, T1);
                    w_local_get(b, js_loc_base + op.a);
                    w_call(b, rt.fn_in);
                    w_i64_const(b, JS_TRUE); w_i64_eq(b);
                    w_if(b, WT_I32);
                        w_local_get(b, js_loc_base + op.a);
                        w_local_get(b, T1);
                        w_call(b, cg_index_reader(wm, rt));
                        w_local_set(b, js_loc_base + op.c);
                        w_i32_const(b, 1);
                    w_else(b);
                        cg_primitive(b, rt, JS_UNDEF); w_local_set(b, js_loc_base + op.c);
                        w_i32_const(b, 0);
                    w_end(b);
                w_else(b);
                    cg_primitive(b, rt, JS_UNDEF); w_local_set(b, js_loc_base + op.c);
                    w_i32_const(b, 0);
                w_end(b);
            w_end(b);
        } else if c == IR_SPLIT_INIT {
            ir_block_try.push(try_catch_stack.len); arms.push(false);
            let sl = ir.split_loops[op.a];
            w_i32_const(b, 1); w_local_set(b, S3); // 1 = need slow path
            if rt.g_intrinsic_dirty >= 0 && rt.fn_ascii >= 0 && rt.null_proto_obj > 0 {
                w_block(b, WT_VOID);
                    w_global_get(b, rt.g_intrinsic_dirty); w_br_if(b, 0);
                    w_has_tag_local(b, js_loc_base + sl.str_loc, TAG_STR); w_i32_eqz(b); w_br_if(b, 0);
                    w_local_get(b, js_loc_base + sl.str_loc); w_i32_wrap_i64(b); w_local_tee(b, S0);
                    w_i32_load(b, 0); w_local_tee(b, S1); w_i32_const(b, 16777215); w_i32_ge_u(b); w_br_if(b, 0);
                    w_local_get(b, S0); w_call(b, rt.fn_ascii); w_i32_eqz(b); w_br_if(b, 0);
                    w_i32_const(b, 0); w_local_set(b, S2);
                    if sl.start_loc >= 0 {
                        if i32_opt_count > 0 && sl.start_loc < i32_loc_map.len && i32_loc_map[sl.start_loc] >= 0 {
                            w_local_get(b, i32_loc_map[sl.start_loc]); w_local_set(b, S2);
                        } else {
                            w_is_num_local(b, js_loc_base + sl.start_loc); w_i32_eqz(b); w_br_if(b, 0);
                            w_local_get(b, js_loc_base + sl.start_loc); w_f64_reinterpret_i64(b);
                            w_i32_trunc_sat_f64_s(b); w_local_set(b, S2);
                        }
                        w_local_get(b, S2); w_i32_const(b, 0); w_i32_lt_s(b);
                        w_if(b, WT_VOID);
                            w_local_get(b, S1); w_local_get(b, S2); w_i32_add(b); w_local_set(b, S2);
                            w_local_get(b, S2); w_i32_const(b, 0); w_i32_lt_s(b);
                            w_if(b, WT_VOID); w_i32_const(b, 0); w_local_set(b, S2); w_end(b);
                        w_end(b);
                        w_local_get(b, S2); w_local_get(b, S1); w_i32_gt_s(b);
                        w_if(b, WT_VOID); w_local_get(b, S1); w_local_set(b, S2); w_end(b);
                    }
                    w_i64_const(b, TAG_OBJ | rt.null_proto_obj); w_local_set(b, js_loc_base + sl.iter_loc);
                    cg_primitive(b, rt, JS_UNDEF); w_local_set(b, js_loc_base + sl.next_loc);
                    w_i64_const(b, (1 << 56) | (sl.sep << 48));
                    w_local_get(b, S1); w_i64_extend_i32_u(b); w_i64_const(b, 24); w_i64_shl(b); w_i64_or(b);
                    w_local_get(b, S2); w_i64_extend_i32_u(b); w_i64_or(b);
                    w_local_set(b, js_loc_base + sl.guard_loc);
                    w_i32_const(b, 0); w_local_set(b, S3);
                w_end(b);
            }
            w_local_get(b, S3); w_if(b, WT_VOID);
        } else if c == IR_JSON_TRY {
            ir_block_try.push(try_catch_stack.len); arms.push(false);
            cg_emit_json_try(b, wm, rt, m, ir, op, is_gen, js_loc_base, i32_opt_count, i32_loc_map[..], T0, T1, T2, S0, S1, S2, S3, S4, F0);
        } else if c == IR_CONST_LIT {
            ir_block_try.push(try_catch_stack.len); arms.push(false);
            if rt.g_intrinsic_dirty >= 0 && op.a < rt.const_lit_globals.len {
                let g = rt.const_lit_globals[op.a];
                w_global_get(b, rt.g_intrinsic_dirty); w_i32_eqz(b);
                w_global_get(b, g); w_i64_const(b, 0); w_i64_ne(b); w_i32_and(b);
                w_if(b, WT_I64);
                    w_global_get(b, g);
                w_else(b);
            } else {
                w_i32_const(b, 0); w_if(b, WT_I64); cg_primitive(b, rt, JS_UNDEF); w_else(b);
            }
        } else if c == IR_CONST_LIT_END {
            if ir_block_try.len > 0 { ir_block_try.pop(); arms.pop(); }
            if rt.g_intrinsic_dirty >= 0 && op.a < rt.const_lit_globals.len {
                let g = rt.const_lit_globals[op.a];
                w_local_tee(b, T0);
                w_global_get(b, rt.g_intrinsic_dirty); w_i32_eqz(b);
                w_if(b, WT_VOID);
                    w_local_get(b, T0); w_global_set(b, g);
                w_end(b);
            }
            w_end(b);
        } else if c == IR_SB_INIT {
            if op.b == 1 {
                // Length-only SB mode: store running UTF-16 code-unit count directly in js_loc_base + op.a!
                w_i64_const(b, 0); w_local_set(b, js_loc_base + op.a);
            } else if op.c != 0 && !is_gen && rt.gc_idx > 0 && rt.g_sb_busy >= 0 {
                // Zero-copy Direct-TLAB SB when `g_sb_busy == 0` and >= 512B remain in TLAB!
                w_global_get(b, rt.g_sb_busy); w_i32_eqz(b);
                w_global_get(b, rt.g_run_limit); w_global_get(b, rt.g_run_ptr); w_i32_sub(b);
                w_i32_const(b, GC_BIN_MAX); w_i32_ge_u(b); w_i32_and(b);
                w_if(b, WT_I32);
                    w_global_get(b, rt.g_run_ptr); w_i32_const(b, 8); w_i32_add(b); w_local_tee(b, S0);
                    w_i32_const(b, 0); w_i32_store(b, 0);
                    w_local_get(b, S0); w_i32_const(b, GC_BIN_MAX - 16); w_i32_store(b, 4);
                    w_local_get(b, S0);
                w_else(b);
                    w_call(b, rt.fn_sb_init);
                w_end(b);
                w_i64_extend_i32_u(b); w_local_set(b, js_loc_base + op.a);
            } else {
                w_call(b, rt.fn_sb_init); w_i64_extend_i32_u(b); w_local_set(b, js_loc_base + op.a);
            }
        } else if c == IR_SB_PUSH_STR {
            if op.c == 2 {
                // Length-only SB mode: fold consecutive `IR_SB_PUSH_STR(c==2)` into one constant i64 addition!
                var u16_sum = opt_utf16_len(model_atom_bytes(m, op.b));
                while i < f.ops_len {
                    let nop = ir.ops[f.ops_start + i];
                    if nop.code == IR_NOP { i += 1; continue; }
                    if nop.code == IR_SB_PUSH_STR && nop.a == op.a && nop.c == 2 {
                        u16_sum += opt_utf16_len(model_atom_bytes(m, nop.b));
                        i += 1; continue;
                    }
                    break;
                }
                if u16_sum > 0 {
                    w_local_get(b, js_loc_base + op.a); w_i64_const(b, JS_UNDEF); w_i64_lt_u(b);
                    w_if(b, WT_VOID);
                        w_local_get(b, js_loc_base + op.a); w_i64_const(b, u16_sum); w_i64_add(b);
                        w_local_set(b, js_loc_base + op.a);
                    w_end(b);
                }
                continue;
            }
            var batched = false;
            if op.c == 0 && !is_gen && i32_opt_count > 0 {
                // Batch consecutive `IR_SB_PUSH_STR(c=0)` & proven-`i32` `IR_SB_PUSH_VAL(1)` ops into ONE capacity check & ZERO inner `w_if`s!
                let sb_loc = op.a;
                var bkinds: i64[>..] = [];
                var ba: i64[>..] = []; // atom or i32_l
                var bb: i64[>..] = []; // k1
                var bc: i64[>..] = []; // mv
                var bd: i64[>..] = []; // k2
                var ulocs: i64[>..] = [];
                var total_max: i64 = 0;
                var scan = i - 1;
                while scan < f.ops_len && bkinds.len < 24 {
                    while scan < f.ops_len && ir.ops[f.ops_start + scan].code == IR_NOP { scan += 1; }
                    if scan >= f.ops_len { break; }
                    let sop = ir.ops[f.ops_start + scan];
                    if sop.code == IR_SB_PUSH_STR && sop.a == sb_loc && sop.c == 0 {
                        let sbytes = model_atom_bytes(m, sop.b);
                        if sbytes.len >= 3 && sbytes[0] == 0xED && (sbytes[1] & 0xF0) == 0xB0 { break; }
                        let slen = sbytes.len;
                        if total_max + slen > 480 { break; }
                        bkinds.push(0); ba.push(sop.b); bb.push(0); bc.push(0); bd.push(0);
                        total_max += slen;
                        scan += 1;
                    } else if sop.code == IR_LOCAL_GET && sop.a < i32_loc_map.len && i32_loc_map[sop.a] >= 0 && !i32_is_bit[sop.a] {
                        let i32_l = i32_loc_map[sop.a];
                        var q = scan + 1;
                        while q < f.ops_len && ir.ops[f.ops_start + q].code == IR_NOP { q += 1; }
                        if q < f.ops_len && ir.ops[f.ops_start + q].code == IR_SB_PUSH_VAL &&
                           ir.ops[f.ops_start + q].a == sb_loc && ir.ops[f.ops_start + q].b == 1 {
                            if total_max + 2 > 480 { break; }
                            var has_u = false;
                            for ul in ulocs { if ul == i32_l { has_u = true; break; } }
                            if !has_u {
                                if ulocs.len >= 2 { break; }
                                ulocs.push(i32_l);
                            }
                            bkinds.push(1); ba.push(i32_l); bb.push(0); bc.push(0); bd.push(0);
                            total_max += 2;
                            scan = q + 1;
                        } else if q + 4 < f.ops_len && ir.ops[f.ops_start + q].code == IR_NUM &&
                                  ir.ops[f.ops_start + q + 1].code == IR_ADD &&
                                  ir.ops[f.ops_start + q + 2].code == IR_NUM &&
                                  ir.ops[f.ops_start + q + 3].code == IR_MOD &&
                                  ir.ops[f.ops_start + q].num >= 0.0 && ir.ops[f.ops_start + q].num <= 1000.0 &&
                                  (ir.ops[f.ops_start + q].num as! i64) == ir.ops[f.ops_start + q].num &&
                                  ir.ops[f.ops_start + q + 2].num >= 2.0 && ir.ops[f.ops_start + q + 2].num <= 10.0 &&
                                  (ir.ops[f.ops_start + q + 2].num as! i64) == ir.ops[f.ops_start + q + 2].num {
                            let k1 = ir.ops[f.ops_start + q].num as! i64;
                            let mv = ir.ops[f.ops_start + q + 2].num as! i64;
                            var k2: i64 = 0;
                            var after = q + 4;
                            if after + 1 < f.ops_len && ir.ops[f.ops_start + after].code == IR_NUM &&
                               ir.ops[f.ops_start + after + 1].code == IR_ADD &&
                               ir.ops[f.ops_start + after].num >= 0.0 && ir.ops[f.ops_start + after].num <= 9.0 &&
                               (ir.ops[f.ops_start + after].num as! i64) == ir.ops[f.ops_start + after].num {
                                k2 = ir.ops[f.ops_start + after].num as! i64;
                                after += 2;
                            }
                            if (mv == 3 || (mv & (mv - 1)) == 0) && mv + k2 <= 10 &&
                               after < f.ops_len && ir.ops[f.ops_start + after].code == IR_SB_PUSH_VAL &&
                               ir.ops[f.ops_start + after].a == sb_loc && ir.ops[f.ops_start + after].b == 1 {
                                if total_max + 1 > 480 { break; }
                                var has_u = false;
                                for ul in ulocs { if ul == i32_l { has_u = true; break; } }
                                if !has_u {
                                    if ulocs.len >= 2 { break; }
                                    ulocs.push(i32_l);
                                }
                                bkinds.push(2); ba.push(i32_l); bb.push(k1); bc.push(mv); bd.push(k2);
                                total_max += 1;
                                scan = after + 1;
                            } else { break; }
                        } else { break; }
                    } else { break; }
                }
                if bkinds.len >= 2 && total_max > 0 {
                    // Single capacity check for the entire batch!
                    w_local_get(b, js_loc_base + sb_loc); w_i32_wrap_i64(b); w_local_tee(b, S0);
                    w_i32_load(b, 0); w_local_tee(b, S2);
                    w_i32_const(b, total_max); w_i32_add(b);
                    w_local_get(b, S0); w_i32_load(b, 4); w_i32_gt_u(b);
                    w_if(b, WT_VOID);
                        w_local_get(b, S0); w_i32_const(b, total_max); w_call(b, rt.fn_sb_grow);
                        w_local_tee(b, S0); w_i64_extend_i32_u(b); w_local_set(b, js_loc_base + sb_loc);
                    w_end(b);
                    if ulocs.len > 0 {
                        for ui in ulocs.len {
                            w_local_get(b, ulocs[ui]); w_i32_const(b, 100); w_i32_lt_u(b);
                            if ui > 0 { w_i32_and(b); }
                        }
                        w_if(b, WT_VOID);
                    }
                    // Straight-line zero-w_if fast path: S0 = sb, S2 = running len!
                    for bi in bkinds.len {
                        let kd = bkinds[bi];
                        if kd == 0 {
                            let bytes = model_atom_bytes(m, ba[bi]);
                            if bytes.len > 0 {
                                if bytes.len <= 128 {
                                    w_local_get(b, S0); w_local_get(b, S2); w_i32_add(b); w_local_set(b, S1);
                                    var off: i64 = 0;
                                    while off + 8 <= bytes.len {
                                        var w: i64 = 0;
                                        for k in 8 { w |= (bytes[off + k] as! i64) << (k * 8); }
                                        w_local_get(b, S1); w_i64_const(b, w); w_i64_store(b, 8 + off);
                                        off += 8;
                                    }
                                    while off + 4 <= bytes.len {
                                        var w: i64 = 0;
                                        for k in 4 { w |= (bytes[off + k] as! i64) << (k * 8); }
                                        w_local_get(b, S1); w_i32_const(b, w); w_i32_store(b, 8 + off);
                                        off += 4;
                                    }
                                    while off + 2 <= bytes.len {
                                        let w: i64 = bytes[off] | ((bytes[off + 1] as! i64) << 8);
                                        w_local_get(b, S1); w_i32_const(b, w); w_i32_store16(b, 8 + off);
                                        off += 2;
                                    }
                                    while off < bytes.len {
                                        w_local_get(b, S1); w_i32_const(b, bytes[off]); w_i32_store8(b, 8 + off);
                                        off += 1;
                                    }
                                } else {
                                    w_local_get(b, S0); w_local_get(b, S2); w_i32_add(b); w_i32_const(b, 8); w_i32_add(b);
                                    w_i32_const(b, rt_static_str_atom(wm, rt, m, ba[bi]) + 8);
                                    w_i32_const(b, bytes.len); w_memory_copy(b);
                                }
                                w_local_get(b, S2); w_i32_const(b, bytes.len); w_i32_add(b); w_local_set(b, S2);
                            }
                        } else if kd == 1 {
                            let ul = ba[bi];
                            // Branchless 0..99 decimal write directly into S0 + S2 + 8!
                            w_local_get(b, ul); w_i32_const(b, 205); w_i32_mul(b); w_i32_const(b, 11); w_i32_shr_u(b); w_local_set(b, S3);
                            w_local_get(b, S0); w_local_get(b, S2); w_i32_add(b);
                            w_local_get(b, S3); w_i32_const(b, 48); w_i32_add(b);
                            w_local_get(b, ul); w_local_get(b, S3); w_i32_const(b, 10); w_i32_mul(b); w_i32_sub(b);
                            w_i32_const(b, 48); w_i32_add(b); w_i32_const(b, 8); w_i32_shl(b); w_i32_or(b);
                            w_local_get(b, ul); w_i32_const(b, 48); w_i32_add(b);
                            w_local_get(b, S3); w_select(b); w_i32_store16(b, 8);
                            w_local_get(b, S2); w_i32_const(b, 2); w_i32_const(b, 1); w_local_get(b, S3); w_select(b);
                            w_i32_add(b); w_local_set(b, S2);
                        } else {
                            // Branchless single-digit `(ul + k1) % mv + k2` (`ul < 100, k1 >= 0 => 0 <= S1 < 1100`)!
                            let ul = ba[bi];
                            let k1 = bb[bi];
                            let mv = bc[bi];
                            let k2 = bd[bi];
                            w_local_get(b, ul);
                            if k1 != 0 { w_i32_const(b, k1); w_i32_add(b); }
                            w_local_set(b, S1);
                            w_local_get(b, S0); w_local_get(b, S2); w_i32_add(b);
                            w_local_get(b, S1);
                            if mv == 3 {
                                w_local_get(b, S1); w_i32_const(b, 10923); w_i32_mul(b);
                                w_i32_const(b, 15); w_i32_shr_u(b); w_i32_const(b, 3); w_i32_mul(b); w_i32_sub(b);
                            } else {
                                w_i32_const(b, mv - 1); w_i32_and(b);
                            }
                            w_i32_const(b, 48 + k2); w_i32_add(b); w_i32_store8(b, 8);
                            w_local_get(b, S2); w_i32_const(b, 1); w_i32_add(b); w_local_set(b, S2);
                        }
                    }
                    w_local_get(b, S0); w_local_get(b, S2); w_i32_store(b, 0);
                    if ulocs.len > 0 {
                        w_else(b);
                            // Compact rare fallback when an i32 local is >= 100 or < 0.
                            for bi in bkinds.len {
                                let kd = bkinds[bi];
                                if kd == 0 {
                                    let bytes = model_atom_bytes(m, ba[bi]);
                                    if bytes.len > 0 {
                                        w_local_get(b, js_loc_base + sb_loc); w_i32_wrap_i64(b);
                                        w_i32_const(b, rt_static_str_atom(wm, rt, m, ba[bi]) + 8);
                                        w_i32_const(b, bytes.len); w_call(b, rt.fn_sb_push_bytes);
                                        w_i64_extend_i32_u(b); w_local_set(b, js_loc_base + sb_loc);
                                    }
                                } else if kd == 1 {
                                    w_local_get(b, js_loc_base + sb_loc); w_i32_wrap_i64(b);
                                    w_local_get(b, ba[bi]); w_f64_convert_i32_s(b); w_i64_reinterpret_f64(b);
                                    w_i32_const(b, 1); w_call(b, rt.fn_sb_push_val);
                                    w_i64_extend_i32_u(b); w_local_set(b, js_loc_base + sb_loc);
                                } else {
                                    w_local_get(b, js_loc_base + sb_loc); w_i32_wrap_i64(b);
                                    w_local_get(b, ba[bi]);
                                    if bb[bi] != 0 { w_i32_const(b, bb[bi]); w_i32_add(b); }
                                    w_i32_const(b, bc[bi]); w_i32_rem_s(b);
                                    if bd[bi] != 0 { w_i32_const(b, bd[bi]); w_i32_add(b); }
                                    w_f64_convert_i32_s(b); w_i64_reinterpret_f64(b);
                                    w_i32_const(b, 1); w_call(b, rt.fn_sb_push_val);
                                    w_i64_extend_i32_u(b); w_local_set(b, js_loc_base + sb_loc);
                                }
                            }
                        w_end(b);
                    }
                    i = scan;
                    batched = true;
                }
            }
            if !batched {
            let bytes = model_atom_bytes(m, op.b);
            if bytes.len > 0 {
                if op.c != 0 {
                    w_local_get(b, js_loc_base + op.a); cg_primitive(b, rt, JS_UNDEF); w_i64_ne(b);
                    w_if(b, WT_VOID);
                }
                if bytes.len >= 3 && bytes[0] == 0xED && (bytes[1] & 0xF0) == 0xB0 {
                    // Leading low surrogate: route through fn_sb_push_bytes so WTF-8 surrogate pairs merge!
                    w_local_get(b, js_loc_base + op.a); w_i32_wrap_i64(b);
                    w_i32_const(b, rt_static_str_atom(wm, rt, m, op.b) + 8);
                    w_i32_const(b, bytes.len);
                    w_call(b, rt.fn_sb_push_bytes);
                    w_i64_extend_i32_u(b); w_local_set(b, js_loc_base + op.a);
                    if op.c != 0 { w_end(b); }
                    continue;
                }
                w_local_get(b, js_loc_base + op.a); w_i32_wrap_i64(b); w_local_tee(b, S0);
                w_i32_load(b, 0); w_local_tee(b, S1);
                w_i32_const(b, bytes.len); w_i32_add(b); w_local_tee(b, S2);
                w_local_get(b, S0); w_i32_load(b, 4); w_i32_gt_u(b);
                w_if(b, WT_VOID);
                    w_local_get(b, S0); w_i32_const(b, bytes.len); w_call(b, rt.fn_sb_grow);
                    w_local_tee(b, S0); w_i64_extend_i32_u(b); w_local_set(b, js_loc_base + op.a);
                w_end(b);
                if bytes.len <= 128 {
                    w_local_get(b, S0); w_local_get(b, S1); w_i32_add(b); w_local_set(b, S1);
                    var off: i64 = 0;
                    while off + 8 <= bytes.len {
                        var w: i64 = 0;
                        for k in 8 { w |= (bytes[off + k] as! i64) << (k * 8); }
                        w_local_get(b, S1); w_i64_const(b, w); w_i64_store(b, 8 + off);
                        off += 8;
                    }
                    while off + 4 <= bytes.len {
                        var w: i64 = 0;
                        for k in 4 { w |= (bytes[off + k] as! i64) << (k * 8); }
                        w_local_get(b, S1); w_i32_const(b, w); w_i32_store(b, 8 + off);
                        off += 4;
                    }
                    while off + 2 <= bytes.len {
                        let w: i64 = bytes[off] | ((bytes[off + 1] as! i64) << 8);
                        w_local_get(b, S1); w_i32_const(b, w); w_i32_store16(b, 8 + off);
                        off += 2;
                    }
                    while off < bytes.len {
                        w_local_get(b, S1); w_i32_const(b, bytes[off]); w_i32_store8(b, 8 + off);
                        off += 1;
                    }
                } else {
                    w_local_get(b, S0); w_local_get(b, S1); w_i32_add(b); w_i32_const(b, 8); w_i32_add(b);
                    w_i32_const(b, rt_static_str_atom(wm, rt, m, op.b) + 8);
                    w_i32_const(b, bytes.len); w_memory_copy(b);
                }
                w_local_get(b, S0); w_local_get(b, S2); w_i32_store(b, 0);
                if op.c != 0 { w_end(b); }
            }
            }
        } else if c == IR_SB_PUSH_VAL {
            cg_emit_sb_push_val(b, wm, rt, m, ir, op, js_loc_base, T0, T1, T2, S0, S1, S2, S3, S4, F0);
        } else if c == IR_SB_FINISH {
            if op.b == 1 {
                // Length-only SB mode: return boxed UTF-16 length (zero allocation!).
                w_local_get(b, js_loc_base + op.a); w_i32_wrap_i64(b);
                w_f64_convert_i32_u(b); w_i64_reinterpret_f64(b);
            } else if !is_gen && rt.gc_idx > 0 {
                w_local_get(b, js_loc_base + op.a); w_i32_wrap_i64(b); w_local_tee(b, S0);
                w_global_get(b, rt.g_run_ptr); w_i32_const(b, 8); w_i32_add(b); w_i32_eq(b);
                w_if(b, WT_I64);
                    w_local_get(b, S0); w_i32_load(b, 0); w_local_tee(b, S2); w_i32_eqz(b);
                    w_if(b, WT_I64);
                        if rt.g_run_dirty >= 0 { w_i32_const(b, 1); w_global_set(b, rt.g_run_dirty); }
                        w_push_static_str_atom(b, wm, rt, m, ATOM_EMPTY);
                    w_else(b);
                        w_global_get(b, rt.g_run_ptr); w_local_set(b, S1);
                        w_local_get(b, S2); w_i32_const(b, 23); w_i32_add(b); w_i32_const(b, -8); w_i32_and(b); w_local_set(b, S2);
                        w_local_get(b, S1); w_local_get(b, S2); w_i32_add(b); w_local_tee(b, S3); w_global_set(b, rt.g_run_ptr);
                        w_local_get(b, S3); w_i64_const(b, 0); w_i64_store(b, 8);
                        w_local_get(b, S1); w_local_get(b, S2); w_i64_extend_i32_u(b); w_i64_store(b, 0);
                        w_local_get(b, S0); w_i32_const(b, 0); w_i32_store(b, 4);
                        w_gc_idx_range(b, rt, S1, S2, S3, S4);
                        w_local_get(b, S0); w_i64_extend_i32_u(b); w_i64_const(b, TAG_STR); w_i64_or(b);
                    w_end(b);
                w_else(b);
                    w_local_get(b, S0); w_call(b, rt.fn_sb_finish);
                w_end(b);
            } else {
                w_local_get(b, js_loc_base + op.a); w_i32_wrap_i64(b);
                w_call(b, rt.fn_sb_finish);
            }
        } else if c == IR_SPLIT_KV_INIT {
            ir_block_try.push(try_catch_stack.len | (1 << 20)); arms.push(false);
            let kv = ir.split_kvs[op.a];
            w_i32_const(b, 1); w_local_set(b, S3); // 1 = need slow path
            if rt.g_intrinsic_dirty >= 0 && rt.fn_ascii >= 0 && rt.fn_decode_uri_range >= 0 {
                w_block(b, WT_VOID);
                    w_global_get(b, rt.g_intrinsic_dirty); w_br_if(b, 0);
                    w_has_tag_local(b, js_loc_base + kv.str_loc, TAG_STR); w_i32_eqz(b); w_br_if(b, 0);
                    w_local_get(b, js_loc_base + kv.str_loc); w_i32_wrap_i64(b); w_local_tee(b, S0);
                    w_i32_load(b, 0); w_local_tee(b, S1); w_i32_const(b, 16777215); w_i32_ge_u(b); w_br_if(b, 0);
                    w_local_get(b, S0); w_i32_load(b, 4); w_i32_const(b, STR_FLAG_ASCII); w_i32_and(b); w_i32_eqz(b);
                    w_if(b, WT_VOID);
                        w_local_get(b, S0); w_call(b, rt.fn_ascii); w_i32_eqz(b); w_br_if(b, 1);
                    w_end(b);
                    w_i32_const(b, 0); w_local_set(b, S2);
                    if kv.start_loc >= 0 {
                        if i32_opt_count > 0 && kv.start_loc < i32_loc_map.len && i32_loc_map[kv.start_loc] >= 0 {
                            w_local_get(b, i32_loc_map[kv.start_loc]); w_local_set(b, S2);
                        } else {
                            w_is_num_local(b, js_loc_base + kv.start_loc); w_i32_eqz(b); w_br_if(b, 0);
                            w_local_get(b, js_loc_base + kv.start_loc); w_f64_reinterpret_i64(b);
                            w_i32_trunc_sat_f64_s(b); w_local_set(b, S2);
                        }
                        w_local_get(b, S2); w_i32_const(b, 0); w_i32_lt_s(b);
                        w_if(b, WT_VOID);
                            w_local_get(b, S1); w_local_get(b, S2); w_i32_add(b); w_local_set(b, S2);
                            w_local_get(b, S2); w_i32_const(b, 0); w_i32_lt_s(b);
                            w_if(b, WT_VOID); w_i32_const(b, 0); w_local_set(b, S2); w_end(b);
                        w_end(b);
                        w_local_get(b, S2); w_local_get(b, S1); w_i32_gt_s(b);
                        w_if(b, WT_VOID); w_local_get(b, S1); w_local_set(b, S2); w_end(b);
                    }
                    w_local_get(b, S1); w_i64_extend_i32_u(b); w_i64_const(b, 24); w_i64_shl(b);
                    w_local_get(b, S2); w_i64_extend_i32_u(b); w_i64_or(b);
                    w_local_set(b, js_loc_base + kv.cur_loc);
                    w_i32_const(b, 0); w_local_set(b, S3);
                w_end(b);
            }
            w_local_get(b, S3); w_i32_eqz(b); w_if(b, WT_VOID);
        } else if c == IR_SPLIT_KV_STEP {
            cg_emit_split_kv_step(b, wm, rt, m, ir, op, js_loc_base, kv_view_idx, kv_view_base, T0, T1, T2, T3, S0, S1, S2, S3, S4, S5);
        } else if c == IR_ELSE {
            w_else(b);
            if ir_block_try.len > 0 && (ir_block_try[ir_block_try.len - 1] & (1 << 20)) != 0 { b.push(1); }
        } else if c == IR_END {
            if ir_block_try.len > 0 { ir_block_try.pop(); arms.pop(); }
            w_end(b);
        } else if c == IR_BR {
            if rt.g_catch_silent >= 0 && try_catch_stack.len > 0 && op.a < ir_block_try.len {
                let target_td = ir_block_try[ir_block_try.len - 1 - op.a] & ((1 << 20) - 1);
                if target_td < try_catch_stack.len {
                    w_local_get(b, try_silent_base + target_td); w_global_set(b, rt.g_catch_silent);
                }
            }
            w_br(b, cg_label_depth(arms[..], op.a));
        } else if c == IR_BR_IF {
            var restored = false;
            if rt.g_catch_silent >= 0 && try_catch_stack.len > 0 && op.a < ir_block_try.len {
                let target_td = ir_block_try[ir_block_try.len - 1 - op.a] & ((1 << 20) - 1);
                if target_td < try_catch_stack.len {
                    w_if(b, WT_VOID);
                        w_local_get(b, try_silent_base + target_td); w_global_set(b, rt.g_catch_silent);
                        w_br(b, cg_label_depth(arms[..], op.a) + 1);
                    w_end(b);
                    restored = true;
                }
            }
            if !restored { w_br_if(b, cg_label_depth(arms[..], op.a)); }
        } else if c == IR_TRY_BEGIN {
            let td = try_catch_stack.len;
            if op.c == 1 && rt.fn_json_parse_try >= 0 && rt.g_try_exn >= 0 {
                // Sentinel try (no try_table!): body contains only pure loads + IR_JSON_FLAT_PARSE (b=1).
                ir_block_try.push(td); arms.push(false);
                ir_block_try.push(td); arms.push(false);
                try_catch_stack.push(op.a | (if op.b != 0 { 1 << 30 } else { 0 }));
                w_block(b, WT_VOID);
                w_block(b, WT_VOID);
            } else {
                let sp_loc = try_sp_base + td;
                ir_block_try.push(td); arms.push(false);
                ir_block_try.push(td); arms.push(false);
                ir_block_try.push(td); arms.push(false);
                try_catch_stack.push(op.a);
                w_global_get(b, rt.g_arg_sp);
                w_local_set(b, sp_loc);
                if rt.g_catch_silent >= 0 {
                    w_global_get(b, rt.g_catch_silent); w_local_set(b, try_silent_base + td);
                    if op.b != 0 && rt.g_intrinsic_dirty >= 0 {
                        w_global_get(b, rt.g_intrinsic_dirty); w_i32_eqz(b); w_global_set(b, rt.g_catch_silent);
                    } else {
                        w_i32_const(b, 0); w_global_set(b, rt.g_catch_silent);
                    }
                }
                w_block(b, WT_VOID);
                w_block(b, WT_I64);
                w_try_table_catch(b, WT_VOID, rt.tag_js_exn, 0);
            }
        } else if c == IR_TRY_CATCH {
            let raw_cl = try_catch_stack[try_catch_stack.len - 1];
            let catch_local = raw_cl & ((1 << 30) - 1);
            try_catch_stack.pop();
            let td = try_catch_stack.len;
            if op.b == 1 && rt.fn_json_parse_try >= 0 && rt.g_try_exn >= 0 {
                if ir_block_try.len >= 1 { ir_block_try.pop(); arms.pop(); }
                w_br(b, 1); // skip catch -> jump to end of outer block
                w_end(b);   // end catch block (entered via br_if 1 from IR_JSON_FLAT_PARSE on throw)
                w_global_get(b, rt.g_try_exn);
                w_local_set(b, js_loc_base + catch_local);
                cg_primitive(b, rt, JS_UNDEF); w_global_set(b, rt.g_try_exn);
            } else {
                let sp_loc = try_sp_base + td;
                if ir_block_try.len >= 2 { ir_block_try.pop(); arms.pop(); ir_block_try.pop(); arms.pop(); }
                w_end(b); // end try_table
                if rt.g_catch_silent >= 0 {
                    w_local_get(b, try_silent_base + td); w_global_set(b, rt.g_catch_silent);
                }
                w_br(b, 1); // skip catch -> jump to end of outer block
                w_end(b); // end catch block (caught JSVal is on stack)
                w_local_set(b, js_loc_base + catch_local);
                w_local_get(b, sp_loc);
                w_global_set(b, rt.g_arg_sp);
                if has_frames { w_local_get(b, frame_mark); w_global_set(b, rt.g_trace_depth); }
                if rt.g_run_dirty >= 0 {
                    w_i32_const(b, 1); w_global_set(b, rt.g_run_dirty);
                }
                if rt.g_catch_silent >= 0 {
                    w_local_get(b, try_silent_base + td); w_global_set(b, rt.g_catch_silent);
                }
                // IteratorClose can expose the iterator to a return getter.
                // Publish before the lookup, keeping its current index.
                if op.c > 0 { w_local_get(b, js_loc_base + op.c-1); w_call(b, rt.fn_batch_publish); }
            }
        } else if c == IR_TRY_END {
            if ir_block_try.len > 0 { ir_block_try.pop(); arms.pop(); }
            w_end(b); // end outer block
        } else if c == IR_THROW {
            w_throw(b, rt.tag_js_exn);
        } else if c == IR_THROW_ERR {
            w_i32_const(b, op.b);
            w_push_static_str_atom(b, wm, rt, m, op.a);
            w_call(b, rt.fn_throw_err);
        } else if c == IR_TMP_MARK {
            if rt.g_tmp_ptr >= 0 {
                w_global_get(b, rt.g_tmp_ptr); w_i64_extend_i32_u(b); w_local_set(b, js_loc_base + op.a);
            }
        } else if c == IR_TMP_REWIND {
            if rt.g_tmp_ptr >= 0 {
                w_local_get(b, js_loc_base + op.a); w_i32_wrap_i64(b); w_global_set(b, rt.g_tmp_ptr);
                if rt.g_utf16_string >= 0 { w_i32_const(b, 0); w_global_set(b, rt.g_utf16_string); }
                w_i32_const(b, 0); w_global_set(b, rt.g_rx_text);
            }
        } else if c == IR_SMAP_INIT {
            let base = js_loc_base + op.a;
            for sk in 4 {
                w_i64_const(b, JS_HOLE); w_local_set(b, base + sk);
                cg_primitive(b, rt, JS_UNDEF); w_local_set(b, base + 4 + sk);
            }
            cg_primitive(b, rt, JS_UNDEF); w_local_set(b, base + 8);
        } else if c == IR_SMAP_GET {
            let base = js_loc_base + op.a;
            w_local_set(b, T1);
            w_block(b, WT_VOID);
                // Fast branchless 4-way exact-key probe (-0.0 is never stored in k0..k3, so it safely misses to slow path!).
                w_local_get(b, base + 0); w_local_get(b, T1); w_i64_eq(b); w_local_set(b, S0);
                w_local_get(b, base + 4); cg_primitive(b, rt, JS_UNDEF); w_local_get(b, S0); w_select(b); w_local_set(b, T0);
                for k in 3 {
                    let sk = k + 1;
                    w_local_get(b, base + sk); w_local_get(b, T1); w_i64_eq(b); w_local_tee(b, S1);
                    w_local_get(b, S0); w_i32_or(b); w_local_set(b, S0);
                    w_local_get(b, base + 4 + sk); w_local_get(b, T0); w_local_get(b, S1); w_select(b); w_local_set(b, T0);
                }
                w_local_get(b, S0); w_br_if(b, 0);
                // Slow path: canonicalize -0.0 -> +0.0, check real Map overflow, or string/bigint equality.
                w_local_get(b, T1); w_i64_const(b, -9223372036854775808); w_i64_eq(b);
                w_if(b, WT_VOID);
                    w_i64_const(b, 0); w_local_set(b, T1);
                    for sk in 4 {
                        w_local_get(b, base + sk); w_i64_eqz(b);
                        w_if(b, WT_VOID); w_local_get(b, base + 4 + sk); w_local_set(b, T0); w_br(b, 2); w_end(b);
                    }
                w_end(b);
                w_local_get(b, base + 8); cg_primitive(b, rt, JS_UNDEF); w_i64_ne(b);
                w_if(b, WT_VOID);
                    w_local_get(b, base + 8); w_local_set(b, T0);
                    cg_builtin_fallback(b, rt, BI_MAP_GET, T0, T1, -1, 1, S0, T3); w_local_set(b, T0);
                    w_br(b, 1);
                w_end(b);
                for sk in 4 {
                    w_local_get(b, base + sk); w_local_tee(b, T2);
                    w_i64_const(b, JS_HOLE); w_i64_eq(b); w_br_if(b, 0);
                    w_has_tag_local(b, T1, TAG_STR); w_has_tag_local(b, T2, TAG_STR); w_i32_and(b);
                    w_if(b, WT_VOID);
                        w_local_get(b, T2); w_i32_wrap_i64(b); w_local_get(b, T1); w_i32_wrap_i64(b);
                        w_call(b, rt.fn_str_eq);
                        w_if(b, WT_VOID); w_local_get(b, base + 4 + sk); w_local_set(b, T0); w_br(b, 2); w_end(b);
                    w_else(b);
                        if rt.fn_seq >= 0 {
                            w_has_tag_local(b, T1, TAG_BIG); w_has_tag_local(b, T2, TAG_BIG); w_i32_and(b);
                            w_if(b, WT_VOID);
                                w_local_get(b, T2); w_local_get(b, T1); w_call(b, rt.fn_seq);
                                w_if(b, WT_VOID); w_local_get(b, base + 4 + sk); w_local_set(b, T0); w_br(b, 3); w_end(b);
                            w_end(b);
                        }
                    w_end(b);
                }
            w_end(b);
            w_local_get(b, T0);
        } else if c == IR_SMAP_SET {
            let base = js_loc_base + op.a;
            w_local_set(b, T2);
            w_local_set(b, T1);
            w_block(b, WT_VOID);
                // Fast branchless 4-way exact-key update (-0.0 is never stored in k0..k3!).
                w_local_get(b, base + 0); w_local_get(b, T1); w_i64_eq(b); w_local_set(b, S0);
                w_local_get(b, T2); w_local_get(b, base + 4); w_local_get(b, S0); w_select(b); w_local_set(b, base + 4);
                for k in 3 {
                    let sk = k + 1;
                    w_local_get(b, base + sk); w_local_get(b, T1); w_i64_eq(b); w_local_tee(b, S1);
                    w_local_get(b, S0); w_i32_or(b); w_local_set(b, S0);
                    w_local_get(b, T2); w_local_get(b, base + 4 + sk); w_local_get(b, S1); w_select(b); w_local_set(b, base + 4 + sk);
                }
                w_local_get(b, S0); w_br_if(b, 0);
                w_local_get(b, T1); w_i64_const(b, -9223372036854775808); w_i64_eq(b);
                w_if(b, WT_VOID);
                    w_i64_const(b, 0); w_local_set(b, T1);
                    for sk in 4 {
                        w_local_get(b, base + sk); w_i64_eqz(b);
                        w_if(b, WT_VOID); w_local_get(b, T2); w_local_set(b, base + 4 + sk); w_br(b, 2); w_end(b);
                    }
                w_end(b);
                w_local_get(b, base + 8); cg_primitive(b, rt, JS_UNDEF); w_i64_ne(b);
                w_if(b, WT_VOID);
                    w_local_get(b, base + 8); w_local_set(b, T0);
                    cg_builtin_fallback(b, rt, BI_MAP_SET, T0, T1, T2, 2, S0, T3); w_drop(b);
                    w_br(b, 1);
                w_end(b);
                for sk in 4 {
                    w_local_get(b, base + sk); w_local_tee(b, T0);
                    w_i64_const(b, JS_HOLE); w_i64_eq(b);
                    w_if(b, WT_VOID);
                        w_local_get(b, T1); w_local_set(b, base + sk);
                        w_local_get(b, T2); w_local_set(b, base + 4 + sk);
                        w_br(b, 1);
                    w_end(b);
                    w_has_tag_local(b, T1, TAG_STR); w_has_tag_local(b, T0, TAG_STR); w_i32_and(b);
                    w_if(b, WT_VOID);
                        w_local_get(b, T0); w_i32_wrap_i64(b); w_local_get(b, T1); w_i32_wrap_i64(b);
                        w_call(b, rt.fn_str_eq);
                        w_if(b, WT_VOID); w_local_get(b, T2); w_local_set(b, base + 4 + sk); w_br(b, 2); w_end(b);
                    w_else(b);
                        if rt.fn_seq >= 0 {
                            w_has_tag_local(b, T1, TAG_BIG); w_has_tag_local(b, T0, TAG_BIG); w_i32_and(b);
                            w_if(b, WT_VOID);
                                w_local_get(b, T0); w_local_get(b, T1); w_call(b, rt.fn_seq);
                                w_if(b, WT_VOID); w_local_get(b, T2); w_local_set(b, base + 4 + sk); w_br(b, 3); w_end(b);
                            w_end(b);
                        }
                    w_end(b);
                }
                // Overflow (>4 distinct keys): spill T1/T2 to GC-rooted arg_stack, materialize OK_MAP, migrate & clear inline slots!
                w_arg_window(b, rt, 2); w_local_set(b, S1);
                w_local_get(b, S1); w_local_get(b, T1); w_i64_store(b, 0);
                w_local_get(b, S1); w_local_get(b, T2); w_i64_store(b, 8);
                w_local_get(b, S1); w_i32_const(b, 16); w_i32_add(b); w_global_set(b, rt.g_arg_sp);
                w_global_get(b, rt.g_map_proto); w_call(b, rt.fn_new_obj); w_local_tee(b, base + 8);
                w_i32_wrap_i64(b); w_local_set(b, S0);
                w_local_get(b, S0); w_i32_const(b, OK_MAP); w_i32_store(b, 0);
                w_local_get(b, S0); w_i32_const(b, 8); w_i32_store(b, 28);
                w_local_get(b, S0); w_i32_const(b, 8 * 24); w_call(b, rt.fn_alloc); w_i32_store(b, 32);
                for sk in 4 {
                    cg_builtin_fallback(b, rt, BI_MAP_SET, base + 8, base + sk, base + 4 + sk, 2, S0, T3); w_drop(b);
                    w_i64_const(b, JS_HOLE); w_local_set(b, base + sk);
                    cg_primitive(b, rt, JS_UNDEF); w_local_set(b, base + 4 + sk);
                }
                w_local_get(b, S1); w_i64_load(b, 0); w_local_set(b, T1);
                w_local_get(b, S1); w_i64_load(b, 8); w_local_set(b, T2);
                w_local_get(b, S1); w_global_set(b, rt.g_arg_sp);
                cg_builtin_fallback(b, rt, BI_MAP_SET, base + 8, T1, T2, 2, S0, T3); w_drop(b);
            w_end(b);
            cg_primitive(b, rt, JS_UNDEF);
        } else if c == IR_JSON_FLAT_PARSE {
            let silent_bit = if try_catch_stack.len > 0 && (try_catch_stack[try_catch_stack.len - 1] & (1 << 30)) != 0 { 1 } else { 0 };
            cg_emit_json_flat_parse(b, wm, rt, m, ir, op, js_loc_base, silent_bit, T0, T1, T2, T3, S0, S1, S2, S3, S4, S5, F0);
        } else if c == IR_JSON_FLAT_GET {
            w_local_get(b, js_loc_base + op.a); w_i64_const(b, JS_HOLE); w_i64_eq(b);
            w_if(b, WT_I64);
                w_local_get(b, js_loc_base + op.b);
            w_else(b);
                w_local_get(b, js_loc_base + op.a);
                w_push_static_str_atom(b, wm, rt, m, op.c);
                w_call(b, rt.fn_prop_get);
            w_end(b);
        } else if c == IR_JSON_FLAT_BOOL {
            w_local_get(b, js_loc_base + op.a); w_i64_const(b, JS_HOLE); w_i64_eq(b);
            w_if(b, WT_I32);
                w_i32_const(b, if op.b != 0 { 0 } else { 1 });
            w_else(b);
                w_local_get(b, js_loc_base + op.a);
                w_call(b, rt.fn_to_bool);
                if op.b != 0 { w_i32_eqz(b); }
            w_end(b);
        } else if c == IR_JSON_FLAT_MAT {
            let fl = ir.json_flats[op.a];
            let obj_w = js_loc_base + fl.obj_loc;
            let save_w = js_loc_base + fl.val_base + fl.count;
            w_local_get(b, obj_w); w_i64_const(b, JS_HOLE); w_i64_eq(b);
            w_if(b, WT_VOID);
                w_local_get(b, save_w);
                cg_emit_intrinsic(b, wm, rt, m, IrOp { code: IR_INTRINSIC, a: INTR_JSON_PARSE, b: fl.use_tmp }, T0, T1, T2, T3, S0, S1, S2, S3, F0);
                w_local_set(b, obj_w);
            w_end(b);
        } else if c == IR_JSON_FLAT_ARR_LEN {
            w_local_get(b, js_loc_base + op.a); w_i32_wrap_i64(b); w_i32_load(b, 0);
            if i32_opt_count > 0 && i < f.ops_len && ir.ops[f.ops_start + i].code == IR_LOCAL_SET &&
               ir.ops[f.ops_start + i].a < i32_loc_map.len && i32_loc_map[ir.ops[f.ops_start + i].a] >= 0 {
                w_local_set(b, i32_loc_map[ir.ops[f.ops_start + i].a]);
                i += 1;
            } else {
                w_f64_convert_i32_u(b); w_i64_reinterpret_f64(b);
            }
        } else if c == IR_JSON_FLAT_ARR_GET {
            let fidx = op.c >> 4;
            let kcnt = op.c & 15;
            w_local_get(b, js_loc_base + op.a); w_i32_wrap_i64(b);
            if i32_opt_count > 0 && op.b < i32_loc_map.len && i32_loc_map[op.b] >= 0 {
                w_local_get(b, i32_loc_map[op.b]);
            } else {
                w_local_get(b, js_loc_base + op.b); w_f64_reinterpret_i64(b); w_i32_trunc_sat_f64_u(b);
            }
            w_i32_const(b, kcnt * 8); w_i32_mul(b); w_i32_add(b);
            w_i64_load(b, 8 + fidx * 8);
            // Fuse `(!Number.isInteger(v) || v < lo || v > hi)` into 1 load + 1 finite mask + unboxed f64 checks!
            if i + 18 < f.ops_len &&
               ir.ops[f.ops_start + i + 0].code == IR_INTRINSIC && ir.ops[f.ops_start + i + 0].a == INTR_NUM_IS_INT &&
               ir.ops[f.ops_start + i + 1].code == IR_NOT &&
               ir.ops[f.ops_start + i + 2].code == IR_TO_BOOL &&
               ir.ops[f.ops_start + i + 3].code == IR_IF_VAL && ir.ops[f.ops_start + i + 3].a == 1 &&
               ir.ops[f.ops_start + i + 4].code == IR_BOOL && ir.ops[f.ops_start + i + 4].a == 1 && ir.ops[f.ops_start + i + 4].b == 1 &&
               ir.ops[f.ops_start + i + 5].code == IR_ELSE &&
               ir.ops[f.ops_start + i + 6].code == IR_JSON_FLAT_ARR_GET &&
               ir.ops[f.ops_start + i + 6].a == op.a && ir.ops[f.ops_start + i + 6].b == op.b && ir.ops[f.ops_start + i + 6].c == op.c &&
               ir.ops[f.ops_start + i + 7].code == IR_NUM && ir.ops[f.ops_start + i + 7].num == ir.ops[f.ops_start + i + 7].num &&
               ir.ops[f.ops_start + i + 8].code == IR_LT &&
               ir.ops[f.ops_start + i + 9].code == IR_TO_BOOL &&
               ir.ops[f.ops_start + i + 10].code == IR_END &&
               ir.ops[f.ops_start + i + 11].code == IR_IF_VAL && ir.ops[f.ops_start + i + 11].a == 1 &&
               ir.ops[f.ops_start + i + 12].code == IR_BOOL && ir.ops[f.ops_start + i + 12].a == 1 && ir.ops[f.ops_start + i + 12].b == 1 &&
               ir.ops[f.ops_start + i + 13].code == IR_ELSE &&
               ir.ops[f.ops_start + i + 14].code == IR_JSON_FLAT_ARR_GET &&
               ir.ops[f.ops_start + i + 14].a == op.a && ir.ops[f.ops_start + i + 14].b == op.b && ir.ops[f.ops_start + i + 14].c == op.c &&
               ir.ops[f.ops_start + i + 15].code == IR_NUM && ir.ops[f.ops_start + i + 15].num == ir.ops[f.ops_start + i + 15].num &&
               ir.ops[f.ops_start + i + 16].code == IR_GT &&
               ir.ops[f.ops_start + i + 17].code == IR_TO_BOOL &&
               ir.ops[f.ops_start + i + 18].code == IR_END {
                let lo = ir.ops[f.ops_start + i + 7].num;
                let hi = ir.ops[f.ops_start + i + 15].num;
                i += 19;
                w_local_tee(b, T0);
                w_i64_const(b, 9218868437227405312); w_i64_and(b);
                w_i64_const(b, 9218868437227405312); w_i64_eq(b);
                w_if(b, WT_I32);
                    w_i32_const(b, 1);
                w_else(b);
                    w_local_get(b, T0); w_f64_reinterpret_i64(b); w_local_tee(b, F0);
                    w_f64_trunc(b); w_local_get(b, F0); w_f64_ne(b);
                    w_local_get(b, F0); w_f64_const(b, lo); w_f64_lt(b); w_i32_or(b);
                    w_local_get(b, F0); w_f64_const(b, hi); w_f64_gt(b); w_i32_or(b);
                w_end(b);
            }
        } else if c == IR_ASCII_STR_LEN {
            w_local_get(b, js_loc_base + op.a); w_i32_wrap_i64(b); w_i32_load(b, 0);
            if i32_opt_count > 0 && i < f.ops_len && ir.ops[f.ops_start + i].code == IR_LOCAL_SET &&
               ir.ops[f.ops_start + i].a < i32_loc_map.len && i32_loc_map[ir.ops[f.ops_start + i].a] >= 0 {
                w_local_set(b, i32_loc_map[ir.ops[f.ops_start + i].a]);
                i += 1;
            } else {
                w_f64_convert_i32_u(b); w_i64_reinterpret_f64(b);
            }
        } else if c == IR_ASCII_BYTE_AT {
            w_local_get(b, js_loc_base + op.a); w_i32_wrap_i64(b); w_local_set(b, S0);
            if i32_opt_count > 0 && op.b >= 0 && op.b < i32_loc_map.len && i32_loc_map[op.b] >= 0 {
                w_local_get(b, i32_loc_map[op.b]);
            } else {
                w_local_get(b, js_loc_base + op.b); w_f64_reinterpret_i64(b); w_i32_trunc_sat_f64_u(b);
            }
            if op.c != 0 {
                w_local_get(b, S0); w_i32_add(b); w_i32_load8_u(b, 8);
                w_f64_convert_i32_u(b); w_i64_reinterpret_f64(b);
            } else {
                w_local_tee(b, S1); w_local_get(b, S0); w_i32_load(b, 0); w_i32_lt_u(b);
                w_if(b, WT_I64);
                    w_local_get(b, S0); w_local_get(b, S1); w_i32_add(b); w_i32_load8_u(b, 8);
                    w_f64_convert_i32_u(b); w_i64_reinterpret_f64(b);
                w_else(b);
                    w_i64_const(b, CANON_NAN);
                w_end(b);
            }
        } else if c == IR_WTF8_STEP {
            let bpos_i32 = if i32_opt_count > 0 && op.b < i32_loc_map.len && i32_loc_map[op.b] >= 0 { i32_loc_map[op.b] } else { -1 };
            let pend_i32 = if i32_opt_count > 0 && op.c < i32_loc_map.len && i32_loc_map[op.c] >= 0 { i32_loc_map[op.c] } else { -1 };
            if bpos_i32 >= 0 { w_local_get(b, bpos_i32); } else { w_local_get(b, js_loc_base + op.b); w_f64_reinterpret_i64(b); w_i32_trunc_sat_f64_u(b); }
            w_local_set(b, S4);
            if pend_i32 >= 0 { w_local_get(b, pend_i32); } else { w_local_get(b, js_loc_base + op.c); w_f64_reinterpret_i64(b); w_i32_trunc_sat_f64_u(b); }
            w_local_set(b, S5);
            w_block(b, WT_I32);
                w_local_get(b, S5);
                w_if(b, WT_VOID);
                    w_local_get(b, S5);
                    if pend_i32 >= 0 { w_i32_const(b, 0); w_local_set(b, pend_i32); }
                    else { w_i64_const(b, 0); w_local_set(b, js_loc_base + op.c); }
                    w_br(b, 1);
                w_end(b);
                w_local_get(b, js_loc_base + op.a); w_i32_wrap_i64(b); w_local_tee(b, S0);
                w_i32_load(b, 0); w_local_set(b, S1);
                w_local_get(b, S4); w_local_get(b, S1); w_i32_ge_u(b);
                w_if(b, WT_VOID); w_i32_const(b, -1); w_br(b, 1); w_end(b);
                w_local_get(b, S0); w_local_get(b, S4); w_i32_add(b); w_local_tee(b, S2);
                w_i32_load8_u(b, 8); w_local_tee(b, S3);
                w_i32_const(b, 128); w_i32_lt_u(b);
                w_if(b, WT_VOID);
                    w_local_get(b, S4); w_i32_const(b, 1); w_i32_add(b);
                    if bpos_i32 >= 0 { w_local_set(b, bpos_i32); }
                    else { w_f64_convert_i32_u(b); w_i64_reinterpret_f64(b); w_local_set(b, js_loc_base + op.b); }
                    w_local_get(b, S3); w_br(b, 1);
                w_end(b);
                w_local_get(b, S3); w_i32_const(b, 224); w_i32_lt_u(b);
                w_if(b, WT_VOID);
                    w_local_get(b, S4); w_i32_const(b, 2); w_i32_add(b);
                    if bpos_i32 >= 0 { w_local_set(b, bpos_i32); }
                    else { w_f64_convert_i32_u(b); w_i64_reinterpret_f64(b); w_local_set(b, js_loc_base + op.b); }
                    w_local_get(b, S3); w_i32_const(b, 31); w_i32_and(b); w_i32_const(b, 6); w_i32_shl(b);
                    w_local_get(b, S2); w_i32_load8_u(b, 9); w_i32_const(b, 63); w_i32_and(b); w_i32_or(b);
                    w_br(b, 1);
                w_end(b);
                w_local_get(b, S3); w_i32_const(b, 240); w_i32_lt_u(b);
                w_if(b, WT_VOID);
                    w_local_get(b, S4); w_i32_const(b, 3); w_i32_add(b);
                    if bpos_i32 >= 0 { w_local_set(b, bpos_i32); }
                    else { w_f64_convert_i32_u(b); w_i64_reinterpret_f64(b); w_local_set(b, js_loc_base + op.b); }
                    w_local_get(b, S3); w_i32_const(b, 15); w_i32_and(b); w_i32_const(b, 12); w_i32_shl(b);
                    w_local_get(b, S2); w_i32_load8_u(b, 9); w_i32_const(b, 63); w_i32_and(b); w_i32_const(b, 6); w_i32_shl(b); w_i32_or(b);
                    w_local_get(b, S2); w_i32_load8_u(b, 10); w_i32_const(b, 63); w_i32_and(b); w_i32_or(b);
                    w_br(b, 1);
                w_end(b);
                w_local_get(b, S4); w_i32_const(b, 4); w_i32_add(b);
                if bpos_i32 >= 0 { w_local_set(b, bpos_i32); }
                else { w_f64_convert_i32_u(b); w_i64_reinterpret_f64(b); w_local_set(b, js_loc_base + op.b); }
                w_local_get(b, S3); w_i32_const(b, 7); w_i32_and(b); w_i32_const(b, 18); w_i32_shl(b);
                w_local_get(b, S2); w_i32_load8_u(b, 9); w_i32_const(b, 63); w_i32_and(b); w_i32_const(b, 12); w_i32_shl(b); w_i32_or(b);
                w_local_get(b, S2); w_i32_load8_u(b, 10); w_i32_const(b, 63); w_i32_and(b); w_i32_const(b, 6); w_i32_shl(b); w_i32_or(b);
                w_local_get(b, S2); w_i32_load8_u(b, 11); w_i32_const(b, 63); w_i32_and(b); w_i32_or(b); w_local_tee(b, S3);
                w_i32_const(b, 1023); w_i32_and(b); w_i32_const(b, 0xdc00); w_i32_or(b);
                if pend_i32 >= 0 { w_local_set(b, pend_i32); }
                else { w_f64_convert_i32_u(b); w_i64_reinterpret_f64(b); w_local_set(b, js_loc_base + op.c); }
                w_local_get(b, S3); w_i32_const(b, 10); w_i32_shr_u(b); w_i32_const(b, 0xd7c0); w_i32_add(b);
            w_end(b);
            if i32_opt_count > 0 && i < f.ops_len && ir.ops[f.ops_start + i].code == IR_LOCAL_SET &&
               ir.ops[f.ops_start + i].a < i32_loc_map.len && i32_loc_map[ir.ops[f.ops_start + i].a] >= 0 {
                w_local_set(b, i32_loc_map[ir.ops[f.ops_start + i].a]);
                i += 1;
            } else {
                w_f64_convert_i32_s(b); w_i64_reinterpret_f64(b);
            }
        } else if c == IR_SARR_INIT {
            let base = js_loc_base + op.a;
            for sk in 4 { cg_primitive(b, rt, JS_UNDEF); w_local_set(b, base + sk); }
            w_i64_const(b, 0); w_local_set(b, base + 4);
        } else if c == IR_SARR_PUSH {
            let base = js_loc_base + op.a;
            w_local_set(b, T0);
            w_has_tag_local(b, base + 4, TAG_ARR); w_i32_eqz(b);
            w_local_get(b, base + 4); w_i64_const(b, 4); w_i64_lt_u(b); w_i32_and(b);
            w_if(b, WT_VOID);
                // Branchless 4-slot store!
                w_local_get(b, base + 4); w_i32_wrap_i64(b); w_local_set(b, S0);
                for sk in 4 {
                    w_local_get(b, T0); w_local_get(b, base + sk);
                    w_local_get(b, S0); w_i32_const(b, sk); w_i32_eq(b);
                    w_select(b); w_local_set(b, base + sk);
                }
                w_local_get(b, S0); w_i32_const(b, 1); w_i32_add(b); w_i64_extend_i32_u(b); w_local_set(b, base + 4);
            w_else(b);
                // Overflow to real OK_ARR (GC-rooted spill of T0 via arg_stack!).
                w_has_tag_local(b, base + 4, TAG_ARR); w_i32_eqz(b);
                w_if(b, WT_VOID);
                    w_arg_window(b, rt, 1); w_local_set(b, S1);
                    w_local_get(b, S1); w_local_get(b, T0); w_i64_store(b, 0);
                    w_local_get(b, S1); w_i32_const(b, 8); w_i32_add(b); w_global_set(b, rt.g_arg_sp);
                    w_i32_const(b, 8); w_call(b, rt.fn_new_arr); w_local_tee(b, base + 4);
                    w_i32_wrap_i64(b); w_local_tee(b, S0); w_i32_load(b, 32); w_local_set(b, S2);
                    for sk in 4 {
                        w_local_get(b, S2); w_local_get(b, base + sk); w_i64_store(b, sk * 8);
                        cg_primitive(b, rt, JS_UNDEF); w_local_set(b, base + sk);
                    }
                    w_local_get(b, S0); w_i32_const(b, 4); w_i32_store(b, 24);
                    w_local_get(b, S1); w_i64_load(b, 0); w_local_set(b, T0);
                    w_local_get(b, S1); w_global_set(b, rt.g_arg_sp);
                w_end(b);
                w_local_get(b, base + 4); w_i32_wrap_i64(b); w_local_tee(b, S0);
                w_local_get(b, S0); w_i32_load(b, 24); w_local_get(b, T0);
                w_call(b, rt.fn_arr_set);
            w_end(b);
        } else if c == IR_SARR_SORT0 {
            let base = js_loc_base + op.a;
            w_block(b, WT_VOID);
                w_has_tag_local(b, base + 4, TAG_ARR); w_i32_eqz(b);
                w_if(b, WT_VOID);
                    w_local_get(b, base + 4); w_i32_wrap_i64(b); w_local_tee(b, S0);
                    w_i32_const(b, 1); w_i32_le_u(b); w_br_if(b, 1);
                    w_local_get(b, S0); w_i32_const(b, 2); w_i32_eq(b);
                    w_has_tag_local(b, base + 0, TAG_STR); w_i32_and(b);
                    w_has_tag_local(b, base + 1, TAG_STR); w_i32_and(b);
                    w_if(b, WT_VOID);
                        w_local_get(b, base + 0); w_i32_wrap_i64(b);
                        w_local_get(b, base + 1); w_i32_wrap_i64(b);
                        w_call(b, rt.fn_str_cmp); w_i32_const(b, 0); w_i32_gt_s(b); w_local_set(b, S1);
                        w_local_get(b, base + 0); w_local_set(b, T0);
                        w_local_get(b, base + 1); w_local_get(b, T0); w_local_get(b, S1); w_select(b); w_local_set(b, base + 0);
                        w_local_get(b, T0); w_local_get(b, base + 1); w_local_get(b, S1); w_select(b); w_local_set(b, base + 1);
                        w_br(b, 2);
                    w_end(b);
                    // Materialize real OK_ARR for >=3 elements or non-string 2-element sort.
                    w_i32_const(b, 4); w_call(b, rt.fn_new_arr); w_local_tee(b, base + 4);
                    w_i32_wrap_i64(b); w_local_tee(b, S1); w_i32_load(b, 32); w_local_set(b, S2);
                    for sk in 4 {
                        w_local_get(b, S0); w_i32_const(b, sk); w_i32_gt_u(b);
                        w_if(b, WT_VOID); w_local_get(b, S2); w_local_get(b, base + sk); w_i64_store(b, sk * 8); w_end(b);
                        cg_primitive(b, rt, JS_UNDEF); w_local_set(b, base + sk);
                    }
                    w_local_get(b, S1); w_local_get(b, S0); w_i32_store(b, 24);
                w_end(b);
                w_local_get(b, base + 4); w_local_set(b, T0);
                cg_builtin_fallback(b, rt, BI_ARR_SORT, T0, -1, -1, 0, S0, T3); w_drop(b);
            w_end(b);
        } else if c == IR_SARR_TO_VAL {
            let base = js_loc_base + op.a;
            w_has_tag_local(b, base + 4, TAG_ARR); w_i32_eqz(b);
            w_if(b, WT_VOID);
                w_local_get(b, base + 4); w_i32_wrap_i64(b); w_local_set(b, S0);
                w_i32_const(b, 4); w_call(b, rt.fn_new_arr); w_local_tee(b, base + 4);
                w_i32_wrap_i64(b); w_local_tee(b, S1); w_i32_load(b, 32); w_local_set(b, S2);
                for sk in 4 {
                    w_local_get(b, S0); w_i32_const(b, sk); w_i32_gt_u(b);
                    w_if(b, WT_VOID); w_local_get(b, S2); w_local_get(b, base + sk); w_i64_store(b, sk * 8); w_end(b);
                    cg_primitive(b, rt, JS_UNDEF); w_local_set(b, base + sk);
                }
                w_local_get(b, S1); w_local_get(b, S0); w_i32_store(b, 24);
            w_end(b);
            w_local_get(b, base + 4);
        } else if c == IR_CONST_TBL_GET {
            w_local_set(b, T0);
            w_is_num_local(b, T0);
            w_if(b, WT_I64);
                w_local_get(b, T0); w_f64_reinterpret_i64(b); w_local_tee(b, F0);
                w_i32_trunc_sat_f64_u(b); w_local_tee(b, S1);
                w_f64_convert_i32_u(b); w_local_get(b, F0); w_f64_eq(b);
                w_if(b, WT_I64);
                    cg_emit_const_tbl_i32(b, wm, rt, m, ir, op.a, op.b != 0, S1, false);
                w_else(b);
                    cg_primitive(b, rt, JS_UNDEF);
                w_end(b);
            w_else(b);
                cg_primitive(b, rt, JS_UNDEF);
            w_end(b);
        } else if c == IR_CONST_ROW_GET {
            w_has_tag_local(b, js_loc_base + op.c, TAG_ROW);
            w_if(b, WT_I64);
                w_local_get(b, js_loc_base + op.c); w_i32_wrap_i64(b); w_i64_load(b, op.b * 8);
            w_else(b);
                cg_primitive(b, rt, JS_UNDEF);
                let kbits: u64 = binary::bits_of_f64(op.b);
                w_i64_const(b, kbits as! i64);
                w_call(b, cg_index_reader(wm, rt));
            w_end(b);
        } else if c == IR_RETURN {
            if has_tmp_mark {
                w_local_get(b, func_tmp_mark); w_global_set(b, rt.g_tmp_ptr);
            }
            if rt.g_catch_silent >= 0 && try_catch_stack.len > 0 {
                w_local_get(b, try_silent_base); w_global_set(b, rt.g_catch_silent);
            }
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
        if has_tmp_mark { w_local_get(b, func_tmp_mark); w_global_set(b, rt.g_tmp_ptr); }
        w_trace_leave(b, rt); cg_primitive(b, rt, JS_UNDEF); w_return(b);
    }
    if outer_try {
        w_end(b); w_unreachable(b); w_end(b);
        if has_tmp_mark {
            w_local_get(b, func_tmp_mark); w_global_set(b, rt.g_tmp_ptr);
            w_i32_const(b, 0); w_global_set(b, rt.g_tmp_arena_on);
        }
        w_local_get(b, frame_mark); w_global_set(b, rt.g_trace_depth);
        w_trace_leave(b, rt); w_throw(b, rt.tag_js_exn);
    } else { w_unreachable(b); }
    let target_fidx = if is_fast { rt.js_fast_funcs[fid] } else { rt.js_wasm_funcs[fid] };
    // Collection sees locals only. A loop inlined into an expression runs
    // while earlier operands wait on the Wasm stack, so it must not collect.
    if jumps != branches.leaves.len { model_error(m, 0, 0, "a condition was compiled twice"); }
    if mirrors.len > 0 && !has_region { cg_drop_mirrors(b, mirrors[..], spills, js_loc_base, f.local_count); }
    if spills.len > 0 {
        var empty: bool[>..] = [];
        wm_empty_stack(wm, b[..], spills[..], empty);
        var hidden = false;
        for ok in empty { if !ok { hidden = true; } }
        if hidden { wb_drop_spans(b, spills, empty[..], has_region || is_gen); }
    }
    // Certified scalar loops have already published exact byte offsets.
    if is_gen {
        gen_frame_layout(b, rt, plan, (f.flags & FN_GEN) == 0, js_loc_base, f.local_count, resume_start, saves[..]);
    } else if !has_region {
        let layout = ArmLayout {
            fid: fid, target: target_fidx, params: param_count, scratch_i32: param_count + 6,
            i64_base: i64_base, roots: js_loc_base, floats: F0, total: F0+1+floats,
            floor: floor, has_outer_try: outer_try,
        };
        if b.len >= 8192 {
            outline_returns(wm, rt, layout, b, spills);
        }
        if spills.len > 0 { gc_trim_spills(b, rt, floor, js_loc_base, f.local_count, whole[..], spills); }
        if spills.len < 2 && b.len >= 4096 {
            outline_cold_else(wm, rt, layout, b, spills[..]);
        }
    }
    wm.own_depth = true;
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
    // Align heap_start to 4096 bytes so absolute 256B bucket and 4 KiB region indices never underflow.
    rt.heap_start = (rt.arg_stack_base + 61440 + 4095) & (-4096);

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
    if rt.g_gc_base >= 0 { w_i32_const(b, rt.heap_start); w_global_set(b, rt.g_gc_base); }
    if rt.g_tmp_ptr >= 0 { w_i32_const(b, rt.tmp_arena); w_global_set(b, rt.g_tmp_ptr); }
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
    rt.passive_sources = ir.chunks.len == 0;
    let entries = wm.table_funcs.len * 8;
    // Passive addresses count from one, so zero still means no source.
    let origin = if rt.passive_sources { 1 + wm.passive_bytes.len - entries } else { rt.function_sources };
    bytes.resize(entries, 0);
    var end: i64 = 0;
    for fid in ids {
        let f = ir.funcs[fid];
        if end < f.source_start { end = f.source_start; }
        let addr = origin + bytes.len - (end - f.source_start);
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
    if rt.passive_sources {
        wm_add_data(wm, rt.function_sources, bytes[..entries]);
        wm.passive_bytes.append(bytes[entries..]);
        rt.data_end = rt.function_sources + entries;
        return;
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
    format(out, ",\"record_slot\":", rt.fn_record_slot, ",\"cached_get\":", rt.fn_cached_get, ",\"call_slow\":", rt.fn_call_slow, ",\"named_get\":", rt.fn_named_get);
    format(out, ",\"length_get\":", rt.fn_length_get);
    format(out, ",\"byte_length_get\":", rt.fn_byte_length_get);
    format(out, ",\"get_receiver\":", rt.fn_get_receiver, ",\"utf16_at\":", rt.fn_utf16_at);
    format(out, ",\"text_marks\":", rt.fn_text_marks, ",\"text_seek\":", rt.fn_text_seek, ",\"text_units\":", rt.fn_text_units, ",\"text_at\":", rt.fn_text_at);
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
    format(out, ",\"new_arguments\":", rt.fn_new_arguments);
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
    var p_i64_i32_i64: u8[3] = [WT_I64, WT_I32, WT_I64];
    var p_i64_i64_i64_i32: u8[4] = [WT_I64, WT_I64, WT_I64, WT_I32];
    var p_i64_i64_i64_i64_i32: u8[5] = [WT_I64, WT_I64, WT_I64, WT_I64, WT_I32];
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
    let ty_i32_i32_i32_void = wm_add_type(wm, p_i32_i32_i32[..], empty[..]);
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
    rt.outline_spill = rt_align8(rt.data_end); rt.data_end = rt.outline_spill + 520;
    rt.join_stack = rt_align8(rt.data_end); rt.data_end = rt.join_stack + 4096;
    if !embedded {
        rt.gc_idx = rt_align8(rt.data_end); rt.data_end = rt.gc_idx + GC_IDX_BUCKETS * 4;
        rt.gc_live_pins = rt.data_end; rt.data_end += GC_PIN_BYTES;
        rt.gc_cached = rt.data_end; rt.data_end += 4 + GC_CACHED_MAX * 4;
    }
    rt.prop_cache = rt.data_end; rt.data_end += PROP_CACHE_BYTES;
    rt.read_cache = rt_align8(rt.data_end); rt.data_end = rt.read_cache + ACCESS_CACHE_BYTES;
    if (ir.needs & NEED_REGEX) != 0 { rt.rx_cache = rt.data_end; rt.data_end += RX_CACHE_BYTES; rx_plan_literals(rt, ir); }
    if ir.guard_stringify { rt.json_results = rt.data_end; rt.data_end += JSON_RESULT_SLOTS * JSON_RESULT_SIZE; }
    if (ir.needs & NEED_ACTIVE_CALLS) != 0 {
        rt.frames_base = rt.data_end; rt.data_end += TRACE_FRAMES * ACTIVE_FRAME_SIZE;
        rt.fn_active_function = wm_reserve_func(wm, ty_i32_i32_i64);
    }
    rt.trace_base = rt.data_end; rt.data_end += TRACE_DEPTH * 4;
    rt.g_trace_depth = wm_add_global_i32(wm, true, 0);
    wm.g_depth = rt.g_trace_depth;
    rt.g_gc_end = wm_add_global_i32(wm, true, 0);
    if ir.batches.len > 0 {
        rt.g_batch_owner = wm_add_global_i32(wm, true, 0);
        rt.g_batch_spare = wm_add_global_i32(wm, true, 0);
    }
    if ir.borrow_records || ir.borrow_arrows { rt.g_borrowed = wm_add_global_i32(wm, true, 0); }
    if ir.borrow_records { rt.g_spare_record = wm_add_global_i32(wm, true, 0); }
    if ir.borrow_arrows { rt.g_spare_arrow = wm_add_global_i32(wm, true, 0); }
    rt.g_gc_reused = wm_add_global_i32(wm, true, 0);
    rt.g_gc_texts = wm_add_global_i32(wm, true, 0);
    rt.g_gc_limit = wm_add_global_i32(wm, true, GC_LOOP_MIN);
    rt.g_run_ptr = wm_add_global_i32(wm, true, 0);
    rt.g_run_limit = wm_add_global_i32(wm, true, 0);
    rt.g_run_base = wm_add_global_i32(wm, true, 0);
    if !embedded {
        rt.g_run_raw = wm_add_global_i32(wm, true, 0);
        rt.g_run_dirty = wm_add_global_i32(wm, true, 0);
        rt.g_gc_idx_dirty = wm_add_global_i32(wm, true, 0);
        rt.g_gc_fast_idx = wm_add_global_i32(wm, true, 0);
        rt.g_gc_trip = wm_add_global_i32(wm, true, -1);
        var any_tmp_arena = false;
        for f in ir.funcs {
            if f.uses_tmp_arena { any_tmp_arena = true; break; }
        }
        if any_tmp_arena {
            rt.tmp_arena = rt_align8(rt.data_end);
            rt.data_end = rt.tmp_arena + TMP_ARENA_BYTES;
            rt.g_tmp_ptr = wm_add_global_i32(wm, true, 0);
            rt.g_tmp_arena_on = wm_add_global_i32(wm, true, 0);
        }
    }
    rt.g_intrinsic_dirty = wm_add_global_i32(wm, true, 1);
    rt.g_detached = wm_add_global_i32(wm, true, 0);
    rt.view_kinds = cg_view_kinds(m, ir);
    rt.no_object = rt_align8(rt.data_end);
    rt.data_end = rt.no_object + 16;
    if ir.has_silent_try { rt.g_catch_silent = wm_add_global_i32(wm, true, 0); }
    if ir.has_sb { rt.g_sb_busy = wm_add_global_i32(wm, true, 0); }
    rt.g_realm_inited = wm_add_global_i32(wm, true, 0);
    rt.g_gc_requested = wm_add_global_i32(wm, true, 0);
    rt.g_gc_floor = wm_add_global_i32(wm, true, 0);
    rt.g_gc_roots_end = wm_add_global_i32(wm, true, 0);
    rt.g_gc_running = wm_add_global_i32(wm, true, 0);
    rt.g_gc_work = wm_add_global_i32(wm, true, 0);
    rt.g_gc_base = wm_add_global_i32(wm, true, 0);
    if embedded {
        // Numeric accounting must stay outside the traced JS globals.
        rt.g_gc_call_start = wm_add_global_i32(wm, true, -1);
        rt.g_gc_count = wm_add_global_i64(wm, true, 0);
    }
    rt.g_gc_minors = wm_add_global_i32(wm, true, 0);
    rt.g_gc_full = wm_add_global_i32(wm, true, 0);
    if !embedded { rt.g_gc_live = wm_add_global_i32(wm, true, 0); }
    rt.g_heap_ptr = wm_add_global_i32(wm, true, 0);
    rt.g_utf16_string = wm_add_global_i32(wm, true, 0);
    rt.g_text_last = wm_add_global_i32(wm, true, 0);
    rt.g_text_units = wm_add_global_i32(wm, true, 0);
    if !embedded { rt.g_heap_high = wm_add_global_i32(wm, true, 0); }
    rt.g_arg_sp = wm_add_global_i32(wm, true, 0);
    rt.g_join_sp = wm_add_global_i32(wm, true, 0);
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
    rt.g_rx_text = wm_add_global_i32(wm, true, 0);
    rt.g_rx_mode = wm_add_global_i32(wm, true, 0);
    rt.g_rx_view = wm_add_global_i32(wm, true, 0);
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
    rt.g_try_exn = wm_add_global_i64(wm, true, JS_UNDEF);
    for _ in ir.const_lit_count {
        rt.const_lit_globals.push(wm_add_global_i64(wm, true, 0));
    }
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
    rt.fn_lazy_table = wm_reserve_func(wm, rt.ty_i32_i32);
    rt.fn_gc_mark = wm_reserve_func(wm, ty_i32_void);
    rt.fn_gc_collect = wm_reserve_func(wm, rt.ty_void_void);
    rt.fn_gc_cleanup = wm_reserve_func(wm, ty_i32_void);
    if ir.gc_root_count >= GC_SPILL_WIDTH { emit_gc_spill(wm, rt); }
    rt.fn_arg_window = wm_reserve_func(wm, rt.ty_i32_i32);
    rt.fn_alloc = wm_reserve_func(wm, rt.ty_i32_i32);
    rt.fn_alloc_text = wm_reserve_func(wm, rt.ty_i32_i32);
    if rt.gc_idx > 0 && rt.g_run_dirty >= 0 { rt.fn_alloc_slow = wm_reserve_func(wm, rt.ty_i32_i32); }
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
    rt.fn_num_to_radix = wm_reserve_func(wm, wm_add_type(wm, p_num_format[0..2], p_i64[..]));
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
    var insert_args: u8[3] = [WT_I32, WT_I64, WT_I64];
    var call_args: u8[4] = [WT_I32, WT_I32, WT_I64, WT_I64];
    rt.fn_collection_find = wm_reserve_func(wm, rt.ty_i32_i64_i32);
    rt.fn_collection_insert = wm_reserve_func(wm, wm_add_type(wm, insert_args[..], empty[..]));
    rt.fn_collection_call = wm_reserve_func(wm, wm_add_type(wm, call_args[..], p_i64[..]));
    rt.fn_collection_seek = wm_reserve_func(wm, rt.ty_i32_i32);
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
    rt.fn_text_marks = wm_reserve_func(wm, ty_i32_i32_i32_i32);
    rt.fn_text_seek = wm_reserve_func(wm, rt.ty_i32_i32_i32);
    rt.fn_text_units = wm_reserve_func(wm, rt.ty_i32_i32_i32);
    rt.fn_text_at = wm_reserve_func(wm, ty_i32_i32_i32_i32);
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
    rt.fn_latin_case = wm_reserve_func(wm, ty_i64_i32_i64);
    rt.fn_ascii_chars = wm_reserve_func(wm, ty_i32_i32_i64);
    rt.fn_str_slice = wm_reserve_func(wm, rt.ty_str_slice);
    rt.fn_str_offset = wm_reserve_func(wm, ty_i32_i32_i32_i32);
    rt.fn_str_index_of = wm_reserve_func(wm, ty_i32_i32_i32_i32);

    rt.fn_new_obj = wm_reserve_func(wm, ty_i32_i64);
    let json = test_host || embedded || (ir.needs & NEED_JSON) != 0;
    if ir.record_keys.len > 0 {
        if ir.borrow_records { rt.fn_borrow_literal = wm_reserve_func(wm, ty_i32_i64); }
        rt.fn_new_literal = wm_reserve_func(wm, ty_i32_i64);
    }
    var shaped = false;
    for op in ir.ops {
        if op.code == IR_NEW || op.code == IR_NEW_SPREAD || op.code == IR_PROP_SET || op.code == IR_OBJ_REST ||
           op.code == IR_NEW_OBJ { shaped = true; break; }
    }
    if ir.record_keys.len > 0 || json || shaped {
        rt.fn_literal_field = wm_reserve_func(wm, rt.ty_i64_i64_i64);
        rt.fn_record_slot = wm_reserve_func(wm, rt.ty_i32_i64_i32);
        rt.fn_expand_record = wm_reserve_func(wm, rt.ty_i32_i32_void);
    }
    if shaped {
        rt.shape_state = rt_align8(rt.data_end);
        rt.shape_arena = rt.shape_state + SHAPE_STATE_BYTES;
        rt.shape_roots = rt.shape_arena + SHAPE_ARENA_BYTES + 8;
        rt.data_end = rt.shape_roots + ir.funcs.len * SHAPE_ROOT_BYTES;
        rt.fn_new_shaped = wm_reserve_func(wm, ty_i32_i32_i64);
        rt.fn_copy_record = wm_reserve_func(wm, wm_add_type(wm, p_i64_i32_i64[..], p_i64[..]));
        rt.fn_assign_record = wm_reserve_func(wm, wm_add_type(wm, p_i64_i32_i64[..], p_i64[..]));
        rt.fn_shape_append = wm_reserve_func(wm, wm_add_type(wm, p_i32_i64_i64_i32[..3], p_i32[..]));
        rt.fn_chain_lookup = wm_reserve_func(wm, rt.ty_i32_i64_i32);
        rt.fn_has_cached = wm_reserve_func(wm, rt.ty_i64_i64_i64);
        rt.fn_named_get = wm_reserve_func(wm, rt.ty_i64_i64_i64);
        rt.fn_getter_call = wm_reserve_func(wm, rt.ty_i64_i64_i64);
        if ir.text_fields.len > 0 {
            rt.fn_text_slot = wm_reserve_func(wm, rt.ty_i64_i64_i32);
            rt.fn_text_raw = wm_reserve_func(wm, wm_add_type(wm, p_i64_i64_i32[..], p_i64[..]));
            rt.fn_text_read = wm_reserve_func(wm, rt.ty_i64_i64_i64_i32_i64);
            rt.fn_text_append = wm_reserve_func(wm, wm_add_type(wm, p_i64_i64_i64_i64_i32[..], empty[..]));
        }
        rt.fn_set_cached = wm_reserve_func(wm, rt.ty_i64_i64_i64_i32_i64);
        rt.fn_set_miss = wm_reserve_func(wm, rt.ty_i64_i64_i64_i32_i64);
    }
    rt.fn_new_record = wm_reserve_func(wm, ty_i32_i64);
    rt.fn_record_field = wm_reserve_func(wm, ty_i64_i64_i64_i64);
    rt.fn_typed_index = wm_reserve_func(wm, rt.ty_i64_i32);
    rt.fn_typed_length = wm_reserve_func(wm, rt.ty_i32_i32);
    rt.fn_prop_bucket = wm_reserve_func(wm, rt.ty_i32_i64_i32);
    rt.fn_prop_find_own = wm_reserve_func(wm, rt.ty_i32_i64_i32);
    if (ir.needs & NEED_PRIVATE_DEF) != 0 {
        rt.private_names = (rt.data_end + 3) & (~3);
        rt.data_end = rt.private_names + 4;
        rt.fn_define_private = wm_reserve_func(wm, rt.ty_i64_i64_i64_i32_i64);
        rt.fn_private_slot = wm_reserve_func(wm, wm_add_type(wm, p_i32_i64_i32[..], p_i32[..]));
        rt.fn_private_get = wm_reserve_func(wm, wm_add_type(wm, p_i64_i64_i32[..], p_i64[..]));
        rt.fn_private_set = wm_reserve_func(wm, rt.ty_i64_i64_i64_i32_i64);
    }
    rt.fn_prop_append = wm_reserve_func(wm, rt.ty_i32_i64_i64_i32_i64);
    rt.fn_prop_def_raw = wm_reserve_func(wm, rt.ty_i32_i64_i64_i32_i64);
    rt.fn_index_key = wm_reserve_func(wm, rt.ty_i32_i32);
    rt.fn_order_keys = wm_reserve_func(wm, rt.ty_i64_i64);
    rt.fn_byte_decode = wm_reserve_func(wm, rt.ty_new_fn);
    rt.fn_byte_encode = wm_reserve_func(wm, rt.ty_new_fn);
    rt.fn_create_data = wm_reserve_func(wm, ty_i64_i64_i64_i64);
    rt.fn_get_receiver = wm_reserve_func(wm, ty_i64_i64_i64_i64);
    rt.fn_proxy_check = wm_reserve_func(wm, rt.ty_i64_i64_i64_i32_i64);
    let ty_cached_get = wm_add_type(wm, p_i64_i64_i32[..], p_i64[..]);
    rt.fn_cached_get = wm_reserve_func(wm, ty_cached_get);
    rt.fn_ic_get = wm_reserve_func(wm, ty_cached_get);
    if rt.fn_shape_append >= 0 {
        rt.fn_method_get = wm_reserve_func(wm, ty_cached_get);
        rt.fn_method_miss = wm_reserve_func(wm, ty_cached_get);
    }
    rt.fn_prop_get = wm_reserve_func(wm, rt.ty_i64_i64_i64);
    rt.fn_prop_set = wm_reserve_func(wm, rt.ty_i64_i64_i64_i32_i64);
    rt.fn_prop_del = wm_reserve_func(wm, rt.ty_i64_i64_i64);
    var species_args: u8[3] = [WT_I64, WT_F64, WT_I32];
    rt.fn_array_bound = wm_reserve_func(wm, rt.ty_i64_f64);
    rt.fn_array_species = wm_reserve_func(wm, wm_add_type(wm, species_args[..], p_i64_i32[..]));
    rt.fn_new_arr = wm_reserve_func(wm, ty_i32_i64);
    rt.fn_arr_resize = wm_reserve_func(wm, rt.ty_i32_i32_i32);
    rt.fn_arr_set = wm_reserve_func(wm, ty_i32_i32_i64_void);
    rt.fn_arr_room = wm_reserve_func(wm, rt.ty_i32_i32_void);
    rt.fn_arr_push = wm_reserve_func(wm, rt.ty_i64_i64_i64);
    rt.fn_arr_slice = wm_reserve_func(wm, ty_i64_i32_i64);
    if ir.batches.len > 0 {
        rt.fn_batch_iterator = wm_reserve_func(wm, rt.ty_i64_i32);
        rt.fn_batch_publish = wm_reserve_func(wm, ty_i64_void);
    }
    for f in ir.funcs {
        if (f.flags & (FN_GEN | FN_ASYNC)) != 0 { rt.generators = true; break; }
    }
    rt.fn_iter_guard = wm_reserve_func(wm, rt.ty_i64_i64_i32);
    rt.fn_iter_value = wm_reserve_func(wm, ty_i32_i64);
    if rt.generators { rt.fn_gen_step = wm_reserve_func(wm, ty_i32_i64); }
    rt.fn_array_source = wm_reserve_func(wm, rt.ty_i64_i32);
    rt.fn_get_iterator = wm_reserve_func(wm, rt.ty_i64_i64);
    rt.fn_copy_dense = wm_reserve_func(wm, ty_i32_i64);
    for op in ir.ops { if op.code == IR_REST_ARR { rt.fn_rest_arr = wm_reserve_func(wm, rt.ty_str_slice); break; } }
    rt.fn_iter_step = wm_reserve_func(wm, wm_add_type(wm, p_i64_i64_i32[..], p_i64[..]));
    rt.fn_collect_iter = wm_reserve_func(wm, rt.ty_i64_i64_i64);
    rt.fn_iter_to_arr = wm_reserve_func(wm, rt.ty_i64_i64);
    rt.fn_arr_spread = wm_reserve_func(wm, rt.ty_i64_i64_i64);
    rt.fn_own_attributes = wm_reserve_func(wm, rt.ty_i64_i64_i32);
    rt.fn_enum_begin = wm_reserve_func(wm, rt.ty_i64_i64);
    rt.fn_enum_next = wm_reserve_func(wm, rt.ty_i64_i64);
    if rt.fn_shape_append >= 0 && rt.fn_record_slot >= 0 && has_enum(ir) { rt.g_enum_at = wm_add_global_i32(wm, true, 0); }
    rt.fn_copy_properties = wm_reserve_func(wm, rt.ty_i64_i64_i64_i32_i64);
    rt.fn_in = wm_reserve_func(wm, rt.ty_i64_i64_i64);
    rt.fn_ordinary_instanceof = wm_reserve_func(wm, rt.ty_i64_i64_i64);
    rt.fn_instanceof = wm_reserve_func(wm, rt.ty_i64_i64_i64);
    if ir.borrow_arrows { rt.fn_borrow_arrow = wm_reserve_func(wm, rt.ty_new_fn); }
    rt.fn_new_method = wm_reserve_func(wm, rt.ty_new_fn);
    rt.fn_new_fn = wm_reserve_func(wm, rt.ty_new_fn);
    rt.fn_install_methods = wm_reserve_func(wm, ty_i32_i32_i32_void);
    rt.fn_lazy_method = wm_reserve_func(wm, ty_i32_void);
    rt.fn_expand_function = wm_reserve_func(wm, ty_i32_void);
    rt.fn_lazy_own = wm_reserve_func(wm, rt.ty_i32_i64_i32);
    rt.fn_install_method = wm_reserve_func(wm, wm_add_type(wm, p_i32x4[..], p_i32[..]));
    rt.fn_named_intrinsic = wm_reserve_func(wm, wm_add_type(wm, p_i32x4[..], p_i32[..]));
    rt.fn_shadow_value = wm_reserve_func(wm, rt.ty_i64_i64);
    rt.fn_call = wm_reserve_func(wm, rt.ty_call);
    rt.fn_shadow_call = wm_reserve_func(wm, rt.ty_call);
    rt.fn_call_spread = wm_reserve_func(wm, ty_call_spread);
    rt.fn_function_realm = wm_reserve_func(wm, rt.ty_i32_i32);
    rt.fn_prototype_get = wm_reserve_func(wm, rt.ty_i64_i64);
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

    if ir.split_kvs.len > 0 {
        var p_dur: u8[4] = [WT_I32, WT_I32, WT_I32, WT_I32];
        rt.fn_decode_uri_range = wm_reserve_func(wm, wm_add_type(wm, p_dur[..], p_i64[..]));
        var p_tlr: u8[3] = [WT_I32, WT_I32, WT_I32];
        rt.fn_trim_lower_range = wm_reserve_func(wm, wm_add_type(wm, p_tlr[..], p_i64[..]));
        if rt.fn_fast_decode_uri < 0 { rt.fn_fast_decode_uri = wm_reserve_func(wm, ty_i64_i32_i64); }
    }
    if ir.split_loops.len > 0 {
        rt.null_proto_obj = rt_align8(rt.data_end);
        rt.data_end = rt.null_proto_obj + 32;
    }
    if ir.has_sb {
        rt.str_scratch = rt_align8(rt.data_end);
        rt.data_end = rt.str_scratch + STR_SCRATCH_BYTES;
        var p_empty: u8[0] = [];
        var p_sb_val: u8[3] = [WT_I32, WT_I64, WT_I32];
        let ty_void_i32 = wm_add_type(wm, p_empty[..], p_i32[..]);
        let ty_sb_val = wm_add_type(wm, p_sb_val[..], p_i32[..]);
        let ty_i32_i64 = wm_add_type(wm, p_i32[..], p_i64[..]);
        rt.fn_sb_init = wm_reserve_func(wm, ty_void_i32);
        rt.fn_sb_grow = wm_reserve_func(wm, rt.ty_i32_i32_i32);
        rt.fn_sb_push_bytes = wm_reserve_func(wm, ty_i32_i32_i32_i32);
        rt.fn_sb_push_val = wm_reserve_func(wm, ty_sb_val);
        rt.fn_sb_push_replace = wm_reserve_func(wm, ty_sb_val);
        rt.fn_sb_finish = wm_reserve_func(wm, ty_i32_i64);
    }
    if json {
        rt.json_keys = rt_align8(rt.data_end); rt.data_end = rt.json_keys + JSON_KEY_CACHE_BYTES;
        rt.json_shapes = rt_align8(rt.data_end);
        rt.data_end = rt.json_shapes + JSON_SHAPE_TOTAL;
        rt.json_scratch = rt_align8(rt.data_end);
        rt.data_end = rt.json_scratch + JSON_SCRATCH_BYTES;
        let ty_json_walk = wm_add_type(wm, p_i64_i64_i32[..], p_i64[..]);
        rt.fn_json_grow = wm_reserve_func(wm, rt.ty_i32_i32_i32);
        rt.fn_json_write_str = wm_reserve_func(wm, ty_i32_i32_i32_i32);
        rt.fn_json_check_record = wm_reserve_func(wm, rt.ty_i32_i32_i32);
        rt.fn_json_append = wm_reserve_func(wm, rt.ty_i64_i64_i64);
        rt.fn_json_plain = wm_reserve_func(wm, ty_json_walk);
        if ir.json_lits.len > 0 {
            rt.fn_json_stream_val = wm_reserve_func(wm, rt.ty_i32_i64_i32);
            rt.fn_sb_write_u32 = wm_reserve_func(wm, rt.ty_i32_i32_i32);
            rt.fn_json_str_utf16_len = wm_reserve_func(wm, rt.ty_i32_i32);
            for jp in ir.json_lits {
                if jp.trim_mask != 0 && rt.fn_json_trim_str_utf16_len < 0 {
                    rt.fn_json_trim_str_utf16_len = wm_reserve_func(wm, rt.ty_i32_i32);
                    break;
                }
            }
        }
        rt.fn_json_keys = wm_reserve_func(wm, rt.ty_i64_i32);
        rt.fn_json_scalar = wm_reserve_func(wm, ty_i64_i32_i64);
        rt.fn_json_options = wm_reserve_func(wm, rt.ty_i64_i64_i32);
        rt.fn_json_prepare = wm_reserve_func(wm, ty_json_walk);
        rt.fn_json_stringify = wm_reserve_func(wm, ty_json_walk);
        rt.fn_json_revive = wm_reserve_func(wm, ty_json_walk);
        let ty_json_str = wm_add_type(wm, p_i32x4[..], p_i64[..]);
        rt.fn_json_string = wm_reserve_func(wm, ty_json_str);
        rt.fn_json_parse_shape = wm_reserve_func(wm, ty_json_str);
        if rt.tmp_arena > 0 {
            rt.fn_json_parse_arr_fast = wm_reserve_func(wm, rt.ty_str_slice);
        }
        if ir.json_flats.len > 0 {
            rt.fn_json_parse_val_fast = wm_reserve_func(wm, rt.ty_str_slice);
            var p_jpt: u8[3] = [WT_I64, WT_I32, WT_I32];
            rt.fn_json_parse_try = wm_reserve_func(wm, wm_add_type(wm, p_jpt[..], p_i64[..]));
        }
        rt.fn_json_save_shape = wm_reserve_func(wm, ty_i32_void);
        rt.fn_json_parse_inner = wm_reserve_func(wm, rt.ty_str_slice);
        rt.fn_json_parse = wm_reserve_func(wm, ty_i32_i32_i64);
    }

    rt.fn_regex_escape = wm_reserve_func(wm, ty_i32_i32_i64);
    rt.fn_regex_dispatch = wm_reserve_func(wm, rt.ty_i64_i64_i64);
    rt.fn_rx_match = wm_reserve_func(wm, rt.ty_i64_i64_i64);
    rt.fn_rx_split = wm_reserve_func(wm, rt.ty_i64_i64_i64);
    rt.fn_rx_units = wm_reserve_func(wm, rt.ty_i32_i32_i32);
    rt.fn_rx_slice = wm_reserve_func(wm, rt.ty_str_slice);
    rt.fn_rx_compile = wm_reserve_func(wm, rt.ty_i32_i32_i32);
    rt.fn_rx_case = wm_reserve_func(wm, rt.ty_i32_i32_i32);
    var p_set: u8[5] = [WT_I32, WT_I32, WT_I32, WT_I32, WT_I32];
    let ty_set = wm_add_type(wm, p_set[..], p_i32[..]);
    rt.fn_rx_set = wm_reserve_func(wm, ty_set);
    rt.fn_rx_atom = wm_reserve_func(wm, ty_i32_i32_i32_i32);
    rt.fn_rx_members = wm_reserve_func(wm, ty_i32_void);
    rt.fn_rx_first = wm_reserve_func(wm, ty_i32_i32_i32_i32);
    rt.fn_rx_run = wm_reserve_func(wm, ty_i32_i32_i32_i32);
    rt.fn_rx_member = wm_reserve_func(wm, rt.ty_i32_i32_i32);
    let p_find: u8[3] = [WT_I32, WT_I64, WT_I32];
    let ty_find = wm_add_type(wm, p_find[..], p_i32[..]);
    rt.fn_rx_find = wm_reserve_func(wm, ty_find);
    rt.fn_rx_native = wm_reserve_func(wm, ty_i32_i32_i32_i32);
    var p_literal: u8[3] = [WT_I64, WT_I64, WT_I32];
    rt.fn_regex_literal = wm_reserve_func(wm, wm_add_type(wm, p_literal[..], p_i64[..]));
    rt.fn_rx_step = wm_reserve_func(wm, wm_add_type(wm, p_find[..2], p_i32[..]));
    rt.fn_rx_record = wm_reserve_func(wm, ty_find);
    rt.fn_rx_byte = wm_reserve_func(wm, ty_i32_i32_i32_i32);
    rt.fn_rx_expand = wm_reserve_func(wm, wm_add_type(wm, p_set[..4], p_i32[..]));
    rt.fn_rx_replace = wm_reserve_func(wm, ty_i64_i64_i64_i64);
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
    rt.fn_promise_react = wm_reserve_func(wm, ty_i32_i64_void);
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
    var entry_params: u8[>..] = [WT_I32, WT_I64];
    for _ in ENTRY_ARITIES + 1 { rt.ty_entries.push(wm_add_type(wm, entry_params[..], p_i64[..])); entry_params.push(WT_I64); }
    for i in ir.funcs.len { let arity = ir_fast_arity(ir, i); if arity >= 0 && arity < ENTRY_ARITIES { rt.entries = true; break; } }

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
    var news: i64[5] = [0, 0, 0, 0, 0];
    var supers: i64[4] = [0, 0, 0, 0];
    var looped = false;     // whether a loop started in this function
    var at_func: i64 = 0;
    for op, at in ir.ops {
        while at_func < ir.funcs.len && ir.funcs[at_func].ops_start <= at { looped = false; at_func += 1; }
        if op.code == IR_LOOP { looped = true; }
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
        }
        if op.code == IR_ARRAY_CALL && rt.fn_callback_call < 0 {
            var args: u8[7] = [WT_I64, WT_I64, WT_I64, WT_I64, WT_I32, WT_I32, WT_I32];
            rt.fn_callback_call = wm_reserve_func(wm, wm_add_type(wm, args[..], p_i64[..]));
            rt.fn_array_callbacks = wm_reserve_func(wm, rt.ty_builtin);
        }
        if op.code == IR_SB_PUSH_VAL && op.b == 15 {
            if rt.fn_str_trim_utf16_len < 0 { rt.fn_str_trim_utf16_len = wm_reserve_func(wm, rt.ty_i32_i32); }
            if rt.fn_fast_str_trim < 0 { rt.fn_fast_str_trim = wm_reserve_func(wm, rt.ty_i64_i64); }
        }
        if op.code == IR_INTRINSIC {
            if op.a == INTR_STR_TRIM && rt.fn_fast_str_trim < 0 {
                rt.fn_fast_str_trim = wm_reserve_func(wm, rt.ty_i64_i64);
            } else if op.a == INTR_DECODE_URI && rt.fn_fast_decode_uri < 0 {
                rt.fn_fast_decode_uri = wm_reserve_func(wm, ty_i64_i32_i64);
            } else if op.a == INTR_STR_CTOR && rt.small_int_strs == 0 {
                var ptrs: u8[>..] = [];
                var sbuf: u8[>..] = [];
                for n in 100 {
                    sbuf.clear();
                    format(sbuf, n);
                    let sp = rt_static_str(wm, rt, m, sbuf[..]);
                    ptrs.push((sp & 255) as! u8);
                    ptrs.push(((sp >> 8) & 255) as! u8);
                    ptrs.push(((sp >> 16) & 255) as! u8);
                    ptrs.push(((sp >> 24) & 255) as! u8);
                }
                rt.small_int_strs = rt_align8(rt.data_end);
                wm_add_data(wm, rt.small_int_strs, ptrs[..]);
                rt.data_end = rt.small_int_strs + ptrs.len;
            }
            if op.a == INTR_STR_TRIM || op.a == INTR_STR_HAS_NON_WS || op.a == INTR_STR_TO_LOWER || op.a == INTR_ARR_SORT0 {
                calls[0] += 2;
            } else if op.a == INTR_STR_INDEX_OF_BYTE || op.a == INTR_STR_ENDS_WITH_BYTE {
                calls[1] += 2;
            }
        }
        if op.code == IR_NEW && op.a < news.len { news[op.a] += 1; }
        if op.code == IR_SUPER_CALL && op.a < supers.len { supers[op.a] += 1; }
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
                if rt.fn_batch_append < 0 { rt.fn_batch_append = cg_call_adapter(wm, rt, m, 1, CALL_LINK); }
            } else if op.c == CALL_PUSH {
                if rt.fn_checked_push < 0 {
                    rt.g_push_fn = wm_add_global_i64(wm, true, 0);
                    rt.fn_checked_push = cg_call_adapter(wm, rt, m, 1, CALL_PUSH);
                }
            } else if op.a <= 4 && op.c != CALL_STRINGIFY { calls[op.a] += if looped { 3 } else { 1 }; }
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
    for argc in news.len {
        let params: u8[5] = [WT_I64, WT_I64, WT_I64, WT_I64, WT_I64];
        if argc < supers.len { rt.super_adapters.push(if supers[argc] > 0 { wm_reserve_func(wm, wm_add_type(wm, params[0..argc + 2], p_i64[..])) } else { -1 }); }
        rt.new_adapters.push(if news[argc] > 0 { wm_reserve_func(wm, wm_add_type(wm, params[0..argc + 1], p_i64[..])) } else { -1 });
    }
    if rt.fn_checked_push >= 0 || rt.fn_batch_append >= 0 {
        rt.g_push_offset = wm_add_global_i32(wm, true, 0);
        if rt.g_push_fn < 0 { rt.g_push_fn = wm_add_global_i64(wm, true, 0); }
        rt.fn_get_push = wm_reserve_func(wm, rt.ty_i64_i64);
        if rt.fn_ic_get >= 0 && rt.fn_named_get >= 0 { rt.push_site = rt_align8(rt.data_end); rt.data_end = rt.push_site + IC_ENTRY_SIZE; }
    }
    if ir.guard_stringify { rt.fn_checked_stringify = cg_call_adapter(wm, rt, m, 1, CALL_STRINGIFY); }
    if rt.fn_call_builtin >= 0 {
        rt.fn_call_slow = wm_reserve_func(wm, rt.ty_call);
        var classes: u8[>..] = [];
        builtin_classes(classes);
        rt.bi_class = rt.data_end; rt.data_end += BIC_MASK + 1;
        wm_add_data(wm, rt.bi_class, classes[..]);
    }
    for argc in 5 {
        var adapter: i64 = -1;
        if calls[argc] >= 3 || (argc <= 2 && calls[argc] >= 1) || (argc == 1 && (ir.projections.len > 0 || rt.fn_encode_buffer >= 0)) { adapter = cg_call_adapter(wm, rt, m, argc, 0); }
        rt.call_adapters.push(adapter);
    }

    // The functions of a chunk keep an entry for argument vectors, because
    // the stub that loads the chunk stands in for it.
    var split: bool[>..] = [];
    split.resize(ir.funcs.len, false);
    for chunk in ir.chunks { for i in chunk.last - chunk.first + 1 { split[chunk.first + i] = true; } }
    for fid in ir.funcs.len {
        let arity = if split[fid] { -1 } else { ir_fast_arity(ir, fid) };
        if arity >= 0 && arity < ENTRY_ARITIES {
            let id = wm_reserve_func(wm, rt.ty_entries[arity]);
            rt.js_wasm_funcs.push(id);
            rt.js_table_slots.push(wm_add_table_func(wm, id));
            rt.js_fast_funcs.push(id);
            rt.js_fast_arity.push(arity);
            rt.js_entries.push(rt_entry(ir, fid, arity));
            if (ir.funcs[fid].flags & FN_CONSTRUCTOR) != 0 { rt.class_entries = true; }
            if ir.funcs[fid].derived_this >= 0 { rt.derived_entries = true; }
            continue;
        }
        rt.js_entries.push(0);
        let fidx = wm_reserve_func(wm, rt.ty_js_fn);
        let slot = wm_add_table_func(wm, fidx);
        rt.js_wasm_funcs.push(fidx);
        rt.js_table_slots.push(slot);
        let fk = if direct[fid] && (ir.funcs[fid].flags & FN_CONSTRUCTOR) == 0 { ir_fast_arity(ir, fid) } else { -1 };
        if fk >= 0 {
            let ff = wm_reserve_func(wm, rt.ty_entries[fk]);
            rt.js_fast_funcs.push(ff);
            rt.js_fast_arity.push(fk);
        } else {
            rt.js_fast_funcs.push(-1);
            rt.js_fast_arity.push(-1);
        }
    }
    if rt.fn_new_shaped >= 0 { cg_shape_roots(wm, rt, ir); }
    rt.js_hinted.append(direct[..]);
    call_targets(rt, ir, m.atoms.len);

    var chunk_sources: WasmDataSeg[>..] = [];
    cg_function_sources(wm, rt, m, ir, chunk_sources);

    // Generic entries can share frame bookkeeping. Keep the prologue
    // inline on direct calls and for sites with special caller semantics.
    if ir.funcs.len > 2 {
        rt.fn_trace_enter = wm_reserve_func(wm, ty_i32_void);
        var trace: u8[>..] = [];
        cg_trace_enter(trace, wm, rt, m, -1, false, 0, 1);
        wm_set_func_body(wm, rt.fn_trace_enter, 1, 0, 0, trace[..]);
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
    rt.dates = rt.intl_globals || (ir.needs & NEED_DATE) != 0;
    rt.date_now = rt.dates || (ir.needs & NEED_DATE_NOW) != 0;
    rt.locale_methods = (ir.needs & NEED_LOCALE_METHODS) != 0;
    rt.promises = (ir.needs & NEED_PROMISES) != 0;
    if (ir.needs & NEED_UNICODE) == 0 { cg_unused_services(wm, rt.fn_unicode_lookup, rt.fn_case_context); }
    else {
        let normalize = (ir.needs & NEED_NORMALIZE) != 0;
        emit_unicode_tables(wm, rt, m, normalize);
        if !normalize { cg_unused_services(wm, rt.fn_uc_compose, rt.fn_normalize); }
    }
    emit_rt_uri(wm, rt, m);
    emit_text_marks(wm, rt);
    emit_text_seek(wm, rt);
    emit_text_units(wm, rt);
    emit_text_at(wm, rt);
    emit_rt_utf16_at(wm, rt);
    emit_rt_encode_point(wm, rt);
    emit_rt_str_concat(wm, rt);
    if rt.fn_str_append >= 0 { emit_rt_str_append(wm, rt, m); }
    emit_rt_str_eq(wm, rt);
    emit_rt_str_cmp(wm, rt);
    emit_ascii(wm, rt);
    emit_latin_case(wm, rt);
    emit_ascii_chars(wm, rt);
    emit_str_offset(wm, rt);
    emit_rt_str_slice(wm, rt, m);
    emit_rt_str_index_of(wm, rt);
    emit_fast_str_helpers(wm, rt, m);
    emit_sb_helpers(wm, rt, m);
    emit_rt_new_obj(wm, rt);
    emit_rt_typed_length(wm, rt);
    emit_rt_prop_bucket(wm, rt);
    if rt.fn_active_function >= 0 { emit_rt_active_function(wm, rt, m); }
    emit_rt_prop_def_raw(wm, rt, m);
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
    emit_rt_arr_room(wm, rt);
    emit_rt_arr_set(wm, rt);
    emit_rt_arr_push(wm, rt);
    emit_rt_arr_slice(wm, rt);
    emit_array_source(wm, rt, m);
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
    emit_rt_prototype_get(wm, rt, m);
    emit_rt_new(wm, rt, m);
    emit_rt_new_spread(wm, rt);
    for argc in rt.new_adapters.len { emit_new_adapter(wm, rt, m, argc, false); }
    for argc in rt.super_adapters.len { emit_new_adapter(wm, rt, m, argc, true); }
    emit_rt_class_init(wm, rt, m);
    emit_rt_globals(wm, rt, m);
    emit_rt_bigint(wm, rt, m);

    if json {
        emit_rt_json_stringify(wm, rt, m);
        emit_rt_json_parse(wm, rt, m);
        if rt.fn_json_parse_try >= 0 {
            // Non-throwing cold fallback wrapper for scalarized `try { JSON.parse(raw) } catch`.
            // params: 0=raw(i64), 1=use_tmp(i32), 2=silent(i32) -> parsed JSVal or JS_HOLE (exception in g_try_exn).
            // i32 locals: 3=sp, 4=prev_silent, 5=S0, 6=S1, 7=S2, 8=S3
            // i64 locals: 9=T0, 10=T1, 11=T2, 12=T3; f64 local: 13=F0
            var jb: u8[>..] = [];
            w_global_get(jb, rt.g_arg_sp); w_local_set(jb, 3);
            if rt.g_catch_silent >= 0 {
                w_global_get(jb, rt.g_catch_silent); w_local_set(jb, 4);
                w_local_get(jb, 2);
                if rt.g_intrinsic_dirty >= 0 {
                    w_global_get(jb, rt.g_intrinsic_dirty); w_i32_eqz(jb); w_i32_and(jb);
                }
                w_global_set(jb, rt.g_catch_silent);
            }
            w_block(jb, WT_I64);
                w_try_table_catch(jb, WT_VOID, rt.tag_js_exn, 0);
                    w_local_get(jb, 1);
                    w_if(jb, WT_I64);
                        w_local_get(jb, 0);
                        cg_emit_intrinsic(jb, wm, rt, m, IrOp { code: IR_INTRINSIC, a: INTR_JSON_PARSE, b: 1 }, 9, 10, 11, 12, 5, 6, 7, 8, 13);
                    w_else(jb);
                        w_local_get(jb, 0);
                        cg_emit_intrinsic(jb, wm, rt, m, IrOp { code: IR_INTRINSIC, a: INTR_JSON_PARSE, b: 0 }, 9, 10, 11, 12, 5, 6, 7, 8, 13);
                    w_end(jb);
                    w_local_set(jb, 10);
                    if rt.g_catch_silent >= 0 { w_local_get(jb, 4); w_global_set(jb, rt.g_catch_silent); }
                    w_local_get(jb, 10); w_return(jb);
                w_end(jb);
                w_unreachable(jb);
            w_end(jb);
            w_global_set(jb, rt.g_try_exn);
            if rt.g_run_dirty >= 0 { w_i32_const(jb, 1); w_global_set(jb, rt.g_run_dirty); }
            if rt.g_tmp_arena_on >= 0 { w_i32_const(jb, 0); w_global_set(jb, rt.g_tmp_arena_on); }
            w_local_get(jb, 3); w_global_set(jb, rt.g_arg_sp);
            if rt.g_catch_silent >= 0 { w_local_get(jb, 4); w_global_set(jb, rt.g_catch_silent); }
            w_i64_const(jb, JS_HOLE);
            wm_set_func_body(wm, rt.fn_json_parse_try, 6, 4, 1, jb[..]);
        }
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
            emit_rx_match(wm, rt);
            emit_rx_split(wm, rt);
            emit_rt_regex_new(wm, rt, m);
            emit_rt_regex_exec(wm, rt, m);
            emit_rx_compile(wm, rt, m);
            emit_rx_property(wm, rt, m);
            emit_rx_member(wm, rt);
            emit_rx_case(wm, rt);
            emit_rx_atom(wm, rt);
            emit_rx_set(wm, rt);
            emit_rx_members(wm, rt);
            emit_rx_first(wm, rt);
            emit_rx_run(wm, rt, m);
            emit_rx_find(wm, rt);
            rx_emit_matchers(wm, rt, m);
            emit_rx_native(wm, rt);
            emit_regex_literal(wm, rt, m);
            emit_rx_step(wm, rt, m);
            emit_rx_record(wm, rt);
            emit_rx_replace(wm, rt, m);
        } else {
            cg_unused_services(wm, rt.fn_regex_escape, rt.fn_rx_split);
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
    emit_named_intrinsic(wm, rt);
    emit_lazy_functions(wm, rt, m);
    emit_rt_init_realm(wm, rt, m);
    if rt.intl_globals {
        emit_calendar(wm, rt, m);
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
        cg_unused_services(wm, rt.fn_zone_table, rt.fn_cal_decode);
    }
    if rt.dates { emit_rt_date(wm, rt, m); }
    else { cg_unused_services(wm, rt.fn_date_parse, rt.fn_date); }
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
    // Reserve one contiguous 16-byte-aligned IC table for cached property reads.
    var ic_cap: i64 = 0;
    for fid in ir.funcs.len {
        let fn_ir = ir.funcs[fid];
        for i in fn_ir.ops_len {
            let op = ir.ops[fn_ir.ops_start + i];
            if op.code == IR_PROP_GET && op.b >= 0 && op.c == 0 && op.a < PRIVATE_KEY && op.a != ATOM_LENGTH {
                let key = model_atom_bytes(m, op.a);
                if key.len > 0 && (key[0] < '0' || key[0] > '9') { ic_cap += 2; }
            }
            if op.code == IR_PROP_SET && rt.fn_set_cached >= 0 && op.a < PRIVATE_KEY { ic_cap += 4; }
            if rt.fn_set_cached >= 0 && op.code == IR_DEF_PROP && (op.b == 2 || op.a >= PRIVATE_KEY) { ic_cap += 2; }
            if (op.code == IR_PROP_GET || op.code == IR_PROP_SET) && op.a >= PRIVATE_KEY { ic_cap += 1; }
            if op.code == IR_METHOD_IS { ic_cap += 2; }
        }
    }
    for op in ir.ops { if op.code == IR_ELEM_SET { ic_cap += 2; break; } }
    if ic_cap > 0 {
        rt.ic_base = rt_align8(rt.data_end);
        rt.ic_bytes = ic_cap * IC_ENTRY_SIZE;
        rt.data_end = rt.ic_base + rt.ic_bytes;
    }
    // 8. Emit all compiled JavaScript functions (fast-entry + generic wrapper when eligible).
    for fid in ir.funcs.len {
        if rt.js_fast_funcs[fid] >= 0 {
            let fk = rt.js_fast_arity[fid];
            cg_emit_func_body(wm, rt, m, ir, fid, true, fk);
            if rt.js_entries[fid] == 0 { cg_emit_fast_stub(wm, rt, fid, fk); }
        } else {
            cg_emit_func_body(wm, rt, m, ir, fid, false, 0);
        }
    }

    // 9. Emit `_start` last (after all static string data segments are placed!).
    if embedded { emit_embedded(wm, rt, m, ir, ty_void_i64); }
    emit_tail_call(wm, rt, m);
    emit_private_names(wm, rt, m);
    emit_prop_get(wm, rt);
    // Include program literals in the immutable key range.
    emit_rt_record(wm, rt);
    emit_copy_record(wm, rt);
    emit_assign_record(wm, rt);
    emit_shapes(wm, rt);
    emit_rt_prop_find_own(wm, rt, m);
    var load_error: i64 = 0;
    if loader >= 0 { load_error = TAG_STR | rt_static_str(wm, rt, m, "Module chunk was not loaded"); }
    cg_emit_start(wm, rt, m, ir, embedded);
    if wm.unread > 0 { model_error(m, 0, 0, "a handler in the runtime can't restore the depth of calls"); }
    emit_gc(wm, rt);
    emit_lazy_table(wm, rt);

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
