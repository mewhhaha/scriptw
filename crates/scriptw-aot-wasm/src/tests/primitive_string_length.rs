//! Inspect the actual source consumers and their saved-value fallback branches.
use super::*;

fn source_body<'a>(artifact: &'a WasmArtifact, name: &str) -> Vec<Operator<'a>> {
    let index = function_names(artifact)
        .into_iter()
        .find_map(|(index, actual)| actual.starts_with(&format!("js::{name}#")).then_some(index))
        .expect("actual named source function");
    body_operators(&artifact.bytes, index)
}

fn body_operators(bytes: &[u8], index: u32) -> Vec<Operator<'_>> {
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
    panic!("named function body exists");
}

fn imported_helper(artifact: &WasmArtifact, requested: &str) -> Option<u32> {
    let runtime = artifact.runtime().expect("String consumer links R");
    let definition = function_names_in_bytes(runtime.bytes())
        .into_iter()
        .find_map(|(index, actual)| (actual == requested).then_some(index))
        .unwrap();
    let mut export_name = None;
    for payload in (|mut p: wasmparser::Parser| {
        p.set_features(crate::runtime_identity::required_wasm_features());
        p
    })(Parser::new(0))
    .parse_all(runtime.bytes())
    {
        if let Payload::ExportSection(exports) = payload.unwrap() {
            for export in exports {
                let export = export.unwrap();
                if export.kind == wasmparser::ExternalKind::Func && export.index == definition {
                    export_name = Some(export.name);
                }
            }
        }
    }
    let export_name = export_name.expect("registered helper is exported");
    let mut index = 0;
    for payload in (|mut p: wasmparser::Parser| {
        p.set_features(crate::runtime_identity::required_wasm_features());
        p
    })(Parser::new(0))
    .parse_all(&artifact.bytes)
    {
        if let Payload::ImportSection(imports) = payload.unwrap() {
            for import in imports.into_imports() {
                let import = import.unwrap();
                if matches!(
                    import.ty,
                    wasmparser::TypeRef::Func(_) | wasmparser::TypeRef::FuncExact(_)
                ) {
                    if import.module == crate::RUNTIME_IMPORT_NAMESPACE
                        && import.name == export_name
                    {
                        return Some(index);
                    }
                    index += 1;
                }
            }
        }
    }
    None
}

