//! Post-lowering IR optimization passes for `scriptw-ir`.
//!
//! Pipeline invoked right after lowering finishes:
//! 1. `capture_licm`: mark immutable & effectively-immutable `CapturedBindingIr`s.
//! 2. `local_record`: split private records before `inline` snapshots callees.
//!    `inline`: generalized small-function & known-callback inlining
//!    (`ExprIr::GuardedInlineCall`) with multi-round fixpoint and safe
//!    dead-closure / env-demotion when `direct == true`.
//! 3. `const_fold` (early): propagate read-only primitive `GuardedInlineCall`
//!    parameters, fold pure constants, and reassociate proven-string concats.
//! 4. `json_sroa`: fuse `JSON.stringify({ ... })` into
//!    `ExprIr::JsonStringifyPlainObject` (with exact ECMA-262 `const_json`) and
//!    scalar-replace non-escaping constant lookup tables into
//!    `ExprIr::ConstantTableLookup`.
//! 5. `const_fold` (late): clean up constants exposed after SROA.
//! 6. `capture_licm` refresh & `BuiltinEntryRoleIr` partner synchronization.

mod capture_licm;
mod const_fold;
mod inline;
mod json_sroa;
mod local_record;

#[cfg(test)]
mod tests;

use std::collections::BTreeMap;
use std::sync::Arc;

use scriptw_front::{ParseGoal, JS_STRING_SURROGATE_SENTINEL};

use crate::{
    ArrayAccumulationElementIr, ArrayDestructuringElementIr, ArrayDestructuringPatternIr, BlockIr,
    BuiltinEntryRoleIr, ConstantTableLookupKindIr, DestructuringPropertyKeyIr,
    DestructuringTargetIr, ExprIr, ForInitIr, FunctionId, FunctionIr, FunctionTargetKnowledge,
    KindSet, ObjectDestructuringPatternIr, ObjectPropertyIr, OptionalChainOperationIr,
    PreparedScriptOutcome, ProgramIr, PropertyKeyIr, ScriptIr, SpecOperationIr, StatementIr,
    TypedExpr, ValueInfo, ValueKind,
};

/// Restore non-direct `ExprIr::GuardedInlineCall` sites back to their original
/// `ExprIr::CallIndirect` expressions so size-sensitive self-contained builds
/// avoid duplicating large callee bodies across multiple callers.
pub fn strip_non_direct_guarded_inlines(script: &mut ScriptIr) {
    fn rewrite_expr(expr: &mut TypedExpr) {
        if let ExprIr::GuardedInlineCall(inline) = &mut expr.expr {
            if !inline.direct && !matches!(inline.callee.expr, ExprIr::Undefined) {
                let ExprIr::GuardedInlineCall(inline) =
                    std::mem::replace(&mut expr.expr, ExprIr::Undefined)
                else {
                    unreachable!();
                };
                expr.expr = ExprIr::CallIndirect {
                    direct_eval: None,
                    callee: Box::new(inline.callee),
                    this_arg: None,
                    args: inline.fallback_args,
                    static_regexp_compilation: None,
                };
            }
        }
        map_expr_children_mut(&mut expr.expr, &mut rewrite_expr);
    }
    for_each_script_body_mut(script, |block| {
        for stmt in &mut block.statements {
            map_stmt_expressions_mut(stmt, &mut rewrite_expr);
        }
    });
    for function in &mut script.functions {
        for param in &mut function.params {
            if let Some(default_init) = &mut param.default_init {
                rewrite_expr(default_init);
            }
        }
        for stmt in &mut function.body.statements {
            map_stmt_expressions_mut(stmt, &mut rewrite_expr);
        }
    }
}

pub(crate) fn optimize_program(program: &mut ProgramIr) {
    if !program.is_wasm_supported() {
        return;
    }
    let is_module = program.goal == ParseGoal::Module;
    if let Some(script) = &mut program.script {
        optimize_script(script, is_module);
    }
}

pub(crate) fn optimize_script(script: &mut ScriptIr, is_module: bool) {
    capture_licm::mark_immutable_captures(script);
    for function in &mut script.functions {
        local_record::replace(function);
    }
    inline::inline_small_functions(script, is_module);
    const_fold::fold_constants(script);
    json_sroa::optimize_json_and_constant_tables(script);
    const_fold::fold_constants(script);
    capture_licm::mark_immutable_captures(script);
    sync_builtin_entry_partners(&mut script.functions);
}

