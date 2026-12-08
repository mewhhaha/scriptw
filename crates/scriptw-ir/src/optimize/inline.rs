//! Pass 1: Generalized small-function & known-callback inlining.
//!
//! Admits ordinary and arrow functions (both top-level and nested/expression)
//! with structured control flow (`If`, `Block`, `For`, `ForOfIterator`,
//! `While`, `DoWhile`, `Switch`, `Labelled`, multiple early `Return`s) and
//! nested calls, rewriting eligible call sites into `ExprIr::GuardedInlineCall`.
//!
//! Runs a bounded multi-round fixpoint (up to 4 rounds, max inline depth 4,
//! active `FunctionId` recursion guard) using a pre-inlining snapshot of callee
//! templates so outer wrappers (e.g. `summarize(requests, handle)`) inline
//! cleanly before inner callbacks (`handle`) and leaf helpers (`respond`).

use std::collections::{BTreeMap, BTreeSet};

use crate::{
    ArrayDestructuringElementIr, ArrayDestructuringPatternIr, BindingMode, BlockIr,
    BuiltinEntryFactIr, BuiltinEntryRoleIr, CapturedBindingInitializationIr,
    ClosedLocalCallTargetIr, ConstantTableLookupKindIr, DestructuringPropertyKeyIr,
    DestructuringTargetIr, ExprIr, ForInitIr, ForOfIteratorHeadIr, FunctionId, FunctionIr,
    FunctionProtocolIr, FunctionTargetKnowledge, GlobalPropertyInitializerIr, GuardedInlineCallIr,
    InlineCallEffects, InlinedParameterIr, KindSet, LocalBindingIr, ObjectDestructuringPatternIr,
    ObjectPropertyIr, OptionalChainOperationIr, PropertyKeyIr, ScriptIr, SmallInlineBodyIr,
    StatementIr, TypedExpr, ValueInfo, ValueKind, LEXICAL_ARGUMENTS_NAME,
};

use super::{for_each_script_body, merge_value_infos};

/// Node budget (statements + non-leaf expressions) for functions called at
/// multiple sites (e.g. `respond`, `decode`). Keeps multi-callsite helpers like
/// chained string replacers (`escapeHtml`) out-of-line to prevent code bloat.
const MAX_MULTI_CALLSITE_NODES: usize = 22;
/// Node budget for single-callsite functions or callback-receiving wrappers
/// (e.g. `summarize`, single-site `handle`).
const MAX_SINGLE_OR_WRAPPER_NODES: usize = 120;
/// Maximum total IR nodes allowed in a caller body after inlining so hot
/// functions stay compact for Wasmtime's optimizing register allocator.
const MAX_CALLER_NODES: usize = 220;
const MAX_INLINE_ROUNDS: usize = 4;
const MAX_INLINE_DEPTH: usize = 4;

#[derive(Debug, Clone)]
struct FunctionDefLocation {
    owner_fn_id: Option<FunctionId>,
    env_depth: usize,
    occurrences: usize,
}

#[derive(Debug, Clone)]
struct KnownFnBinding {
    target_id: FunctionId,
    is_direct: bool,
}

#[derive(Debug, Clone)]
struct InlineCandidate {
    guarded: FunctionIr,
    guarded_nodes: usize,
    proof_free: Option<(FunctionIr, usize)>,
    required_facts: Vec<BuiltinEntryFactIr>,
}

pub(super) fn inline_small_functions(script: &mut ScriptIr, is_module: bool) {
    if script.functions.is_empty() {
        return;
    }

    // Collect top-level script-global source function declarations so calls
    // through `GlobalPropertyRead { name }` (e.g. `summarize`, `respond`,
    // `handle`) can be speculatively inlined behind a runtime identity guard
    // (`direct: false`).
    let mut global_source_fns = BTreeMap::<String, FunctionId>::new();
    for binding in &script.global_bindings {
        if let GlobalPropertyInitializerIr::SourceFunction(fid) = &binding.initializer {
            global_source_fns.insert(binding.name.clone(), fid.clone());
        }
    }

    let def_locations = collect_function_def_locations(script);
    let callsite_counts = collect_reference_counts(script, &global_source_fns);
    let written_env_names = collect_written_env_names_in_script(script);
    let module_unwritten_fn_bindings = if is_module {
        collect_module_unwritten_fn_bindings(script, &written_env_names)
    } else {
        BTreeSet::new()
    };

    // Snapshot candidate callee templates BEFORE mutating any caller bodies so
    // inner helpers expanded inside a function never inflate its template size
    // before it is inlined into an enclosing wrapper's caller.
    let all_functions_by_id: BTreeMap<FunctionId, &FunctionIr> =
        script.functions.iter().map(|f| (f.id.clone(), f)).collect();

    let mut candidates = BTreeMap::<FunctionId, InlineCandidate>::new();
    for function in &script.functions {
        match &function.builtin_entry {
            Some(BuiltinEntryRoleIr::Fallback { .. }) => continue,
            Some(BuiltinEntryRoleIr::Guarded { facts, fallback }) => {
                let Some(guarded_nodes) =
                    candidate_node_count(function, &all_functions_by_id, &callsite_counts)
                else {
                    continue;
                };
                let proof_free =
                    candidate_node_count(fallback, &all_functions_by_id, &callsite_counts).map(
                        |pf_nodes| {
                            let mut pf = (**fallback).clone();
                            pf.id = function.id.clone();
                            (pf, pf_nodes)
                        },
                    );
                candidates.insert(
                    function.id.clone(),
                    InlineCandidate {
                        guarded: function.clone(),
                        guarded_nodes,
                        proof_free,
                        required_facts: facts.clone(),
                    },
                );
            }
            None => {
                if let Some(guarded_nodes) =
                    candidate_node_count(function, &all_functions_by_id, &callsite_counts)
                {
                    candidates.insert(
                        function.id.clone(),
                        InlineCandidate {
                            guarded: function.clone(),
                            guarded_nodes,
                            proof_free: None,
                            required_facts: Vec::new(),
                        },
                    );
                }
            }
        }
    }
    if candidates.is_empty() {
        return;
    }

    // Restrict `global_source_fns` to eligible candidate targets.
    global_source_fns.retain(|_, fid| candidates.contains_key(fid));

    // Collect unwritten local function bindings per caller function (before
    // mutation, because inlining never adds writes to caller locals).
    let mut caller_local_fns = BTreeMap::<FunctionId, BTreeMap<String, KnownFnBinding>>::new();
    for function in &script.functions {
        let bindings =
            collect_unwritten_local_fn_bindings(function, &written_env_names, &all_functions_by_id);
        if !bindings.is_empty() {
            caller_local_fns.insert(function.id.clone(), bindings);
        }
    }

    let mut next_site_id: usize = 0;

    // Inline only into function bodies (`script.functions`), leaving cold
    // top-level script bodies (`script.body`) compact and preserving top-level
    // IR structure.
    for _round in 0..MAX_INLINE_ROUNDS {
        let mut changed = false;

        for idx in 0..script.functions.len() {
            if script.functions[idx].eval_environment.is_some() {
                continue;
            }
            let caller_id = script.functions[idx].id.clone();
            let caller_proof_owner = script.functions[idx].binding_cell_proof_owner().to_string();
            let caller_builtin_facts = match &script.functions[idx].builtin_entry {
                Some(BuiltinEntryRoleIr::Guarded { facts, .. }) => Some(facts.clone()),
                Some(BuiltinEntryRoleIr::Fallback { .. }) | None => None,
            };
            let caller_owned_env = script.functions[idx].owned_env_bindings.clone();
            let caller_captured = script.functions[idx].captured_bindings.clone();
            let caller_local_decls = collect_caller_bound_names(&script.functions[idx]);
            let known_fns = caller_local_fns
                .get(&caller_id)
                .cloned()
                .unwrap_or_default();

            let caller_nodes = count_block_nodes(&script.functions[idx].body);
            let caller_preserves_tail_calls = script.functions[idx].strict
                && !script.functions[idx].is_derived_constructor
                && script.functions[idx].protocol.execution_kind()
                    == crate::FunctionExecutionKind::Ordinary;
            let mut ctx = CallerInlineContext {
                caller_proof_owner: Some(&caller_proof_owner),
                caller_builtin_facts: caller_builtin_facts.as_deref(),
                caller_owned_env: &caller_owned_env,
                caller_captured: &caller_captured,
                caller_local_decls: &caller_local_decls,
                candidates: &candidates,
                global_source_fns: &global_source_fns,
                def_locations: &def_locations,
                module_unwritten_fn_bindings: &module_unwritten_fn_bindings,
                is_module,
                caller_preserves_tail_calls,
                caller_nodes,
                next_site_id: &mut next_site_id,
                changed: false,
            };
            let mut active = vec![caller_proof_owner.clone()];
            ctx.inline_block(
                &mut script.functions[idx].body,
                &known_fns,
                &mut active,
                0,
                0,
            );
            changed |= ctx.changed;
        }

        if !changed {
            break;
        }
    }

    // Dead-closure & capture-only env-demotion check (ONLY for provably dead
    // local closures whose remaining uses are exclusively `direct == true`
    // inlined call sites). Preserves `handle` cleanly whenever `direct == false`
    // `fallback_args` still references it.
    demote_dead_direct_only_closures(script);
}

fn candidate_node_count(
    function: &FunctionIr,
    all_functions: &BTreeMap<FunctionId, &FunctionIr>,
    callsite_counts: &BTreeMap<FunctionId, usize>,
) -> Option<usize> {
    if !matches!(
        function.protocol,
        FunctionProtocolIr::OrdinaryCallAndConstruct
            | FunctionProtocolIr::OrdinaryCallOnly
            | FunctionProtocolIr::Arrow
    ) {
        return None;
    }
    if function.generator_plan.is_some()
        || function.resumable_plan.is_some()
        || function.eval_environment.is_some()
        || function.captures_private_environment
        || function.captures_lexical_this
        || function.captures_lexical_arguments
        || function.uses_super
        || function.is_derived_constructor
        || function.lexical_derived_activation.is_some()
        || function.body.lexical_environment.is_some()
    {
        return None;
    }
    // Sloppy ordinary functions place simple formal parameters into
    // `owned_env_bindings` for mapped `arguments`. Admit them when every owned
    // binding is a simple formal parameter of a sloppy function (below,
    // `CandidateBodyCheck` proves zero `arguments` reads and zero capturing
    // nested closures exist inside `function`).
    if function
        .owned_env_bindings
        .iter()
        .any(|b| function.strict || !function.params.iter().any(|p| p.name == b.name))
    {
        return None;
    }
    // Reject named function expressions that reference their own self-binding.
    if let Some(self_name) = function.activation_self_binding_name() {
        if crate::ir::function_references_storage(function, self_name) {
            return None;
        }
    }
    // Reject rest, default, or destructured parameters.
    let mut param_names = BTreeSet::new();
    for param in &function.params {
        if param.is_rest
            || param.default_init.is_some()
            || param.bound_names() != std::slice::from_ref(&param.name)
            || !param_names.insert(param.name.clone())
        {
            return None;
        }
    }
    // Every surviving capture must be proven `BeforeAnyReference` so inlining
    // cannot disturb TDZ checks.
    if function.captured_bindings.iter().any(|c| {
        c.initialization != CapturedBindingInitializationIr::BeforeAnyReference
            || c.source_name.contains('.')
    }) {
        return None;
    }

    let mut check = CandidateBodyCheck {
        param_names: &param_names,
        all_functions,
        nodes: 0,
        calls_parameter: false,
        ok: true,
    };
    check.visit_block(&function.body);
    if !check.ok {
        return None;
    }

    let uses = callsite_counts.get(&function.id).copied().unwrap_or(0);
    let budget = if uses <= 1 || check.calls_parameter {
        MAX_SINGLE_OR_WRAPPER_NODES
    } else {
        MAX_MULTI_CALLSITE_NODES
    };
    (check.nodes <= budget).then_some(check.nodes)
}

struct CandidateBodyCheck<'a> {
    param_names: &'a BTreeSet<String>,
    all_functions: &'a BTreeMap<FunctionId, &'a FunctionIr>,
    nodes: usize,
    calls_parameter: bool,
    ok: bool,
}

