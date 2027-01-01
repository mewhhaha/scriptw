// RegExp literals compiled to functions of their own.
//
// A literal is known when the program is compiled, so its matcher can be code
// instead of nodes that rx_run walks. The matchers here read the bytes of an
// ASCII text, where byte and UTF-16 positions agree, and give up on everything
// else: on other texts, on patterns with a part that they don't know, when
// too many choices are open and when a match takes too many steps. Then
// rx_run does the work, and it also defines every result and error.
import std;
import model;
import ir;
import wasm_enc;
import rt_layout;
import rt_core;

// The characters that can come next, and whether the input can end there.
struct RxSet {
    lo: u64 = 0,
    hi: u64 = 0,
    end: bool = false,
    sure: bool = false, // the rest can match from every position
}

const RN_EMPTY: i64 = 0;
const RN_SET: i64 = 1;
const RN_SEQ: i64 = 2;   // children from `first` on
const RN_ALT: i64 = 3;   // children from `first` on
const RN_LOOP: i64 = 4;  // `first`, from min to max times
const RN_GROUP: i64 = 5; // capture `index`
const RN_BEGIN: i64 = 6;
const RN_END: i64 = 7;
const RN_WORD: i64 = 8;  // `negative`: not at a boundary
const RN_LOOK: i64 = 9;  // `negative`: must not match

const RX_MANY: i64 = 1 << 40;

struct RxNode {
    kind: i64 = 0,
    lo: u64 = 0,
    hi: u64 = 0,
    first: i64 = -1,
    next: i64 = -1,
    min: i64 = 0,
    max: i64 = 0,
    index: i64 = 0,
    lazy: bool = false,
    negative: bool = false,
    lines: bool = false,
}

const RO_LABEL: i64 = 0;   // a
const RO_SET: i64 = 1;     // one character of set at offset a, already in the input
const RO_TEXT: i64 = 2;    // literal a..b at offset c, already in the input
const RO_NEED: i64 = 3;    // at least a more characters
const RO_MOVE: i64 = 4;    // a characters on
const RO_SPAN: i64 = 5;    // all characters of set, from a to b
const RO_STAR: i64 = 6;    // the same, but may give back, see rx_emit_star
const RO_LAZY: i64 = 7;    // as few as possible
const RO_SAVE: i64 = 8;    // register a = position
const RO_RESET: i64 = 9;   // register a = 0
const RO_PUSH: i64 = 10;   // if the next character is in set, label a is a choice
const RO_JUMP: i64 = 11;   // label a
const RO_UNLESS: i64 = 12; // label a unless the next character is in set
const RO_BEGIN: i64 = 13;
const RO_END: i64 = 14;
const RO_WORD: i64 = 15;
const RO_PEEK: i64 = 16;   // the next character is in set, or not if flag
const RO_MOVED: i64 = 17;  // the position is not the one in register a
const RO_OPEN: i64 = 18;   // register a = open choices, a + 1 = position
const RO_CUT: i64 = 19;    // drop newer choices than register a, go back to a + 1
const RO_FAIL: i64 = 20;
const RO_ACCEPT: i64 = 21;
const RO_UNDO: i64 = 22;   // register a = value of this choice, and fail

struct RxOp {
    code: i64,
    a: i64 = 0,
    b: i64 = 0,
    c: i64 = 0,
    set: RxSet = RxSet {},
    then: RxSet = RxSet {}, // what can follow
    flag: bool = false,
    undo: i64 = -1,         // label that restores the register
}

root struct RxProgram {
    source: u8[>..] = [],
    nodes: RxNode[>..] = [],
    ops: RxOp[>..] = [],
    text: u8[>..] = [],
    pos: i64 = 0,
    ok: bool = true,
    folded: bool = false,
    lines: bool = false,
    dots: bool = false,
    unicode: bool = false,
    global: bool = false,
    sticky: bool = false,
    opens: i64 = 0,            // parentheses so far, for the slots of rx_compile
    captures: i64[>..] = [],   // slot of each capture
    loose: bool[>..] = [],     // whether a match can leave out the capture
    registers: i64 = 0,
    labels: i64 = 0,
    loops: i64 = 0,
    root: i64 = 0,
}

const RX_FULL: u64 = 0xffffffffffffffff;

fn rs_all() -> RxSet { return RxSet { lo: RX_FULL, hi: RX_FULL, end: true, sure: true }; }
fn rs_or(x: RxSet, y: RxSet) -> RxSet { return RxSet { lo: x.lo | y.lo, hi: x.hi | y.hi, end: x.end || y.end, sure: x.sure || y.sure }; }
fn rs_full(x: RxSet) -> bool { return x.lo == RX_FULL && x.hi == RX_FULL; }
fn rs_apart(x: RxSet, y: RxSet) -> bool { return (x.lo & y.lo) == 0 && (x.hi & y.hi) == 0; }
fn rs_has(x: RxSet, c: i64) -> bool {
    return ((if c < 64 { x.lo >> (c as! u64) } else { x.hi >> ((c - 64) as! u64) }) & 1) != 0;
}
fn rs_add(x: RxSet&, c: i64) {
    if c < 64 { x.lo |= (1 as u64) << (c as! u64); } else { x.hi |= (1 as u64) << ((c - 64) as! u64); }
}
fn rs_range(first: i64, last: i64) -> RxSet {
    var x = RxSet {};
    for c in 128 { if c >= first && c <= last { rs_add(x, c); } }
    return x;
}
fn rs_count(x: RxSet) -> i64 {
    var n: i64 = 0;
    for c in 128 { if rs_has(x, c) { n += 1; } }
    return n;
}
fn rs_only(x: RxSet) -> i64 {
    for c in 128 { if rs_has(x, c) { return c; } }
    return -1;
}
fn rs_word() -> RxSet {
    return rs_or(rs_or(rs_range('0', '9'), rs_range('A', 'Z')), rs_or(rs_range('a', 'z'), rs_range('_', '_')));
}
fn rs_lines() -> RxSet { return rs_or(rs_range(10, 10), rs_range(13, 13)); }
fn rs_not(x: RxSet) -> RxSet { return RxSet { lo: ~x.lo, hi: ~x.hi }; }

// Members that differ from a given one in case match it too.
fn rs_fold(x: RxSet) -> RxSet {
    let upper: u64 = 0x7fffffe;
    return RxSet { lo: x.lo, hi: x.hi | ((x.hi & upper) << 32) | ((x.hi >> 32) & upper) };
}

fn rx_add_node(p: RxProgram&, n: RxNode) -> i64 {
    p.nodes.push(n);
    return p.nodes.len - 1;
}

fn rx_add_set(p: RxProgram&, x: RxSet) -> i64 {
    let y = if p.folded { rs_fold(x) } else { x };
    return rx_add_node(p, RxNode { kind: RN_SET, lo: y.lo, hi: y.hi });
}

fn rx_more(p: const RxProgram&) -> bool { return p.pos < p.source.len; }
fn rx_ahead(p: const RxProgram&, k: i64) -> i64 {
    return if p.pos + k < p.source.len { p.source[p.pos + k] } else { -1 };
}

fn rx_hex(p: RxProgram&, digits: i64) -> i64 {
    var v: i64 = 0;
    for k in digits {
        let c = rx_ahead(p, k);
        let d = if c >= '0' && c <= '9' { c - '0' } else if c >= 'a' && c <= 'f' { c - 'a' + 10 }
            else if c >= 'A' && c <= 'F' { c - 'A' + 10 } else { -1 };
        if d < 0 { p.ok = false; return 0; }
        v = v * 16 + d;
    }
    p.pos += digits;
    return v;
}

