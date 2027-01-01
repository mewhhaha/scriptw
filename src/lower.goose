// AST -> Spec/Lowering IR compiler.
import std;
import model;
import ast;
import resolve;
import ir;

struct CtrlTarget {
    label_atom: i64 = -1,    // -1 for unlabeled loop/switch
    break_depth: i64 = 0,    // ctrl_depth of outer break block
    cont_depth: i64 = -1,    // ctrl_depth of continue block (-1 for switch/labeled non-loop)
    is_loop: bool = false,
}

struct FinallyJump {
    code: i64,
    previous: i64,
}

struct FinallyFrame {
    kind_local: i64 = -1,
    val_local: i64 = -1,
    exit_depth: i64 = 0,     // ctrl_depth of block exiting into finally
    ctrl_base: i64 = 0,      // ctrls.len when entering try
    continue_depth: i64 = -1, // continue in this for-of stays inside its iterator
    jumps: i64 = -1,          // head of the break/continue codes written to kind_local
}

struct LowerCtx {
    completion: i64 = -1,
    resource_stack: i64 = -1,
    func_id: i64 = 0,
    is_strict: bool = false,
    is_async: bool = false,
    is_async_gen: bool = false,
    next_local: i64 = 0,
    ctrl_depth: i64 = 0,
    super_this_uv: i64 = -1,
    home_uv: i64 = -1,
    target_uv: i64 = -1,
    super_ctor: bool = false,
    this_cell: i64 = -1,
    this_local: i64 = -1,       // local holding `this` if mutated by super()
    cur_class_id: i64 = -1,
}

root struct Lowerer {
    record_epoch: i64 = 0,
    record_seen: i64[>..] = [],
    ctrls: CtrlTarget[>..<] = [],
    fins: FinallyFrame[>..<] = [],
    // Queued AST functions to lower after current function finishes (avoids interleaving ops!).
    pending_funcs: i64[>..] = [],
    func_lowered: bool[>..] = [],
    // For each AST class: super_ctor local in enclosing scope, plus ctor IrFunc ID.
    // Scratch for jump target recording across finally.
    fin_jumps: FinallyJump[>..] = [],
    // Track whether global `print` or `console` was ever declared/assigned so we know when direct fast path is safe.
    print_shadowed: bool = false,
    console_shadowed: bool = false,
    // First statement in the label chain for the next loop or switch.
    pending_label: i64 = -1,
    // Current class super expression / instance fields for constructor lowering.
    decorator_slots: i64[>..<] = [],
    class_has_super: bool[>..] = [],
    class_parent: i64[>..] = [],
    class_ctor: i64[>..] = [], // binding ID -> constructor of the class it names
    func_owner_class: i64[>..] = [],
    // Direct-call specialization hint: binding ID -> IrFunc ID (>0 if uniquely bound to one function decl).
    binding_to_fid: i64[>..] = [],
    record_binding: bool[>..] = [],
}

fn low_alloc_temp(ctx: LowerCtx&) -> i64 {
    let slot = ctx.next_local;
    ctx.next_local += 1;
    return slot;
}

fn low_emit_binding_get(ir: IrModule&, r: const Res&, bid: i64, upval: i64) {
    let b = r.bindings[bid];
    if b.kind == BK_IMPORT {
        ir_emit(ir, IR_MODULE_GET, b.import_unit, if b.import_name == -2 { 2 } else { 0 }, 0);
        if b.import_name >= 0 { ir_emit(ir, IR_PROP_GET, b.import_name, 0, 0); }
        return;
    }
    if b.is_global {
        ir_emit(ir, IR_GLOBAL_GET, b.atom, 0, 0);
        return;
    }
    if upval >= 0 {
        ir_emit(ir, IR_UPVAL_GET, upval, 0, 0);
    } else if b.captured {
        ir_emit(ir, IR_CELL_GET, b.slot, 0, 0);
    } else {
        ir_emit(ir, IR_LOCAL_GET, b.slot, 0, 0);
    }
    if b.is_tdz {
        ir_emit(ir, IR_CHECK_TDZ, 0, 0, 0);
    }
}

// Simple assignment does not read the previous value. Check the binding
// after evaluating the RHS, before writing or reporting a const error.
fn low_check_write(ir: IrModule&, r: const Res&, bid: i64, upval: i64) {
    if r.bindings[bid].is_tdz {
        low_emit_binding_get(ir, r, bid, upval);
        ir_emit(ir, IR_POP, 0, 0, 0);
    }
}

fn low_emit_binding_set(ir: IrModule&, m: Model&, r: const Res&, bid: i64, upval: i64, is_init: bool, is_strict: bool) {
    let b = r.bindings[bid];
    if b.eval_decl {
        if b.eval_target < 0 { ir_emit(ir, IR_GLOBAL_SET, b.atom, 0, 0); }
        else if r.bindings[b.eval_target].kind == BK_EVAL_ENV {
            ir_emit(ir, IR_UPVAL_GET, b.eval_upval, 0, 0);
            ir_emit(ir, IR_SWAP, 0, 0, 0);
            ir_emit(ir, IR_PROP_SET, b.atom, 0, 1);
            ir_emit(ir, IR_POP, 0, 0, 0);
        } else if r.bindings[b.eval_target].is_global { ir_emit(ir, IR_GLOBAL_SET, b.atom, 0, 0); }
        else { ir_emit(ir, IR_UPVAL_SET, b.eval_upval, 0, 0); }
        return;
    }
    if !is_init && b.is_const {
        ir_emit(ir, IR_POP, 0, 0, 0);
        if b.kind == BK_SELF && !is_strict { return; }
        let msg = model_intern(m, "Assignment to constant variable");
        ir_emit(ir, IR_THROW_ERR, msg, 1, 0);
        return;
    }
    if b.is_global {
        ir_emit(ir, IR_GLOBAL_SET, b.atom, if b.script_lexical && is_init { 2 } else if is_strict { 1 } else { 0 }, 0);
        return;
    }
    if upval >= 0 {
        ir_emit(ir, IR_UPVAL_SET, upval, 0, 0);
    } else if b.captured {
        ir_emit(ir, IR_CELL_SET, b.slot, 0, 0);
    } else {
        ir_emit(ir, IR_LOCAL_SET, b.slot, 0, 0);
    }
}

// Resolve once before evaluating a right-hand side. Reuse the selected
// receiver for the write or as this for a call on an object binding.
fn low_with_receiver(ir: IrModule&, r: const Res&, ctx: LowerCtx&, path: WithPath, atom: i64) -> i64 {
    if path.len == 0 { return -1; }
    let base = low_alloc_temp(ctx);
    ir_emit(ir, IR_BLOCK, 0, 0, 0);
    for j in path.len {
        let item = r.with_refs[path.start + j];
        low_emit_binding_get(ir, r, item.binding, item.upval);
        ir_emit(ir, IR_LOCAL_TEE, base, 0, 0);
        ir_emit(ir, IR_WITH_HAS, atom, 0, 0);
        ir_emit(ir, IR_BR_IF, 0, 0, 0);
    }
    ir_emit(ir, IR_UNDEF, 0, 0, 0);
    ir_emit(ir, IR_LOCAL_SET, base, 0, 0);
    ir_emit(ir, IR_END, 0, 0, 0);
    return base;
}

fn low_ident_read(ir: IrModule&, r: const Res&, eid: i64, atom: i64, base: i64, mode: i64) {
    if base >= 0 {
        ir_emit(ir, IR_LOCAL_GET, base, 0, 0);
        ir_emit(ir, IR_IS_UNDEF, 0, 0, 0);
        ir_emit(ir, IR_IF_VAL, 0, 0, 0);
    }
    let bid = r.expr_binding[eid];
    if mode == UOP_DELETE {
        if bid < 0 { ir_emit(ir, IR_GLOBAL_DEL, atom, 0, 0); }
        else { ir_emit(ir, IR_BOOL, 0, 0, 0); }
    } else if mode == UOP_TYPEOF && bid < 0 {
        ir_emit(ir, IR_GLOBAL_TYPEOF, atom, 0, 0);
    } else {
        if bid >= 0 { low_emit_binding_get(ir, r, bid, r.expr_upval[eid]); }
        else if atom == ATOM_UNDEFINED { ir_emit(ir, IR_UNDEF, 0, 0, 0); }
        else if atom == ATOM_NAN { ir_emit_num(ir, 0.0 / 0.0); }
        else if atom == ATOM_INFINITY { ir_emit_num(ir, 1.0 / 0.0); }
        else { ir_emit(ir, IR_GLOBAL_GET, atom, 0, 0); }
        if mode == UOP_TYPEOF { ir_emit(ir, IR_TYPEOF, 0, 0, 0); }
    }
    if base >= 0 {
        ir_emit(ir, IR_ELSE, 0, 0, 0);
        ir_emit(ir, IR_LOCAL_GET, base, 0, 0);
        ir_emit(ir, if mode == UOP_DELETE { IR_PROP_DEL } else { IR_PROP_GET }, atom, 0, 1);
        if mode == UOP_TYPEOF { ir_emit(ir, IR_TYPEOF, 0, 0, 0); }
        ir_emit(ir, IR_END, 0, 0, 0);
    }
}

fn low_ident_write(ir: IrModule&, m: Model&, r: const Res&, ctx: LowerCtx&, atom: i64, bid: i64, up: i64, base: i64, init: bool, check: bool) {
    var value: i64 = -1;
    if base >= 0 {
        value = low_alloc_temp(ctx);
        ir_emit(ir, IR_LOCAL_SET, value, 0, 0);
        ir_emit(ir, IR_LOCAL_GET, base, 0, 0);
        ir_emit(ir, IR_IS_UNDEF, 0, 0, 0);
        ir_emit(ir, IR_IF, 0, 0, 0);
        ir_emit(ir, IR_LOCAL_GET, value, 0, 0);
    }
    if bid >= 0 {
        if check { low_check_write(ir, r, bid, up); }
        low_emit_binding_set(ir, m, r, bid, up, init, ctx.is_strict);
    } else { ir_emit(ir, IR_GLOBAL_SET, atom, if ctx.is_strict { 1 } else { 0 }, 0); }
    if base >= 0 {
        ir_emit(ir, IR_ELSE, 0, 0, 0);
        ir_emit(ir, IR_LOCAL_GET, base, 0, 0);
        ir_emit(ir, IR_LOCAL_GET, value, 0, 0);
        ir_emit(ir, IR_PROP_SET, atom, if ctx.is_strict { 1 } else { 0 }, 1);
        ir_emit(ir, IR_POP, 0, 0, 0);
        ir_emit(ir, IR_END, 0, 0, 0);
    }
}

// A private key denotes a number that a class evaluation drew, never a JS
// property name. Bit zero selects a captured variable instead of a local one.
fn low_private_key(r: const Res&, bid: i64, upval: i64) -> i64 {
    let offset = bid - r.bindings[bid].private_base;
    let key = PRIVATE_KEY | (offset << 33) | (if r.bindings[bid].private_method { PRIVATE_METHOD_REF } else { 0 });
    if upval >= 0 { return key | (upval << 1) | 1; }
    return key | (r.bindings[bid].slot << 1);
}

fn low_private_ref(r: const Res&, eid: i64) -> i64 {
    return low_private_key(r, r.expr_binding[eid], r.expr_upval[eid]);
}

fn low_private_decl(r: const Res&, index: i64, fid: i64) -> i64 {
    let bid = r.private_binding[index];
    let f = r.funcs[fid];
    for i in f.upval_len {
        if r.upvals[f.upval_start + i].binding_id == r.bindings[bid].private_base { return low_private_key(r, bid, i); }
    }
    return low_private_key(r, bid, -1);
}

fn low_class_cell(ir: IrModule&, r: const Res&, bid: i64) {
    ir_emit(ir, IR_TDZ_VAL, 0, 0, 0);
    if r.bindings[bid].captured { ir_emit(ir, IR_CELL_NEW, 0, 0, 0); }
    ir_emit(ir, IR_LOCAL_SET, r.bindings[bid].slot, 0, 0);
}

// Emit jump (break or continue) respecting any enclosing `finally` blocks!
fn low_emit_jump(lc: Lowerer&, ir: IrModule&, ctx: LowerCtx&, is_break: bool, label_atom: i64) {
    var target_idx: i64 = -1;
    var i = lc.ctrls.len - 1;
    while i >= 0 {
        let c = lc.ctrls[i];
        if label_atom >= 0 {
            if c.label_atom == label_atom {
                target_idx = i;
                break;
            }
        } else {
            if is_break {
                if c.label_atom < 0 { target_idx = i; break; }
            } else {
                if c.is_loop && c.cont_depth >= 0 { target_idx = i; break; }
            }
        }
        i -= 1;
    }
    if target_idx < 0 { return; }
    low_branch_to(lc, ir, ctx, target_idx, is_break);
}

fn low_branch_to(lc: Lowerer&, ir: IrModule&, ctx: LowerCtx&, target_idx: i64, is_break: bool) {
    let tgt = lc.ctrls[target_idx];
    let target_depth = if is_break { tgt.break_depth } else { tgt.cont_depth };
    // Check if an active finally block sits between us and target_idx.
    if lc.fins.len > 0 {
        let f = lc.fins[lc.fins.len - 1];
        if target_idx < f.ctrl_base && (is_break || target_depth != f.continue_depth) {
            // Encode jump target index: 10 + target_idx*2 + (is_break ? 0 : 1).
            let code = 10 + target_idx * 2 + (if is_break { 0 } else { 1 });
            // A nested cleanup can resume into this frame while it is
            // still being lowered. Record only transfers that cross it.
            var jump = f.jumps;
            while jump >= 0 && lc.fin_jumps[jump].code != code {
                jump = lc.fin_jumps[jump].previous;
            }
            if jump < 0 {
                lc.fins[lc.fins.len-1].jumps = lc.fin_jumps.len;
                lc.fin_jumps.push(FinallyJump { code: code, previous: f.jumps });
            }
            ir_emit_num(ir, code);
            ir_emit(ir, IR_LOCAL_SET, f.kind_local, 0, 0);
            ir_emit(ir, IR_BR, ctx.ctrl_depth - f.exit_depth, 0, 0);
            return;
        }
    }
    ir_emit(ir, IR_BR, ctx.ctrl_depth - target_depth, 0, 0);
}

// Re-dispatch through any enclosing finally or iterator cleanup.
fn low_resume_completion(lc: Lowerer&, ir: IrModule&, ctx: LowerCtx&, frame: FinallyFrame) {
    let fin_kind = frame.kind_local;
    let fin_val = frame.val_local;
    // kind == 1 -> return fin_val
    ir_emit(ir, IR_LOCAL_GET, fin_kind, 0, 0);
    ir_emit_num(ir, 1.0);
    ir_emit(ir, IR_SEQ, 0, 0, 0);
    ir_emit(ir, IR_TO_BOOL, 0, 0, 0);
    ir_emit(ir, IR_IF, 0, 0, 0);
    ctx.ctrl_depth += 1;
    ir_emit(ir, IR_LOCAL_GET, fin_val, 0, 0);
    low_emit_return(lc, ir, ctx);
    ir_emit(ir, IR_END, 0, 0, 0);
    ctx.ctrl_depth -= 1;

    // kind == 2 -> rethrow fin_val
    ir_emit(ir, IR_LOCAL_GET, fin_kind, 0, 0);
    ir_emit_num(ir, 2.0);
    ir_emit(ir, IR_SEQ, 0, 0, 0);
    ir_emit(ir, IR_TO_BOOL, 0, 0, 0);
    ir_emit(ir, IR_IF, 0, 0, 0);
    ctx.ctrl_depth += 1;
    ir_emit(ir, IR_LOCAL_GET, fin_val, 0, 0);
    ir_emit(ir, IR_THROW, 0, 0, 0);
    ir_emit(ir, IR_END, 0, 0, 0);
    ctx.ctrl_depth -= 1;

    // Emitting every enclosing target would create impossible exits
    // from otherwise self-contained switch cases. Snapshot the node
    // before low_branch_to can append a jump for an outer cleanup.
    var jump = frame.jumps;
    while jump >= 0 {
        let entry = lc.fin_jumps[jump];
        ir_emit(ir, IR_LOCAL_GET, fin_kind, 0, 0);
        ir_emit_num(ir, entry.code);
        ir_emit(ir, IR_SEQ, 0, 0, 0);
        ir_emit(ir, IR_TO_BOOL, 0, 0, 0);
        ir_emit(ir, IR_IF, 0, 0, 0);
        ctx.ctrl_depth += 1;
        low_branch_to(lc, ir, ctx, (entry.code-10)/2, (entry.code & 1) == 0);
        ir_emit(ir, IR_END, 0, 0, 0);
        ctx.ctrl_depth -= 1;
        jump = entry.previous;
    }
}

fn low_emit_return(lc: Lowerer&, ir: IrModule&, ctx: LowerCtx&) {
    // Assumes return JSVal is on top of stack.
    if lc.fins.len > 0 {
        let f = lc.fins[lc.fins.len - 1];
        ir_emit(ir, IR_LOCAL_SET, f.val_local, 0, 0);
        ir_emit_num(ir, 1.0);
        ir_emit(ir, IR_LOCAL_SET, f.kind_local, 0, 0);
        ir_emit(ir, IR_BR, ctx.ctrl_depth - f.exit_depth, 0, 0);
        return;
    }
    ir_emit(ir, IR_RETURN, 0, 0, 0);
}

// IteratorClose suppresses failures from return() when the original
// completion was a throw. On other exits it validates the return value.
fn low_iterator_close(m: Model&, ir: IrModule&, ctx: LowerCtx&, source: i64, throwing: bool, is_async: bool) {
    let method = low_alloc_temp(ctx);
    if throwing {
        ir_emit(ir, IR_TRY_BEGIN, method, 0, 0);
        ctx.ctrl_depth += 3;
    }
    ir_emit(ir, IR_LOCAL_GET, source, 0, 0);
    ir_emit(ir, IR_PROP_GET, model_intern(m, "return"), 0, 0);
    ir_emit(ir, IR_LOCAL_TEE, method, 0, 0);
    ir_emit(ir, IR_IS_NULLISH, 0, 0, 0);
    ir_emit(ir, IR_IF, 0, 0, 0);
    ir_emit(ir, IR_ELSE, 0, 0, 0);
    ir_emit(ir, IR_LOCAL_GET, method, 0, 0);
    ir_emit(ir, IR_LOCAL_GET, source, 0, 0);
    ir_emit(ir, IR_CALL, 0, 0, 0);
    if is_async { low_await(ir, ctx); }
    if !throwing { ir_emit(ir, IR_REQUIRE_OBJECT, 0, 0, 0); }
    ir_emit(ir, IR_POP, 0, 0, 0);
    ir_emit(ir, IR_END, 0, 0, 0);
    if throwing {
        ir_emit(ir, IR_TRY_CATCH, 0, 0, 0);
        ir_emit(ir, IR_TRY_END, 0, 0, 0);
        ctx.ctrl_depth -= 3;
    }
}

// Await suspends an async generator without completing its current
// iterator request. Rejections throw at the original await site.
fn low_await(ir: IrModule&, ctx: const LowerCtx&) {
    if !ctx.is_async_gen && !ctx.is_async { ir_emit(ir, IR_AWAIT, 0, 0, 0); return; }
    ir_emit(ir, IR_YIELD, 2, 0, 0);
    ir_emit(ir, IR_RESUME_KIND, 2, 0, 0);
    ir_emit(ir, IR_IF, 0, 0, 0);
    ir_emit(ir, IR_RESUME_VALUE, 0, 0, 0);
    ir_emit(ir, IR_THROW, 0, 0, 0);
    ir_emit(ir, IR_END, 0, 0, 0);
    ir_emit(ir, IR_RESUME_VALUE, 0, 0, 0);
}

// yield* caches next once, but reads throw and return on each abrupt
// resumption. Non-final results are observable objects, forwarded intact.
fn low_delegate(lc: Lowerer&, m: Model&, ir: IrModule&, ctx: LowerCtx&) {
    let source = low_alloc_temp(ctx);
    let next = low_alloc_temp(ctx);
    let method = low_alloc_temp(ctx);
    let arg = low_alloc_temp(ctx);
    let step = low_alloc_temp(ctx);
    let returning = low_alloc_temp(ctx);
    ir_emit(ir, IR_GET_ITERATOR, if ctx.is_async_gen { 1 } else { 0 }, 0, 0);
    ir_emit(ir, IR_LOCAL_TEE, source, 0, 0);
    ir_emit(ir, IR_PROP_GET, ATOM_NEXT, 0, 0);
    ir_emit(ir, IR_LOCAL_TEE, next, 0, 0);
    ir_emit(ir, IR_LOCAL_SET, method, 0, 0);
    ir_emit(ir, IR_UNDEF, 0, 0, 0);
    ir_emit(ir, IR_LOCAL_SET, arg, 0, 0);
    ir_emit(ir, IR_BOOL, 0, 0, 0);
    ir_emit(ir, IR_LOCAL_SET, returning, 0, 0);
    ir_emit(ir, IR_BLOCK, 0, 0, 0);
    ir_emit(ir, IR_LOOP, 0, 0, 0);
    ctx.ctrl_depth += 2;
    ir_emit(ir, IR_LOCAL_GET, method, 0, 0);
    ir_emit(ir, IR_LOCAL_GET, source, 0, 0);
    ir_emit(ir, IR_LOCAL_GET, arg, 0, 0);
    ir_emit(ir, IR_CALL, 1, 0, 0);
    if ctx.is_async_gen { low_await(ir, ctx); }
    ir_emit(ir, IR_REQUIRE_OBJECT, 0, 0, 0);
    ir_emit(ir, IR_LOCAL_TEE, step, 0, 0);
    ir_emit(ir, IR_PROP_GET, ATOM_DONE, 0, 0);
    ir_emit(ir, IR_TO_BOOL, 0, 0, 0);
    ir_emit(ir, IR_BR_IF, 1, 0, 0);
    ir_emit(ir, IR_LOCAL_GET, step, 0, 0);
    if ctx.is_async_gen {
        ir_emit(ir, IR_PROP_GET, ATOM_VALUE, 0, 0);
        // Await the delegate result, not a second time on its value.
        ir_emit(ir, IR_YIELD, 0, 0, 0);
    } else { ir_emit(ir, IR_YIELD, 1, 0, 0); }
    ir_emit(ir, IR_RESUME_VALUE, 0, 0, 0);
    ir_emit(ir, IR_LOCAL_SET, arg, 0, 0);
    ir_emit(ir, IR_LOCAL_GET, next, 0, 0);
    ir_emit(ir, IR_LOCAL_SET, method, 0, 0);
    ir_emit(ir, IR_BOOL, 0, 0, 0);
    ir_emit(ir, IR_LOCAL_SET, returning, 0, 0);
    for k in 2 {
        ir_emit(ir, IR_RESUME_KIND, k + 1, 0, 0);
        ir_emit(ir, IR_IF, 0, 0, 0);
        if k == 0 {
            ir_emit(ir, IR_BOOL, 1, 0, 0);
            ir_emit(ir, IR_LOCAL_SET, returning, 0, 0);
        }
        ir_emit(ir, IR_LOCAL_GET, source, 0, 0);
        let key = if k == 0 { model_intern(m, "return") } else { model_intern(m, "throw") };
        ir_emit(ir, IR_PROP_GET, key, 0, 0);
        ir_emit(ir, IR_LOCAL_TEE, method, 0, 0);
        ir_emit(ir, IR_IS_NULLISH, 0, 0, 0);
        ir_emit(ir, IR_IF, 0, 0, 0);
        ctx.ctrl_depth += 2;
        if k == 0 {
            ir_emit(ir, IR_LOCAL_GET, arg, 0, 0);
            if ctx.is_async_gen { low_await(ir, ctx); }
            low_emit_return(lc, ir, ctx);
        } else {
            low_iterator_close(m, ir, ctx, source, false, ctx.is_async_gen);
            ir_emit(ir, IR_THROW_ERR, model_intern(m, "Iterator has no throw method"), 1, 0);
        }
        ctx.ctrl_depth -= 2;
        ir_emit(ir, IR_END, 0, 0, 0);
        ir_emit(ir, IR_END, 0, 0, 0);
    }
    ir_emit(ir, IR_BR, 0, 0, 0);
    ir_emit(ir, IR_END, 0, 0, 0);
    ir_emit(ir, IR_END, 0, 0, 0);
    ctx.ctrl_depth -= 2;

    ir_emit(ir, IR_LOCAL_GET, step, 0, 0);
    ir_emit(ir, IR_PROP_GET, ATOM_VALUE, 0, 0);
    ir_emit(ir, IR_LOCAL_SET, arg, 0, 0);
    ir_emit(ir, IR_LOCAL_GET, returning, 0, 0);
    ir_emit(ir, IR_TO_BOOL, 0, 0, 0);
    ir_emit(ir, IR_IF, 0, 0, 0);
    ctx.ctrl_depth += 1;
    ir_emit(ir, IR_LOCAL_GET, arg, 0, 0);
    low_emit_return(lc, ir, ctx);
    ctx.ctrl_depth -= 1;
    ir_emit(ir, IR_END, 0, 0, 0);
    ir_emit(ir, IR_LOCAL_GET, arg, 0, 0);
}

// Mark the iterator done before next(), done or value can throw. Only
// exceptions from binding/assignment after a successful step require close.
// An elision must not read the value, which only matters for other iterators.
fn low_pattern_step(ir: IrModule&, source: i64, next: i64, done: i64, step: i64, value: i64, plain: i64, elision: bool) {
    ir_emit(ir, IR_BOOL, 1, 0, 0);
    ir_emit(ir, IR_LOCAL_SET, done, 0, 0);
    ir_emit(ir, IR_LOCAL_GET, next, 0, 0);
    ir_emit(ir, IR_LOCAL_GET, source, 0, 0);
    if elision {
        ir_emit(ir, IR_CALL, 0, 0, 0);
        ir_emit(ir, IR_REQUIRE_OBJECT, 0, 0, 0);
        ir_emit(ir, IR_LOCAL_TEE, step, 0, 0);
        ir_emit(ir, IR_PROP_GET, ATOM_DONE, 0, 0);
        ir_emit(ir, IR_TO_BOOL, 0, 0, 0);
        ir_emit(ir, IR_IF, 0, 0, 0);
    } else {
        ir_emit(ir, IR_ITER_STEP, value, plain, 0);
        ir_emit(ir, IR_IF, 0, 0, 0);
        ir_emit(ir, IR_UNDEF, 0, 0, 0);
        ir_emit(ir, IR_LOCAL_SET, value, 0, 0);
    }
    ir_emit(ir, IR_ELSE, 0, 0, 0);
    ir_emit(ir, IR_BOOL, 0, 0, 0);
    ir_emit(ir, IR_LOCAL_SET, done, 0, 0);
    ir_emit(ir, IR_END, 0, 0, 0);
}

