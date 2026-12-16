// Full recursive-descent and precedence-climbing ECMAScript parser.
import std;
import model;
import ast;
import lexer;

struct LexMark {
    previous_start: i64 = 0,
    previous_end: i64 = 0,
    pos: i64 = 0,
    nl_before: bool = false,
    cur: Token = Token {},
    has_peek: bool = false,
    peek_tok: Token = Token {},
}

struct ParserState {
    arrow_no_in: bool = false,
    strict: bool = false,
    in_async: bool = false,
    in_gen: bool = false,
    in_func: bool = false,
    depth: i64 = 0,
}

fn lex_save(l: const Lexer&) -> LexMark {
    return LexMark {
        previous_start: l.previous_start,
        previous_end: l.previous_end,
        pos: l.pos,
        nl_before: l.nl_before,
        cur: l.cur,
        has_peek: l.has_peek,
        peek_tok: l.peek_tok,
    };
}

fn lex_restore(l: Lexer&, mk: LexMark) {
    l.previous_start = mk.previous_start;
    l.previous_end = mk.previous_end;
    l.pos = mk.pos;
    l.nl_before = mk.nl_before;
    l.cur = mk.cur;
    l.has_peek = mk.has_peek;
    l.peek_tok = mk.peek_tok;
}

fn parse_expect(l: Lexer&, m: Model&, kind: i64, msg: const u8[:]) -> bool {
    if l.cur.kind == kind {
        lex_next(l, m);
        return true;
    }
    model_error(m, DIAG_SYNTAX, l.cur.start, msg);
    return false;
}

fn parse_semi(l: Lexer&, m: Model&) {
    if l.cur.kind == TK_SEMI {
        lex_next(l, m);
        return;
    }
    if l.cur.kind == TK_RBRACE || l.cur.kind == TK_EOF || l.cur.nl_before {
        return;
    }
    model_error(m, DIAG_SYNTAX, l.cur.start, "expected ';'");
}

fn parse_is_ident_like(tok: Token) -> bool {
    return tok.kind == TK_IDENT || tok.kind == TK_KW_LET || tok.kind == TK_KW_YIELD || tok.kind == TK_KW_AWAIT;
}

fn parse_is_prop_name_kw(kind: i64) -> bool {
    return kind >= 20 && kind <= 57;
}

fn parse_ident_atom(l: Lexer&, m: Model&, st: ParserState) -> i64 {
    let tok = l.cur;
    if tok.kind == TK_IDENT {
        if model_atom_bytes(m, tok.atom) == "enum" { model_error(m, DIAG_SYNTAX, tok.start, "reserved word used as identifier"); }
        // An escape can spell a property name, but cannot disguise a reserved word.
        if (tok.flags & TF_ESCAPED) != 0 {
            let kw = lex_keyword_kind(model_atom_bytes(m, tok.atom));
            let allowed = (kw == TK_KW_LET && !st.strict) || (kw == TK_KW_YIELD && !st.in_gen && !st.strict) || (kw == TK_KW_AWAIT && !st.in_async);
            if kw != TK_IDENT && !allowed {
                model_error(m, DIAG_SYNTAX, tok.start, "reserved word used as identifier");
            }
        }
        lex_next(l, m);
        return tok.atom;
    }
    if tok.kind == TK_KW_LET && !st.strict {
        lex_next(l, m);
        return model_intern(m, "let");
    }
    if tok.kind == TK_KW_YIELD && !st.in_gen && !st.strict {
        lex_next(l, m);
        return model_intern(m, "yield");
    }
    if tok.kind == TK_KW_AWAIT && !st.in_async {
        lex_next(l, m);
        return model_intern(m, "await");
    }
    model_error(m, DIAG_SYNTAX, tok.start, "expected identifier");
    if tok.kind != TK_EOF { lex_next(l, m); }
    return ATOM_EMPTY;
}

// Numeric names use the same ToPropertyKey conversion as bracketed
// numeric expressions, including binary, hexadecimal and exponential forms.
fn parse_numeric_key(l: Lexer&, m: Model&, a: Ast&) -> i64 {
    let t = l.cur;
    lex_next(l, m);
    if t.kind == TK_BIGINT { return ast_add_expr(a, ExprNode { kind: EXPR_BIGINT, a: t.atom, pos: t.start }); }
    let flags: i64 = if (t.flags & TF_LEGACY_OCTAL) != 0 { EF_LEGACY_LITERAL } else { 0 };
    return ast_add_expr(a, ExprNode { kind: EXPR_NUM, num: t.num, flags: flags, pos: t.start });
}

fn parse_prop_name_atom(l: Lexer&, m: Model&) -> i64 {
    let tok = l.cur;
    if tok.kind == TK_IDENT || tok.kind == TK_STR {
        lex_next(l, m);
        return tok.atom;
    }
    if tok.kind == TK_PRIVATE {
        lex_next(l, m);
        return tok.atom;
    }
    if parse_is_prop_name_kw(tok.kind) {
        let s = m.src[tok.start..tok.end];
        let atom = model_intern(m, s);
        lex_next(l, m);
        return atom;
    }
    if tok.kind == TK_NUM {
        let s = m.src[tok.start..tok.end];
        let atom = model_intern(m, s);
        lex_next(l, m);
        return atom;
    }
    model_error(m, DIAG_SYNTAX, tok.start, "expected property name");
    if tok.kind != TK_EOF { lex_next(l, m); }
    return ATOM_EMPTY;
}

// Check if current `(` starts an arrow function parameter list `( ... ) =>`.
fn parse_is_paren_arrow(l: Lexer&, m: Model&) -> bool {
    let saved = lex_save(l);
    let diagnostics = m.diags.len;
    let message_bytes = m.diag_bytes.len;
    let had_error = m.has_error;
    lex_next(l, m);
    // Avoid scanning entire parenthesized expressions such as IIFEs.
    let first = l.cur.kind;
    if !parse_is_ident_like(l.cur) && first != TK_RPAREN && first != TK_LBRACE && first != TK_LBRACK && first != TK_ELLIPSIS {
        lex_restore(l, saved);
        return false;
    }
    var depth: i64 = 1;
    var braces: i64 = 0;
    var templates: i64[>..] = [];
    var operand = true;
    while l.cur.kind != TK_EOF && depth > 0 && !m.has_error {
        // A substitution closes at its original brace depth. Re-lex the
        // tail before counting any parentheses in its literal text.
        if l.cur.kind == TK_RBRACE && templates.len > 0 && braces == templates[templates.len - 1] {
            lex_rescan_template_tail(l, m);
            if l.cur.kind == TK_TPL_TAIL { templates.resize(templates.len - 1, 0); }
        } else if operand && (l.cur.kind == TK_SLASH || l.cur.kind == TK_DIV_ASSIGN) {
            lex_rescan_regex(l, m);
        }
        let k = l.cur.kind;
        if k == TK_LPAREN { depth += 1; }
        else if k == TK_RPAREN { depth -= 1; }
        else if k == TK_LBRACE { braces += 1; }
        else if k == TK_RBRACE { braces -= 1; }
        else if k == TK_TPL_HEAD { templates.push(braces); }
        if k != TK_INC && k != TK_DEC {
            operand = k == TK_LPAREN || k == TK_LBRACK || k == TK_LBRACE ||
                k == TK_TPL_HEAD || k == TK_TPL_MID || k == TK_KW_RETURN || k == TK_KW_THROW ||
                (k >= TK_ELLIPSIS && k != TK_QDOT);
        }
        lex_next(l, m);
    }
    let ok = depth == 0 && l.cur.kind == TK_ARROW && !l.cur.nl_before;
    // Lexical goals for slash and braces depend on the expression grammar.
    // Only the real parse can diagnose errors encountered by this probe.
    m.diags.resize(diagnostics, Diagnostic {});
    m.diag_bytes.resize(message_bytes, 0);
    m.has_error = had_error;
    lex_restore(l, saved);
    return ok;
}

fn parse_assign_op(kind: i64) -> i64 {
    if kind == TK_ASSIGN { return AOP_EQ; }
    if kind == TK_ADD_ASSIGN { return AOP_ADD; }
    if kind == TK_SUB_ASSIGN { return AOP_SUB; }
    if kind == TK_MUL_ASSIGN { return AOP_MUL; }
    if kind == TK_DIV_ASSIGN { return AOP_DIV; }
    if kind == TK_MOD_ASSIGN { return AOP_MOD; }
    if kind == TK_EXP_ASSIGN { return AOP_EXP; }
    if kind == TK_SHL_ASSIGN { return AOP_SHL; }
    if kind == TK_SAR_ASSIGN { return AOP_SAR; }
    if kind == TK_SHR_ASSIGN { return AOP_SHR; }
    if kind == TK_BAND_ASSIGN { return AOP_BAND; }
    if kind == TK_BOR_ASSIGN { return AOP_BOR; }
    if kind == TK_BXOR_ASSIGN { return AOP_BXOR; }
    if kind == TK_AND_ASSIGN { return AOP_AND; }
    if kind == TK_OR_ASSIGN { return AOP_OR; }
    if kind == TK_NULLISH_ASSIGN { return AOP_NULLISH; }
    return -1;
}

fn parse_bin_prec(kind: i64, no_in: bool) -> i64 {
    if kind == TK_NULLISH { return 1; }
    if kind == TK_OR { return 2; }
    if kind == TK_AND { return 3; }
    if kind == TK_PIPE { return 4; }
    if kind == TK_CARET { return 5; }
    if kind == TK_AMP { return 6; }
    if kind == TK_EQ || kind == TK_NE || kind == TK_SEQ || kind == TK_SNE { return 7; }
    if kind == TK_LT || kind == TK_LE || kind == TK_GT || kind == TK_GE || kind == TK_KW_INSTANCEOF { return 8; }
    if kind == TK_KW_IN && !no_in { return 8; }
    if kind == TK_SHL || kind == TK_SAR || kind == TK_SHR { return 9; }
    if kind == TK_PLUS || kind == TK_MINUS { return 10; }
    if kind == TK_STAR || kind == TK_SLASH || kind == TK_PERCENT { return 11; }
    if kind == TK_STARSTAR { return 12; }
    return 0;
}

fn parse_bin_op(kind: i64) -> i64 {
    if kind == TK_PLUS { return BOP_ADD; }
    if kind == TK_MINUS { return BOP_SUB; }
    if kind == TK_STAR { return BOP_MUL; }
    if kind == TK_SLASH { return BOP_DIV; }
    if kind == TK_PERCENT { return BOP_MOD; }
    if kind == TK_STARSTAR { return BOP_EXP; }
    if kind == TK_SHL { return BOP_SHL; }
    if kind == TK_SAR { return BOP_SAR; }
    if kind == TK_SHR { return BOP_SHR; }
    if kind == TK_AMP { return BOP_BAND; }
    if kind == TK_PIPE { return BOP_BOR; }
    if kind == TK_CARET { return BOP_BXOR; }
    if kind == TK_EQ { return BOP_EQ; }
    if kind == TK_NE { return BOP_NE; }
    if kind == TK_SEQ { return BOP_SEQ; }
    if kind == TK_SNE { return BOP_SNE; }
    if kind == TK_LT { return BOP_LT; }
    if kind == TK_LE { return BOP_LE; }
    if kind == TK_GT { return BOP_GT; }
    if kind == TK_GE { return BOP_GE; }
    if kind == TK_KW_IN { return BOP_IN; }
    if kind == TK_KW_INSTANCEOF { return BOP_INSTANCEOF; }
    return 0;
}

// Convert a parsed expression on the LHS of `=` or `for-in/of` into a PatNode.
recursive fn parse_expr_to_pat(a: Ast&, m: Model&, eid: i64) -> i64 {
    if eid < 0 { return -1; }
    let e = a.exprs[eid];
    if (e.flags & EF_PAREN) != 0 && (e.kind == EXPR_ARRAY || e.kind == EXPR_OBJECT || e.kind == EXPR_ASSIGN) {
        model_error(m, DIAG_SYNTAX, e.pos, "parenthesized destructuring pattern");
        return -1;
    }
    if e.kind == EXPR_IDENT {
        return ast_add_pat(a, PatNode { kind: PAT_IDENT, a: e.a, pos: e.pos });
    }
    if e.kind == EXPR_MEMBER {
        return ast_add_pat(a, PatNode { kind: PAT_EXPR, a: eid, pos: e.pos });
    }
    if e.kind == EXPR_ASSIGN && e.op == AOP_EQ {
        let inner = if (e.flags & EF_PAT_TARGET) != 0 { e.a } else { parse_expr_to_pat(a, m, e.a) };
        return ast_add_pat(a, PatNode { kind: PAT_ASSIGN, a: inner, b: e.b, pos: e.pos });
    }
    if e.kind == EXPR_ARRAY {
        let mark = a.id_stack.len;
        for i in e.b {
            let elem = a.ids[e.a + i];
            if elem < 0 {
                a.id_stack.push(-1);
            } else if a.exprs[elem].kind == EXPR_SPREAD {
                let inner = parse_expr_to_pat(a, m, a.exprs[elem].a);
                let rp = ast_add_pat(a, PatNode { rest_comma: (a.exprs[elem].flags & EF_SPREAD_COMMA) != 0, kind: PAT_REST, a: inner, pos: a.exprs[elem].pos });
                a.id_stack.push(rp);
            } else {
                a.id_stack.push(parse_expr_to_pat(a, m, elem));
            }
        }
        let s, c = ast_commit_ids(a, mark);
        return ast_add_pat(a, PatNode { kind: PAT_ARRAY, a: s, b: c, pos: e.pos });
    }
    if e.kind == EXPR_OBJECT {
        let mark = a.pat_prop_stack.len;
        for i in e.b {
            let prop = a.props[e.a + i];
            if prop.kind == PROP_SPREAD {
                let inner = parse_expr_to_pat(a, m, prop.val_expr);
                a.pat_prop_stack.push(PatProp { pat: inner, flags: prop.flags, is_rest: true });
            } else if prop.kind != PROP_DATA {
                // Method values store a function index, never an expression index.
                model_error(m, DIAG_SYNTAX, prop.pos, "method is not an assignment target");
                break;
            } else {
                let inner = parse_expr_to_pat(a, m, prop.val_expr);
                a.pat_prop_stack.push(PatProp {
                    key_atom: prop.key_atom,
                    key_expr: prop.key_expr,
                    pat: inner,
                    flags: prop.flags,
                    is_rest: false,
                });
            }
        }
        let s, c = ast_commit_pat_props(a, mark);
        return ast_add_pat(a, PatNode { kind: PAT_OBJECT, a: s, b: c, pos: e.pos });
    }
    model_error(m, DIAG_SYNTAX, e.pos, "invalid destructuring assignment target");
    return -1;
}

