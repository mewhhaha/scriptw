//! Versioned, architecture-independent transport for a linked program P.
use super::*;
use scriptw_aot_wasm::{
    inspect_linked_program_metadata, RuntimeArtifactKey, RuntimeSourceCompilationProfile,
    RUNTIME_IMPORT_NAMESPACE,
};

const SECTION: &str = "scriptw.embedding.program";
const VERSION: u8 = 1;

#[cfg(feature = "compiler")]
impl Engine {
    /// Compile an ES module worker to a persistable core Wasm module.
    ///
    /// The module carries the NativeHost runtime key, foreign requirements and
    /// embedding policy in custom sections. It can be compiled to native code
    /// on a host with a matching Minimal Intl runtime via
    /// [`EmbeddedRuntime::from_embedded_wasm_program`].
    pub fn compile_embedded_wasm_program(
        &self,
        source: &str,
        options: CompileOptions,
    ) -> Result<Vec<u8>, EngineError> {
        if options.intl_profile != IntlCompilationProfile::Minimal {
            return Err(EngineError::new("embedded Wasm requires Minimal Intl"));
        }
        let host_surface = match options.host_surface_policy {
            HostSurfacePolicy::Product => 0,
            HostSurfacePolicy::Test262 => 1,
        };
        let language = match options.language_features.private_element_extensibility() {
            PrivateElementExtensibility::Ecma262 => 0,
            PrivateElementExtensibility::NonExtensibleAppliesToPrivate => 1,
        };
        let unit = self.compile_module(source, options)?;
        let artifact = self.emit_wasm_native_host(&unit)?;
        let key = artifact
            .runtime
            .ok_or_else(|| EngineError::new("embedded Wasm requires a linked NativeHost runtime"))?
            .key();
        let mut bytes = artifact.bytes;
        // The fixed section and name lengths fit in one unsigned LEB128 byte.
        const NAME_LENGTH: u8 = SECTION.len() as u8;
        const SECTION_LENGTH: u8 = 1 + NAME_LENGTH + 3 + 32;
        const { assert!(SECTION_LENGTH < 128) };
        bytes.extend([0, SECTION_LENGTH, NAME_LENGTH]);
        bytes.extend(SECTION.as_bytes());
        bytes.extend([VERSION, host_surface, language]);
        bytes.extend(key.as_bytes());
        Ok(bytes)
    }
}

struct ProgramMetadata {
    key: RuntimeArtifactKey,
    #[cfg(feature = "native-source-compiler")]
    policy: WasmCompilationPolicy,
}

impl ProgramMetadata {
    fn decode(bytes: &[u8]) -> Result<Self, EngineError> {
        let [VERSION, host_surface, language, key @ ..] = bytes else {
            return Err(EngineError::new(
                "unsupported embedded Wasm metadata version",
            ));
        };
        let key = key
            .try_into()
            .map_err(|_| EngineError::new("invalid embedded Wasm runtime key"))?;
        let _host_surface_policy = match host_surface {
            0 => HostSurfacePolicy::Product,
            1 => HostSurfacePolicy::Test262,
            _ => return Err(EngineError::new("invalid embedded Wasm host surface")),
        };
        let _private_extensibility = match language {
            0 => PrivateElementExtensibility::Ecma262,
            1 => PrivateElementExtensibility::NonExtensibleAppliesToPrivate,
            _ => return Err(EngineError::new("invalid embedded Wasm language policy")),
        };
        Ok(Self {
            key: RuntimeArtifactKey::from_bytes(key),
            #[cfg(feature = "native-source-compiler")]
            policy: WasmCompilationPolicy::from_options(&CompileOptions {
                host_surface_policy: _host_surface_policy,
                language_features: LanguageFeaturePolicy::default()
                    .with_private_element_extensibility(_private_extensibility),
                ..CompileOptions::default()
            }),
        })
    }
}

