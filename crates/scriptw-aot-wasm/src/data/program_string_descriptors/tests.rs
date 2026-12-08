use super::*;
use scriptw_ir::JS_STRING_SURROGATE_SENTINEL;

#[test]
fn descriptor_rows_keep_only_program_local_slots_and_utf16_spans() {
    let mut pool = StringPool::default();
    pool.intern_string("runtime\0\u{10000}");
    pool.intern_string("name");
    pool.compiler_owned = pool.boundary();
    let runtime = pool.pooled_code_unit_bytes.clone();
    let lone = format!("{JS_STRING_SURROGATE_SENTINEL}D800X{JS_STRING_SURROGATE_SENTINEL}DC00");
    let sources = [
        "".to_owned(),
        "\0program".to_owned(),
        "Ā\u{10000}".to_owned(),
        "zz-long-text".to_owned(),
        lone,
    ];
    for source in &sources {
        pool.intern_string(source);
    }
    pool.intern_string("name");
    let image = pool.program_string_descriptor_image();
    assert_eq!(image.count(), 5);
    assert_eq!(
        &pool.pooled_code_unit_bytes[..runtime.len()],
        runtime.as_slice()
    );
    let program = &pool.pooled_code_unit_bytes[runtime.len()..];
    let mut decoded = BTreeMap::new();
    for (ordinal, row) in image
        .bytes
        .chunks_exact(ProgramStringDescriptorWord::ROW_BYTES as usize)
        .enumerate()
    {
        let read = |word: ProgramStringDescriptorWord| {
            let start = word.byte_offset() as usize;
            u32::from_le_bytes(row[start..start + 4].try_into().unwrap())
        };
        let ordinal = ordinal as u32;
        let tagged_offset = read(ProgramStringDescriptorWord::LiteralByteOffset);
        let is_latin1 = (tagged_offset & LATIN1_LITERAL_OFFSET_FLAG) != 0;
        let start = (tagged_offset & !LATIN1_LITERAL_OFFSET_FLAG) as usize;
        let length = read(ProgramStringDescriptorWord::UnitLength) as usize;
        let units: Vec<u16> = if is_latin1 {
            program[start..start + length]
                .iter()
                .copied()
                .map(u16::from)
                .collect()
        } else {
            assert_eq!(start % 2, 0);
            program[start..start + length * 2]
                .chunks_exact(2)
                .map(|unit| u16::from_le_bytes([unit[0], unit[1]]))
                .collect()
        };
        assert!(decoded.insert(ordinal, (is_latin1, units)).is_none());
    }
    for source in &sources {
        let expected = StringPool::runtime_code_units_for_string(source);
        let expected_latin1 = expected.iter().all(|&unit| unit <= 0xFF);
        assert_eq!(
            decoded[&ProgramLiteralIndex::for_pool(
                &pool,
                pool.pooled_string_index(source).unwrap()
            )
            .unwrap()
            .ordinal()],
            (expected_latin1, expected)
        );
    }
    assert_eq!(
        decoded.keys().copied().collect::<Vec<_>>(),
        (0..5).collect::<Vec<_>>()
    );
    assert!(
        ProgramLiteralIndex::for_pool(&pool, pool.pooled_string_index("name").unwrap()).is_err()
    );
}

#[test]
fn runtime_dedup_only_program_has_a_complete_empty_descriptor_image() {
    let mut pool = StringPool::default();
    pool.intern_string("runtime only");
    pool.compiler_owned = pool.boundary();
    let prefix = pool.pooled_code_unit_bytes.clone();
    pool.intern_string("runtime only");
    let image = pool.program_string_descriptor_image();
    assert_eq!(image.count(), 0);
    assert!(image.bytes.is_empty());
    assert_eq!(pool.pooled_code_unit_bytes, prefix);
}

