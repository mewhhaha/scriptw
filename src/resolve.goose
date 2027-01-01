// Lexical scope analysis, hoisting, and flat-upvalue closure capture resolution.
import std;
import model;
import ast;

const BK_EVAL_ENV: i64 = 17;
const BK_HOME: i64 = 14;
const BK_TARGET: i64 = 15;
const BK_INITIALIZER: i64 = 16;
const BK_PRIVATE: i64 = 13;
const BK_IMPORT: i64 = 12;
const BK_VAR: i64 = 1;
const BK_LET: i64 = 2;
const BK_CONST: i64 = 3;
const BK_PARAM: i64 = 4;
const BK_FUNC: i64 = 5;
const BK_CLASS: i64 = 6;
const BK_CATCH: i64 = 7;
const BK_THIS: i64 = 8;
const BK_ARGUMENTS: i64 = 9;
const BK_WITH: i64 = 11;
const BK_SELF: i64 = 10;

struct Binding {
    script_lexical: bool = false,
    eval_decl: bool = false,
    eval_function: bool = false,
    eval_target: i64 = -1, // existing binding, dynamic scope object, or -1 for global
    eval_upval: i64 = -1,
    initial_from: i64 = -1,
    private_base: i64 = -1, // first binding of a contiguous group of private names
    private_method: bool = false,
    module_slot: i64 = -1,
    import_unit: i64 = -1,
    import_name: i64 = -1,
    atom: i64 = -1,
    kind: i64 = 0,
    func_id: i64 = 0,     // 0 = top-level script, 1.. = ast.funcs[fid-1]
    slot: i64 = 0,        // local slot index within owning func
    captured: bool = false,
    is_const: bool = false,
    is_tdz: bool = false,
    scope_local: bool = false,
    is_global: bool = false,
}

struct UpvalueSpec {
    binding_id: i64 = -1,
    from_local: bool = true, // true = parent's local[parent_idx] holds cell ptr; false = parent's upval[parent_idx]
    parent_idx: i64 = 0, // -1 allocates a fresh template cache cell
}

struct FuncResolve {
    script_source: bool = false,
    eval_first: i64 = 0,
    eval_count: i64 = 0,
    eval_conflict: bool = false,
    eval_env: i64 = -1,
    scope_start: i64 = 0,
    resolving_params: bool = false,
    body_depth: i64 = 0,
    param_environment: bool = false,
    initializer: i64 = -1,
    initializer_uv: i64 = -1,
    home: i64 = -1,
    target: i64 = -1,
    home_uv: i64 = -1,
    target_uv: i64 = -1,
    super_this_uv: i64 = -1,
    super_ctor: bool = false,
    local_count: i64 = 0,
    binding_start: i64 = 0,
    binding_count: i64 = 0,
    upval_head: i64 = -1,
    upval_start: i64 = 0,
    upval_len: i64 = 0,
    this_binding: i64 = -1,
    arguments_binding: i64 = -1,
    mapped_args: bool = false,
    is_strict: bool = false,
    parent_func: i64 = -1,
}

struct ScopeEntry {
    previous: i64 = -1,
    atom: i64 = -1,
    binding_id: i64 = -1,
    scope_depth: i64 = 0,
    func_id: i64 = 0,
}

struct WithPath {
    start: i64 = 0,
    len: i64 = 0,
}

struct WithRef {
    binding: i64 = -1,
    upval: i64 = -1,
}

struct ScopeBindings {
    first: i64 = 0,
    count: i64 = 0,
}

root struct Res {
    stmt_bindings: ScopeBindings[>..] = [],
    eval_bindings: i64[>..] = [],
    hidden: ScopeEntry[>..<] = [],
    restricted_global: bool = false,
    module_slots: i64 = 0,
    export_binding: i64[>..] = [],
    with_refs: WithRef[>..] = [],
    expr_with: WithPath[>..] = [],
    pat_with: WithPath[>..] = [],
    stmt_with: i64[>..] = [],
    with_depth: i64 = 0,
    bindings: Binding[>..] = [],
    funcs: FuncResolve[>..] = [],
    upvals: UpvalueSpec[>..] = [],
    // Map from AST node index to resolved binding ID (-1 = global / unresolved).
    expr_binding: i64[>..] = [],
    // For EXPR_IDENT inside a closure referencing an upvalue, stores upvalue index (-1 if local/global).
    expr_upval: i64[>..] = [],
    pat_binding: i64[>..] = [],
    pat_upval: i64[>..] = [],
    func_name_binding: i64[>..] = [], // binding for STMT_FUNC / named EXPR_FUNC
    legacy_func_binding: i64[>..] = [], // sloppy block function outer binding
    private_binding: i64[>..] = [],
    class_inner: i64[>..] = [],
    class_name_binding: i64[>..] = [],
    // Resolver stack state.
    visible: i64[>..] = [],
    env_stack: ScopeEntry[>..<] = [],
    binding_ids: i64[>..] = [],
    // A child's captures can add captures to ancestors during resolution.
    // Link them per function, then flatten once in original slot order.
    uv_prev: i64[>..] = [],
    uv_spec: UpvalueSpec[>..] = [],
}

fn res_add_binding(r: Res&, atom: i64, kind: i64, func_id: i64, is_const: bool, is_tdz: bool, is_global: bool) -> i64 {
    let slot = r.funcs[func_id].local_count;
    if !is_global {
        r.funcs[func_id].local_count += 1;
    }
    let bid = r.bindings.len;
    r.bindings.push(Binding {
        atom: atom,
        kind: kind,
        func_id: func_id,
        slot: slot,
        captured: false,
        is_const: is_const,
        is_tdz: is_tdz,
        is_global: is_global,
    });
    return bid;
}

fn res_push_scope_binding(r: Res&, atom: i64, bid: i64, depth: i64, func_id: i64) {
    var previous: i64 = -1;
    if atom >= 0 {
        if atom >= r.visible.len { r.visible.resize(atom + 1, -1); }
        previous = r.visible[atom];
        r.visible[atom] = r.env_stack.len;
    }
    r.env_stack.push(ScopeEntry { previous: previous, atom: atom, binding_id: bid, scope_depth: depth, func_id: func_id });
}

// Resolve ordinary names by atom. Keep the stack for enumeration,
// private names and the relative positions of with environments.
fn res_leave_scope(r: Res&, mark: i64) {
    while r.env_stack.len > mark {
        let item = r.env_stack[r.env_stack.len - 1];
        if item.atom >= 0 { r.visible[item.atom] = item.previous; }
        r.env_stack.pop();
    }
}

fn res_lookup_in_scope(r: const Res&, atom: i64, min_depth: i64, func_id: i64) -> i64 {
    if atom >= 0 {
        if atom >= r.visible.len || r.visible[atom] < 0 { return -1; }
        let e = r.env_stack[r.visible[atom]];
        if e.func_id != func_id || e.scope_depth < min_depth { return -1; }
        return e.binding_id;
    }
    var i = r.env_stack.len - 1;
    while i >= 0 {
        let e = r.env_stack[i];
        if e.func_id != func_id || e.scope_depth < min_depth { break; }
        if e.atom == atom { return e.binding_id; }
        i -= 1;
    }
    return -1;
}

