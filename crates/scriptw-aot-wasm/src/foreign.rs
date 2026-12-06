//! Program-owned synchronous and asynchronous imports and their persisted authority.
use crate::EmitError;
use scriptw_ir::foreign::{
    ForeignFunctionDeclaration, ForeignFunctionMode, ForeignModuleRegistry, ForeignResultType,
    ForeignValueType,
};

/// Canonical ABI-v2 linked requirements. Empty registries emit no section.
pub const FOREIGN_MODULES_CUSTOM_SECTION: &str = "scriptw.foreign.v2";
const _: () = assert!(
    scriptw_ir::foreign::FOREIGN_ABI_VERSION == 2,
    "AOT foreign signatures and persisted metadata must track the declared foreign ABI version"
);

#[cfg(feature = "compiler")]
mod emission;
#[cfg(feature = "compiler")]
pub(crate) use emission::{
    foreign_result_abi_types, foreign_value_abi_type, ForeignImportPlan, ForeignImportTypes,
    PlannedForeignFunction,
};

fn foreign_error(message: impl std::fmt::Display) -> EmitError {
    EmitError::unsupported(format!("foreign module ABI: {message}"))
}

/// Read canonical linked declarations from P and check them against its actual
/// Wasm imports/types. No source file or compiler-process callback registry is
/// consulted. The caller still admits the complete Wasm body/runtime pairing.
///
/// An absent section permits only Scriptw's existing host/runtime namespaces.
/// Unexpected functions, duplicate sections, undeclared tags, unsupported
/// scalar signatures and metadata/import disagreement fail closed.
pub fn foreign_registry_from_module(bytes: &[u8]) -> Result<ForeignModuleRegistry, EmitError> {
    parse_program_module_metadata(bytes, false).map(|(_, registry)| registry)
}

/// Inspect both the source-compilation profile and foreign-module requirements
/// of a linked or standalone program module in a single pass, decoding the
/// type section only when foreign imports or tags are actually present.
pub fn inspect_linked_program_metadata(
    bytes: &[u8],
) -> Result<
    (
        crate::RuntimeSourceCompilationProfile,
        ForeignModuleRegistry,
    ),
    EmitError,
> {
    let (profile, registry) = parse_program_module_metadata(bytes, true)?;
    Ok((
        profile.expect("profile admission is requested and validated"),
        registry,
    ))
}

fn parse_program_module_metadata(
    bytes: &[u8],
    require_profile: bool,
) -> Result<
    (
        Option<crate::RuntimeSourceCompilationProfile>,
        ForeignModuleRegistry,
    ),
    EmitError,
