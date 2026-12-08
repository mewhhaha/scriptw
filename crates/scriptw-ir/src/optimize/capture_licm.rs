//! Pass 3: Immutable & effectively-immutable capture marking (`immutable_before_use`).
//!
//! Marks `CapturedBindingIr::immutable_before_use = true` iff:
//! 1. Neither the capturing function nor any environment owning the captured
//!    storage is eval-visible (`!eval_visible`).
//! 2. `capture.initialization == CapturedBindingInitializationIr::BeforeAnyReference`.
//! 3. Either `capture.mode == BindingMode::Const`, OR whole-program write and
//!    initialization analysis proves the binding is initialized at most once
//!    before any closure can read it and has zero subsequent writes anywhere in
//!    the program (e.g. `let`/`var`/parameter bindings in `global-bound-deep.js`).

use std::collections::BTreeSet;

use crate::{
    AnnexBFunctionCopyTargetIr, ArrayAccumulationElementIr, ArrayDestructuringElementIr,
    ArrayDestructuringPatternIr, AsyncResumeModeIr, BindingMode, BlockIr,
    CapturedBindingInitializationIr, ConstantTableLookupKindIr, DestructuringPropertyKeyIr,
    DestructuringTargetIr, EnvironmentIdentifierOperationIr, ExprIr, ForInOfEnvironmentIr,
    ForInitIr, ForLexicalEnvironmentIr, ForOfIteratorHeadIr, FunctionIr, GeneratorResumeModeIr,
    LexicalEnvironmentIr, ObjectDestructuringPatternIr, ObjectPropertyIr, OptionalChainOperationIr,
    PropertyKeyIr, ResumableLoopIterationEnvironmentIr, ScriptIr, StatementIr, TypedExpr,
};

use super::for_each_script_body;

pub(super) fn mark_immutable_captures(script: &mut ScriptIr) {
    let any_captures = script
        .functions
        .iter()
        .any(|function| !function.captured_bindings.is_empty());
    if !any_captures {
        return;
    }

    let any_lexical_arguments_capture = script
        .functions
        .iter()
        .any(|function| function.captures_lexical_arguments);

    let mut eval_visible_names = BTreeSet::new();
    let mut written_captured_names = BTreeSet::new();
    let mut unsafe_init_names = BTreeSet::new();

    // Script-level environments.
    if script.eval_environment.is_some() || !script.prepared_scripts.is_empty() {
        for binding in &script.owned_env_bindings {
            eval_visible_names.insert(binding.name.clone());
        }
    }
    let mut script_env_names: BTreeSet<String> = script
        .owned_env_bindings
        .iter()
        .map(|b| b.name.clone())
        .collect();
    for_each_script_body(script, |body| {
        collect_block_env_names(body, &mut script_env_names, &mut eval_visible_names);
    });
    for_each_script_body(script, |body| {
        let mut scanner = WriteScanner::new(&script_env_names, &mut written_captured_names);
        scanner.visit_block(body);
    });

    // Function-level environments & write scans.
    for function in &script.functions {
        if function.eval_environment.is_some() {
            for binding in &function.owned_env_bindings {
                eval_visible_names.insert(binding.name.clone());
            }
            for capture in &function.captured_bindings {
                eval_visible_names.insert(capture.name.clone());
            }
        }

        let mut fn_env_names = BTreeSet::new();
        for binding in &function.owned_env_bindings {
            fn_env_names.insert(binding.name.clone());
        }
        for capture in &function.captured_bindings {
            fn_env_names.insert(capture.name.clone());
        }
        collect_block_env_names(&function.body, &mut fn_env_names, &mut eval_visible_names);

        let mut scanner = WriteScanner::new(&fn_env_names, &mut written_captured_names);
        for param in &function.params {
            if let Some(default_init) = &param.default_init {
                scanner.visit_expr(default_init);
            }
        }
        scanner.visit_block(&function.body);
        let uses_arguments = scanner.saw_arguments;

        // Sloppy mapped `arguments[i] = ...` can mutate a formal parameter cell
        // without naming the parameter directly.
        if !function.strict && (uses_arguments || any_lexical_arguments_capture) {
            for param in &function.params {
                for bound in param.bound_names() {
                    if function.owned_env_bindings.iter().any(|b| b.name == *bound) {
                        written_captured_names.insert(bound.clone());
                    }
                }
            }
        }

        // Verify that any `var` / `let` initialization of an owned env binding
        // runs at most once, outside loops/branches, and before any closure can
        // execute or observe the uninitialized/hoisted value.
        if !function.owned_env_bindings.is_empty() {
            let owned_names: BTreeSet<String> = function
                .owned_env_bindings
                .iter()
                .map(|b| b.name.clone())
                .collect();
            check_owned_binding_initializations(function, &owned_names, &mut unsafe_init_names);
        }
    }

    for function in &mut script.functions {
        let fn_eval_visible = function.eval_environment.is_some();
        for capture in &mut function.captured_bindings {
            let is_eval_visible = fn_eval_visible || eval_visible_names.contains(&capture.name);
            capture.immutable_before_use = !is_eval_visible
                && capture.initialization == CapturedBindingInitializationIr::BeforeAnyReference
                && (capture.mode == BindingMode::Const
                    || (!written_captured_names.contains(&capture.name)
                        && !unsafe_init_names.contains(&capture.name)));
        }
    }
}

/// Checks every owned environment binding of `function` to ensure that any
/// `StatementIr::Var` (with `init.is_some()`) or `StatementIr::Lexical`
/// initializer for it runs at most once at top-level of `function.body` before
/// any statement that can call user code or escape a closure.
fn check_owned_binding_initializations(
    function: &FunctionIr,
    owned_names: &BTreeSet<String>,
    unsafe_init_names: &mut BTreeSet<String>,
) {
    let mut init_counts = std::collections::BTreeMap::<String, usize>::new();
    let mut saw_effectful_or_escape = false;

    for statement in &function.body.statements {
        match statement {
            StatementIr::Empty => {}
            StatementIr::Var(decls) => {
                for decl in decls {
                    if let Some(init) = &decl.init {
                        let is_owned = owned_names.contains(&decl.name);
                        if is_owned {
                            let count = init_counts.entry(decl.name.clone()).or_insert(0);
                            *count += 1;
                            if *count > 1 || saw_effectful_or_escape {
                                unsafe_init_names.insert(decl.name.clone());
                            }
                        }
                        if !is_pure_leading_init_expr(init) {
                            saw_effectful_or_escape = true;
                        }
                    }
                }
            }
            StatementIr::Lexical { mode, name, init } => {
                let is_owned = owned_names.contains(name);
                if is_owned && *mode != BindingMode::Const {
                    let count = init_counts.entry(name.clone()).or_insert(0);
                    *count += 1;
                    if *count > 1 {
                        unsafe_init_names.insert(name.clone());
                    }
                }
                if !is_pure_leading_init_expr(init) {
                    saw_effectful_or_escape = true;
                }
            }
            other => {
                // Any nested `Var` or `Lexical` initialization inside a nested
                // block/branch/loop for an owned binding is unsafe to treat as
                // single-write-before-use.
                collect_nested_var_or_let_inits(other, owned_names, unsafe_init_names);
                if !is_pure_leading_statement(other) {
                    saw_effectful_or_escape = true;
                }
            }
        }
    }
}

fn is_pure_leading_statement(statement: &StatementIr) -> bool {
    match statement {
        StatementIr::Empty => true,
        StatementIr::Expression(expr) | StatementIr::DeclarationEvaluation(expr) => {
            is_pure_leading_init_expr(expr)
        }
        _ => false,
    }
}