fn then_branch<'a>(operators: &'a [Operator<'a>], start: usize) -> &'a [Operator<'a>] {
    let mut depth = 0;
    for (offset, operator) in operators[start..].iter().enumerate() {
        match operator {
            Operator::Block { .. }
            | Operator::If { .. }
            | Operator::Loop { .. }
            | Operator::TryTable { .. } => depth += 1,
            Operator::End if depth == 0 => return &operators[start..start + offset],
            Operator::Else if depth == 0 => return &operators[start..start + offset],
            Operator::End => depth -= 1,
            _ => {}
        }
    }
    panic!("String guard has a complete structured branch");
}

#[test]
fn empty_string_number_concat_reuses_the_pooled_decimal_payload() {
    use crate::gc_types::{GcNullability, GlobalLedger, PooledStringTable, RuntimeModuleTypes};

    let artifact = emit_script("var a = [1]; print(String(a[0]), '' + a[0]);")
        .expect("runtime String usage emits");
    let runtime = artifact.runtime().expect("String conversion links R");
    let names = function_names_in_bytes(runtime.bytes());
    let index = |requested| {
        names
            .iter()
            .find_map(|(index, name)| (name == requested).then_some(*index))
            .expect("named runtime helper")
    };
    let decimal = index("helper::number_to_string");
    let resolve = index("helper::pooled_string_resolve");
    let integer_decimal = index("helper::integer_decimal_string");
    let concat = index("helper::string_concat_string_number");
    let registered = RuntimeModuleTypes::register(crate::runtime_artifact::ModuleKind::Runtime(
        crate::RuntimeSourceCompilationProfile::Portable,
    ))
    .finalize_globals(GlobalLedger::new(), false, 0);
    let wasm_encoder::HeapType::Concrete(table) = registered
        .globals()
        .schema()
        .reference_type::<PooledStringTable>(GcNullability::NonNullable)
        .heap_type
    else {
        panic!("the String cache uses the registered pooled-string table type");
    };
    let allocates = |op: &Operator<'_>| {
        matches!(
            op,
            Operator::ArrayNew { .. }
                | Operator::ArrayNewDefault { .. }
                | Operator::ArrayNewFixed { .. }
                | Operator::ArrayNewData { .. }
                | Operator::StructNew { .. }
                | Operator::StructNewDefault { .. }
        )
    };

    let decimal_ops = body_operators(runtime.bytes(), decimal);
    let bound_if = decimal_ops
        .windows(3)
        .position(|ops| {
            matches!(
                ops,
                [
                    Operator::I32Const { value: 128 },
                    Operator::I32GeU,
                    Operator::If { .. }
                ]
            )
        })
        .expect("NumberToString branches on the 128 small-integer cache bound");
    let uncached = then_branch(&decimal_ops, bound_if + 3);
    assert!(
        matches!(
            decimal_ops.get(bound_if + 3 + uncached.len()),
            Some(Operator::Else)
        ),
        "integers below 128 enter the cached integer else arm"
    );
    let cached_ops = then_branch(&decimal_ops, bound_if + 3 + uncached.len() + 1);
    let read = cached_ops
        .iter()
        .position(|op| matches!(op, Operator::ArrayGet { array_type_index } if *array_type_index == table))
        .expect("NumberToString reads the runtime pooled-string table");
    let hit = cached_ops[read + 1..]
        .iter()
        .position(|op| matches!(op, Operator::BrOnNonNull { relative_depth: 0 }))
        .expect("cache hit keeps the pooled String on the operand stack")
        + read
        + 1;
    assert!(!decimal_ops[..bound_if].iter().any(allocates));
    assert!(!cached_ops[..hit].iter().any(allocates));
    assert!(
        cached_ops[hit + 1..]
            .iter()
            .take_while(|op| !matches!(op, Operator::End))
            .any(
                |op| matches!(op, Operator::Call { function_index } if *function_index == resolve)
            ),
        "only a missing slot enters the pooled-string resolver"
    );
    let extend = cached_ops
        .iter()
        .position(|op| matches!(op, Operator::ArrayCopy { .. }))
        .expect("lazy cache growth preserves all existing literal entries");
    let extended_hit = cached_ops[extend + 1..]
        .iter()
        .position(|op| matches!(op, Operator::BrOnNonNull { relative_depth: 0 }))
        .map(|offset| extend + 1 + offset)
        .expect("extended cache has an allocation-free hit");
    assert!(then_branch(cached_ops, extended_hit + 1).iter().any(
        |op| matches!(op, Operator::Call { function_index } if *function_index == integer_decimal)
    ));

    let concat_ops = body_operators(runtime.bytes(), concat);
    let empty = concat_ops
        .windows(3)
        .position(|ops| {
            matches!(
                ops,
                [
                    Operator::LocalGet { .. },
                    Operator::I32Eqz,
                    Operator::If { .. }
                ]
            )
        })
        .expect("String + Number checks for an empty prefix");
    let empty_arm = then_branch(&concat_ops, empty + 3);
    assert!(!empty_arm.iter().any(allocates));
    assert!(empty_arm
        .iter()
        .any(|op| matches!(op, Operator::Call { function_index } if *function_index == decimal)));
}

fn primitive_length_branches<'a>(
    artifact: &WasmArtifact,
    operators: &'a [Operator<'a>],
) -> Vec<&'a [Operator<'a>]> {
    use crate::gc_types::{GcNullability, GlobalLedger, RuntimeModuleTypes, StringValue};
    let registered = RuntimeModuleTypes::register(crate::runtime_artifact::ModuleKind::Program(
        artifact
            .runtime()
            .expect("actual String consumers retain R"),
    ))
    .finalize_globals(GlobalLedger::new(), false, 0);
    let wasm_encoder::HeapType::Concrete(string) = registered
        .globals()
        .schema()
        .reference_type::<StringValue>(GcNullability::NonNullable)
        .heap_type
    else {
        panic!("the actual String guard uses its registered concrete type");
    };
    let length = crate::GcSnapshotField::StringLength.index();
    operators.windows(4).enumerate().filter_map(|(i, window)| match window {
        [Operator::LocalGet { .. } | Operator::I32Const { .. }, Operator::I32Const { value }, Operator::I32Eq, Operator::If { .. }]
            if *value == WasmRuntimeValueTag::String as i32 => {
                let branch = then_branch(operators, i + 4);
                // StringValue carries its immutable LENGTH field directly on the base struct.
                branch.windows(2).any(|ops| matches!(ops,
                    [Operator::StructGet { struct_type_index, field_index },
                     Operator::I64ExtendI32U]
                    if *struct_type_index == string && *field_index == length
                )).then_some(branch)
            }
        _ => None,
    }).collect()
}

