use std::collections::BTreeSet;

use super::linked_bodies::{linked_bodies, runtime_function_imports, EncodedBody};
use scriptw_aot_wasm::WasmArtifact;
use scriptw_front::{parse, ParseOptions};
use scriptw_ir::{lower_with_host_surface_policy, HostSurfacePolicy};
use wasmparser::{
    CompositeInnerType, HeapType, Operator, Parser, Payload, StorageType, UnpackedIndex, ValType,
    Validator, WasmFeatures,
};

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

#[test]
fn legacy_depth_and_parameter_pool_allocate_only_on_their_first_use() {
    let artifact = compile_fixture(include_str!(
        "../emission/fixtures/lazy_activation_depth.js"
    ));
    let runtime = artifact.runtime().unwrap().bytes();
    let bodies = linked_bodies(&artifact);
    let bootstrap = bodies.unique("helper::pooled_strings_initialize");
    let allocate_pool = bodies.unique("helper::legacy_parameter_environment_allocate");
    let bootstrap_ops = bootstrap.operators();
    let default_arrays = bootstrap_ops
        .iter()
        .filter_map(|op| match op {
            Operator::ArrayNewDefault { array_type_index } => Some(*array_type_index),
            _ => None,
        })
        .collect::<Vec<_>>();
    let [stack] = default_arrays.as_slice() else {
        panic!("one null-initialized depth array: {default_arrays:?}");
    };
    let stack_type = Parser::new(0)
        .parse_all(runtime)
        .find_map(|payload| match payload.expect("R decodes") {
            Payload::TypeSection(types) => types
                .into_iter()
                .flat_map(|group| group.expect("recursive group decodes").into_types())
                .nth(*stack as usize),
            _ => None,
        })
        .expect("depth stack type belongs to R");
    let CompositeInnerType::Array(array) = stack_type.composite_type.inner else {
        panic!("depth stack has an array layout");
    };
    let StorageType::Val(ValType::Ref(element)) = array.0.element_type else {
        panic!("depth stack elements are frame references");
    };
    let HeapType::Concrete(UnpackedIndex::Module(frame)) = element.heap_type() else {
        panic!("depth frame has a concrete GC type");
    };
    assert!(element.is_nullable() && array.0.mutable);
    assert!(
        !bootstrap_ops.iter().any(|op| matches!(
            op, Operator::ArraySet { array_type_index } if array_type_index == stack
        )),
        "bootstrap leaves each depth slot null"
    );
    let bootstrap_types = allocated_gc_types(bootstrap);
    assert!(!bootstrap_types.contains(&frame));
    let pool_types = allocated_gc_types(allocate_pool);
    assert!(!pool_types.is_empty());
    assert!(bootstrap_types.is_disjoint(&pool_types));
    assert!(!bootstrap.calls().contains(&allocate_pool.index));

    let imports = runtime_function_imports(&artifact.bytes, runtime);
    let source_body = |name: &str| {
        let prefix = format!("js::{name}#");
        bodies
            .program
            .iter()
            .find(|body| body.name.starts_with(&prefix))
            .unwrap_or_else(|| panic!("missing source body for {name}"))
    };
    let call_allocates_pool = |op: &Operator<'_>| {
        matches!(
            op, Operator::Call { function_index }
                if imports.get(function_index) == Some(&allocate_pool.index)
        )
    };
    let strict = source_body("strictAtDepth");
    assert!(
        !strict.operators().iter().any(|op| {
            call_allocates_pool(op)
                || matches!(
                    op, Operator::ArrayGet { array_type_index } if array_type_index == stack
                )
        }),
        "strict traversal leaves untouched depths unallocated"
    );
    for name in ["ordinaryAtDepth", "mappedAtDepth"] {
        let ops = source_body(name).operators();
        assert!(
            ops.windows(3).any(|ops| matches!(ops, [
            Operator::ArrayGet { array_type_index },
            Operator::BrOnNonNull { relative_depth: 0 },
            Operator::StructNewDefault { struct_type_index },
        ] if array_type_index == stack && *struct_type_index == frame)),
            "{name} bypasses frame allocation when the slot already exists"
        );
        assert!(
            ops.iter().any(|op| matches!(
                op, Operator::ArraySet { array_type_index } if array_type_index == stack
            )),
            "{name} publishes the frame into the same depth array"
        );
        assert_eq!(
            ops.iter().filter(|op| call_allocates_pool(op)).count(),
            usize::from(name == "mappedAtDepth"),
            "only a borrower installs a pool"
        );
        if name == "mappedAtDepth" {
            let guard = ops
                .windows(2)
                .position(|window| {
                    matches!(window, [Operator::BrOnNonNull { relative_depth: 0 }, call] if call_allocates_pool(call))
                })
                .expect("an existing pool bypasses the allocation call");
            let allocation = ops[..guard]
                .iter()
                .rev()
                .find_map(|op| match op {
                    Operator::StructGet {
                        struct_type_index,
                        field_index,
                    } if *struct_type_index == frame => Some(*field_index),
                    _ => None,
                })
                .expect("the guard reads the frame's pool");
            assert!(
                ops.iter().any(|op| matches!(
                    op, Operator::StructSet { struct_type_index, field_index }
                        if *struct_type_index == frame && *field_index == allocation
                )),
                "first borrow publishes the pool to the field that guards allocation"
            );
        }
    }

    let resolver = bodies.unique("helper::legacy_reflection_resolve");
    assert!(
        resolver.operators().windows(2).any(|ops| matches!(ops, [
        Operator::ArrayGet { array_type_index },
        Operator::BrOnNull { .. },
    ] if array_type_index == stack)),
        "a cold read skips a depth that has no frame"
    );
    assert!(resolver.calls().contains(&allocate_pool.index));
}
