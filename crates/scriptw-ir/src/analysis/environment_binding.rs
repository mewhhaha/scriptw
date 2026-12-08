//! BindingCell policies belong to the analyzed source environment, including
//! cells retained in an activation whose names are not visible to direct eval.

use super::*;
use boa_ast::expression::Identifier;
use boa_ast::pattern::{ArrayPatternElement, ObjectPatternElement, Pattern};
use boa_ast::visitor::{VisitWith, Visitor};
use boa_interner::Sym;
use std::ops::ControlFlow;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum LexicalScopeKind {
    Activation,
    Block { strict: bool },
}

pub(super) fn collect_leading_const_bindings(
    analysis: &Analysis<'_>,
    interner: &Interner,
    dynamically_visible: bool,
) -> BTreeMap<EnvironmentId, BTreeSet<String>> {
    if dynamically_visible {
        return BTreeMap::new();
    }
    let mut proven = BTreeMap::new();
    for (function_id, function) in &analysis.function_plans {
        if matches!(
            function.protocol,
            FunctionProtocolIr::ModuleActivation | FunctionProtocolIr::AsyncModuleActivation
        ) {
            continue;
        }
        let Some(owner) = analysis.owner_plans.get(function_id) else {
            continue;
        };
        if function_has_enclosing_or_body_with(analysis, function_id, owner) {
            continue;
        }
        if owner.body_environment_id.is_none() && parameters_are_simple(function.parameters) {
            if let Some(activation) = analysis
                .environment_plans
                .get(&owner.activation_environment_id)
            {
                if activation.kind == EnvironmentKind::Activation {
                    let names = proven_lexical_bindings_in_statement_list(
                        function.body.statements(),
                        LexicalScopeKind::Activation,
                        analysis,
                        interner,
                    );
                    if !names.is_empty() {
                        proven.insert(owner.activation_environment_id, names);
                    }
                }
            }
        }

        let mut finder = DirectOwnerBlockFinder::default();
        for item in function.body.statements() {
            let _ = finder.visit_statement_list_item(item);
        }
        for block in finder.blocks {
            let block_key = block as *const Block as usize;
            let Some(&block_env_id) = analysis.block_environment_ids.get(&block_key) else {
                continue;
            };
            let Some(block_env) = analysis.environment_plans.get(&block_env_id) else {
                continue;
            };
            if block_env.owner_id.as_str() != function_id.as_str()
                || block_env.kind != EnvironmentKind::Block
            {
                continue;
            }
            let names = proven_lexical_bindings_in_statement_list(
                block.statement_list().statements(),
                LexicalScopeKind::Block {
                    strict: owner.strict,
                },
                analysis,
                interner,
            );
            if !names.is_empty() {
                proven.insert(block_env_id, names);
            }
        }
    }
    proven
}

fn parameters_are_simple(parameters: &FormalParameterList) -> bool {
    parameters.as_ref().iter().all(|parameter| {
        !parameter.is_rest_param()
            && parameter.init().is_none()
            && matches!(parameter.variable().binding(), Binding::Identifier(_))
    })
}

fn function_has_enclosing_or_body_with(
    analysis: &Analysis<'_>,
    function_id: &str,
    owner: &OwnerPlan,
) -> bool {
    if analysis.with_environment_ids.is_empty() {
        return false;
    }
    let mut cursor = Some(&owner.definition_environment_cursor);
    while let Some(current) = cursor {
        let Some(environment) = analysis.environment_plans.get(&current.environment_id) else {
            return true;
        };
        if environment.kind == EnvironmentKind::WithObject {
            return true;
        }
        cursor = environment.parent_cursor.as_ref();
    }
    analysis.environment_plans.values().any(|environment| {
        environment.owner_id.as_str() == function_id
            && environment.kind == EnvironmentKind::WithObject
    })
}

#[derive(Default)]
struct DirectOwnerBlockFinder<'ast> {
    blocks: Vec<&'ast Block>,
}

