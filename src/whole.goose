// Locals that hold nothing but whole numbers, such as loop counters.
//
// A counter starts from a small constant or from the result of a bit operator,
// and then moves by small constants. It would take days to leave the range in
// which a double counts exactly, so the count can be kept in an i64 as well.
// An index needs no conversion then, and a comparison no check.
import std;
import model;
import resolve;
import ir;
import opt;

const WHOLE_STEP: f64 = 64.0;
const WHOLE_START: f64 = 4294967296.0;
const WHOLE_MAX: f64 = 4503599627370496.0;

fn whole_other_writer(c: i64) -> bool {
    return c == IR_TRY_BEGIN || c == IR_SB_INIT || c == IR_SB_PUSH_STR || c == IR_SB_PUSH_VAL || c == IR_SB_FINISH ||
           c == IR_TMP_MARK || c == IR_ITER_STEP || c == IR_DENSE_STEP || c == IR_WTF8_STEP || c == IR_SPLIT_INIT ||
           c == IR_SPLIT_KV_INIT || c == IR_SPLIT_KV_STEP || c == IR_JSON_FLAT_PARSE || c == IR_JSON_FLAT_MAT ||
           c == IR_SMAP_INIT || c == IR_SMAP_GET || c == IR_SMAP_SET || c == IR_SARR_INIT || c == IR_SARR_PUSH ||
           c == IR_SARR_SORT0 || c == IR_SARR_TO_VAL || c == IR_PROJECT_CALL || c == IR_METHOD_IS;
}

fn whole_small(n: f64, limit: f64) -> bool {
    return n >= -limit && n <= limit && (n as! i64) == n && !opt_is_neg_zero(n);
}

// Is the value that the operation before `at` leaves always whole?
fn whole_value(ir: const IrModule&, start: i64, at: i64, whole: const bool[:]) -> bool {
    var p = at;
    while true {
        p -= 1;
        while p >= start && ir.ops[p].code == IR_NOP { p -= 1; }
        if p < start { return false; }
        let op = ir.ops[p];
        let c = op.code;
        if c == IR_LOCAL_TEE || c == IR_INC_VAL || c == IR_DEC_VAL || c == IR_TO_NUM || c == IR_POS { continue; }
        if c == IR_NUM { return whole_small(op.num, WHOLE_START); }
        if c == IR_LOCAL_GET { return whole[op.a]; }
        let last = if p > start { ir.ops[p - 1] } else { IrOp {} };
        if c == IR_ADD || c == IR_SUB {
            if last.code != IR_NUM || !whole_small(last.num, WHOLE_STEP) { return false; }
            p -= 1;
            continue;
        }
        // A BigInt next to a number throws.
        if c >= IR_SHL && c <= IR_BXOR { return last.code == IR_NUM || last.code == IR_LOCAL_GET && whole[last.a]; }
        return c == IR_DENSE_LEN || c == IR_ASCII_STR_LEN || c == IR_JSON_FLAT_ARR_LEN;
    }
    return false;
}

fn whole_locals(ir: const IrModule&, f: IrFunc, taken: const i64[:], whole: bool[>..]&) {
    whole.clear();
    whole.resize(f.local_count, false);
    if (f.flags & (FN_ASYNC | FN_GEN | FN_EVAL | FN_SCRIPT_SOURCE)) != 0 { return; }
    let start = f.ops_start;
    var any = false;
    for i in f.ops_len {
        let op = ir.ops[start + i];
        if op.code == IR_LOCAL_SET || op.code == IR_LOCAL_TEE {
            if op.a >= taken.len || taken[op.a] < 0 { whole[op.a] = true; any = true; }
        } else if op.code == IR_LOOP && op.c > 0 && ir.number_loops[op.c - 1].trips > 0 { whole.clear(); whole.resize(f.local_count, false); return; }
    }
    if !any { return; }
    // Every read must follow a store.
    var stored: bool[>..] = [];
    stored.resize(f.local_count, false);
    var changes: i64[>..] = [];
    var marks: i64[>..] = [];
    var last = IrOp {};
    for i in f.ops_len {
        let op = ir.ops[start + i];
        let c = op.code;
        if c == IR_NOP { continue; }
        if opt_is_block_opener(c) || c == IR_TRY_BEGIN { marks.push(changes.len); }
        else if c == IR_ELSE || c == IR_TRY_CATCH || c == IR_END || c == IR_CONST_LIT_END || c == IR_TRY_END {
            if marks.len == 0 { for l in f.local_count { whole[l] = false; } return; }
            let mark = marks[marks.len - 1];
            while changes.len > mark {
                let l = changes[changes.len - 1];
                changes.pop();
                stored[l] = !stored[l];
            }
            if c != IR_ELSE && c != IR_TRY_CATCH { marks.pop(); }
        }
        if c == IR_LOCAL_GET { if !stored[op.a] { whole[op.a] = false; } }
        else if c == IR_LOCAL_SET || c == IR_LOCAL_TEE {
            let now = last.code != IR_TDZ_VAL && last.code != IR_UNDEF;
            if stored[op.a] != now { stored[op.a] = now; changes.push(op.a); }
        } else if whole_other_writer(c) {
            for l in f.local_count { if whole[l] && opt_op_other_writes_loc(ir, op, l) { whole[l] = false; } }
        } else if c == IR_LOOP && op.c > 0 && ir.number_loops[op.c - 1].latch > 0 {
            let used = ir.number_loops[op.c - 1].used;
            for l in min(f.local_count, 16) { if (used & (1 << l)) != 0 { whole[l] = false; } }
        }
        last = op;
    }
    if f.this_cell >= 0 { whole[f.this_cell] = false; }
    if f.derived_this >= 0 { whole[f.derived_this] = false; }
    var changed = true;
    while changed {
        changed = false;
        for i in f.ops_len {
            let op = ir.ops[start + i];
            if op.code != IR_LOCAL_SET && op.code != IR_LOCAL_TEE || !whole[op.a] { continue; }
            if i > 0 && op.code == IR_LOCAL_SET && (ir.ops[start + i - 1].code == IR_TDZ_VAL || ir.ops[start + i - 1].code == IR_UNDEF) { continue; }
            if !whole_value(ir, start, start + i, whole[..]) { whole[op.a] = false; changed = true; }
        }
    }
}