impl CandidateBodyCheck<'_> {
    fn bump(&mut self) {
        self.nodes = self.nodes.saturating_add(1);
        if self.nodes > MAX_SINGLE_OR_WRAPPER_NODES {
            self.ok = false;
        }
    }

    fn visit_block(&mut self, block: &BlockIr) {
        if block.lexical_environment.is_some() {
            self.ok = false;
            return;
        }
        for stmt in &block.statements {
            if !self.ok {
                return;
            }
            self.visit_stmt(stmt);
        }
    }

    fn visit_stmt(&mut self, stmt: &StatementIr) {
        if !self.ok {
            return;
        }
        self.bump();
        match stmt {
            StatementIr::Empty | StatementIr::Break { .. } | StatementIr::Continue { .. } => {}
            StatementIr::Lexical { init, .. } => self.visit_expr(init),
            StatementIr::LexicalBlock(stmts) => {
                for s in stmts {
                    self.visit_stmt(s);
                }
            }
            StatementIr::Var(decls) => {
                for decl in decls {
                    if let Some(init) = &decl.init {
                        self.visit_expr(init);
                    }
                }
            }
            StatementIr::DeclarationEvaluation(e)
            | StatementIr::Expression(e)
            | StatementIr::Throw(e)
            | StatementIr::Return(e) => self.visit_expr(e),
            StatementIr::Block(block) => self.visit_block(block),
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
                lexical_environment,
            } => {
                if lexical_environment.is_some() {
                    self.ok = false;
                    return;
                }
                if let Some(init) = init {
                    match init {
                        ForInitIr::Lexical { init, .. } => self.visit_expr(init),
                        ForInitIr::LexicalBlock(bindings) => {
                            for b in bindings {
                                self.visit_expr(&b.init);
                            }
                        }
                        ForInitIr::Var(decls) => {
                            for d in decls {
                                if let Some(e) = &d.init {
                                    self.visit_expr(e);
                                }
                            }
                        }
                        ForInitIr::Expression(e) => self.visit_expr(e),
                        ForInitIr::Statements(stmts) => {
                            for s in stmts {
                                self.visit_stmt(s);
                            }
                        }
                        ForInitIr::SyncDisposable(_) | ForInitIr::AsyncDisposable(_) => {
                            self.ok = false;
                            return;
                        }
                    }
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
                lexical_environment,
            } => {
                if lexical_environment.as_ref().is_some_and(|env| {
                    env.tdz_environment.is_some() || env.iteration_environment.is_some()
                }) {
                    self.ok = false;
                    return;
                }
                match head {
                    ForOfIteratorHeadIr::Assignment {
                        async_plan: None, ..
                    } => {}
                    _ => {
                        self.ok = false;
                        return;
                    }
                }
                self.visit_expr(iterable);
                self.visit_stmt(body);
            }
            StatementIr::ForInArray {
                target,
                body,
                lexical_environment,
                ..
            }
            | StatementIr::ForInString {
                target,
                body,
                lexical_environment,
                ..
            }
            | StatementIr::ForInObject {
                target,
                body,
                lexical_environment,
                ..
            } => {
                if lexical_environment.as_ref().is_some_and(|env| {
                    env.tdz_environment.is_some() || env.iteration_environment.is_some()
                }) {
                    self.ok = false;
                    return;
                }
                self.visit_expr(target);
                self.visit_stmt(body);
            }
            StatementIr::Switch {
                discriminant,
                lexical_environment,
                lexical_declarations,
                cases,
            } => {
                if lexical_environment.is_some() {
                    self.ok = false;
                    return;
                }
                self.visit_expr(discriminant);
                for decl in lexical_declarations {
                    self.visit_stmt(decl);
                }
                for case in cases {
                    if let Some(c) = &case.condition {
                        self.visit_expr(c);
                    }
                    self.visit_block(&case.body);
                }
            }
            StatementIr::Labelled {
                statement,
                async_plan: None,
                ..
            } => self.visit_stmt(statement),
            _ => {
                self.ok = false;
            }
        }
    }

    fn visit_property_key(&mut self, key: &PropertyKeyIr) {
        match key {
            PropertyKeyIr::StaticString(_) | PropertyKeyIr::ArrayLength => {}
            PropertyKeyIr::StringExpr(e) | PropertyKeyIr::ArrayIndex(e) => self.visit_expr(e),
        }
    }

    fn visit_expr(&mut self, expr: &TypedExpr) {
        if !self.ok {
            return;
        }
        match &expr.expr {
            // Bare leaves do not inflate the non-leaf node count.
            ExprIr::Undefined
            | ExprIr::ArrayHole
            | ExprIr::Null
            | ExprIr::Boolean(_)
            | ExprIr::Number(_)
            | ExprIr::BigInt(_)
            | ExprIr::WellKnownSymbol(_)
            | ExprIr::String(_)
            | ExprIr::GlobalPropertyRead { .. }
            | ExprIr::GlobalIdentifierRead { .. }
            | ExprIr::ExecutionGlobalObject => {}
            ExprIr::Identifier(name) => {
                if matches!(name.as_str(), "arguments" | LEXICAL_ARGUMENTS_NAME) {
                    self.ok = false;
                }
            }
            ExprIr::FunctionValue(fid) => {
                self.bump();
                // Allow creating a non-capturing nested closure inside an
                // inlined body, but reject closures that capture environments
                // whose hop count would change if moved into the caller.
                if self.all_functions.get(fid).is_none_or(|nested| {
                    !nested.captured_bindings.is_empty()
                        || nested.captures_lexical_this
                        || nested.captures_lexical_arguments
                        || nested.captures_private_environment
                }) {
                    self.ok = false;
                }
            }
            ExprIr::This
            | ExprIr::Arguments
            | ExprIr::NewTarget
            | ExprIr::EnvironmentIdentifier(_)
            | ExprIr::SuperConstruct { .. }
            | ExprIr::SuperNewTarget
            | ExprIr::SuperConstructor
            | ExprIr::PreparedSuperConstruct(_)
            | ExprIr::SuperPropertyRead { .. }
            | ExprIr::SuperPropertyWrite { .. }
            | ExprIr::SuperPropertyMutation(_)
            | ExprIr::PrivateRead { .. }
            | ExprIr::PrivateWrite { .. }
            | ExprIr::PrivateIn { .. }
            | ExprIr::ClassDefinition(_)
            | ExprIr::ClassFieldNamedFunctionValue { .. }
            | ExprIr::DynamicImport { .. }
            | ExprIr::ImportMeta { .. }
            | ExprIr::ModuleNamespace { .. }
            | ExprIr::ModuleExecutionGraph(_)
            | ExprIr::ModuleEntryEvaluation(_)
            | ExprIr::ModuleBindingRead(_)
            | ExprIr::JsonModuleValue(_)
            | ExprIr::BytesModuleValue(_)
            | ExprIr::ModuleEvaluate(_)
            | ExprIr::DeferredModuleEvaluate(_)
            | ExprIr::ModuleHasAsyncDependencies(_)
            | ExprIr::ModuleDeferredImportEvaluate(_)
            | ExprIr::ModuleNamespacePublish { .. }
            | ExprIr::ObjectPropertyDefinition(_)
            | ExprIr::ObjectDestructuringOperation(_)
            | ExprIr::ArrayAccumulation(_)
            | ExprIr::CaptureArgumentList(_)
            | ExprIr::CaptureOptionalCallReference(_)
            | ExprIr::CapturedArgumentList(_)
            | ExprIr::OrdinaryPropertyGetCapture(_)
            | ExprIr::CapturedOrdinaryPropertyWrite(_)
            | ExprIr::OrdinaryPropertyEagerCompoundAssignment(_)
            | ExprIr::OrdinaryPropertyLogicalAssignment(_)
            | ExprIr::OrdinaryPropertyNumericUpdate(_)
            | ExprIr::ArrayDestructure { .. }
            | ExprIr::ObjectDestructure { .. } => {
                self.ok = false;
            }
            ExprIr::RegExpLiteral { .. }
            | ExprIr::TemplateObject(_)
            | ExprIr::RuntimeThrow { .. }
            | ExprIr::TypeOfUnresolvedIdentifier { .. }
            | ExprIr::DeleteGlobalProperty { .. } => {
                self.bump();
            }
            ExprIr::DeleteIdentifier { name } => {
                self.bump();
                if matches!(name.as_str(), "arguments" | LEXICAL_ARGUMENTS_NAME) {
                    self.ok = false;
                }
            }
            ExprIr::UpdateIdentifier { name, .. } => {
                self.bump();
                if matches!(name.as_str(), "arguments" | LEXICAL_ARGUMENTS_NAME) {
                    self.ok = false;
                }
            }
            ExprIr::AssignIdentifier { name, value }
            | ExprIr::CompoundAssignIdentifier { name, value, .. } => {
                self.bump();
                if matches!(name.as_str(), "arguments" | LEXICAL_ARGUMENTS_NAME) {
                    self.ok = false;
                }
                self.visit_expr(value);
            }
            ExprIr::GlobalPropertyWrite { value, .. }
            | ExprIr::UnaryPlus { expr: value }
            | ExprIr::UnaryMinusNumeric { expr: value }
            | ExprIr::UnaryBitwiseNumeric { expr: value, .. }
            | ExprIr::Void { expr: value }
            | ExprIr::DeleteValue { expr: value }
            | ExprIr::TypeOf { expr: value }
            | ExprIr::LogicalNot { expr: value }
            | ExprIr::StringFromCharCode { code: value } => {
                self.bump();
                self.visit_expr(value);
            }
            ExprIr::Symbol { description } => {
                self.bump();
                if let Some(d) = description {
                    self.visit_expr(d);
                }
            }
            ExprIr::ObjectLiteral(props) => {
                self.bump();
                for prop in props {
                    match prop {
                        ObjectPropertyIr::Data { value, .. }
                        | ObjectPropertyIr::NonEnumerableData { value, .. }
                        | ObjectPropertyIr::PrototypeSetter { value }
                        | ObjectPropertyIr::Spread { source: value } => self.visit_expr(value),
                        ObjectPropertyIr::ComputedData { key, value, .. } => {
                            self.visit_expr(key);
                            self.visit_expr(value);
                        }
                        ObjectPropertyIr::Method { .. }
                        | ObjectPropertyIr::Getter { .. }
                        | ObjectPropertyIr::Setter { .. }
                        | ObjectPropertyIr::ComputedMethod { .. }
                        | ObjectPropertyIr::ComputedGetter { .. }
                        | ObjectPropertyIr::ComputedSetter { .. } => {
                            self.ok = false;
                            return;
                        }
                    }
                }
            }
            ExprIr::ArrayLiteral(elements) => {
                self.bump();
                for el in elements {
                    self.visit_expr(el);
                }
            }
            ExprIr::PropertyRead { target, key } | ExprIr::DeleteProperty { target, key, .. } => {
                self.bump();
                self.visit_expr(target);
                self.visit_property_key(key);
            }
            ExprIr::OptionalPropertyChain { target, chain } => {
                self.bump();
                self.visit_expr(target);
                for op in chain {
                    match op {
                        OptionalChainOperationIr::Property { key, .. } => {
                            self.visit_property_key(key);
                        }
                        OptionalChainOperationIr::PrivateProperty { .. } => {
                            self.ok = false;
                            return;
                        }
                        OptionalChainOperationIr::Call { args, .. } => {
                            for arg in args {
                                self.visit_expr(arg);
                            }
                        }
                    }
                }
            }
            ExprIr::DeleteOptionalPropertyChain(_) => {
                self.ok = false;
            }
            ExprIr::PropertyWrite {
                target, key, value, ..
            } => {
                self.bump();
                self.visit_expr(target);
                self.visit_property_key(key);
                self.visit_expr(value);
            }
            ExprIr::OrdinaryPropertyAssignment(a) => {
                self.bump();
                self.visit_expr(a.base_and_receiver());
                self.visit_property_key(a.referenced_name());
                self.visit_expr(a.rhs());
            }
            ExprIr::SpecOperation { operands, .. } => {
                self.bump();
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
            | ExprIr::InstanceOf { lhs, rhs }
            | ExprIr::In { lhs, rhs } => {
                self.bump();
                self.visit_expr(lhs);
                self.visit_expr(rhs);
            }
            ExprIr::Conditional {
                condition,
                then_expr,
                else_expr,
            } => {
                self.bump();
                self.visit_expr(condition);
                self.visit_expr(then_expr);
                self.visit_expr(else_expr);
            }
            ExprIr::MaterializeBinding { value, body, .. } => {
                self.bump();
                self.visit_expr(value);
                self.visit_expr(body);
            }
            ExprIr::CallNamed { args, .. } => {
                self.bump();
                for arg in args {
                    self.visit_expr(arg);
                }
            }
            ExprIr::SpreadArgument(s) => {
                self.bump();
                self.visit_expr(&s.value);
            }
            ExprIr::CallIndirect {
                direct_eval,
                callee,
                this_arg,
                args,
                ..
            } => {
                if direct_eval.is_some() {
                    self.ok = false;
                    return;
                }
                self.bump();
                if let ExprIr::Identifier(name) = &callee.expr {
                    if self.param_names.contains(name) {
                        self.calls_parameter = true;
                    }
                }
                self.visit_expr(callee);
                // Do not double-count `this_arg` if identical to property target.
                if let Some(this_arg) = this_arg {
                    if let ExprIr::Identifier(name) = &this_arg.expr {
                        if matches!(name.as_str(), "arguments" | LEXICAL_ARGUMENTS_NAME) {
                            self.ok = false;
                        }
                    } else {
                        self.visit_expr(this_arg);
                    }
                }
                for arg in args {
                    self.visit_expr(arg);
                }
            }
            ExprIr::Construct { callee, args, .. } => {
                self.bump();
                self.visit_expr(callee);
                for arg in args {
                    self.visit_expr(arg);
                }
            }
            ExprIr::CallMethod {
                receiver,
                key,
                args,
            } => {
                self.bump();
                self.visit_expr(receiver);
                self.visit_property_key(key);
                for arg in args {
                    self.visit_expr(arg);
                }
            }
            ExprIr::ForeignCall(call) => {
                self.bump();
                for op in call.operands() {
                    self.visit_expr(op);
                }
            }
            ExprIr::GuardedInlineCall(inline) => {
                self.bump();
                self.visit_expr(&inline.callee);
                for param in &inline.parameters {
                    self.visit_expr(&param.arg);
                }
                for stmt in &inline.body {
                    self.visit_stmt(stmt);
                }
            }
            ExprIr::JsonStringifyPlainObject(json) => {
                self.bump();
                self.visit_expr(&json.callee);
                for (_, val) in &json.entries {
                    self.visit_expr(val);
                }
            }
            ExprIr::ConstantTableLookup(lookup) => {
                self.bump();
                self.visit_expr(&lookup.key);
            }
        }
    }
}

struct CallerInlineContext<'a> {
    caller_proof_owner: Option<&'a FunctionId>,
    caller_builtin_facts: Option<&'a [BuiltinEntryFactIr]>,
    caller_owned_env: &'a [crate::OwnedEnvBindingIr],
    caller_captured: &'a [crate::CapturedBindingIr],
    caller_local_decls: &'a BTreeSet<String>,
    candidates: &'a BTreeMap<FunctionId, InlineCandidate>,
    global_source_fns: &'a BTreeMap<String, FunctionId>,
    def_locations: &'a BTreeMap<FunctionId, FunctionDefLocation>,
    module_unwritten_fn_bindings: &'a BTreeSet<String>,
    is_module: bool,
    caller_preserves_tail_calls: bool,
    caller_nodes: usize,
    next_site_id: &'a mut usize,
    changed: bool,
}

fn count_block_nodes(block: &BlockIr) -> usize {
    block.statements.iter().map(count_stmt_nodes).sum()
}

fn count_stmt_nodes(stmt: &StatementIr) -> usize {
    let mut nodes = 1usize;
    match stmt {
        StatementIr::Empty
        | StatementIr::ModuleImportBinding(_)
        | StatementIr::AnnexBFunctionCopy { .. }
        | StatementIr::AsyncModuleInstantiation
        | StatementIr::Debugger
        | StatementIr::Break { .. }
        | StatementIr::Continue { .. } => {}
        StatementIr::Lexical { init, .. } => nodes += count_expr_nodes(init),
        StatementIr::Var(decls) => {
            for d in decls {
                if let Some(e) = &d.init {
                    nodes += count_expr_nodes(e);
                }
            }
        }
        StatementIr::DeclarationEvaluation(e)
        | StatementIr::Expression(e)
        | StatementIr::Throw(e)
        | StatementIr::Return(e)
        | StatementIr::GeneratorYield { value: e, .. }
        | StatementIr::AsyncAwait { value: e, .. } => nodes += count_expr_nodes(e),
        StatementIr::Block(b) => nodes += count_block_nodes(b),
        StatementIr::ModuleUnitOnce { block, .. } => nodes += count_block_nodes(block),
        StatementIr::SyncDisposableScope { body, .. } => nodes += count_block_nodes(body),
        StatementIr::LexicalBlock(stmts)
        | StatementIr::ParameterInitialization {
            statements: stmts, ..
        } => {
            nodes += stmts.iter().map(count_stmt_nodes).sum::<usize>();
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
            nodes += count_expr_nodes(condition) + count_stmt_nodes(then_branch);
            if let Some(eb) = else_branch {
                nodes += count_stmt_nodes(eb);
            }
        }
        StatementIr::While { condition, body } | StatementIr::DoWhile { body, condition } => {
            nodes += count_expr_nodes(condition) + count_stmt_nodes(body);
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
                    ForInitIr::Lexical { init, .. } => nodes += count_expr_nodes(init),
                    ForInitIr::LexicalBlock(bs) => {
                        for b in bs {
                            nodes += count_expr_nodes(&b.init);
                        }
                    }
                    ForInitIr::Var(ds) => {
                        for d in ds {
                            if let Some(e) = &d.init {
                                nodes += count_expr_nodes(e);
                            }
                        }
                    }
                    ForInitIr::Expression(e) => nodes += count_expr_nodes(e),
                    ForInitIr::Statements(ss) => {
                        nodes += ss.iter().map(count_stmt_nodes).sum::<usize>();
                    }
                    ForInitIr::SyncDisposable(_) | ForInitIr::AsyncDisposable(_) => {}
                }
            }
            if let Some(t) = test {
                nodes += count_expr_nodes(t);
            }
            if let Some(u) = update {
                nodes += count_expr_nodes(u);
            }
            nodes += count_stmt_nodes(body);
        }
        StatementIr::ForOfIterator { iterable, body, .. } => {
            nodes += count_expr_nodes(iterable) + count_stmt_nodes(body);
        }
        StatementIr::ForInArray { target, body, .. }
        | StatementIr::ForInString { target, body, .. }
        | StatementIr::ForInObject { target, body, .. } => {
            nodes += count_expr_nodes(target) + count_stmt_nodes(body);
        }
        StatementIr::Switch {
            discriminant,
            lexical_declarations,
            cases,
            ..
        } => {
            nodes += count_expr_nodes(discriminant);
            nodes += lexical_declarations
                .iter()
                .map(count_stmt_nodes)
                .sum::<usize>();
            for c in cases {
                if let Some(cond) = &c.condition {
                    nodes += count_expr_nodes(cond);
                }
                nodes += count_block_nodes(&c.body);
            }
        }
        StatementIr::Labelled { statement, .. } => {
            nodes += count_stmt_nodes(statement);
        }
        StatementIr::TryCatch {
            try_block,
            catch_block,
            ..
        } => {
            nodes += count_block_nodes(try_block) + count_block_nodes(catch_block);
        }
        StatementIr::TryFinally {
            try_block,
            finally_block,
            ..
        } => {
            nodes += count_block_nodes(try_block) + count_block_nodes(finally_block);
        }
        StatementIr::TryCatchFinally {
            try_block,
            catch_block,
            finally_block,
            ..
        } => {
            nodes += count_block_nodes(try_block)
                + count_block_nodes(catch_block)
                + count_block_nodes(finally_block);
        }
        _ => {
            visit_stmt_exprs_ro(stmt, &mut |e| nodes += count_expr_nodes(e));
        }
    }
    nodes
}

fn count_expr_nodes(expr: &TypedExpr) -> usize {
    let is_leaf = matches!(
        expr.expr,
        ExprIr::Undefined
            | ExprIr::ArrayHole
            | ExprIr::Null
            | ExprIr::Boolean(_)
            | ExprIr::Number(_)
            | ExprIr::BigInt(_)
            | ExprIr::WellKnownSymbol(_)
            | ExprIr::String(_)
            | ExprIr::Identifier(_)
            | ExprIr::GlobalPropertyRead { .. }
            | ExprIr::GlobalIdentifierRead { .. }
            | ExprIr::ExecutionGlobalObject
    );
    let mut nodes = usize::from(!is_leaf);
    if let ExprIr::GuardedInlineCall(inline) = &expr.expr {
        nodes += count_expr_nodes(&inline.callee);
        for p in &inline.parameters {
            nodes += count_expr_nodes(&p.arg);
        }
        nodes += inline.body.iter().map(count_stmt_nodes).sum::<usize>();
        return nodes;
    }
    visit_expr_children_ro(&expr.expr, &mut |child| nodes += count_expr_nodes(child));
    nodes
}

impl<'a> CallerInlineContext<'a> {
    fn inline_block(
        &mut self,
        block: &mut BlockIr,
        known_fns: &BTreeMap<String, KnownFnBinding>,
        active: &mut Vec<FunctionId>,
        depth: usize,
        env_depth: usize,
    ) {
        let next_env_depth = env_depth + usize::from(block.lexical_environment.is_some());
        for stmt in &mut block.statements {
            self.inline_stmt(stmt, known_fns, active, depth, next_env_depth);
        }
    }

    fn inline_stmt(
        &mut self,
        stmt: &mut StatementIr,
        known_fns: &BTreeMap<String, KnownFnBinding>,
        active: &mut Vec<FunctionId>,
        depth: usize,
        env_depth: usize,
    ) {
        match stmt {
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
                self.inline_block(block, known_fns, active, depth, env_depth);
            }
            StatementIr::ModuleUnitOnce { block, .. } => {
                self.inline_block(block, known_fns, active, depth, env_depth);
            }
            StatementIr::Lexical { init, .. } => {
                self.inline_expr(init, known_fns, active, depth, env_depth);
            }
            StatementIr::LexicalBlock(stmts)
            | StatementIr::ParameterInitialization {
                statements: stmts, ..
            } => {
                for s in stmts {
                    self.inline_stmt(s, known_fns, active, depth, env_depth);
                }
            }
            StatementIr::SyncDisposableScope { body, .. } => {
                self.inline_block(body, known_fns, active, depth, env_depth);
            }
            StatementIr::Var(decls) => {
                for decl in decls {
                    if let Some(init) = &mut decl.init {
                        self.inline_expr(init, known_fns, active, depth, env_depth);
                    }
                }
            }
            StatementIr::DeclarationEvaluation(e)
            | StatementIr::Expression(e)
            | StatementIr::Throw(e) => {
                self.inline_expr(e, known_fns, active, depth, env_depth);
            }
            StatementIr::Return(e) => {
                self.inline_expr_inner(
                    e,
                    known_fns,
                    active,
                    depth,
                    env_depth,
                    self.caller_preserves_tail_calls && depth == 0,
                );
            }
            StatementIr::GeneratorYield { value, .. } | StatementIr::AsyncAwait { value, .. } => {
                self.inline_expr(value, known_fns, active, depth, env_depth);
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
                    self.inline_for_init(init, known_fns, active, depth, env_depth);
                }
                if let Some(test) = test {
                    self.inline_expr(test, known_fns, active, depth, env_depth);
                }
                if let Some(update) = update {
                    self.inline_expr(update, known_fns, active, depth, env_depth);
                }
                for s in before_suspension {
                    self.inline_stmt(s, known_fns, active, depth, env_depth);
                }
                self.inline_stmt(suspension_statement, known_fns, active, depth, env_depth);
                for s in after_suspension {
                    self.inline_stmt(s, known_fns, active, depth, env_depth);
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
                self.inline_expr(condition, known_fns, active, depth, env_depth);
                for s in then_before_yield {
                    self.inline_stmt(s, known_fns, active, depth, env_depth);
                }
                if let Some(s) = then_yield_statement {
                    self.inline_stmt(s, known_fns, active, depth, env_depth);
                }
                for s in then_after_yield {
                    self.inline_stmt(s, known_fns, active, depth, env_depth);
                }
                for s in else_before_yield {
                    self.inline_stmt(s, known_fns, active, depth, env_depth);
                }
                if let Some(s) = else_yield_statement {
                    self.inline_stmt(s, known_fns, active, depth, env_depth);
                }
                for s in else_after_yield {
                    self.inline_stmt(s, known_fns, active, depth, env_depth);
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
                self.inline_expr(condition, known_fns, active, depth, env_depth);
                self.inline_stmt(then_branch, known_fns, active, depth, env_depth);
                if let Some(eb) = else_branch {
                    self.inline_stmt(eb, known_fns, active, depth, env_depth);
                }
            }
            StatementIr::While { condition, body } | StatementIr::DoWhile { body, condition } => {
                self.inline_expr(condition, known_fns, active, depth, env_depth);
                self.inline_stmt(body, known_fns, active, depth, env_depth);
            }
            StatementIr::For {
                init,
                test,
                update,
                body,
                lexical_environment,
            } => {
                let next_env = env_depth + usize::from(lexical_environment.is_some());
                if let Some(init) = init {
                    self.inline_for_init(init, known_fns, active, depth, next_env);
                }
                if let Some(test) = test {
                    self.inline_expr(test, known_fns, active, depth, next_env);
                }
                if let Some(update) = update {
                    self.inline_expr(update, known_fns, active, depth, next_env);
                }
                self.inline_stmt(body, known_fns, active, depth, next_env);
            }
            StatementIr::ForOfIterator {
                iterable,
                body,
                lexical_environment,
                ..
            } => {
                self.inline_expr(iterable, known_fns, active, depth, env_depth);
                let next_env = env_depth
                    + usize::from(
                        lexical_environment
                            .as_ref()
                            .is_some_and(|env| env.iteration_environment.is_some()),
                    );
                self.inline_stmt(body, known_fns, active, depth, next_env);
            }
            StatementIr::ForInArray {
                target,
                body,
                lexical_environment,
                ..
            }
            | StatementIr::ForInString {
                target,
                body,
                lexical_environment,
                ..
            }
            | StatementIr::ForInObject {
                target,
                body,
                lexical_environment,
                ..
            } => {
                self.inline_expr(target, known_fns, active, depth, env_depth);
                let next_env = env_depth
                    + usize::from(
                        lexical_environment
                            .as_ref()
                            .is_some_and(|env| env.iteration_environment.is_some()),
                    );
                self.inline_stmt(body, known_fns, active, depth, next_env);
            }
            StatementIr::Switch {
                discriminant,
                lexical_environment,
                lexical_declarations,
                cases,
            } => {
                self.inline_expr(discriminant, known_fns, active, depth, env_depth);
                let next_env = env_depth + usize::from(lexical_environment.is_some());
                for decl in lexical_declarations {
                    self.inline_stmt(decl, known_fns, active, depth, next_env);
                }
                for case in cases {
                    if let Some(cond) = &mut case.condition {
                        self.inline_expr(cond, known_fns, active, depth, next_env);
                    }
                    self.inline_block(&mut case.body, known_fns, active, depth, next_env);
                }
            }
            StatementIr::Labelled { statement, .. } => {
                self.inline_stmt(statement, known_fns, active, depth, env_depth);
            }
            StatementIr::TryCatch {
                try_block,
                catch_parameter_environment,
                catch_block,
                ..
            } => {
                self.inline_block(try_block, known_fns, active, depth, env_depth);
                let catch_env = env_depth + usize::from(catch_parameter_environment.is_some());
                self.inline_block(catch_block, known_fns, active, depth, catch_env);
            }
            StatementIr::TryFinally {
                try_block,
                finally_block,
                ..
            } => {
                self.inline_block(try_block, known_fns, active, depth, env_depth);
                self.inline_block(finally_block, known_fns, active, depth, env_depth);
            }
            StatementIr::TryCatchFinally {
                try_block,
                catch_parameter_environment,
                catch_block,
                finally_block,
                ..
            } => {
                self.inline_block(try_block, known_fns, active, depth, env_depth);
                let catch_env = env_depth + usize::from(catch_parameter_environment.is_some());
                self.inline_block(catch_block, known_fns, active, depth, catch_env);
                self.inline_block(finally_block, known_fns, active, depth, env_depth);
            }
        }
    }

