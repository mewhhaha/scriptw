//! Pass 2: Fused `JSON.stringify({ ... })` (`ExprIr::JsonStringifyPlainObject`)
//! and constant-lookup object literal SROA (`ExprIr::ConstantTableLookup`).
//!
//! 2a. Matches 1-arg `JSON.stringify(obj_lit)` both directly and through a
//!     single-use read-only `GuardedInlineCall` parameter (e.g. `respond(status, { ... })`).
//!     Computes exact ECMA-262 `const_json` when all entries are pure compile-time
//!     literals (`String` without surrogate sentinel, finite `Number` via `ryu_js`,
//!     `Boolean`, `Null`, `Undefined` omitted).
//!
//! 2b. Scalar-replaces non-escaping `const` plain object literals (`<= 8` distinct
//!     static non-index string keys, no `"__proto__"`, pure primitive literal values,
//!     e.g. `const prices = { tea: 350, cake: 450 }`) used solely in `Object.hasOwn`
//!     and property reads into `ExprIr::ConstantTableLookup` with a lazily
//!     materialized local binding so `Object.hasOwn` override/mutation/identity
//!     and `Object.prototype` lookup remain 100% ECMA-262 sound.

use std::collections::{BTreeMap, BTreeSet};

use crate::{
    BindingMode, ConstantTableLookupIr, ConstantTableLookupKindIr, ExprIr, GuardedInlineCallIr,
    InlinedParameterIr, JsonStringifyPlainObjectIr, LocalBindingIr, ObjectPropertyIr,
    PropertyKeyIr, ScriptIr, SpecOperationIr, StandardBuiltinId, StatementIr, TypedExpr, ValueKind,
    JSON_NAME, OBJECT_NAME,
};

use super::{
    for_each_script_body_mut, has_surrogate_sentinel, is_canonical_array_index,
    is_pure_primitive_literal, is_pure_undefined_literal, map_expr_children_mut,
    map_stmt_expressions_mut, static_member, string_value_info,
};

const MAX_JSON_PLAIN_FIELDS: usize = 6;
const MAX_CONST_TABLE_FIELDS: usize = 8;

pub(super) fn optimize_json_and_constant_tables(script: &mut ScriptIr) {
    let mut next_sroa_id: usize = 0;

    // 2a: Fused `JSON.stringify({ ... })` (direct and inside `GuardedInlineCall`).
    for function in &mut script.functions {
        for stmt in &mut function.body.statements {
            map_stmt_expressions_mut(stmt, &mut |expr| {
                rewrite_json_stringify_expr(expr, &mut next_sroa_id);
            });
        }
    }
    for_each_script_body_mut(script, |body| {
        for stmt in &mut body.statements {
            map_stmt_expressions_mut(stmt, &mut |expr| {
                rewrite_json_stringify_expr(expr, &mut next_sroa_id);
            });
        }
    });

    // 2b: Constant-table lookup SROA (`const prices = { tea: 350, cake: 450 }`).
    for function in &mut script.functions {
        if function.eval_environment.is_some() {
            continue;
        }
        let mut forbidden = BTreeSet::new();
        for b in &function.owned_env_bindings {
            forbidden.insert(b.name.clone());
        }
        for c in &function.captured_bindings {
            forbidden.insert(c.name.clone());
        }
        for p in &function.params {
            for bound in p.bound_names() {
                forbidden.insert(bound.clone());
            }
        }
        collect_env_binding_names_in_stmts(&function.body.statements, &mut forbidden);
        apply_constant_table_sroa(&mut function.body.statements, &forbidden);
    }
}

// ============================================================================
// Pass 2a: Fused JSON.stringify({ ... }) -> JsonStringifyPlainObject
// ============================================================================

fn rewrite_json_stringify_expr(expr: &mut TypedExpr, next_sroa_id: &mut usize) {
    // First process nested expressions bottom-up.
    map_expr_children_mut(&mut expr.expr, &mut |child| {
        rewrite_json_stringify_expr(child, next_sroa_id);
    });

    // Parameter-forwarded form inside `GuardedInlineCall`.
    if let ExprIr::GuardedInlineCall(inline) = &mut expr.expr {
        rewrite_inlined_json_stringify_params(inline, next_sroa_id);
        return;
    }

    // Direct 1-arg `JSON.stringify({ ... })` wrapped in `MaterializeBinding`.
    if let ExprIr::MaterializeBinding { name, value, body } = &mut expr.expr {
        if let Some((callee, receiver, args)) = is_materialized_method_call(
            name,
            value,
            body,
            JSON_NAME,
            "stringify",
            StandardBuiltinId::JsonStringify,
        ) {
            if args.len() == 1 {
                if let ExprIr::ObjectLiteral(props) = &args[0].expr {
                    if let Some(entries) = extract_plain_json_object_entries(props) {
                        let const_json = try_format_const_json_object(&entries);
                        if const_json.is_some() || is_eligible_for_dynamic_json_sroa(&entries) {
                            let body_info = body.value_info();
                            **body = TypedExpr::from_info(
                                body_info,
                                ExprIr::JsonStringifyPlainObject(Box::new(
                                    JsonStringifyPlainObjectIr {
                                        callee: callee.clone(),
                                        json_receiver: receiver.clone(),
                                        entries,
                                        const_json,
                                    },
                                )),
                            );
                            return;
                        }
                    }
                }
            }
        }
        return;
    }

    // Direct 1-arg `JSON.stringify({ ... })` (bare `CallIndirect` form).
    let ExprIr::CallIndirect {
        direct_eval: None,
        callee,
        this_arg: Some(receiver),
        args,
        static_regexp_compilation: None,
    } = &expr.expr
    else {
        return;
    };
    if args.len() != 1 || !is_json_stringify_call(callee, receiver) {
        return;
    }
    let ExprIr::ObjectLiteral(props) = &args[0].expr else {
        return;
    };
    let Some(entries) = extract_plain_json_object_entries(props) else {
        return;
    };
    let const_json = try_format_const_json_object(&entries);
    if const_json.is_none() && !is_eligible_for_dynamic_json_sroa(&entries) {
        return;
    }
    let info = expr.value_info();
    *expr = TypedExpr::from_info(
        info,
        ExprIr::JsonStringifyPlainObject(Box::new(JsonStringifyPlainObjectIr {
            callee: (**callee).clone(),
            json_receiver: (**receiver).clone(),
            entries,
            const_json,
        })),
    );
}

