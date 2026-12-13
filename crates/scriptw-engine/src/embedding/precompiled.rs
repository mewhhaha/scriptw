//! Explicit native-image ownership for source-free, compiler-disabled embedding.
use super::*;
use scriptw_aot_wasm::RuntimeArtifactKey;
#[cfg(not(unix))]
use std::fs::File;
use std::ops::Range;
use std::path::Path;
use std::time::Instant;

#[cfg(feature = "compiler")]
mod admission;
mod envelope;
#[cfg(all(unix, not(miri)))]
mod file_bytes;
mod foreign_facts;
#[cfg(all(test, feature = "compiler"))]
mod tests;
#[cfg(all(target_os = "linux", not(miri)))]
mod verity;
#[cfg(all(target_os = "linux", not(miri)))]
pub use verity::NativeImagePrefetch;

/// The normal required Wasmtime runtime, with its native compiler disabled.
/// Apply fuel/deadline settings separately; configuring compiler options after
/// this call is unsupported by Wasmtime. Loading never enables a compiler, so
/// the image's own recorded policy, not this Engine's, determines its code.
pub fn configure_precompiled_wasm_runtime(config: &mut wasmtime::Config) {
    // No compiler runs here; the policy argument is inert once it is disabled,
    // and no compilation job count is chosen for the process.
    configure_runtime_capabilities(config, NativeCompilationPolicy::Fast);
    config.parallel_compilation(false);
    config.enable_compiler(false);
}

/// Whether a deployment image also carries the canonical portable program.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PrecompiledProgramFormat {
    /// Keep the original portable Wasm and its compiler metadata.
    PortableAndNative,
    /// Keep the native program and execution facts only.
    NativeOnly,
}

/// A native P, its optional raw Wasm, and the identity
/// of the matching Cargo Minimal Portable R. Loading requires no JavaScript
/// source files or source compiler; P can retain function `toString` text.
/// External-native constructors are explicitly unsafe.
#[derive(Clone)]
pub struct PrecompiledEmbeddedProgram {
    backing: ImageBacking,
    program: Range<usize>,
    native: Range<usize>,
    execution_facts: Range<usize>,
    facts: ProgramExecutionFacts,
    mode: WasmNativeCompilationMode,
    image_sha256: std::sync::OnceLock<[u8; 32]>,
}

#[derive(Clone)]
enum ImageBacking {
    Owned(Arc<Vec<u8>>),
    #[cfg(all(unix, not(miri)))]
    File(Arc<file_bytes::FileBytes>),
}

#[derive(Clone, Copy)]
enum ImageUse {
    Retained,
    SingleRun,
}

/// Execution facts are minted after real compilation, or recovered structurally
/// inside the unsafe unchanged-producer-envelope boundary. They are never a
/// native-code authority independently of PrecompiledEmbeddedProgram.
#[derive(Clone)]
struct ProgramExecutionFacts {
    foreign: ForeignModuleRegistry,
    runtime: ProgramRuntimeRequirement,
}

#[derive(Clone, Copy)]
enum ProgramRuntimeRequirement {
    Standalone,
    CargoMinimalPortable { key: RuntimeArtifactKey },
}

impl ProgramExecutionFacts {
    #[cfg(feature = "compiler")]
    fn from_compiled(runtime: &EmbeddedRuntime, key: Option<RuntimeArtifactKey>) -> Self {
        Self {
            foreign: runtime.foreign.clone(),
            runtime: match key {
                None => ProgramRuntimeRequirement::Standalone,
                Some(key) => ProgramRuntimeRequirement::CargoMinimalPortable { key },
            },
        }
    }

    fn runtime_key(&self) -> Option<&RuntimeArtifactKey> {
        match &self.runtime {
            ProgramRuntimeRequirement::Standalone => None,
            ProgramRuntimeRequirement::CargoMinimalPortable { key } => Some(key),
        }
    }
}

