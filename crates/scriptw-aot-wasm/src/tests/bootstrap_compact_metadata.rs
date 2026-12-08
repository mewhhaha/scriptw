//! Inspect the actual native bootstrap path, including its shared allocator.
use super::*;
use crate::gc_types::{
    ArrayCompactDataStorage, FunctionObject, GcHeapType, GcNullability, GcSnapshotField,
    GlobalLedger, OrdinaryObject, OrdinaryPropertyStorage, PackedValueTable, PropertyDescriptor,
    PropertyEntry, RuntimeModuleTypes, StoredValue,
};

fn type_index<T: GcHeapType>(schema: &crate::gc_types::RuntimeSchema) -> u32 {
    let wasm_encoder::HeapType::Concrete(index) = schema
        .reference_type::<T>(GcNullability::NonNullable)
        .heap_type
    else {
        panic!("registered GC type has a concrete index");
    };
    index
}

fn named_body<'a>(bytes: &'a [u8], index: u32) -> Vec<Operator<'a>> {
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
    panic!("registered helper has a body");
}

#[test]
fn native_bootstrap_uses_complete_constructor_layouts_and_compact_remaining_native_metadata() {
    let artifact = emit_script("Math.max.name;").unwrap();
    let runtime = artifact.runtime().unwrap();
    let registered = RuntimeModuleTypes::register(crate::runtime_artifact::ModuleKind::Runtime(
        crate::RuntimeSourceCompilationProfile::Portable,
    ))
    .finalize_globals(GlobalLedger::new(), false, 0);
    let schema = registered.globals().schema();
    let names = function_names_in_bytes(runtime.bytes());
    let index = |name| {
        names
            .iter()
            .find_map(|(index, actual)| (actual == name).then_some(*index))
            .expect("actual runtime helper is registered")
    };
    let allocate = index("helper::native_function_allocate");
    let accessor_allocate = index("helper::intrinsic_accessor_allocate");
    let constructor_allocate = index("helper::intrinsic_constructor_allocate");
    let constructor_header = index("helper::native_constructor_header_allocate");
    let compact = index("helper::compact_literal_allocate");
    let bootstrap = named_body(
        runtime.bytes(),
        index("helper::realm_initialize_intrinsics"),
    );
    let inline_callables = bootstrap
        .iter()
        .filter(|op| matches!(op, Operator::StructNew { struct_type_index } if *struct_type_index == type_index::<FunctionObject>(schema)))
        .count();
    let shared_accessors = bootstrap
        .iter()
        .filter(|op| matches!(op, Operator::Call { function_index } if *function_index == accessor_allocate))
        .count();
    let shared_constructors = bootstrap
        .iter()
        .filter(|op| matches!(op, Operator::Call { function_index } if *function_index == constructor_allocate))
        .count();
    let accessor_allocator = named_body(runtime.bytes(), accessor_allocate);
    assert_eq!(
        accessor_allocator
            .iter()
            .filter(|op| matches!(op, Operator::StructNew { struct_type_index } if *struct_type_index == type_index::<FunctionObject>(schema)))
            .count(),
        1,
        "each shared accessor invocation constructs one fresh callable"
    );
    let native_headers = bootstrap
        .iter()
        .filter(|op| matches!(op, Operator::Call { function_index } if *function_index == allocate))
        .count();
    assert_eq!(
        shared_accessors, 0,
        "layout accessors remain unobserved at Realm birth"
    );
    assert_eq!(
        shared_constructors, 0,
        "constructor allocation belongs to demand initialization"
    );
    assert_eq!(
        inline_callables, 1,
        "Function.prototype is the only callable allocated at Realm birth"
    );
    assert_eq!(
        native_headers, 0,
        "Function.prototype has its complete layout"
    );
    assert_eq!(
        bootstrap
            .iter()
            .filter(|op| matches!(op, Operator::Call { function_index } if *function_index == constructor_header))
            .count(),
        0,
        "Realm birth never allocates a transient constructor dictionary header"
    );
    let allocator = named_body(runtime.bytes(), allocate);
    assert_eq!(
        allocator
            .iter()
            .filter(
                |op| matches!(op, Operator::Call { function_index } if *function_index == compact)
            )
            .count(),
        0,
        "native_function_allocate constructs one inline-compact OrdinaryObject directly"
    );
    assert_eq!(
        allocator
            .iter()
            .filter(|op| matches!(op, Operator::StructNew { struct_type_index } if *struct_type_index == type_index::<OrdinaryObject>(schema)))
            .count(),
        1,
        "native metadata allocates a single inline-compact OrdinaryObject"
    );
    assert_eq!(
        allocator
            .iter()
            .filter(|op| matches!(op, Operator::StructNew { struct_type_index } if *struct_type_index == type_index::<ArrayCompactDataStorage>(schema)))
            .count(),
        0,
        "two native metadata fields never allocate out-of-line compact storage"
    );
    let compact_allocator = named_body(runtime.bytes(), compact);
    assert_eq!(
        compact_allocator
            .iter()
            .filter(|op| matches!(op, Operator::StructNew { struct_type_index } if *struct_type_index == type_index::<OrdinaryObject>(schema)))
            .count(),
        2,
        "inline and out-of-line arms each allocate one OrdinaryObject"
    );
    assert_eq!(
        compact_allocator
            .iter()
            .filter(|op| matches!(op, Operator::StructNew { struct_type_index } if *struct_type_index == type_index::<ArrayCompactDataStorage>(schema)))
            .count(),
        1,
        "only the >4-key arm allocates ArrayCompactDataStorage"
    );
    for operators in [&allocator, &compact_allocator] {
        for dictionary_type in [
            type_index::<OrdinaryPropertyStorage>(schema),
            type_index::<PropertyDescriptor>(schema),
            type_index::<PropertyEntry>(schema),
        ] {
            assert!(!operators.iter().any(|op| matches!(op, Operator::StructNew { struct_type_index } if *struct_type_index == dictionary_type)), "native metadata allocation must not eagerly create dictionary records");
        }
    }
    let stored_values = |operators: &[Operator<'_>]| {
        operators.iter().filter(|op| matches!(op, Operator::StructNew { struct_type_index } if *struct_type_index == type_index::<StoredValue>(schema))).count()
    };
    assert_eq!(
        stored_values(&allocator),
        0,
        "native name/length values remain unboxed"
    );
    assert_eq!(
        stored_values(&compact_allocator),
        0,
        "typed prototype references and compact metadata allocate no value boxes"
    );
    // Demand-owned constructor families retain the original dictionary path.
    // Cover that fallback independently rather than deleting its invariants
    // when it disappears from fresh-Realm execution.
    let demand = named_body(runtime.bytes(), index("helper::realm_ensure_binary_data"));
    assert!(
        demand.iter().any(|op| matches!(op,
        Operator::Call { function_index } if *function_index == constructor_header)),
        "binary-data constructors still reach the dictionary header owner"
    );
    let dictionary_allocator = named_body(runtime.bytes(), constructor_header);
    for (dictionary_type, expected) in [
        (type_index::<OrdinaryPropertyStorage>(schema), 1),
        (type_index::<PropertyDescriptor>(schema), 2),
        (type_index::<PropertyEntry>(schema), 2),
    ] {
        assert_eq!(
            dictionary_allocator
                .iter()
                .filter(|op| matches!(op, Operator::StructNew { struct_type_index } if *struct_type_index == dictionary_type))
                .count(),
            expected,
            "one ordinary dictionary owns two fresh metadata descriptors and ordered entries"
        );
    }
    assert_eq!(
        stored_values(&dictionary_allocator),
        4,
        "two metadata values and two dictionary keys get their ordinary value boxes"
    );
    for forbidden in [
        allocate,
        compact,
        index("helper::ordinary_property_storage_ensure"),
        index("helper::ordinary_property_find"),
        index("helper::ordinary_property_append"),
    ] {
        assert!(
            !dictionary_allocator.iter().any(
                |op| matches!(op, Operator::Call { function_index } if *function_index == forbidden)
            ),
            "fresh constructor metadata needs no compact allocation, promotion or absence probe"
        );
    }
    assert!(
        !dictionary_allocator.iter().any(|op| matches!(
            op,
            Operator::StructNew { struct_type_index }
                if *struct_type_index == type_index::<ArrayCompactDataStorage>(schema)
        )),
        "constructor metadata allocates no transient compact storage"
    );
    expect_valid_module(&artifact, 0);
}