/// Rewrites single-use read-only `GuardedInlineCall` parameters initialized to
/// a plain object literal and consumed exclusively as `JSON.stringify(param)`
/// outside loops inside `inline.body`.
fn rewrite_inlined_json_stringify_params(
    inline: &mut GuardedInlineCallIr,
    next_sroa_id: &mut usize,
) {
    let mut candidate_params = Vec::<(usize, String, Vec<(String, TypedExpr)>)>::new();
    for (idx, param) in inline.parameters.iter().enumerate() {
        if let ExprIr::ObjectLiteral(props) = &param.arg.expr {
            if let Some(entries) = extract_plain_json_object_entries(props) {
                candidate_params.push((idx, param.binding.clone(), entries));
            }
        }
    }
    if candidate_params.is_empty() {
        return;
    }

    let mut replacements = BTreeMap::<String, Vec<(String, TypedExpr)>>::new();
    let mut param_expansions = BTreeMap::<usize, Vec<InlinedParameterIr>>::new();
    let mut new_locals = Vec::<LocalBindingIr>::new();
    let mut removed_bindings = BTreeSet::<String>::new();

    for (idx, binding, entries) in candidate_params {
        let mut usage = ParamJsonUsage::default();
        check_param_json_usage_in_stmts(&inline.body, &binding, false, &mut usage);
        if usage.json_stringify_non_loop_uses != 1 || usage.other_uses != 0 {
            continue;
        }
        // Pure compile-time constant nested objects/arrays (e.g.
        // `{ errors: ["json"] }`, `{ data: { project: null } }`) fold directly
        // into `const_json` without lifting nested literals into params!
        if try_format_const_json_object(&entries).is_some() {
            param_expansions.insert(idx, Vec::new());
            removed_bindings.insert(binding.clone());
            replacements.insert(binding, entries);
            continue;
        }
        if !is_eligible_for_dynamic_json_sroa(&entries) {
            continue;
        }
        // Lift non-pure-primitive property values into fresh `InlinedParameterIr`
        // slots at the exact position of `param` so left-to-right call argument
        // evaluation order is 100% preserved before entering `inline.body`.
        let mut expanded_params = Vec::new();
        let mut sroa_entries = Vec::with_capacity(entries.len());
        for (key, value) in entries {
            if is_pure_primitive_literal(&value) {
                sroa_entries.push((key, value));
            } else {
                let sroa_id = *next_sroa_id;
                *next_sroa_id += 1;
                let fresh = format!("$json_sroa.{sroa_id}");
                let val_info = value.value_info();
                new_locals.push(LocalBindingIr {
                    name: fresh.clone(),
                    mode: BindingMode::Let,
                    kind: val_info.kind,
                });
                expanded_params.push(InlinedParameterIr {
                    binding: fresh.clone(),
                    arg: value,
                });
                sroa_entries.push((
                    key,
                    TypedExpr::from_info(val_info, ExprIr::Identifier(fresh)),
                ));
            }
        }
        param_expansions.insert(idx, expanded_params);
        removed_bindings.insert(binding.clone());
        replacements.insert(binding, sroa_entries);
    }

    if replacements.is_empty() {
        return;
    }

    // Rewrite the matching `JSON.stringify(Identifier(binding))` call sites.
    for stmt in &mut inline.body {
        map_stmt_expressions_mut(stmt, &mut |e| {
            replace_param_json_stringify(e, &replacements);
        });
    }

    // Splice expanded parameters in exact original position.
    let old_params = std::mem::take(&mut inline.parameters);
    for (idx, param) in old_params.into_iter().enumerate() {
        if let Some(expanded) = param_expansions.remove(&idx) {
            inline.parameters.extend(expanded);
        } else {
            inline.parameters.push(param);
        }
    }
    inline
        .local_bindings
        .retain(|b| !removed_bindings.contains(&b.name));
    inline.local_bindings.extend(new_locals);
}

#[derive(Default)]
struct ParamJsonUsage {
    json_stringify_non_loop_uses: usize,
    other_uses: usize,
}

fn check_param_json_usage_in_stmts(
    stmts: &[StatementIr],
    target: &str,
    in_loop: bool,
    usage: &mut ParamJsonUsage,
) {
    for stmt in stmts {
        check_param_json_usage_in_stmt(stmt, target, in_loop, usage);
    }
}

fn check_param_json_usage_in_stmt(
    stmt: &StatementIr,
    target: &str,
    in_loop: bool,
    usage: &mut ParamJsonUsage,
) {
    match stmt {
        StatementIr::While { condition, body } | StatementIr::DoWhile { body, condition } => {
            check_param_json_usage_in_expr(condition, target, true, usage);
            check_param_json_usage_in_stmt(body, target, true, usage);
        }
        StatementIr::For {
            init,
            test,
            update,
            body,
            ..
        } => {
            if let Some(init) = init {
                match init {
                    crate::ForInitIr::Lexical { init, .. } => {
                        check_param_json_usage_in_expr(init, target, in_loop, usage)
                    }
                    crate::ForInitIr::LexicalBlock(bs) => {
                        for b in bs {
                            check_param_json_usage_in_expr(&b.init, target, in_loop, usage);
                        }
                    }
                    crate::ForInitIr::Var(ds) => {
                        for d in ds {
                            if let Some(e) = &d.init {
                                check_param_json_usage_in_expr(e, target, in_loop, usage);
                            }
                        }
                    }
                    crate::ForInitIr::Expression(e) => {
                        check_param_json_usage_in_expr(e, target, in_loop, usage)
                    }
                    crate::ForInitIr::Statements(stmts) => {
                        check_param_json_usage_in_stmts(stmts, target, in_loop, usage)
                    }
                    _ => {}
                }
            }
            if let Some(t) = test {
                check_param_json_usage_in_expr(t, target, true, usage);
            }
            if let Some(u) = update {
                check_param_json_usage_in_expr(u, target, true, usage);
            }
            check_param_json_usage_in_stmt(body, target, true, usage);
        }
        StatementIr::ForOfIterator { iterable, body, .. } => {
            check_param_json_usage_in_expr(iterable, target, in_loop, usage);
            check_param_json_usage_in_stmt(body, target, true, usage);
        }
        StatementIr::ForInArray {
            target: iter_target,
            body,
            ..
        }
        | StatementIr::ForInString {
            target: iter_target,
            body,
            ..
        }
        | StatementIr::ForInObject {
            target: iter_target,
            body,
            ..
        } => {
            check_param_json_usage_in_expr(iter_target, target, in_loop, usage);
            check_param_json_usage_in_stmt(body, target, true, usage);
        }
        StatementIr::Block(b) => {
            check_param_json_usage_in_stmts(&b.statements, target, in_loop, usage);
        }
        StatementIr::ModuleUnitOnce { block: b, .. } => {
            check_param_json_usage_in_stmts(&b.statements, target, in_loop, usage);
        }
        StatementIr::LexicalBlock(stmts)
        | StatementIr::ParameterInitialization {
            statements: stmts, ..
        } => {
            check_param_json_usage_in_stmts(stmts, target, in_loop, usage);
        }
        StatementIr::If {
            condition,
            then_branch,
            else_branch,
        } => {
            check_param_json_usage_in_expr(condition, target, in_loop, usage);
            check_param_json_usage_in_stmt(then_branch, target, in_loop, usage);
            if let Some(eb) = else_branch {
                check_param_json_usage_in_stmt(eb, target, in_loop, usage);
            }
        }
        StatementIr::Switch {
            discriminant,
            lexical_declarations,
            cases,
            ..
        } => {
            check_param_json_usage_in_expr(discriminant, target, in_loop, usage);
            check_param_json_usage_in_stmts(lexical_declarations, target, in_loop, usage);
            for case in cases {
                if let Some(c) = &case.condition {
                    check_param_json_usage_in_expr(c, target, in_loop, usage);
                }
                check_param_json_usage_in_stmts(&case.body.statements, target, in_loop, usage);
            }
        }
        StatementIr::Labelled { statement, .. } => {
            check_param_json_usage_in_stmt(statement, target, in_loop, usage);
        }
        _ => {
            super::inline::visit_stmt_exprs_ro(stmt, &mut |e| {
                check_param_json_usage_in_expr(e, target, in_loop, usage);
            });
        }
    }
}