    fn inline_for_init(
        &mut self,
        init: &mut ForInitIr,
        known_fns: &BTreeMap<String, KnownFnBinding>,
        active: &mut Vec<FunctionId>,
        depth: usize,
        env_depth: usize,
    ) {
        match init {
            ForInitIr::Lexical { init, .. } => {
                self.inline_expr(init, known_fns, active, depth, env_depth);
            }
            ForInitIr::LexicalBlock(bindings) => {
                for b in bindings {
                    self.inline_expr(&mut b.init, known_fns, active, depth, env_depth);
                }
            }
            ForInitIr::Var(decls) => {
                for d in decls {
                    if let Some(e) = &mut d.init {
                        self.inline_expr(e, known_fns, active, depth, env_depth);
                    }
                }
            }
            ForInitIr::Expression(e) => {
                self.inline_expr(e, known_fns, active, depth, env_depth);
            }
            ForInitIr::Statements(stmts) => {
                for s in stmts {
                    self.inline_stmt(s, known_fns, active, depth, env_depth);
                }
            }
            ForInitIr::SyncDisposable(_) | ForInitIr::AsyncDisposable(_) => {}
        }
    }

    fn inline_expr(
        &mut self,
        expr: &mut TypedExpr,
        known_fns: &BTreeMap<String, KnownFnBinding>,
        active: &mut Vec<FunctionId>,
        depth: usize,
        env_depth: usize,
    ) {
        self.inline_expr_inner(expr, known_fns, active, depth, env_depth, false);
    }

    fn inline_expr_inner(
        &mut self,
        expr: &mut TypedExpr,
        known_fns: &BTreeMap<String, KnownFnBinding>,
        active: &mut Vec<FunctionId>,
        depth: usize,
        env_depth: usize,
        in_tail_position: bool,
    ) {
        // First recurse into existing `GuardedInlineCall` bodies with propagated
        // callback parameter knowledge (Round 2 / Round 3), WITHOUT touching
        // `fallback_args` so cold fallbacks stay compact.
        if let ExprIr::GuardedInlineCall(inline) = &mut expr.expr {
            self.inline_expr(&mut inline.callee, known_fns, active, depth, env_depth);
            for param in &mut inline.parameters {
                self.inline_expr(&mut param.arg, known_fns, active, depth, env_depth);
            }
            if depth < MAX_INLINE_DEPTH {
                let mut body_known = known_fns.clone();
                let mut body_writes = BTreeSet::new();
                collect_written_names_in_stmts(&inline.body, &mut body_writes);
                for param in &inline.parameters {
                    if body_writes.contains(&param.binding) {
                        continue;
                    }
                    if let Some(kb) = self.known_fn_from_arg(&param.arg, known_fns) {
                        body_known.insert(param.binding.clone(), kb);
                    }
                }
                active.push(inline.target_id.clone());
                for stmt in &mut inline.body {
                    self.inline_stmt(stmt, &body_known, active, depth + 1, env_depth);
                }
                active.pop();
            }
            return;
        }

        // Do not rewrite calls inside optional property/call chains so their
        // ordered short-circuit IR remains compact and untouched.
        if matches!(expr.expr, ExprIr::OptionalPropertyChain { .. }) {
            return;
        }

        // Recurse into children of other expressions first (post-order within a
        // single expression so arguments are processed cleanly), propagating
        // strict tail position only to ECMA-262 15.10.2 tail subexpressions.
        if in_tail_position {
            match &mut expr.expr {
                ExprIr::Conditional {
                    condition,
                    then_expr,
                    else_expr,
                } => {
                    self.inline_expr(condition, known_fns, active, depth, env_depth);
                    self.inline_expr_inner(then_expr, known_fns, active, depth, env_depth, true);
                    self.inline_expr_inner(else_expr, known_fns, active, depth, env_depth, true);
                }
                ExprIr::LogicalShortCircuit { lhs, rhs, .. } => {
                    self.inline_expr(lhs, known_fns, active, depth, env_depth);
                    self.inline_expr_inner(rhs, known_fns, active, depth, env_depth, true);
                }
                ExprIr::Comma { lhs, rhs } => {
                    self.inline_expr(lhs, known_fns, active, depth, env_depth);
                    self.inline_expr_inner(rhs, known_fns, active, depth, env_depth, true);
                }
                ExprIr::MaterializeBinding { value, body, .. } => {
                    self.inline_expr(value, known_fns, active, depth, env_depth);
                    self.inline_expr_inner(body, known_fns, active, depth, env_depth, true);
                }
                _ => {
                    super::map_expr_children_mut(&mut expr.expr, &mut |child| {
                        self.inline_expr(child, known_fns, active, depth, env_depth);
                    });
                }
            }
        } else {
            super::map_expr_children_mut(&mut expr.expr, &mut |child| {
                self.inline_expr(child, known_fns, active, depth, env_depth);
            });
        }

        if depth >= MAX_INLINE_DEPTH {
            return;
        }

        // Attempt to inline an ordinary non-method `CallIndirect`.
        let ExprIr::CallIndirect {
            direct_eval: None,
            callee,
            this_arg: None,
            args,
            static_regexp_compilation: None,
        } = &mut expr.expr
        else {
            return;
        };

        if args.iter().any(|arg| {
            matches!(
                arg.expr,
                ExprIr::SpreadArgument(_) | ExprIr::CapturedArgumentList(_)
            )
        }) {
            return;
        }

        let Some((target_id, direct, from_known_param)) =
            self.resolve_call_target(callee, known_fns)
        else {
            return;
        };

        if active.contains(&target_id) {
            return;
        }

        let Some((callee_fn, callee_nodes)) = self.select_callee_template(&target_id) else {
            return;
        };

        if self.caller_nodes.saturating_add(callee_nodes) > MAX_CALLER_NODES {
            return;
        }

        // Leave trivial straight-line `ClosedLocalCall`s that AOT's dedicated
        // `SmallInlineBodyIr` path already handles directly as `CallIndirect`.
        if callee.function_targets.proves_closed_local_call()
            && SmallInlineBodyIr::for_function(callee_fn).is_some()
        {
            return;
        }

        if !self.captures_compatible(callee_fn, &target_id, callee, env_depth) {
            return;
        }

        // If `callee` was a substituted callback parameter whose target is a
        // proven closed local call inside this caller, upgrade its target
        // knowledge so downstream passes & tests see `ClosedLocalCall`.
        let mut inlined_callee = (**callee).clone();
        if direct && from_known_param {
            inlined_callee.function_targets = FunctionTargetKnowledge::ClosedLocalCall(
                ClosedLocalCallTargetIr::new(target_id.clone()),
            );
        }

        let site_id = *self.next_site_id;
        *self.next_site_id += 1;

        let inlined = build_guarded_inline_call(site_id, inlined_callee, callee_fn, args, direct);
        // Never inline a non-Closed callee into a strict-mode proper tail call:
        // wrapping a body that itself calls functions inside a GuardedInlineCall
        // cleanup frame would defeat PTC (e.g. mutual recursion via Math.imul).
        if in_tail_position && inlined.effects != InlineCallEffects::Closed {
            return;
        }

        let outer_info = if direct {
            refine_direct_return_info(expr.value_info(), &inlined.value_info)
        } else {
            expr.value_info()
        };
        *expr = TypedExpr::from_info(outer_info, ExprIr::GuardedInlineCall(Box::new(inlined)));
        self.caller_nodes = self.caller_nodes.saturating_add(callee_nodes);
        self.changed = true;
    }

    fn select_callee_template(&self, target_id: &FunctionId) -> Option<(&'a FunctionIr, usize)> {
        let candidate = self.candidates.get(target_id)?;
        if candidate.required_facts.is_empty() {
            return Some((&candidate.guarded, candidate.guarded_nodes));
        }
        if let Some(caller_facts) = self.caller_builtin_facts {
            if candidate
                .required_facts
                .iter()
                .all(|fact| caller_facts.contains(fact))
            {
                return Some((&candidate.guarded, candidate.guarded_nodes));
            }
        }
        candidate
            .proof_free
            .as_ref()
            .map(|(pf, nodes)| (pf, *nodes))
    }

    fn known_fn_from_arg(
        &self,
        arg: &TypedExpr,
        known_fns: &BTreeMap<String, KnownFnBinding>,
    ) -> Option<KnownFnBinding> {
        match &arg.expr {
            ExprIr::FunctionValue(fid) if self.candidates.contains_key(fid) => {
                Some(KnownFnBinding {
                    target_id: fid.clone(),
                    is_direct: true,
                })
            }
            ExprIr::Identifier(name) => {
                if let Some(kb) = known_fns.get(name) {
                    return Some(kb.clone());
                }
                if arg.kind == ValueKind::Function {
                    let fid = arg.function_targets.exact_single_target()?;
                    if self.candidates.contains_key(fid) {
                        let is_direct = arg.function_targets.proves_closed_local_call()
                            || (self.is_module && self.module_unwritten_fn_bindings.contains(name));
                        return Some(KnownFnBinding {
                            target_id: fid.clone(),
                            is_direct,
                        });
                    }
                }
                None
            }
            ExprIr::GlobalPropertyRead { name } | ExprIr::GlobalIdentifierRead { name } => {
                if let Some(fid) = self.global_source_fns.get(name) {
                    return Some(KnownFnBinding {
                        target_id: fid.clone(),
                        is_direct: false,
                    });
                }
                if arg.kind == ValueKind::Function {
                    let fid = arg.function_targets.exact_single_target()?;
                    if self.candidates.contains_key(fid) {
                        return Some(KnownFnBinding {
                            target_id: fid.clone(),
                            is_direct: false,
                        });
                    }
                }
                None
            }
            _ => {
                if arg.kind == ValueKind::Function {
                    let fid = arg.function_targets.exact_single_target()?;
                    if self.candidates.contains_key(fid) {
                        return Some(KnownFnBinding {
                            target_id: fid.clone(),
                            is_direct: false,
                        });
                    }
                }
                None
            }
        }
    }

    fn resolve_call_target(
        &self,
        callee: &TypedExpr,
        known_fns: &BTreeMap<String, KnownFnBinding>,
    ) -> Option<(FunctionId, bool, bool)> {
        if callee.function_targets.proves_closed_local_call() {
            let fid = callee.function_targets.exact_single_target()?.clone();
            return Some((fid, true, false));
        }
        if let ExprIr::FunctionValue(fid) = &callee.expr {
            return Some((fid.clone(), true, false));
        }
        if let ExprIr::Identifier(name) = &callee.expr {
            if let Some(kb) = known_fns.get(name) {
                return Some((kb.target_id.clone(), kb.is_direct, true));
            }
        }
        if let ExprIr::GlobalPropertyRead { name } | ExprIr::GlobalIdentifierRead { name } =
            &callee.expr
        {
            if let Some(fid) = self.global_source_fns.get(name) {
                return Some((fid.clone(), false, false));
            }
        }
        if callee.kind != ValueKind::Function {
            return None;
        }
        let fid = callee.function_targets.exact_single_target()?.clone();
        let is_module_direct = self.is_module
            && match &callee.expr {
                ExprIr::Identifier(name) => self.module_unwritten_fn_bindings.contains(name),
                ExprIr::ModuleBindingRead(_) => false,
                _ => false,
            };
        Some((fid, is_module_direct, false))
    }

    fn captures_compatible(
        &self,
        callee_fn: &FunctionIr,
        target_id: &FunctionId,
        callee_expr: &TypedExpr,
        call_env_depth: usize,
    ) -> bool {
        if callee_fn.captured_bindings.is_empty() {
            return true;
        }
        // Only inline capturing closures into a caller where every live capture
        // is statically proven to resolve to the exact same cell with no shadowing.
        let def_loc = self.def_locations.get(target_id);
        let defined_directly_in_caller = def_loc.is_some_and(|loc| {
            loc.occurrences == 1
                && loc.env_depth == 0
                && loc.owner_fn_id.as_ref() == self.caller_proof_owner
        });
        let closed_local_proof = callee_expr.function_targets.proves_closed_local_call();

        if !defined_directly_in_caller && !closed_local_proof {
            return false;
        }

        let callee_own_hop = u32::from(!callee_fn.owned_env_bindings.is_empty());
        let caller_own_hop = u32::from(!self.caller_owned_env.is_empty());

        for capture in &callee_fn.captured_bindings {
            if capture.dead_after_folding {
                continue;
            }
            if capture.initialization != CapturedBindingInitializationIr::BeforeAnyReference {
                return false;
            }
            if defined_directly_in_caller {
                // Distance from `callee_fn`'s body root to `caller`'s own
                // activation environment is `callee_own_hop` (0 when callee has
                // no own activation record, 1 when callee has sloppy param slots).
                if capture.hops == callee_own_hop
                    && call_env_depth == 0
                    && self
                        .caller_owned_env
                        .iter()
                        .any(|b| b.name == capture.name && b.slot == capture.slot)
                {
                    continue;
                }
                // Or if `callee_fn` captures an ancestor of `caller_fn`,
                // `capture.hops == cc.hops + callee_own_hop` across all four
                // combinations of `(caller_own_hop, callee_own_hop)`.
                if !self.caller_local_decls.contains(&capture.name)
                    && self.caller_captured.iter().any(|cc| {
                        cc.name == capture.name
                            && cc.slot == capture.slot
                            && capture.hops == cc.hops + callee_own_hop
                    })
                {
                    continue;
                }
                return false;
            } else {
                // Sibling `ClosedLocalCall`: lowering already verified lexical
                // environment agreement; verify the capture is bound in caller.
                let in_caller_env = capture.hops == callee_own_hop
                    && call_env_depth == 0
                    && self
                        .caller_owned_env
                        .iter()
                        .any(|b| b.name == capture.name && b.slot == capture.slot);
                let in_caller_captures = !self.caller_local_decls.contains(&capture.name)
                    && self.caller_captured.iter().any(|cc| {
                        cc.name == capture.name
                            && cc.slot == capture.slot
                            && capture.hops + caller_own_hop == cc.hops + callee_own_hop
                    });
                if !in_caller_env && !in_caller_captures {
                    return false;
                }
            }
        }
        true
    }
}

fn refine_direct_return_info(call_info: ValueInfo, body_info: &ValueInfo) -> ValueInfo {
    let possible_kinds = call_info
        .possible_kinds
        .intersection(body_info.possible_kinds);
    let possible_kinds = if possible_kinds == KindSet::EMPTY {
        call_info.possible_kinds
    } else {
        possible_kinds
    };
    let kind = possible_kinds.as_value_kind();
    let heap_shape = call_info
        .heap_shape
        .or_else(|| body_info.heap_shape.clone());
    let function_targets = if call_info.function_targets.exact_targets().is_some() {
        call_info.function_targets
    } else {
        body_info.function_targets.clone()
    };
    ValueInfo {
        kind,
        possible_kinds,
        heap_shape,
        function_targets,
    }
}

fn build_guarded_inline_call(
    site_id: usize,
    callee: TypedExpr,
    callee_fn: &FunctionIr,
    args: &[TypedExpr],
    direct: bool,
) -> GuardedInlineCallIr {
    let return_label = format!("$inl.{site_id}.ret");
    let result_binding = format!("$inl.{site_id}.result");

    let mut rename_map = BTreeMap::<String, String>::new();
    let mut local_bindings = Vec::<LocalBindingIr>::new();
    let mut seen_locals = BTreeSet::<String>::new();

    let mut push_local = |name: String, mode: BindingMode, kind: ValueKind| {
        if seen_locals.insert(name.clone()) {
            local_bindings.push(LocalBindingIr { name, mode, kind });
        }
    };

    push_local(result_binding.clone(), BindingMode::Let, ValueKind::Dynamic);

    // Track which parameter names are written inside the callee body so
    // mutated params get `ValueKind::Dynamic`.
    let mut callee_writes = BTreeSet::new();
    collect_written_names_in_stmts(&callee_fn.body.statements, &mut callee_writes);

    let mut parameters = Vec::with_capacity(callee_fn.params.len().max(args.len()));
    for (idx, param) in callee_fn.params.iter().enumerate() {
        let fresh = format!("$inl.{site_id}.{}", param.name);
        rename_map.insert(param.name.clone(), fresh.clone());
        let arg = args.get(idx).cloned().unwrap_or_else(TypedExpr::undefined);
        let kind = if callee_writes.contains(&param.name) {
            ValueKind::Dynamic
        } else {
            arg.kind
        };
        push_local(fresh.clone(), BindingMode::Let, kind);
        parameters.push(InlinedParameterIr {
            binding: fresh,
            arg,
        });
    }
    // Evaluate any extra arguments left-to-right into fresh discard locals so
    // side effects in surplus arguments are never dropped.
    for (idx, extra) in args.iter().enumerate().skip(callee_fn.params.len()) {
        let fresh = format!("$inl.{site_id}.extra.{idx}");
        push_local(fresh.clone(), BindingMode::Let, ValueKind::Dynamic);
        parameters.push(InlinedParameterIr {
            binding: fresh,
            arg: extra.clone(),
        });
    }

    // Collect every local declaration inside `callee_fn.body` (excluding
    // captured bindings, which remain pointing directly at the enclosing cell!).
    let captured_names: BTreeSet<&str> = callee_fn
        .captured_bindings
        .iter()
        .map(|c| c.name.as_str())
        .collect();
    let mut body_decls = Vec::<(String, BindingMode, ValueKind)>::new();
    collect_local_declarations_in_stmts(&callee_fn.body.statements, &mut body_decls);
    for (orig_name, mode, kind) in body_decls {
        if captured_names.contains(orig_name.as_str()) {
            continue;
        }
        let fresh = rename_map
            .entry(orig_name.clone())
            .or_insert_with(|| format!("$inl.{site_id}.{orig_name}"))
            .clone();
        let effective_kind = if mode == BindingMode::Const && !callee_writes.contains(&orig_name) {
            kind
        } else {
            ValueKind::Dynamic
        };
        push_local(fresh, mode, effective_kind);
    }

    // Also collect temp bindings from `MaterializeBinding` and `ForInOf` TDZ
    // binding names inside `callee_fn.body`.
    let mut temp_bindings = BTreeSet::new();
    collect_materialize_and_tdz_bindings_in_stmts(&callee_fn.body.statements, &mut temp_bindings);
    for temp in temp_bindings {
        if !captured_names.contains(temp.as_str()) {
            rename_map
                .entry(temp.clone())
                .or_insert_with(|| format!("$inl.{site_id}.{temp}"));
        }
    }

    // Alpha-rename statements, labels, and rewrite every `Return(e)` into
    // `AssignIdentifier(result_binding, e); Break(Some(return_label))`.
    let mut rewriter = InlineBodyRewriter {
        site_id,
        rename_map: &rename_map,
        return_label: &return_label,
        result_binding: &result_binding,
        returned_info: None,
        has_observable_effect: false,
    };
    let body = rewriter.rewrite_stmts(&callee_fn.body.statements);
    let can_fallthrough = !stmts_definitely_terminate(&callee_fn.body.statements);
    let value_info = match (rewriter.returned_info, can_fallthrough) {
        (Some(info), false) => info,
        (Some(info), true) => merge_value_infos(info, ValueInfo::undefined()),
        (None, _) => ValueInfo::undefined(),
    };
    let effects = if !rewriter.has_observable_effect {
        InlineCallEffects::Closed
    } else if callee_fn.strict {
        InlineCallEffects::StrictActivation
    } else {
        InlineCallEffects::SloppyActivation
    };
    let fallback_args =
        if !direct || (!callee_fn.strict && effects == InlineCallEffects::SloppyActivation) {
            args.to_vec()
        } else {
            Vec::new()
        };

    GuardedInlineCallIr {
        callee,
        target_id: callee_fn.id.clone(),
        direct,
        parameters,
        local_bindings,
        body,
        return_label,
        result_binding,
        strict: callee_fn.strict,
        effects,
        fallback_args,
        value_info,
    }
}

