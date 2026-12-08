use super::*;
use crate::gc_types::host::GcHostField;
use crate::heap::StoredPropertyAttributes;
use wasmtime_environ::{
    copying::CopyingTypeLayouts, EngineOrModuleTypeIndex, GcTypeLayouts, ModuleInternedTypeIndex,
    WasmFieldType, WasmHeapType, WasmRefType, WasmStorageType, WasmStructType, WasmValType,
};

#[test]
fn compact_records_preserve_the_emitted_host_schema_and_scalar_widths() {
    let (runtime, bytes) = encoded(ModuleKind::Runtime(
        crate::RuntimeSourceCompilationProfile::Portable,
    ));
    let (types, _, _) = declarations(&bytes);
    let schema = runtime.globals().schema();
    let value_index = schema.struct_type::<PropertyValue>().type_index().raw();
    let stored_index = schema.struct_type::<StoredValue>().type_index().raw();
    let deferred_index = schema
        .struct_type::<DeferredIntrinsicValue>()
        .type_index()
        .raw();
    let temporal_index = schema
        .struct_type::<DeferredTemporalNamespace>()
        .type_index()
        .raw();
    let intl_index = schema
        .struct_type::<DeferredIntlNamespace>()
        .type_index()
        .raw();
    let binary_index = schema
        .struct_type::<DeferredBinaryDataConstructor>()
        .type_index()
        .raw();
    let demand_index = schema
        .struct_type::<DeferredDemandConstructor>()
        .type_index()
        .raw();
    let error_index = schema
        .struct_type::<DeferredErrorConstructor>()
        .type_index()
        .raw();
    let date_index = schema
        .struct_type::<DeferredDateConstructor>()
        .type_index()
        .raw();
    let regexp_index = schema
        .struct_type::<DeferredRegExpConstructor>()
        .type_index()
        .raw();
    let legacy_arguments_index = schema
        .struct_type::<DeferredLegacyArguments>()
        .type_index()
        .raw();
    let realm_index = schema.struct_type::<RealmRecord>().type_index().raw();
    let reference = |index, nullable| {
        wasmparser::StorageType::Val(wasmparser::ValType::Ref(
            wasmparser::RefType::new(
                nullable,
                wasmparser::HeapType::Concrete(wasmparser::UnpackedIndex::Module(index)),
            )
            .unwrap(),
        ))
    };
    let base = &types[value_index as usize];
    assert!(!base.is_final);
    assert!(base.supertype_idx.is_none());
    let CompositeInnerType::Struct(base_fields) = &base.composite_type.inner else {
        panic!("PropertyValue must be the fieldless sum base");
    };
    assert!(base_fields.fields.is_empty());
    let mut alternatives = types
        .iter()
        .enumerate()
        .filter(|(_, ty)| {
            ty.supertype_idx.map(|parent| parent.unpack())
                == Some(wasmparser::UnpackedIndex::Module(value_index))
        })
        .map(|(index, ty)| {
            assert!(ty.is_final, "property value alternatives must be sealed");
            index as u32
        })
        .collect::<Vec<_>>();
    alternatives.sort_unstable();
    let mut expected = vec![
        stored_index,
        deferred_index,
        temporal_index,
        intl_index,
        binary_index,
        demand_index,
        error_index,
        date_index,
        regexp_index,
        legacy_arguments_index,
    ];
    expected.sort_unstable();
    assert_eq!(alternatives, expected);
    let CompositeInnerType::Struct(stored) = &types[stored_index as usize].composite_type.inner
    else {
        panic!("StoredValue must be the actual registered struct");
    };
    // The pinned copying collector has a 16-byte header/alignment and 4-byte
    // references. These declarations fit in 32 bytes without discarding bits.
    assert_eq!(
        stored
            .fields
            .iter()
            .map(|f| f.element_type)
            .collect::<Vec<_>>(),
        vec![
            wasmparser::StorageType::Val(wasmparser::ValType::I64),
            wasmparser::StorageType::Val(wasmparser::ValType::I32),
            wasmparser::StorageType::Val(wasmparser::ValType::Ref(wasmparser::RefType::EQREF)),
        ]
    );
    assert!(stored.fields.iter().all(|field| !field.mutable));
    assert_eq!(GcHostField::StoredScalar.definition().index(), 0);
    assert_eq!(GcHostField::StoredTag.definition().index(), 1);
    assert_eq!(GcHostField::StoredReference.definition().index(), 2);

    let CompositeInnerType::Struct(deferred) = &types[deferred_index as usize].composite_type.inner
    else {
        panic!("DeferredIntrinsicValue must be a registered struct");
    };
    assert_eq!(
        deferred
            .fields
            .iter()
            .map(|field| (field.element_type, field.mutable))
            .collect::<Vec<_>>(),
        vec![
            (reference(realm_index, false), false),
            (
                wasmparser::StorageType::Val(wasmparser::ValType::I32),
                false
            ),
            (reference(stored_index, true), true),
        ]
    );

    for recipe_index in [binary_index, demand_index, error_index] {
        let CompositeInnerType::Struct(recipe) = &types[recipe_index as usize].composite_type.inner
        else {
            panic!("constructor recipe must be a registered struct");
        };
        assert_eq!(
            recipe
                .fields
                .iter()
                .map(|field| (field.element_type, field.mutable))
                .collect::<Vec<_>>(),
            vec![
                (reference(realm_index, false), false),
                (
                    wasmparser::StorageType::Val(wasmparser::ValType::I32),
                    false
                )
            ]
        );
    }

    for recipe_index in [temporal_index, intl_index, date_index, regexp_index] {
        let CompositeInnerType::Struct(recipe) = &types[recipe_index as usize].composite_type.inner
        else {
            panic!("deferred family recipe must be a registered struct");
        };
        assert_eq!(
            recipe
                .fields
                .iter()
                .map(|field| (field.element_type, field.mutable))
                .collect::<Vec<_>>(),
            vec![(reference(realm_index, false), false)],
            "the recipe retains only its defining Realm, which owns canonical identity"
        );
    }
    let CompositeInnerType::Struct(realm) = &types[realm_index as usize].composite_type.inner
    else {
        panic!("RealmRecord must be a registered struct");
    };
    for field in [
        RealmRecordSchema::TEMPORAL_STATE.ordinal(),
        RealmRecordSchema::INTL_STATE.ordinal(),
        RealmRecordSchema::BINARY_DATA_STATE.ordinal(),
        RealmRecordSchema::ERROR_STATE.ordinal(),
        RealmRecordSchema::DATE_STATE.ordinal(),
        RealmRecordSchema::REGEXP_STATE.ordinal(),
    ] {
        let state = &realm.fields[field.raw() as usize];
        assert!(state.mutable);
        assert_eq!(
            state.element_type,
            wasmparser::StorageType::Val(wasmparser::ValType::I32)
        );
    }
    for field in [
        RealmRecordSchema::TEMPORAL_NAMESPACE.ordinal(),
        RealmRecordSchema::INTL_NAMESPACE.ordinal(),
    ] {
        let namespace = &realm.fields[field.raw() as usize];
        assert!(namespace.mutable);
        assert_eq!(namespace.element_type, reference(stored_index, true));
    }
    let intrinsics_index = schema.array_type::<IntrinsicTable>().type_index().raw();
    let CompositeInnerType::Array(intrinsics) =
        &types[intrinsics_index as usize].composite_type.inner
    else {
        panic!("canonical intrinsics must retain their registered array type");
    };
    assert_eq!(intrinsics.0.element_type, reference(stored_index, false));
    assert!(intrinsics.0.mutable);
    let intrinsics_edge = &realm.fields[RealmRecordSchema::INTRINSICS.ordinal().raw() as usize];
    assert_eq!(
        intrinsics_edge.element_type,
        reference(intrinsics_index, false)
    );
    assert!(!intrinsics_edge.mutable);

    let descriptor_index = schema
        .struct_type::<PropertyDescriptor>()
        .type_index()
        .raw();
    let CompositeInnerType::Struct(descriptor) =
        &types[descriptor_index as usize].composite_type.inner
    else {
        panic!("PropertyDescriptor must be the actual registered struct");
    };
    assert_eq!(descriptor.fields.len(), 4);
    assert!(descriptor.fields.iter().all(|field| field.mutable));
    assert_eq!(
        descriptor.fields[0].element_type,
        wasmparser::StorageType::Val(wasmparser::ValType::I32)
    );
    assert_eq!(
        descriptor.fields[1].element_type,
        reference(value_index, false)
    );
    for field in &descriptor.fields[2..] {
        assert_eq!(field.element_type, reference(stored_index, false));
    }
}