impl PrecompiledEmbeddedProgram {
    /// Persist this exact native image. A digest detects corruption; it does
    /// not grant machine-code provenance to an external reader.
    pub fn as_bytes(&self) -> &[u8] {
        match &self.backing {
            ImageBacking::Owned(bytes) => bytes.as_slice(),
            #[cfg(all(unix, not(miri)))]
            ImageBacking::File(bytes) => bytes.as_slice(),
        }
    }
    /// SHA-256 of the complete envelope, including its stored checksum.
    /// Computed lazily on demand so admission never pays SHA-256 cost, and
    /// hashes file-backed images through a temporary mapping so the long-lived
    /// transport view stays unfaulted.
    pub fn image_sha256(&self) -> [u8; 32] {
        *self.image_sha256.get_or_init(|| {
            use sha2::{Digest, Sha256};
            #[cfg(all(unix, not(miri)))]
            if let ImageBacking::File(bytes) = &self.backing {
                // SAFETY: `bytes` already holds the checked nonzero bounded
                // length of an immutable file inode.
                if let Ok(temp) = unsafe {
                    file_bytes::FileBytes::map(Arc::clone(bytes.file()), bytes.as_slice().len())
                } {
                    temp.advise_sequential();
                    return Sha256::digest(temp.as_slice()).into();
                }
            }
            Sha256::digest(self.as_bytes()).into()
        })
    }
    /// Raw portable Wasm retained for inspection. Native-only images return an empty slice.
    pub fn program_wasm(&self) -> &[u8] {
        &self.as_bytes()[self.program.clone()]
    }
    pub fn serialized_program_len(&self) -> usize {
        self.native.len()
    }
    /// Private binary foreign-registry part of the producer-bound execution facts.
    /// Runtime linkage and mode are in the fixed envelope footer. These bytes
    /// describe requirements and grant no native-code authority.
    pub fn serialized_execution_facts(&self) -> &[u8] {
        &self.as_bytes()[self.execution_facts.clone()]
    }
    pub fn runtime_key(&self) -> Option<&[u8; 32]> {
        self.facts.runtime_key().map(RuntimeArtifactKey::as_bytes)
    }

    /// Recover a persisted image without parsing or compiling JavaScript/Wasm.
    /// Framing/source/checksum checks run before an owner can be constructed.
    ///
    /// # Safety
    ///
    /// The complete envelope must be unchanged output from a trusted
    /// EmbeddedRuntime precompile producer with this compiler/runtime identity.
    /// That includes the execution facts, foreign declarations, optional raw P
    /// and native P. The native payload must be the serialization produced by
    /// compiling the validated canonical P or its checked size-optimized view.
    /// Checksums and static lifetime establish neither producer authority nor
    /// raw/native correspondence. Module::deserialize's trust requirement applies.
    pub unsafe fn from_bytes(bytes: &[u8]) -> Result<Self, EngineError> {
        let frame = envelope::decode(bytes)?;
        Ok(Self::admitted(
            ImageBacking::Owned(Arc::new(bytes.to_vec())),
            frame,
        ))
    }

    /// Recover an image while taking ownership of the existing byte allocation.
    ///
    /// # Safety
    ///
    /// The same native-code provenance contract as [`Self::from_bytes`] applies.
    pub unsafe fn from_vec(bytes: Vec<u8>) -> Result<Self, EngineError> {
        let frame = envelope::decode(&bytes)?;
        Ok(Self::admitted(ImageBacking::Owned(Arc::new(bytes)), frame))
    }

