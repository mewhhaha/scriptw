#![cfg(test)]

use super::*;
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use wasm_encoder::{
    CodeSection, ConstExpr, CustomSection, DataSection, ExportKind, ExportSection, Function,
    FunctionSection, GlobalSection, GlobalType, ImportSection, Instruction, MemorySection,
    MemoryType, Module, TagKind, TagSection, TagType, TypeSection, ValType,
};

#[test]
fn immutable_minimal_identity_matches_full_frames_without_aliasing_custom_profiles() {
    let minimal =
        scriptw_intl::IntlDataSelection::new(scriptw_intl::IntlCompilationProfile::Minimal);
    let selected = minimal.compilation_data().unwrap();
    let full =
        RuntimeIdentity::from_selected(selected, crate::RuntimeSourceCompilationProfile::Portable);
    let cached =
        RuntimeIdentity::admit(&minimal, crate::RuntimeSourceCompilationProfile::Portable).unwrap();
    let again = RuntimeIdentity::admit(
        &scriptw_intl::IntlDataSelection::new(scriptw_intl::IntlCompilationProfile::Minimal),
        crate::RuntimeSourceCompilationProfile::Portable,
    )
    .unwrap();
    assert_eq!(full.digest(), cached.digest());
    assert_eq!(full.sections, cached.sections);
    assert_eq!(full.cache_key(&[17; 32]), cached.cache_key(&[17; 32]));
    assert_ne!(cached.cache_key(&[17; 32]), cached.cache_key(&[18; 32]));
    let native =
        RuntimeIdentity::admit(&minimal, crate::RuntimeSourceCompilationProfile::NativeHost)
            .unwrap();
    assert_ne!(cached.cache_key(&[17; 32]), native.cache_key(&[17; 32]));
    for (name, bytes) in &cached.sections {
        assert!(std::ptr::eq(bytes.as_ref(), again.sections[name].as_ref()));
    }
    let custom = scriptw_intl::CustomIntlProfile::for_services(
        scriptw_intl::CustomProfileId::parse("minimal-identity-control").unwrap(),
        &["ListFormat"],
    )
    .unwrap();
    let selection = scriptw_intl::IntlDataSelection::new(
        scriptw_intl::IntlCompilationProfile::CustomProjection(custom),
    );
    let custom =
        RuntimeIdentity::admit(&selection, crate::RuntimeSourceCompilationProfile::Portable)
            .unwrap();
    let custom_full = RuntimeIdentity::from_selected(
        selection.compilation_data().unwrap(),
        crate::RuntimeSourceCompilationProfile::Portable,
    );
    assert_eq!(custom.digest(), custom_full.digest());
    assert_eq!(custom.sections, custom_full.sections);
    assert_ne!(custom.digest(), cached.digest());
}

struct MemoryCache {
    compiler: Option<[u8; 32]>,
    entries: RefCell<HashMap<RuntimeArtifactCacheKey, Vec<u8>>>,
    identity_queries: Cell<u32>,
    loads: Cell<u32>,
    stores: Cell<u32>,
    removals: Cell<u32>,
}

impl MemoryCache {
    fn new() -> Self {
        Self {
            compiler: Some([17; 32]),
            entries: RefCell::new(HashMap::new()),
            identity_queries: Cell::new(0),
            loads: Cell::new(0),
            stores: Cell::new(0),
            removals: Cell::new(0),
        }
    }
}

impl RuntimeArtifactCache for MemoryCache {
    fn compiler_identity(&self) -> Option<&[u8; 32]> {
        self.identity_queries.set(self.identity_queries.get() + 1);
        self.compiler.as_ref()
    }

    fn load(&self, key: RuntimeArtifactCacheKey) -> Option<Vec<u8>> {
        assert!(
            self.compiler.is_some(),
            "absent identity must not read storage"
        );
        self.loads.set(self.loads.get() + 1);
        self.entries.borrow().get(&key).cloned()
    }

