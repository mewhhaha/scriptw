// Plan resumable control flow at compile time. Only control flow crossing
// a suspension or leaving a structured region needs the resume dispatcher.
import std;
import model;
import ast;
import ir;
import wasm_enc;
import rt_layout;
import rt_core;

struct GenPoint {
    block_id: i64 = -1,
    depth: i64 = 0,
    handler: i64 = -1,
    opener: i64 = -1,
    alternate: i64 = -1,
    end: i64 = -1,
    // Earliest label targeted in this region, or -1 for a suspension.
    earliest: i64 = -1,
    dispatch: bool = false,
}

root struct GenPlan {
    points: GenPoint[>..] = [],
    count: i64 = 0,
    max_depth: i64 = 0,
    empty_start: bool = false,
    has_yield: bool = false,
    resume_loop: bool = false,
}

fn gen_boundary(c: i64) -> bool {
    return (c >= IR_BLOCK && c <= IR_THROW) || c == IR_RETURN || c == IR_GEN_START || c == IR_YIELD;
}

// IR operands crossing a block edge are boxed i64s. Tests produce i32s
// consumed immediately by IF or BR_IF, never by a suspension.
fn gen_stack_delta(op: IrOp) -> i64 {
    let c = op.code;
    if (c >= IR_UNDEF && c <= IR_TDZ_VAL) || c == IR_DUP || c == IR_LOCAL_GET || c == IR_CELL_GET || c == IR_UPVAL_GET || c == IR_FAR_GET || c == IR_GLOBAL_HAS || c == IR_GLOBAL_GET || c == IR_GLOBAL_TYPEOF || c == IR_GLOBAL_DEL { return 1; }
    if (c >= IR_THIS && c <= IR_ARGUMENTS_OBJ) || c == IR_NEW_OBJ || c == IR_TEMPLATE || c == IR_NEW_ARR || c == IR_CLOSURE || c == IR_HOME_OBJECT || c == IR_CALLEE || c == IR_RESUME_KIND || c == IR_RESUME_VALUE { return 1; }
    if c == IR_MODULE_REGISTER || c == IR_DYNAMIC_IMPORT { return -1; }
    if c == IR_SOURCE_RESTORE { return -1; }
    if c == IR_SOURCE_ENTER || c == IR_AGENT_YIELD || c == IR_EVAL_ENV || c == IR_REALM_GLOBAL { return 1; }
    if c == IR_EVAL_DECLARE { return -1; }
    if c == IR_AGENT_START { return -3 - op.a; }
    if c == IR_LITERAL_ARRAY { return 1; }
    if c == IR_DECORATE { return -9; }
    if c == IR_INITIALIZERS { return -2; }
    if c == IR_SET_RECEIVER { return -3; }
    if c == IR_MODULE_DATA { return 1; }
    if c == IR_MODULE_GET { return 1; }
    if c == IR_FIELD_KEY || c == IR_RESOURCE_BEGIN || c == IR_LEAD { return 1; }
    if c == IR_RESOURCE_ADD { return -1; }
    if c == IR_RESOURCE_END { return -2; }
    if c == IR_SET_FIELD_KEY || c == IR_POP || c == IR_MAP_ARG || c == IR_LOCAL_SET || c == IR_CELL_SET || c == IR_UPVAL_SET || c == IR_GLOBAL_SET || (c >= IR_ADD && c <= IR_INSTANCEOF) { return -1; }
    if c == IR_ARR_PUSH || c == IR_ARR_SPREAD || c == IR_PROP_SET || c == IR_ELEM_GET || c == IR_ELEM_DEL || c == IR_DEF_PROP || c == IR_OBJ_SPREAD || c == IR_SET_PROTO || c == IR_OBJ_REST || c == IR_NEW_SPREAD || c == IR_CLASS_INIT { return -1; }
    if c == IR_ELEM_SET || c == IR_DEF_ELEM || c == IR_DEF_ACCESSOR || c == IR_GET_RECEIVER || c == IR_CALL_SPREAD || c == IR_SUPER_CALL_SPREAD { return -2; }
    if c == IR_ITER_STEP || c == IR_ITER_GUARD { return -1; }
    if c == IR_CALL || c == IR_SUPER_CALL { return -1 - op.a; }
    if c == IR_NEW { return -op.a; }
    if c == IR_PRINT_ARGS { return 1 - op.a; }
    if c == IR_IF || c == IR_IF_VAL || c == IR_BR_IF || c == IR_THROW || c == IR_RETURN || c == IR_YIELD { return -1; }
    return 0;
}

