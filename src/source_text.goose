// Read-only source hints. These helpers inspect syntax only. They
// neither execute JavaScript nor decide whether to enter a compiled body.
import std;
import binary;
import model;
import ast;
import lexer;

// A literal expression has no reads, coercions or user callbacks. Keep
// evaluating the real argument list even when we can compile its text.
struct SourceInput {
    loop_names: i64[3] = [-1, -1, -1],
    loop_values: i64[3] = [-1, -1, -1],
    helpers: bool = false,
    offset: i64 = 0,
    replace_expr: i64 = -1,
    replacement: i64 = -1,
    name: i64 = -1,
    value: i64 = -1,
    caller: i64 = -1,
    call: i64 = -1,
}

// Predict .source only for a literal pattern. RegExp can be rebound
// and its prototype accessor replaced, so this always requires a guard.
fn ee_pattern_text(m: const Model&, a: const Ast&, obj: ExprNode, out: u8[>..]&) -> bool {
    if obj.kind == EXPR_REGEX {
        out.append(model_atom_bytes(m, obj.a));
        return true;
    }
    if (obj.kind != EXPR_NEW && obj.kind != EXPR_CALL) || obj.a < 0 { return false; }
    let ctor = a.exprs[obj.a];
    if ctor.kind != EXPR_IDENT || ctor.a != ATOM_REGEXP { return false; }
    var atom = ATOM_EMPTY;
    if obj.c > 0 {
        let id = a.ids[obj.b];
        if id < 0 || a.exprs[id].kind != EXPR_STR { return false; }
        atom = a.exprs[id].a;
    }
    let pattern = model_atom_bytes(m, atom);
    if pattern.len == 0 { out.append("(?:)"); return true; }
    var escaped = false;
    var in_class = false;
    var i: i64 = 0;
    while i < pattern.len {
        let ch = pattern[i];
        if lex_line_end(pattern, i) {
            if !escaped { out.push(92); }
            if ch == 10 { out.push(110); }
            else if ch == 13 { out.push(114); }
            else {
                if pattern[i + 2] == 0xa8 { out.append("u2028"); } else { out.append("u2029"); }
                i += 2;
            }
            escaped = false;
        } else {
            if !escaped {
                if ch == 91 { in_class = true; }
                if ch == 93 { in_class = false; }
                if ch == 47 && !in_class { out.push(92); }
            }
            escaped = !escaped && ch == 92;
            out.push(ch);
        }
        i += 1;
    }
    return true;
}

fn ee_input_value(a: const Ast&, input: SourceInput, name: i64) -> i64 {
    if input.name == name { return input.value; }
    if input.caller >= 0 {
        let f = a.funcs[input.caller];
        let call = a.exprs[input.call];
        for i in f.params_len {
            if input.offset + i >= call.c { break; }
            let param = a.pats[a.ids[f.params_start + i]];
            if param.kind == PAT_IDENT && param.a == name { return a.ids[call.b + input.offset + i]; }
        }
    }
    for i in input.loop_names.len {
        if input.loop_names[i] == name { return input.loop_values[i]; }
    }
    return -1;
}

// These are guesses about observable conversions. The program still
// performs ToPrimitive, invokes the tag or reads the real getter.
fn ee_function_text(m: const Model&, a: const Ast&, expr: ExprNode, out: u8[>..]&) -> bool {
    if expr.kind != EXPR_IDENT && expr.kind != EXPR_FUNC { return false; }
    for i in a.funcs.len {
        let fnc = a.funcs[i];
        if expr.kind == EXPR_FUNC && expr.a != i { continue; }
        if expr.kind == EXPR_IDENT && fnc.name_atom != expr.a { continue; }
        if fnc.source_start < 0 || fnc.source_end <= fnc.source_start || fnc.source_end > m.src.len { continue; }
        out.append(m.src[fnc.source_start..fnc.source_end]);
        return true;
    }
    return false;
}

fn ee_raw_template(m: const Model&, a: const Ast&, text: ExprNode) -> bool {
    if text.c < 0 || text.d < 0 { return false; }
    let tag = a.exprs[text.c];
    if tag.kind != EXPR_MEMBER || (tag.flags & (EF_COMPUTED | EF_PRIVATE)) != 0 || tag.a < 0 { return false; }
    let base = a.exprs[tag.a];
    return base.kind == EXPR_IDENT && base.a == ATOM_STRING && model_atom_bytes(m, tag.b) == "raw";
}

