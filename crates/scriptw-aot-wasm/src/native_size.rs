//! Build-time size optimization of the executable view of a Portable program.
//! The producer's canonical Wasm owns template relocations, profiling information
//! and source-level diagnostics. Only the native code compiler receives this view.
use crate::{inspect_linked_program_metadata, runtime_artifact, RuntimeSourceCompilationProfile};
use std::collections::BTreeMap;
use std::path::Path;
use wasm_encoder::{Module, NameMap, NameSection, RawSection};
use wasmparser::{CustomSectionReader, Encoding, KnownCustom, Name, Parser, Payload, Validator};

mod allocation;
pub(crate) use allocation::outline_with_min_sites as outline_allocations_with_min_sites;
mod process;

const VALUE_ARRAY_HELPER_PREFIX: &str = "helper::value_array_";
const LITERAL_ACCESS_HELPER_PREFIX: &str = "helper::literal_access_";
const OUTLINED_HELPER_PREFIXES: &[&str] =
    &[VALUE_ARRAY_HELPER_PREFIX, LITERAL_ACCESS_HELPER_PREFIX];

/// Fully validated executable input for native code generation. Keep canonical
/// producer Wasm for template extraction and any public raw-Wasm accessor.
pub struct NativeSizeOptimizedProgram(Vec<u8>);

impl NativeSizeOptimizedProgram {
    pub fn as_bytes(&self) -> &[u8] {
        &self.0
    }
}

/// Run the explicitly selected, trusted Binaryen wasm-opt executable at build
/// time. The host executing the resulting native image needs no optimizer.
pub fn optimize_native_program_for_size(
    canonical: &[u8],
    wasm_opt: &Path,
) -> Result<NativeSizeOptimizedProgram, String> {
    let mut validator =
        Validator::new_with_features(runtime_artifact::program_validation_features());
    let original_types = validator
        .validate_all(canonical)
        .map_err(|e| format!("invalid input Wasm: {e}"))?;
    let (profile, foreign) =
        inspect_linked_program_metadata(canonical).map_err(|e| e.to_string())?;
    if profile != RuntimeSourceCompilationProfile::Portable {
        return Err("size optimization requires a Portable program".into());
    }
    let (input, metadata, preserve_outlines) = native_input(canonical)?;
    let output = process::optimize(wasm_opt, &input, preserve_outlines)?;
    // reset retains canonical recursive type identities across both modules.
    validator.reset();
    let new_types = validator
        .validate_all(&output)
        .map_err(|e| format!("invalid optimized Wasm: {e}"))?;
    check_interface(&original_types, &new_types)?;
    let (new_metadata, _) = native_input_sections(&output, None)?;
    if metadata != new_metadata {
        return Err("wasm-opt changed Scriptw deployment metadata".into());
    }
    if inspect_linked_program_metadata(&output).map_err(|e| e.to_string())? != (profile, foreign) {
        return Err(
            "wasm-opt changed the source compilation or foreign module requirements".into(),
        );
    }
    if let Some(outlined) = allocation::outline(&output)? {
        validator.reset();
        let outlined_types = validator
            .validate_all(&outlined)
            .map_err(|error| format!("invalid allocation-outlined Wasm: {error}"))?;
        check_interface(&new_types, &outlined_types)?;
        return Ok(NativeSizeOptimizedProgram(outlined));
    }
    Ok(NativeSizeOptimizedProgram(output))
}

type Metadata<'a> = BTreeMap<&'a str, &'a [u8]>;

fn native_input(bytes: &[u8]) -> Result<(Vec<u8>, Metadata<'_>, bool), String> {
    let mut module = Module::new();
    let (metadata, preserve_outlines) = native_input_sections(bytes, Some(&mut module))?;
    Ok((module.finish(), metadata, preserve_outlines))
}

