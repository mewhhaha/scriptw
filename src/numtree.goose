// Arithmetic over several operands in one piece.
//
// The bits of every value that is not a number are a NaN. So arithmetic on
// operands of unknown type may run first: unless the result is NaN, all of them
// were numbers. Bit operators lose that mark. Their operands are checked
// together before anything is computed, and intermediate results stay i32.
// Every operand can be read again without side effects, so when a check fails
// the whole expression starts over with the general operators.
import std;
import model;
import resolve;
import ir;
import wasm_enc;
import rt_layout;
import rt_core;
import whole;

const NUM_I32: i64 = 0;
const NUM_U32: i64 = 1;
const NUM_F64: i64 = 2;
const NUM_MAX_NODES: i64 = 48;
const NUM_MAX_TEMPS: i64 = 6;
const NUM_EXACT: f64 = 9007199254740992.0;
const NUM_ANY: f64 = 1.0e300;

struct NumNode {
    code: i64 = 0,      // IR opcode, or -1 for a value from the stack
    a: i64 = 0,         // operand of the opcode
    num: f64 = 0.0,
    left: i64 = -1,
    right: i64 = -1,
    ilocal: i64 = -1,   // i32 local with the value
    count: i64 = -1,    // i64 local with the value, a whole number
    temp: i64 = -1,     // index of the temporary with the value
    tdz: bool = false,
    known: bool = false, // a number, or an operator that gives one or throws
    bits: bool = false, // below a bit operator
    kind: i64 = NUM_F64,
    whole: bool = false, // an integer, of which 2^53 bounds the size
    positive: bool = false, // neither negative nor -0
    max: f64 = NUM_ANY,
}

root struct NumTree {
    nodes: NumNode[>..] = [],
    stack: i64[>..] = [],
    root_node: i64 = -1,
    end: i64 = 0,       // offset after the last operation
    inputs: i64 = 0,
    temps: i64 = 0,
    guarded: bool = false,
}

fn num_is_leaf(c: i64) -> bool { return c == -1 || c == IR_NUM || c == IR_LOCAL_GET || c == IR_CELL_GET || c == IR_UPVAL_GET; }
fn num_is_bit(n: const NumNode&) -> bool {
    return n.code >= IR_SHL && n.code <= IR_BXOR || n.code == IR_BITNOT || n.code == IR_INTRINSIC && n.a == INTR_MATH_IMUL;
}
fn num_starts(c: i64) -> bool {
    return c == IR_LOCAL_GET || c == IR_NUM || c == IR_CELL_GET || c == IR_UPVAL_GET || c >= IR_ADD && c <= IR_BXOR ||
           c == IR_NEG || c == IR_BITNOT || c == IR_INTRINSIC;
}
fn num_unary(k: i64) -> bool { return k == INTR_MATH_FLOOR || k >= INTR_MATH_SQRT && k <= INTR_MATH_ROUND; }

// Values below the operands of this run, top first. One that was just read
// from a local with a whole number is still there as an integer.
fn num_input(t: NumTree&, ir: const IrModule&, f: IrFunc, at: i64, i32_map: const i64[:], i32_bit: const bool[:], counts: const i64[:]) -> i64 {
    var n = NumNode { code: -1, temp: t.inputs };
    t.inputs += 1;
    let start = f.ops_start;
    var end = start + at;
    if i32_map.len > 0 || counts.len > 0 {
        for k in t.inputs - 1 { if end >= start { end = expression_start(ir, start, end); } }
        while end > start && ir.ops[end - 1].code == IR_NOP { end -= 1; }
        let from = if end > start { expression_start(ir, start, end) } else { -1 };
        if from >= 0 && from == end - 1 && ir.ops[from].code == IR_LOCAL_GET {
            let l = ir.ops[from].a;
            var kept = true;
            for p in start + at - end {
                let op = ir.ops[end + p];
                if (op.code == IR_LOCAL_SET || op.code == IR_LOCAL_TEE) && op.a == l { kept = false; }
            }
            if kept { num_whole_local(n, l, i32_map, i32_bit, counts); }
        }
    }
    t.nodes.push(n);
    return t.nodes.len - 1;
}

fn num_whole_local(n: NumNode&, l: i64, i32_map: const i64[:], i32_bit: const bool[:], counts: const i64[:]) {
    if l < counts.len && counts[l] >= 0 { n.count = counts[l]; n.known = true; }
    if l < i32_map.len && i32_map[l] >= 0 { n.ilocal = i32_map[l]; n.known = true; n.max = if i32_bit[l] { 2147483648.0 } else { 1073741824.0 }; }
}

