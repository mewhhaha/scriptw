// Link local JavaScript modules at compile time. Each source shares the
// atom and syntax arenas, but has a separate strict lexical environment.
import std;
import os;
import json;
import model;
import ast;
import parser;
import prepare;
import source_text;
import resolve;

// The driver supplies validated, normalized rows. Recheck all lengths,
// type codes and names here before using any declaration to emit Wasm.
fn host_declarations(m: Model&, rows: const u8[:]) -> bool {
    var pos: i64 = 0;
    var offset: i64 = 65536;
    while pos < rows.len {
        if m.hosts.len >= 256 { return false; }
        var atoms: i64[3] = [0,0,0];
        for field in 3 {
            let start = pos;
            while pos < rows.len && rows[pos] != 9 && rows[pos] != 10 {
                let c = rows[pos];
                if field < 2 {
                    let alpha = (c >= 'A' && c <= 'Z') || (c >= 'a' && c <= 'z');
                    let digit = pos > start && c >= '0' && c <= '9';
                    let path = field == 0 && pos > start && (c == ':' || c == '/' || c == '-' || c == '.');
                    if !alpha && !digit && !path && !(c == '_' && (field == 1 || pos > start)) && !(field == 1 && c == '$') { return false; }
                }
                pos += 1;
            }
            if pos == start || pos == rows.len || (rows[pos] == 10) != (field == 2) { return false; }
            atoms[field] = model_intern(m, rows[start..pos]);
            pos += 1;
        }
        let spec = model_atom_bytes(m, atoms[0]);
        if spec == "scriptw:utf8" || spec == "scriptw" || spec == "scriptw_host" || spec == "scriptw_runtime" || spec == "scriptw_foreign" || spec == "wasi_snapshot_preview1" { return false; }
        for item in m.hosts { if item.spec == atoms[0] && item.name == atoms[1] { return false; } }
        let sig = model_atom_bytes(m, atoms[2]);
        var h = HostBinding { spec: atoms[0], name: atoms[1], signature: atoms[2] };
        if sig[0] == '#' {
            if sig.len < 2 || sig.len > 10 { return false; }
            for j in sig.len - 1 {
                let c = sig[j+1];
                if c < '0' || c > '9' { return false; }
                h.length = h.length * 10 + (c as i64 - 48);
            }
            h.offset = offset;
            offset += (h.length + 65535) & -65536;
            if h.length == 0 || offset > 268435456 + 65536 { return false; }
        } else {
            h.asynchronous = sig[0] == '!';
            let start: i64 = if h.asynchronous { 1 } else { 0 };
            h.arity = sig.len - start - 2;
            if h.arity < 0 || h.arity > 64 || sig[sig.len-2] != '>' { return false; }
            for j in h.arity + 1 {
                let c = sig[if j == h.arity { sig.len-1 } else { start+j }];
                if c != 'n' && c != 's' && c != 'b' && !(j == h.arity && c == 'v') { return false; }
            }
        }
        m.hosts.push(h);
    }
    return true;
}

fn module_binding(a: Ast&, name: i64, data: i64, kind: i64) {
    let e = ast_add_expr(a, ExprNode { kind: EXPR_MODULE_DATA, a: data, b: kind });
    let pat = ast_add_pat(a, PatNode { kind: PAT_IDENT, a: name });
    let decl = a.var_decls.len;
    a.var_decls.push(VarDecl { pat: pat, init: e });
    let s = ast_add_stmt(a, StmtNode { kind: STMT_VAR, a: decl, b: 1, flags: VK_CONST });
    let ex = ast_add_stmt(a, StmtNode { kind: STMT_EXPORT_DECL, a: s, flags: SF_EXPORT_STMT });
    a.ids.push(ex);
}

