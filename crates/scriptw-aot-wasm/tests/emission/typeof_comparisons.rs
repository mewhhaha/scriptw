//! Actual comparison routes omit intermediate Strings and retain generic typeof.
use crate::property_read_plans::Module;
use scriptw_aot_wasm::{emit, WasmRuntimeValueTag};
use scriptw_front::{parse, ParseOptions};
use scriptw_ir::{lower, EqualityBinaryOp, ExprIr, SpecOperationIr, StatementIr};
use wasmparser::{Operator, Validator, WasmFeatures};

const SOURCE_FUNCTIONS: [&str; 9] = [
    "specStrict",
    "specLoose",
    "exprStrict",
    "exprLoose",
    "never",
    "dynamic",
    "bare",
    "unresolved",
    "unresolvedRead",
];

fn calls(body: &[Operator<'_>], callee: u32) -> usize {
    body.iter()
        .filter(|op| matches!(op, Operator::Call { function_index } if *function_index == callee))
        .count()
}

fn string_materializations(body: &[Operator<'_>], resolvers: &[u32]) -> usize {
    body.iter()
        .filter(|op| matches!(op, Operator::Call { function_index } if resolvers.contains(function_index)))
        .count()
}

#[test]
fn literal_typeof_predicates_cover_spec_and_expression_comparisons_without_strings() {
    let (artifact, functions) = std::thread::Builder::new()
        .name("typeof-comparison-emission".into())
        .stack_size(64 * 1024 * 1024)
        .spawn(|| {
            let parsed = parse(r#"
                export function specStrict(value, unused, extra) { return typeof value === "number"; }
                export function specLoose(value, unused, extra) { return "object" == typeof value; }
                export function exprStrict(value, unused, extra) { return "function" !== typeof value; }
                export function exprLoose(value, unused, extra) { return typeof value != "undefined"; }
                export function never(value, unused, extra) { return typeof value === "not-a-type"; }
                export function dynamic(value, spelling, extra) { return typeof value === spelling; }
                export function bare(value, unused, extra) { return typeof value; }
                export function unresolved(value, unused, extra) { return typeof missingTypeofBinding === "undefined"; }
                export function unresolvedRead(value, unused, extra) { return missingTypeofBinding; }
            "#, ParseOptions::module()).unwrap();
            let mut program = lower(&parsed);
            assert!(program.is_wasm_supported(), "{:?}", program.diagnostics);
            let mut functions = program.script.as_mut().unwrap().functions.iter_mut()
                .filter(|function| SOURCE_FUNCTIONS.contains(&function.name.as_str()))
                .collect::<Vec<_>>();
            for name in SOURCE_FUNCTIONS {
                assert!(functions.iter().any(|function| function.name == name), "source control {name} was lowered");
            }
            for function in &mut functions {
                let [StatementIr::Return(result)] = function.body.statements.as_mut_slice() else {
                    panic!("one source return in {}", function.name);
                };
                match function.name.as_str() {
                    "specStrict" | "specLoose" | "never" | "dynamic" | "unresolved" => {
                        assert!(matches!(&result.expr, ExprIr::SpecOperation {
                            operation: SpecOperationIr::StrictEqualityComparison | SpecOperationIr::IsLooselyEqual,
                            ..
                        }), "the source comparison reaches the actual SpecOperation route");
                    }
                    "exprStrict" | "exprLoose" => {
                        // Exercise the public ExprIr routes with the exact
                        // lowered operands, owner and Boolean value facts.
                        // Fold the source's outer negation into that variant.
                        let ExprIr::LogicalNot { expr } = &result.expr else {
                            panic!("source inequality retains its negation");
                        };
                        let ExprIr::SpecOperation { operation, operands } = &expr.expr else {
                            panic!("inequality negates its canonical comparison");
                        };
                        let [left, right] = operands.as_slice() else { panic!("two comparison operands"); };
                        result.expr = match operation {
                            SpecOperationIr::StrictEqualityComparison => ExprIr::StrictEquality {
                                op: EqualityBinaryOp::StrictNotEqual,
                                lhs: Box::new(left.clone()), rhs: Box::new(right.clone()),
                            },
                            SpecOperationIr::IsLooselyEqual => ExprIr::LooseEquality {
                                op: EqualityBinaryOp::LooseNotEqual,
                                lhs: Box::new(left.clone()), rhs: Box::new(right.clone()),
                            },
                            _ => panic!("only the source equality routes are adapted"),
                        };
                    }
                    "bare" => assert!(matches!(result.expr, ExprIr::TypeOf { .. })),
                    "unresolvedRead" => {
                        assert!(matches!(result.expr, ExprIr::EnvironmentIdentifier(_)));
                    }
                    _ => panic!("unexpected source function"),
                }
            }
            let identities = functions.into_iter().map(|function|
                (function.name.clone(), format!("js::{}#{}", function.name, function.id))
            ).collect::<Vec<_>>();
            (emit(&program).expect("typeof comparisons emit"), identities)
        })
        .unwrap().join().unwrap();
    for bytes in [
        artifact.runtime().unwrap().bytes(),
        artifact.bytes.as_slice(),
    ] {
        Validator::new_with_features(WasmFeatures::all())
            .validate_all(bytes)
            .expect("actual R/P validate");
    }
    let runtime = Module::read(artifact.runtime().unwrap().bytes(), false);
    let program = Module::read(&artifact.bytes, true);
    let (equality, _) = runtime.named("helper::string_equality");
    let equality = program.imported_runtime_function(&runtime, equality);
    let mut resolvers = Vec::new();
    let (pooled_def, _) = runtime.named("helper::pooled_string_resolve");
    if let Some(imported) = program.try_imported_runtime_function(&runtime, pooled_def) {
        resolvers.push(imported);
    }
    for name in [
        "helper::literal_access_runtime",
        "helper::literal_access_program",
        "helper::program_literal_resolve",
    ] {
        for (&index, actual) in &program.names {
            if actual == name {
                resolvers.push(index);
            }
        }
    }
    // The global read itself holds its name as a String-keyed property key.
    // The comparison around it must add no String Value of its own.
    let read_identity = &functions
        .iter()
        .find(|(name, _)| name == "unresolvedRead")
        .expect("global read control")
        .1;
    let read_strings = string_materializations(program.named(read_identity).1, &resolvers);
    for (name, identity) in functions {
        let (_, body) = program.named(&identity);
        match name.as_str() {
            "specStrict" | "specLoose" | "exprStrict" | "exprLoose" | "never" | "unresolved" => {
                let key_strings = if name == "unresolved" {
                    read_strings
                } else {
                    0
                };
                assert_eq!(
                    string_materializations(body, &resolvers),
                    key_strings,
                    "{name} must not materialize typeof or literal String Values"
                );
                assert_eq!(
                    calls(body, equality),
                    0,
                    "{name} compares the type directly"
                );
            }
            "dynamic" => {
                assert!(
                    string_materializations(body, &resolvers) > 0,
                    "{name} retains its complete typeof fallback"
                );
                assert!(
                    calls(body, equality) > 0,
                    "{name} retains real String comparison"
                );
            }
            "bare" => assert!(
                string_materializations(body, &resolvers) > 0,
                "a returned typeof still produces its observable String"
            ),
            "unresolvedRead" => {
                assert_eq!(calls(body, equality), 0, "{name} is a plain global read")
            }
            _ => unreachable!(),
        }
    }
}

/// A literal typeof predicate classifies from the tag first: primitives test
/// no reference, only the Object tag tests for a callable Proxy, and only the
/// Function tag tests the record for [[IsHTMLDDA]].
#[test]
fn literal_typeof_predicates_test_references_only_under_their_tag() {
    let artifact = std::thread::Builder::new()
        .name("typeof-tag-first-emission".into())
        .stack_size(64 * 1024 * 1024)
        .spawn(|| {
            let parsed = parse(
                r#"
                export function isNever(value) { return typeof value === "not-a-type"; }
                export function isNumber(value) { return typeof value === "number"; }
                export function isString(value) { return typeof value === "string"; }
                export function isUndefined(value) { return typeof value === "undefined"; }
                export function isObject(value) { return typeof value === "object"; }
                export function isFunction(value) { return typeof value === "function"; }
            "#,
                ParseOptions::module(),
            )
            .unwrap();
            let program = lower(&parsed);
            assert!(program.is_wasm_supported(), "{:?}", program.diagnostics);
            emit(&program).expect("typeof predicates emit")
        })
        .unwrap()
        .join()
        .unwrap();
    for bytes in [
        artifact.runtime().unwrap().bytes(),
        artifact.bytes.as_slice(),
    ] {
        Validator::new_with_features(WasmFeatures::all())
            .validate_all(bytes)
            .expect("actual R/P validate");
    }
    let program = Module::read(&artifact.bytes, true);
    let body = |name: &str| {
        program
            .named(&format!("js::{name}#"))
            .1
            .iter()
            .filter(|op| !matches!(op, Operator::RefAsNonNull))
            .cloned()
            .collect::<Vec<_>>()
    };
    let tests = |ops: &[Operator<'_>]| {
        ops.iter()
            .filter(|op| {
                matches!(
                    op,
                    Operator::RefTestNonNull { .. } | Operator::RefTestNullable { .. }
                )
            })
            .count()
    };
    let casts = |ops: &[Operator<'_>]| {
        ops.iter()
            .filter(|op| {
                matches!(
                    op,
                    Operator::BrOnCastFail { .. } | Operator::BrOnCast { .. }
                )
            })
            .count()
    };
    // `tag == expected` opens the arm that holds the reference test.
    fn guarded(
        ops: &[Operator<'_>],
        tag: WasmRuntimeValueTag,
        test: fn(&Operator<'_>) -> bool,
    ) -> bool {
        (0..ops.len()).any(|start| {
            matches!(&ops[start..],
                [Operator::I32Const { value }, Operator::I32Eq, Operator::If { .. }, ..]
                    if *value == tag as i32)
                && ops[start + 3..ops.len().min(start + 12)].iter().any(test)
        })
    }
    let never = body("isNever");
    // The operand evaluation is shared; only the predicate differs.
    for name in ["isNumber", "isString", "isUndefined"] {
        assert_eq!(
            tests(&body(name)),
            tests(&never),
            "{name}: no reference test"
        );
    }
    for name in ["isNumber", "isString"] {
        assert_eq!(
            casts(&body(name)),
            casts(&never),
            "{name}: a primitive tag needs no cast"
        );
    }
    for name in ["isObject", "isFunction"] {
        let ops = body(name);
        assert_eq!(
            tests(&ops),
            tests(&never) + 1,
            "{name}: only the Proxy call-capability test reads the reference"
        );
        assert!(
            guarded(&ops, WasmRuntimeValueTag::Object, |op| matches!(
                op,
                Operator::RefTestNonNull { .. }
            )),
            "{name}: the Proxy test runs only under the Object tag"
        );
    }
    assert_eq!(
        casts(&body("isObject")),
        casts(&never),
        "object needs no IsHTMLDDA record test"
    );
    for name in ["isUndefined", "isFunction"] {
        let ops = body(name);
        assert_eq!(
            casts(&ops),
            casts(&never) + 1,
            "{name}: one IsHTMLDDA record test"
        );
        assert!(
            guarded(&ops, WasmRuntimeValueTag::Function, |op| matches!(
                op,
                Operator::BrOnCastFail { .. }
            )),
            "{name}: the IsHTMLDDA record test runs only under the Function tag"
        );
    }
}
