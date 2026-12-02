use super::*;
mod eager;
use crate::gc_types::ProgramLiteralIndex;
pub(super) use eager::ProgramArrayRecipes;
pub(crate) use eager::ProgramLiteralCount;

#[derive(Clone, Copy)]
pub(crate) enum ProgramStringDescriptorWord {
    LiteralByteOffset,
    UnitLength,
}

impl ProgramStringDescriptorWord {
    pub(crate) const ROW_BYTES: u32 = Self::UnitLength.byte_offset() + 4;
    pub(crate) const fn byte_offset(self) -> u32 {
        match self {
            Self::LiteralByteOffset => 0,
            Self::UnitLength => 4,
        }
    }
}

pub(crate) const LATIN1_LITERAL_OFFSET_FLAG: u32 = 1 << 31;
const MIN_LATIN1_UNITS: u32 = 128;

/// A compact P encodes long Latin-1 spans as one byte per unit. The high bit
/// of their offset selects widening in the P-owned resolver. Wide spans keep
/// their original representation and one direct Wasm data copy.
#[derive(Debug)]
pub(super) struct PackedProgramLiterals {
    pub(super) data: Vec<u8>,
    offsets: Vec<u32>,
}

#[derive(Clone, Copy)]
struct LiteralSpan {
    ordinal: usize,
    start: usize,
    end: usize,
}

enum LiteralWidth {
    Utf16,
    Latin1,
}

impl PackedProgramLiterals {
    fn new(pool: &StringPool) -> Option<Self> {
        let original = pool.program_utf16_bytes();
        if original.len() >= LATIN1_LITERAL_OFFSET_FLAG as usize {
            return None;
        }
        let boundary = pool.compiler_owned;
        let count = (pool.pooled_string_count() - boundary.strings) as usize;
        let mut spans = Vec::with_capacity(count);
        for (index, literal) in pool.program_pooled_string_initializers() {
            let start = literal.byte_offset as usize;
            let end = start + literal.length as usize * 2;
            assert!(end <= original.len());
            spans.push(LiteralSpan {
                ordinal: (index.ordinal() - boundary.strings) as usize,
                start,
                end,
            });
        }
        spans.sort_unstable_by_key(|span| (span.start, span.end));
        let mut wide = Vec::new();
        let mut narrow = Vec::new();
        let mut next_non_latin1 = None;
        for span in spans {
            if span.end - span.start < MIN_LATIN1_UNITS as usize * 2 {
                wide.push(span);
                continue;
            }
            // In ascending start order, the next wide unit answers every
            // overlapping range without scanning nested text another time.
            if next_non_latin1.is_none_or(|offset| offset < span.start) {
                next_non_latin1 = Some(
                    original[span.start..]
                        .chunks_exact(2)
                        .position(|unit| unit[1] != 0)
                        .map_or(original.len(), |index| span.start + index * 2),
                );
            }
            if next_non_latin1.is_some_and(|offset| offset >= span.end) {
                narrow.push(span);
            } else {
                wide.push(span);
            }
        }
        if narrow.is_empty() {
            return None;
        }
        let mut packed = Self {
            data: Vec::with_capacity(original.len()),
            offsets: vec![0; count],
        };
        packed.append_spans(original, &wide, LiteralWidth::Utf16)?;
        packed.append_spans(original, &narrow, LiteralWidth::Latin1)?;
        (packed.data.len() < original.len()).then_some(packed)
    }

    fn append_spans(
        &mut self,
        original: &[u8],
        spans: &[LiteralSpan],
        width: LiteralWidth,
    ) -> Option<()> {
        let (stride, offset_flag) = match width {
            LiteralWidth::Utf16 => (1, 0),
            LiteralWidth::Latin1 => (2, LATIN1_LITERAL_OFFSET_FLAG),
        };
        let (mut start, mut end, mut destination) = (0, 0, self.data.len());
        for span in spans {
            if span.start >= end {
                start = span.start;
                end = start;
                destination = self.data.len();
            }
            let offset = destination + (span.start - start) / stride;
            if offset >= LATIN1_LITERAL_OFFSET_FLAG as usize {
                return None;
            }
            self.offsets[span.ordinal] = offset as u32 | offset_flag;
            if span.end > end {
                let extra = &original[end..span.end];
                self.data.extend(extra.iter().copied().step_by(stride));
                end = span.end;
            }
        }
        Some(())
    }
}

