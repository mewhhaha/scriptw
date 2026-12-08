//! A global getter may run at a source read, including `typeof`, but never while
//! proving a builtin fact ahead of the source operations it guards.
use crate::{
    property_read_plans::{concrete_reference_type, Module},
    scalar_masked_rows::assert_linked_core_types,
};
use scriptw_aot_wasm::{
    emit_with_rooted_snapshot, GcSnapshotField, GcSnapshotLayout, PromiseRejectionPolicy,
};
use scriptw_front::{parse, ParseOptions};
use scriptw_ir::lower;
use wasmparser::{CompositeInnerType, Operator, Validator, WasmFeatures};

#[test]
fn direct_reads_dispatch_the_live_getter_before_refill_and_entry_guards_stay_pure() {
    let source = r#"
        function value() { return Map; }
        function kind() { return typeof Map; }
        function dynamicValue() { return globalAccessorProbe; }
        function guarded() { return Math.imul(2, 3) + 1; }
    "#;
    let artifact = std::thread::Builder::new()
        .stack_size(64 * 1024 * 1024)
        .spawn(move || {
            let ir = lower(&parse(source, ParseOptions::script()).unwrap());
            emit_with_rooted_snapshot(
                &ir,
                PromiseRejectionPolicy::Ignore,
                &scriptw_intl::IntlCompilationProfile::Minimal,
            )
            .unwrap()
        })
        .unwrap()
        .join()
        .unwrap();
    let runtime_bytes = artifact.runtime().unwrap().bytes();
    Validator::new_with_features(WasmFeatures::all())
        .validate_all(&artifact.bytes)
        .unwrap();
    assert_linked_core_types(&artifact.bytes, runtime_bytes);
    let runtime = Module::read(runtime_bytes, false);
    let program = Module::read(&artifact.bytes, true);
    let (record, _) = runtime.named("helper::global_read_record");
    let refill = crate::linked_bodies::module_bodies(runtime_bytes)
        .into_iter()
        .find(|body| body.index == record)
        .unwrap();
    let refill_body = refill.operators();
    let signature = runtime.function_type(record);
    let environment = concrete_reference_type(signature.params()[1]);
    let record_type = concrete_reference_type(signature.results()[0]);
    let fields = |ty: u32| match &runtime.types[ty as usize].composite_type.inner {
        CompositeInnerType::Struct(layout) => &layout.fields,
        _ => panic!("a global read record and its environment are GC structs"),
    };
    // ABI 116 appends the proven declarative name table to the own-property record.
    let names = concrete_reference_type(fields(record_type)[4].element_type.unpack());
    let CompositeInnerType::Array(table) = &runtime.types[names as usize].composite_type.inner
    else {
        panic!("the record captures a table of named bindings");
    };
    let binding = concrete_reference_type(table.0.element_type.unpack());
    let before_object = refill_body
        .iter()
        .take_while(|op| {
            !matches!(op, Operator::StructGet {
        struct_type_index, field_index: 0
    } if *struct_type_index == environment)
        })
        .collect::<Vec<_>>();
    assert!(before_object.iter().any(
        |op| matches!(op, Operator::ArrayGet { array_type_index } if *array_type_index == names)
    ));
    // A present binding shadows the object even if the binding's value is uninitialized.
    for field in [0, 3] {
        assert!(
            before_object.iter().any(
                |op| matches!(op, Operator::StructGet { struct_type_index, field_index }
            if *struct_type_index == binding && *field_index == field)
            ),
            "refill checks the declarative binding's name and presence before lookup"
        );
    }
    assert!(
        !before_object.iter().any(
            |op| matches!(op, Operator::StructGet { struct_type_index, field_index: 1 }
        if *struct_type_index == binding)
        ),
        "refill does not consult the binding's cell or its initialization state"
    );

    let record = program.imported_runtime_function(&runtime, record);
    let refills = |op: &Operator<'_>| matches!(op, Operator::Call { function_index } if *function_index == record);
    let descriptor = runtime.witness_type(GcSnapshotLayout::Descriptor);
    let reads_getter = |op: &Operator<'_>| {
        matches!(op, Operator::StructGet { struct_type_index, field_index }
        if *struct_type_index == descriptor && *field_index == GcSnapshotField::DescriptorGet.index())
    };
    let (getter_helper_index, _) = runtime.named("helper::global_getter_or_miss");
    let getter_helper = crate::linked_bodies::module_bodies(runtime_bytes)
        .into_iter()
        .find(|body| body.index == getter_helper_index)
        .unwrap();
    let getter_helper_body = getter_helper.operators();
    assert!(
        getter_helper_body.iter().any(reads_getter),
        "outlined global_getter_or_miss reads the descriptor getter"
    );
    let entry_parameters = getter_helper_body
        .iter()
        .filter_map(|op| match op {
            Operator::CallRef { type_index } => {
                let CompositeInnerType::Func(signature) =
                    &runtime.types[*type_index as usize].composite_type.inner
                else {
                    panic!("getter dispatch calls a typed function reference");
                };
                Some((signature.params().len(), signature.params()[3]))
            }
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(
        entry_parameters,
        [
            (7, wasmparser::ValType::Ref(wasmparser::RefType::EQREF)),
            (7, wasmparser::ValType::I64),
        ],
        "outlined global_getter_or_miss tries the two-lane local entry before the argument-vector entry"
    );
    let (miss_helper_index, _) = runtime.named("helper::global_read_site_miss");
    let miss_helper = crate::linked_bodies::module_bodies(runtime_bytes)
        .into_iter()
        .find(|body| body.index == miss_helper_index)
        .unwrap();
    let miss_helper_body = miss_helper.operators();
    let miss_getter = miss_helper_body
        .iter()
        .position(|op| matches!(op, Operator::Call { function_index } if *function_index == getter_helper_index))
        .expect("outlined global_read_site_miss dispatches live getters through global_getter_or_miss");
    assert!(
        miss_helper_body[..miss_getter].windows(4).any(|ops| matches!(ops,
            [Operator::StructGet { struct_type_index: cached, field_index: 4 },
             Operator::LocalGet { .. },
             Operator::StructGet { struct_type_index: current, field_index: 1 },
             Operator::RefEq] if *cached == record_type && *current == environment)),
        "outlined global_read_site_miss checks the current declarative table against the proven one before invoking a getter"
    );
    let (record_runtime_index, _) = runtime.named("helper::global_read_record");
    assert!(
        miss_helper_body[miss_getter..].iter().any(|op| {
            matches!(op, Operator::Call { function_index } if *function_index == record_runtime_index)
        }),
        "outlined global_read_site_miss dispatches the live getter before record refill"
    );

    let miss_import = program.imported_runtime_function(&runtime, miss_helper_index);
    let calls_miss_helper = |op: &Operator<'_>| {
        matches!(op, Operator::Call { function_index } if *function_index == miss_import)
    };
    for name in ["js::value#", "js::kind#", "js::dynamicValue#"] {
        let (_, body) = program.named(name);
        let miss = body.iter().position(calls_miss_helper).expect(name);
        assert!(body[..miss].windows(4).any(|ops| matches!(ops,
            [Operator::StructGet { struct_type_index: cached, field_index: 4 },
             Operator::LocalGet { .. },
             Operator::StructGet { struct_type_index: current, field_index: 1 },
             Operator::RefEq] if *cached == record_type && *current == environment)),
            "{name} checks the current declarative table against the proven one on the inline fast path before branching to global_read_site_miss");
    }

    let (_, body) = program.named("js::guarded#");
    let fallback = artifact
        .function_sizes
        .iter()
        .find(|body| {
            body.name.starts_with("js::guarded#") && body.name.ends_with("$builtin-fallback")
        })
        .expect("guarded source function has a proof-free partner")
        .wasm_index;
    let fallback_call = body
        .iter()
        .position(|op| matches!(op, Operator::ReturnCall { function_index } if *function_index == fallback))
        .expect("the guarded body transfers to its unproven partner on a miss");
    let guard = &body[..fallback_call];
    assert!(
        guard.iter().any(refills),
        "the guard checks a global read site"
    );
    assert!(
        !guard.iter().any(reads_getter)
            && !guard.iter().any(calls_miss_helper)
            && !guard
                .iter()
                .any(|op| matches!(op, Operator::CallRef { .. })),
        "an entry guard can inspect a data descriptor before source evaluation"
    );
}