impl<'ast> Visitor<'ast> for DirectOwnerBlockFinder<'ast> {
    type BreakTy = ();

    fn visit_block(&mut self, node: &'ast Block) -> ControlFlow<Self::BreakTy> {
        self.blocks.push(node);
        node.visit_with(self)
    }

    fn visit_function_declaration(
        &mut self,
        _: &'ast FunctionDeclaration,
    ) -> ControlFlow<Self::BreakTy> {
        ControlFlow::Continue(())
    }

    fn visit_function_expression(
        &mut self,
        _: &'ast FunctionExpression,
    ) -> ControlFlow<Self::BreakTy> {
        ControlFlow::Continue(())
    }

    fn visit_arrow_function(&mut self, _: &'ast ArrowFunction) -> ControlFlow<Self::BreakTy> {
        ControlFlow::Continue(())
    }

    fn visit_async_function_declaration(
        &mut self,
        _: &'ast AsyncFunctionDeclaration,
    ) -> ControlFlow<Self::BreakTy> {
        ControlFlow::Continue(())
    }

    fn visit_async_function_expression(
        &mut self,
        _: &'ast AsyncFunctionExpression,
    ) -> ControlFlow<Self::BreakTy> {
        ControlFlow::Continue(())
    }

    fn visit_async_arrow_function(
        &mut self,
        _: &'ast AsyncArrowFunction,
    ) -> ControlFlow<Self::BreakTy> {
        ControlFlow::Continue(())
    }

    fn visit_generator_declaration(
        &mut self,
        _: &'ast GeneratorDeclaration,
    ) -> ControlFlow<Self::BreakTy> {
        ControlFlow::Continue(())
    }

    fn visit_generator_expression(
        &mut self,
        _: &'ast GeneratorExpression,
    ) -> ControlFlow<Self::BreakTy> {
        ControlFlow::Continue(())
    }

    fn visit_async_generator_declaration(
        &mut self,
        _: &'ast AsyncGeneratorDeclaration,
    ) -> ControlFlow<Self::BreakTy> {
        ControlFlow::Continue(())
    }

    fn visit_async_generator_expression(
        &mut self,
        _: &'ast AsyncGeneratorExpression,
    ) -> ControlFlow<Self::BreakTy> {
        ControlFlow::Continue(())
    }

    fn visit_object_method_definition(
        &mut self,
        _: &'ast ObjectMethodDefinition,
    ) -> ControlFlow<Self::BreakTy> {
        ControlFlow::Continue(())
    }

    fn visit_class_declaration(&mut self, _: &'ast ClassDeclaration) -> ControlFlow<Self::BreakTy> {
        ControlFlow::Continue(())
    }

    fn visit_class_expression(&mut self, _: &'ast ClassExpression) -> ControlFlow<Self::BreakTy> {
        ControlFlow::Continue(())
    }
}

struct ReachableSymCollector<'a, 'ast> {
    hoisted_fns: &'a BTreeMap<Sym, Vec<&'ast Declaration>>,
    seen_syms: BTreeSet<Sym>,
    expanded_hoisted: BTreeSet<Sym>,
    pending_hoisted: Vec<&'ast Declaration>,
}

impl<'a, 'ast> ReachableSymCollector<'a, 'ast> {
    fn new(hoisted_fns: &'a BTreeMap<Sym, Vec<&'ast Declaration>>) -> Self {
        Self {
            hoisted_fns,
            seen_syms: BTreeSet::new(),
            expanded_hoisted: BTreeSet::new(),
            pending_hoisted: Vec::new(),
        }
    }

    fn record_sym(&mut self, sym: Sym) {
        if self.seen_syms.insert(sym) {
            if let Some(decls) = self.hoisted_fns.get(&sym) {
                if self.expanded_hoisted.insert(sym) {
                    self.pending_hoisted.extend(decls.iter().copied());
                }
            }
        }
    }

    fn record_node<N: VisitWith + ?Sized>(&mut self, node: &'ast N) {
        let _ = node.visit_with(self);
        while let Some(decl) = self.pending_hoisted.pop() {
            let _ = decl.visit_with(self);
        }
    }
}

impl<'ast> Visitor<'ast> for ReachableSymCollector<'_, 'ast> {
    type BreakTy = ();

    fn visit_identifier(&mut self, node: &'ast Identifier) -> ControlFlow<Self::BreakTy> {
        self.record_sym(node.sym());
        ControlFlow::Continue(())
    }
}

fn record_binding_expressions<'ast>(
    binding: &'ast Binding,
    collector: &mut ReachableSymCollector<'_, 'ast>,
) {
    match binding {
        Binding::Identifier(_) => {}
        Binding::Pattern(pattern) => record_pattern_expressions(pattern, collector),
    }
}