fn array_length_branches<'a>(
    artifact: &WasmArtifact,
    operators: &'a [Operator<'a>],
) -> Vec<(usize, &'a [Operator<'a>])> {
    use crate::gc_types::{ArrayObject, GcNullability, GlobalLedger, RuntimeModuleTypes};
    let registered = RuntimeModuleTypes::register(crate::runtime_artifact::ModuleKind::Program(
        artifact.runtime().expect("actual Array consumers retain R"),
    ))
    .finalize_globals(GlobalLedger::new(), false, 0);
    let wasm_encoder::HeapType::Concrete(array) = registered
        .globals()
        .schema()
        .reference_type::<ArrayObject>(GcNullability::NonNullable)
        .heap_type
    else {
        panic!("the actual Array guard uses its registered concrete type");
    };
    let heap = wasmparser::HeapType::Concrete(wasmparser::UnpackedIndex::Module(array));
    let length = crate::GcSnapshotField::ArrayLength.index();
    // One br_on_cast proves the Array; the arm follows the cast's block
    // (drop, branch to the other arm, end) up to the end of its frame.
    operators.windows(4).enumerate().filter_map(|(index, window)| {
        if !matches!(window, [Operator::BrOnCast { to_ref_type, .. }, Operator::Drop, Operator::Br { .. }, Operator::End]
            if to_ref_type.heap_type() == heap)
        {
            return None;
        }
        let branch = then_branch(operators, index + 4);
        branch.windows(4).any(|ops| matches!(ops,
            [Operator::StructGet { struct_type_index, field_index },
             Operator::LocalSet { local_index: stored }, Operator::LocalGet { local_index: loaded },
             Operator::F64ConvertI64U]
            if *struct_type_index == array && *field_index == length && stored == loaded
        )).then_some((index + 4, branch))
    }).collect()
}

fn string_type_and_length_field(artifact: &WasmArtifact) -> (u32, u32) {
    use crate::gc_types::{GcNullability, GlobalLedger, RuntimeModuleTypes, StringValue};
    let registered = RuntimeModuleTypes::register(crate::runtime_artifact::ModuleKind::Program(
        artifact
            .runtime()
            .expect("actual String consumers retain R"),
    ))
    .finalize_globals(GlobalLedger::new(), false, 0);
    let wasm_encoder::HeapType::Concrete(string) = registered
        .globals()
        .schema()
        .reference_type::<StringValue>(GcNullability::NonNullable)
        .heap_type
    else {
        panic!("the actual String guard uses its registered concrete type");
    };
    (string, crate::GcSnapshotField::StringLength.index())
}

fn concat_length_branch<'a>(
    artifact: &WasmArtifact,
    operators: &'a [Operator<'a>],
) -> Option<&'a [Operator<'a>]> {
    let (string, length) = string_type_and_length_field(artifact);
    operators.windows(8).enumerate().find_map(|(i, window)| match window {
        [Operator::LocalGet { .. }, Operator::I32Const { value: left }, Operator::I32Eq,
         Operator::LocalGet { .. }, Operator::I32Const { value: right }, Operator::I32Eq,
         Operator::I32And, Operator::If { .. }]
            if *left == WasmRuntimeValueTag::String as i32 && *right == *left => {
                let branch = then_branch(operators, i + 8);
                (branch
                    .iter()
                    .filter(|op| {
                        matches!(
                            op,
                            Operator::StructGet {
                                struct_type_index,
                                field_index
                            } if *struct_type_index == string && *field_index == length
                        )
                    })
                    .count()
                    == 2)
                    .then_some(branch)
            }
        _ => None,
    })
}

fn validate_program(artifact: &WasmArtifact) {
    Validator::new_with_features(crate::runtime_artifact::program_validation_features())
        .validate_all(&artifact.bytes)
        .expect("actual consumer has valid typed GC roots and operands");
}