/// The native input omits coordinates into the original body/operator layout.
/// Independent deployment sections survive byte for byte, including standalone
/// Intl frames. Any new producer section must declare which ownership it has.
fn native_input_sections<'a>(
    bytes: &'a [u8],
    mut module: Option<&mut Module>,
) -> Result<(Metadata<'a>, bool), String> {
    let mut metadata = BTreeMap::new();
    let mut preserve_outlines = false;
    for payload in Parser::new(0).parse_all(bytes) {
        let payload = payload.map_err(|e| e.to_string())?;
        match &payload {
            Payload::Version { encoding, .. } if *encoding != Encoding::Module => {
                return Err("size optimization requires a core Wasm module".into());
            }
            Payload::StartSection { .. } => {
                return Err(
                    "native size optimization rejects implicit Wasm start functions".into(),
                );
            }
            Payload::CustomSection(s) => match s.name() {
                "name" => {
                    if let Some(dst) = module.as_deref_mut() {
                        preserve_outlines |= retain_outlined_helper_names(s, dst);
                    }
                    continue;
                }
                crate::branch_hints::SECTION_NAME
                | crate::cold_functions::SECTION_NAME
                | crate::native_program_contexts::SECTION_NAME
                | crate::program_literal_operands::SECTION_NAME => {
                    if module.is_none() {
                        return Err(format!(
                            "unexpected layout metadata in optimized Wasm: {}",
                            s.name()
                        ));
                    }
                    continue;
                }
                crate::PROFILE_SITES_SECTION => {
                    return Err("a profile-collecting program cannot be precompiled".into())
                }
                crate::RUNTIME_SOURCE_COMPILATION_PROFILE_CUSTOM_SECTION
                | crate::FOREIGN_MODULES_CUSTOM_SECTION
                | scriptw_intl::INTL_ARTIFACT_IDENTITY_CUSTOM_SECTION
                | scriptw_intl::INTL_SERVICE_SELECTION_CUSTOM_SECTION => {}
                name if scriptw_intl::IntlDataComponent::ALL
                    .iter()
                    .any(|component| component.section_name() == name) => {}
                name => {
                    return Err(format!(
                        "unreviewed custom section in size optimization: {name}"
                    ))
                }
            },
            _ => {}
        }
        if let Payload::CustomSection(s) = &payload {
            if metadata.insert(s.name(), s.data()).is_some() {
                return Err(format!(
                    "duplicate deployment metadata section: {}",
                    s.name()
                ));
            }
        }
        if let (Some(dst), Some((id, range))) = (module.as_deref_mut(), payload.as_section()) {
            dst.section(&RawSection {
                id,
                data: &bytes[range],
            });
        }
    }
    Ok((metadata, preserve_outlines))
}

/// Only selected outlined helpers participate in the optimizer's inlining
/// controls. Debug names are independent of the validated deployment metadata.
fn retain_outlined_helper_names(section: &CustomSectionReader<'_>, module: &mut Module) -> bool {
    let KnownCustom::Name(subsections) = section.as_known() else {
        return false;
    };
    let mut helpers = NameMap::new();
    for subsection in subsections.flatten() {
        if let Name::Function(names) = subsection {
            for function in names.into_iter().flatten() {
                if matches!(
                    function.name.strip_prefix(VALUE_ARRAY_HELPER_PREFIX),
                    Some("1" | "2" | "3" | "4" | "5" | "6")
                ) || matches!(
                    function.name.strip_prefix(LITERAL_ACCESS_HELPER_PREFIX),
                    Some("program" | "runtime")
                ) {
                    helpers.append(function.index, function.name);
                }
            }
        }
    }
    if helpers.is_empty() {
        return false;
    }
    let mut names = NameSection::new();
    names.functions(&helpers);
    module.section(&names);
    true
}

fn check_interface(
    original: &wasmparser::types::Types,
    optimized: &wasmparser::types::Types,
) -> Result<(), String> {
    let original = original.as_ref();
    let optimized = optimized.as_ref();
    let core_module = || "expected a core Wasm module".to_owned();
    let exports: BTreeMap<_, _> = original.core_exports().ok_or_else(core_module)?.collect();
    if exports != optimized.core_exports().ok_or_else(core_module)?.collect() {
        return Err("wasm-opt changed the public Wasm export interface".into());
    }
    // Unused imports may disappear. Every surviving import still has its
    // original name, module, multiplicity bound, and canonical Wasm type.
    let mut imports = BTreeMap::new();
    for (module, name, ty) in original.core_imports().ok_or_else(core_module)? {
        imports
            .entry((module, name))
            .or_insert_with(Vec::new)
            .push(ty);
    }
    for (module, name, ty) in optimized.core_imports().ok_or_else(core_module)? {
        let valid = imports.get_mut(&(module, name)).and_then(|types| {
            let index = types.iter().position(|old| *old == ty)?;
            Some(types.swap_remove(index))
        });
        if valid.is_none() {
            return Err(format!(
                "wasm-opt introduced or changed import {module}.{name}"
            ));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests;
