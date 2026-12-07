//! Constant propagation for immutable captured `const` bindings initialized
//! with pure primitive literals and proven `BeforeAnyReference`.
//!
//! Soundness requirements (all verified before propagation):
//! 1. The captured binding is an immutable `const` in an enclosing function
//!    `Activation` or lexical `Block` environment (never `let`/`var`, never
//!    script global or module top-level).
//! 2. `Analysis::captured_binding_initialization` proves
//!    `CapturedBindingInitializationIr::BeforeAnyReference`, which guarantees
//!    no TDZ `ReferenceError` is reachable and no `eval`/`with` can observe or
//!    shadow the binding.
//! 3. The initializer is a pure side-effect-free primitive literal expression
//!    (Number with exact IEEE-754 bit pattern preservation, Boolean, Null,
//!    Undefined, or String of at most `MAX_PROPAGATED_CONST_STRING_UNITS`
//!    UTF-16 code units). Reference-identity values (objects, arrays, symbols,
//!    functions) and identifier expressions are never propagated.
use super::*;

const MAX_PROPAGATED_CONST_STRING_UNITS: usize = 64;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum CapturedConstPrimitive {
    NumberBits(u64),
    Boolean(bool),
    String(String),
    Null,
    Undefined,
}

impl CapturedConstPrimitive {
    pub(super) fn to_typed_expr(&self) -> TypedExpr {
        match self {
            Self::NumberBits(bits) => {
                TypedExpr::from_info(ValueInfo::new(ValueKind::Number), ExprIr::Number(*bits))
            }
            Self::Boolean(value) => {
                TypedExpr::from_info(ValueInfo::new(ValueKind::Boolean), ExprIr::Boolean(*value))
            }
            Self::String(value) => TypedExpr::from_info(
                ScriptLowerer::string_value_info(value),
                ExprIr::String(value.clone()),
            ),
            Self::Null => TypedExpr::from_info(ValueInfo::new(ValueKind::Null), ExprIr::Null),
            Self::Undefined => TypedExpr::from_info(ValueInfo::undefined(), ExprIr::Undefined),
        }
    }
}

/// Evaluates a pure numeric literal expression without consulting any
/// identifier binding (so shadowed `NaN` / `Infinity` / `undefined` can never
/// be folded). Preserves exact IEEE-754 semantics, including `-0.0` and `NaN`.
fn pure_number_literal_expr(expr: &Expression) -> Option<f64> {
    match ScriptLowerer::unwrap_parenthesized_expr(expr) {
        Expression::Literal(literal) => match literal.kind() {
            LiteralKind::Num(value) => Some(*value),
            LiteralKind::Int(value) => Some(*value as f64),
            _ => None,
        },
        Expression::Unary(unary) => {
            let value = pure_number_literal_expr(unary.target())?;
            match unary.op() {
                UnaryOp::Plus => Some(value),
                UnaryOp::Minus => Some(-value),
                _ => None,
            }
        }
        Expression::Binary(binary) => {
            let mut links = vec![(binary.op(), binary.rhs())];
            let mut first = binary.lhs();
            while let Expression::Binary(inner) = ScriptLowerer::unwrap_parenthesized_expr(first) {
                links.push((inner.op(), inner.rhs()));
                first = inner.lhs();
            }
            let mut value = pure_number_literal_expr(first)?;
            for (op, rhs) in links.into_iter().rev() {
                let rhs = pure_number_literal_expr(rhs)?;
                value = match op {
                    BinaryOp::Arithmetic(ArithmeticOp::Add) => value + rhs,
                    BinaryOp::Arithmetic(ArithmeticOp::Sub) => value - rhs,
                    BinaryOp::Arithmetic(ArithmeticOp::Mul) => value * rhs,
                    BinaryOp::Arithmetic(ArithmeticOp::Div) => value / rhs,
                    BinaryOp::Arithmetic(ArithmeticOp::Mod) => value % rhs,
                    BinaryOp::Arithmetic(ArithmeticOp::Exp) => {
                        ScriptLowerer::static_pow(value, rhs)
                    }
                    _ => return None,
                };
            }
            Some(value)
        }
        _ => None,
    }
}

