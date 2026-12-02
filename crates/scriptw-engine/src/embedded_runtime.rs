//! Native R authority is limited to this Cargo build's embedded output.
//!
//! Safe raw packages retain complete identity, metadata, data and layout
//! admission. Immutable Cargo execution can defer compiler layout and Intl
//! catalogues using its producer's bounded receipt.
//! No Module is retained here. External native images must match the digest
//! compiled into the runtime-image crate.

// The producer's environment-selected opener is build-script-only; its
// bounded opener is tested with the producer's compiler.
#[cfg(all(test, feature = "compiler"))]
#[allow(dead_code)]
#[path = "embedded_runtime/build_cache.rs"]
mod build_cache;
#[cfg(all(test, feature = "compiler"))]
#[path = "embedded_runtime/compile.rs"]
mod build_compile;
#[cfg(feature = "compiler")]
mod digests;
mod execution;
mod execution_metadata;
pub(super) use execution::CargoExecutionRuntime;
mod images;
mod load;
mod manifest;
#[cfg(feature = "compiler")]
mod matched_capacity;
mod native_backing;
use crate::wasmtime_config::{WasmNativeCompilationMode, CONFIGURATION_SCHEMA};
#[cfg(feature = "compiler")]
pub(super) use matched_capacity::load as load_capacity_matched_native;
use scriptw_aot_wasm::RuntimeSourceCompilationProfile;
#[cfg(feature = "compiler")]
use scriptw_aot_wasm::{RuntimeArtifact, RuntimeArtifactCache, RuntimeArtifactInputs};
use std::sync::OnceLock;
use wasmtime::{Engine, Module};

use images::Images;

fn expected_source() -> &'static [u8; 32] {
    static SOURCE: OnceLock<[u8; 32]> = OnceLock::new();
    SOURCE.get_or_init(|| {
        manifest::source_identity(env!("SCRIPTW_COMPILER_FINGERPRINT"))
            .expect("Cargo supplied a SHA-256 compiler source identity")
    })
}

#[cfg(feature = "compiler")]
/// Construct only a lazy raw candidate. Scalar-only programs do not hash/admit
/// the package or native image and do not resolve any Intl component here.
pub(super) fn inputs(
    cache: Option<&dyn RuntimeArtifactCache>,
    source_compilation_profile: RuntimeSourceCompilationProfile,
) -> RuntimeArtifactInputs<'_> {
    let inputs = RuntimeArtifactInputs::new(cache)
        .with_source_compilation_profile(source_compilation_profile)
        .with_admission_jobs(
            std::num::NonZeroUsize::new(crate::configured_compilation_jobs().unwrap_or(1))
                .expect("explicit compilation jobs are positive"),
        );
    let package = Images::package_for_profile(source_compilation_profile);
    if package.is_empty() {
        inputs
    } else {
        // SAFETY: The selected package is the immutable Cargo-owned array from
        // scriptw-runtime-image. Its sole producer round-trips these exact package
        // bytes through complete AOT body/layout validation before native
        // compilation and publication. expected_source() is immutable and
        // build-bound. No external slice, path or cache reaches this boundary.
        // AOT checks the bounded source/profile/Intl receipt and reuses the
        // producer's complete raw checks without paging the entire R back in.
        unsafe {
            inputs.with_immutable_minimal_build(
                package,
                expected_source(),
                scriptw_runtime_image::intl_metadata(),
                Images::metadata_for_profile(source_compilation_profile),
            )
        }
    }
}

struct EmbeddedNativeRuntime {
    manifest: manifest::Manifest,
    images: Images,
    native_backing: OnceLock<Option<native_backing::NativeBacking>>,
}

impl EmbeddedNativeRuntime {
    #[cfg(all(test, feature = "compiler"))]
    fn admit(images: Images) -> Option<Self> {
        Self::admit_manifest(images, manifest::Manifest::decode(images.manifest)?)
    }

    #[cfg(all(test, feature = "compiler"))]
    fn admit_manifest(images: Images, manifest: manifest::Manifest) -> Option<Self> {
        Self::admit_manifest_with_digest(images, manifest, || digests::digest(images.package))
    }