// One source character after any backslash: a value, or -1 and a set.
fn rx_char(p: RxProgram&, set: RxSet&, in_class: bool) -> i64 {
    let c = rx_ahead(p, 0);
    if c != '\\' {
        if c < 128 { p.pos += 1; return c; }
        var width: i64 = 1;
        while p.pos + width < p.source.len && p.source[p.pos + width] >= 128 && p.source[p.pos + width] < 192 { width += 1; }
        var v: i64 = if width == 2 { c & 31 } else if width == 3 { c & 15 } else { c & 7 };
        for k in width - 1 { v = v * 64 + (rx_ahead(p, k + 1) & 63); }
        p.pos += width;
        return v;
    }
    let e = rx_ahead(p, 1);
    p.pos += 2;
    if e == 'n' { return 10; }
    if e == 'r' { return 13; }
    if e == 't' { return 9; }
    if e == 'v' { return 11; }
    if e == 'f' { return 12; }
    if e == 'b' && in_class { return 8; }
    if e == '0' {
        let d = rx_ahead(p, 0);
        if d >= '0' && d <= '9' { p.ok = false; }
        return 0;
    }
    if e == 'x' { return rx_hex(p, 2); }
    if e == 'u' {
        if rx_ahead(p, 0) == '{' { p.ok = false; return 0; }
        let v = rx_hex(p, 4);
        // A pair is one character with the unicode flag.
        if v >= 0xd800 && v <= 0xdfff { p.ok = false; }
        return v;
    }
    var found = true;
    let low = e | 32;
    if low == 'd' { set = rs_range('0', '9'); }
    else if low == 'w' { set = rs_word(); }
    else if low == 's' { set = rs_or(rs_range(9, 13), rs_range(32, 32)); }
    else { found = false; }
    if found {
        if e != low { set = rs_not(set); }
        return -1;
    }
    if e < 0 || e >= 128 || rs_has(rs_word(), e) { p.ok = false; }
    return e;
}

fn rx_parse_class(p: RxProgram&) -> i64 {
    p.pos += 1;
    let negative = rx_ahead(p, 0) == '^';
    if negative { p.pos += 1; }
    var all = RxSet {};
    while p.ok && rx_ahead(p, 0) != ']' {
        if !rx_more(p) { p.ok = false; break; }
        var set = RxSet {};
        let first = rx_char(p, set, true);
        if first >= 0 { set = rs_range(first, first); }
        if rx_ahead(p, 0) == '-' && rx_ahead(p, 1) != ']' {
            p.pos += 1;
            var other = RxSet {};
            let last = rx_char(p, other, true);
            if first >= 0 && last >= 0 {
                if last < first { p.ok = false; }
                set = rs_range(first, last);
            } else {
                // Next to a class like \d the dash is a character.
                if last >= 0 { other = rs_range(last, last); }
                set = rs_or(rs_or(set, other), rs_range('-', '-'));
            }
        }
        all = rs_or(all, set);
    }
    p.pos += 1;
    if p.folded { all = rs_fold(all); }
    if negative { all = rs_not(all); }
    return rx_add_node(p, RxNode { kind: RN_SET, lo: all.lo, hi: all.hi });
}

fn rx_number(p: const RxProgram&, at: i64&) -> i64 {
    var v: i64 = -1;
    while at < p.source.len && p.source[at] >= '0' && p.source[at] <= '9' {
        v = (if v < 0 { 0 } else { v }) * 10 + p.source[at] - '0';
        if v > 1000000 { v = 1000000; }
        at += 1;
    }
    return v;
}

// Whether a quantifier starts here. Otherwise a brace is a character.
fn rx_parse_count(p: RxProgram&, min: i64&, max: i64&) -> bool {
    let c = rx_ahead(p, 0);
    if c == '*' { min = 0; max = RX_MANY; p.pos += 1; return true; }
    if c == '+' { min = 1; max = RX_MANY; p.pos += 1; return true; }
    if c == '?' { min = 0; max = 1; p.pos += 1; return true; }
    if c != '{' { return false; }
    var at = p.pos + 1;
    let low = rx_number(p, at);
    if low < 0 || at >= p.source.len { return false; }
    var high = low;
    if p.source[at] == ',' {
        at += 1;
        high = rx_number(p, at);
        if high < 0 { high = RX_MANY; }
    }
    if at >= p.source.len || p.source[at] != '}' { return false; }
    if low > 1000 || high != RX_MANY && high > 1000 || high < low { p.ok = false; }
    min = low; max = high;
    p.pos = at + 1;
    return true;
}

recursive fn rx_parse_group(p: RxProgram&) -> i64 {
    p.pos += 1;
    let slot = 32 + 16 * p.opens;
    p.opens += 1;
    let folded = p.folded;
    let lines = p.lines;
    let dots = p.dots;
    var node = RxNode { kind: RN_GROUP };
    if rx_ahead(p, 0) == '?' {
        let c = rx_ahead(p, 1);
        let d = rx_ahead(p, 2);
        if c == '=' || c == '!' { node.kind = RN_LOOK; node.negative = c == '!'; p.pos += 2; }
        else if c == '<' && d != '=' && d != '!' {
            while rx_more(p) && rx_ahead(p, 0) != '>' { p.pos += 1; }
            p.pos += 1;
        } else if c == '<' { p.ok = false; return 0; }
        else {
            node.kind = RN_EMPTY;
            p.pos += 1;
            var on = true;
            while rx_more(p) && rx_ahead(p, 0) != ':' {
                let k = rx_ahead(p, 0);
                if k == '-' { on = false; }
                else if k == 'i' { p.folded = on; }
                else if k == 'm' { p.lines = on; }
                else if k == 's' { p.dots = on; }
                p.pos += 1;
            }
            p.pos += 1;
        }
    }
    if p.folded && p.unicode { p.ok = false; }
    if node.kind == RN_GROUP { node.index = p.captures.len; p.captures.push(slot); p.loose.push(false); }
    let inner = rx_parse_either(p);
    if rx_ahead(p, 0) != ')' { p.ok = false; return 0; }
    p.pos += 1;
    p.folded = folded; p.lines = lines; p.dots = dots;
    if node.kind == RN_EMPTY { return inner; }
    node.first = inner;
    return rx_add_node(p, node);
}

recursive fn rx_parse_term(p: RxProgram&) -> i64 {
    let c = rx_ahead(p, 0);
    if c == '^' || c == '$' {
        p.pos += 1;
        return rx_add_node(p, RxNode { kind: if c == '^' { RN_BEGIN } else { RN_END }, lines: p.lines });
    }
    if c == '\\' && (rx_ahead(p, 1) == 'b' || rx_ahead(p, 1) == 'B') {
        p.pos += 2;
        return rx_add_node(p, RxNode { kind: RN_WORD, negative: p.source[p.pos - 1] == 'B' });
    }
    var atom: i64 = 0;
    if c == '(' {
        atom = rx_parse_group(p);
        if !p.ok { return 0; }
        // Only old patterns repeat an assertion.
        var x: i64 = 0; var y: i64 = 0;
        if p.nodes[atom].kind == RN_LOOK {
            if rx_parse_count(p, x, y) { p.ok = false; }
            return atom;
        }
    } else if c == '[' { atom = rx_parse_class(p); }
    else if c == '.' {
        p.pos += 1;
        let x = if p.dots { rs_all() } else { rs_not(rs_lines()) };
        atom = rx_add_node(p, RxNode { kind: RN_SET, lo: x.lo, hi: x.hi });
    } else {
        var set = RxSet {};
        let v = rx_char(p, set, false);
        // Without the unicode flag a pair of units is two characters.
        if v >= 0x10000 { p.ok = false; }
        atom = rx_add_set(p, if v < 0 { set } else { rs_range(v, v) });
    }
    var min: i64 = 1; var max: i64 = 1;
    if !rx_parse_count(p, min, max) { return atom; }
    var lazy = false;
    if rx_ahead(p, 0) == '?' { lazy = true; p.pos += 1; }
    return rx_add_node(p, RxNode { kind: RN_LOOP, first: atom, min: min, max: max, lazy: lazy });
}

