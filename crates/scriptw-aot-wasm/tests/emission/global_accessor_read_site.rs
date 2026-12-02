//! A global getter may run at a source read, including `typeof`, but never while
//! proving a builtin fact ahead of the source operations it guards.
use crate::{property_read_plans::Module, scalar_masked_rows::assert_linked_core_types};
use scriptw_aot_wasm::{
    emit_with_rooted_snapshot, GcSnapshotField, GcSnapshotLayout, PromiseRejectionPolicy,
};
use scriptw_front::{parse, ParseOptions};
use scriptw_ir::lower;
use wasmparser::{Operator, Validator, WasmFeatures};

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
    let record = program.imported_runtime_function(&runtime, record);
    let refills = |op: &Operator<'_>| matches!(op, Operator::Call { function_index } if *function_index == record);
    let descriptor = runtime.witness_type(GcSnapshotLayout::Descriptor);
    let reads_getter = |op: &Operator<'_>| {
        matches!(op, Operator::StructGet { struct_type_index, field_index }
        if *struct_type_index == descriptor && *field_index == GcSnapshotField::DescriptorGet.index())
    };
    for name in ["js::value#", "js::kind#", "js::dynamicValue#"] {
        let (_, body) = program.named(name);
        let getter = body.iter().position(reads_getter).expect(name);
        let refill = body[getter..].iter().position(refills).expect(name);
        assert!(
            body[getter..getter + refill]
                .iter()
                .any(|op| matches!(op, Operator::CallRef { .. })),
            "{name} must call the descriptor's getter inline before the record miss path"
        );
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
            && !guard
                .iter()
                .any(|op| matches!(op, Operator::CallRef { .. })),
        "an entry guard can inspect a data descriptor before source evaluation"
    );
}
