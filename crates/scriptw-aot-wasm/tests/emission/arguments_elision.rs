//! Observe actual Arguments allocation and the unchanged ordinary entry bound.
use crate::{linked_bodies::module_bodies, property_read_plans::Module};
use scriptw_aot_wasm::{emit, GcSnapshotLayout};
use scriptw_front::{parse, ParseOptions};
use scriptw_ir::lower;
use wasmparser::{Operator, Validator, WasmFeatures};

fn allocations(body: &[Operator<'_>], ty: u32) -> usize {
    body.iter()
        .filter(|op| {
            matches!(op,
                Operator::StructNew { struct_type_index }
                | Operator::StructNewDefault { struct_type_index } if *struct_type_index == ty
            )
        })
        .count()
}

#[test]
fn complete_ordinary_walks_omit_arguments_without_widening_five_formal_entries() {
    let (artifact, functions) = std::thread::Builder::new()
        .name("arguments-elision-emission".into())
        .stack_size(64 * 1024 * 1024)
        .spawn(|| {
            let parsed = parse(
                r#"
                export function scan(a, b, c, d, e) {
                    var value = e;
                    try {
                        b[d] = e;
                        ++b.count;
                        value = a(b[d]);
                    } catch (error) {
                        value = error === e;
                    }
                    for (var key in c) b[key] = c[key] == value;
                    return value;
                }
                export function classify(a, b, c, d, e) {
                    b.model = e;
                    if (e === null) return 0;
                    if (e == c) return b[d]++;
                    return a(e);
                }
                export function observed(a, b, c, d, e) { return arguments[0]; }
                export function escaped(a, b, c, d, e) { return arguments; }
                export function captured(a, b, c, d, e) { return () => arguments[4]; }
                export function small(row, key) { row.value = key; return row.value == key; }
                export function smallObserved(row, key) { row.value = key; return arguments[0]; }
            "#,
                ParseOptions::module(),
            )
            .unwrap();
            let program = lower(&parsed);
            assert!(program.is_wasm_supported(), "{:?}", program.diagnostics);
            let functions = program
                .script
                .as_ref()
                .unwrap()
                .functions
                .iter()
                .filter(|function| {
                    [
                        "scan",
                        "classify",
                        "observed",
                        "escaped",
                        "captured",
                        "small",
                        "smallObserved",
                    ]
                    .contains(&function.name.as_str())
                })
                .map(|function| (function.name.clone(), function.id.clone()))
                .collect::<Vec<_>>();
            (
                emit(&program).expect("ordinary observer walks emit"),
                functions,
            )
        })
        .unwrap()
        .join()
        .unwrap();
    let runtime_bytes = artifact.runtime().unwrap().bytes();
    for bytes in [runtime_bytes, artifact.bytes.as_slice()] {
        Validator::new_with_features(WasmFeatures::all())
            .validate_all(bytes)
            .expect("actual R/P validate");
    }
    let runtime = Module::read(runtime_bytes, false);
    let program = Module::read(&artifact.bytes, true);
    let escaped = functions
        .iter()
        .find(|(name, _)| name == "escaped")
        .unwrap();
    let (escaped_index, escaped_body) = program.named(&format!("js::escaped#{}", escaped.1));
    let vector_signature = program.function_type(escaped_index);
    assert_eq!(vector_signature.params().len(), 7, "ordinary vector ABI");
    let arguments = runtime.witness_type(GcSnapshotLayout::Arguments);
    assert_eq!(
        allocations(escaped_body, arguments),
        1,
        "the escaped control allocates its actual Arguments type"
    );
    let bodies = module_bodies(&artifact.bytes);
    for name in [
        "scan",
        "classify",
        "observed",
        "escaped",
        "captured",
        "small",
        "smallObserved",
    ] {
        let selected = functions
            .iter()
            .filter(|(actual, _)| actual == name)
            .collect::<Vec<_>>();
        assert!(!selected.is_empty(), "the source {name} was lowered");
        for (_, id) in selected {
            let (index, body) = program.named(&format!("js::{name}#{id}"));
            let expected = usize::from(matches!(
                name,
                "observed" | "escaped" | "captured" | "smallObserved"
            ));
            assert_eq!(
                allocations(body, arguments),
                expected,
                "{name} arguments materialization"
            );
            let signature = program.function_type(index);
            if matches!(
                name,
                "small" | "scan" | "classify" | "observed" | "smallObserved"
            ) {
                let expected_parameters = if name == "small" { 7 } else { 13 };
                assert_eq!(
                    signature.params().len(),
                    expected_parameters,
                    "the observer proof selects the matching narrow or wide local entry"
                );
                assert_ne!(
                    signature, vector_signature,
                    "local entry stays distinct from ordinary argv entry"
                );
                assert_eq!(signature.results(), vector_signature.results());
                let adapter_name = format!("js-arguments-adapter::{name}#{id}");
                if !id.ends_with("$builtin-fallback") {
                    let (adapter, code) = program.named(&adapter_name);
                    assert_eq!(program.function_type(adapter), vector_signature);
                    assert!(code.iter().any(|op| matches!(op, Operator::ReturnCall { function_index } if *function_index == index)), "the vector adapter tail-calls the one source body");
                }
            } else {
                assert_eq!(
                    signature, vector_signature,
                    "{name} keeps its ordinary entry"
                );
                assert!(
                    !bodies
                        .iter()
                        .any(|body| body.name == format!("js-arguments-adapter::{name}#{id}")),
                    "escaping and capturing functions do not gain a local-entry adapter"
                );
            }
        }
    }
}
