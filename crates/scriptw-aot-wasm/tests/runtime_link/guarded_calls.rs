use crate::linked_bodies::{linked_bodies, runtime_function_imports};
use scriptw_front::{parse, ParseOptions};
use wasmparser::{Validator, WasmFeatures};

#[test]
fn guarded_builtin_calls_reach_the_shared_runtime_from_the_edge_programs() {
    std::thread::Builder::new()
        .stack_size(64 * 1024 * 1024)
        .spawn(|| {
            macro_rules! edge {
                ($name:literal) => {
                    include_str!(concat!(
                        "../../../scriptw-cli/tests/fixtures/edge_rendering/edge-",
                        $name,
                        ".js"
                    ))
                };
            }
            for (source, expected, edge) in [
                (
                    edge!("middleware"),
                    &["map_get_guarded", "map_set_guarded"][..],
                    true,
                ),
                // edge-router's `const prices = { tea: 350, cake: 450 }` is
                // now scalar-replaced via ConstantTableLookup without calling
                // helper::object_has_own_guarded2 (still covered by edge-json-api
                // and guarded_map_and_predicates.js below).
                (edge!("router"), &[][..], true),
                (
                    edge!("json-api"),
                    &["object_has_own_guarded2", "number_is_integer_guarded1"][..],
                    true,
                ),
                (edge!("query"), &["number_is_finite_guarded1"][..], true),
                (edge!("html"), &[][..], true),
                (edge!("nested-result"), &[][..], true),
                (
                    include_str!("guarded_map_and_predicates.js"),
                    &[
                        "map_get_guarded",
                        "map_set_guarded",
                        "object_has_own_guarded2",
                        "number_is_integer_guarded1",
                        "number_is_finite_guarded1",
                    ][..],
                    false,
                ),
            ] {
                let ir = scriptw_ir::lower(&parse(source, ParseOptions::script()).unwrap());
                let artifact = scriptw_aot_wasm::emit(&ir).unwrap();
                Validator::new_with_features(WasmFeatures::all())
                    .validate_all(&artifact.bytes)
                    .unwrap();
                let bodies = linked_bodies(&artifact);
                if edge {
                    for body in &bodies.program {
                        assert!(!body.name.ends_with("$builtin-fallback"), "{}", body.name);
                    }
                }
                let imports =
                    runtime_function_imports(&artifact.bytes, artifact.runtime().unwrap().bytes());
                let called: std::collections::BTreeSet<_> = bodies
                    .program
                    .iter()
                    .flat_map(|b| b.calls())
                    .filter_map(|index| imports.get(&index).copied())
                    .collect();
                for helper in expected {
                    let body = bodies.unique(&format!("helper::{helper}"));
                    assert!(
                        called.contains(&body.index),
                        "missing call to {helper} from {}",
                        source.lines().next().unwrap()
                    );
                }
            }
        })
        .unwrap()
        .join()
        .unwrap();
}