// Format numeric hints with JavaScript's fixed/scientific cutoffs.
// Their actual String conversion still runs before the text comparison.
fn ee_number_text(value: f64, out: u8[>..]&) {
    if value != value { out.append("NaN"); return; }
    if value == 0.0 { out.push(48); return; }
    var n = value;
    if n < 0.0 { out.push(45); n = -n; }
    if binary::bits_of_f64(n) == 0x7ff0000000000000 { out.append("Infinity"); return; }
    if n <= 9007199254740991.0 {
        let integer = n as i64;
        if integer as f64 == n { format(out, integer); return; }
    }
    var raw: u8[>..] = [];
    format(raw, n);
    var exp = raw.len;
    for i in raw.len { if raw[i] == 101 { exp = i; break; } }
    if exp == raw.len { out.append(raw[..]); return; }
    var power: i64 = 0;
    for i in raw.len - exp - 1 {
        let ch = raw[exp + 1 + i];
        if ch >= 48 && ch <= 57 { power = power * 10 + (ch as i64) - 48; }
    }
    if raw[exp + 1] == 45 { power = -power; }
    if power < -6 || power >= 21 {
        out.append(raw[..exp + 1]);
        if power >= 0 { out.push(43); }
        format(out, power);
        return;
    }
    if power < 0 {
        out.append("0.");
        for i in -power - 1 { out.push(48); }
    }
    var count: i64 = 0;
    for i in exp {
        if raw[i] == 46 { continue; }
        if power >= 0 && count == power + 1 { out.push(46); }
        out.push(raw[i]);
        count += 1;
    }
    while count < power + 1 { out.push(48); count += 1; }
}

// All bitwise operations use the low 32 bits of the truncated number.
// Decline large or non-finite inputs before converting to an integer.
fn ee_word_hint(value: f64) -> i64, bool {
    if !(value >= -9007199254740991.0 && value <= 9007199254740991.0) { return 0, false; }
    return (value as i64) as! i32, true;
}

// Predict numeric source text, keeping 1 + 2 distinct from "1" + 2.
// Never inspect a live object or call a conversion method here.
recursive fn ee_numeric_hint(m: const Model&, a: const Ast&, id: i64, depth: i64) -> f64, bool {
    if id < 0 || depth > 16 { return 0.0, false; }
    let e = a.exprs[id];
    if e.kind == EXPR_NUM { return e.num, true; }
    if e.kind == EXPR_UNARY && (e.op == UOP_NEG || e.op == UOP_PLUS || e.op == UOP_BITNOT) {
        var n: f64 = 0.0;
        var known = false;
        if e.a >= 0 && a.exprs[e.a].kind == EXPR_STR {
            let digits = model_atom_bytes(m, a.exprs[e.a].a);
            if digits.len == 0 || digits.len > 64 { return 0.0, false; }
            let value, ok = parse_flt(digits);
            n = value;
            known = ok;
        } else {
            let value, ok = ee_numeric_hint(m, a, e.a, depth + 1);
            n = value;
            known = ok;
        }
        if e.op == UOP_NEG { return -n, known; }
        if e.op == UOP_BITNOT {
            let word, ok = ee_word_hint(n);
            return (word ^ -1) as! f64, known && ok;
        }
        return n, known;
    }
    if e.kind == EXPR_CALL && e.a >= 0 && e.c == 1 {
        let method = a.exprs[e.a];
        if method.kind != EXPR_MEMBER || method.a < 0 || (method.flags & (EF_COMPUTED | EF_PRIVATE)) != 0 { return 0.0, false; }
        let base = a.exprs[method.a];
        if base.kind != EXPR_IDENT || base.a != ATOM_MATH { return 0.0, false; }
        let n, known = ee_numeric_hint(m, a, a.ids[e.b], depth + 1);
        if !known || !(n >= -9007199254740991.0 && n <= 9007199254740991.0) { return 0.0, false; }
        let integer = (n as i64) as! f64;
        let name = model_atom_bytes(m, method.b);
        if name == "floor" { return if n < integer { integer - 1.0 } else { integer }, true; }
        if name == "ceil" { return if n > integer { integer + 1.0 } else { integer }, true; }
        if name == "trunc" { return integer, true; }
        if name == "abs" { return if n < 0.0 { -n } else { n }, true; }
        return 0.0, false;
    }
    if e.kind != EXPR_BINARY || e.op < BOP_ADD || e.op > BOP_BXOR || e.op == BOP_EXP || e.op == BOP_MOD { return 0.0, false; }
    let lhs, left = ee_numeric_hint(m, a, e.a, depth + 1);
    if !left { return 0.0, false; }
    let rhs, right = ee_numeric_hint(m, a, e.b, depth + 1);
    if !right { return 0.0, false; }
    if e.op == BOP_ADD { return lhs + rhs, true; }
    if e.op == BOP_SUB { return lhs - rhs, true; }
    if e.op == BOP_MUL { return lhs * rhs, true; }
    if e.op == BOP_DIV { return lhs / rhs, true; }
    let x, x_ok = ee_word_hint(lhs);
    let y, y_ok = ee_word_hint(rhs);
    if !x_ok || !y_ok { return 0.0, false; }
    let shift = y & 31;
    if e.op == BOP_SHL { return ((x << shift) as! i32) as! f64, true; }
    if e.op == BOP_SAR { return (x >> shift) as! f64, true; }
    if e.op == BOP_SHR { return ((x & 0xffffffff) >> shift) as! f64, true; }
    if e.op == BOP_BAND { return (x & y) as! f64, true; }
    if e.op == BOP_BOR { return (x | y) as! f64, true; }
    if e.op == BOP_BXOR { return (x ^ y) as! f64, true; }
    return 0.0, false;
}