fn res_lookup_any(r: const Res&, atom: i64) -> i64 {
    if atom >= 0 {
        if atom >= r.visible.len || r.visible[atom] < 0 { return -1; }
        return r.env_stack[r.visible[atom]].binding_id;
    }
    var i = r.env_stack.len - 1;
    while i >= 0 {
        if r.env_stack[i].atom == atom { return r.env_stack[i].binding_id; }
        i -= 1;
    }
    return -1;
}

fn res_add_upval(r: Res&, fid: i64, spec: UpvalueSpec) -> i64 {
    let index = r.funcs[fid].upval_len;
    r.uv_prev.push(r.funcs[fid].upval_head);
    r.funcs[fid].upval_head = r.uv_spec.len;
    r.funcs[fid].upval_len += 1;
    r.uv_spec.push(spec);
    return index;
}

// Ensure `func_id` captures `bid` through every intervening parent function, returning upvalue index in `func_id`.
recursive fn res_ensure_upval(r: Res&, func_id: i64, bid: i64) -> i64 {
    let owner = r.bindings[bid].func_id;
    if owner == func_id { return -1; }
    r.bindings[bid].captured = true;
    var slot = r.funcs[func_id].upval_len;
    var link = r.funcs[func_id].upval_head;
    while link >= 0 {
        slot -= 1;
        if r.uv_spec[link].binding_id == bid { return slot; }
        link = r.uv_prev[link];
    }
    let parent = r.funcs[func_id].parent_func;
    var from_local = false;
    var parent_idx: i64 = 0;
    if parent == owner {
        from_local = true;
        parent_idx = r.bindings[bid].slot;
    } else {
        from_local = false;
        parent_idx = res_ensure_upval(r, parent, bid);
    }
    return res_add_upval(r, func_id, UpvalueSpec { binding_id: bid, from_local: from_local, parent_idx: parent_idx });
}

// Only object environments inside the nearest lexical declaration can
// intercept a reference. Capture their receivers just like lexical cells.
fn res_with_path(r: Res&, atom: i64, func_id: i64) -> WithPath {
    if r.with_depth == 0 { return WithPath {}; }
    let start = r.with_refs.len;
    var i = r.env_stack.len;
    while i > 0 {
        i -= 1;
        let item = r.env_stack[i];
        if item.atom == atom { break; }
        if item.atom == -3 {
            let up = if item.func_id == func_id { -1 } else { res_ensure_upval(r, func_id, item.binding_id) };
            r.with_refs.push(WithRef { binding: item.binding_id, upval: up });
        }
    }
    return WithPath { start: start, len: r.with_refs.len - start };
}

// Ordinary vars and Annex B copies can reuse the arguments binding.
// A separate body environment starts with a copy so parameter closures
// continue to see the original value.
fn res_hoist_var(r: Res&, a: const Ast&, atom: i64, func_id: i64, depth: i64) -> i64 {
    let existing = res_lookup_in_scope(r, atom, depth, func_id);
    if existing >= 0 { return existing; }
    var initial_from: i64 = -1;
    if func_id > 0 {
        let separate = r.funcs[func_id].param_environment;
        if separate { initial_from = res_lookup_in_scope(r, atom, depth - 1, func_id); }
        if initial_from < 0 && atom == ATOM_ARGUMENTS && (a.funcs[func_id-1].flags & (FN_ARROW | FN_EVAL)) == 0 {
            initial_from = res_identifier(r, a, atom, func_id);
            if !separate {
                res_push_scope_binding(r, atom, initial_from, depth, func_id);
                return initial_from;
            }
        }
    }
    let bid = res_add_binding(r, atom, BK_VAR, func_id, false, false, func_id == 0 && !a.is_module);
    r.bindings[bid].initial_from = initial_from;
    res_push_scope_binding(r, atom, bid, depth, func_id);
    return bid;
}

recursive fn res_bind_pat(r: Res&, a: const Ast&, pid: i64, kind: i64, func_id: i64, depth: i64, is_var_hoist: bool) {
    if pid < 0 { return; }
    let p = a.pats[pid];
    if p.kind == PAT_IDENT {
        if is_var_hoist {
            r.pat_binding[pid] = res_hoist_var(r, a, p.a, func_id, depth);
            return;
        }
        let is_global = func_id == 0 && kind == BK_VAR && !a.is_module;
        let is_const = kind == BK_CONST;
        let is_tdz = kind == BK_LET || kind == BK_CONST || kind == BK_CLASS || kind == BK_CATCH;
        let bid = res_add_binding(r, p.a, kind, func_id, is_const, is_tdz, is_global);
        res_push_scope_binding(r, p.a, bid, depth, func_id);
        r.pat_binding[pid] = bid;
    } else if p.kind == PAT_ASSIGN {
        res_bind_pat(r, a, p.a, kind, func_id, depth, is_var_hoist);
    } else if p.kind == PAT_REST {
        res_bind_pat(r, a, p.a, kind, func_id, depth, is_var_hoist);
    } else if p.kind == PAT_ARRAY {
        for i in p.b { res_bind_pat(r, a, a.ids[p.a + i], kind, func_id, depth, is_var_hoist); }
    } else if p.kind == PAT_OBJECT {
        for i in p.b { res_bind_pat(r, a, a.pat_props[p.a + i].pat, kind, func_id, depth, is_var_hoist); }
    }
}

// Hoist `var` and `function` declarations within a function/script body.
// Only ordinary functions in sloppy blocks may also establish a var
// binding outside the block. The function itself is created at block entry.
recursive fn res_hoist_block_item(r: Res&, a: const Ast&, sid: i64, func_id: i64, depth: i64) {
    if sid < 0 { return; }
    let s = a.stmts[ast_declaration(a, sid)];
    if s.kind != STMT_FUNC {
        res_hoist_stmt(r, a, sid, func_id, depth);
        return;
    }
    let f = a.funcs[s.a];
    if r.funcs[func_id].is_strict || (f.flags & (FN_ASYNC | FN_GEN | FN_LEXICAL_ONLY)) != 0 { return; }
    if f.name_atom == ATOM_ARGUMENTS && func_id > 0 && (a.funcs[func_id-1].flags & FN_EVAL) == 0 {
        r.legacy_func_binding[s.a] = res_hoist_var(r, a, f.name_atom, func_id, depth);
        return;
    }
    res_hoist_stmt(r, a, sid, func_id, depth);
    r.legacy_func_binding[s.a] = r.func_name_binding[s.a];
    r.func_name_binding[s.a] = -1;
}