fn module_host(m: Model&, a: Ast&, spec: i64) {
    a.is_module = true;
    a.is_strict = true;
    a.root_start = a.ids.len;
    if model_atom_bytes(m, spec) == "scriptw:utf8" {
        for key in ["encode", "decode", "decodeStrict", "decodeRange"] {
            let name = model_intern(m, key);
            module_binding(a, name, name, MODULE_UTF8);
        }
    } else {
        for i in m.hosts.len {
            let binding = m.hosts[i];
            if binding.spec == spec { module_binding(a, binding.name, i, MODULE_HOST); }
        }
    }
    a.root_len = a.ids.len - a.root_start;
}

fn module_builtin(m: const Model&, spec: i64) -> bool {
    if spec < 0 { return false; }
    if model_atom_bytes(m, spec) == "scriptw:utf8" { return true; }
    for h in m.hosts { if h.spec == spec { return true; } }
    return false;
}

fn module_path(m: Model&, parent: i64, spec: i64) -> i64 {
    let source = model_atom_bytes(m, parent);
    let name = model_atom_bytes(m, spec);
    if source == "-" || name.len < 2 || name[0] != '.' ||
       (name[1] != '/' && !(name.len >= 3 && name[1] == '.' && name[2] == '/')) { return -1; }
    var end = source.len;
    while end > 0 && source[end-1] != '/' { end -= 1; }
    var buf: u8[>..] = [];
    buf.append(source[0..end]);
    var i: i64 = 0;
    while i < name.len {
        let start = i;
        while i < name.len && name[i] != '/' {
            if name[i] == 0 { return -1; }
            i += 1;
        }
        let part = name[start..i];
        if part == ".." {
            if buf.len <= 1 { return -1; }
            var prev = buf.len - 1;
            while prev > 0 && buf[prev-1] != '/' { prev -= 1; }
            buf.resize(prev, 0);
        } else if part.len > 0 && part != "." {
            buf.append(part);
            if i < name.len { buf.push('/'); }
        }
        i += 1;
    }
    return model_intern(m, buf[..]);
}

fn module_request(m: Model&, a: Ast&, owner: i64, spec: i64, fmt: i64) -> i64 {
    for req in a.requests { if req.owner == owner && req.spec == spec && req.format_id == fmt { return req.target; } }
    var path = if fmt == MODULE_SOURCE && spec == a.binary_source { spec } else { module_path(m, a.units[owner].path, spec) };
    if fmt == MODULE_JS && module_builtin(m, spec) { path = spec; }
    var target: i64 = -1;
    for i in a.units.len {
        if a.units[i].path == path && a.units[i].format_id == fmt && (i != 0 || a.is_module) { target = i; break; }
    }
    if target < 0 {
        target = a.units.len;
        a.units.push(ModuleUnit { format_id: fmt, path: path });
    }
    a.requests.push(ModuleRequest { format_id: fmt, owner: owner, spec: spec, target: target });
    return target;
}

recursive fn module_export_pat(a: Ast&, owner: i64, pid: i64) {
    if pid < 0 { return; }
    let pat = a.pats[pid];
    if pat.kind == PAT_IDENT {
        a.exports.push(ModuleExport { owner: owner, name: pat.a, local: pat.a });
    } else if pat.kind == PAT_REST || pat.kind == PAT_ASSIGN {
        module_export_pat(a, owner, pat.a);
    } else if pat.kind == PAT_ARRAY {
        for j in pat.b { module_export_pat(a, owner, a.ids[pat.a+j]); }
    } else if pat.kind == PAT_OBJECT {
        for j in pat.b { module_export_pat(a, owner, a.pat_props[pat.a+j].pat); }
    }
}

// Discover a bounded set of possible specifiers, without folding the
// expression itself. Only the runtime value can select a linked request.
struct PathBudget {
    steps: i64 = 4096,
    bytes: i64 = 1048576,
}