> {
    use wasmparser::{CompositeInnerType, Encoding, Payload, TypeRef};
    let mut metadata = None;
    let mut type_sections = Vec::new();
    let mut functions = Vec::new();
    let mut tags = Vec::new();
    let mut reached_foreign_functions = false;
    let mut profile_admission =
        require_profile.then(crate::source_compilation::SourceCompilationProfileAdmission::default);
    for payload in crate::runtime_identity::wasm_parser_with_compact_imports().parse_all(bytes) {
        match payload.map_err(foreign_error)? {
            Payload::Version {
                encoding: Encoding::Module,
                ..
            } => {}
            Payload::Version { .. } => {
                return Err(foreign_error("expected a core Wasm program module"));
            }
            Payload::TypeSection(groups) => {
                type_sections.push(groups);
            }
            Payload::ImportSection(imports) => {
                for import in imports.into_imports() {
                    let import = import.map_err(foreign_error)?;
                    if let Some(admission) = profile_admission.as_mut() {
                        admission.import(&import)?;
                    }
                    match import.ty {
                        TypeRef::Func(index) | TypeRef::FuncExact(index) => {
                            if import.module != crate::HOST_IMPORT_MODULE
                                && import.module != crate::RUNTIME_IMPORT_NAMESPACE
                            {
                                reached_foreign_functions = true;
                                functions.push((
                                    import.module.to_owned(),
                                    import.name.to_owned(),
                                    index,
                                ));
                            } else if reached_foreign_functions {
                                return Err(foreign_error(
                                    "common H/R function imports must precede P foreign imports",
                                ));
                            }
                        }
                        TypeRef::Tag(tag) => {
                            if import.module == crate::RUNTIME_IMPORT_NAMESPACE {
                                if reached_foreign_functions {
                                    return Err(foreign_error(
                                        "common H/R tag imports must precede P foreign imports",
                                    ));
                                }
                            } else {
                                tags.push((
                                    import.module.to_owned(),
                                    import.name.to_owned(),
                                    tag.func_type_idx,
                                ));
                            }
                        }
                        TypeRef::Memory(_) | TypeRef::Table(_) | TypeRef::Global(_) => {
                            if import.module != crate::HOST_IMPORT_MODULE
                                && import.module != crate::RUNTIME_IMPORT_NAMESPACE
                            {
                                return Err(foreign_error(
                                    "v2 permits only declared foreign functions and the optional error tag",
                                ));
                            }
                        }
                    }
                }
            }
            Payload::CustomSection(section) if section.name() == FOREIGN_MODULES_CUSTOM_SECTION => {
                if metadata.replace(section.data()).is_some() {
                    return Err(foreign_error("duplicate linked requirements section"));
                }
            }
            Payload::CustomSection(section)
                if require_profile
                    && section.name()
                        == crate::RUNTIME_SOURCE_COMPILATION_PROFILE_CUSTOM_SECTION =>
            {
                if let Some(admission) = profile_admission.as_mut() {
                    admission.section(section.data())?;
                }
            }
            _ => {}
        }
    }
    let profile = profile_admission
        .map(|admission| admission.finish())
        .transpose()?;
    let registry = match metadata {
        Some(wire) => {
            let registry =
                ForeignModuleRegistry::from_normalized_json(wire).map_err(foreign_error)?;
            if registry.is_empty() {
                return Err(foreign_error(
                    "empty linked requirements must omit their section",
                ));
            }
            registry
        }
        None => ForeignModuleRegistry::default(),
    };
    if functions.len() != registry.functions().count() {
        return Err(foreign_error(
            "actual foreign import count differs from linked requirements",
        ));
    }
    if functions.is_empty() && tags.is_empty() {
        if registry.error_tag().is_some() {
            return Err(foreign_error(
                "actual error tag inventory differs from linked requirements",
            ));
        }
        return Ok((profile, registry));
    }
    let mut types = Vec::new();
    for groups in type_sections {
        for group in groups {
            for subtype in group.map_err(foreign_error)?.into_types() {
                types.push(match subtype.composite_type.inner {
                    CompositeInnerType::Func(signature) => Some(signature),
                    CompositeInnerType::Array(_)
                    | CompositeInnerType::Struct(_)
                    | CompositeInnerType::Cont(_) => None,
                });
            }
        }
    }
    for ((module, name, type_index), (_, declaration)) in functions.iter().zip(registry.functions())
    {
        if module != declaration.import_module() || name != declaration.import_name() {
            return Err(foreign_error(
                "actual foreign import order/name differs from linked requirements",
            ));
        }
        let signature = types
            .get(*type_index as usize)
            .and_then(Option::as_ref)
            .ok_or_else(|| foreign_error("foreign import does not name a function type"))?;
        require_foreign_signature(signature, declaration)?;
    }
    match (registry.error_tag(), tags.as_slice()) {
        (None, []) => {}
        (Some(declared), [(module, name, index)]) => {
            let signature = types
                .get(*index as usize)
                .and_then(Option::as_ref)
                .ok_or_else(|| foreign_error("foreign error tag does not name a function type"))?;
            if module != declared.module()
                || name != declared.name()
                || signature.params() != [wasmparser::ValType::I32]
                || !signature.results().is_empty()
            {
                return Err(foreign_error(
                    "foreign error tag import differs from its i32-code ABI",
                ));
            }
        }
        _ => {
            return Err(foreign_error(
                "actual error tag inventory differs from linked requirements",
            ));
        }
    }
    Ok((profile, registry))
}

fn foreign_results<T>(
    result: ForeignResultType,
    value: impl Fn(ForeignValueType) -> T,
    resource: impl FnOnce() -> T,
) -> impl Iterator<Item = T> {
    use ForeignValueType::{Bytes, Number, StringUtf16};
    match result {
        ForeignResultType::Number => [Some(value(Number)), None],
        ForeignResultType::NumberPair => [Some(value(Number)), Some(value(Number))],
        ForeignResultType::StringUtf16 => [Some(value(StringUtf16)), None],
        ForeignResultType::Bytes => [Some(value(Bytes)), None],
        ForeignResultType::MemoryBuffer | ForeignResultType::SharedBuffer => {
            [Some(resource()), None]
        }
        ForeignResultType::Void => [None, None],
    }
    .into_iter()
    .flatten()
}

fn require_foreign_signature(
    actual: &wasmparser::FuncType,
    declaration: &ForeignFunctionDeclaration,
) -> Result<(), EmitError> {
    let parser_type = |value| {
        let Some(index) = crate::gc_types::canonical_foreign_array_type_index(value) else {
            return wasmparser::ValType::F64;
        };
        wasmparser::ValType::Ref(
            wasmparser::RefType::new(
                false,
                wasmparser::HeapType::Concrete(wasmparser::UnpackedIndex::Module(index)),
            )
            .expect("the emitted canonical type index fits Wasm"),
        )
    };
    let mut parameters = declaration
        .parameters()
        .iter()
        .copied()
        .map(parser_type)
        .collect::<Vec<_>>();
    let results = match declaration.mode() {
        ForeignFunctionMode::Synchronous => {
            foreign_results(declaration.result(), parser_type, || {
                wasmparser::ValType::Ref(
                    wasmparser::RefType::new(false, wasmparser::HeapType::EXTERN)
                        .expect("abstract externref"),
                )
            })
            .collect::<Vec<_>>()
        }
        ForeignFunctionMode::Asynchronous => {
            let resolver = wasmparser::ValType::Ref(
                wasmparser::RefType::new(
                    false,
                    wasmparser::HeapType::Abstract {
                        shared: false,
                        ty: wasmparser::AbstractHeapType::Eq,
                    },
                )
                .expect("eqref has a valid representation"),
            );
            parameters.extend([resolver, resolver]);
            Vec::new()
        }
    };
    if actual.params() != parameters || actual.results() != results {
        return Err(foreign_error(
            "foreign function signature differs from linked requirements",
        ));
    }
    Ok(())
}

#[cfg(all(test, feature = "compiler"))]
mod tests;
