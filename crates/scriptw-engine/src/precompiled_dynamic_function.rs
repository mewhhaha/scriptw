//! Versioned Wasm transport for explicitly installed Function constructor requests.
use super::*;
use scriptw_aot_wasm::{
    RuntimeArtifactKey, RuntimeSourceCompilationProfile, PROGRAM_INITIALIZE_EXPORT,
    RUNTIME_FUNCTION_FACTORY_EXPORT, RUNTIME_IMPORT_NAMESPACE,
};
use scriptw_ir::DynamicFunctionKind;
use wasm_native_function_compiler::request_digest;

const MAGIC: &[u8; 8] = b"SCRWDF01";
const DIGEST_BYTES: usize = 32;
const MAX_ENVELOPE_BYTES: usize = 256 * 1024 * 1024;

/// A dynamic Function template compiled for one native Engine. Clones share
/// the immutable compiled module and its exact constructor lookup arguments.
#[derive(Clone)]
pub struct PrecompiledDynamicFunction(pub(crate) Arc<PrecompiledDynamicFunctionInner>);

pub(crate) struct PrecompiledDynamicFunctionInner {
    pub(crate) kind: DynamicFunctionKind,
    pub(crate) arguments: Vec<Vec<u16>>,
    pub(crate) digest: [u8; DIGEST_BYTES],
    pub(crate) runtime_key: RuntimeArtifactKey,
    pub(crate) module: WasmtimeModule,
    pub(crate) program_initialize_export: String,
    pub(crate) factory_export: String,
}

/// Compile the parameters and body of a Function constructor request to a
/// versioned, architecture-independent Wasm template for the Cargo NativeHost
/// runtime. The optional lookup arguments replace the exact strings the live
/// constructor must receive. The emitted body and its source text still come
/// from `arguments`. Pass an empty slice to compile a zero-argument request.
#[cfg(feature = "compiler")]
pub fn compile_precompiled_dynamic_function_wasm(
    kind: DynamicFunctionKind,
    arguments: &[&str],
    key_arguments: Option<&[&str]>,
) -> Result<Vec<u8>, EngineError> {
    use scriptw_aot_wasm::{
        emit_runtime_function_with_validated_runtime, ValidatedRuntimeArtifact,
    };
    use scriptw_ir::{lower_runtime_function, RuntimeFunctionCompileError};

    run_on_sized_stack(|| {
        let utf16 = |arguments: &[&str]| -> Vec<Vec<u16>> {
            arguments
                .iter()
                .map(|text| text.encode_utf16().collect())
                .collect()
        };
        let arguments = utf16(arguments);
        let program = lower_runtime_function(kind, &arguments, HostSurfacePolicy::default())
            .map_err(|error| match error {
                RuntimeFunctionCompileError::Parse(error) => EngineError::from_parse_error(error),
                error => EngineError::new(error.to_string()),
            })?;
        let (program, arguments) = if let Some(keys) = key_arguments {
            let keys = utf16(keys);
            (program.with_lookup_arguments(&keys), keys)
        } else {
            (program, arguments)
        };
        let owner = native_host_runtime()?;
        let runtime = ValidatedRuntimeArtifact::new(
            owner.compiler_runtime()?,
            IntlCompilationProfile::Minimal,
        )
        .map_err(|error| EngineError::new(error.to_string()))?;
        let artifact = emit_runtime_function_with_validated_runtime(&program, &runtime)
            .map_err(|error| EngineError::from_wasm_emit_error(program.program(), error))?;
        Envelope {
            runtime_key: owner.key(),
            source_identity: *owner.source_identity(),
            kind,
            digest: request_digest(kind, &arguments),
            arguments,
            program_initialize_export: artifact.program_initialize_export(),
            factory_export: artifact.factory_export(),
            wasm: artifact.bytes(),
        }
        .encode()
        .ok_or_else(|| EngineError::new("precompiled dynamic Function envelope is too large"))
    })
}