// The end of a run of steps from a counter or a constant that starts at `at`:
// the offset after the last one, or -1 if there is none.
struct WholeRun {
    end: i64 = -1,
    store: bool = false, // it ends with a store
}

fn whole_run(ir: const IrModule&, f: IrFunc, at: i64, whole: const bool[:]) -> WholeRun {
    let first = ir.ops[f.ops_start + at];
    if first.code == IR_LOCAL_GET { if !whole[first.a] { return WholeRun {}; } }
    else if first.code != IR_NUM || !whole_small(first.num, WHOLE_START) { return WholeRun {}; }
    var j = at + 1;
    while j < f.ops_len {
        let op = ir.ops[f.ops_start + j];
        let c = op.code;
        if c == IR_LOCAL_SET { return if whole[op.a] { WholeRun { end: j + 1, store: true } } else { WholeRun { end: j } }; }
        if c == IR_NUM && whole_small(op.num, WHOLE_STEP) && j + 1 < f.ops_len &&
           (ir.ops[f.ops_start + j + 1].code == IR_ADD || ir.ops[f.ops_start + j + 1].code == IR_SUB) { j += 2; continue; }
        if c != IR_NOP && c != IR_TO_NUM && c != IR_POS && c != IR_INC_VAL && c != IR_DEC_VAL && c != IR_LOCAL_TEE { break; }
        if c == IR_LOCAL_TEE && (op.b != 0 || !whole[op.a]) { break; }
        j += 1;
    }
    return WholeRun { end: j };
}

// The local that holds the receiver of an operation whose key starts at `at`.
// A call keeps its receiver in a local of its own for the slow path.
fn view_receiver(ir: const IrModule&, f: IrFunc, at: i64, whole: const bool[:]) -> i64 {
    var p = f.ops_start + at - 1;
    while p >= f.ops_start && ir.ops[p].code == IR_NOP { p -= 1; }
    // The key of `a[i++]` moves the counter before it reads the old count.
    if p > f.ops_start && ir.ops[p].code == IR_LOCAL_SET {
        for back in 12 {
            if p - back <= f.ops_start { break; }
            let run = whole_run(ir, f, p - back - f.ops_start, whole);
            if run.store && run.end == p + 1 - f.ops_start { p -= back + 1; break; }
        }
        while p >= f.ops_start && ir.ops[p].code == IR_NOP { p -= 1; }
    }
    if p < f.ops_start || ir.ops[p].code != IR_LOCAL_GET { return -1; }
    let own = ir.ops[p].a;
    while p > f.ops_start + 1 {
        p -= 1;
        let op = ir.ops[p];
        let c = op.code;
        if (c == IR_LOCAL_SET || c == IR_LOCAL_TEE) && op.a == own {
            while p > f.ops_start && ir.ops[p - 1].code == IR_NOP { p -= 1; }
            return if c == IR_LOCAL_SET && p > f.ops_start && ir.ops[p - 1].code == IR_LOCAL_GET { ir.ops[p - 1].a } else { own };
        }
        // Another path may have made the copy.
        if c != IR_IF_CLEAN && (opt_is_block_opener(c) || c >= IR_BLOCK && c <= IR_RETURN || c == IR_TRY_BEGIN || c == IR_TRY_CATCH || c == IR_TRY_END || c == IR_CONST_LIT_END || whole_other_writer(c)) { return own; }
    }
    return own;
}