// Forward-recursive declarations via mutually recursive functions (Goose allows any order for `recursive fn`).
recursive fn parse_pattern(l: Lexer&, m: Model&, a: Ast&, st: ParserState, allow_default: bool) -> i64 {
    if st.depth > 256 {
        model_error(m, DIAG_SYNTAX, l.cur.start, "maximum nesting depth exceeded");
        return -1;
    }
    var nst = st;
    nst.depth += 1;
    let pos = l.cur.start;
    var pat: i64 = -1;
    if l.cur.kind == TK_LBRACK {
        lex_next(l, m);
        let mark = a.id_stack.len;
        while l.cur.kind != TK_RBRACK && l.cur.kind != TK_EOF && !m.has_error {
            if l.cur.kind == TK_COMMA {
                a.id_stack.push(-1);
                lex_next(l, m);
                continue;
            }
            if l.cur.kind == TK_ELLIPSIS {
                let rpos = l.cur.start;
                lex_next(l, m);
                let inner = parse_pattern(l, m, a, nst, false);
                a.id_stack.push(ast_add_pat(a, PatNode { kind: PAT_REST, a: inner, pos: rpos }));
                if l.cur.kind == TK_COMMA {
                    model_error(m, DIAG_SYNTAX, l.cur.start, "rest element may not have a trailing comma");
                }
                break;
            }
            let elem = parse_pattern(l, m, a, nst, true);
            a.id_stack.push(elem);
            if l.cur.kind == TK_COMMA { lex_next(l, m); } else { break; }
        }
        parse_expect(l, m, TK_RBRACK, "expected ']' in array pattern");
        let s, c = ast_commit_ids(a, mark);
        pat = ast_add_pat(a, PatNode { kind: PAT_ARRAY, a: s, b: c, pos: pos });
    } else if l.cur.kind == TK_LBRACE {
        lex_next(l, m);
        let mark = a.pat_prop_stack.len;
        while l.cur.kind != TK_RBRACE && l.cur.kind != TK_EOF && !m.has_error {
            if l.cur.kind == TK_ELLIPSIS {
                lex_next(l, m);
                let inner = parse_pattern(l, m, a, nst, false);
                a.pat_prop_stack.push(PatProp { pat: inner, is_rest: true });
                if l.cur.kind == TK_COMMA {
                    model_error(m, DIAG_SYNTAX, l.cur.start, "rest property may not have a trailing comma");
                }
                break;
            }
            var key_atom: i64 = -1;
            var key_expr: i64 = -1;
            var flags: i64 = 0;
            let kpos = l.cur.start;
            let shorthand = parse_is_ident_like(l.cur);
            if l.cur.kind == TK_LBRACK {
                flags |= PF_COMPUTED;
                lex_next(l, m);
                key_expr = parse_assign_expr(l, m, a, nst, false);
                parse_expect(l, m, TK_RBRACK, "expected ']' after computed property name");
            } else if l.cur.kind == TK_NUM || l.cur.kind == TK_BIGINT {
                flags |= PF_COMPUTED;
                key_expr = parse_numeric_key(l, m, a);
            } else {
                if l.cur.kind == TK_PRIVATE { model_error(m, DIAG_SYNTAX, l.cur.start, "private names are not object property names"); }
                if (l.cur.flags & TF_LEGACY_OCTAL) != 0 { flags |= PF_LEGACY_KEY; }
                key_atom = parse_prop_name_atom(l, m);
            }
            var val_pat: i64 = -1;
            if l.cur.kind == TK_COLON {
                lex_next(l, m);
                val_pat = parse_pattern(l, m, a, nst, true);
            } else {
                if !shorthand {
                    model_error(m, DIAG_SYNTAX, kpos, "binding shorthand requires an identifier");
                    return -1;
                }
                flags |= PF_SHORTHAND;
                val_pat = ast_add_pat(a, PatNode { kind: PAT_IDENT, a: key_atom, pos: kpos });
                if l.cur.kind == TK_ASSIGN {
                    lex_next(l, m);
                    let def_e = parse_assign_expr(l, m, a, nst, false);
                    val_pat = ast_add_pat(a, PatNode { kind: PAT_ASSIGN, a: val_pat, b: def_e, pos: kpos });
                }
            }
            a.pat_prop_stack.push(PatProp {
                key_atom: key_atom,
                key_expr: key_expr,
                pat: val_pat,
                flags: flags,
                is_rest: false,
            });
            if l.cur.kind == TK_COMMA { lex_next(l, m); } else { break; }
        }
        parse_expect(l, m, TK_RBRACE, "expected '}' in object pattern");
        let s, c = ast_commit_pat_props(a, mark);
        pat = ast_add_pat(a, PatNode { kind: PAT_OBJECT, a: s, b: c, pos: pos });
    } else {
        let atom = parse_ident_atom(l, m, nst);
        pat = ast_add_pat(a, PatNode { kind: PAT_IDENT, a: atom, pos: pos });
    }
    if allow_default && l.cur.kind == TK_ASSIGN {
        lex_next(l, m);
        let def_e = parse_assign_expr(l, m, a, nst, false);
        pat = ast_add_pat(a, PatNode { kind: PAT_ASSIGN, a: pat, b: def_e, pos: pos });
    }
    return pat;
}

recursive fn parse_param_list(l: Lexer&, m: Model&, a: Ast&, st: ParserState) -> i64, i64 {
    parse_expect(l, m, TK_LPAREN, "expected '(' for parameter list");
    let mark = a.id_stack.len;
    while l.cur.kind != TK_RPAREN && l.cur.kind != TK_EOF && !m.has_error {
        if l.cur.kind == TK_ELLIPSIS {
            let rpos = l.cur.start;
            lex_next(l, m);
            let inner = parse_pattern(l, m, a, st, false);
            a.id_stack.push(ast_add_pat(a, PatNode { kind: PAT_REST, a: inner, pos: rpos }));
            if l.cur.kind == TK_COMMA {
                model_error(m, DIAG_SYNTAX, l.cur.start, "rest parameter must be last");
            }
            break;
        }
        let p = parse_pattern(l, m, a, st, true);
        a.id_stack.push(p);
        if l.cur.kind == TK_COMMA { lex_next(l, m); } else { break; }
    }
    parse_expect(l, m, TK_RPAREN, "expected ')' after parameter list");
    return ast_commit_ids(a, mark);
}

recursive fn parse_func_body(l: Lexer&, m: Model&, a: Ast&, st: ParserState) -> i64, bool {
    let pos = l.cur.start;
    parse_expect(l, m, TK_LBRACE, "expected '{' for function body");
    var body_st = st;
    body_st.in_func = true;
    body_st.depth += 1;
    let mark = a.id_stack.len;
    var saw_directive = true;
    while l.cur.kind != TK_RBRACE && l.cur.kind != TK_EOF && !m.has_error {
        let s = parse_stmt(l, m, a, body_st, false);
        if saw_directive && s >= 0 && a.stmts[s].kind == STMT_EXPR {
            let e = a.stmts[s].a;
            if e >= 0 && a.exprs[e].kind == EXPR_STR && (a.exprs[e].flags & EF_PAREN) == 0 {
                if ast_use_strict(m, a.exprs[e]) {
                    body_st.strict = true;
                }
            } else {
                saw_directive = false;
            }
        } else {
            saw_directive = false;
        }
        a.id_stack.push(s);
    }
    parse_expect(l, m, TK_RBRACE, "expected '}' at end of function body");
    let start, count = ast_commit_ids(a, mark);
    let blk = ast_add_stmt(a, StmtNode { kind: STMT_BLOCK, a: start, b: count, pos: pos });
    return blk, body_st.strict;
}

recursive fn parse_function(l: Lexer&, m: Model&, a: Ast&, st: ParserState, is_expr: bool, is_async: bool) -> i64 {
    let start = if is_async { l.previous_start } else { l.cur.start };
    let pos = l.cur.start;
    parse_expect(l, m, TK_KW_FUNCTION, "expected 'function'");
    var is_gen = false;
    if l.cur.kind == TK_STAR {
        is_gen = true;
        lex_next(l, m);
    }
    var name_atom: i64 = -1;
    if parse_is_ident_like(l.cur) {
        var name_st = st;
        if is_expr { name_st.in_gen = is_gen; name_st.in_async = is_async; }
        name_atom = parse_ident_atom(l, m, name_st);
    } else if !is_expr {
        model_error(m, DIAG_SYNTAX, l.cur.start, "function declaration requires a name");
    }
    var fn_st = st;
    fn_st.in_async = is_async;
    fn_st.in_gen = is_gen;
    fn_st.in_func = true;
    let p_start, p_len = parse_param_list(l, m, a, fn_st);
    let body_stmt, body_strict = parse_func_body(l, m, a, fn_st);
    var flags: i64 = 0;
    if is_async { flags |= FN_ASYNC; }
    if is_gen { flags |= FN_GEN; }
    if body_strict { flags |= FN_STRICT; }
    if is_expr { flags |= FN_EXPR; }
    return ast_add_func(a, FuncNode {
        name_atom: name_atom,
        params_start: p_start,
        params_len: p_len,
        body_stmt: body_stmt,
        body_expr: -1,
        flags: flags,
        pos: pos,
        source_start: start, source_end: l.previous_end,
    });
}

recursive fn parse_arrow(l: Lexer&, m: Model&, a: Ast&, st: ParserState, is_async: bool, pos: i64) -> i64 {
    var fn_st = st;
    fn_st.in_async = is_async;
    fn_st.in_gen = false;
    fn_st.in_func = true;
    var p_start: i64 = 0;
    var p_len: i64 = 0;
    if l.cur.kind == TK_LPAREN {
        let ps, pl = parse_param_list(l, m, a, fn_st);
        p_start = ps;
        p_len = pl;
    } else {
        let ppos = l.cur.start;
        let atom = parse_ident_atom(l, m, fn_st);
        let mark = a.id_stack.len;
        a.id_stack.push(ast_add_pat(a, PatNode { kind: PAT_IDENT, a: atom, pos: ppos }));
        let ps, pl = ast_commit_ids(a, mark);
        p_start = ps;
        p_len = pl;
    }
    if l.cur.nl_before {
        model_error(m, DIAG_SYNTAX, l.cur.start, "newline not allowed before '=>'");
    }
    parse_expect(l, m, TK_ARROW, "expected '=>'");
    var flags: i64 = FN_ARROW | FN_EXPR;
    if is_async { flags |= FN_ASYNC; }
    if l.cur.kind == TK_LBRACE {
        let body_stmt, body_strict = parse_func_body(l, m, a, fn_st);
        if body_strict { flags |= FN_STRICT; }
        let fid = ast_add_func(a, FuncNode {
            name_atom: -1,
            params_start: p_start,
            params_len: p_len,
            body_stmt: body_stmt,
            body_expr: -1,
            flags: flags,
            pos: pos,
            source_start: pos, source_end: l.previous_end,
        });
        return ast_add_expr(a, ExprNode { kind: EXPR_FUNC, a: fid, pos: pos });
    }
    if st.strict { flags |= FN_STRICT; }
    flags |= FN_EXPR_BODY;
    let body_expr = parse_assign_expr(l, m, a, fn_st, st.arrow_no_in);
    let fid = ast_add_func(a, FuncNode {
        name_atom: -1,
        params_start: p_start,
        params_len: p_len,
        body_stmt: -1,
        body_expr: body_expr,
        flags: flags,
        pos: pos,
        source_start: pos, source_end: l.previous_end,
    });
    return ast_add_expr(a, ExprNode { kind: EXPR_FUNC, a: fid, pos: pos });
}

