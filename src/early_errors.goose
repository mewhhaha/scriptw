// ECMAScript static semantics / early error validation pass.
import std;
import model;
import ast;
import unicode_data;
import lexer;
import parser;

struct EeDecl {
    atom: i64 = -1,
    is_lex: bool = false,
    is_const: bool = false,
    is_param: bool = false,
    sloppy_block_fn: bool = false,
    pos: i64 = 0,
}

struct EeLabel {
    atom: i64 = -1,
    is_loop: bool = false,
}

struct EeCtx {
    owner: i64 = -1,
    strict: bool = false,
    in_func: bool = false,
    allow_new_target: bool = false,
    loop_depth: i64 = 0,
    switch_depth: i64 = 0,
    allow_super_call: bool = false,
    allow_super_property: bool = false,
    forbid_arguments: bool = false,
    in_generator: bool = false,
    allow_await: bool = false,
    in_params: bool = false,
    label_base: i64 = 0,
    var_scope: i64 = 0,
}

struct SourceSite {
    depth: i64 = 0,
    decl_start: i64 = 0,
    decl_end: i64 = 0,
    targets: i64 = 0,
    adapter: i64 = 0,
    caller: i64 = -1,
    returned_by: i64 = -1, // outer prepared call returning this function
    literals_only: bool = false,
    eid: i64 = -1,
    kind: i64 = 0,
    context: EeCtx = EeCtx {},
    first: i64 = 0,
    count: i64 = 0,
}

struct SourceValue {
    expr: i64 = -1,
    next: i64 = -1,
}

struct SourceParam {
    fid: i64 = -1,
    slot: i64 = -1,
    next: i64 = -1,
}

root struct EeChecker {
    enclosing: i64[>..] = [],
    param_heads: i64[>..] = [],
    source_params: SourceParam[>..] = [],
    call_heads: i64[>..] = [],
    source_heads: i64[>..] = [],
    source_values: SourceValue[>..] = [],
    source_loops: i64[>..] = [],
    eval_member: bool = false,
    aliases: i64[>..] = [],
    literals_only: bool = false,
    sites: SourceSite[>..] = [],
    site_private: i64[>..] = [],
    lexical_functions: i64[>..] = [],
    branch_functions: i64[>..] = [],
    top_level_await: bool = false,
    in_static_block: bool = false,
    unicode_keys: u8[>..] = [],
    decls: EeDecl[>..<] = [],
    labels: EeLabel[>..<] = [],
    private_props: i64[>..] = [],
    private_seen: i64[>..] = [],
}

fn ee_is_restricted_strict_ident(atom: i64) -> bool {
    return atom == ATOM_EVAL || atom == ATOM_ARGUMENTS;
}

fn ee_strict_reserved(name: const u8[:]) -> bool {
    return name == "implements" || name == "interface" || name == "package" || name == "private" ||
        name == "protected" || name == "public" || name == "static" || name == "yield" || name == "let";
}

// Property names may spell keywords. Once a key doubles as a reference
// or binding, check the decoded name under the enclosing grammar.
fn ee_identifier(m: Model&, atom: i64, pos: i64, ctx: EeCtx, module_code: bool) {
    let name = model_atom_bytes(m, atom);
    let kw = lex_keyword_kind(name);
    let reserved = kw != TK_IDENT && kw != TK_KW_LET && kw != TK_KW_AWAIT && kw != TK_KW_YIELD;
    if reserved || name == "enum" || (ctx.strict && ee_strict_reserved(name)) ||
       (kw == TK_KW_YIELD && ctx.in_generator) || (kw == TK_KW_AWAIT && (module_code || ctx.allow_await)) {
        model_error(m, DIAG_EARLY, pos, "reserved word used as identifier");
    }
}

fn ee_check_scope_decl(ec: EeChecker&, m: Model&, scope_mark: i64, atom: i64, is_lex: bool, is_const: bool, is_param: bool, strict: bool, pos: i64, sloppy_block_fn: bool) {
    if ec.in_static_block && atom >= 0 && model_atom_bytes(m, atom) == "await" {
        model_error(m, DIAG_EARLY, pos, "await binding in class static block");
    }
    // Arrow, method and non-simple parameter lists require unique names
    // even in sloppy code. Their binding restrictions use the function
    // context in ee_check_pat_exprs, independently of uniqueness.
    if !is_param && strict && atom >= 0 && ee_strict_reserved(model_atom_bytes(m, atom)) {
        model_error(m, DIAG_EARLY, pos, "reserved binding name in strict mode");
        return;
    }
    if !is_param && strict && ee_is_restricted_strict_ident(atom) {
        model_error(m, DIAG_EARLY, pos, "cannot bind 'eval' or 'arguments' in strict mode");
        return;
    }
    var i = scope_mark;
    while i < ec.decls.len {
        let d = ec.decls[i];
        if d.atom == atom {
            // Annex B permits duplicate ordinary functions in sloppy blocks.
            if sloppy_block_fn && d.sloppy_block_fn { return; }
            if is_lex || d.is_lex {
                model_error(m, DIAG_EARLY, pos, "duplicate lexical declaration in same scope");
                return;
            }
            if is_param && d.is_param && strict {
                model_error(m, DIAG_EARLY, pos, "duplicate parameter name not allowed in this context");
                return;
            }
        }
        i += 1;
    }
    ec.decls.push(EeDecl { atom: atom, is_lex: is_lex, is_const: is_const, is_param: is_param, sloppy_block_fn: sloppy_block_fn, pos: pos });
}

recursive fn ee_collect_pat_decls(ec: EeChecker&, m: Model&, a: const Ast&, pid: i64, scope_mark: i64, is_lex: bool, is_const: bool, is_param: bool, strict: bool) {
    if pid < 0 { return; }
    let p = a.pats[pid];
    if p.kind == PAT_IDENT {
        ee_check_scope_decl(ec, m, scope_mark, p.a, is_lex, is_const, is_param, strict, p.pos, false);
    } else if p.kind == PAT_ASSIGN {
        ee_collect_pat_decls(ec, m, a, p.a, scope_mark, is_lex, is_const, is_param, strict);
    } else if p.kind == PAT_REST {
        ee_collect_pat_decls(ec, m, a, p.a, scope_mark, is_lex, is_const, is_param, strict);
    } else if p.kind == PAT_ARRAY {
        for i in p.b {
            ee_collect_pat_decls(ec, m, a, a.ids[p.a + i], scope_mark, is_lex, is_const, is_param, strict);
        }
    } else if p.kind == PAT_OBJECT {
        for i in p.b {
            ee_collect_pat_decls(ec, m, a, a.pat_props[p.a + i].pat, scope_mark, is_lex, is_const, is_param, strict);
        }
    }
}

fn ee_is_valid_assign_lhs(a: const Ast&, eid: i64, web_compat: bool) -> bool {
    if eid < 0 { return false; }
    let e = a.exprs[eid];
    if e.kind == EXPR_CALL {
        return web_compat && e.a >= 0 && a.exprs[e.a].kind != EXPR_SUPER && (e.flags & EF_OPTIONAL) == 0;
    }
    return e.kind == EXPR_IDENT || e.kind == EXPR_MEMBER;
}

recursive fn ee_check_pat_exprs(ec: EeChecker&, m: Model&, a: const Ast&, pid: i64, ctx: EeCtx) {
    if pid < 0 { return; }
    let p = a.pats[pid];
    if p.kind == PAT_IDENT {
        if ctx.strict && ee_is_restricted_strict_ident(p.a) {
            model_error(m, DIAG_EARLY, p.pos, "invalid strict mode binding or assignment");
        }
        if !p.synthetic_default { ee_identifier(m, p.a, p.pos, ctx, a.is_module); }
    } else if p.kind == PAT_ASSIGN {
        ee_check_pat_exprs(ec, m, a, p.a, ctx);
        ee_check_expr(ec, m, a, p.b, ctx);
    } else if p.kind == PAT_REST {
        if p.rest_comma || (p.a >= 0 && a.pats[p.a].kind == PAT_ASSIGN) {
            model_error(m, DIAG_EARLY, p.pos, "rest element cannot have an initializer or following comma");
        }
        ee_check_pat_exprs(ec, m, a, p.a, ctx);
    } else if p.kind == PAT_ARRAY {
        for i in p.b { ee_check_pat_exprs(ec, m, a, a.ids[p.a + i], ctx); }
    } else if p.kind == PAT_OBJECT {
        for i in p.b {
            let pp = a.pat_props[p.a + i];
            if pp.is_rest && pp.pat >= 0 {
                let target = a.pats[pp.pat];
                if (pp.flags & PF_SPREAD_COMMA) != 0 || (target.kind != PAT_IDENT && target.kind != PAT_EXPR) {
                    model_error(m, DIAG_EARLY, target.pos, "invalid object rest target or following comma");
                }
            }
            if ctx.strict && (pp.flags & PF_LEGACY_KEY) != 0 { model_error(m, DIAG_EARLY, p.pos, "legacy property key escape in strict mode"); }
            if (pp.flags & PF_COMPUTED) != 0 { ee_check_expr(ec, m, a, pp.key_expr, ctx); }
            ee_check_pat_exprs(ec, m, a, pp.pat, ctx);
        }
    } else if p.kind == PAT_EXPR {
        ee_check_expr(ec, m, a, p.a, ctx);
    }
}

recursive fn ee_check_func(ec: EeChecker&, m: Model&, a: const Ast&, fid: i64, ctx: EeCtx) {
    ec.enclosing.push(fid);
    let enclosing_static = ec.in_static_block;
    ec.in_static_block = false;
    let f = a.funcs[fid];
    var fctx = EeCtx {
        owner: fid,
        strict: ctx.strict || ((f.flags & FN_STRICT) != 0),
        in_func: true,
        loop_depth: 0,
        switch_depth: 0,
    };
    if fctx.strict && f.name_atom > 0 && (f.flags & (FN_ARROW | FN_METHOD)) == 0 &&
       (ee_is_restricted_strict_ident(f.name_atom) || ee_strict_reserved(model_atom_bytes(m, f.name_atom))) {
        model_error(m, DIAG_EARLY, f.pos, "invalid function name in strict mode");
    }
    fctx.allow_await = (f.flags & FN_ASYNC) != 0;
    fctx.in_generator = (f.flags & FN_GEN) != 0;
    fctx.label_base = ec.labels.len;
    fctx.var_scope = ec.decls.len;
    // Arrows inherit the surrounding super and arguments bindings.
    if (f.flags & FN_ARROW) != 0 {
        fctx.allow_new_target = ctx.allow_new_target || ctx.forbid_arguments;
        fctx.allow_super_call = ctx.allow_super_call;
        fctx.allow_super_property = ctx.allow_super_property;
        fctx.forbid_arguments = ctx.forbid_arguments;
    } else {
        fctx.allow_new_target = true;
        fctx.allow_super_call = (f.flags & FN_CONSTRUCTOR) != 0 && ctx.allow_super_call;
        fctx.allow_super_property = (f.flags & FN_METHOD) != 0;
    }
    var has_non_simple = false;
    for i in f.params_len {
        let pid = a.ids[f.params_start + i];
        if pid >= 0 && a.pats[pid].kind != PAT_IDENT { has_non_simple = true; }
    }
    if has_non_simple && f.body_stmt >= 0 {
        let body = a.stmts[f.body_stmt];
        if body.kind == STMT_BLOCK {
            for i in body.b {
                let stmt = a.stmts[a.ids[body.a + i]];
                if stmt.kind != STMT_EXPR || stmt.a < 0 { break; }
                let directive = a.exprs[stmt.a];
                if directive.kind != EXPR_STR || (directive.flags & EF_PAREN) != 0 { break; }
                if ast_use_strict(m, directive) {
                    model_error(m, DIAG_EARLY, directive.pos, "use strict directive with non-simple parameters");
                }
            }
        }
    }
    let param_strict = fctx.strict || ((f.flags & FN_ARROW) != 0) || ((f.flags & FN_METHOD) != 0) || has_non_simple;
    let decl_mark = ec.decls.len;
    let lbl_mark = ec.labels.len;
    var params = fctx;
    params.in_params = true;
    // The cover grammar inherits Yield and Await until the arrow.
    if (f.flags & FN_ARROW) != 0 {
        params.in_generator = ctx.in_generator;
        params.allow_await = fctx.allow_await || ctx.allow_await || enclosing_static;
    }
    for i in f.params_len {
        let pid = a.ids[f.params_start + i];
        ee_collect_pat_decls(ec, m, a, pid, decl_mark, false, false, true, param_strict);
        ee_check_pat_exprs(ec, m, a, pid, params);
    }
    if f.body_stmt >= 0 {
        let blk = a.stmts[f.body_stmt];
        if blk.kind == STMT_BLOCK {
            ee_check_stmt_list(ec, m, a, blk.a, blk.b, fctx, decl_mark, false);
        } else {
            ee_check_stmt(ec, m, a, f.body_stmt, fctx, decl_mark);
        }
    } else if f.body_expr >= 0 {
        ee_check_expr(ec, m, a, f.body_expr, fctx);
    }
    ec.decls.resize(decl_mark, EeDecl {});
    ec.labels.resize(lbl_mark, EeLabel {});
    ec.in_static_block = enclosing_static;
    ec.enclosing.pop();
}

fn ee_check_private(ec: const EeChecker&, m: Model&, a: const Ast&, atom: i64, pos: i64) {
    for idx in ec.private_props {
        if a.props[idx].key_atom == atom { return; }
    }
    model_error(m, DIAG_EARLY, pos, "private name is not declared in an enclosing class");
}

fn ee_check_accessor(m: Model&, a: const Ast&, p: PropNode) {
    if p.kind != PROP_GET && p.kind != PROP_SET { return; }
    let f = a.funcs[p.val_expr];
    if p.kind == PROP_GET && f.params_len != 0 {
        model_error(m, DIAG_EARLY, p.pos, "getter must have no parameters");
    }
    if p.kind == PROP_SET {
        if f.params_len != 1 || a.pats[a.ids[f.params_start]].kind == PAT_REST {
            model_error(m, DIAG_EARLY, p.pos, "setter must have one non-rest parameter");
        }
    }
}

