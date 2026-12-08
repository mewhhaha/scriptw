//! Function header admission shares the live own-data decoder, not snapshots.
use crate::scalar_masked_rows::assert_linked_core_types;
use crate::{
    linked_bodies::module_bodies,
    property_read_plans::{calls, Module},
};
use scriptw_aot_wasm::{
    emit_with_rooted_snapshot, GcSnapshotField, GcSnapshotLayout, PromiseRejectionPolicy,
};
use scriptw_front::{parse, ParseOptions};
use scriptw_ir::lower;
use wasmparser::{HeapType, Operator, UnpackedIndex, Validator, WasmFeatures};

fn is_test(op: &Operator<'_>, ty: u32) -> bool {
    matches!(op, Operator::RefTestNonNull { hty: HeapType::Concrete(UnpackedIndex::Module(index)) } if *index == ty)
}

fn is_cast_branch(op: &Operator<'_>, ty: u32) -> bool {
    matches!(op, Operator::BrOnCast { to_ref_type, .. } | Operator::BrOnCastFail { to_ref_type, .. }
        if matches!(to_ref_type.heap_type(), HeapType::Concrete(index) if index.as_module_index() == Some(ty)))
}

/// A hit entry admits a callable by one cast test and projects its header
/// right after it, with no further guard, call or allocation.
fn assert_cast_function_header(body: &[Operator<'_>], function: u32) {
    let casts = (0..body.len())
        .filter(|&index| is_cast_branch(&body[index], function))
        .collect::<Vec<_>>();
    assert!(
        !casts.is_empty(),
        "a concrete FunctionObject header admission"
    );
    for start in casts {
        let projection = body[start..]
            .iter()
            .position(|op| matches!(op, Operator::StructGet { struct_type_index, field_index }
                if *struct_type_index == function && *field_index == GcSnapshotField::FunctionObject.index()))
            .map(|offset| start + offset)
            .expect("the proven callable projects its canonical header");
        assert!(
            !body[start + 1..projection].iter().any(|op| matches!(
                op,
                Operator::If { .. }
                    | Operator::Call { .. }
                    | Operator::CallRef { .. }
                    | Operator::RefTestNonNull { .. }
                    | Operator::BrOnCast { .. }
                    | Operator::StructGet { .. }
                    | Operator::StructNew { .. }
            )),
            "the proven callable projects its canonical header without another guard, call or snapshot"
        );
    }
}

fn assert_direct_function_header(body: &[Operator<'_>], function: u32, object: u32) {
    let mut arms = Vec::new();
    for start in 0..body.len().saturating_sub(1) {
        if let Operator::BrOnCast {
            relative_depth,
            to_ref_type,
            ..
        } = &body[start]
        {
            if !to_ref_type.is_nullable()
                && matches!(
                    to_ref_type.heap_type(),
                    HeapType::Concrete(index) if index.as_module_index() == Some(function)
                )
            {
                let mut depth: i32 = 0;
                let mut target_end = None;
                for (index, op) in body.iter().enumerate().skip(start + 1) {
                    match op {
                        Operator::Block { .. }
                        | Operator::Loop { .. }
                        | Operator::If { .. }
                        | Operator::TryTable { .. } => depth += 1,
                        Operator::End => {
                            if depth == -(*relative_depth as i32) {
                                target_end = Some(index);
                                break;
                            }
                            depth -= 1;
                        }
                        _ => {}
                    }
                }
                if let Some(end_idx) = target_end {
                    let arm_start = end_idx + 1;
                    let mut arm_depth = 0;
                    let arm_end = (arm_start..body.len())
                        .find(|&index| {
                            match &body[index] {
                                Operator::Block { .. }
                                | Operator::Loop { .. }
                                | Operator::If { .. }
                                | Operator::TryTable { .. } => arm_depth += 1,
                                Operator::Br { .. } | Operator::End if arm_depth == 0 => {
                                    return true;
                                }
                                Operator::End => arm_depth -= 1,
                                _ => {}
                            }
                            false
                        })
                        .expect("cast callable arm closes");
                    let arm = &body[arm_start..arm_end];
                    if arm.iter().any(|op| {
                        matches!(
                            op,
                            Operator::StructGet {
                                struct_type_index,
                                field_index,
                            } if *struct_type_index == function
                                && *field_index == GcSnapshotField::FunctionObject.index()
                        )
                    }) {
                        arms.push(arm);
                    }
                }
            }
            continue;
        }
        if !is_test(&body[start], function) || !matches!(body[start + 1], Operator::If { .. }) {
            continue;
        }
        let mut depth = 0;
        let end = (start + 2..body.len())
            .find(|&index| {
                match &body[index] {
                    Operator::Block { .. }
                    | Operator::Loop { .. }
                    | Operator::If { .. }
                    | Operator::TryTable { .. } => depth += 1,
                    Operator::Else if depth == 0 => return true,
                    Operator::End if depth == 0 => return true,
                    Operator::End => depth -= 1,
                    _ => {}
                }
                false
            })
            .expect("actual callable arm closes");
        let arm = &body[start + 2..end];
        if arm.iter().any(|op| matches!(op, Operator::StructGet { struct_type_index, field_index }
            if *struct_type_index == function && *field_index == GcSnapshotField::FunctionObject.index())) {
            arms.push(arm);
        }
    }
    // The own-data probe, the ordinary-chain walk and the prototype record
    // each admit a callable; every admission has the same direct shape.
    assert!(
        !arms.is_empty(),
        "a concrete FunctionObject header admission"
    );
    for arm in arms {
        assert!(!arm.iter().any(|op| matches!(op,
            Operator::StructGet { struct_type_index, field_index }
                if *struct_type_index == object && *field_index == GcSnapshotField::ObjectProperties.index())),
            "header admission cannot exclude the current ordinary dictionary storage");
        assert!(
            !arm.iter().any(|op| matches!(
                op,
                Operator::If { .. }
                    | Operator::Call { .. }
                    | Operator::CallRef { .. }
                    | Operator::RefTestNonNull { .. }
                    | Operator::StructNew { .. }
            )),
            "the proven callable projects its canonical header without another guard, call or snapshot"
        );
    }
}

#[test]
fn function_data_probe_admits_current_headers_in_shared_runtime_reads() {
    std::thread::Builder::new()
        .name("function-data-probe".into())
        .stack_size(64 * 1024 * 1024)
        .spawn(|| {
            let ir = lower(
                &parse(
                    r#"
export function literal(fn, unused, extra) { return fn.name; }
export function computed(fn, key, extra) { return fn[key]; }
"#,
                    ParseOptions::module(),
                )
                .unwrap(),
            );
            let artifact = emit_with_rooted_snapshot(
                &ir,
                PromiseRejectionPolicy::Ignore,
                &scriptw_intl::IntlCompilationProfile::Minimal,
            )
            .unwrap();
            let runtime_bytes = artifact.runtime().unwrap().bytes();
            for bytes in [runtime_bytes, artifact.bytes.as_slice()] {
                Validator::new_with_features(WasmFeatures::all())
                    .validate_all(bytes)
                    .unwrap();
            }
            let runtime = Module::read(runtime_bytes, true);
            let program = Module::read(&artifact.bytes, true);
            // Only R exports opt-in witnesses. Prove exact shared type indices and
            // whole recursive-group boundaries before using them on P's operators.
            assert_linked_core_types(&artifact.bytes, runtime_bytes);
            let function = runtime.witness_type(GcSnapshotLayout::Function);
            let object = runtime.witness_type(GcSnapshotLayout::Object);
            let (cache, cache_body) = runtime.named("helper::cached_property_read");
            let (miss, miss_body) = runtime.named("helper::cached_property_read_miss");
            let (get, get_body) = runtime.named("helper::object_read");
            for body in [miss_body, get_body] {
                assert_direct_function_header(body, function, object);
            }
            assert_cast_function_header(cache_body, function);
            for layout in [GcSnapshotLayout::BoundFunction, GcSnapshotLayout::Proxy] {
                let ty = runtime.witness_type(layout);
                for body in [cache_body, miss_body] {
                    assert!(
                        !body
                            .iter()
                            .any(|op| is_test(op, ty) || is_cast_branch(op, ty)),
                        "cache header admission does not acquire BoundFunction or Proxy cases"
                    );
                }
            }
            assert!(
                calls(cache_body, miss),
                "the hit entry hands every other receiver to the miss kernel"
            );
            let (find, _) = runtime.named("helper::ordinary_property_find");
            let (descriptor, _) = runtime.named("helper::object_get_own_property");
            assert!(
                calls(get_body, find),
                "data reads reuse the current ordinary entry lookup"
            );
            assert!(
                calls(get_body, descriptor),
                "accessor/exotic misses retain private descriptors"
            );
            assert!(
                calls(miss_body, get),
                "cache misses retain full Get with the original receiver"
            );
            let imported_cache = program.imported_runtime_function(&runtime, cache);
            let imported_get = program.imported_runtime_function(&runtime, get);
            let (raw_read, raw_body) = runtime.named("helper::dynamic_property_read");
            let imported_raw_read = program.imported_runtime_function(&runtime, raw_read);
            assert!(
                calls(raw_body, get),
                "raw-key misses retain the same canonical function-header lookup"
            );
            assert_eq!(
                program.function_type(imported_cache),
                runtime.function_type(cache)
            );
            assert_eq!(
                program.function_type(imported_get),
                runtime.function_type(get)
            );
            let bodies = module_bodies(&artifact.bytes);
            for name in ["literal", "computed"] {
                let variants = bodies
                    .iter()
                    .filter(|body| body.name.starts_with(&format!("js::{name}#")))
                    .collect::<Vec<_>>();
                assert!(!variants.is_empty());
                for variant in variants {
                    let (_, body) = program.named(&variant.name);
                    if name == "literal" {
                        assert!(calls(body, imported_cache));
                    } else {
                        assert!(
                            !body.iter().any(|op| matches!(
                                op,
                                Operator::StructGet { struct_type_index, field_index }
                                    if *struct_type_index == function
                                        && *field_index == GcSnapshotField::FunctionObject.index()
                            )),
                            "computed reads share runtime admission instead of expanding a function probe"
                        );
                        assert!(calls(body, imported_raw_read));
                        assert!(!calls(body, imported_cache));
                        assert!(
                            calls(body, imported_get),
                            "computed misses keep full GetV semantics"
                        );
                    }
                }
            }
        })
        .unwrap()
        .join()
        .unwrap();
}