    fn store(&self, key: RuntimeArtifactCacheKey, entry: Vec<u8>) -> bool {
        assert!(
            self.compiler.is_some(),
            "absent identity must not write storage"
        );
        self.stores.set(self.stores.get() + 1);
        self.entries.borrow_mut().insert(key, entry);
        true
    }

    fn remove(&self, key: RuntimeArtifactCacheKey) {
        assert!(
            self.compiler.is_some(),
            "absent identity must not remove storage"
        );
        self.removals.set(self.removals.get() + 1);
        self.entries.borrow_mut().remove(&key);
    }
}

#[test]
fn absent_compiler_identity_emits_uncached_and_preserves_emitter_errors() {
    let identity = identity();
    for jobs in [
        std::num::NonZeroUsize::MIN,
        std::num::NonZeroUsize::new(4).unwrap(),
    ] {
        let mut cache = MemoryCache::new();
        cache.compiler = None;
        let runtime = fixture(Defect::None);
        let emitted = Cell::new(0);
        let actual = load_or_emit_with_jobs(&identity, Some(&cache), jobs, || {
            emitted.set(emitted.get() + 1);
            Ok(Arc::clone(&runtime))
        })
        .unwrap();
        assert!(
            Arc::ptr_eq(&actual, &runtime),
            "return the uncached producer's exact owner"
        );
        assert_eq!(emitted.get(), 1);
        assert_eq!(cache.identity_queries.get(), 1);
        assert!(cache.entries.borrow().is_empty());
        let error = EmitError::unsupported("deliberate uncached runtime emission failure");
        let actual = load_or_emit_with_jobs(&identity, Some(&cache), jobs, || {
            emitted.set(emitted.get() + 1);
            Err(error.clone())
        })
        .unwrap_err();
        assert_eq!(actual, error);
        assert_eq!(emitted.get(), 2);
        assert_eq!(cache.identity_queries.get(), 2);
        assert_eq!(
            (cache.loads.get(), cache.stores.get(), cache.removals.get()),
            (0, 0, 0)
        );
    }
}

#[test]
fn actual_cache_lookup_queries_one_identity_for_hits_misses_and_rejected_bodies() {
    let identity = identity();
    let key = identity.cache_key(&[17; 32]);
    let valid = fixture(Defect::None);
    for (entry, expected_emissions, expected_removals) in [
        (None, 1, 0),
        (Some(encode(&valid, key)), 0, 0),
        (Some(encode(&fixture(Defect::FunctionResult), key)), 1, 1),
    ] {
        let cache = MemoryCache::new();
        if let Some(entry) = entry {
            cache.entries.borrow_mut().insert(key, entry);
        }
        let emitted = Cell::new(0);
        let actual = load_or_emit(&identity, Some(&cache), || {
            emitted.set(emitted.get() + 1);
            Ok(Arc::clone(&valid))
        })
        .unwrap();
        assert_eq!(actual.bytes(), valid.bytes());
        assert_eq!(cache.identity_queries.get(), 1);
        assert_eq!(cache.loads.get(), 1);
        assert_eq!(emitted.get(), expected_emissions);
        assert_eq!(cache.stores.get(), expected_emissions);
        assert_eq!(cache.removals.get(), expected_removals);
        let entries = cache.entries.borrow();
        assert_eq!(entries.len(), 1);
        let admitted = decode(&entries[&key], key, &identity)
            .expect("original exact key and raw body admission remain required");
        assert_eq!(admitted.layout_admission.unwrap().0, LAYOUT_VERSION);
        assert_eq!(admitted.layout(), valid.layout());
        assert_eq!(admitted.bytes(), valid.bytes());
    }
}

