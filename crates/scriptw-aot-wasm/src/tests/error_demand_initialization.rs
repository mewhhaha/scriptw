//! Physical canonical Error demand ownership and the shared R/P ABI.
use super::*;
use crate::functions::NonArrayRealmIntrinsicSlot as Slot;
use crate::gc_types::{
    DeferredErrorConstructor, FinalizedRuntimeModule, GcHeapType, GcNullability, GcSnapshotField,
    GlobalLedger, IntrinsicTable, NonNullable, PropertyValue, RealmRecord, RealmRecordSchema,
    RuntimeModuleTypes, RuntimeSchema,
};
use crate::heap::ErrorInitializationState;

const ERROR_SLOTS: [Slot; 20] = [
    Slot::ErrorPrototype,
    Slot::EvalErrorPrototype,
    Slot::AggregateErrorPrototype,
    Slot::SuppressedErrorPrototype,
    Slot::RangeErrorPrototype,
    Slot::SyntaxErrorPrototype,
    Slot::TypeErrorPrototype,
    Slot::URIErrorPrototype,
    Slot::ReferenceErrorPrototype,
    Slot::ErrorConstructor,
    Slot::EvalErrorConstructor,
    Slot::AggregateErrorConstructor,
    Slot::SuppressedErrorConstructor,
    Slot::RangeErrorConstructor,
    Slot::SyntaxErrorConstructor,
    Slot::TypeErrorConstructor,
    Slot::URIErrorConstructor,
    Slot::ReferenceErrorConstructor,
    Slot::DOMExceptionPrototype,
    Slot::DOMExceptionConstructor,
];

pub(super) fn type_index<T: GcHeapType>(schema: &RuntimeSchema) -> u32 {
    let wasm_encoder::HeapType::Concrete(index) = schema
        .reference_type::<T>(GcNullability::NonNullable)
        .heap_type
    else {
        panic!("registered GC type has a concrete index");
    };
    index
}

pub(super) fn reference(index: u32, nullable: bool) -> wasmparser::ValType {
    wasmparser::ValType::Ref(
        wasmparser::RefType::new(
            nullable,
            wasmparser::HeapType::Concrete(wasmparser::UnpackedIndex::Module(index)),
        )
        .unwrap(),
    )
}

pub(super) fn body(bytes: &[u8], target: u32) -> Vec<Operator<'_>> {
    let mut index = imported_function_count_in_bytes(bytes);
    for payload in (|mut p: wasmparser::Parser| {
        p.set_features(crate::runtime_identity::required_wasm_features());
        p
    })(Parser::new(0))
    .parse_all(bytes)
    {
        if let Payload::CodeSectionEntry(body) = payload.unwrap() {
            if index == target {
                return crate::tests::emitted_operators(&body);
            }
            index += 1;
        }
    }
    panic!("named R helper has a physical body");
}

pub(super) fn inventory(bytes: &[u8]) -> (Vec<wasmparser::SubType>, Vec<u32>, BTreeSet<u32>) {
    let (mut types, mut declarations, mut exports) = (Vec::new(), Vec::new(), BTreeSet::new());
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
    (types, declarations, exports)
}

pub(super) fn named(names: &BTreeMap<u32, String>, requested: &str) -> u32 {
    let found: Vec<_> = names
        .iter()
        .filter_map(|(&index, name)| (name == requested).then_some(index))
        .collect();
    assert_eq!(found.len(), 1, "one actual R body for {requested}");
    found[0]
}

pub(super) fn encode_realm_probe(
    runtime: &FinalizedRuntimeModule,
    function: crate::code_sink::Function,
) -> Vec<u8> {
    let mut functions = wasm_encoder::FunctionSection::new();
    functions.function(crate::runtime_helpers::RuntimeHelperId::RealmEnsureErrors.type_index());
    let mut code = wasm_encoder::CodeSection::new();
    code.function(&function.into_body());
    let mut module = wasm_encoder::Module::new();
    module.section(runtime.types());
    module.section(&functions);
    module.section(&code);
    let bytes = module.finish();
    Validator::new_with_features(WasmFeatures::all())
        .validate_all(&bytes)
        .expect(
            "test-local (RealmRecord) -> void probe validates with its actual registered types",
        );
    bytes
}