fn stmts_definitely_terminate(stmts: &[StatementIr]) -> bool {
    stmts.iter().any(stmt_definitely_terminates)
}

fn stmt_definitely_terminates(stmt: &StatementIr) -> bool {
    match stmt {
        StatementIr::Return(_) | StatementIr::Throw(_) => true,
        StatementIr::Block(b) => stmts_definitely_terminate(&b.statements),
        StatementIr::LexicalBlock(stmts) => stmts_definitely_terminate(stmts),
        StatementIr::If {
            then_branch,
            else_branch: Some(else_branch),
            ..
        } => stmt_definitely_terminates(then_branch) && stmt_definitely_terminates(else_branch),
        _ => false,
    }
}

struct InlineBodyRewriter<'a> {
    site_id: usize,
    rename_map: &'a BTreeMap<String, String>,
    return_label: &'a str,
    result_binding: &'a str,
    returned_info: Option<ValueInfo>,
    has_observable_effect: bool,
}

impl InlineBodyRewriter<'_> {
    fn rename_name(&self, name: &str) -> String {
        self.rename_map
            .get(name)
            .cloned()
            .unwrap_or_else(|| name.to_string())
    }

    fn rename_label(&self, label: &str) -> String {
        format!("$inl.{}.lbl.{label}", self.site_id)
    }

    fn record_return_info(&mut self, info: ValueInfo) {
        self.returned_info = Some(match self.returned_info.take() {
            None => info,
            Some(prev) => merge_value_infos(prev, info),
        });
    }

    fn rewrite_block(&mut self, block: &BlockIr) -> BlockIr {
        BlockIr {
            statements: self.rewrite_stmts(&block.statements),
            result_kind: block.result_kind,
            lexical_environment: block.lexical_environment.clone(),
        }
    }

    fn rewrite_stmts(&mut self, stmts: &[StatementIr]) -> Vec<StatementIr> {
        let mut out = Vec::with_capacity(stmts.len());
        for stmt in stmts {
            match stmt {
                StatementIr::Return(expr) => {
                    let rewritten = self.rewrite_expr(expr);
                    let info = rewritten.value_info();
                    self.record_return_info(info.clone());
                    out.push(StatementIr::Expression(TypedExpr::from_info(
                        info,
                        ExprIr::AssignIdentifier {
                            name: self.result_binding.to_string(),
                            value: Box::new(rewritten),
                        },
                    )));
                    out.push(StatementIr::Break {
                        label: Some(self.return_label.to_string()),
                    });
                }
                other => out.push(self.rewrite_stmt(other)),
            }
        }
        out
    }

    fn rewrite_stmt(&mut self, stmt: &StatementIr) -> StatementIr {
        match stmt {
            StatementIr::Empty => StatementIr::Empty,
            StatementIr::Return(expr) => {
                let rewritten = self.rewrite_expr(expr);
                let info = rewritten.value_info();
                self.record_return_info(info.clone());
                StatementIr::Block(BlockIr {
                    statements: vec![
                        StatementIr::Expression(TypedExpr::from_info(
                            info,
                            ExprIr::AssignIdentifier {
                                name: self.result_binding.to_string(),
                                value: Box::new(rewritten),
                            },
                        )),
                        StatementIr::Break {
                            label: Some(self.return_label.to_string()),
                        },
                    ],
                    result_kind: ValueKind::Undefined,
                    lexical_environment: None,
                })
            }
            StatementIr::Lexical { mode, name, init } => StatementIr::Lexical {
                mode: *mode,
                name: self.rename_name(name),
                init: self.rewrite_expr(init),
            },
            StatementIr::LexicalBlock(stmts) => {
                StatementIr::LexicalBlock(self.rewrite_stmts(stmts))
            }
            StatementIr::Var(decls) => StatementIr::Var(
                decls
                    .iter()
                    .map(|d| crate::VarDeclaratorIr {
                        name: self.rename_name(&d.name),
                        init: d.init.as_ref().map(|e| self.rewrite_expr(e)),
                    })
                    .collect(),
            ),
            StatementIr::DeclarationEvaluation(e) => {
                StatementIr::DeclarationEvaluation(self.rewrite_expr(e))
            }
            StatementIr::Expression(e) => StatementIr::Expression(self.rewrite_expr(e)),
            StatementIr::Throw(e) => {
                self.has_observable_effect = true;
                StatementIr::Throw(self.rewrite_expr(e))
            }
            StatementIr::Block(block) => StatementIr::Block(self.rewrite_block(block)),
            StatementIr::If {
                condition,
                then_branch,
                else_branch,
            } => StatementIr::If {
                condition: self.rewrite_expr(condition),
                then_branch: Box::new(self.rewrite_stmt(then_branch)),
                else_branch: else_branch
                    .as_ref()
                    .map(|eb| Box::new(self.rewrite_stmt(eb))),
            },
            StatementIr::While { condition, body } => {
                self.has_observable_effect = true;
                StatementIr::While {
                    condition: self.rewrite_expr(condition),
                    body: Box::new(self.rewrite_stmt(body)),
                }
            }
            StatementIr::DoWhile { body, condition } => {
                self.has_observable_effect = true;
                StatementIr::DoWhile {
                    body: Box::new(self.rewrite_stmt(body)),
                    condition: self.rewrite_expr(condition),
                }
            }
            StatementIr::For {
                init,
                test,
                update,
                body,
                lexical_environment,
            } => {
                self.has_observable_effect = true;
                StatementIr::For {
                    init: init.as_ref().map(|i| self.rewrite_for_init(i)),
                    test: test.as_ref().map(|e| self.rewrite_expr(e)),
                    update: update.as_ref().map(|e| self.rewrite_expr(e)),
                    body: Box::new(self.rewrite_stmt(body)),
                    lexical_environment: lexical_environment.clone(),
                }
            }
            StatementIr::ForOfIterator {
                head,
                iterable,
                body,
                lexical_environment,
            } => {
                self.has_observable_effect = true;
                let head = match head {
                    ForOfIteratorHeadIr::Assignment {
                        binding,
                        async_plan,
                        protocol,
                    } => ForOfIteratorHeadIr::Assignment {
                        binding: crate::ForOfAssignmentIr {
                            mode: binding.mode,
                            name: self.rename_name(&binding.name),
                        },
                        async_plan: async_plan.clone(),
                        protocol: *protocol,
                    },
                    other => other.clone(),
                };
                StatementIr::ForOfIterator {
                    head,
                    iterable: self.rewrite_expr(iterable),
                    body: Box::new(self.rewrite_stmt(body)),
                    lexical_environment: lexical_environment.as_ref().map(|env| {
                        crate::ForInOfEnvironmentIr {
                            tdz_environment: env.tdz_environment.clone(),
                            iteration_environment: env.iteration_environment.clone(),
                            tdz_binding_names: env
                                .tdz_binding_names
                                .iter()
                                .map(|n| self.rename_name(n))
                                .collect(),
                        }
                    }),
                }
            }
            StatementIr::ForInArray {
                mode,
                name,
                target,
                body,
                lexical_environment,
            } => {
                self.has_observable_effect = true;
                StatementIr::ForInArray {
                    mode: *mode,
                    name: self.rename_name(name),
                    target: self.rewrite_expr(target),
                    body: Box::new(self.rewrite_stmt(body)),
                    lexical_environment: lexical_environment.as_ref().map(|env| {
                        crate::ForInOfEnvironmentIr {
                            tdz_environment: env.tdz_environment.clone(),
                            iteration_environment: env.iteration_environment.clone(),
                            tdz_binding_names: env
                                .tdz_binding_names
                                .iter()
                                .map(|n| self.rename_name(n))
                                .collect(),
                        }
                    }),
                }
            }
            StatementIr::ForInString {
                mode,
                name,
                target,
                body,
                lexical_environment,
            } => {
                self.has_observable_effect = true;
                StatementIr::ForInString {
                    mode: *mode,
                    name: self.rename_name(name),
                    target: self.rewrite_expr(target),
                    body: Box::new(self.rewrite_stmt(body)),
                    lexical_environment: lexical_environment.as_ref().map(|env| {
                        crate::ForInOfEnvironmentIr {
                            tdz_environment: env.tdz_environment.clone(),
                            iteration_environment: env.iteration_environment.clone(),
                            tdz_binding_names: env
                                .tdz_binding_names
                                .iter()
                                .map(|n| self.rename_name(n))
                                .collect(),
                        }
                    }),
                }
            }
            StatementIr::ForInObject {
                mode,
                name,
                target,
                body,
                lexical_environment,
            } => {
                self.has_observable_effect = true;
                StatementIr::ForInObject {
                    mode: *mode,
                    name: self.rename_name(name),
                    target: self.rewrite_expr(target),
                    body: Box::new(self.rewrite_stmt(body)),
                    lexical_environment: lexical_environment.as_ref().map(|env| {
                        crate::ForInOfEnvironmentIr {
                            tdz_environment: env.tdz_environment.clone(),
                            iteration_environment: env.iteration_environment.clone(),
                            tdz_binding_names: env
                                .tdz_binding_names
                                .iter()
                                .map(|n| self.rename_name(n))
                                .collect(),
                        }
                    }),
                }
            }
            StatementIr::Switch {
                discriminant,
                lexical_environment,
                lexical_declarations,
                cases,
            } => StatementIr::Switch {
                discriminant: self.rewrite_expr(discriminant),
                lexical_environment: lexical_environment.clone(),
                lexical_declarations: self.rewrite_stmts(lexical_declarations),
                cases: cases
                    .iter()
                    .map(|c| crate::SwitchCaseIr {
                        condition: c.condition.as_ref().map(|e| self.rewrite_expr(e)),
                        body: self.rewrite_block(&c.body),
                    })
                    .collect(),
            },
            StatementIr::Labelled {
                labels,
                statement,
                async_plan,
            } => StatementIr::Labelled {
                labels: labels.iter().map(|l| self.rename_label(l)).collect(),
                statement: Box::new(self.rewrite_stmt(statement)),
                async_plan: *async_plan,
            },
            StatementIr::Break { label } => StatementIr::Break {
                label: label.as_ref().map(|l| self.rename_label(l)),
            },
            StatementIr::Continue { label } => StatementIr::Continue {
                label: label.as_ref().map(|l| self.rename_label(l)),
            },
            other => other.clone(),
        }
    }

    fn rewrite_for_init(&mut self, init: &ForInitIr) -> ForInitIr {
        match init {
            ForInitIr::Lexical { mode, name, init } => ForInitIr::Lexical {
                mode: *mode,
                name: self.rename_name(name),
                init: self.rewrite_expr(init),
            },
            ForInitIr::LexicalBlock(bindings) => ForInitIr::LexicalBlock(
                bindings
                    .iter()
                    .map(|b| crate::ForLexicalInitIr {
                        mode: b.mode,
                        name: self.rename_name(&b.name),
                        init: self.rewrite_expr(&b.init),
                    })
                    .collect(),
            ),
            ForInitIr::Var(decls) => ForInitIr::Var(
                decls
                    .iter()
                    .map(|d| crate::VarDeclaratorIr {
                        name: self.rename_name(&d.name),
                        init: d.init.as_ref().map(|e| self.rewrite_expr(e)),
                    })
                    .collect(),
            ),
            ForInitIr::Expression(e) => ForInitIr::Expression(self.rewrite_expr(e)),
            ForInitIr::Statements(stmts) => ForInitIr::Statements(self.rewrite_stmts(stmts)),
            other => other.clone(),
        }
    }

    fn rewrite_property_key(&mut self, key: &PropertyKeyIr) -> PropertyKeyIr {
        match key {
            PropertyKeyIr::StaticString(s) => PropertyKeyIr::StaticString(s.clone()),
            PropertyKeyIr::ArrayLength => PropertyKeyIr::ArrayLength,
            PropertyKeyIr::StringExpr(e) => {
                PropertyKeyIr::StringExpr(Box::new(self.rewrite_expr(e)))
            }
            PropertyKeyIr::ArrayIndex(e) => {
                PropertyKeyIr::ArrayIndex(Box::new(self.rewrite_expr(e)))
            }
        }
    }

    fn rewrite_destructuring_target(
        &mut self,
        target: &DestructuringTargetIr,
    ) -> DestructuringTargetIr {
        match target {
            DestructuringTargetIr::Binding { mode, name } => DestructuringTargetIr::Binding {
                mode: *mode,
                name: self.rename_name(name),
            },
            DestructuringTargetIr::AssignmentProperty {
                target,
                key,
                strictness,
            } => DestructuringTargetIr::AssignmentProperty {
                target: self.rewrite_expr(target),
                key: match key {
                    DestructuringPropertyKeyIr::Static(s) => {
                        DestructuringPropertyKeyIr::Static(s.clone())
                    }
                    DestructuringPropertyKeyIr::Computed(e) => {
                        DestructuringPropertyKeyIr::Computed(self.rewrite_expr(e))
                    }
                },
                strictness: *strictness,
            },
            DestructuringTargetIr::NestedArray(p) => {
                DestructuringTargetIr::NestedArray(Box::new(self.rewrite_array_pattern(p)))
            }
            DestructuringTargetIr::NestedObject(p) => {
                DestructuringTargetIr::NestedObject(Box::new(self.rewrite_object_pattern(p)))
            }
            other => other.clone(),
        }
    }

    fn rewrite_array_pattern(
        &mut self,
        pattern: &ArrayDestructuringPatternIr,
    ) -> ArrayDestructuringPatternIr {
        ArrayDestructuringPatternIr {
            elements: pattern
                .elements
                .iter()
                .map(|el| match el {
                    ArrayDestructuringElementIr::Elision => ArrayDestructuringElementIr::Elision,
                    ArrayDestructuringElementIr::Target { target, default } => {
                        ArrayDestructuringElementIr::Target {
                            target: self.rewrite_destructuring_target(target),
                            default: default.as_ref().map(|d| self.rewrite_expr(d)),
                        }
                    }
                    ArrayDestructuringElementIr::Rest { target } => {
                        ArrayDestructuringElementIr::Rest {
                            target: self.rewrite_destructuring_target(target),
                        }
                    }
                })
                .collect(),
            protocol: pattern.protocol,
        }
    }

    fn rewrite_object_pattern(
        &mut self,
        pattern: &ObjectDestructuringPatternIr,
    ) -> ObjectDestructuringPatternIr {
        ObjectDestructuringPatternIr {
            properties: pattern
                .properties
                .iter()
                .map(|p| crate::ObjectDestructuringPropertyIr {
                    key: match &p.key {
                        DestructuringPropertyKeyIr::Static(s) => {
                            DestructuringPropertyKeyIr::Static(s.clone())
                        }
                        DestructuringPropertyKeyIr::Computed(e) => {
                            DestructuringPropertyKeyIr::Computed(self.rewrite_expr(e))
                        }
                    },
                    target: self.rewrite_destructuring_target(&p.target),
                    default: p.default.as_ref().map(|d| self.rewrite_expr(d)),
                })
                .collect(),
            rest: pattern
                .rest
                .as_ref()
                .map(|r| self.rewrite_destructuring_target(r)),
        }
    }

    fn rewrite_expr(&mut self, expr: &TypedExpr) -> TypedExpr {
        let info = expr.value_info();
        let new_expr = match &expr.expr {
            ExprIr::Identifier(name) => ExprIr::Identifier(self.rename_name(name)),
            ExprIr::AssignIdentifier { name, value } => ExprIr::AssignIdentifier {
                name: self.rename_name(name),
                value: Box::new(self.rewrite_expr(value)),
            },
            ExprIr::UpdateIdentifier {
                name,
                op,
                return_mode,
                value_kind,
            } => {
                self.has_observable_effect = true;
                ExprIr::UpdateIdentifier {
                    name: self.rename_name(name),
                    op: *op,
                    return_mode: *return_mode,
                    value_kind: *value_kind,
                }
            }
            ExprIr::CompoundAssignIdentifier { name, op, value } => {
                self.has_observable_effect = true;
                ExprIr::CompoundAssignIdentifier {
                    name: self.rename_name(name),
                    op: *op,
                    value: Box::new(self.rewrite_expr(value)),
                }
            }
            ExprIr::DeleteIdentifier { name } => ExprIr::DeleteIdentifier {
                name: self.rename_name(name),
            },
            ExprIr::GlobalPropertyRead { .. }
            | ExprIr::GlobalIdentifierRead { .. }
            | ExprIr::GlobalPropertyWrite { .. }
            | ExprIr::DeleteGlobalProperty { .. }
            | ExprIr::TypeOfUnresolvedIdentifier { .. }
            | ExprIr::RuntimeThrow { .. } => {
                self.has_observable_effect = true;
                match &expr.expr {
                    ExprIr::GlobalPropertyWrite {
                        name,
                        value,
                        implicit,
                        strictness,
                    } => ExprIr::GlobalPropertyWrite {
                        name: name.clone(),
                        value: Box::new(self.rewrite_expr(value)),
                        implicit: *implicit,
                        strictness: *strictness,
                    },
                    other => other.clone(),
                }
            }
            ExprIr::PropertyRead { target, key } => {
                self.has_observable_effect = true;
                ExprIr::PropertyRead {
                    target: Box::new(self.rewrite_expr(target)),
                    key: self.rewrite_property_key(key),
                }
            }
            ExprIr::OptionalPropertyChain { target, chain } => {
                self.has_observable_effect = true;
                ExprIr::OptionalPropertyChain {
                    target: Box::new(self.rewrite_expr(target)),
                    chain: chain
                        .iter()
                        .map(|op| match op {
                            OptionalChainOperationIr::Property { key, shorted } => {
                                OptionalChainOperationIr::Property {
                                    key: self.rewrite_property_key(key),
                                    shorted: *shorted,
                                }
                            }
                            OptionalChainOperationIr::PrivateProperty {
                                private_name_id,
                                shorted,
                            } => OptionalChainOperationIr::PrivateProperty {
                                private_name_id: *private_name_id,
                                shorted: *shorted,
                            },
                            OptionalChainOperationIr::Call {
                                args,
                                receiver,
                                shorted,
                                boundary_before,
                            } => OptionalChainOperationIr::Call {
                                args: args.iter().map(|a| self.rewrite_expr(a)).collect(),
                                receiver: *receiver,
                                shorted: *shorted,
                                boundary_before: *boundary_before,
                            },
                        })
                        .collect(),
                }
            }
            ExprIr::PropertyWrite {
                target,
                key,
                value,
                strictness,
            } => {
                self.has_observable_effect = true;
                ExprIr::PropertyWrite {
                    target: Box::new(self.rewrite_expr(target)),
                    key: self.rewrite_property_key(key),
                    value: Box::new(self.rewrite_expr(value)),
                    strictness: *strictness,
                }
            }
            ExprIr::OrdinaryPropertyAssignment(a) => {
                self.has_observable_effect = true;
                let base = self.rewrite_expr(a.base_and_receiver());
                let key = self.rewrite_property_key(a.referenced_name());
                let rhs = self.rewrite_expr(a.rhs());
                ExprIr::OrdinaryPropertyAssignment(a.with_rewritten(base, key, rhs))
            }
            ExprIr::DeleteProperty {
                target,
                key,
                strictness,
            } => {
                self.has_observable_effect = true;
                ExprIr::DeleteProperty {
                    target: Box::new(self.rewrite_expr(target)),
                    key: self.rewrite_property_key(key),
                    strictness: *strictness,
                }
            }
            ExprIr::ObjectLiteral(props) => ExprIr::ObjectLiteral(
                props
                    .iter()
                    .map(|p| match p {
                        ObjectPropertyIr::Data {
                            key,
                            value,
                            is_shorthand,
                        } => ObjectPropertyIr::Data {
                            key: key.clone(),
                            value: self.rewrite_expr(value),
                            is_shorthand: *is_shorthand,
                        },
                        ObjectPropertyIr::NonEnumerableData { key, value } => {
                            ObjectPropertyIr::NonEnumerableData {
                                key: key.clone(),
                                value: self.rewrite_expr(value),
                            }
                        }
                        ObjectPropertyIr::PrototypeSetter { value } => {
                            self.has_observable_effect = true;
                            ObjectPropertyIr::PrototypeSetter {
                                value: self.rewrite_expr(value),
                            }
                        }
                        ObjectPropertyIr::Spread { source } => {
                            self.has_observable_effect = true;
                            ObjectPropertyIr::Spread {
                                source: self.rewrite_expr(source),
                            }
                        }
                        ObjectPropertyIr::ComputedData {
                            key,
                            value,
                            name_inference,
                        } => {
                            self.has_observable_effect = true;
                            ObjectPropertyIr::ComputedData {
                                key: self.rewrite_expr(key),
                                value: self.rewrite_expr(value),
                                name_inference: name_inference.clone(),
                            }
                        }
                        other => other.clone(),
                    })
                    .collect(),
            ),
            ExprIr::ArrayLiteral(elements) => {
                ExprIr::ArrayLiteral(elements.iter().map(|e| self.rewrite_expr(e)).collect())
            }
            ExprIr::UnaryPlus { expr } => {
                self.has_observable_effect = true;
                ExprIr::UnaryPlus {
                    expr: Box::new(self.rewrite_expr(expr)),
                }
            }
            ExprIr::UnaryMinusNumeric { expr } => {
                self.has_observable_effect = true;
                ExprIr::UnaryMinusNumeric {
                    expr: Box::new(self.rewrite_expr(expr)),
                }
            }
            ExprIr::UnaryBitwiseNumeric { op, expr } => {
                self.has_observable_effect = true;
                ExprIr::UnaryBitwiseNumeric {
                    op: *op,
                    expr: Box::new(self.rewrite_expr(expr)),
                }
            }
            ExprIr::Void { expr } => ExprIr::Void {
                expr: Box::new(self.rewrite_expr(expr)),
            },
            ExprIr::DeleteValue { expr } => ExprIr::DeleteValue {
                expr: Box::new(self.rewrite_expr(expr)),
            },
            ExprIr::TypeOf { expr } => ExprIr::TypeOf {
                expr: Box::new(self.rewrite_expr(expr)),
            },
            ExprIr::LogicalNot { expr } => ExprIr::LogicalNot {
                expr: Box::new(self.rewrite_expr(expr)),
            },
            ExprIr::StringFromCharCode { code } => ExprIr::StringFromCharCode {
                code: Box::new(self.rewrite_expr(code)),
            },
            ExprIr::Symbol { description } => ExprIr::Symbol {
                description: description.as_ref().map(|d| Box::new(self.rewrite_expr(d))),
            },
            ExprIr::SpecOperation {
                operation,
                operands,
            } => {
                if !matches!(
                    operation,
                    crate::SpecOperationIr::StrictEqualityComparison
                        | crate::SpecOperationIr::SameValue
                        | crate::SpecOperationIr::SameValueZero
                        | crate::SpecOperationIr::ToBoolean
                        | crate::SpecOperationIr::IsCallable
                        | crate::SpecOperationIr::IsConstructor
                ) {
                    self.has_observable_effect = true;
                }
                ExprIr::SpecOperation {
                    operation: *operation,
                    operands: operands.iter().map(|o| self.rewrite_expr(o)).collect(),
                }
            }
            ExprIr::BinaryNumber { op, lhs, rhs } => ExprIr::BinaryNumber {
                op: *op,
                lhs: Box::new(self.rewrite_expr(lhs)),
                rhs: Box::new(self.rewrite_expr(rhs)),
            },
            ExprIr::CoerciveAdd { lhs, rhs } => {
                self.has_observable_effect = true;
                ExprIr::CoerciveAdd {
                    lhs: Box::new(self.rewrite_expr(lhs)),
                    rhs: Box::new(self.rewrite_expr(rhs)),
                }
            }
            ExprIr::CoerciveBinaryNumber { op, lhs, rhs } => {
                self.has_observable_effect = true;
                ExprIr::CoerciveBinaryNumber {
                    op: *op,
                    lhs: Box::new(self.rewrite_expr(lhs)),
                    rhs: Box::new(self.rewrite_expr(rhs)),
                }
            }
            ExprIr::BitwiseNumeric { op, lhs, rhs } => {
                self.has_observable_effect = true;
                ExprIr::BitwiseNumeric {
                    op: *op,
                    lhs: Box::new(self.rewrite_expr(lhs)),
                    rhs: Box::new(self.rewrite_expr(rhs)),
                }
            }
            ExprIr::StringConcat { lhs, rhs } => ExprIr::StringConcat {
                lhs: Box::new(self.rewrite_expr(lhs)),
                rhs: Box::new(self.rewrite_expr(rhs)),
            },
            ExprIr::CompareNumber { op, lhs, rhs } => ExprIr::CompareNumber {
                op: *op,
                lhs: Box::new(self.rewrite_expr(lhs)),
                rhs: Box::new(self.rewrite_expr(rhs)),
            },
            ExprIr::CompareValue { op, lhs, rhs } => {
                self.has_observable_effect = true;
                ExprIr::CompareValue {
                    op: *op,
                    lhs: Box::new(self.rewrite_expr(lhs)),
                    rhs: Box::new(self.rewrite_expr(rhs)),
                }
            }
            ExprIr::StrictEquality { op, lhs, rhs } => ExprIr::StrictEquality {
                op: *op,
                lhs: Box::new(self.rewrite_expr(lhs)),
                rhs: Box::new(self.rewrite_expr(rhs)),
            },
            ExprIr::LooseEquality { op, lhs, rhs } => {
                self.has_observable_effect = true;
                ExprIr::LooseEquality {
                    op: *op,
                    lhs: Box::new(self.rewrite_expr(lhs)),
                    rhs: Box::new(self.rewrite_expr(rhs)),
                }
            }
            ExprIr::LogicalShortCircuit { op, lhs, rhs } => ExprIr::LogicalShortCircuit {
                op: *op,
                lhs: Box::new(self.rewrite_expr(lhs)),
                rhs: Box::new(self.rewrite_expr(rhs)),
            },
            ExprIr::Conditional {
                condition,
                then_expr,
                else_expr,
            } => ExprIr::Conditional {
                condition: Box::new(self.rewrite_expr(condition)),
                then_expr: Box::new(self.rewrite_expr(then_expr)),
                else_expr: Box::new(self.rewrite_expr(else_expr)),
            },
            ExprIr::Comma { lhs, rhs } => ExprIr::Comma {
                lhs: Box::new(self.rewrite_expr(lhs)),
                rhs: Box::new(self.rewrite_expr(rhs)),
            },
            ExprIr::MaterializeBinding { name, value, body } => ExprIr::MaterializeBinding {
                name: self.rename_name(name),
                value: Box::new(self.rewrite_expr(value)),
                body: Box::new(self.rewrite_expr(body)),
            },
            ExprIr::ArrayDestructure {
                value,
                pattern,
                evaluation,
            } => {
                self.has_observable_effect = true;
                ExprIr::ArrayDestructure {
                    value: Box::new(self.rewrite_expr(value)),
                    pattern: self.rewrite_array_pattern(pattern),
                    evaluation: *evaluation,
                }
            }
            ExprIr::ObjectDestructure { value, pattern } => {
                self.has_observable_effect = true;
                ExprIr::ObjectDestructure {
                    value: Box::new(self.rewrite_expr(value)),
                    pattern: Box::new(self.rewrite_object_pattern(pattern)),
                }
            }
            ExprIr::CallNamed { name, args } => {
                self.has_observable_effect = true;
                ExprIr::CallNamed {
                    name: name.clone(),
                    args: args.iter().map(|a| self.rewrite_expr(a)).collect(),
                }
            }
            ExprIr::SpreadArgument(s) => {
                self.has_observable_effect = true;
                ExprIr::SpreadArgument(crate::SpreadArgumentIr {
                    value: Box::new(self.rewrite_expr(&s.value)),
                    protocol: s.protocol,
                })
            }
            ExprIr::AssertSameValue {
                actual,
                expected,
                message,
            } => {
                self.has_observable_effect = true;
                ExprIr::AssertSameValue {
                    actual: Box::new(self.rewrite_expr(actual)),
                    expected: Box::new(self.rewrite_expr(expected)),
                    message: message.clone(),
                }
            }
            ExprIr::CallIndirect {
                direct_eval,
                callee,
                this_arg,
                args,
                static_regexp_compilation,
            } => {
                self.has_observable_effect = true;
                ExprIr::CallIndirect {
                    direct_eval: direct_eval.clone(),
                    callee: Box::new(self.rewrite_expr(callee)),
                    this_arg: this_arg.as_ref().map(|t| Box::new(self.rewrite_expr(t))),
                    args: args.iter().map(|a| self.rewrite_expr(a)).collect(),
                    static_regexp_compilation: static_regexp_compilation.clone(),
                }
            }
            ExprIr::Construct {
                callee,
                args,
                static_regexp_compilation,
            } => {
                self.has_observable_effect = true;
                ExprIr::Construct {
                    callee: Box::new(self.rewrite_expr(callee)),
                    args: args.iter().map(|a| self.rewrite_expr(a)).collect(),
                    static_regexp_compilation: static_regexp_compilation.clone(),
                }
            }
            ExprIr::CallMethod {
                receiver,
                key,
                args,
            } => {
                self.has_observable_effect = true;
                ExprIr::CallMethod {
                    receiver: Box::new(self.rewrite_expr(receiver)),
                    key: self.rewrite_property_key(key),
                    args: args.iter().map(|a| self.rewrite_expr(a)).collect(),
                }
            }
            ExprIr::InstanceOf { lhs, rhs } => {
                self.has_observable_effect = true;
                ExprIr::InstanceOf {
                    lhs: Box::new(self.rewrite_expr(lhs)),
                    rhs: Box::new(self.rewrite_expr(rhs)),
                }
            }
            ExprIr::In { lhs, rhs } => {
                self.has_observable_effect = true;
                ExprIr::In {
                    lhs: Box::new(self.rewrite_expr(lhs)),
                    rhs: Box::new(self.rewrite_expr(rhs)),
                }
            }
            ExprIr::OrdinaryPropertyLogicalAssignment(_)
            | ExprIr::OrdinaryPropertyNumericUpdate(_) => {
                // Keep exact lowering node; reject any renamed identifier inside
                // (never happens because ordinary property nodes hold expressions
                // behind private fields; if we see them inside a candidate with
                // renamed bindings we fall back cleanly). Let's reject them in
                // CandidateBodyCheck only if needed — wait: handle them safely!
                self.has_observable_effect = true;
                expr.expr.clone()
            }
            other => other.clone(),
        };
        TypedExpr::from_info(info, new_expr)
    }
}