// Destructuring evaluates the assignment reference before fetching its
// value. Keep the receiver and optional key below the value on the stack.
// Nested patterns prepare their own references when their turn arrives.
recursive fn low_pattern_reference(lc: Lowerer&, m: Model&, a: const Ast&, r: const Res&, ir: IrModule&, ctx: LowerCtx&, pid: i64) -> i64 {
    if pid < 0 { return -1; }
    let pat = a.pats[pid];
    let id = if pat.kind == PAT_ASSIGN || pat.kind == PAT_REST { pat.a } else { pid };
    if id < 0 { return -1; }
    let target = a.pats[id];
    if target.kind == PAT_IDENT {
        // ResolveBinding precedes iterator steps, property reads and
        // defaults. A getter may change which with object has this name.
        return low_with_receiver(ir, r, ctx, r.pat_with[id], target.a);
    }
    if target.kind != PAT_EXPR { return -1; }
    let member = a.exprs[target.a];
    if member.kind == EXPR_CALL { return -1; }
    if a.exprs[member.a].kind == EXPR_SUPER {
        // Evaluate this before the key and capture the base before
        // destructuring reads the next value or evaluates a default.
        low_super_receiver(ir, ctx);
        ir_emit(ir, IR_POP, 0, 0, 0);
        let key = low_alloc_temp(ctx);
        if (member.flags & EF_COMPUTED) != 0 { low_expr(lc, m, a, r, ir, ctx, member.b); }
        else { ir_emit(ir, IR_STR, member.b, 0, 0); }
        ir_emit(ir, IR_LOCAL_SET, key, 0, 0);
        low_super_base(a, ir, ctx);
        ir_emit(ir, IR_LOCAL_GET, key, 0, 0);
        return -1;
    }
    low_expr(lc, m, a, r, ir, ctx, member.a);
    if (member.flags & EF_COMPUTED) != 0 { low_expr(lc, m, a, r, ir, ctx, member.b); }
    return -1;
}

recursive fn low_array_pattern(lc: Lowerer&, m: Model&, a: const Ast&, r: const Res&, ir: IrModule&, ctx: LowerCtx&, p: PatNode, is_init: bool) {
    let source = low_alloc_temp(ctx);
    let next = low_alloc_temp(ctx);
    let done = low_alloc_temp(ctx);
    let step = low_alloc_temp(ctx);
    let value = low_alloc_temp(ctx);
    let caught = low_alloc_temp(ctx);
    ir_emit(ir, IR_GET_ITERATOR, 0, 0, 0);
    ir_emit(ir, IR_LOCAL_TEE, source, 0, 0);
    ir_emit(ir, IR_PROP_GET, ATOM_NEXT, 0, 0);
    ir_emit(ir, IR_LOCAL_SET, next, 0, 0);
    let plain = low_alloc_temp(ctx);
    ir_emit(ir, IR_LOCAL_GET, next, 0, 0);
    ir_emit(ir, IR_LOCAL_GET, source, 0, 0);
    ir_emit(ir, IR_ITER_GUARD, 0, 0, 0);
    ir_emit(ir, IR_LOCAL_SET, plain, 0, 0);
    ir_emit(ir, IR_BOOL, 0, 0, 0);
    ir_emit(ir, IR_LOCAL_SET, done, 0, 0);
    // A return injected at yield in a default or computed target must
    // close this iterator before unwinding enclosing loops and finally.
    let can_suspend = ctx.func_id > 0 && (a.funcs[ctx.func_id - 1].flags & FN_GEN) != 0;
    var completion: i64 = -1;
    if can_suspend {
        completion = low_alloc_temp(ctx);
        ir_emit(ir, IR_BOOL, 0, 0, 0);
        ir_emit(ir, IR_LOCAL_SET, completion, 0, 0);
        ir_emit(ir, IR_BLOCK, 0, 0, 0);
        ctx.ctrl_depth += 1;
        lc.fins.push(FinallyFrame { kind_local: completion, val_local: caught, exit_depth: ctx.ctrl_depth, ctrl_base: lc.ctrls.len });
    }
    ir_emit(ir, IR_TRY_BEGIN, caught, 0, 0);
    ctx.ctrl_depth += 3;
    for i in p.b {
        let sub = a.ids[p.a + i];
        let base = low_pattern_reference(lc, m, a, r, ir, ctx, sub);
        if sub >= 0 && a.pats[sub].kind == PAT_REST {
            let rest = low_alloc_temp(ctx);
            ir_emit(ir, IR_NEW_ARR, 0, 0, 0);
            ir_emit(ir, IR_LOCAL_SET, rest, 0, 0);
            // The rest loop consumes every result internally.
            ir_emit(ir, IR_BLOCK, 0, 0, 0);
            ir_emit(ir, IR_LOCAL_GET, done, 0, 0);
            ir_emit(ir, IR_TO_BOOL, 0, 0, 0);
            ir_emit(ir, IR_BR_IF, 0, 0, 0);
            ir_emit(ir, IR_LOOP, 0, 0, 0);
            // A throwing step skips close. After a successful step,
            // an abrupt completion while appending still closes.
            ir_emit(ir, IR_BOOL, 1, 0, 0);
            ir_emit(ir, IR_LOCAL_SET, done, 0, 0);
            ir_emit(ir, IR_LOCAL_GET, next, 0, 0);
            ir_emit(ir, IR_LOCAL_GET, source, 0, 0);
            ir_emit(ir, IR_ITER_STEP, value, plain, 0);
            ir_emit(ir, IR_BR_IF, 1, 0, 0);
            ir_emit(ir, IR_BOOL, 0, 0, 0);
            ir_emit(ir, IR_LOCAL_SET, done, 0, 0);
            ir_emit(ir, IR_LOCAL_GET, rest, 0, 0);
            ir_emit(ir, IR_LOCAL_GET, value, 0, 0);
            ir_emit(ir, IR_ARR_PUSH, 0, 0, 0);
            ir_emit(ir, IR_POP, 0, 0, 0);
            ir_emit(ir, IR_BR, 0, 0, 0);
            ir_emit(ir, IR_END, 0, 0, 0);
            ir_emit(ir, IR_END, 0, 0, 0);
            ir_emit(ir, IR_LOCAL_GET, rest, 0, 0);
            low_put_pattern(lc, m, a, r, ir, ctx, a.pats[sub].a, is_init, base);
            break;
        }
        ir_emit(ir, IR_UNDEF, 0, 0, 0);
        ir_emit(ir, IR_LOCAL_SET, value, 0, 0);
        ir_emit(ir, IR_LOCAL_GET, done, 0, 0);
        ir_emit(ir, IR_TO_BOOL, 0, 0, 0);
        ir_emit(ir, IR_IF, 0, 0, 0);
        ir_emit(ir, IR_ELSE, 0, 0, 0);
        low_pattern_step(ir, source, next, done, step, value, plain, sub < 0);
        ir_emit(ir, IR_END, 0, 0, 0);
        if sub >= 0 {
            ir_emit(ir, IR_LOCAL_GET, value, 0, 0);
            low_put_pattern(lc, m, a, r, ir, ctx, sub, is_init, base);
        }
    }
    ir_emit(ir, IR_TRY_CATCH, 0, 0, 0);
    ctx.ctrl_depth -= 2;
    ir_emit(ir, IR_LOCAL_GET, done, 0, 0);
    ir_emit(ir, IR_TO_BOOL, 0, 0, 0);
    ir_emit(ir, IR_IF, 0, 0, 0);
    ir_emit(ir, IR_ELSE, 0, 0, 0);
    low_iterator_close(m, ir, ctx, source, true, false);
    ir_emit(ir, IR_END, 0, 0, 0);
    ir_emit(ir, IR_LOCAL_GET, caught, 0, 0);
    ir_emit(ir, IR_THROW, 0, 0, 0);
    ir_emit(ir, IR_TRY_END, 0, 0, 0);
    ctx.ctrl_depth -= 1;
    if can_suspend {
        lc.fins.pop();
        ir_emit(ir, IR_END, 0, 0, 0);
        ctx.ctrl_depth -= 1;
    }
    ir_emit(ir, IR_LOCAL_GET, done, 0, 0);
    ir_emit(ir, IR_TO_BOOL, 0, 0, 0);
    ir_emit(ir, IR_IF, 0, 0, 0);
    ir_emit(ir, IR_ELSE, 0, 0, 0);
    low_iterator_close(m, ir, ctx, source, false, false);
    ir_emit(ir, IR_END, 0, 0, 0);
    if can_suspend {
        ir_emit(ir, IR_LOCAL_GET, completion, 0, 0);
        ir_emit(ir, IR_TO_BOOL, 0, 0, 0);
        ir_emit(ir, IR_IF, 0, 0, 0);
        ctx.ctrl_depth += 1;
        ir_emit(ir, IR_LOCAL_GET, caught, 0, 0);
        low_emit_return(lc, ir, ctx);
        ctx.ctrl_depth -= 1;
        ir_emit(ir, IR_END, 0, 0, 0);
    }
}

// Consume the value and, for member targets, the prepared reference.
recursive fn low_pat_assign(lc: Lowerer&, m: Model&, a: const Ast&, r: const Res&, ir: IrModule&, ctx: LowerCtx&, pid: i64, is_init: bool) {
    if pid < 0 {
        ir_emit(ir, IR_POP, 0, 0, 0);
        return;
    }
    let base = low_pattern_reference(lc, m, a, r, ir, ctx, pid);
    low_put_pattern(lc, m, a, r, ir, ctx, pid, is_init, base);
}

recursive fn low_put_pattern(lc: Lowerer&, m: Model&, a: const Ast&, r: const Res&, ir: IrModule&, ctx: LowerCtx&, pid: i64, is_init: bool, base: i64) {
    let p = a.pats[pid];
    if p.kind == PAT_IDENT {
        low_ident_write(ir, m, r, ctx, p.a, r.pat_binding[pid], r.pat_upval[pid], base, is_init, !is_init);
        return;
    }
    if p.kind == PAT_EXPR {
        let me = a.exprs[p.a];
        if me.kind == EXPR_CALL {
            ir_emit(ir, IR_POP, 0, 0, 0);
            low_expr(lc, m, a, r, ir, ctx, p.a);
            ir_emit(ir, IR_POP, 0, 0, 0);
            ir_emit(ir, IR_THROW_ERR, model_intern(m, "Invalid assignment target"), 2, 0);
            return;
        }
        if a.exprs[me.a].kind == EXPR_SUPER {
            low_super_receiver(ir, ctx);
            ir_emit(ir, IR_SET_RECEIVER, if ctx.is_strict { 1 } else { 0 }, 0, 0);
        } else if (me.flags & EF_COMPUTED) != 0 {
            ir_emit(ir, IR_ELEM_SET, 0, if ctx.is_strict { 1 } else { 0 }, 0);
        } else {
            let prop = if (me.flags & EF_PRIVATE) != 0 { low_private_ref(r, p.a) } else { me.b };
            ir_emit(ir, IR_PROP_SET, prop, if ctx.is_strict { 1 } else { 0 }, 0);
        }
        ir_emit(ir, IR_POP, 0, 0, 0);
        return;
    }
    if p.kind == PAT_ASSIGN {
        let tmp = low_alloc_temp(ctx);
        ir_emit(ir, IR_LOCAL_TEE, tmp, 0, 0);
        ir_emit(ir, IR_IS_UNDEF, 0, 0, 0);
        ir_emit(ir, IR_IF, 0, 0, 0);
        ctx.ctrl_depth += 1;
        let target = a.pats[p.a];
        low_named_expr(lc, m, a, r, ir, ctx, p.b, if target.kind == PAT_IDENT { target.a } else { -1 });
        ir_emit(ir, IR_LOCAL_SET, tmp, 0, 0);
        ir_emit(ir, IR_END, 0, 0, 0);
        ctx.ctrl_depth -= 1;
        ir_emit(ir, IR_LOCAL_GET, tmp, 0, 0);
        low_put_pattern(lc, m, a, r, ir, ctx, p.a, is_init, base);
        return;
    }
    if p.kind == PAT_ARRAY {
        low_array_pattern(lc, m, a, r, ir, ctx, p, is_init);
        return;
    }
    if p.kind == PAT_OBJECT {
        let obj_tmp = low_alloc_temp(ctx);
        // RequireObjectCoercible runs even for {} and before computed keys.
        ir_emit(ir, IR_LOCAL_TEE, obj_tmp, 0, 0);
        ir_emit(ir, IR_IS_NULLISH, 0, 0, 0);
        ir_emit(ir, IR_IF, 0, 0, 0);
        ir_emit(ir, IR_THROW_ERR, model_intern(m, "Cannot destructure null or undefined"), 1, 0);
        ir_emit(ir, IR_END, 0, 0, 0);
        var has_rest = false;
        for i in p.b {
            if a.pat_props[p.a + i].is_rest { has_rest = true; }
        }
        var excl_tmp: i64 = -1;
        if has_rest {
            excl_tmp = low_alloc_temp(ctx);
            ir_emit(ir, IR_NEW_ARR, p.b, 0, 0);
            ir_emit(ir, IR_LOCAL_SET, excl_tmp, 0, 0);
        }
        for i in p.b {
            let pp = a.pat_props[p.a + i];
            var ref_base: i64 = -1;
            if pp.is_rest {
                ref_base = low_pattern_reference(lc, m, a, r, ir, ctx, pp.pat);
                ir_emit(ir, IR_LOCAL_GET, obj_tmp, 0, 0);
                ir_emit(ir, IR_LOCAL_GET, excl_tmp, 0, 0);
                ir_emit(ir, IR_OBJ_REST, 0, 0, 0);
                low_put_pattern(lc, m, a, r, ir, ctx, pp.pat, is_init, ref_base);
                break;
            }
            if (pp.flags & PF_COMPUTED) != 0 {
                let ktmp = low_alloc_temp(ctx);
                low_expr(lc, m, a, r, ir, ctx, pp.key_expr);
                ir_emit(ir, IR_PROPERTY_KEY, 0, 0, 0);
                ir_emit(ir, IR_LOCAL_SET, ktmp, 0, 0);
                if has_rest {
                    ir_emit(ir, IR_LOCAL_GET, excl_tmp, 0, 0);
                    ir_emit(ir, IR_LOCAL_GET, ktmp, 0, 0);
                    ir_emit(ir, IR_ARR_PUSH, 0, 0, 0);
                    ir_emit(ir, IR_POP, 0, 0, 0);
                }
                ref_base = low_pattern_reference(lc, m, a, r, ir, ctx, pp.pat);
                ir_emit(ir, IR_LOCAL_GET, obj_tmp, 0, 0);
                ir_emit(ir, IR_LOCAL_GET, ktmp, 0, 0);
                ir_emit(ir, IR_ELEM_GET, 0, 0, 0);
            } else {
                if has_rest {
                    ir_emit(ir, IR_LOCAL_GET, excl_tmp, 0, 0);
                    ir_emit(ir, IR_STR, pp.key_atom, 0, 0);
                    ir_emit(ir, IR_ARR_PUSH, 0, 0, 0);
                    ir_emit(ir, IR_POP, 0, 0, 0);
                }
                ref_base = low_pattern_reference(lc, m, a, r, ir, ctx, pp.pat);
                ir_emit(ir, IR_LOCAL_GET, obj_tmp, 0, 0);
                ir_emit(ir, IR_PROP_GET, pp.key_atom, 0, 0);
            }
            low_put_pattern(lc, m, a, r, ir, ctx, pp.pat, is_init, ref_base);
        }
        return;
    }
    ir_emit(ir, IR_POP, 0, 0, 0);
}

fn low_binop_to_ir(op: i64) -> i64 {
    if op == BOP_ADD { return IR_ADD; }
    if op == BOP_SUB { return IR_SUB; }
    if op == BOP_MUL { return IR_MUL; }
    if op == BOP_DIV { return IR_DIV; }
    if op == BOP_MOD { return IR_MOD; }
    if op == BOP_EXP { return IR_EXP; }
    if op == BOP_SHL { return IR_SHL; }
    if op == BOP_SAR { return IR_SAR; }
    if op == BOP_SHR { return IR_SHR; }
    if op == BOP_BAND { return IR_BAND; }
    if op == BOP_BOR { return IR_BOR; }
    if op == BOP_BXOR { return IR_BXOR; }
    if op == BOP_EQ { return IR_EQ; }
    if op == BOP_NE { return IR_NE; }
    if op == BOP_SEQ { return IR_SEQ; }
    if op == BOP_SNE { return IR_SNE; }
    if op == BOP_LT { return IR_LT; }
    if op == BOP_LE { return IR_LE; }
    if op == BOP_GT { return IR_GT; }
    if op == BOP_GE { return IR_GE; }
    if op == BOP_IN { return IR_IN; }
    if op == BOP_INSTANCEOF { return IR_INSTANCEOF; }
    return IR_NOP;
}

fn low_aop_to_ir(aop: i64) -> i64 {
    if aop == AOP_ADD { return IR_ADD; }
    if aop == AOP_SUB { return IR_SUB; }
    if aop == AOP_MUL { return IR_MUL; }
    if aop == AOP_DIV { return IR_DIV; }
    if aop == AOP_MOD { return IR_MOD; }
    if aop == AOP_EXP { return IR_EXP; }
    if aop == AOP_SHL { return IR_SHL; }
    if aop == AOP_SAR { return IR_SAR; }
    if aop == AOP_SHR { return IR_SHR; }
    if aop == AOP_BAND { return IR_BAND; }
    if aop == AOP_BOR { return IR_BOR; }
    if aop == AOP_BXOR { return IR_BXOR; }
    return IR_NOP;
}

fn low_has_spread_arg(a: const Ast&, start: i64, count: i64) -> bool {
    for i in count {
        let arg = a.ids[start + i];
        if arg >= 0 && a.exprs[arg].kind == EXPR_SPREAD { return true; }
    }
    return false;
}

recursive fn low_push_args_array(lc: Lowerer&, m: Model&, a: const Ast&, r: const Res&, ir: IrModule&, ctx: LowerCtx&, start: i64, count: i64) {
    if count == 1 && a.ids[start] >= 0 && a.exprs[a.ids[start]].kind == EXPR_SPREAD {
        low_expr(lc, m, a, r, ir, ctx, a.exprs[a.ids[start]].a);
        ir_emit(ir, IR_ITER_TO_ARR, 0, 0, 0);
        return;
    }
    ir_emit(ir, IR_NEW_ARR, count, 0, 0);
    for i in count {
        let arg = a.ids[start + i];
        if arg >= 0 && a.exprs[arg].kind == EXPR_SPREAD {
            low_expr(lc, m, a, r, ir, ctx, a.exprs[arg].a);
            ir_emit(ir, IR_ARR_SPREAD, 0, 0, 0);
        } else {
            low_expr(lc, m, a, r, ir, ctx, arg);
            ir_emit(ir, IR_ARR_PUSH, 0, 0, 0);
        }
    }
}

fn low_member_name(m: Model&, atom: i64, kind: i64, private_name: bool) -> i64 {
    var name: u8[>..] = [];
    if kind == PROP_GET { name.append("get "); }
    if kind == PROP_SET { name.append("set "); }
    if private_name { name.push('#'); }
    name.append(model_atom_bytes(m, atom));
    return model_intern(m, name[..]);
}

// The normalized key is already on the stack. Preserve it for
// NamedEvaluation before any static initializer can inspect the name.
recursive fn low_computed_value(lc: Lowerer&, m: Model&, a: const Ast&, r: const Res&, ir: IrModule&, ctx: LowerCtx&, eid: i64) {
    if eid < 0 { ir_emit(ir, IR_UNDEF, 0, 0, 0); return; }
    let e = a.exprs[eid];
    var inferred: i64 = -1;
    if (e.kind == EXPR_FUNC && a.funcs[e.a].name_atom < 0) || (e.kind == EXPR_CLASS && a.classes[e.a].name_atom < 0) {
        let local = low_alloc_temp(ctx);
        ir_emit(ir, IR_LOCAL_TEE, local, 0, 0);
        inferred = -2 - local;
    }
    low_named_expr(lc, m, a, r, ir, ctx, eid, inferred);
}

recursive fn low_callee(lc: Lowerer&, m: Model&, a: const Ast&, r: const Res&, ir: IrModule&, ctx: LowerCtx&, callee: i64) {
    let ce = a.exprs[callee];
    // Method call `obj.m(...)` or `super.m(...)`.
    if ce.kind == EXPR_CHAIN {
        let receiver = low_alloc_temp(ctx);
        ir_emit(ir, IR_UNDEF, 0, 0, 0);
        ir_emit(ir, IR_LOCAL_SET, receiver, 0, 0);
        low_chain(lc, m, a, r, ir, ctx, ce.a, receiver, false);
        ir_emit(ir, IR_LOCAL_GET, receiver, 0, 0);
    } else if ce.kind == EXPR_MEMBER {
        let this_tmp = low_alloc_temp(ctx);
        if a.exprs[ce.a].kind == EXPR_SUPER {
            low_expr(lc, m, a, r, ir, ctx, callee);
            low_super_receiver(ir, ctx);
            ir_emit(ir, IR_LOCAL_SET, this_tmp, 0, 0);
        } else {
            low_expr(lc, m, a, r, ir, ctx, ce.a);
            ir_emit(ir, IR_LOCAL_TEE, this_tmp, 0, 0);
            if (ce.flags & EF_COMPUTED) != 0 {
                low_expr(lc, m, a, r, ir, ctx, ce.b);
                ir_emit(ir, IR_ELEM_GET, 0, 0, 0);
            } else {
                let prop = if (ce.flags & EF_PRIVATE) != 0 { low_private_ref(r, callee) } else { ce.b };
                ir_emit(ir, IR_PROP_GET, prop, 0, 0);
            }
        }
        ir_emit(ir, IR_LOCAL_GET, this_tmp, 0, 0);
    } else if ce.kind == EXPR_IDENT && r.expr_with[callee].len > 0 {
        let base = low_with_receiver(ir, r, ctx, r.expr_with[callee], ce.a);
        low_ident_read(ir, r, callee, ce.a, base, 0);
        ir_emit(ir, IR_LOCAL_GET, base, 0, 0);
        ir_emit(ir, IR_ENV_THIS, 0, 0, 0);
    } else {
        low_expr(lc, m, a, r, ir, ctx, callee);
        ir_emit(ir, IR_UNDEF, 0, 0, 0);
    }
}

// Capture each decorator and its reference receiver once, in source
// order. Nested expressions may allocate other locals between pairs.
recursive fn low_decorators(lc: Lowerer&, m: Model&, a: const Ast&, r: const Res&, ir: IrModule&, ctx: LowerCtx&, start: i64, count: i64) -> i64 {
    let base = ctx.next_local;
    ctx.next_local += count * 2;
    for i in count {
        let eid = a.ids[start + i];
        let value = base + 2*i;
        low_callee(lc, m, a, r, ir, ctx, eid);
        ir_emit(ir, IR_LOCAL_SET, value + 1, 0, 0);
        ir_emit(ir, IR_LOCAL_SET, value, 0, 0);
    }
    return base;
}

fn low_initializer_list(ir: IrModule&, ctx: LowerCtx&) -> i64 {
    let list = low_alloc_temp(ctx);
    ir_emit(ir, IR_NEW_ARR, 0, 0, 0);
    ir_emit(ir, IR_LOCAL_SET, list, 0, 0);
    return list;
}

// A class has kind 0. For private elements the display name and
// the key captured by context.access are intentionally distinct.
fn low_apply_decorators(m: Model&, ir: IrModule&, base: i64, p: PropNode, key: i64, computed: i64, extras: i64, transforms: i64) {
    if p.decorators_len == 0 { return; }
    var kind = model_intern(m, "class");
    if p.kind == PROP_METHOD { kind = model_intern(m, "method"); }
    if p.kind == PROP_GET { kind = model_intern(m, "getter"); }
    if p.kind == PROP_SET { kind = model_intern(m, "setter"); }
    if p.kind == PROP_FIELD { kind = model_intern(m, "field"); }
    let private_name = (p.flags & PF_PRIVATE) != 0;
    for j in p.decorators_len {
        let value = base + (p.decorators_len - j - 1)*2;
        ir_emit(ir, IR_LOCAL_GET, value, 0, 0);
        ir_emit(ir, IR_LOCAL_GET, value + 1, 0, 0);
        ir_emit(ir, IR_STR, kind, 0, 0);
        if computed >= 0 { ir_emit(ir, IR_LOCAL_GET, computed, 0, 0); }
        else if private_name { ir_emit(ir, IR_STR, low_member_name(m, p.key_atom, PROP_FIELD, true), 0, 0); }
        else { ir_emit(ir, IR_STR, key, 0, 0); }
        if private_name { ir_emit(ir, IR_STR, key, 0, 0); }
        else { ir_emit(ir, IR_DUP, 0, 0, 0); }
        if p.kind == 0 { ir_emit(ir, IR_UNDEF, 0, 0, 0); }
        else { ir_emit(ir, IR_BOOL, if (p.flags & PF_STATIC) != 0 { 1 } else { 0 }, 0, 0); }
        ir_emit(ir, IR_BOOL, if private_name { 1 } else { 0 }, 0, 0);
        ir_emit(ir, IR_LOCAL_GET, extras, 0, 0);
        if transforms < 0 { ir_emit(ir, IR_UNDEF, 0, 0, 0); }
        else { ir_emit(ir, IR_LOCAL_GET, transforms, 0, 0); }
        ir_emit(ir, IR_DECORATE, 0, 0, 0);
    }
}

fn low_extra_initializers(ir: IrModule&, slot: i64) {
    ir_emit(ir, IR_UNDEF, 0, 0, 0);
    ir_emit(ir, IR_THIS, 0, 0, 0);
    ir_emit(ir, IR_FIELD_KEY, slot, 0, 0);
    ir_emit(ir, IR_INITIALIZERS, 0, 0, 0);
    ir_emit(ir, IR_POP, 0, 0, 0);
}