fn error_state_field(runtime: &FinalizedRuntimeModule) -> u32 {
    let schema = runtime.globals().schema();
    // Ask the typed field reader to encode its actual declaration. Appending
    // another demand family to RealmRecord must not retarget this proof.
    let mut function = crate::code_sink::Function::with_parameters(
        crate::code_sink::LocalDeclarations::from_types([]),
        vec![wasm_encoder::ValType::Ref(
            schema.reference_type::<RealmRecord>(GcNullability::NonNullable),
        )],
    );
    let realm = schema.parameter_gc::<RealmRecord, NonNullable>(0, &mut function);
    let state = schema.reserve_i32_local(&mut function);
    schema
        .field(RealmRecordSchema::ERROR_STATE)
        .read(&realm, schema, &mut function)
        .store(state, &mut function);
    realm.clear(&mut function);
    schema.release_i32_local(state, &mut function);
    function.instruction(&wasm_encoder::Instruction::End);
    let bytes = encode_realm_probe(runtime, function);
    let reads: Vec<_> = body(&bytes, 0)
        .into_iter()
        .filter_map(|op| match op {
            Operator::StructGet {
                struct_type_index,
                field_index,
            } if struct_type_index == type_index::<RealmRecord>(schema) => Some(field_index),
            _ => None,
        })
        .collect();
    assert_eq!(reads.len(), 1, "one test-local typed ERROR_STATE read");
    reads[0]
}