recursive fn ee_check_class(ec: EeChecker&, m: Model&, a: const Ast&, cid: i64, ctx: EeCtx) {
    let c = a.classes[cid];
    for i in c.decorators_len { ee_check_expr(ec, m, a, a.ids[c.decorators + i], ctx); }
    var cctx = ctx;
    cctx.strict = true;
    if c.name_atom >= 0 && c.name_atom != ATOM_DEFAULT {
        ee_identifier(m, c.name_atom, c.pos, cctx, a.is_module || ec.in_static_block);
        if ee_is_restricted_strict_ident(c.name_atom) {
            model_error(m, DIAG_EARLY, c.pos, "invalid class name in strict mode");
        }
    }
    if c.super_expr >= 0 { ee_check_expr(ec, m, a, c.super_expr, cctx); }
    // Class heritage sees only the outer private environment. Collect all
    // names before visiting keys and initializers to allow forward references.
    let mark = ec.private_props.len;
    for i in c.elems_len {
        let p = a.props[c.elems_start + i];
        if (p.flags & PF_COMPUTED) == 0 {
            if p.key_atom == ATOM_CONSTRUCTOR && ((p.flags & PF_PRIVATE) != 0 || p.kind == PROP_FIELD || ((p.flags & PF_STATIC) == 0 && p.kind != PROP_METHOD)) {
                model_error(m, DIAG_EARLY, p.pos, "invalid constructor definition");
            }
            if p.key_atom == ATOM_PROTOTYPE && (p.flags & (PF_STATIC | PF_PRIVATE)) == PF_STATIC {
                model_error(m, DIAG_EARLY, p.pos, "static class element cannot be named prototype");
            }
        }
        if (p.flags & PF_PRIVATE) != 0 {
            // The declaration scan finishes and releases its lookup
            // table before recursively checking nested classes.
            if ec.private_seen.len <= p.key_atom { ec.private_seen.resize(m.atoms.len, -1); }
            let seen = ec.private_seen[p.key_atom];
            if seen >= 0 {
                let prev = a.props[seen];
                let pair = (p.kind == PROP_GET && prev.kind == PROP_SET) || (p.kind == PROP_SET && prev.kind == PROP_GET);
                if !pair || (p.flags & PF_STATIC) != (prev.flags & PF_STATIC) {
                    model_error(m, DIAG_EARLY, p.pos, "duplicate private name");
                }
                // A third member is never valid, even a second pair.
                ec.private_seen[p.key_atom] = -2;
            } else {
                if seen == -2 { model_error(m, DIAG_EARLY, p.pos, "duplicate private name"); }
                ec.private_seen[p.key_atom] = c.elems_start + i;
            }
            ec.private_props.push(c.elems_start + i);
        }
    }
    for i in ec.private_props.len - mark {
        ec.private_seen[a.props[ec.private_props[mark + i]].key_atom] = -1;
    }
    var ctor_count: i64 = 0;
    for i in c.elems_len {
        let p = a.props[c.elems_start + i];
        for j in p.decorators_len { ee_check_expr(ec, m, a, a.ids[p.decorators + j], cctx); }
        if cctx.strict && (p.flags & PF_LEGACY_KEY) != 0 { model_error(m, DIAG_EARLY, p.pos, "legacy property key escape in strict mode"); }
        if p.key_expr >= 0 { ee_check_expr(ec, m, a, p.key_expr, cctx); }
        if p.kind == PROP_METHOD || p.kind == PROP_GET || p.kind == PROP_SET {
            if (a.funcs[p.val_expr].flags & FN_CONSTRUCTOR) != 0 {
                if (a.funcs[p.val_expr].flags & (FN_ASYNC | FN_GEN)) != 0 {
                    model_error(m, DIAG_EARLY, p.pos, "constructor cannot be async or a generator");
                }
                if p.decorators_len > 0 { model_error(m, DIAG_EARLY, p.pos, "cannot decorate the constructor"); }
                ctor_count += 1;
                if ctor_count > 1 {
                    model_error(m, DIAG_EARLY, p.pos, "class may only have one constructor");
                }
            }
            ee_check_accessor(m, a, p);
            var method = cctx;
            method.allow_super_call = c.super_expr >= 0;
            ee_check_func(ec, m, a, p.val_expr, method);
        } else if p.kind == PROP_FIELD {
            var field = cctx;
            field.allow_await = false;
            field.in_generator = false;
            field.allow_super_call = false;
            field.allow_super_property = true;
            field.forbid_arguments = true;
            if p.val_expr >= 0 { ee_check_expr(ec, m, a, p.val_expr, field); }
        } else if p.kind == PROP_STATIC_BLOCK {
            let sctx = EeCtx { strict: true, allow_super_property: true, forbid_arguments: true, label_base: ec.labels.len, var_scope: ec.decls.len };
            let enclosing_static = ec.in_static_block;
            ec.in_static_block = true;
            ee_check_stmt(ec, m, a, a.funcs[p.val_expr].body_stmt, sctx, ec.decls.len);
            ec.in_static_block = enclosing_static;
        }
    }
    ec.private_props.resize(mark, 0);
}

// The v grammar reserves punctuation inside nested class sets. A leading
// caret negates the set and does not participate in a doubled punctuator.
fn ee_regex_sets(pattern: const u8[:]) -> bool {
    var depth: i64 = 0;
    var start: i64 = 0;
    var i: i64 = 0;
    while i < pattern.len {
        let c = pattern[i];
        i += 1;
        if c == '\\' {
            if i >= pattern.len { return false; }
            let escape = pattern[i];
            i += 1;
            if (escape == 'p' || escape == 'P' || escape == 'q' || escape == 'u') && i < pattern.len && pattern[i] == '{' {
                i += 1;
                while i < pattern.len && pattern[i] != '}' {
                    if pattern[i] == '\\' { i += 1; }
                    i += 1;
                }
                if i >= pattern.len { return false; }
                i += 1;
            }
        } else if c == '[' {
            depth += 1;
            if i < pattern.len && pattern[i] == '^' { i += 1; }
            start = i;
        } else if c == ']' {
            if depth == 0 { return false; }
            depth -= 1;
        } else if depth > 0 {
            if c == '(' || c == ')' || c == '{' || c == '}' || c == '/' || c == '|' { return false; }
            if c == '-' || (c == '&' && i < pattern.len && pattern[i] == '&') {
                if i == start + 1 { return false; }
                if i < pattern.len && pattern[i] == c {
                    i += 1;
                    if i < pattern.len && pattern[i] == c { return false; }
                }
                if i >= pattern.len || pattern[i] == ']' { return false; }
                start = i;
            } else if i < pattern.len && c == pattern[i] {
                for reserved in "!#$%*+,.:;<=>?@^\x60~" { if c == reserved { return false; } }
            }
        }
    }
    return depth == 0;
}

// ECMAScript property aliases are exact, unlike ICU's loose matching.
// The compiler and dynamic RegExp constructor share the same directory.
fn ee_unicode_property(ec: EeChecker&, key: const u8[:]) -> i64 {
    if ec.unicode_keys.len == 0 { unicode_aliases(ec.unicode_keys); }
    var off: i64 = 0;
    while off < ec.unicode_keys.len {
        let n = ec.unicode_keys[off] as i64;
        if n == 0 { break; }
        off += 1;
        if key.len == n && key == ec.unicode_keys[off..off + n] { return ec.unicode_keys[off + n + 3] as i64; }
        off += n + 4;
    }
    return -1;
}

fn ee_regex_properties(ec: EeChecker&, pattern: const u8[:], sets: bool) -> bool {
    var i: i64 = 0;
    var negated: bool[>..] = [];
    var operand = false;
    var range_end = false;
    var predicate = false;
    while i < pattern.len {
        let c = pattern[i];
        i += 1;
        if c == '[' && (sets || negated.len == 0) {
            let negative = i < pattern.len && pattern[i] == '^';
            negated.push(negative);
            if negative { i += 1; }
            operand = false;
            range_end = false;
            continue;
        }
        if c == ']' {
            if negated.len == 0 { return false; }
            negated.resize(negated.len - 1, false);
            operand = true;
            predicate = true;
            continue;
        }
        if negated.len > 0 && c == '-' && operand && i < pattern.len && pattern[i] != ']' {
            if sets && pattern[i] == '-' { i += 1; operand = false; continue; }
            if predicate { return false; }
            range_end = true;
            operand = false;
            continue;
        }
        predicate = false;
        operand = !range_end;
        let endpoint = range_end;
        range_end = false;
        if negated.len == 0 {
            if c == '}' { return false; }
            if c == '{' {
                i = ee_regex_quantifier(pattern, i);
                if i <= 0 { return false; }
                continue;
            }
        }
        if c != '\\' { continue; }
        if i >= pattern.len { return false; }
        let esc = pattern[i];
        i += 1;
        if (esc == 'u' || (sets && esc == 'q')) && i < pattern.len && pattern[i] == '{' {
            i += 1;
            while i < pattern.len && pattern[i] != '}' {
                if pattern[i] == '\\' { i += 1; }
                i += 1;
            }
            if i >= pattern.len { return false; }
            i += 1;
            continue;
        }
        if esc == 'd' || esc == 'D' || esc == 's' || esc == 'S' || esc == 'w' || esc == 'W' {
            if endpoint { return false; }
            predicate = true;
            continue;
        }
        if esc != 'p' && esc != 'P' { continue; }
        if endpoint || i >= pattern.len || pattern[i] != '{' { return false; }
        predicate = true;
        i += 1;
        let begin = i;
        while i < pattern.len && pattern[i] != '}' { i += 1; }
        if i >= pattern.len { return false; }
        let mask = ee_unicode_property(ec, pattern[begin..i]);
        if mask < 0 { return false; }
        if mask > 0 {
            if !sets || esc == 'P' || (negated.len > 0 && negated[negated.len - 1]) { return false; }
        }
        i += 1;
    }
    return negated.len == 0;
}

// Decode a RegExpUnicodeEscapeSequence after the u. In a group name
// Unicode escapes apply even when the pattern has neither u nor v.
fn ee_regex_scalar(s: const u8[:], start: i64) -> i64, i64 {
    var i = start;
    let braced = i < s.len && s[i] == '{';
    if braced { i += 1; }
    let digits = i;
    var cp: i64 = 0;
    while i < s.len {
        if braced && s[i] == '}' && i != digits { return cp, i + 1; }
        let d = lex_hex_val(s[i]);
        if d < 0 { break; }
        cp = cp * 16 + d;
        if cp > 0x10ffff { break; }
        i += 1;
        if !braced && i == start + 4 { return cp, i; }
    }
    return -1, start;
}

fn ee_regex_name(s: const u8[:], start: i64, name: u8[>..]&) -> i64 {
    if start >= s.len || s[start] != '<' { return -1; }
    var i = start + 1;
    name.clear();
    while i < s.len && s[i] != '>' {
        var cp: i64 = 0;
        if s[i] == '\\' {
            if i + 1 >= s.len || s[i + 1] != 'u' { return -1; }
            let scalar, end = ee_regex_scalar(s, i + 2);
            cp = scalar;
            i = end;
            if cp >= 0xd800 && cp <= 0xdbff && i + 2 < s.len && s[i] == '\\' && s[i+1] == 'u' && s[i+2] != '{' {
                let lo, after = ee_regex_scalar(s, i + 2);
                if lo < 0xdc00 || lo > 0xdfff { return -1; }
                cp = 0x10000 + (cp - 0xd800) * 1024 + lo - 0xdc00;
                i = after;
            }
        } else {
            let scalar, width = lex_scalar(s, i);
            cp = scalar;
            i += width;
        }
        if !lex_identifier_scalar(cp, name.len == 0) { return -1; }
        lex_push_utf8(name, cp);
    }
    if i == s.len || name.len == 0 { return -1; }
    return i + 1;
}

fn ee_regex_modifiers(s: const u8[:], start: i64) -> i64 {
    var i = start;
    var mask: i64 = 0;
    while i < s.len {
        let c = s[i];
        if c == ':' {
            if mask == 8 { return -1; }
            return i + 1;
        }
        let bit: i64 = if c == 'i' { 1 } else if c == 'm' { 2 } else if c == 's' { 4 } else if c == '-' { 8 } else { 0 };
        if bit == 0 || (mask & bit) != 0 { return -1; }
        mask |= bit;
        i += 1;
    }
    return -1;
}

fn ee_regex_quantifier(s: const u8[:], start: i64) -> i64 {
    var i = start;
    while i < s.len && s[i] >= '0' && s[i] <= '9' { i += 1; }
    if i == start || i >= s.len { return 0; }
    if s[i] == '}' { return i + 1; }
    if s[i] != ',' { return 0; }
    let end = i;
    i += 1;
    let upper = i;
    while i < s.len && s[i] >= '0' && s[i] <= '9' { i += 1; }
    if i >= s.len || s[i] != '}' { return 0; }
    if i > upper {
        // Compare decimal bounds without overflowing on long quantifiers.
        var lo = start;
        var hi = upper;
        while lo < end && s[lo] == '0' { lo += 1; }
        while hi < i && s[hi] == '0' { hi += 1; }
        if end - lo > i - hi { return -1; }
        if end - lo == i - hi {
            while lo < end {
                if s[lo] > s[hi] { return -1; }
                if s[lo] < s[hi] { break; }
                lo += 1;
                hi += 1;
            }
        }
    }
    return i + 1;
}

struct EeCapture {
    start: i64 = 0,
    end: i64 = 0,
    visible: bool = true,
}

// A name can be repeated only on disjoint alternatives. Hide declarations
// of earlier alternatives until their enclosing group closes. Check all
// references after collecting declarations to allow forward references.
fn ee_regex_groups(s: const u8[:], unicode: bool, sets: bool) -> bool {
    var marks: i64[>..] = [];
    var repeatable: bool[>..] = [];
    var names: EeCapture[>..<] = [];
    var references: i64[>..] = [];
    var text: u8[>..] = [];
    var name: u8[>..] = [];
    var groups: i64 = 0;
    var largest: i64 = 0;
    var depth: i64 = 0;
    var i: i64 = 0;
    var atom = false;
    while i < s.len {
        let c = s[i];
        i += 1;
        if c == '\\' {
            if i == s.len { return false; }
            let esc = s[i];
            i += 1;
            atom = esc != 'b' && esc != 'B';
            if esc == 'k' && depth == 0 { references.push(i); continue; }
            if !unicode { continue; }
            if esc == 'u' {
                let cp, end = ee_regex_scalar(s, i);
                if cp < 0 { return false; }
                i = end;
            } else if esc >= '1' && esc <= '9' {
                if depth != 0 { return false; }
                var index = (esc as i64) - 48;
                while i < s.len && s[i] >= '0' && s[i] <= '9' {
                    if index > s.len { return false; }
                    index = index * 10 + (s[i] as i64) - 48;
                    i += 1;
                }
                if index > largest { largest = index; }
            } else if esc == '0' {
                if i < s.len && s[i] >= '0' && s[i] <= '9' { return false; }
            } else if esc == 'c' {
                if i == s.len || !((s[i] >= 'A' && s[i] <= 'Z') || (s[i] >= 'a' && s[i] <= 'z')) { return false; }
                i += 1;
            } else if esc == 'x' {
                if i + 1 >= s.len || !lex_is_hex(s[i]) || !lex_is_hex(s[i+1]) { return false; }
                i += 2;
            } else if esc == 'p' || esc == 'P' || (sets && depth > 0 && esc == 'q') {
                while i < s.len && s[i] != '}' {
                    if s[i] == '\\' { i += 1; }
                    i += 1;
                }
                if i >= s.len { return false; }
                i += 1;
            } else {
                var valid = depth > 0 && esc == '-';
                for v in "bfnrtvdDsSwW^$\\.*+?()[]{}|/" { if esc == v { valid = true; } }
                if depth == 0 && esc == 'B' { valid = true; }
                if sets && depth > 0 {
                    for v in "&!#%,:;<=>@\x60~" { if esc == v { valid = true; } }
                }
                if !valid { return false; }
            }
            continue;
        }
        if c == '[' && (depth == 0 || sets) { depth += 1; continue; }
        if depth > 0 {
            if c == ']' { depth -= 1; atom = true; }
            continue;
        }
        if c == '(' {
            marks.push(names.len);
            var can_repeat = true;
            if i < s.len && s[i] == '?' {
                i += 1;
                if i == s.len { return false; }
                if s[i] == '=' || s[i] == '!' {
                    can_repeat = !unicode;
                    i += 1;
                } else if s[i] == '<' {
                    if i + 1 < s.len && (s[i+1] == '=' || s[i+1] == '!') {
                        can_repeat = false;
                        i += 2;
                    } else {
                        i = ee_regex_name(s, i, name);
                        if i < 0 { return false; }
                        for n in names {
                            if n.visible && text[n.start..n.end] == name[..] { return false; }
                        }
                        names.push(EeCapture { start: text.len, end: text.len + name.len });
                        text.append(name[..]);
                        groups += 1;
                    }
                } else {
                    i = ee_regex_modifiers(s, i);
                    if i < 0 { return false; }
                }
            } else { groups += 1; }
            repeatable.push(can_repeat);
            atom = false;
        } else if c == ')' || c == '|' {
            if c == ')' && marks.len == 0 { return false; }
            let mark = if marks.len == 0 { 0 } else { marks[marks.len - 1] };
            for j in names.len - mark { names[mark + j].visible = c == ')'; }
            atom = false;
            if c == ')' {
                atom = repeatable[marks.len - 1];
                marks.resize(marks.len - 1, 0);
                repeatable.resize(marks.len, false);
            }
        } else if c == '*' || c == '+' || c == '?' || c == '{' {
            if c == '{' {
                let end = ee_regex_quantifier(s, i);
                if end < 0 { return false; }
                if end == 0 { if unicode { return false; } atom = true; continue; }
                i = end;
            }
            if !atom { return false; }
            if i < s.len && s[i] == '?' { i += 1; }
            atom = false;
        } else { atom = c != '^' && c != '$'; }
    }
    if marks.len != 0 || depth != 0 || largest > groups { return false; }
    if unicode || names.len > 0 {
        for pos in references {
            if ee_regex_name(s, pos, name) < 0 { return false; }
            var found = false;
            for n in names { if text[n.start..n.end] == name[..] { found = true; break; } }
            if !found { return false; }
        }
    }
    return true;
}