fn check_param_json_usage_in_expr(
    expr: &TypedExpr,
    target: &str,
    in_loop: bool,
    usage: &mut ParamJsonUsage,
) {
    match &expr.expr {
        ExprIr::Identifier(name)
        | ExprIr::AssignIdentifier { name, .. }
        | ExprIr::UpdateIdentifier { name, .. }
        | ExprIr::CompoundAssignIdentifier { name, .. }
        | ExprIr::DeleteIdentifier { name } => {
            if name == target {
                usage.other_uses += 1;
            }
        }
        ExprIr::EnvironmentIdentifier(id) => {
            if id.name == target {
                usage.other_uses += 1;
            }
        }
        ExprIr::ConstantTableLookup(lookup) => {
            if lookup.table_binding == target {
                usage.other_uses += 1;
            }
        }
        ExprIr::MaterializeBinding { name, value, body } if !in_loop => {
            if let Some((callee, receiver, args)) = is_materialized_method_call(
                name,
                value,
                body,
                JSON_NAME,
                "stringify",
                StandardBuiltinId::JsonStringify,
            ) {
                if args.len() == 1
                    && matches!(&args[0].expr, ExprIr::Identifier(id) if id == target)
                {
                    usage.json_stringify_non_loop_uses += 1;
                    check_param_json_usage_in_expr(value, target, in_loop, usage);
                    check_param_json_usage_in_expr(callee, target, in_loop, usage);
                    check_param_json_usage_in_expr(receiver, target, in_loop, usage);
                    return;
                }
            }
        }
        ExprIr::CallIndirect {
            direct_eval: None,
            callee,
            this_arg: Some(receiver),
            args,
            static_regexp_compilation: None,
        } if !in_loop
            && args.len() == 1
            && is_json_stringify_call(callee, receiver)
            && matches!(&args[0].expr, ExprIr::Identifier(name) if name == target) =>
        {
            usage.json_stringify_non_loop_uses += 1;
            check_param_json_usage_in_expr(callee, target, in_loop, usage);
            check_param_json_usage_in_expr(receiver, target, in_loop, usage);
            return;
        }
        _ => {}
    }
    super::inline::visit_expr_children_ro(&expr.expr, &mut |child| {
        check_param_json_usage_in_expr(child, target, in_loop, usage);
    });
}

fn replace_param_json_stringify(
    expr: &mut TypedExpr,
    replacements: &BTreeMap<String, Vec<(String, TypedExpr)>>,
) {
    if let ExprIr::MaterializeBinding { name, value, body } = &mut expr.expr {
        if let Some((callee, receiver, args)) = is_materialized_method_call(
            name,
            value,
            body,
            JSON_NAME,
            "stringify",
            StandardBuiltinId::JsonStringify,
        ) {
            if args.len() == 1 {
                if let ExprIr::Identifier(param_name) = &args[0].expr {
                    if let Some(entries) = replacements.get(param_name) {
                        let const_json = try_format_const_json_object(entries);
                        let body_info = body.value_info();
                        **body = TypedExpr::from_info(
                            body_info,
                            ExprIr::JsonStringifyPlainObject(Box::new(
                                JsonStringifyPlainObjectIr {
                                    callee: callee.clone(),
                                    json_receiver: receiver.clone(),
                                    entries: entries.clone(),
                                    const_json,
                                },
                            )),
                        );
                        return;
                    }
                }
            }
        }
    }
    if let ExprIr::CallIndirect {
        direct_eval: None,
        callee,
        this_arg: Some(receiver),
        args,
        static_regexp_compilation: None,
    } = &expr.expr
    {
        if args.len() == 1 && is_json_stringify_call(callee, receiver) {
            if let ExprIr::Identifier(name) = &args[0].expr {
                if let Some(entries) = replacements.get(name) {
                    let const_json = try_format_const_json_object(entries);
                    let info = expr.value_info();
                    *expr = TypedExpr::from_info(
                        info,
                        ExprIr::JsonStringifyPlainObject(Box::new(JsonStringifyPlainObjectIr {
                            callee: (**callee).clone(),
                            json_receiver: (**receiver).clone(),
                            entries: entries.clone(),
                            const_json,
                        })),
                    );
                    return;
                }
            }
        }
    }
    map_expr_children_mut(&mut expr.expr, &mut |child| {
        replace_param_json_stringify(child, replacements);
    });
}

fn is_intrinsic_global_expr(expr: &TypedExpr, global_name: &str) -> bool {
    matches!(
        &expr.expr,
        ExprIr::GlobalPropertyRead { name } | ExprIr::GlobalIdentifierRead { name }
            if name == global_name
    )
}

fn is_materialized_method_call<'a>(
    name: &str,
    value: &TypedExpr,
    body: &'a TypedExpr,
    global_name: &str,
    method_name: &str,
    builtin_id: StandardBuiltinId,
) -> Option<(&'a TypedExpr, &'a TypedExpr, &'a [TypedExpr])> {
    let ExprIr::CallIndirect {
        direct_eval: None,
        callee,
        this_arg: Some(receiver),
        args,
        static_regexp_compilation: None,
    } = &body.expr
    else {
        return None;
    };
    let ExprIr::Identifier(recv_name) = &receiver.expr else {
        return None;
    };
    if recv_name != name {
        return None;
    }
    let (target, member) = static_member(callee)?;
    if member != method_name {
        return None;
    }
    let ExprIr::Identifier(target_name) = &target.expr else {
        return None;
    };
    if target_name != name {
        return None;
    }
    if callee.function_targets.exact_single_target() == Some(&builtin_id.function_id())
        || is_intrinsic_global_expr(value, global_name)
    {
        Some((callee.as_ref(), receiver.as_ref(), args.as_slice()))
    } else {
        None
    }
}

fn is_json_stringify_call(callee: &TypedExpr, receiver: &TypedExpr) -> bool {
    let Some((target, method_name)) = static_member(callee) else {
        return false;
    };
    if method_name != "stringify" || target.expr != receiver.expr {
        return false;
    }
    if callee.function_targets.exact_single_target()
        == Some(&StandardBuiltinId::JsonStringify.function_id())
    {
        return true;
    }
    matches!(
        &target.expr,
        ExprIr::GlobalPropertyRead { name } | ExprIr::GlobalIdentifierRead { name } if name == JSON_NAME
    )
}

fn extract_plain_json_object_entries(
    props: &[ObjectPropertyIr],
) -> Option<Vec<(String, TypedExpr)>> {
    if props.len() > MAX_JSON_PLAIN_FIELDS {
        return None;
    }
    let mut seen_keys = BTreeSet::new();
    let mut entries = Vec::with_capacity(props.len());
    for prop in props {
        let ObjectPropertyIr::Data { key, value, .. } = prop else {
            return None;
        };
        if key == "toJSON"
            || key == "__proto__"
            || is_canonical_array_index(key)
            || !seen_keys.insert(key.as_str())
        {
            return None;
        }
        entries.push((key.clone(), value.clone()));
    }
    Some(entries)
}

/// Returns `true` iff a non-constant plain object literal is profitable for
/// Tier 2 dynamic `JsonStringifyPlainObject` (`JsonStringifyDynamic1` / `2`):
/// 1..=2 dynamic fields, none of which is statically proven non-primitive
/// (e.g., nested `ObjectLiteral`/`ArrayLiteral`/proven-`Object`/`Array` like
/// `{ data: { project: ... } }` or `{ items: ... }`, which would miss the
/// primitive dynamic helper 100% of the time and bounce into cold fallback).
fn is_eligible_for_dynamic_json_sroa(entries: &[(String, TypedExpr)]) -> bool {
    let primitive_json_mask = crate::KindSet::from_kind(ValueKind::Null).0
        | crate::KindSet::from_kind(ValueKind::Boolean).0
        | crate::KindSet::from_kind(ValueKind::Number).0
        | crate::KindSet::from_kind(ValueKind::String).0;
    let mut dynamic_count = 0usize;
    for (_, value) in entries {
        if is_pure_primitive_literal(value) {
            continue;
        }
        if matches!(
            value.expr,
            ExprIr::ObjectLiteral(_)
                | ExprIr::ArrayLiteral(_)
                | ExprIr::FunctionValue(_)
                | ExprIr::ClassFieldNamedFunctionValue { .. }
                | ExprIr::Construct { .. }
                | ExprIr::RegExpLiteral { .. }
        ) {
            return false;
        }
        if (value.possible_kinds.0 & primitive_json_mask) == 0 {
            return false;
        }
        dynamic_count += 1;
        if dynamic_count > 2 {
            return false;
        }
    }
    true
}