// An auto-accessor is a private backing field plus a getter and
// setter. Synthesize ordinary AST nodes so resolution and field ordering
// are shared with handwritten accessors.
fn parse_auto_accessor(m: Model&, a: Ast&, key: i64, key_expr: i64, init: i64, flags: i64, pos: i64) {
    var name: u8[>..] = [];
    name.append("accessor:");
    format(name, pos);
    let slot = model_intern(m, name[..]);
    a.prop_stack.push(PropNode { kind: PROP_FIELD, key_atom: slot, val_expr: init, flags: PF_PRIVATE | (flags & PF_STATIC), pos: pos });
    let param = model_intern(m, "value");
    for i in 2 {
        let receiver = ast_add_expr(a, ExprNode { kind: EXPR_THIS, pos: pos });
        let member = ast_add_expr(a, ExprNode { kind: EXPR_MEMBER, a: receiver, b: slot, flags: EF_PRIVATE, pos: pos });
        let start = a.ids.len;
        var body = member;
        if i == 1 {
            let pat = ast_add_pat(a, PatNode { kind: PAT_IDENT, a: param, pos: pos });
            a.ids.push(pat);
            let value = ast_add_expr(a, ExprNode { kind: EXPR_IDENT, a: param, pos: pos });
            body = ast_add_expr(a, ExprNode { kind: EXPR_ASSIGN, a: member, b: value, op: AOP_EQ, pos: pos });
        }
        let stmt = ast_add_stmt(a, StmtNode { kind: if i == 0 { STMT_RETURN } else { STMT_EXPR }, a: body, pos: pos });
        let fid = ast_add_func(a, FuncNode {
            name_atom: key, params_start: start, params_len: i, body_stmt: stmt, flags: FN_STRICT | FN_METHOD, pos: pos,
        });
        a.prop_stack.push(PropNode {
            kind: if i == 0 { PROP_GET } else { PROP_SET }, key_atom: key,
            key_expr: if i == 0 { key_expr } else { -1 },
            val_expr: fid, flags: flags | PF_AUTO_ACCESSOR, pos: pos,
        });
    }
}

// Outside parentheses the grammar only permits a dotted reference
// followed by at most one call. In particular a '[' starts the next key.
recursive fn parse_decorators(l: Lexer&, m: Model&, a: Ast&, st: ParserState) -> i64, i64 {
    let mark = a.id_stack.len;
    while !m.has_error && l.cur.kind == TK_AT {
        let start = l.cur.start;
        lex_next(l, m);
        var eid: i64 = -1;
        if l.cur.kind == TK_LPAREN {
            lex_next(l, m);
            eid = parse_expr(l, m, a, st, false);
            parse_expect(l, m, TK_RPAREN, "expected ')' after decorator");
        } else {
            let atom = parse_ident_atom(l, m, st);
            eid = ast_add_expr(a, ExprNode { kind: EXPR_IDENT, a: atom, pos: start });
            while l.cur.kind == TK_DOT && !m.has_error {
                lex_next(l, m);
                let flags = if l.cur.kind == TK_PRIVATE { EF_PRIVATE } else { 0 };
                let prop = parse_member_name(l, m);
                eid = ast_add_expr(a, ExprNode { kind: EXPR_MEMBER, a: eid, b: prop, flags: flags, pos: start });
            }
            if l.cur.kind == TK_LPAREN {
                let args, argc = parse_args(l, m, a, st);
                eid = ast_add_expr(a, ExprNode { kind: EXPR_CALL, a: eid, b: args, c: argc, pos: start });
            }
        }
        a.id_stack.push(eid);
    }
    return ast_commit_ids(a, mark);
}

recursive fn parse_class(l: Lexer&, m: Model&, a: Ast&, st: ParserState, is_expr: bool) -> i64 {
    let pos = l.cur.start;
    let decorators, decorators_len = parse_decorators(l, m, a, st);
    parse_expect(l, m, TK_KW_CLASS, "expected 'class'");
    var cst = st;
    cst.strict = true; // Class bodies are always strict.
    cst.depth += 1;
    var name_atom: i64 = -1;
    if l.cur.kind == TK_IDENT || (l.cur.kind == TK_KW_AWAIT && !a.is_module) {
        name_atom = parse_ident_atom(l, m, cst);
    } else if !is_expr {
        model_error(m, DIAG_SYNTAX, l.cur.start, "class declaration requires a name");
    }
    var super_expr: i64 = -1;
    if l.cur.kind == TK_KW_EXTENDS {
        lex_next(l, m);
        super_expr = parse_lhs_expr(l, m, a, cst);
        if super_expr >= 0 {
            let base = a.exprs[super_expr];
            if base.kind == EXPR_FUNC && (base.flags & EF_PAREN) == 0 && (a.funcs[base.a].flags & FN_ARROW) != 0 {
                model_error(m, DIAG_SYNTAX, base.pos, "arrow expression in class heritage requires parentheses");
            }
        }
    }
    var ctor: i64 = -1;
    parse_expect(l, m, TK_LBRACE, "expected '{' in class body");
    let mark = a.prop_stack.len;
    while l.cur.kind != TK_RBRACE && l.cur.kind != TK_EOF && !m.has_error {
        if l.cur.kind == TK_SEMI {
            lex_next(l, m);
            continue;
        }
        let epos = l.cur.start;
        let decs, count = parse_decorators(l, m, a, cst);
        var flags: i64 = 0;
        if l.cur.kind == TK_IDENT && l.cur.atom == ATOM_STATIC && (l.cur.flags & TF_ESCAPED) == 0 {
            let pk = lex_peek(l, m);
            if pk.kind == TK_LBRACE {
                if count > 0 { model_error(m, DIAG_SYNTAX, epos, "cannot decorate a static block"); }
                lex_next(l, m);
                var block_state = cst;
                block_state.in_async = false;
                block_state.in_gen = false;
                let blk = parse_block(l, m, a, block_state);
                let fid = ast_add_func(a, FuncNode { body_stmt: blk, flags: FN_STRICT | FN_METHOD, pos: epos });
                a.prop_stack.push(PropNode { kind: PROP_STATIC_BLOCK, val_expr: fid, flags: PF_STATIC, pos: epos });
                continue;
            }
            if pk.kind != TK_LPAREN && pk.kind != TK_ASSIGN && pk.kind != TK_SEMI && pk.kind != TK_RBRACE {
                flags |= PF_STATIC;
                lex_next(l, m);
            }
        }
        let method_start = l.cur.start;
        var auto_accessor = false;
        if l.cur.kind == TK_IDENT && model_atom_bytes(m, l.cur.atom) == "accessor" && (l.cur.flags & TF_ESCAPED) == 0 {
            let pk = lex_peek(l, m);
            if !pk.nl_before && (pk.kind == TK_IDENT || pk.kind == TK_PRIVATE || pk.kind == TK_STR || pk.kind == TK_NUM || pk.kind == TK_BIGINT || pk.kind == TK_LBRACK || parse_is_prop_name_kw(pk.kind)) {
                auto_accessor = true;
                lex_next(l, m);
            }
        }
        var is_async = false;
        var is_gen = false;
        var prop_kind = PROP_METHOD;
        if !auto_accessor && l.cur.kind == TK_IDENT && l.cur.atom == ATOM_ASYNC && (l.cur.flags & TF_ESCAPED) == 0 {
            let pk = lex_peek(l, m);
            if !pk.nl_before && pk.kind != TK_LPAREN && pk.kind != TK_ASSIGN && pk.kind != TK_SEMI && pk.kind != TK_RBRACE {
                is_async = true;
                lex_next(l, m);
            }
        }
        if l.cur.kind == TK_STAR {
            is_gen = true;
            lex_next(l, m);
        }
        if !auto_accessor && !is_async && !is_gen && l.cur.kind == TK_IDENT && (l.cur.flags & TF_ESCAPED) == 0 && (l.cur.atom == ATOM_GET || l.cur.atom == ATOM_SET_KW) {
            let pk = lex_peek(l, m);
            if pk.kind != TK_STAR && pk.kind != TK_LPAREN && pk.kind != TK_ASSIGN && pk.kind != TK_SEMI && pk.kind != TK_RBRACE {
                prop_kind = if l.cur.atom == ATOM_GET { PROP_GET } else { PROP_SET };
                lex_next(l, m);
            }
        }
        var key_atom: i64 = -1;
        var key_expr: i64 = -1;
        if l.cur.kind == TK_LBRACK {
            flags |= PF_COMPUTED;
            lex_next(l, m);
            key_expr = parse_assign_expr(l, m, a, cst, false);
            parse_expect(l, m, TK_RBRACK, "expected ']' in computed class member");
        } else if l.cur.kind == TK_NUM || l.cur.kind == TK_BIGINT {
            flags |= PF_COMPUTED;
            key_expr = parse_numeric_key(l, m, a);
        } else {
            if l.cur.kind == TK_PRIVATE { flags |= PF_PRIVATE; }
            if (l.cur.flags & TF_LEGACY_OCTAL) != 0 { flags |= PF_LEGACY_KEY; }
            key_atom = parse_prop_name_atom(l, m);
        }
        if !auto_accessor && l.cur.kind == TK_LPAREN {
            var mst = cst;
            mst.in_async = is_async;
            mst.in_gen = is_gen;
            mst.in_func = true;
            let ps, pl = parse_param_list(l, m, a, mst);
            let bstmt, _ = parse_func_body(l, m, a, mst);
            var fflags: i64 = FN_STRICT | FN_METHOD;
            if is_async { fflags |= FN_ASYNC; }
            if is_gen { fflags |= FN_GEN; }
            if (flags & PF_STATIC) == 0 && (flags & PF_COMPUTED) == 0 && key_atom == ATOM_CONSTRUCTOR && prop_kind == PROP_METHOD {
                fflags |= FN_CONSTRUCTOR;
            }
            let fid = ast_add_func(a, FuncNode {
                name_atom: key_atom,
                params_start: ps,
                params_len: pl,
                body_stmt: bstmt,
                body_expr: -1,
                flags: fflags,
                pos: epos,
                source_start: method_start, source_end: l.previous_end,
            });
            if (fflags & FN_CONSTRUCTOR) != 0 { ctor = fid; }
            a.prop_stack.push(PropNode {
                decorators: decs, decorators_len: count,
                kind: prop_kind,
                key_atom: key_atom,
                key_expr: key_expr,
                val_expr: fid,
                flags: flags,
                pos: epos,
            });
        } else {
            // Class field.
            var init_e: i64 = -1;
            if l.cur.kind == TK_ASSIGN {
                lex_next(l, m);
                // Field initializers do not inherit Await or Yield from
                // the surrounding function. Computed keys still do.
                var field = cst;
                field.in_async = false;
                field.in_gen = false;
                init_e = parse_assign_expr(l, m, a, field, false);
            }
            parse_semi(l, m);
            if auto_accessor {
                if count > 0 { model_error(m, DIAG_SYNTAX, epos, "decorated auto-accessors are not supported"); }
                parse_auto_accessor(m, a, key_atom, key_expr, init_e, flags, epos);
                continue;
            }
            a.prop_stack.push(PropNode {
                decorators: decs, decorators_len: count,
                kind: PROP_FIELD,
                key_atom: key_atom,
                key_expr: key_expr,
                val_expr: init_e,
                flags: flags,
                pos: epos,
            });
        }
    }
    parse_expect(l, m, TK_RBRACE, "expected '}' after class body");
    let es, ec = ast_commit_props(a, mark);
    // Give implicit constructors their own scope and function id before
    // resolution. Instance initializers can capture the surrounding scope.
    if ctor < 0 {
        let body = ast_add_stmt(a, StmtNode { kind: STMT_BLOCK, a: 0, b: 0, pos: pos });
        ctor = ast_add_func(a, FuncNode {
            name_atom: name_atom, body_stmt: body,
            flags: FN_STRICT | FN_CONSTRUCTOR | FN_METHOD | FN_DEFAULT_CTOR, pos: pos,
        });
    }
    // A class constructor reflects the whole class, even if synthesized.
    a.funcs[ctor].source_start = pos;
    a.funcs[ctor].source_end = l.previous_end;
    // Instance initialization has its own function environment and home
    // object, independent of constructor parameters and nested arrows.
    var initializer: i64 = -1;
    for i in ec {
        let p = a.props[es + i];
        if (p.flags & PF_STATIC) == 0 && (p.kind == PROP_FIELD || (p.flags & PF_PRIVATE) != 0 || p.decorators_len > 0) {
            let body = ast_add_stmt(a, StmtNode { kind: STMT_BLOCK, a: 0, b: 0, pos: pos });
            initializer = ast_add_func(a, FuncNode { body_stmt: body, flags: FN_STRICT | FN_METHOD, pos: pos });
            break;
        }
    }
    // Static fields share the constructor as their home object. Each
    // static block within this sequence has its own var environment.
    var static_initializer: i64 = -1;
    for i in ec {
        let p = a.props[es + i];
        if (p.flags & PF_STATIC) != 0 && (p.kind == PROP_FIELD || p.kind == PROP_STATIC_BLOCK || p.decorators_len > 0) {
            let body = ast_add_stmt(a, StmtNode { kind: STMT_BLOCK, a: 0, b: 0, pos: pos });
            static_initializer = ast_add_func(a, FuncNode { body_stmt: body, flags: FN_STRICT | FN_METHOD, pos: pos });
            break;
        }
    }
    return ast_add_class(a, ClassNode {
        decorators: decorators, decorators_len: decorators_len,
        initializer: initializer,
        static_initializer: static_initializer,
        ctor: ctor,
        name_atom: name_atom,
        super_expr: super_expr,
        elems_start: es,
        elems_len: ec,
        pos: pos,
    });
}