fn ee_regex_literal(ec: EeChecker&, m: const Model&, pattern: i64, options: i64) -> bool {
    let flags = model_atom_bytes(m, options);
    var seen: i64 = 0;
    let valid: const u8[:] = "dgimsuvy";
    for c in flags {
        var bit: i64 = 0;
        for i in valid.len { if c == valid[i] { bit = 1 << i; } }
        if bit == 0 || (seen & bit) != 0 { return false; }
        seen |= bit;
    }
    if (seen & 96) == 96 { return false; }
    if !ee_regex_groups(model_atom_bytes(m, pattern), (seen & 96) != 0, (seen & 64) != 0) { return false; }
    if (seen & 96) != 0 && !ee_regex_properties(ec, model_atom_bytes(m, pattern), (seen & 64) != 0) { return false; }
    if (seen & 64) != 0 { return ee_regex_sets(model_atom_bytes(m, pattern)); }
    return true;
}

recursive fn ee_check_expr(ec: EeChecker&, m: Model&, a: const Ast&, eid: i64, ctx: EeCtx) {
    if eid < 0 { return; }
    let e = a.exprs[eid];
    // Strictness also covers literals before "use strict" in a directive prologue.
    if ctx.strict && (e.flags & EF_LEGACY_LITERAL) != 0 {
        model_error(m, DIAG_EARLY, e.pos, "legacy numeric literal or escape in strict mode");
    }
    if e.kind == EXPR_AWAIT && !ctx.in_func { ec.top_level_await = true; }
    if e.kind == EXPR_NEW_TARGET && !ctx.allow_new_target && !ctx.forbid_arguments {
        model_error(m, DIAG_EARLY, e.pos, "new.target outside function");
    } else if e.kind == EXPR_AWAIT && !ctx.allow_await {
        model_error(m, DIAG_EARLY, e.pos, "await outside async function or module");
    } else if e.kind == EXPR_IMPORT {
        ee_check_expr(ec, m, a, e.a, ctx);
        ee_check_expr(ec, m, a, e.b, ctx);
    } else if e.kind == EXPR_REGEX && !ee_regex_literal(ec, m, e.a, e.b) {
        model_error(m, DIAG_EARLY, e.pos, "invalid regular expression flags or character class");
    } else if e.kind == EXPR_IDENT {
        ee_identifier(m, e.a, e.pos, ctx, a.is_module || ec.in_static_block);
        if e.a == ATOM_ARGUMENTS && ctx.forbid_arguments {
            model_error(m, DIAG_EARLY, e.pos, "arguments is not allowed in a class initializer");
        }
    } else if e.kind == EXPR_SUPER {
        model_error(m, DIAG_EARLY, e.pos, "expected super call or property access");
    } else if e.kind == EXPR_ARRAY || e.kind == EXPR_SEQ {
        for i in e.b { ee_check_expr(ec, m, a, a.ids[e.a + i], ctx); }
    } else if e.kind == EXPR_OBJECT {
        var has_proto = false;
        for i in e.b {
            let p = a.props[e.a + i];
            if (p.flags & PF_SHORTHAND) != 0 && p.val_expr >= 0 && a.exprs[p.val_expr].kind == EXPR_ASSIGN {
                model_error(m, DIAG_EARLY, p.pos, "initializer outside a destructuring pattern");
            }
            if p.kind == PROP_DATA && (p.flags & (PF_COMPUTED | PF_SHORTHAND)) == 0 && p.key_atom == ATOM_PROTO {
                if has_proto { model_error(m, DIAG_EARLY, p.pos, "duplicate object prototype setter"); }
                has_proto = true;
            }
            if ctx.strict && (p.flags & PF_LEGACY_KEY) != 0 { model_error(m, DIAG_EARLY, p.pos, "legacy property key escape in strict mode"); }
            if (p.flags & PF_COMPUTED) != 0 { ee_check_expr(ec, m, a, p.key_expr, ctx); }
            if p.kind == PROP_METHOD || p.kind == PROP_GET || p.kind == PROP_SET {
                ee_check_accessor(m, a, p);
                ee_check_func(ec, m, a, p.val_expr, ctx);
            } else {
                ee_check_expr(ec, m, a, p.val_expr, ctx);
            }
        }
    } else if e.kind == EXPR_FUNC {
        ee_check_func(ec, m, a, e.a, ctx);
    } else if e.kind == EXPR_CLASS {
        ee_check_class(ec, m, a, e.a, ctx);
    } else if e.kind == EXPR_TEMPLATE {
        if (e.flags & EF_CHAIN_TAG) != 0 {
            model_error(m, DIAG_EARLY, e.pos, "optional chain cannot directly tag a template");
        }
        if e.c >= 0 { ee_check_expr(ec, m, a, e.c, ctx); } else {
            var part: i64 = 0;
            while part < e.b {
                if a.ids[e.a + part] < 0 { model_error(m, DIAG_EARLY, e.pos, "invalid template escape"); break; }
                part += 2;
            }
        }
        var i: i64 = 1;
        while i < e.b {
            ee_check_expr(ec, m, a, a.ids[e.a + i], ctx);
            i += 2;
        }
    } else if e.kind == EXPR_MEMBER {
        if (e.flags & EF_PRIVATE) != 0 { ee_check_private(ec, m, a, e.b, e.pos); }
        if e.a >= 0 && a.exprs[e.a].kind == EXPR_SUPER {
            if !ctx.allow_super_property || (e.flags & (EF_PRIVATE | EF_OPTIONAL)) != 0 {
                model_error(m, DIAG_EARLY, e.pos, "invalid super property access");
            }
        } else { ee_check_expr(ec, m, a, e.a, ctx); }
        if (e.flags & EF_COMPUTED) != 0 { ee_check_expr(ec, m, a, e.b, ctx); }
    } else if e.kind == EXPR_CALL || e.kind == EXPR_NEW {
        if e.a >= 0 { ee_source_site(ec, m, a, eid, ctx); }
        if e.a >= 0 && a.exprs[e.a].kind == EXPR_SUPER {
            if !ctx.allow_super_call || e.kind == EXPR_NEW || (e.flags & EF_OPTIONAL) != 0 {
                model_error(m, DIAG_EARLY, e.pos, "super call outside a derived constructor");
            }
        } else { ee_check_expr(ec, m, a, e.a, ctx); }
        for i in e.c { ee_check_expr(ec, m, a, a.ids[e.b + i], ctx); }
    } else if e.kind == EXPR_SPREAD || e.kind == EXPR_AWAIT || e.kind == EXPR_YIELD || e.kind == EXPR_CHAIN {
        if ctx.in_params && (e.kind == EXPR_YIELD || e.kind == EXPR_AWAIT) {
            model_error(m, DIAG_EARLY, e.pos, "yield and await are forbidden in parameter initializers");
        }
        ee_check_expr(ec, m, a, e.a, ctx);
    } else if e.kind == EXPR_UNARY {
        if e.op == UOP_DELETE && e.a >= 0 {
            var target = e.a;
            if a.exprs[target].kind == EXPR_CHAIN { target = a.exprs[target].a; }
            if target >= 0 && a.exprs[target].kind == EXPR_MEMBER && (a.exprs[target].flags & EF_PRIVATE) != 0 {
                model_error(m, DIAG_EARLY, e.pos, "cannot delete a private member");
            }
        }
        if e.op == UOP_DELETE && ctx.strict && e.a >= 0 && a.exprs[e.a].kind == EXPR_IDENT {
            model_error(m, DIAG_EARLY, e.pos, "delete of an unqualified identifier in strict mode");
        }
        ee_check_expr(ec, m, a, e.a, ctx);
    } else if e.kind == EXPR_UPDATE {
        if !ee_is_valid_assign_lhs(a, e.a, !ctx.strict) {
            model_error(m, DIAG_EARLY, e.pos, "invalid left-hand side expression in update operation");
        } else if ctx.strict && a.exprs[e.a].kind == EXPR_IDENT && ee_is_restricted_strict_ident(a.exprs[e.a].a) {
            model_error(m, DIAG_EARLY, e.pos, "cannot assign to 'eval' or 'arguments' in strict mode");
        }
        ee_check_expr(ec, m, a, e.a, ctx);
    } else if e.kind == EXPR_BINARY || e.kind == EXPR_LOGICAL {
        if e.kind == EXPR_BINARY && e.op == BOP_EXP && e.a >= 0 {
            let lhs = a.exprs[e.a];
            if (lhs.flags & EF_PAREN) == 0 && (lhs.kind == EXPR_UNARY || lhs.kind == EXPR_AWAIT) {
                model_error(m, DIAG_EARLY, lhs.pos, "unary base of exponentiation requires parentheses");
            }
        }
        if e.kind == EXPR_LOGICAL {
            for i in 2 {
                let child = if i == 0 { e.a } else { e.b };
                if child < 0 { continue; }
                let op = a.exprs[child];
                if op.kind == EXPR_LOGICAL && (op.flags & EF_PAREN) == 0 && (e.op == LOP_NULLISH) != (op.op == LOP_NULLISH) {
                    model_error(m, DIAG_EARLY, e.pos, "mixing ?? with && or || requires parentheses");
                }
            }
        }
        ee_check_expr(ec, m, a, e.a, ctx);
        ee_check_expr(ec, m, a, e.b, ctx);
    } else if e.kind == EXPR_PRIVATE_IN {
        ee_check_private(ec, m, a, e.a, e.pos);
        let rhs = a.exprs[e.b];
        if rhs.kind == EXPR_FUNC && (rhs.flags & EF_PAREN) == 0 && (a.funcs[rhs.a].flags & FN_ARROW) != 0 {
            model_error(m, DIAG_EARLY, rhs.pos, "arrow after private in requires parentheses");
        }
        ee_check_expr(ec, m, a, e.b, ctx);
    } else if e.kind == EXPR_COND {
        ee_check_expr(ec, m, a, e.a, ctx);
        ee_check_expr(ec, m, a, e.b, ctx);
        ee_check_expr(ec, m, a, e.c, ctx);
    } else if e.kind == EXPR_ASSIGN {
        if (e.flags & EF_PAT_TARGET) != 0 {
            ee_check_pat_exprs(ec, m, a, e.a, ctx);
        } else {
            if !ee_is_valid_assign_lhs(a, e.a, !ctx.strict && e.op < AOP_AND) {
                model_error(m, DIAG_EARLY, e.pos, "invalid left-hand side in assignment");
            } else if ctx.strict && a.exprs[e.a].kind == EXPR_IDENT && ee_is_restricted_strict_ident(a.exprs[e.a].a) {
                model_error(m, DIAG_EARLY, e.pos, "cannot assign to 'eval' or 'arguments' in strict mode");
            }
            ee_check_expr(ec, m, a, e.a, ctx);
        }
        ee_check_expr(ec, m, a, e.b, ctx);
    }
}

// A var crosses block boundaries up to the nearest function or static block.
// Lexical declarations in an inner block may shadow a loop binding.
fn ee_check_enclosing_decls(ec: EeChecker&, m: Model&, ctx: EeCtx, start: i64, vk: i64) {
    for i in ec.decls.len - start {
        let id = start + i;
        let d = ec.decls[id];
        if vk == VK_VAR {
            var j = ctx.var_scope;
            while j < start {
                if ec.decls[j].is_lex && ec.decls[j].atom == d.atom {
                    model_error(m, DIAG_EARLY, d.pos, "var conflicts with an enclosing lexical binding");
                    break;
                }
                j += 1;
            }
        } else {
            if model_atom_bytes(m, d.atom) == "let" {
                model_error(m, DIAG_EARLY, d.pos, "lexical binding cannot be named let");
            }
        }
    }
}

fn ee_module_name(m: Model&, atom: i64, pos: i64) {
    let name = model_atom_bytes(m, atom);
    var i: i64 = 0;
    while i < name.len {
        let cp, width = lex_scalar(name, i);
        if cp >= 0xd800 && cp <= 0xdfff {
            model_error(m, DIAG_EARLY, pos, "unpaired surrogate in module name");
            return;
        }
        i += width;
    }
}

// Annex B creates an additional var binding only if replacing the
// declaration with var would be legal in every enclosing scope.
fn ee_block_function(ec: EeChecker&, a: const Ast&, fid: i64, ctx: EeCtx, outer_end: i64) {
    let name = a.funcs[fid].name_atom;
    var blocked = ctx.in_func && name == ATOM_ARGUMENTS;
    var i = ctx.var_scope;
    while i < outer_end {
        let d = ec.decls[i];
        if d.atom == name && (d.is_param || d.is_lex) { blocked = true; break; }
        i += 1;
    }
    if blocked { ec.lexical_functions.push(fid); }
}

recursive fn ee_check_stmt_list(ec: EeChecker&, m: Model&, a: const Ast&, start: i64, count: i64, ctx: EeCtx, scope_mark: i64, block_scope: bool) {
    ee_register_list(ec, m, a, start, count, ctx, scope_mark, block_scope);
    for i in count {
        ee_check_stmt(ec, m, a, a.ids[start + i], ctx, scope_mark);
    }
}

fn ee_register_list(ec: EeChecker&, m: Model&, a: const Ast&, start: i64, count: i64, ctx: EeCtx, scope_mark: i64, block_scope: bool) {
    // First register block-level declarations for duplicate checking.
    for i in count {
        let sid = a.ids[start + i];
        if sid < 0 { continue; }
        var s = a.stmts[ast_declaration(a, sid)];
        if s.kind == STMT_EXPORT_DECL || s.kind == STMT_EXPORT_DEFAULT { s = a.stmts[s.a]; }
        if s.kind == STMT_EXPORT_NAMED {
            if s.flags != 0 { ee_module_name(m, s.a, s.pos); }
            for j in s.b { ee_module_name(m, a.ids[s.a+j], s.pos); }
        } else if s.kind == STMT_IMPORT {
            for j in s.c / 2 {
                ee_module_name(m, a.ids[s.b+2*j], s.pos);
                ee_check_scope_decl(ec, m, scope_mark, a.ids[s.b+2*j+1], true, true, false, true, s.pos, false);
            }
        } else if s.kind == STMT_VAR {
            if s.resource != 0 && !ctx.in_func && !block_scope {
                model_error(m, DIAG_EARLY, s.pos, "using declarations require a block, function or module");
            }
            let vk = s.flags;
            let is_lex = vk == VK_LET || vk == VK_CONST;
            let is_const = vk == VK_CONST;
            for j in s.b {
                let d = a.var_decls[s.a + j];
                if is_const && d.init < 0 {
                    model_error(m, DIAG_EARLY, d.pos, "missing initializer in const declaration");
                }
                let start_decl = ec.decls.len;
                ee_collect_pat_decls(ec, m, a, d.pat, scope_mark, is_lex, is_const, false, ctx.strict);
                if is_lex || scope_mark > ctx.var_scope { ee_check_enclosing_decls(ec, m, ctx, start_decl, vk); }
            }
        } else if s.kind == STMT_CLASS {
            let c = a.classes[s.a];
            if c.name_atom >= 0 {
                ee_check_scope_decl(ec, m, scope_mark, c.name_atom, true, false, false, ctx.strict, c.pos, false);
            }
        } else if s.kind == STMT_FUNC {
            let f = a.funcs[s.a];
            if f.name_atom >= 0 {
                let sloppy_fn = block_scope && !ctx.strict && (f.flags & (FN_ASYNC | FN_GEN)) == 0;
                if sloppy_fn { ee_block_function(ec, a, s.a, ctx, scope_mark); }
                ee_check_scope_decl(ec, m, scope_mark, f.name_atom, block_scope, false, false, ctx.strict, f.pos, sloppy_fn);
            }
        }
    }
}