recursive fn res_hoist_stmt(r: Res&, a: const Ast&, sid: i64, func_id: i64, depth: i64) {
    if sid < 0 { return; }
    let s = a.stmts[sid];
    if s.kind == STMT_VAR && s.flags == VK_VAR {
        for j in s.b {
            res_bind_pat(r, a, a.var_decls[s.a + j].pat, BK_VAR, func_id, depth, true);
        }
    } else if s.kind == STMT_FUNC {
        let f = a.funcs[s.a];
        if f.name_atom >= 0 {
            let existing = res_lookup_in_scope(r, f.name_atom, depth, func_id);
            if existing >= 0 {
                r.func_name_binding[s.a] = existing;
            } else {
                let is_global = func_id == 0 && !a.is_module;
                let bid = res_add_binding(r, f.name_atom, BK_FUNC, func_id, false, false, is_global);
                res_push_scope_binding(r, f.name_atom, bid, depth, func_id);
                r.func_name_binding[s.a] = bid;
            }
        }
    } else if s.kind == STMT_BLOCK {
        for i in s.b { res_hoist_block_item(r, a, a.ids[s.a + i], func_id, depth); }
    } else if s.kind == STMT_IF {
        res_hoist_stmt(r, a, s.b, func_id, depth);
        if s.c >= 0 { res_hoist_stmt(r, a, s.c, func_id, depth); }
    } else if s.kind == STMT_WHILE {
        res_hoist_stmt(r, a, s.b, func_id, depth);
    } else if s.kind == STMT_DO_WHILE {
        res_hoist_stmt(r, a, s.a, func_id, depth);
    } else if s.kind == STMT_FOR {
        if s.a >= 0 && (s.flags & SF_INIT_EXPR) == 0 {
            res_hoist_stmt(r, a, s.a, func_id, depth);
        }
        res_hoist_stmt(r, a, s.d, func_id, depth);
    } else if s.kind == STMT_FOR_IN || s.kind == STMT_FOR_OF {
        if (s.flags & 3) == VK_VAR {
            res_bind_pat(r, a, s.a, BK_VAR, func_id, depth, true);
        }
        res_hoist_stmt(r, a, s.c, func_id, depth);
    } else if s.kind == STMT_SWITCH {
        for i in s.c {
            let cs = a.cases[s.b + i];
            for j in cs.stmts_len { res_hoist_block_item(r, a, a.ids[cs.stmts_start + j], func_id, depth); }
        }
    } else if s.kind == STMT_TRY {
        res_hoist_stmt(r, a, s.a, func_id, depth);
        if s.c >= 0 { res_hoist_stmt(r, a, s.c, func_id, depth); }
        if s.d >= 0 { res_hoist_stmt(r, a, s.d, func_id, depth); }
    } else if s.kind == STMT_LABEL || s.kind == STMT_WITH {
        res_hoist_stmt(r, a, s.b, func_id, depth);
    } else if s.kind == STMT_EXPORT_DECL {
        res_hoist_stmt(r, a, s.a, func_id, depth);
    } else if s.kind == STMT_EXPORT_DEFAULT && (s.flags & SF_EXPORT_STMT) != 0 {
        res_hoist_stmt(r, a, s.a, func_id, depth);
    }
}

// Assignment patterns and expressions must use the same implicit
// arguments binding, even when the first use is a destructuring write.
fn res_identifier(r: Res&, a: const Ast&, atom: i64, func_id: i64) -> i64 {
    let bid = res_lookup_any(r, atom);
    if bid >= 0 || atom != ATOM_ARGUMENTS { return bid; }
    var owner = func_id;
    while owner > 0 && (a.funcs[owner - 1].flags & FN_ARROW) != 0 {
        owner = r.funcs[owner].parent_func;
    }
    if owner <= 0 || (a.funcs[owner - 1].flags & FN_EVAL) != 0 { return -1; }
    if r.funcs[owner].arguments_binding < 0 {
        let args = res_add_binding(r, ATOM_ARGUMENTS, BK_ARGUMENTS, owner, false, false, false);
        r.funcs[owner].arguments_binding = args;
    }
    return r.funcs[owner].arguments_binding;
}

recursive fn res_pat_defaults_and_assign(r: Res&, a: const Ast&, pid: i64, func_id: i64, is_assign: bool) {
    if pid < 0 { return; }
    let p = a.pats[pid];
    if p.kind == PAT_IDENT && (is_assign || (r.pat_binding[pid] >= 0 && r.bindings[r.pat_binding[pid]].kind == BK_VAR)) {
        let path = res_with_path(r, p.a, func_id);
        r.pat_with[pid] = path;
    }
    if p.kind == PAT_IDENT && is_assign {
        let bid = res_identifier(r, a, p.a, func_id);
        r.pat_binding[pid] = bid;
        if bid >= 0 && !r.bindings[bid].is_global && r.bindings[bid].func_id != func_id {
            r.pat_upval[pid] = res_ensure_upval(r, func_id, bid);
        }
    } else if p.kind == PAT_ASSIGN {
        res_pat_defaults_and_assign(r, a, p.a, func_id, is_assign);
        res_expr(r, a, p.b, func_id);
    } else if p.kind == PAT_REST {
        res_pat_defaults_and_assign(r, a, p.a, func_id, is_assign);
    } else if p.kind == PAT_ARRAY {
        for i in p.b { res_pat_defaults_and_assign(r, a, a.ids[p.a + i], func_id, is_assign); }
    } else if p.kind == PAT_OBJECT {
        for i in p.b {
            let pp = a.pat_props[p.a + i];
            if (pp.flags & PF_COMPUTED) != 0 { res_expr(r, a, pp.key_expr, func_id); }
            res_pat_defaults_and_assign(r, a, pp.pat, func_id, is_assign);
        }
    } else if p.kind == PAT_EXPR {
        res_expr(r, a, p.a, func_id);
    }
}

recursive fn res_param_expressions(a: const Ast&, pid: i64) -> bool {
    if pid < 0 { return false; }
    let p = a.pats[pid];
    if p.kind == PAT_ASSIGN { return true; }
    if p.kind == PAT_REST { return res_param_expressions(a, p.a); }
    if p.kind == PAT_ARRAY {
        for i in p.b { if res_param_expressions(a, a.ids[p.a + i]) { return true; } }
    } else if p.kind == PAT_OBJECT {
        for i in p.b {
            let item = a.pat_props[p.a + i];
            if (item.flags & PF_COMPUTED) != 0 || res_param_expressions(a, item.pat) { return true; }
        }
    }
    return false;
}

// A non-strict eval can create bindings after a closure has captured
// its outer scope. Use a hidden, null-prototype object in that scope,
// shared through the same cells as with environments. No entry exists
// until the guarded call executes. Parameter and body scopes can differ.
fn res_eval_environment(r: Res&, fid: i64, depth: i64) {
    let bid = res_add_binding(r, -3, BK_EVAL_ENV, fid, false, false, false);
    res_push_scope_binding(r, -3, bid, depth, fid);
    r.funcs[fid].eval_env = bid;
    r.with_depth += 1;
}