    /// Recover an image from a trusted file. On Unix, Wasmtime maps native P
    /// directly from the admitted inode. Other hosts use owned bytes.
    ///
    /// # Safety
    ///
    /// The same native-code provenance contract as [`Self::from_bytes`] applies.
    /// The caller must keep the opened inode's contents and length unchanged
    /// from before admission through the lifetime of this image and every
    /// derived runtime, module, Store, and instance. A read-only descriptor
    /// alone does not prevent another descriptor from writing or truncating it.
    pub unsafe fn from_file(path: &Path) -> Result<Self, EngineError> {
        // SAFETY: the caller guarantees provenance and an immutable inode.
        unsafe { Self::from_file_inner(path, ImageUse::Retained) }
    }

    /// Load a trusted image for a process that exits after one run.
    /// On Unix, keep the verification mapping warm until exit. Long-lived
    /// hosts should use [`Self::from_file`] to release verification pages.
    ///
    /// # Safety
    ///
    /// The same native-code provenance and immutable-inode contract as
    /// [`Self::from_file`] applies.
    pub unsafe fn from_file_for_single_run(path: &Path) -> Result<Self, EngineError> {
        // SAFETY: the caller guarantees provenance and an immutable inode.
        unsafe { Self::from_file_inner(path, ImageUse::SingleRun) }
    }

    unsafe fn from_file_inner(path: &Path, usage: ImageUse) -> Result<Self, EngineError> {
        let io_error =
            |error| EngineError::new(format!("precompiled image {}: {error}", path.display()));
        #[cfg(unix)]
        let file = {
            use std::os::unix::fs::OpenOptionsExt;
            std::fs::OpenOptions::new()
                .read(true)
                .custom_flags(rustix::fs::OFlags::NONBLOCK.bits() as i32)
                .open(path)
                .map_err(io_error)?
        };
        #[cfg(not(unix))]
        let file = File::open(path).map_err(io_error)?;
        let len = Self::file_length(&file.metadata().map_err(io_error)?)?;

        #[cfg(all(unix, not(miri)))]
        let (backing, frame) = {
            // SAFETY: caller keeps the checked, bounded inode immutable.
            let checked =
                unsafe { file_bytes::FileBytes::map_for_use(Arc::new(file), len, usage) }?;
            if matches!(usage, ImageUse::Retained) {
                checked.advise_sequential();
            }
            let frame = envelope::decode(checked.as_slice())?;
            let view = match usage {
                ImageUse::Retained => checked.into_unfaulted()?,
                ImageUse::SingleRun => checked,
            };
            Self::check_file_runtime(&frame)?;
            (ImageBacking::File(Arc::new(view)), frame)
        };
        #[cfg(not(all(unix, not(miri))))]
        let (backing, frame) = {
            use std::io::Read;

            let _ = usage;
            let mut bytes = Vec::with_capacity(len);
            file.take(len as u64 + 1)
                .read_to_end(&mut bytes)
                .map_err(io_error)?;
            if bytes.len() != len {
                return Err(envelope::invalid());
            }
            let frame = envelope::decode(&bytes)?;
            Self::check_file_runtime(&frame)?;
            (ImageBacking::Owned(Arc::new(bytes)), frame)
        };
        Ok(Self::admitted(backing, frame))
    }

    fn file_length(metadata: &std::fs::Metadata) -> Result<usize, EngineError> {
        let len = usize::try_from(metadata.len()).map_err(|_| envelope::invalid())?;
        if !metadata.is_file() || !(envelope::FOOTER_BYTES..=envelope::MAX_BYTES).contains(&len) {
            return Err(envelope::invalid());
        }
        Ok(len)
    }

    fn check_file_runtime(frame: &envelope::Frame) -> Result<(), EngineError> {
        if let ProgramRuntimeRequirement::CargoMinimalPortable { key } = frame.facts.runtime {
            embedded_runtime::PortableExecution::current()?
                .admission()
                .check_precompiled(key, frame.mode)?;
        }
        Ok(())
    }

    fn admitted(backing: ImageBacking, frame: envelope::Frame) -> Self {
        Self {
            backing,
            program: frame.program,
            native: frame.native,
            execution_facts: frame.execution_facts,
            facts: frame.facts,
            mode: frame.mode,
            image_sha256: std::sync::OnceLock::new(),
        }
    }