#[test]
fn literal_getv_keys_skip_only_property_key_conversion_in_every_source_variant() {
    for (source, function_name, converts_key) in [
        (
            "function read(){var value=[];return value['notAnIntrinsic'];} read();",
            "read",
            false,
        ),
        (
            "function read(value,key){return value[key];} read(globalThis.value,globalThis.key);",
            "read",
            true,
        ),
    ] {
        let artifact = emit_script(source).expect("actual property-read consumer emits");
        validate_program(&artifact);
        let to_object = imported_helper(&artifact, "helper::value_to_object")
            .expect("GetV retains receiver conversion");
        let object_read = imported_helper(&artifact, "helper::object_read")
            .expect("GetV retains the actual property read");
        let to_key = imported_helper(&artifact, "helper::value_to_property_key");
        let variants = function_names(&artifact)
            .into_iter()
            .filter_map(|(index, name)| {
                name.starts_with(&format!("js::{function_name}#"))
                    .then_some(index)
            })
            .collect::<Vec<_>>();
        assert!(
            !variants.is_empty(),
            "at least one reachable source body survives compaction"
        );
        let mut index = imported_function_count(&artifact);
        let mut checked = 0;
        for payload in (|mut p: wasmparser::Parser| {
            p.set_features(crate::runtime_identity::required_wasm_features());
            p
        })(Parser::new(0))
        .parse_all(&artifact.bytes)
        {
            if let Payload::CodeSectionEntry(body) = payload.unwrap() {
                if variants.contains(&index) {
                    let calls = body
                        .get_operators_reader()
                        .unwrap()
                        .into_iter()
                        .filter_map(|operator| match operator.unwrap() {
                            Operator::Call { function_index } => Some(function_index),
                            _ => None,
                        })
                        .collect::<Vec<_>>();
                    assert!(calls.contains(&to_object), "receiver conversion: {source}");
                    assert!(calls.contains(&object_read), "live property read: {source}");
                    assert_eq!(
                        to_key.is_some_and(|helper| calls.contains(&helper)),
                        converts_key,
                        "only a literal String skips key conversion: {source}"
                    );
                    checked += 1;
                }
                index += 1;
            }
        }
        assert_eq!(checked, variants.len());
    }
}

#[test]
fn whole_function_local_concat_length_elides_only_the_single_unobserved_value() {
    for declaration in ["const joined=left+right;", "let joined=left+right;"] {
        let source = format!("function read(left,right){{{declaration}return joined.length;}} read(globalThis.left,globalThis.right);");
        let artifact = emit_script(&source).unwrap();
        validate_program(&artifact);
        let operators = source_body(&artifact, "read");
        let branch = concat_length_branch(&artifact, &operators).expect(
            "the complete local definition and sole return use reach the real fused consumer",
        );
        assert!(
            branch.iter().all(|op| !matches!(
                op,
                Operator::Call { .. }
                    | Operator::CallRef { .. }
                    | Operator::StructNew { .. }
                    | Operator::ArrayNew { .. }
                    | Operator::ArrayNewFixed { .. }
                    | Operator::ArrayNewDefault { .. }
            )),
            "actual Strings produce their length without allocating the local concatenation"
        );
        assert!(
            operators
                .iter()
                .any(|op| matches!(op, Operator::Call { .. })),
            "the complete coercion/property fallback remains in the same source body"
        );
    }
    for source in [
        "function read(left,right){const joined=left+right;return [joined,joined.length];} read(globalThis.left,globalThis.right);",
        "function read(left,right){let joined=left+right;joined='changed';return joined.length;} read(globalThis.left,globalThis.right);",
        "function read(left,right,key){const joined=left+right;return joined[key];} read(globalThis.left,globalThis.right,globalThis.key);",
        "function read(left,right){const joined=left()+right;return joined.length;} read(globalThis.left,globalThis.right);",
        "function read(left,right){const joined=left+right;return (()=>joined.length)();} read(globalThis.left,globalThis.right);",
        "function read(left,right){let joined=joined+right;return joined.length;} read(globalThis.left,globalThis.right);",
        "function read(left,right){const joined=left+right;return eval('joined.length');} read(globalThis.left,globalThis.right);",
        "async function read(left,right){const joined=left+right;return joined.length;} read(globalThis.left,globalThis.right);",
        "function* read(left,right){const joined=left+right;return joined.length;} read(globalThis.left,globalThis.right);",
    ] {
        let artifact = emit_script(source).unwrap();
        validate_program(&artifact);
        assert!(concat_length_branch(&artifact, &source_body(&artifact, "read")).is_none(),
            "another reference, capture, eval, TDZ, effectful operand or resumable body retains the original local: {source}");
    }
}