const SOURCE_TEXT_LIMIT: i64 = 1048576;

// Only suggest powers with small non-negative integer exponents.
// The call (including any replacement Math.pow) still runs normally.
fn ee_size_hint(m: const Model&, a: const Ast&, id: i64) -> f64, bool {
    if id < 0 { return 0.0, false; }
    let expr = a.exprs[id];
    var left: i64 = -1;
    var right: i64 = -1;
    if expr.kind == EXPR_BINARY && expr.op == BOP_EXP {
        left = expr.a; right = expr.b;
    } else if expr.kind == EXPR_CALL && expr.c == 2 && expr.a >= 0 {
        let prop = a.exprs[expr.a];
        if prop.kind != EXPR_MEMBER || prop.a < 0 || (prop.flags & (EF_COMPUTED | EF_PRIVATE)) != 0 ||
           model_atom_bytes(m, prop.b) != "pow" { return 0.0, false; }
        let base = a.exprs[prop.a];
        if base.kind != EXPR_IDENT || base.a != ATOM_MATH { return 0.0, false; }
        left = a.ids[expr.b]; right = a.ids[expr.b + 1];
    } else { return ee_numeric_hint(m, a, id, 0); }
    let x, lhs = ee_numeric_hint(m, a, left, 0);
    let y, rhs = ee_numeric_hint(m, a, right, 0);
    if !lhs || !rhs || !(y >= 0.0 && y <= 64.0) || (y as i64) as! f64 != y { return 0.0, false; }
    var n: f64 = 1.0;
    for i in y as i64 { n *= x; }
    return n, true;
}

fn ee_clamp_index(index: i64, size: i64) -> i64 {
    if index < 0 { return 0; }
    return if index > size { size } else { index };
}

// Trim only the receiver of this call, preserving any preceding
// template or concatenation text in the same output buffer.
fn ee_trim_hint(method: const u8[:], start: i64, out: u8[>..]&) -> bool {
    var first = start;
    var last = start;
    var pos = start;
    while pos < out.len {
        let cp, width = lex_scalar(out[..], pos);
        if cp < 0 { return false; }
        let space = (cp >= 9 && cp <= 13) || cp == 32 || cp == 0x2028 || cp == 0x2029 || lex_space_separator(cp);
        if !space { last = pos + width; }
        else if pos == first { first += width; }
        pos += width;
    }
    if method == "trimStart" || method == "trimLeft" { last = out.len; }
    if method == "trimEnd" || method == "trimRight" { first = start; }
    let count = if last > first { last - first } else { 0 };
    if first != start {
        for i in count { out[start + i] = out[first + i]; }
    }
    out.resize(start + count, 0);
    return true;
}

// Source offsets are bytes, while JavaScript string indexes are UTF-16
// code units. A slice can retain just one half of a surrogate pair.
fn ee_slice_hint(method: const u8[:], m: const Model&, a: const Ast&, call: ExprNode, start: i64, path: SourcePath&, out: u8[>..]&) -> bool {
    if call.c > 2 || out.len > SOURCE_TEXT_LIMIT { return false; }
    var limits: i64[2] = [0, SOURCE_TEXT_LIMIT];
    for i in call.c {
        let n, known = ee_size_hint(m, a, a.ids[call.b + i]);
        if !known || !(n >= -2147483648.0 && n <= 2147483647.0) { return false; }
        limits[i] = n as i64;
    }
    let bytes = out.len - start;
    if method == "repeat" {
        if limits[0] < 0 { return false; }
        if limits[0] == 0 { out.resize(start, 0); return true; }
        if bytes == 0 { return true; }
        let size = limits[0] * bytes;
        if size > SOURCE_TEXT_LIMIT - start {
            if size > path.repeat_budget { return false; }
            path.repeat_budget -= size;
            path.text_limit += size;
        }
        if bytes == 1 {
            let fill = out[start];
            out.resize(start + size, fill);
            return true;
        }
        var copy: u8[>..] = [];
        copy.append(out[start..]);
        for i in limits[0] - 1 { out.append(copy[..]); }
        return true;
    }
    var size: i64 = 0;
    var pos = start;
    while pos < out.len {
        let cp, width = lex_scalar(out[..], pos);
        if cp < 0 { return false; }
        size += if cp > 65535 { 2 } else { 1 };
        pos += width;
    }
    var from = limits[0];
    var end = limits[1];
    if from < 0 && method != "substring" { from += size; }
    from = ee_clamp_index(from, size);
    if method == "substr" { end += from; }
    if method == "slice" && end < 0 { end += size; }
    end = ee_clamp_index(end, size);
    if method == "substring" && end < from { let tmp = end; end = from; from = tmp; }
    if end <= from { out.resize(start, 0); return true; }
    var sliced: u8[>..] = [];
    pos = start;
    var offset: i64 = 0;
    while pos < out.len && offset < end {
        let cp, width = lex_scalar(out[..], pos);
        if cp > 65535 {
            if offset >= from && offset + 1 == end { lex_push_utf8(sliced, 0xd800 + ((cp - 65536) >> 10)); }
            else if offset + 1 == from { lex_push_utf8(sliced, 0xdc00 + (cp & 1023)); }
            else if offset >= from { lex_push_utf8(sliced, cp); }
            offset += 2;
        } else {
            if offset >= from { lex_push_utf8(sliced, cp); }
            offset += 1;
        }
        pos += width;
    }
    out.resize(start, 0);
    out.append(sliced[..]);
    return true;
}