recursive fn low_class_fields(lc: Lowerer&, m: Model&, a: const Ast&, r: const Res&, ir: IrModule&, ctx: LowerCtx&, cid: i64, is_static: bool) {
    let cls = a.classes[cid];
    var slot: i64 = 0;
    // Install every private method and accessor before the first field.
    // The constructor environment holds one shared closure per method.
    for i in cls.elems_len {
        if is_static { break; }
        let p = a.props[cls.elems_start + i];
        if (p.flags & (PF_PRIVATE | PF_STATIC)) != PF_PRIVATE || p.kind == PROP_FIELD { continue; }
        ir_emit(ir, IR_THIS, 0, 0, 0);
        let k = low_private_decl(r, cls.elems_start + i, ctx.func_id);
        if p.kind != PROP_METHOD { ir_emit(ir, IR_STR, k, 0, 0); }
        ir_emit(ir, IR_FIELD_KEY, slot, 0, 0);
        slot += 1;
        if p.kind == PROP_METHOD { ir_emit(ir, IR_DEF_PROP, k, 1, 0); }
        else { ir_emit(ir, IR_DEF_ACCESSOR, if p.kind == PROP_GET { 0 } else { 1 }, 2, 0); }
        ir_emit(ir, IR_POP, 0, 0, 0);
    }
    for i in cls.elems_len {
        let p = a.props[cls.elems_start + i];
        if ((p.flags & PF_STATIC) != 0) == is_static && p.kind != PROP_FIELD && p.decorators_len > 0 {
            low_extra_initializers(ir, slot);
            slot += 1;
            break;
        }
    }
    var home: i64 = -1;
    for i in cls.elems_len {
        let p = a.props[cls.elems_start + i];
        if ((p.flags & PF_STATIC) != 0) != is_static { continue; }
        if p.kind == PROP_STATIC_BLOCK {
            if home < 0 {
                home = low_alloc_temp(ctx);
                ir_emit(ir, IR_THIS, 0, 0, 0);
                ir_emit(ir, IR_LOCAL_SET, home, 0, 0);
            }
            let fid = p.val_expr + 1;
            lc.func_owner_class[fid] = cid;
            lc.pending_funcs.push(fid);
            ir_emit(ir, IR_CLOSURE, fid, home + 1, 0);
            ir_emit(ir, IR_THIS, 0, 0, 0);
            ir_emit(ir, IR_CALL, 0, 0, 0);
            ir_emit(ir, IR_POP, 0, 0, 0);
            continue;
        }
        if p.kind != PROP_FIELD { continue; }
        ir_emit(ir, IR_THIS, 0, 0, 0);
        if (p.flags & PF_COMPUTED) != 0 {
            ir_emit(ir, IR_FIELD_KEY, slot, 0, 0);
            slot += 1;
            low_computed_value(lc, m, a, r, ir, ctx, p.val_expr);
        } else if p.val_expr >= 0 {
            let name = if p.key_atom >= 0 { low_member_name(m, p.key_atom, p.kind, (p.flags & PF_PRIVATE) != 0) } else { -1 };
            low_named_expr(lc, m, a, r, ir, ctx, p.val_expr, name);
        }
        else { ir_emit(ir, IR_UNDEF, 0, 0, 0); }
        if p.decorators_len > 0 {
            ir_emit(ir, IR_THIS, 0, 0, 0);
            ir_emit(ir, IR_FIELD_KEY, slot, 0, 0);
            ir_emit(ir, IR_INITIALIZERS, 1, 0, 0);
            slot += 1;
        }
        if (p.flags & PF_COMPUTED) != 0 {
            ir_emit(ir, IR_DEF_ELEM, 0, 2, 0);
        } else {
            let k = if (p.flags & PF_PRIVATE) != 0 { low_private_decl(r, cls.elems_start + i, ctx.func_id) } else { p.key_atom };
            ir_emit(ir, IR_DEF_PROP, k, if k >= PRIVATE_KEY { 0 } else { 2 }, 0);
        }
        ir_emit(ir, IR_POP, 0, 0, 0);
        if p.decorators_len > 0 {
            low_extra_initializers(ir, slot);
            slot += 1;
        }
    }
}

// Lower a class expression or declaration, leaving the class constructor JSVal on the stack.
recursive fn low_class_expr(lc: Lowerer&, m: Model&, a: const Ast&, r: const Res&, ir: IrModule&, ctx: LowerCtx&, cid: i64, inferred_name: i64) {
    let c = a.classes[cid];
    let class_base = low_decorators(lc, m, a, r, ir, ctx, c.decorators, c.decorators_len);
    let outer_strict = ctx.is_strict;
    ctx.is_strict = true;
    let cbid = r.class_inner[cid];
    if cbid >= 0 { low_class_cell(ir, r, cbid); }
    var private_base: i64 = -1;
    var private_count: i64 = 0;
    for i in c.elems_len {
        let bid = r.private_binding[c.elems_start + i];
        if bid < 0 { continue; }
        private_base = r.bindings[bid].private_base;
        if bid - private_base >= private_count { private_count = bid - private_base + 1; }
    }
    if private_base >= 0 {
        ir_emit(ir, IR_TDZ_VAL, 0, 0, 0);
        ir_emit(ir, IR_CELL_NEW, 0, private_count, 0);
        ir_emit(ir, IR_LOCAL_SET, r.bindings[private_base].slot, 0, 0);
    }
    var super_local: i64 = -1;
    if c.super_expr >= 0 {
        super_local = low_alloc_temp(ctx);
        low_expr(lc, m, a, r, ir, ctx, c.super_expr);
        ir_emit(ir, IR_LOCAL_SET, super_local, 0, 0);
        lc.class_has_super[cid] = true;
    }

    let ctor_fid = c.ctor + 1;
    let init_fid = c.initializer + 1;
    let init_bid = r.funcs[ctor_fid].initializer;
    if init_bid >= 0 { low_class_cell(ir, r, init_bid); }
    lc.func_owner_class[ctor_fid] = cid;
    lc.pending_funcs.push(ctor_fid);
    var parent: i64 = -1;
    if c.super_expr >= 0 && a.exprs[c.super_expr].kind == EXPR_IDENT && r.expr_binding[c.super_expr] >= 0 {
        parent = lc.class_ctor[r.expr_binding[c.super_expr]];
    }
    ir.class_links.push(ClassLink { ctor: ctor_fid, initializer: if init_fid > 0 { init_fid } else { -1 }, parent: parent });

    let ctor_local = low_alloc_temp(ctx);
    let proto_local = low_alloc_temp(ctx);
    let name = if c.name_atom >= 0 { c.name_atom } else if inferred_name != -1 { inferred_name } else { ATOM_EMPTY };
    ir_emit(ir, IR_CLOSURE, ctor_fid, -1, name + 1);
    if super_local >= 0 {
        ir_emit(ir, IR_LOCAL_GET, super_local, 0, 0);
    } else {
        // Distinguish an absent heritage clause from extends undefined.
        ir_emit(ir, IR_TDZ_VAL, 0, 0, 0);
    }
    let passes = super_local >= 0 && (a.funcs[c.ctor].flags & FN_DEFAULT_CTOR) != 0 && init_bid < 0;
    ir_emit(ir, IR_CLASS_INIT, 0, if passes { 1 } else { 0 }, 0);
    ir_emit(ir, IR_LOCAL_TEE, ctor_local, 0, 0);
    ir_emit(ir, IR_PROP_GET, ATOM_PROTOTYPE, 0, 0);
    ir_emit(ir, IR_LOCAL_SET, proto_local, 0, 0);

    var init_local: i64 = -1;
    if init_fid > 0 {
        init_local = low_alloc_temp(ctx);
        lc.func_owner_class[init_fid] = cid;
        lc.pending_funcs.push(init_fid);
        ir_emit(ir, IR_CLOSURE, init_fid, proto_local + 1, 0);
        ir_emit(ir, IR_LOCAL_TEE, init_local, 0, 0);
        low_emit_binding_set(ir, m, r, init_bid, -1, true, true);
    }
    lc.class_parent[cid] = ctx.cur_class_id;
    ctx.cur_class_id = cid;
    // Compute keys in the enclosing execution context before static initialization.
    let static_fid = c.static_initializer + 1;
    var static_local: i64 = -1;
    if static_fid > 0 {
        static_local = low_alloc_temp(ctx);
        lc.func_owner_class[static_fid] = cid;
        lc.pending_funcs.push(static_fid);
        ir_emit(ir, IR_CLOSURE, static_fid, ctor_local + 1, 0);
        ir_emit(ir, IR_LOCAL_SET, static_local, 0, 0);
    }
    var static_slot: i64 = 0;
    var method_slot: i64 = 0;
    var slot: i64 = 0;
    var method_extras: i64 = -1;
    var static_extras: i64 = -1;
    var decorated = false;
    for i in c.elems_len {
        let p = a.props[c.elems_start + i];
        if (p.flags & (PF_PRIVATE | PF_STATIC)) == PF_PRIVATE && p.kind != PROP_FIELD { slot += 1; }
        if p.decorators_len == 0 { continue; }
        decorated = true;
        if p.kind == PROP_FIELD { continue; }
        if (p.flags & PF_STATIC) != 0 {
            if static_extras < 0 { static_extras = low_initializer_list(ir, ctx); }
        } else if method_extras < 0 { method_extras = low_initializer_list(ir, ctx); }
    }
    if method_extras >= 0 {
        ir_emit(ir, IR_LOCAL_GET, method_extras, 0, 0);
        ir_emit(ir, IR_SET_FIELD_KEY, slot, init_local, init_fid);
        slot += 1;
    }
    if static_extras >= 0 {
        ir_emit(ir, IR_LOCAL_GET, static_extras, 0, 0);
        ir_emit(ir, IR_SET_FIELD_KEY, static_slot, static_local, static_fid);
        static_slot += 1;
    }

    // Evaluate decorators and keys together, then decorate static and
    // instance methods before the corresponding groups of fields.
    let mark = lc.decorator_slots.len;
    if decorated {
        for i in c.elems_len {
            let p = a.props[c.elems_start + i];
            let first = low_decorators(lc, m, a, r, ir, ctx, p.decorators, p.decorators_len);
            lc.decorator_slots.push(first);
            var computed: i64 = -1;
            if (p.flags & (PF_COMPUTED | PF_AUTO_ACCESSOR)) == (PF_COMPUTED | PF_AUTO_ACCESSOR) && p.kind == PROP_SET {
                computed = lc.decorator_slots[mark + 2*i - 1];
            } else if (p.flags & PF_COMPUTED) != 0 {
                computed = low_alloc_temp(ctx);
                low_expr(lc, m, a, r, ir, ctx, p.key_expr);
                ir_emit(ir, IR_PROPERTY_KEY, 0, 0, 0);
                ir_emit(ir, IR_LOCAL_SET, computed, 0, 0);
            }
            lc.decorator_slots.push(computed);
        }
        for group in 4 {
            for i in c.elems_len {
                let p = a.props[c.elems_start + i];
                if ((p.flags & PF_STATIC) == 0) != ((group & 1) != 0) { continue; }
                if (p.kind == PROP_FIELD) == (group >= 2) { lc.decorator_slots.push(i); }
            }
        }
    }
    var auto_key: i64 = -1;
    for j in c.elems_len {
        let i = if decorated { lc.decorator_slots[mark + 2*c.elems_len + j] } else { j };
        let p = a.props[c.elems_start + i];
        if p.kind == PROP_STATIC_BLOCK { continue; }
        let is_static = (p.flags & PF_STATIC) != 0;
        let private_name = (p.flags & PF_PRIVATE) != 0;
        let key = if private_name { low_private_decl(r, c.elems_start + i, ctx.func_id) } else { p.key_atom };
        let computed = if decorated { lc.decorator_slots[mark + 2*i + 1] } else { -1 };
        let base = if decorated { lc.decorator_slots[mark + 2*i] } else { -1 };
        if p.kind != PROP_FIELD {
            let mfid = p.val_expr + 1;
            if mfid == ctor_fid { continue; }
            lc.func_owner_class[mfid] = cid;
            lc.pending_funcs.push(mfid);
            let target = if is_static { ctor_local } else { proto_local };
            let capture = private_name && !is_static;
            if !capture {
                ir_emit(ir, IR_LOCAL_GET, target, 0, 0);
                if computed >= 0 { ir_emit(ir, IR_LOCAL_GET, computed, 0, 0); }
                else if (p.flags & (PF_COMPUTED | PF_AUTO_ACCESSOR)) == (PF_COMPUTED | PF_AUTO_ACCESSOR) {
                    // Both methods share one evaluated and coerced property key.
                    if p.kind == PROP_GET {
                        if auto_key < 0 { auto_key = low_alloc_temp(ctx); }
                        low_expr(lc, m, a, r, ir, ctx, p.key_expr);
                        ir_emit(ir, IR_PROPERTY_KEY, 0, 0, 0);
                        ir_emit(ir, IR_LOCAL_TEE, auto_key, 0, 0);
                    } else { ir_emit(ir, IR_LOCAL_GET, auto_key, 0, 0); }
                }
                else if (p.flags & PF_COMPUTED) != 0 { low_expr(lc, m, a, r, ir, ctx, p.key_expr); }
                else if p.kind != PROP_METHOD { ir_emit(ir, IR_STR, key, 0, 0); }
            }
            let name_override = if p.key_atom >= 0 { low_member_name(m, p.key_atom, p.kind, private_name) + 1 } else if computed >= 0 && p.decorators_len > 0 { -1 - computed } else { 0 };
            ir_emit(ir, IR_CLOSURE, mfid, target + 1, name_override);
            low_apply_decorators(m, ir, base, p, key, computed, if is_static { static_extras } else { method_extras }, -1);
            if capture {
                ir_emit(ir, IR_SET_FIELD_KEY, method_slot, init_local, init_fid);
                method_slot += 1;
                continue;
            }
            if p.kind != PROP_METHOD {
                ir_emit(ir, IR_DEF_ACCESSOR, if p.kind == PROP_GET { 0 } else { 1 }, if private_name { 2 } else { 1 }, p.decorators_len);
            } else if (p.flags & PF_COMPUTED) != 0 {
                ir_emit(ir, IR_DEF_ELEM, 0, 1, if p.decorators_len > 0 { 2 } else { 0 });
            } else {
                ir_emit(ir, IR_DEF_PROP, key, 1, 0);
            }
            ir_emit(ir, IR_POP, 0, 0, 0);
        } else {
            let store = if is_static { static_local } else { init_local };
            let fid = if is_static { static_fid } else { init_fid };
            var index = if is_static { static_slot } else { slot };
            if (p.flags & PF_COMPUTED) != 0 {
                if computed >= 0 { ir_emit(ir, IR_LOCAL_GET, computed, 0, 0); }
                else {
                    low_expr(lc, m, a, r, ir, ctx, p.key_expr);
                    ir_emit(ir, IR_PROPERTY_KEY, 0, 0, 0);
                }
                ir_emit(ir, IR_SET_FIELD_KEY, index, store, fid);
                index += 1;
            }
            if p.decorators_len > 0 {
                let transforms = low_initializer_list(ir, ctx);
                let extras = low_initializer_list(ir, ctx);
                ir_emit(ir, IR_UNDEF, 0, 0, 0);
                low_apply_decorators(m, ir, base, p, key, computed, extras, transforms);
                ir_emit(ir, IR_POP, 0, 0, 0);
                ir_emit(ir, IR_LOCAL_GET, transforms, 0, 0);
                ir_emit(ir, IR_SET_FIELD_KEY, index, store, fid);
                ir_emit(ir, IR_LOCAL_GET, extras, 0, 0);
                ir_emit(ir, IR_SET_FIELD_KEY, index + 1, store, fid);
                index += 2;
            }
            if is_static { static_slot = index; } else { slot = index; }
        }
    }
    lc.decorator_slots.resize(mark, 0);
    if init_fid > 0 { ir.funcs[init_fid].field_key_count = slot; }
    // Computed keys see the class name in its temporal dead zone.
    if cbid >= 0 {
        ir_emit(ir, IR_LOCAL_GET, ctor_local, 0, 0);
        low_emit_binding_set(ir, m, r, cbid, -1, true, true);
    }
    var result = ctor_local;
    var class_extras: i64 = -1;
    if c.decorators_len > 0 {
        class_extras = low_initializer_list(ir, ctx);
        result = low_alloc_temp(ctx);
        ir_emit(ir, IR_LOCAL_GET, ctor_local, 0, 0);
        let class_info = PropNode { decorators_len: c.decorators_len };
        low_apply_decorators(m, ir, class_base, class_info, name, if name < -1 { -2 - name } else { -1 }, class_extras, -1);
        ir_emit(ir, IR_LOCAL_SET, result, 0, 0);
    }
    if static_fid > 0 {
        ir.funcs[static_fid].field_key_count = static_slot;
        ir_emit(ir, IR_LOCAL_GET, static_local, 0, 0);
        ir_emit(ir, IR_LOCAL_GET, ctor_local, 0, 0);
        ir_emit(ir, IR_CALL, 0, 0, 0);
        ir_emit(ir, IR_POP, 0, 0, 0);
    }
    ctx.cur_class_id = lc.class_parent[cid];
    ctx.is_strict = outer_strict;
    ir_emit(ir, IR_LOCAL_GET, result, 0, 0);
    if class_extras >= 0 {
        ir_emit(ir, IR_LOCAL_GET, result, 0, 0);
        ir_emit(ir, IR_LOCAL_GET, class_extras, 0, 0);
        ir_emit(ir, IR_INITIALIZERS, 0, 0, 0);
    }
}

fn low_method_hint(m: const Model&, callee: ExprNode, argc: i64) -> i64 {
    if argc == 1 && callee.kind == EXPR_MEMBER && (callee.flags & (EF_PRIVATE | EF_COMPUTED)) == 0 &&
       model_atom_bytes(m, callee.b) == "push" { return CALL_PUSH; }
    return 0;
}

fn low_call_hint(lc: const Lowerer&, a: const Ast&, r: const Res&, callee: i64) -> i64 {
    if a.exprs[callee].kind != EXPR_IDENT || r.expr_with[callee].len > 0 { return 0; }
    let bid = r.expr_binding[callee];
    if bid < 0 || bid >= lc.binding_to_fid.len || lc.binding_to_fid[bid] <= 0 { return 0; }
    return lc.binding_to_fid[bid];
}

// A nullish optional step exits this chain only. Parentheses delimit
// the short circuit but preserve a final member reference for a call.
fn low_chain_guard(ir: IrModule&, ctx: LowerCtx&, out: i64, depth: i64, deleting: bool) {
    let value = low_alloc_temp(ctx);
    ir_emit(ir, IR_LOCAL_TEE, value, 0, 0);
    ir_emit(ir, IR_IS_NULLISH, 0, 0, 0);
    ir_emit(ir, IR_IF, 0, 0, 0);
    ir_emit(ir, if deleting { IR_BOOL } else { IR_UNDEF }, 1, 0, 0);
    ir_emit(ir, IR_LOCAL_SET, out, 0, 0);
    ir_emit(ir, IR_BR, ctx.ctrl_depth + 1 - depth, 0, 0);
    ir_emit(ir, IR_END, 0, 0, 0);
    ir_emit(ir, IR_LOCAL_GET, value, 0, 0);
}

recursive fn low_chain(lc: Lowerer&, m: Model&, a: const Ast&, r: const Res&, ir: IrModule&, ctx: LowerCtx&, eid: i64, receiver: i64, deleting: bool) {
    let out = low_alloc_temp(ctx);
    ir_emit(ir, IR_BLOCK, 0, 0, 0);
    ctx.ctrl_depth += 1;
    low_chain_expr(lc, m, a, r, ir, ctx, eid, out, ctx.ctrl_depth, receiver, if deleting { eid } else { -1 });
    ir_emit(ir, IR_LOCAL_SET, out, 0, 0);
    ir_emit(ir, IR_END, 0, 0, 0);
    ctx.ctrl_depth -= 1;
    ir_emit(ir, IR_LOCAL_GET, out, 0, 0);
}

recursive fn low_chain_expr(lc: Lowerer&, m: Model&, a: const Ast&, r: const Res&, ir: IrModule&, ctx: LowerCtx&, eid: i64, out: i64, depth: i64, receiver: i64, delete_id: i64) {
    let e = a.exprs[eid];
    if e.kind == EXPR_CHAIN {
        low_chain(lc, m, a, r, ir, ctx, e.a, receiver, false);
        return;
    }
    if e.kind == EXPR_MEMBER {
        if a.exprs[e.a].kind == EXPR_SUPER {
            low_expr(lc, m, a, r, ir, ctx, eid);
            if receiver >= 0 {
                low_super_receiver(ir, ctx);
                ir_emit(ir, IR_LOCAL_SET, receiver, 0, 0);
            }
            return;
        }
        low_chain_expr(lc, m, a, r, ir, ctx, e.a, out, depth, -1, delete_id);
        if (e.flags & EF_OPTIONAL) != 0 { low_chain_guard(ir, ctx, out, depth, delete_id >= 0); }
        if receiver >= 0 { ir_emit(ir, IR_LOCAL_TEE, receiver, 0, 0); }
        if (e.flags & EF_COMPUTED) != 0 {
            low_expr(lc, m, a, r, ir, ctx, e.b);
            ir_emit(ir, if eid == delete_id { IR_ELEM_DEL } else { IR_ELEM_GET }, 0, 0, 0);
        } else {
            let prop = if (e.flags & EF_PRIVATE) != 0 { low_private_ref(r, eid) } else { e.b };
            ir_emit(ir, if eid == delete_id { IR_PROP_DEL } else { IR_PROP_GET }, prop, 0, 0);
        }
        return;
    }
    if e.kind == EXPR_CALL {
        let ce = a.exprs[e.a];
        // A super call constructs the receiver and initializes fields
        // before any subsequent optional step observes the result.
        if ce.kind == EXPR_SUPER {
            low_expr(lc, m, a, r, ir, ctx, eid);
            return;
        }
        let base = low_alloc_temp(ctx);
        ir_emit(ir, IR_UNDEF, 0, 0, 0);
        ir_emit(ir, IR_LOCAL_SET, base, 0, 0);
        if ce.kind == EXPR_IDENT && r.expr_with[e.a].len > 0 {
            let env = low_with_receiver(ir, r, ctx, r.expr_with[e.a], ce.a);
            low_ident_read(ir, r, e.a, ce.a, env, 0);
            ir_emit(ir, IR_LOCAL_GET, env, 0, 0);
            ir_emit(ir, IR_ENV_THIS, 0, 0, 0);
            ir_emit(ir, IR_LOCAL_SET, base, 0, 0);
        } else {
            low_chain_expr(lc, m, a, r, ir, ctx, e.a, out, depth, base, delete_id);
        }
        if (e.flags & EF_OPTIONAL) != 0 { low_chain_guard(ir, ctx, out, depth, delete_id >= 0); }
        ir_emit(ir, IR_LOCAL_GET, base, 0, 0);
        if e.source_kind != 0 { low_source_call(lc, m, a, r, ir, ctx, e); return; }
        if low_has_spread_arg(a, e.b, e.c) {
            low_push_args_array(lc, m, a, r, ir, ctx, e.b, e.c);
            ir_emit(ir, IR_CALL_SPREAD, 0, 0, 0);
        } else {
            let hint_fid = low_call_hint(lc, a, r, e.a);
            for i in e.c { low_expr(lc, m, a, r, ir, ctx, a.ids[e.b + i]); }
            ir_emit(ir, IR_CALL, e.c, hint_fid, low_method_hint(m, ce, e.c));
        }
        return;
    }
    low_expr(lc, m, a, r, ir, ctx, eid);
}

// A prepared call may cross two boundaries. The intrinsic's realm
// supplies the wrapper and errors, while the receiver's inner realm
// owns the script. Always unwind each boundary on both exit paths.
fn low_enter_realm(ir: IrModule&, saved: i64, kind: i64, target: i64, receiver: i64) {
    ir_emit(ir, IR_SOURCE_ENTER, kind, target, receiver);
    ir_emit(ir, IR_LOCAL_SET, saved, 0, 0);
    ir_emit(ir, IR_TRY_BEGIN, saved + 1, 0, 0);
}

fn low_leave_realm(ir: IrModule&, m: Model&, saved: i64, shadow: bool, invalid: bool) {
    ir_emit(ir, IR_TRY_CATCH, 0, 0, 0);
    ir_emit(ir, IR_LOCAL_GET, saved, 0, 0);
    ir_emit(ir, IR_SOURCE_RESTORE, 0, 0, 0);
    if shadow {
        ir_emit(ir, IR_THROW_ERR, model_intern(m, "ShadowRealm evaluation failed"), if invalid { 4 } else { 1 }, 0);
    } else {
        ir_emit(ir, IR_LOCAL_GET, saved + 1, 0, 0); // exception local
        ir_emit(ir, IR_THROW, 0, 0, 0);
    }
    ir_emit(ir, IR_TRY_END, 0, 0, 0);
    ir_emit(ir, IR_LOCAL_GET, saved, 0, 0);
    ir_emit(ir, IR_SOURCE_RESTORE, 0, 0, 0);
}

// The runtime collection hash of a string, see emit_collection_hash.
fn source_hash(text: const u8[:]) -> u32 {
    var h: u32 = (2166136261 as u32) ^ (text.len as! u32);
    var i: i64 = 0;
    while i < text.len {
        var word: u32 = 0;
        for k in 4 {
            if i + k < text.len { word |= (text[i + k] as u32) << (8 * k); }
        }
        h = (h ^ word) * 16777619;
        h ^= h >> 15;
        i += 4;
    }
    return h;
}

// Buckets only narrow the search. Check every string for equality.
fn low_source_buckets(m: const Model&, a: const Ast&, e: ExprNode, order: i64[>..]&, buckets: i64[>..]&) -> i64 {
    var size: i64 = 4;
    while size < 128 && size * 8 < e.source_count { size *= 2; }
    var offsets: i64[>..] = [];
    offsets.resize(size, 0);
    for i in e.source_count {
        let v = a.prepared[e.source_first + i];
        if v.count != 1 { return 0; }
        let bucket = source_hash(model_atom_bytes(m, a.source_args[v.first])) & (size - 1);
        buckets.push(bucket);
        offsets[bucket] += 1;
    }
    var start: i64 = 0;
    for i in size {
        let count = offsets[i];
        if count == e.source_count { return 0; }
        offsets[i] = start;
        start += count;
    }
    order.resize(e.source_count, 0);
    for i in e.source_count {
        let bucket = buckets[i];
        order[offsets[bucket]] = i;
        offsets[bucket] += 1;
    }
    return size;
}

