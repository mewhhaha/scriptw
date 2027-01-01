// Conditions that jump.
//
// The lowered form of `if (a < b && c)` computes one i32 out of every `&&` and
// `||`, and another `if` then tests it. Here each operand jumps to where the
// statement goes on. The plan names the operations that only join operands,
// which emit nothing, and the jump after each operand.
import std;
import ir;
import opt;

struct BranchLeaf {
    at: i64 = 0,        // the operation that leaves the operand as an i32
    opens: i64 = 0,     // blocks to open before the jump
    typed: i64 = -1,    // result type of the outermost one
    jump_if: bool = false,
    depth: i64 = 0,     // blocks of this condition between the jump and its target
    outer: i64 = -1,    // label of the program to jump to, if not one of them
    closes: i64 = 0,    // blocks to close after the jump
}

const BRANCH_JOIN: i64 = 1;     // joins operands
const BRANCH_IF: i64 = 2;       // the blocks are open already
const BRANCH_ELSE: i64 = 3;
const BRANCH_JUMP: i64 = 4;     // the operands have jumped
const BRANCH_LEAVES: i64 = 5;   // a jump out of a `try`

root struct BranchPlan {
    roles: i64[>..] = [],
    leaves: BranchLeaf[>..] = [],
    leaf_at: i64[>..] = [],     // index of the operand that ends at an operation
    open: i64[>..] = [],
    pending: i64 = 0,
    names: i64 = 0,
    typed: i64 = -1,
}

const BRANCH_NEXT: i64 = -1;
const BRANCH_OUTER: i64 = -2;   // and below: labels of the program

fn branch_arms(ir: const IrModule&, start: i64, at: i64, from: i64&, other: i64&) {
    // `at` is the end. Find the operation that opens the block, and its `else`.
    var depth: i64 = 0;
    other = -1;
    var p = at - 1;
    while p >= start {
        let c = ir.ops[p].code;
        if c == IR_END || c == IR_CONST_LIT_END || c == IR_TRY_END { depth += 1; }
        else if c == IR_ELSE && depth == 0 { other = p; }
        else if opt_is_block_opener(c) || c == IR_TRY_BEGIN {
            if depth == 0 { from = p; return; }
            depth -= 1;
        }
        p -= 1;
    }
    from = -1;
}

// 1 for `&&`, 2 for `||`, 0 for anything else.
fn branch_joint(ir: const IrModule&, start: i64, at: i64, from: i64&, other: i64&) -> i64 {
    if ir.ops[at].code != IR_END { return 0; }
    branch_arms(ir, start, at, from, other);
    if from < 0 || other < 0 || ir.ops[from].code != IR_IF_VAL || ir.ops[from].a == 0 { return 0; }
    if at == other + 2 && ir.ops[other + 1].code == IR_BOOL && ir.ops[other + 1].b != 0 && ir.ops[other + 1].a == 0 { return 1; }
    if other == from + 2 && ir.ops[from + 1].code == IR_BOOL && ir.ops[from + 1].b != 0 && ir.ops[from + 1].a != 0 { return 2; }
    return 0;
}

fn branch_is_leaf(c: i64) -> bool { return c == IR_TO_BOOL || c == IR_IS_NULLISH || c == IR_IS_UNDEF; }

// Does the condition whose last operation is `at` consist of known parts?
recursive fn branch_known(ir: const IrModule&, start: i64, at: i64, leaves: i64&) -> bool {
    if at < start { return false; }
    if branch_is_leaf(ir.ops[at].code) { leaves += 1; return true; }
    var from: i64 = -1;
    var other: i64 = -1;
    let joint = branch_joint(ir, start, at, from, other);
    if joint == 0 { return false; }
    return branch_known(ir, start, from - 1, leaves) && branch_known(ir, start, if joint == 1 { other - 1 } else { at - 1 }, leaves);
}

