use super::super::tests::{fixture as producer, SOURCE};
use super::*;
use scriptw_intl::{IntlCompilationProfile, IntlDataSelection};
use std::sync::OnceLock;

struct Fixture {
    metadata: Vec<u8>,
    intl: &'static [u8],
}
fn fixture() -> &'static Fixture {
    static FIXTURE: OnceLock<Fixture> = OnceLock::new();
    FIXTURE.get_or_init(|| {
        let selection = IntlDataSelection::new(IntlCompilationProfile::Minimal);
        let intl = Box::leak(
            selection
                .selected()
                .unwrap()
                .minimal_build_metadata(&SOURCE)
                .unwrap()
                .into_boxed_slice(),
        );
        Fixture {
            metadata: producer()
                .immutable_build_metadata(&selection, &SOURCE, intl)
                .unwrap(),
            intl,
        }
    })
}
fn decode(bytes: &[u8]) -> Option<Arc<BuildMetadata<'static>>> {
    let f = fixture();
    assert!(std::ptr::eq(bytes, &f.metadata[..]));
    // SAFETY: the complete fixture producer owns these unchanged outputs.
    let inputs = unsafe {
        RuntimeArtifactInputs::new(None).with_immutable_minimal_build(
            producer().package_bytes(),
            &SOURCE,
            f.intl,
            &f.metadata,
        )
    };
    BuildMetadata::decode(
        inputs.immutable_metadata().unwrap(),
        RuntimeSourceCompilationProfile::Portable,
    )
}
fn rejects(bytes: &[u8]) -> bool {
    BuildMetadata::parser_rejects(
        bytes,
        producer().package_bytes(),
        &SOURCE,
        RuntimeSourceCompilationProfile::Portable,
        fixture().intl,
    )
}
fn resign(mut bytes: Vec<u8>) -> Vec<u8> {
    let end = bytes.len() - 32;
    let digest = Sha256::digest(&bytes[..end]);
    bytes[end..].copy_from_slice(&digest);
    bytes
}

#[test]
fn receipt_metadata_preserves_complete_raw_layout_keys_and_actual_frame_views() {
    let f = fixture();
    let receipt = decode(&f.metadata).unwrap();
    assert_eq!(receipt.layout, *producer().runtime.layout());
    assert_eq!(receipt.wasm_digest, producer().runtime.wasm_sha256());
    for ((component, bytes), (name, expected)) in receipt.frames().into_iter().zip(
        IntlDataSelection::new(IntlCompilationProfile::Minimal)
            .compilation_data()
            .unwrap()
            .component_sections(),
    ) {
        assert_eq!(component.section_name(), name);
        assert_eq!(bytes, expected.as_ref());
    }
    let selection = IntlDataSelection::new(IntlCompilationProfile::Minimal);
    let identity = receipt.identity(&selection).unwrap().unwrap();
    assert_eq!(
        identity.digest(),
        cache::RuntimeIdentity::admit(&selection, RuntimeSourceCompilationProfile::Portable)
            .unwrap()
            .digest()
    );
    let runtime = receipt.into_runtime(&identity).unwrap();
    assert_eq!(runtime.bytes(), producer().wasm());
    assert_eq!(runtime.key(), producer().key());
    assert_eq!(
        runtime.immutable_build_package_digest(producer().package_bytes()),
        Some(Sha256::digest(producer().package_bytes()).into())
    );
    let copied = producer().package_bytes().to_vec();
    assert!(runtime.immutable_build_package_digest(&copied).is_none());
    assert_eq!(
        runtime.immutable_build_largest_body_bytes(),
        Some(receipt_largest_body())
    );
}
fn receipt_largest_body() -> usize {
    crate::runtime_identity::wasm_parser_with_compact_imports()
        .parse_all(producer().wasm())
        .filter_map(|payload| match payload.unwrap() {
            wasmparser::Payload::CodeSectionEntry(body) => Some(body.range().len()),
            _ => None,
        })
        .max()
        .unwrap()
}

