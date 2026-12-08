//! Inspect the encoded source body, including allocations omitted by the proof.
use super::*;
use crate::gc_types::{
    ArgumentsObject, BindingCell, DeferredLegacyArguments, Environment, GcNullability,
    LegacyActivationFrame,
};

#[derive(Debug, Default)]
struct ActivationTraffic {
    arguments: usize,
    deferred_arguments: usize,
    legacy_frame_writes: usize,
    reusable_env_allocs: usize,
    environments: usize,
    cells: usize,
    metadata_appends: usize,
    depth_guard: bool,
}

fn activation_traffic(source: &str) -> ActivationTraffic {
    let artifact = emit_script(source).expect("activation control emits");
    expect_valid_module(&artifact, 1);
    let runtime = artifact.runtime().expect("source callable links R");
    let runtime_names = function_names_in_bytes(runtime.bytes());
    let runtime_export = |requested: &str| {
        let definition = runtime_names
            .iter()
            .find_map(|(index, name)| (name == requested).then_some(*index))
            .expect("actual runtime helper definition");
        for payload in (|mut p: wasmparser::Parser| {
            p.set_features(crate::runtime_identity::required_wasm_features());
            p
        })(Parser::new(0))
        .parse_all(runtime.bytes())
        {
            if let Payload::ExportSection(exports) = payload.expect("R decodes") {
                for export in exports {
                    let export = export.expect("R export decodes");
                    if export.kind == wasmparser::ExternalKind::Func && export.index == definition {
                        return export.name.to_owned();
                    }
                }
            }
        }
        panic!("R exports {requested}");
    };
    let append_export = runtime_export("helper::ordinary_property_append");
    let reusable_env_export = runtime_export("helper::legacy_parameter_environment_allocate");
    let mapped_enter_export = runtime_export("helper::legacy_activation_enter_mapped");
    let activation_env_2_export = runtime_export("helper::activation_environment_2");
    let activation_env_alloc_export = runtime_export("helper::activation_environment_allocate");
    let mut append_import = None;
    let mut reusable_env_import = None;
    let mut mapped_enter_import = None;
    let mut activation_env_2_import = None;
    let mut activation_env_alloc_import = None;
    let mut imported = 0;
    for payload in (|mut p: wasmparser::Parser| {
        p.set_features(crate::runtime_identity::required_wasm_features());
        p
    })(Parser::new(0))
    .parse_all(&artifact.bytes)
    {
        if let Payload::ImportSection(imports) = payload.expect("P decodes") {
            for import in imports.into_imports() {
                let import = import.expect("P import decodes");
                if matches!(
                    import.ty,
                    wasmparser::TypeRef::Func(_) | wasmparser::TypeRef::FuncExact(_)
                ) {
                    if import.module == crate::RUNTIME_IMPORT_NAMESPACE {
                        if import.name == append_export {
                            append_import = Some(imported);
                        } else if import.name == reusable_env_export {
                            reusable_env_import = Some(imported);
                        } else if import.name == mapped_enter_export {
                            mapped_enter_import = Some(imported);
                        } else if import.name == activation_env_2_export {
                            activation_env_2_import = Some(imported);
                        } else if import.name == activation_env_alloc_export {
                            activation_env_alloc_import = Some(imported);
                        }
                    }
                    imported += 1;
                }
            }
        }
    }
    // An unused R import can be absent from the final compacted P.
    let registered = runtime_module_globals_for_tests();
    let schema = registered.globals().schema();
    let depth_global =
        imported_runtime_global(&artifact, schema.source_activation_depth_global());
    let limit_global =
        imported_runtime_global(&artifact, schema.source_activation_limit_global());
    let wasm_encoder::HeapType::Concrete(arguments) = schema
        .reference_type::<ArgumentsObject>(GcNullability::NonNullable)
        .heap_type
    else {
        panic!("arguments object must name a concrete registered GC type");
    };
    let wasm_encoder::HeapType::Concrete(deferred_arguments) = schema
        .reference_type::<DeferredLegacyArguments>(GcNullability::NonNullable)
        .heap_type
    else {
        panic!("deferred legacy arguments must name a concrete registered GC type");
    };
    let wasm_encoder::HeapType::Concrete(legacy_frame) = schema
        .reference_type::<LegacyActivationFrame>(GcNullability::NonNullable)
        .heap_type
    else {
        panic!("legacy activation frame must name a concrete registered GC type");
    };
    let wasm_encoder::HeapType::Concrete(environment) = schema
        .reference_type::<Environment>(GcNullability::NonNullable)
        .heap_type
    else {
        panic!("environment must name a concrete registered GC type");
    };
    let wasm_encoder::HeapType::Concrete(cell) = schema
        .reference_type::<BindingCell>(GcNullability::NonNullable)
        .heap_type
    else {
        panic!("binding cell must name a concrete registered GC type");
    };
    let make = function_names(&artifact)
        .into_iter()
        .find_map(|(index, name)| name.starts_with("js::make#").then_some(index))
        .expect("actual source body make");
    let mut index = imported;
    for payload in (|mut p: wasmparser::Parser| {
        p.set_features(crate::runtime_identity::required_wasm_features());
        p
    })(Parser::new(0))
    .parse_all(&artifact.bytes)
    {
        let Payload::CodeSectionEntry(body) = payload.expect("P body decodes") else {
            continue;
        };
        if index == make {
            let mut traffic = ActivationTraffic::default();
            let operators = crate::tests::emitted_operators(&body);
            let mut global_writes = 0;
            for operator in &operators {
                match *operator {
                    Operator::StructNew { struct_type_index }
                    | Operator::StructNewDefault { struct_type_index } => {
                        traffic.arguments += usize::from(struct_type_index == arguments);
                        traffic.deferred_arguments +=
                            usize::from(struct_type_index == deferred_arguments);
                        traffic.environments += usize::from(struct_type_index == environment);
                        traffic.cells += usize::from(struct_type_index == cell);
                    }
                    Operator::StructSet {
                        struct_type_index, ..
                    } => {
                        traffic.legacy_frame_writes +=
                            usize::from(struct_type_index == legacy_frame);
                    }
                    Operator::Call { function_index } => {
                        traffic.metadata_appends +=
                            usize::from(append_import == Some(function_index));
                        traffic.reusable_env_allocs += usize::from(
                            reusable_env_import == Some(function_index)
                                || mapped_enter_import == Some(function_index),
                        );
                        if activation_env_2_import == Some(function_index)
                            || activation_env_alloc_import == Some(function_index)
                        {
                            traffic.environments += 1;
                            traffic.cells += 1;
                        }
                    }
                    Operator::GlobalSet { global_index } if Some(global_index) == depth_global => {
                        global_writes += 1;
                    }
                    _ => {}
                }
            }
            let limit_check = limit_global.is_some_and(|limit_global| {
                operators.windows(2).any(|ops| {
                    matches!(
                        ops,
                        [
                            Operator::GlobalGet { global_index },
                            Operator::I32GeU,
                        ] if *global_index == limit_global
                    )
                })
            });
            traffic.depth_guard = limit_check && global_writes >= 2;
            return traffic;
        }
        index += 1;
    }
    panic!("make has no encoded body");
}