#[test]
fn independent_program_images_reuse_local_slots_without_sharing_bytes() {
    fn program(source: &str) -> StringPool {
        let mut pool = StringPool::default();
        pool.intern_string("same runtime prefix");
        pool.compiler_owned = pool.boundary();
        pool.intern_string(source);
        pool
    }
    fn local_literal(pool: &StringPool, image: &ProgramStringDescriptorImage) -> Vec<u8> {
        assert_eq!(image.count(), 1);
        let word = |word: ProgramStringDescriptorWord| {
            let start = word.byte_offset() as usize;
            u32::from_le_bytes(image.bytes[start..start + 4].try_into().unwrap())
        };
        assert_eq!(
            image.bytes.len(),
            ProgramStringDescriptorWord::ROW_BYTES as usize
        );
        assert_eq!(word(ProgramStringDescriptorWord::LiteralByteOffset), 0);
        let start = pool.compiler_owned_boundary().code_unit_bytes;
        let end = start + word(ProgramStringDescriptorWord::UnitLength) as usize * 2;
        pool.pooled_code_unit_bytes[start..end].to_vec()
    }
    let lone = format!("first\0{JS_STRING_SURROGATE_SENTINEL}D800");
    let first = program(&lone);
    let first_image = first.program_string_descriptor_image();
    let first_bytes = local_literal(&first, &first_image);
    let second = program("second\0\u{10000}");
    let second_image = second.program_string_descriptor_image();
    let second_bytes = local_literal(&second, &second_image);
    assert_ne!(first_bytes, second_bytes);
    assert_eq!(local_literal(&first, &first_image), first_bytes);
    assert_eq!(
        first_bytes,
        StringPool::runtime_code_units_for_string(&lone)
            .into_iter()
            .flat_map(u16::to_le_bytes)
            .collect::<Vec<_>>()
    );
    assert_eq!(
        second_bytes,
        StringPool::runtime_code_units_for_string("second\0\u{10000}")
            .into_iter()
            .flat_map(u16::to_le_bytes)
            .collect::<Vec<_>>()
    );
}

#[test]
fn packed_spans_preserve_nested_latin1_text_and_wide_code_units() {
    let mut pool = StringPool::default();
    pool.intern_string("runtime key");
    pool.compiler_owned = pool.boundary();
    let nested = "a\0ÿ".repeat(96);
    let enclosing = format!("function outer() {{ /* {nested} */ }}");
    let wide = format!("{nested}Ā{JS_STRING_SURROGATE_SENTINEL}D800");
    let names = [
        (&enclosing[..], true),
        (&nested, true),
        (&wide, false),
        ("ÿ", true),
    ];
    for (name, _) in names {
        pool.intern_string(name);
    }
    let uncompacted_size = pool.program_utf16_bytes().len();
    pool.compact_program_utf16();
    let pool = pool.with_packed_program_literals(true);
    let data = pool.program_utf16_bytes();
    assert!(data.len() < uncompacted_size);
    let image = pool.program_string_descriptor_image();
    let read_row = |name| {
        let slot = ProgramLiteralIndex::for_pool(&pool, pool.pooled_string_index(name).unwrap())
            .unwrap()
            .ordinal() as usize;
        let row = &image.bytes[slot * 8..][..8];
        (
            u32::from_le_bytes(row[..4].try_into().unwrap()),
            u32::from_le_bytes(row[4..].try_into().unwrap()) as usize,
        )
    };
    for (name, is_latin1) in names {
        let (tagged_offset, length) = read_row(name);
        assert_eq!(tagged_offset & LATIN1_LITERAL_OFFSET_FLAG != 0, is_latin1);
        let offset = (tagged_offset & !LATIN1_LITERAL_OFFSET_FLAG) as usize;
        let actual: Vec<_> = if is_latin1 {
            data[offset..offset + length]
                .iter()
                .copied()
                .map(u16::from)
                .collect()
        } else {
            assert_eq!(offset % 2, 0);
            data[offset..offset + length * 2]
                .chunks_exact(2)
                .map(|unit| u16::from_le_bytes([unit[0], unit[1]]))
                .collect()
        };
        assert_eq!(actual, StringPool::runtime_code_units_for_string(name));
    }
    let (outer_tagged, outer_len) = read_row(&enclosing);
    let (inner_tagged, inner_len) = read_row(&nested);
    let outer = outer_tagged & !LATIN1_LITERAL_OFFSET_FLAG;
    let inner = inner_tagged & !LATIN1_LITERAL_OFFSET_FLAG;
    assert!(outer < inner && inner + inner_len as u32 <= outer + outer_len as u32);
}