fn copying_struct_layout(types: &[SubType], index: u32) -> wasmtime_environ::GcStructLayout {
    let CompositeInnerType::Struct(record) = &types[index as usize].composite_type.inner else {
        panic!("the actual declaration must be a GC struct");
    };
    // Use the pinned product collector's implementation, preserving the
    // actual encoded field widths, nullability and reference edge kinds.
    let fields = record
        .fields
        .iter()
        .map(|field| {
            let element_type = match field.element_type {
                wasmparser::StorageType::Val(wasmparser::ValType::I32) => {
                    WasmStorageType::Val(WasmValType::I32)
                }
                wasmparser::StorageType::Val(wasmparser::ValType::I64) => {
                    WasmStorageType::Val(WasmValType::I64)
                }
                wasmparser::StorageType::Val(wasmparser::ValType::Ref(reference)) => {
                    let heap_type = match reference.heap_type() {
                        wasmparser::HeapType::Concrete(wasmparser::UnpackedIndex::Module(
                            index,
                        )) => {
                            let index_type = EngineOrModuleTypeIndex::Module(
                                ModuleInternedTypeIndex::from_u32(index),
                            );
                            match &types[index as usize].composite_type.inner {
                                CompositeInnerType::Struct(_) => {
                                    WasmHeapType::ConcreteStruct(index_type)
                                }
                                CompositeInnerType::Array(_) => {
                                    WasmHeapType::ConcreteArray(index_type)
                                }
                                unexpected => {
                                    panic!("unexpected concrete GC edge type: {unexpected:?}")
                                }
                            }
                        }
                        wasmparser::HeapType::Abstract {
                            ty: wasmparser::AbstractHeapType::Eq,
                            ..
                        } => WasmHeapType::Eq,
                        unexpected => panic!("unexpected GC heap type: {unexpected:?}"),
                    };
                    WasmStorageType::Val(WasmValType::Ref(WasmRefType {
                        nullable: reference.is_nullable(),
                        heap_type,
                    }))
                }
                unexpected => panic!("unexpected GC struct field: {unexpected:?}"),
            };
            WasmFieldType {
                element_type,
                mutable: field.mutable,
            }
        })
        .collect::<Vec<_>>()
        .into_boxed_slice();
    CopyingTypeLayouts
        .struct_layout(&WasmStructType { fields })
        .unwrap()
}