/// Returns true if evaluating `expr` cannot invoke any closure in the current
/// scope (nor escape one into user code that could call back into this scope).
fn is_pure_leading_init_expr(expr: &TypedExpr) -> bool {
    match &expr.expr {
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
        | ExprIr::This
        | ExprIr::NewTarget
        | ExprIr::Identifier(_) => true,
        ExprIr::ArrayLiteral(elements) => elements.iter().all(is_pure_leading_init_expr),
        ExprIr::ObjectLiteral(props) => props.iter().all(|prop| match prop {
            ObjectPropertyIr::Data { value, .. }
            | ObjectPropertyIr::NonEnumerableData { value, .. } => is_pure_leading_init_expr(value),
            _ => false,
        }),
        ExprIr::UnaryPlus { expr }
        | ExprIr::UnaryMinusNumeric { expr }
        | ExprIr::UnaryBitwiseNumeric { expr, .. }
        | ExprIr::LogicalNot { expr }
        | ExprIr::Void { expr }
        | ExprIr::TypeOf { expr } => is_pure_leading_init_expr(expr),
        ExprIr::BinaryNumber { lhs, rhs, .. }
        | ExprIr::BitwiseNumeric { lhs, rhs, .. }
        | ExprIr::StringConcat { lhs, rhs }
        | ExprIr::CompareNumber { lhs, rhs, .. }
        | ExprIr::StrictEquality { lhs, rhs, .. }
        | ExprIr::LogicalShortCircuit { lhs, rhs, .. }
        | ExprIr::Comma { lhs, rhs } => {
            is_pure_leading_init_expr(lhs) && is_pure_leading_init_expr(rhs)
        }
        ExprIr::Conditional {
            condition,
            then_expr,
            else_expr,
        } => {
            is_pure_leading_init_expr(condition)
                && is_pure_leading_init_expr(then_expr)
                && is_pure_leading_init_expr(else_expr)
        }
        _ => false,
    }
}

fn collect_nested_var_or_let_inits(
    statement: &StatementIr,
    owned_names: &BTreeSet<String>,
    unsafe_init_names: &mut BTreeSet<String>,
) {
    match statement {
        StatementIr::Var(decls) => {
            for decl in decls {
                if decl.init.is_some() && owned_names.contains(&decl.name) {
                    unsafe_init_names.insert(decl.name.clone());
                }
            }
        }
        StatementIr::Lexical { mode, name, .. } => {
            if *mode != BindingMode::Const && owned_names.contains(name) {
                unsafe_init_names.insert(name.clone());
            }
        }
        StatementIr::Block(block) => {
            for stmt in &block.statements {
                collect_nested_var_or_let_inits(stmt, owned_names, unsafe_init_names);
            }
        }
        StatementIr::ModuleUnitOnce { block, .. } => {
            for stmt in &block.statements {
                collect_nested_var_or_let_inits(stmt, owned_names, unsafe_init_names);
            }
        }
        StatementIr::LexicalBlock(stmts)
        | StatementIr::ParameterInitialization {
            statements: stmts, ..
        } => {
            for stmt in stmts {
                collect_nested_var_or_let_inits(stmt, owned_names, unsafe_init_names);
            }
        }
        StatementIr::If {
            then_branch,
            else_branch,
            ..
        }
        | StatementIr::AsyncFunctionIf {
            then_branch,
            else_branch,
            ..
        } => {
            collect_nested_var_or_let_inits(then_branch, owned_names, unsafe_init_names);
            if let Some(else_branch) = else_branch {
                collect_nested_var_or_let_inits(else_branch, owned_names, unsafe_init_names);
            }
        }
        StatementIr::While { body, .. }
        | StatementIr::DoWhile { body, .. }
        | StatementIr::ForOfIterator { body, .. }
        | StatementIr::ForInArray { body, .. }
        | StatementIr::ForInString { body, .. }
        | StatementIr::ForInObject { body, .. }
        | StatementIr::Labelled {
            statement: body, ..
        } => collect_nested_var_or_let_inits(body, owned_names, unsafe_init_names),
        StatementIr::For { init, body, .. } => {
            if let Some(init) = init {
                collect_for_init_var_inits(init, owned_names, unsafe_init_names);
            }
            collect_nested_var_or_let_inits(body, owned_names, unsafe_init_names);
        }
        StatementIr::Switch {
            lexical_declarations,
            cases,
            ..
        } => {
            for decl in lexical_declarations {
                collect_nested_var_or_let_inits(decl, owned_names, unsafe_init_names);
            }
            for case in cases {
                for stmt in &case.body.statements {
                    collect_nested_var_or_let_inits(stmt, owned_names, unsafe_init_names);
                }
            }
        }
        StatementIr::TryCatch {
            try_block,
            catch_block,
            ..
        } => {
            for stmt in try_block
                .statements
                .iter()
                .chain(catch_block.statements.iter())
            {
                collect_nested_var_or_let_inits(stmt, owned_names, unsafe_init_names);
            }
        }
        StatementIr::TryFinally {
            try_block,
            finally_block,
            ..
        } => {
            for stmt in try_block
                .statements
                .iter()
                .chain(finally_block.statements.iter())
            {
                collect_nested_var_or_let_inits(stmt, owned_names, unsafe_init_names);
            }
        }
        StatementIr::TryCatchFinally {
            try_block,
            catch_block,
            finally_block,
            ..
        } => {
            for stmt in try_block
                .statements
                .iter()
                .chain(catch_block.statements.iter())
                .chain(finally_block.statements.iter())
            {
                collect_nested_var_or_let_inits(stmt, owned_names, unsafe_init_names);
            }
        }
        StatementIr::SyncDisposableScope { body, .. }
        | StatementIr::AsyncDisposableScope { body, .. } => {
            for stmt in &body.statements {
                collect_nested_var_or_let_inits(stmt, owned_names, unsafe_init_names);
            }
        }
        StatementIr::EmptyStatementCompletion(item) => {
            collect_nested_var_or_let_inits(item.statement(), owned_names, unsafe_init_names);
        }
        StatementIr::GeneratorLoop {
            init,
            before_suspension,
            suspension_statement,
            after_suspension,
            ..
        } => {
            if let Some(init) = init {
                collect_for_init_var_inits(init, owned_names, unsafe_init_names);
            }
            for stmt in before_suspension
                .iter()
                .chain(std::iter::once(suspension_statement.as_ref()))
                .chain(after_suspension.iter())
            {
                collect_nested_var_or_let_inits(stmt, owned_names, unsafe_init_names);
            }
        }
        StatementIr::GeneratorIf {
            then_before_yield,
            then_yield_statement,
            then_after_yield,
            else_before_yield,
            else_yield_statement,
            else_after_yield,
            ..
        } => {
            for stmt in then_before_yield
                .iter()
                .chain(then_yield_statement.as_deref())
                .chain(then_after_yield.iter())
                .chain(else_before_yield.iter())
                .chain(else_yield_statement.as_deref())
                .chain(else_after_yield.iter())
            {
                collect_nested_var_or_let_inits(stmt, owned_names, unsafe_init_names);
            }
        }
        StatementIr::OrdinaryGeneratorLoop(plan) => {
            for region in plan.regions() {
                for stmt in &region.block().statements {
                    collect_nested_var_or_let_inits(stmt, owned_names, unsafe_init_names);
                }
            }
        }
        StatementIr::AsyncGeneratorLoop(plan) => {
            for region in plan.regions() {
                for stmt in &region.block().statements {
                    collect_nested_var_or_let_inits(stmt, owned_names, unsafe_init_names);
                }
            }
        }
        StatementIr::OrdinaryGeneratorIf(plan) => {
            for stmt in plan
                .then_branch()
                .block()
                .statements
                .iter()
                .chain(plan.else_branch().block().statements.iter())
            {
                collect_nested_var_or_let_inits(stmt, owned_names, unsafe_init_names);
            }
        }
        StatementIr::AsyncGeneratorIf(plan) => {
            for stmt in plan
                .condition()
                .region()
                .block()
                .statements
                .iter()
                .chain(plan.then_branch().block().statements.iter())
                .chain(plan.else_branch().block().statements.iter())
            {
                collect_nested_var_or_let_inits(stmt, owned_names, unsafe_init_names);
            }
        }
        StatementIr::OrdinaryGeneratorSwitch(plan) => {
            for stmt in plan.lexical_declarations() {
                collect_nested_var_or_let_inits(stmt, owned_names, unsafe_init_names);
            }
            for case in plan.cases() {
                for stmt in &case.body().block().statements {
                    collect_nested_var_or_let_inits(stmt, owned_names, unsafe_init_names);
                }
            }
        }
        StatementIr::AsyncGeneratorSwitch(plan) => {
            for stmt in plan.lexical_declarations() {
                collect_nested_var_or_let_inits(stmt, owned_names, unsafe_init_names);
            }
            for case in plan.cases() {
                for stmt in &case.body().block().statements {
                    collect_nested_var_or_let_inits(stmt, owned_names, unsafe_init_names);
                }
            }
        }
        StatementIr::OrdinaryGeneratorArrayDestructuring(plan) => {
            for stmt in &plan.body().block().statements {
                collect_nested_var_or_let_inits(stmt, owned_names, unsafe_init_names);
            }
        }
        StatementIr::AsyncGeneratorArrayDestructuring(plan) => {
            for stmt in &plan.body().block().statements {
                collect_nested_var_or_let_inits(stmt, owned_names, unsafe_init_names);
            }
        }
        StatementIr::AsyncFunctionArrayDestructuring(plan) => {
            for stmt in &plan.body().statements {
                collect_nested_var_or_let_inits(stmt, owned_names, unsafe_init_names);
            }
        }
        StatementIr::OrdinaryGeneratorWith(plan) => {
            for stmt in &plan.body().block().statements {
                collect_nested_var_or_let_inits(stmt, owned_names, unsafe_init_names);
            }
        }
        StatementIr::AsyncGeneratorWith(plan) => {
            for stmt in &plan.body().block().statements {
                collect_nested_var_or_let_inits(stmt, owned_names, unsafe_init_names);
            }
        }
        StatementIr::AsyncFunctionWith(plan) => {
            for stmt in &plan.body().statements {
                collect_nested_var_or_let_inits(stmt, owned_names, unsafe_init_names);
            }
        }
        StatementIr::AsyncGeneratorForIn(plan) => {
            for stmt in plan
                .initialization()
                .statements
                .iter()
                .chain(plan.body().block().statements.iter())
            {
                collect_nested_var_or_let_inits(stmt, owned_names, unsafe_init_names);
            }
        }
        StatementIr::AsyncGeneratorForOf(plan) => {
            for stmt in plan
                .initialization()
                .block()
                .statements
                .iter()
                .chain(plan.body().block().statements.iter())
            {
                collect_nested_var_or_let_inits(stmt, owned_names, unsafe_init_names);
            }
        }
        StatementIr::AsyncGeneratorResourceScope(plan) => {
            for stmt in &plan.body().block().statements {
                collect_nested_var_or_let_inits(stmt, owned_names, unsafe_init_names);
            }
        }
        StatementIr::AsyncFunctionWhile(plan) => {
            for stmt in plan.condition_prefix() {
                collect_nested_var_or_let_inits(stmt, owned_names, unsafe_init_names);
            }
            collect_nested_var_or_let_inits(plan.body(), owned_names, unsafe_init_names);
        }
        StatementIr::AsyncFunctionSwitch(plan) => {
            for stmt in plan.lexical_declarations() {
                collect_nested_var_or_let_inits(stmt, owned_names, unsafe_init_names);
            }
            for case in plan.cases() {
                for stmt in case.condition_prefix() {
                    collect_nested_var_or_let_inits(stmt, owned_names, unsafe_init_names);
                }
                for stmt in &case.body().statements {
                    collect_nested_var_or_let_inits(stmt, owned_names, unsafe_init_names);
                }
            }
        }
        StatementIr::AsyncFunctionForOfIterator { plan, .. } => {
            for stmt in plan.body().statements() {
                collect_nested_var_or_let_inits(stmt, owned_names, unsafe_init_names);
            }
        }
        StatementIr::GeneratorForOfIterator { plan, .. } => {
            for stmt in plan.body().statements() {
                collect_nested_var_or_let_inits(stmt, owned_names, unsafe_init_names);
            }
        }
        StatementIr::ResumableClassDefinition(plan) => {
            for stmt in plan.prefixes().flat_map(|p| p.statements()) {
                collect_nested_var_or_let_inits(stmt, owned_names, unsafe_init_names);
            }
        }
        StatementIr::Empty
        | StatementIr::ModuleImportBinding(_)
        | StatementIr::AnnexBFunctionCopy { .. }
        | StatementIr::DeclarationEvaluation(_)
        | StatementIr::Expression(_)
        | StatementIr::GeneratorYield { .. }
        | StatementIr::AsyncModuleInstantiation
        | StatementIr::AsyncAwait { .. }
        | StatementIr::AsyncGeneratorResourceRegistration(_)
        | StatementIr::ArrayDestructuringOperation(_)
        | StatementIr::Debugger
        | StatementIr::Throw(_)
        | StatementIr::Return(_)
        | StatementIr::Break { .. }
        | StatementIr::Continue { .. } => {}
    }
}