    #[cfg(feature = "compiler")]
    fn admit_runtime(
        images: Images,
        manifest: manifest::Manifest,
        runtime: &RuntimeArtifact,
    ) -> Option<Self> {
        Self::admit_manifest_with_digest(images, manifest, || {
            runtime
                .immutable_build_package_digest(images.package)
                .unwrap_or_else(|| digests::digest(images.package))
        })
    }

    fn admit_manifest_with_digest(
        images: Images,
        manifest: manifest::Manifest,
        digest: impl FnOnce() -> [u8; 32],
    ) -> Option<Self> {
        if &manifest.source != expected_source()
            || manifest.target != env!("SCRIPTW_RUNTIME_BUILD_TARGET")
            || manifest.configuration != CONFIGURATION_SCHEMA
            || manifest.modes != manifest::COMPILATION_MODES
        {
            return None;
        }
        let started = std::env::var_os("SCRIPTW_WASM_TRACE").map(|_| std::time::Instant::now());
        let package_digest = digest();
        // Both native images are linked raw. Each actual load pairs the
        // linked image's build digest with this manifest's native digest.
        if let Some(started) = started {
            eprintln!(
                "scriptw wasm trace: runtime-native-bundle digest admission: {:?}",
                started.elapsed()
            );
        }
        if manifest.package_digest != package_digest {
            return None;
        }
        Some(Self {
            manifest,
            images,
            native_backing: OnceLock::new(),
        })
    }

    #[cfg(feature = "compiler")]
    fn matches(&self, runtime: &RuntimeArtifact, mode: WasmNativeCompilationMode) -> bool {
        self.images.profile == runtime.source_compilation_profile()
            && self.manifest.modes.execution.contains(mode)
            && runtime.key().as_bytes() == &self.manifest.runtime_key
    }
}

#[cfg(feature = "compiler")]
/// Called only by the ordinary shared module-cache factory on an R miss or a
/// bypass. Every caller receives its own Wasmtime mapping; retained mappings
/// are owned/accounted solely by the existing bounded R/P cache. Its mode key
/// remains the execution Engine's mode, never the R image's optimization mode.
pub(super) fn load_native(
    engine: &Engine,
    runtime: &RuntimeArtifact,
    mode: WasmNativeCompilationMode,
    timings: &mut crate::WasmRuntimeEmbeddedImageTimings,
) -> Result<Option<Module>, crate::EngineError> {
    let admission_started = std::time::Instant::now();
    // Unadmitted modes and different raw R keys do not touch the large
    // embedded images. This cheap metadata check can only reject a candidate;
    // the private authority still validates all manifest fields and digests.
    let images = Images::for_profile(runtime.source_compilation_profile());
    let Some(candidate) = manifest::Manifest::decode(images.manifest) else {
        return Ok(None);
    };
    if !candidate.modes.execution.contains(mode)
        || runtime.key().as_bytes() != &candidate.runtime_key
    {
        return Ok(None);
    }
    let Some(admitted) = native_bundle(images.profile, || {
        EmbeddedNativeRuntime::admit_runtime(images, candidate, runtime)
    }) else {
        return Ok(None);
    };
    timings.admission = admission_started.elapsed();
    admitted.load(engine, runtime, mode, timings)
}

fn native_bundle(
    profile: RuntimeSourceCompilationProfile,
    initialize: impl FnOnce() -> Option<EmbeddedNativeRuntime>,
) -> Option<&'static EmbeddedNativeRuntime> {
    static NATIVE_HOST: OnceLock<Option<EmbeddedNativeRuntime>> = OnceLock::new();
    static PORTABLE: OnceLock<Option<EmbeddedNativeRuntime>> = OnceLock::new();
    match profile {
        RuntimeSourceCompilationProfile::NativeHost => &NATIVE_HOST,
        RuntimeSourceCompilationProfile::Portable => &PORTABLE,
    }
    .get_or_init(initialize)
    .as_ref()
}

#[cfg(all(test, feature = "compiler"))]
mod tests;