    fn deserialize(&self, engine: &wasmtime::Engine) -> wasmtime::Result<WasmtimeModule> {
        // SAFETY: the opaque owner binds the exact immutable native bytes to
        // their producer. For file backing its constructor also requires the
        // inode to remain immutable for all derived Wasmtime owners.
        unsafe {
            match &self.backing {
                ImageBacking::Owned(bytes) => WasmtimeModule::deserialize_shared(
                    engine,
                    Arc::clone(bytes),
                    self.native.clone(),
                ),
                #[cfg(all(unix, not(miri)))]
                ImageBacking::File(bytes) => {
                    match WasmtimeModule::deserialize_open_file_range(
                        engine,
                        Arc::clone(bytes.file()),
                        0,
                        self.native.len(),
                    ) {
                        Ok(module) => Ok(module),
                        Err(error)
                            if error.chain().any(|cause| {
                                cause.downcast_ref::<std::io::Error>().is_some_and(|io| {
                                    io.kind() == std::io::ErrorKind::PermissionDenied
                                })
                            }) =>
                        {
                            // A valid image on a `noexec` mount cannot be mapped
                            // with PROT_EXEC; fall back to anonymous copied pages.
                            WasmtimeModule::deserialize(
                                engine,
                                &bytes.as_slice()[self.native.clone()],
                            )
                        }
                        Err(error) => Err(error),
                    }
                }
            }
        }
    }
}

impl EmbeddedRuntime {
    #[cfg(feature = "compiler")]
    /// Compile actual Portable Wasm once and retain its native P for another
    /// process. Linked programs must use this build's exact Cargo Minimal R;
    /// custom profiles and native source-compiler imports are unsupported.
    pub fn precompile(
        engine: &wasmtime::Engine,
        artifact: &Artifact,
    ) -> Result<PrecompiledEmbeddedProgram, EngineError> {
        Self::precompile_image(
            engine,
            artifact,
            PrecompiledProgramFormat::PortableAndNative,
            None,
            None,
        )
    }

    #[cfg(feature = "compiler")]
    /// Precompile Portable Wasm for deployment without retaining its raw bytes.
    /// The producer performs the same Wasm admission and the resulting image
    /// requires the same compiler, CPU features, and runtime as `precompile`.
    pub fn precompile_native_only(
        engine: &wasmtime::Engine,
        artifact: &Artifact,
    ) -> Result<PrecompiledEmbeddedProgram, EngineError> {
        Self::precompile_image(
            engine,
            artifact,
            PrecompiledProgramFormat::NativeOnly,
            None,
            None,
        )
    }

    #[cfg(feature = "compiler")]
    /// Use the supplied trusted Binaryen `wasm-opt` binary to optimize the
    /// native compiler input, then share repeated typed allocations and x86-64
    /// context restoration in the program. Any portable Wasm in the resulting
    /// deployment image is the canonical program with its original metadata.
    /// The deployment host needs only the matching Scriptw and wtime build.
    pub fn precompile_with_size_optimizer(
        engine: &wasmtime::Engine,
        artifact: &Artifact,
        wasm_opt: &Path,
        format: PrecompiledProgramFormat,
    ) -> Result<PrecompiledEmbeddedProgram, EngineError> {
        Self::precompile_image(engine, artifact, format, Some(wasm_opt), None)
    }