/// Preformats an exact ECMA-262 25.5.2 JSON object string when ALL keys and
/// values are pure compile-time JSON-serializable literals (`String` without
/// surrogate sentinel, finite `Number` via `ryu_js`, `Boolean`, `Null`,
/// `Undefined` omitted, or bounded nested pure plain objects/arrays).
pub(super) fn try_format_const_json_object(entries: &[(String, TypedExpr)]) -> Option<String> {
    let mut out = String::new();
    format_const_json_object_into(entries, 0, &mut out)?;
    Some(out)
}

fn format_const_json_object_into(
    entries: &[(String, TypedExpr)],
    depth: usize,
    out: &mut String,
) -> Option<()> {
    if depth > 4 {
        return None;
    }
    out.push('{');
    let mut first = true;
    for (key, value) in entries {
        if has_surrogate_sentinel(key) {
            return None;
        }
        if is_pure_undefined_literal(value) {
            // ECMA-262 25.5.2.4 SerializeJSONObject: omit properties whose
            // value serializes to undefined.
            continue;
        }
        push_json_key(out, key, &mut first);
        format_const_json_value_into(value, depth + 1, out)?;
    }
    out.push('}');
    Some(())
}

fn format_const_json_value_into(expr: &TypedExpr, depth: usize, out: &mut String) -> Option<()> {
    if depth > 5 {
        return None;
    }
    match &expr.expr {
        ExprIr::Null => {
            out.push_str("null");
            Some(())
        }
        ExprIr::Boolean(b) => {
            out.push_str(if *b { "true" } else { "false" });
            Some(())
        }
        ExprIr::Number(bits) => {
            let n = f64::from_bits(*bits);
            if !n.is_finite() {
                return None;
            }
            if n == 0.0 {
                out.push('0');
            } else {
                out.push_str(ryu_js::Buffer::new().format(n));
            }
            Some(())
        }
        ExprIr::String(s) => {
            if has_surrogate_sentinel(s) {
                return None;
            }
            push_quoted_json_string(out, s);
            Some(())
        }
        ExprIr::ObjectLiteral(props) => {
            let nested = extract_plain_json_object_entries(props)?;
            format_const_json_object_into(&nested, depth, out)
        }
        ExprIr::ArrayLiteral(elements) => {
            if elements.len() > MAX_JSON_PLAIN_FIELDS {
                return None;
            }
            out.push('[');
            for (idx, elem) in elements.iter().enumerate() {
                if idx > 0 {
                    out.push(',');
                }
                if is_pure_undefined_literal(elem) {
                    out.push_str("null");
                } else if matches!(elem.expr, ExprIr::ArrayHole) {
                    return None;
                } else {
                    format_const_json_value_into(elem, depth + 1, out)?;
                }
            }
            out.push(']');
            Some(())
        }
        _ => None,
    }
}

fn push_json_key(out: &mut String, key: &str, first: &mut bool) {
    if !*first {
        out.push(',');
    }
    *first = false;
    push_quoted_json_string(out, key);
    out.push(':');
}

/// ECMA-262 25.5.2.2 `QuoteJSONString` for valid UTF-8 strings containing no
/// lone-surrogate sentinel.
fn push_quoted_json_string(out: &mut String, value: &str) {
    out.push('"');
    for ch in value.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\u{0008}' => out.push_str("\\b"),
            '\u{000C}' => out.push_str("\\f"),
            '\u{000A}' => out.push_str("\\n"),
            '\u{000D}' => out.push_str("\\r"),
            '\u{0009}' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => {
                use std::fmt::Write;
                let _ = write!(out, "\\u{:04x}", c as u32);
            }
            c => out.push(c),
        }
    }
    out.push('"');
}

// ============================================================================
// Pass 2b: Constant-Table Lookup SROA (`const prices = { tea: 350, cake: 450 }`)
// ============================================================================

fn apply_constant_table_sroa(statements: &mut [StatementIr], forbidden: &BTreeSet<String>) {
    // 1. Collect all candidate `const table = { k1: lit1, ... }` declarations
    //    across the function (including inside inlined `GuardedInlineCall` bodies).
    let mut decl_counts = BTreeMap::<String, usize>::new();
    let mut candidates = BTreeMap::<String, Vec<(String, TypedExpr)>>::new();
    collect_const_table_candidates_in_stmts(
        statements,
        forbidden,
        &mut decl_counts,
        &mut candidates,
    );
    if candidates.is_empty() {
        return;
    }

    // 2. Verify each candidate is declared once, never read before its
    //    declaration, never mutated, and ONLY used as arg 0 of `Object.hasOwn`
    //    or receiver of `PropertyRead` / `SpecOperation::GetV`.
    let mut eligible = BTreeMap::<String, Vec<(String, TypedExpr)>>::new();
    for (name, entries) in candidates {
        if decl_counts.get(&name).copied().unwrap_or(0) != 1 {
            continue;
        }
        let mut audit = TableUsageAudit::new(&name);
        audit.visit_stmts(statements);
        if audit.saw_decl && !audit.escaped && audit.valid_uses > 0 {
            eligible.insert(name, entries);
        }
    }
    if eligible.is_empty() {
        return;
    }

    // 3. Rewrite declarations to lazy unmaterialized `let name = undefined`
    //    (updating `GuardedInlineCall::local_bindings` accordingly) and rewrite
    //    all `Object.hasOwn` / `PropertyRead` / `GetV` sites to
    //    `ExprIr::ConstantTableLookup`.
    rewrite_const_tables_in_stmts(statements, &eligible);
}

fn extract_const_table_entries(props: &[ObjectPropertyIr]) -> Option<Vec<(String, TypedExpr)>> {
    if props.is_empty() || props.len() > MAX_CONST_TABLE_FIELDS {
        return None;
    }
    let mut seen = BTreeSet::new();
    let mut entries = Vec::with_capacity(props.len());
    for prop in props {
        let ObjectPropertyIr::Data { key, value, .. } = prop else {
            return None;
        };
        if key == "__proto__"
            || is_canonical_array_index(key)
            || has_surrogate_sentinel(key)
            || !seen.insert(key.as_str())
            || !is_pure_primitive_literal(value)
        {
            return None;
        }
        entries.push((key.clone(), value.clone()));
    }
    Some(entries)
}

fn collect_const_table_candidates_in_stmts(
    stmts: &[StatementIr],
    forbidden: &BTreeSet<String>,
    decl_counts: &mut BTreeMap<String, usize>,
    candidates: &mut BTreeMap<String, Vec<(String, TypedExpr)>>,
) {
    for stmt in stmts {
        collect_const_table_candidates_in_stmt(stmt, forbidden, decl_counts, candidates);
    }
}

