use super::linked_bodies::{linked_bodies, runtime_function_imports};
use scriptw_front::{parse, ParseOptions};
use scriptw_ir::{lower_with_host_surface_policy, HostSurfacePolicy};
use wasmparser::{Validator, WasmFeatures};

#[test]
fn legacy_reflection_links_at_observation_without_source_publication_calls() {
    let source = include_str!("../emission/fixtures/legacy_reflection.js");
    let artifact = std::thread::Builder::new()
        .stack_size(64 * 1024 * 1024)
        .spawn(move || {
            let parsed = parse(source, ParseOptions::script()).expect("fixture parses");
            let ir = lower_with_host_surface_policy(&parsed, HostSurfacePolicy::Test262);
            scriptw_aot_wasm::emit(&ir).expect("fixture emits")
        })
        .unwrap()
        .join()
        .unwrap();

    let runtime = artifact.runtime().unwrap().bytes();
    let mut validator = Validator::new_with_features(WasmFeatures::all());
    validator.validate_all(runtime).expect("runtime validates");
    validator.reset();
    validator
        .validate_all(&artifact.bytes)
        .expect("legacy reflection fixture validates");

    let bodies = linked_bodies(&artifact);
    let resolve = bodies.unique("helper::legacy_reflection_resolve");
    let property_value_resolve = bodies.unique("helper::property_value_resolve");
    assert!(
        property_value_resolve.calls().contains(&resolve.index),
        "data values resolve legacy reflection only on observation"
    );
    let imports = runtime_function_imports(&artifact.bytes, runtime);
    for body in &bodies.program {
        for target in body.calls().iter().filter_map(|index| imports.get(index)) {
            let runtime_body = bodies
                .runtime
                .iter()
                .find(|body| body.index == *target)
                .unwrap();
            assert!(
                !runtime_body.name.starts_with("helper::legacy_reflection_"),
                "{} calls legacy reflection helper {}",
                body.name,
                runtime_body.name,
            );
        }
    }

    for obsolete in [
        "helper::legacy_reflection_publish_caller",
        "helper::legacy_reflection_descriptor",
        "helper::legacy_reflection_restore",
        "helper::deferred_legacy_wide_pack",
    ] {
        assert!(
            bodies.all().all(|body| body.name != obsolete),
            "obsolete eager helper {obsolete} still in the linked artifact"
        );
    }
}