    #[cfg(feature = "compiler")]
    /// Precompile x86-64 native P and return its file-offset map for sampling.
    /// An optional profile orders defined functions and their local read-only
    /// data, and can share repeated native instructions in cold code. It must
    /// identify the exact Wasm passed to the native compiler.
    pub fn precompile_with_native_layout(
        engine: &wasmtime::Engine,
        artifact: &Artifact,
        wasm_opt: Option<&Path>,
        format: PrecompiledProgramFormat,
        placement: Option<&NativeFunctionPlacement>,
    ) -> Result<(PrecompiledEmbeddedProgram, NativeLayoutMap), EngineError> {
        if !cfg!(target_arch = "x86_64") {
            return Err(EngineError::new("native layout requires x86-64"));
        }
        let mut build = NativeLayoutBuild {
            placement,
            startup: None,
            wasm_sha256: [0; 32],
            functions: Vec::new(),
        };
        let image = Self::precompile_image(engine, artifact, format, wasm_opt, Some(&mut build))?;
        let map = NativeLayoutMap {
            image_sha256: image.image_sha256(),
            wasm_sha256: build.wasm_sha256,
            functions: build.functions,
        };
        Ok((image, map))
    }

    #[cfg(feature = "compiler")]
    /// Precompile a Linux x86-64 program and record its linked code and data
    /// ranges. The same API can build an ordinary image for training or apply
    /// a startup plan to place first-use code next to the Store metadata.
    pub fn precompile_with_native_startup_layout(
        engine: &wasmtime::Engine,
        artifact: &Artifact,
        wasm_opt: Option<&Path>,
        format: PrecompiledProgramFormat,
        placement: Option<&NativeFunctionPlacement>,
        startup: Option<&wasmtime::NativeStartupPlan>,
    ) -> Result<(PrecompiledEmbeddedProgram, NativeStartupLayoutMap), EngineError> {
        if !cfg!(all(target_os = "linux", target_arch = "x86_64")) {
            return Err(EngineError::new(
                "native startup layout requires Linux x86-64",
            ));
        }
        let mut build = NativeLayoutBuild {
            placement,
            startup: Some(wasm_runtime_link::NativeStartupCompile {
                plan: startup,
                layout: None,
            }),
            wasm_sha256: [0; 32],
            functions: Vec::new(),
        };
        let image = Self::precompile_image(engine, artifact, format, wasm_opt, Some(&mut build))?;
        let map = NativeStartupLayoutMap {
            image_sha256: image.image_sha256(),
            wasm_sha256: build.wasm_sha256,
            layout: build
                .startup
                .and_then(|startup| startup.layout)
                .ok_or_else(|| {
                    EngineError::new("native compiler did not record a startup layout")
                })?,
        };
        Ok((image, map))
    }

    #[cfg(feature = "compiler")]
    fn precompile_image(
        engine: &wasmtime::Engine,
        artifact: &Artifact,
        format: PrecompiledProgramFormat,
        size_optimizer: Option<&Path>,
        mut layout: Option<&mut NativeLayoutBuild<'_>>,
    ) -> Result<PrecompiledEmbeddedProgram, EngineError> {
        run_on_sized_stack(|| {
            // Precompiled execution does not attach a collection session.
            if execution_profile::ProfileSites::in_program(&artifact.bytes)? {
                return Err(EngineError::from_execution_profile(
                    ProfileError::CollectingNotPrecompilable,
                ));
            }
            if artifact
                .compilation_policy
                .as_ref()
                .is_some_and(|p| *p.intl_profile() != IntlCompilationProfile::Minimal)
            {
                return Err(EngineError::new(
                    "precompiled embedding requires Minimal Intl",
                ));
            }
            let mode = match engine.get_cranelift_opt_level() {
                Some(wasmtime::OptLevel::None) => WasmNativeCompilationMode::Fast,
                Some(wasmtime::OptLevel::SpeedAndSize) => WasmNativeCompilationMode::SizeOptimized,
                Some(wasmtime::OptLevel::Speed) => WasmNativeCompilationMode::Speed,
                _ => {
                    return Err(EngineError::new(
                        "precompilation requires a supported Wasmtime compiler",
                    ));
                }
            };
            CompilationJobs::verify_engine(engine)?;
            let key = artifact.runtime.as_ref().map(|r| r.key());
            admission::program(&artifact.bytes, key.is_some())?;
            if let Some(key) = &key {
                if scriptw_runtime_image::portable_package_evidence().is_some() {
                    embedded_runtime::PortableExecution::current()?
                        .admission()
                        .check_precompiled(*key, mode)?;
                } else {
                    admission::cargo_runtime(key.as_bytes())?;
                }
            }
            let runtime = Self::compile_with_profile(
                engine,
                artifact,
                false,
                size_optimizer,
                layout.as_deref_mut(),
            )?;
            if let Some(layout) = layout.filter(|build| build.startup.is_none()) {
                layout.record(&runtime.modules.program)?;
            }
            let native = runtime.modules.program.serialize().map_err(|error| {
                EngineError::new(format!(
                    "precompiled program serialization failed: {error:#}"
                ))
            })?;
            // Only the successfully compiled exact P can mint these facts.
            // Producer admission above established Portable/inert/linkage/Intl
            // requirements; compile admitted the exact foreign signatures.
            let facts = ProgramExecutionFacts::from_compiled(&runtime, key);
            let program: &[u8] = match format {
                PrecompiledProgramFormat::PortableAndNative => &artifact.bytes,
                PrecompiledProgramFormat::NativeOnly => &[],
            };
            let bytes = envelope::encode(program, &native, &facts, mode)?;
            // SAFETY: this producer compiled the admitted P (or its checked
            // native view) and matching R. The image carries that serialization.
            unsafe { PrecompiledEmbeddedProgram::from_vec(bytes) }
        })
    }