// The callee and receiver are already on the stack. Preserve the JS
// order of evaluation, including extra arguments and abrupt completions.
// A replaced or shadowed builtin still receives the original arguments.
recursive fn low_source_call(lc: Lowerer&, m: Model&, a: const Ast&, r: const Res&, ir: IrModule&, ctx: LowerCtx&, e: ExprNode) {
    let callee = low_alloc_temp(ctx);
    let receiver = low_alloc_temp(ctx);
    if e.kind == EXPR_CALL { ir_emit(ir, IR_LOCAL_SET, receiver, 0, 0); }
    ir_emit(ir, IR_LOCAL_SET, callee, 0, 0);
    let args = ctx.next_local;
    let spread = low_has_spread_arg(a, e.b, e.c);
    var list: i64 = -1;
    if spread {
        ctx.next_local += 1;
        list = low_alloc_temp(ctx);
        low_push_args_array(lc, m, a, r, ir, ctx, e.b, e.c);
        ir_emit(ir, IR_LOCAL_TEE, list, 0, 0);
        ir_emit(ir, IR_LIST_ARG, 0, 0, 0);
        ir_emit(ir, IR_LOCAL_SET, args, 0, 0);
    } else {
        ctx.next_local += e.c;
        for i in e.c {
            low_expr(lc, m, a, r, ir, ctx, a.ids[e.b + i]);
            ir_emit(ir, IR_LOCAL_SET, args + i, 0, 0);
        }
    }
    let out = low_alloc_temp(ctx);
    ir_emit(ir, IR_BLOCK, 0, 0, 0);
    let adapter = e.source_adapter;
    let slot = source_list_slot(adapter);
    let list_prefix = if adapter == SOURCE_REFLECT_CALL { 1 } else { 0 };
    if slot >= 0 { list = args + slot; }
    var target = if adapter == 0 { callee } else if adapter >= SOURCE_REFLECT_APPLY { args + list_prefix } else { receiver };
    let shape = if e.source_count > 0 { a.prepared[e.source_first].bound_shape } else { -1 };
    var wrappers: i64[>..] = [];
    var prefix: i64 = 0;
    if shape >= 0 {
        for j in a.ids[shape] {
            let count = a.ids[shape + 1 + j];
            wrappers.push(target);
            ir_emit(ir, IR_LOCAL_GET, target, 0, 0);
            ir_emit(ir, IR_BOUND_TARGET, count, 0, 0);
            target = low_alloc_temp(ctx);
            ir_emit(ir, IR_LOCAL_SET, target, 0, 0);
            prefix += count;
        }
    }
    let this_arg = if adapter == 0 { receiver } else if adapter == SOURCE_REFLECT_APPLY { args + 1 } else { args };
    let forwarding = e.kind == EXPR_SUPER;
    var new_target = if adapter == SOURCE_CONSTRUCT && e.c >= 3 { args + 2 } else { -1 };
    if forwarding {
        new_target = low_alloc_temp(ctx);
        ir_emit(ir, IR_NEW_TARGET, 0, 0, 0);
        ir_emit(ir, IR_LOCAL_SET, new_target, 0, 0);
    }
    let skip = if e.c > 0 { source_skip(adapter) } else { 0 };
    let nested = adapter >= SOURCE_CALL_CALL;
    let guards = if nested { 2 } else if adapter != 0 { 1 } else { 0 };
    if adapter != 0 {
        let method = if !nested { adapter } else if adapter == SOURCE_REFLECT_CALL { SOURCE_REFLECT_APPLY } else { SOURCE_CALL };
        ir_emit(ir, IR_LOCAL_GET, callee, 0, 0);
        ir_emit(ir, IR_SOURCE_MATCH, method, 1, new_target + 1);
        ir_emit(ir, IR_IF, 0, 0, 0);
    }
    if nested {
        let inner = if adapter == SOURCE_APPLY_CALL { SOURCE_APPLY } else { SOURCE_CALL };
        ir_emit(ir, IR_LOCAL_GET, if adapter == SOURCE_REFLECT_CALL { args } else { receiver }, 0, 0);
        ir_emit(ir, IR_SOURCE_MATCH, inner, 1, 0);
        ir_emit(ir, IR_IF, 0, 0, 0);
    }
    var alternatives: i64 = 0;
    for i in e.source_count {
        let alternative = a.prepared[e.source_first + i].alternative;
        alternatives |= 1 << alternative;
    }
    // An unprepared direct call also needs the intrinsic identity check
    // when the realm has compiled indirect callbacks.
    alternatives |= 1;
    // At most one prepared alternative enters a realm per invocation.
    // Share its saved realm and exception slots across all branches.
    var saved: i64 = -1;
    var outer: i64 = -1;
    for alternative in SOURCE_ASYNC_GENERATOR + 1 {
        if (alternatives & (1 << alternative)) == 0 { continue; }
        let kind = if alternative == 0 { e.source_kind } else { alternative };
        ir_emit(ir, IR_LOCAL_GET, target, 0, 0);
        // A closure with global lexical captures can only be used in the
        // realm whose lexical cells were resolved. An indirect eval without
        // captures can run in another realm with its own global object.
        var switch_realm = kind != SOURCE_DIRECT;
        var has_foreign = false;
        for i in e.source_count {
            let candidate = a.prepared[e.source_first + i];
            if candidate.alternative != alternative { continue; }
            if candidate.foreign { has_foreign = true; continue; }
            let fid = candidate.fid + 1;
            if fid <= 0 { continue; }
            let fn_info = r.funcs[fid];
            if fn_info.eval_conflict { switch_realm = false; }
            for u in fn_info.upval_len {
                if r.upvals[fn_info.upval_start + u].binding_id >= 0 { switch_realm = false; }
            }
        }
        ir_emit(ir, IR_SOURCE_MATCH, kind, if switch_realm || has_foreign { 1 } else { 0 }, 0);
        ir_emit(ir, IR_IF, 0, 0, 0);
        if slot >= 0 && a.prepared[e.source_first].count > 0 {
            // Snapshot only after both identity guards. The ordinary
            // fallback receives the snapshot if text or arity changed,
            // so user-defined indexed getters run exactly once.
            ir_emit(ir, IR_LOCAL_GET, list, 0, 0);
            ir_emit(ir, IR_SOURCE_LIST, if adapter == SOURCE_APPLY || adapter == SOURCE_APPLY_CALL { 1 } else { 0 }, 0, 0);
            ir_emit(ir, IR_LOCAL_SET, list, 0, 0);
        }
        // Coerce in the final argument order, after reading the entire
        // apply list. Never modify a bound function's stored values.
        let converted = ctx.next_local;
        if prefix > 0 {
            ctx.next_local += prefix;
            var index = converted;
            for k in wrappers.len {
                let layer = wrappers.len - 1 - k;
                for j in a.ids[shape + 1 + layer] {
                    ir_emit(ir, IR_LOCAL_GET, wrappers[layer], 0, 0);
                    ir_emit(ir, IR_BOUND_ARGS, 0, 0, 0);
                    ir_emit(ir, IR_LIST_ARG, j, 0, 0);
                    ir_emit(ir, IR_TO_STR, 0, 0, 0);
                    ir_emit(ir, IR_LOCAL_SET, index, 0, 0);
                    index += 1;
                }
            }
        }
        let stringify = !forwarding && source_constructor(kind) && a.prepared[e.source_first].count > 0;
        if list >= 0 && stringify {
            ir_emit(ir, IR_LOCAL_GET, list, 0, 0);
            ir_emit(ir, IR_SOURCE_STRINGS, list_prefix, 0, 0);
            ir_emit(ir, IR_LOCAL_SET, list, 0, 0);
        }
        if list < 0 && stringify {
            // Only the genuine constructor performs ToString. Keep converted
            // values for the unmatched-source path to avoid repeated effects.
            for j in e.c - skip {
                ir_emit(ir, IR_LOCAL_GET, args + skip + j, 0, 0);
                ir_emit(ir, IR_TO_STR, 0, 0, 0);
                ir_emit(ir, IR_LOCAL_SET, args + skip + j, 0, 0);
            }
        }
        var order: i64[>..] = [];
        var buckets: i64[>..] = [];
        var hash: i64 = -1;
        var bucket: i64 = -1;
        if prefix == 0 && list < 0 && !forwarding && e.source_count >= 24 {
            let size = low_source_buckets(m, a, e, order, buckets);
            if size > 0 {
                hash = low_alloc_temp(ctx);
                ir_emit(ir, IR_LOCAL_GET, args + skip, 0, 0);
                ir_emit(ir, IR_SOURCE_HASH, size - 1, 0, 0);
                ir_emit(ir, IR_LOCAL_SET, hash, 0, 0);
            }
        }
        for pos in e.source_count {
            let i = if hash < 0 { pos } else { order[pos] };
            let variant = a.prepared[e.source_first + i];
            if variant.alternative != alternative { continue; }
            if hash >= 0 && buckets[i] != bucket {
                if bucket >= 0 { ir_emit(ir, IR_END, 0, 0, 0); }
                bucket = buckets[i];
                ir_emit(ir, IR_LOCAL_GET, hash, 0, 0);
                ir_emit(ir, IR_SOURCE_BUCKET, bucket, 0, 0);
                ir_emit(ir, IR_IF, 0, 0, 0);
            }
            ir_emit(ir, IR_BLOCK, 0, 0, 0);
            if has_foreign {
                ir_emit(ir, IR_LOCAL_GET, target, 0, 0);
                ir_emit(ir, IR_SOURCE_MATCH, SOURCE_DIRECT, if variant.foreign { 0 } else { -1 }, 0);
                ir_emit(ir, IR_BR_IF, 0, 0, 0);
            }
            if variant.units >= 0 {
                ir_emit(ir, IR_LOCAL_GET, args + skip, 0, 0);
                ir_emit(ir, IR_SOURCE_UNIT, a.source_args[variant.first], a.source_args[variant.first+1], variant.units);
                ir_emit(ir, IR_IF, 0, 0, 0);
                if variant.regex {
                    ir_emit(ir, IR_LOCAL_GET, args + skip, 0, 0);
                    ir_emit(ir, IR_SOURCE_REGEX, 0, 0, 0);
                } else { ir_emit(ir, IR_UNDEF, 0, 0, 0); }
                ir_emit(ir, IR_LOCAL_SET, out, 0, 0);
                ir_emit(ir, IR_BR, 3 + guards, 0, 0);
                ir_emit(ir, IR_END, 0, 0, 0);
                ir_emit(ir, IR_END, 0, 0, 0);
                continue;
            }
            let list_guard = list >= 0 && variant.count > 0 && source_constructor(kind);
            let stored = variant.count - prefix + list_prefix;
            if forwarding || list_guard {
                if forwarding { ir_emit(ir, IR_ARG_COUNT, 0, 0, 0); }
                else {
                    ir_emit(ir, IR_LOCAL_GET, list, 0, 0);
                    ir_emit(ir, IR_LIST_ARG, -1, 0, 0);
                }
                ir_emit_num(ir, stored);
                ir_emit(ir, IR_SNE, 0, 0, 0);
                ir_emit(ir, IR_TO_BOOL, 0, 0, 0);
                ir_emit(ir, IR_BR_IF, 0, 0, 0);
            }
            for j in variant.count {
                if forwarding { ir_emit(ir, IR_ARG_GET, j, 0, 0); }
                else if j < prefix {
                    ir_emit(ir, IR_LOCAL_GET, converted + j, 0, 0);
                } else if list_guard || slot >= 0 {
                    ir_emit(ir, IR_LOCAL_GET, list, 0, 0);
                    ir_emit(ir, IR_LIST_ARG, j - prefix + list_prefix, 0, 0);
                }
                else { ir_emit(ir, IR_LOCAL_GET, args + skip + j - prefix, 0, 0); }
                ir_emit(ir, IR_STR, a.source_args[variant.first + j], 0, 0);
                ir_emit(ir, IR_SNE, 0, 0, 0);
                ir_emit(ir, IR_TO_BOOL, 0, 0, 0);
                ir_emit(ir, IR_BR_IF, 0, 0, 0);
            }
            let fid = variant.fid + 1;
            let invalid = fid == 0 || r.funcs[fid].eval_conflict;
            let shadow = kind == SOURCE_SHADOW;
            let enter = switch_realm || variant.foreign;
            if enter {
                if shadow {
                    if outer < 0 { outer = ctx.next_local; ctx.next_local += 2; }
                    low_enter_realm(ir, outer, SOURCE_INDIRECT, target, receiver);
                }
                if saved < 0 { saved = ctx.next_local; ctx.next_local += 2; }
                low_enter_realm(ir, saved, kind, target, this_arg);
            }
            if invalid {
                ir_emit(ir, IR_THROW_ERR, model_intern(m, "Invalid source text"), 4, 0);
            } else {
                lc.pending_funcs.push(fid);
                ir_emit(ir, IR_CLOSURE, fid, 0, 0);
                if !source_constructor(kind) {
                    ir_emit(ir, if kind == SOURCE_DIRECT && !variant.foreign { IR_UNDEF } else { IR_REALM_GLOBAL }, 0, 0, 0);
                    ir_emit(ir, IR_CALL, 0, 0, 0);
                }
                ir_emit(ir, IR_LOCAL_SET, out, 0, 0);
                if new_target >= 0 {
                    // Bound [[Construct]] substitutes the inner target
                    // when newTarget equals the wrapper being invoked.
                    for wrapper in wrappers {
                        ir_emit(ir, IR_LOCAL_GET, new_target, 0, 0);
                        ir_emit(ir, IR_LOCAL_GET, wrapper, 0, 0);
                        ir_emit(ir, IR_SNE, 0, 0, 0);
                        ir_emit(ir, IR_TO_BOOL, 0, 0, 0);
                        ir_emit(ir, IR_IF, 0, 0, 0);
                    }
                    ir_emit(ir, IR_SOURCE_PROTO, kind, new_target, out);
                    for wrapper in wrappers { ir_emit(ir, IR_END, 0, 0, 0); }
                }
            }
            if enter {
                low_leave_realm(ir, m, saved, shadow, invalid);
                if shadow && !invalid {
                    ir_emit(ir, IR_LOCAL_GET, out, 0, 0);
                    ir_emit(ir, IR_SHADOW_VALUE, 0, 0, 0);
                    ir_emit(ir, IR_LOCAL_SET, out, 0, 0);
                }
                if shadow { low_leave_realm(ir, m, outer, false, false); }
            }
            let done = 2 + guards;
            ir_emit(ir, IR_BR, if bucket >= 0 { done + 1 } else { done }, 0, 0);
            ir_emit(ir, IR_END, 0, 0, 0);
        }
        if bucket >= 0 { ir_emit(ir, IR_END, 0, 0, 0); }
        if prefix > 0 {
            // Re-invoking the wrapper would repeat observable coercions.
            // There is at least one source argument, so the intrinsic
            // cannot be the zero-argument constructor here.
            ir_emit(ir, IR_EVAL_UNMATCHED, -1, 0, 0);
        }
        if a.eval_callbacks >= 0 && kind == SOURCE_DIRECT {
            ir_emit(ir, IR_EVAL_UNMATCHED, args, 0, 0);
        }
        ir_emit(ir, IR_END, 0, 0, 0);
    }
    for i in guards { ir_emit(ir, IR_END, 0, 0, 0); }
    ir_emit(ir, IR_LOCAL_GET, callee, 0, 0);
    if e.kind == EXPR_CALL { ir_emit(ir, IR_LOCAL_GET, receiver, 0, 0); }
    if forwarding {
        ir_emit(ir, IR_LOCAL_GET, new_target, 0, 0);
        ir_emit(ir, IR_REST_ARR, 0, 0, 0);
        ir_emit(ir, IR_SUPER_CALL_SPREAD, 0, 0, 0);
    } else if spread {
        ir_emit(ir, IR_LOCAL_GET, list, 0, 0);
        ir_emit(ir, if e.kind == EXPR_NEW { IR_NEW_SPREAD } else { IR_CALL_SPREAD }, 0, 0, 0);
    } else {
        for i in e.c { ir_emit(ir, IR_LOCAL_GET, args + i, 0, 0); }
        ir_emit(ir, if e.kind == EXPR_NEW { IR_NEW } else { IR_CALL }, e.c, 0, 0);
    }
    ir_emit(ir, IR_LOCAL_SET, out, 0, 0);
    ir_emit(ir, IR_END, 0, 0, 0);
    ir_emit(ir, IR_LOCAL_GET, out, 0, 0);
}

// Lower expression leaving exactly one JSVal (i64) on the stack.
// How many values `target = target + a + b` adds to its target, or 0 for
// other assignments. It then is the same as `target += a`, and a text
// can grow in place. Sums of more values have to show that they are texts.
// The result is -1 for a template that starts with the target.
fn low_grows(m: const Model&, a: const Ast&, r: const Res&, e: Expr) -> i64 {
    if e.kind != EXPR_ASSIGN || e.op != AOP_EQ || (e.flags & EF_PAT_TARGET) != 0 { return 0; }
    let tgt = a.exprs[e.a];
    if tgt.kind == EXPR_MEMBER {
        if (tgt.flags & EF_COMPUTED) != 0 || !low_steady(a, r, tgt.a) && a.exprs[tgt.a].kind != EXPR_THIS { return 0; }
    } else if !low_steady(a, r, e.a) { return 0; }
    var count: i64 = 0;
    var text = false;
    var k = e.b;
    while a.exprs[k].kind == EXPR_BINARY && a.exprs[k].op == BOP_ADD {
        let value = a.exprs[a.exprs[k].b].kind;
        if value == EXPR_STR || value == EXPR_TEMPLATE { text = true; }
        count += 1;
        k = a.exprs[k].a;
    }
    let whole = a.exprs[e.b];
    if whole.kind == EXPR_TEMPLATE && whole.c < 0 && whole.b >= 3 && model_atom_bytes(m, a.ids[whole.a]).len == 0 {
        k = a.ids[whole.a + 1];
        count = -1;
    } else if count == 0 || count > 1 && !text { return 0; }
    let first = a.exprs[k];
    if first.kind != tgt.kind { return 0; }
    if tgt.kind == EXPR_IDENT { return if r.expr_binding[k] == r.expr_binding[e.a] && low_steady(a, r, k) { count } else { 0 }; }
    let object = a.exprs[tgt.a];
    if first.b != tgt.b || first.flags != tgt.flags || a.exprs[first.a].kind != object.kind { return 0; }
    if object.kind == EXPR_IDENT && (r.expr_binding[first.a] != r.expr_binding[tgt.a] || !low_steady(a, r, first.a)) { return 0; }
    return count;
}

// A name that always means the same variable.
fn low_steady(a: const Ast&, r: const Res&, id: i64) -> bool {
    if a.exprs[id].kind != EXPR_IDENT || r.expr_binding[id] < 0 || r.expr_with[id].len != 0 { return false; }
    let b = r.bindings[r.expr_binding[id]];
    return !b.is_global && !b.eval_decl && !b.script_lexical && b.kind != BK_IMPORT && b.kind != BK_SELF;
}

// Put the texts and values of a template together.
recursive fn low_template(lc: Lowerer&, m: Model&, a: const Ast&, r: const Res&, ir: IrModule&, ctx: LowerCtx&, first: i64, count: i64) {
    ir_emit(ir, IR_STR, a.ids[first], 0, 0);
    var i: i64 = 1;
    while i < count {
        low_named_expr(lc, m, a, r, ir, ctx, a.ids[first + i], -1);
        ir_emit(ir, IR_TO_STR, 0, 0, 0);
        ir_emit(ir, IR_ADD, 0, 0, 0);
        let next_str = a.ids[first + i + 1];
        if model_atom_bytes(m, next_str).len > 0 {
            ir_emit(ir, IR_STR, next_str, 0, 0);
            ir_emit(ir, IR_ADD, 0, 0, 0);
        }
        i += 2;
    }
}

// Push the values that an assignment adds to the target on the stack.
recursive fn low_grown(lc: Lowerer&, m: Model&, a: const Ast&, r: const Res&, ir: IrModule&, ctx: LowerCtx&, id: i64, count: i64) {
    if count == 0 { low_named_expr(lc, m, a, r, ir, ctx, id, -1); return; }
    if count < 0 {
        ir_emit(ir, IR_TO_STR, 0, 0, 0);
        low_template(lc, m, a, r, ir, ctx, a.exprs[id].a + 2, a.exprs[id].b - 2);
        return;
    }
    if count > 1 { ir_emit(ir, IR_LEAD, 0, 0, 0); }
    for i in count {
        var k = id;
        for skip in count - 1 - i { k = a.exprs[k].a; }
        low_named_expr(lc, m, a, r, ir, ctx, a.exprs[k].b, -1);
        if count > 1 { ir_emit(ir, IR_ADD, 0, 0, 0); }
    }
}

recursive fn low_expr(lc: Lowerer&, m: Model&, a: const Ast&, r: const Res&, ir: IrModule&, ctx: LowerCtx&, eid: i64) {
    low_named_expr(lc, m, a, r, ir, ctx, eid, -1);
}

fn low_super_home(ir: IrModule&, ctx: const LowerCtx&) {
    if ctx.home_uv >= 0 { ir_emit(ir, IR_UPVAL_GET, ctx.home_uv, 0, 0); }
    else { ir_emit(ir, IR_HOME_OBJECT, 0, 0, 0); }
}

fn low_super_base(a: const Ast&, ir: IrModule&, ctx: const LowerCtx&) {
    low_super_home(ir, ctx);
    if ctx.super_ctor || (ctx.func_id > 0 && (a.funcs[ctx.func_id - 1].flags & FN_CONSTRUCTOR) != 0) {
        ir_emit(ir, IR_PROP_GET, ATOM_PROTOTYPE, 0, 0);
    }
    ir_emit(ir, IR_GET_PROTO, 0, 0, 0);
}

fn low_super_receiver(ir: IrModule&, ctx: const LowerCtx&) {
    if ctx.super_this_uv >= 0 { ir_emit(ir, IR_UPVAL_GET, ctx.super_this_uv, 0, 0); ir_emit(ir, IR_CHECK_TDZ, 0, 0, 0); }
    else if ctx.this_cell >= 0 { ir_emit(ir, IR_CELL_GET, ctx.this_cell, 0, 0); ir_emit(ir, IR_CHECK_TDZ, 0, 0, 0); }
    else if ctx.this_local >= 0 { ir_emit(ir, IR_LOCAL_GET, ctx.this_local, 0, 0); ir_emit(ir, IR_CHECK_TDZ, 0, 0, 0); }
    else { ir_emit(ir, IR_THIS, 0, 0, 0); }
}

fn low_initialize_instance(ir: IrModule&, ctx: const LowerCtx&, uv: i64) {
    if uv < 0 { return; }
    ir_emit(ir, IR_UPVAL_GET, uv, 0, 0);
    low_super_receiver(ir, ctx);
    ir_emit(ir, IR_CALL, 0, 0, 0);
    ir_emit(ir, IR_POP, 0, 0, 0);
}

// A super reference has a lookup base distinct from the actual receiver.
// Keep both across RHS evaluation, including calls and suspension points.
recursive fn low_super_store(lc: Lowerer&, m: Model&, a: const Ast&, r: const Res&, ir: IrModule&, ctx: LowerCtx&, e: ExprNode, tgt: ExprNode) {
    let receiver = low_alloc_temp(ctx);
    low_super_receiver(ir, ctx);
    ir_emit(ir, IR_LOCAL_SET, receiver, 0, 0);
    let base = low_alloc_temp(ctx);
    let key = low_alloc_temp(ctx);
    let value = low_alloc_temp(ctx);
    let old = low_alloc_temp(ctx);
    if (tgt.flags & EF_COMPUTED) != 0 { low_expr(lc, m, a, r, ir, ctx, tgt.b); }
    else { ir_emit(ir, IR_STR, tgt.b, 0, 0); }
    ir_emit(ir, IR_LOCAL_SET, key, 0, 0);
    low_super_base(a, ir, ctx);
    ir_emit(ir, IR_LOCAL_SET, base, 0, 0);
    let update = e.kind == EXPR_UPDATE;
    let logical = !update && (e.op == AOP_AND || e.op == AOP_OR || e.op == AOP_NULLISH);
    if update || e.op != AOP_EQ {
        ir_emit(ir, IR_LOCAL_GET, base, 0, 0);
        ir_emit(ir, IR_LOCAL_GET, key, 0, 0);
        if (tgt.flags & EF_COMPUTED) != 0 {
            ir_emit(ir, IR_PROPERTY_KEY, base + 1, 0, 0);
            ir_emit(ir, IR_LOCAL_TEE, key, 0, 0);
        }
        ir_emit(ir, IR_LOCAL_GET, receiver, 0, 0);
        ir_emit(ir, IR_GET_RECEIVER, 0, 0, 0);
        if update {
            ir_emit(ir, IR_TO_NUM, 0, 0, 0);
            ir_emit(ir, IR_LOCAL_TEE, old, 0, 0);
            ir_emit(ir, if e.op == 0 { IR_INC_VAL } else { IR_DEC_VAL }, 0, 0, 0);
        } else if logical {
            ir_emit(ir, IR_LOCAL_TEE, value, 0, 0);
            if e.op == AOP_OR { ir_emit(ir, IR_NOT, 0, 0, 0); }
            ir_emit(ir, if e.op == AOP_NULLISH { IR_IS_NULLISH } else { IR_TO_BOOL }, 0, 0, 0);
            ir_emit(ir, IR_IF, 0, 0, 0);
            ctx.ctrl_depth += 1;
        }
    }
    if !update {
        low_expr(lc, m, a, r, ir, ctx, e.b);
        if e.op != AOP_EQ && !logical { ir_emit(ir, low_aop_to_ir(e.op), 0, 0, 0); }
    }
    ir_emit(ir, IR_LOCAL_SET, value, 0, 0);
    ir_emit(ir, IR_LOCAL_GET, base, 0, 0);
    ir_emit(ir, IR_LOCAL_GET, key, 0, 0);
    ir_emit(ir, IR_LOCAL_GET, value, 0, 0);
    ir_emit(ir, IR_LOCAL_GET, receiver, 0, 0);
    ir_emit(ir, IR_SET_RECEIVER, if ctx.is_strict { 1 } else { 0 }, 0, 0);
    if logical {
        ir_emit(ir, IR_POP, 0, 0, 0);
        ir_emit(ir, IR_END, 0, 0, 0);
        ctx.ctrl_depth -= 1;
        ir_emit(ir, IR_LOCAL_GET, value, 0, 0);
    } else if update && (e.flags & EF_PREFIX) == 0 {
        ir_emit(ir, IR_POP, 0, 0, 0);
        ir_emit(ir, IR_LOCAL_GET, old, 0, 0);
    }
}

// Only fixed, distinct data names can bypass DefineOwnProperty. Bound the
// duplicate check and round capacity to a power of two for later hash growth.
fn low_record_capacity(lc: Lowerer&, a: const Ast&, e: ExprNode) -> i64 {
    if e.b == 0 { return 0; }
    lc.record_epoch += 1;
    var capacity: i64 = 1;
    for i in e.b {
        let p = a.props[e.a+i];
        if p.kind != PROP_DATA || (p.flags & PF_COMPUTED) != 0 || p.key_atom == ATOM_PROTO { return 0; }
        // Each atom gets one stamp, reused across shapes. A rejected
        // literal cannot leave marks in the next literal's epoch.
        if p.key_atom >= lc.record_seen.len { lc.record_seen.resize(p.key_atom + 1, 0); }
        if lc.record_seen[p.key_atom] == lc.record_epoch { return 0; }
        lc.record_seen[p.key_atom] = lc.record_epoch;
        if i == capacity { capacity *= 2; }
    }
    return capacity;
}

// Dense primitive literals have no observable evaluation steps. Retain
// the dimensions so every evaluation creates new arrays and new rows.
fn low_literal_array(a: const Ast&, ir: IrModule&, array: ExprNode) -> bool {
    if array.b < 32 { return false; }
    var width: i64 = 0;
    let first = a.ids[array.a];
    if first >= 0 && a.exprs[first].kind == EXPR_ARRAY { width = a.exprs[first].b; }
    let start = ir.literals.len;
    for i in array.b {
        var index = array.a + i;
        if width > 0 {
            let row = a.ids[index];
            if row < 0 || a.exprs[row].kind != EXPR_ARRAY || a.exprs[row].b != width { break; }
            index = a.exprs[row].a;
        }
        let count = if width > 0 { width } else { 1 };
        for j in count {
            let eid = a.ids[index + j];
            if eid < 0 {
                ir.literals.push(IrLiteral { code: IR_ARR_HOLE });
                continue;
            }
            let e = a.exprs[eid];
            if e.kind == EXPR_STR { ir.literals.push(IrLiteral { code: IR_STR, atom: e.a }); }
            else if e.kind == EXPR_NUM { ir.literals.push(IrLiteral { code: IR_NUM, num: e.num }); }
            else if e.kind == EXPR_BOOL { ir.literals.push(IrLiteral { code: IR_BOOL, atom: e.a }); }
            else if e.kind == EXPR_NULL { ir.literals.push(IrLiteral { code: IR_NULL }); }
            else {
                ir.literals.resize(start, IrLiteral {});
                return false;
            }
        }
        if i + 1 == array.b {
            ir_emit(ir, IR_LITERAL_ARRAY, start, array.b, width);
            return true;
        }
    }
    ir.literals.resize(start, IrLiteral {});
    return false;
}

