//! Exact Rust Unicode case mappings built once, retaining the emitted row ABI.

use super::{PassiveDataSegment, StringPool, STATIC_DATA_OFFSET};
use icu_properties::{props, CodePointSetData};
use std::sync::OnceLock;

/// The exact virtual address range reserved by the sealed Unicode case
/// mapping and context-range tables. Bytes remain in the canonical arena for
/// address/identity admission but R installs them only on the first
/// non-fast-path String case conversion.
#[derive(Clone, Copy, Debug)]
pub(crate) struct UnicodeCaseRegion {
    start: u32,
    end: u32,
}
impl UnicodeCaseRegion {
    pub(super) const fn new(start: u32, end: u32) -> Self {
        Self { start, end }
    }
    pub(crate) const fn start(self) -> u32 {
        self.start
    }
    pub(crate) const fn end(self) -> u32 {
        self.end
    }
    pub(crate) const fn length(self) -> u32 {
        self.end - self.start
    }
    pub(crate) const fn segment(self) -> PassiveDataSegment {
        PassiveDataSegment::UnicodeCase
    }
    pub(super) fn offsets(self) -> std::ops::Range<usize> {
        (self.start - STATIC_DATA_OFFSET) as usize..(self.end - STATIC_DATA_OFFSET) as usize
    }
}

// Host and target std must describe the same Unicode mapping authority when
// cross-compiling. The generated file contains only the three version bytes.
const BUILD_UNICODE_VERSION: &[u8; 3] =
    include_bytes!(concat!(env!("OUT_DIR"), "/unicode-case-version.bin"));
const _: () = assert!(
    BUILD_UNICODE_VERSION[0] == char::UNICODE_VERSION.0
        && BUILD_UNICODE_VERSION[1] == char::UNICODE_VERSION.1
        && BUILD_UNICODE_VERSION[2] == char::UNICODE_VERSION.2
);

struct CaseMappingImage(&'static [u8]);

impl CaseMappingImage {
    const ROW_BYTES: usize = 16;

    const fn new(bytes: &'static [u8]) -> Self {
        assert!(bytes.len() % Self::ROW_BYTES == 0);
        assert!(bytes.len() / Self::ROW_BYTES <= u32::MAX as usize);
        Self(bytes)
    }

    fn bytes(&self) -> &'static [u8] {
        self.0
    }

    fn count(&self) -> u32 {
        (self.0.len() / Self::ROW_BYTES) as u32
    }
}

const LOWERCASE: CaseMappingImage = CaseMappingImage::new(include_bytes!(concat!(
    env!("OUT_DIR"),
    "/unicode-lowercase.bin"
)));
const UPPERCASE: CaseMappingImage = CaseMappingImage::new(include_bytes!(concat!(
    env!("OUT_DIR"),
    "/unicode-uppercase.bin"
)));

struct CaseContextRanges {
    cased: Vec<std::ops::RangeInclusive<u32>>,
    ignorable: Vec<std::ops::RangeInclusive<u32>>,
}

impl StringPool {
    fn extend_unicode_case_region(&mut self, start: u32, end: u32) {
        let start = self.unicode_case_region.map_or(start, |existing| {
            assert_eq!(
                existing.end, start,
                "Unicode case tables must be contiguous"
            );
            existing.start
        });
        self.unicode_case_region = Some(UnicodeCaseRegion { start, end });
    }

    pub(super) fn append_lowercase_tables(&mut self) {
        static RANGES: OnceLock<CaseContextRanges> = OnceLock::new();
        let ranges = RANGES.get_or_init(|| CaseContextRanges {
            cased: CodePointSetData::new::<props::Cased>()
                .iter_ranges()
                .collect(),
            ignorable: CodePointSetData::new::<props::CaseIgnorable>()
                .iter_ranges()
                .collect(),
        });
        self.align_bytes(8);
        let start = STATIC_DATA_OFFSET + self.bytes.len() as u32;
        self.lowercase_mapping_table_ptr = start;
        self.bytes.extend_from_slice(LOWERCASE.bytes());
        self.lowercase_mapping_count = LOWERCASE.count();
        self.cased_range_table_ptr = self.append_codepoint_ranges(&ranges.cased);
        self.cased_range_count = ranges.cased.len() as u32;
        self.case_ignorable_range_table_ptr = self.append_codepoint_ranges(&ranges.ignorable);
        self.case_ignorable_range_count = ranges.ignorable.len() as u32;
        let end = STATIC_DATA_OFFSET + self.bytes.len() as u32;
        self.extend_unicode_case_region(start, end);
    }

    pub(super) fn append_uppercase_tables(&mut self) {
        self.align_bytes(8);
        let start = STATIC_DATA_OFFSET + self.bytes.len() as u32;
        self.uppercase_mapping_table_ptr = start;
        self.bytes.extend_from_slice(UPPERCASE.bytes());
        self.uppercase_mapping_count = UPPERCASE.count();
        let end = STATIC_DATA_OFFSET + self.bytes.len() as u32;
        self.extend_unicode_case_region(start, end);
    }

    pub(crate) fn unicode_case_region(&self) -> UnicodeCaseRegion {
        self.unicode_case_region
            .or_else(|| {
                self.runtime_prefix()
                    .and_then(|prefix| prefix.unicode_case_region)
            })
            .unwrap_or_else(|| {
                let start = self.regexp_unicode_property_region().end();
                UnicodeCaseRegion { start, end: start }
            })
    }
}

#[cfg(test)]
mod tests;