fn module_join(m: Model&, out: i64[>..]&, start: i64, mid: i64, budget: PathBudget&) -> bool {
    let left = out[start..mid];
    let right = out[mid..];
    if start + left.len * right.len > 128 { return false; }
    var joined: i64[>..] = [];
    var text: u8[>..] = [];
    for x in left {
        for y in right {
            let size = model_atom_bytes(m, x).len + model_atom_bytes(m, y).len;
            budget.bytes -= size;
            if budget.bytes < 0 { return false; }
            text.clear();
            text.append(model_atom_bytes(m, x));
            text.append(model_atom_bytes(m, y));
            joined.push(model_intern(m, text[..]));
        }
    }
    out.resize(start, 0);
    out.append(joined[..]);
    return true;
}

recursive fn module_paths(m: Model&, a: const Ast&, first: i64, id: i64, depth: i64,
                          budget: PathBudget&, out: i64[>..]&) -> bool {
    budget.steps -= 1;
    if id < 0 || depth > 32 || budget.steps < 0 || out.len >= 128 { return false; }
    let e = a.exprs[id];
    if e.kind == EXPR_STR { out.push(e.a); return true; }
    if e.kind == EXPR_COND {
        let yes = module_paths(m, a, first, e.b, depth+1, budget, out);
        let no = module_paths(m, a, first, e.c, depth+1, budget, out);
        return yes && no;
    }
    if e.kind == EXPR_IDENT {
        // Scope resolution follows discovery. Same-name bindings can add
        // candidates, but can never substitute a value at the import site.
        let start = out.len;
        for i in a.var_decls.len - first {
            let d = a.var_decls[first+i];
            let p = a.pats[d.pat];
            if p.kind == PAT_IDENT && p.a == e.a && d.init >= 0 && d.init != id {
                if !module_paths(m, a, first, d.init, depth+1, budget, out) { return false; }
            }
        }
        return out.len > start;
    }
    let start = out.len;
    if (e.kind == EXPR_BINARY && e.op == BOP_ADD) ||
       (e.kind == EXPR_ASSIGN && e.op == AOP_ADD && (e.flags & EF_PAT_TARGET) == 0) {
        if !module_paths(m, a, first, e.a, depth+1, budget, out) { out.resize(start, 0); return false; }
        let mid = out.len;
        if !module_paths(m, a, first, e.b, depth+1, budget, out) ||
           !module_join(m, out, start, mid, budget) { out.resize(start, 0); return false; }
    } else if e.kind == EXPR_TEMPLATE && e.c < 0 {
        out.push(a.ids[e.a]);
        var j: i64 = 1;
        while j < e.b {
            let mid = out.len;
            if !module_paths(m, a, first, a.ids[e.a+j], depth+1, budget, out) ||
               !module_join(m, out, start, mid, budget) { out.resize(start, 0); return false; }
            out.push(a.ids[e.a+j+1]);
            if !module_join(m, out, start, out.len-1, budget) { out.resize(start, 0); return false; }
            j += 2;
        }
    } else {
        var text: u8[>..] = [];
        if !ee_primitive_text(m, e, text) { return false; }
        out.push(model_intern(m, text[..]));
        return true;
    }
    return true;
}

// Additional files are selected by the build. Compute the specifier from
// the importing file, so subdirectories share the same module identity.
fn module_relative(m: Model&, parent: i64, file: i64) -> i64 {
    let source = model_atom_bytes(m, parent);
    let path = model_atom_bytes(m, file);
    var common: i64 = 0;
    for i in min(source.len, path.len) {
        if source[i] != path[i] { break; }
        if path[i] == '/' { common = i+1; }
    }
    var spec: u8[>..] = [];
    for c in source[common..] { if c == '/' { spec.append("../"); } }
    if spec.len == 0 { spec.append("./"); }
    spec.append(path[common..]);
    return model_intern(m, spec[..]);
}

// As with import(), only statically discoverable files can be linked.
fn module_import_value(m: const Model&, a: const Ast&, e: ExprNode) -> bool {
    if e.kind != EXPR_CALL || e.c == 0 { return false; }
    let callee = a.exprs[e.a];
    return callee.kind == EXPR_MEMBER && (callee.flags & EF_COMPUTED) == 0 &&
        model_atom_bytes(m, callee.b) == "importValue";
}

