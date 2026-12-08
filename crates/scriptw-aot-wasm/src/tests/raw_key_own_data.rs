//! Inspect actual GetV consumers, including their conversion-free hit and saved-operand miss.
use super::*;

fn runtime_imports(artifact: &WasmArtifact) -> BTreeMap<u32, String> {
    let runtime = artifact.runtime().expect("property program links R");
    let names = function_names_in_bytes(runtime.bytes());
    let mut exports = BTreeMap::new();
    for payload in (|mut p: wasmparser::Parser| {
        p.set_features(crate::runtime_identity::required_wasm_features());
        p
    })(Parser::new(0))
    .parse_all(runtime.bytes())
    {
        if let Payload::ExportSection(section) = payload.unwrap() {
            for export in section {
                let export = export.unwrap();
                if export.kind == wasmparser::ExternalKind::Func {
                    if let Some(name) = names.get(&export.index) {
                        exports.insert(export.name, name.clone());
                    }
                }
            }
        }
    }
    let mut imports = BTreeMap::new();
    let mut index = 0;
    for payload in (|mut p: wasmparser::Parser| {
        p.set_features(crate::runtime_identity::required_wasm_features());
        p
    })(Parser::new(0))
    .parse_all(&artifact.bytes)
    {
        if let Payload::ImportSection(section) = payload.unwrap() {
            for import in section.into_imports() {
                let import = import.unwrap();
                if matches!(
                    import.ty,
                    wasmparser::TypeRef::Func(_) | wasmparser::TypeRef::FuncExact(_)
                ) {
                    if import.module == crate::RUNTIME_IMPORT_NAMESPACE {
                        if let Some(name) = exports.get(import.name) {
                            imports.insert(index, name.clone());
                        }
                    }
                    index += 1;
                }
            }
        }
    }
    imports
}