// EvalDeclarationInstantiation uses the surrounding variable environment.
// Keep hoisted descriptors for initialization, but remove their synthetic
// local bindings before resolving references and assignment patterns.
fn res_eval_declarations(r: Res&, a: const Ast&, fid: i64, mark: i64) {
    var owner = fid;
    while owner > 0 && (a.funcs[owner - 1].flags & FN_EVAL) != 0 && !r.funcs[owner].is_strict {
        if (a.funcs[owner - 1].flags & FN_GLOBAL_SOURCE) != 0 { owner = 0; break; }
        owner = r.funcs[owner].parent_func;
    }
    if r.funcs[fid].script_source { owner = 0; }
    let frame = r.funcs[owner];
    r.funcs[fid].eval_first = r.eval_bindings.len;
    for j in r.env_stack.len - mark {
        let item = r.env_stack[mark + j];
        let bid = item.binding_id;
        var target = frame.eval_env;
        // The variable environment stops at this activation. Nested
        // functions can be parsed before their enclosing declarations,
        // so function IDs do not describe the scope chain.
        var i = mark;
        while i > frame.scope_start {
            i -= 1;
            let outer = r.env_stack[i];
            if outer.atom != item.atom { continue; }
            if outer.binding_id < 0 {
                if frame.resolving_params { r.funcs[fid].eval_conflict = true; }
                else { target = res_identifier(r, a, item.atom, owner); }
                break;
            }
            let kind = r.bindings[outer.binding_id].kind;
            if kind == BK_CATCH { continue; }
            if kind == BK_SELF { break; }
            if kind == BK_LET || kind == BK_CONST || kind == BK_CLASS || kind == BK_IMPORT ||
               (kind == BK_FUNC && outer.scope_depth > frame.body_depth) ||
               (kind == BK_PARAM && frame.resolving_params) {
                r.funcs[fid].eval_conflict = true;
            } else { target = outer.binding_id; }
            break;
        }
        r.eval_bindings.push(bid);
        r.funcs[fid].eval_count += 1;
        r.bindings[bid].eval_decl = true;
        r.bindings[bid].eval_target = target;
        if target >= 0 && !r.bindings[target].is_global {
            let up = res_ensure_upval(r, fid, target);
            r.bindings[bid].eval_upval = up;
        }
    }
    res_leave_scope(r, mark);
}

recursive fn res_func(r: Res&, a: const Ast&, ast_fid: i64, parent_func: i64) {
    let fid = ast_fid + 1;
    let f = a.funcs[ast_fid];
    r.funcs[fid].parent_func = parent_func;
    r.funcs[fid].scope_start = r.env_stack.len;
    r.funcs[fid].script_source = (f.flags & FN_SCRIPT_SOURCE) != 0;
    r.funcs[fid].is_strict = ((f.flags & FN_GLOBAL_SOURCE) == 0 && r.funcs[parent_func].is_strict) || ((f.flags & FN_STRICT) != 0);

    let mark = r.env_stack.len;
    let depth = mark + 1;

    // Named function expression binds its own name inside its body (unless already hoisted as a declaration).
    if (f.flags & FN_EXPR) != 0 && f.name_atom >= 0 && r.func_name_binding[ast_fid] < 0 {
        let nbid = res_add_binding(r, f.name_atom, BK_SELF, fid, true, false, false);
        res_push_scope_binding(r, f.name_atom, nbid, depth - 1, fid);
        r.func_name_binding[ast_fid] = nbid;
    }

    let saved_with_depth = r.with_depth;
    if (f.flags & FN_EVAL_SCOPE) != 0 { res_eval_environment(r, fid, depth - 1); }

    // Non-arrow functions get a synthetic `this` binding so nested arrows can capture lexical `this`.
    if (f.flags & FN_ARROW) == 0 {
        let tbid = res_add_binding(r, -2, BK_THIS, fid, true, false, false);
        r.funcs[fid].this_binding = tbid;
        // A non-arrow function's implicit arguments shadows outer names.
        // Leave the actual object lazy until a reference requires it.
        if (f.flags & FN_EVAL) == 0 { res_push_scope_binding(r, ATOM_ARGUMENTS, -1, depth - 1, fid); }
    }

    // All parameter names shadow outer bindings before the first
    // initializer runs. Simple lists cannot observe an uninitialized slot.
    let first_param = r.bindings.len;
    var simple = true;
    for i in f.params_len {
        let pid = a.ids[f.params_start + i];
        if a.pats[pid].kind != PAT_IDENT { simple = false; }
        res_bind_pat(r, a, pid, BK_PARAM, fid, depth, false);
    }
    if !simple {
        for j in r.bindings.len - first_param { r.bindings[first_param + j].is_tdz = true; }
    }
    r.funcs[fid].resolving_params = true;
    for i in f.params_len {
        res_pat_defaults_and_assign(r, a, a.ids[f.params_start + i], fid, false);
    }

    r.funcs[fid].resolving_params = false;
    // A closure in a parameter expression must retain the parameter
    // environment even if the body redeclares a name with var.
    if !simple {
        for i in f.params_len {
            if res_param_expressions(a, a.ids[f.params_start + i]) { r.funcs[fid].param_environment = true; break; }
        }
    }
    let body_depth = if r.funcs[fid].param_environment { depth + 1 } else { depth };
    r.funcs[fid].body_depth = body_depth;
    if f.forwarded_source >= 0 { res_source_variants(r, a, a.exprs[f.forwarded_source], fid); }
    if (f.flags & FN_EVAL_SCOPE) != 0 && r.funcs[fid].param_environment {
        res_eval_environment(r, fid, depth);
    }
    if f.body_stmt >= 0 {
        let blk = a.stmts[f.body_stmt];
        if blk.kind == STMT_BLOCK {
            let before = r.env_stack.len;
            for i in blk.b { res_hoist_stmt(r, a, a.ids[blk.a + i], fid, body_depth); }
            if (f.flags & FN_EVAL) != 0 && (!r.funcs[fid].is_strict || r.funcs[fid].script_source) {
                // A top-level function must be definable before any var
                // is created. Annex B block copies start as plain vars.
                for i in blk.b {
                    let sid = ast_declaration(a, a.ids[blk.a + i]);
                    if sid < 0 || a.stmts[sid].kind != STMT_FUNC { continue; }
                    let bid = r.func_name_binding[a.stmts[sid].a];
                    if bid >= 0 { r.bindings[bid].eval_function = true; }
                }
                res_eval_declarations(r, a, fid, before);
            }
            res_stmt_list(r, a, blk.a, blk.b, fid, body_depth, -1);
        } else {
            res_hoist_stmt(r, a, f.body_stmt, fid, body_depth);
            res_stmt(r, a, f.body_stmt, fid, body_depth);
        }
    } else if f.body_expr >= 0 {
        res_expr(r, a, f.body_expr, fid);
    }

    r.with_depth = saved_with_depth;
    if simple && !r.funcs[fid].is_strict && r.funcs[fid].arguments_binding >= 0 {
        r.funcs[fid].mapped_args = true;
        for i in f.params_len {
            let bid = r.pat_binding[a.ids[f.params_start + i]];
            r.bindings[bid].captured = true;
        }
    }
    res_leave_scope(r, mark);
}