// NamedEvaluation only applies to the immediate anonymous definition.
// The inferred name is metadata and does not introduce a lexical binding.
recursive fn low_named_expr(lc: Lowerer&, m: Model&, a: const Ast&, r: const Res&, ir: IrModule&, ctx: LowerCtx&, eid: i64, inferred_name: i64) {
    if eid < 0 {
        ir_emit(ir, IR_UNDEF, 0, 0, 0);
        return;
    }
    let e = a.exprs[eid];

    if e.kind == EXPR_NULL { ir_emit(ir, IR_NULL, 0, 0, 0); return; }
    if e.kind == EXPR_BOOL { ir_emit(ir, IR_BOOL, e.a, 0, 0); return; }
    if e.kind == EXPR_NUM { ir_emit_num(ir, e.num); return; }
    if e.kind == EXPR_STR { ir_emit(ir, IR_STR, e.a, 0, 0); return; }
    if e.kind == EXPR_BIGINT { ir_emit(ir, IR_BIGINT, e.a, 0, 0); return; }
    if e.kind == EXPR_REGEX { ir_emit(ir, IR_REGEX, e.a, e.b, 0); return; }

    if e.kind == EXPR_MODULE_DATA { ir_emit(ir, IR_MODULE_DATA, e.a, e.b, 0); return; }
    if e.kind == EXPR_IMPORT {
        low_expr(lc, m, a, r, ir, ctx, e.a);
        if e.b >= 0 { low_expr(lc, m, a, r, ir, ctx, e.b); } else { ir_emit(ir, IR_UNDEF, 0, 0, 0); }
        ir_emit(ir, IR_DYNAMIC_IMPORT, e.c, e.op, 0);
        return;
    }
    if e.kind == EXPR_META { ir_emit(ir, IR_MODULE_GET, e.c, 1, 0); return; }
    if e.kind == EXPR_THIS {
        if ctx.this_local >= 0 {
            low_super_receiver(ir, ctx);
            return;
        }
        let uv = r.expr_upval[eid];
        if uv >= 0 {
            ir_emit(ir, IR_UPVAL_GET, uv, 0, 0);
            ir_emit(ir, IR_CHECK_TDZ, 0, 0, 0);
        } else {
            ir_emit(ir, IR_THIS, 0, 0, 0);
        }
        return;
    }
    if e.kind == EXPR_NEW_TARGET {
        if ctx.target_uv >= 0 { ir_emit(ir, IR_UPVAL_GET, ctx.target_uv, 0, 0); }
        else { ir_emit(ir, IR_NEW_TARGET, 0, 0, 0); }
        return;
    }
    if e.kind == EXPR_SUPER {
        if ctx.cur_class_id >= 0 {
            ir_emit(ir, IR_HOME_OBJECT, 0, 0, 0);
            ir_emit(ir, IR_GET_PROTO, 0, 0, 0);
        } else {
            ir_emit(ir, IR_UNDEF, 0, 0, 0);
        }
        return;
    }

    if e.kind == EXPR_IDENT {
        let base = low_with_receiver(ir, r, ctx, r.expr_with[eid], e.a);
        low_ident_read(ir, r, eid, e.a, base, 0);
        return;
    }

    if e.kind == EXPR_CHAIN {
        low_chain(lc, m, a, r, ir, ctx, e.a, -1, false);
        return;
    }

    if e.kind == EXPR_ARRAY {
        if low_literal_array(a, ir, e) { return; }
        if e.b == 1 && a.ids[e.a] >= 0 && a.exprs[a.ids[e.a]].kind == EXPR_SPREAD {
            low_expr(lc, m, a, r, ir, ctx, a.exprs[a.ids[e.a]].a);
            ir_emit(ir, IR_ITER_TO_ARR, 0, 0, 0);
            return;
        }
        ir_emit(ir, IR_NEW_ARR, e.b, 0, 0);
        for i in e.b {
            let elem = a.ids[e.a + i];
            if elem < 0 {
                ir_emit(ir, IR_ARR_HOLE, 0, 0, 0);
            } else if a.exprs[elem].kind == EXPR_SPREAD {
                low_expr(lc, m, a, r, ir, ctx, a.exprs[elem].a);
                ir_emit(ir, IR_ARR_SPREAD, 0, 0, 0);
            } else {
                low_expr(lc, m, a, r, ir, ctx, elem);
                ir_emit(ir, IR_ARR_PUSH, 0, 0, 0);
            }
        }
        return;
    }

    if e.kind == EXPR_OBJECT {
        let capacity = low_record_capacity(lc, a, e);
        let keys = ir.record_keys.len;
        if capacity != 0 {
            for i in e.b { ir.record_keys.push(a.props[e.a+i].key_atom); }
        }
        ir_emit(ir, IR_NEW_OBJ, capacity, keys, ir.record_keys.len - keys);
        var home: i64 = 0;
        for i in e.b {
            let k = a.props[e.a+i].kind;
            if k == PROP_METHOD || k == PROP_GET || k == PROP_SET {
                home = low_alloc_temp(ctx) + 1;
                ir_emit(ir, IR_LOCAL_TEE, home-1, 0, 0);
                break;
            }
        }
        for i in e.b {
            let p = a.props[e.a + i];
            if p.kind == PROP_SPREAD {
                low_expr(lc, m, a, r, ir, ctx, p.val_expr);
                ir_emit(ir, IR_OBJ_SPREAD, 0, 0, 0);
            } else if p.kind == PROP_GET || p.kind == PROP_SET {
                let fid = p.val_expr + 1;
                lc.func_owner_class[fid] = ctx.cur_class_id;
                lc.pending_funcs.push(fid);
                if (p.flags & PF_COMPUTED) != 0 {
                    low_expr(lc, m, a, r, ir, ctx, p.key_expr);
                } else {
                    ir_emit(ir, IR_STR, p.key_atom, 0, 0);
                }
                ir_emit(ir, IR_CLOSURE, fid, home, 0);
                ir_emit(ir, IR_DEF_ACCESSOR, if p.kind == PROP_GET { 0 } else { 1 }, 0, 0);
            } else if p.kind == PROP_METHOD {
                let fid = p.val_expr + 1;
                lc.func_owner_class[fid] = ctx.cur_class_id;
                lc.pending_funcs.push(fid);
                if (p.flags & PF_COMPUTED) != 0 {
                    low_expr(lc, m, a, r, ir, ctx, p.key_expr);
                    ir_emit(ir, IR_CLOSURE, fid, home, 0);
                    ir_emit(ir, IR_DEF_ELEM, 0, 0, 1);
                } else {
                    ir_emit(ir, IR_CLOSURE, fid, home, 0);
                    ir_emit(ir, IR_DEF_PROP, p.key_atom, 0, 0);
                }
            } else {
                if (p.flags & PF_COMPUTED) != 0 {
                    low_expr(lc, m, a, r, ir, ctx, p.key_expr);
                    ir_emit(ir, IR_PROPERTY_KEY, 0, 0, 0);
                    low_computed_value(lc, m, a, r, ir, ctx, p.val_expr);
                    ir_emit(ir, IR_DEF_ELEM, 0, 0, 0);
                } else if p.key_atom == ATOM_PROTO && (p.flags & PF_SHORTHAND) == 0 {
                    low_expr(lc, m, a, r, ir, ctx, p.val_expr);
                    ir_emit(ir, IR_SET_PROTO, 0, 0, 0);
                } else {
                    low_named_expr(lc, m, a, r, ir, ctx, p.val_expr, p.key_atom);
                    ir_emit(ir, IR_DEF_PROP, p.key_atom, 0, if capacity != 0 { 1 } else { 0 });
                }
            }
        }
        return;
    }

    if e.kind == EXPR_FUNC {
        let fid = e.a + 1;
        lc.func_owner_class[fid] = ctx.cur_class_id;
        lc.pending_funcs.push(fid);
        let name = if a.funcs[e.a].name_atom < 0 { inferred_name } else { -1 };
        ir_emit(ir, IR_CLOSURE, fid, 0, name + 1);
        return;
    }

    if e.kind == EXPR_CLASS {
        low_class_expr(lc, m, a, r, ir, ctx, e.a, inferred_name);
        return;
    }

    if e.kind == EXPR_TEMPLATE {
        if e.c >= 0 {
            // Tagged template: tag(strings_arr, expr0, expr1, ...).
            let tag_e = a.exprs[e.c];
            let this_tmp = low_alloc_temp(ctx);
            if tag_e.kind == EXPR_MEMBER {
                low_expr(lc, m, a, r, ir, ctx, tag_e.a);
                ir_emit(ir, IR_LOCAL_TEE, this_tmp, 0, 0);
                if (tag_e.flags & EF_COMPUTED) != 0 {
                    low_expr(lc, m, a, r, ir, ctx, tag_e.b);
                    ir_emit(ir, IR_ELEM_GET, 0, 0, 0);
                } else {
                    ir_emit(ir, IR_PROP_GET, tag_e.b, 0, 0);
                }
                ir_emit(ir, IR_LOCAL_GET, this_tmp, 0, 0);
            } else {
                low_expr(lc, m, a, r, ir, ctx, e.c);
                ir_emit(ir, IR_UNDEF, 0, 0, 0);
            }
            let offset = ir.template_atoms.len;
            let count = (e.b + 1) / 2;
            for k in count {
                ir.template_atoms.push(a.ids[e.a + k * 2]);
                ir.template_atoms.push(a.ids[e.d + k]);
            }
            ir_emit(ir, IR_TEMPLATE, offset, count, r.expr_upval[eid] + 1);
            // Evaluate expression args.
            var argc: i64 = 1;
            var j: i64 = 1;
            while j < e.b {
                low_expr(lc, m, a, r, ir, ctx, a.ids[e.a + j]);
                argc += 1;
                j += 2;
            }
            ir_emit(ir, IR_CALL, argc, 0, 0);
            return;
        }
        // Untagged template literal: concatenate strings and expressions.
        low_template(lc, m, a, r, ir, ctx, e.a, e.b);
        return;
    }

    if e.kind == EXPR_MEMBER {
        if a.exprs[e.a].kind == EXPR_SUPER {
            // GetThisBinding precedes key evaluation, which may change the
            // home object's prototype before GetSuperBase.
            let receiver = low_alloc_temp(ctx);
            low_super_receiver(ir, ctx);
            ir_emit(ir, IR_LOCAL_SET, receiver, 0, 0);
            if (e.flags & EF_COMPUTED) != 0 {
                let key = low_alloc_temp(ctx);
                low_expr(lc, m, a, r, ir, ctx, e.b);
                ir_emit(ir, IR_LOCAL_SET, key, 0, 0);
                low_super_base(a, ir, ctx);
                ir_emit(ir, IR_LOCAL_GET, key, 0, 0);
            } else {
                low_super_base(a, ir, ctx);
                ir_emit(ir, IR_STR, e.b, 0, 0);
            }
            ir_emit(ir, IR_LOCAL_GET, receiver, 0, 0);
            ir_emit(ir, IR_GET_RECEIVER, 0, 0, 0);
            return;
        } else {
            low_expr(lc, m, a, r, ir, ctx, e.a);
        }
        if (e.flags & EF_COMPUTED) != 0 {
            low_expr(lc, m, a, r, ir, ctx, e.b);
            let bid = r.expr_binding[e.a];
            let record = a.exprs[e.a].kind == EXPR_IDENT && bid >= 0 && bid < lc.record_binding.len && lc.record_binding[bid];
            ir_emit(ir, IR_ELEM_GET, if record { 1 } else { 0 }, 0, 0);
        } else {
            let prop = if (e.flags & EF_PRIVATE) != 0 { low_private_ref(r, eid) } else { e.b };
            ir_emit(ir, IR_PROP_GET, prop, 0, 0);
        }
        return;
    }

    if e.kind == EXPR_CALL {
        let ce = a.exprs[e.a];
        // Fast path for unshadowed `print(...)` and `console.log(...)`!
        let is_fast_print = ce.kind == EXPR_IDENT && ce.a == ATOM_PRINT && r.expr_binding[e.a] < 0 && r.expr_with[e.a].len == 0 && !lc.print_shadowed && !low_has_spread_arg(a, e.b, e.c);
        var is_fast_console_log = false;
        if ce.kind == EXPR_MEMBER && (ce.flags & EF_COMPUTED) == 0 && ce.b == ATOM_LOG && !lc.console_shadowed && !low_has_spread_arg(a, e.b, e.c) {
            let obj_e = a.exprs[ce.a];
            if obj_e.kind == EXPR_IDENT && obj_e.a == ATOM_CONSOLE && r.expr_binding[ce.a] < 0 && r.expr_with[ce.a].len == 0 {
                is_fast_console_log = true;
            }
        }
        if is_fast_print || is_fast_console_log {
            if e.c == 1 && a.exprs[a.ids[e.b]].kind == EXPR_STR {
                ir_emit(ir, IR_PRINT_STR_LIT, a.exprs[a.ids[e.b]].a, 0, 0);
                ir_emit(ir, IR_UNDEF, 0, 0, 0);
                return;
            }
            for i in e.c { low_expr(lc, m, a, r, ir, ctx, a.ids[e.b + i]); }
            ir_emit(ir, IR_PRINT_ARGS, e.c, 0, 0);
            return;
        }
        // `super(...)` constructor call.
        if ce.kind == EXPR_SUPER {
            low_super_home(ir, ctx);
            ir_emit(ir, IR_GET_PROTO, 0, 0, 0);
            if ctx.target_uv >= 0 { ir_emit(ir, IR_UPVAL_GET, ctx.target_uv, 0, 0); }
            else { ir_emit(ir, IR_NEW_TARGET, 0, 0, 0); }
            if low_has_spread_arg(a, e.b, e.c) {
                low_push_args_array(lc, m, a, r, ir, ctx, e.b, e.c);
                ir_emit(ir, IR_SUPER_CALL_SPREAD, 0, 0, 0);
            } else {
                for i in e.c { low_expr(lc, m, a, r, ir, ctx, a.ids[e.b + i]); }
                ir_emit(ir, IR_SUPER_CALL, e.c, 0, 0);
            }
            if ctx.this_local >= 0 {
                ir_emit(ir, IR_LOCAL_TEE, ctx.this_local, 0, 0);
            }
            low_initialize_instance(ir, ctx, r.funcs[ctx.func_id].initializer_uv);
            return;
        }
        low_callee(lc, m, a, r, ir, ctx, e.a);
        if e.source_kind != 0 { low_source_call(lc, m, a, r, ir, ctx, e); return; }
        if e.d >= 0 {
            // Keep the original argument for an overridden start method.
            // Substitute once in source order and pass the same primitive
            // strings to the linked host entry for numeric validation.
            let text = a.exprs[a.ids[e.b]];
            let arity = a.funcs[e.d].params_len;
            let args = ctx.next_local;
            ctx.next_local += arity;
            if text.kind == EXPR_STR { ir_emit(ir, IR_STR, text.a, 0, 0); }
            else {
                ir_emit(ir, IR_STR, a.ids[text.a], 0, 0);
                for i in arity {
                    low_expr(lc, m, a, r, ir, ctx, a.ids[text.a + 2*i + 1]);
                    ir_emit(ir, IR_TO_STR, 0, 0, 0);
                    ir_emit(ir, IR_LOCAL_TEE, args + i, 0, 0);
                    ir_emit(ir, IR_ADD, 0, 0, 0);
                    ir_emit(ir, IR_STR, a.ids[text.a + 2*i + 2], 0, 0);
                    ir_emit(ir, IR_ADD, 0, 0, 0);
                }
            }
            lc.pending_funcs.push(e.d + 1);
            ir_emit(ir, IR_CLOSURE, e.d + 1, 0, 0);
            for i in arity { ir_emit(ir, IR_LOCAL_GET, args + i, 0, 0); }
            ir_emit(ir, IR_AGENT_START, arity, 0, 0);
            return;
        }
        if low_has_spread_arg(a, e.b, e.c) {
            low_push_args_array(lc, m, a, r, ir, ctx, e.b, e.c);
            ir_emit(ir, IR_CALL_SPREAD, 0, 0, 0);
        } else {
            let hint_fid = low_call_hint(lc, a, r, e.a);
            for i in e.c { low_expr(lc, m, a, r, ir, ctx, a.ids[e.b + i]); }
            ir_emit(ir, IR_CALL, e.c, hint_fid, low_method_hint(m, ce, e.c));
        }
        if ctx.func_id > 0 && (a.funcs[ctx.func_id - 1].flags & FN_AGENT_CALLBACK) != 0 &&
           ce.kind == EXPR_MEMBER && (ce.flags & EF_COMPUTED) == 0 && model_atom_bytes(m, ce.b) == "wait" &&
           a.exprs[ce.a].kind == EXPR_IDENT && model_atom_bytes(m, a.exprs[ce.a].a) == "Atomics" && r.expr_binding[ce.a] < 0 {
            low_await(ir, ctx);
        }
        return;
    }

    if e.kind == EXPR_NEW {
        low_expr(lc, m, a, r, ir, ctx, e.a);
        if e.source_kind != 0 { low_source_call(lc, m, a, r, ir, ctx, e); return; }
        if low_has_spread_arg(a, e.b, e.c) {
            low_push_args_array(lc, m, a, r, ir, ctx, e.b, e.c);
            ir_emit(ir, IR_NEW_SPREAD, 0, 0, 0);
        } else {
            for i in e.c { low_expr(lc, m, a, r, ir, ctx, a.ids[e.b + i]); }
            ir_emit(ir, IR_NEW, e.c, 0, 0);
        }
        return;
    }

    if e.kind == EXPR_UNARY {
        if (e.op == UOP_TYPEOF || e.op == UOP_DELETE) && e.a >= 0 && a.exprs[e.a].kind == EXPR_IDENT && r.expr_with[e.a].len > 0 {
            let atom = a.exprs[e.a].a;
            let base = low_with_receiver(ir, r, ctx, r.expr_with[e.a], atom);
            low_ident_read(ir, r, e.a, atom, base, e.op);
            return;
        }
        if e.op == UOP_TYPEOF && e.a >= 0 && a.exprs[e.a].kind == EXPR_IDENT {
            let bid = r.expr_binding[e.a];
            if bid < 0 {
                let atom = a.exprs[e.a].a;
                if atom == ATOM_UNDEFINED { ir_emit(ir, IR_STR, model_intern(m, "undefined"), 0, 0); return; }
                ir_emit(ir, IR_GLOBAL_TYPEOF, atom, 0, 0);
                return;
            }
        }
        if e.op == UOP_DELETE {
            let arg = a.exprs[e.a];
            if arg.kind == EXPR_CHAIN && a.exprs[arg.a].kind == EXPR_MEMBER {
                low_chain(lc, m, a, r, ir, ctx, arg.a, -1, true);
                return;
            }
            if arg.kind == EXPR_MEMBER {
                if a.exprs[arg.a].kind == EXPR_SUPER {
                    // GetThisBinding precedes evaluating the key. Deleting
                    // a super reference throws before ToPropertyKey.
                    low_super_receiver(ir, ctx);
                    ir_emit(ir, IR_POP, 0, 0, 0);
                    if (arg.flags & EF_COMPUTED) != 0 {
                        low_expr(lc, m, a, r, ir, ctx, arg.b);
                        ir_emit(ir, IR_POP, 0, 0, 0);
                    }
                    ir_emit(ir, IR_THROW_ERR, model_intern(m, "Cannot delete a super property"), 2, 0);
                    ir_emit(ir, IR_UNDEF, 0, 0, 0);
                    return;
                }
                low_expr(lc, m, a, r, ir, ctx, arg.a);
                if (arg.flags & EF_COMPUTED) != 0 {
                    low_expr(lc, m, a, r, ir, ctx, arg.b);
                    ir_emit(ir, IR_ELEM_DEL, 0, 0, 0);
                } else {
                    ir_emit(ir, IR_PROP_DEL, arg.b, 0, 0);
                }
                return;
            }
            if arg.kind == EXPR_IDENT {
                if r.expr_binding[e.a] < 0 && r.expr_with[e.a].len == 0 {
                    ir_emit(ir, IR_GLOBAL_DEL, arg.a, 0, 0);
                } else {
                    ir_emit(ir, IR_BOOL, 0, 0, 0);
                }
                return;
            }
            low_expr(lc, m, a, r, ir, ctx, e.a);
            ir_emit(ir, IR_POP, 0, 0, 0);
            ir_emit(ir, IR_BOOL, 1, 0, 0);
            return;
        }
        low_expr(lc, m, a, r, ir, ctx, e.a);
        if e.op == UOP_PLUS { ir_emit(ir, IR_POS, 0, 0, 0); }
        else if e.op == UOP_NEG { ir_emit(ir, IR_NEG, 0, 0, 0); }
        else if e.op == UOP_NOT { ir_emit(ir, IR_NOT, 0, 0, 0); }
        else if e.op == UOP_BITNOT { ir_emit(ir, IR_BITNOT, 0, 0, 0); }
        else if e.op == UOP_TYPEOF { ir_emit(ir, IR_TYPEOF, 0, 0, 0); }
        else if e.op == UOP_VOID { ir_emit(ir, IR_POP, 0, 0, 0); ir_emit(ir, IR_UNDEF, 0, 0, 0); }
        return;
    }

    // Annex B throws after evaluating the call, before ToNumeric or RHS
    // evaluation. The result occupies the usual expression stack slot.
    if (e.kind == EXPR_UPDATE || (e.kind == EXPR_ASSIGN && (e.flags & EF_PAT_TARGET) == 0)) && a.exprs[e.a].kind == EXPR_CALL {
        low_expr(lc, m, a, r, ir, ctx, e.a);
        ir_emit(ir, IR_THROW_ERR, model_intern(m, "Invalid assignment target"), 2, 0);
        return;
    }
    if e.kind == EXPR_UPDATE {
        let is_prefix = (e.flags & EF_PREFIX) != 0;
        let inc_op = if e.op == 0 { IR_INC_VAL } else { IR_DEC_VAL };
        let tgt = a.exprs[e.a];
        if tgt.kind == EXPR_MEMBER && a.exprs[tgt.a].kind == EXPR_SUPER {
            low_super_store(lc, m, a, r, ir, ctx, e, tgt);
            return;
        }
        let old_tmp = low_alloc_temp(ctx);
        let new_tmp = low_alloc_temp(ctx);
        if tgt.kind == EXPR_IDENT {
            let base = low_with_receiver(ir, r, ctx, r.expr_with[e.a], tgt.a);
            let bid = r.expr_binding[e.a];
            low_ident_read(ir, r, e.a, tgt.a, base, 0);
            ir_emit(ir, IR_TO_NUM, 0, 0, 0);
            ir_emit(ir, IR_LOCAL_TEE, old_tmp, 0, 0);
            ir_emit(ir, inc_op, 0, 0, 0);
            ir_emit(ir, IR_LOCAL_TEE, new_tmp, 0, 0);
            low_ident_write(ir, m, r, ctx, tgt.a, bid, r.expr_upval[e.a], base, false, false);
        } else if tgt.kind == EXPR_MEMBER {
            let obj_tmp = low_alloc_temp(ctx);
            low_expr(lc, m, a, r, ir, ctx, tgt.a);
            ir_emit(ir, IR_LOCAL_SET, obj_tmp, 0, 0);
            if (tgt.flags & EF_COMPUTED) != 0 {
                let key_tmp = low_alloc_temp(ctx);
                low_expr(lc, m, a, r, ir, ctx, tgt.b);
                ir_emit(ir, IR_PROPERTY_KEY, obj_tmp + 1, 0, 0);
                ir_emit(ir, IR_LOCAL_SET, key_tmp, 0, 0);
                ir_emit(ir, IR_LOCAL_GET, obj_tmp, 0, 0);
                ir_emit(ir, IR_LOCAL_GET, key_tmp, 0, 0);
                ir_emit(ir, IR_ELEM_GET, 0, 0, 0);
                ir_emit(ir, IR_TO_NUM, 0, 0, 0);
                ir_emit(ir, IR_LOCAL_TEE, old_tmp, 0, 0);
                ir_emit(ir, inc_op, 0, 0, 0);
                ir_emit(ir, IR_LOCAL_SET, new_tmp, 0, 0);
                ir_emit(ir, IR_LOCAL_GET, obj_tmp, 0, 0);
                ir_emit(ir, IR_LOCAL_GET, key_tmp, 0, 0);
                ir_emit(ir, IR_LOCAL_GET, new_tmp, 0, 0);
                ir_emit(ir, IR_ELEM_SET, 0, if ctx.is_strict { 1 } else { 0 }, 0);
                ir_emit(ir, IR_POP, 0, 0, 0);
            } else {
                let prop = if (tgt.flags & EF_PRIVATE) != 0 { low_private_ref(r, e.a) } else { tgt.b };
                ir_emit(ir, IR_LOCAL_GET, obj_tmp, 0, 0);
                ir_emit(ir, IR_PROP_GET, prop, 0, 0);
                ir_emit(ir, IR_TO_NUM, 0, 0, 0);
                ir_emit(ir, IR_LOCAL_TEE, old_tmp, 0, 0);
                ir_emit(ir, inc_op, 0, 0, 0);
                ir_emit(ir, IR_LOCAL_SET, new_tmp, 0, 0);
                ir_emit(ir, IR_LOCAL_GET, obj_tmp, 0, 0);
                ir_emit(ir, IR_LOCAL_GET, new_tmp, 0, 0);
                ir_emit(ir, IR_PROP_SET, prop, if ctx.is_strict { 1 } else { 0 }, 0);
                ir_emit(ir, IR_POP, 0, 0, 0);
            }
        }
        ir_emit(ir, IR_LOCAL_GET, if is_prefix { new_tmp } else { old_tmp }, 0, 0);
        return;
    }

    if e.kind == EXPR_BINARY {
        low_expr(lc, m, a, r, ir, ctx, e.a);
        low_expr(lc, m, a, r, ir, ctx, e.b);
        ir_emit(ir, low_binop_to_ir(e.op), 0, 0, 0);
        return;
    }

    if e.kind == EXPR_PRIVATE_IN {
        let k = low_private_ref(r, eid);
        ir_emit(ir, IR_STR, k, 0, 0);
        low_expr(lc, m, a, r, ir, ctx, e.b);
        ir_emit(ir, IR_IN, 0, 0, 0);
        return;
    }

    if e.kind == EXPR_LOGICAL {
        let tmp = low_alloc_temp(ctx);
        low_expr(lc, m, a, r, ir, ctx, e.a);
        ir_emit(ir, IR_LOCAL_TEE, tmp, 0, 0);
        if e.op == LOP_AND {
            ir_emit(ir, IR_TO_BOOL, 0, 0, 0);
            ir_emit(ir, IR_IF_VAL, 0, 0, 0);
            ctx.ctrl_depth += 1;
            low_expr(lc, m, a, r, ir, ctx, e.b);
            ir_emit(ir, IR_ELSE, 0, 0, 0);
            ir_emit(ir, IR_LOCAL_GET, tmp, 0, 0);
            ir_emit(ir, IR_END, 0, 0, 0);
            ctx.ctrl_depth -= 1;
        } else if e.op == LOP_OR {
            ir_emit(ir, IR_TO_BOOL, 0, 0, 0);
            ir_emit(ir, IR_IF_VAL, 0, 0, 0);
            ctx.ctrl_depth += 1;
            ir_emit(ir, IR_LOCAL_GET, tmp, 0, 0);
            ir_emit(ir, IR_ELSE, 0, 0, 0);
            low_expr(lc, m, a, r, ir, ctx, e.b);
            ir_emit(ir, IR_END, 0, 0, 0);
            ctx.ctrl_depth -= 1;
        } else {
            // Nullish coalescing `??`
            ir_emit(ir, IR_IS_NULLISH, 0, 0, 0);
            ir_emit(ir, IR_IF_VAL, 0, 0, 0);
            ctx.ctrl_depth += 1;
            low_expr(lc, m, a, r, ir, ctx, e.b);
            ir_emit(ir, IR_ELSE, 0, 0, 0);
            ir_emit(ir, IR_LOCAL_GET, tmp, 0, 0);
            ir_emit(ir, IR_END, 0, 0, 0);
            ctx.ctrl_depth -= 1;
        }
        return;
    }

    if e.kind == EXPR_COND {
        low_expr(lc, m, a, r, ir, ctx, e.a);
        ir_emit(ir, IR_TO_BOOL, 0, 0, 0);
        ir_emit(ir, IR_IF_VAL, 0, 0, 0);
        ctx.ctrl_depth += 1;
        low_expr(lc, m, a, r, ir, ctx, e.b);
        ir_emit(ir, IR_ELSE, 0, 0, 0);
        low_expr(lc, m, a, r, ir, ctx, e.c);
        ir_emit(ir, IR_END, 0, 0, 0);
        ctx.ctrl_depth -= 1;
        return;
    }

    if e.kind == EXPR_ASSIGN {
        if (e.flags & EF_PAT_TARGET) != 0 {
            let tmp = low_alloc_temp(ctx);
            low_expr(lc, m, a, r, ir, ctx, e.b);
            ir_emit(ir, IR_LOCAL_TEE, tmp, 0, 0);
            low_pat_assign(lc, m, a, r, ir, ctx, e.a, false);
            ir_emit(ir, IR_LOCAL_GET, tmp, 0, 0);
            return;
        }
        let tgt = a.exprs[e.a];
        if tgt.kind == EXPR_MEMBER && a.exprs[tgt.a].kind == EXPR_SUPER {
            low_super_store(lc, m, a, r, ir, ctx, e, tgt);
            return;
        }
        let grows = low_grows(m, a, r, e);
        let aop = if grows != 0 { AOP_ADD } else { e.op };
        let is_log = e.op == AOP_AND || e.op == AOP_OR || e.op == AOP_NULLISH;
        if tgt.kind == EXPR_IDENT {
            let base = low_with_receiver(ir, r, ctx, r.expr_with[e.a], tgt.a);
            let bid = r.expr_binding[e.a];
            let inferred = if (tgt.flags & EF_PAREN) == 0 { tgt.a } else { -1 };
            if aop == AOP_EQ {
                let tmp = low_alloc_temp(ctx);
                // ResolveBinding precedes RHS evaluation, but PutValue
                // throws only afterwards. The RHS may create this name.
                var bound: i64 = -1;
                if ctx.is_strict && bid < 0 && base < 0 {
                    bound = low_alloc_temp(ctx);
                    ir_emit(ir, IR_GLOBAL_HAS, tgt.a, 0, 0);
                    ir_emit(ir, IR_LOCAL_SET, bound, 0, 0);
                }
                low_named_expr(lc, m, a, r, ir, ctx, e.b, inferred);
                if bound >= 0 {
                    ir_emit(ir, IR_LOCAL_GET, bound, 0, 0);
                    ir_emit(ir, IR_NOT, 0, 0, 0);
                    ir_emit(ir, IR_TO_BOOL, 0, 0, 0);
                    ir_emit(ir, IR_IF, 0, 0, 0);
                    ir_emit(ir, IR_THROW_ERR, model_intern(m, "Assignment to undeclared variable in strict mode"), 2, 0);
                    ir_emit(ir, IR_END, 0, 0, 0);
                }
                ir_emit(ir, IR_LOCAL_TEE, tmp, 0, 0);
                low_ident_write(ir, m, r, ctx, tgt.a, bid, r.expr_upval[e.a], base, false, true);
                ir_emit(ir, IR_LOCAL_GET, tmp, 0, 0);
                return;
            }
            let tmp = low_alloc_temp(ctx);
            low_ident_read(ir, r, e.a, tgt.a, base, 0);
            if is_log {
                ir_emit(ir, IR_LOCAL_TEE, tmp, 0, 0);
                if e.op == AOP_AND { ir_emit(ir, IR_TO_BOOL, 0, 0, 0); }
                else if e.op == AOP_OR { ir_emit(ir, IR_NOT, 0, 0, 0); ir_emit(ir, IR_TO_BOOL, 0, 0, 0); }
                else { ir_emit(ir, IR_IS_NULLISH, 0, 0, 0); }
                ir_emit(ir, IR_IF, 0, 0, 0);
                ctx.ctrl_depth += 1;
                low_named_expr(lc, m, a, r, ir, ctx, e.b, inferred);
                ir_emit(ir, IR_LOCAL_TEE, tmp, 0, 0);
                low_ident_write(ir, m, r, ctx, tgt.a, bid, r.expr_upval[e.a], base, false, false);
                ir_emit(ir, IR_END, 0, 0, 0);
                ctx.ctrl_depth -= 1;
                ir_emit(ir, IR_LOCAL_GET, tmp, 0, 0);
                return;
            }
            low_grown(lc, m, a, r, ir, ctx, e.b, grows);
            ir_emit(ir, low_aop_to_ir(aop), 0, 0, 0);
            ir_emit(ir, IR_LOCAL_TEE, tmp, 0, 0);
            low_ident_write(ir, m, r, ctx, tgt.a, bid, r.expr_upval[e.a], base, false, false);
            ir_emit(ir, IR_LOCAL_GET, tmp, 0, 0);
            return;
        }
        if tgt.kind == EXPR_MEMBER {
            let obj_tmp = low_alloc_temp(ctx);
            low_expr(lc, m, a, r, ir, ctx, tgt.a);
            ir_emit(ir, IR_LOCAL_SET, obj_tmp, 0, 0);
            if (tgt.flags & EF_COMPUTED) != 0 {
                let key_tmp = low_alloc_temp(ctx);
                low_expr(lc, m, a, r, ir, ctx, tgt.b);
                // PutValue of a simple assignment converts after the RHS.
                // A read-modify-write retains the key converted by GetValue.
                if aop != AOP_EQ { ir_emit(ir, IR_PROPERTY_KEY, obj_tmp + 1, 0, 0); }
                ir_emit(ir, IR_LOCAL_SET, key_tmp, 0, 0);
                if aop == AOP_EQ {
                    ir_emit(ir, IR_LOCAL_GET, obj_tmp, 0, 0);
                    ir_emit(ir, IR_LOCAL_GET, key_tmp, 0, 0);
                    low_expr(lc, m, a, r, ir, ctx, e.b);
                    ir_emit(ir, IR_ELEM_SET, 0, if ctx.is_strict { 1 } else { 0 }, 0);
                    return;
                }
                let val_tmp = low_alloc_temp(ctx);
                ir_emit(ir, IR_LOCAL_GET, obj_tmp, 0, 0);
                ir_emit(ir, IR_LOCAL_GET, key_tmp, 0, 0);
                ir_emit(ir, IR_ELEM_GET, 0, 0, 0);
                if is_log {
                    ir_emit(ir, IR_LOCAL_TEE, val_tmp, 0, 0);
                    if e.op == AOP_AND { ir_emit(ir, IR_TO_BOOL, 0, 0, 0); }
                    else if e.op == AOP_OR { ir_emit(ir, IR_NOT, 0, 0, 0); ir_emit(ir, IR_TO_BOOL, 0, 0, 0); }
                    else { ir_emit(ir, IR_IS_NULLISH, 0, 0, 0); }
                    ir_emit(ir, IR_IF, 0, 0, 0);
                    ctx.ctrl_depth += 1;
                    ir_emit(ir, IR_LOCAL_GET, obj_tmp, 0, 0);
                    ir_emit(ir, IR_LOCAL_GET, key_tmp, 0, 0);
                    low_expr(lc, m, a, r, ir, ctx, e.b);
                    ir_emit(ir, IR_ELEM_SET, 0, if ctx.is_strict { 1 } else { 0 }, 0);
                    ir_emit(ir, IR_LOCAL_SET, val_tmp, 0, 0);
                    ir_emit(ir, IR_END, 0, 0, 0);
                    ctx.ctrl_depth -= 1;
                    ir_emit(ir, IR_LOCAL_GET, val_tmp, 0, 0);
                    return;
                }
                low_expr(lc, m, a, r, ir, ctx, e.b);
                ir_emit(ir, low_aop_to_ir(aop), 0, 0, 0);
                ir_emit(ir, IR_LOCAL_SET, val_tmp, 0, 0);
                ir_emit(ir, IR_LOCAL_GET, obj_tmp, 0, 0);
                ir_emit(ir, IR_LOCAL_GET, key_tmp, 0, 0);
                ir_emit(ir, IR_LOCAL_GET, val_tmp, 0, 0);
                ir_emit(ir, IR_ELEM_SET, 0, if ctx.is_strict { 1 } else { 0 }, 0);
                return;
            }
            let prop = if (tgt.flags & EF_PRIVATE) != 0 { low_private_ref(r, e.a) } else { tgt.b };
            if aop == AOP_EQ {
                ir_emit(ir, IR_LOCAL_GET, obj_tmp, 0, 0);
                low_expr(lc, m, a, r, ir, ctx, e.b);
                ir_emit(ir, IR_PROP_SET, prop, if ctx.is_strict { 1 } else { 0 }, 0);
                return;
            }
            let val_tmp = low_alloc_temp(ctx);
            ir_emit(ir, IR_LOCAL_GET, obj_tmp, 0, 0);
            ir_emit(ir, IR_PROP_GET, prop, 0, 0);
            if is_log {
                ir_emit(ir, IR_LOCAL_TEE, val_tmp, 0, 0);
                if e.op == AOP_AND { ir_emit(ir, IR_TO_BOOL, 0, 0, 0); }
                else if e.op == AOP_OR { ir_emit(ir, IR_NOT, 0, 0, 0); ir_emit(ir, IR_TO_BOOL, 0, 0, 0); }
                else { ir_emit(ir, IR_IS_NULLISH, 0, 0, 0); }
                ir_emit(ir, IR_IF, 0, 0, 0);
                ctx.ctrl_depth += 1;
                ir_emit(ir, IR_LOCAL_GET, obj_tmp, 0, 0);
                low_expr(lc, m, a, r, ir, ctx, e.b);
                ir_emit(ir, IR_PROP_SET, prop, if ctx.is_strict { 1 } else { 0 }, 0);
                ir_emit(ir, IR_LOCAL_SET, val_tmp, 0, 0);
                ir_emit(ir, IR_END, 0, 0, 0);
                ctx.ctrl_depth -= 1;
                ir_emit(ir, IR_LOCAL_GET, val_tmp, 0, 0);
                return;
            }
            low_grown(lc, m, a, r, ir, ctx, e.b, grows);
            ir_emit(ir, low_aop_to_ir(aop), 0, 0, 0);
            ir_emit(ir, IR_LOCAL_SET, val_tmp, 0, 0);
            ir_emit(ir, IR_LOCAL_GET, obj_tmp, 0, 0);
            ir_emit(ir, IR_LOCAL_GET, val_tmp, 0, 0);
            ir_emit(ir, IR_PROP_SET, prop, if ctx.is_strict { 1 } else { 0 }, 0);
            return;
        }
    }

    if e.kind == EXPR_SEQ {
        for i in e.b {
            if i + 1 < e.b { low_effect(lc, m, a, r, ir, ctx, a.ids[e.a + i]); }
            else { low_expr(lc, m, a, r, ir, ctx, a.ids[e.a + i]); }
        }
        return;
    }

    if e.kind == EXPR_YIELD {
        low_expr(lc, m, a, r, ir, ctx, e.a);
        if (e.flags & EF_DELEGATE) != 0 {
            low_delegate(lc, m, ir, ctx);
            return;
        }
        if ctx.is_async_gen { low_await(ir, ctx); }
        ir_emit(ir, IR_YIELD, 0, 0, 0);
        // Return and throw resume at the yield site, with its active
        // exception handlers, finally clauses and iterator cleanups.
        ir_emit(ir, IR_RESUME_KIND, 1, 0, 0);
        ir_emit(ir, IR_IF, 0, 0, 0);
        ctx.ctrl_depth += 1;
        ir_emit(ir, IR_RESUME_VALUE, 0, 0, 0);
        low_emit_return(lc, ir, ctx);
        ctx.ctrl_depth -= 1;
        ir_emit(ir, IR_END, 0, 0, 0);
        ir_emit(ir, IR_RESUME_KIND, 2, 0, 0);
        ir_emit(ir, IR_IF, 0, 0, 0);
        ir_emit(ir, IR_RESUME_VALUE, 0, 0, 0);
        ir_emit(ir, IR_THROW, 0, 0, 0);
        ir_emit(ir, IR_END, 0, 0, 0);
        ir_emit(ir, IR_RESUME_VALUE, 0, 0, 0);
        return;
    }
    if e.kind == EXPR_AWAIT {
        low_expr(lc, m, a, r, ir, ctx, e.a);
        low_await(ir, ctx);
        return;
    }

    ir_emit(ir, IR_UNDEF, 0, 0, 0);
}

