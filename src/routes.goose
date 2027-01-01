// The bodies of builtins are rows of cases that compare the number of the
// builtin in local 0. Jump to the first case that applies instead.
import std;
import wasm_enc;

struct CaseItem {
    start: i64,         // the condition, on an empty operand stack
    first: i64,         // where its operations start in the list of them
    count: i64,         // their number, or -1 for other code
    body: i64 = 0,      // where the `if` stands
    keeps: bool = false,    // whether the condition sets locals
    leaves: bool = false,   // whether the end of the body is out of reach
}

struct CaseOp {
    op: u8,
    value: i64,
}

// Translate a condition on local 0 and constants. Report success.
fn case_condition(code: const u8[:], ops: CaseOp[>..]&, keeps: bool&) -> bool {
    var pos: i64 = 0;
    var height: i64 = 0;
    while pos < code.len {
        let op = code[pos];
        let at = pos + 1;
        let arg = wb_next(code, pos);
        if op == 0x20 && arg == 0 { ops.push(CaseOp { op: op, value: 0 }); height += 1; continue; }
        if op == 0x41 {
            let bits = (pos - at) * 7;
            let negative = bits < 32 && (code[pos - 1] & 64) != 0;
            ops.push(CaseOp { op: op, value: (if negative { arg - (1 << bits) } else { arg }) & 0xFFFFFFFF }); height += 1; continue;
        }
        // The body wants to know which part held: keep the condition. Cases
        // that are jumped over leave such a local alone.
        if op == 0x22 && arg > 0 && height > 0 { keeps = true; continue; }
        // No bit masks: see `holds_from`.
        if op == 0x71 && ops[ops.len - 1].op == 0x41 { return false; }
        if op == 0x45 && height > 0 { ops.push(CaseOp { op: op, value: 0 }); continue; }
        if height < 2 || (op != 0x46 && op != 0x47 && op != 0x49 && op != 0x4B && op != 0x4D && op != 0x4F &&
                          op != 0x6A && op != 0x6B && op != 0x71 && op != 0x72) { return false; }
        ops.push(CaseOp { op: op, value: 0 });
        height -= 1;
    }
    return height == 1;
}

fn case_holds(ops: const CaseOp[:], id: i64) -> bool {
    var stack: i64[16] = [0; 16];
    var n: i64 = 0;
    for c in ops {
        let op = c.op;
        if op == 0x20 || op == 0x41 {
            if n == 16 { return true; }
            stack[n] = if op == 0x20 { id } else { c.value };
            n += 1;
            continue;
        }
        if op == 0x45 { stack[n - 1] = if stack[n - 1] == 0 { 1 } else { 0 }; continue; }
        n -= 1;
        let x = stack[n - 1];
        let y = stack[n];
        stack[n - 1] = if op == 0x6A { (x + y) & 0xFFFFFFFF } else if op == 0x6B { (x - y) & 0xFFFFFFFF }
            else if op == 0x71 { x & y } else if op == 0x72 { x | y }
            else if (op == 0x46 && x == y) || (op == 0x47 && x != y) || (op == 0x49 && x < y) ||
                    (op == 0x4B && x > y) || (op == 0x4D && x <= y) || (op == 0x4F && x >= y) { 1 } else { 0 };
    }
    return stack[0] != 0;
}

// Split a body into cases. Report whether its labels allow moving it.
fn case_items(wm: const WasmModule&, code: const u8[:], items: CaseItem[>..]&, ops: CaseOp[>..]&) -> bool {
    var depth: i64 = 0;
    var start: i64 = 0;
    var height: i64 = 0;
    var last: u8 = 1;
    var pos: i64 = 0;
    while pos < code.len {
        let at = pos;
        let op = code[pos];
        let arg = wb_next(code, pos);
        if arg < 0 && op != 0x41 && op != 0x42 { return false; }
        if op == 0x0E { return false; }
        if (op == 0x0C || op == 0x0D) && arg >= depth { return false; }
        if depth > 0 {
            if op == 0x1F && arg >= depth { return false; }
            if (op >= 2 && op <= 4) || op == 0x1F { depth += 1; }
            else if op == 11 {
                depth -= 1;
                if depth == 0 && items.len > 0 { items[items.len - 1].leaves = last == 0 || last == 0x0F || last == 0x12 || last == 0x13; }
                if depth == 0 { if height == 0 { start = pos; } }
            } else if op == 5 && depth == 1 && items.len > 0 { items[items.len - 1].count = -1; }
            last = op;
            continue;
        }
        if (op >= 2 && op <= 4) || op == 0x1F {
            if op == 0x1F && arg >= depth { return false; }
            let first = ops.len;
            var keeps = false;
            let plain = op == 4 && code[at + 1] == WT_VOID && height == 1 && case_condition(code[start..at], ops, keeps);
            if op == 4 { height -= 1; }
            if items.len == 0 || items[items.len - 1].start != start { items.push(CaseItem { start: start, first: first, count: if plain { ops.len - first } else { -1 }, body: at, keeps: keeps }); }
            if code[at + 1] != WT_VOID { height += 1; }
            depth = 1;
            last = 1;
            continue;
        }
        if op == 0x11 || op == 0x12 || op == 0x13 || op == 0x0F || op == 0xFC || op == 0 {
            // Only at the end, where nothing follows.
            if items.len == 0 || items[items.len - 1].start != start { items.push(CaseItem { start: start, first: 0, count: -1 }); }
            return true;
        }
        height += wm_stack_delta(wm, op, arg);
        if height == 0 {
            items.push(CaseItem { start: start, first: 0, count: -1 });
            start = pos;
        }
    }
    if start < code.len { items.push(CaseItem { start: start, first: 0, count: -1 }); }
    return true;
}