fn module_collect(m: Model&, a: Ast&, owner: i64, expr_start: i64, decl_start: i64) {
    let unit = a.units[owner];
    for i in unit.count {
        let sid = a.ids[unit.first+i];
        let s = a.stmts[sid];
        if s.kind == STMT_IMPORT {
            if s.flags != 0 { a.has_defer = true; }
            let target = module_request(m, a, owner, s.a, s.module_format);
            a.stmts[sid].d = target;
        } else if s.kind == STMT_EXPORT_NAMED {
            var target: i64 = -1;
            if s.c >= 0 {
                target = module_request(m, a, owner, s.c, s.module_format);
                a.stmts[sid].d = target;
            }
            if s.flags != 0 {
                a.exports.push(ModuleExport { owner: owner, name: s.a, target: target, star: s.a < 0 });
            }
            for j in s.b / 2 {
                a.exports.push(ModuleExport { owner: owner, name: a.ids[s.a+2*j+1], target: target, local: a.ids[s.a+2*j] });
            }
        } else if s.kind == STMT_EXPORT_DECL || s.kind == STMT_EXPORT_DEFAULT {
            let decl = a.stmts[s.a];
            if decl.kind == STMT_VAR {
                for j in decl.b { module_export_pat(a, owner, a.var_decls[decl.a+j].pat); }
            } else if decl.kind == STMT_FUNC || decl.kind == STMT_CLASS {
                let name = if decl.kind == STMT_FUNC { a.funcs[decl.a].name_atom } else { a.classes[decl.a].name_atom };
                a.exports.push(ModuleExport { owner: owner, name: if s.kind == STMT_EXPORT_DEFAULT { ATOM_DEFAULT } else { name }, local: name });
            } else {
                model_error(m, DIAG_SYNTAX, s.pos, "expected export declaration");
            }
        }
    }
    var computed = false;
    var computed_source = false;
    var computed_js = false;
    for j in a.exprs.len - expr_start {
        let id = expr_start+j;
        let e = a.exprs[id];
        if module_import_value(m, a, e) {
            let arg = a.exprs[a.ids[e.b]];
            if arg.kind == EXPR_STR {
                let _target = module_request(m, a, owner, arg.a, MODULE_JS);
            } else { computed = true; computed_js = true; }
        }
        if e.kind == EXPR_IMPORT && e.op == 2 { a.has_defer = true; }
        if e.kind == EXPR_META || e.kind == EXPR_IMPORT { a.exprs[id].c = owner; }
        if e.kind != EXPR_IMPORT || e.a < 0 { continue; }
        var paths: i64[>..] = [];
        var budget = PathBudget {};
        let complete = module_paths(m, a, decl_start, e.a, 0, budget, paths);
        for spec in paths {
            let _target = module_request(m, a, owner, spec, if e.op == 1 { MODULE_SOURCE } else { MODULE_JS });
            if e.b >= 0 && e.op != 1 {
                // A getter or proxy can select the format at runtime.
                for k in 3 { let _unit = module_request(m, a, owner, spec, k + 1); }
            }
        }
        if e.op != 1 && unit.path >= 0 && a.exprs[e.a].kind != EXPR_STR { computed_js = true; }
        if !complete || a.exprs[e.a].kind == EXPR_IDENT {
            computed = true;
            if e.op == 1 { computed_source = true; }
        }
    }
    if computed_js && unit.path >= 0 {
        for file in a.additional_modules {
            let spec = module_relative(m, unit.path, file);
            let _target = module_request(m, a, owner, spec, MODULE_JS);
        }
    }
    if computed {
        // A computed specifier may originate in a getter, parameter or
        // coercion. Include relative paths for the requested phases only.
        // Never walk a directory or consult the filesystem at runtime.
        for j in a.exprs.len - expr_start {
            let e = a.exprs[expr_start+j];
            var spec: i64 = -1;
            if e.kind == EXPR_STR { spec = e.a; }
            if e.kind == EXPR_TEMPLATE && e.b == 1 { spec = a.ids[e.a]; }
            if spec < 0 { continue; }
            let path = model_atom_bytes(m, spec);
            let js = path.len >= 5 && path[0] == '.' && (path[path.len-3..] == ".js" || path[path.len-4..] == ".mjs");
            if computed_source && (js || spec == a.binary_source || (path.len >= 5 && path[0] == '.' && path[path.len-4..] == ".bin")) {
                let _source = module_request(m, a, owner, spec, MODULE_SOURCE);
            }
            if computed_js && js {
                let _target = module_request(m, a, owner, spec, MODULE_JS);
            }
        }
    }
}