#[test]
fn native_bootstrap_defers_thrower_metadata_and_retains_source_publication() {
    let artifact = emit_script(
        "'use strict'; function Source(a) {} const arrow = (a, b) => a + b; print(Source.prototype.constructor === Source, arrow.name);",
    )
    .unwrap();
    let runtime = artifact.runtime().unwrap();
    let names = function_names_in_bytes(runtime.bytes());
    let index = |wanted| {
        names
            .iter()
            .find_map(|(index, name)| (name == wanted).then_some(*index))
            .expect("actual R helper is registered")
    };
    let metadata = index("helper::function_metadata_publish");
    let bootstrap = named_body(
        runtime.bytes(),
        index("helper::realm_initialize_intrinsics"),
    );
    assert_eq!(
        bootstrap
            .iter()
            .filter(
                |op| matches!(op, Operator::Call { function_index } if *function_index == metadata)
            )
            .count(),
        0,
        "Realm birth needs no native metadata publication"
    );
    let demand = named_body(runtime.bytes(), index("helper::realm_ensure_constructor"));
    assert_eq!(
        demand
            .iter()
            .filter(
                |op| matches!(op, Operator::Call { function_index } if *function_index == metadata)
            )
            .count(),
        1,
        "ThrowTypeError still publishes its non-extensible metadata on demand"
    );

    let allocator = index("helper::main_function_allocate");
    let arrow_header = index("helper::native_function_allocate");
    let allocator_body = named_body(runtime.bytes(), allocator);
    assert_eq!(
        allocator_body
            .iter()
            .filter(
                |op| matches!(op, Operator::Call { function_index } if *function_index == metadata)
            )
            .count(),
        1,
        "the outlined source function allocator publishes prototype metadata once"
    );
    assert_eq!(
        allocator_body
            .iter()
            .filter(|op| {
                matches!(op, Operator::Call { function_index } if *function_index == arrow_header)
            })
            .count(),
        1,
        "the outlined source function allocator delegates non-prototype protocols to native_function_allocate"
    );

    // Both source constructors and arrows now allocate through the generalized
    // `main_function_allocate` helper in R. Resolve R's export and P's import
    // separately, since they use different function ordinals.
    let mut exported_name = None;
    for payload in (|mut p: wasmparser::Parser| {
        p.set_features(crate::runtime_identity::required_wasm_features());
        p
    })(Parser::new(0))
    .parse_all(runtime.bytes())
    {
        if let Payload::ExportSection(exports) = payload.unwrap() {
            for export in exports {
                let export = export.unwrap();
                if export.kind == wasmparser::ExternalKind::Func && export.index == allocator {
                    assert!(exported_name.replace(export.name).is_none());
                }
            }
        }
    }
    let exported_name = exported_name.expect("R exports the allocation helper");
    let mut imported_functions = 0;
    let mut program_allocator = None;
    let mut source_calls = Vec::new();
    for payload in (|mut p: wasmparser::Parser| {
        p.set_features(crate::runtime_identity::required_wasm_features());
        p
    })(Parser::new(0))
    .parse_all(&artifact.bytes)
    {
        match payload.unwrap() {
            Payload::ImportSection(imports) => {
                for import in imports.into_imports() {
                    let import = import.unwrap();
                    if matches!(
                        import.ty,
                        wasmparser::TypeRef::Func(_) | wasmparser::TypeRef::FuncExact(_)
                    ) {
                        if import.module == crate::RUNTIME_IMPORT_NAMESPACE
                            && import.name == exported_name
                        {
                            assert!(program_allocator.replace(imported_functions).is_none());
                        }
                        imported_functions += 1;
                    }
                }
            }
            Payload::CodeSectionEntry(body) => {
                for op in body.get_operators_reader().unwrap() {
                    if let Operator::Call { function_index } = op.unwrap() {
                        source_calls.push(function_index);
                    }
                }
            }
            _ => {}
        }
    }
    let import = program_allocator.expect("P imports the allocation helper");
    assert!(
        source_calls
            .iter()
            .filter(|&&callee| callee == import)
            .count()
            >= 2,
        "P uses {exported_name} for both the source constructor and the arrow function"
    );
    expect_valid_module(&artifact, 0);
}