impl ScriptLowerer<'_> {
    pub(super) fn captured_const_primitive_for_capture(
        &self,
        storage_name: &str,
        capture: &CaptureBindingPlan,
    ) -> Option<CapturedConstPrimitive> {
        if capture.mode != BindingMode::Const {
            return None;
        }
        if TdzPlaceholderName::names_a_placeholder(storage_name) {
            return None;
        }
        let environment = self
            .analysis
            .environment_plans
            .get(&capture.environment_id)?;
        if environment.eval_visible
            || environment.owner_id == SCRIPT_OWNER_ID
            || environment.owner_id != capture.owner_id
            || !matches!(
                environment.kind,
                EnvironmentKind::Activation | EnvironmentKind::Block
            )
            || environment.binding_modes.get(storage_name) != Some(&BindingMode::Const)
        {
            return None;
        }
        if self
            .analysis
            .captured_binding_initialization(capture.environment_id, storage_name)
            != CapturedBindingInitializationIr::BeforeAnyReference
        {
            return None;
        }
        let init_expr = self
            .analysis
            .binding_inference
            .direct_const_initializer(&capture.owner_id, storage_name)?;
        self.static_captured_const_primitive(init_expr)
    }

    fn static_captured_const_primitive(
        &self,
        expression: &Expression,
    ) -> Option<CapturedConstPrimitive> {
        let expression = Self::unwrap_parenthesized_expr(expression);
        if self
            .analysis
            .module_execution
            .imports
            .contains_key(&(std::ptr::from_ref(expression) as usize))
        {
            return None;
        }
        if let Some(number) = pure_number_literal_expr(expression) {
            return Some(CapturedConstPrimitive::NumberBits(number.to_bits()));
        }
        match expression {
            Expression::Literal(literal) => match literal.kind() {
                LiteralKind::Bool(value) => Some(CapturedConstPrimitive::Boolean(*value)),
                LiteralKind::Null => Some(CapturedConstPrimitive::Null),
                LiteralKind::Undefined => Some(CapturedConstPrimitive::Undefined),
                LiteralKind::String(sym) => {
                    let units = self.interner.resolve_expect(*sym).utf16();
                    (units.len() <= MAX_PROPAGATED_CONST_STRING_UNITS).then(|| {
                        CapturedConstPrimitive::String(Self::utf16_units_to_runtime_string(units))
                    })
                }
                LiteralKind::Num(_) | LiteralKind::Int(_) | LiteralKind::BigInt(_) => None,
            },
            Expression::Unary(unary) if unary.op() == UnaryOp::Void => matches!(
                Self::unwrap_parenthesized_expr(unary.target()),
                Expression::Literal(_)
            )
            .then_some(CapturedConstPrimitive::Undefined),
            _ => None,
        }
    }

    pub(super) fn install_captured_const_primitive(
        &mut self,
        name: &str,
        storage_name: &str,
        value: CapturedConstPrimitive,
    ) {
        let scope_index = self.scopes.len() - 1;
        let binding = self.scopes[scope_index]
            .get(name)
            .expect("a capture is declared before installing its constant value");
        assert_eq!(binding.storage_name, storage_name);
        self.captured_const_primitives.insert(
            (scope_index, name.to_string()),
            (storage_name.to_string(), value),
        );
    }

    pub(super) fn lookup_captured_const_primitive(
        &self,
        name: &str,
        binding: &BindingInfo,
        location: BindingLookupLocation,
    ) -> Option<&CapturedConstPrimitive> {
        let BindingLookupLocation::Scope(scope_index) = location else {
            return None;
        };
        if self.captured_const_primitives.is_empty()
            || self.uses_runtime_identifier_environment_for(name)
        {
            return None;
        }
        let (storage_name, constant) = self
            .captured_const_primitives
            .get(&(scope_index, name.to_string()))?;
        (storage_name == &binding.storage_name).then_some(constant)
    }
}