// Whether a condition holds for any number from `low` on. It can only change
// next to a constant in it, or next to the sum or difference of two.
fn holds_from(ops: const CaseOp[:], low: i64) -> bool {
    if case_holds(ops, low) || case_holds(ops, 0xFFFFFFFF) { return true; }
    for a in ops {
        if a.op != 0x41 { continue; }
        for b in ops {
            if b.op != 0x41 && b.op != 0x20 { continue; }
            for near in [-1, 0, 1] {
                for id in [a.value + b.value + near, a.value - b.value + near, near - a.value - b.value] {
                    let number = id & 0xFFFFFFFF;
                    if number >= low && case_holds(ops, number) { return true; }
                }
            }
        }
    }
    return false;
}

fn first_case(row: const CaseItem[:], ops: const CaseOp[:], id: i64) -> i64 {
    for item, k in row {
        if case_holds(ops[item.first..item.first + item.count], id) { return k; }
    }
    return row.len;
}

fn items_end(code: const u8[:], items: const CaseItem[:], to: i64) -> i64 {
    return if to < items.len { items[to].start } else { code.len };
}

// Copy the code from one item to another. The end of the list is `items.len`.
fn copy_items(code: const u8[:], items: const CaseItem[:], from: i64, to: i64, out: u8[>..]&) {
    if from < to { out.append(code[items[from].start..items_end(code, items, to)]); }
}

// Write the cases in from..to after a jump to the first that applies.
fn route_row(code: const u8[:], items: const CaseItem[:], ops: const CaseOp[:], from: i64, to: i64, ids: i64, out: u8[>..]&) -> bool {
    let row = items[from..to];
    // A number outside the table starts at the first case that any of them
    // could want. Starting too early is only slower.
    var other: i64 = 0;
    while other < row.len && !holds_from(ops[row[other].first..row[other].first + row[other].count], ids) { other += 1; }
    var first: i64[>..] = [];
    var low: i64 = -1;
    var high: i64 = -1;
    for id in ids {
        first.push(first_case(row, ops, id));
        if first[id] != other { if low < 0 { low = id; } high = id; }
    }
    if low < 0 { return false; }
    var used: bool[>..] = [];
    used.resize(row.len + 1, false);
    used[other] = true;
    for id in low..high + 1 { used[first[id]] = true; }
    var label: i64[>..] = [];
    var count: i64 = 0;
    for use_it in used { label.push(count); if use_it { count += 1; } }
    for _ in count { w_block(out, WT_VOID); }
    w_local_get(out, 0); w_i32_const(out, low); w_i32_sub(out);
    out.push(0x0E); wb_u32(out, high - low + 1);
    for id in low..high + 1 { wb_u32(out, label[first[id]]); }
    wb_u32(out, label[other]);
    var passed = false;     // whether the code before may run on into a case
    for use_it, k in used {
        if use_it { w_end(out); }
        if k == row.len { break; }
        let sure = k != other && !passed && !row[k].keeps;
        passed = !sure || !row[k].leaves;
        if sure {
            // Only the jump leads here.
            w_block(out, WT_VOID);
            out.append(code[row[k].body + 2..items_end(code, items, from + k + 1)]);
        } else { copy_items(code, items, from + k, from + k + 1, out); }
    }
    return true;
}

// Write `code` with a jump table in front of every row of cases into `out`.
// Report whether there was one.
fn route_cases(wm: const WasmModule&, code: const u8[:], ids: i64, out: u8[>..]&) -> bool {
    var items: CaseItem[>..] = [];
    var ops: CaseOp[>..] = [];
    if !case_items(wm, code, items, ops) { return false; }
    var routed = false;
    var from: i64 = 0;
    while from < items.len {
        var to = from;
        while to < items.len && items[to].count >= 0 { to += 1; }
        if to - from >= 4 && route_row(code, items[..], ops[..], from, to, ids, out) { routed = true; }
        else { copy_items(code, items[..], from, to, out); }
        copy_items(code, items[..], to, min(to + 1, items.len), out);
        from = to + 1;
    }
    return routed;
}