fn record_pattern_expressions<'ast>(
    pattern: &'ast Pattern,
    collector: &mut ReachableSymCollector<'_, 'ast>,
) {
    match pattern {
        Pattern::Object(object) => {
            for element in object.bindings() {
                match element {
                    ObjectPatternElement::SingleName {
                        name, default_init, ..
                    } => {
                        if let PropertyName::Computed(expr) = name {
                            collector.record_node(expr);
                        }
                        if let Some(init) = default_init {
                            collector.record_node(init);
                        }
                    }
                    ObjectPatternElement::RestProperty { .. } => {}
                    ObjectPatternElement::AssignmentPropertyAccess {
                        name,
                        access,
                        default_init,
                    } => {
                        if let PropertyName::Computed(expr) = name {
                            collector.record_node(expr);
                        }
                        collector.record_node(access);
                        if let Some(init) = default_init {
                            collector.record_node(init);
                        }
                    }
                    ObjectPatternElement::AssignmentRestPropertyAccess { access, .. } => {
                        collector.record_node(access);
                    }
                    ObjectPatternElement::Pattern {
                        name,
                        pattern,
                        default_init,
                    } => {
                        if let PropertyName::Computed(expr) = name {
                            collector.record_node(expr);
                        }
                        record_pattern_expressions(pattern, collector);
                        if let Some(init) = default_init {
                            collector.record_node(init);
                        }
                    }
                }
            }
        }
        Pattern::Array(array) => {
            for element in array.bindings() {
                match element {
                    ArrayPatternElement::SingleName { default_init, .. } => {
                        if let Some(init) = default_init {
                            collector.record_node(init);
                        }
                    }
                    ArrayPatternElement::PropertyAccess {
                        access,
                        default_init,
                    } => {
                        collector.record_node(access);
                        if let Some(init) = default_init {
                            collector.record_node(init);
                        }
                    }
                    ArrayPatternElement::PropertyAccessRest { access } => {
                        collector.record_node(access);
                    }
                    ArrayPatternElement::Pattern {
                        pattern,
                        default_init,
                    } => {
                        record_pattern_expressions(pattern, collector);
                        if let Some(init) = default_init {
                            collector.record_node(init);
                        }
                    }
                    ArrayPatternElement::SingleNameRest { .. } | ArrayPatternElement::Elision => {}
                    ArrayPatternElement::PatternRest { pattern } => {
                        record_pattern_expressions(pattern, collector);
                    }
                }
            }
        }
    }
}

fn collect_binding_identifiers<'ast>(binding: &'ast Binding, out: &mut Vec<Identifier>) {
    match binding {
        Binding::Identifier(identifier) => out.push(*identifier),
        Binding::Pattern(pattern) => collect_pattern_identifiers(pattern, out),
    }
}

fn collect_pattern_identifiers(pattern: &Pattern, out: &mut Vec<Identifier>) {
    match pattern {
        Pattern::Object(object) => {
            for element in object.bindings() {
                match element {
                    ObjectPatternElement::SingleName { ident, .. }
                    | ObjectPatternElement::RestProperty { ident, .. } => out.push(*ident),
                    ObjectPatternElement::Pattern { pattern, .. } => {
                        collect_pattern_identifiers(pattern, out);
                    }
                    ObjectPatternElement::AssignmentPropertyAccess { .. }
                    | ObjectPatternElement::AssignmentRestPropertyAccess { .. } => {}
                }
            }
        }
        Pattern::Array(array) => {
            for element in array.bindings() {
                match element {
                    ArrayPatternElement::SingleName { ident, .. }
                    | ArrayPatternElement::SingleNameRest { ident } => out.push(*ident),
                    ArrayPatternElement::Pattern { pattern, .. }
                    | ArrayPatternElement::PatternRest { pattern } => {
                        collect_pattern_identifiers(pattern, out);
                    }
                    ArrayPatternElement::PropertyAccess { .. }
                    | ArrayPatternElement::PropertyAccessRest { .. }
                    | ArrayPatternElement::Elision => {}
                }
            }
        }
    }
}