fn identity() -> RuntimeIdentity {
    RuntimeIdentity::from_sections(
        BTreeMap::from([
            (
                INTL_ARTIFACT_IDENTITY_CUSTOM_SECTION,
                scriptw_intl::IntlCompilationBytes::Shared(Arc::<[u8]>::from(
                    &b"checked fixture"[..],
                )),
            ),
            (
                crate::RUNTIME_SOURCE_COMPILATION_PROFILE_CUSTOM_SECTION,
                scriptw_intl::IntlCompilationBytes::Shared(Arc::<[u8]>::from(&[0][..])),
            ),
        ]),
        crate::RuntimeSourceCompilationProfile::Portable,
        Arc::clone(
            scriptw_intl::IntlDataSelection::new(scriptw_intl::IntlCompilationProfile::Minimal)
                .compilation_data()
                .unwrap(),
        ),
    )
}

#[derive(Clone, Copy)]
enum Defect {
    None,
    FunctionResult,
    ExportKind,
    ForeignImport,
    ActiveCaseFoldingImage,
    ActiveUnicodeCaseImage,
    PostCalendarDataOffset,
    ActiveCalendarImage,
    CalendarImageLength,
    MissingCalendarImage,
    ExtraDataSegment,
    IntlIdentity,
}

#[test]
fn concurrent_cache_admission_rejects_invalid_bodies_and_rebuilds_checked_layout() {
    let identity = identity();
    let cache = MemoryCache::new();
    let key = identity.cache_key(cache.compiler_identity().unwrap());
    let invalid = fixture(Defect::FunctionResult);
    cache
        .entries
        .borrow_mut()
        .insert(key, encode(&invalid, key));
    let valid = fixture(Defect::None);
    let emitted = Cell::new(false);
    let admitted = load_or_emit_with_jobs(
        &identity,
        Some(&cache),
        std::num::NonZeroUsize::new(4).unwrap(),
        || {
            emitted.set(true);
            Ok(Arc::clone(&valid))
        },
    )
    .unwrap();
    assert!(emitted.get());
    assert_eq!(cache.removals.get(), 1);
    assert_eq!(admitted.bytes(), valid.bytes());
    let restored = decode_with_jobs(
        &cache.entries.borrow()[&key],
        key,
        &identity,
        std::num::NonZeroUsize::new(4).unwrap(),
    )
    .unwrap();
    assert_eq!(restored.bytes(), valid.bytes());
    assert_eq!(restored.layout(), valid.layout());
}