recursive fn rx_parse_row(p: RxProgram&) -> i64 {
    var first: i64 = -1;
    var last: i64 = -1;
    while p.ok && rx_more(p) && rx_ahead(p, 0) != '|' && rx_ahead(p, 0) != ')' {
        let n = rx_parse_term(p);
        if !p.ok { return 0; }
        if first < 0 { first = n; } else { p.nodes[last].next = n; }
        last = n;
    }
    if first < 0 { return rx_add_node(p, RxNode {}); }
    if first == last { return first; }
    return rx_add_node(p, RxNode { kind: RN_SEQ, first: first });
}

recursive fn rx_parse_either(p: RxProgram&) -> i64 {
    let first = rx_parse_row(p);
    if !p.ok || rx_ahead(p, 0) != '|' { return first; }
    // A row that is a node of its own can have no other sibling.
    var last = first;
    var sets = p.nodes[first].kind == RN_SET;
    while p.ok && rx_ahead(p, 0) == '|' {
        p.pos += 1;
        let n = rx_parse_row(p);
        if !p.ok { return 0; }
        p.nodes[last].next = n;
        last = n;
        if p.nodes[n].kind != RN_SET { sets = false; }
    }
    if sets {
        var x = RxSet {};
        var n = first;
        while n >= 0 { x = rs_or(x, RxSet { lo: p.nodes[n].lo, hi: p.nodes[n].hi }); n = p.nodes[n].next; }
        return rx_add_node(p, RxNode { kind: RN_SET, lo: x.lo, hi: x.hi });
    }
    return rx_add_node(p, RxNode { kind: RN_ALT, first: first });
}

// Whether the node can match without reading a character.
recursive fn rx_empty(p: const RxProgram&, n: i64) -> bool {
    let x = p.nodes[n];
    if x.kind == RN_SET { return false; }
    if x.kind == RN_GROUP { return rx_empty(p, x.first); }
    if x.kind == RN_LOOP { return x.min == 0 || rx_empty(p, x.first); }
    if x.kind == RN_SEQ || x.kind == RN_ALT {
        var k = x.first;
        while k >= 0 {
            if rx_empty(p, k) != (x.kind == RN_SEQ) { return x.kind == RN_ALT; }
            k = p.nodes[k].next;
        }
        return x.kind == RN_SEQ;
    }
    return true;
}

// What can be next before the node, when `then` can be next after it. The
// set may be too large, never too small.
recursive fn rx_first(p: const RxProgram&, n: i64, then: RxSet) -> RxSet {
    let x = p.nodes[n];
    if x.kind == RN_SET { return RxSet { lo: x.lo, hi: x.hi }; }
    if x.kind == RN_GROUP { return rx_first(p, x.first, then); }
    if x.kind == RN_SEQ { return rx_first_row(p, x.first, then); }
    if x.kind == RN_ALT {
        var all = RxSet {};
        var k = x.first;
        while k >= 0 { all = rs_or(all, rx_first(p, k, then)); k = p.nodes[k].next; }
        return all;
    }
    if x.kind == RN_LOOP {
        if x.max == 0 { return then; }
        let inner = rx_first(p, x.first, then);
        return if x.min == 0 { rs_or(inner, then) } else { inner };
    }
    if x.kind == RN_END {
        if !x.lines { return RxSet { end: then.end }; }
        let line = rs_lines();
        return RxSet { lo: then.lo & line.lo, hi: then.hi & line.hi, end: then.end };
    }
    if x.kind != RN_EMPTY { return RxSet { lo: then.lo, hi: then.hi, end: then.end }; }
    return then;
}

recursive fn rx_first_row(p: const RxProgram&, n: i64, then: RxSet) -> RxSet {
    if n < 0 { return then; }
    return rx_first(p, n, rx_first_row(p, p.nodes[n].next, then));
}

recursive fn rx_count(p: const RxProgram&, n: i64) -> i64 {
    let x = p.nodes[n];
    var total: i64 = 1;
    var k = x.first;
    while k >= 0 { total += rx_count(p, k); k = if x.kind == RN_SEQ || x.kind == RN_ALT { p.nodes[k].next } else { -1 }; }
    return total;
}

// Captures in the node that a pass through it can leave out.
recursive fn rx_mark_loose(p: RxProgram&, n: i64, loose: bool) {
    let x = p.nodes[n];
    if x.kind == RN_GROUP { p.loose[x.index] = loose; }
    let inner = loose || x.kind == RN_ALT || x.kind == RN_LOOP;
    var k = x.first;
    while k >= 0 { rx_mark_loose(p, k, inner); k = if x.kind == RN_SEQ || x.kind == RN_ALT { p.nodes[k].next } else { -1 }; }
}

recursive fn rx_has_capture(p: const RxProgram&, n: i64) -> bool {
    let x = p.nodes[n];
    if x.kind == RN_GROUP { return true; }
    var k = x.first;
    while k >= 0 {
        if rx_has_capture(p, k) { return true; }
        k = if x.kind == RN_SEQ || x.kind == RN_ALT { p.nodes[k].next } else { -1 };
    }
    return false;
}

// Every pass of a loop starts without the captures of the one before.
recursive fn rx_forget(p: RxProgram&, n: i64, loose: bool) {
    let x = p.nodes[n];
    if x.kind == RN_GROUP && loose { rx_op(p, RxOp { code: RO_RESET, a: 2 * x.index + 1 }); }
    let inner = loose || x.kind == RN_ALT || x.kind == RN_LOOP && x.min == 0;
    var k = x.first;
    while k >= 0 { rx_forget(p, k, inner); k = if x.kind == RN_SEQ || x.kind == RN_ALT { p.nodes[k].next } else { -1 }; }
}

fn rx_op(p: RxProgram&, op: RxOp) { p.ops.push(op); if p.ops.len > 400 { p.ok = false; } }

fn rx_label(p: RxProgram&) -> i64 { p.labels += 1; return p.labels - 1; }

fn rx_node_set(x: RxNode) -> RxSet { return RxSet { lo: x.lo, hi: x.hi }; }

// How many characters a node always reads, if each has a fixed set.
fn rx_fixed(p: const RxProgram&, n: i64) -> i64 {
    let x = p.nodes[n];
    if x.kind == RN_SET { return 1; }
    if x.kind == RN_LOOP && x.min == x.max && x.min > 0 && x.min <= 8 && p.nodes[x.first].kind == RN_SET { return x.min; }
    return 0;
}

// A row of fixed characters needs one look at the length of the input.
fn rx_gen_fixed(p: RxProgram&, start: i64, end: i64, total: i64) {
    rx_op(p, RxOp { code: RO_NEED, a: total });
    var at: i64 = 0;
    var n = start;
    while n != end {
        let x = p.nodes[n];
        let times = rx_fixed(p, n);
        let set = rx_node_set(if x.kind == RN_SET { x } else { p.nodes[x.first] });
        for k in times {
            if rs_count(set) == 1 {
                let last = p.ops.len - 1;
                let at_text = p.text.len;
                p.text.push(rs_only(set) as! u8);
                if p.ops[last].code == RO_TEXT && p.ops[last].b == at_text { p.ops[last].b += 1; }
                else { rx_op(p, RxOp { code: RO_TEXT, a: at_text, b: at_text + 1, c: at }); }
            } else { rx_op(p, RxOp { code: RO_SET, a: at, set: set }); }
            at += 1;
        }
        n = x.next;
    }
    rx_op(p, RxOp { code: RO_MOVE, a: total });
}