recursive fn parse_template(l: Lexer&, m: Model&, a: Ast&, st: ParserState, tag_expr: i64) -> i64 {
    let pos = l.cur.start;
    let mark = a.id_stack.len;
    let raw_mark = a.template_stack.len;
    a.template_stack.push(l.cur.aux_atom);
    if l.cur.kind == TK_TPL_NO_SUB {
        a.id_stack.push(l.cur.atom);
        lex_next(l, m);
    } else {
        // TK_TPL_HEAD
        a.id_stack.push(l.cur.atom);
        lex_next(l, m);
        while !m.has_error {
            let sub = parse_expr(l, m, a, st, false);
            a.id_stack.push(sub);
            if l.cur.kind != TK_RBRACE {
                model_error(m, DIAG_SYNTAX, l.cur.start, "expected '}' in template literal");
                break;
            }
            lex_rescan_template_tail(l, m);
            a.template_stack.push(l.cur.aux_atom);
            a.id_stack.push(l.cur.atom);
            if l.cur.kind == TK_TPL_TAIL {
                lex_next(l, m);
                break;
            } else if l.cur.kind == TK_TPL_MID {
                lex_next(l, m);
            } else {
                break;
            }
        }
    }
    let s, c = ast_commit_ids(a, mark);
    let raw_start = a.ids.len;
    if tag_expr >= 0 { a.ids.append(a.template_stack[raw_mark..]); }
    a.template_stack.resize(raw_mark, 0);
    return ast_add_expr(a, ExprNode { kind: EXPR_TEMPLATE, a: s, b: c, c: tag_expr, d: raw_start, pos: pos });
}

recursive fn parse_object_lit(l: Lexer&, m: Model&, a: Ast&, st: ParserState) -> i64 {
    let pos = l.cur.start;
    lex_next(l, m); // '{'
    let mark = a.prop_stack.len;
    while l.cur.kind != TK_RBRACE && l.cur.kind != TK_EOF && !m.has_error {
        let ppos = l.cur.start;
        if l.cur.kind == TK_ELLIPSIS {
            lex_next(l, m);
            let sp = parse_assign_expr(l, m, a, st, false);
            let spread_flags = if l.cur.kind == TK_COMMA { PF_SPREAD_COMMA } else { 0 };
            a.prop_stack.push(PropNode { kind: PROP_SPREAD, val_expr: sp, flags: spread_flags, pos: ppos });
            if l.cur.kind == TK_COMMA { lex_next(l, m); } else { break; }
            continue;
        }
        var is_async = false;
        var is_gen = false;
        var pkind = PROP_DATA;
        if l.cur.kind == TK_IDENT && l.cur.atom == ATOM_ASYNC && (l.cur.flags & TF_ESCAPED) == 0 {
            let pk = lex_peek(l, m);
            if !pk.nl_before && pk.kind != TK_COLON && pk.kind != TK_COMMA && pk.kind != TK_RBRACE && pk.kind != TK_LPAREN && pk.kind != TK_ASSIGN {
                is_async = true;
                lex_next(l, m);
            }
        }
        if l.cur.kind == TK_STAR {
            is_gen = true;
            lex_next(l, m);
        }
        if !is_async && !is_gen && l.cur.kind == TK_IDENT && (l.cur.flags & TF_ESCAPED) == 0 && (l.cur.atom == ATOM_GET || l.cur.atom == ATOM_SET_KW) {
            let pk = lex_peek(l, m);
            if pk.kind != TK_COLON && pk.kind != TK_COMMA && pk.kind != TK_RBRACE && pk.kind != TK_LPAREN && pk.kind != TK_ASSIGN {
                pkind = if l.cur.atom == ATOM_GET { PROP_GET } else { PROP_SET };
                lex_next(l, m);
            }
        }
        var key_atom: i64 = -1;
        var key_expr: i64 = -1;
        var flags: i64 = 0;
        let ktok = l.cur;
        if l.cur.kind == TK_LBRACK {
            flags |= PF_COMPUTED;
            lex_next(l, m);
            key_expr = parse_assign_expr(l, m, a, st, false);
            parse_expect(l, m, TK_RBRACK, "expected ']' after computed property name");
        } else if l.cur.kind == TK_NUM || l.cur.kind == TK_BIGINT {
            flags |= PF_COMPUTED;
            key_expr = parse_numeric_key(l, m, a);
        } else {
            if l.cur.kind == TK_PRIVATE { model_error(m, DIAG_SYNTAX, l.cur.start, "private names are not object property names"); }
            if (l.cur.flags & TF_LEGACY_OCTAL) != 0 { flags |= PF_LEGACY_KEY; }
            key_atom = parse_prop_name_atom(l, m);
        }
        if (is_async || is_gen || pkind != PROP_DATA) && l.cur.kind != TK_LPAREN {
            model_error(m, DIAG_SYNTAX, ppos, "method prefix requires a parameter list");
            break;
        }
        if l.cur.kind == TK_LPAREN {
            if pkind == PROP_DATA { pkind = PROP_METHOD; }
            var mst = st;
            mst.in_async = is_async;
            mst.in_gen = is_gen;
            mst.in_func = true;
            let ps, pl = parse_param_list(l, m, a, mst);
            let bstmt, bstrict = parse_func_body(l, m, a, mst);
            var fflags: i64 = FN_METHOD;
            if is_async { fflags |= FN_ASYNC; }
            if is_gen { fflags |= FN_GEN; }
            if bstrict { fflags |= FN_STRICT; }
            let fid = ast_add_func(a, FuncNode {
                name_atom: key_atom,
                params_start: ps,
                params_len: pl,
                body_stmt: bstmt,
                body_expr: -1,
                flags: fflags,
                pos: ppos,
                source_start: ppos, source_end: l.previous_end,
            });
            a.prop_stack.push(PropNode { kind: pkind, key_atom: key_atom, key_expr: key_expr, val_expr: fid, flags: flags, pos: ppos });
        } else if l.cur.kind == TK_COLON {
            lex_next(l, m);
            let val = parse_assign_expr(l, m, a, st, false);
            a.prop_stack.push(PropNode { kind: PROP_DATA, key_atom: key_atom, key_expr: key_expr, val_expr: val, flags: flags, pos: ppos });
        } else if (flags & PF_COMPUTED) == 0 && (ktok.kind == TK_IDENT || ktok.kind == TK_KW_LET || ktok.kind == TK_KW_YIELD || ktok.kind == TK_KW_AWAIT) {
            flags |= PF_SHORTHAND;
            var val = ast_add_expr(a, ExprNode { kind: EXPR_IDENT, a: key_atom, pos: ppos });
            // CoverInitializedName `{ a = 1 } = obj` for destructuring assignment.
            if l.cur.kind == TK_ASSIGN {
                lex_next(l, m);
                let def_e = parse_assign_expr(l, m, a, st, false);
                val = ast_add_expr(a, ExprNode { kind: EXPR_ASSIGN, op: AOP_EQ, a: val, b: def_e, pos: ppos });
            }
            a.prop_stack.push(PropNode { kind: PROP_DATA, key_atom: key_atom, key_expr: -1, val_expr: val, flags: flags, pos: ppos });
        } else {
            model_error(m, DIAG_SYNTAX, l.cur.start, "expected ':' in object literal property");
        }
        if l.cur.kind == TK_COMMA { lex_next(l, m); } else { break; }
    }
    parse_expect(l, m, TK_RBRACE, "expected '}' after object literal");
    let s, c = ast_commit_props(a, mark);
    return ast_add_expr(a, ExprNode { kind: EXPR_OBJECT, a: s, b: c, pos: pos });
}

recursive fn parse_array_lit(l: Lexer&, m: Model&, a: Ast&, st: ParserState) -> i64 {
    let pos = l.cur.start;
    lex_next(l, m); // '['
    let mark = a.id_stack.len;
    while l.cur.kind != TK_RBRACK && l.cur.kind != TK_EOF && !m.has_error {
        if l.cur.kind == TK_COMMA {
            a.id_stack.push(-1);
            lex_next(l, m);
            continue;
        }
        if l.cur.kind == TK_ELLIPSIS {
            let sp_pos = l.cur.start;
            lex_next(l, m);
            let arg = parse_assign_expr(l, m, a, st, false);
            let spread_flags = if l.cur.kind == TK_COMMA { EF_SPREAD_COMMA } else { 0 };
            a.id_stack.push(ast_add_expr(a, ExprNode { kind: EXPR_SPREAD, a: arg, flags: spread_flags, pos: sp_pos }));
        } else {
            a.id_stack.push(parse_assign_expr(l, m, a, st, false));
        }
        if l.cur.kind == TK_COMMA { lex_next(l, m); } else { break; }
    }
    parse_expect(l, m, TK_RBRACK, "expected ']' after array literal");
    let s, c = ast_commit_ids(a, mark);
    return ast_add_expr(a, ExprNode { kind: EXPR_ARRAY, a: s, b: c, pos: pos });
}

recursive fn parse_args(l: Lexer&, m: Model&, a: Ast&, st: ParserState) -> i64, i64 {
    parse_expect(l, m, TK_LPAREN, "expected '(' for arguments");
    let mark = a.id_stack.len;
    while l.cur.kind != TK_RPAREN && l.cur.kind != TK_EOF && !m.has_error {
        if l.cur.kind == TK_ELLIPSIS {
            let sp_pos = l.cur.start;
            lex_next(l, m);
            let arg = parse_assign_expr(l, m, a, st, false);
            a.id_stack.push(ast_add_expr(a, ExprNode { kind: EXPR_SPREAD, a: arg, pos: sp_pos }));
        } else {
            a.id_stack.push(parse_assign_expr(l, m, a, st, false));
        }
        if l.cur.kind == TK_COMMA { lex_next(l, m); } else { break; }
    }
    parse_expect(l, m, TK_RPAREN, "expected ')' after arguments");
    return ast_commit_ids(a, mark);
}

recursive fn parse_primary(l: Lexer&, m: Model&, a: Ast&, st: ParserState) -> i64 {
    if st.depth > 256 {
        model_error(m, DIAG_SYNTAX, l.cur.start, "maximum nesting depth exceeded");
        return -1;
    }
    var nst = st;
    nst.depth += 1;
    let tok = l.cur;
    let pos = tok.start;

    if tok.kind == TK_KW_IMPORT {
        if (tok.flags & TF_ESCAPED) != 0 { model_error(m, DIAG_SYNTAX, pos, "escaped import"); }
        lex_next(l, m);
        var phase: i64 = 0;
        if l.cur.kind == TK_DOT {
            lex_next(l, m);
            let name = l.cur;
            if name.kind != TK_IDENT || (name.flags & TF_ESCAPED) != 0 {
                model_error(m, DIAG_SYNTAX, pos, "invalid import property");
                return -1;
            }
            lex_next(l, m);
            if model_atom_bytes(m, name.atom) == "meta" && a.is_module {
                return ast_add_expr(a, ExprNode { kind: EXPR_META, pos: pos });
            } else if model_atom_bytes(m, name.atom) == "source" {
                phase = 1;
            } else if model_atom_bytes(m, name.atom) == "defer" {
                phase = 2;
            } else {
                model_error(m, DIAG_SYNTAX, pos, "invalid import property");
                return -1;
            }
        }
        parse_expect(l, m, TK_LPAREN, "expected '(' after import");
        let spec = parse_assign_expr(l, m, a, nst, false);
        var options: i64 = -1;
        if l.cur.kind == TK_COMMA {
            lex_next(l, m);
            if l.cur.kind != TK_RPAREN {
                options = parse_assign_expr(l, m, a, nst, false);
                if l.cur.kind == TK_COMMA { lex_next(l, m); }
            }
        }
        parse_expect(l, m, TK_RPAREN, "expected ')' after import");
        return ast_add_expr(a, ExprNode { kind: EXPR_IMPORT, op: phase, a: spec, b: options, pos: pos });
    }
    if tok.kind == TK_SLASH || tok.kind == TK_DIV_ASSIGN {
        lex_rescan_regex(l, m);
        let rtok = l.cur;
        lex_next(l, m);
        return ast_add_expr(a, ExprNode { kind: EXPR_REGEX, a: rtok.atom, b: rtok.aux_atom, pos: pos });
    }
    if tok.kind == TK_KW_NULL {
        lex_next(l, m);
        return ast_add_expr(a, ExprNode { kind: EXPR_NULL, pos: pos });
    }
    if tok.kind == TK_KW_TRUE {
        lex_next(l, m);
        return ast_add_expr(a, ExprNode { kind: EXPR_BOOL, a: 1, pos: pos });
    }
    if tok.kind == TK_KW_FALSE {
        lex_next(l, m);
        return ast_add_expr(a, ExprNode { kind: EXPR_BOOL, a: 0, pos: pos });
    }
    if tok.kind == TK_NUM {
        let flags: i64 = if (tok.flags & TF_LEGACY_OCTAL) != 0 { EF_LEGACY_LITERAL } else { 0 };
        lex_next(l, m);
        return ast_add_expr(a, ExprNode { kind: EXPR_NUM, num: tok.num, flags: flags, pos: pos });
    }
    if tok.kind == TK_BIGINT {
        lex_next(l, m);
        return ast_add_expr(a, ExprNode { kind: EXPR_BIGINT, a: tok.atom, pos: pos });
    }
    if tok.kind == TK_STR {
        let flags: i64 = if (tok.flags & TF_LEGACY_OCTAL) != 0 { EF_LEGACY_LITERAL } else { 0 };
        lex_next(l, m);
        return ast_add_expr(a, ExprNode { kind: EXPR_STR, a: tok.atom, flags: flags, pos: pos });
    }
    if tok.kind == TK_TPL_NO_SUB || tok.kind == TK_TPL_HEAD {
        return parse_template(l, m, a, nst, -1);
    }
    if tok.kind == TK_KW_THIS {
        lex_next(l, m);
        return ast_add_expr(a, ExprNode { kind: EXPR_THIS, pos: pos });
    }
    if tok.kind == TK_KW_SUPER {
        lex_next(l, m);
        return ast_add_expr(a, ExprNode { kind: EXPR_SUPER, pos: pos });
    }
    if tok.kind == TK_LBRACK {
        return parse_array_lit(l, m, a, nst);
    }
    if tok.kind == TK_LBRACE {
        return parse_object_lit(l, m, a, nst);
    }
    if tok.kind == TK_KW_FUNCTION {
        let fid = parse_function(l, m, a, nst, true, false);
        return ast_add_expr(a, ExprNode { kind: EXPR_FUNC, a: fid, pos: pos });
    }
    if tok.kind == TK_KW_CLASS || tok.kind == TK_AT {
        let cid = parse_class(l, m, a, nst, true);
        return ast_add_expr(a, ExprNode { kind: EXPR_CLASS, a: cid, pos: pos });
    }
    if tok.kind == TK_LPAREN {
        if parse_is_paren_arrow(l, m) {
            return parse_arrow(l, m, a, nst, false, pos);
        }
        lex_next(l, m);
        let inner = parse_expr(l, m, a, nst, false);
        parse_expect(l, m, TK_RPAREN, "expected ')'");
        if inner >= 0 { a.exprs[inner].flags |= EF_PAREN; }
        return inner;
    }
    if tok.kind == TK_IDENT && tok.atom == ATOM_ASYNC && (tok.flags & TF_ESCAPED) == 0 {
        let pk = lex_peek(l, m);
        if !pk.nl_before && pk.kind == TK_KW_FUNCTION {
            lex_next(l, m);
            let fid = parse_function(l, m, a, nst, true, true);
            return ast_add_expr(a, ExprNode { kind: EXPR_FUNC, a: fid, pos: pos });
        }
        if !pk.nl_before && pk.kind == TK_LPAREN {
            let saved = lex_save(l);
            lex_next(l, m);
            let is_arr = parse_is_paren_arrow(l, m);
            if is_arr {
                return parse_arrow(l, m, a, nst, true, pos);
            }
            lex_restore(l, saved);
        }
        if !pk.nl_before && parse_is_ident_like(pk) {
            let saved = lex_save(l);
            lex_next(l, m);
            let pk2 = lex_peek(l, m);
            if !pk2.nl_before && pk2.kind == TK_ARROW {
                return parse_arrow(l, m, a, nst, true, pos);
            }
            lex_restore(l, saved);
        }
    }
    if parse_is_ident_like(tok) {
        let pk = lex_peek(l, m);
        if !pk.nl_before && pk.kind == TK_ARROW {
            return parse_arrow(l, m, a, nst, false, pos);
        }
        let atom = parse_ident_atom(l, m, nst);
        return ast_add_expr(a, ExprNode { kind: EXPR_IDENT, a: atom, pos: pos });
    }
    model_error(m, DIAG_SYNTAX, pos, "unexpected token in expression");
    if tok.kind != TK_EOF { lex_next(l, m); }
    return -1;
}