#[test]
fn canonical_runtime_defers_the_complete_error_graph_with_a_void_realm_abi() {
    let artifact = emit_script("this;").unwrap();
    expect_valid_module(&artifact, 0);
    let bytes = artifact.runtime().unwrap().bytes();
    let names = function_names_in_bytes(bytes);
    let ensure_index = named(&names, "helper::realm_ensure_errors");
    let initial = body(bytes, named(&names, "helper::realm_initialize_intrinsics"));
    let ensure = body(bytes, ensure_index);
    let resolve = body(bytes, named(&names, "helper::property_value_resolve"));
    let calls =
        |ops: &[Operator<'_>], target| {
            ops.iter().filter(|op|
        matches!(op, Operator::Call { function_index } if *function_index == target)).count()
        };
    assert_eq!(
        calls(&initial, ensure_index),
        0,
        "bootstrap cannot force Errors"
    );
    assert_eq!(
        calls(&ensure, ensure_index),
        0,
        "Building reads use their private capability"
    );
    assert_eq!(
        calls(&resolve, ensure_index),
        10,
        "one gated branch for each closed public constructor recipe"
    );
    for identity in crate::heap::ErrorIntrinsicConstructor::ALL {
        let entry = named(
            &names,
            &format!("builtin::{}", identity.builtin().debug_name()),
        );
        let references = |ops: &[Operator<'_>]| {
            ops.iter().filter(|op|
                matches!(op, Operator::RefFunc { function_index } if *function_index == entry)).count()
        };
        assert_eq!(
            references(&initial),
            0,
            "startup cannot allocate {}",
            identity.name()
        );
        assert_eq!(
            references(&ensure),
            1,
            "one canonical {} constructor",
            identity.name()
        );
    }
    for (helper, expected) in [
        ("helper::native_constructor_header_allocate", 9),
        // The nine Error constructors and DOMException's layout constructor.
        ("helper::intrinsic_constructor_allocate", 10),
        ("helper::intrinsic_accessor_allocate", 2),
    ] {
        assert_eq!(
            calls(&ensure, named(&names, helper)),
            expected,
            "complete Error allocation family: {helper}"
        );
    }
    let batched = named(&names, "helper::deferred_intrinsic_install_run");
    let rows: usize = ensure
        .windows(3)
        .filter_map(|ops| match ops {
            [
                Operator::I32Const { .. },
                Operator::I32Const { value: count },
                Operator::Call { function_index },
            ] if *function_index == batched => Some(*count as usize),
            _ => None,
        })
        .sum();
    assert_eq!(
        rows + calls(&ensure, named(&names, "helper::deferred_intrinsic_install")),
        2,
        "all original Error method recipes belong to the demand owner"
    );
    let registered = RuntimeModuleTypes::register(crate::runtime_artifact::ModuleKind::Runtime(
        crate::RuntimeSourceCompilationProfile::Portable,
    ))
    .finalize_globals(GlobalLedger::new(), false, 0);
    let schema = registered.globals().schema();
    let realm_index = type_index::<RealmRecord>(schema);
    let (types, declarations, exports) = inventory(bytes);
    let state_field = error_state_field(&registered);
    assert!(exports.contains(&ensure_index));
    let wasmparser::CompositeInnerType::Func(signature) = &types
        [declarations[ensure_index as usize] as usize]
        .composite_type
        .inner
    else {
        panic!("Error ensure has a registered function signature");
    };
    assert_eq!(signature.params(), [reference(realm_index, false)]);
    assert!(
        signature.results().is_empty(),
        "canonical slots retain the complete graph without an extra namespace root"
    );
    for module in [bytes, artifact.bytes.as_slice()] {
        let (types, _, _) = inventory(module);
        let recipe_index = type_index::<DeferredErrorConstructor>(schema);
        let wasmparser::CompositeInnerType::Struct(recipe) =
            &types[recipe_index as usize].composite_type.inner
        else {
            panic!("public constructor recipe is an actual GC struct");
        };
        assert_eq!(
            recipe
                .fields
                .iter()
                .map(|field| (field.element_type, field.mutable))
                .collect::<Vec<_>>(),
            [
                (
                    wasmparser::StorageType::Val(reference(realm_index, false)),
                    false
                ),
                (
                    wasmparser::StorageType::Val(wasmparser::ValType::I32),
                    false
                ),
            ]
        );
        assert_eq!(
            types[recipe_index as usize].supertype_idx.unwrap().unpack(),
            wasmparser::UnpackedIndex::Module(type_index::<PropertyValue>(schema))
        );
        let wasmparser::CompositeInnerType::Struct(realm) =
            &types[realm_index as usize].composite_type.inner
        else {
            panic!("actual Realm GC struct");
        };
        assert_eq!(
            (
                realm.fields[state_field as usize].element_type,
                realm.fields[state_field as usize].mutable
            ),
            (wasmparser::StorageType::Val(wasmparser::ValType::I32), true)
        );
    }
    let state_reads: Vec<_> = initial
        .iter()
        .filter(|op| {
            matches!(op,
        Operator::StructGet { struct_type_index, field_index }
            if *struct_type_index == realm_index && *field_index == state_field)
        })
        .collect();
    assert!(
        state_reads.is_empty(),
        "bootstrap never probes or forces Error state"
    );
    let writes: Vec<_> = ensure
        .windows(2)
        .enumerate()
        .filter_map(|(index, ops)| match ops {
            [Operator::I32Const { value }, Operator::StructSet {
                struct_type_index,
                field_index,
            }] if *struct_type_index == realm_index && *field_index == state_field => {
                Some((index + 1, *value))
            }
            _ => None,
        })
        .collect();
    assert_eq!(
        writes.iter().map(|(_, value)| *value).collect::<Vec<_>>(),
        [
            ErrorInitializationState::Building.word() as i32,
            ErrorInitializationState::Ready.word() as i32,
        ]
    );
    let building = writes[0].0;
    let ready = writes[1].0;
    assert!(ensure[..building].windows(6).any(|ops| matches!(ops,
        [Operator::LocalGet { .. }, Operator::I32Const { value }, Operator::I32Ne,
         Operator::If { .. }, Operator::Unreachable, Operator::End]
            if *value == ErrorInitializationState::Dormant.word() as i32)));
    let ready_return = ensure[..building]
        .iter()
        .position(|op| matches!(op, Operator::Return))
        .unwrap();
    assert!(ensure[..ready_return].windows(4).any(|ops| matches!(ops,
        [Operator::LocalGet { .. }, Operator::I32Const { value }, Operator::I32Eq, Operator::If { .. }]
            if *value == ErrorInitializationState::Ready.word() as i32)));
    assert!(!ensure[..building].iter().any(|op| matches!(
        op,
        Operator::StructNew { .. }
            | Operator::ArrayNew { .. }
            | Operator::ArrayNewFixed { .. }
            | Operator::ArrayNewDefault { .. }
    )));
    let table_index = type_index::<IntrinsicTable>(schema);
    let error_slots: BTreeSet<_> = ERROR_SLOTS.into_iter().map(Slot::gc_index).collect();
    let mut initial_constants = BTreeMap::new();
    for (index, op) in initial.iter().enumerate() {
        if let Operator::LocalSet { local_index } | Operator::LocalTee { local_index } = op {
            initial_constants.insert(*local_index, None);
            if let Some(Operator::I32Const { value }) = index.checked_sub(1).map(|i| &initial[i]) {
                initial_constants.insert(*local_index, Some(*value as u32));
            }
        }
        if matches!(op, Operator::ArraySet { array_type_index } if *array_type_index == table_index)
        {
            let slot = crate::tests::i32_operand(&initial[index - 3], &initial_constants)
                .expect("actual intrinsic write names its slot");
            assert!(
                !error_slots.contains(&slot),
                "startup must leave every Error canonical slot unmaterialized"
            );
        }
    }
    assert!(
        !ensure
            .iter()
            .any(|op| matches!(op, Operator::CallRef { .. } | Operator::CallIndirect { .. })),
        "Building cannot execute a JavaScript callable"
    );
    let mut constants = BTreeMap::new();
    let mut slots = BTreeMap::new();
    for (index, op) in ensure.iter().enumerate() {
        if let Operator::LocalSet { local_index } | Operator::LocalTee { local_index } = op {
            constants.insert(*local_index, None);
            if let Some(Operator::I32Const { value }) = index.checked_sub(1).map(|i| &ensure[i]) {
                constants.insert(*local_index, Some(*value as u32));
            }
        }
        if matches!(op, Operator::ArraySet { array_type_index } if *array_type_index == table_index)
        {
            let slot = crate::tests::i32_operand(&ensure[index - 3], &constants)
                .expect("actual intrinsic write names its slot");
            assert!(
                building < index && index < ready,
                "complete the graph before Ready"
            );
            *slots.entry(slot).or_insert(0) += 1;
        }
    }
    assert_eq!(
        slots,
        ERROR_SLOTS
            .into_iter()
            .map(|slot| (slot.gc_index(), 1))
            .collect(),
        "all 20 canonical slots published exactly once"
    );
}