fn fixture(defect: Defect) -> Arc<RuntimeArtifact> {
    const PRIVATE: u32 = crate::runtime_private_memory::RUNTIME_PRIVATE_MEMORY_INDEX;
    let mut module = Module::new();
    let mut types = TypeSection::new();
    types.ty().function([], [ValType::I32]);
    types.ty().function([ValType::I32], []);
    module.section(&types);
    let mut imports = ImportSection::new();
    imports.import(
        if matches!(defect, Defect::ForeignImport) {
            "scriptw_runtime"
        } else {
            HOST_IMPORT_MODULE
        },
        "fixture",
        wasm_encoder::EntityType::Function(0),
    );
    // R imports the shared memory (0) and defines its private memory (1).
    imports.import(
        HOST_IMPORT_MODULE,
        crate::module::HOST_IMPORT_SHARED_MEMORY,
        wasm_encoder::EntityType::Memory(MemoryType {
            minimum: 1,
            maximum: Some(crate::module::STORE_MEMORY_CAP_PAGES),
            memory64: false,
            shared: true,
            page_size_log2: None,
        }),
    );
    module.section(&imports);
    let mut functions = FunctionSection::new();
    functions.function(0);
    module.section(&functions);
    let mut memories = MemorySection::new();
    memories.memory(MemoryType {
        minimum: 1,
        maximum: Some(crate::module::STORE_MEMORY_CAP_PAGES),
        memory64: false,
        shared: false,
        page_size_log2: None,
    });
    module.section(&memories);
    let tag_type = TagType {
        kind: TagKind::Exception,
        func_type_idx: 1,
    };
    let mut tags = TagSection::new();
    tags.tag(tag_type);
    module.section(&tags);
    let global_type = GlobalType {
        val_type: ValType::I32,
        mutable: true,
        shared: false,
    };
    let mut globals = GlobalSection::new();
    globals.global(global_type, &ConstExpr::i32_const(0));
    module.section(&globals);
    let mut exports = ExportSection::new();
    if matches!(defect, Defect::ExportKind) {
        exports.export("f1", ExportKind::Global, 0);
    } else {
        exports.export("f1", ExportKind::Func, 1);
    }
    exports.export("g0", ExportKind::Global, 0);
    exports.export("t0", ExportKind::Tag, 0);
    module.section(&exports);
    let mut body = Function::new([]);
    if matches!(defect, Defect::FunctionResult) {
        body.instruction(&Instruction::I64Const(7));
    } else {
        body.instruction(&Instruction::I32Const(7));
    }
    body.instruction(&Instruction::End);
    let mut code = CodeSection::new();
    code.function(&body);
    module.section(&code);
    let mut data = DataSection::new();
    data.passive([0, 0, 65, 0]);
    data.passive([11, 12]); // normalization image
    data.passive([21, 22, 23]); // Unicode property image
    if !matches!(defect, Defect::MissingCalendarImage) {
        if matches!(defect, Defect::ActiveCalendarImage) {
            data.active(PRIVATE, &ConstExpr::i32_const(0), [31, 32, 33, 34]);
        } else if matches!(defect, Defect::CalendarImageLength) {
            data.passive([31, 32, 33]);
        } else {
            data.passive([31, 32, 33, 34]); // Chinese/Dangi retained rows
        }
    }
    if matches!(defect, Defect::ActiveCaseFoldingImage) {
        data.active(
            PRIVATE,
            &ConstExpr::i32_const(STATIC_DATA_OFFSET as i32),
            [41, 42],
        );
    } else {
        data.passive([41, 42]); // RegExp case folding image
    }
    if matches!(defect, Defect::ActiveUnicodeCaseImage) {
        data.active(
            PRIVATE,
            &ConstExpr::i32_const(STATIC_DATA_OFFSET as i32 + 5),
            [51],
        );
    } else {
        data.passive([51]); // Unicode case image
    }
    data.active(
        PRIVATE,
        &ConstExpr::i32_const(
            STATIC_DATA_OFFSET as i32
                + 12
                + i32::from(matches!(defect, Defect::PostCalendarDataOffset)),
        ),
        [68],
    );
    if matches!(defect, Defect::ExtraDataSegment) {
        data.passive([]);
    }
    module.section(&data);
    module.section(&CustomSection {
        name: INTL_ARTIFACT_IDENTITY_CUSTOM_SECTION.into(),
        data: if matches!(defect, Defect::IntlIdentity) {
            &b"wrong fixture"[..]
        } else {
            &b"checked fixture"[..]
        }
        .into(),
    });
    module.section(&CustomSection {
        name: crate::RUNTIME_SOURCE_COMPILATION_PROFILE_CUSTOM_SECTION.into(),
        data: (&[0][..]).into(),
    });
    Arc::new(RuntimeArtifact::unadmitted_fixture(
        module.finish(),
        RuntimeLayout::new(
            1,
            vec![0],
            vec![global_type],
            vec![tag_type],
            PoolBoundary::from_runtime_cache(13, 4, 2).unwrap(),
        ),
    ))
}

#[test]
fn runtime_cache_reconstructs_calendar_rows_between_exact_active_fragments() {
    let runtime = fixture(Defect::None);
    let data = Parser::new(0)
        .parse_all(runtime.bytes())
        .find_map(|payload| match payload.unwrap() {
            Payload::DataSection(reader) => Some(
                reader
                    .into_iter()
                    .map(|row| row.unwrap().data.to_vec())
                    .collect::<Vec<_>>(),
            ),
            _ => None,
        })
        .unwrap();
    assert_eq!(data.len(), RUNTIME_DATA_SEGMENT_COUNT);
    let image = RUNTIME_STATIC_SEGMENT_ORDER
        .into_iter()
        .flat_map(|index| data[index].iter().copied())
        .collect::<Vec<_>>();
    assert_eq!(image, [41, 42, 21, 22, 23, 51, 11, 12, 31, 32, 33, 34, 68]);
    let identity = identity();
    let key = identity.cache_key(&[17; 32]);
    let admitted = decode(&encode(&runtime, key), key, &identity).unwrap();
    assert_eq!(admitted.layout.pool.static_len(), image.len());
}