fn parse_member_name(l: Lexer&, m: Model&) -> i64 {
    if l.cur.kind != TK_IDENT && l.cur.kind != TK_PRIVATE && !parse_is_prop_name_kw(l.cur.kind) {
        model_error(m, DIAG_SYNTAX, l.cur.start, "expected identifier after property access");
        return ATOM_EMPTY;
    }
    return parse_prop_name_atom(l, m);
}

recursive fn parse_lhs_expr(l: Lexer&, m: Model&, a: Ast&, st: ParserState) -> i64 {
    let pos = l.cur.start;
    var expr: i64 = -1;
    if l.cur.kind == TK_KW_NEW {
        lex_next(l, m);
        if l.cur.kind == TK_DOT {
            lex_next(l, m);
            if l.cur.kind == TK_IDENT && l.cur.atom == ATOM_TARGET && (l.cur.flags & TF_ESCAPED) == 0 {
                lex_next(l, m);
                expr = ast_add_expr(a, ExprNode { kind: EXPR_NEW_TARGET, pos: pos });
            } else {
                model_error(m, DIAG_SYNTAX, l.cur.start, "expected 'target' after 'new.'");
                expr = -1;
            }
        } else {
            let callee = parse_member_expr(l, m, a, st);
            if l.cur.kind == TK_QDOT {
                model_error(m, DIAG_SYNTAX, l.cur.start, "optional chain in new expression");
            }
            var arg_s: i64 = 0;
            var arg_c: i64 = 0;
            if l.cur.kind == TK_LPAREN {
                let s, c = parse_args(l, m, a, st);
                arg_s = s;
                arg_c = c;
            }
            expr = ast_add_expr(a, ExprNode { kind: EXPR_NEW, a: callee, b: arg_s, c: arg_c, pos: pos });
        }
    } else {
        expr = parse_primary(l, m, a, st);
        // An unparenthesized arrow is an AssignmentExpression. In
        // particular a following [key] may start the next class field.
        if expr >= 0 {
            let item = a.exprs[expr];
            if item.kind == EXPR_FUNC && (item.flags & EF_PAREN) == 0 && (a.funcs[item.a].flags & FN_ARROW) != 0 { return expr; }
        }
    }

    var in_chain = false;
    while !m.has_error {
        let mpos = l.cur.start;
        if l.cur.kind == TK_DOT {
            lex_next(l, m);
            var flags: i64 = 0;
            if l.cur.kind == TK_PRIVATE { flags |= EF_PRIVATE; }
            let prop = parse_member_name(l, m);
            expr = ast_add_expr(a, ExprNode { kind: EXPR_MEMBER, a: expr, b: prop, flags: flags, pos: mpos });
        } else if l.cur.kind == TK_LBRACK {
            lex_next(l, m);
            let key = parse_expr(l, m, a, st, false);
            parse_expect(l, m, TK_RBRACK, "expected ']'");
            expr = ast_add_expr(a, ExprNode { kind: EXPR_MEMBER, a: expr, b: key, flags: EF_COMPUTED, pos: mpos });
        } else if l.cur.kind == TK_LPAREN {
            let s, c = parse_args(l, m, a, st);
            expr = ast_add_expr(a, ExprNode { kind: EXPR_CALL, a: expr, b: s, c: c, pos: mpos });
        } else if l.cur.kind == TK_QDOT {
            in_chain = true;
            lex_next(l, m);
            if l.cur.kind == TK_LBRACK {
                lex_next(l, m);
                let key = parse_expr(l, m, a, st, false);
                parse_expect(l, m, TK_RBRACK, "expected ']'");
                expr = ast_add_expr(a, ExprNode { kind: EXPR_MEMBER, a: expr, b: key, flags: EF_COMPUTED | EF_OPTIONAL, pos: mpos });
            } else if l.cur.kind == TK_LPAREN {
                let s, c = parse_args(l, m, a, st);
                expr = ast_add_expr(a, ExprNode { kind: EXPR_CALL, a: expr, b: s, c: c, flags: EF_OPTIONAL, pos: mpos });
            } else {
                var flags: i64 = EF_OPTIONAL;
                if l.cur.kind == TK_PRIVATE { flags |= EF_PRIVATE; }
                let prop = parse_member_name(l, m);
                expr = ast_add_expr(a, ExprNode { kind: EXPR_MEMBER, a: expr, b: prop, flags: flags, pos: mpos });
            }
        } else if l.cur.kind == TK_TPL_NO_SUB || l.cur.kind == TK_TPL_HEAD {
            expr = parse_template(l, m, a, st, expr);
            if in_chain && expr >= 0 { a.exprs[expr].flags |= EF_CHAIN_TAG; }
        } else {
            break;
        }
    }
    if in_chain {
        expr = ast_add_expr(a, ExprNode { kind: EXPR_CHAIN, a: expr, pos: pos });
    }
    return expr;
}

// MemberExpression (used as callee of `new`, does NOT consume call `()`).
recursive fn parse_member_expr(l: Lexer&, m: Model&, a: Ast&, st: ParserState) -> i64 {
    // ImportCall is a CallExpression, not a MemberExpression. Only
    // import.meta may begin the direct operand of new.
    if l.cur.kind == TK_KW_IMPORT {
        let saved = lex_save(l);
        lex_next(l, m);
        let meta = l.cur.kind == TK_DOT && model_atom_bytes(m, lex_peek(l, m).atom) == "meta";
        lex_restore(l, saved);
        if !meta { model_error(m, DIAG_SYNTAX, l.cur.start, "import call cannot follow new"); return -1; }
    }
    if l.cur.kind == TK_KW_AWAIT && (st.in_async || a.is_module) {
        model_error(m, DIAG_SYNTAX, l.cur.start, "await expression cannot follow new");
        return -1;
    }
    let pos = l.cur.start;
    var expr: i64 = -1;
    if l.cur.kind == TK_KW_NEW {
        lex_next(l, m);
        if l.cur.kind == TK_DOT {
            lex_next(l, m);
            if l.cur.kind == TK_IDENT && l.cur.atom == ATOM_TARGET && (l.cur.flags & TF_ESCAPED) == 0 {
                lex_next(l, m);
                expr = ast_add_expr(a, ExprNode { kind: EXPR_NEW_TARGET, pos: pos });
            }
        } else {
            let callee = parse_member_expr(l, m, a, st);
            if l.cur.kind == TK_QDOT {
                model_error(m, DIAG_SYNTAX, l.cur.start, "optional chain in new expression");
            }
            var arg_s: i64 = 0;
            var arg_c: i64 = 0;
            if l.cur.kind == TK_LPAREN {
                let s, c = parse_args(l, m, a, st);
                arg_s = s;
                arg_c = c;
            }
            expr = ast_add_expr(a, ExprNode { kind: EXPR_NEW, a: callee, b: arg_s, c: arg_c, pos: pos });
        }
    } else {
        expr = parse_primary(l, m, a, st);
    }
    while !m.has_error {
        let mpos = l.cur.start;
        if l.cur.kind == TK_DOT {
            lex_next(l, m);
            var flags: i64 = 0;
            if l.cur.kind == TK_PRIVATE { flags |= EF_PRIVATE; }
            let prop = parse_member_name(l, m);
            expr = ast_add_expr(a, ExprNode { kind: EXPR_MEMBER, a: expr, b: prop, flags: flags, pos: mpos });
        } else if l.cur.kind == TK_LBRACK {
            lex_next(l, m);
            let key = parse_expr(l, m, a, st, false);
            parse_expect(l, m, TK_RBRACK, "expected ']'");
            expr = ast_add_expr(a, ExprNode { kind: EXPR_MEMBER, a: expr, b: key, flags: EF_COMPUTED, pos: mpos });
        } else if l.cur.kind == TK_TPL_NO_SUB || l.cur.kind == TK_TPL_HEAD {
            expr = parse_template(l, m, a, st, expr);
        } else {
            break;
        }
    }
    return expr;
}

recursive fn parse_unary(l: Lexer&, m: Model&, a: Ast&, st: ParserState) -> i64 {
    let tok = l.cur;
    let pos = tok.start;
    if tok.kind == TK_PLUS { lex_next(l, m); return ast_add_expr(a, ExprNode { kind: EXPR_UNARY, op: UOP_PLUS, a: parse_unary(l, m, a, st), pos: pos }); }
    if tok.kind == TK_MINUS { lex_next(l, m); return ast_add_expr(a, ExprNode { kind: EXPR_UNARY, op: UOP_NEG, a: parse_unary(l, m, a, st), pos: pos }); }
    if tok.kind == TK_BANG { lex_next(l, m); return ast_add_expr(a, ExprNode { kind: EXPR_UNARY, op: UOP_NOT, a: parse_unary(l, m, a, st), pos: pos }); }
    if tok.kind == TK_TILDE { lex_next(l, m); return ast_add_expr(a, ExprNode { kind: EXPR_UNARY, op: UOP_BITNOT, a: parse_unary(l, m, a, st), pos: pos }); }
    if tok.kind == TK_KW_TYPEOF { lex_next(l, m); return ast_add_expr(a, ExprNode { kind: EXPR_UNARY, op: UOP_TYPEOF, a: parse_unary(l, m, a, st), pos: pos }); }
    if tok.kind == TK_KW_VOID { lex_next(l, m); return ast_add_expr(a, ExprNode { kind: EXPR_UNARY, op: UOP_VOID, a: parse_unary(l, m, a, st), pos: pos }); }
    if tok.kind == TK_KW_DELETE { lex_next(l, m); return ast_add_expr(a, ExprNode { kind: EXPR_UNARY, op: UOP_DELETE, a: parse_unary(l, m, a, st), pos: pos }); }
    if tok.kind == TK_KW_AWAIT && (st.in_async || a.is_module) {
        lex_next(l, m);
        return ast_add_expr(a, ExprNode { kind: EXPR_AWAIT, a: parse_unary(l, m, a, st), pos: pos });
    }
    if tok.kind == TK_INC || tok.kind == TK_DEC {
        let op: i64 = if tok.kind == TK_INC { 0 } else { 1 };
        lex_next(l, m);
        let arg = parse_unary(l, m, a, st);
        return ast_add_expr(a, ExprNode { kind: EXPR_UPDATE, op: op, a: arg, flags: EF_PREFIX, pos: pos });
    }
    var expr = parse_lhs_expr(l, m, a, st);
    if !l.cur.nl_before && (l.cur.kind == TK_INC || l.cur.kind == TK_DEC) {
        let upos = l.cur.start;
        let op: i64 = if l.cur.kind == TK_INC { 0 } else { 1 };
        lex_next(l, m);
        expr = ast_add_expr(a, ExprNode { kind: EXPR_UPDATE, op: op, a: expr, flags: 0, pos: upos });
    }
    return expr;
}