// Plan the longest expression that starts at `at` and leaves one value.
fn num_plan(t: NumTree&, ir: const IrModule&, f: IrFunc, at: i64, end: i64, i32_map: const i64[:], i32_bit: const bool[:], counts: const i64[:], owners: const i64[:]) -> bool {
    t.nodes.clear(); t.stack.clear();
    t.inputs = 0; t.temps = 0; t.guarded = false; t.root_node = -1;
    var ops: i64 = 0;
    var best_ops: i64 = 0;
    var best_inputs: i64 = 0;
    var has_bits = false;
    var best_bits = false;
    var j = at;
    while j < end && t.nodes.len + 3 < NUM_MAX_NODES {
        let op = ir.ops[f.ops_start + j];
        let c = op.code;
        j += 1;
        if c == IR_NOP { continue; }
        if c == IR_LOCAL_GET {
            let count = if op.a < counts.len { counts[op.a] } else { -1 };
            if count < 0 && (op.b != 0 || owners.len > 0 && owners[op.a] >= 0) { break; }
            var n = NumNode { code: c, a: op.a };
            num_whole_local(n, op.a, i32_map, i32_bit, counts);
            t.nodes.push(n); t.stack.push(t.nodes.len - 1);
        } else if c == IR_CELL_GET {
            if op.b != 0 { break; }
            t.nodes.push(NumNode { code: c, a: op.a }); t.stack.push(t.nodes.len - 1);
        } else if c == IR_UPVAL_GET {
            let mode = ir.capture_modes[f.upval_start + op.a];
            if op.b != 0 || mode != CAP_VALUE && mode != CAP_CELL { break; }
            t.nodes.push(NumNode { code: c, a: op.a }); t.stack.push(t.nodes.len - 1);
        } else if c == IR_CHECK_TDZ {
            if t.stack.len == 0 { break; }
            let top = t.stack[t.stack.len - 1];
            if t.nodes[top].known || !num_is_leaf(t.nodes[top].code) { break; }
            t.nodes[top].tdz = true;
        } else if c == IR_NUM {
            if op.num != op.num { break; }
            t.nodes.push(NumNode { code: c, num: op.num, known: true }); t.stack.push(t.nodes.len - 1);
        } else {
            let two = c >= IR_ADD && c <= IR_DIV || c >= IR_SHL && c <= IR_BXOR ||
                      c == IR_INTRINSIC && (op.a == INTR_MATH_IMUL || op.a == INTR_MATH_MIN || op.a == INTR_MATH_MAX);
            let one = c == IR_NEG || c == IR_BITNOT || c == IR_POS || c == IR_INTRINSIC && num_unary(op.a);
            if !two && !one { break; }
            // Additions of values from elsewhere usually join text.
            if c == IR_ADD {
                if op.a != 0 || op.b != 0 || t.stack.len < 2 { break; }
                if !t.nodes[t.stack[t.stack.len - 1]].known && !t.nodes[t.stack[t.stack.len - 2]].known { break; }
            }
            if t.stack.len < (if two { 2 } else { 1 }) && t.inputs >= 2 { break; }
            var right: i64 = -1;
            var left: i64 = -1;
            if two {
                if t.stack.len > 0 { right = t.stack[t.stack.len - 1]; t.stack.pop(); } else { right = num_input(t, ir, f, at, i32_map, i32_bit, counts); }
            }
            if t.stack.len > 0 { left = t.stack[t.stack.len - 1]; t.stack.pop(); } else { left = num_input(t, ir, f, at, i32_map, i32_bit, counts); }
            let node = NumNode { code: c, a: op.a, left: left, right: right, known: true };
            if num_is_bit(node) { has_bits = true; }
            t.nodes.push(node); t.stack.push(t.nodes.len - 1);
            ops += 1;
            if t.stack.len == 1 {
                t.root_node = t.stack[0]; t.end = j; best_ops = ops; best_inputs = t.inputs; best_bits = has_bits;
            }
        }
    }
    if t.root_node < 0 { return false; }
    let last = t.nodes[t.root_node];
    let first = ir.ops[f.ops_start + at];
    let counter = first.code == IR_LOCAL_GET && first.a < i32_map.len && i32_map[first.a] >= 0;
    if counter && !best_bits { return false; }
    let fixed = last.right >= 0 && (t.nodes[last.right].code == IR_NUM || t.nodes[last.left].code == IR_NUM);
    if best_ops < 2 && last.code != IR_NEG && last.code != IR_BITNOT && !(num_is_bit(last) && fixed) { return false; }
    t.inputs = best_inputs;
    t.temps = t.inputs;
    // Parents come after their operands.
    var n = t.root_node;
    while n >= 0 {
        let node = t.nodes[n];
        if node.code != -1 && node.left >= 0 {
            let bits = node.bits || num_is_bit(node);
            if bits { t.nodes[node.left].bits = true; if node.right >= 0 { t.nodes[node.right].bits = true; } }
        } else if node.bits && num_is_leaf(node.code) && !node.known {
            t.guarded = true;
            if node.code == IR_CELL_GET || node.code == IR_UPVAL_GET { t.nodes[n].temp = t.temps; t.temps += 1; }
        }
        n -= 1;
    }
    if t.temps > NUM_MAX_TEMPS { return false; }
    for k in t.root_node + 1 { num_range(t, k); }
    return true;
}

