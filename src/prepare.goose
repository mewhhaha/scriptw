// Validate each script once, then compile known source arguments as
// additional functions in the same AST. Resolution and lowering see
// the full graph, including nested sites discovered during preparation.
import std;
import model;
import ast;
import lexer;
import parser;
import source_text;
import early_errors;

fn prepare_program(m: Model&, a: Ast&) -> bool {
    return prepare_unit(m, a, UnitStart {});
}

fn prepare_unit(m: Model&, a: Ast&, start: UnitStart) -> bool {
    var ec = EeChecker { start: start };
    check_early_errors(ec, m, a);
    if !m.has_error {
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
                a.exprs[site.eid].source_kind = SOURCE_DIRECT as i32;
            }
            index += 1;
        }
    }
    return ec.top_level_await;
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
    // A global function constructor can refer to an alias declared in
    // the outer script. Only copy grammar hints. The resolver still
    // excludes caller locals and lowering checks the callee identity.
    check.aliases.append(parent.aliases[..]);
    check.eval_member = parent.eval_member;
    var fid: i64 = -1;
    if source_constructor(site.kind) {
        fid = ee_constructor_source(m, a, args, site.kind);
        if !m.has_error { ee_source_aliases(check, m, a, decls, exprs); }
        if !m.has_error { ee_check_func(check, m, a, fid, EeCtx {}); }
    } else {
        for i in site.count { check.private_props.push(parent.site_private[site.first + i]); }
        m.src.append(model_atom_bytes(m, args[0]));
        var ctx = site.context;
        m.script_atom = args[0];
        m.script_start = offset;
        parse_program(m, a, CompileOptions { strict_script: ctx.strict }, offset);
        m.script_atom = -1;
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
            next.bound_start += parent.bound_chain.len;
            next.first += parent.site_private.len;
            parent.sites.push(next);
        }
        parent.bound_chain.append(check.bound_chain[..]);
        for idx in check.site_private { parent.site_private.push(idx); }
    }
    return fid;
}

fn ee_prepare_source(parent: EeChecker&, m: Model&, a: Ast&, site: SourceSite, args: const i64[:], needs_check: bool) {
    let fid = ee_parse_source(parent, m, a, site, args);
    if fid == -2 { return; }
    a.exprs[site.eid].source_adapter = site.adapter as i32;
    a.exprs[site.eid].source_kind = site.kind as i32;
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
    if e.kind == EXPR_CALL && e.c == 1 && e.a >= 0 {
        let callee = a.exprs[e.a];
        if callee.kind == EXPR_IDENT && callee.a == ATOM_STRING { return ee_source_name(a, a.ids[e.b]); }
    }
    return -1;
}

