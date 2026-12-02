//! Native relocations are keyed by code-section ordinal. Dead bodies are
//! removed and surviving body ordinals are remapped consistently.
use super::*;

pub(super) fn rewrite(
    ordinals: &[Option<u32>],
    module: &mut Module,
    section: &wasmparser::CustomSectionReader<'_>,
) -> Result<bool, reencode::Error<String>> {
    match section.name() {
        crate::native_program_contexts::SECTION_NAME => {
            let contexts = crate::native_program_contexts::read(section.data()).map_err(user)?;
            let mut kept = Vec::new();
            for mut row in contexts {
                if let Some(new_body) = *ordinals
                    .get(row.body as usize)
                    .ok_or_else(|| user("metadata body is out of range"))?
                {
                    row.body = new_body;
                    kept.push(row);
                }
            }
            if let Some(section) = crate::native_program_contexts::section(&kept) {
                module.section(&section);
            }
        }
        crate::program_literal_operands::SECTION_NAME => {
            // Validate with the producer's versioned decoder, then copy the
            // surviving v1 records with their remapped body ordinal.
            let sites = crate::program_literal_operands::read(section.data()).map_err(user)?;
            let mut data = section.data()[..8].to_vec();
            let mut count = 0u32;
            for (row, record) in sites.iter().zip(section.data()[8..].chunks_exact(13)) {
                if let Some(new_body) = *ordinals
                    .get(row.body as usize)
                    .ok_or_else(|| user("metadata body is out of range"))?
                {
                    data.extend_from_slice(&new_body.to_le_bytes());
                    data.extend_from_slice(&record[4..]);
                    count += 1;
                }
            }
            if count > 0 {
                data[4..8].copy_from_slice(&count.to_le_bytes());
                module.section(&wasm_encoder::CustomSection {
                    name: section.name().into(),
                    data: data.into(),
                });
            }
        }
        _ => return Ok(false),
    }
    Ok(true)
}

pub(super) fn live_hints(
    maps: &Maps,
    section: &wasmparser::CustomSectionReader<'_>,
) -> Result<Vec<crate::branch_hints::BodySites>, reencode::Error<String>> {
    let reader = wasmparser::BinaryReader::new(section.data(), section.data_offset());
    let mut hints = Vec::new();
    for row in wasmparser::BranchHintSectionReader::new(reader)? {
        let row = row?;
        let ordinal = row
            .func
            .checked_sub(maps.first_defined)
            .ok_or_else(|| user("an imported function cannot have branch hints"))?;
        if let Some(new_ordinal) = *maps
            .body_ordinals
            .get(ordinal as usize)
            .ok_or_else(|| user("hint body is out of range"))?
        {
            let sites = row
                .hints
                .into_iter()
                .map(|hint| {
                    let hint = hint?;
                    Ok(crate::branch_hints::FunctionSite::new(
                        hint.func_offset,
                        hint.taken,
                    ))
                })
                .collect::<wasmparser::Result<Vec<_>>>()?;
            hints.extend(crate::branch_hints::BodySites::new(new_ordinal, sites));
        }
    }
    Ok(hints)
}
