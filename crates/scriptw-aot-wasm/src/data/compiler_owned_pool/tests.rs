use super::*;
use scriptw_front::{parse, ParseOptions};
use scriptw_intl::{IntlCompilationProfile, IntlDataSelection};
use wasm_encoder::{ConstExpr, DataSection, Module};

fn script(source: &str) -> ScriptIr {
    scriptw_ir::lower(&parse(source, ParseOptions::script()).unwrap())
        .script
        .unwrap()
}

fn prefix() -> CompilerOwnedPool {
    CompilerOwnedPool::collect(
        &BTreeMap::new(),
        &[],
        false,
        &IntlDataSelection::new(IntlCompilationProfile::Minimal),
    )
    .unwrap()
}

fn freeze(mut prefix: CompilerOwnedPool) -> Arc<CompilerOwnedPool> {
    prefix.0.bytes.freeze();
    prefix.0.pooled_code_unit_bytes.freeze();
    prefix.0.refs.freeze();
    Arc::new(prefix)
}

#[test]
fn program_appendices_share_the_exact_immutable_prefix_storage() {
    let prefix = freeze(prefix());
    let first = CompilerOwnedPool::collect_program(
        &prefix,
        &script("let first = 'first-local'; first;"),
        &BTreeMap::new(),
    )
    .unwrap();
    let second = CompilerOwnedPool::collect_program(
        &prefix,
        &script("let second = 'second-local'; second;"),
        &BTreeMap::new(),
    )
    .unwrap();
    let boundary = prefix.0.compiler_owned;
    for pool in [&first, &second] {
        assert!(Arc::ptr_eq(pool.shared_prefix.as_ref().unwrap(), &prefix));
        assert_eq!(
            pool.bytes[..boundary.static_bytes].as_ptr(),
            prefix.0.bytes[..].as_ptr()
        );
        assert_eq!(
            pool.pooled_code_unit_bytes[..boundary.code_unit_bytes].as_ptr(),
            prefix.0.pooled_code_unit_bytes[..].as_ptr()
        );
        assert!(std::ptr::eq(
            pool.refs.get("undefined").unwrap(),
            prefix.0.refs.get("undefined").unwrap()
        ));
        assert_eq!(pool.compiler_owned_boundary(), boundary);
        assert_eq!(
            pool.runtime_string_descriptors().unwrap(),
            prefix.0.runtime_string_descriptors().unwrap()
        );
    }
    assert_ne!(first.program_utf16_bytes(), second.program_utf16_bytes());
    assert!(first.pooled_string_index("second-local").is_err());
    assert!(second.pooled_string_index("first-local").is_err());
    assert!(prefix.0.pooled_string_index("first-local").is_err());
}

#[test]
fn program_strings_grow_only_the_utf16_image() {
    let prefix = freeze(prefix());
    let collect = |literal: &str| {
        CompilerOwnedPool::collect_program(
            &prefix,
            &script(&format!("let local = '{literal}'; local;")),
            &BTreeMap::new(),
        )
        .unwrap()
    };
    let short = collect("a short program-local literal");
    let long = collect(&"a long program-local literal ".repeat(64));
    assert_eq!(short.pooled_string_count(), long.pooled_string_count());
    assert!(long.program_utf16_bytes().len() > short.program_utf16_bytes().len());
    assert_eq!(
        long.program_metadata_bytes(),
        short.program_metadata_bytes(),
        "P metadata holds no encoding of its strings"
    );
}

#[test]
fn regexp_literals_and_static_constructors_copy_an_r_descriptor_once_into_p() {
    let mut prefix = prefix();
    let program = RegExpProgram::compile("a", "").unwrap();
    let descriptor = ValidatedRegExpProgram::from_program(&program).unwrap();
    prefix.0.queue_regexp_program(&program);
    prefix.0.append_regexp_programs();
    let runtime_reference = prefix.0.regexp_program(&program);
    prefix.0.compiler_owned = prefix.0.boundary();
    let runtime_bytes = prefix.0.bytes.as_slice().to_vec();
    let prefix = freeze(prefix);
    for source in [
        "var literal = /a/; literal;",
        "new RegExp('a', '');",
        "var literal = /a/; new RegExp('a', ''); /a/;",
    ] {
        let pool =
            CompilerOwnedPool::collect_program(&prefix, &script(source), &BTreeMap::new()).unwrap();
        let reference = pool.regexp_program(&program);
        let span = reference
            .metadata_span(&pool)
            .expect("P-owned descriptor span");
        assert_ne!(reference.payload(), runtime_reference.payload());
        assert_eq!(
            &pool.program_metadata_bytes()
                [span.start() as usize..(span.start() + span.length()) as usize],
            descriptor.bytes(),
            "literal/static constructor bytes and ordering must match native validation"
        );
        assert_eq!(
            pool.program_metadata_bytes()
                .windows(descriptor.bytes().len())
                .filter(|bytes| *bytes == descriptor.bytes())
                .count(),
            1,
            "literal and constructor must share one P copy: {source}"
        );
        assert_eq!(prefix.0.bytes.as_slice(), runtime_bytes.as_slice());
        assert!(runtime_reference.metadata_span(&pool).is_err());
    }
}