#[test]
fn runtime_cache_round_trip_reconstructs_the_encoded_types_and_pool() {
    let identity = identity();
    let cache = MemoryCache::new();
    let key = identity.cache_key(cache.compiler_identity().unwrap());
    let runtime = fixture(Defect::None);
    let restored = decode(&encode(&runtime, key), key, &identity).expect("valid entry");
    assert!(runtime.layout_admission.is_none());
    assert_eq!(restored.layout_admission.unwrap().0, LAYOUT_VERSION);
    assert_eq!(
        restored.source_compilation_profile(),
        crate::RuntimeSourceCompilationProfile::Portable
    );
    assert_eq!(
        crate::RuntimeSourceCompilationProfile::from_module(restored.bytes()).unwrap(),
        restored.source_compilation_profile()
    );
    assert_eq!(restored.bytes, runtime.bytes);
    assert_eq!(restored.key, runtime.key);
    assert_eq!(restored.layout, runtime.layout);
    let raw_digest: [u8; 32] = Sha256::digest(&runtime.bytes).into();
    assert_eq!(runtime.wasm_sha256(), raw_digest);
    assert_eq!(restored.wasm_sha256(), raw_digest);
    assert_ne!(restored.wasm_sha256(), *restored.key().as_bytes());
}

#[test]
fn previous_layout_runtime_cache_entry_is_replaced_before_current_entry_is_reused() {
    let identity = identity();
    let cache = MemoryCache::new();
    let key = identity.cache_key(cache.compiler_identity().unwrap());
    let runtime = fixture(Defect::None);
    let mut previous = encode(&runtime, key);
    let previous_version = 15u32;
    assert_ne!(LAYOUT_VERSION, previous_version);
    // Keep the current valid payload and key, and repair the checksum, so the
    // previous-version rejection cannot be supplied by another broken field.
    // This is an envelope control, not an old-GC-schema admission assertion.
    previous[MAGIC.len()..MAGIC.len() + 4].copy_from_slice(&previous_version.to_le_bytes());
    let digest_offset = previous.len() - DIGEST_BYTES;
    let digest = Sha256::digest(&previous[..digest_offset]);
    previous[digest_offset..].copy_from_slice(&digest);
    assert!(decode(&previous, key, &identity).is_none());
    cache.store(key, previous);

    let emissions = Cell::new(0);
    let replacement = load_or_emit(&identity, Some(&cache), || {
        emissions.set(emissions.get() + 1);
        Ok(runtime.clone())
    })
    .expect("a previous-layout entry falls back to the current producer");
    let current = load_or_emit(&identity, Some(&cache), || {
        panic!("the replacement is a valid current-layout cache hit")
    })
    .expect("the current-layout replacement admits without another emission");
    assert_eq!(emissions.get(), 1);
    assert_eq!(cache.removals.get(), 1);
    for admitted in [&replacement, &current] {
        assert_eq!(admitted.bytes, runtime.bytes);
        assert_eq!(admitted.key, runtime.key);
        assert_eq!(admitted.layout, runtime.layout);
    }
}