// Build the same quoted source as JSON.stringify for string literals.
// There is no object traversal or invocation of toJSON during preparation.
fn ee_quoted_hint(bytes: const u8[:], out: u8[>..]&) -> bool {
    let digits = "0123456789abcdef";
    let escapes = "btn fr"; // U+0008..U+000D except vertical tab.
    var pos: i64 = 0;
    out.push(34);
    while pos < bytes.len {
        let cp, width = lex_scalar(bytes, pos);
        if cp < 0 || out.len > SOURCE_TEXT_LIMIT { return false; }
        if cp == 34 || cp == 92 {
            out.push(92);
            out.push(cp as! u8);
        } else if cp == 8 || cp == 9 || cp == 10 || cp == 12 || cp == 13 {
            out.push(92);
            out.push(escapes[cp - 8]);
        } else if cp < 32 || (cp >= 0xd800 && cp <= 0xdfff) {
            out.push(92);
            out.push(117);
            for j in 4 { out.push(digits[(cp >> (12 - j * 4)) & 15]); }
        } else { out.append(bytes[pos..pos + width]); }
        pos += width;
    }
    out.push(34);
    return true;
}

// Only data already present in the syntax supplies candidates. The
// runtime still performs all iteration and property reads.
fn ee_array_text(m: const Model&, a: const Ast&, array: ExprNode, call: ExprNode, json: bool, out: u8[>..]&) -> bool {
    if call.c > 1 { return false; }
    var length = array.b;
    if array.kind != EXPR_ARRAY {
        if json || (array.kind != EXPR_CALL && array.kind != EXPR_NEW) || array.a < 0 || array.c != 1 { return false; }
        let ctor = a.exprs[array.a];
        let count = a.exprs[a.ids[array.b]];
        if ctor.kind != EXPR_IDENT || ctor.a != ATOM_ARRAY || count.kind != EXPR_NUM ||
           !(count.num >= 0.0 && count.num <= 65536.0) { return false; }
        length = count.num as i64;
    }
    var separator: u8[>..] = [];
    if !json && call.c == 1 {
        let sep = a.exprs[a.ids[call.b]];
        if sep.kind != EXPR_STR { return false; }
        if model_atom_bytes(m, sep.a).len > SOURCE_TEXT_LIMIT { return false; }
        separator.append(model_atom_bytes(m, sep.a));
    } else { separator.push(44); }
    if json { out.push(91); }
    for i in length {
        if out.len > SOURCE_TEXT_LIMIT { return false; }
        if i > 0 { out.append(separator[..]); }
        if array.kind != EXPR_ARRAY { continue; }
        let item = a.ids[array.a + i];
        if item < 0 || a.exprs[item].kind == EXPR_NULL ||
           (a.exprs[item].kind == EXPR_IDENT && a.exprs[item].a == ATOM_UNDEFINED) {
            if json { out.append("null"); }
            continue;
        }
        let e = a.exprs[item];
        if json && e.kind == EXPR_STR {
            if !ee_quoted_hint(model_atom_bytes(m, e.a), out) { return false; }
            continue;
        }
        if json && e.kind != EXPR_NUM && e.kind != EXPR_BOOL { return false; }
        if !ee_primitive_text(m, e, out) { return false; }
    }
    if json { out.push(93); }
    return true;
}

fn ee_primitive_text(m: const Model&, e: ExprNode, out: u8[>..]&) -> bool {
    if e.kind == EXPR_IDENT && (e.a == ATOM_UNDEFINED || e.a == ATOM_NAN || e.a == ATOM_INFINITY) {
        out.append(model_atom_bytes(m, e.a));
        return true;
    }
    if e.kind == EXPR_UNARY && e.op == UOP_VOID { out.append("undefined"); return true; }
    if e.kind == EXPR_STR { out.append(model_atom_bytes(m, e.a)); return true; }
    if e.kind == EXPR_NULL { out.append("null"); return true; }
    if e.kind == EXPR_BOOL {
        if e.a == 0 { out.append("false"); } else { out.append("true"); }
        return true;
    }
    if e.kind == EXPR_NUM { ee_number_text(e.num, out); return true; }
    if e.kind == EXPR_BIGINT {
        let digits = model_atom_bytes(m, e.a);
        for ch in digits { if ch < 48 || ch > 57 { return false; } }
        out.append(digits);
        return true;
    }
    return false;
}