fn ee_source_args(a: const Ast&, site: SourceSite) -> ExprNode {
    var call = a.exprs[site.eid];
    let skip = source_skip(site.adapter);
    if call.c > 0 { call.b += skip; call.c -= skip; }
    let slot = source_list_slot(site.adapter);
    if slot >= 0 {
        let list = a.exprs[if site.list_hint >= 0 { site.list_hint } else { a.ids[call.b + slot] }];
        let prefix = if site.adapter == SOURCE_REFLECT_CALL { 1 } else { 0 };
        call.b = list.a + prefix;
        call.c = list.b - prefix;
    }
    return call;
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

// Follow known portions of a list even if another spread is unknown.
// A mutable array or a replaced method can yield different values, so
// every element is only a prediction checked against the actual text.
recursive fn ee_list_items(ec: EeChecker&, m: Model&, a: Ast&, site: SourceSite, input: SourceInput, id: i64, spread: bool, depth: i64, budget: i64&) {
    if id < 0 || depth > 12 || budget <= 0 { return; }
    budget -= 1;
    let e = a.exprs[id];
    if e.kind == EXPR_SPREAD {
        ee_list_items(ec, m, a, site, input, e.a, true, depth + 1, budget);
        return;
    }
    if e.kind == EXPR_LOGICAL || e.kind == EXPR_COND {
        let lhs = if e.kind == EXPR_COND { e.b } else { e.a };
        let rhs = if e.kind == EXPR_COND { e.c } else { e.b };
        ee_list_items(ec, m, a, site, input, lhs, spread, depth + 1, budget);
        ee_list_items(ec, m, a, site, input, rhs, spread, depth + 1, budget);
        return;
    }
    if !spread {
        var item = input;
        item.value = id;
        ee_source_candidate(ec, m, a, site, item, true);
        return;
    }
    if e.kind == EXPR_IDENT && e.a >= 0 && e.a < ec.source_heads.len {
        var index = ec.source_heads[e.a];
        while index >= 0 && budget > 0 {
            let entry = ec.source_values[index];
            if entry.expr < id { ee_list_items(ec, m, a, site, input, entry.expr, true, depth + 1, budget); }
            index = entry.next;
        }
    } else if e.kind == EXPR_ARRAY {
        for i in e.b {
            if budget <= 0 { break; }
            ee_list_items(ec, m, a, site, input, a.ids[e.a + i], false, depth + 1, budget);
        }
    } else if e.kind == EXPR_CALL && e.a >= 0 {
        let target = a.exprs[e.a];
        if target.kind == EXPR_MEMBER && (target.flags & (EF_COMPUTED | EF_PRIVATE)) == 0 {
            let method = model_atom_bytes(m, target.b);
            if method == "freeze" && e.c == 1 {
                ee_list_items(ec, m, a, site, input, a.ids[e.b], true, depth + 1, budget);
            } else if method == "concat" {
                ee_list_items(ec, m, a, site, input, target.a, true, depth + 1, budget);
                for i in e.c {
                    let arg = a.ids[e.b + i];
                    ee_list_items(ec, m, a, site, input, arg, a.exprs[arg].kind == EXPR_ARRAY, depth + 1, budget);
                }
            }
        } else if target.kind == EXPR_IDENT && input.caller < 0 {
            for fid in a.funcs.len {
                if a.funcs[fid].name_atom != target.a { continue; }
                let result = ee_result_expr(a, fid);
                if result < 0 || a.exprs[result].kind != EXPR_ARRAY { continue; }
                var helper = input;
                helper.caller = fid;
                helper.call = id;
                ee_list_items(ec, m, a, site, helper, result, true, depth + 1, budget);
                break;
            }
        }
    }
}

fn ee_array_sources(ec: EeChecker&, m: Model&, a: Ast&, site: SourceSite, name: i64, list: i64) {
    var budget: i64 = 512;
    ee_list_items(ec, m, a, site, SourceInput { name: name }, list, true, 0, budget);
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

fn ee_element_callback(method: const u8[:]) -> bool {
    return method == "forEach" || method == "map" || method == "filter" || method == "some" ||
           method == "every" || method == "find" || method == "findLast" ||
           method == "findIndex" || method == "findLastIndex";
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
        if ee_element_callback(method) {
            ee_array_sources(ec, m, a, site, name, target.a);
        }
    }
}

fn ee_spread_candidate(ec: EeChecker&, m: Model&, a: Ast&, site: SourceSite, eid: i64) {
    if eid < 0 { return; }
    let ids: i64[1] = [eid];
    ee_join_ids(ec, m, a, site, ids[..]);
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
    var ids: i64[>..] = [];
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
        ids.append(a.ids[start..start + count]);
    }
    if ids.len > 0 { ee_join_ids(ec, m, a, site, ids[..]); }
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

// Match only a literal-initialized, increasing counter. A range is a
// source prediction. Neither the loop nor its effects run at compile time.
fn ee_index_range(ec: EeChecker&, a: const Ast&, sid: i64) {
    let stmt = a.stmts[sid];
    if stmt.a < 0 || stmt.b < 0 || stmt.c < 0 || stmt.d < 0 { return; }
    let test = a.exprs[stmt.b];
    let update = a.exprs[stmt.c];
    if test.kind != EXPR_BINARY || (test.op != BOP_LT && test.op != BOP_LE) ||
       update.kind != EXPR_UPDATE || update.op != 0 { return; }
    let target = a.exprs[update.a];
    let lhs = a.exprs[test.a];
    let bound = a.exprs[test.b];
    if target.kind != EXPR_IDENT || lhs.kind != EXPR_IDENT || target.a != lhs.a || bound.kind != EXPR_NUM { return; }
    var init: i64 = -1;
    if (stmt.flags & SF_INIT_EXPR) != 0 {
        let expr = a.exprs[stmt.a];
        if expr.kind != EXPR_ASSIGN || expr.op != AOP_EQ || (expr.flags & EF_PAT_TARGET) != 0 { return; }
        if a.exprs[expr.a].kind != EXPR_IDENT || a.exprs[expr.a].a != lhs.a { return; }
        init = expr.b;
    } else {
        let vars = a.stmts[stmt.a];
        if vars.kind != STMT_VAR || vars.b != 1 { return; }
        let decl = a.var_decls[vars.a];
        if decl.pat < 0 || a.pats[decl.pat].kind != PAT_IDENT || a.pats[decl.pat].a != lhs.a { return; }
        init = decl.init;
    }
    if init < 0 || a.exprs[init].kind != EXPR_NUM { return; }
    let start = a.exprs[init].num;
    if !(start >= 0.0 && start <= bound.num && bound.num <= 2147483647.0) { return; }
    let first = start as i64;
    let last = bound.num as i64;
    if first as f64 != start || last as f64 != bound.num { return; }
    let count = last - first + (if test.op == BOP_LE { 1 } else { 0 });
    if count < 1 || count > 65536 { return; }
    ec.ranges.push(SourceRange { sid: sid, name: lhs.a, first: first, count: count });
}

fn ee_in_range(a: const Ast&, r: SourceRange, pos: i64) -> bool {
    let loop_stmt = a.stmts[r.sid];
    return a.stmts[loop_stmt.d].pos <= pos && pos < loop_stmt.loop_end;
}

// Match only literal pieces and the induction variable. Preserve the
// runtime evaluation and require an exact match for the entire result.
recursive fn ee_range_piece(m: const Model&, a: const Ast&, id: i64, name: i64, n: i64, depth: i64, out: u8[>..]&) -> bool {
    if depth > 16 || id < 0 || out.len > SOURCE_TEXT_LIMIT { return false; }
    let e = a.exprs[id];
    if e.kind == EXPR_IDENT && e.a == name { ee_number_text(n as f64, out); return true; }
    if e.kind == EXPR_BINARY && e.op == BOP_ADD {
        return ee_range_piece(m, a, e.a, name, n, depth + 1, out) &&
               ee_range_piece(m, a, e.b, name, n, depth + 1, out);
    }
    return ee_primitive_text(m, e, out);
}

fn ee_body_expression(a: const Ast&, r: SourceRange) -> i64 {
    var body = a.stmts[a.stmts[r.sid].d];
    if body.kind == STMT_BLOCK && body.b > 0 { body = a.stmts[a.ids[body.a]]; }
    return if body.kind == STMT_EXPR { body.a } else { -1 };
}

fn ee_prefix_slice(m: const Model&, a: const Ast&, rhs: ExprNode, name: i64) -> bool {
    if rhs.kind != EXPR_CALL || rhs.a < 0 { return false; }
    let method = a.exprs[rhs.a];
    return method.kind == EXPR_MEMBER && (method.flags & (EF_COMPUTED | EF_PRIVATE)) == 0 &&
           model_atom_bytes(m, method.b) == "slice" && a.exprs[method.a].kind == EXPR_IDENT &&
           a.exprs[method.a].a == name;
}

// A self-append reads the prefix accumulated so far. Reserve the
// expansion before copying it, using the same budget as String.repeat.
fn ee_copy_prefix(m: const Model&, a: const Ast&, start: i64, count: i64, slice: i64, path: SourcePath&, out: u8[>..]&) -> bool {
    if out.len == start { return true; }
    var length = out.len - start;
    for i in count {
        if length > (path.repeat_budget + path.text_limit - start) / 2 { return false; }
        length *= 2;
    }
    let extra = start + length - path.text_limit;
    if extra > 0 {
        path.repeat_budget -= extra;
        path.text_limit += extra;
    }
    var prev: u8[>..] = [];
    for i in count {
        prev.resize(0, 0);
        prev.append(out[start..]);
        if slice >= 0 && !ee_slice_hint("slice", m, a, a.exprs[slice], 0, path, prev) { return false; }
        out.append(prev[..]);
    }
    return true;
}

// Index the original program once. Looking up potential values by
// name avoids scanning all declarations and assignments at every site.
// In particular, do not feed generated script declarations back into
// speculative analysis of unrelated sites in the enclosing program.
fn ee_index_source_values(ec: EeChecker&, m: const Model&, a: const Ast&) {
    ec.source_heads.resize(m.atoms.len, -1);
    for item in ec.projections {
        ec.source_values.push(SourceValue { projected: true, expr: item.expr, next: ec.source_heads[item.name] });
        ec.source_heads[item.name] = ec.source_values.len - 1;
    }
    ec.param_heads.resize(m.atoms.len, -1);
    ec.call_heads.resize(m.atoms.len, -1);
    for j in a.funcs.len - ec.start.funcs {
        let fid = ec.start.funcs + j;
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
    for j in a.stmts.len - ec.start.stmts {
        let i = ec.start.stmts + j;
        let stmt = a.stmts[i];
        if stmt.kind == STMT_FOR_OF && (stmt.flags & 3) != 0 && stmt.a >= 0 { ec.source_loops.push(i); }
        if stmt.kind == STMT_FOR { ee_index_range(ec, a, i); }
    }
    for i in a.var_decls.len - ec.start.decls {
        let idx = a.var_decls.len - 1 - i;
        let decl = a.var_decls[idx];
        if decl.init < 0 || decl.pat < 0 { continue; }
        let pat = a.pats[decl.pat];
        if pat.kind != PAT_IDENT || pat.a < 0 { continue; }
        ec.source_values.push(SourceValue { expr: decl.init, next: ec.source_heads[pat.a] });
        ec.source_heads[pat.a] = ec.source_values.len - 1;
    }
    for i in a.exprs.len - ec.start.exprs {
        let id = a.exprs.len - 1 - i;
        let assignment = a.exprs[id];
        if (assignment.kind == EXPR_CALL || assignment.kind == EXPR_NEW) && assignment.a >= 0 {
            let target = a.exprs[assignment.a];
            if target.kind == EXPR_IDENT && target.a >= 0 {
                ec.source_values.push(SourceValue { expr: id, next: ec.call_heads[target.a] });
                ec.call_heads[target.a] = ec.source_values.len - 1;
            } else if target.kind == EXPR_MEMBER && (target.flags & (EF_COMPUTED | EF_PRIVATE)) == 0 &&
                      assignment.c == 1 && model_atom_bytes(m, target.b) == "push" {
                ec.pushes.push(id);
            } else if target.kind == EXPR_MEMBER && (target.flags & (EF_COMPUTED | EF_PRIVATE)) == 0 &&
                      assignment.c > 0 && ee_element_callback(model_atom_bytes(m, target.b)) {
                let callback = a.exprs[a.ids[assignment.b]];
                if (callback.kind != EXPR_IDENT && callback.kind != EXPR_FUNC) || callback.a < 0 { continue; }
                let array = ee_source_list(a, target.a);
                if array < 0 || a.exprs[array].b == 0 { continue; }
                if callback.kind == EXPR_FUNC {
                    let fn_node = a.funcs[callback.a];
                    if fn_node.params_len == 0 { continue; }
                    let pat = a.pats[a.ids[fn_node.params_start]];
                    if pat.kind != PAT_IDENT || pat.a < 0 { continue; }
                    ec.source_params.push(SourceParam { array: array, fid: callback.a, next: ec.param_heads[pat.a] });
                    ec.param_heads[pat.a] = ec.source_params.len - 1;
                    continue;
                }
                // One index entry covers all calls from this iteration.
                ec.source_values.push(SourceValue { expr: array, next: ec.call_heads[callback.a] });
                ec.call_heads[callback.a] = ec.source_values.len - 1;
            }
        }
        if assignment.kind != EXPR_ASSIGN || (assignment.flags & EF_PAT_TARGET) != 0 || assignment.a < 0 { continue; }
        let lhs = a.exprs[assignment.a];
        if lhs.kind != EXPR_IDENT || lhs.a < 0 { continue; }
        if assignment.op == AOP_ADD {
            if ec.append_heads.len == 0 { ec.append_heads.resize(m.atoms.len, -1); }
            ec.source_values.push(SourceValue { expr: id, next: ec.append_heads[lhs.a] });
            ec.append_heads[lhs.a] = ec.source_values.len - 1;
            continue;
        }
        if assignment.op != AOP_EQ { continue; }
        ec.source_values.push(SourceValue { expr: assignment.b, next: ec.source_heads[lhs.a] });
        ec.source_heads[lhs.a] = ec.source_values.len - 1;
    }
    // A named helper may be published as a global property and
    // subsequently called through that property's identifier.
    for e in a.exprs[ec.start.exprs..] {
        if e.kind != EXPR_ASSIGN || e.op != AOP_EQ || (e.flags & EF_PAT_TARGET) != 0 || e.a < 0 || e.b < 0 { continue; }
        let lhs = a.exprs[e.a];
        let rhs = a.exprs[e.b];
        if lhs.kind == EXPR_MEMBER && (lhs.flags & (EF_COMPUTED | EF_PRIVATE)) == 0 && lhs.b >= 0 &&
           rhs.kind == EXPR_IDENT && rhs.a >= 0 && ec.call_heads[rhs.a] < 0 {
            ec.call_heads[rhs.a] = ec.call_heads[lhs.b];
        }
    }
}

// A joined source may depend on several literal bindings at once.
// Enumerate bounded paths through the syntax only. Never read a live
// binding or run a condition here. The exact text guard is mandatory.
struct SourcePath {
    helper_param: i64 = -1,
    helper_arg: i64 = -1,
    repeat_budget: i64 = 0,
    text_limit: i64 = SOURCE_TEXT_LIMIT,
    unit_arg: i64 = -1,
    unit_at: i64 = -1,
    max_choices: i64 = 2048,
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
    if size < 1 || size > path.max_choices / path.product || path.branches == 4 { return -1; }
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
    if param.array >= 0 {
        let list = a.exprs[param.array];
        let choice = ee_path_choice(path, -2 - param.fid, list.b);
        return if choice >= 0 { a.ids[list.a + choice] } else { -1 };
    }
    index = ec.call_heads[f.name_atom];
    var count: i64 = 0;
    while index >= 0 && count <= 256 {
        let call = a.exprs[ec.source_values[index].expr];
        count += if call.kind == EXPR_ARRAY { call.b } else { 1 };
        index = ec.source_values[index].next;
    }
    var choice = ee_path_choice(path, -2 - param.fid, count);
    if choice < 0 { return -1; }
    index = ec.call_heads[f.name_atom];
    while index >= 0 {
        let candidate = a.exprs[ec.source_values[index].expr];
        let width = if candidate.kind == EXPR_ARRAY { candidate.b } else { 1 };
        if choice < width { break; }
        choice -= width;
        index = ec.source_values[index].next;
    }
    if index < 0 { return -1; }
    let call = a.exprs[ec.source_values[index].expr];
    if call.kind == EXPR_ARRAY {
        return if param.slot == 0 { a.ids[call.a + choice] } else { -1 };
    }
    if call.c > param.slot {
        let arg = a.ids[call.b + param.slot];
        if arg < 0 { return -1; }
        let value = a.exprs[arg];
        if value.kind != EXPR_IDENT || value.a != ATOM_UNDEFINED { return arg; }
    }
    let pat = a.pats[a.ids[f.params_start + param.slot]];
    return if pat.kind == PAT_ASSIGN { pat.b } else { -1 };
}

fn ee_binding_hint(ec: const EeChecker&, a: const Ast&, site: SourceSite, id: i64, path: SourcePath&) -> i64 {
    let e = a.exprs[id];
    var value: i64 = -1;
    if site.depth == 0 {
        if e.a < 0 || e.a >= ec.source_heads.len { return -1; }
        let actual = ee_join_parameter(ec, a, id, path);
        if actual >= 0 { return actual; }
        if site.caller >= 0 {
            let f = a.funcs[site.caller];
            if f.source_start <= e.pos && e.pos < f.source_end {
                var head = ec.source_heads[e.a];
                var local: i64 = -1;
                while head >= 0 {
                    let v = ec.source_values[head];
                    if v.projected { local = -1; break; }
                    if v.expr >= 0 && v.expr < id && v.expr > local && a.exprs[v.expr].pos >= f.source_start { local = v.expr; }
                    head = v.next;
                }
                if local >= 0 { return local; }
            }
        }
        if path.branches > 0 {
            // Trace reads inside a selected argument to the latest earlier
            // write, keeping related parameters on the same invocation.
            var head = ec.source_heads[e.a];
            var prior: i64 = -1;
            while head >= 0 {
                let v = ec.source_values[head];
                if v.projected { prior = -1; break; }
                if v.expr < id && v.expr > prior { prior = v.expr; }
                head = v.next;
            }
            if prior >= 0 { return prior; }
        }
        // The text of a function can precede a later initializer which
        // has already run by the time the function is called. Prefer
        // earlier hints, then try the later one. Actual TDZ and binding
        // reads still occur before the exact string comparison.
        var index = ec.source_heads[e.a];
        var limit = id;
        if site.caller >= 0 {
            var next = index;
            while next >= 0 && ec.source_values[next].expr >= id { next = ec.source_values[next].next; }
            if next < 0 { limit = a.exprs.len; }
            else { index = next; }
        }
        while index >= 0 {
            let item = ec.source_values[index];
            if item.expr < limit {
                if !item.projected { return item.expr; }
                var head = index;
                var count: i64 = 0;
                while head >= 0 && count <= 256 {
                    let hint = ec.source_values[head];
                    if hint.projected && hint.expr < limit { count += 1; }
                    head = hint.next;
                }
                var choice = if count == 1 { 0 } else { ee_path_choice(path, id, count) };
                if choice < 0 { return -1; }
                while index >= 0 {
                    let hint = ec.source_values[index];
                    if hint.projected && hint.expr < limit {
                        if choice == 0 { return hint.expr; }
                        choice -= 1;
                    }
                    index = hint.next;
                }
                return -1;
            }
            index = item.next;
        }
    } else {
        // Only use initializers in the same nested script.
        for i in site.decl_end - site.decl_start {
            let decl = a.var_decls[site.decl_start + i];
            if decl.pat < 0 || decl.init < 0 { continue; }
            let pat = a.pats[decl.pat];
            if pat.kind != PAT_IDENT || pat.a != e.a { continue; }
            if decl.init < id { return decl.init; }
            if site.caller >= 0 && value < 0 { value = decl.init; }
        }
    }
    return value;
}

// Only predict plain substitutions. Custom methods and changes
// to the arguments are observed by the original call and guard.
fn ee_substitute_text(find: const u8[:], start: i64, split: i64, out: u8[>..]&) -> bool {
    if find.len > 128 || out.len > SOURCE_TEXT_LIMIT { return false; }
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

// Represent a rest argument list as a read-only window onto the
// existing syntax. Every lookup for this invocation shares its choice.
fn ee_rest_window(ec: const EeChecker&, a: const Ast&, site: SourceSite, name: i64, path: SourcePath&) -> ExprNode {
    if site.depth != 0 || site.caller < 0 { return ExprNode {}; }
    let f = a.funcs[site.caller];
    if f.params_len == 0 || f.name_atom < 0 || f.name_atom >= ec.call_heads.len { return ExprNode {}; }
    let skip = f.params_len - 1;
    let rest = a.pats[a.ids[f.params_start + skip]];
    if rest.kind != PAT_REST || a.pats[rest.a].kind != PAT_IDENT || a.pats[rest.a].a != name { return ExprNode {}; }
    let head = ec.call_heads[f.name_atom];
    var index = head;
    var count: i64 = 0;
    while index >= 0 && count <= 256 { count += 1; index = ec.source_values[index].next; }
    let choice = ee_path_choice(path, -2 - site.caller, count);
    if choice < 0 { return ExprNode {}; }
    index = head;
    for i in choice { index = ec.source_values[index].next; }
    let call = a.exprs[ec.source_values[index].expr];
    if call.kind != EXPR_CALL && call.kind != EXPR_NEW { return ExprNode {}; }
    var start = call.b;
    var size = call.c;
    if size == 1 && a.exprs[a.ids[start]].kind == EXPR_SPREAD {
        let spread = a.exprs[a.ids[start]].a;
        var source = ee_source_list(a, spread);
        if source < 0 && spread >= 0 && a.exprs[spread].kind == EXPR_IDENT {
            for sid in ec.source_loops {
                let stmt = a.stmts[sid];
                let pat = a.pats[stmt.a];
                if pat.kind != PAT_IDENT || pat.a != a.exprs[spread].a { continue; }
                let rows = ee_source_list(a, stmt.b);
                if rows < 0 { continue; }
                let table = a.exprs[rows];
                let row = ee_path_choice(path, spread, table.b);
                if row < 0 { return ExprNode {}; }
                source = ee_source_list(a, a.ids[table.a + row]);
                break;
            }
        }
        if source < 0 { return ExprNode {}; }
        start = a.exprs[source].a;
        size = a.exprs[source].b;
    }
    if size < skip { return ExprNode {}; }
    return ExprNode { kind: EXPR_ARRAY, a: start + skip, b: size - skip };
}

fn ee_list_window(ec: const EeChecker&, m: const Model&, a: const Ast&, site: SourceSite, id: i64, path: SourcePath&) -> ExprNode {
    var base = id;
    let call = a.exprs[id];
    if call.kind == EXPR_CALL && call.a >= 0 {
        let prop = a.exprs[call.a];
        if prop.kind == EXPR_MEMBER && (prop.flags & (EF_COMPUTED | EF_PRIVATE)) == 0 &&
           model_atom_bytes(m, prop.b) == "slice" { base = prop.a; }
    }
    if base < 0 { return ExprNode {}; }
    var array = a.exprs[base];
    if array.kind == EXPR_IDENT {
        array = ee_rest_window(ec, a, site, array.a, path);
        if array.kind != EXPR_ARRAY {
            let init = ee_binding_hint(ec, a, site, base, path);
            if init < 0 { return ExprNode {}; }
            array = a.exprs[init];
        }
    }
    if base == id { return array; }
    if array.kind != EXPR_ARRAY || call.c > 2 { return ExprNode {}; }
    var bounds: i64[2] = [0, array.b];
    for i in call.c {
        let n, known = ee_size_hint(m, a, a.ids[call.b + i]);
        if !known || !(n >= -2147483648.0 && n <= 2147483647.0) { return ExprNode {}; }
        var offset = n as i64;
        if offset < 0 { offset += array.b; }
        bounds[i] = ee_clamp_index(offset, array.b);
    }
    array.a += bounds[0];
    array.b = ee_clamp_index(bounds[1] - bounds[0], array.b);
    return array;
}

// A list initialized empty and populated by a single push before a
// for-of loop gives the loop variable a candidate expression. The
// runtime iterator and the assembled string are still observed.
fn ee_pushed_item(ec: const EeChecker&, m: const Model&, a: const Ast&, stmt: StmtNode) -> i64 {
    if stmt.b < 0 || a.exprs[stmt.b].kind != EXPR_IDENT { return -1; }
    let name = a.exprs[stmt.b].a;
    let list = ee_source_list(a, stmt.b);
    if list < 0 || a.exprs[list].b != 0 { return -1; }
    var item: i64 = -1;
    for id in ec.pushes {
        if id <= list || id >= stmt.b { continue; }
        let call = a.exprs[id];
        let member = a.exprs[call.a];
        let obj = a.exprs[member.a];
        if obj.kind != EXPR_IDENT || obj.a != name || model_atom_bytes(m, member.b) != "push" { continue; }
        if item >= 0 { return -1; }
        item = a.ids[call.b];
    }
    return item;
}

// A plain Boolean data property on a literal argument can distinguish
// paths through conditional increments. Do not invoke getters or follow
// prototype chains. Unknown conditions provide no counter prediction.
fn ee_option_hint(ec: const EeChecker&, a: const Ast&, site: SourceSite, id: i64, path: SourcePath&) -> i64 {
    if id < 0 { return -1; }
    let e = a.exprs[id];
    let invert = e.kind == EXPR_UNARY && e.op == UOP_NOT;
    let member = if invert { a.exprs[e.a] } else { e };
    if member.kind != EXPR_MEMBER || (member.flags & (EF_COMPUTED | EF_PRIVATE)) != 0 { return -1; }
    var base = member.a;
    for step in 6 {
        if base < 0 { return -1; }
        let obj = a.exprs[base];
        if obj.kind == EXPR_IDENT { base = ee_binding_hint(ec, a, site, base, path); continue; }
        if obj.kind != EXPR_OBJECT { return -1; }
        var enabled = false;
        for i in obj.b {
            let item = a.props[obj.a + i];
            if item.kind != PROP_DATA || (item.flags & PF_COMPUTED) != 0 { return -1; }
            if item.key_atom == member.b {
                if item.val_expr < 0 || a.exprs[item.val_expr].kind != EXPR_BOOL { return -1; }
                enabled = a.exprs[item.val_expr].a != 0;
            }
        }
        return if enabled != invert { 1 } else { 0 };
    }
    return -1;
}

struct SourceCounter {
    name: i64 = -1,
    start: i64 = 0,
    end: i64 = 0,
    delta: i64 = 0,
    budget: i64 = 256,
}

// Only standalone ++/-- statements contribute to the predicted offset.
// Unknown branches and nested loops cannot increase the analysis budget.
recursive fn ee_count_updates(ec: const EeChecker&, m: const Model&, a: const Ast&, site: SourceSite, sid: i64, counter: SourceCounter&, path: SourcePath&) {
    if sid < 0 || counter.budget == 0 { return; }
    counter.budget -= 1;
    let stmt = a.stmts[sid];
    if stmt.pos >= counter.end { return; }
    if stmt.kind == STMT_BLOCK {
        for j in stmt.b {
            if counter.budget == 0 { return; }
            ee_count_updates(ec, m, a, site, a.ids[stmt.a+j], counter, path);
        }
    } else if stmt.kind == STMT_FOR_OF && ee_pushed_item(ec, m, a, stmt) >= 0 {
        ee_count_updates(ec, m, a, site, stmt.c, counter, path);
    } else if stmt.kind == STMT_IF {
        let branch = ee_option_hint(ec, a, site, stmt.a, path);
        if branch >= 0 { ee_count_updates(ec, m, a, site, if branch == 1 { stmt.b } else { stmt.c }, counter, path); }
    } else if stmt.kind == STMT_EXPR && stmt.a >= 0 && stmt.pos > counter.start {
        let update = a.exprs[stmt.a];
        if update.kind != EXPR_UPDATE || update.a < 0 { return; }
        let target = a.exprs[update.a];
        if target.kind == EXPR_IDENT && target.a == counter.name {
            counter.delta += if update.op == 0 { 1 } else { -1 };
        }
    }
}

recursive fn ee_join_text(ec: const EeChecker&, m: const Model&, a: const Ast&, site: SourceSite, id: i64, path: SourcePath&, depth: i64, out: u8[>..]&) -> bool {
    if id < 0 || depth > 32 || path.remaining == 0 || out.len > path.text_limit { return false; }
    path.remaining -= 1;
    let e = a.exprs[id];
    if ee_primitive_text(m, e, out) { return true; }
    if e.kind == EXPR_BINARY || e.kind == EXPR_UNARY || e.kind == EXPR_CALL {
        let number, known = ee_size_hint(m, a, id);
        if known { ee_number_text(number, out); return true; }
    }
    if e.kind == EXPR_IDENT {
        if path.helper_param >= 0 && path.helper_param == e.a {
            let name = path.helper_param;
            path.helper_param = -1;
            let ok = ee_join_text(ec, m, a, site, path.helper_arg, path, depth + 1, out);
            path.helper_param = name;
            return ok;
        }
        if site.depth == 0 {
            for r in ec.ranges {
                if r.name == e.a && ee_in_range(a, r, e.pos) {
                    let choice = ee_path_choice(path, a.stmts[r.sid].c, r.count);
                    if choice < 0 { return false; }
                    ee_number_text((r.first + choice) as f64, out);
                    return true;
                }
            }
        }
        if site.depth == 0 && ec.pushes.len > 0 {
            for sid in ec.source_loops {
                let stmt = a.stmts[sid];
                let pat = a.pats[stmt.a];
                if pat.kind != PAT_IDENT || pat.a != e.a || stmt.pos >= e.pos || stmt.loop_end <= e.pos { continue; }
                let item = ee_pushed_item(ec, m, a, stmt);
                if item >= 0 { return ee_join_text(ec, m, a, site, item, path, depth+1, out); }
            }
        }
        let start = out.len;
        let value = ee_binding_hint(ec, a, site, id, path);
        if value >= 0 && a.exprs[value].kind == EXPR_NUM && site.caller >= 0 && site.depth == 0 {
            let owner = a.funcs[site.caller];
            let init = a.exprs[value];
            if owner.source_start <= init.pos && init.pos < e.pos && e.pos < owner.source_end {
                var counter = SourceCounter { name: e.a, start: init.pos, end: e.pos };
                ee_count_updates(ec, m, a, site, owner.body_stmt, counter, path);
                ee_number_text(init.num + counter.delta as f64, out);
                return true;
            }
        }
        if !ee_join_text(ec, m, a, site, value, path, depth + 1, out) { return false; }
        // Each append contributes a literal piece or a bounded series.
        if site.depth == 0 && e.a >= 0 && e.a < ec.append_heads.len {
            var next = ec.append_heads[e.a];
            while next >= 0 {
                let append = ec.source_values[next];
                if append.expr >= id { break; }
                if append.expr > value {
                    var series = SourceRange {};
                    for r in ec.ranges {
                        if r.count <= 4096 && ee_body_expression(a, r) == append.expr && e.pos >= a.stmts[r.sid].loop_end { series = r; break; }
                    }
                    let right = a.exprs[append.expr].b;
                    let rhs = a.exprs[right];
                    if rhs.kind == EXPR_IDENT && rhs.a == e.a {
                        let copies = if series.sid >= 0 { series.count } else { 1 };
                        if !ee_copy_prefix(m, a, start, copies, -1, path, out) { return false; }
                    } else if series.sid >= 0 {
                        for j in series.count {
                            if !ee_range_piece(m, a, right, series.name, series.first + j, 0, out) { return false; }
                        }
                    } else if ee_prefix_slice(m, a, rhs, e.a) {
                        if !ee_copy_prefix(m, a, start, 1, right, path, out) { return false; }
                    } else if !ee_join_text(ec, m, a, site, right, path, depth + 1, out) { return false; }
                }
                next = append.next;
            }
        }
        return true;
    }
    if e.kind == EXPR_CALL && ee_code_units(m, a, e, out) { return true; }
    if e.kind == EXPR_CALL && e.a >= 0 {
        let method = a.exprs[e.a];
        if method.kind == EXPR_IDENT && e.c == 1 && path.helper_arg < 0 {
            let value = ee_binding_hint(ec, a, site, e.a, path);
            if value < 0 || a.exprs[value].kind != EXPR_FUNC { return false; }
            let fid = a.exprs[value].a;
            let f = a.funcs[fid];
            if f.params_len != 1 { return false; }
            let param = a.pats[a.ids[f.params_start]];
            if param.kind != PAT_IDENT { return false; }
            path.helper_param = param.a;
            path.helper_arg = a.ids[e.b];
            let ok = ee_join_text(ec, m, a, site, ee_result_expr(a, fid), path, depth + 1, out);
            path.helper_param = -1;
            path.helper_arg = -1;
            return ok;
        }
        if method.kind != EXPR_MEMBER || method.a < 0 || (method.flags & (EF_COMPUTED | EF_PRIVATE)) != 0 { return false; }
        let name = model_atom_bytes(m, method.b);
        if name == "fromCharCode" && e.c == 1 && path.unit_arg < 0 && out.len > 0 && out[0] == '/' &&
           a.exprs[method.a].kind == EXPR_IDENT && a.exprs[method.a].a == ATOM_STRING {
            path.unit_arg = a.ids[e.b];
            path.unit_at = out.len;
            return true;
        }
        if name == "join" || name == "stringify" {
            let json = name == "stringify";
            let base = a.exprs[method.a];
            if json && (e.c != 1 || base.kind != EXPR_IDENT || base.a != ATOM_JSON) { return false; }
            let arg = if json { a.ids[e.b] } else { method.a };
            if json && arg >= 0 && a.exprs[arg].kind == EXPR_STR {
                return ee_quoted_hint(model_atom_bytes(m, a.exprs[arg].a), out);
            }
            let array = ee_list_window(ec, m, a, site, arg, path);
            if !json && site.depth == 0 && base.kind == EXPR_IDENT && array.kind == EXPR_ARRAY && array.b == 0 &&
               (e.c == 0 || (e.c == 1 && a.exprs[a.ids[e.b]].kind == EXPR_STR)) {
                for r in ec.ranges {
                    if !ee_in_range(a, r, e.pos) { continue; }
                    let head = ee_body_expression(a, r);
                    if head < 0 || head >= id { continue; }
                    let push = a.exprs[head];
                    if push.kind != EXPR_CALL || push.c != 1 || push.a < 0 { continue; }
                    let member = a.exprs[push.a];
                    if member.kind != EXPR_MEMBER || (member.flags & (EF_COMPUTED | EF_PRIVATE)) != 0 ||
                       model_atom_bytes(m, member.b) != "push" || a.exprs[member.a].kind != EXPR_IDENT || a.exprs[member.a].a != base.a { continue; }
                    let last = ee_path_choice(path, a.stmts[r.sid].c, r.count);
                    if last < 0 { return false; }
                    for j in last + 1 {
                        if j > 0 {
                            if e.c == 0 { out.push(','); }
                            else { out.append(model_atom_bytes(m, a.exprs[a.ids[e.b]].a)); }
                        }
                        if !ee_range_piece(m, a, a.ids[push.b], r.name, r.first + j, 0, out) { return false; }
                    }
                    return true;
                }
            }
            return ee_array_text(m, a, array, e, json, out);
        }
        if name == "toString" && e.c == 0 {
            return ee_join_text(ec, m, a, site, method.a, path, depth + 1, out);
        }
        if name == "trim" || name == "trimStart" || name == "trimEnd" || name == "trimLeft" || name == "trimRight" {
            let mark = out.len;
            if !ee_join_text(ec, m, a, site, method.a, path, depth + 1, out) { return false; }
            return ee_trim_hint(name, mark, out);
        }
        if name == "slice" || name == "substr" || name == "substring" || name == "repeat" {
            let mark = out.len;
            if !ee_join_text(ec, m, a, site, method.a, path, depth + 1, out) { return false; }
            return ee_slice_hint(name, m, a, e, mark, path, out);
        }
        if name == "concat" {
            if !ee_join_text(ec, m, a, site, method.a, path, depth + 1, out) { return false; }
            for i in e.c {
                if !ee_join_text(ec, m, a, site, a.ids[e.b + i], path, depth + 1, out) { return false; }
            }
            return true;
        }
        if name != "replace" || e.c != 2 { return false; }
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
        let table = ee_list_window(ec, m, a, site, e.a, path);
        if table.kind == EXPR_ARRAY && e.b >= 0 {
            let key = a.exprs[e.b];
            if key.kind == EXPR_BINARY && key.op == BOP_SUB && key.a >= 0 && key.b >= 0 {
                let length = a.exprs[key.a];
                let tail = a.exprs[key.b];
                if length.kind == EXPR_MEMBER && length.b == ATOM_LENGTH && (length.flags & EF_COMPUTED) == 0 &&
                   tail.kind == EXPR_NUM && tail.num >= 1.0 && tail.num <= table.b as f64 {
                    let item = a.ids[table.a + table.b - (tail.num as i64)];
                    return ee_join_text(ec, m, a, site, item, path, depth + 1, out);
                }
            }
        }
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

// A single code unit can have tens of thousands of statically known
// values. Compile the exact set into bitmaps instead of emitting one
// closure and one string comparison per variant. Only empty programs
// and standalone unflagged RegExp literals share executable code.
// All exceptions take the ordinary parse/resolve/lower path.
fn ee_unit_number(text: const u8[:]) -> i64 {
    if text.len == 0 || text.len > 16 { return -1; }
    var radix: i64 = 10;
    var at: i64 = 0;
    if text.len > 2 && text[0] == '0' && (text[1] == 'x' || text[1] == 'X') { radix = 16; at = 2; }
    var n: i64 = 0;
    while at < text.len {
        if !lex_is_hex(text[at]) { return -1; }
        let digit = lex_hex_val(text[at]);
        if digit >= radix { return -1; }
        n = n * radix + digit;
        if n > 65535 { return -1; }
        at += 1;
    }
    return n;
}

fn ee_unit_sources(ec: EeChecker&, m: Model&, a: Ast&, site: SourceSite, path: SourcePath, text: const u8[:]) {
    if path.unit_arg < 0 || path.product != 1 || path.unit_at < 1 || path.unit_at > text.len ||
       text.len > 128 || text[0] != '/' || site.depth != 0 || site.kind != SOURCE_DIRECT ||
       site.adapter != 0 || ec.unit_budget <= 0 { return; }
    for byte in text { if byte >= 128 { return; } }
    var empty: u8[>..] = [];
    var regex: u8[>..] = [];
    var seen: u8[>..] = [];
    empty.resize(8192, 0);
    regex.resize(8192, 0);
    seen.resize(8192, 0);
    var exceptions: i64[>..] = [];
    var probe = Model {};
    model_init(probe);
    var check = EeChecker {};
    var digits: u8[>..] = [];
    var choice: i64 = 0;
    var limit: i64 = 1;
    var have_empty = false;
    var have_regex = false;
    while choice < limit {
        if ec.unit_budget == 0 { return; }
        ec.unit_budget -= 1;
        var unit = SourcePath { text_limit: 16, choices: choice, max_choices: 65536 };
        digits.resize(0, 0);
        if !ee_join_text(ec, m, a, site, path.unit_arg, unit, 0, digits) { return; }
        let cu = ee_unit_number(digits[..]);
        if cu < 0 { return; }
        limit = unit.product;
        choice += 1;
        let slot = cu >> 3;
        let bit = (1 << (cu & 7)) as! u8;
        if (seen[slot] & bit) != 0 { continue; }
        seen[slot] |= bit;
        probe.src.resize(0, 0);
        probe.src.append(text[..path.unit_at]);
        lex_push_utf8(probe.src, cu);
        probe.src.append(text[path.unit_at..]);
        var l = Lexer {};
        l.cur = lex_scan_one(l, probe);
        if !probe.has_error && l.cur.kind == TK_EOF {
            empty[slot] |= bit;
            have_empty = true;
            continue;
        }
        if !probe.has_error && l.cur.start == 0 && (l.cur.kind == TK_SLASH || l.cur.kind == TK_DIV_ASSIGN) {
            lex_rescan_regex(l, probe);
            if !probe.has_error && l.cur.end == probe.src.len && l.cur.aux_atom == 0 &&
               ee_regex_literal(check, probe, l.cur.atom, l.cur.aux_atom) {
                regex[slot] |= bit;
                have_regex = true;
                continue;
            }
        }
        probe.has_error = false;
        probe.diags.resize(0, Diagnostic {});
        probe.diag_bytes.resize(0, 0);
        if exceptions.len == 32 { return; }
        exceptions.push(model_intern(m, probe.src[..]));
    }
    for atom in exceptions {
        let args: i64[1] = [atom];
        ee_add_source(ec, m, a, site, args[..], true);
    }
    let before = model_intern(m, text[..path.unit_at]);
    let after = model_intern(m, text[path.unit_at..]);
    for i in 2 {
        if (i == 0 && !have_empty) || (i == 1 && !have_regex) { continue; }
        let mask = if i == 0 { model_intern(m, empty[..]) } else { model_intern(m, regex[..]) };
        let first = a.source_args.len;
        a.source_args.push(before);
        a.source_args.push(after);
        a.exprs[site.eid].source_kind = SOURCE_DIRECT as i32;
        a.exprs[site.eid].source_count += 1;
        a.prepared.push(PreparedSource { units: mask, regex: i == 1, first: first, count: 2 });
    }
}

fn ee_joined_sources(ec: EeChecker&, m: Model&, a: Ast&, site: SourceSite) {
    let call = ee_source_args(a, site);
    let count = if source_constructor(site.kind) { call.c } else { 1 };
    var ids: i64[>..] = [];
    for i in count { ids.push(a.ids[call.b + i]); }
    ee_join_ids(ec, m, a, site, ids[..]);
}

// Concatenation coerces its operands while evaluating argument expressions.
// The constructor converts the remaining parameter objects only afterwards.
// Consider just the finite list at this site with a literal function body.
fn ee_numbered_source(ec: EeChecker&, m: Model&, a: Ast&, site: SourceSite, ids: const i64[:]) {
    let last = ids.len - 1;
    if last < 1 || ids[last] < 0 || a.exprs[ids[last]].kind != EXPR_STR { return; }
    var args: i64[>..] = [];
    args.resize(ids.len, -1);
    args[last] = a.exprs[ids[last]].a;
    var counter = ParameterCounter { enabled: true };
    var buffer: u8[>..] = [];
    var total: i64 = 0;
    for phase in 2 {
        for i in last {
            if ids[i] < 0 { return; }
            let e = a.exprs[ids[i]];
            let joined = e.kind == EXPR_BINARY && e.op == BOP_ADD;
            if joined != (phase == 0) { continue; }
            buffer.clear();
            if !ee_coercion_text(m, a, ids[i], counter, 0, buffer) { return; }
            total += buffer.len;
            if total > SOURCE_TEXT_LIMIT { return; }
            args[i] = model_intern(m, buffer[..]);
        }
    }
    if counter.name >= 0 { ee_add_source(ec, m, a, site, args[..], true); }
}

// Ordinary calls, flattened spreads and indirect callbacks use the
// same bounded discovery. Hold a private list of expression IDs since
// parsing any candidate may grow the original AST arenas.
fn ee_join_ids(ec: EeChecker&, m: Model&, a: Ast&, site: SourceSite, ids: const i64[:]) {
    let count = ids.len;
    if count == 0 { return; }
    if source_constructor(site.kind) { ee_numbered_source(ec, m, a, site, ids); }
    var args: i64[>..] = [];
    var buffer: u8[>..] = [];
    var choice: i64 = 0;
    var limit: i64 = 1;
    var total: i64 = 0;
    while choice < limit {
        var path = SourcePath { repeat_budget: ec.repeat_budget, choices: choice };
        args.resize(0, 0);
        for i in count {
            buffer.resize(0, 0);
            if !ee_literal_text(m, a, ids[i], SourceInput {}, buffer) {
                buffer.resize(0, 0);
                if site.depth > 2 || ids[i] < 0 { break; }
                if !ee_join_text(ec, m, a, site, ids[i], path, 0, buffer) {
                    buffer.resize(0, 0);
                    if !source_constructor(site.kind) || !ee_constructor_text(m, a, ids[i], buffer) { break; }
                }
                if buffer.len > path.text_limit { break; }
            }
            if path.unit_arg >= 0 {
                if count == 1 { ee_unit_sources(ec, m, a, site, path, buffer[..]); }
                return;
            }
            total += buffer.len;
            // Keep the larger cross product for small sources only.
            if choice >= 256 && total > SOURCE_TEXT_LIMIT { return; }
            let atom = model_intern(m, buffer[..]);
            args.push(atom);
        }
        ec.repeat_budget = path.repeat_budget;
        if args.len == count { ee_add_source(ec, m, a, site, args[..], true); }
        if path.product > limit { limit = path.product; }
        choice += 1;
    }
}

fn ee_compile_site(ec: EeChecker&, m: Model&, a: Ast&, original: SourceSite) {
    var site = original;
    if site.kind == SOURCE_FUNCTION && site.bound_count == 0 {
        // Alias collection precedes preparation. A previous eval may
        // now have a parsed result identifying a generator or async
        // constructor. The identity guard still checks the exact kind.
        let expr = a.exprs[site.eid];
        var callee = a.exprs[expr.a];
        if site.adapter == SOURCE_REFLECT_CALL { callee = a.exprs[a.ids[expr.b + 1]]; }
        else if site.adapter >= SOURCE_REFLECT_APPLY { callee = a.exprs[a.ids[expr.b]]; }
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
    a.exprs[site.eid].source_first = a.prepared.len as i32;
    if site.bound_count > 0 {
        var ids: i64[>..] = [];
        let shape = a.ids.len;
        a.ids.push(site.bound_count);
        // The last bind is the outermost wrapper. Arguments reach the
        // constructor in the opposite order, followed by the call inputs.
        for j in site.bound_count {
            let outer = a.exprs[ec.bound_chain[site.bound_start + j]];
            a.ids.push(if outer.c > 0 { outer.c - 1 } else { 0 });
            let bind = a.exprs[ec.bound_chain[site.bound_start + site.bound_count - j - 1]];
            if bind.c > 1 { ids.append(a.ids[bind.b + 1..bind.b + bind.c]); }
        }
        let count = if source_constructor(site.kind) { call.c } else { 1 };
        if count > 0 { ids.append(a.ids[call.b..call.b + count]); }
        let first = a.prepared.len;
        ee_join_ids(ec, m, a, site, ids[..]);
        if a.prepared.len > first { a.prepared[first].bound_shape = shape; }
        return;
    }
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
    if ee_source_candidate(ec, m, a, site, SourceInput {}, site.list_hint >= 0) { return; }
    ee_joined_sources(ec, m, a, site);
    if source_list_slot(site.adapter) >= 0 || (site.literals_only && site.returned_by < 0) { return; }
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
        a.exprs[id].source_first = a.prepared.len as i32;
        a.eval_callbacks = id;
    }
    let site = SourceSite { eid: a.eval_callbacks, kind: SOURCE_INDIRECT };
    a.exprs[site.eid].b = offset;
    if ee_source_candidate(ec, m, a, site, SourceInput {}, true) { return; }
    if ec.source_heads.len == 0 { ee_index_source_values(ec, m, a); }
    ee_joined_sources(ec, m, a, site);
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
    for i in end - ec.start.exprs {
        let call = a.exprs[ec.start.exprs+i];
        if call.kind != EXPR_CALL || call.a < 0 || call.c < 1 { continue; }
        let target = a.exprs[call.a];
        if target.kind != EXPR_MEMBER || target.a < 0 || (target.flags & (EF_COMPUTED | EF_PRIVATE)) != 0 { continue; }
        let name = model_atom_bytes(m, target.b);
        if name == "bind" && call.c >= 2 && ee_source_target(ec, m, a, a.exprs[target.a]) == SOURCE_INDIRECT {
            ee_callback_argument(ec, m, a, call.b + 1);
            continue;
        }
        let factory = (name == "from" || name == "fromAsync") && call.c >= 2;
        if !factory && !ee_element_callback(name) { continue; }
        let cb = a.ids[if factory { call.b + 1 } else { call.b }];
        if cb < 0 || a.exprs[cb].kind != EXPR_IDENT || ee_source_target(ec, m, a, a.exprs[cb]) != SOURCE_INDIRECT { continue; }
        let list = ee_source_list(a, if factory { a.ids[call.b] } else { target.a });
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
    for j in classes - ec.start.classes {
        let cid = ec.start.classes+j;
        let c = a.classes[cid];
        if c.ctor < 0 || c.super_expr < 0 || c.name_atom < 0 || (a.funcs[c.ctor].flags & FN_DEFAULT_CTOR) == 0 { continue; }
        let kind = ee_source_target(ec, m, a, a.exprs[c.super_expr]);
        if !source_constructor(kind) { continue; }
        let eid = ast_add_expr(a, ExprNode { kind: EXPR_SUPER, pos: c.pos });
        a.exprs[eid].source_first = a.prepared.len as i32;
        let site = SourceSite { eid: eid, kind: kind };
        for i in end - ec.start.exprs {
            let call = a.exprs[ec.start.exprs+i];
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