// Envelope controls preserve current payload/checksum; no old-schema native proof.
#[test]
fn abi6_runtime_cache_envelope_is_replaced_before_abi7_reuse() {
    let identity = identity();
    let cache = MemoryCache::new();
    let key = identity.cache_key(cache.compiler_identity().unwrap());
    let runtime = fixture(Defect::None);
    let mut previous = encode(&runtime, key);
    let previous_version = 6u32;
    assert_ne!(LAYOUT_VERSION, previous_version);
    // Keep the current valid payload and key, and repair the checksum, so the
    // previous-version rejection cannot be supplied by another broken field.
    // This is an envelope control, not an old-GC-schema admission assertion.
    previous[MAGIC.len()..MAGIC.len() + 4].copy_from_slice(&previous_version.to_le_bytes());
    let digest_offset = previous.len() - DIGEST_BYTES;
    let digest = Sha256::digest(&previous[..digest_offset]);
    previous[digest_offset..].copy_from_slice(&digest);
    assert!(decode(&previous, key, &identity).is_none());
    cache.store(key, previous);

    let emissions = Cell::new(0);
    let replacement = load_or_emit(&identity, Some(&cache), || {
        emissions.set(emissions.get() + 1);
        Ok(runtime.clone())
    })
    .expect("a previous-layout entry falls back to the current producer");
    let current = load_or_emit(&identity, Some(&cache), || {
        panic!("the replacement is a valid current-layout cache hit")
    })
    .expect("the current-layout replacement admits without another emission");
    assert_eq!(emissions.get(), 1);
    assert_eq!(cache.removals.get(), 1);
    for admitted in [&replacement, &current] {
        assert_eq!(admitted.bytes, runtime.bytes);
        assert_eq!(admitted.key, runtime.key);
        assert_eq!(admitted.layout, runtime.layout);
    }
}

#[test]
fn runtime_cache_rejects_corruption_truncation_stale_identity_and_trailing_bytes() {
    let identity = identity();
    let key = identity.cache_key(&[17; 32]);
    let runtime = fixture(Defect::None);
    let entry = encode(&runtime, key);
    for offset in [0, 8, 12, 44, 52, 60, 64, 72, entry.len() - 1] {
        let mut corrupt = entry.clone();
        corrupt[offset] ^= 1;
        assert!(
            decode(&corrupt, key, &identity).is_none(),
            "offset {offset}"
        );
    }
    for length in 0..104 {
        assert!(decode(&entry[..length], key, &identity).is_none());
    }
    assert!(decode(&entry[..entry.len() - 1], key, &identity).is_none());
    let mut trailing = entry.clone();
    trailing.push(0);
    assert!(decode(&trailing, key, &identity).is_none());
    assert!(decode(&entry, identity.cache_key(&[18; 32]), &identity).is_none());

    // Repair the checksum after changing the declared static-data boundary:
    // integrity alone must not admit a layout inconsistent with actual Wasm.
    let mut wrong_boundary = entry;
    wrong_boundary[44..52].copy_from_slice(&3u64.to_le_bytes());
    let digest_offset = wrong_boundary.len() - DIGEST_BYTES;
    let digest = Sha256::digest(&wrong_boundary[..digest_offset]);
    wrong_boundary[digest_offset..].copy_from_slice(&digest);
    assert!(decode(&wrong_boundary, key, &identity).is_none());
}

#[test]
fn runtime_cache_rejects_validly_checksummed_wrong_abi_or_unvalidated_wasm() {
    let identity = identity();
    let key = identity.cache_key(&[17; 32]);
    for defect in [
        Defect::FunctionResult,
        Defect::ExportKind,
        Defect::ForeignImport,
        Defect::ActiveCaseFoldingImage,
        Defect::ActiveUnicodeCaseImage,
        Defect::PostCalendarDataOffset,
        Defect::ActiveCalendarImage,
        Defect::CalendarImageLength,
        Defect::MissingCalendarImage,
        Defect::ExtraDataSegment,
        Defect::IntlIdentity,
    ] {
        assert!(decode(&encode(&fixture(defect), key), key, &identity).is_none());
    }
}