// Data modules have a single immutable default binding. Materialize
// exactly once, in the same execution order as other dependencies.
fn module_data(m: Model&, a: Ast&, source: u8[:], fmt: i64) {
    if fmt == MODULE_JSON {
        var doc: json::Node[>..] = [];
        var decoded: u8[>..] = [];
        let _node, err = json::parse(source, doc, decoded);
        if err.len != 0 { model_error(m, DIAG_SYNTAX, 0, "invalid JSON module"); return; }
    }
    let atom = model_intern(m, source);
    let e = ast_add_expr(a, ExprNode { kind: EXPR_MODULE_DATA, a: atom, b: fmt });
    let pat = ast_add_pat(a, PatNode { synthetic_default: true, kind: PAT_IDENT, a: ATOM_DEFAULT });
    let decl = a.var_decls.len;
    a.var_decls.push(VarDecl { pat: pat, init: e });
    let s = ast_add_stmt(a, StmtNode { kind: STMT_VAR, a: decl, b: 1, flags: VK_CONST });
    let ex = ast_add_stmt(a, StmtNode { kind: STMT_EXPORT_DEFAULT, a: s, flags: SF_EXPORT_STMT });
    a.is_module = true;
    a.is_strict = true;
    a.root_start = a.ids.len;
    a.root_len = 1;
    a.ids.push(ex);
}