/// Keeps `BuiltinEntryRoleIr::{Guarded, Fallback}` partner `Arc<FunctionIr>`
/// snapshots synchronized with the optimized function bodies in `functions`.
fn sync_builtin_entry_partners(functions: &mut [FunctionIr]) {
    let has_pairs = functions.iter().any(|f| f.builtin_entry.is_some());
    if !has_pairs {
        return;
    }
    let snapshots: BTreeMap<FunctionId, Arc<FunctionIr>> = functions
        .iter()
        .filter(|f| f.builtin_entry.is_some())
        .map(|f| {
            let mut copy = f.clone();
            copy.builtin_entry = None;
            (f.id.clone(), Arc::new(copy))
        })
        .collect();
    for function in functions.iter_mut() {
        match &mut function.builtin_entry {
            Some(BuiltinEntryRoleIr::Guarded { fallback, .. }) => {
                if let Some(updated) = snapshots.get(&fallback.id) {
                    *fallback = Arc::clone(updated);
                }
            }
            Some(BuiltinEntryRoleIr::Fallback { guarded }) => {
                if let Some(updated) = snapshots.get(&guarded.id) {
                    *guarded = Arc::clone(updated);
                }
            }
            None => {}
        }
    }
}

/// Matches a static string member lookup (`target.name` or `GetV(target, "name")`),
/// mirroring AOT's `planning::static_member`.
pub(super) fn static_member(callee: &TypedExpr) -> Option<(&TypedExpr, &str)> {
    match &callee.expr {
        ExprIr::PropertyRead {
            target,
            key: PropertyKeyIr::StaticString(name),
        } => Some((target, name)),
        ExprIr::SpecOperation {
            operation: SpecOperationIr::GetV,
            operands,
        } => {
            let [target, key] = operands.as_slice() else {
                return None;
            };
            let ExprIr::String(name) = &key.expr else {
                return None;
            };
            Some((target, name))
        }
        _ => None,
    }
}

impl FunctionIr {
    /// Offers static member reads to layout selection. The optimizer's
    /// visitor may skip opaque regions, so absence is never an escape proof.
    pub fn visit_static_member_reads(&self, mut visit: impl FnMut(&TypedExpr, &str)) {
        fn scan(expr: &TypedExpr, visit: &mut impl FnMut(&TypedExpr, &str)) {
            if let Some((base, name)) = static_member(expr) {
                visit(base, name);
            }
            inline::visit_expr_children_ro(&expr.expr, &mut |child| scan(child, visit));
        }
        for stmt in &self.body.statements {
            inline::visit_stmt_exprs_ro(stmt, &mut |expr| scan(expr, &mut visit));
        }
    }
}

/// ECMA-262 6.1.7: whether `key` is a canonical array index (`0..=2^32 - 2`).
pub(super) fn is_canonical_array_index(key: &str) -> bool {
    if key.is_empty()
        || !key.bytes().all(|b| b.is_ascii_digit())
        || (key.len() > 1 && key.starts_with('0'))
    {
        return false;
    }
    key.parse::<u32>().is_ok_and(|n| n < u32::MAX)
}

pub(super) fn has_surrogate_sentinel(value: &str) -> bool {
    value.contains(JS_STRING_SURROGATE_SENTINEL)
}

pub(super) fn is_pure_undefined_literal(expr: &TypedExpr) -> bool {
    match &expr.expr {
        ExprIr::Undefined => true,
        // `globalThis.undefined` is non-writable and non-configurable (ECMA-262 19.1.4).
        ExprIr::GlobalPropertyRead { name } if name == "undefined" => {
            expr.kind == ValueKind::Undefined
        }
        _ => false,
    }
}

/// Pure, side-effect-free primitive literal suitable for duplication or constant
/// folding (excludes strings carrying surrogate sentinels or longer than 64 bytes).
pub(super) fn is_pure_primitive_literal(expr: &TypedExpr) -> bool {
    if is_pure_undefined_literal(expr) {
        return true;
    }
    match &expr.expr {
        ExprIr::Null | ExprIr::Boolean(_) | ExprIr::Number(_) => true,
        ExprIr::String(s) => s.len() <= 64 && !has_surrogate_sentinel(s),
        _ => false,
    }
}