#[test]
fn shared_program_images_and_ordinals_match_fresh_collection_with_exact_utf16() {
    let prefix = freeze(prefix());
    for source in [
        "let local = 'undefined'; local;",
        "let local = '\\ud800\\u0000\\udfff'; local;",
        "let local = ['local-a', ['local-b', 'undefined']]; local;",
        "let local = /a(b)\\1/i; local;",
    ] {
        let script = script(source);
        let shared =
            CompilerOwnedPool::collect_program(&prefix, &script, &BTreeMap::new()).unwrap();
        let fresh = StringPool::collect(
            &script,
            &BTreeMap::new(),
            &[],
            false,
            &IntlDataSelection::new(IntlCompilationProfile::Minimal),
        )
        .unwrap();
        assert_eq!(
            shared.compiler_owned_boundary(),
            fresh.compiler_owned_boundary()
        );
        assert_eq!(shared.pooled_string_count(), fresh.pooled_string_count());
        assert_eq!(
            shared.runtime_string_descriptors().unwrap(),
            fresh.runtime_string_descriptors().unwrap()
        );
        assert_eq!(shared.program_utf16_bytes(), fresh.program_utf16_bytes());
        assert_eq!(
            shared.program_metadata_bytes(),
            fresh.program_metadata_bytes()
        );
        assert_eq!(shared.program_recipe_bytes(), fresh.program_recipe_bytes());
        let mut shared_data = DataSection::new();
        let mut fresh_data = DataSection::new();
        shared.append_program_data(&mut shared_data);
        fresh.append_program_data(&mut fresh_data);
        let mut shared_module = Module::new();
        let mut fresh_module = Module::new();
        shared_module.section(&shared_data);
        fresh_module.section(&fresh_data);
        assert_eq!(shared_module.finish(), fresh_module.finish());
        for name in ["undefined", "local", "local-a", "local-b"] {
            if let Ok(index) = fresh.pooled_string_index(name) {
                assert_eq!(
                    shared.pooled_string_index(name).unwrap().ordinal(),
                    index.ordinal()
                );
                assert_eq!(
                    shared.pooled_utf16_for_test(name),
                    fresh.pooled_utf16_for_test(name)
                );
            }
        }
    }
}

/// A module of R's data section as R holds it: emitted for the emitter's
/// private memory 0, then renumbered to the memory R defines.
fn runtime_data_module(prefix: &CompilerOwnedPool) -> Vec<u8> {
    use wasm_encoder::reencode::{Error, Reencode};
    struct Defined;
    impl Reencode for Defined {
        type Error = ();
        fn memory_index(&mut self, memory: u32) -> Result<u32, Error<()>> {
            assert_eq!(memory, 0, "R's data targets its private memory");
            Ok(crate::runtime_private_memory::RUNTIME_PRIVATE_MEMORY_INDEX)
        }
    }
    let mut data = DataSection::new();
    prefix.0.append_runtime_data(&mut data);
    let mut emitted = Module::new();
    emitted.section(&data);
    let mut module = Module::new();
    Defined
        .parse_core_module(&mut module, wasmparser::Parser::new(0), &emitted.finish())
        .unwrap();
    module.finish()
}

fn exact_bytes_for_corruption(prefix: &CompilerOwnedPool) -> Vec<u8> {
    runtime_data_module(prefix)
}