/// Proves which direct `const` and `let` declarations in a straight-line
/// `StatementList` (`FunctionBody` activation or `Block`) are guaranteed to be
/// initialized before any closure capturing them can execute.
///
/// Soundness invariants:
/// - The enclosing function has no direct `eval` (`!dynamically_visible`,
///   `!env.eval_visible`) and no enclosing or body `with` scope, and for
///   `Activation` has simple parameters (`body_environment_id.is_none()`).
/// - All direct hoisted function declarations in `items` are indexed by symbol
///   before the sequential scan.
/// - As `items` are walked in execution order, `ReachableSymCollector` records
///   every identifier visited in any earlier statement, earlier declarator,
///   current declarator's initializer/pattern expressions, or nested closure
///   created there — and transitively expands any hoisted function declaration
///   whose symbol is referenced (fixed point).
/// - A `const`/`let` binding `x` declared at position `i` is proven
///   `BeforeAnyReference` only when `x`'s symbol has never appeared anywhere
///   reachable before or during its own declaration: neither any non-hoisted
///   closure created before/during `decl(x)` nor any hoisted function
///   transitively referenced before/during `decl(x)` can name `x`, and no
///   outside code can obtain a reference to an unreferenced local hoisted
///   function in lexical scope.
/// - In sloppy blocks, a direct `FunctionDeclaration` may also be copied into
///   the enclosing function's `var` scope at statement time (Annex B.3.3), so
///   it is conservatively treated as escaped when encountered in the scan.
fn proven_lexical_bindings_in_statement_list(
    items: &[StatementListItem],
    scope_kind: LexicalScopeKind,
    analysis: &Analysis<'_>,
    interner: &Interner,
) -> BTreeSet<String> {
    let mut hoisted_fns: BTreeMap<Sym, Vec<&Declaration>> = BTreeMap::new();
    for item in items {
        if let StatementListItem::Declaration(declaration) = item {
            let sym = match declaration.as_ref() {
                Declaration::FunctionDeclaration(decl) => Some(decl.name().sym()),
                Declaration::GeneratorDeclaration(decl) => Some(decl.name().sym()),
                Declaration::AsyncFunctionDeclaration(decl) => Some(decl.name().sym()),
                Declaration::AsyncGeneratorDeclaration(decl) => Some(decl.name().sym()),
                Declaration::Lexical(_) | Declaration::ClassDeclaration(_) => None,
            };
            if let Some(sym) = sym {
                hoisted_fns
                    .entry(sym)
                    .or_default()
                    .push(declaration.as_ref());
            }
        }
    }

    let mut collector = ReachableSymCollector::new(&hoisted_fns);
    let mut proven = BTreeSet::new();
    let mut bound_ids = Vec::new();

    for item in items {
        match item {
            StatementListItem::Declaration(declaration) => match declaration.as_ref() {
                Declaration::FunctionDeclaration(func) => {
                    // Hoisted during instantiation. In a sloppy block (or when
                    // Annex B copies the binding to the enclosing var scope at
                    // declaration time), evaluating the declaration can publish
                    // the closure to an outer binding, so treat it as escaped.
                    let annex_b_escapes = match scope_kind {
                        LexicalScopeKind::Activation => false,
                        LexicalScopeKind::Block { strict } => {
                            !strict
                                || analysis
                                    .annex_b_function_plans
                                    .contains_key(&function_declaration_key(func))
                        }
                    };
                    if annex_b_escapes {
                        collector.record_node(declaration.as_ref());
                    }
                }
                Declaration::GeneratorDeclaration(_)
                | Declaration::AsyncFunctionDeclaration(_)
                | Declaration::AsyncGeneratorDeclaration(_) => {
                    // Hoisted during instantiation; evaluating the declaration
                    // item at statement time is a no-op.
                }
                Declaration::Lexical(lexical) => match lexical {
                    LexicalDeclaration::Const(list) | LexicalDeclaration::Let(list) => {
                        for variable in list.as_ref() {
                            if let Some(init) = variable.init() {
                                collector.record_node(init);
                            }
                            record_binding_expressions(variable.binding(), &mut collector);
                            bound_ids.clear();
                            collect_binding_identifiers(variable.binding(), &mut bound_ids);
                            for ident in &bound_ids {
                                let name = interner.resolve_expect(ident.sym()).to_string();
                                if name != "arguments"
                                    && !collector.seen_syms.contains(&ident.sym())
                                {
                                    let storage_name = match scope_kind {
                                        LexicalScopeKind::Activation => name,
                                        LexicalScopeKind::Block { .. } => {
                                            scoped_lexical_binding_storage_name(&name, ident.span())
                                        }
                                    };
                                    proven.insert(storage_name);
                                }
                            }
                        }
                    }
                    LexicalDeclaration::Using(_) | LexicalDeclaration::AwaitUsing(_) => {
                        collector.record_node(declaration.as_ref());
                    }
                },
                Declaration::ClassDeclaration(_) => {
                    collector.record_node(declaration.as_ref());
                }
            },
            StatementListItem::Statement(statement) => {
                collector.record_node(statement.as_ref());
            }
        }
    }

    proven
}

