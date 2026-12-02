use super::*;
pub(super) fn subsection(
    encoder: &mut Encoder<'_>,
    names: &mut wasm_encoder::NameSection,
    name: wasmparser::Name<'_>,
) -> Result<(), reencode::Error<String>> {
    match name {
        wasmparser::Name::Function(reader) => {
            let mut map = wasm_encoder::NameMap::new();
            for row in reader {
                let row = row?;
                if let Some(index) = encoder.plan.function(row.index) {
                    let reusable_defined = encoder.plan.contexts.is_some()
                        && encoder.plan.reusable
                        && row.index >= encoder.plan.imported_functions;
                    if reusable_defined && row.name.starts_with("js::") {
                        // Stateless native bodies must not name one cached source owner.
                        map.append(index, &format!("js::native_function_{index}"));
                    } else if reusable_defined && row.name.starts_with("js-arguments-adapter::") {
                        map.append(
                            index,
                            &format!("js-arguments-adapter::native_function_{index}"),
                        );
                    } else {
                        map.append(index, row.name);
                    }
                }
            }
            if encoder.plan.contexts.is_some() {
                map.append(
                    encoder.plan.literal_helper(),
                    "scriptw::native_payload_literal",
                );
            }
            names.functions(&map);
            Ok(())
        }
        wasmparser::Name::Local(reader) => indirect(encoder, names, reader, false),
        wasmparser::Name::Label(reader) => indirect(encoder, names, reader, true),
        // No data segment remains in a split module. Exact raw source/data
        // provenance stays in its typed artifact and the fresh data images.
        wasmparser::Name::Data(_) => Ok(()),
        other => reencode::utils::parse_custom_name_subsection(encoder, names, other),
    }
}
fn indirect(
    encoder: &mut Encoder<'_>,
    names: &mut wasm_encoder::NameSection,
    reader: wasmparser::IndirectNameMap<'_>,
    labels: bool,
) -> Result<(), reencode::Error<String>> {
    let mut map = wasm_encoder::IndirectNameMap::new();
    for row in reader {
        let row = row?;
        let Some(index) = encoder.plan.function(row.index) else {
            continue;
        };
        let mut inner = wasm_encoder::NameMap::new();
        for entry in row.names {
            let entry = entry?;
            let shift = !labels
                && encoder.plan.contexts.as_ref().is_some_and(|contexts| {
                    row.index == encoder.plan.imported_functions + contexts.bootstrap_body
                });
            inner.append(entry.index + u32::from(shift), entry.name);
        }
        map.append(index, &inner);
    }
    if labels {
        names.labels(&map);
    } else {
        names.locals(&map);
    }
    Ok(())
}