#[test]
fn static_and_canonical_get_v_length_read_actual_strings_and_arrays_before_lookup() {
    for (source, generic) in [
        (
            "function read(value) { return value.length; } read(globalThis.value);",
            "helper::cached_property_read",
        ),
        (
            "function read() { var value='a\\0\\ud800'; return value.length; } read();",
            "helper::dynamic_property_read",
        ),
        (
            "function read() { var value=[1,2,3]; return value.length; } read();",
            "helper::dynamic_property_read",
        ),
    ] {
        let artifact = emit_script(source).unwrap();
        validate_program(&artifact);
        let operators = source_body(&artifact, "read");
        let branches = primitive_length_branches(&artifact, &operators);
        assert!(
            !branches.is_empty(),
            "the real read consumer reaches an actual-tag String branch: {source}"
        );
        assert!(
            branches.iter().any(|branch| !branch
                .iter()
                .any(|op| matches!(op, Operator::Call { .. } | Operator::CallRef { .. }))),
            "a primitive length branch reads rooted code units without helper calls"
        );
        let arrays = array_length_branches(&artifact, &operators);
        assert!(
            !arrays.is_empty(),
            "both PropertyRead and literal GetV test the actual Array type"
        );
        assert!(
            arrays
                .iter()
                .any(|(_, branch)| !branch.iter().any(|op| matches!(
                    op,
                    Operator::Call { .. }
                        | Operator::CallRef { .. }
                        | Operator::StructNew { .. }
                        | Operator::ArrayNew { .. }
                        | Operator::ArrayNewDefault { .. }
                        | Operator::ArrayNewFixed { .. }
                ))),
            "a concrete Array reads its live length without a lookup or allocation"
        );
        let fallback =
            imported_helper(&artifact, generic).expect("ordinary fallback remains imported");
        let (string, length) = string_type_and_length_field(&artifact);
        let first_length = operators
            .iter()
            .position(|op| {
                matches!(
                    op,
                    Operator::StructGet {
                        struct_type_index,
                        field_index
                    } if *struct_type_index == string && *field_index == length
                )
            })
            .unwrap();
        let generic_call = operators
            .iter()
            .position(
                |op| matches!(op, Operator::Call { function_index } if *function_index == fallback),
            )
            .unwrap();
        assert!(
            first_length < generic_call,
            "actual String length precedes boxing/lookup"
        );
        assert!(
            arrays.iter().any(|(start, _)| *start < generic_call),
            "the guarded concrete Array read precedes boxing/lookup"
        );
    }
    for (source, fallbacks) in [
        (
            "function read(value,key) { return value[key]; } read(globalThis.value,globalThis.key);",
            &["helper::value_to_object", "helper::value_to_property_key", "helper::object_read"][..],
        ),
        (
            "function read(value) { return value.size; } read(globalThis.value);",
            &["helper::cached_property_read"][..],
        ),
    ] {
        let artifact = emit_script(source).unwrap();
        validate_program(&artifact);
        let operators = source_body(&artifact, "read");
        assert!(
            primitive_length_branches(&artifact, &operators).is_empty()
                && array_length_branches(&artifact, &operators).is_empty(),
            "computed or other keys cannot acquire a static length proof"
        );
        for fallback in fallbacks {
            let helper = imported_helper(&artifact, fallback).expect("full property fallback remains imported");
            assert!(operators.iter().any(|op| matches!(op,
                Operator::Call { function_index } if *function_index == helper
            )), "the source consumer retains its complete property fallback: {source}");
        }
    }
}