fn collect_const_table_candidates_in_stmt(
    stmt: &StatementIr,
    forbidden: &BTreeSet<String>,
    decl_counts: &mut BTreeMap<String, usize>,
    candidates: &mut BTreeMap<String, Vec<(String, TypedExpr)>>,
) {
    match stmt {
        StatementIr::Lexical { mode, name, init } => {
            *decl_counts.entry(name.clone()).or_insert(0) += 1;
            if *mode == BindingMode::Const && !forbidden.contains(name) {
                if let ExprIr::ObjectLiteral(props) = &init.expr {
                    if let Some(entries) = extract_const_table_entries(props) {
                        candidates.insert(name.clone(), entries);
                    }
                }
            }
            collect_const_table_candidates_in_expr(init, forbidden, decl_counts, candidates);
        }
        StatementIr::Var(decls) => {
            for d in decls {
                *decl_counts.entry(d.name.clone()).or_insert(0) += 1;
                if let Some(init) = &d.init {
                    collect_const_table_candidates_in_expr(
                        init,
                        forbidden,
                        decl_counts,
                        candidates,
                    );
                }
            }
        }
        StatementIr::Block(b) => {
            collect_const_table_candidates_in_stmts(
                &b.statements,
                forbidden,
                decl_counts,
                candidates,
            );
        }
        StatementIr::ModuleUnitOnce { block: b, .. } => {
            collect_const_table_candidates_in_stmts(
                &b.statements,
                forbidden,
                decl_counts,
                candidates,
            );
        }
        StatementIr::LexicalBlock(stmts)
        | StatementIr::ParameterInitialization {
            statements: stmts, ..
        } => {
            collect_const_table_candidates_in_stmts(stmts, forbidden, decl_counts, candidates);
        }
        StatementIr::If {
            condition,
            then_branch,
            else_branch,
        } => {
            collect_const_table_candidates_in_expr(condition, forbidden, decl_counts, candidates);
            collect_const_table_candidates_in_stmt(then_branch, forbidden, decl_counts, candidates);
            if let Some(eb) = else_branch {
                collect_const_table_candidates_in_stmt(eb, forbidden, decl_counts, candidates);
            }
        }
        StatementIr::While { condition, body } | StatementIr::DoWhile { body, condition } => {
            collect_const_table_candidates_in_expr(condition, forbidden, decl_counts, candidates);
            collect_const_table_candidates_in_stmt(body, forbidden, decl_counts, candidates);
        }
        StatementIr::For {
            init,
            test,
            update,
            body,
            ..
        } => {
            if let Some(init) = init {
                match init {
                    crate::ForInitIr::Lexical { name, init, .. } => {
                        *decl_counts.entry(name.clone()).or_insert(0) += 1;
                        collect_const_table_candidates_in_expr(
                            init,
                            forbidden,
                            decl_counts,
                            candidates,
                        );
                    }
                    crate::ForInitIr::LexicalBlock(bs) => {
                        for b in bs {
                            *decl_counts.entry(b.name.clone()).or_insert(0) += 1;
                            collect_const_table_candidates_in_expr(
                                &b.init,
                                forbidden,
                                decl_counts,
                                candidates,
                            );
                        }
                    }
                    crate::ForInitIr::Var(ds) => {
                        for d in ds {
                            *decl_counts.entry(d.name.clone()).or_insert(0) += 1;
                            if let Some(e) = &d.init {
                                collect_const_table_candidates_in_expr(
                                    e,
                                    forbidden,
                                    decl_counts,
                                    candidates,
                                );
                            }
                        }
                    }
                    crate::ForInitIr::Expression(e) => {
                        collect_const_table_candidates_in_expr(
                            e,
                            forbidden,
                            decl_counts,
                            candidates,
                        );
                    }
                    crate::ForInitIr::Statements(stmts) => {
                        collect_const_table_candidates_in_stmts(
                            stmts,
                            forbidden,
                            decl_counts,
                            candidates,
                        );
                    }
                    _ => {}
                }
            }
            if let Some(t) = test {
                collect_const_table_candidates_in_expr(t, forbidden, decl_counts, candidates);
            }
            if let Some(u) = update {
                collect_const_table_candidates_in_expr(u, forbidden, decl_counts, candidates);
            }
            collect_const_table_candidates_in_stmt(body, forbidden, decl_counts, candidates);
        }
        StatementIr::ForOfIterator { iterable, body, .. } => {
            collect_const_table_candidates_in_expr(iterable, forbidden, decl_counts, candidates);
            collect_const_table_candidates_in_stmt(body, forbidden, decl_counts, candidates);
        }
        StatementIr::ForInArray { target, body, .. }
        | StatementIr::ForInString { target, body, .. }
        | StatementIr::ForInObject { target, body, .. } => {
            collect_const_table_candidates_in_expr(target, forbidden, decl_counts, candidates);
            collect_const_table_candidates_in_stmt(body, forbidden, decl_counts, candidates);
        }
        StatementIr::Switch {
            discriminant,
            lexical_declarations,
            cases,
            ..
        } => {
            collect_const_table_candidates_in_expr(
                discriminant,
                forbidden,
                decl_counts,
                candidates,
            );
            collect_const_table_candidates_in_stmts(
                lexical_declarations,
                forbidden,
                decl_counts,
                candidates,
            );
            for case in cases {
                if let Some(c) = &case.condition {
                    collect_const_table_candidates_in_expr(c, forbidden, decl_counts, candidates);
                }
                collect_const_table_candidates_in_stmts(
                    &case.body.statements,
                    forbidden,
                    decl_counts,
                    candidates,
                );
            }
        }
        StatementIr::Labelled { statement, .. } => {
            collect_const_table_candidates_in_stmt(statement, forbidden, decl_counts, candidates);
        }
        StatementIr::TryCatch {
            try_block,
            catch_block,
            ..
        } => {
            collect_const_table_candidates_in_stmts(
                &try_block.statements,
                forbidden,
                decl_counts,
                candidates,
            );
            collect_const_table_candidates_in_stmts(
                &catch_block.statements,
                forbidden,
                decl_counts,
                candidates,
            );
        }
        StatementIr::TryFinally {
            try_block,
            finally_block,
            ..
        } => {
            collect_const_table_candidates_in_stmts(
                &try_block.statements,
                forbidden,
                decl_counts,
                candidates,
            );
            collect_const_table_candidates_in_stmts(
                &finally_block.statements,
                forbidden,
                decl_counts,
                candidates,
            );
        }
        StatementIr::TryCatchFinally {
            try_block,
            catch_block,
            finally_block,
            ..
        } => {
            collect_const_table_candidates_in_stmts(
                &try_block.statements,
                forbidden,
                decl_counts,
                candidates,
            );
            collect_const_table_candidates_in_stmts(
                &catch_block.statements,
                forbidden,
                decl_counts,
                candidates,
            );
            collect_const_table_candidates_in_stmts(
                &finally_block.statements,
                forbidden,
                decl_counts,
                candidates,
            );
        }
        _ => {
            super::inline::visit_stmt_exprs_ro(stmt, &mut |e| {
                collect_const_table_candidates_in_expr(e, forbidden, decl_counts, candidates);
            });
        }
    }
}

fn collect_const_table_candidates_in_expr(
    expr: &TypedExpr,
    forbidden: &BTreeSet<String>,
    decl_counts: &mut BTreeMap<String, usize>,
    candidates: &mut BTreeMap<String, Vec<(String, TypedExpr)>>,
) {
    if let ExprIr::GuardedInlineCall(inline) = &expr.expr {
        collect_const_table_candidates_in_expr(&inline.callee, forbidden, decl_counts, candidates);
        for p in &inline.parameters {
            collect_const_table_candidates_in_expr(&p.arg, forbidden, decl_counts, candidates);
        }
        collect_const_table_candidates_in_stmts(&inline.body, forbidden, decl_counts, candidates);
        for a in &inline.fallback_args {
            collect_const_table_candidates_in_expr(a, forbidden, decl_counts, candidates);
        }
        return;
    }
    super::inline::visit_expr_children_ro(&expr.expr, &mut |child| {
        collect_const_table_candidates_in_expr(child, forbidden, decl_counts, candidates);
    });
}

struct TableUsageAudit<'a> {
    target: &'a str,
    saw_decl: bool,
    escaped: bool,
    valid_uses: usize,
}

