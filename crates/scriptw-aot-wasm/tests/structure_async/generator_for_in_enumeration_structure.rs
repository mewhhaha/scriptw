use super::host_schema::BindingCellLayout;
use scriptw_front::{parse, ParseOptions};
use scriptw_ir::{lower_with_host_surface_policy, HostSurfacePolicy};
use std::collections::BTreeMap;
use wasmparser::{
    ArrayType, CompositeInnerType, HeapType, Operator, Parser, Payload, StorageType, StructType,
    ValType, Validator, WasmFeatures,
};

fn concrete_reference(field: StorageType) -> Option<(bool, u32)> {
    let StorageType::Val(ValType::Ref(reference)) = field else {
        return None;
    };
    let HeapType::Concrete(index) = reference.heap_type() else {
        return None;
    };
    Some((reference.is_nullable(), index.as_module_index()?))
}

fn inspect_actual_enumeration_artifact(source: &str) {
    let parsed = parse(source, ParseOptions::script()).expect("actual ForIn source parses");
    let program = lower_with_host_surface_policy(&parsed, HostSurfacePolicy::Test262);
    let artifact =
        scriptw_aot_wasm::emit(&program).expect("checked complete ForIn reaches native emission");
    let mut features = WasmFeatures::default();
    for feature in [
        WasmFeatures::THREADS,
        WasmFeatures::MULTI_MEMORY,
        WasmFeatures::REFERENCE_TYPES,
        WasmFeatures::FUNCTION_REFERENCES,
        WasmFeatures::GC,
        WasmFeatures::EXCEPTIONS,
        WasmFeatures::TAIL_CALL,
        WasmFeatures::COMPACT_IMPORTS,
    ] {
        features.set(feature, true);
    }
    Validator::new_with_features(features).validate_all(&artifact.bytes)
        .expect("actual shared cursor, retained invocation cells and all continuation branches validate");
    let mut structures = BTreeMap::<u32, StructType>::new();
    let mut arrays = BTreeMap::<u32, ArrayType>::new();
    let mut next_type = 0;
    for payload in Parser::new(0).parse_all(&artifact.bytes) {
        if let Payload::TypeSection(reader) = payload.unwrap() {
            for group in reader {
                for ty in group.unwrap().types() {
                    match &ty.composite_type.inner {
                        CompositeInnerType::Struct(structure) => {
                            structures.insert(next_type, structure.clone());
                        }
                        CompositeInnerType::Array(array) => {
                            arrays.insert(next_type, array.clone());
                        }
                        CompositeInnerType::Func(_) | CompositeInnerType::Cont(_) => {}
                    }
                    next_type += 1;
                }
            }
        }
    }
    // Follow the actual appended BindingCell edge into the unique physical
    // cursor, accepted-key snapshot and canonical Set entries containing StoredValues.
    let owners = structures
        .iter()
        .filter_map(|(&cell, structure)| {
            let layout = BindingCellLayout::new(cell, structure)?;
            let cursor_edge = layout.for_in_record();
            if !cursor_edge.mutable {
                return None;
            }
            let (nullable, cursor) = concrete_reference(cursor_edge.element_type)?;
            let cursor_fields = &structures.get(&cursor)?.fields;
            if !nullable
                || cursor_fields.len() != 6
                || cursor_fields.iter().any(|field| !field.mutable)
                || cursor_fields[2].element_type.unpack() != ValType::I32
                || cursor_fields[5].element_type.unpack() != ValType::I64
                || !concrete_reference(cursor_fields[4].element_type)
                    .is_some_and(|(nullable, _)| nullable)
            {
                return None;
            }
            let (nullable, value) = concrete_reference(cursor_fields[0].element_type)?;
            if nullable || !layout.matches_stored_value(structures.get(&value)?) {
                return None;
            }
            let (nullable, keys) = concrete_reference(cursor_fields[1].element_type)?;
            if !nullable {
                return None;
            }
            let (nullable, visited) = concrete_reference(cursor_fields[3].element_type)?;
            let set = &structures.get(&visited)?.fields;
            if !nullable || set.len() != 8 || set[0].mutable {
                return None;
            }
            let (nullable, entries) = concrete_reference(set[1].element_type)?;
            if nullable || !set[1].mutable {
                return None;
            }
            let (nullable, entry) = concrete_reference(arrays.get(&entries)?.0.element_type)?;
            let entry = &structures.get(&entry)?.fields;
            if !nullable
                || entry.len() != 2
                || entry[0].mutable
                || concrete_reference(entry[0].element_type) != Some((false, value))
                || entry[1].element_type.unpack() != ValType::I64
            {
                return None;
            }
            let key_element = arrays.get(&keys)?.0;
            if !key_element.mutable
                || concrete_reference(key_element.element_type) != Some((false, value))
            {
                return None;
            }
            Some((cell, cursor))
        })
        .collect::<Vec<_>>();
    assert_eq!(
        owners.len(),
        1,
        "one native BindingCell/ForIn cursor topology"
    );
    let (cell, cursor) = owners[0];
    let mut cursor_new = 0;
    let mut cursor_read = [0; 6];
    let mut cursor_write = [0; 6];
    let mut edge_loads = 0;
    let mut edge_publications_and_retirements = 0;
    // Shared cursor helpers live in R; source activation edges live in P.
    let runtime = artifact
        .runtime()
        .expect("enumeration links the shared runtime");
    for payload in Parser::new(0)
        .parse_all(&artifact.bytes)
        .chain(Parser::new(0).parse_all(runtime.bytes()))
    {
        if let Payload::CodeSectionEntry(body) = payload.unwrap() {
            for instruction in body.get_operators_reader().unwrap() {
                match instruction.unwrap() {
                    Operator::StructNew { struct_type_index } if struct_type_index == cursor => {
                        cursor_new += 1
                    }
                    Operator::StructGet {
                        struct_type_index,
                        field_index,
                    } if struct_type_index == cursor => cursor_read[field_index as usize] += 1,
                    Operator::StructSet {
                        struct_type_index,
                        field_index,
                    } if struct_type_index == cursor => cursor_write[field_index as usize] += 1,
                    Operator::StructGet {
                        struct_type_index,
                        field_index: BindingCellLayout::FOR_IN_RECORD,
                    } if struct_type_index == cell => edge_loads += 1,
                    Operator::StructSet {
                        struct_type_index,
                        field_index: BindingCellLayout::FOR_IN_RECORD,
                    } if struct_type_index == cell => edge_publications_and_retirements += 1,
                    _ => {}
                }
            }
        }
    }
    assert!(
        cursor_new > 0,
        "native creation is an actual emitted consumer"
    );
    assert!(
        cursor_read.into_iter().all(|count| count > 0),
        "advance reads every persisted cursor field"
    );
    assert!(
        cursor_write.iter().all(|count| *count > 0),
        "native advance updates the cursor and publishes its lazy Set and compact state"
    );
    assert!(
        edge_loads > 0 && edge_publications_and_retirements > 1,
        "the exact original invocation cell publishes, resumes and retires its cursor"
    );
}

#[test]
fn full_head_body_and_proxy_regions_emit_the_same_valid_native_cursor() {
    inspect_actual_enumeration_artifact(include_str!(
        "../../../scriptw-engine/tests/fixtures/generator_for_in/regions.js"
    ));
}

#[test]
fn original_reference_and_pattern_heads_share_native_enumeration_and_retirement() {
    inspect_actual_enumeration_artifact(include_str!(
        "../../../scriptw-engine/tests/fixtures/generator_for_in/assignments.js"
    ));
}