#[test]
fn concat_length_has_two_actual_tag_guards_no_allocation_and_one_saved_operand_fallback() {
    let artifact = emit_script(
        "function consume(a,b) { return (a+b).length; } consume(globalThis.a,globalThis.b);",
    )
    .unwrap();
    validate_program(&artifact);
    let operators = source_body(&artifact, "consume");
    let branch = concat_length_branch(&artifact, &operators)
        .expect("actual canonical outer consumer reaches the fused branch");
    assert!(branch.iter().any(|op| matches!(op, Operator::I64Add)));
    assert!(
        !branch.iter().any(|op| matches!(
            op,
            Operator::Call { .. }
                | Operator::CallRef { .. }
                | Operator::StructNew { .. }
                | Operator::ArrayNew { .. }
                | Operator::ArrayNewDefault { .. }
                | Operator::ArrayNewFixed { .. }
        )),
        "no concatenated String is allocated or exposed by the admitted branch"
    );
    let bound = branch
        .windows(2)
        .find_map(|ops| match ops {
            [Operator::I64Const { value }, Operator::I64LeU] => Some(*value as u64),
            _ => None,
        })
        .expect("widened total is bounded before conversion");
    let max_len = crate::gc_types::MAX_STRING_LENGTH;
    assert_eq!(
        bound, max_len as u64,
        "retain the exact MAX_STRING_LENGTH concat representable-unit boundary"
    );
    for (left, right, admitted) in [
        (0, 0, true),
        (max_len, 0, true),
        (max_len - 1, 1, true),
        (max_len, 1, false),
        (max_len, max_len, false),
    ] {
        assert_eq!(left as u64 + right as u64 <= bound, admitted);
    }
    let add = imported_helper(&artifact, "helper::coercive_add").unwrap();
    assert_eq!(
        operators
            .iter()
            .filter(|op| matches!(op, Operator::Call { function_index } if *function_index == add))
            .count(),
        1,
        "the miss retains exactly one call to the original coercion owner with saved operands"
    );
    assert!(
        !primitive_length_branches(&artifact, &operators).is_empty(),
        "fallback length lookup still distinguishes an actual String result from Number/BigInt"
    );
}

#[test]
fn original_string_and_join_shapes_reach_real_primitive_consumers() {
    let dynamic = include_str!(
        "../../../scriptw-cli/tests/fixtures/v8_execution_hotpaths/dynamic-string-4096.js"
    );
    let artifact = emit_script(dynamic).unwrap();
    validate_program(&artifact);
    let dynamic_body = source_body(&artifact, "workload");
    let string_concat = imported_helper(&artifact, "helper::string_concat");
    let folded_eight = 8.0_f64.to_bits();
    assert!(
        concat_length_branch(&artifact, &dynamic_body).is_some()
            || (dynamic_body.iter().any(|op| {
                matches!(op, Operator::I64Const { value } if *value as u64 == folded_eight)
                    || matches!(op, Operator::F64Const { value } if value.bits() == folded_eight)
            }) && !dynamic_body.iter().any(|op| {
                matches!(op, Operator::Call { function_index } if Some(*function_index) == string_concat)
            })),
        "the unchanged dynamic-string workload either reaches the fused outer consumer or folds its constant equal-length concat statically without string allocation"
    );
    for source in [
        include_str!(
            "../../../scriptw-cli/tests/fixtures/v8_execution_hotpaths/folded-string-4096.js"
        ),
        include_str!(
            "../../../scriptw-cli/tests/fixtures/v8_execution_hotpaths/join-empty-1024.js"
        ),
        include_str!(
            "../../../scriptw-cli/tests/fixtures/v8_execution_hotpaths/join-singleton-1024.js"
        ),
        include_str!(
            "../../../scriptw-cli/tests/fixtures/v8_execution_hotpaths/join-small-1024.js"
        ),
    ] {
        let artifact = emit_script(source).unwrap();
        validate_program(&artifact);
        assert!(
            !primitive_length_branches(&artifact, &source_body(&artifact, "workload")).is_empty(),
            "the unchanged call-result consumer reaches the primitive String branch"
        );
    }
}