recursive fn rx_gen_row(p: RxProgram&, start: i64, then: RxSet) {
    var n = start;
    while n >= 0 && p.ok {
        var total: i64 = 0;
        var end = n;
        while end >= 0 && rx_fixed(p, end) > 0 { total += rx_fixed(p, end); end = p.nodes[end].next; }
        if total > 0 { rx_gen_fixed(p, n, end, total); n = end; continue; }
        rx_gen(p, n, rx_first_row(p, p.nodes[n].next, then));
        n = p.nodes[n].next;
    }
}

// Go on with one more pass through `body`, or leave for the label.
fn rx_gen_choice(p: RxProgram&, x: RxNode, then: RxSet, leave: i64) {
    // An empty pass is never taken, so the next character must fit.
    let inner = rx_first(p, x.first, RxSet {});
    if !x.lazy {
        rx_op(p, RxOp { code: RO_UNLESS, a: leave, set: inner });
        if !rs_apart(inner, then) { rx_op(p, RxOp { code: RO_PUSH, a: leave, set: then }); }
        return;
    }
    let body = rx_label(p);
    if !rs_full(then) || !then.end { rx_op(p, RxOp { code: RO_UNLESS, a: body, set: then }); }
    if !rs_apart(inner, then) { rx_op(p, RxOp { code: RO_PUSH, a: body, set: inner }); }
    rx_op(p, RxOp { code: RO_JUMP, a: leave });
    rx_op(p, RxOp { code: RO_LABEL, a: body });
}

recursive fn rx_gen_loop(p: RxProgram&, n: i64, then: RxSet) {
    let x = p.nodes[n];
    if x.max == 0 { return; }
    let body = p.nodes[x.first];
    if body.kind == RN_SET {
        let set = rx_node_set(body);
        // Without a character that both can read, there is one way to match.
        let code = if rs_apart(set, then) || !x.lazy && then.sure || x.min == x.max { RO_SPAN } else if x.lazy { RO_LAZY } else { RO_STAR };
        if code == RO_LAZY && x.max != RX_MANY { p.ok = false; return; }
        rx_op(p, RxOp { code: code, a: x.min, b: x.max, set: set, then: then, c: if code == RO_SPAN { 0 } else { p.labels } });
        if code != RO_SPAN { p.labels += 2; }
        return;
    }
    let empty = rx_empty(p, x.first);
    let optional = if x.max == RX_MANY { 1 } else { x.max - x.min };
    if (x.min + optional) * rx_count(p, x.first) > 120 { p.ok = false; return; }
    let around = rs_or(rx_first(p, x.first, then), then);
    let leave = rx_label(p);
    p.loops += 1;
    let mark = p.registers;
    if empty { p.registers += 1; }
    // The last pass that must happen can also be the one that repeats.
    let bottom = x.max == RX_MANY && x.min > 0 && !empty;
    for k in x.min - (if bottom { 1 } else { 0 }) {
        if k > 0 { rx_forget(p, x.first, false); }
        rx_gen(p, x.first, if k + 1 < x.min { rx_first(p, x.first, then) } else if x.max == x.min { then } else { around });
    }
    if bottom {
        let top = rx_label(p);
        rx_op(p, RxOp { code: RO_LABEL, a: top });
        rx_forget(p, x.first, false);
        rx_gen(p, x.first, around);
        rx_gen_choice(p, x, then, leave);
        rx_op(p, RxOp { code: RO_JUMP, a: top });
    } else if x.max > x.min {
        let top = if x.max == RX_MANY { rx_label(p) } else { -1 };
        if x.max == RX_MANY { rx_op(p, RxOp { code: RO_LABEL, a: top }); }
        for k in optional {
            rx_gen_choice(p, x, then, leave);
            rx_forget(p, x.first, false);
            if empty { rx_op(p, RxOp { code: RO_SAVE, a: mark, flag: true }); }
            rx_gen(p, x.first, if x.max != RX_MANY && k + 1 == optional { then } else { around });
            if empty { rx_op(p, RxOp { code: RO_MOVED, a: mark }); }
        }
        if x.max == RX_MANY { rx_op(p, RxOp { code: RO_JUMP, a: top }); }
    }
    rx_op(p, RxOp { code: RO_LABEL, a: leave });
    p.loops -= 1;
}

recursive fn rx_gen(p: RxProgram&, n: i64, then: RxSet) {
    if !p.ok { return; }
    let x = p.nodes[n];
    if x.kind == RN_SET {
        rx_op(p, RxOp { code: RO_NEED, a: 1 });
        rx_op(p, RxOp { code: RO_SET, set: rx_node_set(x) });
        rx_op(p, RxOp { code: RO_MOVE, a: 1 });
    } else if x.kind == RN_SEQ { rx_gen_row(p, x.first, then); }
    else if x.kind == RN_LOOP { rx_gen_loop(p, n, then); }
    else if x.kind == RN_GROUP {
        rx_op(p, RxOp { code: RO_SAVE, a: 2 * x.index, flag: p.loose[x.index] });
        rx_gen(p, x.first, then);
        rx_op(p, RxOp { code: RO_SAVE, a: 2 * x.index + 1, flag: p.loose[x.index] });
    } else if x.kind == RN_ALT {
        let out = rx_label(p);
        var k = x.first;
        while k >= 0 && p.ok {
            let other = p.nodes[k].next;
            if other >= 0 {
                let mine = rx_first(p, k, then);
                var rest = RxSet {};
                var j = other;
                while j >= 0 { rest = rs_or(rest, rx_first(p, j, then)); j = p.nodes[j].next; }
                let skip = rx_label(p);
                if !rs_full(mine) || !mine.end { rx_op(p, RxOp { code: RO_UNLESS, a: skip, set: mine }); }
                if !rs_apart(mine, rest) || mine.end && rest.end { rx_op(p, RxOp { code: RO_PUSH, a: skip, set: rest }); }
                rx_gen(p, k, then);
                rx_op(p, RxOp { code: RO_JUMP, a: out });
                rx_op(p, RxOp { code: RO_LABEL, a: skip });
            } else { rx_gen(p, k, then); }
            k = other;
        }
        rx_op(p, RxOp { code: RO_LABEL, a: out });
    } else if x.kind == RN_BEGIN { rx_op(p, RxOp { code: RO_BEGIN, flag: x.lines }); }
    else if x.kind == RN_END { rx_op(p, RxOp { code: RO_END, flag: x.lines }); }
    else if x.kind == RN_WORD { rx_op(p, RxOp { code: RO_WORD, flag: x.negative }); }
    else if x.kind == RN_LOOK {
        let inner = p.nodes[x.first];
        if inner.kind == RN_SET { rx_op(p, RxOp { code: RO_PEEK, set: rx_node_set(inner), flag: x.negative }); return; }
        if rx_has_capture(p, x.first) { p.ok = false; return; }
        let mark = p.registers;
        p.registers += 2;
        let after = if x.negative { rx_label(p) } else { -1 };
        rx_op(p, RxOp { code: RO_OPEN, a: mark });
        if x.negative { rx_op(p, RxOp { code: RO_PUSH, a: after, set: rs_all() }); }
        rx_gen(p, x.first, rs_all());
        rx_op(p, RxOp { code: RO_CUT, a: mark });
        if x.negative { rx_op(p, RxOp { code: RO_FAIL }); rx_op(p, RxOp { code: RO_LABEL, a: after }); }
    }
}

