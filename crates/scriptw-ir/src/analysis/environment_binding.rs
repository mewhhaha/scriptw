//! BindingCell policies belong to the analyzed source environment, including
//! cells retained in an activation whose names are not visible to direct eval.

use super::*;
use boa_interner::Sym;

const MAX_PURE_INITIALIZER_NODES: usize = 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PureInitializerKind {
    /// Evaluates to a non-BigInt primitive without throwing or invoking user
    /// code or any coercion hook (`valueOf`/`toString`/`@@toPrimitive`).
    NonBigIntPrimitive,
    /// Evaluates without throwing or invoking user code (e.g. a BigInt
    /// literal, a plain array/object literal, or a read of an earlier proven
    /// leading `const`), but must not feed unary/binary coercion operators.
    Value,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PureExprRequirement {
    NonBigIntPrimitive,
    AnyPureValue,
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
        let Some(owner) = analysis.owner_plans.get(function_id) else {
            continue;
        };
        if owner.body_environment_id.is_some()
            || !parameters_are_simple(function.parameters)
            || function_has_enclosing_or_body_with(analysis, function_id, owner)
        {
            continue;
        }
        let Some(activation) = analysis
            .environment_plans
            .get(&owner.activation_environment_id)
        else {
            continue;
        };
        if activation.kind != EnvironmentKind::Activation {
            continue;
        }
        let names = leading_const_names(function.body.statements(), interner);
        if !names.is_empty() {
            proven.insert(owner.activation_environment_id, names);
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

fn leading_const_names(items: &[StatementListItem], interner: &Interner) -> BTreeSet<String> {
    let mut proven_consts = BTreeSet::new();
    let mut proven_const_syms = BTreeSet::new();
    let mut proven_primitive_const_syms = BTreeSet::new();

    for item in items {
        match item {
            StatementListItem::Declaration(declaration) => match declaration.as_ref() {
                Declaration::FunctionDeclaration(_)
                | Declaration::GeneratorDeclaration(_)
                | Declaration::AsyncFunctionDeclaration(_)
                | Declaration::AsyncGeneratorDeclaration(_) => {
                    // Hoisted during FunctionDeclarationInstantiation; evaluating
                    // the declaration item at statement time is a no-op.
                }
                Declaration::Lexical(lexical) => match lexical {
                    LexicalDeclaration::Const(list) => {
                        let mut all_pure = true;
                        for variable in list.as_ref() {
                            let Binding::Identifier(identifier) = variable.binding() else {
                                all_pure = false;
                                break;
                            };
                            let Some(init) = variable.init() else {
                                all_pure = false;
                                break;
                            };
                            let Some(purity) = classify_pure_initializer(
                                init,
                                interner,
                                &proven_const_syms,
                                &proven_primitive_const_syms,
                            ) else {
                                all_pure = false;
                                break;
                            };
                            let sym = identifier.sym();
                            let name = interner.resolve_expect(sym).to_string();
                            if name != "arguments" {
                                proven_consts.insert(name);
                                proven_const_syms.insert(sym);
                                if purity == PureInitializerKind::NonBigIntPrimitive {
                                    proven_primitive_const_syms.insert(sym);
                                }
                            }
                        }
                        if !all_pure {
                            break;
                        }
                    }
                    LexicalDeclaration::Let(list) => {
                        let all_pure = list.as_ref().iter().all(|variable| {
                            matches!(variable.binding(), Binding::Identifier(_))
                                && variable.init().is_none_or(|init| {
                                    classify_pure_initializer(
                                        init,
                                        interner,
                                        &proven_const_syms,
                                        &proven_primitive_const_syms,
                                    )
                                    .is_some()
                                })
                        });
                        if !all_pure {
                            break;
                        }
                    }
                    LexicalDeclaration::Using(_) | LexicalDeclaration::AwaitUsing(_) => break,
                },
                Declaration::ClassDeclaration(_) => break,
            },
            StatementListItem::Statement(statement) => match statement.as_ref() {
                Statement::Empty => {}
                Statement::Var(var) => {
                    let all_pure = var.0.as_ref().iter().all(|variable| {
                        matches!(variable.binding(), Binding::Identifier(_))
                            && variable.init().is_none_or(|init| {
                                classify_pure_initializer(
                                    init,
                                    interner,
                                    &proven_const_syms,
                                    &proven_primitive_const_syms,
                                )
                                .is_some()
                            })
                    });
                    if !all_pure {
                        break;
                    }
                }
                Statement::Expression(expression) => {
                    // Allows directive prologues (`"use strict";`) and other
                    // strictly pure, non-invoking expression statements.
                    if classify_pure_initializer(
                        expression,
                        interner,
                        &proven_const_syms,
                        &proven_primitive_const_syms,
                    )
                    .is_none()
                    {
                        break;
                    }
                }
                Statement::Block(_)
                | Statement::If(_)
                | Statement::DoWhileLoop(_)
                | Statement::WhileLoop(_)
                | Statement::ForLoop(_)
                | Statement::ForInLoop(_)
                | Statement::ForOfLoop(_)
                | Statement::Switch(_)
                | Statement::Continue(_)
                | Statement::Break(_)
                | Statement::Return(_)
                | Statement::Labelled(_)
                | Statement::Throw(_)
                | Statement::Try(_)
                | Statement::With(_)
                | Statement::Debugger => break,
            },
        }
    }

    proven_consts
}

fn classify_pure_initializer(
    expression: &Expression,
    interner: &Interner,
    proven_consts: &BTreeSet<Sym>,
    proven_primitive_consts: &BTreeSet<Sym>,
) -> Option<PureInitializerKind> {
    let kind = match expression.flatten() {
        Expression::Literal(literal) if matches!(literal.kind(), LiteralKind::BigInt(_)) => {
            PureInitializerKind::Value
        }
        Expression::ArrayLiteral(_) | Expression::ObjectLiteral(_) => PureInitializerKind::Value,
        Expression::Identifier(identifier)
            if !proven_primitive_consts.contains(&identifier.sym()) =>
        {
            PureInitializerKind::Value
        }
        _ => PureInitializerKind::NonBigIntPrimitive,
    };
    let requirement = match kind {
        PureInitializerKind::NonBigIntPrimitive => PureExprRequirement::NonBigIntPrimitive,
        PureInitializerKind::Value => PureExprRequirement::AnyPureValue,
    };
    check_pure_initializer(
        expression,
        requirement,
        interner,
        proven_consts,
        proven_primitive_consts,
    )
    .then_some(kind)
}

fn check_pure_initializer(
    root: &Expression,
    root_requirement: PureExprRequirement,
    interner: &Interner,
    proven_consts: &BTreeSet<Sym>,
    proven_primitive_consts: &BTreeSet<Sym>,
) -> bool {
    let mut worklist = vec![(root, root_requirement)];
    let mut remaining = MAX_PURE_INITIALIZER_NODES;
    while let Some((expression, requirement)) = worklist.pop() {
        if remaining == 0 {
            return false;
        }
        remaining -= 1;
        match expression.flatten() {
            Expression::Literal(literal) => match literal.kind() {
                LiteralKind::String(_)
                | LiteralKind::Num(_)
                | LiteralKind::Int(_)
                | LiteralKind::Bool(_)
                | LiteralKind::Null
                | LiteralKind::Undefined => {}
                LiteralKind::BigInt(_) => {
                    if requirement == PureExprRequirement::NonBigIntPrimitive {
                        return false;
                    }
                }
            },
            Expression::TemplateLiteral(template) => {
                if !template
                    .elements()
                    .iter()
                    .all(|element| matches!(element, TemplateElement::String(_)))
                {
                    return false;
                }
            }
            Expression::Identifier(identifier) => {
                let allowed = match requirement {
                    PureExprRequirement::NonBigIntPrimitive => {
                        proven_primitive_consts.contains(&identifier.sym())
                    }
                    PureExprRequirement::AnyPureValue => proven_consts.contains(&identifier.sym()),
                };
                if !allowed {
                    return false;
                }
            }
            Expression::Unary(unary) => {
                let pure_op = match unary.op() {
                    UnaryOp::Plus
                    | UnaryOp::Minus
                    | UnaryOp::Not
                    | UnaryOp::Tilde
                    | UnaryOp::Void
                    | UnaryOp::TypeOf => true,
                    UnaryOp::Delete => false,
                };
                if !pure_op {
                    return false;
                }
                worklist.push((unary.target(), PureExprRequirement::NonBigIntPrimitive));
            }
            Expression::Binary(binary) => {
                let pure_op = match binary.op() {
                    BinaryOp::Arithmetic(_)
                    | BinaryOp::Bitwise(_)
                    | BinaryOp::Logical(_)
                    | BinaryOp::Comma => true,
                    BinaryOp::Relational(
                        RelationalOp::Equal
                        | RelationalOp::NotEqual
                        | RelationalOp::StrictEqual
                        | RelationalOp::StrictNotEqual
                        | RelationalOp::GreaterThan
                        | RelationalOp::GreaterThanOrEqual
                        | RelationalOp::LessThan
                        | RelationalOp::LessThanOrEqual,
                    ) => true,
                    BinaryOp::Relational(RelationalOp::In | RelationalOp::InstanceOf) => false,
                };
                if !pure_op {
                    return false;
                }
                worklist.push((binary.lhs(), PureExprRequirement::NonBigIntPrimitive));
                worklist.push((binary.rhs(), PureExprRequirement::NonBigIntPrimitive));
            }
            Expression::Conditional(conditional) => {
                worklist.push((
                    conditional.condition(),
                    PureExprRequirement::NonBigIntPrimitive,
                ));
                worklist.push((
                    conditional.if_true(),
                    PureExprRequirement::NonBigIntPrimitive,
                ));
                worklist.push((
                    conditional.if_false(),
                    PureExprRequirement::NonBigIntPrimitive,
                ));
            }
            Expression::ArrayLiteral(array) if requirement == PureExprRequirement::AnyPureValue => {
                for element in array.as_ref().iter().flatten() {
                    if matches!(element, Expression::Spread(_)) {
                        return false;
                    }
                    worklist.push((element, PureExprRequirement::AnyPureValue));
                }
            }
            Expression::ObjectLiteral(object)
                if requirement == PureExprRequirement::AnyPureValue =>
            {
                for property in object.properties() {
                    let PropertyDefinition::Property(PropertyName::Literal(name), value) = property
                    else {
                        return false;
                    };
                    if interner.resolve_expect(name.sym()).utf8() == Some("__proto__") {
                        return false;
                    }
                    worklist.push((value, PureExprRequirement::AnyPureValue));
                }
            }
            _ => return false,
        }
    }
    true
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
    /// - a top-level `const` binding in a non-module, non-script function
    ///   activation with simple identifier parameters (no defaults,
    ///   destructuring, or rest), no direct `eval` or `with`, whose
    ///   declaration sits in a strictly pure, non-invoking leading prefix of
    ///   the function body (`leading_const_bindings`).
    ///
    /// Everything else keeps the check: `let`, `using`, non-leading or
    /// non-pure `const`, class bindings, parameters of a list with expressions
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
        if mode == BindingMode::Const {
            let leading_const = !module
                && environment.kind == EnvironmentKind::Activation
                && environment_id == owner.activation_environment_id
                && owner.body_environment_id.is_none()
                && self
                    .leading_const_bindings
                    .get(&environment_id)
                    .is_some_and(|names| names.contains(name));
            return if leading_const {
                CapturedBindingInitializationIr::BeforeAnyReference
            } else {
                checked
            };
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
    fn leading_pure_const_captured_by_inner_function_and_arrow_is_proven() {
        let program = lowered_program(
            r#"
            function run(seed) {
                "use strict";
                ;
                function hoisted() { return [now, label, flag, empty, neg, sum, big, tpl, alias, derived, table]; }
                var priorVar = 1;
                let priorLet = 2;
                const now = 1700000000000;
                const label = "ok", flag = !false, empty = null;
                const neg = -42, sum = (60 * 1000) + (~0), big = 99n, tpl = `plain`;
                const alias = now, derived = neg + 1;
                const table = [{ id: "u1", tags: [1, true] }];
                const buckets = new Map();
                const afterCall = 7;
                function handle() {
                    return [priorVar, priorLet, now, label, flag, empty, neg, sum, big, tpl, alias, derived, table, buckets, afterCall];
                }
                return [hoisted, handle, () => [now, table, buckets, afterCall]];
            }
            run(0);
            "#,
            ParseOptions::script(),
        );
        for proven in [
            "now", "label", "flag", "empty", "neg", "sum", "big", "tpl", "alias", "derived",
            "table",
        ] {
            assert_eq!(
                capture_init(&program, "handle", proven),
                CapturedBindingInitializationIr::BeforeAnyReference,
                "handle -> {proven}"
            );
            assert_eq!(
                capture_init(&program, "hoisted", proven),
                CapturedBindingInitializationIr::BeforeAnyReference,
                "hoisted -> {proven}"
            );
        }
        assert_eq!(
            capture_init(&program, "handle", "priorLet"),
            CapturedBindingInitializationIr::Checked,
            "let TDZ check must not be weakened"
        );
        assert_eq!(
            capture_init(&program, "handle", "priorVar"),
            CapturedBindingInitializationIr::BeforeAnyReference
        );
        for checked in ["buckets", "afterCall"] {
            assert_eq!(
                capture_init(&program, "handle", checked),
                CapturedBindingInitializationIr::Checked,
                "handle -> {checked}"
            );
        }
        assert_eq!(
            single_arrow_capture_init(&program, "now"),
            CapturedBindingInitializationIr::BeforeAnyReference
        );
        assert_eq!(
            single_arrow_capture_init(&program, "table"),
            CapturedBindingInitializationIr::BeforeAnyReference
        );
        assert_eq!(
            single_arrow_capture_init(&program, "buckets"),
            CapturedBindingInitializationIr::Checked
        );
        assert_eq!(
            single_arrow_capture_init(&program, "afterCall"),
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
    fn multi_declarator_const_stops_prefix_at_first_impure_declarator() {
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
    fn tdz_and_impure_const_cases_remain_checked() {
        let cases = [
            (
                "call before const",
                "function outer() { read(); const x = 1; function read() { return x; } } outer();",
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
                "object destructuring const",
                "function outer() { const { x } = { x: 1 }; return function read() { return x; }; } outer();",
                "x",
            ),
            (
                "array destructuring const",
                "function outer() { const [x] = [1]; return function read() { return x; }; } outer();",
                "x",
            ),
            (
                "object literal with computed key",
                "function outer() { const x = { [read()]: 1 }; function read() { return x; } return read; } outer();",
                "x",
            ),
            (
                "object literal with getter",
                "function outer() { const x = { get a() { return x; } }; return function read() { return x; }; } outer();",
                "x",
            ),
            (
                "object literal with proto setter",
                "function outer() { const x = { __proto__: null }; return function read() { return x; }; } outer();",
                "x",
            ),
            (
                "coercive binary operator on object literal",
                "function outer() { const x = {} + 1; return function read() { return x; }; } outer();",
                "x",
            ),
            (
                "coercive binary operator on prior object const",
                "function outer() { const a = {}; const x = a + 1; return function read() { return x; }; } outer();",
                "x",
            ),
            (
                "coercive unary operator on array literal",
                "function outer() { const x = +[]; return function read() { return x; }; } outer();",
                "x",
            ),
            (
                "bigint unary plus can throw",
                "function outer() { const x = +1n; return function read() { return x; }; } outer();",
                "x",
            ),
            (
                "bigint mixed binary can throw",
                "function outer() { const x = 1n + 2; return function read() { return x; }; } outer();",
                "x",
            ),
            (
                "undefined identifier lookup",
                "function outer() { const x = undefined; return function read() { return x; }; } outer();",
                "x",
            ),
            (
                "class declaration before const",
                "function outer() { class C {} const x = 1; return function read() { return x; }; } outer();",
                "x",
            ),
            (
                "using declaration before const",
                "function outer() { using u = null; const x = 1; return function read() { return [u, x]; }; } outer();",
                "x",
            ),
            (
                "impure let before const",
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