#[test]
fn object_read_length_key_rejects_symbols_and_other_extents_before_pool_resolution() {
    let artifact = emit_script(
        "function read(value,key) { return value[key]; } read(globalThis.value,globalThis.key);",
    )
    .unwrap();
    validate_program(&artifact);
    let bytes = artifact.runtime().expect("computed reads retain R").bytes();
    Validator::new_with_features(crate::runtime_artifact::program_validation_features())
        .validate_all(bytes)
        .expect("the guarded runtime String casts and key branches validate");
    let names = function_names_in_bytes(bytes);
    let named = |name| {
        names
            .iter()
            .find_map(|(index, actual)| (actual == name).then_some(*index))
            .expect("the real runtime helper is named")
    };
    let target = named("helper::object_read");
    let resolver = named("helper::pooled_string_resolve");
    let string_equal = named("helper::string_equality");
    let (string_type, length_field) = string_type_and_length_field(&artifact);
    let mut index = imported_function_count_in_bytes(bytes);
    let mut checked = 0;
    for payload in (|mut p: wasmparser::Parser| {
        p.set_features(crate::runtime_identity::required_wasm_features());
        p
    })(Parser::new(0))
    .parse_all(bytes)
    {
        let Payload::CodeSectionEntry(body) = payload.unwrap() else {
            continue;
        };
        if index == target {
            let operators = crate::tests::emitted_operators(&body);
            for (start, window) in operators.windows(4).enumerate() {
                if !matches!(window,
                    [Operator::LocalGet { .. }, Operator::I32Const { value },
                     Operator::I32Eq, Operator::If { .. }]
                    if *value == WasmRuntimeValueTag::String as i32)
                {
                    continue;
                }
                let string_branch = then_branch(&operators, start + 4);
                let Some(extent) = string_branch.windows(4).position(|ops| {
                    matches!(
                        ops,
                        [
                            Operator::StructGet {
                                struct_type_index,
                                field_index
                            },
                            Operator::I32Const { value: 6 },
                            Operator::I32Eq,
                            Operator::If { .. }
                        ] if *struct_type_index == string_type && *field_index == length_field
                    )
                }) else {
                    continue;
                };
                // Ignore a receiver guard enclosing the actual key guard.
                // This direct String-key arm reaches ArrayLen without another If.
                let prefix = &string_branch[..extent + 3];
                if prefix.iter().any(|op| matches!(op, Operator::If { .. })) {
                    continue;
                }
                assert!(
                    !prefix.iter().any(|op| matches!(op, Operator::Call { .. })),
                    "Symbol and non-six-unit keys bypass the pooled-name call"
                );
                let matching_extent = then_branch(string_branch, extent + 4);
                let end = extent + 4 + matching_extent.len();
                assert!(
                    matches!(string_branch[end], Operator::End),
                    "a non-six-unit key has no comparison else arm"
                );
                assert!(
                    !string_branch[end + 1..]
                        .iter()
                        .any(|op| matches!(op, Operator::Call { .. })),
                    "the false extent branch cannot resolve the name after the comparison"
                );
                assert!(
                    matching_extent.iter().any(|op| matches!(op,
                    Operator::Call { function_index } if *function_index == resolver)),
                    "only the six-unit true branch resolves the comparison name"
                );
                assert!(
                    matching_extent
                        .iter()
                        .any(|op| matches!(op, Operator::RefEq))
                        && matching_extent.iter().any(|op| matches!(op,
                        Operator::Call { function_index } if *function_index == string_equal)),
                    "six-unit candidates retain reference and complete content equality"
                );
                checked += 1;
            }
        }
        index += 1;
    }
    assert_eq!(
        checked, 2,
        "both primitive String and concrete Array reads guard the length-name comparison"
    );
}

#[test]
fn original_retained_rows_read_current_array_length_inside_the_source_loop() {
    let artifact = emit_script(include_str!(
        "../../../scriptw-cli/tests/fixtures/v8_execution_hotpaths/retained-objects.js"
    ))
    .unwrap();
    validate_program(&artifact);
    let operators = source_body(&artifact, "workload");
    let branches = array_length_branches(&artifact, &operators);
    let starts = branches
        .iter()
        .filter_map(|(start, branch)| {
            (!branch
                .iter()
                .any(|op| matches!(op, Operator::Call { .. } | Operator::CallRef { .. })))
            .then_some(*start)
        })
        .collect::<BTreeSet<_>>();
    assert!(
        !starts.is_empty(),
        "the unchanged retained predicate uses its actual Array field"
    );
    let mut frames = Vec::new();
    let mut loop_reads = 0;
    for (index, operator) in operators.iter().enumerate() {
        match operator {
            Operator::Loop { .. } => frames.push(true),
            Operator::If { .. } | Operator::Block { .. } | Operator::TryTable { .. } => {
                frames.push(false)
            }
            Operator::End => {
                frames.pop();
            }
            _ => {}
        }
        if starts.contains(&index) && frames.contains(&true) {
            loop_reads += 1;
        }
    }
    assert!(
        loop_reads > 0,
        "the guarded live length read remains inside the loop, not hoisted over body effects"
    );
}