fn discover_modules(m: Model&, a: Ast&, source_name: const u8[:]) {
    var needed = a.is_module || a.entry_unit > 0;
    if !needed {
        for e in a.exprs { if e.kind == EXPR_IMPORT || module_import_value(m, a, e) { needed = true; break; } }
    }
    if !needed { return; }
    let entry = model_intern(m, source_name);
    let module = a.is_module;
    let strict = a.is_strict;
    var owner: i64 = 1;
    if module {
        // Use the same initializer for entry and dependency modules. This
        // lets the entry suspend at await and lets a cycle refer back to it.
        a.entry_unit = 1;
        a.units.push(ModuleUnit {});
        let body = ast_add_stmt(a, StmtNode { kind: STMT_BLOCK, a: a.root_start, b: a.root_len });
        a.funcs.push(FuncNode { body_stmt: body, flags: FN_STRICT, source_end: m.src.len });
        a.units.push(ModuleUnit { has_await: a.entry_await, path: entry, first: a.root_start, count: a.root_len, fid: a.funcs.len });
        module_collect(m, a, 1, 0, 0);
        owner = 2;
    } else {
        a.units.push(ModuleUnit { path: if a.entry_unit == 0 { entry } else { -1 }, first: a.root_start, count: a.root_len });
        if a.entry_unit > 0 { a.units.push(ModuleUnit { path: entry }); }
        module_collect(m, a, 0, 0, 0);
    }
    if m.has_error { return; }
    while owner < a.units.len {
        let path = a.units[owner].path;
        var source: u8[>..] = [];
        let fmt = a.units[owner].format_id;
        let virtual_source = fmt == MODULE_SOURCE && path >= 0 && path == a.binary_source;
        let host = fmt == MODULE_JS && module_builtin(m, path);
        if path < 0 || (!host && !virtual_source && !read_file(model_atom_bytes(m, path), source)) {
            a.units[owner].failure = 5;
            owner += 1;
            continue;
        }
        let first = a.exprs.len;
        let funcs = a.funcs.len;
        let classes = a.classes.len;
        let start = UnitStart { decls: a.var_decls.len, exprs: first, stmts: a.stmts.len, funcs: funcs, classes: classes };
        let exports = a.exports.len;
        m.src.push('\n');
        let offset = m.src.len;
        if fmt == MODULE_SOURCE && !virtual_source {
            let name = model_atom_bytes(m, path);
            if name.len < 4 || name[name.len-4..] != ".bin" {
                // Source text modules have no ModuleSource object.
                a.units[owner].failure = 4;
                owner += 1;
                continue;
            }
        }
        if host {
            module_host(m, a, path);
        } else if fmt == MODULE_JS {
            m.src.append(source[..]);
            parse_program(m, a, CompileOptions { is_module: true }, offset);
        } else if fmt > 0 {
            module_data(m, a, source[..], fmt);
        } else {
            model_error(m, DIAG_SYNTAX, offset, "unknown module format");
        }
        if !m.has_error {
            let async_module = prepare_unit(m, a, start);
            a.units[owner].has_await = async_module;
        }
        if !m.has_error {
            a.units[owner].first = a.root_start;
            a.units[owner].count = a.root_len;
            a.is_module = module;
            module_collect(m, a, owner, first, start.decls);
        }
        if m.has_error {
            if owner == a.entry_unit { return; }
            // Keep parse failures for dynamic requests until import() runs.
            m.has_error = false;
            m.diags.resize(0, Diagnostic {});
            m.diag_bytes.resize(0, 0);
            a.exprs.resize(first, ExprNode {});
            a.funcs.resize(funcs, FuncNode {});
            a.classes.resize(classes, ClassNode {});
            a.exports.resize(exports, ModuleExport {});
            a.units[owner].count = 0;
            a.units[owner].failure = 4;
        } else {
            let body = ast_add_stmt(a, StmtNode { kind: STMT_BLOCK, a: a.root_start, b: a.root_len });
            a.funcs.push(FuncNode { body_stmt: body, flags: FN_STRICT, pos: offset, source_start: offset, source_end: m.src.len });
            a.units[owner].first_fid = funcs + 1;
            a.units[owner].fid = a.funcs.len;
        }
        owner += 1;
    }
    // Mark all static importers of an asynchronous unit. A cycle can
    // revisit a module before its initializer has returned a promise.
    for i in a.units.len { a.units[i].async_graph = a.units[i].has_await; }
    var changed = true;
    while changed {
        changed = false;
        for i in a.units.len {
            let unit = a.units[i];
            if unit.async_graph { continue; }
            for j in unit.count {
                let s = a.stmts[a.ids[unit.first+j]];
                if (s.kind == STMT_IMPORT || s.kind == STMT_EXPORT_NAMED) && s.d >= 0 && a.units[s.d].async_graph {
                    a.units[i].async_graph = true;
                    changed = true;
                    break;
                }
            }
        }
    }
    for unit in a.units {
        if unit.fid > 0 && unit.async_graph { a.funcs[unit.fid-1].flags |= FN_ASYNC; }
    }
    a.is_module = module;
    a.is_strict = strict;
    a.root_start = a.units[0].first;
    a.root_len = a.units[0].count;
}

// A resolved export is a binding id, or -2-2*unit for a namespace
// with one additional bit for deferred imports. A cycle
// without a defining binding and an ambiguous star export both fail lookup.
fn module_lookup(a: const Ast&, owner: i64, name: i64) -> i64 {
    for i in a.exports.len {
        if a.exports[i].owner == owner && a.exports[i].name == name { return i; }
    }
    return -1;
}

const MODULE_AMBIGUOUS: i64 = 2147483647;

// A cyclic path contributes no candidate until it reaches a concrete
// definition. Distinct paths to the same binding do not conflict.
fn merge_binding(old: i64, candidate: i64) -> i64 {
    if old == -1 { return candidate; }
    if candidate == -1 || old == candidate { return old; }
    return MODULE_AMBIGUOUS;
}