/// Collects where each `FunctionValue(fid)` is instantiated across the script
/// (skipping `BuiltinEntryRoleIr::Fallback` duplicates so a nested function
/// inside a guarded/fallback pair still records a single definition site).
fn collect_function_def_locations(script: &ScriptIr) -> BTreeMap<FunctionId, FunctionDefLocation> {
    let mut locations = BTreeMap::<FunctionId, FunctionDefLocation>::new();
    for function in &script.functions {
        if matches!(
            function.builtin_entry,
            Some(BuiltinEntryRoleIr::Fallback { .. })
        ) {
            continue;
        }
        collect_defs_in_block(&function.body, Some(&function.id), 0, &mut locations);
    }
    for_each_script_body(script, |body| {
        collect_defs_in_block(body, None, 0, &mut locations);
    });
    locations
}

fn collect_defs_in_block(
    block: &BlockIr,
    owner: Option<&FunctionId>,
    env_depth: usize,
    locations: &mut BTreeMap<FunctionId, FunctionDefLocation>,
) {
    let next_depth = env_depth + usize::from(block.lexical_environment.is_some());
    for stmt in &block.statements {
        collect_defs_in_stmt(stmt, owner, next_depth, locations);
    }
}

fn collect_defs_in_stmt(
    stmt: &StatementIr,
    owner: Option<&FunctionId>,
    env_depth: usize,
    locations: &mut BTreeMap<FunctionId, FunctionDefLocation>,
) {
    match stmt {
        StatementIr::Block(b) => {
            collect_defs_in_block(b, owner, env_depth, locations);
        }
        StatementIr::ModuleUnitOnce { block: b, .. } => {
            collect_defs_in_block(b, owner, env_depth, locations);
        }
        StatementIr::Lexical { init, .. } => {
            collect_defs_in_expr(init, owner, env_depth, locations)
        }
        StatementIr::LexicalBlock(stmts)
        | StatementIr::ParameterInitialization {
            statements: stmts, ..
        } => {
            for s in stmts {
                collect_defs_in_stmt(s, owner, env_depth, locations);
            }
        }
        StatementIr::Var(decls) => {
            for d in decls {
                if let Some(init) = &d.init {
                    collect_defs_in_expr(init, owner, env_depth, locations);
                }
            }
        }
        StatementIr::DeclarationEvaluation(e)
        | StatementIr::Expression(e)
        | StatementIr::Throw(e)
        | StatementIr::Return(e) => collect_defs_in_expr(e, owner, env_depth, locations),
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
            collect_defs_in_expr(condition, owner, env_depth, locations);
            collect_defs_in_stmt(then_branch, owner, env_depth, locations);
            if let Some(eb) = else_branch {
                collect_defs_in_stmt(eb, owner, env_depth, locations);
            }
        }
        StatementIr::While { condition, body } | StatementIr::DoWhile { body, condition } => {
            collect_defs_in_expr(condition, owner, env_depth, locations);
            collect_defs_in_stmt(body, owner, env_depth, locations);
        }
        StatementIr::For {
            init,
            test,
            update,
            body,
            lexical_environment,
        } => {
            let next_depth = env_depth + usize::from(lexical_environment.is_some());
            if let Some(init) = init {
                match init {
                    ForInitIr::Lexical { init, .. } => {
                        collect_defs_in_expr(init, owner, next_depth, locations)
                    }
                    ForInitIr::LexicalBlock(bs) => {
                        for b in bs {
                            collect_defs_in_expr(&b.init, owner, next_depth, locations);
                        }
                    }
                    ForInitIr::Var(ds) => {
                        for d in ds {
                            if let Some(e) = &d.init {
                                collect_defs_in_expr(e, owner, next_depth, locations);
                            }
                        }
                    }
                    ForInitIr::Expression(e) => {
                        collect_defs_in_expr(e, owner, next_depth, locations)
                    }
                    ForInitIr::Statements(stmts) => {
                        for s in stmts {
                            collect_defs_in_stmt(s, owner, next_depth, locations);
                        }
                    }
                    _ => {}
                }
            }
            if let Some(t) = test {
                collect_defs_in_expr(t, owner, next_depth, locations);
            }
            if let Some(u) = update {
                collect_defs_in_expr(u, owner, next_depth, locations);
            }
            collect_defs_in_stmt(body, owner, next_depth, locations);
        }
        StatementIr::ForOfIterator {
            iterable,
            body,
            lexical_environment,
            ..
        } => {
            collect_defs_in_expr(iterable, owner, env_depth, locations);
            let next_depth = env_depth
                + usize::from(
                    lexical_environment
                        .as_ref()
                        .is_some_and(|env| env.iteration_environment.is_some()),
                );
            collect_defs_in_stmt(body, owner, next_depth, locations);
        }
        StatementIr::ForInArray {
            target,
            body,
            lexical_environment,
            ..
        }
        | StatementIr::ForInString {
            target,
            body,
            lexical_environment,
            ..
        }
        | StatementIr::ForInObject {
            target,
            body,
            lexical_environment,
            ..
        } => {
            collect_defs_in_expr(target, owner, env_depth, locations);
            let next_depth = env_depth
                + usize::from(
                    lexical_environment
                        .as_ref()
                        .is_some_and(|env| env.iteration_environment.is_some()),
                );
            collect_defs_in_stmt(body, owner, next_depth, locations);
        }
        StatementIr::Switch {
            discriminant,
            lexical_environment,
            lexical_declarations,
            cases,
        } => {
            collect_defs_in_expr(discriminant, owner, env_depth, locations);
            let next_depth = env_depth + usize::from(lexical_environment.is_some());
            for decl in lexical_declarations {
                collect_defs_in_stmt(decl, owner, next_depth, locations);
            }
            for case in cases {
                if let Some(c) = &case.condition {
                    collect_defs_in_expr(c, owner, next_depth, locations);
                }
                collect_defs_in_block(&case.body, owner, next_depth, locations);
            }
        }
        StatementIr::Labelled { statement, .. } => {
            collect_defs_in_stmt(statement, owner, env_depth, locations);
        }
        StatementIr::TryCatch {
            try_block,
            catch_parameter_environment,
            catch_block,
            ..
        } => {
            collect_defs_in_block(try_block, owner, env_depth, locations);
            let catch_depth = env_depth + usize::from(catch_parameter_environment.is_some());
            collect_defs_in_block(catch_block, owner, catch_depth, locations);
        }
        StatementIr::TryFinally {
            try_block,
            finally_block,
            ..
        } => {
            collect_defs_in_block(try_block, owner, env_depth, locations);
            collect_defs_in_block(finally_block, owner, env_depth, locations);
        }
        StatementIr::TryCatchFinally {
            try_block,
            catch_parameter_environment,
            catch_block,
            finally_block,
            ..
        } => {
            collect_defs_in_block(try_block, owner, env_depth, locations);
            let catch_depth = env_depth + usize::from(catch_parameter_environment.is_some());
            collect_defs_in_block(catch_block, owner, catch_depth, locations);
            collect_defs_in_block(finally_block, owner, env_depth, locations);
        }
        _ => {}
    }
}