recursive fn res_class(r: Res&, a: const Ast&, cid: i64, func_id: i64, depth: i64) {
    let c = a.classes[cid];
    for i in c.decorators_len { res_expr(r, a, a.ids[c.decorators + i], func_id); }
    let outer_strict = r.funcs[func_id].is_strict;
    r.funcs[func_id].is_strict = true;
    let mark = r.env_stack.len;
    if c.name_atom >= 0 {
        let inner = res_add_binding(r, c.name_atom, BK_CLASS, func_id, true, true, false);
        res_push_scope_binding(r, c.name_atom, inner, depth + 1, func_id);
        r.class_inner[cid] = inner;
    }
    if c.super_expr >= 0 { res_expr(r, a, c.super_expr, func_id); }
    // Allocate one local and capture one base per class evaluation.
    // Bindings are contiguous here, so their distance from the base is
    // also their private name index. A get/set pair shares one index.
    let first = r.bindings.len;
    for i in c.elems_len {
        let index = c.elems_start + i;
        let p = a.props[index];
        if (p.flags & PF_PRIVATE) == 0 { continue; }
        let atom = -4 - p.key_atom;
        var bid: i64 = -1;
        if p.kind == PROP_GET || p.kind == PROP_SET {
            bid = res_lookup_in_scope(r, atom, depth + 1, func_id);
            if bid < first { bid = -1; }
        }
        if bid < 0 {
            if r.bindings.len == first {
                bid = res_add_binding(r, atom, BK_PRIVATE, func_id, true, false, false);
                r.bindings[bid].private_base = first;
            } else {
                bid = r.bindings.len;
                var entry = r.bindings[first];
                entry.atom = atom;
                r.bindings.push(entry);
            }
            res_push_scope_binding(r, atom, bid, depth + 1, func_id);
        }
        r.bindings[bid].private_method = p.kind == PROP_METHOD;
        r.private_binding[index] = bid;
    }
    if c.initializer >= 0 {
        let bid = res_add_binding(r, -1, BK_INITIALIZER, func_id, true, false, false);
        r.funcs[c.ctor + 1].initializer = bid;
        res_func(r, a, c.initializer, func_id);
    }
    if c.static_initializer >= 0 { res_func(r, a, c.static_initializer, func_id); }
    res_func(r, a, c.ctor, func_id);
    if c.initializer >= 0 {
        let uv = res_ensure_upval(r, c.ctor + 1, r.funcs[c.ctor + 1].initializer);
        r.funcs[c.ctor + 1].initializer_uv = uv;
    }
    for i in c.elems_len {
        let p = a.props[c.elems_start + i];
        for j in p.decorators_len { res_expr(r, a, a.ids[p.decorators + j], func_id); }
        let field_owner = if (p.flags & PF_STATIC) == 0 { c.initializer + 1 } else { c.static_initializer + 1 };
        if (p.flags & PF_PRIVATE) != 0 && (p.kind == PROP_FIELD || (p.flags & PF_STATIC) == 0) {
            let _ = res_ensure_upval(r, field_owner, first);
        }
        if p.key_expr >= 0 { res_expr(r, a, p.key_expr, func_id); }
        if p.kind == PROP_METHOD || p.kind == PROP_GET || p.kind == PROP_SET {
            if p.val_expr != c.ctor { res_func(r, a, p.val_expr, func_id); }
        } else if p.kind == PROP_FIELD && p.val_expr >= 0 {
            res_expr(r, a, p.val_expr, field_owner);
        } else if p.kind == PROP_STATIC_BLOCK {
            res_func(r, a, p.val_expr, field_owner);
        }
    }
    r.funcs[func_id].is_strict = outer_strict;
    res_leave_scope(r, mark);
}

fn res_capture_lexical_this(r: Res&, a: const Ast&, func_id: i64) -> i64, i64 {
    var cur = func_id;
    while cur > 0 {
        let f = a.funcs[cur - 1];
        if (f.flags & FN_ARROW) == 0 {
            let tbid = r.funcs[cur].this_binding;
            if cur == func_id { return tbid, -1; }
            let uv = res_ensure_upval(r, func_id, tbid);
            return tbid, uv;
        }
        cur = r.funcs[cur].parent_func;
    }
    // Top-level script `this`.
    if func_id == 0 { return -1, -1; }
    let tbid = r.funcs[0].this_binding;
    if tbid >= 0 {
        let uv = res_ensure_upval(r, func_id, tbid);
        return tbid, uv;
    }
    return -1, -1;
}

// Every evaluation creates a new set of template sites. Capture
// one cell per site through all closures inside that evaluation, so
// sibling closures share the object even after the script returns.
recursive fn res_template_site(r: Res&, a: const Ast&, fid: i64) -> i64 {
    if fid == 0 { return -1; }
    var parent: i64 = -1;
    if (a.funcs[fid - 1].flags & (FN_EVAL | FN_GLOBAL_SOURCE)) == 0 {
        parent = res_template_site(r, a, r.funcs[fid].parent_func);
        if parent < 0 { return -1; }
    }
    return res_add_upval(r, fid, UpvalueSpec { from_local: false, parent_idx: parent });
}

recursive fn res_source_variants(r: Res&, a: const Ast&, e: ExprNode, func_id: i64) {
    // Keep the real closure creation path so references to global
    // lexical declarations can travel through intermediate scopes.
    // Only direct eval sees the caller's lexical environment.
    let mark = r.hidden.len;
    let with_depth = r.with_depth;
    for i in e.source_count {
        let variant = a.prepared[e.source_first + i];
        if variant.fid < 0 { continue; }
        if e.source_kind == SOURCE_DIRECT && !variant.foreign {
            res_func(r, a, variant.fid, func_id);
            continue;
        }
        r.with_depth = 0;
        while r.env_stack.len > 0 {
            let top = r.env_stack[r.env_stack.len - 1];
            // Indirect source may execute in a different realm. Resolve
            // against its global environment at entry, including const
            // checks and conflicts with existing lexical declarations.
            if !a.realm_scripts && !variant.foreign && e.source_kind != SOURCE_SHADOW && !a.is_module &&
               top.func_id == 0 && top.scope_depth == 0 { break; }
            r.hidden.push(top);
            res_leave_scope(r, r.env_stack.len - 1);
        }
        res_func(r, a, variant.fid, func_id);
        while r.hidden.len > mark {
            let item = r.hidden[r.hidden.len - 1];
            res_push_scope_binding(r, item.atom, item.binding_id, item.scope_depth, item.func_id);
            r.hidden.pop();
        }
        r.with_depth = with_depth;
    }
}