// A register only has to get its old value back when a choice can be open.
fn rx_plan_undo(p: RxProgram&) {
    var first = p.ops.len;
    var place: i64[>..] = [];
    place.resize(p.labels, -1);
    for i in p.ops.len {
        let c = p.ops[i].code;
        if (c == RO_PUSH || c == RO_STAR || c == RO_LAZY) && i < first { first = i; }
        if c == RO_LABEL { place[p.ops[i].a] = i; }
    }
    let count = p.ops.len;
    for i in count {
        let c = p.ops[i].code;
        if c != RO_RESET && (c != RO_SAVE || !p.ops[i].flag) { continue; }
        // The end of every loop around this place.
        var reach = i;
        for j in count {
            if j > i && p.ops[j].code == RO_JUMP && place[p.ops[j].a] <= i { reach = j; }
        }
        if first > reach { continue; }
        var label: i64 = -1;
        for op in p.ops { if op.code == RO_UNDO && op.a == p.ops[i].a { label = op.b; } }
        if label < 0 {
            label = rx_label(p);
            p.ops.push(RxOp { code: RO_LABEL, a: label });
            p.ops.push(RxOp { code: RO_UNDO, a: p.ops[i].a, b: label });
        }
        p.ops[i].undo = label;
    }
}

const RXL_TEXT: i64 = 0;
const RXL_START: i64 = 1;
const RXL_BASE: i64 = 2;
const RXL_END: i64 = 3;
const RXL_POS: i64 = 4;
const RXL_AT: i64 = 5;
const RXL_C: i64 = 6;
const RXL_SP: i64 = 7;
const RXL_STATE: i64 = 8;
const RXL_STEPS: i64 = 9;
const RXL_MIN: i64 = 10;
const RXL_TMP: i64 = 11;
const RXL_REGISTERS: i64 = 12;

const RX_STACK_BYTES: i64 = 16384;
const RX_STEPS: i64 = 100000000;

fn rx_within(b: u8[>..]&, c: i64, first: i64, last: i64) {
    w_local_get(b, c);
    if first == last { w_i32_const(b, first); w_i32_eq(b); return; }
    if first == 0 { w_i32_const(b, last); w_i32_le_u(b); return; }
    if last == 127 { w_i32_const(b, first); w_i32_ge_u(b); return; }
    w_i32_const(b, first); w_i32_sub(b); w_i32_const(b, last - first); w_i32_le_u(b);
}

fn rx_ranges(x: RxSet, out: i64[>..]&) {
    out.clear();
    var c: i64 = 0;
    while c < 128 {
        if !rs_has(x, c) { c += 1; continue; }
        out.push(c);
        while c < 128 && rs_has(x, c) { c += 1; }
        out.push(c - 1);
    }
}

// Push whether the ASCII character in local c is in the set.
fn rx_member(b: u8[>..]&, c: i64, set: RxSet, negative: bool) {
    var x = set;
    var not = negative;
    var ranges: i64[>..] = [];
    var others: i64[>..] = [];
    rx_ranges(x, ranges);
    rx_ranges(rs_not(x), others);
    if others.len < ranges.len { x = rs_not(x); not = !not; ranges.clear(); ranges.append(others[..]); }
    if ranges.len == 0 { w_i32_const(b, if not { 1 } else { 0 }); return; }
    if ranges.len == 2 && ranges[0] == ranges[1] {
        w_local_get(b, c); w_i32_const(b, ranges[0]);
        if not { w_i32_ne(b); } else { w_i32_eq(b); }
        return;
    }
    if ranges.len == 4 && ranges[2] - ranges[0] == 32 && ranges[3] - ranges[1] == 32 && ranges[0] >= 64 {
        // The same letters in both cases.
        w_local_get(b, c); w_i32_const(b, 32); w_i32_or(b); w_i32_const(b, ranges[2]);
        if ranges[2] == ranges[3] { if not { w_i32_ne(b); } else { w_i32_eq(b); } return; }
        w_i32_sub(b); w_i32_const(b, ranges[3] - ranges[2]);
        if not { w_i32_gt_u(b); } else { w_i32_le_u(b); }
        return;
    }
    if ranges.len == 2 {
        rx_within(b, c, ranges[0], ranges[1]);
        if not { w_i32_eqz(b); }
        return;
    }
    let low = ranges[0];
    let span = ranges[ranges.len - 1] - low;
    if span < 64 {
        var bits: u64 = 0;
        for k in span + 1 { if rs_has(x, low + k) { bits |= (1 as u64) << (k as! u64); } }
        w_i64_const(b, bits as! i64);
        w_local_get(b, c); if low > 0 { w_i32_const(b, low); w_i32_sub(b); } w_i64_extend_i32_u(b); w_i64_shr_u(b);
        w_i32_wrap_i64(b); w_i32_const(b, 1); w_i32_and(b);
        if low + 63 < 127 || low > 0 { w_local_get(b, c); w_i32_const(b, low); w_i32_sub(b); w_i32_const(b, 63); w_i32_le_u(b); w_i32_and(b); }
    } else {
        w_i64_const(b, x.lo as! i64); w_i64_const(b, x.hi as! i64);
        w_local_get(b, c); w_i32_const(b, 64); w_i32_lt_u(b); w_select(b);
        w_local_get(b, c); w_i64_extend_i32_u(b); w_i64_shr_u(b);
        w_i32_wrap_i64(b); w_i32_const(b, 1); w_i32_and(b);
    }
    if not { w_i32_eqz(b); }
}

struct RxPlace {
    label: i64 = -1,  // position of the last label in the code
    labels: i64 = 0,
    table: bool = false,
}

fn rx_to_fail(at: RxPlace, inner: i64) -> i64 { return at.labels - 1 - at.label + inner; }

fn rx_go(b: u8[>..]&, places: const i64[:], at: RxPlace, label: i64, inner: i64) {
    let k = places[label];
    if k > at.label { w_br(b, k - at.label - 1 + inner); return; }
    w_i32_const(b, k + 1); w_local_set(b, RXL_STATE); w_br(b, rx_to_fail(at, inner) + 1);
}

fn rx_peek_char(b: u8[>..]&, off: i64) { w_local_get(b, RXL_POS); w_i32_load8_u(b, off); w_local_set(b, RXL_C); }

fn rx_at_end(b: u8[>..]&) { w_local_get(b, RXL_POS); w_local_get(b, RXL_END); w_i32_eq(b); }

// Push a choice with the value in local v. Give up when there is no room.
fn rx_push(b: u8[>..]&, rt: const RtPlan&, state: i64, v: i64) {
    w_local_get(b, RXL_SP); w_i32_const(b, rt.rx_stack + RX_STACK_BYTES - 16); w_i32_ge_u(b);
    w_if(b, WT_VOID); w_i32_const(b, -1); w_return(b); w_end(b);
    w_local_get(b, RXL_SP); w_i32_const(b, state); w_i32_store(b, 0);
    w_local_get(b, RXL_SP); w_local_get(b, v); w_i32_store(b, 4);
    w_local_get(b, RXL_SP); w_i32_const(b, 8); w_i32_add(b); w_local_set(b, RXL_SP);
}

// Push whether what follows could match here.
fn rx_fits(b: u8[>..]&, set: RxSet) {
    rx_at_end(b);
    w_if(b, WT_I32); w_i32_const(b, if set.end { 1 } else { 0 });
    w_else(b); rx_peek_char(b, 0); rx_member(b, RXL_C, set, false); w_end(b);
}

fn rx_emit_text(b: u8[>..]&, text: const u8[:], off: i64, fail: i64) {
    var k: i64 = 0;
    while k < text.len {
        let left = text.len - k;
        let size: i64 = if left >= 8 { 8 } else if left >= 4 { 4 } else if left >= 2 { 2 } else { 1 };
        var word: u64 = 0;
        for j in size { word |= (text[k + j] as u64) << ((8 * j) as u64); }
        w_local_get(b, RXL_POS);
        if size == 8 { w_i64_load(b, off + k); w_i64_const(b, word as! i64); w_i64_ne(b); }
        else {
            if size == 4 { w_i32_load(b, off + k); } else if size == 2 { w_i32_load16_u(b, off + k); } else { w_i32_load8_u(b, off + k); }
            w_i32_const(b, word as! i64); w_i32_ne(b);
        }
        w_br_if(b, fail);
        k += size;
    }
}