fn gen_plan(g: GenPlan&, ir: const IrModule&, f: IrFunc) {
    var labels: i64[>..] = [];
    var handler: i64 = -1;
    var depth: i64 = 0;
    g.points.resize(f.ops_len + 1, GenPoint {});
    for i in f.ops_len {
        let op = ir.ops[f.ops_start + i];
        let c = op.code;
        if i == 0 && c == IR_GEN_START { g.empty_start = true; }
        if c == IR_YIELD { g.has_yield = true; }
        g.points[i].depth = depth;
        g.points[i].handler = handler;
        if depth > g.max_depth { g.max_depth = depth; }
        depth += gen_stack_delta(op);
        if c == IR_BLOCK || c == IR_LOOP || c == IR_IF || c == IR_IF_VAL {
            g.points[i].earliest = i;
            labels.push(i);
        } else if c == IR_TRY_BEGIN {
            // Structured lowering counts two blocks and a try_table.
            g.points[i].earliest = i;
            labels.push(i); labels.push(i); labels.push(i);
            handler = i;
        } else if c == IR_YIELD || c == IR_GEN_START {
            if labels.len > 0 { g.points[labels[labels.len-1]].earliest = -1; }
        } else if c == IR_BR || c == IR_BR_IF {
            let target = labels[labels.len - 1 - op.a];
            g.points[i].opener = target;
            let inner = labels[labels.len-1];
            g.points[inner].earliest = min(g.points[inner].earliest, target);
        } else if c == IR_ELSE || c == IR_TRY_CATCH {
            let outer = labels[labels.len - 1];
            g.points[i].opener = outer;
            g.points[outer].alternate = i + 1;
            depth = g.points[outer].depth;
            if c == IR_TRY_CATCH {
                labels.pop(); labels.pop();
                handler = g.points[outer].handler;
            } else { depth -= 1; }
        } else if c == IR_END || c == IR_TRY_END {
            let outer = labels[labels.len - 1];
            labels.pop();
            g.points[outer].end = i + 1;
            if labels.len > 0 {
                let parent = labels[labels.len-1];
                g.points[parent].earliest = min(g.points[parent].earliest, g.points[outer].earliest);
            }
            depth = g.points[outer].depth;
            if ir.ops[f.ops_start + outer].code == IR_IF { depth -= 1; }
        }
    }
    // A whole region can use ordinary Wasm labels when every jump
    // stays inside it. A nested arm may then freely break to its parent.
    // Keep an enclosing resumable try active across that ordinary code.
    var direct_end: i64 = 0;
    var start = true;
    for i in f.ops_len {
        let pt = g.points[i];
        if start {
            g.points[i].block_id = g.count;
            g.count += 1;
        }
        if i >= direct_end && pt.earliest == i { direct_end = pt.end; }
        start = i >= direct_end && gen_boundary(ir.ops[f.ops_start+i].code);
        g.points[i].dispatch = start;
        if start && ir.ops[f.ops_start+i].code == IR_LOOP { g.resume_loop = true; }
    }
    g.points[f.ops_len].block_id = g.count;
}

// The generic JS ABI reserves local 4 for new.target. Generators cannot
// be constructed. This slot carries the callee on entry, iterator on resume.
// Locals 9 and 10 are the frame pointer and continuation number.
const GEN_FRAME: i64 = 9;
const GEN_PC: i64 = 10;
const GEN_SP: i64 = 11;
// An async function has one block for its task object, its only request and
// its frame.
const TASK_REQUEST: i64 = 48;
const TASK_FRAME: i64 = 80;

struct GenSave {
    offset: i64 = 0,
    depth: i64 = 0,
}

// Scan after emitting the body so implicit uses (including captures,
// exception handlers and GC roots) participate. Locals start as undefined
// on every invocation. Only values written before a suspension and read
// later need to persist. A dispatch loop can carry a late write to an
// earlier read, so retain every slot if such a loop exists. Ordinary Wasm
// loops never contain a suspension. Operand stack values are always saved.
fn gen_frame_layout(code: u8[>..]&, rt: const RtPlan&, g: const GenPlan&, task: bool, base: i64, count: i64, start: i64, saves: const GenSave[:]) {
    var written: i64[>..] = [];
    var needed: bool[>..] = [];
    written.resize(count, code.len);
    needed.resize(count, false);
    var keep_all = g.resume_loop;
    var pos = start;
    var next: i64 = 0;
    var boundary: i64 = -1;
    var depth: i64 = 0;
    for i in saves.len { depth = max(depth, saves[i].depth); }
    while !keep_all && pos < code.len {
        if next < saves.len && saves[next].offset == pos {
            boundary = pos;
            next += 1;
        }
        let at = pos;
        let op = code[pos];
        let arg = wb_next(code[..], pos);
        if arg < 0 { keep_all = true; }
        else if op >= 0x20 && op <= 0x22 && arg >= base && arg < base + count {
            let slot = arg - base;
            if op == 0x20 {
                if written[slot] < boundary { needed[slot] = true; }
            } else if at < written[slot] { written[slot] = at; }
        }
    }
    var slots: i64[>..] = [];
    for j in count {
        if keep_all || next != saves.len || needed[j] { slots.push(j); }
    }
    var body: u8[>..] = [];
    body.append(code[0..start]);
    gen_prologue(body, rt, g, task, base, count, slots[..], depth);
    pos = start;
    for i in saves.len {
        let save = saves[i];
        body.append(code[pos..save.offset]);
        for j in slots.len + save.depth {
            let slot = if j < slots.len { slots[j] } else { count + j - slots.len };
            w_local_get(body, GEN_FRAME); w_local_get(body, base + slot); w_i64_store(body, 24 + j * 8);
        }
        pos = save.offset;
    }
    body.append(code[pos..]);
    code.clear();
    code.append(body[..]);
}