fn collect_defs_in_expr(
    expr: &TypedExpr,
    owner: Option<&FunctionId>,
    env_depth: usize,
    locations: &mut BTreeMap<FunctionId, FunctionDefLocation>,
) {
    if let ExprIr::FunctionValue(fid) = &expr.expr {
        let entry = locations
            .entry(fid.clone())
            .or_insert_with(|| FunctionDefLocation {
                owner_fn_id: owner.cloned(),
                env_depth,
                occurrences: 0,
            });
        entry.occurrences += 1;
        if entry.owner_fn_id.as_ref() != owner {
            entry.env_depth = usize::MAX;
        } else {
            entry.env_depth = entry.env_depth.max(env_depth);
        }
        return;
    }
    visit_expr_children_ro(&expr.expr, &mut |child| {
        collect_defs_in_expr(child, owner, env_depth, locations);
    });
}

/// Counts direct callsites and callback arguments targeting each `FunctionId`.
fn collect_reference_counts(
    script: &ScriptIr,
    global_source_fns: &BTreeMap<String, FunctionId>,
) -> BTreeMap<FunctionId, usize> {
    let mut counts = BTreeMap::<FunctionId, usize>::new();
    for function in &script.functions {
        // Do not double-count proof-free fallback partners.
        if matches!(
            function.builtin_entry,
            Some(BuiltinEntryRoleIr::Fallback { .. })
        ) {
            continue;
        }
        count_refs_in_block(&function.body, global_source_fns, &mut counts);
    }
    for_each_script_body(script, |body| {
        count_refs_in_block(body, global_source_fns, &mut counts);
    });
    counts
}

fn count_refs_in_block(
    block: &BlockIr,
    global_source_fns: &BTreeMap<String, FunctionId>,
    counts: &mut BTreeMap<FunctionId, usize>,
) {
    for stmt in &block.statements {
        count_refs_in_stmt(stmt, global_source_fns, counts);
    }
}

fn count_refs_in_stmt(
    stmt: &StatementIr,
    global_source_fns: &BTreeMap<String, FunctionId>,
    counts: &mut BTreeMap<FunctionId, usize>,
) {
    visit_stmt_exprs_ro(stmt, &mut |expr| {
        count_refs_in_expr(expr, global_source_fns, counts)
    });
}

fn count_refs_in_expr(
    expr: &TypedExpr,
    global_source_fns: &BTreeMap<String, FunctionId>,
    counts: &mut BTreeMap<FunctionId, usize>,
) {
    let ref_target = |e: &TypedExpr| -> Option<FunctionId> {
        if let Some(fid) = e.function_targets.exact_single_target() {
            return Some(fid.clone());
        }
        if let ExprIr::GlobalPropertyRead { name } | ExprIr::GlobalIdentifierRead { name } = &e.expr
        {
            return global_source_fns.get(name).cloned();
        }
        None
    };
    if let ExprIr::CallIndirect {
        callee,
        this_arg: None,
        args,
        ..
    } = &expr.expr
    {
        if let Some(fid) = ref_target(callee) {
            *counts.entry(fid).or_insert(0) += 1;
        }
        for arg in args {
            if let Some(fid) = ref_target(arg) {
                *counts.entry(fid).or_insert(0) += 1;
            }
        }
    }
    visit_expr_children_ro(&expr.expr, &mut |child| {
        count_refs_in_expr(child, global_source_fns, counts)
    });
}

/// Collects storage names written inside `stmts`.
fn collect_written_names_in_stmts(stmts: &[StatementIr], out: &mut BTreeSet<String>) {
    for stmt in stmts {
        collect_written_names_in_stmt(stmt, out);
    }
}

fn collect_written_names_in_stmt(stmt: &StatementIr, out: &mut BTreeSet<String>) {
    match stmt {
        StatementIr::ForOfIterator {
            head: ForOfIteratorHeadIr::Assignment { binding, .. },
            iterable,
            body,
            ..
        } => {
            out.insert(binding.name.clone());
            collect_written_names_in_expr(iterable, out);
            collect_written_names_in_stmt(body, out);
            return;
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
            out.insert(name.clone());
            collect_written_names_in_expr(target, out);
            collect_written_names_in_stmt(body, out);
            return;
        }
        _ => {}
    }
    visit_stmt_exprs_ro(stmt, &mut |expr| collect_written_names_in_expr(expr, out));
}

fn collect_written_names_in_expr(expr: &TypedExpr, out: &mut BTreeSet<String>) {
    match &expr.expr {
        ExprIr::AssignIdentifier { name, .. }
        | ExprIr::UpdateIdentifier { name, .. }
        | ExprIr::CompoundAssignIdentifier { name, .. } => {
            out.insert(name.clone());
        }
        ExprIr::EnvironmentIdentifier(id) => {
            out.insert(id.name.clone());
        }
        ExprIr::ArrayDestructure { pattern, .. } => {
            pattern.visit_bindings(&mut |_, name| {
                out.insert(name.to_string());
            });
            collect_destructuring_assign_targets_array(pattern, out);
        }
        ExprIr::ObjectDestructure { pattern, .. } => {
            pattern.visit_bindings(&mut |_, name| {
                out.insert(name.to_string());
            });
            collect_destructuring_assign_targets_object(pattern, out);
        }
        _ => {}
    }
    visit_expr_children_ro(&expr.expr, &mut |child| {
        collect_written_names_in_expr(child, out)
    });
}

fn collect_destructuring_assign_targets_array(
    pattern: &ArrayDestructuringPatternIr,
    out: &mut BTreeSet<String>,
) {
    for el in &pattern.elements {
        match el {
            ArrayDestructuringElementIr::Elision => {}
            ArrayDestructuringElementIr::Target { target, .. }
            | ArrayDestructuringElementIr::Rest { target } => {
                collect_destructuring_assign_target(target, out);
            }
        }
    }
}

fn collect_destructuring_assign_targets_object(
    pattern: &ObjectDestructuringPatternIr,
    out: &mut BTreeSet<String>,
) {
    for prop in &pattern.properties {
        collect_destructuring_assign_target(&prop.target, out);
    }
    if let Some(rest) = &pattern.rest {
        collect_destructuring_assign_target(rest, out);
    }
}

fn collect_destructuring_assign_target(target: &DestructuringTargetIr, out: &mut BTreeSet<String>) {
    match target {
        DestructuringTargetIr::AssignmentIdentifier(r) => {
            out.insert(r.name().to_string());
        }
        DestructuringTargetIr::ResolvedVarBinding { name, reference } => {
            out.insert(name.clone());
            out.insert(reference.name().to_string());
        }
        DestructuringTargetIr::NestedArray(p) => collect_destructuring_assign_targets_array(p, out),
        DestructuringTargetIr::NestedObject(p) => {
            collect_destructuring_assign_targets_object(p, out)
        }
        _ => {}
    }
}

fn collect_written_env_names_in_script(script: &ScriptIr) -> BTreeSet<String> {
    let mut written = BTreeSet::new();
    for function in &script.functions {
        let mut fn_writes = BTreeSet::new();
        collect_written_names_in_stmts(&function.body.statements, &mut fn_writes);
        for b in &function.owned_env_bindings {
            if fn_writes.contains(&b.name) {
                written.insert(b.name.clone());
            }
        }
        for c in &function.captured_bindings {
            if fn_writes.contains(&c.name) {
                written.insert(c.name.clone());
            }
        }
    }
    written
}

fn collect_module_unwritten_fn_bindings(
    script: &ScriptIr,
    written_env_names: &BTreeSet<String>,
) -> BTreeSet<String> {
    let mut result = BTreeSet::new();
    for function in &script.functions {
        if !matches!(
            function.protocol,
            FunctionProtocolIr::ModuleActivation | FunctionProtocolIr::AsyncModuleActivation
        ) || function.eval_environment.is_some()
        {
            continue;
        }
        let mut fn_writes = BTreeSet::new();
        collect_written_names_in_stmts(&function.body.statements, &mut fn_writes);
        for stmt in &function.body.statements {
            match stmt {
                StatementIr::Var(decls) => {
                    for decl in decls {
                        if matches!(
                            decl.init.as_ref().map(|e| &e.expr),
                            Some(ExprIr::FunctionValue(_))
                        ) && !fn_writes.contains(&decl.name)
                            && !written_env_names.contains(&decl.name)
                        {
                            result.insert(decl.name.clone());
                        }
                    }
                }
                StatementIr::Lexical {
                    mode: BindingMode::Const,
                    name,
                    init,
                } if matches!(init.expr, ExprIr::FunctionValue(_))
                    && !fn_writes.contains(name)
                    && !written_env_names.contains(name) =>
                {
                    result.insert(name.clone());
                }
                _ => {}
            }
        }
    }
    result
}

fn collect_unwritten_local_fn_bindings(
    function: &FunctionIr,
    written_env_names: &BTreeSet<String>,
    all_functions: &BTreeMap<FunctionId, &FunctionIr>,
) -> BTreeMap<String, KnownFnBinding> {
    let mut out = BTreeMap::new();
    if function.eval_environment.is_some() {
        return out;
    }
    let mut fn_writes = BTreeSet::new();
    collect_written_names_in_stmts(&function.body.statements, &mut fn_writes);

    // Count top-level declarations for each name so duplicate declarations
    // (like two `function f()` in the same body) are handled conservatively.
    let mut decl_counts = BTreeMap::<String, usize>::new();
    let mut candidates = Vec::<(String, FunctionId)>::new();
    for stmt in &function.body.statements {
        match stmt {
            StatementIr::Var(decls) => {
                for decl in decls {
                    *decl_counts.entry(decl.name.clone()).or_insert(0) += 1;
                    if let Some(TypedExpr {
                        expr: ExprIr::FunctionValue(fid),
                        ..
                    }) = &decl.init
                    {
                        candidates.push((decl.name.clone(), fid.clone()));
                    }
                }
            }
            StatementIr::Lexical { mode, name, init } => {
                *decl_counts.entry(name.clone()).or_insert(0) += 1;
                if matches!(mode, BindingMode::Const | BindingMode::Let) {
                    if let ExprIr::FunctionValue(fid) = &init.expr {
                        candidates.push((name.clone(), fid.clone()));
                    }
                }
            }
            _ => {}
        }
    }

    for (name, fid) in candidates {
        if decl_counts.get(&name).copied().unwrap_or(0) != 1 {
            continue;
        }
        if fn_writes.contains(&name) {
            continue;
        }
        // If captured by any nested closure, ensure no closure writes it.
        if function.owned_env_bindings.iter().any(|b| b.name == name)
            && written_env_names.contains(&name)
        {
            continue;
        }
        // In sloppy functions, mapped `arguments[i]` can overwrite a
        // parameter-aliased function declaration.
        if !function.strict && function.params.iter().any(|p| p.binds(&name)) {
            continue;
        }
        if all_functions.contains_key(&fid) {
            out.insert(
                name,
                KnownFnBinding {
                    target_id: fid,
                    is_direct: true,
                },
            );
        }
    }
    out
}

fn collect_caller_bound_names(function: &FunctionIr) -> BTreeSet<String> {
    let mut names = BTreeSet::new();
    for param in &function.params {
        for bound in param.bound_names() {
            names.insert(bound.clone());
        }
    }
    let mut decls = Vec::new();
    collect_local_declarations_in_stmts(&function.body.statements, &mut decls);
    for (name, _, _) in decls {
        names.insert(name);
    }
    names
}

fn collect_local_declarations_in_stmts(
    stmts: &[StatementIr],
    out: &mut Vec<(String, BindingMode, ValueKind)>,
) {
    for stmt in stmts {
        collect_local_declarations_in_stmt(stmt, out);
    }
}

fn collect_local_declarations_in_stmt(
    stmt: &StatementIr,
    out: &mut Vec<(String, BindingMode, ValueKind)>,
) {
    match stmt {
        StatementIr::Lexical { mode, name, init } => {
            out.push((name.clone(), *mode, init.kind));
        }
        StatementIr::Var(decls) => {
            for d in decls {
                out.push((d.name.clone(), BindingMode::Var, ValueKind::Dynamic));
            }
        }
        StatementIr::DeclarationEvaluation(expr) | StatementIr::Expression(expr) => {
            match &expr.expr {
                ExprIr::ArrayDestructure { pattern, .. } => {
                    pattern.visit_bindings(&mut |mode, name| {
                        out.push((name.to_string(), mode, ValueKind::Dynamic));
                    });
                }
                ExprIr::ObjectDestructure { pattern, .. } => {
                    pattern.visit_bindings(&mut |mode, name| {
                        out.push((name.to_string(), mode, ValueKind::Dynamic));
                    });
                }
                _ => {}
            }
        }
        StatementIr::Block(b) => collect_local_declarations_in_stmts(&b.statements, out),
        StatementIr::LexicalBlock(stmts) => collect_local_declarations_in_stmts(stmts, out),
        StatementIr::If {
            then_branch,
            else_branch,
            ..
        } => {
            collect_local_declarations_in_stmt(then_branch, out);
            if let Some(eb) = else_branch {
                collect_local_declarations_in_stmt(eb, out);
            }
        }
        StatementIr::While { body, .. }
        | StatementIr::DoWhile { body, .. }
        | StatementIr::Labelled {
            statement: body, ..
        } => collect_local_declarations_in_stmt(body, out),
        StatementIr::For { init, body, .. } => {
            if let Some(init) = init {
                match init {
                    ForInitIr::Lexical { mode, name, init } => {
                        out.push((name.clone(), *mode, init.kind));
                    }
                    ForInitIr::LexicalBlock(bs) => {
                        for b in bs {
                            out.push((b.name.clone(), b.mode, b.init.kind));
                        }
                    }
                    ForInitIr::Var(ds) => {
                        for d in ds {
                            out.push((d.name.clone(), BindingMode::Var, ValueKind::Dynamic));
                        }
                    }
                    ForInitIr::Statements(stmts) => {
                        collect_local_declarations_in_stmts(stmts, out);
                    }
                    _ => {}
                }
            }
            collect_local_declarations_in_stmt(body, out);
        }
        StatementIr::ForOfIterator { head, body, .. } => {
            if let ForOfIteratorHeadIr::Assignment { binding, .. } = head {
                out.push((binding.name.clone(), binding.mode, ValueKind::Dynamic));
            }
            collect_local_declarations_in_stmt(body, out);
        }
        StatementIr::ForInArray {
            mode, name, body, ..
        }
        | StatementIr::ForInString {
            mode, name, body, ..
        }
        | StatementIr::ForInObject {
            mode, name, body, ..
        } => {
            out.push((name.clone(), *mode, ValueKind::Dynamic));
            collect_local_declarations_in_stmt(body, out);
        }
        StatementIr::Switch {
            lexical_declarations,
            cases,
            ..
        } => {
            collect_local_declarations_in_stmts(lexical_declarations, out);
            for case in cases {
                collect_local_declarations_in_stmts(&case.body.statements, out);
            }
        }
        _ => {}
    }
}

fn collect_materialize_and_tdz_bindings_in_stmts(
    stmts: &[StatementIr],
    out: &mut BTreeSet<String>,
) {
    for stmt in stmts {
        collect_tdz_bindings_in_stmt(stmt, out);
        visit_stmt_exprs_ro(stmt, &mut |expr| {
            collect_materialize_bindings_in_expr(expr, out);
        });
    }
}

fn collect_tdz_bindings_in_stmt(stmt: &StatementIr, out: &mut BTreeSet<String>) {
    match stmt {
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
                for name in &env.tdz_binding_names {
                    out.insert(name.clone());
                }
            }
            collect_tdz_bindings_in_stmt(body, out);
        }
        StatementIr::Block(b) => {
            for s in &b.statements {
                collect_tdz_bindings_in_stmt(s, out);
            }
        }
        StatementIr::LexicalBlock(stmts) => {
            for s in stmts {
                collect_tdz_bindings_in_stmt(s, out);
            }
        }
        StatementIr::If {
            then_branch,
            else_branch,
            ..
        } => {
            collect_tdz_bindings_in_stmt(then_branch, out);
            if let Some(eb) = else_branch {
                collect_tdz_bindings_in_stmt(eb, out);
            }
        }
        StatementIr::While { body, .. }
        | StatementIr::DoWhile { body, .. }
        | StatementIr::For { body, .. }
        | StatementIr::Labelled {
            statement: body, ..
        } => collect_tdz_bindings_in_stmt(body, out),
        StatementIr::Switch { cases, .. } => {
            for c in cases {
                for s in &c.body.statements {
                    collect_tdz_bindings_in_stmt(s, out);
                }
            }
        }
        _ => {}
    }
}

fn collect_materialize_bindings_in_expr(expr: &TypedExpr, out: &mut BTreeSet<String>) {
    if let ExprIr::MaterializeBinding { name, .. } = &expr.expr {
        out.insert(name.clone());
    }
    visit_expr_children_ro(&expr.expr, &mut |child| {
        collect_materialize_bindings_in_expr(child, out);
    });
}

