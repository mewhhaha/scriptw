//! Share immutable program source slices without changing String identities.
use super::*;

impl StringPool {
    pub(super) fn compact_program_utf16(&mut self) {
        let boundary = self.compiler_owned;
        let original = &self.pooled_code_unit_bytes[boundary.code_unit_bytes..];
        let count = self.pooled_string_count() - boundary.strings;
        if count < 2 || original.is_empty() {
            return;
        }
        let mut strings: Vec<_> = self
            .refs
            .program_values()
            .filter(|entry| entry.index.ordinal() >= boundary.strings)
            .collect();
        strings.sort_unstable_by(|a, b| {
            a.code_units
                .is_latin1
                .cmp(&b.code_units.is_latin1)
                .then_with(|| b.code_units.length.cmp(&a.code_units.length))
                .then_with(|| a.index.ordinal().cmp(&b.index.ordinal()))
        });
        // Bound search work independently of the number of literals. Exhausting
        // the budget only appends exact bytes; it never changes string contents.
        let mut budget = original.len().saturating_mul(64).min(64 * 1024 * 1024);
        let mut packed = Vec::with_capacity(original.len());
        let mut offsets = vec![0; count as usize];
        let mut latin1_flags = vec![false; count as usize];
        let mut utf16_end = 0usize;
        let mut seen_latin1 = false;
        for entry in strings {
            let start = entry.code_units.byte_offset as usize - boundary.code_unit_bytes;
            let byte_len = entry
                .code_units
                .byte_len()
                .expect("pooled string byte length fits u32") as usize;
            let bytes = &original[start..start + byte_len];
            let slot = (entry.index.ordinal() - boundary.strings) as usize;
            let (offset, is_latin1) = if entry.code_units.is_latin1 {
                if !seen_latin1 {
                    utf16_end = packed.len();
                    seen_latin1 = true;
                }
                if let Some(rel) = unaligned_substring(&packed[utf16_end..], bytes, &mut budget) {
                    (utf16_end + rel, true)
                } else if utf16_end > 0 && !bytes.is_empty() {
                    let utf16_needle: Vec<u8> = bytes.iter().flat_map(|&b| [b, 0u8]).collect();
                    if let Some(found) =
                        aligned_substring(&packed[..utf16_end], &utf16_needle, &mut budget)
                    {
                        (found, false)
                    } else {
                        let offset = packed.len();
                        packed.extend_from_slice(bytes);
                        (offset, true)
                    }
                } else {
                    let offset = packed.len();
                    packed.extend_from_slice(bytes);
                    (offset, true)
                }
            } else {
                let offset = match aligned_substring(&packed, bytes, &mut budget) {
                    Some(offset) => offset,
                    None => {
                        if packed.len() % 2 != 0 {
                            packed.push(0);
                        }
                        let offset = packed.len();
                        packed.extend_from_slice(bytes);
                        offset
                    }
                };
                (offset, false)
            };
            let full_offset = u32::try_from(boundary.code_unit_bytes + offset)
                .expect("packed literal image retains the original Wasm byte domain");
            assert!(
                full_offset < LATIN1_LITERAL_OFFSET_FLAG,
                "packed literal byte offset exceeds tagged 31-bit offset domain"
            );
            offsets[slot] = full_offset;
            latin1_flags[slot] = is_latin1;
        }
        if packed.len() >= original.len() {
            return;
        }
        // No code has been emitted yet. Ordinals, metadata addresses and the
        // shared runtime prefix stay fixed; only final literal spans change.
        self.pooled_code_unit_bytes
            .replace_suffix(boundary.code_unit_bytes, packed);
        for entry in self.refs.program_values_mut() {
            if entry.index.ordinal() >= boundary.strings {
                let slot = (entry.index.ordinal() - boundary.strings) as usize;
                entry.code_units.byte_offset = offsets[slot];
                entry.code_units.is_latin1 = latin1_flags[slot];
            }
        }
    }
}

fn unaligned_substring(haystack: &[u8], needle: &[u8], budget: &mut usize) -> Option<usize> {
    if needle.is_empty() {
        return Some(0);
    }
    if needle.len() > haystack.len() || haystack.len() > *budget {
        return None;
    }
    *budget -= haystack.len();
    memchr::memmem::find(haystack, needle)
}

fn aligned_substring(haystack: &[u8], needle: &[u8], budget: &mut usize) -> Option<usize> {
    if needle.is_empty() {
        return Some(0);
    }
    let mut start = 0;
    loop {
        let remaining = haystack.len() - start;
        if needle.len() > remaining || remaining > *budget {
            return None;
        }
        *budget -= remaining;
        let found = start + memchr::memmem::find(&haystack[start..], needle)?;
        if found % 2 == 0 {
            return Some(found);
        }
        start = found + 1;
    }
}