fn gen_prologue(b: u8[>..]&, rt: const RtPlan&, g: const GenPlan&, task: bool, base: i64, count: i64, slots: const i64[:], depth: i64) {
    // Keep the frame allocation and argument offset stable. Shrinking
    // allocations also changes which requests pay for collection.
    let size = 24 + (count + g.max_depth) * 8;
    w_has_tag_local(b, 4, TAG_FN);
    w_if(b, WT_VOID);
        // Keep the original argument list for arguments and rest references.
        w_local_get(b, 3); w_i32_const(b, 3); w_i32_shl(b); w_i32_const(b, if task { size + TASK_FRAME } else { size }); w_i32_add(b);
        w_call(b, rt.fn_alloc);
        if task { w_i32_const(b, TASK_FRAME); w_i32_add(b); }
        w_local_set(b, GEN_FRAME);
        w_local_get(b, GEN_FRAME); w_local_get(b, 4); w_i32_wrap_i64(b); w_i32_store(b, 4);
        w_local_get(b, GEN_FRAME); w_local_get(b, 1); w_i64_store(b, 8);
        w_local_get(b, GEN_FRAME); w_local_get(b, 3); w_i32_store(b, 16);
        w_local_get(b, GEN_FRAME); w_local_get(b, GEN_FRAME); w_i32_const(b, size); w_i32_add(b); w_i32_store(b, 20);
        w_local_get(b, GEN_FRAME); w_i32_load(b, 20); w_local_get(b, 2);
        w_local_get(b, 3); w_i32_const(b, 3); w_i32_shl(b); w_memory_copy(b);
    w_else(b);
        w_local_get(b, 4); w_i32_wrap_i64(b); w_i32_load(b, 28); w_local_tee(b, GEN_FRAME);
        w_i32_load(b, 0); w_local_set(b, GEN_PC);
        // A leading GEN_START suspends before any JS local or operand
        // is written. The first resume already has fresh entry locals.
        if !g.empty_start || g.has_yield {
            if g.empty_start {
                w_local_get(b, GEN_PC); w_i32_const(b, g.points[1].block_id); w_i32_ne(b);
                w_if(b, WT_VOID);
            }
            for j in slots.len + depth {
                let slot = if j < slots.len { slots[j] } else { count + j - slots.len };
                w_local_get(b, GEN_FRAME); w_i64_load(b, 24 + j * 8); w_local_set(b, base + slot);
            }
            if g.empty_start { w_end(b); }
        }
    w_end(b);
    w_global_get(b, rt.g_arg_sp); w_local_set(b, GEN_SP);
    w_block(b, WT_VOID);
    w_loop(b, WT_VOID);
    for j in g.count { w_block(b, WT_VOID); }
    w_local_get(b, GEN_PC);
    b.push(0x0E); wb_u32(b, g.count);
    for j in g.count { wb_u32(b, j); }
    wb_u32(b, g.count + 1);
}

fn gen_enter_block(b: u8[>..]&, rt: const RtPlan&, pt: GenPoint, stack: i64) {
    w_end(b);
    if pt.handler >= 0 {
        w_block(b, WT_VOID);
        w_block(b, WT_I64);
        w_try_table_catch(b, WT_VOID, rt.tag_js_exn, 0);
    }
    for j in pt.depth { w_local_get(b, stack + j); }
}