#[test]
fn synchronous_leaf_bodies_omit_arguments_and_mapping_only_gc_allocations() {
    for source in [
        "function make(input) { return input; } make(globalThis.input);",
        "function make(input) { return {copy: input, nested: [input, null]}; } make(globalThis.input);",
        "function make(input) { return [input,,input]; } make(globalThis.input);",
        "function make(input, unused, input) { return input; } make(1, 2, 3);",
        "'use strict'; function make(input) { return input; } make(globalThis.input);",
    ] {
        let traffic = activation_traffic(source);
        assert_eq!(
            (
                traffic.arguments,
                traffic.legacy_frame_writes,
                traffic.environments,
                traffic.cells,
                traffic.reusable_env_allocs
            ),
            (0, 0, 0, 0, 0),
            "{source}: {traffic:?}"
        );
        assert!(traffic.depth_guard, "leaf body must retain source admission/epilogue: {source}: {traffic:?}");
    }
    let identity =
        activation_traffic("function make(input) { return input; } make(globalThis.input);");
    assert_eq!(
        identity.metadata_appends, 0,
        "unused arguments metadata remains: {identity:?}"
    );
}

#[test]
fn observers_keep_actual_arguments_allocation_in_the_encoded_body() {
    let direct =
        activation_traffic("function make(input) { return arguments[0]; } make(globalThis.input);");
    assert_eq!(
        (direct.arguments, direct.deferred_arguments),
        (1, 0),
        "direct arguments observer must keep the eager object: {direct:?}"
    );
    assert!(
        direct.legacy_frame_writes > 0,
        "embeddable sloppy body records its live legacy activation slot: {direct:?}"
    );
    assert!(
        direct.environments > 0 && direct.cells > 0,
        "mapped parameters retain their physical cells: {direct:?}"
    );
    assert!(
        direct.metadata_appends >= 3,
        "arguments length/callee/iterator must still be published: {direct:?}"
    );
    assert!(direct.depth_guard, "{direct:?}");

    // Embeddable sloppy bodies that never reference `arguments` still publish
    // their live activation into the depth-indexed LegacyActivationFrame so
    // `fn.arguments` materializes the exact mapped object lazily on demand
    // without eager per-call DeferredLegacyArguments allocations.
    let terminal_call =
        activation_traffic("function make(input) { return input(); } make(globalThis.input);");
    assert_eq!(
        (
            terminal_call.arguments,
            terminal_call.deferred_arguments,
            terminal_call.environments,
            terminal_call.cells,
            terminal_call.reusable_env_allocs,
            terminal_call.metadata_appends,
        ),
        (0, 0, 0, 0, 0, 0),
        "terminal parameter call keeps locals without eager arguments or environment allocations: {terminal_call:?}"
    );
    assert!(
        terminal_call.legacy_frame_writes > 0,
        "terminal parameter call still records its legacy activation slot: {terminal_call:?}"
    );
    assert!(terminal_call.depth_guard, "{terminal_call:?}");

    for source in [
        "function make(input) { return input.x; } make(globalThis.input);",
        "function make(input) { return +input; } make(globalThis.input);",
    ] {
        let traffic = activation_traffic(source);
        assert_eq!(
            (
                traffic.arguments,
                traffic.deferred_arguments,
                traffic.environments,
                traffic.cells,
                traffic.metadata_appends,
            ),
            (0, 0, 0, 0, 0),
            "reentrant sloppy body without closure borrows its mapped parameter record: {source}: {traffic:?}"
        );
        assert!(
            traffic.legacy_frame_writes > 0 && traffic.reusable_env_allocs > 0,
            "borrowed parameter record still publishes live legacy reflection and lazy replenishment: {source}: {traffic:?}"
        );
        assert!(traffic.depth_guard, "{source}: {traffic:?}");
    }

    let captured =
        activation_traffic("function make(input) { return () => input; } make(globalThis.input);");
    assert_eq!(
        (
            captured.arguments,
            captured.deferred_arguments,
            captured.reusable_env_allocs,
            captured.metadata_appends,
        ),
        (0, 0, 0, 0),
        "captured sloppy parameter uses lazy depth-slot reflection without borrowing the reusable record: {captured:?}"
    );
    assert!(
        captured.legacy_frame_writes > 0,
        "captured sloppy body still records its legacy activation slot: {captured:?}"
    );
    assert!(
        captured.environments > 0 && captured.cells > 0,
        "captured parameter retains a dedicated environment and binding cell: {captured:?}"
    );
    assert!(captured.depth_guard, "{captured:?}");
}