recursive fn branch_emit(p: BranchPlan&, ir: const IrModule&, start: i64, at: i64, yes: i64, no: i64) {
    if branch_is_leaf(ir.ops[at].code) {
        var leaf = BranchLeaf { at: at - start, opens: p.pending, typed: p.typed, jump_if: no == BRANCH_NEXT };
        p.pending = 0; p.typed = -1;
        let to = if leaf.jump_if { yes } else { no };
        if to <= BRANCH_OUTER { leaf.outer = BRANCH_OUTER - to; leaf.depth = p.open.len; }
        else { while p.open[p.open.len - 1 - leaf.depth] != to { leaf.depth += 1; } }
        p.leaf_at[leaf.at] = p.leaves.len;
        p.leaves.push(leaf);
        return;
    }
    var from: i64 = -1;
    var other: i64 = -1;
    let both = branch_joint(ir, start, at, from, other) == 1;
    p.roles[from - start] = BRANCH_JOIN;
    p.roles[other - start] = BRANCH_JOIN;
    p.roles[at - start] = BRANCH_JOIN;
    p.roles[(if both { other + 1 } else { from + 1 }) - start] = BRANCH_JOIN;
    // The first operand settles `&&` when it is false and `||` when it is true.
    var out = if both { no } else { yes };
    let own = out == BRANCH_NEXT;
    if own { out = p.names; p.names += 1; p.open.push(out); p.pending += 1; }
    branch_emit(p, ir, start, from - 1, if both { BRANCH_NEXT } else { out }, if both { out } else { BRANCH_NEXT });
    branch_emit(p, ir, start, if both { other - 1 } else { at - 1 }, yes, no);
    if own { p.open.pop(); p.leaves[p.leaves.len - 1].closes += 1; }
}

// Has the comparison at `at` a short form that jumps by itself?
fn branch_short(ir: const IrModule&, at: i64) -> bool {
    let c = ir.ops[at].code;
    let rhs = ir.ops[at - 1];
    if c == IR_SEQ || c == IR_SNE { return rhs.code != IR_STR && rhs.code != IR_BOOL && rhs.code != IR_NULL && rhs.code != IR_UNDEF && (rhs.code != IR_NUM || rhs.num == rhs.num); }
    return c >= IR_LT && c <= IR_GE;
}

fn branch_plan(p: BranchPlan&, ir: const IrModule&, f: IrFunc) {
    p.roles.clear(); p.leaves.clear(); p.leaf_at.clear();
    let start = f.ops_start;
    for i in f.ops_len {
        // These two have a special form for conditions or count blocks themselves.
        let op = ir.ops[start + i];
        if op.code == IR_JSON_FLAT_ARR_GET || op.code == IR_TRY_BEGIN && op.c == 1 { return; }
    }
    p.roles.resize(f.ops_len, 0);
    p.leaf_at.resize(f.ops_len, -1);
    // A jump out of a `try` restores state first.
    var tries: bool[>..] = [];
    for i in f.ops_len {
        let op = ir.ops[start + i];
        let c = op.code;
        if c == IR_BR_IF { for k in op.a + 1 { if k < tries.len && tries[tries.len - 1 - k] { p.roles[i] = BRANCH_LEAVES; } } }
        if opt_is_block_opener(c) { tries.push(false); }
        else if c == IR_TRY_BEGIN { tries.push(true); tries.push(true); tries.push(true); }
        else if c == IR_TRY_CATCH { if tries.len > 1 { tries.pop(); tries.pop(); } }
        else if c == IR_END || c == IR_CONST_LIT_END || c == IR_TRY_END { if tries.len > 0 { tries.pop(); } }
    }
    // Backwards, so that a whole condition comes before its parts.
    var i = f.ops_len;
    while i > 0 {
        i -= 1;
        let at = start + i;
        let op = ir.ops[at];
        let c = op.code;
        if (c == IR_IF || c == IR_IF_VAL || c == IR_BR_IF) && p.roles[i] == 0 && i > 0 {
            var leaves: i64 = 0;
            var ok = branch_known(ir, start, at - 1, leaves);
            if ok && leaves == 1 {
                // A single operand gains only if it is such a comparison.
                var q = at - 2;
                if q >= start && ir.ops[q].code == IR_NOT { q -= 1; }
                ok = ir.ops[at - 1].code == IR_TO_BOOL && q > start && branch_short(ir, q);
            }
            if ok {
                p.open.clear(); p.pending = 0; p.names = 0; p.typed = -1;
                if c == IR_BR_IF {
                    branch_emit(p, ir, start, at - 1, BRANCH_OUTER - op.a, BRANCH_NEXT);
                    p.roles[i] = BRANCH_JUMP;
                } else {
                    let end = opt_skip_block(ir, at, start + f.ops_len) - 1;
                    let other = opt_find_else(ir, at, start + f.ops_len);
                    let typed = c == IR_IF_VAL;
                    if typed { p.typed = if op.a != 0 { 1 } else { 0 }; }
                    if other > at && other < end { p.open.push(0); p.open.push(1); p.pending = 2; p.names = 2; p.roles[other - start] = BRANCH_ELSE; }
                    else { p.open.push(0); p.pending = 1; p.names = 1; }
                    branch_emit(p, ir, start, at - 1, BRANCH_NEXT, p.names - 1);
                    p.roles[i] = BRANCH_IF;
                }
            }
        }
    }
}
