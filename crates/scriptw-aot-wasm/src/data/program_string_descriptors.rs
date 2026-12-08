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

/// Complete checked descriptors for the program half of the string pool.
/// Row `n` describes P-local literal ordinal `n`. Each row names the owning
/// P's passive literal segment with bit 31 set for 1-byte Latin-1 spans and
/// clear for 2-byte aligned UTF-16LE spans.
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
        }
        self
    }

    pub(crate) fn has_packed_program_literals(&self) -> bool {
        self.has_program_literals()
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
        let literal_bytes =
            u32::try_from(self.pooled_code_unit_bytes.len() - boundary.code_unit_bytes)
                .expect("program literal image fits the Wasm data domain");
        // The string map is not in ordinal order; place each row at its slot.
        let mut rows = vec![None; count as usize];
        for (ordinal, literal) in self.program_pooled_string_initializers() {
            let index = ProgramLiteralIndex::for_pool(self, ordinal)
                .expect("program initializer retains a checked P-local slot");
            let span_bytes = literal
                .byte_len()
                .expect("descriptor literal slice fits the Wasm data domain");
            let end = literal
                .byte_offset
                .checked_add(span_bytes)
                .expect("descriptor literal slice fits the Wasm data domain");
            assert!(literal.byte_offset < LATIN1_LITERAL_OFFSET_FLAG);
            if !literal.is_latin1() {
                assert_eq!(literal.byte_offset % 2, 0);
            }
            assert!(end <= literal_bytes);
            let slot = &mut rows[index.ordinal() as usize];
            assert!(slot.is_none(), "one initializer per P literal slot");
            *slot = Some([literal.tagged_offset(), literal.length]);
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