recursive fn ee_literal_text(m: const Model&, a: const Ast&, eid: i64, input: SourceInput, out: u8[>..]&) -> bool {
    if eid < 0 { return false; }
    if eid == input.replace_expr {
        return ee_literal_text(m, a, input.replacement, SourceInput {}, out);
    }
    let text = a.exprs[eid];
    if text.kind == EXPR_MEMBER && (text.flags & (EF_COMPUTED | EF_PRIVATE)) == 0 && text.a >= 0 {
        let base = a.exprs[text.a];
        let value = if base.kind == EXPR_IDENT { ee_input_value(a, input, base.a) } else { -1 };
        if input.helpers || value >= 0 {
            let obj = if value >= 0 { a.exprs[value] } else { base };
            if model_atom_bytes(m, text.b) == "source" && ee_pattern_text(m, a, obj, out) { return true; }
            if text.b == ATOM_NAME && obj.kind == EXPR_IDENT && value >= 0 {
                out.append(model_atom_bytes(m, obj.a));
                return true;
            }
        }
    }
    // Only speculate on String conversions for guarded candidates.
    // The global can be replaced, even with literal arguments.
    if text.kind == EXPR_CALL && text.a >= 0 && text.c == 1 {
        let ctor = a.exprs[text.a];
        if ctor.kind == EXPR_IDENT && ctor.a == ATOM_STRING {
            let item = a.exprs[a.ids[text.b]];
            let value = if item.kind == EXPR_IDENT { ee_input_value(a, input, item.a) } else { -1 };
            if value >= 0 { return ee_primitive_text(m, a.exprs[value], out); }
            if input.helpers && ee_primitive_text(m, item, out) { return true; }
        }
    }
    // One return expression can supply a candidate. It is never a
    // substitute for calling the helper, which may have side effects.
    if input.helpers && text.kind == EXPR_CALL && text.a >= 0 {
        let callee = a.exprs[text.a];
        if callee.kind == EXPR_MEMBER && (callee.flags & (EF_COMPUTED | EF_PRIVATE)) == 0 &&
           callee.b == ATOM_TO_STRING && callee.a >= 0 && text.c == 0 {
            return ee_function_text(m, a, a.exprs[callee.a], out);
        }
        if callee.kind == EXPR_MEMBER { return ee_code_units(m, a, text, out); }
        if callee.kind != EXPR_IDENT && callee.kind != EXPR_FUNC { return false; }
        for i in a.funcs.len {
            if callee.kind == EXPR_IDENT && callee.a != a.funcs[i].name_atom { continue; }
            if callee.kind == EXPR_FUNC && callee.a != i { continue; }
            let value = ee_result_expr(a, i);
            if value < 0 { continue; }
            var helper = input;
            helper.caller = i;
            helper.call = eid;
            helper.offset = 0;
            helper.helpers = false;
            return ee_literal_text(m, a, value, helper, out);
        }
        return false;
    }
    if text.kind == EXPR_MEMBER && (text.flags & (EF_COMPUTED | EF_PRIVATE)) == 0 &&
       input.value >= 0 && a.exprs[text.a].kind == EXPR_IDENT && a.exprs[text.a].a == input.name {
        let obj = a.exprs[input.value];
        if obj.kind != EXPR_OBJECT { return false; }
        for i in obj.b {
            let item = a.props[obj.a + i];
            if item.kind == PROP_DATA && item.key_atom == text.b && (item.flags & PF_COMPUTED) == 0 {
                return ee_literal_text(m, a, item.val_expr, SourceInput {}, out);
            }
        }
        return false;
    }
    if text.kind == EXPR_IDENT {
        let value = ee_input_value(a, input, text.a);
        if value < 0 {
            return input.helpers && ee_function_text(m, a, text, out);
        }
        // A substituted binding is always guarded. Numeric hints must
        // never turn a bare non-string eval argument into a script.
        if ee_primitive_text(m, a.exprs[value], out) { return true; }
        let number, known = ee_numeric_hint(m, a, value, 0);
        if known { ee_number_text(number, out); return true; }
        // An argument is evaluated in the calling scope. Only the
        // forwarding substitution retains its caller's parameters.
        var actual = input;
        if input.name != text.a { actual.caller = -1; }
        actual.name = -1;
        actual.loop_names = [-1, -1, -1];
        if input.caller >= 0 || input.name == text.a {
            actual.loop_names = input.loop_names;
        }
        return ee_literal_text(m, a, value, actual, out);
    }
    if text.kind == EXPR_STR {
        out.append(model_atom_bytes(m, text.a));
        return true;
    }
    if text.kind == EXPR_TEMPLATE && (text.c < 0 || (input.helpers && ee_raw_template(m, a, text))) {
        for i in text.b {
            if (i & 1) == 0 {
                let index = if text.c < 0 { text.a + i } else { text.d + i / 2 };
                out.append(model_atom_bytes(m, a.ids[index]));
            }
            else if !ee_literal_text(m, a, a.ids[text.a + i], input, out) { return false; }
        }
        return true;
    }
    if text.kind == EXPR_BINARY && text.op == BOP_ADD {
        return ee_literal_text(m, a, text.a, input, out) && ee_literal_text(m, a, text.b, input, out);
    }
    return false;
}