/// Exact ECMAScript `Number::toString(value, 10)` using `ryu_js`.
pub(super) fn js_number_to_string(value: f64) -> String {
    if value.is_nan() {
        "NaN".to_string()
    } else if value == f64::INFINITY {
        "Infinity".to_string()
    } else if value == f64::NEG_INFINITY {
        "-Infinity".to_string()
    } else if value == 0.0 {
        "0".to_string()
    } else {
        ryu_js::Buffer::new().format(value).to_string()
    }
}

/// Converts a pure primitive literal to its exact ECMAScript `ToString` value
/// when lossless (no lone-surrogate sentinel).
pub(super) fn pure_primitive_to_js_string(expr: &TypedExpr) -> Option<String> {
    if is_pure_undefined_literal(expr) {
        return Some("undefined".to_string());
    }
    match &expr.expr {
        ExprIr::String(s) => (!has_surrogate_sentinel(s)).then(|| s.clone()),
        ExprIr::Number(bits) => Some(js_number_to_string(f64::from_bits(*bits))),
        ExprIr::Boolean(true) => Some("true".to_string()),
        ExprIr::Boolean(false) => Some("false".to_string()),
        ExprIr::Null => Some("null".to_string()),
        _ => None,
    }
}

pub(super) fn string_value_info() -> ValueInfo {
    ValueInfo {
        kind: ValueKind::String,
        possible_kinds: KindSet::from_kind(ValueKind::String),
        heap_shape: None,
        function_targets: FunctionTargetKnowledge::none(),
    }
}

pub(super) fn merge_value_infos(a: ValueInfo, b: ValueInfo) -> ValueInfo {
    let possible_kinds = a.possible_kinds.union(b.possible_kinds);
    let kind = possible_kinds.as_value_kind();
    let heap_shape = if a.heap_shape == b.heap_shape {
        a.heap_shape
    } else {
        None
    };
    let function_targets = a.function_targets.join(b.function_targets);
    ValueInfo {
        kind,
        possible_kinds,
        heap_shape,
        function_targets,
    }
}

pub(super) fn for_each_script_body(script: &ScriptIr, mut visit: impl FnMut(&BlockIr)) {
    visit(&script.body);
    if let Some(prelude) = &script.module_prelude {
        visit(&prelude.body);
    }
    if let Some(entry) = &script.script_entry_after_prelude {
        visit(&entry.unit().body);
    }
    for prepared in &script.prepared_scripts {
        if let PreparedScriptOutcome::Executable(unit) = &prepared.outcome {
            visit(&unit.body);
        }
    }
}

pub(super) fn for_each_script_body_mut(script: &mut ScriptIr, mut visit: impl FnMut(&mut BlockIr)) {
    visit(&mut script.body);
    if let Some(prelude) = &mut script.module_prelude {
        visit(&mut prelude.body);
    }
    for prepared in &mut script.prepared_scripts {
        if let PreparedScriptOutcome::Executable(unit) = &mut prepared.outcome {
            visit(&mut unit.body);
        }
    }
}