#[test]
fn physical_canonical_error_reads_ensure_the_same_realm_before_table_access() {
    let artifact = emit_script("new TypeError('x'); new AggregateError([]);").unwrap();
    expect_valid_module(&artifact, 0);
    let runtime = artifact.runtime().unwrap().bytes();
    let names = function_names_in_bytes(runtime);
    let ensure = named(&names, "helper::realm_ensure_errors");
    let registered = RuntimeModuleTypes::register(crate::runtime_artifact::ModuleKind::Runtime(
        crate::RuntimeSourceCompilationProfile::Portable,
    ))
    .finalize_globals(GlobalLedger::new(), false, 0);
    let schema = registered.globals().schema();
    let table = type_index::<IntrinsicTable>(schema);
    let realm = type_index::<RealmRecord>(schema);
    let field = GcSnapshotField::RealmIntrinsics.index();
    let slots: BTreeSet<_> = ERROR_SLOTS.into_iter().map(Slot::gc_index).collect();
    let export = (|mut p: wasmparser::Parser| {
        p.set_features(crate::runtime_identity::required_wasm_features());
        p
    })(Parser::new(0))
    .parse_all(runtime)
    .find_map(|payload| {
        if let Payload::ExportSection(entries) = payload.unwrap() {
            return entries
                .into_iter()
                .map(Result::unwrap)
                .find(|entry| entry.kind == wasmparser::ExternalKind::Func && entry.index == ensure)
                .map(|entry| entry.name);
        }
        None
    })
    .unwrap();
    let mut program_ensure = None;
    let mut import = 0;
    for payload in (|mut p: wasmparser::Parser| {
        p.set_features(crate::runtime_identity::required_wasm_features());
        p
    })(Parser::new(0))
    .parse_all(&artifact.bytes)
    {
        if let Payload::ImportSection(entries) = payload.unwrap() {
            for entry in entries.into_imports() {
                let entry = entry.unwrap();
                if matches!(
                    entry.ty,
                    wasmparser::TypeRef::Func(_) | wasmparser::TypeRef::FuncExact(_)
                ) {
                    if entry.module == crate::RUNTIME_IMPORT_NAMESPACE && entry.name == export {
                        program_ensure = Some(import);
                    }
                    import += 1;
                }
            }
        }
    }
    let mut checked = 0;
    for (bytes, guarded, builder) in [
        (runtime, Some(ensure), Some(ensure)),
        (artifact.bytes.as_slice(), program_ensure, None),
    ] {
        let mut function = imported_function_count_in_bytes(bytes);
        for payload in (|mut p: wasmparser::Parser| {
            p.set_features(crate::runtime_identity::required_wasm_features());
            p
        })(Parser::new(0))
        .parse_all(bytes)
        {
            let Payload::CodeSectionEntry(body) = payload.unwrap() else {
                continue;
            };
            let index = function;
            function += 1;
            if Some(index) == builder {
                continue;
            }
            let ops: Vec<_> = crate::tests::emitted_operators(&body);
            let mut constants = BTreeMap::new();
            for (position, op) in ops.iter().enumerate() {
                if let Operator::LocalSet { local_index } | Operator::LocalTee { local_index } = op
                {
                    constants.insert(*local_index, None);
                    if let Some(Operator::I32Const { value }) =
                        position.checked_sub(1).map(|i| &ops[i])
                    {
                        constants.insert(*local_index, Some(*value as u32));
                    }
                }
                if !matches!(op, Operator::ArrayGet { array_type_index } if *array_type_index == table)
                {
                    continue;
                }
                // A dynamic slot (a layout row operand) names no fixed slot.
                if !crate::tests::i32_operand(&ops[position - 1], &constants)
                    .is_some_and(|slot| slots.contains(&slot))
                {
                    continue;
                }
                let guard = guarded.expect("a canonical Error read must import its ensure owner");
                let call = ops[..position]
                    .iter()
                    .rposition(|op| {
                        matches!(op,
                    Operator::Call { function_index } if *function_index == guard)
                    })
                    .expect("Error read crosses ensure");
                assert!(
                    position - call <= 20,
                    "guard belongs to this exact table read"
                );
                assert!(
                    !ops[call + 1..position].iter().any(|op| matches!(
                        op,
                        Operator::Block { .. }
                            | Operator::Loop { .. }
                            | Operator::If { .. }
                            | Operator::Else
                            | Operator::End
                            | Operator::Br { .. }
                            | Operator::BrIf { .. }
                            | Operator::BrTable { .. }
                            | Operator::Return
                            | Operator::Call { .. }
                            | Operator::CallRef { .. }
                            | Operator::CallIndirect { .. }
                    )),
                    "the ensure call dominates the raw read on one straight-line path"
                );
                let projection = ops[call + 1..position].iter().position(|op| matches!(op,
                    Operator::StructGet { struct_type_index, field_index } if *struct_type_index == realm && *field_index == field))
                    .map(|offset| call + 1 + offset).expect("read the ensured Realm's table");
                // A call in a counted scope is bracketed by the native
                // recursion count (`Function::open_counted_calls`); the
                // argument precedes that bracket.
                let arguments_end = match &ops[call.saturating_sub(4)..call] {
                    [Operator::GlobalGet { global_index: get }, Operator::I32Const { value: 1 }, Operator::I32Add, Operator::GlobalSet { global_index: set }]
                        if get == set =>
                    {
                        call - 4
                    }
                    _ => call,
                };
                // A Realm held in a `(ref RealmRecord)` local or parameter
                // needs no refinement; a pooled nullable holder's does.
                let ensured_realm = match &ops[arguments_end - 2..arguments_end] {
                    [Operator::LocalGet { local_index }, Operator::RefAsNonNull]
                    | [_, Operator::LocalGet { local_index }] => *local_index,
                    _ => panic!("ensure receives its actual defining Realm"),
                };
                let ensured_realm = &ensured_realm;
                // The field read itself traps on null; no separate
                // ref.as_non_null precedes it.
                let [Operator::LocalGet {
                    local_index: read_realm,
                }] = &ops[projection - 1..projection]
                else {
                    panic!("table projection receives its actual defining Realm");
                };
                assert_eq!(
                    ensured_realm, read_realm,
                    "another Realm's ensure cannot authorize this read"
                );
                checked += 1;
            }
        }
    }
    assert!(
        checked > 0,
        "inspect actual canonical readers rather than a source-shaped guard"
    );
}