// Read characters of the set: local RXL_TMP is the furthest position.
fn rx_emit_run(b: u8[>..]&, set: RxSet) {
    w_block(b, WT_VOID); w_loop(b, WT_VOID);
        w_local_get(b, RXL_POS); w_local_get(b, RXL_TMP); w_i32_ge_u(b); w_br_if(b, 1);
        rx_peek_char(b, 0); rx_member(b, RXL_C, set, true); w_br_if(b, 1);
        w_local_get(b, RXL_POS); w_i32_const(b, 1); w_i32_add(b); w_local_set(b, RXL_POS); w_br(b, 0);
    w_end(b); w_end(b);
}

fn rx_emit_limit(b: u8[>..]&, max: i64) {
    w_local_get(b, RXL_END); w_local_set(b, RXL_TMP);
    if max == RX_MANY { return; }
    w_local_get(b, RXL_END); w_local_get(b, RXL_POS); w_i32_sub(b); w_i32_const(b, max); w_i32_gt_u(b);
    w_if(b, WT_VOID); w_local_get(b, RXL_POS); w_i32_const(b, max); w_i32_add(b); w_local_set(b, RXL_TMP); w_end(b);
}

fn rx_emit_ops(b: u8[>..]&, wm: const WasmModule&, rt: const RtPlan&, p: const RxProgram&, places: const i64[:], table: bool) {
    var at = RxPlace { labels: p.labels, table: table };
    for op in p.ops {
        let c = op.code;
        let fail = rx_to_fail(at, 0);
        if c == RO_LABEL { w_end(b); at.label = places[op.a]; }
        else if c == RO_NEED {
            w_local_get(b, RXL_END); w_local_get(b, RXL_POS); w_i32_sub(b); w_i32_const(b, op.a); w_i32_lt_s(b); w_br_if(b, fail);
        } else if c == RO_SET { rx_peek_char(b, op.a); rx_member(b, RXL_C, op.set, true); w_br_if(b, fail); }
        else if c == RO_TEXT { rx_emit_text(b, p.text[op.a..op.b], op.c, fail); }
        else if c == RO_MOVE { w_local_get(b, RXL_POS); w_i32_const(b, op.a); w_i32_add(b); w_local_set(b, RXL_POS); }
        else if c == RO_SPAN || c == RO_STAR {
            if op.a > 0 || c == RO_STAR { w_local_get(b, RXL_POS); w_i32_const(b, op.a); w_i32_add(b); w_local_set(b, RXL_MIN); }
            rx_emit_limit(b, op.b);
            rx_emit_run(b, op.set);
            if op.a > 0 { w_local_get(b, RXL_POS); w_local_get(b, RXL_MIN); w_i32_lt_u(b); w_br_if(b, fail); }
            if c == RO_SPAN { continue; }
            // Labels c: a choice that gives one more back, c + 1: look for a
            // place where the rest can start.
            rx_go(b, places, at, op.c + 1, 0);
            w_end(b); at.label = places[op.c];
            w_local_get(b, RXL_SP); w_i32_const(b, 8); w_i32_sub(b); w_local_tee(b, RXL_SP); w_i32_load(b, 4); w_local_set(b, RXL_MIN);
            w_local_get(b, RXL_POS); w_i32_const(b, 1); w_i32_sub(b); w_local_set(b, RXL_POS);
            w_end(b); at.label = places[op.c + 1];
            if !rs_full(op.then) || !op.then.end {
                w_block(b, WT_VOID); w_loop(b, WT_VOID);
                    rx_fits(b, op.then); w_br_if(b, 1);
                    w_local_get(b, RXL_POS); w_local_get(b, RXL_MIN); w_i32_eq(b); w_br_if(b, rx_to_fail(at, 2));
                    w_local_get(b, RXL_POS); w_i32_const(b, 1); w_i32_sub(b); w_local_set(b, RXL_POS); w_br(b, 0);
                w_end(b); w_end(b);
            }
            w_local_get(b, RXL_POS); w_local_get(b, RXL_MIN); w_i32_gt_u(b);
            w_if(b, WT_VOID);
                w_local_get(b, RXL_SP); w_local_get(b, RXL_MIN); w_i32_store(b, 4);
                w_local_get(b, RXL_SP); w_i32_const(b, 8); w_i32_add(b); w_local_set(b, RXL_SP);
                rx_push(b, rt, places[op.c] + 1, RXL_POS);
            w_end(b);
        } else if c == RO_LAZY {
            if op.a > 0 {
                rx_emit_limit(b, op.a);
                w_local_get(b, RXL_POS); w_i32_const(b, op.a); w_i32_add(b); w_local_set(b, RXL_MIN);
                rx_emit_run(b, op.set);
                w_local_get(b, RXL_POS); w_local_get(b, RXL_MIN); w_i32_lt_u(b); w_br_if(b, fail);
            }
            rx_go(b, places, at, op.c + 1, 0);
            w_end(b); at.label = places[op.c];
            rx_at_end(b); w_br_if(b, rx_to_fail(at, 0));
            rx_peek_char(b, 0); rx_member(b, RXL_C, op.set, true); w_br_if(b, rx_to_fail(at, 0));
            w_local_get(b, RXL_POS); w_i32_const(b, 1); w_i32_add(b); w_local_set(b, RXL_POS);
            w_end(b); at.label = places[op.c + 1];
            if !rs_full(op.then) || !op.then.end {
                w_block(b, WT_VOID); w_loop(b, WT_VOID);
                    rx_fits(b, op.then); w_br_if(b, 1);
                    rx_at_end(b); w_br_if(b, rx_to_fail(at, 2));
                    rx_member(b, RXL_C, op.set, true); w_br_if(b, rx_to_fail(at, 2));
                    w_local_get(b, RXL_POS); w_i32_const(b, 1); w_i32_add(b); w_local_set(b, RXL_POS); w_br(b, 0);
                w_end(b); w_end(b);
            }
            rx_push(b, rt, places[op.c] + 1, RXL_POS);
        } else if c == RO_SAVE || c == RO_RESET {
            let r = RXL_REGISTERS + op.a;
            if op.undo >= 0 { rx_push(b, rt, places[op.undo] + 1, r); }
            if c == RO_SAVE { w_local_get(b, RXL_POS); } else { w_i32_const(b, 0); }
            w_local_set(b, r);
        } else if c == RO_PUSH {
            let always = rs_full(op.set) && op.set.end;
            if !always { rx_fits(b, op.set); w_if(b, WT_VOID); }
            rx_push(b, rt, places[op.a] + 1, RXL_POS);
            if !always { w_end(b); }
        } else if c == RO_JUMP { rx_go(b, places, at, op.a, 0); }
        else if c == RO_UNLESS {
            rx_fits(b, op.set); w_i32_eqz(b); w_if(b, WT_VOID); rx_go(b, places, at, op.a, 1); w_end(b);
        } else if c == RO_BEGIN {
            w_local_get(b, RXL_POS); w_local_get(b, RXL_BASE); w_i32_ne(b);
            if op.flag {
                w_if(b, WT_VOID);
                    w_local_get(b, RXL_POS); w_i32_const(b, 1); w_i32_sub(b); w_i32_load8_u(b, 0); w_local_set(b, RXL_C);
                    rx_member(b, RXL_C, rs_lines(), true); w_br_if(b, fail + 1);
                w_end(b);
            } else { w_br_if(b, fail); }
        } else if c == RO_END {
            w_local_get(b, RXL_POS); w_local_get(b, RXL_END); w_i32_ne(b);
            if op.flag {
                w_if(b, WT_VOID); rx_peek_char(b, 0); rx_member(b, RXL_C, rs_lines(), true); w_br_if(b, fail + 1); w_end(b);
            } else { w_br_if(b, fail); }
        } else if c == RO_WORD {
            let word = rs_word();
            rx_fits(b, word);
            w_local_get(b, RXL_POS); w_local_get(b, RXL_BASE); w_i32_eq(b);
            w_if(b, WT_I32); w_i32_const(b, 0);
            w_else(b);
                w_local_get(b, RXL_POS); w_i32_const(b, 1); w_i32_sub(b); w_i32_load8_u(b, 0); w_local_set(b, RXL_C); rx_member(b, RXL_C, word, false);
            w_end(b);
            if op.flag { w_i32_ne(b); } else { w_i32_eq(b); }
            w_br_if(b, fail);
        } else if c == RO_PEEK {
            rx_fits(b, op.set); if !op.flag { w_i32_eqz(b); } w_br_if(b, fail);
        } else if c == RO_MOVED {
            w_local_get(b, RXL_POS); w_local_get(b, RXL_REGISTERS + op.a); w_i32_eq(b); w_br_if(b, fail);
        } else if c == RO_OPEN {
            w_local_get(b, RXL_SP); w_local_set(b, RXL_REGISTERS + op.a);
            w_local_get(b, RXL_POS); w_local_set(b, RXL_REGISTERS + op.a + 1);
        } else if c == RO_CUT {
            w_local_get(b, RXL_REGISTERS + op.a); w_local_set(b, RXL_SP);
            w_local_get(b, RXL_REGISTERS + op.a + 1); w_local_set(b, RXL_POS);
        } else if c == RO_FAIL { w_br(b, fail); }
        else if c == RO_UNDO { w_local_get(b, RXL_POS); w_local_set(b, RXL_REGISTERS + op.a); w_br(b, fail); }
        else if c == RO_ACCEPT {
            // The state of rx_run: where the match and each capture are.
            w_i32_const(b, 32 + 16 * p.opens); w_call(b, rt.fn_alloc); w_local_set(b, RXL_TMP);
            w_local_get(b, RXL_TMP); w_local_get(b, RXL_AT); w_local_get(b, RXL_BASE); w_i32_sub(b); w_i32_store(b, 16);
            w_local_get(b, RXL_TMP); w_local_get(b, RXL_POS); w_local_get(b, RXL_BASE); w_i32_sub(b); w_i32_store(b, 20);
            for k in p.captures.len {
                let r = RXL_REGISTERS + 2 * k;
                w_local_get(b, RXL_TMP); w_local_get(b, r); w_local_get(b, RXL_BASE); w_i32_sub(b); w_i32_store(b, p.captures[k]);
                w_local_get(b, RXL_TMP);
                w_local_get(b, r + 1); w_local_get(b, RXL_BASE); w_i32_sub(b);
                if p.loose[k] { w_i32_const(b, -1); w_local_get(b, r + 1); w_select(b); }
                w_i32_store(b, p.captures[k] + 4);
            }
            w_local_get(b, RXL_TMP); w_return(b);
        }
    }
}