fn branch_end(operators: &[Operator<'_>], start: usize) -> usize {
    let mut depth = 0;
    for (offset, operator) in operators[start..].iter().enumerate() {
        match operator {
            Operator::Block { .. }
            | Operator::If { .. }
            | Operator::Loop { .. }
            | Operator::TryTable { .. } => depth += 1,
            Operator::End if depth == 0 => return start + offset,
            Operator::End => depth -= 1,
            _ => {}
        }
    }
    panic!("guard has a complete structured branch");
}

#[test]
fn computed_getv_hits_leave_before_boxing_conversion_and_full_lookup() {
    // Unknown keys must retain both actual-tag arms. The three reads match
    // rows[i & 63][keys[i & 3]], including a dynamically produced String key.
    // The two int32-domain keys probe with their bits instead of a tag guard.
    for (source, consumer, packed_reads, int32_reads, string_reads) in [
        (
            "function read(value,key){return value[key];} read;",
            "read",
            1,
            0,
            1,
        ),
        (
            "var rows,keys;function run(i){return rows[i&63][keys[i&3]];} run;",
            "run",
            1,
            2,
            1,
        ),
    ] {
        let artifact = emit_script(source).expect("actual computed consumer emits");
        Validator::new_with_features(crate::runtime_artifact::program_validation_features())
            .validate_all(&artifact.bytes)
            .expect("raw-key guards preserve typed GC roots");
        let imports = runtime_imports(&artifact);
        let dynamic_read = imports
            .iter()
            .find_map(|(index, name)| (name == "helper::dynamic_property_read").then_some(*index))
            .expect("shared raw-string GetV fast path remains linked");
        let prohibited = imports
            .iter()
            .filter_map(|(index, name)| {
                matches!(
                    name.as_str(),
                    "helper::value_to_object"
                        | "helper::value_to_property_key"
                        | "helper::object_read"
                )
                .then_some(*index)
            })
            .collect::<Vec<_>>();
        assert_eq!(prohibited.len(), 3, "complete fallback remains linked");
        let names = function_names(&artifact);
        let mut index = imported_function_count(&artifact);
        let mut checked = 0;
        let object_tag = WasmRuntimeValueTag::Object as i32;
        let string_tag = WasmRuntimeValueTag::String as i32;
        for payload in (|mut p: wasmparser::Parser| {
            p.set_features(crate::runtime_identity::required_wasm_features());
            p
        })(Parser::new(0))
        .parse_all(&artifact.bytes)
        {
            let Payload::CodeSectionEntry(body) = payload.unwrap() else {
                continue;
            };
            if names
                .get(&index)
                .is_some_and(|name| name.starts_with(&format!("js::{consumer}#")))
            {
                let operators = crate::tests::emitted_operators(&body);
                let mut packed = 0;
                for (guard, window) in operators.windows(4).enumerate() {
                    let [Operator::LocalGet { .. }, Operator::I32Const { value }, Operator::I32Eq, Operator::If { .. }] =
                        window
                    else {
                        continue;
                    };
                    let end = branch_end(&operators, guard + 4);
                    // A raw-key probe returns found directly to the property's
                    // exit branch. Inner representation guards have other tails.
                    if !matches!(
                        operators.get(end + 1..end + 3),
                        Some([Operator::LocalGet { .. }, Operator::BrIf { .. }])
                    ) {
                        continue;
                    }
                    let branch = &operators[guard + 4..end];
                    if *value == WasmRuntimeValueTag::Number as i32 {
                        // The integral-index test needs no rounding operator.
                        assert!(branch
                            .iter()
                            .any(|op| matches!(op, Operator::I64TruncSatF64S)));
                        assert!(!branch.iter().any(|op| matches!(op, Operator::F64Trunc)));
                        assert!(branch
                            .iter()
                            .any(|op| matches!(op, Operator::ArrayGet { .. })));
                        packed += 1;
                    } else {
                        continue;
                    }
                    assert!(!branch.iter().any(|op| matches!(op, Operator::Call { function_index } if prohibited.contains(function_index))), "own-data hits bypass conversions and full lookup");
                }
                let mut strings = 0;
                for (guard, window) in operators.windows(9).enumerate() {
                    if !matches!(
                        window,
                        [
                            Operator::Block { .. },
                            Operator::LocalGet { .. },
                            Operator::I32Const { value: base },
                            Operator::I32Ne,
                            Operator::BrIf { relative_depth: 0 },
                            Operator::LocalGet { .. },
                            Operator::I32Const { value: key },
                            Operator::I32Ne,
                            Operator::BrIf { relative_depth: 0 },
                        ] if *base == object_tag && *key == string_tag
                    ) {
                        continue;
                    }
                    let end = branch_end(&operators, guard + 1);
                    let branch = &operators[guard + 1..end];
                    assert!(
                        branch.iter().any(|op| matches!(
                            op,
                            Operator::Call { function_index } if *function_index == dynamic_read
                        )),
                        "guarded Object + String GetV delegates to shared dynamic property read"
                    );
                    assert!(
                        matches!(branch.last(), Some(Operator::Br { relative_depth: 1 })),
                        "shared Object + String GetV exits before boxing, key conversion and full lookup"
                    );
                    assert!(
                        !branch.iter().any(|op| matches!(
                            op,
                            Operator::Call { function_index } if prohibited.contains(function_index)
                        )),
                        "own-data hits bypass conversions and full lookup"
                    );
                    strings += 1;
                }
                assert_eq!(
                    packed, packed_reads,
                    "each numeric consumer has its own guarded packed read"
                );
                let int32 = operators
                    .windows(6)
                    .filter(|window| {
                        matches!(
                            window,
                            [
                                Operator::I32Const { value: 0 },
                                Operator::I32GeS,
                                Operator::I32And,
                                Operator::If { .. },
                                Operator::LocalGet { .. },
                                Operator::I64ExtendI32U,
                            ]
                        )
                    })
                    .count();
                assert_eq!(
                    int32, int32_reads,
                    "each int32-domain key probes the packed elements with its bits"
                );
                assert_eq!(
                    strings, string_reads,
                    "each computed String consumer has its own guarded own-data read"
                );
                for helper in &prohibited {
                    assert!(operators.iter().any(|op| matches!(op, Operator::Call { function_index } if function_index == helper)), "miss retains original semantic helper");
                }
                checked += 1;
            }
            index += 1;
        }
        assert!(checked > 0, "inspect actual source variants");
    }

    // Verify that the shared R dynamic property read kernel completes compact
    // raw-string own-data hits before ToPropertyKey and full object_read.
    let artifact = emit_script("function read(value,key){return value[key];} read;")
        .expect("actual computed consumer emits");
    let runtime = artifact.runtime().expect("computed read links R");
    let runtime_names = function_names_in_bytes(runtime.bytes());
    let runtime_helper = |requested| {
        runtime_names
            .iter()
            .find_map(|(index, name)| (name == requested).then_some(*index))
            .expect("named runtime helper")
    };
    let dynamic_body_index = runtime_helper("helper::dynamic_property_read");
    let to_key = runtime_helper("helper::value_to_property_key");
    let object_read = runtime_helper("helper::object_read");
    let registered = crate::gc_types::RuntimeModuleTypes::register(
        crate::runtime_artifact::ModuleKind::Runtime(
            crate::RuntimeSourceCompilationProfile::Portable,
        ),
    )
    .finalize_globals(crate::gc_types::GlobalLedger::new(), false, 0);
    let wasm_encoder::HeapType::Concrete(ordinary_object) = registered
        .globals()
        .schema()
        .reference_type::<crate::gc_types::OrdinaryObject>(
            crate::gc_types::GcNullability::NonNullable,
        )
        .heap_type
    else {
        panic!("OrdinaryObject uses a concrete registered type");
    };
    let inline_shape_field = crate::gc_types::OrdinaryObjectSchema::INLINE_SHAPE
        .ordinal()
        .raw();
    let mut next = imported_function_count_in_bytes(runtime.bytes());
    let mut verified_runtime = false;
    for payload in (|mut p: wasmparser::Parser| {
        p.set_features(crate::runtime_identity::required_wasm_features());
        p
    })(Parser::new(0))
    .parse_all(runtime.bytes())
    {
        let Payload::CodeSectionEntry(body) = payload.unwrap() else {
            continue;
        };
        if next == dynamic_body_index {
            let operators = crate::tests::emitted_operators(&body);
            let compact_read = operators
                .iter()
                .position(|op| {
                    matches!(
                        op,
                        Operator::StructGet {
                            struct_type_index,
                            field_index,
                        } if *struct_type_index == ordinary_object
                            && *field_index == inline_shape_field
                    )
                })
                .expect("dynamic_property_read probes inline-compact shape directly");
            let to_key_call = operators
                .iter()
                .position(|op| matches!(op, Operator::Call { function_index } if *function_index == to_key))
                .expect("dynamic_property_read retains ToPropertyKey fallback");
            let object_read_call = operators
                .iter()
                .position(|op| matches!(op, Operator::Call { function_index } if *function_index == object_read))
                .expect("dynamic_property_read retains object_read fallback");
            assert!(
                compact_read < to_key_call && compact_read < object_read_call,
                "compact raw-string own-data probe precedes key conversion and full lookup"
            );
            assert!(
                operators[compact_read..to_key_call]
                    .iter()
                    .any(|op| matches!(
                        op,
                        Operator::Br {
                            relative_depth: 1 | 2
                        }
                    )),
                "compact raw-string own-data hit exits before key conversion"
            );
            verified_runtime = true;
            break;
        }
        next += 1;
    }
    assert!(verified_runtime);
}

#[test]
fn indexed_callees_read_packed_elements_inline_and_keep_the_complete_get() {
    // A literal numeric key can supply its known Number tag directly.
    for source in [
        "var steps;function frame(row){return steps[0](row);} frame;",
        "var steps;function frame(row){var f=steps[1](row);return f;} frame;",
    ] {
        let artifact = emit_script(source).expect("indexed callee emits");
        Validator::new_with_features(crate::runtime_artifact::program_validation_features())
            .validate_all(&artifact.bytes)
            .expect("indexed callee guards preserve typed GC roots");
        let imports = runtime_imports(&artifact);
        let complete = imports
            .iter()
            .find_map(|(index, name)| name.contains("dynamic_property_read").then_some(*index))
            .unwrap_or_else(|| panic!("the complete Get remains linked: {imports:?}"));
        let names = function_names(&artifact);
        let mut index = imported_function_count(&artifact);
        let mut checked = 0;
        for payload in (|mut p: wasmparser::Parser| {
            p.set_features(crate::runtime_identity::required_wasm_features());
            p
        })(Parser::new(0))
        .parse_all(&artifact.bytes)
        {
            let Payload::CodeSectionEntry(body) = payload.unwrap() else {
                continue;
            };
            if names
                .get(&index)
                .is_some_and(|name| name.starts_with("js::frame#"))
            {
                let operators = crate::tests::emitted_operators(&body);
                let mut probes = 0;
                for (guard, window) in operators.windows(4).enumerate() {
                    let [tag, Operator::I32Const { value }, Operator::I32Eq, Operator::If { .. }] =
                        window
                    else {
                        continue;
                    };
                    let number = WasmRuntimeValueTag::Number as i32;
                    if *value != number
                        || !match tag {
                            Operator::LocalGet { .. } => true,
                            Operator::I32Const { value } => *value == number,
                            _ => false,
                        }
                    {
                        continue;
                    }
                    let end = branch_end(&operators, guard + 4);
                    // The probe's found word selects the complete Get.
                    let Some([Operator::LocalGet { .. }, Operator::I32Eqz, Operator::If { .. }]) =
                        operators.get(end + 1..end + 4)
                    else {
                        continue;
                    };
                    let branch = &operators[guard + 4..end];
                    assert!(branch
                        .iter()
                        .any(|op| matches!(op, Operator::ArrayGet { .. })));
                    assert!(
                        !branch.iter().any(|op| matches!(op, Operator::Call { .. })),
                        "a packed hit calls nothing"
                    );
                    let miss_end = branch_end(&operators, end + 4);
                    assert!(
                        operators[end + 4..miss_end].iter().any(
                            |op| matches!(op, Operator::Call { function_index } if *function_index == complete)
                        ),
                        "a miss takes the complete Get"
                    );
                    probes += 1;
                }
                assert_eq!(probes, 1, "the callee has one guarded packed read");
                checked += 1;
            }
            index += 1;
        }
        assert_eq!(checked, 1, "inspect the actual caller");
    }
}