#[test]
fn date_recipe_and_realm_fit_the_actual_copying_collector_records() {
    let (runtime, bytes) = encoded(ModuleKind::Runtime(
        crate::RuntimeSourceCompilationProfile::Portable,
    ));
    let (types, _, _) = declarations(&bytes);
    let schema = runtime.globals().schema();
    let recipe = copying_struct_layout(
        &types,
        schema
            .struct_type::<DeferredDateConstructor>()
            .type_index()
            .raw(),
    );
    assert_eq!(recipe.size, 32);
    assert_eq!(recipe.align, 16);
    assert_eq!(recipe.fields.len(), 1);
    assert_eq!(recipe.fields[0].offset, 16);
    assert!(recipe.fields[0].is_gc_ref);

    let realm = copying_struct_layout(&types, schema.struct_type::<RealmRecord>().type_index().raw());
    assert_eq!(realm.size, 112);
    assert_eq!(realm.align, 16);
    assert_eq!(realm.fields.len(), 19);
    assert_eq!(realm.fields.len(), RealmRecord::FIELD_COUNT as usize);
    assert_eq!(
        realm.fields.iter().filter(|field| field.is_gc_ref).count(),
        11
    );
}

#[test]
fn compact_descriptor_word_keeps_every_kind_and_attribute_without_unknown_bits() {
    for enumerable in [false, true] {
        for configurable in [false, true] {
            for writable in [false, true] {
                let word = StoredPropertyAttributes::Data {
                    writable,
                    enumerable,
                    configurable,
                }
                .descriptor_word();
                assert_eq!(
                    snapshot_descriptor_flags(word.bits()),
                    Some((false, writable, enumerable, configurable))
                );
            }
            let word = StoredPropertyAttributes::Accessor {
                enumerable,
                configurable,
            }
            .descriptor_word();
            assert_eq!(
                snapshot_descriptor_flags(word.bits()),
                Some((true, false, enumerable, configurable))
            );
        }
    }
    for invalid in [16, 1 << 31, u32::MAX] {
        assert_eq!(snapshot_descriptor_flags(invalid), None);
    }
}