// (text, start) -> state of the first match, 0 without one, or -1 for rx_run.
fn rx_emit_matcher(wm: WasmModule&, rt: const RtPlan&, p: const RxProgram&, fidx: i64) {
    var places: i64[>..] = [];
    places.resize(p.labels, 0);
    var seen: i64 = 0;
    var table = false;
    for op in p.ops {
        if op.code == RO_LABEL { places[op.a] = seen; seen += 1; }
        if op.code == RO_STAR || op.code == RO_LAZY { places[op.c] = seen; places[op.c + 1] = seen + 1; seen += 2; }
        if op.code == RO_STAR || op.code == RO_LAZY || op.code == RO_PUSH { table = true; }
    }
    var order: bool[>..] = [];
    order.resize(p.labels, false);
    for op in p.ops {
        if op.code == RO_LABEL { order[op.a] = true; }
        if op.code == RO_JUMP && order[op.a] { table = true; }
    }
    let first = rx_first(p, p.root, rs_all());
    let start = p.nodes[if p.nodes[p.root].kind == RN_SEQ { p.nodes[p.root].first } else { p.root }];
    let once = p.sticky || start.kind == RN_BEGIN && !start.lines;

    var b: u8[>..] = [];
    w_local_get(b, RXL_TEXT); w_i32_const(b, 8); w_i32_add(b); w_local_tee(b, RXL_BASE);
    w_local_get(b, RXL_TEXT); w_i32_load(b, 0); w_i32_add(b); w_local_set(b, RXL_END);
    w_local_get(b, RXL_BASE); w_local_get(b, RXL_START); w_i32_add(b); w_local_set(b, RXL_AT);
    w_block(b, WT_VOID);
        w_local_get(b, RXL_START); w_local_get(b, RXL_TEXT); w_i32_load(b, 0); w_i32_gt_u(b); w_br_if(b, 0);
        if table { w_i32_const(b, RX_STEPS); w_local_set(b, RXL_STEPS); }
        w_loop(b, WT_VOID);
            if !rs_full(first) {
                w_block(b, WT_VOID); w_loop(b, WT_VOID);
                    w_local_get(b, RXL_AT); w_local_get(b, RXL_END); w_i32_eq(b);
                    w_br_if(b, if first.end { 1 } else { 3 });
                    w_local_get(b, RXL_AT); w_i32_load8_u(b, 0); w_local_set(b, RXL_C);
                    rx_member(b, RXL_C, first, false); w_br_if(b, 1);
                    if once { w_br(b, 3); }
                    else { w_local_get(b, RXL_AT); w_i32_const(b, 1); w_i32_add(b); w_local_set(b, RXL_AT); w_br(b, 0); }
                w_end(b); w_end(b);
            }
            w_local_get(b, RXL_AT); w_local_set(b, RXL_POS);
            for k in p.captures.len {
                if p.loose[k] { w_i32_const(b, 0); w_local_set(b, RXL_REGISTERS + 2 * k + 1); }
            }
            if table { w_i32_const(b, rt.rx_stack); w_local_set(b, RXL_SP); w_i32_const(b, 0); w_local_set(b, RXL_STATE); w_loop(b, WT_VOID); }
                w_block(b, WT_VOID);
                    for k in p.labels { w_block(b, WT_VOID); }
                    if table {
                        w_block(b, WT_VOID);
                            var targets: i64[>..] = [];
                            for k in p.labels { targets.push(k); }
                            w_local_get(b, RXL_STATE); w_br_table(b, targets[..], p.labels);
                        w_end(b);
                    }
                    rx_emit_ops(b, wm, rt, p, places[..], table);
                w_end(b);
            if table {
                w_local_get(b, RXL_SP); w_i32_const(b, rt.rx_stack); w_i32_ne(b);
                w_if(b, WT_VOID);
                    w_local_get(b, RXL_STEPS); w_i32_const(b, 1); w_i32_sub(b); w_local_tee(b, RXL_STEPS); w_i32_eqz(b);
                    w_if(b, WT_VOID); w_i32_const(b, -1); w_return(b); w_end(b);
                    w_local_get(b, RXL_SP); w_i32_const(b, 8); w_i32_sub(b); w_local_tee(b, RXL_SP); w_i32_load(b, 4); w_local_set(b, RXL_POS);
                    w_local_get(b, RXL_SP); w_i32_load(b, 0); w_local_set(b, RXL_STATE);
                    w_br(b, 1);
                w_end(b);
                w_end(b);
            }
            if !once {
                w_local_get(b, RXL_AT); w_local_get(b, RXL_END); w_i32_eq(b); w_br_if(b, 1);
                w_local_get(b, RXL_AT); w_i32_const(b, 1); w_i32_add(b); w_local_set(b, RXL_AT);
                w_br(b, 0);
            }
        w_end(b);
    w_end(b);
    w_i32_const(b, 0);
    wm_set_func_body(wm, fidx, RXL_REGISTERS - 2 + p.registers, 0, 0, b[..]);
}