impl<'a> TableUsageAudit<'a> {
    fn new(target: &'a str) -> Self {
        Self {
            target,
            saw_decl: false,
            escaped: false,
            valid_uses: 0,
        }
    }

    fn visit_stmts(&mut self, stmts: &[StatementIr]) {
        for stmt in stmts {
            if self.escaped {
                return;
            }
            self.visit_stmt(stmt);
        }
    }

    fn visit_stmt(&mut self, stmt: &StatementIr) {
        if self.escaped {
            return;
        }
        match stmt {
            StatementIr::Lexical {
                mode: BindingMode::Const,
                name,
                init,
            } if name == self.target => {
                self.visit_expr(init);
                self.saw_decl = true;
            }
            StatementIr::Block(b) => {
                self.visit_stmts(&b.statements);
            }
            StatementIr::ModuleUnitOnce { block: b, .. } => {
                self.visit_stmts(&b.statements);
            }
            StatementIr::LexicalBlock(stmts)
            | StatementIr::ParameterInitialization {
                statements: stmts, ..
            } => {
                self.visit_stmts(stmts);
            }
            StatementIr::If {
                condition,
                then_branch,
                else_branch,
            } => {
                self.visit_expr(condition);
                self.visit_stmt(then_branch);
                if let Some(eb) = else_branch {
                    self.visit_stmt(eb);
                }
            }
            StatementIr::While { condition, body } | StatementIr::DoWhile { body, condition } => {
                self.visit_expr(condition);
                self.visit_stmt(body);
            }
            StatementIr::For {
                init,
                test,
                update,
                body,
                ..
            } => {
                if let Some(init) = init {
                    match init {
                        crate::ForInitIr::Lexical { init, .. } => self.visit_expr(init),
                        crate::ForInitIr::LexicalBlock(bs) => {
                            for b in bs {
                                self.visit_expr(&b.init);
                            }
                        }
                        crate::ForInitIr::Var(ds) => {
                            for d in ds {
                                if let Some(e) = &d.init {
                                    self.visit_expr(e);
                                }
                            }
                        }
                        crate::ForInitIr::Expression(e) => self.visit_expr(e),
                        crate::ForInitIr::Statements(stmts) => self.visit_stmts(stmts),
                        _ => {}
                    }
                }
                if let Some(t) = test {
                    self.visit_expr(t);
                }
                if let Some(u) = update {
                    self.visit_expr(u);
                }
                self.visit_stmt(body);
            }
            StatementIr::ForOfIterator { iterable, body, .. } => {
                self.visit_expr(iterable);
                self.visit_stmt(body);
            }
            StatementIr::ForInArray {
                name, target, body, ..
            }
            | StatementIr::ForInString {
                name, target, body, ..
            }
            | StatementIr::ForInObject {
                name, target, body, ..
            } => {
                if name == self.target {
                    self.escaped = true;
                    return;
                }
                self.visit_expr(target);
                self.visit_stmt(body);
            }
            StatementIr::Switch {
                discriminant,
                lexical_declarations,
                cases,
                ..
            } => {
                self.visit_expr(discriminant);
                self.visit_stmts(lexical_declarations);
                for case in cases {
                    if let Some(c) = &case.condition {
                        self.visit_expr(c);
                    }
                    self.visit_stmts(&case.body.statements);
                }
            }
            StatementIr::Labelled { statement, .. } => self.visit_stmt(statement),
            StatementIr::TryCatch {
                try_block,
                catch_block,
                ..
            } => {
                self.visit_stmts(&try_block.statements);
                self.visit_stmts(&catch_block.statements);
            }
            StatementIr::TryFinally {
                try_block,
                finally_block,
                ..
            } => {
                self.visit_stmts(&try_block.statements);
                self.visit_stmts(&finally_block.statements);
            }
            StatementIr::TryCatchFinally {
                try_block,
                catch_block,
                finally_block,
                ..
            } => {
                self.visit_stmts(&try_block.statements);
                self.visit_stmts(&catch_block.statements);
                self.visit_stmts(&finally_block.statements);
            }
            _ => {
                super::inline::visit_stmt_exprs_ro(stmt, &mut |e| self.visit_expr(e));
            }
        }
    }

    fn visit_expr(&mut self, expr: &TypedExpr) {
        if self.escaped {
            return;
        }
        match &expr.expr {
            ExprIr::Identifier(name)
            | ExprIr::AssignIdentifier { name, .. }
            | ExprIr::UpdateIdentifier { name, .. }
            | ExprIr::CompoundAssignIdentifier { name, .. }
            | ExprIr::DeleteIdentifier { name } => {
                if name == self.target {
                    self.escaped = true;
                    return;
                }
            }
            ExprIr::EnvironmentIdentifier(id) => {
                if id.name == self.target {
                    self.escaped = true;
                    return;
                }
            }
            ExprIr::ConstantTableLookup(lookup) => {
                if lookup.table_binding == self.target {
                    self.escaped = true;
                    return;
                }
            }
            // Valid use 1a: `Object.hasOwn(table, key)` wrapped in `MaterializeBinding`
            ExprIr::MaterializeBinding { name, value, body } => {
                if let Some((callee, receiver, args)) = is_materialized_method_call(
                    name,
                    value,
                    body,
                    OBJECT_NAME,
                    "hasOwn",
                    StandardBuiltinId::ObjectHasOwn,
                ) {
                    if args.len() == 2
                        && matches!(&args[0].expr, ExprIr::Identifier(id) if id == self.target)
                        && !matches!(
                            args[1].expr,
                            ExprIr::SpreadArgument(_) | ExprIr::CapturedArgumentList(_)
                        )
                    {
                        if !self.saw_decl {
                            self.escaped = true;
                            return;
                        }
                        self.valid_uses += 1;
                        self.visit_expr(value);
                        self.visit_expr(callee);
                        self.visit_expr(receiver);
                        self.visit_expr(&args[1]);
                        return;
                    }
                }
            }
            // Valid use 1b: bare `Object.hasOwn(table, key)`
            ExprIr::CallIndirect {
                direct_eval: None,
                callee,
                this_arg: Some(receiver),
                args,
                static_regexp_compilation: None,
            } if args.len() == 2
                && is_object_has_own_call(callee, receiver)
                && matches!(&args[0].expr, ExprIr::Identifier(name) if name == self.target)
                && !matches!(
                    args[1].expr,
                    ExprIr::SpreadArgument(_) | ExprIr::CapturedArgumentList(_)
                ) =>
            {
                if !self.saw_decl {
                    self.escaped = true;
                    return;
                }
                self.valid_uses += 1;
                self.visit_expr(callee);
                self.visit_expr(receiver);
                self.visit_expr(&args[1]);
                return;
            }
            // Valid use 2a: `table[key]` / `table.staticKey` via `PropertyRead`
            ExprIr::PropertyRead { target, key } if matches!(&target.expr, ExprIr::Identifier(name) if name == self.target) =>
            {
                if !self.saw_decl {
                    self.escaped = true;
                    return;
                }
                self.valid_uses += 1;
                match key {
                    PropertyKeyIr::StaticString(_) | PropertyKeyIr::ArrayLength => {}
                    PropertyKeyIr::StringExpr(k) | PropertyKeyIr::ArrayIndex(k) => {
                        self.visit_expr(k);
                    }
                }
                return;
            }
            // Valid use 2b: `table[key]` via `SpecOperation::GetV`
            ExprIr::SpecOperation {
                operation: SpecOperationIr::GetV,
                operands,
            } if operands.len() == 2
                && matches!(&operands[0].expr, ExprIr::Identifier(name) if name == self.target) =>
            {
                if !self.saw_decl {
                    self.escaped = true;
                    return;
                }
                self.valid_uses += 1;
                self.visit_expr(&operands[1]);
                return;
            }
            ExprIr::GuardedInlineCall(inline) => {
                self.visit_expr(&inline.callee);
                for p in &inline.parameters {
                    self.visit_expr(&p.arg);
                }
                self.visit_stmts(&inline.body);
                for a in &inline.fallback_args {
                    self.visit_expr(a);
                }
                return;
            }
            _ => {}
        }
        super::inline::visit_expr_children_ro(&expr.expr, &mut |child| self.visit_expr(child));
    }
}