impl EmbeddedRuntime {
    /// Validate a persisted NativeHost worker, compile its Wasm for this Engine,
    /// and pair it with the matching Cargo runtime image. The Engine must
    /// enable its Wasm compiler and satisfy [`configure_wasm_runtime`].
    ///
    /// Foreign declarations are checked against the Wasm import signatures.
    /// The caller still supplies each foreign function through its Linker.
    /// The JavaScript compiler is required only for dynamic source callbacks.
    pub fn from_embedded_wasm_program(
        engine: &wasmtime::Engine,
        bytes: &[u8],
    ) -> Result<Self, EngineError> {
        run_on_sized_stack(|| {
            PRODUCT_WASMTIME_POLICY
                .verify_engine(engine)
                .map_err(EngineError::new)?;
            CompilationJobs::verify_engine(engine)?;
            let mode = match engine.get_cranelift_opt_level() {
                Some(wasmtime::OptLevel::None) => WasmNativeCompilationMode::Fast,
                Some(wasmtime::OptLevel::Speed) => WasmNativeCompilationMode::Speed,
                Some(wasmtime::OptLevel::SpeedAndSize) => WasmNativeCompilationMode::SizeOptimized,
                _ => {
                    return Err(EngineError::new(
                        "embedded Wasm requires a supported native compiler Engine",
                    ))
                }
            };
            let (profile, foreign) = inspect_linked_program_metadata(bytes).map_err(|error| {
                EngineError::new(format!("embedded Wasm admission failed: {error}"))
            })?;
            if profile != RuntimeSourceCompilationProfile::NativeHost {
                return Err(EngineError::new(
                    "embedded Wasm requires the NativeHost profile",
                ));
            }
            let mut metadata = None;
            let mut imports_runtime = false;
            let mut profile_sites = execution_profile::ProfileSitesScan::default();
            for payload in crate::wasm_parser().parse_all(bytes) {
                match payload.map_err(|error| EngineError::new(error.to_string()))? {
                    WasmPayload::StartSection { .. } => {
                        return Err(EngineError::new(
                            "embedding rejects implicit Wasm start functions",
                        ));
                    }
                    WasmPayload::CustomSection(section) if section.name() == SECTION => {
                        if metadata.is_some() {
                            return Err(EngineError::new("duplicate embedded Wasm metadata"));
                        }
                        metadata = Some(ProgramMetadata::decode(section.data())?);
                    }
                    WasmPayload::CustomSection(section) => profile_sites.observe(&section)?,
                    WasmPayload::ImportSection(imports) => {
                        for import in imports.into_imports() {
                            imports_runtime |= import
                                .map_err(|error| EngineError::new(error.to_string()))?
                                .module
                                == RUNTIME_IMPORT_NAMESPACE;
                        }
                    }
                    _ => {}
                }
            }
            let metadata =
                metadata.ok_or_else(|| EngineError::new("missing embedded Wasm metadata"))?;
            if !imports_runtime {
                return Err(EngineError::new("embedded Wasm has no runtime imports"));
            }
            let mut loading = WasmRuntimeModuleLoading::default();
            let started = std::time::Instant::now();
            let (runtime, intl, cache) = wasm_runtime_link::precompiled_minimal_runtime(
                engine,
                profile,
                metadata.key,
                mode,
            )?;
            loading.runtime = started.elapsed();
            loading.runtime_cache = Some(cache.into());
            let started = std::time::Instant::now();
            let program = compile_wasm_module(engine, bytes)?;
            loading.program = started.elapsed();
            let modules = wasm_runtime_link::WasmModules::new(
                program,
                Some(runtime),
                WasmModuleMemoryCacheOutcome::Bypassed,
                WasmRuntimeMatchedImageCacheOutcome::NotAccessed,
                loading,
            )?;
            let mut runtime = Self::from_admitted_modules(engine, modules, foreign, intl);
            runtime.profile_sites = profile_sites.finish();
            runtime.native_runtime_key = Some(metadata.key);
            #[cfg(feature = "native-source-compiler")]
            {
                let owner = embedded_runtime::CargoExecutionRuntime::native_host()
                    .transpose()?
                    .ok_or_else(|| EngineError::new("Cargo NativeHost runtime is unavailable"))?;
                runtime.native_source = Some((
                    wasm_runtime_link::ProgramRuntime::Cargo(owner),
                    metadata.policy,
                    mode,
                ));
            }
            Ok(runtime)
        })
    }
}