/// Marks `BeforeAnyReference` `Const` captures whose reads were 100% eliminated
/// by constant propagation with `dead_after_folding = true`, provided this
/// function is not eval-visible (so direct `eval` cannot dynamically look up
/// the binding). Preserves the lexical capture graph in `captured_bindings`.
pub(super) fn mark_dead_folded_const_captures(
    function: &mut FunctionIr,
    folded_storage_names: &BTreeSet<String>,
) {
    if function.eval_environment.is_some() || folded_storage_names.is_empty() {
        return;
    }
    let dead_names: BTreeSet<String> = function
        .captured_bindings
        .iter()
        .filter(|capture| {
            capture.mode == BindingMode::Const
                && capture.initialization == CapturedBindingInitializationIr::BeforeAnyReference
                && folded_storage_names.contains(&capture.name)
                && !crate::ir::function_references_storage(function, &capture.name)
        })
        .map(|capture| capture.name.clone())
        .collect();
    if !dead_names.is_empty() {
        for capture in &mut function.captured_bindings {
            if dead_names.contains(&capture.name) {
                capture.dead_after_folding = true;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use scriptw_front::{parse, ParseOptions};

    fn lower_script(source: &str) -> ProgramIr {
        let parsed = parse(source, ParseOptions::script()).expect("fixture parses");
        let program = crate::lower(&parsed);
        assert!(program.is_wasm_supported(), "{:?}", program.diagnostics);
        program
    }

    fn find_function<'a>(program: &'a ProgramIr, name: &str) -> &'a FunctionIr {
        program
            .script
            .as_ref()
            .expect("script ir")
            .functions
            .iter()
            .find(|f| f.name == name)
            .unwrap_or_else(|| panic!("missing function `{name}`"))
    }

    fn expr_contains_identifier(expr: &TypedExpr, target: &str) -> bool {
        match &expr.expr {
            ExprIr::Identifier(name) => name == target,
            ExprIr::BinaryNumber { lhs, rhs, .. }
            | ExprIr::CoerciveBinaryNumber { lhs, rhs, .. }
            | ExprIr::CoerciveAdd { lhs, rhs }
            | ExprIr::StringConcat { lhs, rhs }
            | ExprIr::BitwiseNumeric { lhs, rhs, .. }
            | ExprIr::CompareNumber { lhs, rhs, .. }
            | ExprIr::CompareValue { lhs, rhs, .. }
            | ExprIr::StrictEquality { lhs, rhs, .. }
            | ExprIr::LooseEquality { lhs, rhs, .. }
            | ExprIr::LogicalShortCircuit { lhs, rhs, .. }
            | ExprIr::Comma { lhs, rhs } => {
                expr_contains_identifier(lhs, target) || expr_contains_identifier(rhs, target)
            }
            ExprIr::UnaryPlus { expr }
            | ExprIr::UnaryMinusNumeric { expr }
            | ExprIr::UnaryBitwiseNumeric { expr, .. }
            | ExprIr::LogicalNot { expr }
            | ExprIr::Void { expr }
            | ExprIr::TypeOf { expr } => expr_contains_identifier(expr, target),
            ExprIr::Conditional {
                condition,
                then_expr,
                else_expr,
            } => {
                expr_contains_identifier(condition, target)
                    || expr_contains_identifier(then_expr, target)
                    || expr_contains_identifier(else_expr, target)
            }
            ExprIr::ArrayLiteral(elements) => {
                elements.iter().any(|e| expr_contains_identifier(e, target))
            }
            ExprIr::ObjectLiteral(props) => props.iter().any(|prop| match prop {
                ObjectPropertyIr::Data { value, .. }
                | ObjectPropertyIr::NonEnumerableData { value, .. }
                | ObjectPropertyIr::PrototypeSetter { value } => {
                    expr_contains_identifier(value, target)
                }
                ObjectPropertyIr::Spread { source } => expr_contains_identifier(source, target),
                ObjectPropertyIr::ComputedData { key, value, .. } => {
                    expr_contains_identifier(key, target) || expr_contains_identifier(value, target)
                }
                _ => false,
            }),
            ExprIr::CallNamed { args, .. } => {
                args.iter().any(|a| expr_contains_identifier(a, target))
            }
            ExprIr::CallIndirect {
                callee,
                this_arg,
                args,
                ..
            } => {
                expr_contains_identifier(callee, target)
                    || this_arg
                        .as_deref()
                        .is_some_and(|r| expr_contains_identifier(r, target))
                    || args.iter().any(|a| expr_contains_identifier(a, target))
            }
            ExprIr::CallMethod {
                receiver,
                key,
                args,
            } => {
                expr_contains_identifier(receiver, target)
                    || key_contains_identifier(key, target)
                    || args.iter().any(|a| expr_contains_identifier(a, target))
            }
            ExprIr::PropertyRead { target: obj, key } => {
                expr_contains_identifier(obj, target) || key_contains_identifier(key, target)
            }
            ExprIr::PropertyWrite {
                target: obj,
                key,
                value,
                ..
            } => {
                expr_contains_identifier(obj, target)
                    || expr_contains_identifier(value, target)
                    || key_contains_identifier(key, target)
            }
            ExprIr::AssignIdentifier { value, .. }
            | ExprIr::CompoundAssignIdentifier { value, .. } => {
                expr_contains_identifier(value, target)
            }
            ExprIr::MaterializeBinding { value, body, .. } => {
                expr_contains_identifier(value, target) || expr_contains_identifier(body, target)
            }
            ExprIr::SpecOperation { operands, .. } => {
                operands.iter().any(|o| expr_contains_identifier(o, target))
            }
            ExprIr::GuardedInlineCall(inline) => {
                expr_contains_identifier(&inline.callee, target)
                    || inline
                        .parameters
                        .iter()
                        .any(|p| expr_contains_identifier(&p.arg, target))
                    || inline
                        .body
                        .iter()
                        .any(|s| stmt_contains_identifier(s, target))
                    || inline
                        .fallback_args
                        .iter()
                        .any(|a| expr_contains_identifier(a, target))
            }
            ExprIr::JsonStringifyPlainObject(json) => {
                expr_contains_identifier(&json.callee, target)
                    || expr_contains_identifier(&json.json_receiver, target)
                    || json
                        .entries
                        .iter()
                        .any(|(_, v)| expr_contains_identifier(v, target))
            }
            ExprIr::ConstantTableLookup(lookup) => {
                lookup.table_binding == target
                    || expr_contains_identifier(&lookup.key, target)
                    || match &lookup.kind {
                        ConstantTableLookupKindIr::HasOwn {
                            callee,
                            object_receiver,
                        } => {
                            expr_contains_identifier(callee, target)
                                || expr_contains_identifier(object_receiver, target)
                        }
                        ConstantTableLookupKindIr::Get => false,
                    }
                    || lookup
                        .entries
                        .iter()
                        .any(|(_, v)| expr_contains_identifier(v, target))
            }
            _ => false,
        }
    }

    fn key_contains_identifier(key: &PropertyKeyIr, target: &str) -> bool {
        match key {
            PropertyKeyIr::StringExpr(k) | PropertyKeyIr::ArrayIndex(k) => {
                expr_contains_identifier(k, target)
            }
            PropertyKeyIr::StaticString(_) | PropertyKeyIr::ArrayLength => false,
        }
    }

    fn stmt_contains_identifier(stmt: &StatementIr, target: &str) -> bool {
        match stmt {
            StatementIr::Expression(e)
            | StatementIr::DeclarationEvaluation(e)
            | StatementIr::Return(e)
            | StatementIr::Throw(e) => expr_contains_identifier(e, target),
            StatementIr::Lexical { init, .. } => expr_contains_identifier(init, target),
            StatementIr::Var(decls) => decls
                .iter()
                .filter_map(|d| d.init.as_ref())
                .any(|e| expr_contains_identifier(e, target)),
            StatementIr::If {
                condition,
                then_branch,
                else_branch,
            } => {
                expr_contains_identifier(condition, target)
                    || stmt_contains_identifier(then_branch, target)
                    || else_branch
                        .as_deref()
                        .is_some_and(|s| stmt_contains_identifier(s, target))
            }
            StatementIr::Block(block) => block
                .statements
                .iter()
                .any(|s| stmt_contains_identifier(s, target)),
            StatementIr::LexicalBlock(stmts) => {
                stmts.iter().any(|s| stmt_contains_identifier(s, target))
            }
            _ => false,
        }
    }

    fn expr_contains_number_bits(expr: &TypedExpr, expected_bits: u64) -> bool {
        match &expr.expr {
            ExprIr::Number(bits) => *bits == expected_bits,
            ExprIr::CallNamed { args, .. } => args
                .iter()
                .any(|a| expr_contains_number_bits(a, expected_bits)),
            ExprIr::CallIndirect {
                callee,
                this_arg,
                args,
                ..
            } => {
                expr_contains_number_bits(callee, expected_bits)
                    || this_arg
                        .as_deref()
                        .is_some_and(|r| expr_contains_number_bits(r, expected_bits))
                    || args
                        .iter()
                        .any(|a| expr_contains_number_bits(a, expected_bits))
            }
            ExprIr::CallMethod { receiver, args, .. } => {
                expr_contains_number_bits(receiver, expected_bits)
                    || args
                        .iter()
                        .any(|a| expr_contains_number_bits(a, expected_bits))
            }
            ExprIr::StringConcat { lhs, rhs }
            | ExprIr::CoerciveAdd { lhs, rhs }
            | ExprIr::BinaryNumber { lhs, rhs, .. }
            | ExprIr::CoerciveBinaryNumber { lhs, rhs, .. } => {
                expr_contains_number_bits(lhs, expected_bits)
                    || expr_contains_number_bits(rhs, expected_bits)
            }
            ExprIr::MaterializeBinding { value, body, .. } => {
                expr_contains_number_bits(value, expected_bits)
                    || expr_contains_number_bits(body, expected_bits)
            }
            ExprIr::ObjectLiteral(props) => props.iter().any(|prop| match prop {
                ObjectPropertyIr::Data { value, .. }
                | ObjectPropertyIr::NonEnumerableData { value, .. } => {
                    expr_contains_number_bits(value, expected_bits)
                }
                _ => false,
            }),
            ExprIr::ArrayLiteral(elements) => elements
                .iter()
                .any(|e| expr_contains_number_bits(e, expected_bits)),
            ExprIr::GuardedInlineCall(inline) => {
                expr_contains_number_bits(&inline.callee, expected_bits)
                    || inline
                        .parameters
                        .iter()
                        .any(|p| expr_contains_number_bits(&p.arg, expected_bits))
                    || inline.body.iter().any(|s| match s {
                        StatementIr::Expression(e)
                        | StatementIr::DeclarationEvaluation(e)
                        | StatementIr::Return(e)
                        | StatementIr::Throw(e) => expr_contains_number_bits(e, expected_bits),
                        StatementIr::Lexical { init, .. } => {
                            expr_contains_number_bits(init, expected_bits)
                        }
                        StatementIr::Block(b) => b.statements.iter().any(|st| match st {
                            StatementIr::Expression(e) | StatementIr::Return(e) => {
                                expr_contains_number_bits(e, expected_bits)
                            }
                            _ => false,
                        }),
                        _ => false,
                    })
                    || inline
                        .fallback_args
                        .iter()
                        .any(|a| expr_contains_number_bits(a, expected_bits))
            }
            ExprIr::JsonStringifyPlainObject(json) => json
                .entries
                .iter()
                .any(|(_, v)| expr_contains_number_bits(v, expected_bits)),
            ExprIr::ConstantTableLookup(lookup) => {
                expr_contains_number_bits(&lookup.key, expected_bits)
                    || lookup
                        .entries
                        .iter()
                        .any(|(_, v)| expr_contains_number_bits(v, expected_bits))
            }
            ExprIr::AssignIdentifier { value, .. } => {
                expr_contains_number_bits(value, expected_bits)
            }
            _ => false,
        }
    }

    #[test]
    fn propagates_edge_middleware_captured_const_and_folds_division() {
        let source =
            include_str!("../../../scriptw-cli/tests/fixtures/edge_rendering/edge-middleware.js");
        let program = lower_script(source);
        let handle = find_function(&program, "handle");
        assert!(
            !handle
                .body
                .statements
                .iter()
                .any(|stmt| stmt_contains_identifier(stmt, "now")),
            "edge-middleware handle() should no longer read captured `now` from its env: {:#?}",
            handle.body.statements
        );
        let now_capture = handle
            .captured_bindings
            .iter()
            .find(|c| c.source_name == "now")
            .expect("edge-middleware handle() keeps lexical capture record for `now`");
        assert!(
            now_capture.dead_after_folding,
            "edge-middleware handle() should mark folded capture `now` dead_after_folding: {now_capture:?}"
        );
        let folded_bits = (1700000000000.0_f64 / 60000.0_f64).to_bits();
        assert!(
            handle.body.statements.iter().any(|stmt| match stmt {
                StatementIr::Lexical { name, init, .. } if name == "key" => {
                    expr_contains_number_bits(init, folded_bits)
                }
                _ => false,
            }),
            "edge-middleware handle() should fold `now / 60000` into literal 28333333.333333332"
        );
        let now_bits = 1700000000000.0_f64.to_bits();
        assert!(
            handle.body.statements.iter().any(|stmt| match stmt {
                StatementIr::Lexical { name, init, .. } if name == "response" => {
                    expr_contains_number_bits(init, now_bits)
                }
                _ => false,
            }),
            "edge-middleware handle() should propagate `at: now` as literal 1700000000000"
        );
    }

    #[test]
    fn propagates_primitives_preserving_ieee754_bits_and_string_limit() {
        let long = "x".repeat(65);
        let source = format!(
            r#"
            function outer() {{
                const posZero = 0;
                const negZero = -0;
                const nanVal = 0 / 0;
                const flag = true;
                const empty = null;
                const undef = void 0;
                const shortStr = "hello";
                const longStr = "{long}";
                function read() {{
                    return [posZero, negZero, nanVal, flag, empty, undef, shortStr, longStr];
                }}
                return read;
            }}
            outer()();
            "#
        );
        let program = lower_script(&source);
        let read = find_function(&program, "read");
        let [StatementIr::Return(TypedExpr {
            expr: ExprIr::ArrayLiteral(elements),
            ..
        })] = read.body.statements.as_slice()
        else {
            panic!(
                "expected returned array literal: {:?}",
                read.body.statements
            );
        };
        assert_eq!(elements.len(), 8);
        assert!(matches!(elements[0].expr, ExprIr::Number(bits) if bits == 0.0_f64.to_bits()));
        assert!(matches!(elements[1].expr, ExprIr::Number(bits) if bits == (-0.0_f64).to_bits()));
        assert!(matches!(elements[2].expr, ExprIr::Number(bits) if f64::from_bits(bits).is_nan()));
        assert!(matches!(elements[3].expr, ExprIr::Boolean(true)));
        assert!(matches!(elements[4].expr, ExprIr::Null));
        assert!(matches!(elements[5].expr, ExprIr::Undefined));
        assert!(matches!(&elements[6].expr, ExprIr::String(s) if s == "hello"));
        assert!(
            matches!(&elements[7].expr, ExprIr::Identifier(name) if name == "longStr"),
            "strings longer than 64 UTF-16 code units must not be duplicated: {:?}",
            elements[7].expr
        );
    }

    #[test]
    fn never_propagates_tdz_mutable_reference_or_shadowed_bindings() {
        let source = r#"
            function tdzCase() {
                readTdz();
                const x = 1;
                function readTdz() { return x; }
                return readTdz;
            }
            function mutableCase() {
                let a = 1;
                var b = 2;
                const obj = { k: 1 };
                const arr = [1];
                const sym = Symbol("s");
                const fnVal = () => 1;
                function readNonConst() { return [a, b, obj, arr, sym, fnVal]; }
                a = 3;
                b = 4;
                return readNonConst;
            }
            function shadowedCase(cond) {
                {
                    const x = 1;
                }
                const x = cond ? 2 : 3;
                function readOuter() { return x; }
                function readParam(x) { return x; }
                function readParamDefaultAndVar(y = x) {
                    var x = 9;
                    return [y, x];
                }
                return [readOuter, readParam, readParamDefaultAndVar];
            }
            function blockConstCase() {
                const x = 10;
                {
                    const x = 20;
                    function readBlock() { return x; }
                    return readBlock;
                }
            }
            function shadowingOuterConstWithVarInChild() {
                const k = 42;
                function childWithParamDefault(y = k) {
                    var k = 99;
                    return [y, k];
                }
                return childWithParamDefault;
            }
            tdzCase; mutableCase; shadowedCase; blockConstCase; shadowingOuterConstWithVarInChild;
        "#;
        let program = lower_script(source);

        let read_tdz = find_function(&program, "readTdz");
        assert!(
            matches!(
                read_tdz.body.statements.as_slice(),
                [StatementIr::Return(TypedExpr {
                    expr: ExprIr::Identifier(name),
                    ..
                })] if name == "x"
            ),
            "TDZ-checked captured const must keep Identifier read: {:?}",
            read_tdz.body.statements
        );

        let read_non_const = find_function(&program, "readNonConst");
        let [StatementIr::Return(TypedExpr {
            expr: ExprIr::ArrayLiteral(elements),
            ..
        })] = read_non_const.body.statements.as_slice()
        else {
            panic!("expected array return");
        };
        for element in elements {
            assert!(
                matches!(element.expr, ExprIr::Identifier(_)),
                "let/var/object/array/symbol/function captures must keep Identifier read: {:?}",
                element.expr
            );
        }

        let read_outer = find_function(&program, "readOuter");
        assert!(
            matches!(
                read_outer.body.statements.as_slice(),
                [StatementIr::Return(TypedExpr {
                    expr: ExprIr::Identifier(name),
                    ..
                })] if name == "x"
            ),
            "non-literal activation const must not pick up sibling block's const: {:?}",
            read_outer.body.statements
        );

        let read_param = find_function(&program, "readParam");
        assert!(matches!(
            read_param.body.statements.as_slice(),
            [StatementIr::Return(TypedExpr {
                expr: ExprIr::Identifier(name),
                ..
            })] if name == "x"
        ));

        let read_block = find_function(&program, "readBlock");
        assert!(
            matches!(
                read_block.body.statements.as_slice(),
                [StatementIr::Return(TypedExpr {
                    expr: ExprIr::Number(bits),
                    ..
                })] if *bits == 20.0_f64.to_bits()
            ),
            "inner block const must propagate its own value (20), not outer (10): {:?}",
            read_block.body.statements
        );

        let child = find_function(&program, "childWithParamDefault");
        assert!(
            matches!(
                child.params[0].default_init.as_ref().map(|e| &e.expr),
                Some(ExprIr::Number(bits)) if *bits == 42.0_f64.to_bits()
            ),
            "parameter default should propagate outer const k = 42: {:?}",
            child.params[0].default_init
        );
        assert!(
            child
                .body
                .statements
                .iter()
                .any(|stmt| stmt_contains_identifier(stmt, "k")),
            "body `var k = 99` must shadow outer const k in body reads: {:?}",
            child.body.statements
        );
    }
}