fn gen_terminate(b: u8[>..]&, wm: WasmModule&, rt: RtPlan&, m: Model&, g: const GenPlan&, ir: const IrModule&, f: IrFunc, i: i64, base: i64, depth_mark: i64, saves: GenSave[>..]&) {
    let pt = g.points[i];
    let op = ir.ops[f.ops_start + i];
    let c = op.code;
    let loop_depth = g.count - g.points[i + 1].block_id;
    let extra = if pt.handler >= 0 { 3 } else { 0 };
    if c == IR_RETURN { w_trace_leave(b, rt); w_return(b); }
    else if c == IR_THROW { w_throw(b, rt.tag_js_exn); }
    else {
        let cond = c == IR_IF || c == IR_IF_VAL || c == IR_BR_IF;
        if cond { w_local_set(b, 5); }
        if c == IR_YIELD { w_local_set(b, base - 1); }
        let count = pt.depth + gen_stack_delta(op);
        for j in count { w_local_set(b, base + f.local_count + count - 1 - j); }
        var yes = i + 1;
        var no = i + 1;
        if c == IR_IF || c == IR_IF_VAL {
            no = if pt.alternate >= 0 { pt.alternate } else { pt.end };
        } else if c == IR_ELSE || c == IR_TRY_CATCH {
            yes = g.points[pt.opener].end;
        } else if c == IR_BR || c == IR_BR_IF {
            yes = if ir.ops[f.ops_start + pt.opener].code == IR_LOOP { pt.opener + 1 } else { g.points[pt.opener].end };
        }
        // The next block follows in the code. Only the others need the dispatcher.
        let next = g.points[i + 1].block_id;
        let falls = c != IR_GEN_START && c != IR_YIELD && next < g.count && (g.points[yes].block_id == next || (cond && g.points[no].block_id == next));
        if falls {
            if cond && yes != no {
                let on_true = g.points[yes].block_id != next;
                w_i32_const(b, g.points[if on_true { yes } else { no }].block_id); w_local_set(b, GEN_PC);
                w_local_get(b, 5); if !on_true { w_i32_eqz(b); }
                w_br_if(b, loop_depth + extra);
            }
            if extra > 0 { w_br(b, 2); }
        } else {
            w_i32_const(b, g.points[yes].block_id);
            if cond { w_i32_const(b, g.points[no].block_id); w_local_get(b, 5); w_select(b); }
            w_local_set(b, GEN_PC);
        }
        if c == IR_GEN_START || c == IR_YIELD {
            w_local_get(b, GEN_FRAME); w_local_get(b, GEN_PC); w_i32_store(b, 0);
            if i != 0 || !g.empty_start {
                saves.push(GenSave { offset: b.len, depth: count });
            }
            if c == IR_GEN_START {
                let task = (f.flags & FN_GEN) == 0;
                if task {
                    w_local_get(b, GEN_FRAME); w_i32_const(b, TASK_FRAME); w_i32_sub(b); w_i64_extend_i32_u(b); w_i64_const(b, TAG_OBJ); w_i64_or(b); w_local_set(b, 4);
                } else {
                    // Defaults may have changed the function's prototype.
                    w_local_get(b, 4); w_call(b, rt.fn_prototype_get); w_local_set(b, 4);
                    w_is_objlike_local(b, 4);
                    w_if(b, WT_I32); w_local_get(b, 4); w_i32_wrap_i64(b);
                    w_else(b); w_global_get(b, if (f.flags & FN_ASYNC) != 0 { rt.g_async_gen_proto } else { rt.g_gen_proto }); w_end(b);
                    w_call(b, rt.fn_new_obj); w_local_set(b, 4);
                }
                w_local_get(b, 4); w_i32_wrap_i64(b); w_i32_const(b, if task { OK_ASYNC_TASK } else if (f.flags & FN_ASYNC) != 0 { OK_ASYNC_GENERATOR } else { OK_GENERATOR }); w_i32_store(b, 0);
                w_local_get(b, 4); w_i32_wrap_i64(b); w_local_get(b, GEN_FRAME); w_i32_store(b, 28);
                if task {
                    // Internal task frames never escape. The first request
                    // runs synchronously up to the first suspension.
                    w_i32_const(b, BI_ASYNC_START); w_local_get(b, 4); w_global_get(b, rt.g_arg_sp);
                    w_i32_const(b, 0); w_i64_const(b, JS_UNDEF); w_call(b, rt.fn_call_builtin);
                } else { w_local_get(b, 4); }
            } else {
                w_local_get(b, 4); w_i32_wrap_i64(b);
                w_i32_const(b, if op.a == 0 { GEN_SUSPENDED } else if op.a == 2 { GEN_AWAIT } else { GEN_FORWARD }); w_i32_store(b, 24);
                w_local_get(b, base - 1);
            }
            w_trace_leave(b, rt); w_return(b);
        } else if !falls { w_br(b, loop_depth + extra); }
    }
    if pt.handler >= 0 {
        w_end(b); w_unreachable(b); w_end(b);
        let handler = ir.ops[f.ops_start + pt.handler];
        w_local_set(b, base + handler.a);
        w_local_get(b, GEN_SP); w_global_set(b, rt.g_arg_sp);
        w_local_get(b, depth_mark); w_global_set(b, rt.g_trace_depth);
        w_i32_const(b, g.points[g.points[pt.handler].alternate].block_id); w_local_set(b, GEN_PC);
        w_br(b, loop_depth + 1);
        w_end(b);
    }
}