#[test]
fn strict_reentry_and_property_reads_omit_only_unobserved_arguments() {
    for source in [
        "function make(input) { 'use strict'; return input.x; } make(globalThis.input);",
        "function make(input) { 'use strict'; return input(); } make(globalThis.input);",
        "function make(input) { 'use strict'; var value=input.x; value+=input.y; return value; } make(globalThis.input);",
        "function make(input) { 'use strict'; for(var i=0;i<4;i++) input(i); return input.x; } make(globalThis.input);",
    ] {
        let traffic = activation_traffic(source);
        assert_eq!(traffic.arguments, 0, "{source}: {traffic:?}");
        assert!(traffic.depth_guard, "strict elision retains the caller barrier: {source}: {traffic:?}");
    }
    for source in [
        "function make(input) { 'use strict'; return arguments[0]; } make(globalThis.input);",
        "function make(input) { 'use strict'; return () => arguments[0]; } make(globalThis.input);",
        "function make(input) { 'use strict'; return input[arguments[0]]; } make(globalThis.input);",
    ] {
        let traffic = activation_traffic(source);
        assert_eq!(traffic.arguments, 1, "{source}: {traffic:?}");
        assert!(traffic.depth_guard, "{source}: {traffic:?}");
    }
}

#[test]
fn projected_reads_compared_with_one_unit_strings_keep_their_read_sites() {
    // Each projected read builds the real object behind its own guard, so
    // the body holds one construction per read site. A one-unit String
    // comparison must not take the read apart and evaluate the binding,
    // which holds only a placeholder until a read builds the object.
    for (source, sites) in [
        ("function make(x) { 'use strict'; return arguments[0] === 'a'; } make('a');", 1),
        ("function make(x) { 'use strict'; return 'a' !== arguments[0]; } make('a');", 1),
        ("function make(x) { 'use strict'; return x === 'a' && arguments[1] === 'a'; } make('a');", 1),
        ("function make(x) { 'use strict'; var y = x === 'a'; return y && arguments[0] === 'a'; } make('a');", 1),
        ("function make(x, y) { 'use strict'; return arguments[0] === 'a' && arguments[1] === 'b' && arguments.length === 2; } make('a', 'b');", 3),
    ] {
        let traffic = activation_traffic(source);
        assert_eq!(traffic.arguments, sites, "{source}: {traffic:?}");
        assert!(traffic.depth_guard, "{source}: {traffic:?}");
    }
}