recursive fn parse_binary(l: Lexer&, m: Model&, a: Ast&, st: ParserState, min_prec: i64, no_in: bool) -> i64 {
    var left: i64 = -1;
    // PrivateIdentifier in ShiftExpression is a relational production,
    // never a primary expression or a for-in binding.
    if l.cur.kind == TK_PRIVATE && !no_in && min_prec <= parse_bin_prec(TK_KW_IN, false) {
        let key = l.cur;
        lex_next(l, m);
        parse_expect(l, m, TK_KW_IN, "expected 'in' after private name");
        let rhs = parse_binary(l, m, a, st, parse_bin_prec(TK_KW_IN, false) + 1, false);
        left = ast_add_expr(a, ExprNode { kind: EXPR_PRIVATE_IN, a: key.atom, b: rhs, pos: key.start });
    } else {
        left = parse_unary(l, m, a, st);
    }
    while !m.has_error {
        let op_tok = l.cur;
        let prec = parse_bin_prec(op_tok.kind, no_in);
        if prec == 0 || prec < min_prec { break; }
        lex_next(l, m);
        let next_prec = if op_tok.kind == TK_STARSTAR { prec } else { prec + 1 };
        let right = parse_binary(l, m, a, st, next_prec, no_in);
        if op_tok.kind == TK_AND {
            left = ast_add_expr(a, ExprNode { kind: EXPR_LOGICAL, op: LOP_AND, a: left, b: right, pos: op_tok.start });
        } else if op_tok.kind == TK_OR {
            left = ast_add_expr(a, ExprNode { kind: EXPR_LOGICAL, op: LOP_OR, a: left, b: right, pos: op_tok.start });
        } else if op_tok.kind == TK_NULLISH {
            left = ast_add_expr(a, ExprNode { kind: EXPR_LOGICAL, op: LOP_NULLISH, a: left, b: right, pos: op_tok.start });
        } else {
            left = ast_add_expr(a, ExprNode { kind: EXPR_BINARY, op: parse_bin_op(op_tok.kind), a: left, b: right, pos: op_tok.start });
        }
    }
    return left;
}

recursive fn parse_assign_expr(l: Lexer&, m: Model&, a: Ast&, st: ParserState, no_in: bool) -> i64 {
    if l.cur.kind == TK_KW_YIELD && st.in_gen {
        let pos = l.cur.start;
        lex_next(l, m);
        var flags: i64 = 0;
        var arg: i64 = -1;
        if !l.cur.nl_before && l.cur.kind == TK_STAR {
            flags |= EF_DELEGATE;
            lex_next(l, m);
            arg = parse_assign_expr(l, m, a, st, no_in);
        } else if !l.cur.nl_before && l.cur.kind != TK_SEMI && l.cur.kind != TK_RBRACE && l.cur.kind != TK_RPAREN && l.cur.kind != TK_RBRACK && l.cur.kind != TK_COMMA && l.cur.kind != TK_COLON && l.cur.kind != TK_EOF {
            arg = parse_assign_expr(l, m, a, st, no_in);
        }
        return ast_add_expr(a, ExprNode { kind: EXPR_YIELD, a: arg, flags: flags, pos: pos });
    }

    // A concise arrow body inherits the In grammar parameter of the
    // assignment expression. Parenthesized subexpressions reset it.
    var expr_st = st;
    expr_st.arrow_no_in = no_in;
    let left = parse_binary(l, m, a, expr_st, 1, no_in);
    let aop = parse_assign_op(l.cur.kind);
    if aop >= 0 {
        let pos = l.cur.start;
        lex_next(l, m);
        let right = parse_assign_expr(l, m, a, st, no_in);
        if aop == AOP_EQ && left >= 0 && (a.exprs[left].kind == EXPR_ARRAY || a.exprs[left].kind == EXPR_OBJECT) {
            let pat = parse_expr_to_pat(a, m, left);
            return ast_add_expr(a, ExprNode { kind: EXPR_ASSIGN, op: AOP_EQ, a: pat, b: right, flags: EF_PAT_TARGET, pos: pos });
        }
        return ast_add_expr(a, ExprNode { kind: EXPR_ASSIGN, op: aop, a: left, b: right, pos: pos });
    }
    if l.cur.kind == TK_QUEST {
        let pos = l.cur.start;
        lex_next(l, m);
        let cons = parse_assign_expr(l, m, a, st, false);
        parse_expect(l, m, TK_COLON, "expected ':' in conditional expression");
        let alt = parse_assign_expr(l, m, a, st, no_in);
        return ast_add_expr(a, ExprNode { kind: EXPR_COND, a: left, b: cons, c: alt, pos: pos });
    }
    return left;
}

recursive fn parse_expr(l: Lexer&, m: Model&, a: Ast&, st: ParserState, no_in: bool) -> i64 {
    let first = parse_assign_expr(l, m, a, st, no_in);
    if l.cur.kind != TK_COMMA { return first; }
    let pos = l.cur.start;
    let mark = a.id_stack.len;
    a.id_stack.push(first);
    while l.cur.kind == TK_COMMA && !m.has_error {
        lex_next(l, m);
        a.id_stack.push(parse_assign_expr(l, m, a, st, no_in));
    }
    let s, c = ast_commit_ids(a, mark);
    return ast_add_expr(a, ExprNode { kind: EXPR_SEQ, a: s, b: c, pos: pos });
}

recursive fn parse_block(l: Lexer&, m: Model&, a: Ast&, st: ParserState) -> i64 {
    let pos = l.cur.start;
    parse_expect(l, m, TK_LBRACE, "expected '{'");
    var nst = st;
    nst.depth += 1;
    let mark = a.id_stack.len;
    while l.cur.kind != TK_RBRACE && l.cur.kind != TK_EOF && !m.has_error {
        a.id_stack.push(parse_stmt(l, m, a, nst, false));
    }
    parse_expect(l, m, TK_RBRACE, "expected '}'");
    let s, c = ast_commit_ids(a, mark);
    return ast_add_stmt(a, StmtNode { kind: STMT_BLOCK, a: s, b: c, pos: pos });
}

// A contextual using starts a declaration only before an identifier on
// the same line. In a for head, "using of" can instead assign to using.
fn parse_resource_hint(l: Lexer&, m: Model&, in_for: bool) -> i64 {
    let save = lex_save(l);
    var hint = RESOURCE_SYNC;
    if l.cur.kind == TK_KW_AWAIT {
        lex_next(l, m);
        hint = RESOURCE_ASYNC;
    }
    let token = l.cur;
    if token.kind == TK_IDENT && (token.flags & TF_ESCAPED) == 0 && model_atom_bytes(m, token.atom) == "using" && (hint == RESOURCE_SYNC || !token.nl_before) {
        let next = lex_peek(l, m);
        if !next.nl_before && parse_is_ident_like(next) {
            if !in_for || next.atom != ATOM_OF || hint == RESOURCE_ASYNC { return hint; }
            lex_next(l, m);
            let after = lex_peek(l, m);
            lex_restore(l, save);
            if after.kind == TK_ASSIGN { return hint; }
            return 0;
        }
    }
    lex_restore(l, save);
    return 0;
}

recursive fn parse_var_decl_stmt(l: Lexer&, m: Model&, a: Ast&, st: ParserState, vk: i64, no_in: bool, consume_semi: bool) -> i64 {
    let pos = l.cur.start;
    lex_next(l, m); // var/let/const
    let mark = a.decl_stack.len;
    while !m.has_error {
        let dpos = l.cur.start;
        let pat = parse_pattern(l, m, a, st, false);
        var init_e: i64 = -1;
        if l.cur.kind == TK_ASSIGN {
            lex_next(l, m);
            init_e = parse_assign_expr(l, m, a, st, no_in);
        }
        a.decl_stack.push(VarDecl { pat: pat, init: init_e, pos: dpos });
        if l.cur.kind == TK_COMMA { lex_next(l, m); } else { break; }
    }
    if consume_semi { parse_semi(l, m); }
    let s, c = ast_commit_decls(a, mark);
    return ast_add_stmt(a, StmtNode { kind: STMT_VAR, a: s, b: c, flags: vk, pos: pos });
}

recursive fn parse_for_stmt(l: Lexer&, m: Model&, a: Ast&, st: ParserState) -> i64 {
    let pos = l.cur.start;
    lex_next(l, m); // 'for'
    var is_await = false;
    if l.cur.kind == TK_KW_AWAIT {
        is_await = true;
        lex_next(l, m);
    }
    parse_expect(l, m, TK_LPAREN, "expected '(' after 'for'");
    if l.cur.kind == TK_SEMI {
        lex_next(l, m);
        var test_e: i64 = -1;
        if l.cur.kind != TK_SEMI { test_e = parse_expr(l, m, a, st, false); }
        parse_expect(l, m, TK_SEMI, "expected ';' in for statement");
        var upd_e: i64 = -1;
        if l.cur.kind != TK_RPAREN { upd_e = parse_expr(l, m, a, st, false); }
        parse_expect(l, m, TK_RPAREN, "expected ')' after for clauses");
        let body = parse_stmt(l, m, a, st, true);
        return ast_add_stmt(a, StmtNode { kind: STMT_FOR, a: -1, b: test_e, c: upd_e, d: body, flags: (if is_await { SF_AWAIT } else { 0 }), pos: pos });
    }

    let resource = parse_resource_hint(l, m, true);
    var vk: i64 = VK_NONE;
    if resource != 0 { vk = VK_CONST; }
    else if l.cur.kind == TK_KW_VAR { vk = VK_VAR; }
    else if l.cur.kind == TK_KW_LET {
        let pk = lex_peek(l, m);
        if pk.kind == TK_IDENT || pk.kind == TK_LBRACK || pk.kind == TK_LBRACE || pk.kind == TK_KW_YIELD || pk.kind == TK_KW_AWAIT {
            vk = VK_LET;
        }
    } else if l.cur.kind == TK_KW_CONST { vk = VK_CONST; }

    if vk != VK_NONE {
        let init_stmt = parse_var_decl_stmt(l, m, a, st, vk, true, false);
        a.stmts[init_stmt].resource = resource;
        let decl_start = a.stmts[init_stmt].a;
        let decl_len = a.stmts[init_stmt].b;
        if decl_len == 1 && (l.cur.kind == TK_KW_IN || (l.cur.kind == TK_IDENT && l.cur.atom == ATOM_OF && (l.cur.flags & TF_ESCAPED) == 0)) {
            let is_of = l.cur.kind != TK_KW_IN;
            lex_next(l, m);
            let rhs = if is_of { parse_assign_expr(l, m, a, st, false) } else { parse_expr(l, m, a, st, false) };
            parse_expect(l, m, TK_RPAREN, "expected ')' after for-in/of");
            let body = parse_stmt(l, m, a, st, true);
            let pat = a.var_decls[decl_start].pat;
            let kind = if is_of { STMT_FOR_OF } else { STMT_FOR_IN };
            var flags = vk;
            if is_await { flags |= SF_AWAIT; }
            return ast_add_stmt(a, StmtNode { loop_end: l.previous_end, resource: resource, kind: kind, a: pat, b: rhs, c: body, d: a.var_decls[decl_start].init, flags: flags, pos: pos });
        }
        parse_expect(l, m, TK_SEMI, "expected ';' after for initializer");
        var test_e: i64 = -1;
        if l.cur.kind != TK_SEMI { test_e = parse_expr(l, m, a, st, false); }
        parse_expect(l, m, TK_SEMI, "expected ';' after for condition");
        var upd_e: i64 = -1;
        if l.cur.kind != TK_RPAREN { upd_e = parse_expr(l, m, a, st, false); }
        parse_expect(l, m, TK_RPAREN, "expected ')' after for update");
        let body = parse_stmt(l, m, a, st, true);
        return ast_add_stmt(a, StmtNode { loop_end: l.previous_end, kind: STMT_FOR, a: init_stmt, b: test_e, c: upd_e, d: body, flags: (if is_await { SF_AWAIT } else { 0 }), pos: pos });
    }

    let starts_async = l.cur.kind == TK_IDENT && l.cur.atom == ATOM_ASYNC && (l.cur.flags & TF_ESCAPED) == 0;
    let init_e = parse_expr(l, m, a, st, true);
    if l.cur.kind == TK_KW_IN || (l.cur.kind == TK_IDENT && l.cur.atom == ATOM_OF && (l.cur.flags & TF_ESCAPED) == 0) {
        let is_of = l.cur.kind != TK_KW_IN;
        lex_next(l, m);
        let rhs = if is_of { parse_assign_expr(l, m, a, st, false) } else { parse_expr(l, m, a, st, false) };
        parse_expect(l, m, TK_RPAREN, "expected ')' after for-in/of");
        let body = parse_stmt(l, m, a, st, true);
        // A direct call may be a web-compatible assignment target here.
        // Destructuring and binding patterns still reject calls.
        let pat = if init_e >= 0 && a.exprs[init_e].kind == EXPR_CALL {
            ast_add_pat(a, PatNode { kind: PAT_EXPR, a: init_e, pos: a.exprs[init_e].pos })
        } else { parse_expr_to_pat(a, m, init_e) };
        let kind = if is_of { STMT_FOR_OF } else { STMT_FOR_IN };
        var flags: i64 = VK_NONE;
        if starts_async && init_e >= 0 && a.exprs[init_e].kind == EXPR_IDENT { flags |= SF_ASYNC_LHS; }
        if is_await { flags |= SF_AWAIT; }
        return ast_add_stmt(a, StmtNode { loop_end: l.previous_end, kind: kind, a: pat, b: rhs, c: body, flags: flags, pos: pos });
    }
    parse_expect(l, m, TK_SEMI, "expected ';' after for initializer");
    var test_e: i64 = -1;
    if l.cur.kind != TK_SEMI { test_e = parse_expr(l, m, a, st, false); }
    parse_expect(l, m, TK_SEMI, "expected ';' after for condition");
    var upd_e: i64 = -1;
    if l.cur.kind != TK_RPAREN { upd_e = parse_expr(l, m, a, st, false); }
    parse_expect(l, m, TK_RPAREN, "expected ')' after for update");
    let body = parse_stmt(l, m, a, st, true);
    return ast_add_stmt(a, StmtNode { loop_end: l.previous_end, kind: STMT_FOR, a: init_e, b: test_e, c: upd_e, d: body, flags: SF_INIT_EXPR | (if is_await { SF_AWAIT } else { 0 }), pos: pos });
}