#[test]
fn prototype_edges_accept_only_the_sealed_actual_object_payload_family() {
    let (runtime, bytes) = encoded(ModuleKind::Runtime(
        crate::RuntimeSourceCompilationProfile::Portable,
    ));
    let (types, _, _) = declarations(&bytes);
    let schema = runtime.globals().schema();
    let base = schema.struct_type::<JavaScriptObject>().type_index().raw();
    let declaration = &types[base as usize];
    assert!(!declaration.is_final);
    assert!(declaration.supertype_idx.is_none());
    let CompositeInnerType::Struct(fields) = &declaration.composite_type.inner else {
        panic!("the actual object family has a fieldless struct base");
    };
    assert!(fields.fields.is_empty());
    let mut object_count = 0;
    for layout in GcLayout::ALL {
        let ty = &types[schema.layouts().layout_index(*layout) as usize];
        let object = layout.object_projection().is_some();
        let child = ty.supertype_idx.map(|index| index.unpack())
            == Some(wasmparser::UnpackedIndex::Module(base));
        assert_eq!(child, object, "{layout:?} must match its object projection");
        if object {
            object_count += 1;
            assert!(ty.is_final, "actual payload identity must stay sealed");
        }
    }
    assert!(object_count > 0);
    let index = schema.struct_type::<OrdinaryObject>().type_index().raw();
    let CompositeInnerType::Struct(object) = &types[index as usize].composite_type.inner else {
        panic!("ordinary object must retain its own header");
    };
    assert_eq!(
        object.fields[0].element_type,
        wasmparser::StorageType::Val(wasmparser::ValType::Ref(
            wasmparser::RefType::new(
                true,
                wasmparser::HeapType::Concrete(wasmparser::UnpackedIndex::Module(base)),
            )
            .unwrap()
        ))
    );
    assert!(object.fields[0].mutable);
    let compact_index = schema
        .struct_type::<ArrayCompactDataStorage>()
        .type_index()
        .raw();
    let CompositeInnerType::Struct(compact) = &types[compact_index as usize].composite_type.inner
    else {
        panic!("array compact storage retains its backing fields");
    };
    assert_eq!(compact.fields.len(), 2);
    let shape_index = schema.struct_type::<CompactDataShape>().type_index().raw();
    assert_eq!(
        compact.fields[0].element_type,
        wasmparser::StorageType::Val(wasmparser::ValType::Ref(
            wasmparser::RefType::new(
                false,
                wasmparser::HeapType::Concrete(wasmparser::UnpackedIndex::Module(shape_index))
            )
            .unwrap()
        ))
    );
    assert!(!compact.fields[0].mutable);
    let values_index = schema.array_type::<PackedValueTable>().type_index().raw();
    assert_eq!(
        compact.fields[1].element_type,
        wasmparser::StorageType::Val(wasmparser::ValType::Ref(
            wasmparser::RefType::new(
                false,
                wasmparser::HeapType::Concrete(wasmparser::UnpackedIndex::Module(values_index))
            )
            .unwrap()
        ))
    );
    assert!(!compact.fields[1].mutable);
    let CompositeInnerType::Array(values) = &types[values_index as usize].composite_type.inner
    else {
        panic!("packed value table must retain its exact registered array type");
    };
    assert_eq!(
        values.0.element_type,
        wasmparser::StorageType::Val(wasmparser::ValType::Ref(wasmparser::RefType::EQREF))
    );
    assert!(
        values.0.mutable,
        "packed eqref overwrites must retire strong edges"
    );
}