/// Visits direct child `TypedExpr`s inside a `StatementIr` (and recurses into
/// nested statements) using mutable callbacks. Opaque resumable/generator plan
/// wrappers are intentionally untouched because optimizer rewrites target
/// ordinary synchronous code.
pub(super) fn map_stmt_expressions_mut(
    statement: &mut StatementIr,
    on_expr: &mut impl FnMut(&mut TypedExpr),
) {
    match statement {
        StatementIr::Empty
        | StatementIr::ModuleImportBinding(_)
        | StatementIr::AnnexBFunctionCopy { .. }
        | StatementIr::AsyncModuleInstantiation
        | StatementIr::Debugger
        | StatementIr::Break { .. }
        | StatementIr::Continue { .. }
        | StatementIr::ResumableClassDefinition(_)
        | StatementIr::OrdinaryGeneratorLoop(_)
        | StatementIr::AsyncGeneratorLoop(_)
        | StatementIr::OrdinaryGeneratorIf(_)
        | StatementIr::AsyncGeneratorIf(_)
        | StatementIr::OrdinaryGeneratorSwitch(_)
        | StatementIr::AsyncGeneratorSwitch(_)
        | StatementIr::OrdinaryGeneratorArrayDestructuring(_)
        | StatementIr::AsyncGeneratorArrayDestructuring(_)
        | StatementIr::AsyncFunctionArrayDestructuring(_)
        | StatementIr::OrdinaryGeneratorWith(_)
        | StatementIr::AsyncGeneratorWith(_)
        | StatementIr::AsyncFunctionWith(_)
        | StatementIr::AsyncGeneratorForIn(_)
        | StatementIr::AsyncGeneratorForOf(_)
        | StatementIr::AsyncGeneratorResourceScope(_)
        | StatementIr::AsyncGeneratorResourceRegistration(_)
        | StatementIr::ArrayDestructuringOperation(_)
        | StatementIr::AsyncFunctionWhile(_)
        | StatementIr::AsyncFunctionSwitch(_)
        | StatementIr::AsyncFunctionForOfIterator { .. }
        | StatementIr::GeneratorForOfIterator { .. }
        | StatementIr::EmptyStatementCompletion(_)
        | StatementIr::AsyncDisposableScope { .. } => {}
        StatementIr::Block(block) => {
            for stmt in &mut block.statements {
                map_stmt_expressions_mut(stmt, on_expr);
            }
        }
        StatementIr::ModuleUnitOnce { block, .. } => {
            for stmt in &mut block.statements {
                map_stmt_expressions_mut(stmt, on_expr);
            }
        }
        StatementIr::Lexical { init, .. } => on_expr(init),
        StatementIr::LexicalBlock(stmts)
        | StatementIr::ParameterInitialization {
            statements: stmts, ..
        } => {
            for stmt in stmts {
                map_stmt_expressions_mut(stmt, on_expr);
            }
        }
        StatementIr::SyncDisposableScope { body, .. } => {
            for stmt in &mut body.statements {
                map_stmt_expressions_mut(stmt, on_expr);
            }
        }
        StatementIr::Var(decls) => {
            for decl in decls {
                if let Some(init) = &mut decl.init {
                    on_expr(init);
                }
            }
        }
        StatementIr::DeclarationEvaluation(expr)
        | StatementIr::Expression(expr)
        | StatementIr::Throw(expr)
        | StatementIr::Return(expr) => on_expr(expr),
        StatementIr::GeneratorYield { value, .. } | StatementIr::AsyncAwait { value, .. } => {
            on_expr(value);
        }
        StatementIr::GeneratorLoop {
            init,
            test,
            update,
            before_suspension,
            suspension_statement,
            after_suspension,
            ..
        } => {
            if let Some(init) = init {
                map_for_init_expressions_mut(init, on_expr);
            }
            if let Some(test) = test {
                on_expr(test);
            }
            if let Some(update) = update {
                on_expr(update);
            }
            for stmt in before_suspension {
                map_stmt_expressions_mut(stmt, on_expr);
            }
            map_stmt_expressions_mut(suspension_statement, on_expr);
            for stmt in after_suspension {
                map_stmt_expressions_mut(stmt, on_expr);
            }
        }
        StatementIr::GeneratorIf {
            condition,
            then_before_yield,
            then_yield_statement,
            then_after_yield,
            else_before_yield,
            else_yield_statement,
            else_after_yield,
            ..
        } => {
            on_expr(condition);
            for stmt in then_before_yield {
                map_stmt_expressions_mut(stmt, on_expr);
            }
            if let Some(stmt) = then_yield_statement {
                map_stmt_expressions_mut(stmt, on_expr);
            }
            for stmt in then_after_yield {
                map_stmt_expressions_mut(stmt, on_expr);
            }
            for stmt in else_before_yield {
                map_stmt_expressions_mut(stmt, on_expr);
            }
            if let Some(stmt) = else_yield_statement {
                map_stmt_expressions_mut(stmt, on_expr);
            }
            for stmt in else_after_yield {
                map_stmt_expressions_mut(stmt, on_expr);
            }
        }
        StatementIr::If {
            condition,
            then_branch,
            else_branch,
        }
        | StatementIr::AsyncFunctionIf {
            condition,
            then_branch,
            else_branch,
            ..
        } => {
            on_expr(condition);
            map_stmt_expressions_mut(then_branch, on_expr);
            if let Some(else_branch) = else_branch {
                map_stmt_expressions_mut(else_branch, on_expr);
            }
        }
        StatementIr::While { condition, body } | StatementIr::DoWhile { body, condition } => {
            on_expr(condition);
            map_stmt_expressions_mut(body, on_expr);
        }
        StatementIr::For {
            init,
            test,
            update,
            body,
            ..
        } => {
            if let Some(init) = init {
                map_for_init_expressions_mut(init, on_expr);
            }
            if let Some(test) = test {
                on_expr(test);
            }
            if let Some(update) = update {
                on_expr(update);
            }
            map_stmt_expressions_mut(body, on_expr);
        }
        StatementIr::ForOfIterator { iterable, body, .. } => {
            on_expr(iterable);
            map_stmt_expressions_mut(body, on_expr);
        }
        StatementIr::ForInArray { target, body, .. }
        | StatementIr::ForInString { target, body, .. }
        | StatementIr::ForInObject { target, body, .. } => {
            on_expr(target);
            map_stmt_expressions_mut(body, on_expr);
        }
        StatementIr::Switch {
            discriminant,
            lexical_declarations,
            cases,
            ..
        } => {
            on_expr(discriminant);
            for decl in lexical_declarations {
                map_stmt_expressions_mut(decl, on_expr);
            }
            for case in cases {
                if let Some(condition) = &mut case.condition {
                    on_expr(condition);
                }
                for stmt in &mut case.body.statements {
                    map_stmt_expressions_mut(stmt, on_expr);
                }
            }
        }
        StatementIr::Labelled { statement, .. } => {
            map_stmt_expressions_mut(statement, on_expr);
        }
        StatementIr::TryCatch {
            try_block,
            catch_block,
            ..
        } => {
            for stmt in &mut try_block.statements {
                map_stmt_expressions_mut(stmt, on_expr);
            }
            for stmt in &mut catch_block.statements {
                map_stmt_expressions_mut(stmt, on_expr);
            }
        }
        StatementIr::TryFinally {
            try_block,
            finally_block,
            ..
        } => {
            for stmt in &mut try_block.statements {
                map_stmt_expressions_mut(stmt, on_expr);
            }
            for stmt in &mut finally_block.statements {
                map_stmt_expressions_mut(stmt, on_expr);
            }
        }
        StatementIr::TryCatchFinally {
            try_block,
            catch_block,
            finally_block,
            ..
        } => {
            for stmt in &mut try_block.statements {
                map_stmt_expressions_mut(stmt, on_expr);
            }
            for stmt in &mut catch_block.statements {
                map_stmt_expressions_mut(stmt, on_expr);
            }
            for stmt in &mut finally_block.statements {
                map_stmt_expressions_mut(stmt, on_expr);
            }
        }
    }
}

