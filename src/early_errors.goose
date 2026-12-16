// ECMAScript static semantics / early error validation pass.
import std;
import model;
import ast;
import unicode_data;
import lexer;
import source_text;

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
    bound_start: i64 = 0,
    bound_count: i64 = 0,
    list_hint: i64 = -1,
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
    projected: bool = false,
    expr: i64 = -1,
    next: i64 = -1,
}

struct SourceRange {
    sid: i64 = -1,
    name: i64 = -1,
    first: i64 = 0,
    count: i64 = 0,
}

struct SourceParam {
    array: i64 = -1,
    fid: i64 = -1,
    slot: i64 = -1,
    next: i64 = -1,
}

struct SourceProjection {
    name: i64 = -1,
    expr: i64 = -1,
}

// Source inference runs before resolution. A bare name in a dependency
// cannot identify a private binding from a previously parsed module.
struct UnitStart {
    decls: i64 = 0,
    exprs: i64 = 0,
    stmts: i64 = 0,
    funcs: i64 = 0,
    classes: i64 = 0,
}

root struct EeChecker {
    start: UnitStart = UnitStart {},
    // Shared across speculative calls, including unsuccessful predictions.
    unit_budget: i64 = 262144,
    repeat_budget: i64 = 33554432,
    bound_calls: i64[>..] = [],
    bound_chain: i64[>..] = [],
    tables: i64[>..] = [],
    projections: SourceProjection[>..] = [],
    enclosing: i64[>..] = [],
    param_heads: i64[>..] = [],
    source_params: SourceParam[>..] = [],
    call_heads: i64[>..] = [],
    source_heads: i64[>..] = [],
    append_heads: i64[>..] = [],
    source_values: SourceValue[>..] = [],
    pushes: i64[>..] = [],
    ranges: SourceRange[>..] = [],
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
            if depth == 0 && (esc == 'A' || esc == 'Z' || esc == 'z') {
                atom = false;
                continue;
            }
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
    // Only formal parameter names participate in Annex B eligibility.
    // The implicit arguments object is a binding, not a formal parameter.
    var blocked = false;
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
    var body = sid;
    while body >= 0 && a.stmts[body].kind == STMT_LABEL { body = a.stmts[body].b; }
    if body < 0 { return false; }
    let k = a.stmts[body].kind;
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

fn check_early_errors(ec: EeChecker&, m: Model&, a: Ast&) {
    ee_source_aliases(ec, m, a, ec.start.decls, ec.start.exprs);
    // The same loop binding can receive constructors with different
    // grammars. Check each body against each possible constructor.
    for stmt in a.stmts[ec.start.stmts..] {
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
    for e in a.exprs[ec.start.exprs..] {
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
        if m.has_error { return; }
    }
    let ctx = EeCtx { strict: a.is_strict, in_func: false, loop_depth: 0, switch_depth: 0, allow_await: a.is_module };
    ee_check_stmt_list(ec, m, a, a.root_start, a.root_len, ctx, 0, a.is_module);
    for fid in a.agent_entries {
        let module_code = a.is_module;
        a.is_module = false;
        ee_check_func(ec, m, a, fid, EeCtx {});
        a.is_module = module_code;
    }
    if !m.has_error { ee_finish(ec, a); }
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
fn ee_target_mask(ec: const EeChecker&, m: const Model&, a: const Ast&, target: ExprNode) -> i64 {
    var remaining: i64 = 256;
    return ee_target_branch(ec, m, a, target, remaining);
}

recursive fn ee_target_branch(ec: const EeChecker&, m: const Model&, a: const Ast&, target: ExprNode, remaining: i64&) -> i64 {
    if remaining <= 0 { return 0; }
    remaining -= 1;
    if target.kind == EXPR_SEQ && target.b > 0 {
        return ee_target_branch(ec, m, a, a.exprs[a.ids[target.a + target.b - 1]], remaining);
    }
    if target.kind == EXPR_ASSIGN && target.op == AOP_EQ && target.b >= 0 {
        return ee_target_branch(ec, m, a, a.exprs[target.b], remaining);
    }
    if target.kind == EXPR_COND || target.kind == EXPR_LOGICAL {
        let left = if target.kind == EXPR_COND { target.b } else { target.a };
        let right = if target.kind == EXPR_COND { target.c } else { target.b };
        if left < 0 || right < 0 { return 0; }
        return ee_target_branch(ec, m, a, a.exprs[left], remaining) | ee_target_branch(ec, m, a, a.exprs[right], remaining);
    }
    if target.kind == EXPR_IDENT {
        if target.a == ATOM_EVAL { return 1 << SOURCE_INDIRECT; }
        if target.a == ATOM_FUNCTION { return 1 << SOURCE_FUNCTION; }
        if target.a >= 0 && target.a < ec.aliases.len { return ec.aliases[target.a]; }
        return 0;
    }
    let kind = ee_member_target(m, a, target);
    var mask = if kind == 0 { 0 } else { 1 << kind };
    if target.kind == EXPR_MEMBER && target.a >= 0 && (target.flags & EF_PRIVATE) == 0 {
        let table = ee_literal_table(ec, a, target.a);
        let value = ee_table_entry(a, table, target.b, (target.flags & EF_COMPUTED) != 0);
        // Only traverse earlier expressions. Self-referential objects
        // cannot cause a cycle, even under a shadowed name.
        if value >= 0 && value < target.a { mask |= ee_target_branch(ec, m, a, a.exprs[value], remaining); }
    }
    return mask;
}

fn ee_add_alias(ec: EeChecker&, m: const Model&, a: const Ast&, name: i64, value: i64) -> bool {
    if name < 0 || value < 0 { return false; }
    if ee_bind_receiver(m, a, value) >= 0 {
        if ec.bound_calls.len <= name { ec.bound_calls.resize(m.atoms.len, -1); }
        ec.bound_calls[name] = value;
    }
    return ee_alias_mask(ec, m, name, ee_target_mask(ec, m, a, a.exprs[value]));
}

fn ee_alias_mask(ec: EeChecker&, m: const Model&, name: i64, mask: i64) -> bool {
    if name < 0 || mask == 0 { return false; }
    if ec.aliases.len <= name { ec.aliases.resize(m.atoms.len, 0); }
    let before = ec.aliases[name];
    ec.aliases[name] |= mask;
    return before != ec.aliases[name];
}

fn ee_literal_table(ec: const EeChecker&, a: const Ast&, id: i64) -> i64 {
    if id < 0 { return -1; }
    let base = a.exprs[id];
    if base.kind == EXPR_ARRAY || base.kind == EXPR_OBJECT { return id; }
    if base.kind != EXPR_IDENT || base.a < 0 || base.a >= ec.tables.len { return -1; }
    return ec.tables[base.a];
}

// Destructuring is a source of both callees and text. Predictions do
// not replace iteration, getters, defaults or the final identity check.
recursive fn ee_pattern_sources(ec: EeChecker&, m: const Model&, a: const Ast&, pid: i64, value: i64, collect: bool) {
    if pid < 0 { return; }
    let pat = a.pats[pid];
    if pat.kind == PAT_ASSIGN {
        ee_pattern_sources(ec, m, a, pat.a, pat.b, collect);
        if value >= 0 { ee_pattern_sources(ec, m, a, pat.a, value, collect); }
        return;
    }
    if value < 0 { return; }
    if pat.kind == PAT_IDENT {
        ee_add_alias(ec, m, a, pat.a, value);
        if collect && pat.a >= 0 { ec.projections.push(SourceProjection { name: pat.a, expr: value }); }
        return;
    }
    let table = ee_literal_table(ec, a, value);
    let access = a.exprs[value];
    if table < 0 && access.kind == EXPR_MEMBER && (access.flags & EF_COMPUTED) != 0 {
        // A computed lookup can select any literal row. Only descend
        // into the row itself, never follow user getters or cyclic aliases.
        let base = ee_literal_table(ec, a, access.a);
        if base >= 0 {
            let outer = a.exprs[base];
            if outer.b <= 256 {
                for j in outer.b {
                    var row: i64 = -1;
                    if outer.kind == EXPR_ARRAY { row = a.ids[outer.a + j]; }
                    else {
                        let entry = a.props[outer.a + j];
                        if entry.kind == PROP_DATA { row = entry.val_expr; }
                    }
                    if row < 0 || row >= value { continue; }
                    let kind = a.exprs[row].kind;
                    if kind == EXPR_ARRAY || kind == EXPR_OBJECT {
                        ee_pattern_sources(ec, m, a, pid, row, collect);
                    }
                }
            }
        }
        return;
    }
    if pat.kind == PAT_ARRAY && table >= 0 && a.exprs[table].kind == EXPR_ARRAY {
        let array = a.exprs[table];
        for i in pat.b {
            let element = if i < array.b { a.ids[array.a + i] } else { -1 };
            ee_pattern_sources(ec, m, a, a.ids[pat.a + i], element, collect);
        }
    }
    if pat.kind != PAT_OBJECT { return; }
    for i in pat.b {
        let field = a.pat_props[pat.a + i];
        if field.is_rest || field.pat < 0 { continue; }
        let computed = (field.flags & PF_COMPUTED) != 0;
        let key = if computed { field.key_expr } else { field.key_atom };
        let item = ee_table_entry(a, table, key, computed);
        ee_pattern_sources(ec, m, a, field.pat, item, collect);
        var dest = a.pats[field.pat];
        if dest.kind == PAT_ASSIGN { dest = a.pats[dest.a]; }
        if dest.kind != PAT_IDENT { continue; }
        let access = ExprNode { kind: EXPR_MEMBER, a: value, b: key, flags: if computed { EF_COMPUTED } else { 0 } };
        let kind = ee_member_target(m, a, access);
        if kind != 0 { ee_alias_mask(ec, m, dest.a, 1 << kind); }
    }
}

fn ee_source_aliases(ec: EeChecker&, m: const Model&, a: const Ast&, first: i64, exprs: i64) {
    // Declarations and assignments live in separate arenas. A second
    // pass picks up declarations referring to earlier assignments.
    for pass in 2 {
        for i in a.var_decls.len - first {
            let decl = a.var_decls[first + i];
            if decl.init < 0 || decl.pat < 0 { continue; }
            let pat = a.pats[decl.pat];
            if pat.kind == PAT_IDENT {
                ee_add_alias(ec, m, a, pat.a, decl.init);
                let table = ee_literal_table(ec, a, decl.init);
                if table >= 0 && pat.a >= 0 {
                    if ec.tables.len <= pat.a { ec.tables.resize(m.atoms.len, -1); }
                    ec.tables[pat.a] = table;
                }
            } else { ee_pattern_sources(ec, m, a, decl.pat, decl.init, pass == 0); }
        }
        var changed = false;
        for i in a.exprs.len - exprs {
            let e = a.exprs[exprs + i];
            if e.kind != EXPR_ASSIGN || e.op != AOP_EQ || e.a < 0 { continue; }
            if (e.flags & EF_PAT_TARGET) != 0 {
                ee_pattern_sources(ec, m, a, e.a, e.b, pass == 0);
                changed = true;
                continue;
            }
            let lhs = a.exprs[e.a];
            if lhs.kind == EXPR_IDENT && ee_add_alias(ec, m, a, lhs.a, e.b) { changed = true; }
        }
        if !changed { break; }
    }
}

// A parameter may receive a reference to an intrinsic. Use the call
// sites only to suggest a candidate, never to skip the identity check.
fn ee_parameter_targets(ec: const EeChecker&, m: const Model&, a: const Ast&, fid: i64, name: i64) -> i64 {
    let pos = ee_parameter(a, fid, name);
    if pos < 0 { return 0; }
    let fn_name = ee_function_name(a, fid, -1);
    var mask: i64 = 0;
    for outer in a.exprs[ec.start.exprs..] {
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

fn ee_bind_receiver(m: const Model&, a: const Ast&, id: i64) -> i64 {
    if id < 0 { return -1; }
    let bind = a.exprs[id];
    if bind.kind != EXPR_CALL || bind.a < 0 { return -1; }
    let method = a.exprs[bind.a];
    if method.kind != EXPR_MEMBER || (method.flags & (EF_COMPUTED | EF_PRIVATE)) != 0 ||
       model_atom_bytes(m, method.b) != "bind" { return -1; }
    return method.a;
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
    if call.c >= 3 && target.kind == EXPR_MEMBER && (target.flags & (EF_COMPUTED | EF_PRIVATE)) == 0 {
        let inner = model_atom_bytes(m, target.b);
        if adapter == SOURCE_CALL && (inner == "call" || inner == "apply") {
            adapter = if inner == "call" { SOURCE_CALL_CALL } else { SOURCE_APPLY_CALL };
            target = a.exprs[a.ids[call.b]];
        } else if adapter == SOURCE_REFLECT_APPLY && inner == "call" {
            adapter = SOURCE_REFLECT_CALL;
            target = a.exprs[a.ids[call.b + 1]];
        }
    }
    var targets = ee_target_mask(ec, m, a, target);
    if adapter >= SOURCE_CALL_CALL { targets &= (15 << SOURCE_FUNCTION) | (1 << SOURCE_INDIRECT); }
    let bound_start = ec.bound_chain.len;
    if targets == 0 && adapter <= SOURCE_CONSTRUCT {
        var id = call.a;
        if adapter == SOURCE_APPLY || adapter == SOURCE_CALL { id = a.exprs[call.a].a; }
        else if adapter != 0 { id = a.ids[call.b]; }
        var stored: i64 = 0;
        // Bound targets are immutable. Track a finite chain and guard
        // every link and prefix length before accessing the arguments.
        for depth in 16 {
            if id < 0 { break; }
            let candidate = a.exprs[id];
            if candidate.kind == EXPR_IDENT && candidate.a >= 0 && candidate.a < ec.bound_calls.len {
                id = ec.bound_calls[candidate.a];
            }
            let receiver = ee_bind_receiver(m, a, id);
            if receiver < 0 { break; }
            let bind = a.exprs[id];
            if bind.c > 1 { stored += bind.c - 1; }
            for j in bind.c {
                if a.exprs[a.ids[bind.b + j]].kind == EXPR_SPREAD { return; }
            }
            ec.bound_chain.push(id);
            let mask = ee_target_mask(ec, m, a, a.exprs[receiver]);
            targets = mask & (15 << SOURCE_FUNCTION);
            if call.kind == EXPR_CALL && stored == 0 && call.c > 0 { targets |= mask & (1 << SOURCE_INDIRECT); }
            if targets != 0 { break; }
            id = receiver;
        }
        if ec.bound_chain.len > bound_start && (targets == 0 || (stored == 0 && call.c == 0)) { return; }
    }
    let bound_count = ec.bound_chain.len - bound_start;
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
    if argc > 0 { argc -= source_skip(adapter); }
    var list_hint: i64 = -1;
    let slot = source_list_slot(adapter);
    if slot >= 0 {
        let arg = a.ids[call.b + slot];
        if arg < 0 { return; }
        let source = ee_literal_table(ec, a, arg);
        if source < 0 { return; }
        let list = a.exprs[source];
        if list.kind != EXPR_ARRAY { return; }
        if adapter == SOURCE_REFLECT_CALL && list.b < 2 { return; }
        if source != arg || adapter >= SOURCE_CALL_CALL {
            if list.b == 0 { return; }
            list_hint = source;
        }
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
        if a.exprs[arg].kind == EXPR_SPREAD && (adapter != 0 || bound_count > 0) { return; }
    }
    var site = SourceSite { bound_start: bound_start, bound_count: bound_count, list_hint: list_hint, targets: targets, adapter: adapter, caller: ctx.owner, literals_only: ec.literals_only, eid: eid, kind: kind };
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