// A final function expression provides a hint about the constructor
// reached through an evaluated value, including in a different realm.
fn ee_result_expr(a: const Ast&, fid: i64) -> i64 {
    let f = a.funcs[fid];
    if f.body_expr >= 0 { return f.body_expr; }
    if f.body_stmt < 0 { return -1; }
    let body = a.stmts[f.body_stmt];
    if body.kind != STMT_BLOCK || body.b <= 0 { return -1; }
    let last = a.stmts[a.ids[body.a + body.b - 1]];
    let expected = if (f.flags & FN_EVAL) != 0 { STMT_EXPR } else { STMT_RETURN };
    return if last.kind == expected { last.a } else { -1 };
}

fn ee_result_function(a: const Ast&, fid: i64) -> i64 {
    if fid < 0 { return -1; }
    let eid = ee_result_expr(a, fid);
    if eid < 0 { return -1; }
    var value = a.exprs[eid];
    if value.kind == EXPR_SEQ && value.b > 0 { value = a.exprs[a.ids[value.a + value.b - 1]]; }
    return if value.kind == EXPR_FUNC { value.a } else { -1 };
}

// A syntactic alias is a hint only. The Wasm guard still requires
// identity with the original intrinsic, even after reassignment.
// Computed property names are hints only. In particular neither the
// String constructor nor a property lookup can be folded away.
fn ee_code_units(m: const Model&, a: const Ast&, e: ExprNode, out: u8[>..]&) -> bool {
    if e.kind != EXPR_CALL || e.a < 0 || e.c > 256 { return false; }
    let method = a.exprs[e.a];
    if method.kind != EXPR_MEMBER || method.a < 0 || (method.flags & (EF_COMPUTED | EF_PRIVATE)) != 0 { return false; }
    let name = model_atom_bytes(m, method.b);
    if name != "fromCharCode" && name != "fromCodePoint" { return false; }
    let base = a.exprs[method.a];
    if base.kind != EXPR_IDENT || base.a != ATOM_STRING { return false; }
    for i in e.c {
        let n, known = ee_numeric_hint(m, a, a.ids[e.b + i], 0);
        let code, ok = ee_word_hint(n);
        if !known || !ok { return false; }
        if name == "fromCodePoint" {
            if n < 0.0 || n > 0x10ffff as f64 || code as! f64 != n { return false; }
            lex_push_utf8(out, code);
        } else {
            lex_push_utf8(out, code & 65535);
        }
    }
    return true;
}

fn ee_table_entry(a: const Ast&, id: i64, key: i64, computed: bool) -> i64 {
    if id < 0 || key < 0 { return -1; }
    let table = a.exprs[id];
    var name = key;
    if computed {
        let e = a.exprs[key];
        if e.kind == EXPR_NUM && table.kind == EXPR_ARRAY && e.num >= 0.0 && e.num < table.b as f64 {
            let index = e.num as i64;
            return if index as f64 == e.num { a.ids[table.a + index] } else { -1 };
        }
        if e.kind != EXPR_STR { return -1; }
        name = e.a;
    }
    if table.kind != EXPR_OBJECT { return -1; }
    for i in table.b {
        let prop = a.props[table.a + table.b - 1 - i];
        if prop.kind == PROP_DATA && (prop.flags & PF_COMPUTED) == 0 && prop.key_atom == name { return prop.val_expr; }
    }
    return -1;
}