fn link_modules(m: Model&, a: Ast&, r: Res&) {
    if a.units.len == 0 { return; }
    let explicit = a.exports.len;
    for i in explicit {
        let ex = a.exports[i];
        if ex.star { continue; }
        if module_lookup(a, ex.owner, ex.name) != i || (ex.target < 0 && r.export_binding[i] < 0) {
            if ex.owner == a.entry_unit { model_error(m, DIAG_EARLY, 0, "duplicate or undeclared export"); return; }
            a.units[ex.owner].failure = 4;
        }
    }
    // Propagate star names to a fixed point before following alias chains.
    var changed = true;
    while changed {
        changed = false;
        for i in explicit {
            let ex = a.exports[i];
            if !ex.star { continue; }
            for j in a.exports.len {
                let item = a.exports[j];
                if item.owner != ex.target || item.star || item.name == ATOM_DEFAULT { continue; }
                let index = module_lookup(a, ex.owner, item.name);
                if index < 0 {
                    a.exports.push(ModuleExport { owner: ex.owner, name: item.name, target: ex.target, local: item.name });
                    r.export_binding.push(-1);
                    changed = true;
                }
            }
        }
    }
    var resolved: i64[>..] = [];
    resolved.resize(a.exports.len, -1);
    changed = true;
    while changed {
        changed = false;
        for i in explicit {
            let ex = a.exports[i];
            if ex.star {
                for j in a.exports.len {
                    let item = a.exports[j];
                    if item.owner != ex.target || item.star || item.name == ATOM_DEFAULT { continue; }
                    let idx = module_lookup(a, ex.owner, item.name);
                    if idx < explicit { continue; }
                    let next = merge_binding(resolved[idx], resolved[j]);
                    if next != resolved[idx] { resolved[idx] = next; changed = true; }
                }
                continue;
            }
            var target = ex.target;
            var name = ex.local;
            var bid = r.export_binding[i];
            if target < 0 && bid >= 0 && r.bindings[bid].kind == BK_IMPORT {
                target = r.bindings[bid].import_unit;
                name = r.bindings[bid].import_name;
            }
            if target >= 0 {
                if name < 0 { bid = -2-2*target - (if name == -2 { 1 } else { 0 }); }
                else {
                    let idx = module_lookup(a, target, name);
                    bid = if idx < 0 { -1 } else { resolved[idx] };
                }
            }
            if resolved[i] != bid { resolved[i] = bid; changed = true; }
        }
    }
    for i in a.exports.len {
        let ex = a.exports[i];
        if ex.star { continue; }
        let bid = if resolved[i] == MODULE_AMBIGUOUS { -1 } else { resolved[i] };
        r.export_binding[i] = bid;
        if bid == -1 && i < explicit { a.units[ex.owner].failure = 4; }
    }
    changed = true;
    while changed {
        changed = false;
        for i in a.units.len {
            let unit = a.units[i];
            // The graph must load before export resolution can fail.
            // A missing file takes precedence over a missing binding.
            if unit.failure == 5 { continue; }
            for j in unit.count {
                let s = a.stmts[a.ids[unit.first+j]];
                if (s.kind != STMT_IMPORT && s.kind != STMT_EXPORT_NAMED) || s.d < 0 { continue; }
                var failure = a.units[s.d].failure;
                if failure == 0 && s.kind == STMT_IMPORT {
                    for k in s.c / 2 {
                        let name = a.ids[s.b+2*k];
                        if name < 0 { continue; }
                        let idx = module_lookup(a, s.d, name);
                        if idx < 0 || r.export_binding[idx] == -1 { failure = 4; }
                    }
                }
                if failure > a.units[i].failure {
                    a.units[i].failure = failure;
                    changed = true;
                }
            }
        }
    }
    if a.units[a.entry_unit].failure != 0 {
        model_error(m, DIAG_RESOLUTION, 0, "cannot resolve module or exported binding");
    }
}