#[test]
fn receipt_metadata_binds_canonical_pool_contents_not_only_dimensions() {
    let receipt = decode(&fixture().metadata).unwrap();
    let utf16 = &receipt.package[receipt.data[0].span.clone()];
    let data = RUNTIME_STATIC_SEGMENT_ORDER
        .into_iter()
        .flat_map(|index| {
            receipt.package[receipt.data[index].span.clone()]
                .iter()
                .copied()
        })
        .collect::<Vec<_>>();
    let data = data.as_slice();
    let calendar_offset = RUNTIME_STATIC_SEGMENT_ORDER
        .into_iter()
        .take_while(|index| *index != 3)
        .map(|index| receipt.data[index].span.len())
        .sum::<usize>();
    assert!(!receipt.data[3].span.is_empty());
    assert!(!receipt.data[4].span.is_empty());
    assert!(!receipt.data[5].span.is_empty());
    let unicode_case_offset = RUNTIME_STATIC_SEGMENT_ORDER
        .into_iter()
        .take_while(|index| *index != 5)
        .map(|index| receipt.data[index].span.len())
        .sum::<usize>();
    let selection = IntlDataSelection::new(IntlCompilationProfile::Minimal);
    let identity = receipt.identity(&selection).unwrap().unwrap();
    let runtime = receipt.into_runtime(&identity).unwrap();
    assert_eq!(
        runtime.admitted_compiler_pool_matches(utf16, data),
        Some(true)
    );
    let mut wrong = data.to_vec();
    wrong[0] ^= 1;
    assert_eq!(
        runtime.admitted_compiler_pool_matches(utf16, &wrong),
        Some(false)
    );
    let mut wrong_unicode_case = data.to_vec();
    wrong_unicode_case[unicode_case_offset] ^= 1;
    assert_eq!(
        runtime.admitted_compiler_pool_matches(utf16, &wrong_unicode_case),
        Some(false)
    );
    let mut wrong_calendar = data.to_vec();
    wrong_calendar[calendar_offset] ^= 1;
    assert_eq!(
        runtime.admitted_compiler_pool_matches(utf16, &wrong_calendar),
        Some(false)
    );
    assert_eq!(
        runtime.admitted_compiler_pool_matches(&utf16[..utf16.len() - 1], data),
        Some(false)
    );
}

#[test]
fn receipt_metadata_rejects_truncation_tampering_source_profile_and_overlapping_spans() {
    let f = fixture();
    for end in [0, 7, 8, 11, 44, f.metadata.len() - 33, f.metadata.len() - 1] {
        assert!(rejects(&f.metadata[..end]));
    }
    let mut wrong = f.metadata.clone();
    wrong[12] ^= 1;
    assert!(rejects(&wrong));
    assert!(rejects(&resign(wrong)));
    let mut previous_layout = f.metadata.clone();
    previous_layout[8..12].copy_from_slice(&29u32.to_le_bytes());
    assert!(rejects(&resign(previous_layout)));
    assert!(BuildMetadata::parser_rejects(
        &f.metadata,
        producer().package_bytes(),
        &SOURCE,
        RuntimeSourceCompilationProfile::NativeHost,
        f.intl
    ));
    assert!(BuildMetadata::parser_rejects(
        &f.metadata,
        producer().package_bytes(),
        &SOURCE,
        RuntimeSourceCompilationProfile::Portable,
        b"other metadata"
    ));
    let mut wrong = f.metadata.clone();
    let last_frame_start = wrong.len() - 32 - 50 + 2;
    wrong[last_frame_start..last_frame_start + 8].copy_from_slice(&u64::MAX.to_le_bytes());
    assert!(rejects(&resign(wrong)));
    let mut wrong = f.metadata.clone();
    let first_frame_start = wrong.len() - 32 - 12 * 50 + 2;
    let first = wrong[first_frame_start..first_frame_start + 8].to_vec();
    wrong[last_frame_start..last_frame_start + 8].copy_from_slice(&first);
    assert!(rejects(&resign(wrong)));
}

#[test]
fn receipt_metadata_rejects_missing_overlapping_and_unbounded_calendar_spans() {
    let metadata = &fixture().metadata;
    let span_bytes = 8 + 8 + 32;
    let frame_bytes = IntlDataComponent::ALL.len() * (2 + span_bytes);
    let data_start = metadata.len() - 32 - frame_bytes - RUNTIME_DATA_SEGMENT_COUNT * span_bytes;
    let calendar = data_start + 3 * span_bytes;

    let mut missing = metadata.to_vec();
    missing.drain(calendar..calendar + span_bytes);
    assert!(rejects(&resign(missing)));

    let mut outside = metadata.to_vec();
    outside[calendar..calendar + 8].copy_from_slice(&u64::MAX.to_le_bytes());
    assert!(rejects(&resign(outside)));

    let mut overlap = metadata.to_vec();
    let normalization = overlap[data_start + span_bytes..data_start + span_bytes + 16].to_vec();
    overlap[calendar..calendar + 16].copy_from_slice(&normalization);
    assert!(rejects(&resign(overlap)));

    let mut wrong_extent = metadata.to_vec();
    let bytes = u64::from_le_bytes(
        wrong_extent[calendar + 8..calendar + 16]
            .try_into()
            .unwrap(),
    );
    wrong_extent[calendar + 8..calendar + 16].copy_from_slice(&(bytes - 1).to_le_bytes());
    assert!(rejects(&resign(wrong_extent)));
}