fn map_for_init_expressions_mut(init: &mut ForInitIr, on_expr: &mut impl FnMut(&mut TypedExpr)) {
    match init {
        ForInitIr::Lexical { init, .. } => on_expr(init),
        ForInitIr::LexicalBlock(bindings) => {
            for b in bindings {
                on_expr(&mut b.init);
            }
        }
        ForInitIr::Var(decls) => {
            for d in decls {
                if let Some(init) = &mut d.init {
                    on_expr(init);
                }
            }
        }
        ForInitIr::Expression(expr) => on_expr(expr),
        ForInitIr::Statements(stmts) => {
            for stmt in stmts {
                map_stmt_expressions_mut(stmt, on_expr);
            }
        }
        ForInitIr::SyncDisposable(_) | ForInitIr::AsyncDisposable(_) => {}
    }
}

pub(super) fn map_property_key_mut(
    key: &mut PropertyKeyIr,
    on_expr: &mut impl FnMut(&mut TypedExpr),
) {
    match key {
        PropertyKeyIr::StaticString(_) | PropertyKeyIr::ArrayLength => {}
        PropertyKeyIr::StringExpr(expr) | PropertyKeyIr::ArrayIndex(expr) => on_expr(expr),
    }
}

pub(super) fn map_destructuring_target_mut(
    target: &mut DestructuringTargetIr,
    on_expr: &mut impl FnMut(&mut TypedExpr),
) {
    match target {
        DestructuringTargetIr::AssignmentProperty { target, key, .. } => {
            on_expr(target);
            if let DestructuringPropertyKeyIr::Computed(expr) = key {
                on_expr(expr);
            }
        }
        DestructuringTargetIr::AssignmentPrivate { target, .. } => on_expr(target),
        DestructuringTargetIr::AssignmentSuper { capture, put, .. } => {
            on_expr(capture);
            on_expr(put);
        }
        DestructuringTargetIr::NestedArray(pattern) => {
            map_array_pattern_mut(pattern, on_expr);
        }
        DestructuringTargetIr::NestedObject(pattern) => {
            map_object_pattern_mut(pattern, on_expr);
        }
        DestructuringTargetIr::ResolvedVarBinding { .. }
        | DestructuringTargetIr::Binding { .. }
        | DestructuringTargetIr::AssignmentIdentifier(_) => {}
    }
}