fn parse_module_source(l: Lexer&, m: Model&, a: Ast&, from: bool) -> i64, i64 {
    var kind: i64 = MODULE_JS;
    if from {
        if l.cur.atom != ATOM_FROM || (l.cur.flags & TF_ESCAPED) != 0 { model_error(m, DIAG_SYNTAX, l.cur.start, "expected from"); return -1, 0; }
        lex_next(l, m);
    }
    let spec = l.cur.atom;
    parse_expect(l, m, TK_STR, "expected module specifier");
    if l.cur.kind == TK_KW_WITH {
        lex_next(l, m);
        parse_expect(l, m, TK_LBRACE, "expected import attributes");
        let start = a.id_stack.len;
        while l.cur.kind != TK_RBRACE && !m.has_error {
            let key = parse_prop_name_atom(l, m);
            for i in a.id_stack.len - start {
                if a.id_stack[start+i] == key { model_error(m, DIAG_SYNTAX, l.cur.start, "duplicate attribute"); }
            }
            a.id_stack.push(key);
            parse_expect(l, m, TK_COLON, "expected ':'");
            if model_atom_bytes(m, key) == "type" {
                let name = model_atom_bytes(m, l.cur.atom);
                if name == "json" { kind = MODULE_JSON; }
                else if name == "text" { kind = MODULE_TEXT; }
                else if name == "bytes" { kind = MODULE_BYTES; }
                else { kind = -1; }
            }
            parse_expect(l, m, TK_STR, "expected attribute string");
            if l.cur.kind != TK_COMMA { break; }
            lex_next(l, m);
        }
        a.id_stack.resize(start, 0);
        parse_expect(l, m, TK_RBRACE, "expected '}'");
    }
    parse_semi(l, m);
    return spec, kind;
}

recursive fn parse_stmt(l: Lexer&, m: Model&, a: Ast&, st: ParserState, single: bool) -> i64 {
    if st.depth > 256 {
        model_error(m, DIAG_SYNTAX, l.cur.start, "maximum nesting depth exceeded");
        return -1;
    }
    var nst = st;
    nst.depth += 1;
    let tok = l.cur;
    let pos = tok.start;

    if tok.kind == TK_SEMI {
        lex_next(l, m);
        return ast_add_stmt(a, StmtNode { kind: STMT_EMPTY, pos: pos });
    }
    if tok.kind == TK_LBRACE {
        return parse_block(l, m, a, nst);
    }
    if tok.kind == TK_IDENT || tok.kind == TK_KW_AWAIT {
        let resource = parse_resource_hint(l, m, false);
        if resource != 0 {
            let sid = parse_var_decl_stmt(l, m, a, nst, VK_CONST, false, true);
            a.stmts[sid].resource = resource;
            return sid;
        }
    }
    if tok.kind == TK_KW_VAR {
        return parse_var_decl_stmt(l, m, a, nst, VK_VAR, false, true);
    }
    if tok.kind == TK_KW_CONST {
        return parse_var_decl_stmt(l, m, a, nst, VK_CONST, false, true);
    }
    if tok.kind == TK_KW_LET {
        let pk = lex_peek(l, m);
        // In single-statement positions a sloppy "let" can end at a line break.
        let asi = single && !st.strict && pk.nl_before && pk.kind != TK_LBRACK;
        if !asi && (pk.kind == TK_IDENT || pk.kind == TK_KW_LET || pk.kind == TK_LBRACK || pk.kind == TK_LBRACE || pk.kind == TK_KW_YIELD || pk.kind == TK_KW_AWAIT) {
            return parse_var_decl_stmt(l, m, a, nst, VK_LET, false, true);
        }
    }
    if tok.kind == TK_KW_FUNCTION {
        let fid = parse_function(l, m, a, nst, false, false);
        return ast_add_stmt(a, StmtNode { kind: STMT_FUNC, a: fid, pos: pos });
    }
    if tok.kind == TK_IDENT && tok.atom == ATOM_ASYNC && (tok.flags & TF_ESCAPED) == 0 {
        let pk = lex_peek(l, m);
        if !pk.nl_before && pk.kind == TK_KW_FUNCTION {
            lex_next(l, m);
            let fid = parse_function(l, m, a, nst, false, true);
            return ast_add_stmt(a, StmtNode { kind: STMT_FUNC, a: fid, pos: pos });
        }
    }
    if tok.kind == TK_KW_CLASS || tok.kind == TK_AT {
        let cid = parse_class(l, m, a, nst, false);
        return ast_add_stmt(a, StmtNode { kind: STMT_CLASS, a: cid, pos: pos });
    }
    if tok.kind == TK_KW_IF {
        lex_next(l, m);
        parse_expect(l, m, TK_LPAREN, "expected '(' after 'if'");
        let test_e = parse_expr(l, m, a, nst, false);
        parse_expect(l, m, TK_RPAREN, "expected ')' after if condition");
        let cons = parse_stmt(l, m, a, nst, true);
        var alt: i64 = -1;
        if l.cur.kind == TK_KW_ELSE {
            lex_next(l, m);
            alt = parse_stmt(l, m, a, nst, true);
        }
        return ast_add_stmt(a, StmtNode { kind: STMT_IF, a: test_e, b: cons, c: alt, pos: pos });
    }
    if tok.kind == TK_KW_WHILE {
        lex_next(l, m);
        parse_expect(l, m, TK_LPAREN, "expected '(' after 'while'");
        let test_e = parse_expr(l, m, a, nst, false);
        parse_expect(l, m, TK_RPAREN, "expected ')' after while condition");
        let body = parse_stmt(l, m, a, nst, true);
        return ast_add_stmt(a, StmtNode { kind: STMT_WHILE, a: test_e, b: body, pos: pos });
    }
    if tok.kind == TK_KW_DO {
        lex_next(l, m);
        let body = parse_stmt(l, m, a, nst, true);
        parse_expect(l, m, TK_KW_WHILE, "expected 'while' after do body");
        parse_expect(l, m, TK_LPAREN, "expected '(' after 'while'");
        let test_e = parse_expr(l, m, a, nst, false);
        parse_expect(l, m, TK_RPAREN, "expected ')' after do-while condition");
        if l.cur.kind == TK_SEMI { lex_next(l, m); }
        return ast_add_stmt(a, StmtNode { kind: STMT_DO_WHILE, a: body, b: test_e, pos: pos });
    }
    if tok.kind == TK_KW_FOR {
        return parse_for_stmt(l, m, a, nst);
    }
    if tok.kind == TK_KW_SWITCH {
        lex_next(l, m);
        parse_expect(l, m, TK_LPAREN, "expected '(' after 'switch'");
        let disc = parse_expr(l, m, a, nst, false);
        parse_expect(l, m, TK_RPAREN, "expected ')' after switch expression");
        parse_expect(l, m, TK_LBRACE, "expected '{' in switch statement");
        let cmark = a.case_stack.len;
        while l.cur.kind != TK_RBRACE && l.cur.kind != TK_EOF && !m.has_error {
            let cpos = l.cur.start;
            var test_e: i64 = -1;
            if l.cur.kind == TK_KW_CASE {
                lex_next(l, m);
                test_e = parse_expr(l, m, a, nst, false);
                parse_expect(l, m, TK_COLON, "expected ':' after case expression");
            } else if l.cur.kind == TK_KW_DEFAULT {
                lex_next(l, m);
                parse_expect(l, m, TK_COLON, "expected ':' after default");
            } else {
                model_error(m, DIAG_SYNTAX, l.cur.start, "expected 'case' or 'default'");
                break;
            }
            let smark = a.id_stack.len;
            while l.cur.kind != TK_KW_CASE && l.cur.kind != TK_KW_DEFAULT && l.cur.kind != TK_RBRACE && l.cur.kind != TK_EOF && !m.has_error {
                a.id_stack.push(parse_stmt(l, m, a, nst, false));
            }
            let ss, sc = ast_commit_ids(a, smark);
            a.case_stack.push(SwitchCaseNode { test_expr: test_e, stmts_start: ss, stmts_len: sc, pos: cpos });
        }
        parse_expect(l, m, TK_RBRACE, "expected '}' at end of switch");
        let cs, cc = ast_commit_cases(a, cmark);
        return ast_add_stmt(a, StmtNode { kind: STMT_SWITCH, a: disc, b: cs, c: cc, pos: pos });
    }
    if tok.kind == TK_KW_BREAK || tok.kind == TK_KW_CONTINUE {
        let skind = if tok.kind == TK_KW_BREAK { STMT_BREAK } else { STMT_CONTINUE };
        lex_next(l, m);
        var label: i64 = -1;
        if !l.cur.nl_before && parse_is_ident_like(l.cur) {
            label = parse_ident_atom(l, m, nst);
        }
        parse_semi(l, m);
        return ast_add_stmt(a, StmtNode { kind: skind, a: label, pos: pos });
    }
    if tok.kind == TK_KW_RETURN {
        lex_next(l, m);
        var arg: i64 = -1;
        if !l.cur.nl_before && l.cur.kind != TK_SEMI && l.cur.kind != TK_RBRACE && l.cur.kind != TK_EOF {
            arg = parse_expr(l, m, a, nst, false);
        }
        parse_semi(l, m);
        return ast_add_stmt(a, StmtNode { kind: STMT_RETURN, a: arg, pos: pos });
    }
    if tok.kind == TK_KW_THROW {
        lex_next(l, m);
        if l.cur.nl_before {
            model_error(m, DIAG_SYNTAX, l.cur.start, "illegal newline after 'throw'");
        }
        let arg = parse_expr(l, m, a, nst, false);
        parse_semi(l, m);
        return ast_add_stmt(a, StmtNode { kind: STMT_THROW, a: arg, pos: pos });
    }
    if tok.kind == TK_KW_TRY {
        lex_next(l, m);
        let blk = parse_block(l, m, a, nst);
        var catch_pat: i64 = -2;
        var catch_blk: i64 = -1;
        var fin_blk: i64 = -1;
        if l.cur.kind == TK_KW_CATCH {
            lex_next(l, m);
            if l.cur.kind == TK_LPAREN {
                lex_next(l, m);
                catch_pat = parse_pattern(l, m, a, nst, false);
                parse_expect(l, m, TK_RPAREN, "expected ')' after catch parameter");
            } else {
                catch_pat = -1; // optional catch binding (ES2019)
            }
            catch_blk = parse_block(l, m, a, nst);
        }
        if l.cur.kind == TK_KW_FINALLY {
            lex_next(l, m);
            fin_blk = parse_block(l, m, a, nst);
        }
        if catch_blk < 0 && fin_blk < 0 {
            model_error(m, DIAG_SYNTAX, pos, "missing catch or finally after try");
        }
        return ast_add_stmt(a, StmtNode { kind: STMT_TRY, a: blk, b: catch_pat, c: catch_blk, d: fin_blk, pos: pos });
    }
    if tok.kind == TK_KW_WITH {
        lex_next(l, m);
        parse_expect(l, m, TK_LPAREN, "expected '(' after 'with'");
        let obj = parse_expr(l, m, a, nst, false);
        parse_expect(l, m, TK_RPAREN, "expected ')' after with expression");
        let body = parse_stmt(l, m, a, nst, true);
        return ast_add_stmt(a, StmtNode { kind: STMT_WITH, a: obj, b: body, pos: pos });
    }
    if tok.kind == TK_KW_DEBUGGER {
        lex_next(l, m);
        parse_semi(l, m);
        return ast_add_stmt(a, StmtNode { kind: STMT_DEBUGGER, pos: pos });
    }
    if tok.kind == TK_KW_EXPORT {
        if !a.is_module || st.depth != 0 {
            model_error(m, DIAG_SYNTAX, pos, "export requires module top level");
        }
        lex_next(l, m);
        if l.cur.kind == TK_KW_DEFAULT {
            lex_next(l, m);
            let async_fn = l.cur.kind == TK_IDENT && (l.cur.flags & TF_ESCAPED) == 0 && l.cur.atom == ATOM_ASYNC && lex_peek(l, m).kind == TK_KW_FUNCTION && !lex_peek(l, m).nl_before;
            if async_fn { lex_next(l, m); }
            if l.cur.kind == TK_KW_FUNCTION {
                let fid = parse_function(l, m, a, nst, true, async_fn);
                if a.funcs[fid].name_atom < 0 { a.funcs[fid].name_atom = ATOM_DEFAULT; }
                let s = ast_add_stmt(a, StmtNode { kind: STMT_FUNC, a: fid, pos: pos });
                return ast_add_stmt(a, StmtNode { kind: STMT_EXPORT_DEFAULT, a: s, flags: SF_EXPORT_STMT, pos: pos });
            }
            if l.cur.kind == TK_KW_CLASS || l.cur.kind == TK_AT {
                let cid = parse_class(l, m, a, nst, true);
                if a.classes[cid].name_atom < 0 { a.classes[cid].name_atom = ATOM_DEFAULT; }
                let s = ast_add_stmt(a, StmtNode { kind: STMT_CLASS, a: cid, pos: pos });
                return ast_add_stmt(a, StmtNode { kind: STMT_EXPORT_DEFAULT, a: s, flags: SF_EXPORT_STMT, pos: pos });
            }
            let e = parse_assign_expr(l, m, a, nst, false);
            parse_semi(l, m);
            let pat = ast_add_pat(a, PatNode { synthetic_default: true, kind: PAT_IDENT, a: ATOM_DEFAULT, pos: pos });
            let decl = a.var_decls.len;
            a.var_decls.push(VarDecl { pat: pat, init: e, pos: pos });
            let s = ast_add_stmt(a, StmtNode { kind: STMT_VAR, a: decl, b: 1, flags: VK_CONST, pos: pos });
            return ast_add_stmt(a, StmtNode { kind: STMT_EXPORT_DEFAULT, a: s, flags: SF_EXPORT_STMT, pos: pos });
        }
        if l.cur.kind == TK_STAR {
            lex_next(l, m);
            var name: i64 = -1;
            if l.cur.atom == ATOM_AS && (l.cur.flags & TF_ESCAPED) == 0 {
                lex_next(l, m);
                name = parse_prop_name_atom(l, m);
            }
            let spec, kind = parse_module_source(l, m, a, true);
            return ast_add_stmt(a, StmtNode { module_format: kind, kind: STMT_EXPORT_NAMED, a: name, b: 0, c: spec, flags: 1, pos: pos });
        }
        if l.cur.kind == TK_LBRACE {
            lex_next(l, m);
            let mark = a.id_stack.len;
            var string_local = false;
            while l.cur.kind != TK_RBRACE && l.cur.kind != TK_EOF && !m.has_error {
                if l.cur.kind == TK_STR { string_local = true; }
                let local_atom = parse_prop_name_atom(l, m);
                var exp_atom = local_atom;
                if l.cur.kind == TK_IDENT && l.cur.atom == ATOM_AS && (l.cur.flags & TF_ESCAPED) == 0 {
                    lex_next(l, m);
                    exp_atom = parse_prop_name_atom(l, m);
                }
                a.id_stack.push(local_atom);
                a.id_stack.push(exp_atom);
                if l.cur.kind == TK_COMMA { lex_next(l, m); } else { break; }
            }
            parse_expect(l, m, TK_RBRACE, "expected '}' in export list");
            var spec: i64 = -1;
            var kind: i64 = MODULE_JS;
            if l.cur.atom == ATOM_FROM {
                let path, fmt = parse_module_source(l, m, a, true);
                spec = path;
                kind = fmt;
            } else { parse_semi(l, m); }
            if spec < 0 && string_local { model_error(m, DIAG_SYNTAX, pos, "expected identifier in local export"); }
            let s, c = ast_commit_ids(a, mark);
            return ast_add_stmt(a, StmtNode { module_format: kind, kind: STMT_EXPORT_NAMED, a: s, b: c, c: spec, pos: pos });
        }
        let decl = parse_stmt(l, m, a, nst, false);
        return ast_add_stmt(a, StmtNode { kind: STMT_EXPORT_DECL, a: decl, pos: pos });
    }
    if tok.kind == TK_KW_IMPORT && lex_peek(l, m).kind != TK_LPAREN && lex_peek(l, m).kind != TK_DOT {
        if !a.is_module || st.depth != 0 { model_error(m, DIAG_SYNTAX, pos, "import requires module top level"); }
        lex_next(l, m);
        let mark = a.id_stack.len;
        let from = l.cur.kind != TK_STR;
        var list = from;
        let deferred = l.cur.kind == TK_IDENT && model_atom_bytes(m, l.cur.atom) == "defer" && lex_peek(l, m).kind == TK_STAR;
        var source_phase = false;
        if l.cur.kind == TK_IDENT && model_atom_bytes(m, l.cur.atom) == "source" {
            // Distinguish the default binding named source, including
            // "import source from 'x'", from "import source from from 'x'".
            let saved = lex_save(l);
            lex_next(l, m);
            if parse_is_ident_like(l.cur) && lex_peek(l, m).atom == ATOM_FROM {
                if (saved.cur.flags & TF_ESCAPED) != 0 { model_error(m, DIAG_SYNTAX, pos, "escaped source"); }
                source_phase = true;
            } else { lex_restore(l, saved); }
        }
        if deferred {
            if (l.cur.flags & TF_ESCAPED) != 0 { model_error(m, DIAG_SYNTAX, pos, "escaped defer"); }
            lex_next(l, m);
        }
        if from && parse_is_ident_like(l.cur) {
            let local = parse_ident_atom(l, m, nst);
            a.id_stack.push(ATOM_DEFAULT);
            a.id_stack.push(local);
            list = l.cur.kind == TK_COMMA;
            if list { lex_next(l, m); }
        }
        if list && l.cur.kind == TK_STAR {
            lex_next(l, m);
            if l.cur.atom != ATOM_AS || (l.cur.flags & TF_ESCAPED) != 0 { model_error(m, DIAG_SYNTAX, pos, "expected as"); }
            lex_next(l, m);
            let local = parse_ident_atom(l, m, nst);
            a.id_stack.push(if deferred { -2 } else { -1 });
            a.id_stack.push(local);
        } else if list {
            parse_expect(l, m, TK_LBRACE, "expected named imports");
            while l.cur.kind != TK_RBRACE && !m.has_error {
                let ident = l.cur.kind == TK_IDENT;
                let name = parse_prop_name_atom(l, m);
                var local = name;
                if l.cur.atom == ATOM_AS && (l.cur.flags & TF_ESCAPED) == 0 {
                    lex_next(l, m);
                    local = parse_ident_atom(l, m, nst);
                } else if !ident { model_error(m, DIAG_SYNTAX, pos, "expected local binding name"); }
                a.id_stack.push(name);
                a.id_stack.push(local);
                if l.cur.kind != TK_COMMA { break; }
                lex_next(l, m);
            }
            parse_expect(l, m, TK_RBRACE, "expected '}'");
        }
        let spec, kind = parse_module_source(l, m, a, from);
        let first, count = ast_commit_ids(a, mark);
        if source_phase && (list || count != 2 || kind != MODULE_JS) {
            model_error(m, DIAG_SYNTAX, pos, "invalid source import");
        }
        let fmt = if source_phase { MODULE_SOURCE } else { kind };
        return ast_add_stmt(a, StmtNode { module_format: fmt, kind: STMT_IMPORT, a: spec, b: first, c: count, flags: if deferred { 1 } else { 0 }, pos: pos });
    }

    // Labeled statement: `ident : stmt`
    if parse_is_ident_like(tok) {
        let pk = lex_peek(l, m);
        if pk.kind == TK_COLON {
            let label_atom = parse_ident_atom(l, m, nst);
            lex_next(l, m); // ':'
            let body = parse_stmt(l, m, a, nst, true);
            return ast_add_stmt(a, StmtNode { kind: STMT_LABEL, a: label_atom, b: body, pos: pos });
        }
    }

    let expr = parse_expr(l, m, a, nst, false);
    parse_semi(l, m);
    return ast_add_stmt(a, StmtNode { kind: STMT_EXPR, a: expr, pos: pos });
}