/// Dead-closure & capture-only env-demotion check (only when `direct == true`).
///
/// If a local function declaration `f` inside `owner` has ZERO uses outside its
/// own single declaration and `direct == true` `GuardedInlineCall` callees
/// (and `f`'s `FunctionId` is not referenced anywhere else in the script,
/// including `fallback_args` of any `direct == false` call), eliminate `f`'s
/// dead `FunctionValue` declaration, clear the dead callee read on those
/// `direct == true` sites, and if NO remaining live closure captures any
/// binding of `owner`, demote `owner.owned_env_bindings` to local storage!
fn demote_dead_direct_only_closures(script: &mut ScriptIr) {
    if !script.prepared_scripts.is_empty() || !script.prepared_dynamic_functions.is_empty() {
        return;
    }
    // 1. Collect all `FunctionId`s referenced anywhere outside a single local
    //    `Var`/`Lexical` declaration (e.g. `global_bindings`, `ClassDefinition`,
    //    `ObjectMethodFunctionIr`, other `FunctionValue` expressions, etc.).
    let mut non_decl_fn_refs = BTreeSet::<FunctionId>::new();
    for binding in &script.global_bindings {
        if let crate::GlobalPropertyInitializerIr::SourceFunction(fid) = &binding.initializer {
            non_decl_fn_refs.insert(fid.clone());
        }
    }
    for_each_script_body(script, |body| {
        collect_all_function_value_refs_in_block(body, &mut non_decl_fn_refs);
    });

    // Collect every candidate `FunctionId` declared as a single local function
    // declaration in at least one function body (and never referenced in
    // global bindings or top-level script bodies).
    let mut candidate_fids = BTreeSet::<FunctionId>::new();
    for f in &script.functions {
        if f.eval_environment.is_some() {
            continue;
        }
        for stmt in &f.body.statements {
            if let Some((_, fid)) = single_local_fn_decl(stmt) {
                if !non_decl_fn_refs.contains(&fid) {
                    candidate_fids.insert(fid);
                }
            }
        }
    }

    // Audit each candidate `fid` across EVERY function body in the script
    // (including both `BuiltinEntryRoleIr::Guarded`/`Fallback` pairs and any
    // exact-context specializations of the same source function). `fid` is dead
    // iff EVERY body instantiating it does so in a single top-level declaration
    // whose binding is used ONLY as `callee` of `direct == true`
    // `GuardedInlineCall` sites.
    let allow_sloppy_activation_elision = !script_may_observe_legacy_reflection(script);
    let mut eliminated_function_ids = BTreeSet::<FunctionId>::new();
    let mut removals_by_fn = BTreeMap::<usize, (Vec<usize>, BTreeSet<String>)>::new();

    for fid in candidate_fids {
        let mut per_fn_plan = Vec::<(usize, usize, String)>::new();
        let mut all_instantiators_dead = true;

        for (idx, f) in script.functions.iter().enumerate() {
            if !block_has_function_value(&f.body, &fid) {
                continue;
            }
            if f.eval_environment.is_some() {
                all_instantiators_dead = false;
                break;
            }
            let mut decls = Vec::new();
            for (s_idx, s) in f.body.statements.iter().enumerate() {
                if let Some((n, f_id)) = single_local_fn_decl(s) {
                    if f_id == fid {
                        decls.push((s_idx, n));
                    }
                }
            }
            if decls.len() != 1 {
                all_instantiators_dead = false;
                break;
            }
            let (decl_idx, binding_name) = decls.pop().expect("single decl");
            if f.owned_env_bindings.iter().any(|b| b.name == binding_name) {
                all_instantiators_dead = false;
                break;
            }
            let has_other_fn_val = f
                .body
                .statements
                .iter()
                .enumerate()
                .any(|(s_idx, s)| s_idx != decl_idx && stmt_has_function_value(s, &fid));
            if has_other_fn_val {
                all_instantiators_dead = false;
                break;
            }
            let mut has_direct_use = false;
            let mut has_non_direct_use = false;
            for (s_idx, s) in f.body.statements.iter().enumerate() {
                if s_idx == decl_idx {
                    continue;
                }
                check_binding_uses_in_stmt(
                    s,
                    &binding_name,
                    allow_sloppy_activation_elision,
                    &mut has_direct_use,
                    &mut has_non_direct_use,
                );
            }
            if !has_direct_use || has_non_direct_use {
                all_instantiators_dead = false;
                break;
            }
            per_fn_plan.push((idx, decl_idx, binding_name));
        }

        if all_instantiators_dead && !per_fn_plan.is_empty() {
            eliminated_function_ids.insert(fid);
            for (idx, decl_idx, binding_name) in per_fn_plan {
                let entry = removals_by_fn.entry(idx).or_default();
                entry.0.push(decl_idx);
                entry.1.insert(binding_name);
            }
        }
    }

    for (idx, (decl_indices, dead_bindings)) in removals_by_fn {
        for decl_idx in decl_indices {
            script.functions[idx].body.statements[decl_idx] = StatementIr::Empty;
        }
        for stmt in &mut script.functions[idx].body.statements {
            super::map_stmt_expressions_mut(stmt, &mut |expr| {
                clear_dead_direct_callee(expr, &dead_bindings);
            });
        }
    }

    if eliminated_function_ids.is_empty() {
        return;
    }

    // Check if any function whose nested closures were eliminated now has ZERO
    // remaining live closures referencing its `owned_env_bindings`!
    // Collect all remaining live `FunctionValue` / class / object method refs.
    let mut live_fn_ids = BTreeSet::<FunctionId>::new();
    for binding in &script.global_bindings {
        if let GlobalPropertyInitializerIr::SourceFunction(fid) = &binding.initializer {
            live_fn_ids.insert(fid.clone());
        }
    }
    for_each_script_body(script, |body| {
        collect_all_function_value_refs_in_block(body, &mut live_fn_ids);
    });
    for f in &script.functions {
        if !eliminated_function_ids.contains(f.binding_cell_proof_owner()) {
            collect_all_function_value_refs_in_block(&f.body, &mut live_fn_ids);
        }
    }

    // For each function with `owned_env_bindings` (and `!eval_environment`), if
    // NO live function in `script.functions` has a capture matching any of its
    // `owned_env_bindings` (and no sloppy mapped `arguments` needs parameter
    // cells), we can safely clear `owned_env_bindings`!
    let live_captured_names: BTreeSet<String> = script
        .functions
        .iter()
        .filter(|f| live_fn_ids.contains(f.binding_cell_proof_owner()))
        .flat_map(|f| f.captured_bindings.iter().map(|c| c.name.clone()))
        .collect();

    for f in &mut script.functions {
        if f.eval_environment.is_some()
            || f.resumable_plan.is_some()
            || f.generator_plan.is_some()
            || f.is_derived_constructor
            || !matches!(
                f.protocol,
                crate::FunctionProtocolIr::OrdinaryCallOnly
                    | crate::FunctionProtocolIr::OrdinaryCallAndConstruct
                    | crate::FunctionProtocolIr::Arrow
                    | crate::FunctionProtocolIr::ObjectMethod(
                        crate::FunctionExecutionKind::Ordinary
                    )
                    | crate::FunctionProtocolIr::ObjectGetter
                    | crate::FunctionProtocolIr::ObjectSetter
                    | crate::FunctionProtocolIr::ClassConstructor
                    | crate::FunctionProtocolIr::ClassMethod(
                        crate::FunctionExecutionKind::Ordinary
                    )
                    | crate::FunctionProtocolIr::ClassGetter
                    | crate::FunctionProtocolIr::ClassSetter
            )
            || f.owned_env_bindings.is_empty()
        {
            continue;
        }
        // Compiler-private bindings (containing `.` — e.g. `$.arguments`,
        // `$.this`, `$new.target`, `$.homeObject`, `$derived.*`, generated
        // slots) must never be dropped. In sloppy functions, simple formal
        // parameters stay in slots `0..k` for potential legacy
        // `Function.prototype.arguments` mapping; only demote dead trailing
        // non-parameter capture-only bindings (e.g. `buckets`).
        let keep_binding = |b: &crate::OwnedEnvBindingIr| -> bool {
            b.name.contains(crate::PRIVATE_BINDING_NAME_MARK)
                || live_captured_names.contains(&b.name)
                || (!f.strict && f.params.iter().any(|p| p.binds(&b.name)))
        };
        // Only trim a strictly trailing contiguous suffix of slots so every
        // surviving binding keeps its exact original slot index (`0..new_len`).
        let new_len = f
            .owned_env_bindings
            .iter()
            .filter(|b| keep_binding(b))
            .map(|b| b.slot as usize + 1)
            .max()
            .unwrap_or(0);
        if new_len >= f.owned_env_bindings.len() {
            continue;
        }
        if new_len == 0 {
            let has_function_body_env = f.body.statements.iter().any(|statement| {
                matches!(
                    statement,
                    StatementIr::Block(body)
                        if body.lexical_environment.as_ref().is_some_and(|environment| matches!(
                            environment.initialization,
                            crate::LexicalEnvironmentInitializationIr::FunctionBody { .. }
                        ))
                )
            });
            let mut nested_fns = BTreeSet::new();
            collect_all_function_value_refs_in_block(&f.body, &mut nested_fns);
            for param in &f.params {
                if let Some(default_init) = &param.default_init {
                    collect_all_function_value_refs_in_expr(default_init, &mut nested_fns);
                }
            }
            // Clearing `owned_env_bindings` to empty skips allocating `f`'s
            // activation Environment record when `!has_function_body_env`,
            // shifting outer hop counts by -1. Only clear when `f` retains no
            // nested closures and every capture on `f` itself can shift safely.
            if !has_function_body_env {
                if !nested_fns.is_empty() || !f.captured_bindings.iter().all(|c| c.hops >= 1) {
                    continue;
                }
                for capture in &mut f.captured_bindings {
                    capture.hops -= 1;
                }
            }
            f.owned_env_bindings.clear();
        } else {
            f.owned_env_bindings.retain(|b| (b.slot as usize) < new_len);
        }
    }
}

fn single_local_fn_decl(stmt: &StatementIr) -> Option<(String, FunctionId)> {
    match stmt {
        StatementIr::Var(decls) if decls.len() == 1 => {
            if let Some(TypedExpr {
                expr: ExprIr::FunctionValue(fid),
                ..
            }) = &decls[0].init
            {
                return Some((decls[0].name.clone(), fid.clone()));
            }
            None
        }
        StatementIr::Lexical {
            mode: BindingMode::Const | BindingMode::Let,
            name,
            init:
                TypedExpr {
                    expr: ExprIr::FunctionValue(fid),
                    ..
                },
        } => Some((name.clone(), fid.clone())),
        _ => None,
    }
}

fn clear_dead_direct_callee(expr: &mut TypedExpr, dead_bindings: &BTreeSet<String>) {
    if let ExprIr::GuardedInlineCall(inline) = &mut expr.expr {
        if inline.direct {
            if let ExprIr::Identifier(name) = &inline.callee.expr {
                if dead_bindings.contains(name) {
                    inline.callee = TypedExpr::undefined();
                    inline.fallback_args.clear();
                }
            }
        }
    }
    super::map_expr_children_mut(&mut expr.expr, &mut |child| {
        clear_dead_direct_callee(child, dead_bindings);
    });
}

fn script_may_observe_legacy_reflection(script: &ScriptIr) -> bool {
    // A `new Function(...)` unit lowers to a single bare `FunctionValue`
    // expression in `script.body` and runs inside an arbitrary host realm whose
    // outer functions may inspect `.caller` / `.arguments`.
    if script.body.statements.len() == 1
        && matches!(
            script.body.statements[0],
            StatementIr::Expression(TypedExpr {
                expr: ExprIr::FunctionValue(_),
                ..
            })
        )
    {
        return true;
    }
    let mut observed = false;
    let mut check_expr = |expr: &TypedExpr| {
        if observed {
            return;
        }
        match &expr.expr {
            ExprIr::String(s) if matches!(s.as_str(), "caller" | "arguments") => {
                observed = true;
            }
            ExprIr::PropertyRead {
                key: PropertyKeyIr::StaticString(s),
                ..
            } if matches!(s.as_str(), "caller" | "arguments") => {
                observed = true;
            }
            ExprIr::CallIndirect {
                direct_eval: Some(_),
                ..
            } => {
                observed = true;
            }
            _ => {}
        }
    };
    for_each_script_body(script, |body| {
        for stmt in &body.statements {
            visit_stmt_exprs_ro(stmt, &mut check_expr);
        }
    });
    for f in &script.functions {
        for stmt in &f.body.statements {
            visit_stmt_exprs_ro(stmt, &mut check_expr);
        }
    }
    observed
}

fn check_binding_uses_in_stmt(
    stmt: &StatementIr,
    target: &str,
    allow_sloppy_activation_elision: bool,
    has_direct_use: &mut bool,
    has_non_direct_use: &mut bool,
) {
    visit_stmt_exprs_ro(stmt, &mut |expr| {
        check_binding_uses_in_expr(
            expr,
            target,
            allow_sloppy_activation_elision,
            has_direct_use,
            has_non_direct_use,
        );
    });
}

fn check_binding_uses_in_expr(
    expr: &TypedExpr,
    target: &str,
    allow_sloppy_activation_elision: bool,
    has_direct_use: &mut bool,
    has_non_direct_use: &mut bool,
) {
    match &expr.expr {
        ExprIr::Identifier(name)
        | ExprIr::AssignIdentifier { name, .. }
        | ExprIr::UpdateIdentifier { name, .. }
        | ExprIr::CompoundAssignIdentifier { name, .. }
        | ExprIr::DeleteIdentifier { name } => {
            if name == target {
                *has_non_direct_use = true;
            }
        }
        ExprIr::EnvironmentIdentifier(id) => {
            if id.name == target {
                *has_non_direct_use = true;
            }
        }
        ExprIr::GuardedInlineCall(inline) => {
            let can_elide_direct = inline.direct
                && (allow_sloppy_activation_elision
                    || inline.strict
                    || inline.effects != InlineCallEffects::SloppyActivation);
            if can_elide_direct
                && matches!(&inline.callee.expr, ExprIr::Identifier(name) if name == target)
            {
                *has_direct_use = true;
            } else {
                check_binding_uses_in_expr(
                    &inline.callee,
                    target,
                    allow_sloppy_activation_elision,
                    has_direct_use,
                    has_non_direct_use,
                );
            }
            for param in &inline.parameters {
                check_binding_uses_in_expr(
                    &param.arg,
                    target,
                    allow_sloppy_activation_elision,
                    has_direct_use,
                    has_non_direct_use,
                );
            }
            for stmt in &inline.body {
                check_binding_uses_in_stmt(
                    stmt,
                    target,
                    allow_sloppy_activation_elision,
                    has_direct_use,
                    has_non_direct_use,
                );
            }
            for arg in &inline.fallback_args {
                check_binding_uses_in_expr(
                    arg,
                    target,
                    allow_sloppy_activation_elision,
                    has_direct_use,
                    has_non_direct_use,
                );
            }
            return;
        }
        _ => {}
    }
    visit_expr_children_ro(&expr.expr, &mut |child| {
        check_binding_uses_in_expr(
            child,
            target,
            allow_sloppy_activation_elision,
            has_direct_use,
            has_non_direct_use,
        );
    });
}

fn block_has_function_value(block: &BlockIr, fid: &str) -> bool {
    block
        .statements
        .iter()
        .any(|s| stmt_has_function_value(s, fid))
}

fn stmt_has_function_value(stmt: &StatementIr, fid: &str) -> bool {
    let mut found = false;
    visit_stmt_exprs_ro(stmt, &mut |expr| {
        if !found && expr_has_function_value(expr, fid) {
            found = true;
        }
    });
    found
}

fn expr_has_function_value(expr: &TypedExpr, fid: &str) -> bool {
    match &expr.expr {
        ExprIr::FunctionValue(id)
        | ExprIr::ClassFieldNamedFunctionValue {
            function_id: id, ..
        } => {
            return id == fid;
        }
        ExprIr::ClassDefinition(class) => {
            if class.constructor_function_id == fid {
                return true;
            }
            for def in &class.element_plan.definitions {
                match def {
                    crate::ClassElementDefinitionIr::PublicMethod(m) if m.function_id == fid => {
                        return true
                    }
                    crate::ClassElementDefinitionIr::PrivateMethod(m) if m.function_id == fid => {
                        return true
                    }
                    crate::ClassElementDefinitionIr::AutoAccessor(a)
                        if a.functions.getter() == fid
                            || a.functions.setter() == fid
                            || a.init_function_id.as_deref() == Some(fid) =>
                    {
                        return true
                    }
                    _ => {}
                }
            }
            for st in &class.element_plan.static_elements {
                match st {
                    crate::ClassStaticElementIr::Field(f)
                        if f.init_function_id.as_deref() == Some(fid) =>
                    {
                        return true
                    }
                    crate::ClassStaticElementIr::AutoAccessorBacking(b)
                        if b.init_function_id.as_deref() == Some(fid) =>
                    {
                        return true
                    }
                    crate::ClassStaticElementIr::Block(b) if b.function_id == fid => return true,
                    _ => {}
                }
            }
        }
        ExprIr::ObjectLiteral(props) => {
            for p in props {
                match p {
                    ObjectPropertyIr::Method { function, .. }
                    | ObjectPropertyIr::Getter { function, .. }
                    | ObjectPropertyIr::Setter { function, .. }
                    | ObjectPropertyIr::ComputedMethod { function, .. }
                    | ObjectPropertyIr::ComputedGetter { function, .. }
                    | ObjectPropertyIr::ComputedSetter { function, .. }
                        if function.function_id() == fid =>
                    {
                        return true
                    }
                    _ => {}
                }
            }
        }
        _ => {}
    }
    let mut found = false;
    visit_expr_children_ro(&expr.expr, &mut |child| {
        if !found && expr_has_function_value(child, fid) {
            found = true;
        }
    });
    found
}

fn collect_all_function_value_refs_in_block(block: &BlockIr, out: &mut BTreeSet<FunctionId>) {
    for stmt in &block.statements {
        visit_stmt_exprs_ro(stmt, &mut |expr| {
            collect_all_function_value_refs_in_expr(expr, out);
        });
    }
}

fn collect_all_function_value_refs_in_expr(expr: &TypedExpr, out: &mut BTreeSet<FunctionId>) {
    match &expr.expr {
        ExprIr::FunctionValue(id)
        | ExprIr::ClassFieldNamedFunctionValue {
            function_id: id, ..
        } => {
            out.insert(id.clone());
        }
        ExprIr::ClassDefinition(class) => {
            out.insert(class.constructor_function_id.clone());
            for def in &class.element_plan.definitions {
                match def {
                    crate::ClassElementDefinitionIr::PublicMethod(m) => {
                        out.insert(m.function_id.clone());
                    }
                    crate::ClassElementDefinitionIr::PrivateMethod(m) => {
                        out.insert(m.function_id.clone());
                    }
                    crate::ClassElementDefinitionIr::AutoAccessor(a) => {
                        out.insert(a.functions.getter().clone());
                        out.insert(a.functions.setter().clone());
                        if let Some(id) = &a.init_function_id {
                            out.insert(id.clone());
                        }
                    }
                    crate::ClassElementDefinitionIr::ComputedFieldKey { .. } => {}
                }
            }
            for st in &class.element_plan.static_elements {
                match st {
                    crate::ClassStaticElementIr::Field(f) => {
                        if let Some(id) = &f.init_function_id {
                            out.insert(id.clone());
                        }
                    }
                    crate::ClassStaticElementIr::AutoAccessorBacking(b) => {
                        if let Some(id) = &b.init_function_id {
                            out.insert(id.clone());
                        }
                    }
                    crate::ClassStaticElementIr::Block(b) => {
                        out.insert(b.function_id.clone());
                    }
                }
            }
        }
        ExprIr::ObjectLiteral(props) => {
            for p in props {
                match p {
                    ObjectPropertyIr::Method { function, .. }
                    | ObjectPropertyIr::Getter { function, .. }
                    | ObjectPropertyIr::Setter { function, .. }
                    | ObjectPropertyIr::ComputedMethod { function, .. }
                    | ObjectPropertyIr::ComputedGetter { function, .. }
                    | ObjectPropertyIr::ComputedSetter { function, .. } => {
                        out.insert(function.function_id().clone());
                    }
                    _ => {}
                }
            }
        }
        _ => {}
    }
    visit_expr_children_ro(&expr.expr, &mut |child| {
        collect_all_function_value_refs_in_expr(child, out);
    });
}

