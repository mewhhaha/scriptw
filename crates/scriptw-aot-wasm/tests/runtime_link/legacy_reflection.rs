use std::collections::BTreeSet;

use super::linked_bodies::{linked_bodies, runtime_function_imports, EncodedBody};
use scriptw_aot_wasm::WasmArtifact;
use scriptw_front::{parse, ParseOptions};
use scriptw_ir::{lower_with_host_surface_policy, HostSurfacePolicy};
use wasmparser::{Operator, Validator, WasmFeatures};

fn compile_fixture(source: &'static str) -> WasmArtifact {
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
    artifact
}

#[test]
fn legacy_reflection_links_at_observation_without_source_publication_calls() {
    let artifact = compile_fixture(include_str!("../emission/fixtures/legacy_reflection.js"));
    let runtime = artifact.runtime().unwrap().bytes();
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

fn allocated_gc_types(body: &EncodedBody<'_>) -> BTreeSet<u32> {
    body.operators()
        .into_iter()
        .filter_map(|op| match op {
            Operator::StructNew { struct_type_index }
            | Operator::StructNewDefault { struct_type_index } => Some(struct_type_index),
            Operator::ArrayNew { array_type_index }
            | Operator::ArrayNewDefault { array_type_index }
            | Operator::ArrayNewFixed {
                array_type_index, ..
            } => Some(array_type_index),
            _ => None,
        })
        .collect()
}

#[test]
fn mapping_only_formals_do_not_allocate_activation_environments_in_source_bodies() {
    let artifact = compile_fixture(include_str!(
        "../emission/fixtures/lazy_mapped_parameters.js"
    ));
    let runtime = artifact.runtime().unwrap().bytes();
    let bodies = linked_bodies(&artifact);
    let environment = bodies.unique("helper::activation_environment_2");
    let environment_types = allocated_gc_types(environment);
    assert!(
        !environment_types.is_empty(),
        "the two-cell helper still has an allocation path"
    );

    // R and P share the GC type group. The captured function witnesses what
    // an ordinary retained environment looks like in this same program.
    let imports = runtime_function_imports(&artifact.bytes, runtime);
    for (name, needs_environment) in [
        ("writeAroundObservation", false),
        ("freezeBeforeRead", false),
        ("nestedMapping", false),
        ("consumedBeforeObservation", false),
        ("capturedMapping", true),
    ] {
        let prefix = format!("js::{name}#");
        let bodies = bodies
            .program
            .iter()
            .filter(|body| body.name.starts_with(&prefix))
            .collect::<Vec<_>>();
        assert!(!bodies.is_empty(), "{name} has a source body");
        for body in bodies {
            let helper_call = body
                .calls()
                .iter()
                .any(|index| imports.get(index) == Some(&environment.index));
            let inline_allocation = !allocated_gc_types(body).is_disjoint(&environment_types);
            assert_eq!(
                helper_call || inline_allocation,
                needs_environment,
                "{}",
                body.name
            );
        }
    }
}
