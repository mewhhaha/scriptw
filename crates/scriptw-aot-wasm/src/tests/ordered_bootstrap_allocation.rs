//! Inspect actual R callers, GC allocations, ordering and declared helper ABI.
use super::*;
use crate::gc_types::{
    DeferredIntrinsicValue, Environment, ExecutableCode, FunctionContext, FunctionObject,
    GcHeapType, GcNullability, GlobalBuiltinBacking, GlobalLedger, IntrinsicPropertyStorage,
    OrdinaryObject, OrdinaryPropertyIndex, PropertyDescriptor, PropertyEntry, PropertyTable,
    PropertyValue, RealmRecord, RuntimeModuleTypes, RuntimeSchema, StoredValue, StringValue,
};

fn type_index<T: GcHeapType>(schema: &RuntimeSchema) -> u32 {
    let wasm_encoder::HeapType::Concrete(index) = schema
        .reference_type::<T>(GcNullability::NonNullable)
        .heap_type
    else {
        panic!("registered GC type has a concrete index");
    };
    index
}

fn body(bytes: &[u8], index: u32) -> Vec<Operator<'_>> {
    let mut next = imported_function_count_in_bytes(bytes);
    for payload in (|mut p: wasmparser::Parser| {
        p.set_features(crate::runtime_identity::required_wasm_features());
        p
    })(Parser::new(0))
    .parse_all(bytes)
    {
        if let Payload::CodeSectionEntry(body) = payload.unwrap() {
            if next == index {
                return crate::tests::emitted_operators(&body);
            }
            next += 1;
        }
    }
    panic!("named runtime helper has a physical body");
}

#[test]
fn fresh_realms_allocate_global_backing_without_property_entries_or_dictionary_arrays() {
    let artifact = emit_script("this;").unwrap();
    expect_valid_module(&artifact, 0);
    let runtime = artifact.runtime().unwrap().bytes();
    let program = artifact.bytes.as_slice();
    let names = function_names_in_bytes(runtime);
    let main = (|mut p: wasmparser::Parser| {
        p.set_features(crate::runtime_identity::required_wasm_features());
        p
    })(Parser::new(0))
    .parse_all(program)
    .find_map(|section| match section.unwrap() {
        Payload::ExportSection(exports) => exports
            .into_iter()
            .map(Result::unwrap)
            .find_map(|export| (export.name == "main").then_some(export.index)),
        _ => None,
    })
    .expect("P exports the entry Realm producer");
    let registered = RuntimeModuleTypes::register(crate::runtime_artifact::ModuleKind::Runtime(
        crate::RuntimeSourceCompilationProfile::Portable,
    ))
    .finalize_globals(GlobalLedger::new(), false, 0);
    let schema = registered.globals().schema();
    let backing = type_index::<GlobalBuiltinBacking>(schema);
    let entry = type_index::<PropertyEntry>(schema);
    let descriptor = type_index::<PropertyDescriptor>(schema);
    let entries = type_index::<PropertyTable>(schema);
    let index = type_index::<OrdinaryPropertyIndex>(schema);
    let create_realm = format!("host::{}", scriptw_ir::HostBuiltinId::CreateRealm.as_str());
    let shadow_realm = format!(
        "builtin::{}",
        StandardBuiltinId::ShadowRealmConstructor.debug_name()
    );
    for (bytes, producer, wrapper_descriptors) in [
        (program, main, 0),
        (
            runtime,
            super::error_demand_initialization::named(&names, &create_realm),
            // The Test262 hook installs its facade and $262 after bootstrap.
            7,
        ),
        (
            runtime,
            super::error_demand_initialization::named(&names, &shadow_realm),
            0,
        ),
    ] {
        let ops = body(bytes, producer);
        assert_eq!(
            ops.iter()
                .filter(|op| matches!(op, Operator::StructNew { struct_type_index }
                    if *struct_type_index == backing))
                .count(),
            1,
            "each Realm creates one global backing"
        );
        assert!(
            !ops.iter().any(|op| match op {
                Operator::StructNew { struct_type_index } => *struct_type_index == entry,
                Operator::ArrayNew { array_type_index }
                | Operator::ArrayNewDefault { array_type_index }
                | Operator::ArrayNewFixed {
                    array_type_index, ..
                } => {
                    [entries, index].contains(array_type_index)
                }
                _ => false,
            }),
            "global bootstrap does not allocate per-row records or dictionary arrays"
        );
        assert_eq!(
            ops.iter()
                .filter(|op| matches!(op, Operator::StructNew { struct_type_index }
                    if *struct_type_index == descriptor))
                .count(),
            wrapper_descriptors,
            "the original built-in rows do not allocate descriptors"
        );
    }
}