fn rx_read(m: const Model&, pattern: i64, flags: i64, p: RxProgram&) -> bool {
    p.source.append(model_atom_bytes(m, pattern));
    for c in model_atom_bytes(m, flags) {
        if c == 'i' { p.folded = true; }
        else if c == 'm' { p.lines = true; }
        else if c == 's' { p.dots = true; }
        else if c == 'y' { p.sticky = true; }
        else if c == 'u' { p.unicode = true; }
        else if c == 'v' { return false; }
    }
    // Two characters outside ASCII match ASCII letters then.
    if p.unicode && p.folded || p.source.len > 2000 { return false; }
    p.root = rx_parse_either(p);
    if !p.ok || p.pos != p.source.len { return false; }
    rx_mark_loose(p, p.root, false);
    p.registers = 2 * p.captures.len;
    rx_gen(p, p.root, rs_all());
    rx_op(p, RxOp { code: RO_ACCEPT });
    if !p.ok { return false; }
    rx_plan_undo(p);
    return true;
}

// Give every RegExp literal a place for its compiled pattern.
fn rx_plan_literals(rt: RtPlan&, ir: const IrModule&) {
    for op in ir.ops {
        if op.code == IR_REGEX && rx_literal(rt, op.a, op.b) < 0 { rt.rx_literals.push(RxLiteral { pattern: op.a, flags: op.b }); }
    }
    rt.rx_programs = rt_align8(rt.data_end);
    rt.data_end = rt.rx_programs + RX_LITERAL_BYTES * rt.rx_literals.len;
}

fn rx_literal(rt: const RtPlan&, pattern: i64, flags: i64) -> i64 {
    for k in rt.rx_literals.len {
        if rt.rx_literals[k].pattern == pattern && rt.rx_literals[k].flags == flags { return k; }
    }
    return -1;
}

fn rx_emit_matchers(wm: WasmModule&, rt: RtPlan&, m: const Model&) {
    let i32s: u8[2] = [WT_I32, WT_I32];
    let ty = wm_add_type(wm, i32s[..], i32s[..1]);
    for k in rt.rx_literals.len {
        var p = RxProgram {};
        if !rx_read(m, rt.rx_literals[k].pattern, rt.rx_literals[k].flags, p) { continue; }
        if rt.rx_stack == 0 { rt.rx_stack = rt_align8(rt.data_end); rt.data_end = rt.rx_stack + RX_STACK_BYTES; }
        let fidx = wm_reserve_func(wm, ty);
        rt.rx_literals[k].fidx = fidx;
        rx_emit_matcher(wm, rt, p, fidx);
    }
}

// Call the matcher of a pattern. The result is -1 when rx_run has to match.
fn emit_rx_native(wm: WasmModule&, rt: const RtPlan&) {
    var b: u8[>..] = [];
    // 0 compiled pattern, 1 text, 2 start
    var fidxs: i64[>..] = [];
    var which: i64[>..] = [];
    for x in rt.rx_literals {
        if x.fidx >= 0 { which.push(fidxs.len); fidxs.push(x.fidx); } else { which.push(-1); }
    }
    if fidxs.len > 0 {
        let count = fidxs.len;
        w_block(b, WT_VOID);
            w_local_get(b, 1); w_call(b, rt.fn_ascii); w_i32_eqz(b); w_br_if(b, 0);
            for k in count { w_block(b, WT_VOID); }
                var targets: i64[>..] = [];
                targets.push(count);
                for x in which { targets.push(if x < 0 { count } else { x }); }
                w_local_get(b, 0); w_i32_load(b, RX_NATIVE); w_br_table(b, targets[..], count);
            for k in count {
                w_end(b);
                w_local_get(b, 1); w_local_get(b, 2); w_return_call(b, fidxs[k]);
            }
        w_end(b);
    }
    w_i32_const(b, -1);
    wm_set_func_body(wm, rt.fn_rx_native, 0, 0, 0, b[..]);
}

// (pattern, flags, number of the literal) -> RegExp. Its compiled pattern is
// kept, so only the first evaluation of a literal has to look for it.
fn emit_regex_literal(wm: WasmModule&, rt: RtPlan&, m: Model&) {
    var b: u8[>..] = [];
    // 3 place, 4 compiled pattern, 5 object, 6 value
    w_i32_const(b, rt.rx_programs); w_local_get(b, 2); w_i32_const(b, RX_LITERAL_BYTES); w_i32_mul(b); w_i32_add(b); w_local_tee(b, 3);
    w_i32_load(b, 0); w_local_tee(b, 4); w_i32_eqz(b);
    w_if(b, WT_VOID);
        w_local_get(b, 0); w_local_get(b, 1); w_call(b, rt.fn_regex_new); w_local_tee(b, 6);
        w_i32_wrap_i64(b); w_local_tee(b, 5); w_i32_load(b, 40); w_local_tee(b, 4);
        w_local_get(b, 2); w_i32_const(b, 1); w_i32_add(b); w_i32_store(b, RX_NATIVE);
        w_local_get(b, 3); w_local_get(b, 4); w_i32_store(b, 0);
        w_local_get(b, 3); w_local_get(b, 5); w_i32_load(b, 28); w_i32_store(b, 4);
        w_local_get(b, 6); w_return(b);
    w_end(b);
    // The same object as from regex_new, with its only property in place.
    w_i32_const(b, RX_OBJECT_BYTES + PROP_ENTRY_SIZE); w_call(b, rt.fn_alloc); w_local_tee(b, 5);
    w_i64_extend_i32_u(b); w_i64_const(b, TAG_OBJ); w_i64_or(b); w_local_set(b, 6);
    w_local_get(b, 5); w_i32_const(b, OK_REGEXP); w_i32_store(b, 0);
    w_local_get(b, 5); w_global_get(b, rt.g_regex_proto); w_i32_store(b, 4);
    w_local_get(b, 5); w_local_get(b, 5); w_i32_const(b, RX_OBJECT_BYTES); w_i32_add(b); w_i32_store(b, 8);
    w_local_get(b, 5); w_i64_const(b, 1 << 32 | 1); w_i64_store(b, 12);
    w_local_get(b, 5); w_local_get(b, 0); w_i32_wrap_i64(b); w_i32_store(b, 24);
    w_local_get(b, 5); w_local_get(b, 3); w_i32_load(b, 4); w_i32_store(b, 28);
    w_local_get(b, 5); w_local_get(b, 1); w_i32_wrap_i64(b); w_i32_store(b, 36);
    w_local_get(b, 5); w_local_get(b, 4); w_i32_store(b, 40);
    w_local_get(b, 5); w_global_get(b, rt.g_regex_ctor); w_i32_store(b, 44);
    w_local_get(b, 5); w_push_static_str(b, wm, rt, m, "lastIndex"); w_i64_store(b, RX_OBJECT_BYTES);
    w_local_get(b, 5); w_i64_const(b, PDF_WRITABLE); w_i64_store(b, RX_OBJECT_BYTES + PROP_FLAGS);
    w_local_get(b, 6);
    wm_set_func_body(wm, rt.fn_regex_literal, 3, 1, 0, b[..]);
}