// Allocate captured cells before hoisting any functions that close over
// them. Uncaptured bindings reuse their slot but lose the previous value.
fn low_enter_scope(ir: IrModule&, r: const Res&, sid: i64) {
    let scope = r.stmt_bindings[sid];
    for i in scope.count {
        let binding = r.bindings[scope.first + i];
        if binding.is_tdz { ir_emit(ir, IR_TDZ_VAL, 0, 0, 0); }
        else { ir_emit(ir, IR_UNDEF, 0, 0, 0); }
        if binding.captured { ir_emit(ir, IR_CELL_NEW, 0, 0, 0); }
        ir_emit(ir, IR_LOCAL_SET, binding.slot, 0, 0);
    }
}

// A classic for loop copies the previous iteration's let values, unlike
// for-in and for-of which initialize a fresh pattern from each item.
fn low_clone_loop_cells(ir: IrModule&, r: const Res&, sid: i64) {
    let scope = r.stmt_bindings[sid];
    for i in scope.count {
        let binding = r.bindings[scope.first + i];
        if binding.kind != BK_LET || !binding.captured { continue; }
        ir_emit(ir, IR_CELL_GET, binding.slot, 0, 0);
        ir_emit(ir, IR_CELL_NEW, 0, 0, 0);
        ir_emit(ir, IR_LOCAL_SET, binding.slot, 0, 0);
    }
}

// A resource scope owns a private disposal capability. Reuse the finally
// machinery so a suspended generator and non-local jumps retain it.
struct ResourceScope {
    hint: i64 = 0,
    previous: i64 = -1,
}

fn low_open_resources(lc: Lowerer&, ir: IrModule&, ctx: LowerCtx&, hint: i64) -> ResourceScope {
    let scope = ResourceScope { hint: hint, previous: ctx.resource_stack };
    if hint == 0 { return scope; }
    ctx.resource_stack = low_alloc_temp(ctx);
    let kind = low_alloc_temp(ctx);
    let value = low_alloc_temp(ctx);
    ir_emit(ir, IR_RESOURCE_BEGIN, 0, 0, 0);
    ir_emit(ir, IR_LOCAL_SET, ctx.resource_stack, 0, 0);
    ir_emit_num(ir, 0.0);
    ir_emit(ir, IR_LOCAL_SET, kind, 0, 0);
    ir_emit(ir, IR_BLOCK, 0, 0, 0);
    ctx.ctrl_depth += 1;
    lc.fins.push(FinallyFrame { kind_local: kind, val_local: value, exit_depth: ctx.ctrl_depth, ctrl_base: lc.ctrls.len });
    ir_emit(ir, IR_TRY_BEGIN, value, 0, 0);
    ctx.ctrl_depth += 3;
    return scope;
}

fn low_close_resources(lc: Lowerer&, ir: IrModule&, ctx: LowerCtx&, scope: ResourceScope) {
    if scope.hint == 0 { return; }
    let frame = lc.fins[lc.fins.len - 1];
    lc.fins.pop();
    ir_emit(ir, IR_TRY_CATCH, 0, 0, 0);
    ir_emit_num(ir, 2.0);
    ir_emit(ir, IR_LOCAL_SET, frame.kind_local, 0, 0);
    ir_emit(ir, IR_TRY_END, 0, 0, 0);
    ir_emit(ir, IR_END, 0, 0, 0);
    ctx.ctrl_depth -= 4;
    ir_emit(ir, IR_LOCAL_GET, ctx.resource_stack, 0, 0);
    ir_emit(ir, IR_LOCAL_GET, frame.kind_local, 0, 0);
    ir_emit(ir, IR_LOCAL_GET, frame.val_local, 0, 0);
    ir_emit(ir, IR_RESOURCE_END, 0, 0, 0);
    if scope.hint == RESOURCE_ASYNC {
        // Only a registration that actually ran can force an await.
        ir_emit(ir, IR_LOCAL_TEE, ctx.resource_stack, 0, 0);
        ir_emit(ir, IR_IS_UNDEF, 0, 0, 0);
        ir_emit(ir, IR_IF, 0, 0, 0);
        ir_emit(ir, IR_ELSE, 0, 0, 0);
        ir_emit(ir, IR_LOCAL_GET, ctx.resource_stack, 0, 0);
        low_await(ir, ctx);
        ir_emit(ir, IR_POP, 0, 0, 0);
        ir_emit(ir, IR_END, 0, 0, 0);
    } else { ir_emit(ir, IR_POP, 0, 0, 0); }
    ctx.resource_stack = scope.previous;
    low_resume_completion(lc, ir, ctx, frame);
}

fn low_wait_module(ir: IrModule&, ctx: const LowerCtx&, target: i64) {
    ir_emit(ir, IR_MODULE_GET, target, 3, 0);
    ir_emit(ir, IR_TO_BOOL, 0, 0, 0);
    ir_emit(ir, IR_IF, 0, 0, 0);
    ir_emit(ir, IR_MODULE_GET, target, 3, 0);
    low_await(ir, ctx);
    ir_emit(ir, IR_POP, 0, 0, 0);
    ir_emit(ir, IR_END, 0, 0, 0);
}

recursive fn low_statement_list(lc: Lowerer&, m: Model&, a: const Ast&, r: const Res&, ir: IrModule&, ctx: LowerCtx&, first: i64, count: i64) {
    var hint: i64 = 0;
    for i in count {
        let sid = a.ids[first + i];
        low_hoist_funcs(lc, m, a, r, ir, ctx, sid);
        if sid >= 0 {
            let item = a.stmts[sid];
            if item.kind == STMT_VAR && item.resource > hint { hint = item.resource; }
        }
    }
    for i in count {
        let s = a.stmts[a.ids[first+i]];
        if (s.kind == STMT_IMPORT || s.kind == STMT_EXPORT_NAMED) && s.d >= 0 {
            ir_emit(ir, IR_MODULE_LOAD, s.d, if s.kind == STMT_IMPORT { s.flags } else { 0 }, 0);
        }
    }
    // Start all siblings before waiting for a dependency. Only an async
    // initializer returns a completion promise, never a cyclic back edge.
    if ctx.is_async {
        for i in count {
            let s = a.stmts[a.ids[first+i]];
            if (s.kind != STMT_IMPORT && s.kind != STMT_EXPORT_NAMED) || s.d < 0 || !a.units[s.d].async_graph { continue; }
            if s.kind == STMT_IMPORT && s.flags != 0 {
                for dep in ir.deferred_deps {
                    if dep.root_id == s.d && dep.async_module { low_wait_module(ir, ctx, dep.target); }
                }
            } else { low_wait_module(ir, ctx, s.d); }
        }
    }
    let scope = low_open_resources(lc, ir, ctx, hint);
    for i in count { low_stmt(lc, m, a, r, ir, ctx, a.ids[first + i]); }
    low_close_resources(lc, ir, ctx, scope);
}

// Cooperative worker turns use the async continuation machinery. Check
// only loops in linked worker callbacks, leaving ordinary code untouched.
fn low_agent_turn(a: const Ast&, ir: IrModule&, ctx: const LowerCtx&) {
    if ctx.func_id > 0 && (a.funcs[ctx.func_id - 1].flags & FN_AGENT_CALLBACK) != 0 {
        ir_emit(ir, IR_AGENT_YIELD, 0, 0, 0);
        low_await(ir, ctx);
        ir_emit(ir, IR_POP, 0, 0, 0);
    }
}

// All labels immediately preceding one loop share its continue target.
fn low_labels(lc: Lowerer&, a: const Ast&, first: i64, brk: i64, cont: i64) {
    var id = first;
    while id >= 0 && a.stmts[id].kind == STMT_LABEL {
        let label = a.stmts[id];
        lc.ctrls.push(CtrlTarget { label_atom: label.a, break_depth: brk, cont_depth: cont, is_loop: cont >= 0 });
        id = label.b;
    }
}

// Evaluate an expression whose value nobody uses.
recursive fn low_effect(lc: Lowerer&, m: Model&, a: const Ast&, r: const Res&, ir: IrModule&, ctx: LowerCtx&, eid: i64) {
    let e = a.exprs[eid];
    if e.kind == EXPR_SEQ {
        for i in e.b { low_effect(lc, m, a, r, ir, ctx, a.ids[e.a + i]); }
        return;
    }
    if e.kind == EXPR_COND || (e.kind == EXPR_LOGICAL && (e.op == LOP_AND || e.op == LOP_OR)) {
        low_expr(lc, m, a, r, ir, ctx, e.a);
        if e.kind == EXPR_LOGICAL && e.op == LOP_OR { ir_emit(ir, IR_NOT, 0, 0, 0); }
        ir_emit(ir, IR_TO_BOOL, 0, 0, 0);
        ir_emit(ir, IR_IF, 0, 0, 0);
        ctx.ctrl_depth += 1;
        low_effect(lc, m, a, r, ir, ctx, e.b);
        if e.kind == EXPR_COND {
            ir_emit(ir, IR_ELSE, 0, 0, 0);
            low_effect(lc, m, a, r, ir, ctx, e.c);
        }
        ir_emit(ir, IR_END, 0, 0, 0);
        ctx.ctrl_depth -= 1;
        return;
    }
    // Only a discarded compound assignment may keep the new string
    // private. The normal read still checks the TDZ before the RHS.
    let grows = low_grows(m, a, r, e);
    if e.kind == EXPR_ASSIGN && (e.op == AOP_ADD || grows != 0) &&
       (e.flags & EF_PAT_TARGET) == 0 && a.exprs[e.a].kind == EXPR_IDENT &&
       r.expr_with[e.a].len == 0 && r.expr_upval[e.a] < 0 && r.expr_binding[e.a] >= 0 {
        let binding = r.bindings[r.expr_binding[e.a]];
        if (binding.kind == BK_LET || binding.kind == BK_VAR) && !binding.is_global &&
           !binding.captured && !binding.is_const && !binding.eval_decl {
            ir_emit(ir, IR_LOCAL_GET, binding.slot, 1, 0);
            if binding.is_tdz { ir_emit(ir, IR_CHECK_TDZ, 0, 0, 0); }
            low_grown(lc, m, a, r, ir, ctx, e.b, grows);
            ir_emit(ir, IR_ADD, binding.slot + 1, 0, 0);
            ir_emit(ir, IR_LOCAL_SET, binding.slot, 1, 0);
            return;
        }
    }
    // A cell shared with closures needs the plain shape as well, so
    // opt_cell_appends can prove that nothing else sees the new string.
    if e.kind == EXPR_ASSIGN && (e.op == AOP_ADD || grows != 0) &&
       (e.flags & EF_PAT_TARGET) == 0 && a.exprs[e.a].kind == EXPR_IDENT &&
       r.expr_with[e.a].len == 0 && r.expr_binding[e.a] >= 0 {
        let bid = r.expr_binding[e.a];
        let upval = r.expr_upval[e.a];
        let binding = r.bindings[bid];
        if (binding.kind == BK_LET || binding.kind == BK_VAR || binding.kind == BK_PARAM) && !binding.is_global &&
           !binding.is_const && !binding.eval_decl && (upval >= 0 || binding.captured) {
            low_emit_binding_get(ir, r, bid, upval);
            low_grown(lc, m, a, r, ir, ctx, e.b, grows);
            ir_emit(ir, IR_ADD, 0, 0, 0);
            low_emit_binding_set(ir, m, r, bid, upval, false, ctx.is_strict);
            return;
        }
    }
    low_expr(lc, m, a, r, ir, ctx, eid);
    ir_emit(ir, IR_POP, 0, 0, 0);
}