#[test]
fn eager_layout_births_keep_demand_recipe_and_constructor_allocation_owners() {
    let artifact = emit_script("new Uint16Array(1); Set.prototype.keys;").unwrap();
    expect_valid_module(&artifact, 1);
    let bytes = artifact.runtime().unwrap().bytes();
    let registered = RuntimeModuleTypes::register(crate::runtime_artifact::ModuleKind::Runtime(
        crate::RuntimeSourceCompilationProfile::Portable,
    ))
    .finalize_globals(GlobalLedger::new(), false, 0);
    let schema = registered.globals().schema();
    let names = function_names_in_bytes(bytes);
    let named = |requested: &str| {
        let indices: Vec<_> = names
            .iter()
            .filter_map(|(&index, name)| (name == requested).then_some(index))
            .collect();
        assert_eq!(indices.len(), 1, "one physical R body for {requested}");
        indices[0]
    };
    let install = named("helper::deferred_intrinsic_install");
    let batch = named("helper::deferred_intrinsic_install_run");
    let constructor = named("helper::intrinsic_constructor_allocate");
    let constructor_header = named("helper::native_constructor_header_allocate");
    let publish = named("helper::intrinsic_data_publish");
    let key = named("helper::pooled_string_resolve");
    let header = named("helper::object_header_projection");
    let resolve = named("helper::property_value_resolve");
    let ensure_temporal = named("helper::realm_ensure_temporal");
    let initialize = named("helper::realm_initialize_intrinsics");
    let bootstrap = body(bytes, initialize);
    let installs = body(bytes, install);
    let constructors = body(bytes, constructor);
    let calls = |ops: &[Operator<'_>], target| {
        ops.iter()
            .enumerate()
            .filter_map(|(i, op)| {
                matches!(op, Operator::Call { function_index } if *function_index == target)
                    .then_some(i)
            })
            .collect::<Vec<_>>()
    };
    let allocations = |ops: &[Operator<'_>], target| {
        ops.iter().enumerate().filter_map(|(i, op)| {
        matches!(op, Operator::StructNew { struct_type_index } if *struct_type_index == target).then_some(i)
    }).collect::<Vec<_>>()
    };
    assert!(
        calls(&bootstrap, install).is_empty(),
        "complete fresh layouts need no deferred property installation"
    );
    assert!(
        calls(&bootstrap, batch).is_empty(),
        "imperative method runs belong to demand installers"
    );
    assert!(
        calls(&bootstrap, constructor_header).is_empty(),
        "eager constructors never allocate dictionary metadata headers"
    );
    assert!(
        calls(&bootstrap, constructor).is_empty(),
        "Realm birth leaves all constructor allocation to demand owners"
    );
    let demand = body(bytes, named("helper::realm_ensure_constructor"));
    let constructor_calls = calls(&demand, constructor);
    let layouts = allocations(&demand, type_index::<IntrinsicPropertyStorage>(schema));
    assert!(!constructor_calls.is_empty());
    for (position, &callable) in constructor_calls.iter().enumerate() {
        assert!(
            layouts.iter().any(|&header|
                header < callable && (position == 0 || constructor_calls[position - 1] < header)),
            "each covered demand constructor allocates its sealed storage before the shared context/callable tail"
        );
    }
    assert!(
        allocations(&bootstrap, type_index::<DeferredIntrinsicValue>(schema)).is_empty(),
        "repeated inline recipe setup has left the actual Realm initializer"
    );
    let recipes = allocations(&installs, type_index::<DeferredIntrinsicValue>(schema));
    assert_eq!(
        recipes.len(),
        1,
        "one fresh original recipe, no packaging allocation"
    );
    assert_eq!(
        installs
            .iter()
            .filter(|op| matches!(op, Operator::StructNew { .. }))
            .count(),
        1
    );
    assert!(
        !installs.iter().any(|op| matches!(
            op,
            Operator::ArrayNew { .. }
                | Operator::ArrayNewFixed { .. }
                | Operator::ArrayNewDefault { .. }
        )),
        "key plans do not allocate an alias or installation table"
    );
    let projections = calls(&installs, header);
    let keys = calls(&installs, key);
    let publications = calls(&installs, publish);
    assert_eq!(
        (projections.len(), keys.len(), publications.len()),
        (1, 1, 1)
    );
    assert!(
        recipes[0] < projections[0] && projections[0] < keys[0] && keys[0] < publications[0],
        "recipe allocation precedes header projection, lazy key resolution and publication"
    );
    assert!(
        calls(&installs, resolve).is_empty(),
        "installation must not observe the deferred function"
    );
    let contexts = allocations(&constructors, type_index::<FunctionContext>(schema));
    let callables = allocations(&constructors, type_index::<FunctionObject>(schema));
    let sources = calls(&constructors, key);
    assert_eq!((contexts.len(), callables.len(), sources.len()), (1, 1, 1));
    assert!(
        contexts[0] < sources[0] && sources[0] < callables[0],
        "constructor context exists before source resolution and callable allocation"
    );
    assert_eq!(
        constructors
            .iter()
            .filter(|op| matches!(op, Operator::StructNew { .. }))
            .count(),
        2,
        "constructor sharing adds no GC record to package its operands"
    );
    let close: Vec<_> = constructors
        .iter()
        .enumerate()
        .filter_map(|(i, op)| {
            matches!(op, Operator::StructSet { struct_type_index, field_index }
            if *struct_type_index == type_index::<FunctionContext>(schema)
            && *field_index == crate::GcHostField::ContextActiveFunction.definition().index())
            .then_some(i)
        })
        .collect();
    assert_eq!(close.len(), 1);
    assert!(
        callables[0] < close[0],
        "complete the active-function cycle before returning"
    );

    // Inspect exported real R signatures, rather than assuming helper indices
    // or trusting the Rust registration row in isolation.
    let mut types = Vec::new();
    let mut declarations = Vec::new();
    let mut exports = std::collections::BTreeSet::new();
    for payload in (|mut p: wasmparser::Parser| {
        p.set_features(crate::runtime_identity::required_wasm_features());
        p
    })(Parser::new(0))
    .parse_all(bytes)
    {
        match payload.unwrap() {
            Payload::TypeSection(groups) => {
                for group in groups {
                    types.extend(group.unwrap().into_types());
                }
            }
            Payload::ImportSection(imports) => {
                for import in imports.into_imports() {
                    if let wasmparser::TypeRef::Func(index)
                    | wasmparser::TypeRef::FuncExact(index) = import.unwrap().ty
                    {
                        declarations.push(index);
                    }
                }
            }
            Payload::FunctionSection(functions) => {
                declarations.extend(functions.into_iter().map(Result::unwrap))
            }
            Payload::ExportSection(entries) => {
                for entry in entries {
                    let entry = entry.unwrap();
                    if entry.kind == wasmparser::ExternalKind::Func {
                        exports.insert(entry.index);
                    }
                }
            }
            _ => {}
        }
    }
    let reference = |index| {
        wasmparser::ValType::Ref(
            wasmparser::RefType::new(
                false,
                wasmparser::HeapType::Concrete(wasmparser::UnpackedIndex::Module(index)),
            )
            .unwrap(),
        )
    };
    for (helper, parameters, result) in [
        (
            constructor_header,
            vec![
                wasmparser::ValType::I32,
                wasmparser::ValType::I64,
                wasmparser::ValType::Ref(wasmparser::RefType::EQREF),
                reference(type_index::<StringValue>(schema)),
                wasmparser::ValType::I64,
                wasmparser::ValType::I32,
            ],
            reference(type_index::<OrdinaryObject>(schema)),
        ),
        (
            constructor,
            vec![
                reference(type_index::<OrdinaryObject>(schema)),
                reference(type_index::<ExecutableCode>(schema)),
                reference(type_index::<RealmRecord>(schema)),
                wasmparser::ValType::I32,
            ],
            reference(type_index::<FunctionObject>(schema)),
        ),
        (
            install,
            vec![
                wasmparser::ValType::I32,
                wasmparser::ValType::I64,
                wasmparser::ValType::Ref(wasmparser::RefType::EQREF),
                reference(type_index::<RealmRecord>(schema)),
                wasmparser::ValType::I32,
                wasmparser::ValType::I32,
                wasmparser::ValType::I32,
                wasmparser::ValType::I32,
                wasmparser::ValType::I32,
            ],
            reference(type_index::<PropertyValue>(schema)),
        ),
        (
            ensure_temporal,
            vec![reference(type_index::<RealmRecord>(schema))],
            reference(type_index::<StoredValue>(schema)),
        ),
    ] {
        assert!(exports.contains(&helper));
        let wasmparser::CompositeInnerType::Func(signature) = &types
            [declarations[helper as usize] as usize]
            .composite_type
            .inner
        else {
            panic!("shared allocator has a real function signature");
        };
        assert_eq!(signature.params(), parameters);
        assert_eq!(signature.results(), [result]);
    }
    let nullable_reference = |index| {
        wasmparser::ValType::Ref(
            wasmparser::RefType::new(
                true,
                wasmparser::HeapType::Concrete(wasmparser::UnpackedIndex::Module(index)),
            )
            .unwrap(),
        )
    };
    assert!(exports.contains(&initialize));
    let wasmparser::CompositeInnerType::Func(signature) = &types
        [declarations[initialize as usize] as usize]
        .composite_type
        .inner
    else {
        panic!("Realm initialization has a real function signature");
    };
    assert_eq!(
        signature.params(),
        [
            reference(type_index::<RealmRecord>(schema)),
            nullable_reference(type_index::<Environment>(schema)),
        ]
    );
    assert!(
        signature.results().is_empty(),
        "eager bootstrap returns nothing; Reflect, Math, JSON, Atomics, Intl and Temporal remain defining-Realm recipes"
    );
    let wasmparser::CompositeInnerType::Func(signature) = &types
        [declarations[batch as usize] as usize]
        .composite_type
        .inner
    else {
        panic!("compact installation has a real function signature");
    };
    assert_eq!(
        signature.params(),
        [
            wasmparser::ValType::I32,
            wasmparser::ValType::I64,
            wasmparser::ValType::Ref(wasmparser::RefType::EQREF),
            reference(type_index::<RealmRecord>(schema)),
            wasmparser::ValType::I32,
            wasmparser::ValType::I32,
        ]
    );
    assert!(signature.results().is_empty());
}