#[test]
fn inline_ordinary_symbol_array_compact_and_binding_cell_fit_copying_collector_records() {
    let (runtime, bytes) = encoded(ModuleKind::Runtime(
        crate::RuntimeSourceCompilationProfile::Portable,
    ));
    let (types, _, _) = declarations(&bytes);
    let schema = runtime.globals().schema();
    let index = |layout| schema.layouts().layout_index(layout);
    let fields = |layout| match &types[index(layout) as usize].composite_type.inner {
        CompositeInnerType::Struct(record) => record.fields.as_ref(),
        _ => panic!("{layout:?} is a GC struct"),
    };
    let reference = |layout, nullable| {
        wasmparser::StorageType::Val(wasmparser::ValType::Ref(
            wasmparser::RefType::new(
                nullable,
                wasmparser::HeapType::Concrete(wasmparser::UnpackedIndex::Module(index(layout))),
            )
            .unwrap(),
        ))
    };
    let eqref = wasmparser::StorageType::Val(wasmparser::ValType::Ref(wasmparser::RefType::EQREF));
    let storage_base = index(GcLayout::ObjectPropertyStorage);

    // 1. OrdinaryObject: 64 B inline-compact header with nullable PROPERTIES,
    //    nullable INLINE_SHAPE, and 4 mutable packed eqref slots SLOT0..3.
    let ordinary = fields(GcLayout::OrdinaryObject);
    assert_eq!(ordinary.len(), 11);
    assert_eq!(OrdinaryObjectSchema::PROTOTYPE.ordinal().raw(), 0);
    assert_eq!(OrdinaryObjectSchema::PROPERTIES.ordinal().raw(), 1);
    assert_eq!(OrdinaryObjectSchema::PRIVATE_ELEMENTS.ordinal().raw(), 2);
    assert_eq!(OrdinaryObjectSchema::INLINE_SHAPE.ordinal().raw(), 3);
    assert_eq!(OrdinaryObjectSchema::KEY_HASH_ID.ordinal().raw(), 4);
    assert_eq!(OrdinaryObjectSchema::EXTENSIBLE.ordinal().raw(), 5);
    assert_eq!(OrdinaryObjectSchema::IMMUTABLE_PROTOTYPE.ordinal().raw(), 6);
    assert_eq!(OrdinaryObjectSchema::SLOT0.ordinal().raw(), 7);
    assert_eq!(OrdinaryObjectSchema::SLOT1.ordinal().raw(), 8);
    assert_eq!(OrdinaryObjectSchema::SLOT2.ordinal().raw(), 9);
    assert_eq!(OrdinaryObjectSchema::SLOT3.ordinal().raw(), 10);
    assert_eq!(
        ordinary[0].element_type,
        reference(GcLayout::JavaScriptObject, true)
    );
    assert!(ordinary[0].mutable);
    assert_eq!(
        ordinary[1].element_type,
        reference(GcLayout::ObjectPropertyStorage, true)
    );
    assert!(ordinary[1].mutable);
    assert_eq!(
        ordinary[2].element_type,
        reference(GcLayout::PrivateElementTable, false)
    );
    assert!(ordinary[2].mutable);
    assert_eq!(
        ordinary[3].element_type,
        reference(GcLayout::CompactDataShape, true)
    );
    assert!(ordinary[3].mutable);
    assert_eq!(
        ordinary[4].element_type,
        wasmparser::StorageType::Val(wasmparser::ValType::I64)
    );
    assert!(ordinary[4].mutable);
    assert_eq!(
        ordinary[5].element_type,
        wasmparser::StorageType::Val(wasmparser::ValType::I32)
    );
    assert!(ordinary[5].mutable);
    assert_eq!(
        ordinary[6].element_type,
        wasmparser::StorageType::Val(wasmparser::ValType::I32)
    );
    assert!(!ordinary[6].mutable);
    for slot in &ordinary[7..11] {
        assert_eq!(slot.element_type, eqref);
        assert!(slot.mutable);
    }
    let ordinary_layout = copying_struct_layout(&types, index(GcLayout::OrdinaryObject));
    assert_eq!(ordinary_layout.size, 64);
    assert_eq!(ordinary_layout.align, 16);
    assert_eq!(ordinary_layout.fields.len(), 11);
    assert_eq!(
        ordinary_layout
            .fields
            .iter()
            .filter(|field| field.is_gc_ref)
            .count(),
        8
    );

    // 2. InlineSymbolPropertyStorage: 32 B sealed direct subtype of ObjectPropertyStorage.
    let inline_sym_ty = &types[index(GcLayout::InlineSymbolPropertyStorage) as usize];
    assert!(inline_sym_ty.is_final);
    assert_eq!(
        inline_sym_ty.supertype_idx.map(|parent| parent.unpack()),
        Some(wasmparser::UnpackedIndex::Module(storage_base))
    );
    let inline_sym = fields(GcLayout::InlineSymbolPropertyStorage);
    assert_eq!(inline_sym.len(), 4);
    assert_eq!(InlineSymbolPropertyStorageSchema::KEY0.ordinal().raw(), 0);
    assert_eq!(InlineSymbolPropertyStorageSchema::KEY1.ordinal().raw(), 1);
    assert_eq!(InlineSymbolPropertyStorageSchema::VALUE0.ordinal().raw(), 2);
    assert_eq!(InlineSymbolPropertyStorageSchema::VALUE1.ordinal().raw(), 3);
    assert_eq!(
        inline_sym[0].element_type,
        reference(GcLayout::SymbolValue, false)
    );
    assert!(!inline_sym[0].mutable);
    assert_eq!(
        inline_sym[1].element_type,
        reference(GcLayout::SymbolValue, true)
    );
    assert!(inline_sym[1].mutable);
    assert_eq!(inline_sym[2].element_type, eqref);
    assert!(!inline_sym[2].mutable);
    assert_eq!(inline_sym[3].element_type, eqref);
    assert!(inline_sym[3].mutable);
    let inline_sym_layout =
        copying_struct_layout(&types, index(GcLayout::InlineSymbolPropertyStorage));
    assert_eq!(inline_sym_layout.size, 32);
    assert_eq!(inline_sym_layout.align, 16);
    assert_eq!(inline_sym_layout.fields.len(), 4);
    assert_eq!(
        inline_sym_layout
            .fields
            .iter()
            .filter(|field| field.is_gc_ref)
            .count(),
        4
    );

    // 3. ArrayCompactDataStorage: 32 B sealed direct subtype of ObjectPropertyStorage
    //    holding (SHAPE, VALUES: PackedValueTable).
    let array_ty = &types[index(GcLayout::ArrayCompactDataStorage) as usize];
    assert!(array_ty.is_final);
    assert_eq!(
        array_ty.supertype_idx.map(|parent| parent.unpack()),
        Some(wasmparser::UnpackedIndex::Module(storage_base))
    );
    let array = fields(GcLayout::ArrayCompactDataStorage);
    assert_eq!(array.len(), 2);
    assert_eq!(ArrayCompactDataStorageSchema::SHAPE.ordinal().raw(), 0);
    assert_eq!(ArrayCompactDataStorageSchema::VALUES.ordinal().raw(), 1);
    assert_eq!(
        array[0].element_type,
        reference(GcLayout::CompactDataShape, false)
    );
    assert!(!array[0].mutable);
    assert_eq!(
        array[1].element_type,
        reference(GcLayout::PackedValueTable, false)
    );
    assert!(!array[1].mutable);
    let array_layout = copying_struct_layout(&types, index(GcLayout::ArrayCompactDataStorage));
    assert_eq!(array_layout.size, 32);
    assert_eq!(array_layout.align, 16);
    assert_eq!(array_layout.fields.len(), 2);
    assert_eq!(
        array_layout
            .fields
            .iter()
            .filter(|field| field.is_gc_ref)
            .count(),
        2
    );

    // 4. BindingCell: 80 B record with packed eqref VALUE at ordinal 0.
    let binding = fields(GcLayout::BindingCell);
    assert_eq!(binding.len(), 13);
    assert_eq!(BindingCellSchema::VALUE.ordinal().raw(), 0);
    assert_eq!(binding[0].element_type, eqref);
    assert!(binding[0].mutable);
    let binding_layout = copying_struct_layout(&types, index(GcLayout::BindingCell));
    assert_eq!(binding_layout.size, 80);
    assert_eq!(binding_layout.align, 16);
    assert_eq!(binding_layout.fields.len(), 13);
    assert_eq!(
        binding_layout
            .fields
            .iter()
            .filter(|field| field.is_gc_ref)
            .count(),
        9
    );
}