fn ee_member_target(m: const Model&, a: const Ast&, target: ExprNode) -> i64 {
    if target.kind != EXPR_MEMBER || (target.flags & EF_PRIVATE) != 0 { return 0; }
    var name = target.b;
    if (target.flags & EF_COMPUTED) != 0 {
        if name < 0 { return 0; }
        if a.exprs[name].kind == EXPR_STR { name = a.exprs[name].a; }
        else {
            var key: u8[>..] = [];
            if !ee_code_units(m, a, a.exprs[name], key) && !ee_literal_text(m, a, name, SourceInput {}, key) { return 0; }
            if key[..] == "eval" { name = ATOM_EVAL; }
            else if key[..] == "Function" { name = ATOM_FUNCTION; }
            else if key[..] == "constructor" { name = ATOM_CONSTRUCTOR; }
            else if key[..] == "evaluate" { return SOURCE_SHADOW; }
            else if key[..] == "evalScript" { return SOURCE_SCRIPT; }
            else { return 0; }
        }
    }
    if name == ATOM_EVAL { return SOURCE_INDIRECT; }
    if name == ATOM_FUNCTION { return SOURCE_FUNCTION; }
    if model_atom_bytes(m, name) == "evaluate" { return SOURCE_SHADOW; }
    if model_atom_bytes(m, name) == "evalScript" { return SOURCE_SCRIPT; }
    if name != ATOM_CONSTRUCTOR || target.a < 0 { return 0; }
    // A reference to the prototype may have been stored separately.
    // Follow syntax only, leaving the actual property access and the
    // constructor identity check at the original call site.
    var exemplar = a.exprs[target.a];
    var fid: i64 = -1;
    for step in 8 {
        if exemplar.kind == EXPR_FUNC { fid = exemplar.a; break; }
        if exemplar.kind == EXPR_CALL {
            if exemplar.c == 1 && exemplar.a >= 0 {
                let helper = a.exprs[exemplar.a];
                if helper.kind == EXPR_MEMBER && (helper.flags & (EF_COMPUTED | EF_PRIVATE)) == 0 &&
                   model_atom_bytes(m, helper.b) == "getPrototypeOf" {
                    exemplar = a.exprs[a.ids[exemplar.b]];
                    continue;
                }
            }
            if exemplar.source_count == 1 && !source_constructor(exemplar.source_kind) {
                fid = ee_result_function(a, a.prepared[exemplar.source_first].fid);
            }
            break;
        }
        if exemplar.kind != EXPR_IDENT { break; }
        for i in a.funcs.len {
            let f = a.funcs[i];
            if f.name_atom == exemplar.a && (f.flags & (FN_METHOD | FN_EXPR | FN_GLOBAL_SOURCE)) == 0 {
                fid = i;
                break;
            }
        }
        if fid >= 0 { break; }
        var init: i64 = -1;
        for decl in a.var_decls {
            if decl.pat < 0 || decl.init < 0 { continue; }
            let pat = a.pats[decl.pat];
            if pat.kind == PAT_IDENT && pat.a == exemplar.a { init = decl.init; break; }
        }
        if init < 0 { break; }
        exemplar = a.exprs[init];
    }
    if fid >= 0 {
        let flags = a.funcs[fid].flags;
        if (flags & FN_GEN) != 0 {
            return if (flags & FN_ASYNC) != 0 { SOURCE_ASYNC_GENERATOR } else { SOURCE_GENERATOR };
        }
        if (flags & FN_ASYNC) != 0 { return SOURCE_ASYNC; }
    }
    return SOURCE_FUNCTION;
}

fn ee_function_name(a: const Ast&, fid: i64, returned_by: i64) -> i64 {
    let f = a.funcs[fid];
    if returned_by < 0 && f.name_atom >= 0 { return f.name_atom; }
    for decl in a.var_decls {
        if decl.init < 0 || decl.pat < 0 { continue; }
        let value = a.exprs[decl.init];
        let matches = if returned_by >= 0 { decl.init == returned_by } else { value.kind == EXPR_FUNC && value.a == fid };
        if matches && a.pats[decl.pat].kind == PAT_IDENT { return a.pats[decl.pat].a; }
    }
    return -1;
}

fn ee_parameter(a: const Ast&, fid: i64, name: i64) -> i64 {
    let f = a.funcs[fid];
    for i in f.params_len {
        let pat = a.pats[a.ids[f.params_start + i]];
        if pat.kind == PAT_IDENT && pat.a == name { return i; }
    }
    return -1;
}

// A literal prefix plus an update of a literal-initialized counter can
// describe a finite parameter list. This is a per-candidate prediction,
// never a substitution for calling the real conversion methods.
struct ParameterCounter {
    enabled: bool = false,
    name: i64 = -1,
    value: f64 = 0.0,
}

fn ee_numbered_parameter(m: const Model&, a: const Ast&, result: i64, counter: ParameterCounter&, out: u8[>..]&) -> bool {
    if result < 0 { return false; }
    let add = a.exprs[result];
    if add.kind != EXPR_BINARY || add.op != BOP_ADD { return false; }
    let prefix = a.exprs[add.a];
    let update = a.exprs[add.b];
    if prefix.kind != EXPR_STR || update.kind != EXPR_UPDATE { return false; }
    let target = a.exprs[update.a];
    if target.kind != EXPR_IDENT { return false; }
    if counter.name < 0 {
        for decl in a.var_decls {
            if decl.pat < 0 || decl.init < 0 { continue; }
            let pat = a.pats[decl.pat];
            let init = a.exprs[decl.init];
            if pat.kind == PAT_IDENT && pat.a == target.a && init.kind == EXPR_NUM {
                counter.name = target.a;
                counter.value = init.num;
                break;
            }
        }
    }
    if counter.name != target.a { return false; }
    let before = counter.value;
    counter.value += if update.op == 0 { 1.0 } else { -1.0 };
    out.append(model_atom_bytes(m, prefix.a));
    ee_number_text(if (update.flags & EF_PREFIX) != 0 { counter.value } else { before }, out);
    return true;
}