recursive fn res_expr(r: Res&, a: const Ast&, eid: i64, func_id: i64) {
    if eid < 0 { return; }
    let e = a.exprs[eid];
    if e.kind == EXPR_PRIVATE_IN || (e.kind == EXPR_MEMBER && (e.flags & EF_PRIVATE) != 0) {
        let name = if e.kind == EXPR_PRIVATE_IN { e.a } else { e.b };
        let bid = res_lookup_any(r, -4 - name);
        r.expr_binding[eid] = bid;
        if bid >= 0 { r.expr_upval[eid] = res_ensure_upval(r, func_id, r.bindings[bid].private_base); }
    }
    if e.kind == EXPR_IDENT {
        let path = res_with_path(r, e.a, func_id);
        r.expr_with[eid] = path;
        let bid = res_identifier(r, a, e.a, func_id);
        r.expr_binding[eid] = bid;
        if bid >= 0 && !r.bindings[bid].is_global && r.bindings[bid].func_id != func_id {
            r.expr_upval[eid] = res_ensure_upval(r, func_id, bid);
        }
    } else if e.kind == EXPR_THIS || e.kind == EXPR_SUPER || e.kind == EXPR_NEW_TARGET {
        if func_id > 0 && (a.funcs[func_id - 1].flags & FN_ARROW) != 0 {
            let bid, uv = res_capture_lexical_this(r, a, func_id);
            r.expr_binding[eid] = bid;
            r.expr_upval[eid] = uv;
            let owner = r.bindings[bid].func_id;
            if e.kind == EXPR_SUPER {
                r.funcs[func_id].super_this_uv = uv;
                if r.funcs[owner].home < 0 {
                    let home = res_add_binding(r, -1, BK_HOME, owner, true, false, false);
                    r.funcs[owner].home = home;
                }
                let home_uv = res_ensure_upval(r, func_id, r.funcs[owner].home);
                r.funcs[func_id].home_uv = home_uv;
                if owner > 0 && (a.funcs[owner-1].flags & FN_CONSTRUCTOR) != 0 {
                    r.funcs[func_id].super_ctor = true;
                    if r.funcs[owner].initializer >= 0 {
                        let init_uv = res_ensure_upval(r, func_id, r.funcs[owner].initializer);
                        r.funcs[func_id].initializer_uv = init_uv;
                    }
                }
            }
            if e.kind == EXPR_NEW_TARGET || (e.kind == EXPR_SUPER && r.funcs[func_id].super_ctor) {
                if r.funcs[owner].target < 0 {
                    let target = res_add_binding(r, -1, BK_TARGET, owner, true, false, false);
                    r.funcs[owner].target = target;
                }
                let target_uv = res_ensure_upval(r, func_id, r.funcs[owner].target);
                r.funcs[func_id].target_uv = target_uv;
            }
        }
    } else if e.kind == EXPR_ARRAY || e.kind == EXPR_SEQ {
        for i in e.b { res_expr(r, a, a.ids[e.a + i], func_id); }
    } else if e.kind == EXPR_OBJECT {
        for i in e.b {
            let p = a.props[e.a + i];
            if (p.flags & PF_COMPUTED) != 0 { res_expr(r, a, p.key_expr, func_id); }
            if p.kind == PROP_METHOD || p.kind == PROP_GET || p.kind == PROP_SET {
                res_func(r, a, p.val_expr, func_id);
            } else {
                res_expr(r, a, p.val_expr, func_id);
            }
        }
    } else if e.kind == EXPR_FUNC {
        res_func(r, a, e.a, func_id);
    } else if e.kind == EXPR_CLASS {
        res_class(r, a, e.a, func_id, r.env_stack.len);
    } else if e.kind == EXPR_TEMPLATE {
        if e.c >= 0 {
            r.expr_upval[eid] = res_template_site(r, a, func_id);
            res_expr(r, a, e.c, func_id);
        }
        var i: i64 = 1;
        while i < e.b {
            res_expr(r, a, a.ids[e.a + i], func_id);
            i += 2;
        }
    } else if e.kind == EXPR_MEMBER {
        res_expr(r, a, e.a, func_id);
        if (e.flags & EF_COMPUTED) != 0 { res_expr(r, a, e.b, func_id); }
    } else if e.kind == EXPR_CALL || e.kind == EXPR_NEW {
        if e.source_count > 0 { res_source_variants(r, a, e, func_id); }
        res_expr(r, a, e.a, func_id);
        for i in e.c { res_expr(r, a, a.ids[e.b + i], func_id); }
    } else if e.kind == EXPR_IMPORT {
        res_expr(r, a, e.a, func_id);
        res_expr(r, a, e.b, func_id);
    } else if e.kind == EXPR_SPREAD || e.kind == EXPR_UNARY || e.kind == EXPR_UPDATE || e.kind == EXPR_AWAIT || e.kind == EXPR_YIELD || e.kind == EXPR_CHAIN {
        res_expr(r, a, e.a, func_id);
    } else if e.kind == EXPR_BINARY || e.kind == EXPR_LOGICAL {
        res_expr(r, a, e.a, func_id);
        res_expr(r, a, e.b, func_id);
    } else if e.kind == EXPR_PRIVATE_IN {
        res_expr(r, a, e.b, func_id);
    } else if e.kind == EXPR_COND {
        res_expr(r, a, e.a, func_id);
        res_expr(r, a, e.b, func_id);
        res_expr(r, a, e.c, func_id);
    } else if e.kind == EXPR_ASSIGN {
        if (e.flags & EF_PAT_TARGET) != 0 {
            res_pat_defaults_and_assign(r, a, e.a, func_id, true);
        } else {
            res_expr(r, a, e.a, func_id);
        }
        res_expr(r, a, e.b, func_id);
    }
}