fn collect_for_init_var_inits(
    init: &ForInitIr,
    owned_names: &BTreeSet<String>,
    unsafe_init_names: &mut BTreeSet<String>,
) {
    match init {
        ForInitIr::Var(decls) => {
            for decl in decls {
                if decl.init.is_some() && owned_names.contains(&decl.name) {
                    unsafe_init_names.insert(decl.name.clone());
                }
            }
        }
        ForInitIr::Lexical { mode, name, .. } => {
            if *mode != BindingMode::Const && owned_names.contains(name) {
                unsafe_init_names.insert(name.clone());
            }
        }
        ForInitIr::LexicalBlock(bindings) => {
            for b in bindings {
                if b.mode != BindingMode::Const && owned_names.contains(&b.name) {
                    unsafe_init_names.insert(b.name.clone());
                }
            }
        }
        ForInitIr::Statements(stmts) => {
            for stmt in stmts {
                collect_nested_var_or_let_inits(stmt, owned_names, unsafe_init_names);
            }
        }
        ForInitIr::Expression(_) | ForInitIr::SyncDisposable(_) | ForInitIr::AsyncDisposable(_) => {
        }
    }
}

fn record_lexical_env(
    env: Option<&LexicalEnvironmentIr>,
    env_names: &mut BTreeSet<String>,
    eval_visible_names: &mut BTreeSet<String>,
) {
    if let Some(env) = env {
        for binding in &env.bindings {
            env_names.insert(binding.name.clone());
            if env.eval_environment.is_some() {
                eval_visible_names.insert(binding.name.clone());
            }
        }
    }
}

fn record_for_lexical_env(
    env: Option<&ForLexicalEnvironmentIr>,
    env_names: &mut BTreeSet<String>,
    eval_visible_names: &mut BTreeSet<String>,
) {
    if let Some(env) = env {
        for binding in &env.bindings {
            env_names.insert(binding.name.clone());
            if env.eval_environment.is_some() {
                eval_visible_names.insert(binding.name.clone());
            }
        }
    }
}

fn record_for_in_of_env(
    env: Option<&ForInOfEnvironmentIr>,
    env_names: &mut BTreeSet<String>,
    eval_visible_names: &mut BTreeSet<String>,
) {
    if let Some(env) = env {
        record_lexical_env(env.tdz_environment.as_ref(), env_names, eval_visible_names);
        record_lexical_env(
            env.iteration_environment.as_ref(),
            env_names,
            eval_visible_names,
        );
    }
}

