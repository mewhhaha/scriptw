//! Completed ordinary parameters omit body TDZ branches; default failures have execution coverage.
use crate::property_read_plans::Module;
use scriptw_aot_wasm::emit;
use scriptw_front::{parse, ParseOptions};
use scriptw_ir::lower;
use wasmparser::{Operator, Validator, WasmFeatures};

#[test]
fn completed_parameter_locals_omit_body_checks() {
    let artifact = std::thread::Builder::new()
        .name("parameter-initialization-emission".into())
        .stack_size(64 * 1024 * 1024)
        .spawn(|| {
            let parsed = parse(
                r#"
export function plain(a,b,c,d,e) { return [a,a,b,b,c,c,d,d,e,e]; }
export function earlier(a=1,b=a) { return [a,a,b,b]; }
export function independent(a=1,b=1) { return [a,a,b,b]; }
export function initializerOnly(a=1,b=a) { return 0; }
export function captured(a) { return function readCaptured() { return a; }; }
export function lexical(a) { let hidden=a; return hidden; }
export function uninitialized(f) { switch (f) { case 0: let hidden=1; case 1: return hidden; } }
export function* resumed(a) { yield a; return a; }
"#,
                ParseOptions::module(),
            )
            .unwrap();
            let program = lower(&parsed);
            assert!(program.is_wasm_supported(), "{:?}", program.diagnostics);
            emit(&program).unwrap()
        })
        .unwrap()
        .join()
        .unwrap();
    Validator::new_with_features(WasmFeatures::all())
        .validate_all(&artifact.bytes)
        .unwrap();
    let runtime = Module::read(artifact.runtime().unwrap().bytes(), false);
    let program = Module::read(&artifact.bytes, true);
    let (definition, _) = runtime.named("helper::lexical_binding_uninitialized");
    let failure = program.imported_runtime_function(&runtime, definition);
    let calls = |name, callee| {
        program
            .named(name)
            .1
            .iter()
            .filter(
                |op| matches!(op, Operator::Call { function_index } if *function_index == callee),
            )
            .count()
    };
    assert_eq!(
        calls("js::plain#", failure),
        0,
        "initialized parameters have no body TDZ branch"
    );
    assert_eq!(
        calls("js::independent#", failure),
        0,
        "literal defaults and the completed body have no TDZ branch"
    );
    let default_checks = calls("js::initializerOnly#", failure);
    assert!(
        default_checks <= 1,
        "only b=a can need a check in the initializer"
    );
    assert_eq!(
        calls("js::earlier#", failure),
        default_checks,
        "the four reads in the body add no checks to the initializer"
    );
}