    /// Attach precompiled P and the matching Cargo R to an actual Engine whose
    /// compiler is disabled. The bounded memory cache can reuse the admitted
    /// Cargo R across workers on this Engine. Each P is attached separately.
    pub fn from_precompiled(
        engine: &wasmtime::Engine,
        image: &PrecompiledEmbeddedProgram,
    ) -> Result<Self, EngineError> {
        // Native attachment takes the same guarded stack as instantiation. The
        // two operations can reuse it on this thread.
        run_on_execution_stack(|| {
            if engine.get_cranelift_opt_level().is_some() {
                return Err(EngineError::new(
                    "precompiled embedding requires a compiler-disabled Engine",
                ));
            }
            PRODUCT_WASMTIME_POLICY
                .verify_engine(engine)
                .map_err(EngineError::new)?;
            // The opaque owner binds these producer-validated execution facts
            // to the exact raw/native P. Runtime consumers inspect actual native
            // Module imports/types; no raw-P parser is entered here.
            let foreign = image.facts.foreign.clone();
            let mut loading = WasmRuntimeModuleLoading::default();
            let (runtime, intl) = match image.facts.runtime {
                ProgramRuntimeRequirement::CargoMinimalPortable { key } => {
                    let started = Instant::now();
                    let (module, intl, cache) = wasm_runtime_link::precompiled_minimal_runtime(
                        engine,
                        scriptw_aot_wasm::RuntimeSourceCompilationProfile::Portable,
                        key,
                        image.mode,
                    )?;
                    loading.runtime = started.elapsed();
                    loading.runtime_cache = Some(cache.into());
                    (Some(module), intl)
                }
                ProgramRuntimeRequirement::Standalone => {
                    (None, intl_data_images::WasmIntlKernel::Absent)
                }
            };
            let started = Instant::now();
            let program = image.deserialize(engine).map_err(|error| {
                EngineError::new(format!(
                    "precompiled native program is incompatible: {error:#}"
                ))
            })?;
            loading.program = started.elapsed();
            let modules = wasm_runtime_link::WasmModules::new(
                program,
                runtime,
                WasmModuleMemoryCacheOutcome::Bypassed,
                WasmRuntimeMatchedImageCacheOutcome::NotAccessed,
                loading,
            )?;
            Ok(Self::from_admitted_modules(engine, modules, foreign, intl))
        })
    }
}