fn is_object_has_own_call(callee: &TypedExpr, receiver: &TypedExpr) -> bool {
    let Some((target, method_name)) = static_member(callee) else {
        return false;
    };
    if method_name != "hasOwn" || target.expr != receiver.expr {
        return false;
    }
    if callee.function_targets.exact_single_target()
        == Some(&StandardBuiltinId::ObjectHasOwn.function_id())
    {
        return true;
    }
    matches!(
        &target.expr,
        ExprIr::GlobalPropertyRead { name } | ExprIr::GlobalIdentifierRead { name } if name == OBJECT_NAME
    )
}

fn rewrite_const_tables_in_stmts(
    stmts: &mut [StatementIr],
    eligible: &BTreeMap<String, Vec<(String, TypedExpr)>>,
) {
    for stmt in stmts {
        rewrite_const_tables_in_stmt(stmt, eligible);
    }
}

fn rewrite_const_tables_in_stmt(
    stmt: &mut StatementIr,
    eligible: &BTreeMap<String, Vec<(String, TypedExpr)>>,
) {
    match stmt {
        StatementIr::Lexical { mode, name, init } if eligible.contains_key(name) => {
            *mode = BindingMode::Let;
            *init = TypedExpr::undefined();
            return;
        }
        StatementIr::Block(b) => {
            rewrite_const_tables_in_stmts(&mut b.statements, eligible);
            return;
        }
        StatementIr::ModuleUnitOnce { block: b, .. } => {
            rewrite_const_tables_in_stmts(&mut b.statements, eligible);
            return;
        }
        StatementIr::LexicalBlock(stmts)
        | StatementIr::ParameterInitialization {
            statements: stmts, ..
        } => {
            rewrite_const_tables_in_stmts(stmts, eligible);
            return;
        }
        StatementIr::If {
            condition,
            then_branch,
            else_branch,
        } => {
            rewrite_const_tables_in_expr(condition, eligible);
            rewrite_const_tables_in_stmt(then_branch, eligible);
            if let Some(eb) = else_branch {
                rewrite_const_tables_in_stmt(eb, eligible);
            }
            return;
        }
        StatementIr::While { condition, body } | StatementIr::DoWhile { body, condition } => {
            rewrite_const_tables_in_expr(condition, eligible);
            rewrite_const_tables_in_stmt(body, eligible);
            return;
        }
        StatementIr::For {
            init,
            test,
            update,
            body,
            ..
        } => {
            if let Some(init) = init {
                match init {
                    crate::ForInitIr::Lexical { init, .. } => {
                        rewrite_const_tables_in_expr(init, eligible)
                    }
                    crate::ForInitIr::LexicalBlock(bs) => {
                        for b in bs {
                            rewrite_const_tables_in_expr(&mut b.init, eligible);
                        }
                    }
                    crate::ForInitIr::Var(ds) => {
                        for d in ds {
                            if let Some(e) = &mut d.init {
                                rewrite_const_tables_in_expr(e, eligible);
                            }
                        }
                    }
                    crate::ForInitIr::Expression(e) => rewrite_const_tables_in_expr(e, eligible),
                    crate::ForInitIr::Statements(stmts) => {
                        rewrite_const_tables_in_stmts(stmts, eligible)
                    }
                    _ => {}
                }
            }
            if let Some(t) = test {
                rewrite_const_tables_in_expr(t, eligible);
            }
            if let Some(u) = update {
                rewrite_const_tables_in_expr(u, eligible);
            }
            rewrite_const_tables_in_stmt(body, eligible);
            return;
        }
        StatementIr::ForOfIterator { iterable, body, .. } => {
            rewrite_const_tables_in_expr(iterable, eligible);
            rewrite_const_tables_in_stmt(body, eligible);
            return;
        }
        StatementIr::ForInArray { target, body, .. }
        | StatementIr::ForInString { target, body, .. }
        | StatementIr::ForInObject { target, body, .. } => {
            rewrite_const_tables_in_expr(target, eligible);
            rewrite_const_tables_in_stmt(body, eligible);
            return;
        }
        StatementIr::Switch {
            discriminant,
            lexical_declarations,
            cases,
            ..
        } => {
            rewrite_const_tables_in_expr(discriminant, eligible);
            rewrite_const_tables_in_stmts(lexical_declarations, eligible);
            for case in cases {
                if let Some(c) = &mut case.condition {
                    rewrite_const_tables_in_expr(c, eligible);
                }
                rewrite_const_tables_in_stmts(&mut case.body.statements, eligible);
            }
            return;
        }
        StatementIr::Labelled { statement, .. } => {
            rewrite_const_tables_in_stmt(statement, eligible);
            return;
        }
        StatementIr::TryCatch {
            try_block,
            catch_block,
            ..
        } => {
            rewrite_const_tables_in_stmts(&mut try_block.statements, eligible);
            rewrite_const_tables_in_stmts(&mut catch_block.statements, eligible);
            return;
        }
        StatementIr::TryFinally {
            try_block,
            finally_block,
            ..
        } => {
            rewrite_const_tables_in_stmts(&mut try_block.statements, eligible);
            rewrite_const_tables_in_stmts(&mut finally_block.statements, eligible);
            return;
        }
        StatementIr::TryCatchFinally {
            try_block,
            catch_block,
            finally_block,
            ..
        } => {
            rewrite_const_tables_in_stmts(&mut try_block.statements, eligible);
            rewrite_const_tables_in_stmts(&mut catch_block.statements, eligible);
            rewrite_const_tables_in_stmts(&mut finally_block.statements, eligible);
            return;
        }
        _ => {}
    }
    map_stmt_expressions_mut(stmt, &mut |e| rewrite_const_tables_in_expr(e, eligible));
}