fn ee_is_loop_stmt(a: const Ast&, sid: i64) -> bool {
    if sid < 0 { return false; }
    let k = a.stmts[sid].kind;
    return k == STMT_WHILE || k == STMT_DO_WHILE || k == STMT_FOR || k == STMT_FOR_IN || k == STMT_FOR_OF;
}

// ECMAScript §14: single-statement positions forbid lexical declarations, class declarations,
// async/generator function declarations, and (in strict mode or non-if contexts) function declarations.
recursive fn ee_check_single_stmt(m: Model&, a: const Ast&, sid: i64, strict: bool, allow_sloppy_fn: bool) {
    if sid < 0 { return; }
    let s = a.stmts[sid];
    if s.kind == STMT_VAR && (s.flags == VK_LET || s.flags == VK_CONST) {
        model_error(m, DIAG_EARLY, s.pos, "lexical declaration cannot appear in a single-statement context");
    } else if s.kind == STMT_CLASS {
        model_error(m, DIAG_EARLY, s.pos, "class declaration cannot appear in a single-statement context");
    } else if s.kind == STMT_FUNC {
        let f = a.funcs[s.a];
        if (f.flags & (FN_ASYNC | FN_GEN)) != 0 || strict || !allow_sloppy_fn {
            model_error(m, DIAG_EARLY, s.pos, "function declaration cannot appear in this single-statement context");
        }
    } else if s.kind == STMT_LABEL {
        ee_check_single_stmt(m, a, s.b, strict, false);
    }
}

recursive fn ee_check_stmt(ec: EeChecker&, m: Model&, a: const Ast&, sid: i64, ctx: EeCtx, scope_mark: i64) {
    if sid < 0 { return; }
    let s = a.stmts[sid];
    if s.kind == STMT_EMPTY || s.kind == STMT_DEBUGGER || s.kind == STMT_IMPORT || s.kind == STMT_EXPORT_NAMED {
        return;
    }
    if !ctx.in_func && (s.resource == RESOURCE_ASYNC || (s.kind == STMT_FOR_OF && (s.flags & SF_AWAIT) != 0)) {
        ec.top_level_await = true;
    }
    if s.resource == RESOURCE_ASYNC && !ctx.allow_await {
        model_error(m, DIAG_EARLY, s.pos, "await using requires an async context");
    }
    if s.resource != 0 && s.kind == STMT_FOR_IN {
        model_error(m, DIAG_EARLY, s.pos, "using is invalid in for-in");
    }
    if s.kind == STMT_BLOCK {
        let mark = ec.decls.len;
        ee_check_stmt_list(ec, m, a, s.a, s.b, ctx, mark, true);
        ec.decls.resize(mark, EeDecl {});
    } else if s.kind == STMT_EXPR {
        ee_check_expr(ec, m, a, s.a, ctx);
    } else if s.kind == STMT_VAR {
        for j in s.b {
            let d = a.var_decls[s.a + j];
            if s.resource != 0 && a.pats[d.pat].kind != PAT_IDENT {
                model_error(m, DIAG_EARLY, d.pos, "using requires a binding identifier");
            }
            ee_check_pat_exprs(ec, m, a, d.pat, ctx);
            if d.init >= 0 { ee_check_expr(ec, m, a, d.init, ctx); }
        }
    } else if s.kind == STMT_IF {
        ee_check_expr(ec, m, a, s.a, ctx);
        for i in 2 {
            let branch = if i == 0 { s.b } else { s.c };
            if branch >= 0 && a.stmts[branch].kind == STMT_FUNC {
                ee_block_function(ec, a, a.stmts[branch].a, ctx, ec.decls.len);
                ec.branch_functions.push(branch);
            }
        }
        ee_check_single_stmt(m, a, s.b, ctx.strict, true);
        ee_check_stmt(ec, m, a, s.b, ctx, scope_mark);
        if s.c >= 0 {
            ee_check_single_stmt(m, a, s.c, ctx.strict, true);
            ee_check_stmt(ec, m, a, s.c, ctx, scope_mark);
        }
    } else if s.kind == STMT_WHILE {
        ee_check_expr(ec, m, a, s.a, ctx);
        ee_check_single_stmt(m, a, s.b, ctx.strict, false);
        var lctx = ctx; lctx.loop_depth += 1;
        ee_check_stmt(ec, m, a, s.b, lctx, scope_mark);
    } else if s.kind == STMT_DO_WHILE {
        ee_check_single_stmt(m, a, s.a, ctx.strict, false);
        var lctx = ctx; lctx.loop_depth += 1;
        ee_check_stmt(ec, m, a, s.a, lctx, scope_mark);
        ee_check_expr(ec, m, a, s.b, ctx);
    } else if s.kind == STMT_FOR {
        if (s.flags & SF_AWAIT) != 0 {
            model_error(m, DIAG_EARLY, s.pos, "for await requires an of clause");
        }
        let mark = ec.decls.len;
        if s.a >= 0 {
            if (s.flags & SF_INIT_EXPR) != 0 {
                ee_check_expr(ec, m, a, s.a, ctx);
            } else {
                let init_s = a.stmts[s.a];
                if init_s.kind == STMT_VAR {
                    let is_lex = init_s.flags == VK_LET || init_s.flags == VK_CONST;
                    for j in init_s.b {
                        let d = a.var_decls[init_s.a + j];
                        if init_s.flags == VK_CONST && d.init < 0 {
                            model_error(m, DIAG_EARLY, d.pos, "missing initializer in const declaration");
                        }
                        ee_collect_pat_decls(ec, m, a, d.pat, mark, is_lex, init_s.flags == VK_CONST, false, ctx.strict);
                    }
                    ee_check_enclosing_decls(ec, m, ctx, mark, init_s.flags);
                }
                ee_check_stmt(ec, m, a, s.a, ctx, mark);
            }
        }
        if s.b >= 0 { ee_check_expr(ec, m, a, s.b, ctx); }
        if s.c >= 0 { ee_check_expr(ec, m, a, s.c, ctx); }
        ee_check_single_stmt(m, a, s.d, ctx.strict, false);
        var lctx = ctx; lctx.loop_depth += 1;
        ee_check_stmt(ec, m, a, s.d, lctx, mark);
        ec.decls.resize(mark, EeDecl {});
    } else if s.kind == STMT_FOR_IN || s.kind == STMT_FOR_OF {
        if (s.flags & SF_AWAIT) != 0 && (!ctx.allow_await || s.kind != STMT_FOR_OF) {
            model_error(m, DIAG_EARLY, s.pos, "for await requires an async context and of");
        }
        let mark = ec.decls.len;
        let vk = s.flags & 3;
        if vk != VK_NONE {
            // Annex B permits an initializer only for a simple sloppy var in for-in.
            if s.d >= 0 && (s.kind == STMT_FOR_OF || ctx.strict || vk != VK_VAR || a.pats[s.a].kind != PAT_IDENT) {
                model_error(m, DIAG_EARLY, s.pos, "initializer not permitted in loop declaration");
            } else if s.d >= 0 {
                ee_check_expr(ec, m, a, s.d, ctx);
            }
            ee_collect_pat_decls(ec, m, a, s.a, mark, vk != VK_VAR, vk == VK_CONST, false, ctx.strict);
            ee_check_enclosing_decls(ec, m, ctx, mark, vk);
        } else if s.a >= 0 {
            if (a.pats[s.a].kind == PAT_EXPR && !ee_is_valid_assign_lhs(a, a.pats[s.a].a, !ctx.strict)) ||
               a.pats[s.a].kind == PAT_ASSIGN || (s.kind == STMT_FOR_OF && (s.flags & (SF_ASYNC_LHS | SF_AWAIT)) == SF_ASYNC_LHS) {
                model_error(m, DIAG_EARLY, s.pos, "invalid loop assignment target");
            }
        }
        ee_check_pat_exprs(ec, m, a, s.a, ctx);
        ee_check_expr(ec, m, a, s.b, ctx);
        ee_check_single_stmt(m, a, s.c, ctx.strict, false);
        var lctx = ctx; lctx.loop_depth += 1;
        ee_check_stmt(ec, m, a, s.c, lctx, mark);
        ec.decls.resize(mark, EeDecl {});
    } else if s.kind == STMT_SWITCH {
        ee_check_expr(ec, m, a, s.a, ctx);
        var sctx = ctx; sctx.switch_depth += 1;
        let mark = ec.decls.len;
        var def_count: i64 = 0;
        for i in s.c {
            let cs = a.cases[s.b + i];
            if cs.test_expr < 0 {
                def_count += 1;
                if def_count > 1 { model_error(m, DIAG_EARLY, cs.pos, "more than one default clause in switch"); }
            } else {
                ee_check_expr(ec, m, a, cs.test_expr, ctx);
            }
            for j in cs.stmts_len {
                let sid = a.ids[cs.stmts_start + j];
                if sid >= 0 && a.stmts[sid].resource != 0 && a.stmts[sid].kind == STMT_VAR {
                    model_error(m, DIAG_EARLY, a.stmts[sid].pos, "using declaration directly in switch clause");
                }
            }
            ee_register_list(ec, m, a, cs.stmts_start, cs.stmts_len, sctx, mark, true);
        }
        // All clauses share one lexical scope, including later clauses.
        for i in s.c {
            let cs = a.cases[s.b + i];
            for j in cs.stmts_len { ee_check_stmt(ec, m, a, a.ids[cs.stmts_start + j], sctx, mark); }
        }
        ec.decls.resize(mark, EeDecl {});
    } else if s.kind == STMT_BREAK {
        if s.a >= 0 {
            var found = false;
            ee_identifier(m, s.a, s.pos, ctx, a.is_module || ec.in_static_block);
            var i = ec.labels.len - 1;
            while i >= ctx.label_base {
                if ec.labels[i].atom == s.a { found = true; break; }
                i -= 1;
            }
            if !found { model_error(m, DIAG_EARLY, s.pos, "undefined break label"); }
        } else if ctx.loop_depth == 0 && ctx.switch_depth == 0 {
            model_error(m, DIAG_EARLY, s.pos, "illegal break statement");
        }
    } else if s.kind == STMT_CONTINUE {
        if s.a >= 0 {
            var found = false;
            ee_identifier(m, s.a, s.pos, ctx, a.is_module || ec.in_static_block);
            var i = ec.labels.len - 1;
            while i >= ctx.label_base {
                if ec.labels[i].atom == s.a {
                    if !ec.labels[i].is_loop {
                        model_error(m, DIAG_EARLY, s.pos, "continue label does not denote an iteration statement");
                    }
                    found = true;
                    break;
                }
                i -= 1;
            }
            if !found { model_error(m, DIAG_EARLY, s.pos, "undefined continue label"); }
        } else if ctx.loop_depth == 0 {
            model_error(m, DIAG_EARLY, s.pos, "illegal continue statement");
        }
    } else if s.kind == STMT_RETURN {
        if !ctx.in_func {
            model_error(m, DIAG_EARLY, s.pos, "illegal return statement outside function");
        }
        if s.a >= 0 { ee_check_expr(ec, m, a, s.a, ctx); }
    } else if s.kind == STMT_THROW {
        ee_check_expr(ec, m, a, s.a, ctx);
    } else if s.kind == STMT_TRY {
        ee_check_stmt(ec, m, a, s.a, ctx, scope_mark);
        if s.c >= 0 {
            let mark = ec.decls.len;
            if s.b >= 0 {
                // A simple catch parameter can be redeclared by var, but not by a lexical declaration.
                let pattern = a.pats[s.b].kind != PAT_IDENT;
                ee_collect_pat_decls(ec, m, a, s.b, mark, pattern, false, false, ctx.strict);
                ee_check_pat_exprs(ec, m, a, s.b, ctx);
            }
            let body = a.stmts[s.c];
            ee_check_stmt_list(ec, m, a, body.a, body.b, ctx, mark, true);
            ec.decls.resize(mark, EeDecl {});
        }
        if s.d >= 0 { ee_check_stmt(ec, m, a, s.d, ctx, scope_mark); }
    } else if s.kind == STMT_LABEL {
        ee_identifier(m, s.a, s.pos, ctx, a.is_module || ec.in_static_block);
        var i = ec.labels.len - 1;
        while i >= ctx.label_base {
            if ec.labels[i].atom == s.a {
                model_error(m, DIAG_EARLY, s.pos, "duplicate enclosing label");
                break;
            }
            i -= 1;
        }
        let lmark = ec.labels.len;
        ec.labels.push(EeLabel { atom: s.a, is_loop: ee_is_loop_stmt(a, s.b) });
        if s.b >= 0 && a.stmts[s.b].kind != STMT_LABEL {
            ee_check_single_stmt(m, a, s.b, ctx.strict, true);
        }
        ee_check_stmt(ec, m, a, s.b, ctx, scope_mark);
        ec.labels.resize(lmark, EeLabel {});
    } else if s.kind == STMT_FUNC {
        ee_check_func(ec, m, a, s.a, ctx);
    } else if s.kind == STMT_CLASS {
        ee_check_class(ec, m, a, s.a, ctx);
    } else if s.kind == STMT_WITH {
        if ctx.strict {
            model_error(m, DIAG_EARLY, s.pos, "strict mode code may not include a with statement");
        }
        ee_check_expr(ec, m, a, s.a, ctx);
        ee_check_single_stmt(m, a, s.b, ctx.strict, false);
        ee_check_stmt(ec, m, a, s.b, ctx, scope_mark);
    } else if s.kind == STMT_EXPORT_DEFAULT {
        if (s.flags & SF_EXPORT_STMT) != 0 {
            ee_check_stmt(ec, m, a, s.a, ctx, scope_mark);
        } else {
            ee_check_expr(ec, m, a, s.a, ctx);
        }
    } else if s.kind == STMT_EXPORT_DECL {
        if a.stmts[s.a].resource != 0 { model_error(m, DIAG_EARLY, s.pos, "cannot export a using declaration"); }
        ee_check_stmt(ec, m, a, s.a, ctx, scope_mark);
    }
}

fn check_early_errors(m: Model&, a: Ast&) -> bool {
    var ec = EeChecker {};
    ee_source_aliases(ec, m, a, 0, 0);
    // The same loop binding can receive constructors with different
    // grammars. Check each body against each possible constructor.
    for stmt in a.stmts {
        if stmt.kind != STMT_FOR_OF || stmt.a < 0 || (stmt.flags & 3) == 0 { continue; }
        let pat = a.pats[stmt.a];
        if pat.kind != PAT_IDENT || pat.a < 0 { continue; }
        let list = ee_source_list(a, stmt.b);
        if list < 0 { continue; }
        let array = a.exprs[list];
        for i in array.b {
            let item = a.ids[array.a + i];
            if item < 0 { continue; }
            ee_add_alias(ec, m, a, pat.a, item);
        }
    }
    for e in a.exprs {
        if e.kind != EXPR_MEMBER || (e.flags & EF_PRIVATE) != 0 { continue; }
        var atom = e.b;
        if (e.flags & EF_COMPUTED) != 0 {
            if atom < 0 || a.exprs[atom].kind != EXPR_STR { continue; }
            atom = a.exprs[atom].a;
        }
        if atom == ATOM_EVAL { ec.eval_member = true; }
        if atom >= 0 && model_atom_bytes(m, atom) == "createRealm" { a.realm_scripts = true; }
    }
    if !a.is_module && a.prelude >= 0 {
        let f = a.funcs[a.prelude];
        let body = a.stmts[f.body_stmt];
        let pre = EeCtx { owner: a.prelude, strict: (f.flags & FN_STRICT) != 0 };
        ee_check_stmt_list(ec, m, a, body.a, body.b, pre, 0, false);
        if m.has_error { return false; }
    }
    let ctx = EeCtx { strict: a.is_strict, in_func: false, loop_depth: 0, switch_depth: 0, allow_await: a.is_module };
    ee_check_stmt_list(ec, m, a, a.root_start, a.root_len, ctx, 0, a.is_module);
    for fid in a.agent_entries {
        let module_code = a.is_module;
        a.is_module = false;
        ee_check_func(ec, m, a, fid, EeCtx {});
        a.is_module = module_code;
    }
    if !m.has_error {
        ee_finish(ec, a);
        if ec.sites.len > 0 { ee_index_source_values(ec, m, a); }
        ee_forwarded_sources(ec, m, a);
        ee_native_eval_sources(ec, m, a);
        var index: i64 = 0;
        while index < ec.sites.len {
            let site = ec.sites[index];
            ee_compile_site(ec, m, a, site);
            // Direct source cannot use an indirect callback closure,
            // even when identical text occurs in both environments.
            if a.eval_callbacks >= 0 && site.kind == SOURCE_DIRECT {
                a.exprs[site.eid].source_kind = SOURCE_DIRECT;
            }
            index += 1;
        }
    }
    a.realm_scripts = a.realm_scripts && !a.is_module && a.prepared.len > 0;
    return ec.top_level_await;
}