#[test]
fn legacy_activation_frame_and_bound_function_fit_copying_collector_records() {
    let (runtime, bytes) = encoded(ModuleKind::Runtime(
        crate::RuntimeSourceCompilationProfile::Portable,
    ));
    let (types, _, _) = declarations(&bytes);
    let schema = runtime.globals().schema();
    let index = |layout| schema.layouts().layout_index(layout);
    let fields = |layout| match &types[index(layout) as usize].composite_type.inner {
        CompositeInnerType::Struct(record) => record.fields.as_ref(),
        _ => panic!("{layout:?} is a GC struct"),
    };
    let eqref = wasmparser::StorageType::Val(wasmparser::ValType::Ref(wasmparser::RefType::EQREF));

    // LegacyActivationFrame: 80 B record with 15 fields and 6 mutable packed eqref ARG0..5 slots.
    let frame = fields(GcLayout::LegacyActivationFrame);
    assert_eq!(frame.len(), 15);
    assert_eq!(LegacyActivationFrameSchema::ARG0.ordinal().raw(), 9);
    assert_eq!(LegacyActivationFrameSchema::ARG1.ordinal().raw(), 10);
    assert_eq!(LegacyActivationFrameSchema::ARG2.ordinal().raw(), 11);
    assert_eq!(LegacyActivationFrameSchema::ARG3.ordinal().raw(), 12);
    assert_eq!(LegacyActivationFrameSchema::ARG4.ordinal().raw(), 13);
    assert_eq!(LegacyActivationFrameSchema::ARG5.ordinal().raw(), 14);
    for arg in &frame[9..15] {
        assert_eq!(arg.element_type, eqref);
        assert!(arg.mutable);
    }
    let frame_layout = copying_struct_layout(&types, index(GcLayout::LegacyActivationFrame));
    assert_eq!(frame_layout.size, 80);
    assert_eq!(frame_layout.align, 16);
    assert_eq!(frame_layout.fields.len(), 15);
    assert_eq!(
        frame_layout
            .fields
            .iter()
            .filter(|field| field.is_gc_ref)
            .count(),
        12
    );

    // BoundFunction: 48 B sealed subtype of JavaScriptObject with immutable nullable AnyGcRef THIS_VALUE.
    let bound_ty = &types[index(GcLayout::BoundFunction) as usize];
    assert!(bound_ty.is_final);
    assert_eq!(
        bound_ty.supertype_idx.map(|parent| parent.unpack()),
        Some(wasmparser::UnpackedIndex::Module(index(
            GcLayout::JavaScriptObject
        )))
    );
    let bound = fields(GcLayout::BoundFunction);
    assert_eq!(bound.len(), 7);
    assert_eq!(BoundFunctionSchema::THIS_VALUE.ordinal().raw(), 2);
    assert_eq!(bound[2].element_type, eqref);
    assert!(!bound[2].mutable);
    let bound_layout = copying_struct_layout(&types, index(GcLayout::BoundFunction));
    assert_eq!(bound_layout.size, 48);
    assert_eq!(bound_layout.align, 16);
    assert_eq!(bound_layout.fields.len(), 7);
    assert_eq!(
        bound_layout
            .fields
            .iter()
            .filter(|field| field.is_gc_ref)
            .count(),
        5
    );
}