fn rewrite_const_tables_in_expr(
    expr: &mut TypedExpr,
    eligible: &BTreeMap<String, Vec<(String, TypedExpr)>>,
) {
    if let ExprIr::GuardedInlineCall(inline) = &mut expr.expr {
        rewrite_const_tables_in_expr(&mut inline.callee, eligible);
        for p in &mut inline.parameters {
            rewrite_const_tables_in_expr(&mut p.arg, eligible);
        }
        for local in &mut inline.local_bindings {
            if eligible.contains_key(&local.name) {
                local.mode = BindingMode::Let;
                local.kind = ValueKind::Dynamic;
            }
        }
        rewrite_const_tables_in_stmts(&mut inline.body, eligible);
        for a in &mut inline.fallback_args {
            rewrite_const_tables_in_expr(a, eligible);
        }
        return;
    }

    map_expr_children_mut(&mut expr.expr, &mut |child| {
        rewrite_const_tables_in_expr(child, eligible);
    });

    // Rewrite `Object.hasOwn(table, key)` wrapped in `MaterializeBinding`.
    if let ExprIr::MaterializeBinding { name, value, body } = &mut expr.expr {
        if let Some((callee, receiver, args)) = is_materialized_method_call(
            name,
            value,
            body,
            OBJECT_NAME,
            "hasOwn",
            StandardBuiltinId::ObjectHasOwn,
        ) {
            if args.len() == 2 {
                if let ExprIr::Identifier(table_name) = &args[0].expr {
                    if let Some(entries) = eligible.get(table_name) {
                        let body_info = body.value_info();
                        **body = TypedExpr::from_info(
                            body_info,
                            ExprIr::ConstantTableLookup(Box::new(ConstantTableLookupIr {
                                table_binding: table_name.clone(),
                                kind: ConstantTableLookupKindIr::HasOwn {
                                    callee: callee.clone(),
                                    object_receiver: receiver.clone(),
                                },
                                key: args[1].clone(),
                                entries: entries.clone(),
                            })),
                        );
                        return;
                    }
                }
            }
        }
    }

    // Rewrite `Object.hasOwn(table, key)` (bare `CallIndirect` form).
    if let ExprIr::CallIndirect {
        direct_eval: None,
        callee,
        this_arg: Some(receiver),
        args,
        static_regexp_compilation: None,
    } = &expr.expr
    {
        if args.len() == 2 && is_object_has_own_call(callee, receiver) {
            if let ExprIr::Identifier(name) = &args[0].expr {
                if let Some(entries) = eligible.get(name) {
                    let info = expr.value_info();
                    *expr = TypedExpr::from_info(
                        info,
                        ExprIr::ConstantTableLookup(Box::new(ConstantTableLookupIr {
                            table_binding: name.clone(),
                            kind: ConstantTableLookupKindIr::HasOwn {
                                callee: (**callee).clone(),
                                object_receiver: (**receiver).clone(),
                            },
                            key: args[1].clone(),
                            entries: entries.clone(),
                        })),
                    );
                    return;
                }
            }
        }
    }

    // Rewrite `table[key]` / `table.staticKey` via `PropertyRead`.
    if let ExprIr::PropertyRead { target, key } = &expr.expr {
        if let ExprIr::Identifier(name) = &target.expr {
            if let Some(entries) = eligible.get(name) {
                let key_expr = match key {
                    PropertyKeyIr::StaticString(s) => {
                        TypedExpr::from_info(string_value_info(), ExprIr::String(s.clone()))
                    }
                    PropertyKeyIr::ArrayLength => {
                        TypedExpr::from_info(string_value_info(), ExprIr::String("length".into()))
                    }
                    PropertyKeyIr::StringExpr(k) | PropertyKeyIr::ArrayIndex(k) => (**k).clone(),
                };
                let info = expr.value_info();
                *expr = TypedExpr::from_info(
                    info,
                    ExprIr::ConstantTableLookup(Box::new(ConstantTableLookupIr {
                        table_binding: name.clone(),
                        kind: ConstantTableLookupKindIr::Get,
                        key: key_expr,
                        entries: entries.clone(),
                    })),
                );
                return;
            }
        }
    }

    // Rewrite `table[key]` via `SpecOperation::GetV`.
    if let ExprIr::SpecOperation {
        operation: SpecOperationIr::GetV,
        operands,
    } = &expr.expr
    {
        if operands.len() == 2 {
            if let ExprIr::Identifier(name) = &operands[0].expr {
                if let Some(entries) = eligible.get(name) {
                    let info = expr.value_info();
                    *expr = TypedExpr::from_info(
                        info,
                        ExprIr::ConstantTableLookup(Box::new(ConstantTableLookupIr {
                            table_binding: name.clone(),
                            kind: ConstantTableLookupKindIr::Get,
                            key: operands[1].clone(),
                            entries: entries.clone(),
                        })),
                    );
                }
            }
        }
    }
}

fn collect_env_binding_names_in_stmts(stmts: &[StatementIr], out: &mut BTreeSet<String>) {
    for stmt in stmts {
        match stmt {
            StatementIr::Block(b) => {
                if let Some(env) = &b.lexical_environment {
                    for binding in &env.bindings {
                        out.insert(binding.name.clone());
                    }
                }
                collect_env_binding_names_in_stmts(&b.statements, out);
            }
            StatementIr::ModuleUnitOnce { block: b, .. } => {
                if let Some(env) = &b.lexical_environment {
                    for binding in &env.bindings {
                        out.insert(binding.name.clone());
                    }
                }
                collect_env_binding_names_in_stmts(&b.statements, out);
            }
            StatementIr::LexicalBlock(stmts)
            | StatementIr::ParameterInitialization {
                statements: stmts, ..
            } => collect_env_binding_names_in_stmts(stmts, out),
            StatementIr::If {
                then_branch,
                else_branch,
                ..
            } => {
                collect_env_binding_names_in_stmts(std::slice::from_ref(then_branch), out);
                if let Some(eb) = else_branch {
                    collect_env_binding_names_in_stmts(std::slice::from_ref(eb), out);
                }
            }
            StatementIr::While { body, .. }
            | StatementIr::DoWhile { body, .. }
            | StatementIr::Labelled {
                statement: body, ..
            } => collect_env_binding_names_in_stmts(std::slice::from_ref(body), out),
            StatementIr::For {
                body,
                lexical_environment,
                ..
            } => {
                if let Some(env) = lexical_environment {
                    for b in &env.bindings {
                        out.insert(b.name.clone());
                    }
                }
                collect_env_binding_names_in_stmts(std::slice::from_ref(body), out);
            }
            StatementIr::ForOfIterator {
                body,
                lexical_environment,
                ..
            }
            | StatementIr::ForInArray {
                body,
                lexical_environment,
                ..
            }
            | StatementIr::ForInString {
                body,
                lexical_environment,
                ..
            }
            | StatementIr::ForInObject {
                body,
                lexical_environment,
                ..
            } => {
                if let Some(env) = lexical_environment {
                    if let Some(e) = &env.tdz_environment {
                        for b in &e.bindings {
                            out.insert(b.name.clone());
                        }
                    }
                    if let Some(e) = &env.iteration_environment {
                        for b in &e.bindings {
                            out.insert(b.name.clone());
                        }
                    }
                }
                collect_env_binding_names_in_stmts(std::slice::from_ref(body), out);
            }
            StatementIr::Switch {
                lexical_environment,
                lexical_declarations,
                cases,
                ..
            } => {
                if let Some(env) = lexical_environment {
                    for b in &env.bindings {
                        out.insert(b.name.clone());
                    }
                }
                collect_env_binding_names_in_stmts(lexical_declarations, out);
                for case in cases {
                    collect_env_binding_names_in_stmts(&case.body.statements, out);
                }
            }
            StatementIr::TryCatch {
                try_block,
                catch_parameter_environment,
                catch_block,
                ..
            } => {
                if let Some(env) = catch_parameter_environment {
                    for b in &env.bindings {
                        out.insert(b.name.clone());
                    }
                }
                collect_env_binding_names_in_stmts(&try_block.statements, out);
                collect_env_binding_names_in_stmts(&catch_block.statements, out);
            }
            StatementIr::TryFinally {
                try_block,
                finally_block,
                ..
            } => {
                collect_env_binding_names_in_stmts(&try_block.statements, out);
                collect_env_binding_names_in_stmts(&finally_block.statements, out);
            }
            StatementIr::TryCatchFinally {
                try_block,
                catch_parameter_environment,
                catch_block,
                finally_block,
                ..
            } => {
                if let Some(env) = catch_parameter_environment {
                    for b in &env.bindings {
                        out.insert(b.name.clone());
                    }
                }
                collect_env_binding_names_in_stmts(&try_block.statements, out);
                collect_env_binding_names_in_stmts(&catch_block.statements, out);
                collect_env_binding_names_in_stmts(&finally_block.statements, out);
            }
            _ => {}
        }
    }
}