impl Analysis<'_> {
    pub(crate) fn owned_environment_binding(
        &self,
        environment_id: EnvironmentId,
        name: &str,
        slot: u32,
        interner: &Interner,
    ) -> OwnedEnvBindingIr {
        let environment = &self.environment_plans[&environment_id];
        // An uncaptured block/head binding may be retained in the invocation
        // environment. Its write policy still comes from its source record.
        let source = if environment.binding_modes.contains_key(name) {
            environment
        } else {
            self.physical_binding_environments
                .get(name)
                .into_iter()
                .flatten()
                .map(|id| &self.environment_plans[id])
                .find(|source| {
                    source.owner_id == environment.owner_id
                        && source.binding_modes.contains_key(name)
                })
                .unwrap_or_else(|| {
                    panic!("owned source binding `{name}` must have an analyzed write policy")
                })
        };
        let mode = source.binding_modes[name];
        let named_self = source.kind == EnvironmentKind::NamedFunctionExpression
            || (matches!(
                environment.kind,
                EnvironmentKind::Activation | EnvironmentKind::FunctionParameters
            ) && mode == BindingMode::Const
                && self
                    .function_plans
                    .get(&environment.owner_id)
                    .is_some_and(|function| {
                        function.activation_self_binding_name() == Some(name)
                            && (self.owner_plans[&environment.owner_id]
                                .body_environment_id
                                .is_some()
                                || !lexically_declared_names(function.body).into_iter().any(
                                    |bound| interner.resolve_expect(bound).to_string() == name,
                                ))
                    }));
        let mutability = if mode == BindingMode::Const {
            EnvironmentBindingMutabilityIr::Immutable {
                strict: !named_self,
            }
        } else {
            EnvironmentBindingMutabilityIr::Mutable
        };
        OwnedEnvBindingIr {
            name: name.to_string(),
            slot,
            mutability,
        }
    }

    /// The TDZ policy of a cell another body captures, decided from the
    /// binding's physical environment (`environment_id`, the capture's own).
    ///
    /// Only bindings that are guaranteed initialized before any closure able to
    /// name them can execute are `BeforeAnyReference`:
    ///
    /// - a `var` of a function or module owner (FunctionDeclarationInstantiation
    ///   steps 27-28, module InitializeEnvironment). Its cell also holds
    ///   `undefined` from allocation, the value instantiation gives it;
    /// - a top-level function declaration of a function owner (steps 35-36:
    ///   lowering emits the root function initializations before any body
    ///   statement), and a binding the separate body record initializes when it
    ///   is created (`begin_function_body_environment` initializes exactly the
    ///   `var` and function names);
    /// - a parameter of a list without expressions. Such a list keeps the plain
    ///   `Activation` kind (`prepare_function_body_environment`), and no closure
    ///   exists before its last parameter is bound;
    /// - a `const` or `let` binding in a non-module, non-script function
    ///   activation (with simple parameters) or lexical `Block` with no direct
    ///   `eval` or `with`, whose declaration strictly precedes every non-hoisted
    ///   closure or transitively reachable hoisted function that names it
    ///   (`leading_const_bindings`).
    ///
    /// Everything else keeps the check: `using`/`await using`, `const`/`let`
    /// named before or during its own declaration (including by an escaped or
    /// called hoisted function), `switch` case bindings, `for`-head bindings,
    /// class bindings, parameters of a list with expressions
    /// (`FunctionParameters`), imports, Script and eval owners, Annex B
    /// function copies, `arguments` and module lexical/function declarations
    /// (a cyclic import can run before the module body).
    pub(crate) fn captured_binding_initialization(
        &self,
        environment_id: EnvironmentId,
        name: &str,
    ) -> CapturedBindingInitializationIr {
        let checked = CapturedBindingInitializationIr::Checked;
        let Some(environment) = self.environment_plans.get(&environment_id) else {
            return checked;
        };
        if environment.owner_id == SCRIPT_OWNER_ID
            || matches!(name, "arguments" | LEXICAL_ARGUMENTS_NAME)
        {
            return checked;
        }
        let (Some(owner), Some(function), Some(mode)) = (
            self.owner_plans.get(&environment.owner_id),
            self.function_plans.get(&environment.owner_id),
            environment.binding_modes.get(name).copied(),
        ) else {
            return checked;
        };
        let annex_b_copy = self
            .annex_b_function_plans
            .values()
            .any(|plan| plan.owner_id == environment.owner_id && plan.source_name == name);
        if annex_b_copy {
            return checked;
        }
        let module = match function.protocol {
            FunctionProtocolIr::ModuleActivation | FunctionProtocolIr::AsyncModuleActivation => {
                true
            }
            FunctionProtocolIr::OrdinaryCallOnly
            | FunctionProtocolIr::OrdinaryCallAndConstruct
            | FunctionProtocolIr::Arrow
            | FunctionProtocolIr::Generator
            | FunctionProtocolIr::Async
            | FunctionProtocolIr::AsyncArrow
            | FunctionProtocolIr::AsyncGenerator
            | FunctionProtocolIr::ObjectMethod(_)
            | FunctionProtocolIr::ObjectGetter
            | FunctionProtocolIr::ObjectSetter
            | FunctionProtocolIr::ClassConstructor
            | FunctionProtocolIr::ClassMethod(_)
            | FunctionProtocolIr::ClassGetter
            | FunctionProtocolIr::ClassSetter => false,
        };
        if matches!(mode, BindingMode::Const | BindingMode::Let) {
            let eligible_env = match environment.kind {
                EnvironmentKind::Activation => {
                    environment_id == owner.activation_environment_id
                        && owner.body_environment_id.is_none()
                }
                EnvironmentKind::Block => true,
                _ => false,
            };
            let proven_lexical = !module
                && eligible_env
                && self
                    .leading_const_bindings
                    .get(&environment_id)
                    .is_some_and(|names| names.contains(name));
            if proven_lexical {
                return CapturedBindingInitializationIr::BeforeAnyReference;
            }
            if mode == BindingMode::Const {
                return checked;
            }
        }
        let function_declaration = owner.function_bindings.contains_key(name);
        let instantiated = match environment.kind {
            EnvironmentKind::Activation => {
                environment_id == owner.activation_environment_id
                    && (mode == BindingMode::Var
                        || (!module
                            && (function_declaration || owner.parameter_names.contains(name))))
            }
            EnvironmentKind::FunctionBody => {
                !module
                    && Some(environment_id) == owner.body_environment_id
                    && (mode == BindingMode::Var || function_declaration)
            }
            EnvironmentKind::FunctionParameters
            | EnvironmentKind::ParameterEvalVariable
            | EnvironmentKind::Block
            | EnvironmentKind::WithObject
            | EnvironmentKind::ClassName
            | EnvironmentKind::NamedFunctionExpression
            | EnvironmentKind::SwitchCaseBlock
            | EnvironmentKind::CatchParameter
            | EnvironmentKind::SimpleCatchParameter
            | EnvironmentKind::ForLexicalHead
            | EnvironmentKind::ForInOfTdzHead
            | EnvironmentKind::ForInOfIteration => false,
        };
        if instantiated {
            CapturedBindingInitializationIr::BeforeAnyReference
        } else {
            checked
        }
    }

    pub(crate) fn owner_environment_binding(
        &self,
        owner_id: &str,
        name: &str,
        slot: u32,
        interner: &Interner,
    ) -> OwnedEnvBindingIr {
        self.owned_environment_binding(
            self.owner_plans[owner_id].activation_environment_id,
            name,
            slot,
            interner,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use scriptw_front::{parse, ParseOptions};

    fn lowered_program(source: &str, options: ParseOptions) -> ProgramIr {
        let parsed = parse(source, options).expect("fixture should parse");
        let lowered = crate::lower(&parsed);
        assert!(lowered.is_wasm_supported(), "{:?}", lowered.diagnostics);
        lowered
    }

    fn capture_init(
        program: &ProgramIr,
        function_name: &str,
        source_name: &str,
    ) -> CapturedBindingInitializationIr {
        let function = program
            .script
            .as_ref()
            .expect("script ir should exist")
            .functions
            .iter()
            .find(|function| function.name == function_name)
            .unwrap_or_else(|| panic!("missing function `{function_name}`"));
        function
            .captured_bindings
            .iter()
            .find(|capture| capture.source_name == source_name)
            .unwrap_or_else(|| panic!("`{function_name}` should capture `{source_name}`"))
            .initialization
    }

    fn single_arrow_capture_init(
        program: &ProgramIr,
        source_name: &str,
    ) -> CapturedBindingInitializationIr {
        let arrows: Vec<_> = program
            .script
            .as_ref()
            .expect("script ir should exist")
            .functions
            .iter()
            .filter(|function| function.protocol == FunctionProtocolIr::Arrow)
            .collect();
        assert_eq!(arrows.len(), 1, "expected a single arrow function");
        arrows[0]
            .captured_bindings
            .iter()
            .find(|capture| capture.source_name == source_name)
            .unwrap_or_else(|| panic!("arrow should capture `{source_name}`"))
            .initialization
    }

    #[test]
    fn non_escaping_hoisted_and_dominated_lexical_bindings_are_proven() {
        let program = lowered_program(
            r#"
            function run(seed) {
                "use strict";
                ;
                function hoisted() { return [now, label, flag, empty, neg, sum, big, tpl, alias, derived, table]; }
                var priorVar = 1;
                let priorLet = 2;
                let bareLet;
                const now = 1700000000000;
                const label = "ok", flag = !false, empty = null;
                const neg = -42, sum = (60 * 1000) + (~0), big = 99n, tpl = `plain`;
                const alias = now, derived = neg + 1;
                const table = [{ id: "u1", tags: [1, true] }];
                const buckets = new Map();
                const afterCall = 7;
                function handle() {
                    return [priorVar, priorLet, bareLet, now, label, flag, empty, neg, sum, big, tpl, alias, derived, table, buckets, afterCall];
                }
                return [hoisted, handle, () => [now, table, buckets, afterCall, priorLet, bareLet]];
            }
            run(0);
            "#,
            ParseOptions::script(),
        );
        for proven in [
            "priorVar",
            "priorLet",
            "bareLet",
            "now",
            "label",
            "flag",
            "empty",
            "neg",
            "sum",
            "big",
            "tpl",
            "alias",
            "derived",
            "table",
            "buckets",
            "afterCall",
        ] {
            assert_eq!(
                capture_init(&program, "handle", proven),
                CapturedBindingInitializationIr::BeforeAnyReference,
                "handle -> {proven}"
            );
        }
        for proven in [
            "now", "label", "flag", "empty", "neg", "sum", "big", "tpl", "alias", "derived",
            "table",
        ] {
            assert_eq!(
                capture_init(&program, "hoisted", proven),
                CapturedBindingInitializationIr::BeforeAnyReference,
                "hoisted -> {proven}"
            );
        }
        for proven in [
            "now",
            "table",
            "buckets",
            "afterCall",
            "priorLet",
            "bareLet",
        ] {
            assert_eq!(
                single_arrow_capture_init(&program, proven),
                CapturedBindingInitializationIr::BeforeAnyReference,
                "arrow -> {proven}"
            );
        }
    }

    #[test]
    fn non_leading_const_dominating_arrow_and_block_const_are_proven() {
        let program = lowered_program(
            r#"
            function handle(request) {
                if (request.method !== "POST") return 405;
                let order;
                try {
                    order = JSON.parse(request.body);
                } catch (error) {
                    return 400;
                }
                const prices = { tea: 350, cake: 450 };
                for (const item of order.items) {
                    if (!prices[item.sku]) return 422;
                }
                return order.items.map(item => prices[item.sku] * item.quantity);
            }
            function blockScope(items) {
                const out = [];
                for (const item of items) {
                    const label = String(item);
                    let count = item + 1;
                    out.push(function readBlock() { return [label, count]; });
                }
                return out;
            }
            function destructured(props) {
                const { a } = props;
                const [b, c] = props.pair;
                return function readDestructured() { return [a, b, c]; };
            }
            handle({ method: "POST", body: "{}", items: [] });
            blockScope([1]);
            destructured({ a: 1, pair: [2, 3] });
            "#,
            ParseOptions::script(),
        );
        assert_eq!(
            single_arrow_capture_init(&program, "prices"),
            CapturedBindingInitializationIr::BeforeAnyReference
        );
        assert_eq!(
            capture_init(&program, "readBlock", "label"),
            CapturedBindingInitializationIr::BeforeAnyReference
        );
        assert_eq!(
            capture_init(&program, "readBlock", "count"),
            CapturedBindingInitializationIr::BeforeAnyReference
        );
        for name in ["a", "b", "c"] {
            assert_eq!(
                capture_init(&program, "readDestructured", name),
                CapturedBindingInitializationIr::BeforeAnyReference,
                "readDestructured -> {name}"
            );
        }
    }

    #[test]
    fn property_name_does_not_escape_hoisted_function_but_shorthand_does() {
        let non_escaping = lowered_program(
            r#"
            function outer(obj) {
                const meta = { read: obj.read };
                const buckets = new Map();
                function read() { return [meta, buckets]; }
                return read;
            }
            outer({ read: 1 });
            "#,
            ParseOptions::script(),
        );
        assert_eq!(
            capture_init(&non_escaping, "read", "buckets"),
            CapturedBindingInitializationIr::BeforeAnyReference
        );

        let escaping = lowered_program(
            r#"
            function outer(sink) {
                sink({ read });
                const buckets = new Map();
                function read() { return buckets; }
                return read;
            }
            outer(() => {});
            "#,
            ParseOptions::script(),
        );
        assert_eq!(
            capture_init(&escaping, "read", "buckets"),
            CapturedBindingInitializationIr::Checked
        );
    }

    #[test]
    fn leading_const_inside_module_function_is_proven_but_module_top_level_stays_checked() {
        let program = lowered_program(
            r#"
            export const moduleTop = 1;
            export function readModuleTop() { return moduleTop; }
            export function make(simple) {
                const localConst = 42;
                return function readLocal() { return [simple, localConst, moduleTop]; };
            }
            "#,
            ParseOptions::module(),
        );
        assert_eq!(
            capture_init(&program, "readModuleTop", "moduleTop"),
            CapturedBindingInitializationIr::Checked,
            "module top-level const can be observed in TDZ via cyclic import"
        );
        assert_eq!(
            capture_init(&program, "readLocal", "moduleTop"),
            CapturedBindingInitializationIr::Checked
        );
        assert_eq!(
            capture_init(&program, "readLocal", "localConst"),
            CapturedBindingInitializationIr::BeforeAnyReference
        );
        assert_eq!(
            capture_init(&program, "readLocal", "simple"),
            CapturedBindingInitializationIr::BeforeAnyReference
        );
    }

    #[test]
    fn multi_declarator_const_stops_at_reachable_hoisted_closure() {
        let program = lowered_program(
            r#"
            function outer() {
                function helper() { return [first, second, third]; }
                const first = 1, second = helper(), third = 2;
                return helper;
            }
            outer();
            "#,
            ParseOptions::script(),
        );
        assert_eq!(
            capture_init(&program, "helper", "first"),
            CapturedBindingInitializationIr::BeforeAnyReference
        );
        assert_eq!(
            capture_init(&program, "helper", "second"),
            CapturedBindingInitializationIr::Checked
        );
        assert_eq!(
            capture_init(&program, "helper", "third"),
            CapturedBindingInitializationIr::Checked
        );
    }

    #[test]
    fn observable_tdz_and_restricted_cases_remain_checked() {
        let cases = [
            (
                "call before const",
                "function outer() { read(); const x = 1; function read() { return x; } } outer();",
                "x",
            ),
            (
                "call before bare let",
                "function outer() { read(); let x; function read() { return x; } } outer();",
                "x",
            ),
            (
                "hoisted closure escaped before const",
                "function outer(sink) { sink(read); const x = 1; function read() { return x; } } outer(() => {});",
                "x",
            ),
            (
                "transitive hoisted closure escape before const",
                "function outer(sink) { sink(first); const x = 1; function first() { return read(); } function read() { return x; } } outer(() => {});",
                "x",
            ),
            (
                "non-hoisted closure created before const",
                "function outer(sink) { const read = function read() { return x; }; sink(read); const x = 1; return read; } outer(() => {});",
                "x",
            ),
            (
                "non-hoisted closure before const calling hoisted closure",
                "function outer(sink) { sink(() => read()); const x = 1; function read() { return x; } } outer(() => {});",
                "x",
            ),
            (
                "initializer calling hoisted closure",
                "function outer() { const x = read(); function read() { return x; } return read; } outer();",
                "x",
            ),
            (
                "default parameter calling hoisted closure",
                "function outer(a = read()) { function read() { return x; } const x = 1; return a; } outer();",
                "x",
            ),
            (
                "simple default parameter",
                "function outer(a = 0) { const x = 1; return function read() { return x; }; } outer();",
                "x",
            ),
            (
                "destructuring parameter",
                "function outer({ a }) { const x = 1; return function read() { return x; }; } outer({ a: 1 });",
                "x",
            ),
            (
                "rest parameter",
                "function outer(...rest) { const x = 1; return function read() { return x; }; } outer();",
                "x",
            ),
            (
                "self reference",
                "function outer() { const x = x; return function read() { return x; }; } outer();",
                "x",
            ),
            (
                "forward reference in multi-declarator",
                "function outer() { const a = x, x = 1; return function read() { return [a, x]; }; } outer();",
                "x",
            ),
            (
                "destructuring default observing sibling in TDZ",
                "function outer(obj) { const { a = () => x, x = 1 } = obj; return function read() { return [a, x]; }; } outer({});",
                "x",
            ),
            (
                "object literal with computed key calling hoisted closure",
                "function outer() { const x = { [read()]: 1 }; function read() { return x; } return read; } outer();",
                "x",
            ),
            (
                "object literal with getter referencing self",
                "function outer() { const x = { get a() { return x; } }; return function read() { return x; }; } outer();",
                "x",
            ),
            (
                "using binding itself remains checked",
                "function outer() { using x = null; return function read() { return x; }; } outer();",
                "x",
            ),
            (
                "class binding itself remains checked",
                "function outer() { class x {} return function read() { return x; }; } outer();",
                "x",
            ),
            (
                "switch case const remains checked",
                "function outer(k) { switch (k) { case 1: return function read() { return x; }; case 2: const x = 1; break; } } outer(1);",
                "x",
            ),
            (
                "sloppy block Annex B function before const",
                "function outer(sink) { { function read() { return x; } sink(); const x = 1; } } outer(() => {});",
                "x",
            ),
            (
                "impure let before const calling hoisted closure",
                "function outer() { let a = read(); const x = 1; function read() { return x; } return a; } outer();",
                "x",
            ),
            (
                "direct eval in scope",
                "function outer() { const x = 1; eval('0'); return function read() { return x; }; } outer();",
                "x",
            ),
            (
                "enclosing with scope",
                "with ({}) { function outer() { const x = 1; return function read() { return x; }; } outer(); }",
                "x",
            ),
            (
                "body with scope",
                "function outer(obj) { const x = 1; with (obj) { return function read() { return x; }; } } outer({});",
                "x",
            ),
            (
                "script top-level const",
                "const x = 1; function read() { return x; } read();",
                "x",
            ),
        ];

        for (label, source, name) in cases {
            let program = lowered_program(source, ParseOptions::script());
            assert_eq!(
                capture_init(&program, "read", name),
                CapturedBindingInitializationIr::Checked,
                "case `{label}` must stay Checked"
            );
        }
    }
}