#[test]
fn inline_compact_reads_and_stores_use_ordinary_header_slots_and_packed_value_table() {
    let artifact = emit_script("var record={left:1,right:2}; record.left=3; Object.getOwnPropertyDescriptor(record,'right');").unwrap();
    let runtime = artifact.runtime().unwrap();
    let registered = RuntimeModuleTypes::register(crate::runtime_artifact::ModuleKind::Runtime(
        crate::RuntimeSourceCompilationProfile::Portable,
    ))
    .finalize_globals(GlobalLedger::new(), false, 0);
    let schema = registered.globals().schema();
    let ordinary = type_index::<OrdinaryObject>(schema);
    let packed_values = type_index::<PackedValueTable>(schema);
    let inline_shape = GcSnapshotField::ObjectInlineShape.index();
    let inline_slots = [
        GcSnapshotField::ObjectSlot0.index(),
        GcSnapshotField::ObjectSlot1.index(),
        GcSnapshotField::ObjectSlot2.index(),
        GcSnapshotField::ObjectSlot3.index(),
    ];
    let names = function_names_in_bytes(runtime.bytes());
    let helper = |wanted| {
        let index = names
            .iter()
            .find_map(|(index, actual)| (actual == wanted).then_some(*index))
            .expect("actual registered inline path");
        named_body(runtime.bytes(), index)
    };
    let store = helper("helper::compact_data_store");
    let shape_check = store
        .iter()
        .position(|op| {
            matches!(
                op,
                Operator::StructGet { struct_type_index, field_index }
                    if *struct_type_index == ordinary && *field_index == inline_shape
            )
        })
        .expect("compact_data_store checks OrdinaryObject.INLINE_SHAPE before slot dispatch");
    let mut written_locals = Vec::new();
    for field in inline_slots {
        let writes = store
            .iter()
            .enumerate()
            .filter_map(|(position, op)| {
                matches!(
                    op,
                    Operator::StructSet { struct_type_index, field_index }
                        if *struct_type_index == ordinary && *field_index == field
                )
                .then_some(position)
            })
            .collect::<Vec<_>>();
        assert_eq!(
            writes.len(),
            1,
            "each inline slot has one complete packed eqref write"
        );
        assert!(
            writes[0] > shape_check,
            "inline slot write follows the INLINE_SHAPE dispatch"
        );
        // Each inline slot is overwritten with the single packed eqref value,
        // so overwriting an object slot with a scalar retires the old edge.
        let Operator::LocalGet { local_index } = store[writes[0] - 1] else {
            panic!("inline slot {field} must write the packed eqref local");
        };
        written_locals.push(local_index);
    }
    assert!(
        written_locals.windows(2).all(|pair| pair[0] == pair[1]),
        "all four inline slot arms write the same packed eqref payload local"
    );
    assert!(
        store.iter().any(|op| matches!(
            op,
            Operator::ArraySet { array_type_index } if *array_type_index == packed_values
        )),
        "out-of-line arm writes through ArrayCompactDataStorage.VALUES"
    );

    let descriptor = helper("helper::ordinary_own_descriptor");
    let desc_shape_check = descriptor
        .iter()
        .position(|op| {
            matches!(
                op,
                Operator::StructGet { struct_type_index, field_index }
                    if *struct_type_index == ordinary && *field_index == inline_shape
            )
        })
        .expect("ordinary_own_descriptor inspects OrdinaryObject.INLINE_SHAPE");
    for field in inline_slots {
        assert!(
            descriptor[desc_shape_check..].iter().any(|op| matches!(
                op,
                Operator::StructGet { struct_type_index, field_index }
                    if *struct_type_index == ordinary && *field_index == field
            )),
            "ordinary_own_descriptor reads inline slot {field} after checking INLINE_SHAPE"
        );
    }
    assert!(
        descriptor[desc_shape_check..].iter().any(|op| matches!(
            op,
            Operator::ArrayGet { array_type_index } if *array_type_index == packed_values
        )),
        "ordinary_own_descriptor reads out-of-line values from PackedValueTable"
    );
    expect_valid_module(&artifact, 0);
}