fn descriptor_payload_byte(bytes: &[u8], address: u32) -> usize {
    use wasmparser::{DataKind, Operator, Parser, Payload};
    let mut found = None;
    for payload in Parser::new(0).parse_all(bytes) {
        if let Payload::DataSection(section) = payload.unwrap() {
            for row in section {
                let row = row.unwrap();
                if let DataKind::Active {
                    memory_index: crate::runtime_private_memory::RUNTIME_PRIVATE_MEMORY_INDEX,
                    offset_expr,
                } = row.kind
                {
                    let mut operators = offset_expr.get_operators_reader();
                    let Operator::I32Const { value } = operators.read().unwrap() else {
                        panic!("constant R address");
                    };
                    assert!(matches!(operators.read().unwrap(), Operator::End) && operators.eof());
                    if let Some(displacement) = address
                        .checked_sub(value as u32)
                        .map(|n| n as usize)
                        .filter(|n| *n < row.data.len())
                    {
                        let payload_start = row.range.end - row.data.len();
                        assert!(
                            found.replace(payload_start + displacement).is_none(),
                            "descriptor has one actual active owner"
                        );
                    }
                }
            }
        }
    }
    found.expect("actual encoded R descriptor payload")
}

#[test]
fn canonical_prefix_admission_checks_actual_data_bytes_not_just_the_boundary() {
    let prefix = prefix();
    prefix
        .require_runtime_data(&runtime_data_module(&prefix))
        .unwrap();
    let mut wrong_bytes = exact_bytes_for_corruption(&prefix);
    // Retain the exact descriptor-byte corruption control across segment layouts.
    // Locate its actual encoded payload instead of rebuilding a parallel layout.
    let descriptors = prefix.0.runtime_string_descriptors().unwrap();
    let descriptor_byte = descriptor_payload_byte(&wrong_bytes, descriptors.address());
    wrong_bytes[descriptor_byte] ^= 1;
    assert!(prefix.require_runtime_data(&wrong_bytes).is_err());
    assert!(prefix
        .require_runtime_data(&Module::new().finish())
        .is_err());
}

#[test]
fn normalization_region_is_passive_and_active_fragments_preserve_exact_virtual_addresses() {
    use wasmparser::{DataKind, Operator, Parser, Payload};
    let cases: [(&[StandardBuiltinId], bool, bool); 3] = [
        (&[], false, false),
        (&[StandardBuiltinId::StringPrototypeNormalize], true, false),
        (
            &[
                StandardBuiltinId::StringPrototypeToLowerCase,
                StandardBuiltinId::StringPrototypeToUpperCase,
                StandardBuiltinId::StringPrototypeNormalize,
            ],
            true,
            true,
        ),
    ];
    for temporal in [false, true] {
        for (builtins, normalization, unicode_case) in cases {
            let prefix = CompilerOwnedPool::collect(
                &BTreeMap::new(),
                builtins,
                temporal,
                &IntlDataSelection::new(IntlCompilationProfile::Minimal),
            )
            .unwrap();
            let case_folding = prefix.0.regexp_case_folding_region();
            let folding = case_folding.offsets();
            assert!(!folding.is_empty());
            let properties = prefix.0.regexp_unicode_property_region();
            let property = properties.offsets();
            assert!(!property.is_empty());
            let case_region = prefix.0.unicode_case_region();
            let case = case_region.offsets();
            assert_eq!(!case.is_empty(), unicode_case);
            let region = prefix.0.normalization_image_region();
            let span = region.offsets();
            assert_eq!(region.length() > 0, normalization);
            let years = prefix.0.temporal_east_asian_year_region();
            let year = years.offsets();
            assert_eq!(year.len(), if temporal { 133_712 } else { 0 });

            let bytes = runtime_data_module(&prefix);
            let mut rows = Vec::new();
            for payload in Parser::new(0).parse_all(&bytes) {
                if let Payload::DataSection(section) = payload.unwrap() {
                    rows.extend(section.into_iter().map(Result::unwrap));
                }
            }
            assert_eq!(rows.len(), RUNTIME_DATA_SEGMENT_COUNT);
            for (segment, expected_span) in [
                (region.segment(), &span),
                (properties.segment(), &property),
                (years.segment(), &year),
                (case_folding.segment(), &folding),
                (case_region.segment(), &case),
            ] {
                assert!(matches!(
                    rows[segment.index() as usize].kind,
                    DataKind::Passive
                ));
                assert_eq!(
                    rows[segment.index() as usize].data,
                    &prefix.0.bytes[expected_span.clone()]
                );
            }
            assert!(matches!(
                &rows[PooledCodeUnits::DATA_SEGMENT.index() as usize].kind,
                DataKind::Passive
            ));
            let mut restored = vec![0u8; prefix.0.bytes.len()];
            let mut active_segments = 0;
            let mut active_bytes = 0;
            for row in &rows {
                if let DataKind::Active {
                    memory_index: crate::runtime_private_memory::RUNTIME_PRIVATE_MEMORY_INDEX,
                    offset_expr,
                } = &row.kind
                {
                    active_segments += 1;
                    let Operator::I32Const { value } =
                        offset_expr.get_operators_reader().read().unwrap()
                    else {
                        panic!("constant address");
                    };
                    let offset = value as usize - STATIC_DATA_OFFSET as usize;
                    let end = offset + row.data.len();
                    assert_eq!(offset, year.end);
                    for deferred in [&folding, &property, &case, &span, &year] {
                        assert!(
                            end <= deferred.start || offset >= deferred.end,
                            "no active copy may touch a deferred span, including zero placeholders"
                        );
                    }
                    restored[offset..end].copy_from_slice(row.data);
                    active_bytes += row.data.len();
                }
            }
            assert_eq!(
                active_segments, 1,
                "only the trailing metadata segment is active"
            );
            assert_eq!(
                active_bytes
                    + folding.len()
                    + property.len()
                    + case.len()
                    + span.len()
                    + year.len(),
                restored.len()
            );
            restored[folding.clone()]
                .copy_from_slice(rows[case_folding.segment().index() as usize].data);
            restored[property.clone()]
                .copy_from_slice(rows[properties.segment().index() as usize].data);
            restored[case.clone()]
                .copy_from_slice(rows[case_region.segment().index() as usize].data);
            restored[span.clone()].copy_from_slice(rows[region.segment().index() as usize].data);
            restored[year.clone()].copy_from_slice(rows[years.segment().index() as usize].data);
            assert_eq!(restored, &prefix.0.bytes[..]);
            prefix.require_runtime_data(&bytes).unwrap();
            for segment in [
                Some(case_folding.segment()),
                unicode_case.then_some(case_region.segment()),
                temporal.then_some(years.segment()),
            ]
            .into_iter()
            .flatten()
            {
                let mut corrupted = bytes.clone();
                let row = &rows[segment.index() as usize];
                let target_byte = row.range.end - row.data.len();
                corrupted[target_byte] ^= 1;
                assert!(
                    prefix.require_runtime_data(&corrupted).is_err(),
                    "passive segment {segment:?} bytes must be admitted exactly"
                );
            }
            assert_eq!(
                initial_memory_pages(prefix.0.bytes.len(), true),
                (align_heap_start(prefix.0.bytes.len()) + WASM_PAGE_SIZE).div_ceil(WASM_PAGE_SIZE)
            );
        }
    }
}