impl EmbeddedRuntime {
    /// Validate a persisted NativeHost Function template and prepare its Wasm
    /// for the given Engine. The returned handle holds the compiled module so
    /// each matching constructor call can instantiate it directly. The Engine
    /// must enable its Wasm compiler and satisfy [`configure_wasm_runtime`].
    pub fn precompile_dynamic_function_wasm(
        engine: &wasmtime::Engine,
        bytes: &[u8],
    ) -> Result<PrecompiledDynamicFunction, EngineError> {
        run_on_sized_stack(|| {
            let envelope = Envelope::decode(bytes)
                .ok_or_else(|| EngineError::new("invalid precompiled dynamic Function envelope"))?;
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
                        "precompiled dynamic Function requires a supported native compiler Engine",
                    ))
                }
            };
            let runtime = native_host_runtime()?;
            runtime.check_precompiled(envelope.runtime_key, mode)?;
            if runtime.source_identity() != &envelope.source_identity {
                return Err(EngineError::new(
                    "precompiled dynamic Function was produced by a different Scriptw build",
                ));
            }
            validate_wasm(envelope.wasm)?;
            let module = compile_wasm_module(engine, envelope.wasm)?;
            wasm_native_function_compiler::validate_precompiled_module(
                &module,
                envelope.program_initialize_export,
                envelope.factory_export,
            )?;
            Ok(PrecompiledDynamicFunction(Arc::new(
                PrecompiledDynamicFunctionInner {
                    kind: envelope.kind,
                    arguments: envelope.arguments,
                    digest: envelope.digest,
                    runtime_key: envelope.runtime_key,
                    module,
                    program_initialize_export: envelope.program_initialize_export.to_owned(),
                    factory_export: envelope.factory_export.to_owned(),
                },
            )))
        })
    }
}

fn native_host_runtime() -> Result<&'static embedded_runtime::CargoExecutionRuntime, EngineError> {
    embedded_runtime::CargoExecutionRuntime::native_host()
        .transpose()?
        .map(Arc::as_ref)
        .ok_or_else(|| EngineError::new("Cargo NativeHost runtime is unavailable"))
}

fn validate_wasm(wasm: &[u8]) -> Result<(), EngineError> {
    let invalid = |error: wasmparser::BinaryReaderError| {
        EngineError::new(format!(
            "invalid precompiled dynamic Function Wasm: {error}"
        ))
    };
    let mut imports_runtime = false;
    for payload in crate::wasm_parser().parse_all(wasm) {
        match payload.map_err(invalid)? {
            WasmPayload::Version {
                encoding: wasmparser::Encoding::Component,
                ..
            } => {
                return Err(EngineError::new(
                    "precompiled dynamic Function requires a core Wasm module",
                ));
            }
            WasmPayload::StartSection { .. } => {
                return Err(EngineError::new(
                    "precompiled dynamic Function rejects implicit Wasm start functions",
                ));
            }
            WasmPayload::DataSection(segments) => {
                for segment in segments {
                    if matches!(
                        segment.map_err(invalid)?.kind,
                        wasmparser::DataKind::Active { .. }
                    ) {
                        return Err(EngineError::new(
                            "precompiled dynamic Function rejects active Wasm data segments",
                        ));
                    }
                }
            }
            WasmPayload::ElementSection(segments) => {
                for segment in segments {
                    if matches!(
                        segment.map_err(invalid)?.kind,
                        wasmparser::ElementKind::Active { .. }
                    ) {
                        return Err(EngineError::new(
                            "precompiled dynamic Function rejects active Wasm element segments",
                        ));
                    }
                }
            }
            WasmPayload::ImportSection(imports) => {
                for import in imports.into_imports() {
                    let import = import.map_err(invalid)?;
                    match import.module {
                        RUNTIME_IMPORT_NAMESPACE => imports_runtime = true,
                        WASM_HOST_IMPORT_NAMESPACE => {}
                        module => {
                            return Err(EngineError::new(format!(
                                "precompiled dynamic Function rejects Wasm import namespace {module}"
                            )));
                        }
                    }
                }
            }
            _ => {}
        }
    }
    let profile = RuntimeSourceCompilationProfile::from_module(wasm)
        .map_err(|error| EngineError::new(error.to_string()))?;
    if !imports_runtime || profile != RuntimeSourceCompilationProfile::NativeHost {
        return Err(EngineError::new(
            "precompiled dynamic Function requires linked NativeHost Wasm",
        ));
    }
    Ok(())
}

struct Envelope<'a> {
    runtime_key: RuntimeArtifactKey,
    source_identity: [u8; DIGEST_BYTES],
    kind: DynamicFunctionKind,
    digest: [u8; DIGEST_BYTES],
    arguments: Vec<Vec<u16>>,
    program_initialize_export: &'a str,
    factory_export: &'a str,
    wasm: &'a [u8],
}