/// Complete checked descriptors for the program half of the string pool.
/// Row `n` describes P-local literal ordinal `n`. Both encodings name the
/// owning P's passive literal segment and preserve the exact UTF-16 units.
pub(crate) struct ProgramStringDescriptorImage {
    bytes: Vec<u8>,
    count: u32,
}

impl ProgramStringDescriptorImage {
    pub(crate) const DATA_SEGMENT: u32 = 2;

    pub(crate) fn count(&self) -> u32 {
        self.count
    }

    pub(crate) fn emit_bounds(&self, function: &mut Function) {
        function.instruction(&Instruction::I32Const(0));
        function.instruction(&Instruction::I32Const(self.bytes.len() as i32));
    }

    pub(super) fn append_passive(&self, section: &mut wasm_encoder::DataSection) {
        assert_eq!(section.len(), Self::DATA_SEGMENT);
        section.passive(self.bytes.iter().copied());
    }
}

impl StringPool {
    pub(crate) fn with_packed_program_literals(mut self, enabled: bool) -> Self {
        if enabled {
            self.eager_program_literals = 0;
            self.packed_program_literals = PackedProgramLiterals::new(&self);
        }
        self
    }

    pub(crate) fn has_packed_program_literals(&self) -> bool {
        self.packed_program_literals.is_some()
    }

    /// Whether this pool has a P suffix, and so a P literal resolver to install.
    pub(crate) fn has_program_literals(&self) -> bool {
        self.pooled_string_count() > self.compiler_owned.strings
    }

    pub(crate) fn program_string_descriptor_image(&self) -> ProgramStringDescriptorImage {
        let boundary = self.compiler_owned;
        let count = self
            .pooled_string_count()
            .checked_sub(boundary.strings)
            .expect("program pool retains the complete runtime prefix");
        let byte_length = count
            .checked_mul(ProgramStringDescriptorWord::ROW_BYTES)
            .expect("program descriptor bytes fit the Wasm data domain");
        let utf16_bytes =
            u32::try_from(self.pooled_code_unit_bytes.len() - boundary.code_unit_bytes)
                .expect("program UTF-16 image fits the Wasm data domain");
        // The string map is not in ordinal order; place each row at its slot.
        let mut rows = vec![None; count as usize];
        for (ordinal, literal) in self.program_pooled_string_initializers() {
            let index = ProgramLiteralIndex::for_pool(self, ordinal)
                .expect("program initializer retains a checked P-local slot");
            let end = literal
                .length
                .checked_mul(2)
                .and_then(|length| literal.byte_offset.checked_add(length))
                .expect("descriptor UTF-16 slice fits the Wasm data domain");
            assert_eq!(literal.byte_offset % 2, 0);
            assert!(end <= utf16_bytes);
            let slot = &mut rows[index.ordinal() as usize];
            assert!(slot.is_none(), "one initializer per P literal slot");
            let offset = self
                .packed_program_literals
                .as_ref()
                .map_or(literal.byte_offset, |packed| {
                    packed.offsets[index.ordinal() as usize]
                });
            *slot = Some([offset, literal.length]);
        }
        let mut bytes = Vec::with_capacity(byte_length as usize);
        for row in rows {
            for word in row.expect("every P literal slot has its initializer") {
                bytes.extend_from_slice(&word.to_le_bytes());
            }
        }
        assert_eq!(bytes.len(), byte_length as usize);
        ProgramStringDescriptorImage { bytes, count }
    }
}

#[cfg(test)]
mod tests;