fn record_iteration_env(
    env: &ResumableLoopIterationEnvironmentIr,
    env_names: &mut BTreeSet<String>,
    eval_visible_names: &mut BTreeSet<String>,
) {
    if let ResumableLoopIterationEnvironmentIr::FreshPerIteration(env) = env {
        record_lexical_env(Some(env), env_names, eval_visible_names);
    }
}

fn collect_block_env_names(
    block: &BlockIr,
    env_names: &mut BTreeSet<String>,
    eval_visible_names: &mut BTreeSet<String>,
) {
    record_lexical_env(
        block.lexical_environment.as_ref(),
        env_names,
        eval_visible_names,
    );
    for stmt in &block.statements {
        collect_stmt_env_names(stmt, env_names, eval_visible_names);
    }
}

fn collect_stmt_env_names(
    statement: &StatementIr,
    env_names: &mut BTreeSet<String>,
    eval_visible_names: &mut BTreeSet<String>,
) {
    match statement {
        StatementIr::Block(block) => {
            collect_block_env_names(block, env_names, eval_visible_names);
        }
        StatementIr::ModuleUnitOnce { block, .. } => {
            collect_block_env_names(block, env_names, eval_visible_names);
        }
        StatementIr::LexicalBlock(stmts)
        | StatementIr::ParameterInitialization {
            statements: stmts, ..
        } => {
            for stmt in stmts {
                collect_stmt_env_names(stmt, env_names, eval_visible_names);
            }
        }
        StatementIr::If {
            then_branch,
            else_branch,
            ..
        }
        | StatementIr::AsyncFunctionIf {
            then_branch,
            else_branch,
            ..
        } => {
            collect_stmt_env_names(then_branch, env_names, eval_visible_names);
            if let Some(else_branch) = else_branch {
                collect_stmt_env_names(else_branch, env_names, eval_visible_names);
            }
        }
        StatementIr::While { body, .. }
        | StatementIr::DoWhile { body, .. }
        | StatementIr::Labelled {
            statement: body, ..
        } => collect_stmt_env_names(body, env_names, eval_visible_names),
        StatementIr::For {
            body,
            lexical_environment,
            ..
        } => {
            record_for_lexical_env(lexical_environment.as_ref(), env_names, eval_visible_names);
            collect_stmt_env_names(body, env_names, eval_visible_names);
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
            record_for_in_of_env(lexical_environment.as_ref(), env_names, eval_visible_names);
            collect_stmt_env_names(body, env_names, eval_visible_names);
        }
        StatementIr::Switch {
            lexical_environment,
            lexical_declarations,
            cases,
            ..
        } => {
            record_lexical_env(lexical_environment.as_ref(), env_names, eval_visible_names);
            for decl in lexical_declarations {
                collect_stmt_env_names(decl, env_names, eval_visible_names);
            }
            for case in cases {
                collect_block_env_names(&case.body, env_names, eval_visible_names);
            }
        }
        StatementIr::TryCatch {
            try_block,
            catch_parameter_environment,
            catch_block,
            ..
        } => {
            record_lexical_env(
                catch_parameter_environment.as_ref(),
                env_names,
                eval_visible_names,
            );
            collect_block_env_names(try_block, env_names, eval_visible_names);
            collect_block_env_names(catch_block, env_names, eval_visible_names);
        }
        StatementIr::TryFinally {
            try_block,
            finally_block,
            ..
        } => {
            collect_block_env_names(try_block, env_names, eval_visible_names);
            collect_block_env_names(finally_block, env_names, eval_visible_names);
        }
        StatementIr::TryCatchFinally {
            try_block,
            catch_parameter_environment,
            catch_block,
            finally_block,
            ..
        } => {
            record_lexical_env(
                catch_parameter_environment.as_ref(),
                env_names,
                eval_visible_names,
            );
            collect_block_env_names(try_block, env_names, eval_visible_names);
            collect_block_env_names(catch_block, env_names, eval_visible_names);
            collect_block_env_names(finally_block, env_names, eval_visible_names);
        }
        StatementIr::SyncDisposableScope { body, .. }
        | StatementIr::AsyncDisposableScope { body, .. } => {
            collect_block_env_names(body, env_names, eval_visible_names);
        }
        StatementIr::EmptyStatementCompletion(item) => {
            collect_stmt_env_names(item.statement(), env_names, eval_visible_names);
        }
        StatementIr::GeneratorLoop {
            iteration_environment,
            before_suspension,
            suspension_statement,
            after_suspension,
            ..
        } => {
            record_iteration_env(iteration_environment, env_names, eval_visible_names);
            for stmt in before_suspension
                .iter()
                .chain(std::iter::once(suspension_statement.as_ref()))
                .chain(after_suspension.iter())
            {
                collect_stmt_env_names(stmt, env_names, eval_visible_names);
            }
        }
        StatementIr::GeneratorIf {
            then_before_yield,
            then_yield_statement,
            then_after_yield,
            else_before_yield,
            else_yield_statement,
            else_after_yield,
            ..
        } => {
            for stmt in then_before_yield
                .iter()
                .chain(then_yield_statement.as_deref())
                .chain(then_after_yield.iter())
                .chain(else_before_yield.iter())
                .chain(else_yield_statement.as_deref())
                .chain(else_after_yield.iter())
            {
                collect_stmt_env_names(stmt, env_names, eval_visible_names);
            }
        }
        StatementIr::OrdinaryGeneratorLoop(plan) => {
            record_for_lexical_env(plan.lexical_environment(), env_names, eval_visible_names);
            for region in plan.regions() {
                collect_block_env_names(region.block(), env_names, eval_visible_names);
            }
        }
        StatementIr::AsyncGeneratorLoop(plan) => {
            record_for_lexical_env(plan.lexical_environment(), env_names, eval_visible_names);
            for region in plan.regions() {
                collect_block_env_names(region.block(), env_names, eval_visible_names);
            }
        }
        StatementIr::OrdinaryGeneratorIf(plan) => {
            collect_block_env_names(plan.then_branch().block(), env_names, eval_visible_names);
            collect_block_env_names(plan.else_branch().block(), env_names, eval_visible_names);
        }
        StatementIr::AsyncGeneratorIf(plan) => {
            collect_block_env_names(
                plan.condition().region().block(),
                env_names,
                eval_visible_names,
            );
            collect_block_env_names(plan.then_branch().block(), env_names, eval_visible_names);
            collect_block_env_names(plan.else_branch().block(), env_names, eval_visible_names);
        }
        StatementIr::OrdinaryGeneratorSwitch(plan) => {
            record_lexical_env(plan.lexical_environment(), env_names, eval_visible_names);
            for stmt in plan.lexical_declarations() {
                collect_stmt_env_names(stmt, env_names, eval_visible_names);
            }
            for case in plan.cases() {
                collect_block_env_names(case.body().block(), env_names, eval_visible_names);
            }
        }
        StatementIr::AsyncGeneratorSwitch(plan) => {
            record_lexical_env(plan.lexical_environment(), env_names, eval_visible_names);
            for stmt in plan.lexical_declarations() {
                collect_stmt_env_names(stmt, env_names, eval_visible_names);
            }
            for case in plan.cases() {
                collect_block_env_names(case.body().block(), env_names, eval_visible_names);
            }
        }
        StatementIr::OrdinaryGeneratorArrayDestructuring(plan) => {
            collect_block_env_names(plan.body().block(), env_names, eval_visible_names);
        }
        StatementIr::AsyncGeneratorArrayDestructuring(plan) => {
            collect_block_env_names(plan.body().block(), env_names, eval_visible_names);
        }
        StatementIr::AsyncFunctionArrayDestructuring(plan) => {
            collect_block_env_names(plan.body(), env_names, eval_visible_names);
        }
        StatementIr::OrdinaryGeneratorWith(plan) => {
            record_lexical_env(
                Some(plan.lexical_environment()),
                env_names,
                eval_visible_names,
            );
            collect_block_env_names(plan.body().block(), env_names, eval_visible_names);
        }
        StatementIr::AsyncGeneratorWith(plan) => {
            record_lexical_env(
                Some(plan.lexical_environment()),
                env_names,
                eval_visible_names,
            );
            collect_block_env_names(plan.body().block(), env_names, eval_visible_names);
        }
        StatementIr::AsyncFunctionWith(plan) => {
            record_lexical_env(
                Some(plan.lexical_environment()),
                env_names,
                eval_visible_names,
            );
            collect_block_env_names(plan.body(), env_names, eval_visible_names);
        }
        StatementIr::AsyncGeneratorForIn(plan) => {
            record_for_in_of_env(plan.lexical_environment(), env_names, eval_visible_names);
            collect_block_env_names(plan.initialization(), env_names, eval_visible_names);
            collect_block_env_names(plan.body().block(), env_names, eval_visible_names);
        }
        StatementIr::AsyncGeneratorForOf(plan) => {
            record_for_in_of_env(plan.lexical_environment(), env_names, eval_visible_names);
            collect_block_env_names(plan.initialization().block(), env_names, eval_visible_names);
            collect_block_env_names(plan.body().block(), env_names, eval_visible_names);
        }
        StatementIr::AsyncGeneratorResourceScope(plan) => {
            collect_block_env_names(plan.body().block(), env_names, eval_visible_names);
        }
        StatementIr::AsyncFunctionWhile(plan) => {
            for stmt in plan.condition_prefix() {
                collect_stmt_env_names(stmt, env_names, eval_visible_names);
            }
            collect_stmt_env_names(plan.body(), env_names, eval_visible_names);
        }
        StatementIr::AsyncFunctionSwitch(plan) => {
            for stmt in plan.lexical_declarations() {
                collect_stmt_env_names(stmt, env_names, eval_visible_names);
            }
            for case in plan.cases() {
                for stmt in case.condition_prefix() {
                    collect_stmt_env_names(stmt, env_names, eval_visible_names);
                }
                collect_block_env_names(case.body(), env_names, eval_visible_names);
            }
        }
        StatementIr::AsyncFunctionForOfIterator { plan, .. } => {
            record_for_in_of_env(plan.head_environment(), env_names, eval_visible_names);
            record_iteration_env(plan.iteration_environment(), env_names, eval_visible_names);
            for stmt in plan.body().statements() {
                collect_stmt_env_names(stmt, env_names, eval_visible_names);
            }
        }
        StatementIr::GeneratorForOfIterator { plan, .. } => {
            record_for_in_of_env(plan.head_environment(), env_names, eval_visible_names);
            record_iteration_env(plan.iteration_environment(), env_names, eval_visible_names);
            for stmt in plan.body().statements() {
                collect_stmt_env_names(stmt, env_names, eval_visible_names);
            }
        }
        StatementIr::ResumableClassDefinition(plan) => {
            for stmt in plan.prefixes().flat_map(|p| p.statements()) {
                collect_stmt_env_names(stmt, env_names, eval_visible_names);
            }
        }
        StatementIr::Empty
        | StatementIr::ModuleImportBinding(_)
        | StatementIr::Lexical { .. }
        | StatementIr::AnnexBFunctionCopy { .. }
        | StatementIr::Var(_)
        | StatementIr::DeclarationEvaluation(_)
        | StatementIr::Expression(_)
        | StatementIr::GeneratorYield { .. }
        | StatementIr::AsyncModuleInstantiation
        | StatementIr::AsyncAwait { .. }
        | StatementIr::AsyncGeneratorResourceRegistration(_)
        | StatementIr::ArrayDestructuringOperation(_)
        | StatementIr::Debugger
        | StatementIr::Throw(_)
        | StatementIr::Return(_)
        | StatementIr::Break { .. }
        | StatementIr::Continue { .. } => {}
    }
}