fn res_declare_list(r: Res&, a: const Ast&, start: i64, count: i64, func_id: i64, depth: i64) {
    // Register lexical declarations (`let`/`const`/`class`) in this block first for TDZ visibility.
    for i in count {
        var sid = ast_declaration(a, a.ids[start + i]);
        if sid < 0 { continue; }
        if a.stmts[sid].kind == STMT_EXPORT_DECL || (a.stmts[sid].kind == STMT_EXPORT_DEFAULT && (a.stmts[sid].flags & SF_EXPORT_STMT) != 0) {
            sid = a.stmts[sid].a;
            if sid < 0 { continue; }
        }
        let s = a.stmts[sid];
        if s.kind == STMT_IMPORT {
            for j in s.c / 2 {
                let name = a.ids[s.b+2*j+1];
                let bid = res_add_binding(r, name, BK_IMPORT, func_id, true, false, false);
                r.bindings[bid].import_unit = s.d;
                r.bindings[bid].import_name = a.ids[s.b+2*j];
                res_push_scope_binding(r, name, bid, depth, func_id);
            }
        } else if s.kind == STMT_VAR && (s.flags == VK_LET || s.flags == VK_CONST) {
            let bk = if s.flags == VK_CONST { BK_CONST } else { BK_LET };
            for j in s.b {
                res_bind_pat(r, a, a.var_decls[s.a + j].pat, bk, func_id, depth, false);
            }
        } else if s.kind == STMT_FUNC && r.func_name_binding[s.a] < 0 {
            let name = a.funcs[s.a].name_atom;
            if name >= 0 {
                // Duplicate sloppy block declarations share a single
                // lexical binding, including the Annex B copy to var.
                let previous = res_lookup_in_scope(r, name, depth, func_id);
                if previous >= 0 && r.bindings[previous].kind == BK_FUNC {
                    r.func_name_binding[s.a] = previous;
                    continue;
                }
                let bid = res_add_binding(r, name, BK_FUNC, func_id, false, false, false);
                r.func_name_binding[s.a] = bid;
                res_push_scope_binding(r, name, bid, depth, func_id);
            }
        } else if s.kind == STMT_CLASS {
            let c = a.classes[s.a];
            if c.name_atom >= 0 {
                let bid = res_add_binding(r, c.name_atom, BK_CLASS, func_id, false, true, false);
                res_push_scope_binding(r, c.name_atom, bid, depth, func_id);
                r.class_name_binding[s.a] = bid;
            }
        }
    }
}

// Record just the declarations made before resolving any initializers
// or child statements. Each entry into this scope creates fresh bindings.
fn res_scope_bindings(r: Res&, sid: i64, first: i64) {
    let count = r.bindings.len - first;
    r.stmt_bindings[sid] = ScopeBindings { first: first, count: count };
    for i in count { r.bindings[first + i].scope_local = true; }
}

recursive fn res_stmt_list(r: Res&, a: const Ast&, start: i64, count: i64, func_id: i64, depth: i64, sid: i64) {
    let first = r.bindings.len;
    res_declare_list(r, a, start, count, func_id, depth);
    if sid >= 0 { res_scope_bindings(r, sid, first); }
    if r.funcs[func_id].script_source && r.funcs[func_id].body_depth == depth {
        // Script lexical declarations persist across host script entries,
        // separately from properties of the global object.
        for j in r.bindings.len - first {
            let bid = first + j;
            let name = r.bindings[bid].atom;
            r.bindings[bid].script_lexical = true;
            r.bindings[bid].is_global = true;
            if a.realm_scripts { continue; }
            for outer in r.env_stack {
                if outer.func_id == 0 && outer.atom == name && outer.binding_id >= 0 && !r.bindings[outer.binding_id].is_global {
                    r.funcs[func_id].eval_conflict = true;
                }
            }
        }
    }
    // GlobalDeclarationInstantiation checks top-level lexical names
    // against the immutable own properties of the initial script realm.
    if func_id == 0 && depth == 0 && !a.is_module && start == a.root_start {
        for i in r.bindings.len - first {
            let atom = r.bindings[first + i].atom;
            if atom == ATOM_UNDEFINED || atom == ATOM_NAN || atom == ATOM_INFINITY { r.restricted_global = true; }
        }
    }
    for j in a.exports.len {
        let ex = a.exports[j];
        let unit = a.units[ex.owner];
        if unit.fid == func_id && unit.first == start && ex.target < 0 {
            let bid = res_lookup_in_scope(r, ex.local, depth, func_id);
            r.export_binding[j] = bid;
            if bid >= 0 && r.bindings[bid].kind != BK_IMPORT && r.bindings[bid].module_slot < 0 {
                r.bindings[bid].captured = true;
                r.bindings[bid].module_slot = r.module_slots;
                r.module_slots += 1;
            }
        }
    }
    for i in count {
        res_stmt(r, a, a.ids[start + i], func_id, depth);
    }
}

