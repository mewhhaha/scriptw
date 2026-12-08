//! Isolated consumed projections; these are not emitted/admitted R artifacts.
use super::*;
use scriptw_aot_wasm::{GcHostField, GcHostLayout};
use wasmtime::{
    ArrayRef, ArrayRefPre, FieldType, HeapType, Mutability, RefType, StorageType, StructRef,
    StructRefPre, StructType, ValType,
};

pub(super) fn store() -> WasmtimeStore<WasmHostState> {
    let engine = shared_wasm_engine().unwrap();
    let realm = RealmBuilder::new().build();
    let mut store = WasmtimeStore::new(
        &engine,
        WasmHostState {
            user_data: None,
            embedding: None,
            weak: wasm_gc_weak_host::WeakGcState::default(),
            native_source_compiler: None,
            native_template_instances: Default::default(),
            monotonic_clock_origin: realm.host_clock().monotonic_instant(),
            realm,
            output_events: WasmOutputEvents::DelegateOnly,
            intl_kernel: shared_embedded_intl_kernel().unwrap().into(),
            can_block: false,
            shared_memory_backing: None,
            async_waiters: WasmStoreAsyncWaiters::new(None),
            agent_group: None,
            agent_commands: None,
            agent_leaving: None,
            limits: WasmtimeStoreLimitsBuilder::new()
                .memory_size(WASM_STORE_MEMORY_CAP_BYTES)
                .build(),
        },
    );
    store.limiter(|s| &mut s.limits);
    store
}
fn reference(ty: StructType, nullable: bool) -> ValType {
    ValType::Ref(RefType::new(nullable, HeapType::ConcreteStruct(ty)))
}
fn string_types(engine: &WasmtimeEngine) -> (StructType, StructType) {
    // Minimal Wasm GC module defining:
    //   type 0: (array (mut i16)) -- CodeUnitArray
    //   type 1: (sub (struct (mut i64) i32 (mut i32))) -- StringValue
    //   type 2: (sub final 1 (struct (mut i64) i32 (mut i32) (ref 0) i32)) -- Utf16String
    //   type 3: (func (param (ref 1)) (result (ref null 2)))
    const TYPES: &[u8] = &[
        4, 0x5e, 0x77, 0x01, 0x50, 0x00, 0x5f, 0x03, 0x7e, 0x01, 0x7f, 0x00, 0x7f, 0x01, 0x4f,
        0x01, 0x01, 0x5f, 0x05, 0x7e, 0x01, 0x7f, 0x00, 0x7f, 0x01, 0x64, 0x00, 0x00, 0x7f, 0x00,
        0x60, 0x01, 0x64, 0x01, 0x01, 0x63, 0x02,
    ];
    const IMPORT: &[u8] = &[1, 1, b'm', 1, b'f', 0x00, 3];
    let mut wasm = b"\0asm\x01\0\0\0".to_vec();
    wasm.push(1);
    wasm.push(TYPES.len() as u8);
    wasm.extend_from_slice(TYPES);
    wasm.push(2);
    wasm.push(IMPORT.len() as u8);
    wasm.extend_from_slice(IMPORT);
    let module = WasmtimeModule::new(engine, &wasm).unwrap();
    let import = module.imports().next().unwrap();
    let WasmtimeExternType::Func(func) = import.ty() else {
        panic!("string subtype probe import is a function");
    };
    let source_string = func
        .params()
        .next()
        .unwrap()
        .as_ref()
        .unwrap()
        .heap_type()
        .as_concrete_struct()
        .unwrap()
        .clone();
    let utf16_string = func
        .results()
        .next()
        .unwrap()
        .as_ref()
        .unwrap()
        .heap_type()
        .as_concrete_struct()
        .unwrap()
        .clone();
    (source_string, utf16_string)
}
pub(super) fn signature(engine: &WasmtimeEngine) -> NativeGlobalScriptSignature {
    let (source_string, utf16_string) = string_types(engine);
    let opaque = |layout: GcHostLayout| {
        StructType::new(
            engine,
            (0..layout.field_count().unwrap())
                .map(|_| FieldType::new(Mutability::Const, StorageType::ValType(ValType::I32))),
        )
        .unwrap()
    };
    let realm = opaque(GcHostLayout::RealmRecord);
    let program = opaque(GcHostLayout::ProgramInstance);
    NativeGlobalScriptSignature::validate(wasmtime::FuncType::new(
        engine,
        [
            ValType::I32,
            reference(source_string, false),
            reference(realm, false),
            reference(program, false),
        ],
        [
            ValType::I32,
            ValType::I64,
            ValType::Ref(RefType::new(true, HeapType::Eq)),
            ValType::I32,
            ValType::I32,
            ValType::I32,
            reference(utf16_string, true),
        ],
    ))
    .unwrap()
}
pub(super) fn string(
    store: &mut WasmtimeStore<WasmHostState>,
    signature: &NativeGlobalScriptSignature,
    units: &[u16],
) -> Rooted<StructRef> {
    let length = i32::try_from(units.len()).unwrap();
    let values = units
        .iter()
        .map(|u| Val::I32(i32::from(*u)))
        .collect::<Vec<_>>();
    let pre = ArrayRefPre::new(&mut *store, signature.units.clone());
    let units = ArrayRef::new_fixed(&mut *store, &pre, &values).unwrap();
    let mut fields = vec![Val::I32(0); signature.string.fields().len()];
    fields[GcHostField::Utf16StringRawKeyHash.definition().index() as usize] = Val::I64(0);
    fields[GcHostField::Utf16StringLength.definition().index() as usize] = Val::I32(length);
    fields[GcHostField::Utf16StringEntryHint.definition().index() as usize] = Val::I32(-1);
    fields[GcHostField::Utf16StringUnits.definition().index() as usize] = Val::from(units);
    fields[GcHostField::Utf16StringOffset.definition().index() as usize] = Val::I32(0);
    let pre = StructRefPre::new(&mut *store, signature.string.clone());
    StructRef::new(&mut *store, &pre, &fields).unwrap()
}
pub(super) fn operands(
    store: &mut WasmtimeStore<WasmHostState>,
    signature: &NativeGlobalScriptSignature,
    units: &[u16],
) -> [Val; 4] {
    let source = string(store, signature, units);
    let mut allocate = |ty: &StructType| {
        let pre = StructRefPre::new(&mut *store, ty.clone());
        StructRef::new(&mut *store, &pre, &vec![Val::I32(0); ty.fields().len()]).unwrap()
    };
    let realm = allocate(&signature.realm);
    let program = allocate(&signature.program);
    [
        Val::I32(0),
        Val::from(source),
        Val::from(realm),
        Val::from(program),
    ]
}