#[test]
fn string_value_hierarchy_has_non_final_base_and_sealed_subtypes_under_copying_layouts() {
    let (runtime, bytes) = encoded(ModuleKind::Runtime(
        crate::RuntimeSourceCompilationProfile::Portable,
    ));
    let (types, _, _) = declarations(&bytes);
    let schema = runtime.globals().schema();
    let index = |layout| schema.layouts().layout_index(layout);
    let reference = |layout, nullable| {
        wasmparser::StorageType::Val(wasmparser::ValType::Ref(
            wasmparser::RefType::new(
                nullable,
                wasmparser::HeapType::Concrete(wasmparser::UnpackedIndex::Module(index(layout))),
            )
            .unwrap(),
        ))
    };

    let base_index = index(GcLayout::StringValue);
    let latin1_index = index(GcLayout::Latin1String);
    let utf16_index = index(GcLayout::Utf16String);

    let base_ty = &types[base_index as usize];
    assert!(
        !base_ty.is_final,
        "StringValue must remain a non-final base sum type"
    );
    assert!(base_ty.supertype_idx.is_none());
    let CompositeInnerType::Struct(base) = &base_ty.composite_type.inner else {
        panic!("StringValue must be a GC struct");
    };
    assert_eq!(base.fields.len(), 3);
    assert_eq!(StringValueSchema::RAW_KEY_HASH.ordinal().raw(), 0);
    assert_eq!(StringValueSchema::LENGTH.ordinal().raw(), 1);
    assert_eq!(StringValueSchema::ENTRY_HINT.ordinal().raw(), 2);
    assert_eq!(
        base.fields
            .iter()
            .map(|field| (field.element_type, field.mutable))
            .collect::<Vec<_>>(),
        vec![
            (wasmparser::StorageType::Val(wasmparser::ValType::I64), true),
            (
                wasmparser::StorageType::Val(wasmparser::ValType::I32),
                false
            ),
            (wasmparser::StorageType::Val(wasmparser::ValType::I32), true),
        ]
    );
    let base_layout = copying_struct_layout(&types, base_index);
    assert_eq!(base_layout.size, 32);
    assert_eq!(base_layout.align, 16);
    assert_eq!(base_layout.fields.len(), 3);
    assert_eq!(
        base_layout
            .fields
            .iter()
            .map(|field| field.offset)
            .collect::<Vec<_>>(),
        vec![16, 24, 28]
    );
    assert_eq!(
        base_layout
            .fields
            .iter()
            .filter(|field| field.is_gc_ref)
            .count(),
        0
    );

    let mut direct_subtypes = types
        .iter()
        .enumerate()
        .filter(|(_, ty)| {
            ty.supertype_idx.map(|parent| parent.unpack())
                == Some(wasmparser::UnpackedIndex::Module(base_index))
        })
        .map(|(ty_index, ty)| {
            assert!(ty.is_final, "StringValue subtypes must be sealed");
            ty_index as u32
        })
        .collect::<Vec<_>>();
    direct_subtypes.sort_unstable();
    let mut expected_subtypes = vec![latin1_index, utf16_index];
    expected_subtypes.sort_unstable();
    assert_eq!(direct_subtypes, expected_subtypes);

    // Under CopyingTypeLayouts (16 B header, 4 B GC ref, 16 B alignment):
    // 16 + 8 (RAW_KEY_HASH) + 4 (LENGTH) + 4 (ENTRY_HINT) + 4 (BYTES/UNITS) + 4 (OFFSET) = 40 B -> 48 B.
    // Payload itself is 24 B (fitting 32 B under an 8 B runtime header).
    for (subtype_index, backing_layout, host_fields) in [
        (
            latin1_index,
            GcLayout::ByteArray,
            [
                GcHostField::Latin1StringRawKeyHash,
                GcHostField::Latin1StringLength,
                GcHostField::Latin1StringEntryHint,
                GcHostField::Latin1StringBytes,
                GcHostField::Latin1StringOffset,
            ],
        ),
        (
            utf16_index,
            GcLayout::CodeUnitArray,
            [
                GcHostField::Utf16StringRawKeyHash,
                GcHostField::Utf16StringLength,
                GcHostField::Utf16StringEntryHint,
                GcHostField::Utf16StringUnits,
                GcHostField::Utf16StringOffset,
            ],
        ),
    ] {
        let CompositeInnerType::Struct(record) = &types[subtype_index as usize].composite_type.inner
        else {
            panic!("StringValue subtype must be a GC struct");
        };
        assert_eq!(record.fields.len(), 5);
        assert_eq!(
            record
                .fields
                .iter()
                .map(|field| (field.element_type, field.mutable))
                .collect::<Vec<_>>(),
            vec![
                (wasmparser::StorageType::Val(wasmparser::ValType::I64), true),
                (
                    wasmparser::StorageType::Val(wasmparser::ValType::I32),
                    false
                ),
                (wasmparser::StorageType::Val(wasmparser::ValType::I32), true),
                (reference(backing_layout, false), false),
                (
                    wasmparser::StorageType::Val(wasmparser::ValType::I32),
                    false
                ),
            ]
        );
        for (ordinal, host_field) in host_fields.into_iter().enumerate() {
            assert_eq!(host_field.definition().index(), ordinal as u32);
        }
        let layout = copying_struct_layout(&types, subtype_index);
        assert_eq!(layout.size, 48);
        assert_eq!(layout.align, 16);
        assert_eq!(layout.fields.len(), 5);
        assert_eq!(
            layout
                .fields
                .iter()
                .map(|field| field.offset)
                .collect::<Vec<_>>(),
            vec![16, 24, 28, 32, 36]
        );
        assert_eq!(
            layout.fields.iter().filter(|field| field.is_gc_ref).count(),
            1
        );
        assert!(layout.fields[3].is_gc_ref);
    }
    assert_eq!(Latin1StringSchema::BYTES.ordinal().raw(), 3);
    assert_eq!(Latin1StringSchema::OFFSET.ordinal().raw(), 4);
    assert_eq!(Utf16StringSchema::UNITS.ordinal().raw(), 3);
    assert_eq!(Utf16StringSchema::OFFSET.ordinal().raw(), 4);
}