recursive fn res_stmt(r: Res&, a: const Ast&, sid: i64, func_id: i64, depth: i64) {
    if sid < 0 { return; }
    let s = a.stmts[sid];
    if s.kind == STMT_BLOCK {
        let mark = r.env_stack.len;
        // An empty parent still introduces a lexical boundary. The
        // stack length only measures bindings to pop on the way out.
        res_stmt_list(r, a, s.a, s.b, func_id, depth + 1, sid);
        res_leave_scope(r, mark);
    } else if s.kind == STMT_EXPR || s.kind == STMT_RETURN || s.kind == STMT_THROW {
        if s.a >= 0 { res_expr(r, a, s.a, func_id); }
    } else if s.kind == STMT_VAR {
        for j in s.b {
            let d = a.var_decls[s.a + j];
            // Hoisting declares the var, but its initializer assigns via
            // the active environment, including a same-named catch binding.
            res_pat_defaults_and_assign(r, a, d.pat, func_id, s.flags == VK_VAR);
            if d.init >= 0 { res_expr(r, a, d.init, func_id); }
        }
    } else if s.kind == STMT_IF {
        res_expr(r, a, s.a, func_id);
        res_stmt(r, a, s.b, func_id, depth);
        if s.c >= 0 { res_stmt(r, a, s.c, func_id, depth); }
    } else if s.kind == STMT_WHILE {
        res_expr(r, a, s.a, func_id);
        res_stmt(r, a, s.b, func_id, depth);
    } else if s.kind == STMT_DO_WHILE {
        res_stmt(r, a, s.a, func_id, depth);
        res_expr(r, a, s.b, func_id);
    } else if s.kind == STMT_FOR {
        let mark = r.env_stack.len;
        let nd = depth + 1;
        if s.a >= 0 {
            if (s.flags & SF_INIT_EXPR) != 0 {
                res_expr(r, a, s.a, func_id);
            } else {
                let init_s = a.stmts[s.a];
                if init_s.kind == STMT_VAR && (init_s.flags == VK_LET || init_s.flags == VK_CONST) {
                    let bk = if init_s.flags == VK_CONST { BK_CONST } else { BK_LET };
                    let first = r.bindings.len;
                    for j in init_s.b {
                        res_bind_pat(r, a, a.var_decls[init_s.a + j].pat, bk, func_id, nd, false);
                    }
                    res_scope_bindings(r, sid, first);
                }
                res_stmt(r, a, s.a, func_id, nd);
            }
        }
        if s.b >= 0 { res_expr(r, a, s.b, func_id); }
        if s.c >= 0 { res_expr(r, a, s.c, func_id); }
        res_stmt(r, a, s.d, func_id, nd);
        res_leave_scope(r, mark);
    } else if s.kind == STMT_FOR_IN || s.kind == STMT_FOR_OF {
        let mark = r.env_stack.len;
        let nd = depth + 1;
        let vk = s.flags & 3;
        if vk == VK_LET || vk == VK_CONST {
            let bk = if vk == VK_CONST { BK_CONST } else { BK_LET };
            let first = r.bindings.len;
            res_bind_pat(r, a, s.a, bk, func_id, nd, false);
            res_scope_bindings(r, sid, first);
            res_pat_defaults_and_assign(r, a, s.a, func_id, false);
        } else if vk == VK_VAR {
            if s.d >= 0 { res_expr(r, a, s.d, func_id); }
            res_pat_defaults_and_assign(r, a, s.a, func_id, true);
        } else {
            res_pat_defaults_and_assign(r, a, s.a, func_id, true);
        }
        res_expr(r, a, s.b, func_id);
        res_stmt(r, a, s.c, func_id, nd);
        res_leave_scope(r, mark);
    } else if s.kind == STMT_SWITCH {
        res_expr(r, a, s.a, func_id);
        let mark = r.env_stack.len;
        let nd = depth + 1;
        // All cases share a lexical scope, including the selectors.
        let first = r.bindings.len;
        for i in s.c {
            let cs = a.cases[s.b + i];
            res_declare_list(r, a, cs.stmts_start, cs.stmts_len, func_id, nd);
        }
        res_scope_bindings(r, sid, first);
        for i in s.c {
            let cs = a.cases[s.b + i];
            if cs.test_expr >= 0 { res_expr(r, a, cs.test_expr, func_id); }
            for j in cs.stmts_len { res_stmt(r, a, a.ids[cs.stmts_start + j], func_id, nd); }
        }
        res_leave_scope(r, mark);
    } else if s.kind == STMT_TRY {
        res_stmt(r, a, s.a, func_id, depth);
        if s.c >= 0 {
            let mark = r.env_stack.len;
            let nd = depth + 1;
            if s.b >= 0 {
                let first = r.bindings.len;
                res_bind_pat(r, a, s.b, BK_CATCH, func_id, nd, false);
                res_scope_bindings(r, sid, first);
                res_pat_defaults_and_assign(r, a, s.b, func_id, false);
            }
            res_stmt(r, a, s.c, func_id, nd);
            res_leave_scope(r, mark);
        }
        if s.d >= 0 { res_stmt(r, a, s.d, func_id, depth); }
    } else if s.kind == STMT_LABEL {
        res_stmt(r, a, s.b, func_id, depth);
    } else if s.kind == STMT_FUNC {
        res_func(r, a, s.a, func_id);
    } else if s.kind == STMT_CLASS {
        res_class(r, a, s.a, func_id, depth);
    } else if s.kind == STMT_WITH {
        res_expr(r, a, s.a, func_id);
        let mark = r.env_stack.len;
        let bid = res_add_binding(r, -3, BK_WITH, func_id, false, false, false);
        r.stmt_with[sid] = bid;
        res_push_scope_binding(r, -3, bid, depth + 1, func_id);
        r.with_depth += 1;
        res_stmt(r, a, s.b, func_id, depth + 1);
        r.with_depth -= 1;
        res_leave_scope(r, mark);
    } else if s.kind == STMT_EXPORT_DEFAULT {
        if (s.flags & SF_EXPORT_STMT) != 0 {
            res_stmt(r, a, s.a, func_id, depth);
        } else {
            res_expr(r, a, s.a, func_id);
        }
    } else if s.kind == STMT_EXPORT_DECL {
        res_stmt(r, a, s.a, func_id, depth);
    }
}

fn resolve_program(a: const Ast&, r: Res&) {
    r.export_binding.resize(a.exports.len, -1);
    r.expr_with.resize(a.exprs.len, WithPath {});
    r.pat_with.resize(a.pats.len, WithPath {});
    r.stmt_with.resize(a.stmts.len, -1);
    r.stmt_bindings.resize(a.stmts.len, ScopeBindings {});
    r.expr_binding.resize(a.exprs.len, -1);
    r.expr_upval.resize(a.exprs.len, -1);
    r.pat_binding.resize(a.pats.len, -1);
    r.pat_upval.resize(a.pats.len, -1);
    r.func_name_binding.resize(a.funcs.len, -1);
    r.legacy_func_binding.resize(a.funcs.len, -1);
    r.private_binding.resize(a.props.len, -1);
    r.class_inner.resize(a.classes.len, -1);
    r.class_name_binding.resize(a.classes.len, -1);

    // Func 0 = top-level script/module, Func 1..N = AST functions.
    r.funcs.resize(a.funcs.len + 1, FuncResolve {});
    // Use the same realm-local declarative record as subsequent Scripts.
    // Single-realm programs can continue to use local slots and cells.
    r.funcs[0].script_source = a.realm_scripts && !a.is_module && a.prepared.len > 0;
    r.funcs[0].is_strict = a.is_strict;
    r.funcs[0].parent_func = -1;
    let tbid = res_add_binding(r, -2, BK_THIS, 0, true, false, false);
    r.funcs[0].this_binding = tbid;
    if a.prelude >= 0 { res_func(r, a, a.prelude, 0); }

    for i in a.root_len {
        res_hoist_stmt(r, a, a.ids[a.root_start + i], 0, 0);
    }
    res_stmt_list(r, a, a.root_start, a.root_len, 0, 0, -1);
    if a.eval_callbacks >= 0 { res_source_variants(r, a, a.exprs[a.eval_callbacks], 0); }

    // Module lexical environments are siblings, never nested in the entry module.
    if a.is_module { res_leave_scope(r, 0); }
    for unit in a.units {
        if unit.fid > 0 { res_func(r, a, unit.fid - 1, 0); }
    }

    if a.agent_entries.len > 0 {
        res_leave_scope(r, 0);
        for fid in a.agent_entries {
            r.funcs[0].is_strict = false;
            res_func(r, a, fid, 0);
        }
        r.funcs[0].is_strict = a.is_strict;
    }

    if a.empty_constructors >= 0 {
        for i in 4 { res_func(r, a, a.empty_constructors + i, 0); }
    }

    // Stable grouping preserves declaration and capture order even when
    // resolution interleaves several functions. Keep binding IDs intact.
    for binding in r.bindings { r.funcs[binding.func_id].binding_count += 1; }
    r.binding_ids.resize(r.bindings.len, 0);
    r.upvals.resize(r.uv_spec.len, UpvalueSpec {});
    var bindings: i64 = 0;
    var captures: i64 = 0;
    for fid in r.funcs.len {
        let f = r.funcs[fid];
        r.funcs[fid].binding_start = bindings;
        bindings += f.binding_count;
        r.funcs[fid].binding_count = 0;
        r.funcs[fid].upval_start = captures;
        captures += f.upval_len;
        var link = f.upval_head;
        for i in f.upval_len {
            r.upvals[captures - 1 - i] = r.uv_spec[link];
            link = r.uv_prev[link];
        }
    }
    for bid in r.bindings.len {
        let fid = r.bindings[bid].func_id;
        let f = r.funcs[fid];
        r.binding_ids[f.binding_start + f.binding_count] = bid;
        r.funcs[fid].binding_count += 1;
    }
}