#[test]
fn compact_allocator_selects_inline_for_up_to_four_keys_without_backing_arrays() {
    let artifact = emit_script("({left:1,right:2});").unwrap();
    let runtime = artifact.runtime().unwrap();
    let registered = RuntimeModuleTypes::register(crate::runtime_artifact::ModuleKind::Runtime(
        crate::RuntimeSourceCompilationProfile::Portable,
    ))
    .finalize_globals(GlobalLedger::new(), false, 0);
    let schema = registered.globals().schema();
    let allocate = function_names_in_bytes(runtime.bytes())
        .iter()
        .find_map(|(index, name)| (name == "helper::compact_literal_allocate").then_some(*index))
        .unwrap();
    let body = named_body(runtime.bytes(), allocate);
    let (start, length_local, limit) = body
        .windows(4)
        .enumerate()
        .find_map(|(start, ops)| match ops {
            [Operator::LocalGet { local_index }, Operator::I32Const { value: limit }, Operator::I32LeU, Operator::If { .. }] => {
                Some((start, *local_index, *limit as u32))
            }
            _ => None,
        })
        .expect("actual allocator selects inline storage for <= 4 keys");
    let length_assignment = body[..start]
        .iter()
        .rposition(
            |op| matches!(op, Operator::LocalSet { local_index } if *local_index == length_local),
        )
        .unwrap();
    assert!(
        matches!(body[length_assignment - 1], Operator::ArrayLen),
        "selector uses the actual shape's key extent"
    );
    for length in (0u32..=16).chain([u32::MAX]) {
        assert_eq!(
            length <= limit,
            (0..=4).contains(&length),
            "emitted predicate for length {length}"
        );
    }
    // Follow structured control rather than comparing instruction offsets or
    // physical local numbers. Inspect both actual allocation branches.
    let mut depth = 0;
    let mut otherwise = None;
    let mut end = None;
    for (position, op) in body.iter().enumerate().skip(start + 4) {
        match op {
            Operator::Block { .. } | Operator::Loop { .. } | Operator::If { .. } => depth += 1,
            Operator::Else if depth == 0 => otherwise = Some(position),
            Operator::End if depth == 0 => {
                end = Some(position);
                break;
            }
            Operator::End => depth -= 1,
            _ => {}
        }
    }
    let otherwise = otherwise.unwrap();
    let inline = &body[start + 4..otherwise];
    let array = &body[otherwise + 1..end.unwrap()];
    let allocations = |ops: &[Operator<'_>]| {
        ops.iter()
            .filter_map(|op| match op {
                Operator::StructNew { struct_type_index } => Some(*struct_type_index),
                _ => None,
            })
            .collect::<Vec<_>>()
    };
    assert_eq!(
        allocations(inline),
        [type_index::<OrdinaryObject>(schema)],
        "0..=4 keys allocate a single inline-compact OrdinaryObject"
    );
    assert_eq!(
        allocations(array),
        [
            type_index::<ArrayCompactDataStorage>(schema),
            type_index::<OrdinaryObject>(schema),
        ],
        ">4 keys allocate ArrayCompactDataStorage plus its owning OrdinaryObject"
    );
    assert!(
        !inline.iter().any(|op| matches!(
            op,
            Operator::ArrayNew { .. }
                | Operator::ArrayNewDefault { .. }
                | Operator::ArrayNewFixed { .. }
        )),
        "inline objects allocate no backing arrays"
    );
    assert_eq!(
        array
            .iter()
            .filter(|op| matches!(
                op,
                Operator::ArrayNew { array_type_index }
                    if *array_type_index == type_index::<PackedValueTable>(schema)
            ))
            .count(),
        1,
        ">4 keys allocate one PackedValueTable"
    );
    expect_valid_module(&artifact, 0);
}