struct WriteScanner<'a> {
    env_names: &'a BTreeSet<String>,
    written: &'a mut BTreeSet<String>,
    saw_arguments: bool,
}

impl<'a> WriteScanner<'a> {
    fn new(env_names: &'a BTreeSet<String>, written: &'a mut BTreeSet<String>) -> Self {
        Self {
            env_names,
            written,
            saw_arguments: false,
        }
    }

    fn record_write(&mut self, name: &str) {
        if self.env_names.contains(name) {
            self.written.insert(name.to_string());
        }
    }

    fn visit_block(&mut self, block: &BlockIr) {
        for stmt in &block.statements {
            self.visit_stmt(stmt);
        }
    }

    fn visit_stmt(&mut self, statement: &StatementIr) {
        match statement {
            StatementIr::Empty
            | StatementIr::ModuleImportBinding(_)
            | StatementIr::AsyncModuleInstantiation
            | StatementIr::Debugger
            | StatementIr::Break { .. }
            | StatementIr::Continue { .. }
            | StatementIr::ArrayDestructuringOperation(_) => {}
            StatementIr::AnnexBFunctionCopy { target, .. } => {
                if let AnnexBFunctionCopyTargetIr::OwnerBinding { storage_name } = target {
                    self.record_write(storage_name);
                }
            }
            StatementIr::Block(block) => {
                self.visit_block(block);
            }
            StatementIr::ModuleUnitOnce { block, .. } => {
                self.visit_block(block);
            }
            StatementIr::Lexical { init, .. } => self.visit_expr(init),
            StatementIr::LexicalBlock(stmts)
            | StatementIr::ParameterInitialization {
                statements: stmts, ..
            } => {
                for stmt in stmts {
                    self.visit_stmt(stmt);
                }
            }
            StatementIr::EmptyStatementCompletion(item) => self.visit_stmt(item.statement()),
            StatementIr::SyncDisposableScope {
                resources, body, ..
            } => {
                for resource in resources.iter() {
                    self.visit_expr(&resource.initializer);
                }
                self.visit_block(body);
            }
            StatementIr::AsyncDisposableScope {
                resources, body, ..
            } => {
                for resource in resources.iter() {
                    self.visit_expr(resource.initializer());
                }
                self.visit_block(body);
            }
            StatementIr::Var(decls) => {
                for decl in decls {
                    if let Some(init) = &decl.init {
                        self.visit_expr(init);
                    }
                }
            }
            StatementIr::DeclarationEvaluation(expr)
            | StatementIr::Expression(expr)
            | StatementIr::Throw(expr)
            | StatementIr::Return(expr) => self.visit_expr(expr),
            StatementIr::GeneratorYield {
                value, resume_mode, ..
            } => {
                if let GeneratorResumeModeIr::AssignIdentifier(name) = resume_mode {
                    self.record_write(name);
                }
                if let GeneratorResumeModeIr::AssignProperty(reference) = resume_mode {
                    match reference.use_view() {
                        crate::SuspendedPropertyReferenceUse::Ordinary {
                            base_and_receiver,
                            key,
                            ..
                        } => {
                            self.visit_expr(base_and_receiver);
                            self.visit_property_key(key);
                        }
                    }
                }
                self.visit_expr(value);
            }
            StatementIr::AsyncAwait {
                value, resume_mode, ..
            } => {
                if let AsyncResumeModeIr::AssignIdentifier(name) = resume_mode {
                    self.record_write(name);
                }
                self.visit_expr(value);
            }
            StatementIr::ResumableClassDefinition(plan) => {
                self.visit_expr(plan.expression());
                for stmt in plan.prefixes().flat_map(|p| p.statements()) {
                    self.visit_stmt(stmt);
                }
            }
            StatementIr::OrdinaryGeneratorLoop(plan) => {
                for region in plan.regions() {
                    self.visit_block(region.block());
                }
                for expr in plan.expressions() {
                    self.visit_expr(expr);
                }
            }
            StatementIr::AsyncGeneratorLoop(plan) => {
                for region in plan.regions() {
                    self.visit_block(region.block());
                }
                for expr in plan.expressions() {
                    self.visit_expr(expr);
                }
            }
            StatementIr::OrdinaryGeneratorIf(plan) => {
                self.visit_expr(plan.condition());
                self.visit_block(plan.then_branch().block());
                self.visit_block(plan.else_branch().block());
            }
            StatementIr::AsyncGeneratorIf(plan) => {
                self.visit_block(plan.condition().region().block());
                self.visit_expr(plan.condition().value());
                self.visit_block(plan.then_branch().block());
                self.visit_block(plan.else_branch().block());
            }
            StatementIr::OrdinaryGeneratorSwitch(plan) => {
                self.visit_block(plan.discriminant().region().block());
                self.visit_expr(plan.discriminant().value());
                for decl in plan.lexical_declarations() {
                    self.visit_stmt(decl);
                }
                for case in plan.cases() {
                    if let Some(selector) = case.selector() {
                        self.visit_block(selector.region().block());
                        self.visit_expr(selector.value());
                    }
                    self.visit_block(case.body().block());
                }
            }
            StatementIr::AsyncGeneratorSwitch(plan) => {
                self.visit_block(plan.discriminant().region().block());
                self.visit_expr(plan.discriminant().value());
                for decl in plan.lexical_declarations() {
                    self.visit_stmt(decl);
                }
                for case in plan.cases() {
                    if let Some(selector) = case.selector() {
                        self.visit_block(selector.region().block());
                        self.visit_expr(selector.value());
                    }
                    self.visit_block(case.body().block());
                }
            }
            StatementIr::OrdinaryGeneratorArrayDestructuring(plan) => {
                self.visit_expr(plan.raw_source());
                self.visit_block(plan.body().block());
            }
            StatementIr::AsyncGeneratorArrayDestructuring(plan) => {
                self.visit_expr(plan.raw_source());
                self.visit_block(plan.body().block());
            }
            StatementIr::AsyncFunctionArrayDestructuring(plan) => {
                self.visit_expr(plan.raw_source());
                self.visit_block(plan.body());
            }
            StatementIr::OrdinaryGeneratorWith(plan) => {
                self.visit_block(plan.head().region().block());
                self.visit_expr(plan.head().value());
                self.visit_block(plan.body().block());
            }
            StatementIr::AsyncGeneratorWith(plan) => {
                self.visit_block(plan.head().region().block());
                self.visit_expr(plan.head().value());
                self.visit_block(plan.body().block());
            }
            StatementIr::AsyncFunctionWith(plan) => {
                self.visit_block(plan.head());
                self.visit_expr(plan.head_value());
                self.visit_block(plan.body());
            }
            StatementIr::AsyncGeneratorForIn(plan) => {
                self.visit_block(plan.head().region().block());
                self.visit_expr(plan.head().value());
                self.visit_block(plan.initialization());
                self.visit_block(plan.body().block());
            }
            StatementIr::AsyncGeneratorForOf(plan) => {
                self.visit_block(plan.head().region().block());
                self.visit_expr(plan.head().value());
                self.visit_block(plan.initialization().block());
                self.visit_block(plan.body().block());
            }
            StatementIr::AsyncGeneratorResourceScope(plan) => {
                self.visit_block(plan.body().block());
            }
            StatementIr::AsyncGeneratorResourceRegistration(op) => {
                self.visit_expr(op.initializer());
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
                    self.visit_for_init(init);
                }
                if let Some(test) = test {
                    self.visit_expr(test);
                }
                if let Some(update) = update {
                    self.visit_expr(update);
                }
                for stmt in before_suspension {
                    self.visit_stmt(stmt);
                }
                self.visit_stmt(suspension_statement);
                for stmt in after_suspension {
                    self.visit_stmt(stmt);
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
                self.visit_expr(condition);
                for stmt in then_before_yield
                    .iter()
                    .chain(then_yield_statement.as_deref())
                    .chain(then_after_yield.iter())
                    .chain(else_before_yield.iter())
                    .chain(else_yield_statement.as_deref())
                    .chain(else_after_yield.iter())
                {
                    self.visit_stmt(stmt);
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
                self.visit_expr(condition);
                self.visit_stmt(then_branch);
                if let Some(else_branch) = else_branch {
                    self.visit_stmt(else_branch);
                }
            }
            StatementIr::AsyncFunctionWhile(plan) => {
                for stmt in plan.condition_prefix() {
                    self.visit_stmt(stmt);
                }
                self.visit_expr(plan.condition());
                self.visit_stmt(plan.body());
            }
            StatementIr::AsyncFunctionSwitch(plan) => {
                self.visit_expr(plan.discriminant());
                for decl in plan.lexical_declarations() {
                    self.visit_stmt(decl);
                }
                for case in plan.cases() {
                    for stmt in case.condition_prefix() {
                        self.visit_stmt(stmt);
                    }
                    if let Some(cond) = case.condition() {
                        self.visit_expr(cond);
                    }
                    self.visit_block(case.body());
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
                    self.visit_for_init(init);
                }
                if let Some(test) = test {
                    self.visit_expr(test);
                }
                if let Some(update) = update {
                    self.visit_expr(update);
                }
                self.visit_stmt(body);
            }
            StatementIr::ForOfIterator {
                head,
                iterable,
                body,
                ..
            } => {
                if let ForOfIteratorHeadIr::Assignment { binding, .. } = head {
                    self.record_write(&binding.name);
                }
                self.visit_expr(iterable);
                self.visit_stmt(body);
            }
            StatementIr::AsyncFunctionForOfIterator { iterable, plan } => {
                self.record_write(plan.value_name());
                self.visit_expr(iterable);
                for stmt in plan.body().statements() {
                    self.visit_stmt(stmt);
                }
            }
            StatementIr::GeneratorForOfIterator { iterable, plan } => {
                self.record_write(plan.value_name());
                self.visit_expr(iterable);
                for stmt in plan.body().statements() {
                    self.visit_stmt(stmt);
                }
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
                self.record_write(name);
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
                for decl in lexical_declarations {
                    self.visit_stmt(decl);
                }
                for case in cases {
                    if let Some(cond) = &case.condition {
                        self.visit_expr(cond);
                    }
                    self.visit_block(&case.body);
                }
            }
            StatementIr::Labelled { statement, .. } => self.visit_stmt(statement),
            StatementIr::TryCatch {
                try_block,
                catch_block,
                ..
            } => {
                self.visit_block(try_block);
                self.visit_block(catch_block);
            }
            StatementIr::TryFinally {
                try_block,
                finally_block,
                ..
            } => {
                self.visit_block(try_block);
                self.visit_block(finally_block);
            }
            StatementIr::TryCatchFinally {
                try_block,
                catch_block,
                finally_block,
                ..
            } => {
                self.visit_block(try_block);
                self.visit_block(catch_block);
                self.visit_block(finally_block);
            }
        }
    }

    fn visit_for_init(&mut self, init: &ForInitIr) {
        match init {
            ForInitIr::Lexical { init, .. } => self.visit_expr(init),
            ForInitIr::LexicalBlock(bindings) => {
                for b in bindings {
                    self.visit_expr(&b.init);
                }
            }
            ForInitIr::Var(decls) => {
                for decl in decls {
                    if let Some(init) = &decl.init {
                        self.visit_expr(init);
                    }
                }
            }
            ForInitIr::Expression(expr) => self.visit_expr(expr),
            ForInitIr::Statements(stmts) => {
                for stmt in stmts {
                    self.visit_stmt(stmt);
                }
            }
            ForInitIr::SyncDisposable(resources) => {
                for r in resources.iter() {
                    self.visit_expr(&r.initializer);
                }
            }
            ForInitIr::AsyncDisposable(init) => {
                for r in init.resources().iter() {
                    self.visit_expr(r.initializer());
                }
            }
        }
    }

    fn visit_property_key(&mut self, key: &PropertyKeyIr) {
        match key {
            PropertyKeyIr::StaticString(_) | PropertyKeyIr::ArrayLength => {}
            PropertyKeyIr::StringExpr(expr) | PropertyKeyIr::ArrayIndex(expr) => {
                self.visit_expr(expr);
            }
        }
    }

    fn visit_destructuring_target(&mut self, target: &DestructuringTargetIr) {
        match target {
            DestructuringTargetIr::ResolvedVarBinding { name, reference } => {
                self.record_write(name);
                self.record_write(reference.name());
                reference.visit_resolution_expressions(&mut |e| self.visit_expr(e));
            }
            DestructuringTargetIr::Binding { name, .. } => {
                // Destructuring binding initialization (e.g. inside loops or
                // patterns) conservatively marks mutable env bindings written.
                self.record_write(name);
            }
            DestructuringTargetIr::AssignmentIdentifier(reference) => {
                self.record_write(reference.name());
                reference.visit_resolution_expressions(&mut |e| self.visit_expr(e));
            }
            DestructuringTargetIr::AssignmentProperty { target, key, .. } => {
                self.visit_expr(target);
                if let DestructuringPropertyKeyIr::Computed(k) = key {
                    self.visit_expr(k);
                }
            }
            DestructuringTargetIr::AssignmentPrivate { target, .. } => self.visit_expr(target),
            DestructuringTargetIr::AssignmentSuper { capture, put, .. } => {
                self.visit_expr(capture);
                self.visit_expr(put);
            }
            DestructuringTargetIr::NestedArray(pattern) => self.visit_array_pattern(pattern),
            DestructuringTargetIr::NestedObject(pattern) => self.visit_object_pattern(pattern),
        }
    }

    fn visit_array_pattern(&mut self, pattern: &ArrayDestructuringPatternIr) {
        for el in &pattern.elements {
            match el {
                ArrayDestructuringElementIr::Elision => {}
                ArrayDestructuringElementIr::Target { target, default } => {
                    self.visit_destructuring_target(target);
                    if let Some(default) = default {
                        self.visit_expr(default);
                    }
                }
                ArrayDestructuringElementIr::Rest { target } => {
                    self.visit_destructuring_target(target);
                }
            }
        }
    }

    fn visit_object_pattern(&mut self, pattern: &ObjectDestructuringPatternIr) {
        for prop in &pattern.properties {
            if let DestructuringPropertyKeyIr::Computed(k) = &prop.key {
                self.visit_expr(k);
            }
            self.visit_destructuring_target(&prop.target);
            if let Some(default) = &prop.default {
                self.visit_expr(default);
            }
        }
        if let Some(rest) = &pattern.rest {
            self.visit_destructuring_target(rest);
        }
    }

    fn visit_object_property(&mut self, prop: &ObjectPropertyIr) {
        match prop {
            ObjectPropertyIr::PrototypeSetter { value }
            | ObjectPropertyIr::Spread { source: value }
            | ObjectPropertyIr::Data { value, .. }
            | ObjectPropertyIr::NonEnumerableData { value, .. } => self.visit_expr(value),
            ObjectPropertyIr::ComputedData { key, value, .. } => {
                self.visit_expr(key);
                self.visit_expr(value);
            }
            ObjectPropertyIr::ComputedMethod { key, .. }
            | ObjectPropertyIr::ComputedGetter { key, .. }
            | ObjectPropertyIr::ComputedSetter { key, .. } => self.visit_expr(key),
            ObjectPropertyIr::Method { .. }
            | ObjectPropertyIr::Getter { .. }
            | ObjectPropertyIr::Setter { .. } => {}
        }
    }

    fn visit_expr(&mut self, expr: &TypedExpr) {
        match &expr.expr {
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
            | ExprIr::Identifier(_)
            | ExprIr::GlobalPropertyRead { .. }
            | ExprIr::GlobalIdentifierRead { .. }
            | ExprIr::DeleteIdentifier { .. }
            | ExprIr::DeleteGlobalProperty { .. }
            | ExprIr::NewTarget
            | ExprIr::TypeOfUnresolvedIdentifier { .. }
            | ExprIr::TemplateObject(_)
            | ExprIr::RuntimeThrow { .. }
            | ExprIr::SuperNewTarget
            | ExprIr::SuperConstructor => {}
            ExprIr::Arguments => {
                self.saw_arguments = true;
            }
            ExprIr::ForeignCall(call) => {
                for op in call.operands() {
                    self.visit_expr(op);
                }
            }
            ExprIr::Symbol { description } => {
                if let Some(desc) = description {
                    self.visit_expr(desc);
                }
            }
            ExprIr::DynamicImport {
                specifier, options, ..
            } => {
                self.visit_expr(specifier);
                if let Some(options) = options {
                    self.visit_expr(options);
                }
            }
            ExprIr::ModuleNamespace { exports, .. } => self.visit_expr(exports),
            ExprIr::ModuleEntryEvaluation(entry) => self.visit_expr(entry.evaluation()),
            ExprIr::ModuleNamespacePublish { namespace, .. } => self.visit_expr(namespace),
            ExprIr::ObjectLiteral(props) => {
                for prop in props {
                    self.visit_object_property(prop);
                }
            }
            ExprIr::ObjectPropertyDefinition(def) => {
                self.visit_expr(def.target());
                self.visit_object_property(def.property());
            }
            ExprIr::ObjectDestructuringOperation(op) => {
                if let crate::ObjectDestructuringOperationView::PutTarget { target, .. } =
                    op.use_view()
                {
                    self.visit_destructuring_target(target);
                }
                op.visit_expressions(&mut |e| self.visit_expr(e));
            }
            ExprIr::ArrayLiteral(elements) => {
                for el in elements {
                    self.visit_expr(el);
                }
            }
            ExprIr::ArrayAccumulation(acc) => {
                for el in acc.elements() {
                    match el {
                        ArrayAccumulationElementIr::Elision => {}
                        ArrayAccumulationElementIr::Value(v) => self.visit_expr(v),
                        ArrayAccumulationElementIr::Spread(s) => self.visit_expr(&s.value),
                    }
                }
            }
            ExprIr::EnvironmentIdentifier(id) => {
                match &id.operation {
                    EnvironmentIdentifierOperationIr::Read
                    | EnvironmentIdentifierOperationIr::Typeof
                    | EnvironmentIdentifierOperationIr::Delete
                    | EnvironmentIdentifierOperationIr::Call { .. }
                    | EnvironmentIdentifierOperationIr::CaptureCallReference { .. }
                    | EnvironmentIdentifierOperationIr::ReleaseCapturedReference { .. } => {}
                    EnvironmentIdentifierOperationIr::Assign { .. }
                    | EnvironmentIdentifierOperationIr::AssignWithGlobalFallback { .. }
                    | EnvironmentIdentifierOperationIr::Update { .. }
                    | EnvironmentIdentifierOperationIr::EagerCompound { .. }
                    | EnvironmentIdentifierOperationIr::LogicalCompound { .. }
                    | EnvironmentIdentifierOperationIr::CaptureAssignmentReference { .. }
                    | EnvironmentIdentifierOperationIr::PutCapturedReference { .. } => {
                        self.record_write(&id.name);
                    }
                }
                for op in id.operation.operands() {
                    self.visit_expr(op);
                }
            }
            ExprIr::AssignIdentifier { name, value } => {
                self.record_write(name);
                self.visit_expr(value);
            }
            ExprIr::GlobalPropertyWrite { value, .. } => self.visit_expr(value),
            ExprIr::PropertyRead { target, key } | ExprIr::DeleteProperty { target, key, .. } => {
                self.visit_expr(target);
                self.visit_property_key(key);
            }
            ExprIr::OptionalPropertyChain { target, chain } => {
                self.visit_expr(target);
                for op in chain {
                    match op {
                        OptionalChainOperationIr::Property { key, .. } => {
                            self.visit_property_key(key);
                        }
                        OptionalChainOperationIr::PrivateProperty { .. } => {}
                        OptionalChainOperationIr::Call { args, .. } => {
                            for arg in args {
                                self.visit_expr(arg);
                            }
                        }
                    }
                }
            }
            ExprIr::DeleteOptionalPropertyChain(del) => {
                self.visit_expr(del.target());
                for op in del.prefix() {
                    match op {
                        OptionalChainOperationIr::Property { key, .. } => {
                            self.visit_property_key(key);
                        }
                        OptionalChainOperationIr::PrivateProperty { .. } => {}
                        OptionalChainOperationIr::Call { args, .. } => {
                            for arg in args {
                                self.visit_expr(arg);
                            }
                        }
                    }
                }
                self.visit_property_key(del.key());
            }
            ExprIr::PropertyWrite {
                target, key, value, ..
            } => {
                self.visit_expr(target);
                self.visit_property_key(key);
                self.visit_expr(value);
            }
            ExprIr::OrdinaryPropertyAssignment(a) => {
                self.visit_expr(a.base_and_receiver());
                self.visit_property_key(a.referenced_name());
                self.visit_expr(a.rhs());
            }
            ExprIr::OrdinaryPropertyLogicalAssignment(a) => {
                self.visit_expr(a.base_and_receiver());
                self.visit_property_key(a.referenced_name());
                self.visit_expr(a.rhs());
            }
            ExprIr::OrdinaryPropertyGetCapture(c) => {
                self.visit_expr(c.base_and_receiver());
                self.visit_property_key(c.referenced_name());
            }
            ExprIr::CapturedOrdinaryPropertyWrite(w) => self.visit_expr(w.rhs()),
            ExprIr::OrdinaryPropertyNumericUpdate(u) => {
                self.visit_expr(u.base_and_receiver());
                self.visit_property_key(u.referenced_name());
            }
            ExprIr::OrdinaryPropertyEagerCompoundAssignment(a) => {
                self.visit_expr(a.base_and_receiver());
                self.visit_property_key(a.referenced_name());
                self.visit_expr(a.result());
            }
            ExprIr::UpdateIdentifier { name, .. } => {
                self.record_write(name);
            }
            ExprIr::CompoundAssignIdentifier { name, value, .. } => {
                self.record_write(name);
                self.visit_expr(value);
            }
            ExprIr::UnaryPlus { expr }
            | ExprIr::UnaryMinusNumeric { expr }
            | ExprIr::UnaryBitwiseNumeric { expr, .. }
            | ExprIr::Void { expr }
            | ExprIr::DeleteValue { expr }
            | ExprIr::TypeOf { expr }
            | ExprIr::LogicalNot { expr }
            | ExprIr::StringFromCharCode { code: expr }
            | ExprIr::PrivateRead { target: expr, .. }
            | ExprIr::PrivateIn { rhs: expr, .. } => self.visit_expr(expr),
            ExprIr::SpecOperation { operands, .. } => {
                for op in operands {
                    self.visit_expr(op);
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
                self.visit_expr(lhs);
                self.visit_expr(rhs);
            }
            ExprIr::Conditional {
                condition,
                then_expr,
                else_expr,
            } => {
                self.visit_expr(condition);
                self.visit_expr(then_expr);
                self.visit_expr(else_expr);
            }
            ExprIr::MaterializeBinding { value, body, .. } => {
                self.visit_expr(value);
                self.visit_expr(body);
            }
            ExprIr::ArrayDestructure { value, pattern, .. } => {
                self.visit_expr(value);
                self.visit_array_pattern(pattern);
            }
            ExprIr::ObjectDestructure { value, pattern } => {
                self.visit_expr(value);
                self.visit_object_pattern(pattern);
            }
            ExprIr::CallNamed { args, .. } | ExprIr::SuperConstruct { args } => {
                for arg in args {
                    self.visit_expr(arg);
                }
            }
            ExprIr::SpreadArgument(spread) => self.visit_expr(&spread.value),
            ExprIr::CaptureArgumentList(cap) => {
                for arg in cap.arguments() {
                    self.visit_expr(arg);
                }
            }
            ExprIr::CaptureOptionalCallReference(cap) => {
                for op in cap.operands() {
                    self.visit_expr(op);
                }
            }
            ExprIr::CapturedArgumentList(list) => self.visit_expr(list.binding()),
            ExprIr::CallIndirect {
                callee,
                this_arg,
                args,
                ..
            } => {
                self.visit_expr(callee);
                if let Some(this_arg) = this_arg {
                    self.visit_expr(this_arg);
                }
                for arg in args {
                    self.visit_expr(arg);
                }
            }
            ExprIr::Construct { callee, args, .. } => {
                self.visit_expr(callee);
                for arg in args {
                    self.visit_expr(arg);
                }
            }
            ExprIr::ClassDefinition(class) => {
                if let Some(heritage) = &class.heritage {
                    self.visit_expr(heritage);
                }
                for def in &class.element_plan.definitions {
                    match def {
                        crate::ClassElementDefinitionIr::PublicMethod(m) => {
                            self.visit_property_key(&m.key);
                        }
                        crate::ClassElementDefinitionIr::AutoAccessor(a) => {
                            if let Some(k) = &a.computed_key {
                                self.visit_property_key(k);
                            }
                        }
                        crate::ClassElementDefinitionIr::ComputedFieldKey { key, .. } => {
                            self.visit_property_key(key);
                        }
                        crate::ClassElementDefinitionIr::PrivateMethod(_) => {}
                    }
                }
            }
            ExprIr::CallMethod {
                receiver,
                key,
                args,
            } => {
                self.visit_expr(receiver);
                self.visit_property_key(key);
                for arg in args {
                    self.visit_expr(arg);
                }
            }
            ExprIr::PreparedSuperConstruct(prepared) => {
                for op in prepared.operands() {
                    self.visit_expr(op);
                }
            }
            ExprIr::SuperPropertyRead { key, receiver } => {
                self.visit_property_key(key);
                self.visit_expr(receiver);
            }
            ExprIr::SuperPropertyWrite {
                key,
                receiver,
                value,
                ..
            } => {
                self.visit_property_key(key);
                self.visit_expr(receiver);
                self.visit_expr(value);
            }
            ExprIr::SuperPropertyMutation(mutation) => {
                self.visit_property_key(mutation.referenced_name());
                self.visit_expr(mutation.receiver());
                match mutation.operation() {
                    crate::SuperPropertyMutationOperationIr::PutCaptured { value, .. } => {
                        self.visit_expr(value);
                    }
                    crate::SuperPropertyMutationOperationIr::EagerCompound { result, .. } => {
                        self.visit_expr(result);
                    }
                    crate::SuperPropertyMutationOperationIr::Capture(_)
                    | crate::SuperPropertyMutationOperationIr::NumericUpdate { .. } => {}
                }
            }
            ExprIr::GuardedInlineCall(inline) => {
                self.visit_expr(&inline.callee);
                for param in &inline.parameters {
                    self.visit_expr(&param.arg);
                }
                for stmt in &inline.body {
                    self.visit_stmt(stmt);
                }
                for arg in &inline.fallback_args {
                    self.visit_expr(arg);
                }
            }
            ExprIr::JsonStringifyPlainObject(json) => {
                self.visit_expr(&json.callee);
                self.visit_expr(&json.json_receiver);
                for (_, val) in &json.entries {
                    self.visit_expr(val);
                }
            }
            ExprIr::ConstantTableLookup(lookup) => {
                if let ConstantTableLookupKindIr::HasOwn {
                    callee,
                    object_receiver,
                } = &lookup.kind
                {
                    self.visit_expr(callee);
                    self.visit_expr(object_receiver);
                }
                self.visit_expr(&lookup.key);
                for (_, val) in &lookup.entries {
                    self.visit_expr(val);
                }
            }
        }
    }
}
