//! Per-Engine native admission and deserialization of the linked Cargo image.
use super::native_backing::NativeLoadPath;
use super::*;
use crate::EngineError;

impl EmbeddedNativeRuntime {
    /// Pairing admission: the digest the Cargo packaging step attested for
    /// the bytes it linked must be the producer's manifest digest. The bytes
    /// are not hashed again here; `scriptw_runtime_image::linked_native`
    /// states why origin and pairing are what a load can establish.
    pub(super) fn accepts_native(&self, image: &scriptw_runtime_image::LinkedNativeImage) -> bool {
        image.build_digest() == &self.manifest.native_digest
    }

    #[cfg(feature = "compiler")]
    pub(super) fn load(
        &self,
        engine: &Engine,
        runtime: &RuntimeArtifact,
        mode: WasmNativeCompilationMode,
        timings: &mut crate::WasmRuntimeEmbeddedImageTimings,
    ) -> Result<Option<Module>, EngineError> {
        if !self.matches(runtime, mode) {
            return Ok(None);
        }
        self.load_admitted::<false>(engine, mode, timings)
    }
    pub(super) fn load_admitted<const ONLY_PORTABLE: bool>(
        &self,
        engine: &Engine,
        mode: WasmNativeCompilationMode,
        timings: &mut crate::WasmRuntimeEmbeddedImageTimings,
    ) -> Result<Option<Module>, EngineError> {
        let image = match self.images.profile {
            // Portable consumers need no reference to the NativeHost image.
            RuntimeSourceCompilationProfile::NativeHost if ONLY_PORTABLE => return Ok(None),
            RuntimeSourceCompilationProfile::NativeHost => {
                scriptw_runtime_image::try_native().map_err(EngineError::new)?
            }
            RuntimeSourceCompilationProfile::Portable => scriptw_runtime_image::portable_native(),
        };
        let Some(image) = image else {
            return Ok(None);
        };
        let bytes = image.bytes();
        if !self.accepts_native(&image) {
            if bytes.is_empty() {
                return Err(EngineError::new(
                    "external native image does not match the Cargo runtime manifest",
                ));
            }
            return Ok(None);
        }
        // Reuse only the proved executable range. Each Engine admits its own Module.
        let backing_started = std::time::Instant::now();
        let backing = self
            .native_backing
            .get_or_init(|| native_backing::NativeBacking::from_cargo(&image));
        timings.native_backing_preparation = backing_started.elapsed();
        if let Some(backing) = backing {
            let started = std::time::Instant::now();
            // SAFETY: this owner admitted Cargo source/profile/target/digests
            // before construction, matches() checked this actual R key/mode,
            // and accepts_native() paired this image with the manifest.
            let loaded = unsafe { backing.deserialize(engine) };
            timings.deserialize += started.elapsed();
            match loaded {
                Ok(module) => {
                    self.trace_hit(backing.bytes(), NativeLoadPath::ExecutableMapping, mode);
                    return Ok(Some(module));
                }
                Err(error) => {
                    if bytes.is_empty() {
                        return Err(EngineError::new(format!(
                            "external native runtime mapping failed: {error:#}"
                        )));
                    }
                    if std::env::var_os("SCRIPTW_WASM_TRACE").is_some() {
                        eprintln!(
                            "scriptw wasm trace: runtime-native-bundle executable mapping unavailable: {error:#}"
                        );
                    }
                }
            }
        }
        if bytes.is_empty() {
            return Err(EngineError::new(
                "external native runtime file range is unavailable",
            ));
        }
        // SAFETY: bytes are exclusively the immutable linked Cargo output of
        // the checked raw/native runtime producer, paired with the manifest
        // above. Source/target/config/modes/raw key have already matched. No
        // caller slice/path/cache blob enters this seam. Wasmtime copies them
        // into its own mapping. deserialize_raw, which would borrow memory
        // Wasmtime cannot make executable, is not used. Compatibility is
        // checked by the actual destination Engine; no build Engine or Module
        // is cached here.
        let started = std::time::Instant::now();
        let native_length = bytes.len();
        let loaded = unsafe { Module::deserialize(engine, bytes) };
        timings.deserialize += started.elapsed();
        if std::env::var_os("SCRIPTW_WASM_TRACE").is_some() {
            eprintln!(
                "scriptw wasm trace: runtime-native-bundle deserialization: {:?}",
                started.elapsed()
            );
        }
        match loaded {
            Ok(module) => {
                self.trace_hit(native_length as u64, NativeLoadPath::Copied, mode);
                Ok(Some(module))
            }
            Err(error) => {
                if std::env::var_os("SCRIPTW_WASM_TRACE").is_some() {
                    eprintln!("scriptw wasm trace: runtime-native-bundle incompatible: {error:#}");
                }
                Ok(None)
            }
        }
    }

    /// Both admitted load paths report the same hit line; only `backing`
    /// differs.
    fn trace_hit(
        &self,
        native_bytes: u64,
        backing: NativeLoadPath,
        mode: WasmNativeCompilationMode,
    ) {
        if std::env::var_os("SCRIPTW_WASM_TRACE").is_some() {
            eprintln!(
                "scriptw wasm trace: runtime-native-bundle hit: {} bytes, backing: {} (runtime: {}, execution: {}, source: {:?})",
                native_bytes,
                backing.as_str(),
                self.manifest.modes.runtime.as_str(),
                mode.as_str(),
                self.images.profile
            );
        }
    }
}