// A text that no iteration of a loop replaces. Its length is kept in an i64
// while the loop runs, or 0 if it is no text or one with wide characters.
struct TextView {
    from: i64 = 0,      // offset of the loop
    end: i64 = 0,
    text: i64 = 0,      // the local with the text
    length: i64 = 0,    // the i64 local, once its place is known
}

fn text_views(ir: const IrModule&, f: IrFunc, whole: const bool[:], views: TextView[>..]&) {
    views.clear();
    let start = f.ops_start;
    for at in f.ops_len {
        let c = ir.ops[start + at].code;
        if c != IR_LOCAL_GET && c != IR_NUM { continue; }
        let run = whole_run(ir, f, at, whole);
        if run.end < 0 || run.store || run.end >= f.ops_len { continue; }
        let use = ir.ops[start + run.end];
        if use.code != IR_INTRINSIC || use.a != INTR_STR_CHAR_CODE_AT { continue; }
        let text = view_receiver(ir, f, at, whole);
        if text < 0 { continue; }
        var known = false;
        for v in views { if v.text == text && v.from < at && at < v.end { known = true; } }
        if known { continue; }
        var end: i64 = -1;
        let from = view_loop(ir, f, at, text, end);
        if from >= 0 { views.push(TextView { from: from, end: end, text: text }); }
    }
}

// The outermost loop around `at` that leaves a local alone.
fn view_loop(ir: const IrModule&, f: IrFunc, at: i64, local: i64, end: i64&) -> i64 {
    let start = f.ops_start;
    for p in at {
        if ir.ops[start + p].code != IR_LOOP { continue; }
        end = opt_skip_block(ir, start + p, start + f.ops_len) - start;
        if end <= at { continue; }
        var kept = true;
        for q in end - p {
            let op = ir.ops[start + p + q];
            if (op.code == IR_LOCAL_SET || op.code == IR_LOCAL_TEE) && op.a == local || whole_other_writer(op.code) && opt_op_other_writes_loc(ir, op, local) { kept = false; break; }
        }
        if kept { return p; }
    }
    return -1;
}

// What an indexed value may turn out to be before a loop: a text, or a typed
// array over a buffer that only detaching can change.
struct ItemView {
    from: i64 = 0,
    end: i64 = 0,
    local: i64 = 0,
    length: i64 = 0,    // i64 local: items, 0 for anything else
    words: i64 = 0,     // the first of VIEW_WORDS i32 locals
}
const VIEW_BASE: i64 = 0;   // address of the first item
const VIEW_KIND: i64 = 1;   // TAK_*, or VIEW_TEXT
const VIEW_STAMP: i64 = 2;  // detached buffers at the time
const VIEW_OWNER: i64 = 3;  // the array, or an empty object in the place of a text
const VIEW_PROTO: i64 = 4;
const VIEW_WORDS: i64 = 5;
const VIEW_TEXT: i64 = 64;

// The first operation of the expression that ends before `end`, or -1.
fn expression_start(ir: const IrModule&, start: i64, end: i64) -> i64 {
    var need: i64 = 1;
    var p = end;
    while need > 0 {
        p -= 1;
        if p < start { return -1; }
        let op = ir.ops[p];
        let c = op.code;
        if c == IR_NOP { continue; }
        if c == IR_NUM || c == IR_STR || c == IR_UNDEF || c == IR_NULL || c == IR_BOOL || c == IR_LOCAL_GET || c == IR_CELL_GET || c == IR_UPVAL_GET || c == IR_FAR_GET || c == IR_THIS { need -= 1; }
        else if c >= IR_ADD && c <= IR_INSTANCEOF || c == IR_ELEM_GET { need += 1; }
        else if c == IR_INTRINSIC { need += ir_intrinsic_arity(op.a) - 1; }
        else if c == IR_CALL { need += op.a + 1; }
        else if c == IR_END {
            var depth: i64 = 1;
            while depth > 0 {
                p -= 1;
                if p < start { return -1; }
                let d = ir.ops[p].code;
                if d == IR_END || d == IR_CONST_LIT_END || d == IR_TRY_END { depth += 1; }
                else if opt_is_block_opener(d) || d == IR_TRY_BEGIN { depth -= 1; }
            }
            if ir.ops[p].code == IR_IF_CLEAN && ir.ops[p].a == 0 { need -= 1; }
            else if ir.ops[p].code != IR_IF_VAL { return -1; }
        } else if c != IR_INC_VAL && c != IR_DEC_VAL && c != IR_TO_NUM && c != IR_POS && c != IR_NEG && c != IR_BITNOT && c != IR_NOT && c != IR_TYPEOF &&
                  c != IR_TO_STR && c != IR_TO_BOOL && c != IR_CHECK_TDZ && c != IR_PROP_GET && c != IR_LOCAL_TEE && c != IR_ARG_ITEM { return -1; }
    }
    return p;
}