fn num_range(t: NumTree&, k: i64) {
    var n = t.nodes[k];
    if num_is_leaf(n.code) {
        if n.code == IR_NUM {
            let size = if n.num < 0.0 { -n.num } else { n.num };
            n.max = size;
            if size <= NUM_EXACT && (n.num as! i64) == n.num {
                n.whole = true;
                n.positive = n.num > 0.0 || n.num == 0.0 && 1.0 / n.num > 0.0;
                if n.num >= -2147483648.0 && n.num <= 2147483647.0 && (n.num != 0.0 || n.positive) { n.kind = NUM_I32; }
            }
        } else if n.ilocal >= 0 { n.kind = NUM_I32; n.whole = true; }
        else if n.count >= 0 { n.whole = true; n.max = 4503599627370496.0; }
        else if n.bits { n.max = NUM_EXACT; }
        t.nodes[k] = n;
        return;
    }
    let l = t.nodes[n.left];
    let r = if n.right >= 0 { t.nodes[n.right] } else { l };
    let c = n.code;
    let larger = if l.max > r.max { l.max } else { r.max };
    if c == IR_ADD || c == IR_SUB {
        n.max = l.max + r.max;
        n.whole = l.whole && r.whole && n.max <= NUM_EXACT;
        n.positive = c == IR_ADD && l.positive && r.positive;
        if n.whole && n.max <= 2147483647.0 && l.kind == NUM_I32 && r.kind == NUM_I32 { n.kind = NUM_I32; }
    } else if c == IR_MUL {
        if l.max <= NUM_EXACT && r.max <= NUM_EXACT { n.max = l.max * r.max; }
        n.whole = l.whole && r.whole && n.max <= NUM_EXACT;
        n.positive = l.positive && r.positive;
        if n.whole && n.positive && n.max <= 2147483647.0 && l.kind == NUM_I32 && r.kind == NUM_I32 { n.kind = NUM_I32; }
    } else if c == IR_NEG || c == IR_POS {
        n.max = l.max; n.whole = l.whole; n.positive = c == IR_POS && l.positive;
        if c == IR_POS { n.kind = l.kind; }
    } else if c == IR_SHR {
        n.kind = NUM_U32; n.max = 4294967295.0; n.positive = true; n.whole = true;
        if r.code == IR_NUM && r.whole {
            let by = (r.num as! i64) & 31;
            if by > 0 { n.kind = NUM_I32; n.max = (1 << (32 - by)) - 1; }
        }
    } else if num_is_bit(n) {
        n.kind = NUM_I32; n.whole = true; n.max = 2147483648.0;
        if c == IR_BAND {
            let lp = l.positive && l.kind == NUM_I32;
            let rp = r.positive && r.kind == NUM_I32;
            if lp || rp {
                n.positive = true;
                n.max = if lp && rp { if l.max < r.max { l.max } else { r.max } } else if lp { l.max } else { r.max };
            }
        } else if (c == IR_BOR || c == IR_BXOR) && l.positive && r.positive && l.kind == NUM_I32 && r.kind == NUM_I32 {
            n.positive = true;
            var top: i64 = 1;
            while top <= larger { top = top * 2; }
            n.max = top - 1;
        } else if c == IR_SAR && l.kind == NUM_I32 { n.positive = l.positive; n.max = l.max; }
    } else if c == IR_INTRINSIC {
        if n.a == INTR_MATH_MIN || n.a == INTR_MATH_MAX { n.max = larger; n.whole = l.whole && r.whole; n.positive = l.positive && r.positive; }
        else if n.a == INTR_MATH_ABS { n.max = l.max; n.whole = l.whole; n.positive = true; }
        else if n.a != INTR_MATH_SQRT {
            // Rounding never leaves the range of whole numbers.
            n.whole = l.max <= NUM_EXACT;
            n.max = if n.whole && l.max + 1.0 > NUM_EXACT { NUM_EXACT } else { l.max + 1.0 };
            n.positive = l.positive;
        }
    }
    if n.max > NUM_ANY { n.max = NUM_ANY; }
    t.nodes[k] = n;
}