// Guess only text which is present in the input. Observable ToString
// runs on the real arguments before comparing these candidates. A
// replacement method, getter or exception always keeps its effects.
fn ee_constructor_text(m: const Model&, a: const Ast&, eid: i64, out: u8[>..]&) -> bool {
    var counter = ParameterCounter {};
    return ee_coercion_text(m, a, eid, counter, 0, out);
}

recursive fn ee_coercion_text(m: const Model&, a: const Ast&, eid: i64, counter: ParameterCounter&, depth: i64, out: u8[>..]&) -> bool {
    if eid < 0 || depth > 32 { return false; }
    var e = a.exprs[eid];
    if counter.enabled && e.kind == EXPR_BINARY && e.op == BOP_ADD {
        return ee_coercion_text(m, a, e.a, counter, depth + 1, out) &&
               ee_coercion_text(m, a, e.b, counter, depth + 1, out);
    }
    if e.kind == EXPR_IDENT {
        let name = e.a;
        if name == ATOM_UNDEFINED { out.append("undefined"); return true; }
        for decl in a.var_decls {
            if decl.pat < 0 { continue; }
            let pat = a.pats[decl.pat];
            if pat.kind != PAT_IDENT || pat.a != name { continue; }
            if decl.init < 0 { out.append("undefined"); return true; }
            e = a.exprs[decl.init];
            break;
        }
    }
    // A boxed primitive can retain the literal value. The guard still
    // observes shadowing, overridden conversion and argument effects.
    if (e.kind == EXPR_CALL || e.kind == EXPR_NEW) && e.c == 1 && e.a >= 0 {
        let ctor = a.exprs[e.a];
        if ctor.kind == EXPR_IDENT && (ctor.a == ATOM_OBJECT || ctor.a == ATOM_STRING) {
            let value = a.exprs[a.ids[e.b]];
            if value.kind == EXPR_STR || value.kind == EXPR_BOOL || value.kind == EXPR_NUM { e = value; }
        }
    }
    if ee_primitive_text(m, e, out) { return true; }
    if e.kind == EXPR_ARRAY && e.b == 0 { return true; }
    if e.kind != EXPR_OBJECT { return false; }
    for i in e.b {
        let p = a.props[e.a + i];
        if p.key_atom != ATOM_TO_STRING || (p.flags & PF_COMPUTED) != 0 { continue; }
        var fid: i64 = -1;
        if p.kind == PROP_METHOD { fid = p.val_expr; }
        if p.kind == PROP_DATA && p.val_expr >= 0 && a.exprs[p.val_expr].kind == EXPR_FUNC { fid = a.exprs[p.val_expr].a; }
        if fid < 0 { return false; }
        let fn_node = a.funcs[fid];
        var result = fn_node.body_expr;
        if fn_node.body_stmt >= 0 {
            let body = a.stmts[fn_node.body_stmt];
            if body.b <= 0 { return false; }
            let last = a.stmts[a.ids[body.a + body.b - 1]];
            if last.kind != STMT_RETURN { return false; }
            result = last.a;
        }
        if counter.enabled && ee_numbered_parameter(m, a, result, counter, out) { return true; }
        return ee_literal_text(m, a, result, SourceInput {}, out);
    }
    out.append("[object Object]");
    return true;
}

// Recognize literal alternatives passed through an array iteration.
// The array can be mutated, so every path still checks the final text.
fn ee_source_list(a: const Ast&, list: i64) -> i64 {
    if list < 0 { return -1; }
    let array = a.exprs[list];
    if array.kind == EXPR_IDENT {
        for decl in a.var_decls {
            if decl.init < 0 || decl.pat < 0 { continue; }
            let pat = a.pats[decl.pat];
            if pat.kind == PAT_IDENT && pat.a == array.a && a.exprs[decl.init].kind == EXPR_ARRAY {
                return decl.init;
            }
        }
    }
    return if array.kind == EXPR_ARRAY { list } else { -1 };
}

// Only expand literal lists referenced in a string expression. Reuse
// the same choice at repeated references, and bound the whole product
// before compiling any variants to avoid exponential code growth.
recursive fn ee_loop_reference(a: const Ast&, id: i64, name: i64) -> bool {
    if id < 0 { return false; }
    let e = a.exprs[id];
    if e.kind == EXPR_IDENT { return e.a == name; }
    if e.kind == EXPR_MEMBER && e.a >= 0 { return ee_loop_reference(a, e.a, name); }
    if e.kind == EXPR_CALL {
        for i in e.c { if ee_loop_reference(a, a.ids[e.b + i], name) { return true; } }
    }
    if e.kind == EXPR_BINARY && e.op == BOP_ADD {
        return ee_loop_reference(a, e.a, name) || ee_loop_reference(a, e.b, name);
    }
    if e.kind == EXPR_TEMPLATE && e.c < 0 {
        for i in e.b {
            if (i & 1) != 0 && ee_loop_reference(a, a.ids[e.a + i], name) { return true; }
        }
    }
    return false;
}