fn ee_finish(ec: const EeChecker&, a: Ast&) {
    // Check single-statement grammar before introducing the implicit
    // block around each permitted if/else function declaration.
    for fid in ec.lexical_functions { a.funcs[fid].flags |= FN_LEXICAL_ONLY; }
    for sid in ec.branch_functions {
        let declaration = a.stmts[sid];
        let child = ast_add_stmt(a, declaration);
        let start = a.ids.len;
        a.ids.push(child);
        a.stmts[sid] = StmtNode { kind: STMT_BLOCK, a: start, b: 1, pos: declaration.pos };
    }
}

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
fn ee_first_target(mask: i64) -> i64 {
    if mask == 0 { return 0; }
    for i in SOURCE_SCRIPT {
        if (mask & (1 << (i + 1))) != 0 { return i + 1; }
    }
    return 0;
}

fn ee_source_target(ec: const EeChecker&, m: const Model&, a: const Ast&, target: ExprNode) -> i64 {
    return ee_first_target(ee_target_mask(ec, m, a, target));
}

// Commas, assignments and conditionals discard the Reference. Retain
// every potential grammar and let the evaluated callee select the body.
recursive fn ee_target_mask(ec: const EeChecker&, m: const Model&, a: const Ast&, target: ExprNode) -> i64 {
    if target.kind == EXPR_SEQ && target.b > 0 {
        return ee_target_mask(ec, m, a, a.exprs[a.ids[target.a + target.b - 1]]);
    }
    if target.kind == EXPR_ASSIGN && target.op == AOP_EQ && target.b >= 0 {
        return ee_target_mask(ec, m, a, a.exprs[target.b]);
    }
    if target.kind == EXPR_COND || target.kind == EXPR_LOGICAL {
        let left = if target.kind == EXPR_COND { target.b } else { target.a };
        let right = if target.kind == EXPR_COND { target.c } else { target.b };
        if left < 0 || right < 0 { return 0; }
        return ee_target_mask(ec, m, a, a.exprs[left]) | ee_target_mask(ec, m, a, a.exprs[right]);
    }
    if target.kind == EXPR_IDENT {
        if target.a == ATOM_EVAL { return 1 << SOURCE_INDIRECT; }
        if target.a == ATOM_FUNCTION { return 1 << SOURCE_FUNCTION; }
        if target.a >= 0 && target.a < ec.aliases.len { return ec.aliases[target.a]; }
        return 0;
    }
    let kind = ee_member_target(m, a, target);
    return if kind == 0 { 0 } else { 1 << kind };
}