/// Read-only visitor for expressions inside a statement (including nested
/// statements).
pub(super) fn visit_stmt_exprs_ro(stmt: &StatementIr, visit: &mut impl FnMut(&TypedExpr)) {
    match stmt {
        StatementIr::Empty
        | StatementIr::ModuleImportBinding(_)
        | StatementIr::AnnexBFunctionCopy { .. }
        | StatementIr::AsyncModuleInstantiation
        | StatementIr::Debugger
        | StatementIr::Break { .. }
        | StatementIr::Continue { .. }
        | StatementIr::ArrayDestructuringOperation(_) => {}
        StatementIr::Block(block) => {
            for s in &block.statements {
                visit_stmt_exprs_ro(s, visit);
            }
        }
        StatementIr::ModuleUnitOnce { block, .. } => {
            for s in &block.statements {
                visit_stmt_exprs_ro(s, visit);
            }
        }
        StatementIr::Lexical { init, .. } => visit(init),
        StatementIr::LexicalBlock(stmts)
        | StatementIr::ParameterInitialization {
            statements: stmts, ..
        } => {
            for s in stmts {
                visit_stmt_exprs_ro(s, visit);
            }
        }
        StatementIr::EmptyStatementCompletion(item) => visit_stmt_exprs_ro(item.statement(), visit),
        StatementIr::SyncDisposableScope {
            resources, body, ..
        } => {
            for r in resources.iter() {
                visit(&r.initializer);
            }
            for s in &body.statements {
                visit_stmt_exprs_ro(s, visit);
            }
        }
        StatementIr::AsyncDisposableScope {
            resources, body, ..
        } => {
            for r in resources.iter() {
                visit(r.initializer());
            }
            for s in &body.statements {
                visit_stmt_exprs_ro(s, visit);
            }
        }
        StatementIr::Var(decls) => {
            for d in decls {
                if let Some(init) = &d.init {
                    visit(init);
                }
            }
        }
        StatementIr::DeclarationEvaluation(e)
        | StatementIr::Expression(e)
        | StatementIr::Throw(e)
        | StatementIr::Return(e)
        | StatementIr::GeneratorYield { value: e, .. }
        | StatementIr::AsyncAwait { value: e, .. } => visit(e),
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
            visit(condition);
            visit_stmt_exprs_ro(then_branch, visit);
            if let Some(eb) = else_branch {
                visit_stmt_exprs_ro(eb, visit);
            }
        }
        StatementIr::While { condition, body } | StatementIr::DoWhile { body, condition } => {
            visit(condition);
            visit_stmt_exprs_ro(body, visit);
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
                    ForInitIr::Lexical { init, .. } => visit(init),
                    ForInitIr::LexicalBlock(bs) => {
                        for b in bs {
                            visit(&b.init);
                        }
                    }
                    ForInitIr::Var(ds) => {
                        for d in ds {
                            if let Some(e) = &d.init {
                                visit(e);
                            }
                        }
                    }
                    ForInitIr::Expression(e) => visit(e),
                    ForInitIr::Statements(stmts) => {
                        for s in stmts {
                            visit_stmt_exprs_ro(s, visit);
                        }
                    }
                    ForInitIr::SyncDisposable(rs) => {
                        for r in rs.iter() {
                            visit(&r.initializer);
                        }
                    }
                    ForInitIr::AsyncDisposable(i) => {
                        for r in i.resources().iter() {
                            visit(r.initializer());
                        }
                    }
                }
            }
            if let Some(t) = test {
                visit(t);
            }
            if let Some(u) = update {
                visit(u);
            }
            visit_stmt_exprs_ro(body, visit);
        }
        StatementIr::ForOfIterator { iterable, body, .. } => {
            visit(iterable);
            visit_stmt_exprs_ro(body, visit);
        }
        StatementIr::ForInArray { target, body, .. }
        | StatementIr::ForInString { target, body, .. }
        | StatementIr::ForInObject { target, body, .. } => {
            visit(target);
            visit_stmt_exprs_ro(body, visit);
        }
        StatementIr::Switch {
            discriminant,
            lexical_declarations,
            cases,
            ..
        } => {
            visit(discriminant);
            for decl in lexical_declarations {
                visit_stmt_exprs_ro(decl, visit);
            }
            for case in cases {
                if let Some(c) = &case.condition {
                    visit(c);
                }
                for s in &case.body.statements {
                    visit_stmt_exprs_ro(s, visit);
                }
            }
        }
        StatementIr::Labelled { statement, .. } => visit_stmt_exprs_ro(statement, visit),
        StatementIr::TryCatch {
            try_block,
            catch_block,
            ..
        } => {
            for s in try_block
                .statements
                .iter()
                .chain(catch_block.statements.iter())
            {
                visit_stmt_exprs_ro(s, visit);
            }
        }
        StatementIr::TryFinally {
            try_block,
            finally_block,
            ..
        } => {
            for s in try_block
                .statements
                .iter()
                .chain(finally_block.statements.iter())
            {
                visit_stmt_exprs_ro(s, visit);
            }
        }
        StatementIr::TryCatchFinally {
            try_block,
            catch_block,
            finally_block,
            ..
        } => {
            for s in try_block
                .statements
                .iter()
                .chain(catch_block.statements.iter())
                .chain(finally_block.statements.iter())
            {
                visit_stmt_exprs_ro(s, visit);
            }
        }
        StatementIr::ResumableClassDefinition(plan) => {
            visit(plan.expression());
            for s in plan.prefixes().flat_map(|p| p.statements()) {
                visit_stmt_exprs_ro(s, visit);
            }
        }
        StatementIr::GeneratorLoop {
            test,
            update,
            before_suspension,
            suspension_statement,
            after_suspension,
            ..
        } => {
            if let Some(t) = test {
                visit(t);
            }
            if let Some(u) = update {
                visit(u);
            }
            for s in before_suspension
                .iter()
                .chain(std::iter::once(suspension_statement.as_ref()))
                .chain(after_suspension.iter())
            {
                visit_stmt_exprs_ro(s, visit);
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
            visit(condition);
            for s in then_before_yield
                .iter()
                .chain(then_yield_statement.as_deref())
                .chain(then_after_yield.iter())
                .chain(else_before_yield.iter())
                .chain(else_yield_statement.as_deref())
                .chain(else_after_yield.iter())
            {
                visit_stmt_exprs_ro(s, visit);
            }
        }
        StatementIr::AsyncFunctionWhile(plan) => {
            for s in plan.condition_prefix() {
                visit_stmt_exprs_ro(s, visit);
            }
            visit(plan.condition());
            visit_stmt_exprs_ro(plan.body(), visit);
        }
        StatementIr::AsyncFunctionSwitch(plan) => {
            visit(plan.discriminant());
            for d in plan.lexical_declarations() {
                visit_stmt_exprs_ro(d, visit);
            }
            for case in plan.cases() {
                for s in case.condition_prefix() {
                    visit_stmt_exprs_ro(s, visit);
                }
                if let Some(c) = case.condition() {
                    visit(c);
                }
                for s in &case.body().statements {
                    visit_stmt_exprs_ro(s, visit);
                }
            }
        }
        StatementIr::AsyncFunctionForOfIterator { iterable, plan } => {
            visit(iterable);
            for s in plan.body().statements() {
                visit_stmt_exprs_ro(s, visit);
            }
        }
        StatementIr::GeneratorForOfIterator { iterable, plan } => {
            visit(iterable);
            for s in plan.body().statements() {
                visit_stmt_exprs_ro(s, visit);
            }
        }
        StatementIr::OrdinaryGeneratorLoop(p) => {
            for r in p.regions() {
                for s in &r.block().statements {
                    visit_stmt_exprs_ro(s, visit);
                }
            }
            for e in p.expressions() {
                visit(e);
            }
        }
        StatementIr::AsyncGeneratorLoop(p) => {
            for r in p.regions() {
                for s in &r.block().statements {
                    visit_stmt_exprs_ro(s, visit);
                }
            }
            for e in p.expressions() {
                visit(e);
            }
        }
        StatementIr::OrdinaryGeneratorIf(p) => {
            visit(p.condition());
            for s in p
                .then_branch()
                .block()
                .statements
                .iter()
                .chain(p.else_branch().block().statements.iter())
            {
                visit_stmt_exprs_ro(s, visit);
            }
        }
        StatementIr::AsyncGeneratorIf(p) => {
            visit(p.condition().value());
            for s in p
                .condition()
                .region()
                .block()
                .statements
                .iter()
                .chain(p.then_branch().block().statements.iter())
                .chain(p.else_branch().block().statements.iter())
            {
                visit_stmt_exprs_ro(s, visit);
            }
        }
        StatementIr::OrdinaryGeneratorSwitch(p) => {
            visit(p.discriminant().value());
            for d in p.lexical_declarations() {
                visit_stmt_exprs_ro(d, visit);
            }
            for case in p.cases() {
                if let Some(sel) = case.selector() {
                    visit(sel.value());
                }
                for s in &case.body().block().statements {
                    visit_stmt_exprs_ro(s, visit);
                }
            }
        }
        StatementIr::AsyncGeneratorSwitch(p) => {
            visit(p.discriminant().value());
            for d in p.lexical_declarations() {
                visit_stmt_exprs_ro(d, visit);
            }
            for case in p.cases() {
                if let Some(sel) = case.selector() {
                    visit(sel.value());
                }
                for s in &case.body().block().statements {
                    visit_stmt_exprs_ro(s, visit);
                }
            }
        }
        StatementIr::OrdinaryGeneratorArrayDestructuring(p) => {
            visit(p.raw_source());
            for s in &p.body().block().statements {
                visit_stmt_exprs_ro(s, visit);
            }
        }
        StatementIr::AsyncGeneratorArrayDestructuring(p) => {
            visit(p.raw_source());
            for s in &p.body().block().statements {
                visit_stmt_exprs_ro(s, visit);
            }
        }
        StatementIr::AsyncFunctionArrayDestructuring(p) => {
            visit(p.raw_source());
            for s in &p.body().statements {
                visit_stmt_exprs_ro(s, visit);
            }
        }
        StatementIr::OrdinaryGeneratorWith(p) => {
            visit(p.head().value());
            for s in &p.body().block().statements {
                visit_stmt_exprs_ro(s, visit);
            }
        }
        StatementIr::AsyncGeneratorWith(p) => {
            visit(p.head().value());
            for s in &p.body().block().statements {
                visit_stmt_exprs_ro(s, visit);
            }
        }
        StatementIr::AsyncFunctionWith(p) => {
            visit(p.head_value());
            for s in &p.body().statements {
                visit_stmt_exprs_ro(s, visit);
            }
        }
        StatementIr::AsyncGeneratorForIn(p) => {
            visit(p.head().value());
            for s in p
                .initialization()
                .statements
                .iter()
                .chain(p.body().block().statements.iter())
            {
                visit_stmt_exprs_ro(s, visit);
            }
        }
        StatementIr::AsyncGeneratorForOf(p) => {
            visit(p.head().value());
            for s in p
                .initialization()
                .block()
                .statements
                .iter()
                .chain(p.body().block().statements.iter())
            {
                visit_stmt_exprs_ro(s, visit);
            }
        }
        StatementIr::AsyncGeneratorResourceScope(p) => {
            for s in &p.body().block().statements {
                visit_stmt_exprs_ro(s, visit);
            }
        }
        StatementIr::AsyncGeneratorResourceRegistration(op) => visit(op.initializer()),
    }
}

/// Read-only visitor for direct child `TypedExpr`s of an `ExprIr` (including
/// statements inside `GuardedInlineCall`).
pub(super) fn visit_expr_children_ro(expr: &ExprIr, visit: &mut impl FnMut(&TypedExpr)) {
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
        | ExprIr::SuperConstructor => {}
        ExprIr::ForeignCall(c) => {
            for op in c.operands() {
                visit(op);
            }
        }
        ExprIr::Symbol { description } => {
            if let Some(d) = description {
                visit(d);
            }
        }
        ExprIr::DynamicImport {
            specifier, options, ..
        } => {
            visit(specifier);
            if let Some(o) = options {
                visit(o);
            }
        }
        ExprIr::ModuleNamespace { exports, .. } => visit(exports),
        ExprIr::ModuleEntryEvaluation(entry) => visit(entry.evaluation()),
        ExprIr::ModuleNamespacePublish { namespace, .. } => visit(namespace),
        ExprIr::ObjectLiteral(props) => {
            for p in props {
                match p {
                    ObjectPropertyIr::PrototypeSetter { value }
                    | ObjectPropertyIr::Spread { source: value }
                    | ObjectPropertyIr::Data { value, .. }
                    | ObjectPropertyIr::NonEnumerableData { value, .. } => visit(value),
                    ObjectPropertyIr::ComputedData { key, value, .. } => {
                        visit(key);
                        visit(value);
                    }
                    ObjectPropertyIr::ComputedMethod { key, .. }
                    | ObjectPropertyIr::ComputedGetter { key, .. }
                    | ObjectPropertyIr::ComputedSetter { key, .. } => visit(key),
                    _ => {}
                }
            }
        }
        ExprIr::ObjectPropertyDefinition(def) => {
            visit(def.target());
        }
        ExprIr::ObjectDestructuringOperation(op) => op.visit_expressions(visit),
        ExprIr::ArrayLiteral(els) => {
            for el in els {
                visit(el);
            }
        }
        ExprIr::ArrayAccumulation(acc) => {
            for el in acc.elements() {
                match el {
                    crate::ArrayAccumulationElementIr::Elision => {}
                    crate::ArrayAccumulationElementIr::Value(v) => visit(v),
                    crate::ArrayAccumulationElementIr::Spread(s) => visit(&s.value),
                }
            }
        }
        ExprIr::EnvironmentIdentifier(id) => {
            for op in id.operation.operands() {
                visit(op);
            }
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
        | ExprIr::PrivateIn { rhs: value, .. } => visit(value),
        ExprIr::PropertyRead { target, key } | ExprIr::DeleteProperty { target, key, .. } => {
            visit(target);
            visit_property_key_ro(key, visit);
        }
        ExprIr::OptionalPropertyChain { target, chain } => {
            visit(target);
            for op in chain {
                match op {
                    OptionalChainOperationIr::Property { key, .. } => {
                        visit_property_key_ro(key, visit)
                    }
                    OptionalChainOperationIr::PrivateProperty { .. } => {}
                    OptionalChainOperationIr::Call { args, .. } => {
                        for a in args {
                            visit(a);
                        }
                    }
                }
            }
        }
        ExprIr::DeleteOptionalPropertyChain(del) => {
            visit(del.target());
            visit_property_key_ro(del.key(), visit);
        }
        ExprIr::PropertyWrite {
            target, key, value, ..
        } => {
            visit(target);
            visit_property_key_ro(key, visit);
            visit(value);
        }
        ExprIr::OrdinaryPropertyAssignment(a) => {
            visit(a.base_and_receiver());
            visit_property_key_ro(a.referenced_name(), visit);
            visit(a.rhs());
        }
        ExprIr::OrdinaryPropertyLogicalAssignment(a) => {
            visit(a.base_and_receiver());
            visit_property_key_ro(a.referenced_name(), visit);
            visit(a.rhs());
        }
        ExprIr::OrdinaryPropertyGetCapture(c) => {
            visit(c.base_and_receiver());
            visit_property_key_ro(c.referenced_name(), visit);
        }
        ExprIr::CapturedOrdinaryPropertyWrite(w) => visit(w.rhs()),
        ExprIr::OrdinaryPropertyNumericUpdate(u) => {
            visit(u.base_and_receiver());
            visit_property_key_ro(u.referenced_name(), visit);
        }
        ExprIr::OrdinaryPropertyEagerCompoundAssignment(a) => {
            visit(a.base_and_receiver());
            visit_property_key_ro(a.referenced_name(), visit);
            visit(a.result());
        }
        ExprIr::SpecOperation { operands, .. } => {
            for op in operands {
                visit(op);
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
            visit(lhs);
            visit(rhs);
        }
        ExprIr::Conditional {
            condition,
            then_expr,
            else_expr,
        } => {
            visit(condition);
            visit(then_expr);
            visit(else_expr);
        }
        ExprIr::MaterializeBinding { value, body, .. } => {
            visit(value);
            visit(body);
        }
        ExprIr::ArrayDestructure { value, pattern, .. } => {
            visit(value);
            pattern.visit_expressions(visit);
        }
        ExprIr::ObjectDestructure { value, pattern } => {
            visit(value);
            pattern.visit_expressions(visit);
        }
        ExprIr::CallNamed { args, .. } | ExprIr::SuperConstruct { args } => {
            for a in args {
                visit(a);
            }
        }
        ExprIr::SpreadArgument(s) => visit(&s.value),
        ExprIr::CaptureArgumentList(c) => {
            for a in c.arguments() {
                visit(a);
            }
        }
        ExprIr::CaptureOptionalCallReference(c) => {
            for op in c.operands() {
                visit(op);
            }
        }
        ExprIr::CapturedArgumentList(l) => visit(l.binding()),
        ExprIr::CallIndirect {
            callee,
            this_arg,
            args,
            ..
        } => {
            visit(callee);
            if let Some(t) = this_arg {
                visit(t);
            }
            for a in args {
                visit(a);
            }
        }
        ExprIr::Construct { callee, args, .. } => {
            visit(callee);
            for a in args {
                visit(a);
            }
        }
        ExprIr::ClassDefinition(class) => {
            if let Some(h) = &class.heritage {
                visit(h);
            }
        }
        ExprIr::CallMethod {
            receiver,
            key,
            args,
        } => {
            visit(receiver);
            visit_property_key_ro(key, visit);
            for a in args {
                visit(a);
            }
        }
        ExprIr::PreparedSuperConstruct(p) => {
            for op in p.operands() {
                visit(op);
            }
        }
        ExprIr::SuperPropertyRead { key, receiver } => {
            visit_property_key_ro(key, visit);
            visit(receiver);
        }
        ExprIr::SuperPropertyWrite {
            key,
            receiver,
            value,
            ..
        } => {
            visit_property_key_ro(key, visit);
            visit(receiver);
            visit(value);
        }
        ExprIr::SuperPropertyMutation(m) => {
            visit_property_key_ro(m.referenced_name(), visit);
            visit(m.receiver());
            match m.operation() {
                crate::SuperPropertyMutationOperationIr::PutCaptured { value, .. } => visit(value),
                crate::SuperPropertyMutationOperationIr::EagerCompound { result, .. } => {
                    visit(result)
                }
                _ => {}
            }
        }
        ExprIr::GuardedInlineCall(inline) => {
            visit(&inline.callee);
            for param in &inline.parameters {
                visit(&param.arg);
            }
            for stmt in &inline.body {
                visit_stmt_exprs_ro(stmt, visit);
            }
            for arg in &inline.fallback_args {
                visit(arg);
            }
        }
        ExprIr::JsonStringifyPlainObject(json) => {
            visit(&json.callee);
            visit(&json.json_receiver);
            for (_, v) in &json.entries {
                visit(v);
            }
        }
        ExprIr::ConstantTableLookup(lookup) => {
            if let ConstantTableLookupKindIr::HasOwn {
                callee,
                object_receiver,
            } = &lookup.kind
            {
                visit(callee);
                visit(object_receiver);
            }
            visit(&lookup.key);
            for (_, v) in &lookup.entries {
                visit(v);
            }
        }
    }
}

fn visit_property_key_ro(key: &PropertyKeyIr, visit: &mut impl FnMut(&TypedExpr)) {
    match key {
        PropertyKeyIr::StaticString(_) | PropertyKeyIr::ArrayLength => {}
        PropertyKeyIr::StringExpr(e) | PropertyKeyIr::ArrayIndex(e) => visit(e),
    }
}