fn number_maker(c: i64) -> bool {
    return c >= IR_ADD && c <= IR_MOD || c >= IR_SHL && c <= IR_BXOR || c == IR_BITNOT || c == IR_INC_VAL || c == IR_DEC_VAL || c == IR_TO_NUM || c == IR_NEG || c == IR_POS;
}

fn view_of(ir: const IrModule&, f: IrFunc, at: i64, whole: const bool[:], views: ItemView[>..]&) -> i64 {
    let local = view_receiver(ir, f, at, whole);
    if local < 0 || whole[local] { return -1; }
    for v, k in views { if v.local == local && v.from < at && at < v.end { return k; } }
    var end: i64 = -1;
    let from = view_loop(ir, f, at, local, end);
    if from < 0 { return -1; }
    views.push(ItemView { from: from, end: end, local: local });
    return views.len - 1;
}

// Counted keys of stores: for the first operation of the key, the offset of
// the store that takes it. The views of values with counted keys come along.
// `loose` has the view for each access with another key that looks like a
// number, or is empty.
fn item_views(ir: const IrModule&, f: IrFunc, whole: const bool[:], stores: i64[>..]&, loose: i64[>..]&, views: ItemView[>..]&) {
    views.clear(); stores.clear(); loose.clear();
    let start = f.ops_start;
    for i in f.ops_len {
        let op = ir.ops[start + i];
        if op.code != IR_ELEM_SET || op.c != 1 { continue; }
        let value = expression_start(ir, start, start + i);
        if value < 0 { continue; }
        let key = expression_start(ir, start, value);
        if key < 0 { continue; }
        let run = whole_run(ir, f, key - start, whole);
        if run.store || run.end != value - start { continue; }
        if stores.len == 0 { stores.resize(f.ops_len, -1); }
        stores[key - start] = i;
    }
    for at in f.ops_len {
        let c = ir.ops[start + at].code;
        if c != IR_LOCAL_GET && c != IR_NUM { continue; }
        if stores.len == 0 || stores[at] < 0 {
            let run = whole_run(ir, f, at, whole);
            if run.end < 0 || run.store || run.end >= f.ops_len { continue; }
            let use = ir.ops[start + run.end];
            if use.code != IR_ELEM_GET || use.a != 0 || use.b != 1 || use.c < 0 { continue; }
        }
        let _ = view_of(ir, f, at, whole, views);
    }
    // Locals that some store gives the result of arithmetic.
    var numbers: bool[>..] = [];
    numbers.resize(f.local_count, false);
    for _ in 2 {
        for i in f.ops_len {
            let op = ir.ops[start + i];
            if op.code != IR_LOCAL_SET && op.code != IR_LOCAL_TEE || numbers[op.a] { continue; }
            var p = i - 1;
            while p > 0 && (ir.ops[start + p].code == IR_NOP || ir.ops[start + p].code == IR_LOCAL_TEE) { p -= 1; }
            if p < 0 { continue; }
            let from = ir.ops[start + p];
            if number_maker(from.code) || from.code == IR_LOCAL_GET && numbers[from.a] { numbers[op.a] = true; }
        }
    }
    for i in f.ops_len {
        let op = ir.ops[start + i];
        var end = i;
        if op.code == IR_ELEM_SET && op.c == 1 { end = expression_start(ir, start, start + i) - start; }
        else if op.code != IR_ELEM_GET || op.a != 0 || op.b != 1 || op.c < 0 { continue; }
        if end <= 0 { continue; }
        var p = end - 1;
        while p > 0 && ir.ops[start + p].code == IR_NOP { p -= 1; }
        let last = ir.ops[start + p];
        if !number_maker(last.code) && (last.code != IR_LOCAL_GET || !numbers[last.a]) { continue; }
        let key = expression_start(ir, start, start + end) - start;
        if key < 0 { continue; }
        let run = whole_run(ir, f, key, whole);
        if run.end == end && !run.store { continue; }
        let view = view_of(ir, f, key, whole, views);
        if view < 0 { continue; }
        if loose.len == 0 { loose.resize(f.ops_len, -1); }
        loose[i] = view;
    }
}