#[test]
fn build_prefix_round_trip_preserves_latin1_and_utf16_spans() {
    let selection = IntlDataSelection::new(IntlCompilationProfile::Minimal);
    let functions = BTreeMap::new();
    let original = CompilerOwnedPool::collect(
        &functions,
        &[StandardBuiltinId::StringPrototypeToLowerCase],
        false,
        &selection,
    )
    .unwrap();
    let encoded = CompilerOwnedPool::encode_build_prefix(&original.0).unwrap();
    let folding = original.0.regexp_case_folding_region().offsets();
    let property = original.0.regexp_unicode_property_region().offsets();
    let case = original.0.unicode_case_region().offsets();
    let norm = original.0.normalization_image_region().offsets();
    let year = original.0.temporal_east_asian_year_region().offsets();
    let static_parts = [
        &original.0.bytes[folding],
        &original.0.bytes[property],
        &original.0.bytes[case],
        &original.0.bytes[norm],
        &original.0.bytes[year.clone()],
        &original.0.bytes[year.end..],
    ];
    let restored = CompilerOwnedPool::from_build_prefix(
        &encoded,
        &original.0.pooled_code_unit_bytes[..],
        static_parts,
        original.0.compiler_owned_boundary(),
        &functions,
        &selection,
    )
    .unwrap();
    assert!(restored
        .0
        .pooled_code_units("undefined")
        .unwrap()
        .is_latin1());
    assert!(!restored.0.pooled_code_units("ς").unwrap().is_latin1());
    assert_eq!(
        restored.0.pooled_utf16_for_test("undefined"),
        original.0.pooled_utf16_for_test("undefined")
    );
    assert_eq!(restored.0.pooled_utf16_for_test("ς"), vec![0x03C2]);
    assert_eq!(
        restored.0.runtime_string_descriptors().unwrap(),
        original.0.runtime_string_descriptors().unwrap()
    );
}