// Computed property names are hints only. In particular neither the
// String constructor nor a property lookup can be folded away.
fn ee_code_units(m: const Model&, a: const Ast&, e: ExprNode, out: u8[>..]&) -> bool {
    if e.kind != EXPR_CALL || e.a < 0 || e.c > 256 { return false; }
    let method = a.exprs[e.a];
    if method.kind != EXPR_MEMBER || method.a < 0 || (method.flags & (EF_COMPUTED | EF_PRIVATE)) != 0 ||
       model_atom_bytes(m, method.b) != "fromCharCode" { return false; }
    let base = a.exprs[method.a];
    if base.kind != EXPR_IDENT || base.a != ATOM_STRING { return false; }
    for i in e.c {
        let item = a.exprs[a.ids[e.b + i]];
        if item.kind != EXPR_NUM || item.num < 0.0 || item.num > 65535.0 { return false; }
        lex_push_utf8(out, item.num as! i64);
    }
    return true;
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
    var exemplar = a.exprs[target.a];
    if exemplar.kind == EXPR_CALL && exemplar.c == 1 && exemplar.a >= 0 {
        let helper = a.exprs[exemplar.a];
        if helper.kind == EXPR_MEMBER && (helper.flags & EF_COMPUTED) == 0 &&
           model_atom_bytes(m, helper.b) == "getPrototypeOf" {
            exemplar = a.exprs[a.ids[exemplar.b]];
        }
    }
    var fid = if exemplar.kind == EXPR_FUNC { exemplar.a } else { -1 };
    if exemplar.kind == EXPR_CALL && exemplar.source_count == 1 && !source_constructor(exemplar.source_kind) {
        fid = ee_result_function(a, a.prepared[exemplar.source_first].fid);
    }
    if exemplar.kind == EXPR_IDENT {
        for i in a.funcs.len {
            let f = a.funcs[i];
            if f.name_atom == exemplar.a && (f.flags & (FN_METHOD | FN_EXPR | FN_GLOBAL_SOURCE)) == 0 {
                fid = i;
                break;
            }
        }
        if fid < 0 {
            for decl in a.var_decls {
                if decl.pat < 0 || decl.init < 0 || a.exprs[decl.init].kind != EXPR_FUNC { continue; }
                let pat = a.pats[decl.pat];
                if pat.kind == PAT_IDENT && pat.a == exemplar.a { fid = a.exprs[decl.init].a; break; }
            }
        }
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

fn ee_add_alias(ec: EeChecker&, m: const Model&, a: const Ast&, name: i64, value: i64) -> bool {
    if name < 0 || value < 0 { return false; }
    let mask = ee_target_mask(ec, m, a, a.exprs[value]);
    if mask == 0 { return false; }
    if ec.aliases.len <= name { ec.aliases.resize(m.atoms.len, 0); }
    let before = ec.aliases[name];
    ec.aliases[name] |= mask;
    return before != ec.aliases[name];
}

fn ee_source_aliases(ec: EeChecker&, m: const Model&, a: const Ast&, first: i64, exprs: i64) {
    // Declarations and assignments live in separate arenas. A second
    // pass picks up declarations referring to earlier assignments.
    for pass in 2 {
        for i in a.var_decls.len - first {
            let decl = a.var_decls[first + i];
            if decl.init < 0 || decl.pat < 0 { continue; }
            let pat = a.pats[decl.pat];
            if pat.kind == PAT_IDENT { ee_add_alias(ec, m, a, pat.a, decl.init); }
        }
        var changed = false;
        for i in a.exprs.len - exprs {
            let e = a.exprs[exprs + i];
            if e.kind != EXPR_ASSIGN || e.op != AOP_EQ || (e.flags & EF_PAT_TARGET) != 0 || e.a < 0 { continue; }
            let lhs = a.exprs[e.a];
            if lhs.kind == EXPR_IDENT && ee_add_alias(ec, m, a, lhs.a, e.b) { changed = true; }
        }
        if !changed { break; }
    }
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

// A parameter may receive a reference to an intrinsic. Use the call
// sites only to suggest a candidate, never to skip the identity check.
fn ee_parameter_targets(ec: const EeChecker&, m: const Model&, a: const Ast&, fid: i64, name: i64) -> i64 {
    let pos = ee_parameter(a, fid, name);
    if pos < 0 { return 0; }
    let fn_name = ee_function_name(a, fid, -1);
    var mask: i64 = 0;
    for outer in a.exprs {
        if outer.kind != EXPR_CALL || outer.a < 0 || outer.c <= pos { continue; }
        let callee = a.exprs[outer.a];
        if (callee.kind == EXPR_IDENT && callee.a == fn_name) || (callee.kind == EXPR_FUNC && callee.a == fid) {
            let arg = a.ids[outer.b + pos];
            if arg < 0 { continue; }
            mask |= ee_target_mask(ec, m, a, a.exprs[arg]);
        }
    }
    return mask;
}

fn ee_source_site(ec: EeChecker&, m: const Model&, a: const Ast&, eid: i64, ctx: EeCtx) {
    let call = a.exprs[eid];
    var target = a.exprs[call.a];
    let direct = target.kind == EXPR_IDENT && target.a == ATOM_EVAL && (call.flags & EF_OPTIONAL) == 0;
    var adapter: i64 = 0;
    if call.kind == EXPR_CALL && target.kind == EXPR_MEMBER && (target.flags & (EF_COMPUTED | EF_PRIVATE)) == 0 {
        let method = model_atom_bytes(m, target.b);
        if method == "call" {
            adapter = SOURCE_CALL;
            target = a.exprs[target.a];
        } else if method == "construct" && call.c >= 2 {
            adapter = SOURCE_CONSTRUCT;
            target = a.exprs[a.ids[call.b]];
        } else if method == "apply" && call.c >= 2 {
            target = a.exprs[target.a];
            adapter = SOURCE_APPLY;
            if call.c >= 3 && ee_source_target(ec, m, a, target) == 0 {
                adapter = SOURCE_REFLECT_APPLY;
                target = a.exprs[a.ids[call.b]];
            }
        }
    }
    var targets = ee_target_mask(ec, m, a, target);
    if targets == 0 && target.kind == EXPR_IDENT && ctx.owner >= 0 && !ec.literals_only && call.c > 0 {
        for i in ec.enclosing.len {
            let fid = ec.enclosing[ec.enclosing.len - 1 - i];
            if ee_parameter(a, fid, target.a) < 0 { continue; }
            targets = ee_parameter_targets(ec, m, a, fid, target.a);
            break;
        }
    }
    let constructors = targets & (15 << SOURCE_FUNCTION);
    if adapter == SOURCE_CONSTRUCT || call.kind == EXPR_NEW { targets = constructors; }
    // Constructors consume the entire list. An indirect eval sharing
    // this site uses just its first argument.
    var kind = ee_first_target(if constructors != 0 { constructors } else { targets });
    if kind == 0 { return; }
    var argc = call.c;
    if adapter == SOURCE_CALL && argc > 0 { argc -= 1; }
    if adapter >= SOURCE_APPLY {
        // A fresh, dense literal list cannot escape before the call.
        // Holes and spreads require observable indexed reads.
        let index = if adapter == SOURCE_REFLECT_APPLY { 2 } else { 1 };
        let list = a.exprs[a.ids[call.b + index]];
        if list.kind != EXPR_ARRAY { return; }
        argc = list.b;
        for i in argc {
            let item = a.ids[list.a + i];
            if item < 0 || a.exprs[item].kind == EXPR_SPREAD { return; }
        }
    }
    if !source_constructor(kind) {
        if argc == 0 || call.kind != EXPR_CALL { return; }
        if direct { kind = SOURCE_DIRECT; }
    }
    for i in call.c {
        let arg = a.ids[call.b + i];
        if arg < 0 { return; }
        if a.exprs[arg].kind == EXPR_SPREAD && adapter != 0 { return; }
    }
    var site = SourceSite { targets: targets, adapter: adapter, caller: ctx.owner, literals_only: ec.literals_only, eid: eid, kind: kind };
    if kind == SOURCE_DIRECT {
        site.context.owner = ctx.owner;
        site.context.strict = ctx.strict;
        site.context.allow_super_call = ctx.allow_super_call;
        site.context.allow_super_property = ctx.allow_super_property;
        site.context.allow_new_target = ctx.allow_new_target;
        site.context.forbid_arguments = ctx.forbid_arguments;
        site.first = ec.site_private.len;
        site.count = ec.private_props.len;
        for idx in ec.private_props { ec.site_private.push(idx); }
    }
    ec.sites.push(site);
}

// Parse the two grammars with hard boundaries. A closing delimiter or
// comment in a parameter cannot consume part of the function body.
fn ee_constructor_source(m: Model&, a: Ast&, args: const i64[:], kind: i64) -> i64 {
    let start = m.src.len;
    let async_fn = kind == SOURCE_ASYNC || kind == SOURCE_ASYNC_GENERATOR;
    let gen_fn = kind == SOURCE_GENERATOR || kind == SOURCE_ASYNC_GENERATOR;
    if async_fn { m.src.append("async "); }
    m.src.append("function");
    if gen_fn { m.src.push('*'); }
    m.src.append(" anonymous");
    let offset = m.src.len;
    m.src.push('(');
    var text: u8[>..] = [];
    for i in args.len {
        if i + 1 == args.len { break; }
        if i > 0 { text.push(','); }
        text.append(model_atom_bytes(m, args[i]));
    }
    m.src.append(text[..]);
    m.src.append("\n)");
    let boundary = m.src.len;
    m.src.append(" {\n");
    if args.len > 0 { m.src.append(model_atom_bytes(m, args[args.len - 1])); }
    m.src.append("\n}");
    var l = Lexer {};
    l.source_start = offset;
    l.pos = offset;
    l.cur = lex_scan_one(l, m);
    let st = ParserState { in_async: async_fn, in_gen: gen_fn, in_func: true };
    let params, count = parse_param_list(l, m, a, st);
    if m.has_error { return -1; }
    if l.previous_end != boundary || l.cur.start != boundary + 1 {
        model_error(m, DIAG_SYNTAX, start, "invalid function parameters");
        return -1;
    }
    let body, strict = parse_func_body(l, m, a, st);
    if l.previous_end != m.src.len { model_error(m, DIAG_SYNTAX, start, "invalid function body"); }
    // "anonymous" is the display name, not a local self-binding.
    let name = model_intern(m, "anonymous");
    var flags = FN_GLOBAL_SOURCE;
    if strict { flags |= FN_STRICT; }
    if async_fn { flags |= FN_ASYNC; }
    if gen_fn { flags |= FN_GEN; }
    return ast_add_func(a, FuncNode { name_atom: name, params_start: params, params_len: count, body_stmt: body,
        flags: flags, pos: start, source_start: start, source_end: m.src.len });
}

fn ee_parse_source(parent: EeChecker&, m: Model&, a: Ast&, site: SourceSite, args: const i64[:]) -> i64 {
    let root_start = a.root_start;
    let root_len = a.root_len;
    let module_code = a.is_module;
    let strict = a.is_strict;
    let defer_before = a.has_defer;
    let source_end = m.src.len;
    let exprs = a.exprs.len;
    let funcs = a.funcs.len;
    let classes = a.classes.len;
    let stmts = a.stmts.len;
    let decls = a.var_decls.len;
    let props = a.props.len;
    let pats = a.pats.len;
    let pat_props = a.pat_props.len;
    let cases = a.cases.len;
    let ids = a.ids.len;
    let exports = a.exports.len;
    let requests = a.requests.len;
    a.is_module = false;
    a.is_strict = false;
    m.src.push(10);
    let offset = m.src.len;
    var check = EeChecker { literals_only: true };
    if site.kind == SOURCE_DIRECT {
        check.aliases.append(parent.aliases[..]);
        check.eval_member = parent.eval_member;
    }
    var fid: i64 = -1;
    if source_constructor(site.kind) {
        fid = ee_constructor_source(m, a, args, site.kind);
        if !m.has_error { ee_source_aliases(check, m, a, decls, exprs); }
        if !m.has_error { ee_check_func(check, m, a, fid, EeCtx {}); }
    } else {
        for i in site.count { check.private_props.push(parent.site_private[site.first + i]); }
        m.src.append(model_atom_bytes(m, args[0]));
        var ctx = site.context;
        parse_program(m, a, CompileOptions { strict_script: ctx.strict }, offset);
        if !m.has_error {
            ee_source_aliases(check, m, a, decls, exprs);
            ctx.strict = a.is_strict;
            ee_check_stmt_list(check, m, a, a.root_start, a.root_len, ctx, 0, false);
            let block_id = ast_add_stmt(a, StmtNode { kind: STMT_BLOCK, a: a.root_start, b: a.root_len, pos: offset });
            var flags = FN_EVAL | FN_ARROW;
            if site.kind != SOURCE_DIRECT { flags = FN_EVAL | FN_GLOBAL_SOURCE; }
            if site.kind == SOURCE_SCRIPT { flags |= FN_SCRIPT_SOURCE; }
            if ctx.strict { flags |= FN_STRICT; }
            fid = ast_add_func(a, FuncNode { body_stmt: block_id, flags: flags, pos: offset });
        }
    }
    a.root_start = root_start;
    a.root_len = root_len;
    a.is_strict = strict;
    a.is_module = module_code;
    if m.has_error {
        let syntax = m.diags[0].kind == DIAG_SYNTAX || m.diags[0].kind == DIAG_EARLY;
        m.has_error = false;
        m.diags.resize(0, Diagnostic {});
        m.diag_bytes.resize(0, 0);
        m.src.resize(source_end, 0);
        a.has_defer = defer_before;
        a.exprs.resize(exprs, ExprNode {});
        a.funcs.resize(funcs, FuncNode {});
        a.classes.resize(classes, ClassNode {});
        a.stmts.resize(stmts, StmtNode {});
        a.var_decls.resize(decls, VarDecl {});
        a.props.resize(props, PropNode {});
        a.pats.resize(pats, PatNode {});
        a.pat_props.resize(pat_props, PatProp {});
        a.cases.resize(cases, SwitchCaseNode {});
        a.ids.resize(ids, 0);
        a.exports.resize(exports, ModuleExport {});
        a.requests.resize(requests, ModuleRequest {});
        if !syntax { return -2; }
        fid = -1;
    } else {
        if site.kind == SOURCE_DIRECT && site.context.owner >= 0 && (a.funcs[fid].flags & FN_STRICT) == 0 {
            a.funcs[site.context.owner].flags |= FN_EVAL_SCOPE;
        }
        ee_finish(check, a);
        // Link a script's final function expression to invocations of
        // its result in the original program. Never follow speculative
        // source recursively, even if a string contains a call to itself.
        let returned = if site.literals_only || source_constructor(site.kind) { -1 } else { ee_result_function(a, fid) };
        for nested in check.sites {
            var next = nested;
            next.depth = site.depth + 1;
            next.decl_start = decls;
            next.decl_end = a.var_decls.len;
            if returned >= 0 && nested.caller == returned { next.returned_by = site.eid; }
            next.first += parent.site_private.len;
            parent.sites.push(next);
        }
        for idx in check.site_private { parent.site_private.push(idx); }
    }
    return fid;
}

fn ee_prepare_source(parent: EeChecker&, m: Model&, a: Ast&, site: SourceSite, args: const i64[:], needs_check: bool) {
    let fid = ee_parse_source(parent, m, a, site, args);
    if fid == -2 { return; }
    a.exprs[site.eid].source_adapter = site.adapter;
    a.exprs[site.eid].source_kind = site.kind;
    a.exprs[site.eid].source_count += 1;
    let first = a.source_args.len;
    if needs_check { for arg in args { a.source_args.push(arg); } }
    let count = a.source_args.len - first;
    a.prepared.push(PreparedSource { fid: fid, first: first, count: count });
    if source_constructor(site.kind) {
        for i in 5 {
            let kind = SOURCE_INDIRECT + i;
            if kind == site.kind || (site.targets & (1 << kind)) == 0 { continue; }
            if kind == SOURCE_INDIRECT && args.len == 0 { continue; }
            var other = site;
            other.kind = kind;
            let end = if kind == SOURCE_INDIRECT { 1 } else { args.len };
            let alt = ee_parse_source(parent, m, a, other, args[..end]);
            if alt == -2 { continue; }
            a.exprs[site.eid].source_count += 1;
            let checks = if needs_check { end } else { 0 };
            a.prepared.push(PreparedSource { alternative: kind, fid: alt, first: first, count: checks });
        }
    }
    // The Reference name alone does not establish a direct eval. A
    // different realm's intrinsic has its own global grammar and cannot
    // inherit strictness, private names or the caller's lexical cells.
    if parent.eval_member && site.kind == SOURCE_DIRECT && !site.literals_only {
        let other = SourceSite { literals_only: true, eid: site.eid, kind: SOURCE_INDIRECT };
        let foreign = ee_parse_source(parent, m, a, other, args);
        if foreign != -2 {
            a.exprs[site.eid].source_count += 1;
            a.prepared.push(PreparedSource { foreign: true, fid: foreign, first: first, count: count });
        }
    }
}

// Discover finite strings from declaration initializers or the literal
// arguments of calls to the enclosing function. These are candidates,
// never facts about runtime bindings. Only exact argument matches can
// enter their compiled bodies. Keep speculative expansion out of nested
// source so a string that evaluates itself cannot expand recursively.
recursive fn ee_source_name(a: const Ast&, eid: i64) -> i64 {
    let e = a.exprs[eid];
    if e.kind == EXPR_IDENT { return e.a; }
    if e.kind == EXPR_MEMBER && (e.flags & (EF_COMPUTED | EF_PRIVATE)) == 0 && a.exprs[e.a].kind == EXPR_IDENT {
        return a.exprs[e.a].a;
    }
    if e.kind == EXPR_BINARY && e.op == BOP_ADD {
        let left = ee_source_name(a, e.a);
        if left >= 0 { return left; }
        return ee_source_name(a, e.b);
    }
    if e.kind == EXPR_TEMPLATE && e.b > 1 { return ee_source_name(a, a.ids[e.a + 1]); }
    return -1;
}

fn ee_source_args(a: const Ast&, site: SourceSite) -> ExprNode {
    var call = a.exprs[site.eid];
    if site.adapter == SOURCE_CALL && call.c > 0 { call.b += 1; call.c -= 1; }
    if site.adapter >= SOURCE_APPLY {
        let index = if site.adapter == SOURCE_REFLECT_APPLY { 2 } else { 1 };
        let list = a.exprs[a.ids[call.b + index]];
        call.b = list.a;
        call.c = list.b;
    }
    return call;
}

// Guess only text which is present in the input. Observable ToString
// runs on the real arguments before comparing these candidates. A
// replacement method, getter or exception always keeps its effects.
fn ee_constructor_text(m: const Model&, a: const Ast&, eid: i64, out: u8[>..]&) -> bool {
    var e = a.exprs[eid];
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
    if e.kind == EXPR_UNARY && e.op == UOP_VOID { out.append("undefined"); return true; }
    if e.kind == EXPR_STR { out.append(model_atom_bytes(m, e.a)); return true; }
    if e.kind == EXPR_NULL { out.append("null"); return true; }
    if e.kind == EXPR_BOOL {
        if e.a == 0 { out.append("false"); } else { out.append("true"); }
        return true;
    }
    if e.kind == EXPR_NUM && e.num >= 0.0 && e.num <= 9007199254740991.0 {
        let n = e.num as i64;
        if n as f64 == e.num { format(out, n); return true; }
    }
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
        return ee_literal_text(m, a, result, SourceInput {}, out);
    }
    out.append("[object Object]");
    return true;
}

fn ee_source_candidate(parent: EeChecker&, m: Model&, a: Ast&, site: SourceSite, input: SourceInput, needs_check: bool) -> bool {
    let call = ee_source_args(a, site);
    let count = if source_constructor(site.kind) { call.c } else { 1 };
    var args: i64[>..] = [];
    var buffer: u8[>..] = [];
    for i in count {
        buffer.resize(0, 0);
        let arg = a.ids[call.b + i];
        if !ee_literal_text(m, a, arg, input, buffer) {
            buffer.resize(0, 0);
            if !needs_check || input.caller >= 0 || !source_constructor(site.kind) || !ee_constructor_text(m, a, arg, buffer) { return false; }
        }
        let atom = model_intern(m, buffer[..]);
        args.push(atom);
    }
    ee_add_source(parent, m, a, site, args[..], needs_check);
    return true;
}

fn ee_add_source(parent: EeChecker&, m: Model&, a: Ast&, site: SourceSite, args: const i64[:], needs_check: bool) {
    let count = args.len;
    let call = a.exprs[site.eid];
    for i in call.source_count {
        let entry = a.prepared[call.source_first + i];
        if entry.count != count { continue; }
        var same = true;
        for j in entry.count {
            if a.source_args[entry.first + j] != args[j] { same = false; break; }
        }
        if same { return; }
    }
    ee_prepare_source(parent, m, a, site, args, needs_check);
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

fn ee_array_sources(ec: EeChecker&, m: Model&, a: Ast&, site: SourceSite, name: i64, list: i64) {
    let source = ee_source_list(a, list);
    if source < 0 { return; }
    let array = a.exprs[source];
    for i in array.b {
        let value = a.ids[array.a + i];
        if value >= 0 { ee_source_candidate(ec, m, a, site, SourceInput { name: name, value: value }, true); }
    }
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

fn ee_loop_candidates(ec: EeChecker&, m: Model&, a: Ast&, site: SourceSite, input: SourceInput, id: i64) {
    var trial = input;
    var lists: i64[3] = [-1, -1, -1];
    var positions: i64[3] = [-1, -1, -1];
    var columns: i64[3] = [-1, -1, -1];
    var length: i64 = 0;
    var count: i64 = 1;
    for sid in ec.source_loops {
        let stmt = a.stmts[sid];
        if stmt.pos > a.exprs[id].pos || stmt.loop_end <= a.exprs[id].pos { continue; }
        let pattern = a.pats[stmt.a];
        let width = if pattern.kind == PAT_ARRAY { pattern.b } else { 1 };
        for col in width {
            let pid = if pattern.kind == PAT_ARRAY { a.ids[pattern.a + col] } else { stmt.a };
            if pid < 0 { continue; }
            let pat = a.pats[pid];
            if pat.kind != PAT_IDENT || !ee_loop_reference(a, id, pat.a) { continue; }
            let list = ee_source_list(a, stmt.b);
            if list < 0 || a.exprs[list].b == 0 { continue; }
            var slot = length;
            for i in length { if trial.loop_names[i] == pat.a { slot = i; } }
            if slot == lists.len { return; }
            if positions[slot] >= stmt.pos { continue; }
            positions[slot] = stmt.pos;
            lists[slot] = list;
            columns[slot] = if pattern.kind == PAT_ARRAY { col } else { -1 };
            trial.loop_names[slot] = pat.a;
            if slot == length { length += 1; }
        }
    }
    if length == 0 { return; }
    // Destructured bindings share a row. Do not mix columns of
    // different rows, even though a text guard would reject them.
    var strides: i64[3] = [0, 0, 0];
    for j in length {
        for k in j {
            if positions[k] == positions[j] { strides[j] = strides[k]; break; }
        }
        if strides[j] != 0 { continue; }
        strides[j] = count;
        count *= a.exprs[lists[j]].b;
        if count > 256 { return; }
    }
    for i in count {
        for j in length {
            let array = a.exprs[lists[j]];
            var value = a.ids[array.a + (i / strides[j]) % array.b];
            if columns[j] >= 0 {
                let row = ee_source_list(a, value);
                value = -1;
                if row >= 0 && columns[j] < a.exprs[row].b {
                    value = a.ids[a.exprs[row].a + columns[j]];
                }
            }
            trial.loop_values[j] = value;
        }
        ee_source_candidate(ec, m, a, site, trial, true);
    }
}

// Include alternatives from plain assignments and indexed reads of
// literal arrays. Only one substitution is made at a time.
fn ee_call_candidates(ec: EeChecker&, m: Model&, a: Ast&, site: SourceSite, input: SourceInput, end: i64) {
    if ee_source_candidate(ec, m, a, site, input, true) || site.literals_only { return; }
    let call = a.exprs[input.call];
    var trial = input;
    for j in call.c {
        let id = a.ids[call.b + j];
        if id < 0 { continue; }
        let arg = a.exprs[id];
        ee_loop_candidates(ec, m, a, site, input, id);
        trial.replace_expr = id;
        var name: i64 = -1;
        if arg.kind == EXPR_IDENT {
            name = arg.a;
            for k in end {
                let assignment = a.exprs[k];
                if assignment.kind != EXPR_ASSIGN || assignment.op != AOP_EQ || (assignment.flags & EF_PAT_TARGET) != 0 || assignment.a < 0 { continue; }
                let lhs = a.exprs[assignment.a];
                if lhs.kind != EXPR_IDENT || lhs.a != name { continue; }
                trial.replacement = assignment.b;
                ee_source_candidate(ec, m, a, site, trial, true);
            }
        } else if arg.kind == EXPR_MEMBER && (arg.flags & EF_COMPUTED) != 0 && a.exprs[arg.a].kind == EXPR_IDENT {
            name = a.exprs[arg.a].a;
        } else {
            name = ee_source_name(a, id);
            trial.replace_expr = -1;
        }
        if name < 0 { continue; }
        let decls = a.var_decls.len;
        for k in decls {
            let decl = a.var_decls[k];
            if decl.pat < 0 || decl.init < 0 { continue; }
            let pat = a.pats[decl.pat];
            if pat.kind != PAT_IDENT || pat.a != name { continue; }
            let value = a.exprs[decl.init];
            if trial.replace_expr < 0 {
                var compound = input;
                compound.loop_names[0] = name;
                compound.loop_values[0] = decl.init;
                ee_source_candidate(ec, m, a, site, compound, true);
            } else if arg.kind == EXPR_IDENT {
                trial.replacement = decl.init;
                ee_source_candidate(ec, m, a, site, trial, true);
            } else if value.kind == EXPR_ARRAY {
                for n in value.b {
                    trial.replacement = a.ids[value.a + n];
                    ee_source_candidate(ec, m, a, site, trial, true);
                }
            }
        }
    }
}

// Follow one callback edge. For run(text, check) where run calls
// check(prefix + text), evaluate that argument using the literals at
// the call to run. The callback can itself be a returned function.
// This traversal has a fixed depth and never executes the helper.
fn ee_callback_sources(ec: EeChecker&, m: Model&, a: Ast&, site: SourceSite, name: i64, fid: i64, fn_name: i64, param: i64, end: i64) {
    var factory: i64 = -1;
    for i in a.funcs.len {
        if ee_result_function(a, i) == fid { factory = ee_function_name(a, i, -1); break; }
    }
    if factory < 0 && fn_name < 0 { return; }
    let funcs = a.funcs.len;
    for i in end {
        let outer = a.exprs[i];
        if outer.kind != EXPR_CALL || outer.a < 0 { continue; }
        let target = a.exprs[outer.a];
        if factory >= 0 && target.kind == EXPR_IDENT {
            // A returned closure is often saved to a local before it
            // receives the string. Each invocation still captures its
            // own activation, even for the same prepared text.
            let decls = a.var_decls.len;
            for k in decls {
                let decl = a.var_decls[k];
                if decl.pat < 0 || decl.init < 0 { continue; }
                let pat = a.pats[decl.pat];
                if pat.kind != PAT_IDENT || pat.a != target.a { continue; }
                let init = a.exprs[decl.init];
                if init.kind != EXPR_CALL || init.a < 0 { continue; }
                let maker = a.exprs[init.a];
                if maker.kind != EXPR_IDENT || maker.a != factory { continue; }
                ee_call_candidates(ec, m, a, site, SourceInput { helpers: true, caller: fid, call: i }, end);
                break;
            }
        }
        if factory >= 0 && target.kind == EXPR_CALL && target.a >= 0 {
            let maker = a.exprs[target.a];
            if maker.kind == EXPR_IDENT && maker.a == factory {
                ee_call_candidates(ec, m, a, site, SourceInput { helpers: true, caller: fid, call: i }, end);
            }
        }
        if outer.c < 2 { continue; }
        if target.kind != EXPR_IDENT && target.kind != EXPR_FUNC { continue; }
        for j in outer.c {
            let item = a.ids[outer.b + j];
            if item < 0 { continue; }
            let arg = a.exprs[item];
            var matches = arg.kind == EXPR_IDENT && arg.a == fn_name;
            if factory >= 0 && arg.kind == EXPR_CALL && arg.a >= 0 {
                let maker = a.exprs[arg.a];
                matches = maker.kind == EXPR_IDENT && maker.a == factory;
            }
            if !matches { continue; }
            for k in funcs {
                let helper = a.funcs[k];
                if j >= helper.params_len { continue; }
                if target.kind == EXPR_IDENT && target.a != helper.name_atom { continue; }
                if target.kind == EXPR_FUNC && target.a != k { continue; }
                let cb = a.pats[a.ids[helper.params_start + j]];
                if cb.kind != PAT_IDENT { continue; }
                for n in end {
                    let invoke = a.exprs[n];
                    if invoke.kind != EXPR_CALL || invoke.a < 0 || invoke.c <= param { continue; }
                    if invoke.pos < helper.source_start || invoke.pos >= helper.source_end { continue; }
                    let callee = a.exprs[invoke.a];
                    if callee.kind != EXPR_IDENT || callee.a != cb.a { continue; }
                    let value = a.ids[invoke.b + param];
                    if value < 0 { continue; }
                    ee_call_candidates(ec, m, a, site, SourceInput { helpers: true, name: name, value: value, caller: k, call: i }, end);
                }
            }
        }
    }
}

fn ee_function_sources(ec: EeChecker&, m: Model&, a: Ast&, site: SourceSite, name: i64, fid: i64, end: i64, binding: SourceInput) {
    let param = ee_parameter(a, fid, name);
    if param < 0 { return; }
    let fn_name = ee_function_name(a, fid, site.returned_by);
    if binding.name < 0 && !site.literals_only { ee_callback_sources(ec, m, a, site, name, fid, fn_name, param, end); }
    for i in end {
        let outer = a.exprs[i];
        if (outer.kind != EXPR_CALL && outer.kind != EXPR_NEW) || outer.a < 0 { continue; }
        var trial = binding;
        trial.helpers = !site.literals_only;
        trial.caller = fid;
        trial.call = i;
        let target = a.exprs[outer.a];
        if (target.kind == EXPR_IDENT && target.a == fn_name) || (target.kind == EXPR_FUNC && target.a == fid) || outer.a == site.returned_by {
            ee_call_candidates(ec, m, a, site, trial, end);
        } else if target.kind == EXPR_MEMBER && (target.flags & (EF_COMPUTED | EF_PRIVATE)) == 0 &&
                  model_atom_bytes(m, target.b) == "call" && a.exprs[target.a].kind == EXPR_IDENT && a.exprs[target.a].a == fn_name {
            trial.offset = 1;
            ee_call_candidates(ec, m, a, site, trial, end);
        }
        if binding.name >= 0 || param != 0 || target.kind != EXPR_MEMBER || outer.c == 0 || (target.flags & EF_COMPUTED) != 0 { continue; }
        let arg = a.ids[outer.b];
        if arg < 0 { continue; }
        let callback = a.exprs[arg];
        if !((callback.kind == EXPR_FUNC && callback.a == fid) || (callback.kind == EXPR_IDENT && callback.a == fn_name)) { continue; }
        let method = model_atom_bytes(m, target.b);
        if method == "forEach" || method == "map" || method == "filter" || method == "some" || method == "every" {
            ee_array_sources(ec, m, a, site, name, target.a);
        }
    }
}

fn ee_spread_candidate(ec: EeChecker&, m: Model&, a: Ast&, site: SourceSite, eid: i64) {
    var text: u8[>..] = [];
    if !ee_literal_text(m, a, eid, SourceInput {}, text) { return; }
    let atom = model_intern(m, text[..]);
    let call = a.exprs[site.eid];
    for j in call.source_count {
        if a.source_args[a.prepared[call.source_first + j].first] == atom { return; }
    }
    let args: i64[1] = [atom];
    ee_prepare_source(ec, m, a, site, args[..], true);
}

// A custom iterator may yield literal text directly or read it from
// an array. This only discovers candidates from the iterator's source.
// Always run the real iterator, including its final next() and errors.
fn ee_iterator_values(ec: EeChecker&, m: Model&, a: Ast&, site: SourceSite, fid: i64) {
    let f = a.funcs[fid];
    let end = a.exprs.len;
    for i in end {
        let e = a.exprs[i];
        if e.pos < f.source_start || e.pos >= f.source_end { continue; }
        if e.kind == EXPR_YIELD { ee_spread_candidate(ec, m, a, site, e.a); }
        if e.kind != EXPR_OBJECT { continue; }
        for j in e.b {
            let item = a.props[e.a+j];
            if item.kind != PROP_DATA || item.key_atom != ATOM_VALUE || item.val_expr < 0 { continue; }
            let value = a.exprs[item.val_expr];
            if value.kind != EXPR_MEMBER || (value.flags & EF_COMPUTED) == 0 || a.exprs[value.a].kind != EXPR_IDENT {
                ee_spread_candidate(ec, m, a, site, item.val_expr);
                continue;
            }
            let name = a.exprs[value.a].a;
            let decls = a.var_decls.len;
            for k in decls {
                let decl = a.var_decls[k];
                if decl.pat < 0 || decl.init < 0 { continue; }
                let pat = a.pats[decl.pat];
                let array = a.exprs[decl.init];
                if pat.kind != PAT_IDENT || pat.a != name || array.kind != EXPR_ARRAY { continue; }
                for n in array.b { ee_spread_candidate(ec, m, a, site, a.ids[array.a + n]); }
            }
        }
    }
}

fn ee_spread_iterable(ec: EeChecker&, m: Model&, a: Ast&, site: SourceSite, value: ExprNode) {
    if value.kind == EXPR_ARRAY && value.b > 0 { ee_spread_candidate(ec, m, a, site, a.ids[value.a]); }
    if site.literals_only { return; }
    if value.kind == EXPR_CALL && value.a >= 0 && a.exprs[value.a].kind == EXPR_IDENT {
        let name = a.exprs[value.a].a;
        let funcs = a.funcs.len;
        for fid in funcs {
            if a.funcs[fid].name_atom == name && (a.funcs[fid].flags & FN_GEN) != 0 { ee_iterator_values(ec, m, a, site, fid); }
        }
    }
    if value.kind != EXPR_IDENT { return; }
    let end = a.exprs.len;
    for i in end {
        let expr = a.exprs[i];
        if expr.kind != EXPR_ASSIGN || expr.a < 0 || expr.b < 0 || (expr.flags & EF_PAT_TARGET) != 0 { continue; }
        let lhs = a.exprs[expr.a];
        let rhs = a.exprs[expr.b];
        if lhs.kind != EXPR_MEMBER || (lhs.flags & EF_COMPUTED) == 0 || rhs.kind != EXPR_FUNC { continue; }
        let obj = a.exprs[lhs.a];
        let key = a.exprs[lhs.b];
        if obj.kind == EXPR_IDENT && obj.a == value.a && key.kind == EXPR_MEMBER &&
           (key.flags & EF_COMPUTED) == 0 && key.b == ATOM_ITERATOR {
            ee_iterator_values(ec, m, a, site, rhs.a);
        }
    }
}

// Flatten only strings from known argument lists. Iterator calls
// still run in the output, followed by length and element guards.
fn ee_constructor_list(ec: EeChecker&, m: Model&, a: Ast&, site: SourceSite, name: i64, row: i64) {
    let call = a.exprs[site.eid];
    var args: i64[>..] = [];
    var buffer: u8[>..] = [];
    for i in call.c {
        let id = a.ids[call.b + i];
        let arg = a.exprs[id];
        var start = call.b + i;
        var count: i64 = 1;
        if arg.kind == EXPR_SPREAD {
            let item = a.exprs[arg.a];
            let list = if item.kind == EXPR_IDENT && item.a == name { row } else { ee_source_list(a, arg.a) };
            if list < 0 { return; }
            start = a.exprs[list].a;
            count = a.exprs[list].b;
        }
        for j in count {
            buffer.resize(0, 0);
            if !ee_literal_text(m, a, a.ids[start + j], SourceInput {}, buffer) { return; }
            let atom = model_intern(m, buffer[..]);
            args.push(atom);
        }
    }
    if args.len > 0 { ee_add_source(ec, m, a, site, args[..], true); }
}

// Prepare strings read from a list or a column of a literal table.
// The real indexed read is retained, including any accessor effects.
fn ee_index_sources(ec: EeChecker&, m: Model&, a: Ast&, site: SourceSite, id: i64) {
    let arg = a.exprs[id];
    if arg.kind != EXPR_MEMBER || (arg.flags & EF_COMPUTED) == 0 || arg.a < 0 || arg.b < 0 { return; }
    let base = a.exprs[arg.a];
    var list = ee_source_list(a, arg.a);
    var column: i64 = -1;
    if list < 0 {
        let key = a.exprs[arg.b];
        if key.kind != EXPR_NUM || key.num < 0.0 || key.num > 4294967294.0 { return; }
        column = key.num as! i64;
        if base.kind == EXPR_MEMBER && (base.flags & EF_COMPUTED) != 0 {
            list = ee_source_list(a, base.a);
        } else if base.kind == EXPR_IDENT {
            for stmt in a.stmts {
                if stmt.kind != STMT_FOR_OF || stmt.a < 0 || (stmt.flags & 3) == 0 { continue; }
                let pat = a.pats[stmt.a];
                if pat.kind == PAT_IDENT && pat.a == base.a { list = ee_source_list(a, stmt.b); }
            }
        }
    }
    if list < 0 { return; }
    let array = a.exprs[list];
    for i in array.b {
        var item = a.ids[array.a + i];
        if column >= 0 {
            let row = ee_source_list(a, item);
            if row < 0 || a.exprs[row].b <= column { continue; }
            item = a.ids[a.exprs[row].a + column];
        }
        if item >= 0 { ee_source_candidate(ec, m, a, site, SourceInput { replace_expr: id, replacement: item }, true); }
    }
}

// Index the original program once. Looking up potential values by
// name avoids scanning all declarations and assignments at every site.
// In particular, do not feed generated script declarations back into
// speculative analysis of unrelated sites in the enclosing program.
fn ee_index_source_values(ec: EeChecker&, m: const Model&, a: const Ast&) {
    ec.source_heads.resize(m.atoms.len, -1);
    ec.param_heads.resize(m.atoms.len, -1);
    ec.call_heads.resize(m.atoms.len, -1);
    for fid in a.funcs.len {
        let f = a.funcs[fid];
        if f.name_atom < 0 { continue; }
        for slot in f.params_len {
            var pat = a.pats[a.ids[f.params_start + slot]];
            if pat.kind == PAT_ASSIGN { pat = a.pats[pat.a]; }
            if pat.kind != PAT_IDENT || pat.a < 0 { continue; }
            ec.source_params.push(SourceParam { fid: fid, slot: slot, next: ec.param_heads[pat.a] });
            ec.param_heads[pat.a] = ec.source_params.len - 1;
        }
    }
    for i in a.stmts.len {
        let stmt = a.stmts[i];
        if stmt.kind == STMT_FOR_OF && (stmt.flags & 3) != 0 && stmt.a >= 0 { ec.source_loops.push(i); }
    }
    for i in a.var_decls.len {
        let idx = a.var_decls.len - 1 - i;
        let decl = a.var_decls[idx];
        if decl.init < 0 || decl.pat < 0 { continue; }
        let pat = a.pats[decl.pat];
        if pat.kind != PAT_IDENT || pat.a < 0 { continue; }
        ec.source_values.push(SourceValue { expr: decl.init, next: ec.source_heads[pat.a] });
        ec.source_heads[pat.a] = ec.source_values.len - 1;
    }
    for i in a.exprs.len {
        let id = a.exprs.len - 1 - i;
        let assignment = a.exprs[id];
        if (assignment.kind == EXPR_CALL || assignment.kind == EXPR_NEW) && assignment.a >= 0 {
            let target = a.exprs[assignment.a];
            if target.kind == EXPR_IDENT && target.a >= 0 {
                ec.source_values.push(SourceValue { expr: id, next: ec.call_heads[target.a] });
                ec.call_heads[target.a] = ec.source_values.len - 1;
            }
        }
        if assignment.kind != EXPR_ASSIGN || assignment.op != AOP_EQ || (assignment.flags & EF_PAT_TARGET) != 0 || assignment.a < 0 { continue; }
        let lhs = a.exprs[assignment.a];
        if lhs.kind != EXPR_IDENT || lhs.a < 0 { continue; }
        ec.source_values.push(SourceValue { expr: assignment.b, next: ec.source_heads[lhs.a] });
        ec.source_heads[lhs.a] = ec.source_values.len - 1;
    }
}

// A joined source may depend on several literal bindings at once.
// Enumerate bounded paths through the syntax only. Never read a live
// binding or run a condition here. The exact text guard is mandatory.
struct SourcePath {
    choices: i64 = 0,
    product: i64 = 1,
    branches: i64 = 0,
    nodes: i64[4] = [-1, -1, -1, -1],
    selected: i64[4] = [-1, -1, -1, -1],
    remaining: i64 = 1024,
}

// Repeated uses of the same initializer share a choice. Limit the
// total combinations across the entire argument list, not each read.
fn ee_path_choice(path: SourcePath&, id: i64, size: i64) -> i64 {
    for i in path.branches {
        if path.nodes[i] == id { return path.selected[i]; }
    }
    if size < 1 || size > 256 / path.product || path.branches == 4 { return -1; }
    let choice = (path.choices / path.product) % size;
    path.nodes[path.branches] = id;
    path.selected[path.branches] = choice;
    path.product *= size;
    path.branches += 1;
    return choice;
}

// Parameters of one invocation share a single choice. Read arguments
// in the caller's source range, and defaults in the callee's range.
// This also handles text captured by a nested callback.
fn ee_join_parameter(ec: const EeChecker&, a: const Ast&, id: i64, path: SourcePath&) -> i64 {
    let e = a.exprs[id];
    var index = ec.param_heads[e.a];
    var best: i64 = -1;
    while index >= 0 {
        let param = ec.source_params[index];
        let f = a.funcs[param.fid];
        if f.source_start <= e.pos && e.pos < f.source_end &&
           (best < 0 || f.source_start > a.funcs[ec.source_params[best].fid].source_start) { best = index; }
        index = param.next;
    }
    if best < 0 { return -1; }
    let param = ec.source_params[best];
    let f = a.funcs[param.fid];
    index = ec.call_heads[f.name_atom];
    var count: i64 = 0;
    while index >= 0 && count <= 256 {
        count += 1;
        index = ec.source_values[index].next;
    }
    let choice = ee_path_choice(path, -2 - param.fid, count);
    if choice < 0 { return -1; }
    index = ec.call_heads[f.name_atom];
    for i in choice { index = ec.source_values[index].next; }
    let call = a.exprs[ec.source_values[index].expr];
    if call.c > param.slot {
        let arg = a.ids[call.b + param.slot];
        if arg < 0 { return -1; }
        let value = a.exprs[arg];
        if value.kind != EXPR_IDENT || value.a != ATOM_UNDEFINED { return arg; }
    }
    let pat = a.pats[a.ids[f.params_start + param.slot]];
    return if pat.kind == PAT_ASSIGN { pat.b } else { -1 };
}

fn ee_earlier_value(ec: const EeChecker&, a: const Ast&, site: SourceSite, id: i64, path: SourcePath&) -> i64 {
    let e = a.exprs[id];
    var value: i64 = -1;
    if site.depth == 0 {
        if e.a < 0 || e.a >= ec.source_heads.len { return -1; }
        let actual = ee_join_parameter(ec, a, id, path);
        if actual >= 0 { return actual; }
        var index = ec.source_heads[e.a];
        while index >= 0 {
            let item = ec.source_values[index];
            if item.expr < id { value = item.expr; break; }
            index = item.next;
        }
    } else {
        // Nested scripts can use their own earlier initializers,
        // never candidates from the enclosing or sibling scripts.
        for i in site.decl_end - site.decl_start {
            let decl = a.var_decls[site.decl_start + i];
            if decl.pat < 0 || decl.init < 0 || decl.init >= id { continue; }
            let pat = a.pats[decl.pat];
            if pat.kind == PAT_IDENT && pat.a == e.a { value = decl.init; break; }
        }
    }
    return value;
}

// Only predict plain substitutions. Custom methods and changes
// to the arguments are observed by the original call and guard.
fn ee_substitute_text(find: const u8[:], start: i64, split: i64, out: u8[>..]&) -> bool {
    if find.len > 128 || out.len > 1048576 { return false; }
    for i in out.len - split { if out[split + i] == 36 { return false; } }
    if split - start >= find.len {
        for i in split - start - find.len + 1 {
            let at = start + i;
            if out[at..at + find.len] != find { continue; }
            var suffix: u8[>..] = [];
            suffix.append(out[split..]);
            suffix.append(out[at + find.len..split]);
            out.resize(at, 0);
            out.append(suffix[..]);
            return true;
        }
    }
    out.resize(split, 0);
    return true;
}

recursive fn ee_join_text(ec: const EeChecker&, m: const Model&, a: const Ast&, site: SourceSite, id: i64, path: SourcePath&, depth: i64, out: u8[>..]&) -> bool {
    if id < 0 || depth > 32 || path.remaining == 0 || out.len > 1048576 { return false; }
    path.remaining -= 1;
    let e = a.exprs[id];
    if e.kind == EXPR_STR {
        out.append(model_atom_bytes(m, e.a));
        return true;
    }
    if e.kind == EXPR_IDENT {
        let value = ee_earlier_value(ec, a, site, id, path);
        return ee_join_text(ec, m, a, site, value, path, depth + 1, out);
    }
    if e.kind == EXPR_CALL && ee_code_units(m, a, e, out) { return true; }
    if e.kind == EXPR_CALL && e.a >= 0 && e.c == 2 {
        let method = a.exprs[e.a];
        if method.kind != EXPR_MEMBER || (method.flags & (EF_COMPUTED | EF_PRIVATE)) != 0 ||
           model_atom_bytes(m, method.b) != "replace" { return false; }
        let needle = a.exprs[a.ids[e.b]];
        if needle.kind != EXPR_STR { return false; }
        let start = out.len;
        if !ee_join_text(ec, m, a, site, method.a, path, depth + 1, out) { return false; }
        let split = out.len;
        if !ee_join_text(ec, m, a, site, a.ids[e.b + 1], path, depth + 1, out) { return false; }
        return ee_substitute_text(model_atom_bytes(m, needle.a), start, split, out);
    }
    if e.kind == EXPR_COND {
        let choice = ee_path_choice(path, id, 2);
        if choice < 0 { return false; }
        let branch = if choice == 0 { e.b } else { e.c };
        return ee_join_text(ec, m, a, site, branch, path, depth + 1, out);
    }
    if e.kind == EXPR_MEMBER && (e.flags & EF_COMPUTED) != 0 && e.a >= 0 {
        var base = e.a;
        if a.exprs[base].kind == EXPR_IDENT { base = ee_earlier_value(ec, a, site, base, path); }
        if base < 0 { return false; }
        let table = a.exprs[base];
        if table.kind != EXPR_ARRAY && table.kind != EXPR_OBJECT { return false; }
        // Indexing is observable. Enumerate possible values without
        // evaluating the key, then check the complete string at runtime.
        let index = ee_path_choice(path, id, table.b);
        if index < 0 { return false; }
        var item: i64 = -1;
        if table.kind == EXPR_ARRAY { item = a.ids[table.a + index]; }
        else {
            let prop = a.props[table.a + index];
            if prop.kind != PROP_DATA { return false; }
            item = prop.val_expr;
        }
        return ee_join_text(ec, m, a, site, item, path, depth + 1, out);
    }
    if e.kind == EXPR_BINARY && e.op == BOP_ADD {
        return ee_join_text(ec, m, a, site, e.a, path, depth + 1, out) &&
               ee_join_text(ec, m, a, site, e.b, path, depth + 1, out);
    }
    if e.kind == EXPR_TEMPLATE && e.c < 0 {
        for i in e.b {
            let item = a.ids[e.a + i];
            if (i & 1) == 0 { out.append(model_atom_bytes(m, item)); }
            else if !ee_join_text(ec, m, a, site, item, path, depth + 1, out) { return false; }
        }
        return true;
    }
    return false;
}

fn ee_joined_sources(ec: EeChecker&, m: Model&, a: Ast&, site: SourceSite) {
    if site.depth > 2 { return; }
    let call = ee_source_args(a, site);
    let count = if source_constructor(site.kind) { call.c } else { 1 };
    var args: i64[>..] = [];
    var buffer: u8[>..] = [];
    var choice: i64 = 0;
    var limit: i64 = 1;
    while choice < limit {
        var path = SourcePath { choices: choice };
        args.resize(0, 0);
        for i in count {
            buffer.resize(0, 0);
            if !ee_join_text(ec, m, a, site, a.ids[call.b + i], path, 0, buffer) || buffer.len > 1048576 { break; }
            let atom = model_intern(m, buffer[..]);
            args.push(atom);
        }
        if args.len == count { ee_add_source(ec, m, a, site, args[..], true); }
        if path.product > limit { limit = path.product; }
        choice += 1;
    }
}

fn ee_compile_site(ec: EeChecker&, m: Model&, a: Ast&, original: SourceSite) {
    var site = original;
    if site.kind == SOURCE_FUNCTION {
        // Alias collection precedes preparation. A previous eval may
        // now have a parsed result identifying a generator or async
        // constructor. The identity guard still checks the exact kind.
        let expr = a.exprs[site.eid];
        var callee = a.exprs[expr.a];
        if site.adapter >= SOURCE_REFLECT_APPLY { callee = a.exprs[a.ids[expr.b]]; }
        else if site.adapter != 0 && callee.kind == EXPR_MEMBER { callee = a.exprs[callee.a]; }
        if callee.kind == EXPR_IDENT && callee.a != ATOM_FUNCTION {
            for decl in a.var_decls {
                if decl.pat < 0 || decl.init < 0 { continue; }
                let pat = a.pats[decl.pat];
                if pat.kind == PAT_IDENT && pat.a == callee.a { callee = a.exprs[decl.init]; break; }
            }
        }
        let hint = ee_source_target(ec, m, a, callee);
        if source_constructor(hint) { site.kind = hint; }
    }
    let call = ee_source_args(a, site);
    if call.source_kind != 0 { return; }
    a.exprs[site.eid].source_first = a.prepared.len;
    if site.adapter == 0 && source_constructor(site.kind) {
        for i in call.c {
            let arg = a.exprs[a.ids[call.b + i]];
            if arg.kind != EXPR_SPREAD { continue; }
            ee_constructor_list(ec, m, a, site, -1, -1);
            let item = a.exprs[arg.a];
            if item.kind != EXPR_IDENT || site.literals_only { return; }
            let end = a.stmts.len;
            for k in end {
                let stmt = a.stmts[k];
                if stmt.kind != STMT_FOR_OF || stmt.a < 0 || (stmt.flags & 3) == 0 { continue; }
                let pat = a.pats[stmt.a];
                if pat.kind != PAT_IDENT || pat.a != item.a { continue; }
                let rows = ee_source_list(a, stmt.b);
                if rows < 0 { continue; }
                let array = a.exprs[rows];
                for j in array.b {
                    let row = ee_source_list(a, a.ids[array.a + j]);
                    if row >= 0 { ee_constructor_list(ec, m, a, site, item.a, row); }
                }
            }
            return;
        }
    }
    // A spread may be empty or use an overridden iterator. Prepare
    // literal possibilities up to the first non-spread argument and
    // compare against the real list after all iteration has finished.
    if site.adapter == 0 && !source_constructor(site.kind) && a.exprs[a.ids[call.b]].kind == EXPR_SPREAD {
        for j in call.c {
            let item = a.exprs[a.ids[call.b+j]];
            if item.kind != EXPR_SPREAD {
                ee_spread_candidate(ec, m, a, site, a.ids[call.b+j]);
                break;
            }
            if item.a < 0 { continue; }
            var list = a.exprs[item.a];
            if list.kind == EXPR_IDENT && !site.literals_only {
                for decl in a.var_decls {
                    if decl.init < 0 || decl.pat < 0 || a.exprs[decl.init].kind != EXPR_ARRAY { continue; }
                    let pat = a.pats[decl.pat];
                    if pat.kind == PAT_IDENT && pat.a == list.a { list = a.exprs[decl.init]; break; }
                }
            }
            ee_spread_iterable(ec, m, a, site, list);
        }
        return;
    }
    if ee_source_candidate(ec, m, a, site, SourceInput {}, false) { return; }
    ee_joined_sources(ec, m, a, site);
    if site.adapter >= SOURCE_APPLY || (site.literals_only && site.returned_by < 0) { return; }
    let count = if source_constructor(site.kind) { call.c } else { 1 };
    var name: i64 = -1;
    for i in count {
        name = ee_source_name(a, a.ids[call.b + i]);
        if name >= 0 { break; }
    }
    ee_source_candidate(ec, m, a, site, SourceInput { helpers: !site.literals_only }, true);
    if !site.literals_only {
        for i in count { ee_index_sources(ec, m, a, site, a.ids[call.b + i]); }
    }
    if name < 0 { return; }
    if site.returned_by >= 0 {
        ee_function_sources(ec, m, a, site, name, site.caller, a.exprs.len, SourceInput {});
        return;
    }
    if name >= ec.source_heads.len { return; }
    let end = a.exprs.len;
    let nfuncs = a.funcs.len;
    var index = ec.source_heads[name];
    for i in count { ee_loop_candidates(ec, m, a, site, SourceInput {}, a.ids[call.b + i]); }
    if site.caller >= 0 {
        for fid in nfuncs {
            let f = a.funcs[fid];
            if fid == site.caller || (f.source_start <= call.pos && call.pos < f.source_end) {
                ee_function_sources(ec, m, a, site, name, fid, end, SourceInput {});
            }
        }
    }
    for sid in ec.source_loops {
        let stmt = a.stmts[sid];
        let pat = a.pats[stmt.a];
        if pat.kind == PAT_IDENT && pat.a == name { ee_array_sources(ec, m, a, site, name, stmt.b); }
    }
    while index >= 0 {
        let item = ec.source_values[index];
        index = item.next;
        let binding = SourceInput { name: name, value: item.expr };
        if ee_source_candidate(ec, m, a, site, binding, true) { continue; }
        let param = ee_source_name(a, item.expr);
        if param < 0 { continue; }
        let pos = a.exprs[item.expr].pos;
        for fid in nfuncs {
            let f = a.funcs[fid];
            if f.source_start <= pos && pos < f.source_end {
                ee_function_sources(ec, m, a, site, param, fid, end, binding);
            }
        }
    }
}

// Native callers (for example map and bound functions) invoke eval
// indirectly, without a JS call site at the point of invocation.
// Compile a finite set of potential arguments for the realm's intrinsic.
// Never replace a callback, bypass a method, or run the array iteration
// here. The runtime compares the actual strings against the prepared set.
fn ee_callback_argument(ec: EeChecker&, m: Model&, a: Ast&, offset: i64) {
    let arg = a.ids[offset];
    if arg < 0 { return; }
    if a.eval_callbacks < 0 {
        let id = ast_add_expr(a, ExprNode { c: 1 });
        a.exprs[id].source_first = a.prepared.len;
        a.eval_callbacks = id;
    }
    let site = SourceSite { eid: a.eval_callbacks, kind: SOURCE_INDIRECT };
    a.exprs[site.eid].b = offset;
    if ee_source_candidate(ec, m, a, site, SourceInput {}, true) { return; }
    let name = ee_source_name(a, arg);
    if name < 0 { return; }
    let decls = a.var_decls.len;
    for i in decls {
        let decl = a.var_decls[i];
        if decl.init < 0 || decl.pat < 0 { continue; }
        let pat = a.pats[decl.pat];
        if pat.kind == PAT_IDENT && pat.a == name {
            ee_source_candidate(ec, m, a, site, SourceInput { name: name, value: decl.init }, true);
        }
    }
}

fn ee_native_eval_sources(ec: EeChecker&, m: Model&, a: Ast&) {
    let end = a.exprs.len;
    for i in end {
        let call = a.exprs[i];
        if call.kind != EXPR_CALL || call.a < 0 || call.c < 1 { continue; }
        let target = a.exprs[call.a];
        if target.kind != EXPR_MEMBER || target.a < 0 || (target.flags & (EF_COMPUTED | EF_PRIVATE)) != 0 { continue; }
        let name = model_atom_bytes(m, target.b);
        if name == "bind" && call.c >= 2 && ee_source_target(ec, m, a, a.exprs[target.a]) == SOURCE_INDIRECT {
            ee_callback_argument(ec, m, a, call.b + 1);
            continue;
        }
        let cb = a.ids[call.b];
        if cb < 0 || a.exprs[cb].kind != EXPR_IDENT || ee_source_target(ec, m, a, a.exprs[cb]) != SOURCE_INDIRECT { continue; }
        if name != "map" && name != "forEach" && name != "filter" && name != "some" && name != "every" && name != "find" { continue; }
        let list = ee_source_list(a, target.a);
        if list < 0 { continue; }
        let array = a.exprs[list];
        for j in array.b { ee_callback_argument(ec, m, a, array.a + j); }
    }
    if a.eval_callbacks >= 0 && a.exprs[a.eval_callbacks].source_count == 0 { a.eval_callbacks = -1; }
}

// An implicit derived constructor passes its incoming arguments to
// the current superclass. Compile literal arguments at that forwarding
// site. The real new expression, class initializer and new.target still
// run, even if a different superclass is installed after definition.
fn ee_forwarded_sources(ec: EeChecker&, m: Model&, a: Ast&) {
    let end = a.exprs.len;
    let classes = a.classes.len;
    for cid in classes {
        let c = a.classes[cid];
        if c.ctor < 0 || c.super_expr < 0 || c.name_atom < 0 || (a.funcs[c.ctor].flags & FN_DEFAULT_CTOR) == 0 { continue; }
        let kind = ee_source_target(ec, m, a, a.exprs[c.super_expr]);
        if !source_constructor(kind) { continue; }
        let eid = ast_add_expr(a, ExprNode { kind: EXPR_SUPER, pos: c.pos });
        a.exprs[eid].source_first = a.prepared.len;
        let site = SourceSite { eid: eid, kind: kind };
        for i in end {
            let call = a.exprs[i];
            if call.kind != EXPR_NEW || call.a < 0 || call.c == 0 { continue; }
            let target = a.exprs[call.a];
            if target.kind != EXPR_IDENT || target.a != c.name_atom { continue; }
            a.exprs[eid].b = call.b;
            a.exprs[eid].c = call.c;
            ee_source_candidate(ec, m, a, site, SourceInput {}, true);
        }
        // The implicit call reads the constructor frame, never the AST
        // of a particular caller. Each candidate guards its own arity.
        a.exprs[eid].b = 0;
        a.exprs[eid].c = 0;
        if a.exprs[eid].source_count > 0 { a.funcs[c.ctor].forwarded_source = eid; }
    }
}

// An indirect call with no arguments has statically known source even
// when the constructor is only discovered by Reflect or a proxy. All
// invocations share compiled code but instantiate a fresh function.
fn ee_empty_constructors(m: Model&, a: Ast&) {
    var needed = a.funcs.len > 0;
    for e in a.exprs {
        if e.kind == EXPR_NEW || e.kind == EXPR_MEMBER { needed = true; break; }
        if e.kind == EXPR_CALL && e.a >= 0 {
            let callee = a.exprs[e.a];
            if callee.kind != EXPR_IDENT || callee.a != ATOM_PRINT { needed = true; break; }
        }
    }
    if !needed { return; }
    a.empty_constructors = a.funcs.len;
    let module_code = a.is_module;
    a.is_module = false;
    var check = EeChecker {};
    var empty: i64[0] = [];
    for i in 4 {
        m.src.push(10);
        let fid = ee_constructor_source(m, a, empty[..], SOURCE_FUNCTION + i);
        if m.has_error { break; }
        ee_check_func(check, m, a, fid, EeCtx {});
    }
    a.is_module = module_code;
}