#[test]
fn receipt_metadata_is_reused_only_through_the_unsafe_exact_producer_candidate() {
    let f = fixture();
    let metadata: &'static [u8] = &f.metadata;
    // SAFETY: all three arrays are unchanged outputs of the complete static
    // producer fixture; no caller/cache bytes or synthesized layout enter it.
    let inputs = unsafe {
        RuntimeArtifactInputs::new(None).with_immutable_minimal_build(
            producer().package_bytes(),
            &SOURCE,
            f.intl,
            metadata,
        )
    };
    let selection = inputs
        .intl_selection(&IntlCompilationProfile::Minimal)
        .unwrap();
    let runtime = inputs.admit_supplied_package(&selection).unwrap();
    assert!(runtime.build_admission.is_some());
    assert_eq!(runtime.key(), producer().key());
    let validated =
        crate::ValidatedRuntimeArtifact::new(runtime, IntlCompilationProfile::Minimal).unwrap();
    assert!(Arc::ptr_eq(
        validated.selection().compilation_data().unwrap(),
        selection.compilation_data().unwrap()
    ));
    let custom = IntlDataSelection::new(IntlCompilationProfile::Custom(
        scriptw_intl::CustomProfileId::parse("receipt-other-profile").unwrap(),
    ));
    assert!(decode(metadata)
        .unwrap()
        .identity(&custom)
        .unwrap()
        .is_none());
}

#[test]
fn portable_program_bytes_match_with_and_without_the_cargo_prefix() {
    let fixture = fixture();
    // SAFETY: these immutable slices are exact outputs of the checked test
    // producer, just like the Cargo-linked package and receipts.
    let inputs = unsafe {
        RuntimeArtifactInputs::new(None).with_immutable_minimal_build(
            producer().package_bytes(),
            &SOURCE,
            fixture.intl,
            &fixture.metadata,
        )
    };
    let cargo_selection = inputs
        .intl_selection(&IntlCompilationProfile::Minimal)
        .unwrap();
    let fast = inputs.admit_supplied_package(&cargo_selection).unwrap();
    let fresh_selection = IntlDataSelection::new(IntlCompilationProfile::Minimal);
    let fresh = &producer().runtime;
    assert!(fast.bytes() == fresh.bytes());
    assert!(fresh.build_admission.is_none());

    let parsed = scriptw_front::parse(
        r#"
            let sample = { text: "Café", length: 4 };
            let backref = /(\p{Letter})\1/iu;
            let computed = new RegExp(sample.text, "i");
            print(sample.text.normalize("NFD"));
            print(backref.test("aa"), computed.test(sample.text));
            print(Intl.supportedValuesOf("calendar").length);
            print(Temporal.PlainDate.from("2026-11-26").year);
        "#,
        scriptw_front::ParseOptions::script(),
    )
    .unwrap();
    let mut script = scriptw_ir::lower(&parsed).script.unwrap();
    crate::builtins::append_empty_dynamic_function_bodies(&mut script);
    let emit = |runtime: &Arc<RuntimeArtifact>, selection: &IntlDataSelection| {
        crate::emit::emit_script_module(
            &script,
            crate::arguments_protocol::ProgramLegacyReflectionAudit::Observable,
            crate::runtime_artifact::ModuleKind::Program(runtime),
            crate::PromiseRejectionPolicy::default(),
            selection,
            crate::profile::ProfileUse::None,
            crate::planning::ProgramPropertyAccess::Inline,
        )
        .unwrap()
        .artifact
        .bytes
    };
    let expected = emit(fresh, &fresh_selection);
    let actual = emit(&fast, &cargo_selection);
    assert!(fast.compiler_owned_pool.get().unwrap().is_ok());
    assert!(
        expected == actual,
        "the Cargo pool changed Portable P bytes"
    );
    wasmparser::Validator::new_with_features(crate::runtime_artifact::program_validation_features())
        .validate_all(&actual)
        .unwrap();
}