fn parse_program(m: Model&, a: Ast&, opts: CompileOptions, offset: i64) {
    var l = Lexer {};
    l.module_code = opts.is_module;
    l.source_start = offset;
    l.pos = offset;
    l.cur = lex_scan_one(l, m);
    a.is_module = opts.is_module;
    var st = ParserState { strict: opts.is_module || opts.strict_script, in_async: false, in_gen: false, in_func: false, depth: 0 };
    let mark = a.id_stack.len;
    var saw_directive = true;
    while l.cur.kind != TK_EOF && !m.has_error {
        let s = parse_stmt(l, m, a, st, false);
        // Adjacent empty top-level blocks have the same empty completion
        // as one. Keep the first to terminate the directive prologue.
        if s >= 0 && a.stmts[s].kind == STMT_BLOCK && a.stmts[s].b == 0 {
            while l.cur.kind == TK_LBRACE && lex_peek(l, m).kind == TK_RBRACE {
                lex_next(l, m);
                lex_next(l, m);
            }
        }
        if saw_directive && s >= 0 && a.stmts[s].kind == STMT_EXPR {
            let e = a.stmts[s].a;
            if e >= 0 && a.exprs[e].kind == EXPR_STR && (a.exprs[e].flags & EF_PAREN) == 0 {
                if ast_use_strict(m, a.exprs[e]) {
                    st.strict = true;
                }
            } else {
                saw_directive = false;
            }
        } else {
            saw_directive = false;
        }
        a.id_stack.push(s);
    }
    a.is_strict = st.strict;
    let rs, rc = ast_commit_ids(a, mark);
    a.root_start = rs;
    a.root_len = rc;
}

// Host worker entries must be available to the AOT compiler. Parse a
// literal script, or a template with numeric expression parameters, in
// its own script context. No runtime strings enter the parser.
fn agent_member(m: const Model&, a: const Ast&, eid: i64, method: const u8[:]) -> bool {
    if eid < 0 { return false; }
    let member = a.exprs[eid];
    if member.kind != EXPR_MEMBER || (member.flags & (EF_COMPUTED | EF_PRIVATE)) != 0 || model_atom_bytes(m, member.b) != method { return false; }
    let owner = a.exprs[member.a];
    if owner.kind != EXPR_MEMBER || (owner.flags & (EF_COMPUTED | EF_PRIVATE)) != 0 || model_atom_bytes(m, owner.b) != "agent" { return false; }
    let root_expr = a.exprs[owner.a];
    return root_expr.kind == EXPR_IDENT && model_atom_bytes(m, root_expr.a) == "$262";
}

fn parse_agent_entries(m: Model&, a: Ast&) {
    let root_start = a.root_start;
    let root_len = a.root_len;
    let strict = a.is_strict;
    let module_code = a.is_module;
    let count = a.exprs.len;
    for eid in count {
        let call = a.exprs[eid];
        if call.kind != EXPR_CALL || call.c != 1 || !agent_member(m, a, call.a, "start") { continue; }
        let text = a.exprs[a.ids[call.b]];
        if text.kind != EXPR_STR && (text.kind != EXPR_TEMPLATE || text.c >= 0) { continue; }
        var body: u8[>..] = [];
        let params = a.ids.len;
        var positions: i64[>..] = [];
        if text.kind == EXPR_STR {
            body.append(model_atom_bytes(m, text.a));
        } else {
            for i in text.b {
                if (i & 1) == 0 { body.append(model_atom_bytes(m, a.ids[text.a + i])); continue; }
                var name: u8[>..] = [];
                format(name, "__scriptw_agent_", eid, "_", i);
                let atom = model_intern(m, name[..]);
                let pid = ast_add_pat(a, PatNode { kind: PAT_IDENT, a: atom, pos: text.pos });
                a.ids.push(pid);
                positions.push(body.len + 1);
                body.append("("); body.append(name[..]); body.append(")");
            }
        }
        let arity = a.ids.len - params;
        let first = a.exprs.len;
        m.src.push(10);
        let offset = m.src.len;
        m.src.append(body[..]);
        parse_program(m, a, CompileOptions {}, offset);
        if m.has_error { break; }
        // Each placeholder must survive parsing as its own expression.
        // Holes in strings, comments and regular expressions cannot be
        // lowered by passing a number to the compiled worker.
        var found: i64 = 0;
        for j in a.exprs.len - first {
            let item = a.exprs[first + j];
            if item.kind == EXPR_IDENT && found < arity && item.pos == offset + positions[found] &&
               item.a == a.pats[a.ids[params + found]].a { found += 1; }
            if item.kind != EXPR_CALL || item.c < 1 || !agent_member(m, a, item.a, "receiveBroadcast") { continue; }
            let callback = a.exprs[a.ids[item.b]];
            if callback.kind == EXPR_FUNC && (a.funcs[callback.a].flags & FN_GEN) == 0 {
                a.funcs[callback.a].flags |= FN_AGENT_CALLBACK;
            }
        }
        if found != arity {
            model_error(m, DIAG_UNSUPPORTED, text.pos, "worker interpolation must be a numeric expression");
            break;
        }
        let block_id = ast_add_stmt(a, StmtNode { kind: STMT_BLOCK, a: a.root_start, b: a.root_len, pos: offset });
        let fid = ast_add_func(a, FuncNode {
            params_start: params, params_len: arity, body_stmt: block_id,
            flags: if a.is_strict { FN_STRICT } else { 0 }, pos: offset,
        });
        a.agent_entries.push(fid);
        a.exprs[eid].d = fid;
    }
    a.root_start = root_start;
    a.root_len = root_len;
    a.is_strict = strict;
    a.is_module = module_code;
}