pub(super) fn map_array_pattern_mut(
    pattern: &mut ArrayDestructuringPatternIr,
    on_expr: &mut impl FnMut(&mut TypedExpr),
) {
    for element in &mut pattern.elements {
        match element {
            ArrayDestructuringElementIr::Elision => {}
            ArrayDestructuringElementIr::Target { target, default } => {
                map_destructuring_target_mut(target, on_expr);
                if let Some(default) = default {
                    on_expr(default);
                }
            }
            ArrayDestructuringElementIr::Rest { target } => {
                map_destructuring_target_mut(target, on_expr);
            }
        }
    }
}

pub(super) fn map_object_pattern_mut(
    pattern: &mut ObjectDestructuringPatternIr,
    on_expr: &mut impl FnMut(&mut TypedExpr),
) {
    for prop in &mut pattern.properties {
        if let DestructuringPropertyKeyIr::Computed(expr) = &mut prop.key {
            on_expr(expr);
        }
        map_destructuring_target_mut(&mut prop.target, on_expr);
        if let Some(default) = &mut prop.default {
            on_expr(default);
        }
    }
    if let Some(rest) = &mut pattern.rest {
        map_destructuring_target_mut(rest, on_expr);
    }
}

/// Visits direct child `TypedExpr`s of an `ExprIr` (and nested statements inside
/// `GuardedInlineCall`).
pub(super) fn map_expr_children_mut(expr: &mut ExprIr, on_expr: &mut impl FnMut(&mut TypedExpr)) {
    match expr {
        ExprIr::Undefined
        | ExprIr::ArrayHole
        | ExprIr::Null
        | ExprIr::Boolean(_)
        | ExprIr::Number(_)
        | ExprIr::BigInt(_)
        | ExprIr::WellKnownSymbol(_)
        | ExprIr::String(_)
        | ExprIr::RegExpLiteral { .. }
        | ExprIr::FunctionValue(_)
        | ExprIr::ClassFieldNamedFunctionValue { .. }
        | ExprIr::ImportMeta { .. }
        | ExprIr::ModuleExecutionGraph(_)
        | ExprIr::ModuleBindingRead(_)
        | ExprIr::JsonModuleValue(_)
        | ExprIr::BytesModuleValue(_)
        | ExprIr::ModuleEvaluate(_)
        | ExprIr::DeferredModuleEvaluate(_)
        | ExprIr::ModuleHasAsyncDependencies(_)
        | ExprIr::ModuleDeferredImportEvaluate(_)
        | ExprIr::This
        | ExprIr::ExecutionGlobalObject
        | ExprIr::Arguments
        | ExprIr::Identifier(_)
        | ExprIr::GlobalPropertyRead { .. }
        | ExprIr::GlobalIdentifierRead { .. }
        | ExprIr::UpdateIdentifier { .. }
        | ExprIr::DeleteIdentifier { .. }
        | ExprIr::DeleteGlobalProperty { .. }
        | ExprIr::NewTarget
        | ExprIr::TypeOfUnresolvedIdentifier { .. }
        | ExprIr::TemplateObject(_)
        | ExprIr::RuntimeThrow { .. }
        | ExprIr::SuperNewTarget
        | ExprIr::SuperConstructor
        | ExprIr::ForeignCall(_)
        | ExprIr::EnvironmentIdentifier(_)
        | ExprIr::ObjectPropertyDefinition(_)
        | ExprIr::ObjectDestructuringOperation(_)
        | ExprIr::DeleteOptionalPropertyChain(_)
        | ExprIr::OrdinaryPropertyLogicalAssignment(_)
        | ExprIr::OrdinaryPropertyGetCapture(_)
        | ExprIr::CapturedOrdinaryPropertyWrite(_)
        | ExprIr::OrdinaryPropertyNumericUpdate(_)
        | ExprIr::OrdinaryPropertyEagerCompoundAssignment(_)
        | ExprIr::CaptureArgumentList(_)
        | ExprIr::CaptureOptionalCallReference(_)
        | ExprIr::CapturedArgumentList(_)
        | ExprIr::PreparedSuperConstruct(_)
        | ExprIr::SuperPropertyMutation(_)
        | ExprIr::ModuleEntryEvaluation(_) => {}
        ExprIr::Symbol { description } => {
            if let Some(desc) = description {
                on_expr(desc);
            }
        }
        ExprIr::DynamicImport {
            specifier, options, ..
        } => {
            on_expr(specifier);
            if let Some(options) = options {
                on_expr(options);
            }
        }
        ExprIr::ModuleNamespace { exports, .. } => on_expr(exports),
        ExprIr::ModuleNamespacePublish { namespace, .. } => on_expr(namespace),
        ExprIr::ObjectLiteral(props) => {
            for prop in props {
                match prop {
                    ObjectPropertyIr::PrototypeSetter { value }
                    | ObjectPropertyIr::Spread { source: value }
                    | ObjectPropertyIr::Data { value, .. }
                    | ObjectPropertyIr::NonEnumerableData { value, .. } => on_expr(value),
                    ObjectPropertyIr::ComputedData { key, value, .. } => {
                        on_expr(key);
                        on_expr(value);
                    }
                    ObjectPropertyIr::ComputedMethod { key, .. }
                    | ObjectPropertyIr::ComputedGetter { key, .. }
                    | ObjectPropertyIr::ComputedSetter { key, .. } => on_expr(key),
                    ObjectPropertyIr::Method { .. }
                    | ObjectPropertyIr::Getter { .. }
                    | ObjectPropertyIr::Setter { .. } => {}
                }
            }
        }
        ExprIr::ArrayLiteral(elements) => {
            for element in elements {
                on_expr(element);
            }
        }
        ExprIr::ArrayAccumulation(_) => {
            // Elements live behind private getters; keep intact.
        }
        ExprIr::AssignIdentifier { value, .. }
        | ExprIr::GlobalPropertyWrite { value, .. }
        | ExprIr::CompoundAssignIdentifier { value, .. }
        | ExprIr::UnaryPlus { expr: value }
        | ExprIr::UnaryMinusNumeric { expr: value }
        | ExprIr::UnaryBitwiseNumeric { expr: value, .. }
        | ExprIr::Void { expr: value }
        | ExprIr::DeleteValue { expr: value }
        | ExprIr::TypeOf { expr: value }
        | ExprIr::LogicalNot { expr: value }
        | ExprIr::StringFromCharCode { code: value }
        | ExprIr::PrivateRead { target: value, .. }
        | ExprIr::PrivateIn { rhs: value, .. } => on_expr(value),
        ExprIr::PropertyRead { target, key } | ExprIr::DeleteProperty { target, key, .. } => {
            on_expr(target);
            map_property_key_mut(key, on_expr);
        }
        ExprIr::OptionalPropertyChain { target, chain } => {
            on_expr(target);
            for op in chain {
                match op {
                    OptionalChainOperationIr::Property { key, .. } => {
                        map_property_key_mut(key, on_expr);
                    }
                    OptionalChainOperationIr::PrivateProperty { .. } => {}
                    OptionalChainOperationIr::Call { args, .. } => {
                        for arg in args {
                            on_expr(arg);
                        }
                    }
                }
            }
        }
        ExprIr::PropertyWrite {
            target, key, value, ..
        } => {
            on_expr(target);
            map_property_key_mut(key, on_expr);
            on_expr(value);
        }
        ExprIr::OrdinaryPropertyAssignment(assignment) => {
            assignment.map_expressions_mut(on_expr);
        }
        ExprIr::SpecOperation { operands, .. } => {
            for operand in operands {
                on_expr(operand);
            }
        }
        ExprIr::BinaryNumber { lhs, rhs, .. }
        | ExprIr::CoerciveAdd { lhs, rhs }
        | ExprIr::CoerciveBinaryNumber { lhs, rhs, .. }
        | ExprIr::BitwiseNumeric { lhs, rhs, .. }
        | ExprIr::StringConcat { lhs, rhs }
        | ExprIr::CompareNumber { lhs, rhs, .. }
        | ExprIr::CompareValue { lhs, rhs, .. }
        | ExprIr::StrictEquality { lhs, rhs, .. }
        | ExprIr::LooseEquality { lhs, rhs, .. }
        | ExprIr::LogicalShortCircuit { lhs, rhs, .. }
        | ExprIr::Comma { lhs, rhs }
        | ExprIr::AssertSameValue {
            actual: lhs,
            expected: rhs,
            ..
        }
        | ExprIr::PrivateWrite {
            target: lhs,
            value: rhs,
            ..
        }
        | ExprIr::InstanceOf { lhs, rhs }
        | ExprIr::In { lhs, rhs } => {
            on_expr(lhs);
            on_expr(rhs);
        }
        ExprIr::Conditional {
            condition,
            then_expr,
            else_expr,
        } => {
            on_expr(condition);
            on_expr(then_expr);
            on_expr(else_expr);
        }
        ExprIr::MaterializeBinding { value, body, .. } => {
            on_expr(value);
            on_expr(body);
        }
        ExprIr::ArrayDestructure { value, pattern, .. } => {
            on_expr(value);
            map_array_pattern_mut(pattern, on_expr);
        }
        ExprIr::ObjectDestructure { value, pattern } => {
            on_expr(value);
            map_object_pattern_mut(pattern, on_expr);
        }
        ExprIr::CallNamed { args, .. } | ExprIr::SuperConstruct { args } => {
            for arg in args {
                on_expr(arg);
            }
        }
        ExprIr::SpreadArgument(spread) => on_expr(&mut spread.value),
        ExprIr::CallIndirect {
            callee,
            this_arg,
            args,
            ..
        } => {
            on_expr(callee);
            if let Some(this_arg) = this_arg {
                on_expr(this_arg);
            }
            for arg in args {
                on_expr(arg);
            }
        }
        ExprIr::Construct { callee, args, .. } => {
            on_expr(callee);
            for arg in args {
                on_expr(arg);
            }
        }
        ExprIr::ClassDefinition(class) => {
            if let Some(heritage) = &mut class.heritage {
                on_expr(heritage);
            }
        }
        ExprIr::CallMethod {
            receiver,
            key,
            args,
        } => {
            on_expr(receiver);
            map_property_key_mut(key, on_expr);
            for arg in args {
                on_expr(arg);
            }
        }
        ExprIr::SuperPropertyRead { key, receiver } => {
            map_property_key_mut(key, on_expr);
            on_expr(receiver);
        }
        ExprIr::SuperPropertyWrite {
            key,
            receiver,
            value,
            ..
        } => {
            map_property_key_mut(key, on_expr);
            on_expr(receiver);
            on_expr(value);
        }
        ExprIr::GuardedInlineCall(inline) => {
            on_expr(&mut inline.callee);
            for param in &mut inline.parameters {
                on_expr(&mut param.arg);
            }
            for stmt in &mut inline.body {
                map_stmt_expressions_mut(stmt, on_expr);
            }
            for arg in &mut inline.fallback_args {
                on_expr(arg);
            }
        }
        ExprIr::JsonStringifyPlainObject(json) => {
            on_expr(&mut json.callee);
            on_expr(&mut json.json_receiver);
            for (_, value) in &mut json.entries {
                on_expr(value);
            }
        }
        ExprIr::ConstantTableLookup(lookup) => {
            if let ConstantTableLookupKindIr::HasOwn {
                callee,
                object_receiver,
            } = &mut lookup.kind
            {
                on_expr(callee);
                on_expr(object_receiver);
            }
            on_expr(&mut lookup.key);
            for (_, value) in &mut lookup.entries {
                on_expr(value);
            }
        }
    }
}

/// Checks whether a `TypedExpr` contains any identifier reference (read or
/// write) matching `name`.
#[allow(dead_code)]
pub(super) fn array_accumulation_has_expr(
    elements: &[ArrayAccumulationElementIr],
    pred: &mut impl FnMut(&TypedExpr) -> bool,
) -> bool {
    elements.iter().any(|el| match el {
        ArrayAccumulationElementIr::Elision => false,
        ArrayAccumulationElementIr::Value(v) => pred(v),
        ArrayAccumulationElementIr::Spread(s) => pred(&s.value),
    })
}