#[test]
fn runtime_cache_identity_binds_compiler_and_exact_admitted_sections() {
    let first = identity();
    let mut changed_sections = first.sections.clone();
    changed_sections.insert(
        INTL_SERVICE_SELECTION_CUSTOM_SECTION,
        scriptw_intl::IntlCompilationBytes::Shared(Arc::from(&b"services"[..])),
    );
    let services = RuntimeIdentity::from_sections(
        changed_sections.clone(),
        crate::RuntimeSourceCompilationProfile::Portable,
        Arc::clone(&first.compilation),
    );
    changed_sections.insert(
        INTL_ARTIFACT_IDENTITY_CUSTOM_SECTION,
        scriptw_intl::IntlCompilationBytes::Shared(Arc::from(&b"new data"[..])),
    );
    let data = RuntimeIdentity::from_sections(
        changed_sections,
        crate::RuntimeSourceCompilationProfile::Portable,
        Arc::clone(&first.compilation),
    );
    assert_ne!(first.cache_key(&[17; 32]), first.cache_key(&[18; 32]));
    assert_ne!(first.cache_key(&[17; 32]), services.cache_key(&[17; 32]));
    assert_ne!(services.cache_key(&[17; 32]), data.cache_key(&[17; 32]));
}

#[test]
fn runtime_cache_rejects_and_replaces_a_corrupt_entry_once() {
    let identity = identity();
    let cache = MemoryCache::new();
    let key = identity.cache_key(cache.compiler_identity().unwrap());
    let runtime = fixture(Defect::None);
    cache.store(key, vec![0, 1, 2, 3]);
    let replacements = Cell::new(0);
    let first = load_or_emit(&identity, Some(&cache), || {
        replacements.set(replacements.get() + 1);
        Ok(runtime.clone())
    })
    .unwrap();
    let second = load_or_emit(&identity, Some(&cache), || {
        panic!("a validated hit must not emit")
    })
    .unwrap();
    assert_eq!(replacements.get(), 1);
    assert_eq!(cache.removals.get(), 1);
    assert_eq!(first.bytes, second.bytes);
}

#[test]
fn runtime_cache_round_trips_real_minimal_and_selected_custom_runtimes_without_emission() {
    std::thread::Builder::new()
        .stack_size(64 * 1024 * 1024)
        .spawn(|| {
            let custom = scriptw_intl::CustomIntlProfile::for_services(
                scriptw_intl::CustomProfileId::parse("runtime-cache-list-only").unwrap(),
                &["ListFormat"],
            )
            .unwrap();
            for profile in [
                scriptw_intl::IntlCompilationProfile::Minimal,
                scriptw_intl::IntlCompilationProfile::CustomProjection(custom),
            ] {
                let selection = scriptw_intl::IntlDataSelection::new(profile);
                let identity = RuntimeIdentity::admit(
                    &selection,
                    crate::RuntimeSourceCompilationProfile::Portable,
                )
                .expect("Intl selection admitted");
                let emitted = super::super::emit_runtime_artifact(
                    &selection,
                    crate::RuntimeSourceCompilationProfile::Portable,
                )
                .expect("actual runtime emits");
                let cache = MemoryCache::new();
                let first = load_or_emit(&identity, Some(&cache), || Ok(emitted.clone())).unwrap();
                let second = load_or_emit(&identity, Some(&cache), || {
                    panic!("a real-runtime cache hit must not rebuild R")
                })
                .expect("actual runtime and typed layout reload");
                assert_eq!(first.bytes, second.bytes);
                assert_eq!(first.key, second.key);
                assert_eq!(first.layout, second.layout);
                let raw_digest: [u8; 32] = Sha256::digest(&emitted.bytes).into();
                assert_eq!(emitted.wasm_sha256(), raw_digest);
                assert_eq!(first.wasm_sha256(), raw_digest);
                assert_eq!(second.wasm_sha256(), raw_digest);
            }
        })
        .unwrap()
        .join()
        .unwrap();
}

#[test]
fn abi7_runtime_cache_entry_is_replaced_before_current_entry_is_reused() {
    let previous_version = 7u32;
    assert_previous_runtime_cache_entry_replaced(previous_version);
}