recursive fn low_stmt(lc: Lowerer&, m: Model&, a: const Ast&, r: const Res&, ir: IrModule&, ctx: LowerCtx&, sid: i64) {
    if sid < 0 { return; }
    let s = a.stmts[sid];
    let my_label = lc.pending_label;
    lc.pending_label = -1;

    if ctx.completion >= 0 && ((s.kind >= STMT_IF && s.kind <= STMT_SWITCH) || s.kind == STMT_TRY || s.kind == STMT_WITH) {
        ir_emit(ir, IR_UNDEF, 0, 0, 0);
        ir_emit(ir, IR_LOCAL_SET, ctx.completion, 0, 0);
    }
    if s.kind == STMT_WITH {
        let binding = r.bindings[r.stmt_with[sid]];
        low_expr(lc, m, a, r, ir, ctx, s.a);
        ir_emit(ir, IR_WITH_OBJECT, 0, 0, 0);
        // Re-entering a with statement creates a fresh environment.
        if binding.captured { ir_emit(ir, IR_CELL_NEW, 0, 0, 0); }
        ir_emit(ir, IR_LOCAL_SET, binding.slot, 0, 0);
        low_stmt(lc, m, a, r, ir, ctx, s.b);
        return;
    }
    if s.kind == STMT_EMPTY || s.kind == STMT_DEBUGGER || s.kind == STMT_IMPORT || s.kind == STMT_EXPORT_NAMED {
        return;
    }
    if s.kind == STMT_FUNC {
        // Annex B copies a block function to its outer var binding only
        // when execution reaches the declaration.
        let legacy = r.legacy_func_binding[s.a];
        if legacy >= 0 {
            low_emit_binding_get(ir, r, r.func_name_binding[s.a], -1);
            low_emit_binding_set(ir, m, r, legacy, -1, false, false);
        }
        return;
    }
    if s.kind == STMT_LABEL {
        var body = s.b;
        while body >= 0 && a.stmts[body].kind == STMT_LABEL { body = a.stmts[body].b; }
        let bk = if body >= 0 { a.stmts[body].kind } else { 0 };
        if bk == STMT_WHILE || bk == STMT_DO_WHILE || bk == STMT_FOR || bk == STMT_FOR_IN || bk == STMT_FOR_OF || bk == STMT_SWITCH {
            lc.pending_label = sid;
            low_stmt(lc, m, a, r, ir, ctx, body);
        } else {
            ir_emit(ir, IR_BLOCK, 0, 0, 0);
            ctx.ctrl_depth += 1;
            let cmark = lc.ctrls.len;
            lc.ctrls.push(CtrlTarget { label_atom: s.a, break_depth: ctx.ctrl_depth, cont_depth: -1, is_loop: false });
            low_stmt(lc, m, a, r, ir, ctx, s.b);
            lc.ctrls.resize(cmark, CtrlTarget {});
            ir_emit(ir, IR_END, 0, 0, 0);
            ctx.ctrl_depth -= 1;
        }
        return;
    }
    if s.kind == STMT_BLOCK {
        low_enter_scope(ir, r, sid);
        low_statement_list(lc, m, a, r, ir, ctx, s.a, s.b);
        return;
    }
    if s.kind == STMT_EXPR {
        if ctx.completion < 0 { low_effect(lc, m, a, r, ir, ctx, s.a); return; }
        low_expr(lc, m, a, r, ir, ctx, s.a);
        ir_emit(ir, IR_LOCAL_SET, ctx.completion, 0, 0);
        return;
    }
    if s.kind == STMT_VAR {
        let is_var = s.flags == VK_VAR;
        for j in s.b {
            let d = a.var_decls[s.a + j];
            if d.init >= 0 {
                let target = a.pats[d.pat];
                if a.exprs[d.init].kind == EXPR_CLASS && target.kind == PAT_IDENT && r.pat_binding[d.pat] >= 0 {
                    lc.class_ctor[r.pat_binding[d.pat]] = a.classes[a.exprs[d.init].a].ctor + 1;
                }
                let base = low_pattern_reference(lc, m, a, r, ir, ctx, d.pat);
                if s.resource != 0 { ir_emit(ir, IR_LOCAL_GET, ctx.resource_stack, 0, 0); }
                low_named_expr(lc, m, a, r, ir, ctx, d.init, if target.kind == PAT_IDENT { target.a } else { -1 });
                if s.resource != 0 { ir_emit(ir, IR_RESOURCE_ADD, s.resource, 0, 0); }
                low_put_pattern(lc, m, a, r, ir, ctx, d.pat, true, base);
            } else if !is_var {
                ir_emit(ir, IR_UNDEF, 0, 0, 0);
                low_pat_assign(lc, m, a, r, ir, ctx, d.pat, true);
            }
        }
        return;
    }
    if s.kind == STMT_CLASS {
        low_class_expr(lc, m, a, r, ir, ctx, s.a, -1);
        let bid = r.class_name_binding[s.a];
        if bid >= 0 {
            lc.class_ctor[bid] = a.classes[s.a].ctor + 1;
            low_emit_binding_set(ir, m, r, bid, -1, true, true);
        } else {
            ir_emit(ir, IR_POP, 0, 0, 0);
        }
        return;
    }
    if s.kind == STMT_IF {
        low_expr(lc, m, a, r, ir, ctx, s.a);
        ir_emit(ir, IR_TO_BOOL, 0, 0, 0);
        ir_emit(ir, IR_IF, 0, 0, 0);
        ctx.ctrl_depth += 1;
        low_stmt(lc, m, a, r, ir, ctx, s.b);
        if s.c >= 0 {
            ir_emit(ir, IR_ELSE, 0, 0, 0);
            low_stmt(lc, m, a, r, ir, ctx, s.c);
        }
        ir_emit(ir, IR_END, 0, 0, 0);
        ctx.ctrl_depth -= 1;
        return;
    }
    if s.kind == STMT_WHILE {
        // block $break { loop $cont { if (!test) br $break; body; br $cont } }
        ir_emit(ir, IR_BLOCK, 0, 0, 0);
        ctx.ctrl_depth += 1;
        let brk_d = ctx.ctrl_depth;
        ir_emit(ir, IR_LOOP, 1, 0, 0);
        ctx.ctrl_depth += 1;
        let cont_d = ctx.ctrl_depth;
        low_expr(lc, m, a, r, ir, ctx, s.a);
        ir_emit(ir, IR_NOT, 0, 0, 0);
        ir_emit(ir, IR_TO_BOOL, 0, 0, 0);
        ir_emit(ir, IR_BR_IF, ctx.ctrl_depth - brk_d, 0, 0);
        low_agent_turn(a, ir, ctx);
        let cmark = lc.ctrls.len;
        lc.ctrls.push(CtrlTarget { label_atom: -1, break_depth: brk_d, cont_depth: cont_d, is_loop: true });
        low_labels(lc, a, my_label, brk_d, cont_d);
        low_stmt(lc, m, a, r, ir, ctx, s.b);
        lc.ctrls.resize(cmark, CtrlTarget {});
        ir_emit(ir, IR_BR, ctx.ctrl_depth - cont_d, 0, 0);
        ir_emit(ir, IR_END, 0, 0, 0);
        ctx.ctrl_depth -= 1;
        ir_emit(ir, IR_END, 0, 0, 0);
        ctx.ctrl_depth -= 1;
        return;
    }
    if s.kind == STMT_DO_WHILE {
        // block $break { loop $top { block $cont { body }; if (test) br $top } }
        ir_emit(ir, IR_BLOCK, 0, 0, 0);
        ctx.ctrl_depth += 1;
        let brk_d = ctx.ctrl_depth;
        ir_emit(ir, IR_LOOP, 1, 0, 0);
        ctx.ctrl_depth += 1;
        let top_d = ctx.ctrl_depth;
        ir_emit(ir, IR_BLOCK, 0, 0, 0);
        ctx.ctrl_depth += 1;
        let cont_d = ctx.ctrl_depth;
        low_agent_turn(a, ir, ctx);
        let cmark = lc.ctrls.len;
        lc.ctrls.push(CtrlTarget { label_atom: -1, break_depth: brk_d, cont_depth: cont_d, is_loop: true });
        low_labels(lc, a, my_label, brk_d, cont_d);
        low_stmt(lc, m, a, r, ir, ctx, s.a);
        lc.ctrls.resize(cmark, CtrlTarget {});
        ir_emit(ir, IR_END, 0, 0, 0);
        ctx.ctrl_depth -= 1;
        low_expr(lc, m, a, r, ir, ctx, s.b);
        ir_emit(ir, IR_TO_BOOL, 0, 0, 0);
        ir_emit(ir, IR_BR_IF, ctx.ctrl_depth - top_d, 0, 0);
        ir_emit(ir, IR_END, 0, 0, 0);
        ctx.ctrl_depth -= 1;
        ir_emit(ir, IR_END, 0, 0, 0);
        ctx.ctrl_depth -= 1;
        return;
    }
    if s.kind == STMT_FOR {
        let hint = if s.a >= 0 && (s.flags & SF_INIT_EXPR) == 0 { a.stmts[s.a].resource } else { 0 };
        let scope = low_open_resources(lc, ir, ctx, hint);
        low_enter_scope(ir, r, sid);
        if s.a >= 0 {
            if (s.flags & SF_INIT_EXPR) != 0 {
                low_effect(lc, m, a, r, ir, ctx, s.a);
            } else {
                low_stmt(lc, m, a, r, ir, ctx, s.a);
            }
        }
        // Create the first iteration's cells before the first test.
        // Subsequent copies occur before the update expression so its
        // bindings are shared with the following test and body.
        low_clone_loop_cells(ir, r, sid);
        ir_emit(ir, IR_BLOCK, 0, 0, 0);
        ctx.ctrl_depth += 1;
        let brk_d = ctx.ctrl_depth;
        ir.number_loops.push(NumberLoop { start: s.pos, end: s.loop_end });
        ir_emit(ir, IR_LOOP, 1, 0, ir.number_loops.len);
        ctx.ctrl_depth += 1;
        let top_d = ctx.ctrl_depth;
        if s.b >= 0 {
            low_expr(lc, m, a, r, ir, ctx, s.b);
            ir_emit(ir, IR_NOT, 0, 0, 0);
            ir_emit(ir, IR_TO_BOOL, 0, 0, 0);
            ir_emit(ir, IR_BR_IF, ctx.ctrl_depth - brk_d, 0, 0);
        }
        ir_emit(ir, IR_BLOCK, 0, 0, 0);
        ctx.ctrl_depth += 1;
        let cont_d = ctx.ctrl_depth;
        low_agent_turn(a, ir, ctx);
        let cmark = lc.ctrls.len;
        lc.ctrls.push(CtrlTarget { label_atom: -1, break_depth: brk_d, cont_depth: cont_d, is_loop: true });
        low_labels(lc, a, my_label, brk_d, cont_d);
        low_stmt(lc, m, a, r, ir, ctx, s.d);
        lc.ctrls.resize(cmark, CtrlTarget {});
        ir_emit(ir, IR_END, 0, 0, 0);
        ctx.ctrl_depth -= 1;
        // Clone cells again before update so closures captured in body keep body's value.
        low_clone_loop_cells(ir, r, sid);
        if s.c >= 0 {
            low_effect(lc, m, a, r, ir, ctx, s.c);
        }
        ir_emit(ir, IR_BR, ctx.ctrl_depth - top_d, 0, 0);
        ir_emit(ir, IR_END, 0, 0, 0);
        ctx.ctrl_depth -= 1;
        ir_emit(ir, IR_END, 0, 0, 0);
        ctx.ctrl_depth -= 1;
        low_close_resources(lc, ir, ctx, scope);
        return;
    }
    if s.kind == STMT_FOR_IN || s.kind == STMT_FOR_OF {
        low_enter_scope(ir, r, sid);
        let is_async_loop = (s.flags & SF_AWAIT) != 0;
        let source = low_alloc_temp(ctx);
        let cursor = low_alloc_temp(ctx);
        let state = low_alloc_temp(ctx);
        if s.d >= 0 {
            // Annex B permits this only on a simple var in sloppy for-in.
            let base = low_pattern_reference(lc, m, a, r, ir, ctx, s.a);
            low_named_expr(lc, m, a, r, ir, ctx, s.d, a.pats[s.a].a);
            low_put_pattern(lc, m, a, r, ir, ctx, s.a, true, base);
        }
        low_expr(lc, m, a, r, ir, ctx, s.b);
        if s.kind == STMT_FOR_IN {
            ir_emit(ir, IR_ENUM_BEGIN, 0, 0, 0);
        } else {
            // Cache the next method once, then interleave calls with the body.
            ir_emit(ir, IR_GET_ITERATOR, if is_async_loop { 1 } else { 0 }, 0, 0);
            ir_emit(ir, IR_LOCAL_TEE, source, 0, 0);
            ir_emit(ir, IR_PROP_GET, ATOM_NEXT, 0, 0);
        }
        ir_emit(ir, IR_LOCAL_SET, cursor, 0, 0);
        var fast: i64 = -1;
        if s.kind == STMT_FOR_OF && !is_async_loop {
            fast = low_alloc_temp(ctx);
            ir_emit(ir, IR_LOCAL_GET, cursor, 0, 0);
            ir_emit(ir, IR_LOCAL_GET, source, 0, 0);
            ir_emit(ir, IR_ITER_GUARD, 0, 0, 0);
            ir_emit(ir, IR_LOCAL_SET, fast, 0, 0);
        }

        ir_emit(ir, IR_BLOCK, 0, 0, 0);
        ctx.ctrl_depth += 1;
        let brk_d = ctx.ctrl_depth;
        ir_emit(ir, IR_LOOP, 1, 0, 0);
        ctx.ctrl_depth += 1;
        let top_d = ctx.ctrl_depth;
        ir_emit(ir, IR_LOCAL_GET, cursor, 0, 0);
        if s.kind == STMT_FOR_IN {
            ir_emit(ir, IR_ENUM_NEXT, 0, 0, 0);
            ir_emit(ir, IR_LOCAL_TEE, state, 0, 0);
            ir_emit(ir, IR_IS_UNDEF, 0, 0, 0);
        } else if !is_async_loop {
            ir_emit(ir, IR_LOCAL_GET, source, 0, 0);
            ir_emit(ir, IR_ITER_STEP, state, fast, 0);
        } else {
            ir_emit(ir, IR_LOCAL_GET, source, 0, 0);
            ir_emit(ir, IR_CALL, 0, 0, 0);
            low_await(ir, ctx);
            ir_emit(ir, IR_REQUIRE_OBJECT, 0, 0, 0);
            ir_emit(ir, IR_LOCAL_TEE, state, 0, 0);
            ir_emit(ir, IR_PROP_GET, ATOM_DONE, 0, 0);
            ir_emit(ir, IR_TO_BOOL, 0, 0, 0);
        }
        ir_emit(ir, IR_BR_IF, ctx.ctrl_depth - brk_d, 0, 0);

        // Destructuring defaults can observe a later uninitialized name.
        // A simple uncaptured identifier is overwritten before any read.
        let bindings = r.stmt_bindings[sid];
        if bindings.count > 0 && (a.pats[s.a].kind != PAT_IDENT || r.bindings[bindings.first].captured) {
            low_enter_scope(ir, r, sid);
        }

        ir_emit(ir, IR_LOCAL_GET, state, 0, 0);
        if s.kind == STMT_FOR_OF && is_async_loop {
            ir_emit(ir, IR_PROP_GET, ATOM_VALUE, 0, 0);
        }
        let item = low_alloc_temp(ctx);
        ir_emit(ir, IR_LOCAL_SET, item, 0, 0);

        ir_emit(ir, IR_BLOCK, 0, 0, 0);
        ctx.ctrl_depth += 1;
        let cont_d = ctx.ctrl_depth;
        let cmark = lc.ctrls.len;
        lc.ctrls.push(CtrlTarget { label_atom: -1, break_depth: brk_d, cont_depth: cont_d, is_loop: true });
        low_labels(lc, a, my_label, brk_d, cont_d);
        // An abrupt completion after IteratorValue must close the iterator.
        // A continue targeting this loop bypasses the cleanup entirely.
        var kind: i64 = -1;
        var val: i64 = -1;
        if s.kind == STMT_FOR_OF {
            kind = low_alloc_temp(ctx);
            val = low_alloc_temp(ctx);
            ir_emit_num(ir, 0.0);
            ir_emit(ir, IR_LOCAL_SET, kind, 0, 0);
            ir_emit(ir, IR_BLOCK, 0, 0, 0);
            ctx.ctrl_depth += 1;
            lc.fins.push(FinallyFrame { kind_local: kind, val_local: val, exit_depth: ctx.ctrl_depth, ctrl_base: lc.ctrls.len, continue_depth: cont_d });
            ir_emit(ir, IR_TRY_BEGIN, val, 0, 0);
            ctx.ctrl_depth += 3;
        }
        let scope = low_open_resources(lc, ir, ctx, s.resource);
        if s.resource != 0 { ir_emit(ir, IR_LOCAL_GET, ctx.resource_stack, 0, 0); }
        let base = low_pattern_reference(lc, m, a, r, ir, ctx, s.a);
        ir_emit(ir, IR_LOCAL_GET, item, 0, 0);
        if s.resource != 0 { ir_emit(ir, IR_RESOURCE_ADD, s.resource, 0, 0); }
        low_put_pattern(lc, m, a, r, ir, ctx, s.a, (s.flags & 3) != VK_NONE, base);
        low_stmt(lc, m, a, r, ir, ctx, s.c);
        low_close_resources(lc, ir, ctx, scope);
        if s.kind == STMT_FOR_OF {
            ir_emit(ir, IR_TRY_CATCH, 0, 0, 0);
            ctx.ctrl_depth -= 2;
            low_iterator_close(m, ir, ctx, source, true, is_async_loop);
            ir_emit(ir, IR_LOCAL_GET, val, 0, 0);
            ir_emit(ir, IR_THROW, 0, 0, 0);
            ir_emit(ir, IR_TRY_END, 0, 0, 0);
            ir_emit(ir, IR_END, 0, 0, 0);
            ctx.ctrl_depth -= 2;
            let frame = lc.fins[lc.fins.len-1];
            lc.fins.pop();
            ir_emit(ir, IR_LOCAL_GET, kind, 0, 0);
            ir_emit(ir, IR_TO_BOOL, 0, 0, 0);
            ir_emit(ir, IR_IF, 0, 0, 0);
            ctx.ctrl_depth += 1;
            low_iterator_close(m, ir, ctx, source, false, is_async_loop);
            low_resume_completion(lc, ir, ctx, frame);
            ir_emit(ir, IR_END, 0, 0, 0);
            ctx.ctrl_depth -= 1;
        }
        lc.ctrls.resize(cmark, CtrlTarget {});
        ir_emit(ir, IR_END, 0, 0, 0);
        ctx.ctrl_depth -= 1;

        ir_emit(ir, IR_BR, ctx.ctrl_depth - top_d, 0, 0);
        ir_emit(ir, IR_END, 0, 0, 0);
        ctx.ctrl_depth -= 1;
        ir_emit(ir, IR_END, 0, 0, 0);
        ctx.ctrl_depth -= 1;
        return;
    }
    if s.kind == STMT_SWITCH {
        // Every case ends a block of its own. The first match leaves the blocks
        // of the cases before it, and bodies then run on into the next one.
        // A function that suspends would go through its dispatcher for each of
        // these jumps. There one block finds the match and each body tests it.
        let suspends = ctx.func_id > 0 && (a.funcs[ctx.func_id - 1].flags & (FN_GEN | FN_ASYNC)) != 0;
        let disc_tmp = low_alloc_temp(ctx);
        let match_tmp = if suspends { low_alloc_temp(ctx) } else { -1 };
        low_expr(lc, m, a, r, ir, ctx, s.a);
        ir_emit(ir, IR_LOCAL_SET, disc_tmp, 0, 0);
        low_enter_scope(ir, r, sid);
        var def_idx: i64 = s.c; // past the last case if there is no default clause
        for i in s.c {
            let cs = a.cases[s.b + i];
            if cs.test_expr < 0 { def_idx = i; }
            for j in cs.stmts_len { low_hoist_funcs(lc, m, a, r, ir, ctx, a.ids[cs.stmts_start + j]); }
        }
        let brk_d = ctx.ctrl_depth + 1;
        let blocks = if suspends { 2 } else { s.c + 1 };
        if suspends { ir_emit_num(ir, def_idx); ir_emit(ir, IR_LOCAL_SET, match_tmp, 0, 0); }
        for i in blocks { ir_emit(ir, IR_BLOCK, 0, 0, 0); }
        ctx.ctrl_depth += blocks;
        for i in s.c {
            let cs = a.cases[s.b + i];
            if cs.test_expr < 0 { continue; }
            ir_emit(ir, IR_LOCAL_GET, disc_tmp, 0, 0);
            low_expr(lc, m, a, r, ir, ctx, cs.test_expr);
            ir_emit(ir, IR_SEQ, 0, 0, 0);
            ir_emit(ir, IR_TO_BOOL, 0, 0, 0);
            if suspends {
                ir_emit(ir, IR_IF, 0, 0, 0);
                ir_emit_num(ir, i);
                ir_emit(ir, IR_LOCAL_SET, match_tmp, 0, 0);
                ir_emit(ir, IR_BR, 1, 0, 0);
                ir_emit(ir, IR_END, 0, 0, 0);
            } else { ir_emit(ir, IR_BR_IF, i, 0, 0); }
        }
        if suspends { ir_emit(ir, IR_END, 0, 0, 0); ctx.ctrl_depth -= 1; }
        else { ir_emit(ir, IR_BR, def_idx, 0, 0); }

        let cmark = lc.ctrls.len;
        lc.ctrls.push(CtrlTarget { label_atom: -1, break_depth: brk_d, cont_depth: -1, is_loop: false });
        low_labels(lc, a, my_label, brk_d, -1);
        for i in s.c {
            let cs = a.cases[s.b + i];
            if suspends {
                ir_emit(ir, IR_LOCAL_GET, match_tmp, 0, 0);
                ir_emit_num(ir, i);
                ir_emit(ir, IR_LE, 0, 0, 0);
                ir_emit(ir, IR_TO_BOOL, 0, 0, 0);
                ir_emit(ir, IR_IF, 0, 0, 0);
                ctx.ctrl_depth += 1;
            } else { ir_emit(ir, IR_END, 0, 0, 0); ctx.ctrl_depth -= 1; }
            for j in cs.stmts_len { low_stmt(lc, m, a, r, ir, ctx, a.ids[cs.stmts_start + j]); }
            if suspends { ir_emit(ir, IR_END, 0, 0, 0); ctx.ctrl_depth -= 1; }
        }
        lc.ctrls.resize(cmark, CtrlTarget {});
        ir_emit(ir, IR_END, 0, 0, 0);
        ctx.ctrl_depth -= 1;
        return;
    }
    if s.kind == STMT_BREAK {
        low_emit_jump(lc, ir, ctx, true, s.a);
        return;
    }
    if s.kind == STMT_CONTINUE {
        low_emit_jump(lc, ir, ctx, false, s.a);
        return;
    }
    if s.kind == STMT_RETURN {
        if s.a >= 0 { low_expr(lc, m, a, r, ir, ctx, s.a); }
        else { ir_emit(ir, IR_UNDEF, 0, 0, 0); }
        if ctx.is_async_gen && s.a >= 0 { low_await(ir, ctx); }
        low_emit_return(lc, ir, ctx);
        return;
    }
    if s.kind == STMT_THROW {
        low_expr(lc, m, a, r, ir, ctx, s.a);
        ir_emit(ir, IR_THROW, 0, 0, 0);
        return;
    }
    if s.kind == STMT_TRY {
        let has_catch = s.c >= 0;
        let has_finally = s.d >= 0;
        if !has_finally {
            // Simple try/catch using direct Wasm try_table!
            let catch_tmp = low_alloc_temp(ctx);
            ir_emit(ir, IR_TRY_BEGIN, catch_tmp, 0, 0);
            ctx.ctrl_depth += 3;
            low_stmt(lc, m, a, r, ir, ctx, s.a);
            ir_emit(ir, IR_TRY_CATCH, 0, 0, 0);
            ctx.ctrl_depth -= 2;
            if s.b >= 0 {
                low_enter_scope(ir, r, sid);
                ir_emit(ir, IR_LOCAL_GET, catch_tmp, 0, 0);
                low_pat_assign(lc, m, a, r, ir, ctx, s.b, true);
            }
            if ctx.completion >= 0 {
                ir_emit(ir, IR_UNDEF, 0, 0, 0);
                ir_emit(ir, IR_LOCAL_SET, ctx.completion, 0, 0);
            }
            low_stmt(lc, m, a, r, ir, ctx, s.c);
            ir_emit(ir, IR_TRY_END, 0, 0, 0);
            ctx.ctrl_depth -= 1;
            return;
        }

        // Full try / [catch] / finally with abrupt completion tracking!
        let fin_kind = low_alloc_temp(ctx);
        let fin_val = low_alloc_temp(ctx);
        let outer_catch = low_alloc_temp(ctx);
        ir_emit_num(ir, 0.0);
        ir_emit(ir, IR_LOCAL_SET, fin_kind, 0, 0);
        ir_emit(ir, IR_UNDEF, 0, 0, 0);
        ir_emit(ir, IR_LOCAL_SET, fin_val, 0, 0);

        ir_emit(ir, IR_BLOCK, 0, 0, 0); // $fin_exit: returns/breaks/continues branch here!
        ctx.ctrl_depth += 1;
        let fin_exit_d = ctx.ctrl_depth;
        let fmark = lc.fins.len;
        lc.fins.push(FinallyFrame {
            kind_local: fin_kind,
            val_local: fin_val,
            exit_depth: fin_exit_d,
            ctrl_base: lc.ctrls.len,
        });

        // Outer try catches any throw escaping try (or catch) so finally always runs!
        ir_emit(ir, IR_TRY_BEGIN, outer_catch, 0, 0);
        ctx.ctrl_depth += 3;
        if has_catch {
            let inner_catch = low_alloc_temp(ctx);
            ir_emit(ir, IR_TRY_BEGIN, inner_catch, 0, 0);
            ctx.ctrl_depth += 3;
            low_stmt(lc, m, a, r, ir, ctx, s.a);
            ir_emit(ir, IR_TRY_CATCH, 0, 0, 0);
            ctx.ctrl_depth -= 2;
            if s.b >= 0 {
                low_enter_scope(ir, r, sid);
                ir_emit(ir, IR_LOCAL_GET, inner_catch, 0, 0);
                low_pat_assign(lc, m, a, r, ir, ctx, s.b, true);
            }
            if ctx.completion >= 0 {
                ir_emit(ir, IR_UNDEF, 0, 0, 0);
                ir_emit(ir, IR_LOCAL_SET, ctx.completion, 0, 0);
            }
            low_stmt(lc, m, a, r, ir, ctx, s.c);
            ir_emit(ir, IR_TRY_END, 0, 0, 0);
            ctx.ctrl_depth -= 1;
        } else {
            low_stmt(lc, m, a, r, ir, ctx, s.a);
        }
        ir_emit(ir, IR_TRY_CATCH, 0, 0, 0);
        ctx.ctrl_depth -= 2;
        ir_emit_num(ir, 2.0);
        ir_emit(ir, IR_LOCAL_SET, fin_kind, 0, 0);
        ir_emit(ir, IR_LOCAL_GET, outer_catch, 0, 0);
        ir_emit(ir, IR_LOCAL_SET, fin_val, 0, 0);
        ir_emit(ir, IR_TRY_END, 0, 0, 0);
        ctx.ctrl_depth -= 1;

        let frame = lc.fins[fmark];
        lc.fins.resize(fmark, FinallyFrame {});
        ir_emit(ir, IR_END, 0, 0, 0); // end $fin_exit
        ctx.ctrl_depth -= 1;

        // Run finally body (now outside this finally frame, so return/throw/break inside finally takes precedence!).
        // A normally completing finally discards its value. A break
        // or continue exiting it carries its own completion instead and
        // skips the restoration below.
        var prior: i64 = -1;
        if ctx.completion >= 0 {
            prior = low_alloc_temp(ctx);
            ir_emit(ir, IR_LOCAL_GET, ctx.completion, 0, 0);
            ir_emit(ir, IR_LOCAL_SET, prior, 0, 0);
            ir_emit(ir, IR_UNDEF, 0, 0, 0);
            ir_emit(ir, IR_LOCAL_SET, ctx.completion, 0, 0);
        }
        low_stmt(lc, m, a, r, ir, ctx, s.d);
        if prior >= 0 {
            ir_emit(ir, IR_LOCAL_GET, prior, 0, 0);
            ir_emit(ir, IR_LOCAL_SET, ctx.completion, 0, 0);
        }

        low_resume_completion(lc, ir, ctx, frame);
        return;
    }
    if s.kind == STMT_EXPORT_DEFAULT {
        if (s.flags & SF_EXPORT_STMT) != 0 {
            low_stmt(lc, m, a, r, ir, ctx, s.a);
        } else {
            low_effect(lc, m, a, r, ir, ctx, s.a);
        }
        return;
    }
    if s.kind == STMT_EXPORT_DECL {
        low_stmt(lc, m, a, r, ir, ctx, s.a);
        return;
    }
}