#[test]
fn actual_realm_bootstrap_installs_checked_rows_through_one_counted_loop() {
    let artifact = emit_script("Math.abs; Array.prototype.map; Temporal.Instant;").unwrap();
    expect_valid_module(&artifact, 0);
    let bytes = artifact.runtime().unwrap().bytes();
    let names = function_names_in_bytes(bytes);
    let named = |requested: &str| {
        names
            .iter()
            .find_map(|(&index, name)| (name == requested).then_some(index))
            .expect("actual registered R installation body")
    };
    let batch = named("helper::deferred_intrinsic_install_run");
    let install = named("helper::deferred_intrinsic_install");
    let resolve = named("helper::property_value_resolve");
    let bootstrap_index = named("helper::realm_initialize_intrinsics");
    let bootstrap = body(bytes, bootstrap_index);
    let temporal_index = named("helper::realm_ensure_temporal");
    let temporal = body(bytes, temporal_index);
    let binary_data = body(bytes, named("helper::realm_ensure_binary_data"));
    let date = body(bytes, named("helper::realm_ensure_date"));
    assert!(
        !bootstrap.iter().any(|op| matches!(op,
            Operator::Call { function_index } if *function_index == temporal_index
        )),
        "eager Realm initialization never forces the Temporal graph"
    );
    let loop_body = body(bytes, batch);
    assert_eq!(
        loop_body
            .iter()
            .filter(|op| matches!(op, Operator::Loop { .. }))
            .count(),
        1,
        "one physical counted loop, rather than unrolled row dispatch"
    );
    let loads: Vec<_> = loop_body
        .iter()
        .enumerate()
        .filter_map(|(i, op)| matches!(op, Operator::I32Load { .. }).then_some(i))
        .collect();
    assert_eq!(loads.len(), 4, "read exactly the four immutable row words");
    let calls: Vec<_> = loop_body
        .iter()
        .enumerate()
        .filter_map(|(i, op)| {
            matches!(op, Operator::Call { function_index } if *function_index == install)
                .then_some(i)
        })
        .collect();
    assert_eq!(
        calls.len(),
        1,
        "all rows reuse the original recipe/publication helper"
    );
    assert!(loads[3] < calls[0]);
    assert!(matches!(loop_body[calls[0] + 1], Operator::Drop));
    assert!(
        !loop_body.iter().any(|op| matches!(
            op,
            Operator::StructNew { .. }
                | Operator::ArrayNew { .. }
                | Operator::ArrayNewDefault { .. }
                | Operator::ArrayNewFixed { .. }
        )),
        "the batch adds no mutable GC record or packaging allocation"
    );
    assert!(
        !loop_body.iter().any(|op| matches!(op,
            Operator::Call { function_index } if *function_index == resolve
        )),
        "installation never observes the deferred callable"
    );
    assert!(
        loop_body[..loads[0]]
            .iter()
            .filter(|op| matches!(op, Operator::Unreachable))
            .count()
            >= 2,
        "static table/alignment and count checks precede the first memory read"
    );
    assert!(
        loop_body[calls[0]..]
            .iter()
            .any(|op| matches!(op, Operator::Br { relative_depth: 0 })),
        "the real helper returns to the counted loop"
    );

    let spans: Vec<_> = [(false, &bootstrap), (true, &temporal), (false, &binary_data), (false, &date)]
        .into_iter()
        .flat_map(|(is_temporal, operators)| operators.windows(3).filter_map(move |ops| match ops {
            [Operator::I32Const { value: start }, Operator::I32Const { value: count },
             Operator::Call { function_index }] if *function_index == batch => Some((is_temporal, *start as u32, *count as u32)),
            _ => None,
        }))
        .collect();
    assert!(spans.iter().any(|(is_temporal, _, _)| !is_temporal));
    assert!(spans.iter().any(|(is_temporal, _, _)| *is_temporal));
    let total_rows = spans
        .iter()
        .map(|(_, _, count)| *count as usize)
        .sum::<usize>();
    assert_eq!((spans.len(), total_rows), (24, 226),
        "inspected Temporal, Date and binary-data demand owners retain every remaining sealed method run");
    assert!(
        !bootstrap.iter().any(|op| matches!(op,
            Operator::Call { function_index } if *function_index == batch
        )),
        "fresh eager owners do not execute demand installation rows"
    );
    let direct_installs = bootstrap
        .iter()
        .chain(temporal.iter())
        .chain(binary_data.iter())
        .chain(date.iter())
        .filter(|op| {
            matches!(op,
                Operator::Call { function_index } if *function_index == install
            )
        })
        .count();
    assert!(
        direct_installs < total_rows / 2,
        "most per-method operand setup has left the inspected initializers; aliases keep the original path"
    );

    // Inspect actual active R data at the emitted call operands, not the Rust
    // plan or a source spelling. Every counted row is wholly in one sealed
    // static segment and retains a closed builtin/key/attribute domain.
    let mut segments = Vec::new();
    let mut bootstrap_bytes = 0;
    let mut next = imported_function_count_in_bytes(bytes);
    for payload in (|mut p: wasmparser::Parser| {
        p.set_features(crate::runtime_identity::required_wasm_features());
        p
    })(Parser::new(0))
    .parse_all(bytes)
    {
        match payload.unwrap() {
            Payload::CodeSectionEntry(encoded) => {
                if next == bootstrap_index {
                    bootstrap_bytes = encoded.range().len();
                }
                next += 1;
            }
            Payload::DataSection(data) => {
                for entry in data {
                    let entry = entry.unwrap();
                    if let wasmparser::DataKind::Active {
                        memory_index: crate::runtime_private_memory::RUNTIME_PRIVATE_MEMORY_INDEX,
                        offset_expr,
                    } = entry.kind
                    {
                        let mut ops = offset_expr.get_operators_reader();
                        let Operator::I32Const { value } = ops.read().unwrap() else {
                            panic!("R static data has a constant address");
                        };
                        segments.push((value as u32, entry.data));
                    }
                }
            }
            _ => {}
        }
    }
    let mut symbols = 0;
    let mut nonwritable = 0;
    for (is_temporal, start, count) in spans {
        assert!(count > 0);
        let row_bytes = count.checked_mul(16).unwrap();
        let end = start.checked_add(row_bytes).unwrap();
        let (base, data) = segments
            .iter()
            .find(|(base, data)| start >= *base && end as u64 <= *base as u64 + data.len() as u64)
            .expect("the complete installation span belongs to active R static data");
        let offset = (start - base) as usize;
        for row in data[offset..offset + row_bytes as usize].chunks_exact(16) {
            let words: [u32; 4] = std::array::from_fn(|i| {
                u32::from_le_bytes(row[i * 4..i * 4 + 4].try_into().unwrap())
            });
            let builtin = *StandardBuiltinId::all_functions()
                .iter()
                .find(|id| **id as u32 == words[0])
                .expect("encoded rows retain an actual StandardBuiltinId");
            assert!(
                !builtin.constructable() && !StandardBuiltinId::all_globals().contains(&builtin)
            );
            assert_eq!(
                builtin.debug_name().starts_with("Temporal."),
                is_temporal,
                "actual {builtin:?} row must belong to its eager or demand initializer"
            );
            assert!(
                crate::module::standard_builtin_function_realm_slot(builtin).is_none(),
                "canonical identities are construction ordering barriers"
            );
            assert!(words[1] <= 1 && words[3] & !3 == 0);
            if words[1] == 1 {
                symbols += 1;
                assert!(words[2] < scriptw_ir::WellKnownSymbol::ALL.len() as u32);
            }
            nonwritable += usize::from(words[3] & 1 == 0);
        }
    }
    // String's iterator now belongs to its complete intrinsic layout. The
    // remaining dictionary rows must still exercise both encoding domains.
    assert!(
        symbols > 0 && nonwritable > 0,
        "remaining rows exercise Symbol identity and nonuniform writable attributes: {symbols} Symbols, {nonwritable} nonwritable rows"
    );
    eprintln!("compact Realm bootstrap: {bootstrap_bytes} encoded body bytes, {total_rows} batched method rows, {direct_installs} direct deferred installations");
}