impl<'a> Envelope<'a> {
    #[cfg(feature = "compiler")]
    fn encode(&self) -> Option<Vec<u8>> {
        let fields = [
            self.program_initialize_export.as_bytes(),
            self.factory_export.as_bytes(),
            self.wasm,
        ];
        let header = MAGIC.len() + 3 * DIGEST_BYTES + 1 + 4;
        let size = self.arguments.iter().try_fold(header, |size, argument| {
            size.checked_add(4)?
                .checked_add(argument.len().checked_mul(2)?)
        })?;
        let size = fields.iter().try_fold(size, |size, field| {
            size.checked_add(4)?.checked_add(field.len())
        })?;
        let size = size.checked_add(DIGEST_BYTES)?;
        if size > MAX_ENVELOPE_BYTES {
            return None;
        }
        let mut bytes = Vec::new();
        bytes.try_reserve_exact(size).ok()?;
        bytes.extend_from_slice(MAGIC);
        bytes.extend_from_slice(self.runtime_key.as_bytes());
        bytes.extend_from_slice(&self.source_identity);
        bytes.push(self.kind.wire());
        bytes.extend_from_slice(&self.digest);
        append_count(&mut bytes, self.arguments.len())?;
        for argument in &self.arguments {
            append_count(&mut bytes, argument.len())?;
            for unit in argument {
                bytes.extend_from_slice(&unit.to_le_bytes());
            }
        }
        for field in fields {
            append_count(&mut bytes, field.len())?;
            bytes.extend_from_slice(field);
        }
        let checksum = Sha256::digest(&bytes);
        bytes.extend_from_slice(&checksum);
        Some(bytes)
    }

    fn decode(bytes: &'a [u8]) -> Option<Self> {
        if bytes.len() > MAX_ENVELOPE_BYTES {
            return None;
        }
        let (frame, checksum) = bytes.split_at_checked(bytes.len().checked_sub(DIGEST_BYTES)?)?;
        let mut reader = Reader(frame.strip_prefix(MAGIC)?);
        if Sha256::digest(frame).as_slice() != checksum {
            return None;
        }
        let runtime_key =
            RuntimeArtifactKey::from_bytes(reader.take(DIGEST_BYTES)?.try_into().ok()?);
        let source_identity = reader.take(DIGEST_BYTES)?.try_into().ok()?;
        let kind = DynamicFunctionKind::from_wire(reader.take(1)?[0])?;
        let digest: [u8; DIGEST_BYTES] = reader.take(DIGEST_BYTES)?.try_into().ok()?;
        let argument_count = reader.count()?;
        if argument_count > reader.0.len() / 4 {
            return None;
        }
        let mut arguments = Vec::new();
        arguments.try_reserve_exact(argument_count).ok()?;
        for _ in 0..argument_count {
            let count = reader.count()?;
            let units = reader.take(count.checked_mul(2)?)?;
            let mut argument = Vec::new();
            argument.try_reserve_exact(count).ok()?;
            argument.extend(
                units
                    .chunks_exact(2)
                    .map(|pair| u16::from_le_bytes([pair[0], pair[1]])),
            );
            arguments.push(argument);
        }
        if reader.bytes()? != PROGRAM_INITIALIZE_EXPORT.as_bytes()
            || reader.bytes()? != RUNTIME_FUNCTION_FACTORY_EXPORT.as_bytes()
        {
            return None;
        }
        let wasm = reader.bytes()?;
        if !reader.0.is_empty() || request_digest(kind, &arguments) != digest {
            return None;
        }
        Some(Self {
            runtime_key,
            source_identity,
            kind,
            digest,
            arguments,
            program_initialize_export: PROGRAM_INITIALIZE_EXPORT,
            factory_export: RUNTIME_FUNCTION_FACTORY_EXPORT,
            wasm,
        })
    }
}

#[cfg(feature = "compiler")]
fn append_count(out: &mut Vec<u8>, count: usize) -> Option<()> {
    out.extend_from_slice(&u32::try_from(count).ok()?.to_le_bytes());
    Some(())
}

struct Reader<'a>(&'a [u8]);

impl<'a> Reader<'a> {
    fn take(&mut self, size: usize) -> Option<&'a [u8]> {
        let (bytes, rest) = self.0.split_at_checked(size)?;
        self.0 = rest;
        Some(bytes)
    }

    fn count(&mut self) -> Option<usize> {
        usize::try_from(u32::from_le_bytes(self.take(4)?.try_into().ok()?)).ok()
    }

    fn bytes(&mut self) -> Option<&'a [u8]> {
        let size = self.count()?;
        self.take(size)
    }
}