// Emit hoisted function declarations in statement list.
recursive fn low_hoist_funcs(lc: Lowerer&, m: Model&, a: const Ast&, r: const Res&, ir: IrModule&, ctx: LowerCtx&, sid: i64) {
    if sid < 0 { return; }
    let s = a.stmts[sid];
    if s.kind == STMT_FUNC {
        let fid = s.a + 1;
        lc.func_owner_class[fid] = ctx.cur_class_id;
        lc.pending_funcs.push(fid);
        let bid = r.func_name_binding[s.a];
        if bid >= 0 {
            let b = r.bindings[bid];
            if b.kind == BK_FUNC && b.func_id == ctx.func_id && !b.is_global && !b.script_lexical &&
               !b.eval_decl && b.module_slot < 0 && lc.binding_to_fid[bid] == fid {
                ir.declarations.push(IrDeclaration {
                    binding: bid, owner: ctx.func_id, slot: b.slot, target: fid, captured: b.captured,
                });
            }
            ir_emit(ir, IR_CLOSURE, fid, 0, 0);
            low_emit_binding_set(ir, m, r, bid, -1, true, ctx.is_strict);
        }
    } else if s.kind == STMT_LABEL {
        low_hoist_funcs(lc, m, a, r, ir, ctx, s.b);
    } else if s.kind == STMT_EXPORT_DECL {
        low_hoist_funcs(lc, m, a, r, ir, ctx, s.a);
    } else if s.kind == STMT_EXPORT_DEFAULT && (s.flags & SF_EXPORT_STMT) != 0 {
        low_hoist_funcs(lc, m, a, r, ir, ctx, s.a);
    }
}

fn low_init_func_bindings(ir: IrModule&, r: const Res&, func_id: i64) {
    // Preflight the complete set of global declarations before mutating
    // the object. A rejected function cannot leave earlier vars behind.
    let scope = r.funcs[func_id];
    if scope.script_source {
        for i in scope.binding_count {
            let b = r.bindings[r.binding_ids[scope.binding_start + i]];
            if b.script_lexical { ir_emit(ir, IR_SCRIPT_LEXICAL, b.atom, 0, 1); }
        }
    }
    for i in scope.eval_count {
        let b = r.bindings[r.eval_bindings[scope.eval_first + i]];
        if b.eval_target >= 0 && !r.bindings[b.eval_target].is_global { continue; }
        ir_emit(ir, IR_REALM_GLOBAL, 0, 0, 0);
        ir_emit(ir, IR_EVAL_DECLARE, b.atom, if b.eval_function { 3 } else { 2 }, 0);
    }
    for i in scope.binding_count {
        let b = r.bindings[r.binding_ids[scope.binding_start + i]];
        if b.script_lexical {
            ir_emit(ir, IR_SCRIPT_LEXICAL, b.atom, if b.is_const { 1 } else { 0 }, 0);
            continue;
        }
        if b.eval_decl {
            if b.eval_target < 0 || r.bindings[b.eval_target].is_global {
                ir_emit(ir, IR_REALM_GLOBAL, 0, 0, 0);
                ir_emit(ir, IR_EVAL_DECLARE, b.atom, if b.eval_function { 1 } else { 0 }, if scope.script_source { 1 } else { 0 });
            } else if r.bindings[b.eval_target].kind == BK_EVAL_ENV {
                ir_emit(ir, IR_UPVAL_GET, b.eval_upval, 0, 0);
                ir_emit(ir, IR_EVAL_DECLARE, b.atom, 0, 0);
            }
            continue;
        }
        if b.is_global {
            ir_emit(ir, IR_GLOBAL_DECL, b.atom, 0, 0);
            continue;
        }
        if b.scope_local || b.kind == BK_PRIVATE || b.kind == BK_INITIALIZER { continue; }
        if b.kind == BK_THIS {
            if b.captured {
                ir_emit(ir, IR_THIS, 0, 0, 0);
                ir_emit(ir, IR_CELL_NEW, 0, 0, 0);
                ir_emit(ir, IR_LOCAL_SET, b.slot, 0, 0);
            }
            continue;
        }
        if b.kind == BK_EVAL_ENV {
            ir_emit(ir, IR_EVAL_ENV, 0, 0, 0);
        } else if b.kind == BK_HOME {
            ir_emit(ir, IR_HOME_OBJECT, 0, 0, 0);
        } else if b.kind == BK_TARGET {
            ir_emit(ir, IR_NEW_TARGET, 0, 0, 0);
        } else if b.kind == BK_SELF {
            ir_emit(ir, IR_CALLEE, 0, 0, 0);
        } else if b.kind == BK_ARGUMENTS {
            ir_emit(ir, IR_ARGUMENTS_OBJ, 0, 0, 0);
        } else if b.is_tdz {
            ir_emit(ir, IR_TDZ_VAL, 0, 0, 0);
        } else {
            ir_emit(ir, IR_UNDEF, 0, 0, 0);
        }
        if b.captured {
            // Ordinary lexical bindings have explicit reads and writes.
            // Keep module, private, receiver and other implicit cells opaque.
            let local = b.module_slot < 0 && (b.kind == BK_FUNC || b.kind == BK_PARAM ||
                        b.kind == BK_VAR || b.kind == BK_LET || b.kind == BK_CONST);
            ir_emit(ir, IR_CELL_NEW, b.module_slot + 1, 0, if local { r.binding_ids[scope.binding_start+i]+1 } else { 0 });
        }
        ir_emit(ir, IR_LOCAL_SET, b.slot, 0, 0);
    }
}

fn low_compile_func(lc: Lowerer&, m: Model&, a: const Ast&, r: const Res&, ir: IrModule&, fid: i64) {
    if lc.func_lowered[fid] { return; }
    lc.func_lowered[fid] = true;
    lc.fin_jumps.clear();

    let fr = r.funcs[fid];
    let ast_fid = fid - 1;
    var f = a.funcs[ast_fid];
    if (f.flags & FN_AGENT_CALLBACK) != 0 { f.flags |= FN_ASYNC; }
    let ops_start = ir.ops.len;
    let owner_cls = lc.func_owner_class[fid];
    let is_derived_ctor = owner_cls >= 0 && ((f.flags & FN_CONSTRUCTOR) != 0) && lc.class_has_super[owner_cls];

    var ctx = LowerCtx {
        func_id: fid,
        is_strict: fr.is_strict,
        is_async: (f.flags & (FN_ASYNC | FN_GEN)) == FN_ASYNC,
        is_async_gen: (f.flags & (FN_ASYNC | FN_GEN)) == (FN_ASYNC | FN_GEN),
        next_local: fr.local_count,
        ctrl_depth: 0,
        cur_class_id: owner_cls,
    };
    ctx.super_this_uv = fr.super_this_uv;
    ctx.super_ctor = fr.super_ctor;
    ctx.home_uv = fr.home_uv;
    ctx.target_uv = fr.target_uv;
    if is_derived_ctor {
        if r.bindings[fr.this_binding].captured { ctx.this_cell = r.bindings[fr.this_binding].slot; }
        ctx.this_local = low_alloc_temp(ctx);
        ir_emit(ir, IR_TDZ_VAL, 0, 0, 0);
        ir_emit(ir, IR_LOCAL_SET, ctx.this_local, 0, 0);
    }

    // Ordinary async functions enter their frame immediately. Even
    // parameter initialization failures must reject the returned promise.
    if ctx.is_async { ir_emit(ir, IR_GEN_START, 0, 0, 0); }
    low_init_func_bindings(ir, r, fid);

    if owner_cls >= 0 && a.classes[owner_cls].initializer == ast_fid {
        low_class_fields(lc, m, a, r, ir, ctx, owner_cls, false);
    } else if owner_cls >= 0 && a.classes[owner_cls].static_initializer == ast_fid {
        low_class_fields(lc, m, a, r, ir, ctx, owner_cls, true);
    }
    // Base classes initialize before evaluating parameter defaults.
    if (f.flags & FN_CONSTRUCTOR) != 0 && !is_derived_ctor {
        low_initialize_instance(ir, ctx, fr.initializer_uv);
    }
    // Unpack parameters.
    var arity: i64 = 0;
    for i in f.params_len {
        let pid = a.ids[f.params_start + i];
        if pid >= 0 && a.pats[pid].kind == PAT_REST {
            ir_emit(ir, IR_REST_ARR, i, 0, 0);
            low_pat_assign(lc, m, a, r, ir, ctx, a.pats[pid].a, true);
            break;
        }
        if pid >= 0 && a.pats[pid].kind != PAT_ASSIGN && arity == i {
            arity += 1;
        }
        ir_emit(ir, IR_ARG_GET, i, 0, 0);
        low_pat_assign(lc, m, a, r, ir, ctx, pid, true);
    }

    if fr.param_environment {
        for i in fr.binding_count {
            let bid = r.binding_ids[fr.binding_start + i];
            let binding = r.bindings[bid];
            if binding.initial_from < 0 { continue; }
            low_emit_binding_get(ir, r, binding.initial_from, -1);
            low_emit_binding_set(ir, m, r, bid, -1, true, ctx.is_strict);
        }
    }

    // Only the last occurrence of a repeated parameter name is mapped.
    if fr.mapped_args {
        for i in f.params_len {
            let bid = r.pat_binding[a.ids[f.params_start + i]];
            var shadowed = false;
            var j = i + 1;
            while j < f.params_len {
                if a.pats[a.ids[f.params_start + j]].a == r.bindings[bid].atom { shadowed = true; break; }
                j += 1;
            }
            if !shadowed {
                low_emit_binding_get(ir, r, fr.arguments_binding, -1);
                ir_emit(ir, IR_MAP_ARG, i, r.bindings[bid].slot, 0);
            }
        }
    }
    if (f.flags & FN_GEN) != 0 { ir_emit(ir, IR_GEN_START, 0, 0, 0); }
    let default_derived = is_derived_ctor && (f.flags & FN_DEFAULT_CTOR) != 0;
    if default_derived {
        ir_emit(ir, IR_HOME_OBJECT, 0, 0, 0);
        ir_emit(ir, IR_GET_PROTO, 0, 0, 0);
        if f.forwarded_source >= 0 {
            low_source_call(lc, m, a, r, ir, ctx, a.exprs[f.forwarded_source]);
        } else {
            ir_emit(ir, IR_NEW_TARGET, 0, 0, 0);
            ir_emit(ir, IR_REST_ARR, 0, 0, 0);
            ir_emit(ir, IR_SUPER_CALL_SPREAD, 0, 0, 0);
        }
        ir_emit(ir, IR_LOCAL_SET, ctx.this_local, 0, 0);
    }
    if default_derived { low_initialize_instance(ir, ctx, fr.initializer_uv); }

    if (f.flags & FN_EXPR_BODY) != 0 {
        low_expr(lc, m, a, r, ir, ctx, f.body_expr);
        ir_emit(ir, IR_RETURN, 0, 0, 0);
    } else if f.body_stmt >= 0 {
        if (f.flags & FN_EVAL) != 0 {
            ctx.completion = low_alloc_temp(ctx);
            ir_emit(ir, IR_UNDEF, 0, 0, 0);
            ir_emit(ir, IR_LOCAL_SET, ctx.completion, 0, 0);
        }
        let blk = a.stmts[f.body_stmt];
        if blk.kind == STMT_BLOCK {
            low_statement_list(lc, m, a, r, ir, ctx, blk.a, blk.b);
        } else {
            low_hoist_funcs(lc, m, a, r, ir, ctx, f.body_stmt);
            low_stmt(lc, m, a, r, ir, ctx, f.body_stmt);
        }
        if ctx.completion >= 0 { ir_emit(ir, IR_LOCAL_GET, ctx.completion, 0, 0); }
        else { ir_emit(ir, IR_UNDEF, 0, 0, 0); }
        ir_emit(ir, IR_RETURN, 0, 0, 0);
    }

    ir.funcs[fid] = IrFunc {
        derived_this: ctx.this_local,
        this_cell: ctx.this_cell,
        super_this_uv: fr.super_this_uv,
        mapped_args: fr.mapped_args,
        field_key_count: ir.funcs[fid].field_key_count,
        id: fid,
        name_atom: f.name_atom,
        arity: arity,
        local_count: ctx.next_local,
        upval_start: fr.upval_start,
        upval_len: fr.upval_len,
        flags: f.flags,
        ops_start: ops_start,
        ops_len: ir.ops.len - ops_start,
        is_strict: fr.is_strict,
        source_start: f.source_start, source_end: f.source_end,
    };
}

fn low_name_before(m: const Model&, lhs: i64, rhs: i64) -> bool {
    let a = model_atom_bytes(m, lhs);
    let b = model_atom_bytes(m, rhs);
    for i in a.len {
        if i >= b.len { return false; }
        if a[i] != b[i] { return a[i] < b[i]; }
    }
    return a.len < b.len;
}

// Flatten each deferred dependency graph in source order. Stop at
// top-level await boundaries, which must run even for deferred import.
fn low_deferred_dependencies(a: const Ast&, ir: IrModule&) {
    var seen: i64[>..] = [];
    var work: i64[>..] = [];
    seen.resize(a.units.len, -1);
    for root_id in a.units.len {
        work.push(root_id);
        while work.len > 0 {
            let target = work[work.len-1];
            work.resize(work.len-1, 0);
            if seen[target] == root_id { continue; }
            seen[target] = root_id;
            let unit = a.units[target];
            ir.deferred_deps.push(DeferredDependency { root_id: root_id, target: target, async_module: unit.has_await });
            if unit.has_await { continue; }
            for i in unit.count {
                let s = a.stmts[a.ids[unit.first+unit.count-i-1]];
                if (s.kind == STMT_IMPORT || s.kind == STMT_EXPORT_NAMED) && s.d >= 0 { work.push(s.d); }
            }
        }
    }
}

// Identify local constant dictionaries by resolved binding, including
// reads in nested closures. A const alone does not freeze its value.
// Permit reads and Object.hasOwn queries only. The optimizer separately
// checks for mutation of the builtins and prototype chain.
fn low_record_bindings(lc: Lowerer&, m: const Model&, a: const Ast&, r: const Res&) {
    for d in a.var_decls {
        if d.init < 0 || a.pats[d.pat].kind != PAT_IDENT { continue; }
        let obj = a.exprs[d.init];
        if obj.kind != EXPR_OBJECT { continue; }
        let bid = r.pat_binding[d.pat];
        if bid < 0 || r.bindings[bid].kind != BK_CONST || r.bindings[bid].func_id == 0 { continue; }
        var plain = true;
        for i in obj.b {
            let prop = a.props[obj.a+i];
            if prop.kind != PROP_DATA || prop.key_atom < 0 || (prop.flags & PF_COMPUTED) != 0 ||
               model_atom_bytes(m, prop.key_atom) == "__proto__" || prop.val_expr < 0 ||
               a.exprs[prop.val_expr].kind > EXPR_STR { plain = false; break; }
        }
        if plain {
            if lc.record_binding.len == 0 { lc.record_binding.resize(r.bindings.len, false); }
            lc.record_binding[bid] = true;
        }
    }
    if lc.record_binding.len == 0 { return; }
    var read: bool[>..] = [];
    read.resize(a.exprs.len, false);
    for e in a.exprs {
        if e.kind == EXPR_MEMBER && (e.flags & EF_COMPUTED) != 0 { read[e.a] = true; }
        if e.kind != EXPR_CALL || e.c != 2 { continue; }
        let callee = a.exprs[e.a];
        if callee.kind != EXPR_MEMBER || (callee.flags & (EF_COMPUTED | EF_PRIVATE)) != 0 ||
           model_atom_bytes(m, callee.b) != "hasOwn" { continue; }
        let base = a.exprs[callee.a];
        if base.kind == EXPR_IDENT && r.expr_binding[callee.a] < 0 && model_atom_bytes(m, base.a) == "Object" {
            read[a.ids[e.b]] = true;
        }
    }
    for i in a.exprs.len {
        let bid = r.expr_binding[i];
        if bid >= 0 && a.exprs[i].kind == EXPR_IDENT && !read[i] { lc.record_binding[bid] = false; }
    }
}

// Keep the transitive static graph in the entry. Each remaining source
// owns one contiguous range of functions, ending with its initializer.
// A dependency shared by several lazy importers gets just one chunk.
fn low_chunks(a: const Ast&, ir: IrModule&) {
    if a.units.len == 0 { return; }
    var eager: bool[>..] = [];
    eager.resize(a.units.len, false);
    var work: i64[>..] = [];
    work.push(a.entry_unit);
    eager[a.entry_unit] = true;
    var index: i64 = 0;
    while index < work.len {
        let unit = a.units[work[index]];
        index += 1;
        for i in unit.count {
            let s = a.stmts[a.ids[unit.first+i]];
            if (s.kind == STMT_IMPORT || s.kind == STMT_EXPORT_NAMED) && s.d >= 0 && !eager[s.d] {
                eager[s.d] = true;
                work.push(s.d);
            }
        }
    }
    for i in a.units.len {
        let unit = a.units[i];
        if !eager[i] && unit.first_fid > 0 && unit.failure == 0 && unit.format_id == MODULE_JS {
            ir.chunks.push(IrChunk { unit: i, first: unit.first_fid, last: unit.fid });
        }
    }
}

fn lower_program(m: Model&, a: const Ast&, r: const Res&, ir: IrModule&, split: bool) {
    ir.is_module = a.is_module;
    var lc = Lowerer {};
    lc.func_lowered.resize(a.funcs.len + 1, false);
    lc.class_parent.resize(a.classes.len, -1);
    lc.func_owner_class.resize(a.funcs.len + 1, -1);
    lc.class_has_super.resize(a.classes.len, false);
    low_record_bindings(lc, m, a, r);
    lc.binding_to_fid.resize(r.bindings.len, 0);
    lc.class_ctor.resize(r.bindings.len, -1);
    for ast_fid in a.funcs.len {
        let bid = r.func_name_binding[ast_fid];
        if bid >= 0 && bid < lc.binding_to_fid.len {
            if lc.binding_to_fid[bid] == 0 {
                lc.binding_to_fid[bid] = ast_fid + 1;
            } else {
                lc.binding_to_fid[bid] = -1;
            }
        }
    }

    for d in a.var_decls {
        if d.init < 0 || a.pats[d.pat].kind != PAT_IDENT || a.exprs[d.init].kind != EXPR_FUNC { continue; }
        let bid = r.pat_binding[d.pat];
        if bid < 0 { continue; }
        let b = r.bindings[bid];
        if b.kind != BK_CONST || b.is_global || b.script_lexical || b.eval_decl { continue; }
        ir.declarations.push(IrDeclaration {
            binding: bid, owner: b.func_id, slot: b.slot, target: a.exprs[d.init].a + 1, captured: b.captured, fixed: true,
        });
    }

    // A named function passed to another named function supplies a hint
    // for direct calls through that parameter. The runtime still tests the
    // actual callee and loads its own environment on every call.
    for e in a.exprs {
        if e.kind != EXPR_CALL || e.a < 0 || e.c == 0 { continue; }
        let target = low_call_hint(lc, a, r, e.a);
        if target <= 0 { continue; }
        let f = a.funcs[target-1];
        for i in e.c {
            if i >= f.params_len { break; }
            let arg = a.ids[e.b+i];
            if arg < 0 || a.exprs[arg].kind == EXPR_SPREAD { break; }
            let fid = low_call_hint(lc, a, r, arg);
            if fid <= 0 { continue; }
            let pid = a.ids[f.params_start+i];
            if pid < 0 || a.pats[pid].kind != PAT_IDENT { continue; }
            let bid = r.pat_binding[pid];
            if bid < 0 { continue; }
            let prev = lc.binding_to_fid[bid];
            if prev == 0 { lc.binding_to_fid[bid] = fid; }
            else if prev != fid { lc.binding_to_fid[bid] = -1; }
        }
    }

    // Check if `print` or `console` is ever declared or assigned anywhere in the program.
    for b in r.bindings {
        if b.atom == ATOM_PRINT { lc.print_shadowed = true; }
        if b.atom == ATOM_CONSOLE { lc.console_shadowed = true; }
    }
    // A reference to console outside a direct console.log call can
    // escape through an alias, including Object.defineProperty. Keep the
    // tiny standalone print path only when all references are accounted for.
    var console_refs: i64 = 0;
    var log_calls: i64 = 0;
    for e in a.exprs {
        if e.kind == EXPR_IDENT && e.a == ATOM_CONSOLE { console_refs += 1; }
        if e.kind == EXPR_IDENT && e.a == ATOM_GLOBAL_THIS {
            lc.console_shadowed = true;
            lc.print_shadowed = true;
        }
        if e.kind == EXPR_CALL && e.a >= 0 {
            let callee = a.exprs[e.a];
            if callee.kind == EXPR_MEMBER && (callee.flags & EF_COMPUTED) == 0 && callee.b == ATOM_LOG && callee.a >= 0 {
                let base = a.exprs[callee.a];
                if base.kind == EXPR_IDENT && base.a == ATOM_CONSOLE { log_calls += 1; }
            }
        }
        if e.kind == EXPR_ASSIGN && (e.flags & EF_PAT_TARGET) == 0 && e.a >= 0 {
            let lhs = a.exprs[e.a];
            if lhs.kind == EXPR_IDENT && lhs.a == ATOM_PRINT { lc.print_shadowed = true; }
        }
    }
    if console_refs != log_calls { lc.console_shadowed = true; }

    // Copy flattened upval specs into IrModule.
    for u in r.upvals { ir.upvals.push(u); }

    // Pre-allocate slots for func 0 (top-level) + all AST functions 1..N.
    ir.funcs.resize(a.funcs.len + 1, IrFunc {});

    // Lower top-level script/module as func 0.
    let fr0 = r.funcs[0];
    var ctx0 = LowerCtx {
        func_id: 0,
        is_strict: fr0.is_strict,
        next_local: fr0.local_count,
        ctrl_depth: 0,
    };
    let ops0_start = ir.ops.len;
    ir.has_defer = a.has_defer;
    if a.has_defer { low_deferred_dependencies(a, ir); }
    if split { low_chunks(a, ir); }
    ir.entry_unit = a.entry_unit;
    ir.unit_count = a.units.len;
    ir.module_slots = r.module_slots;
    for req in a.requests { ir.requests.push(req); }
    if a.prelude >= 0 {
        lc.pending_funcs.push(a.prelude + 1);
        ir_emit(ir, IR_CLOSURE, a.prelude + 1, 0, 0);
        ir_emit(ir, IR_REALM_GLOBAL, 0, 0, 0);
        ir_emit(ir, IR_CALL, 0, 0, 0);
        ir_emit(ir, IR_POP, 0, 0, 0);
    }
    if r.restricted_global {
        ir_emit(ir, IR_THROW_ERR, model_intern(m, "Cannot redeclare a restricted global binding"), 4, 0);
    }
    low_init_func_bindings(ir, r, 0);
    if a.eval_callbacks >= 0 {
        let callbacks = a.exprs[a.eval_callbacks];
        for i in callbacks.source_count {
            let item = a.prepared[callbacks.source_first + i];
            if item.fid < 0 || r.funcs[item.fid + 1].eval_conflict {
                ir_emit(ir, IR_NULL, 0, 0, 0);
            } else {
                lc.pending_funcs.push(item.fid + 1);
                ir_emit(ir, IR_CLOSURE, item.fid + 1, 0, 0);
            }
            ir_emit(ir, IR_EVAL_REGISTER, a.source_args[item.first], 0, 0);
        }
    }
    for i in a.units.len {
        let unit = a.units[i];
        if unit.fid > 0 {
            lc.pending_funcs.push(unit.fid);
            ir_emit(ir, IR_CLOSURE, unit.fid, 0, 0);
        } else { ir_emit(ir, IR_UNDEF, 0, 0, 0); }
        ir_emit(ir, IR_MODULE_REGISTER, i, if i == 0 { 1 } else { unit.failure }, 0);
    }
    // Namespace keys are sorted independently of declaration order.
    var ordered: i64[>..] = [];
    for i in a.exports.len {
        if a.exports[i].star || r.export_binding[i] == -1 { continue; }
        var j = ordered.len;
        ordered.push(i);
        while j > 0 {
            let prev = a.exports[ordered[j-1]];
            let next = a.exports[i];
            if prev.owner < next.owner || (prev.owner == next.owner && !low_name_before(m, next.name, prev.name)) { break; }
            ordered[j] = ordered[j-1];
            j -= 1;
        }
        ordered[j] = i;
    }
    for i in ordered {
        let ex = a.exports[i];
        let bid = r.export_binding[i];
        let slot = if bid < 0 { bid } else { r.bindings[bid].module_slot };
        ir_emit(ir, IR_MODULE_EXPORT, ex.owner, ex.name, slot);
    }
    if a.has_defer {
        for i in a.units.len { ir_emit(ir, IR_MODULE_ARM, i, 0, 0); }
    }
    if a.units.len > 0 { ir_emit(ir, IR_MODULE_READY, 0, 0, 0); }
    low_statement_list(lc, m, a, r, ir, ctx0, a.root_start, a.root_len);
    if a.entry_unit > 0 { ir_emit(ir, IR_MODULE_LOAD, a.entry_unit, 0, 0); }
    ir_emit(ir, IR_UNDEF, 0, 0, 0);
    ir_emit(ir, IR_RETURN, 0, 0, 0);
    ir.funcs[0] = IrFunc {
        id: 0,
        name_atom: -1,
        arity: 0,
        local_count: ctx0.next_local,
        upval_start: fr0.upval_start,
        upval_len: fr0.upval_len,
        flags: 0,
        ops_start: ops0_start,
        ops_len: ir.ops.len - ops0_start,
        is_strict: fr0.is_strict,
    };
    lc.func_lowered[0] = true;

    if a.empty_constructors >= 0 {
        ir.empty_constructors = a.empty_constructors + 1;
        for i in 4 { lc.pending_funcs.push(ir.empty_constructors + i); }
    }
    // Drain pending functions queue (closures discovered while lowering!).
    var q: i64 = 0;
    while q < lc.pending_funcs.len {
        let fid = lc.pending_funcs[q];
        q += 1;
        if fid > 0 && fid <= a.funcs.len {
            low_compile_func(lc, m, a, r, ir, fid);
        }
    }
}