#[test]
fn abi8_runtime_cache_entry_is_replaced_before_host_prototype_layout_is_reused() {
    let previous_version = 8u32;
    assert_previous_runtime_cache_entry_replaced(previous_version);
}

#[test]
fn abi9_artifact_is_replaced_before_program_payload_layout_is_admitted() {
    let previous_version = 9u32;
    assert_previous_runtime_cache_entry_replaced(previous_version);
}

#[test]
fn abi10_runtime_is_replaced_before_shared_naming_and_regexp_helpers_are_admitted() {
    assert_previous_runtime_cache_entry_replaced(10);
}

#[test]
fn abi29_runtime_cache_is_replaced_before_lazy_calendar_rows_are_admitted() {
    assert_previous_runtime_cache_entry_replaced(29);
}

#[test]
fn abi32_runtime_cache_is_replaced_before_intrinsic_installation_rows_are_admitted() {
    assert_previous_runtime_cache_entry_replaced(32);
}

#[test]
fn abi33_runtime_cache_is_replaced_before_shared_packed_join_is_admitted() {
    assert_previous_runtime_cache_entry_replaced(33);
}

#[test]
fn abi34_runtime_cache_is_replaced_before_typed_numeric_callbacks_are_admitted() {
    assert_previous_runtime_cache_entry_replaced(34);
}

#[test]
fn abi35_runtime_cache_is_replaced_before_temporal_demand_initialization_is_admitted() {
    assert_previous_runtime_cache_entry_replaced(35);
}

#[test]
fn abi48_runtime_cache_is_replaced_before_typed_own_keys_are_admitted() {
    assert_previous_runtime_cache_entry_replaced(48);
}

#[test]
fn abi49_runtime_cache_is_replaced_before_shared_has_instance_is_admitted() {
    assert_previous_runtime_cache_entry_replaced(49);
}

#[test]
fn abi50_runtime_cache_is_replaced_before_typed_own_descriptors_are_admitted() {
    assert_previous_runtime_cache_entry_replaced(50);
}

#[test]
fn abi51_runtime_cache_is_replaced_before_for_in_visited_sets_are_admitted() {
    assert_previous_runtime_cache_entry_replaced(51);
}

fn assert_previous_runtime_cache_entry_replaced(previous_version: u32) {
    let identity = identity();
    let cache = MemoryCache::new();
    let key = identity.cache_key(cache.compiler_identity().unwrap());
    let runtime = fixture(Defect::None);
    let mut previous = encode(&runtime, key);
    assert_ne!(LAYOUT_VERSION, previous_version);
    // Keep the current valid payload and key, and repair the checksum, so the
    // previous-version rejection cannot be supplied by another broken field.
    // This is an envelope control, not an old-GC-schema admission assertion.
    previous[MAGIC.len()..MAGIC.len() + 4].copy_from_slice(&previous_version.to_le_bytes());
    let digest_offset = previous.len() - DIGEST_BYTES;
    let digest = Sha256::digest(&previous[..digest_offset]);
    previous[digest_offset..].copy_from_slice(&digest);
    assert!(decode(&previous, key, &identity).is_none());
    cache.store(key, previous);

    let emissions = Cell::new(0);
    let replacement = load_or_emit(&identity, Some(&cache), || {
        emissions.set(emissions.get() + 1);
        Ok(runtime.clone())
    })
    .expect("a previous-layout entry falls back to the current producer");
    let current = load_or_emit(&identity, Some(&cache), || {
        panic!("the replacement is a valid current-layout cache hit")
    })
    .expect("the current-layout replacement admits without another emission");
    assert_eq!(emissions.get(), 1);
    assert_eq!(cache.removals.get(), 1);
    for admitted in [&replacement, &current] {
        assert_eq!(admitted.bytes, runtime.bytes);
        assert_eq!(admitted.key, runtime.key);
        assert_eq!(admitted.layout, runtime.layout);
    }
}
