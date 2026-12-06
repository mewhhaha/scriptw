use crate::function_entry::LocalArgumentsArity;
use crate::gc_types::{GcNullability, GlobalLedger, RuntimeModuleTypes, ValueArray};
use scriptw_front::{parse, ParseOptions};
use wasmparser::{Operator, Parser, Payload, Validator, WasmFeatures};

#[test]
fn counted_sloppy_calls_keep_an_unboxed_hit_and_an_untruncated_adapter() {
    let source = r#"
        function handle(a, b) {
            if (!a) return emptyObserver.value;
            var count = a.value;
            return [count, b];
        }
        function zero() { 'use strict'; return handle(); }
        function one(a) { 'use strict'; return handle(a); }
        function two(a, b) { 'use strict'; return handle(a, b); }
        function three(a, b) { 'use strict'; return handle(a, b, 3); }
        function seven(a, b) { 'use strict'; return handle(a, b, 3, 4, 5, 6, 7); }
        var emptyObserver = { get value() {
            var live = handle.arguments;
            if (live.length !== 0 || live.callee !== handle || 0 in live) throw 4;
            return undefined;
        }};
        var row = { get value() {
            var live = handle.arguments;
            if (live.callee !== handle || live[0] !== row) throw 1;
            live[1] = 9;
            return live.length;
        }};
        if (zero() !== undefined) throw 2;
        var first = one(row), second = two(row, 2), third = three(row, 3), last = seven(row, 7);
        if (first[0] !== 1 || first[1] !== undefined || second[0] !== 2 || second[1] !== 9 ||
            third[0] !== 3 || third[1] !== 9 || last[0] !== 7 || last[1] !== 9) throw 3;
        print("ok");
    "#;
    let parsed = parse(source, ParseOptions::script()).unwrap();
    let artifact = crate::emit(&scriptw_ir::lower(&parsed)).expect("Script emits");
    Validator::new_with_features(
        WasmFeatures::default()
            | WasmFeatures::THREADS
            | WasmFeatures::FUNCTION_REFERENCES
            | WasmFeatures::GC
            | WasmFeatures::EXCEPTIONS
            | WasmFeatures::COMPACT_IMPORTS,
    )
    .validate_all(&artifact.bytes)
    .expect("typed calls and vector adapter validate");
    let body_index = artifact
        .function_sizes
        .iter()
        .find(|body| body.name.starts_with("js::handle#"))
        .expect("handle has a canonical body")
        .wasm_index;
    let narrow = crate::StaticSignature::LocalArgumentsFunction.type_index();
    let types = RuntimeModuleTypes::register(crate::tests::standalone_kind()).finalize_globals(
        GlobalLedger::new(),
        false,
        0,
    );
    let wasm_encoder::HeapType::Concrete(array) = types
        .globals()
        .schema()
        .reference_type::<ValueArray>(GcNullability::NonNullable)
        .heap_type
    else {
        unreachable!("ValueArray has a concrete type");
    };
    let bodies = crate::runtime_identity::wasm_parser_with_compact_imports()
        .parse_all(&artifact.bytes)
        .filter_map(|payload| {
            if let Payload::CodeSectionEntry(body) = payload.expect("P decodes") {
                Some(body)
            } else {
                None
            }
        });
    let vector_allocation = |op: &Operator<'_>| {
        matches!(op,
        Operator::ArrayNew { array_type_index }
        | Operator::ArrayNewFixed { array_type_index, .. } if *array_type_index == array)
    };
    let typed_call = |op: &Operator<'_>| match op {
        Operator::Call { function_index } | Operator::ReturnCall { function_index } => {
            *function_index == body_index
        }
        Operator::CallRef { type_index } | Operator::ReturnCallRef { type_index } => {
            *type_index == narrow
        }
        _ => false,
    };
    let mut checked = [false; 5];
    for (summary, body) in artifact.function_sizes.iter().zip(bodies) {
        let Some(index) = ["zero", "one", "two", "three", "seven"]
            .iter()
            .position(|name| summary.name.starts_with(&format!("js::{name}#")))
        else {
            continue;
        };
        let operators = crate::tests::emitted_operators(&body);
        if index < 3 {
            let hit = operators
                .iter()
                .position(typed_call)
                .expect("narrow hit is emitted");
            assert!(
                !operators[..hit].iter().any(vector_allocation),
                "{}",
                summary.name
            );
        } else {
            assert!(
                operators.iter().all(|op| !matches!(op,
                    Operator::Call { function_index } | Operator::ReturnCall { function_index }
                        if *function_index == body_index
                )),
                "surplus actuals cannot directly enter the counted body"
            );
        }
        checked[index] = true;
    }
    assert_eq!(checked, [true; 5]);
    assert_eq!(LocalArgumentsArity::Narrow.slot_count(), 2);
}
