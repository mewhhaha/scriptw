//! Real compiled P/R in an embedder-owned Wasmtime Engine, Store and Linker.
//!
//! This Portable boundary retains no source compiler. Declared foreign
//! implementations live in the embedder's linker; mutable application data,
//! retained JavaScript roots and pending resolvers belong to its actual Store.
use super::*;
use scriptw_ir::foreign::ForeignModuleRegistry;
use std::any::Any;
use wasmtime::{AsContext, AsContextMut, ExnRef, ExnRefPre, ExnType, FuncType, Instance, ValType};

#[cfg(feature = "benchmark-module-images")]
mod benchmark_module_images;
#[cfg(feature = "benchmark-module-images")]
pub use benchmark_module_images::{
    BenchmarkModuleImage, BenchmarkModuleImages, BenchmarkModuleSection, BenchmarkModuleSections,
};

mod async_host;
mod foreign_host;
mod layout;
mod operations;
pub use operations::{HttpRequestArguments, HttpRequestEntry};
mod precompiled;
mod values;
mod wasm_program;
use async_host::ForeignAsyncState;
pub use async_host::ForeignCompleter;
pub use foreign_host::{ForeignArguments, ForeignValue};
#[cfg(feature = "compiler")]
use layout::NativeLayoutBuild;
pub use layout::{
    NativeFunctionPlacement, NativeLayoutFunction, NativeLayoutMap, NativeStartupLayoutMap,
};
pub use operations::HostArgument;
#[cfg(all(target_os = "linux", not(miri)))]
pub use precompiled::NativeImagePrefetch;
pub use precompiled::{
    configure_precompiled_wasm_runtime, PrecompiledEmbeddedProgram, PrecompiledProgramFormat,
};
use values::{embedded_error, retained_completion};
pub use values::{EmbeddedEvaluation, JsCompletion, JsPromiseState, JsValue, JsValueKind};

#[cfg(all(test, feature = "compiler"))]
mod decimal_helper_tests;
#[cfg(all(test, feature = "compiler"))]
mod tests;

/// Opaque Scriptw host state with one independently owned application value.
///
/// Create this with [`EmbeddedRuntime::new_state`], then put it into the
/// embedder's own `wasmtime::Store`. Do not replace/move the state out of a
/// live Store: Wasmtime resources and the registered exception tag belong to
/// that Store. No state, Store, JavaScript Realm or foreign implementation is
/// pooled by this API.
pub struct WasmStoreState {
    pub(super) weak: wasm_gc_weak_host::WeakGcState,
    #[cfg(feature = "native-source-compiler")]
    pub(super) native_source_compiler:
        Option<Arc<wasm_native_source_compiler::NativeSourceCompilerContext>>,
    #[cfg(feature = "native-source-compiler")]
    pub(super) native_template_instances: memory_module_cache::MemoryNativeInstanceCache,
    pub(super) realm: Realm,
    pub(super) output_events: WasmOutputEvents,
    pub(super) intl_kernel: intl_data_images::WasmIntlKernel,
    pub(super) can_block: bool,
    pub(super) monotonic_clock_origin: MonotonicClockInstant,
    pub(super) shared_memory_backing: Option<Arc<WasmSharedMemoryBacking>>,
    pub(super) async_waiters: Arc<WasmStoreAsyncWaiters>,
    pub(super) agent_group: Option<Arc<WasmAgentGroup>>,
    pub(super) agent_commands: Option<Arc<Mutex<std::sync::mpsc::Receiver<WasmAgentCommand>>>>,
    pub(super) agent_leaving: Option<Arc<std::sync::atomic::AtomicBool>>,
    pub(super) limits: WasmtimeStoreLimits,
    pub(super) user_data: Option<Box<dyn Any + Send>>,
    pub(super) embedding: Option<StoreEmbeddingState>,
}

impl WasmStoreState {
    /// Whether this agent's JS heap owns native Wasm memory views.
    pub fn has_external_memory_views(&self) -> bool {
        self.shared_memory_backing.as_ref().is_some_and(|backing| {
            backing
                .live_external_views
                .load(std::sync::atomic::Ordering::Relaxed)
                != 0
        })
    }

    /// Attaches one deployment's compiled functions to this Cargo NativeHost Store.
    /// Instantiating them still binds this Store's imports, Realm, and initialization data.
    #[cfg(feature = "native-source-compiler")]
    pub fn use_native_function_artifacts(
        &mut self,
        artifacts: crate::NativeFunctionArtifacts,
    ) -> Result<(), EngineError> {
        let compiler = self
            .native_source_compiler
            .as_ref()
            .ok_or_else(|| EngineError::new("function artifacts require a NativeHost Store"))?;
        compiler.attach_function_artifacts(artifacts)
    }

    /// Retrieve only this Store's application data, with checked Rust typing.
    pub fn user_data<T: Any>(&self) -> Option<&T> {
        self.user_data.as_ref()?.downcast_ref()
    }

    pub fn user_data_mut<T: Any>(&mut self) -> Option<&mut T> {
        self.user_data.as_mut()?.downcast_mut()
    }

    /// Optional standard Wasmtime limiter storage. The embedder chooses
    /// whether to attach it using `store.limiter`, or supplies its own limiter.
    pub fn limits_mut(&mut self) -> &mut wasmtime::StoreLimits {
        &mut self.limits
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) struct RuntimeAuthorityId(std::num::NonZeroU64);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) struct StoreAuthorityId(std::num::NonZeroU64);

static NEXT_RUNTIME_AUTHORITY_ID: std::sync::atomic::AtomicU64 =
    std::sync::atomic::AtomicU64::new(1);
static NEXT_STORE_AUTHORITY_ID: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

impl RuntimeAuthorityId {
    fn next() -> Self {
        let id = NEXT_RUNTIME_AUTHORITY_ID
            .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |next| {
                next.checked_add(1)
            })
            .unwrap_or_else(|exhausted| {
                panic!("embedded runtime authority ID space exhausted at {exhausted}")
            });
        Self(std::num::NonZeroU64::new(id).expect("runtime authority ID allocator produced zero"))
    }
}

impl StoreAuthorityId {
    fn next() -> Self {
        let id = NEXT_STORE_AUTHORITY_ID
            .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |next| {
                next.checked_add(1)
            })
            .unwrap_or_else(|exhausted| {
                panic!("embedded store authority ID space exhausted at {exhausted}")
            });
        Self(std::num::NonZeroU64::new(id).expect("store authority ID allocator produced zero"))
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum StorePhase {
    Fresh,
    Registered,
    Instantiated,
    Evaluated,
    EvaluatedNormally,
    Failed,
}

pub(super) struct StoreEmbeddingState {
    module: RuntimeAuthorityId,
    store: StoreAuthorityId,
    phase: StorePhase,
    error_tag: Option<wasmtime::Tag>,
    async_host: ForeignAsyncState,
    pub(super) precompiled_functions:
        Option<Arc<wasm_native_function_compiler::PrecompiledFunctionContext>>,
}

/// How Cranelift compiles an embedded program: its optimization level and
/// register allocator, always chosen together.
///
/// The default is [`Speed`](Self::Speed). An embedder compiles a program once
/// and runs it many times in retained Realms, where faster code repays the
/// longer compilation. [`Fast`](Self::Fast) suits one-shot execution.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum NativeCompilationPolicy {
    /// Cranelift `OptLevel::Speed` with the backtracking register allocator.
    #[default]
    Speed,
    /// Cranelift `OptLevel::None` with the single-pass register allocator:
    /// the cheapest compilation, at the cost of slower code.
    Fast,
    /// Cranelift `OptLevel::SpeedAndSize` with the backtracking register
    /// allocator: smaller native code and faster compilation than `Speed`.
    SizeOptimized,
}

impl NativeCompilationPolicy {
    fn settings(self) -> (WasmNativeCompilationMode, wasmtime::RegallocAlgorithm) {
        match self {
            Self::Speed => (
                WasmNativeCompilationMode::Speed,
                wasmtime::RegallocAlgorithm::Backtracking,
            ),
            Self::Fast => (
                WasmNativeCompilationMode::Fast,
                wasmtime::RegallocAlgorithm::SinglePass,
            ),
            Self::SizeOptimized => (
                WasmNativeCompilationMode::SizeOptimized,
                wasmtime::RegallocAlgorithm::Backtracking,
            ),
        }
    }
}

/// Initialize Scriptw's required Wasmtime configuration with a native
/// compilation `policy` (pass `NativeCompilationPolicy::default()`, Speed,
/// unless compilation cost dominates) and the process job count `jobs` (pass
/// [`CompilationJobs::current()`], or the value [`configure_compilation_jobs`]
/// returned). With more than one job, Wasmtime compiles a module's functions in
/// parallel on Scriptw's bounded pool of exactly that many threads; see
/// [`CompilationJobs`] for the memory each job costs. Apply any fuel settings
/// after this call. This sets the copying-GC baseline without epoch checks:
/// compiled code is stopped through `wasmtime::Store::interrupt_handle`, and
/// callers own that handle and any deadline. Evaluation neither requests nor
/// cancels an interrupt.
pub fn configure_wasm_runtime(
    config: &mut wasmtime::Config,
    policy: NativeCompilationPolicy,
    jobs: CompilationJobs,
) {
    configure_runtime_capabilities(config, policy);
    config.parallel_compilation(jobs.parallel());
}

/// The required capabilities and native policy, without a compiler job count.
fn configure_runtime_capabilities(config: &mut wasmtime::Config, policy: NativeCompilationPolicy) {
    let (mode, allocator) = policy.settings();
    *config = wasmtime_config::base_config(mode, wasmtime::WasmBacktraceDetails::Environment);
    config.cranelift_regalloc_algorithm(allocator);
}

/// Immutable, admitted program and its matching runtime for one actual Engine.
/// Different applications may share the same R; their foreign functions remain
/// P imports and are resolved separately in each caller-owned Linker/Store.
#[cfg_attr(
    not(feature = "benchmark-module-images"),
    doc = "
The default product API has no benchmark module-image/section hook:
```compile_fail,E0432
use scriptw_engine::{BenchmarkModuleImage, BenchmarkModuleImages, BenchmarkModuleSection, BenchmarkModuleSections};
```
"
)]
pub struct EmbeddedRuntime {
    engine: WasmtimeEngine,
    modules: wasm_runtime_link::WasmModules,
    foreign: ForeignModuleRegistry,
    intl: intl_data_images::WasmIntlKernel,
    authority: RuntimeAuthorityId,
    /// Bounded cache of untouched 0-page shared-memory reservations for
    /// on-demand Engines. `None` on pooled Engines (so idle slots never hold
    /// Wasmtime `PoolMemoryPermit`s), when the program imports no shared
    /// memory, or when the declared minimum is non-zero.
    shared_memory_pool: Option<Arc<wasm_shared_resource::UnusedSharedMemoryPool>>,
    has_standalone_main_export: bool,
    has_standalone_main_func: bool,
    host_linker: OnceLock<Arc<WasmtimeLinker<WasmStoreState>>>,
    prepared_linkage: OnceLock<wasm_runtime_link::PreparedLinkage>,
    /// Where a Collect-mode P keeps its execution profile; `None` for any
    /// other P.
    profile_sites: Option<execution_profile::ProfileSites>,
    native_runtime_key: Option<scriptw_aot_wasm::RuntimeArtifactKey>,
    /// Optional `NativeHost` runtime artifact + policy enabling runtime `eval`/`Function`
    /// native compilation via `wtime-aot` inside embedded Stores.
    #[cfg(feature = "native-source-compiler")]
    native_source: Option<(
        wasm_runtime_link::ProgramRuntime,
        WasmCompilationPolicy,
        WasmNativeCompilationMode,
    )>,
}

/// A runtime admitted for instantiation with Scriptw's standard host bindings.
/// The reusable linkage belongs to the runtime's Engine. Each instantiation
/// still creates fresh guest instances in the caller's Store.
pub struct PreparedEmbeddedRuntime<'a> {
    runtime: &'a EmbeddedRuntime,
    linkage: wasm_runtime_link::StandardLinkage<'a>,
}

impl PreparedEmbeddedRuntime<'_> {
    /// Instantiate in a fresh Store created with this runtime's
    /// [`EmbeddedRuntime::new_state`]. The Store's limiter and execution
    /// controls are supplied by the caller.
    pub fn instantiate(
        &self,
        store: &mut WasmtimeStore<WasmStoreState>,
    ) -> Result<EmbeddedInstance, EngineError> {
        run_on_execution_stack(|| {
            self.runtime.check_store(store, StorePhase::Fresh)?;
            store.data_mut().embedding.as_mut().unwrap().phase = StorePhase::Failed;
            let (program, roots) = self.linkage.instantiate(store)?;
            let instance_count = store.instance_count();
            self.runtime
                .bind_instance(store, program, roots, instance_count)
        })
    }
}

impl EmbeddedRuntime {
    #[cfg(feature = "compiler")]
    /// Admit persisted requirements and compile actual Wasm, without parsing JS,
    /// resolving source files or installing a Rust foreign-closure registry.
    pub fn compile(engine: &wasmtime::Engine, artifact: &Artifact) -> Result<Self, EngineError> {
        Self::compile_with_profile(engine, artifact, false, None, None)
    }

    /// Like [`Self::compile`], but admits a `NativeHost` artifact emitted by
    /// [`Engine::emit_wasm_native_host`] so dynamic `eval` and `new Function`
    /// compile natively against the live embedded runtime `R`.
    #[cfg(feature = "native-source-compiler")]
    pub fn compile_native_host(
        engine: &wasmtime::Engine,
        artifact: &Artifact,
    ) -> Result<Self, EngineError> {
        Self::compile_with_profile(engine, artifact, true, None, None)
    }

    /// Compiles a `NativeHost` artifact into serialized native program bytes
    /// suitable for build-time embedding and later loading via
    /// [`Self::from_precompiled_native_host_program`].
    #[cfg(feature = "native-source-compiler")]
    pub fn precompile_native_host_program(
        engine: &wasmtime::Engine,
        artifact: &Artifact,
    ) -> Result<Vec<u8>, EngineError> {
        let runtime = Self::compile_native_host(engine, artifact)?;
        runtime.modules.program.serialize().map_err(|error| {
            EngineError::new(format!(
                "precompiled native-host program serialization failed: {error:#}"
            ))
        })
    }

    /// Loads a build-time precompiled `NativeHost` program module directly against
    /// the Cargo-embedded `NativeHost` runtime `R` without running JS lowering,
    /// Wasm emission, or AOT compilation.
    ///
    /// # Safety
    ///
    /// `serialized_program` must be the exact unchanged output of
    /// `precompile_native_host_program` produced by this same compiler
    /// build and target architecture.
    pub unsafe fn from_precompiled_native_host_program(
        engine: &wasmtime::Engine,
        serialized_program: &[u8],
        foreign: ForeignModuleRegistry,
    ) -> Result<Self, EngineError> {
        Self::from_precompiled_native_host_program_with(engine, foreign, |engine| {
            // SAFETY: caller upholds the `precompile_native_host_program` provenance contract.
            unsafe { WasmtimeModule::deserialize(engine, serialized_program) }
        })
    }

    /// Loads a build-time precompiled `NativeHost` program module directly from
    /// an open file (zero-copy `mmap` on Linux) against the `NativeHost`
    /// runtime `R` without running JS lowering, Wasm emission, or AOT
    /// compilation.
    ///
    /// # Safety
    ///
    /// `file` must contain the exact unchanged output of
    /// `precompile_native_host_program` produced by this same compiler build
    /// and target architecture, and must not be mutated while loaded.
    pub unsafe fn from_precompiled_native_host_program_file(
        engine: &wasmtime::Engine,
        file: std::fs::File,
        foreign: ForeignModuleRegistry,
    ) -> Result<Self, EngineError> {
        Self::from_precompiled_native_host_program_with(engine, foreign, |engine| {
            // SAFETY: caller upholds the `precompile_native_host_program` provenance contract.
            unsafe { WasmtimeModule::deserialize_open_file(engine, file) }
        })
    }

    fn from_precompiled_native_host_program_with<F>(
        engine: &wasmtime::Engine,
        foreign: ForeignModuleRegistry,
        deserialize: F,
    ) -> Result<Self, EngineError>
    where
        F: FnOnce(&wasmtime::Engine) -> Result<WasmtimeModule, wasmtime::Error> + Send,
    {
        run_on_sized_stack(|| {
            PRODUCT_WASMTIME_POLICY
                .verify_engine(engine)
                .map_err(EngineError::new)?;
            let mode = match engine.get_cranelift_opt_level() {
                Some(wasmtime::OptLevel::None) => WasmNativeCompilationMode::Fast,
                Some(wasmtime::OptLevel::Speed) => WasmNativeCompilationMode::Speed,
                Some(wasmtime::OptLevel::SpeedAndSize) => WasmNativeCompilationMode::SizeOptimized,
                Some(other) => {
                    return Err(EngineError::new(format!(
                        "unsupported embedding optimization level: {other:?}"
                    )));
                }
                None => {
                    return Err(EngineError::new(
                        "NativeHost embedding requires a supported native compiler Engine",
                    ));
                }
            };
            let owner = embedded_runtime::CargoExecutionRuntime::native_host()
                .transpose()?
                .ok_or_else(|| {
                    EngineError::new("Cargo NativeHost embedded runtime is unavailable")
                })?;
            let mut loading = WasmRuntimeModuleLoading::default();
            let started = std::time::Instant::now();
            let runtime_module = owner.load(engine, owner.key(), mode)?;
            loading.runtime = started.elapsed();
            loading.runtime_cache = Some(WasmRuntimeModuleCacheOutcome::Bypassed);
            let intl = intl_data_images::WasmIntlKernel::cargo_minimal(Arc::clone(owner));
            let started = std::time::Instant::now();
            let program = deserialize(engine).map_err(|error| {
                EngineError::new(format!(
                    "precompiled native-host program is incompatible: {error:#}"
                ))
            })?;
            loading.program = started.elapsed();
            let modules = wasm_runtime_link::WasmModules::new(
                program,
                Some(runtime_module),
                WasmModuleMemoryCacheOutcome::Bypassed,
                WasmRuntimeMatchedImageCacheOutcome::NotAccessed,
                loading,
            )?;
            let mut runtime = Self::from_admitted_modules(engine, modules, foreign, intl);
            runtime.native_runtime_key = Some(owner.key());
            #[cfg(feature = "native-source-compiler")]
            {
                runtime.native_source = Some((
                    wasm_runtime_link::ProgramRuntime::Cargo(owner),
                    WasmCompilationPolicy::from_options(&CompileOptions::default()),
                    mode,
                ));
            }
            Ok(runtime)
        })
    }

    #[cfg(feature = "compiler")]
    fn compile_with_profile(
        engine: &wasmtime::Engine,
        artifact: &Artifact,
        allow_native_host: bool,
        size_optimizer: Option<&std::path::Path>,
        layout: Option<&mut NativeLayoutBuild<'_>>,
    ) -> Result<Self, EngineError> {
        run_on_sized_stack(|| {
            let foreign = artifact.foreign_modules()?;
            PRODUCT_WASMTIME_POLICY
                .verify_engine(engine)
                .map_err(EngineError::new)?;
            // A parallel Engine compiling outside the bounded pool would use
            // Rayon's global pool, one thread per CPU.
            CompilationJobs::verify_engine(engine)?;
            let actual_profile =
                scriptw_aot_wasm::RuntimeSourceCompilationProfile::from_module(&artifact.bytes)
                    .map_err(|error| EngineError::new(error.to_string()))?;
            let expected_profile = if allow_native_host {
                scriptw_aot_wasm::RuntimeSourceCompilationProfile::NativeHost
            } else {
                scriptw_aot_wasm::RuntimeSourceCompilationProfile::Portable
            };
            if actual_profile != expected_profile {
                return Err(EngineError::new(
                    "embedding requires Portable Wasm; native source compilation is not an embedding capability",
                ));
            }
            let mode = match engine.get_cranelift_opt_level() {
                Some(wasmtime::OptLevel::None) => WasmNativeCompilationMode::Fast,
                Some(wasmtime::OptLevel::Speed) => WasmNativeCompilationMode::Speed,
                Some(wasmtime::OptLevel::SpeedAndSize) => WasmNativeCompilationMode::SizeOptimized,
                Some(other) => {
                    return Err(EngineError::new(format!(
                        "unsupported embedding optimization level: {other:?}"
                    )));
                }
                None => {
                    return Err(EngineError::new(
                        "embedding requires a Wasmtime native compiler",
                    ));
                }
            };
            // P/R must be inert until explicit embedder instantiation. Generated
            // modules have no start function; external bytes cannot add one.
            // The same walk keeps a Collect-mode P's profile sites section.
            let mut profile_sites = execution_profile::ProfileSitesScan::default();
            let skip_admitted_cargo_runtime = allow_native_host
                && artifact.runtime.as_ref().is_some_and(|rt| {
                    rt.0.immutable_build_package_digest(scriptw_runtime_image::package())
                        .is_some()
                });
            for bytes in [
                Some(artifact.bytes.as_slice()),
                (!skip_admitted_cargo_runtime)
                    .then(|| artifact.runtime.as_ref().map(LinkedRuntime::bytes))
                    .flatten(),
            ]
            .into_iter()
            .flatten()
            {
                let program = std::ptr::eq(bytes, artifact.bytes.as_slice());
                for payload in crate::wasm_parser().parse_all(bytes) {
                    match payload.map_err(|error| EngineError::new(error.to_string()))? {
                        WasmPayload::StartSection { .. } => {
                            return Err(EngineError::new(
                                "embedding rejects implicit Wasm start functions",
                            ));
                        }
                        WasmPayload::CustomSection(section) if program => {
                            profile_sites.observe(&section)?;
                        }
                        _ => {}
                    }
                }
            }
            let profile_sites = profile_sites.finish();
            let mut program = artifact.program();
            let intl = wasm_runtime_link::intl_kernel_for(program)?;
            // Program requirements and compiler metadata belong to the canonical
            // Wasm. Only the AOT compiler and its cache see the derived view.
            let optimized = size_optimizer
                .map(|tool| scriptw_aot_wasm::optimize_native_program_for_size(program.bytes, tool))
                .transpose()
                .map_err(EngineError::new)?;
            if let Some(optimized) = &optimized {
                program = program.with_native_size_view(optimized);
            }
            let mut startup = None;
            if let Some(layout) = layout {
                let (order, outline) = layout.prepare(program.bytes)?;
                program = program.with_native_layout(order, outline);
                startup = layout.startup.as_mut();
            }
            let modules = wasm_runtime_link::compile_modules_with_startup(
                engine,
                program,
                WasmModuleMemoryCachePolicy::BypassRetention,
                true,
                mode,
                WasmRuntimeImagePolicy::EmbeddedBuild,
                startup,
            )?;
            let mut runtime = Self::from_admitted_modules(engine, modules, foreign, intl);
            runtime.profile_sites = profile_sites;
            if allow_native_host {
                runtime.native_runtime_key = artifact.runtime.as_ref().map(LinkedRuntime::key);
            }
            #[cfg(feature = "native-source-compiler")]
            if allow_native_host {
                let rt_artifact = artifact
                    .runtime
                    .as_ref()
                    .map(|r| Arc::clone(&r.0))
                    .ok_or_else(|| {
                        EngineError::new("NativeHost embedding requires a linked runtime artifact")
                    })?;
                let policy = artifact.compilation_policy.clone().unwrap_or_else(|| {
                    WasmCompilationPolicy::from_options(&CompileOptions::default())
                });
                runtime.native_source = Some((
                    wasm_runtime_link::ProgramRuntime::Raw(rt_artifact),
                    policy,
                    mode,
                ));
            }
            Ok(runtime)
        })
    }

    fn from_admitted_modules(
        engine: &WasmtimeEngine,
        modules: wasm_runtime_link::WasmModules,
        foreign: ForeignModuleRegistry,
        intl: intl_data_images::WasmIntlKernel,
    ) -> Self {
        let shared_memory_pool = engine
            .pooling_allocator_metrics()
            .is_none()
            .then(|| modules.memories().shared())
            .flatten()
            .filter(|ty| ty.minimum() <= 1)
            .cloned()
            .map(wasm_shared_resource::UnusedSharedMemoryPool::new);
        let has_standalone_main_export = modules
            .program
            .get_export_index(scriptw_aot_wasm::STANDALONE_MAIN_EXPORT)
            .is_some();
        let has_standalone_main_func = has_standalone_main_export
            && matches!(
                modules
                    .program
                    .get_export(scriptw_aot_wasm::STANDALONE_MAIN_EXPORT),
                Some(WasmtimeExternType::Func(_))
            );
        Self {
            engine: engine.clone(),
            modules: modules.retain_linkage(),
            foreign,
            intl,
            authority: RuntimeAuthorityId::next(),
            shared_memory_pool,
            has_standalone_main_export,
            has_standalone_main_func,
            host_linker: OnceLock::new(),
            prepared_linkage: OnceLock::new(),
            profile_sites: None,
            native_runtime_key: None,
            #[cfg(feature = "native-source-compiler")]
            native_source: None,
        }
    }

    fn cached_host_linker(&self) -> Result<&Arc<WasmtimeLinker<WasmStoreState>>, EngineError> {
        if let Some(linker) = self.host_linker.get() {
            return Ok(linker);
        }
        let built = host_imports::build(
            &self.engine,
            self.modules.host(),
            self.modules.additional_host_imports(),
        )?;
        Ok(self.host_linker.get_or_init(|| Arc::new(built)))
    }

    /// Pre-resolve the standard bindings for a Portable runtime. The resulting
    /// plan can serve any number of fresh Stores without a per-Store Linker.
    pub fn prepare_standard(&self) -> Result<PreparedEmbeddedRuntime<'_>, EngineError> {
        let error = || EngineError::new("program requires a caller-owned Linker");
        if !self.foreign.is_empty() || self.foreign.error_tag().is_some() {
            return Err(error());
        }
        #[cfg(feature = "native-source-compiler")]
        if self.native_source.is_some() {
            return Err(error());
        }
        let linkage = if let Some(linkage) = self.prepared_linkage.get() {
            linkage
        } else {
            let base = self.cached_host_linker()?;
            self.prepared_linkage
                .get_or_init(|| wasm_runtime_link::PreparedLinkage::new(base, &self.modules))
        };
        Ok(PreparedEmbeddedRuntime {
            runtime: self,
            linkage: linkage
                .standard(self.modules.runtime.is_some())
                .ok_or_else(error)?,
        })
    }

    /// Construct one fresh host state. The caller creates and retains the Store
    /// and chooses its resource limiter, fuel and interruption policy.
    pub fn new_state<T: Any + Send>(
        &self,
        realm: Realm,
        user_data: T,
    ) -> Result<WasmStoreState, EngineError> {
        if self
            .intl
            .identity()
            .is_some_and(|identity| !realm.system_time_zone().is_compatible_with(identity))
        {
            return Err(EngineError::new(
                "configured system time zone differs from embedded Intl data",
            ));
        }
        let shared = self
            .modules
            .memories()
            .shared()
            .map(|ty| {
                if let Some(pool) = &self.shared_memory_pool {
                    let memory = match pool.checkout(ty) {
                        Some(memory) => memory,
                        None => WasmtimeSharedMemory::new(&self.engine, ty.clone()).map_err(
                            |error| EngineError::new(format!("embedding shared memory: {error:#}")),
                        )?,
                    };
                    Ok(WasmSharedMemoryBacking::new_pooled(
                        memory,
                        Arc::downgrade(pool),
                    ))
                } else {
                    WasmtimeSharedMemory::new(&self.engine, ty.clone())
                        .map(WasmSharedMemoryBacking::new)
                        .map_err(|error| {
                            EngineError::new(format!("embedding shared memory: {error:#}"))
                        })
                }
            })
            .transpose()?;
        Ok(WasmStoreState {
            weak: Default::default(),
            #[cfg(feature = "native-source-compiler")]
            native_source_compiler: None,
            #[cfg(feature = "native-source-compiler")]
            native_template_instances: Default::default(),
            monotonic_clock_origin: realm.host_clock().monotonic_instant(),
            realm,
            output_events: WasmOutputEvents::capture(),
            intl_kernel: self.intl.clone(),
            can_block: false,
            async_waiters: WasmStoreAsyncWaiters::new(shared.as_ref().map(Arc::clone)),
            shared_memory_backing: shared,
            agent_group: None,
            agent_commands: None,
            agent_leaving: None,
            limits: WasmtimeStoreLimitsBuilder::new()
                .memory_size(WASM_STORE_MEMORY_CAP_BYTES)
                .build(),
            user_data: Some(Box::new(user_data)),
            embedding: Some(StoreEmbeddingState {
                module: self.authority,
                store: StoreAuthorityId::next(),
                phase: StorePhase::Fresh,
                error_tag: None,
                async_host: ForeignAsyncState::new(),
                precompiled_functions: None,
            }),
        })
    }

    fn check(
        &self,
        store: &WasmtimeStore<WasmStoreState>,
        linker: &WasmtimeLinker<WasmStoreState>,
        phase: StorePhase,
    ) -> Result<(), EngineError> {
        if !WasmtimeEngine::same(linker.engine(), &self.engine) {
            return Err(EngineError::new(
                "embedding Store/Linker belongs to a different actual Engine",
            ));
        }
        self.check_store(store, phase)
    }

    fn check_store(
        &self,
        store: &WasmtimeStore<WasmStoreState>,
        phase: StorePhase,
    ) -> Result<(), EngineError> {
        if !WasmtimeEngine::same(store.engine(), &self.engine) {
            return Err(EngineError::new(
                "embedding Store/Linker belongs to a different actual Engine",
            ));
        }
        let state = store
            .data()
            .embedding
            .as_ref()
            .ok_or_else(|| EngineError::new("Store has no admitted embedding state"))?;
        if state.module != self.authority || state.phase != phase {
            return Err(EngineError::new(
                "embedding program/Store authority or lifecycle differs",
            ));
        }
        Ok(())
    }

    /// Add Scriptw's checked host callbacks and private per-Store resources to
    /// an ordinary caller-owned Linker. Foreign `func_wrap` entries are supplied
    /// independently by the embedder. This never changes Store limits/deadlines.
    pub fn register(
        &self,
        store: &mut WasmtimeStore<WasmStoreState>,
        linker: &mut WasmtimeLinker<WasmStoreState>,
    ) -> Result<(), EngineError> {
        self.check(store, linker, StorePhase::Fresh)?;
        store.data_mut().embedding.as_mut().unwrap().phase = StorePhase::Failed;
        if !linker.try_extend_from_shared(self.cached_host_linker()?) {
            host_imports::register(
                linker,
                self.modules.host(),
                self.modules.additional_host_imports(),
            )?;
        }
        // R defines its own private memory; instantiation links it into P.
        if let crate::host_memory_imports::PrivateMemory::Imported(ty) =
            self.modules.memories().private()
        {
            let memory = WasmtimeMemory::new(&mut *store, ty.clone()).map_err(|error| {
                EngineError::new(format!("embedding private memory: {error:#}"))
            })?;
            linker
                .define(
                    &*store,
                    WASM_HOST_IMPORT_NAMESPACE,
                    WASM_HOST_IMPORT_PRIVATE_MEMORY,
                    memory,
                )
                .map_err(|error| EngineError::new(error.to_string()))?;
        }
        if let Some(backing) = store.data().shared_memory_backing.as_ref() {
            // Exposing the shared memory to a caller-owned Linker allows it to
            // outlive this Store; permanently opt out of 0-page recycling.
            backing.disable_recycling();
            let memory = backing.memory.clone();
            linker
                .define(
                    &*store,
                    WASM_HOST_IMPORT_NAMESPACE,
                    WASM_HOST_IMPORT_SHARED_MEMORY,
                    memory,
                )
                .map_err(|error| EngineError::new(error.to_string()))?;
        }
        if let Some(declaration) = self.foreign.error_tag() {
            let exception = ExnType::new(&self.engine, [ValType::I32])
                .map_err(|error| EngineError::new(error.to_string()))?;
            let tag = wasmtime::Tag::new(&mut *store, &exception.tag_type())
                .map_err(|error| EngineError::new(error.to_string()))?;
            linker
                .define(&*store, declaration.module(), declaration.name(), tag)
                .map_err(|error| EngineError::new(error.to_string()))?;
            store.data_mut().embedding.as_mut().unwrap().error_tag = Some(tag);
        }
        store.data_mut().embedding.as_mut().unwrap().phase = StorePhase::Registered;
        Ok(())
    }

    /// Check actual foreign import values/types before instantiating R or P,
    /// then create a fresh instance pair in the caller's Store.
    pub fn instantiate(
        &self,
        store: &mut WasmtimeStore<WasmStoreState>,
        linker: &mut WasmtimeLinker<WasmStoreState>,
    ) -> Result<EmbeddedInstance, EngineError> {
        run_on_execution_stack(|| self.instantiate_inner(store, linker))
    }

    fn instantiate_inner(
        &self,
        store: &mut WasmtimeStore<WasmStoreState>,
        linker: &mut WasmtimeLinker<WasmStoreState>,
    ) -> Result<EmbeddedInstance, EngineError> {
        self.check(store, linker, StorePhase::Registered)?;
        store.data_mut().embedding.as_mut().unwrap().phase = StorePhase::Failed;
        for import in self.modules.foreign_imports() {
            let actual = linker
                .get(&mut *store, &import.module, &import.name)
                .map_err(|error| {
                    EngineError::new(format!(
                        "missing declared foreign import {}.{}: {error:#}",
                        import.module, import.name
                    ))
                })?;
            let matches = match (&import.ty, actual.ty(&*store)) {
                (WasmtimeExternType::Func(expected), WasmtimeExternType::Func(actual)) => {
                    FuncType::eq(expected, &actual)
                }
                (WasmtimeExternType::Tag(expected), WasmtimeExternType::Tag(actual)) => {
                    FuncType::eq(expected.ty(), actual.ty())
                }
                _ => false,
            };
            if !matches {
                return Err(EngineError::new(format!(
                    "foreign import type mismatch: {}.{}",
                    import.module, import.name
                )));
            }
            if let WasmtimeExtern::Tag(actual_tag) = actual {
                let expected_tag = store
                    .data()
                    .embedding
                    .as_ref()
                    .unwrap()
                    .error_tag
                    .ok_or_else(|| {
                        EngineError::new("foreign error tag has no registered Store authority")
                    })?;
                if !wasmtime::Tag::eq(&actual_tag, &expected_tag, &*store) {
                    return Err(EngineError::new(
                        "foreign error tag differs from the registered Store tag",
                    ));
                }
            }
        }
        let prepared = self
            .host_linker
            .get()
            .filter(|base| linker.has_unshadowed_shared_definitions(base))
            .map(|base| {
                self.prepared_linkage
                    .get_or_init(|| wasm_runtime_link::PreparedLinkage::new(base, &self.modules))
            });
        if prepared.is_none() && self.has_standalone_main_export {
            return Err(EngineError::new(
                "standalone program requires the standard unshadowed host linker",
            ));
        }
        let (program, roots) =
            wasm_runtime_link::instantiate_with_linkage(linker, store, &self.modules, prepared)?;
        let base_instance_count = store.instance_count();
        if let Some(runtime_key) = self.native_runtime_key {
            let execution = Arc::new(WasmAgentExecutionControl::new());
            execution.arm(std::time::Instant::now(), None);
            #[cfg(feature = "native-source-compiler")]
            if let Some((ref rt_runtime, ref policy, native_mode)) = self.native_source {
                let context = wasm_native_source_compiler::NativeSourceCompilerContext::new(
                    linker.clone(),
                    roots,
                    rt_runtime.as_ref(),
                    policy.clone(),
                    Arc::clone(&execution),
                    native_mode,
                )?;
                store.data_mut().native_source_compiler = Some(Arc::new(context));
            }
            store
                .data_mut()
                .embedding
                .as_mut()
                .unwrap()
                .precompiled_functions = Some(Arc::new(
                wasm_native_function_compiler::PrecompiledFunctionContext::new(
                    linker.clone(),
                    roots,
                    runtime_key,
                    execution,
                ),
            ));
        }
        self.bind_instance(store, program, roots, base_instance_count)
    }

    fn bind_instance(
        &self,
        store: &mut WasmtimeStore<WasmStoreState>,
        program: Instance,
        roots: Instance,
        base_instance_count: usize,
    ) -> Result<EmbeddedInstance, EngineError> {
        let main = match self
            .modules
            .program_main_export()
            .and_then(|export| program.get_module_export(&mut *store, export))
            .and_then(WasmtimeExtern::into_func)
        {
            Some(func) => func
                .typed::<(), GcMainCompletion>(&*store)
                .map_err(|error| {
                    EngineError::new(format!("embedding main signature: {error:#}"))
                })?,
            None => program
                .get_typed_func::<(), GcMainCompletion>(&mut *store, "main")
                .map_err(|error| {
                    EngineError::new(format!("embedding main signature: {error:#}"))
                })?,
        };
        let bridges = operations::Bridges::new(&mut *store, &program, &self.modules);
        let state = store.data_mut().embedding.as_mut().unwrap();
        state.phase = StorePhase::Instantiated;
        Ok(EmbeddedInstance {
            main,
            program,
            roots,
            base_instance_count,
            store: state.store,
            has_standalone_main_func: self.has_standalone_main_func,
            bridges,
            entry: None,
            profile_sites: self.profile_sites.clone(),
        })
    }
}

impl EmbeddedRuntime {
    /// Create a fresh Store from an application-selected initialization
    /// snapshot. The Realm supplies fresh host hooks and clock services; guest
    /// globals, including any values computed during initialization, are restored.
    /// All returned values belong to this new Store.
    ///
    /// This constructor uses the runtime's ordinary Store limits and checked host
    /// imports. Embedders with custom linker bindings or dynamic modules can use
    /// [`EmbeddedInstance::restore_snapshot`] on their own initialized linkage.
    pub fn instantiate_from_snapshot<T: Any + Send>(
        &self,
        realm: Realm,
        user_data: T,
        snapshot: &EmbeddedSnapshot,
    ) -> Result<
        (
            WasmtimeStore<WasmStoreState>,
            EmbeddedInstance,
            Vec<JsValue>,
        ),
        EngineError,
    > {
        if !self.foreign.is_empty()
            || self.foreign.error_tag().is_some()
            || (self.native_runtime_key.is_none() && !snapshot.dynamic_modules.is_empty())
        {
            return Err(EngineError::new(
                "direct snapshot restore requires standard host bindings",
            ));
        }
        if self.native_runtime_key.is_some() {
            return run_on_execution_stack(|| {
                let state = self.new_state(realm, user_data)?;
                let mut store =
                    WasmtimeStore::try_new(&self.engine, state).map_err(embedded_error)?;
                store.limiter(|state| state.limits_mut());
                let mut linker = WasmtimeLinker::new(&self.engine);
                self.register(&mut store, &mut linker)?;
                let mut instance = self.instantiate(&mut store, &mut linker)?;
                let values = instance.restore_snapshot(&mut store, snapshot)?;
                Ok((store, instance, values))
            });
        }
        run_on_execution_stack(|| {
            let base = self.cached_host_linker()?;
            let linkage = self
                .prepared_linkage
                .get_or_init(|| wasm_runtime_link::PreparedLinkage::new(base, &self.modules));
            let (host, program) = linkage.snapshot_plans(self.modules.runtime.is_some())?;
            let count = 1 + usize::from(program.is_some());
            if snapshot.base_instance_count != count {
                return Err(EngineError::new(
                    "snapshot instance count differs from this runtime",
                ));
            }
            let state = self.new_state(realm, user_data)?;
            if !snapshot.shared_memory_clean {
                if let Some(backing) = state.shared_memory_backing.as_ref() {
                    backing.disable_recycling();
                }
            }
            let shared = state
                .shared_memory_backing
                .as_ref()
                .map(|m| m.memory.clone());
            let mut store = WasmtimeStore::try_new(&self.engine, state).map_err(embedded_error)?;
            store.limiter(|state| state.limits_mut());
            // SAFETY: this Store, its host bindings and its zeroed memories were just
            // allocated here and are exclusively owned. The backend checks the
            // captured modules, resource layouts and host function signatures.
            let restored = unsafe {
                snapshot.store_snapshot.instantiate_prepared(
                    store,
                    host,
                    program,
                    shared.as_ref(),
                    wasm_gc_weak_host::decode_weak_extern,
                )
            }
            .map_err(embedded_error)?;
            let mut store = restored.store;
            let mut instance =
                self.bind_instance(&mut store, restored.last, restored.first, count)?;
            instance.require_retained_entry()?;
            let values = instance.bind_restored_snapshot(&mut store, snapshot, &restored.roots)?;
            Ok((store, instance, values))
        })
    }
}

/// One P/R pair in its owning Store. Initialize once, then retain values and
/// invoke exports repeatedly without replaying module entry.
pub struct EmbeddedInstance {
    main: wasmtime::TypedFunc<(), GcMainCompletion>,
    program: Instance,
    roots: Instance,
    base_instance_count: usize,
    store: StoreAuthorityId,
    has_standalone_main_func: bool,
    /// Store-local bridge handles, with typed call setup deferred until use.
    bridges: operations::Bridges,
    /// The entry Realm, global Environment and program, retained once
    /// `main` has created them; see `operations::EntryContext`.
    entry: Option<operations::EntryContext>,
    profile_sites: Option<execution_profile::ProfileSites>,
}

struct CapturedJsValue {
    tag: JsValueKind,
    scalar: i64,
    root_idx: Option<usize>,
}

const EMBEDDED_SNAPSHOT_MAGIC: &[u8; 8] = b"SCWS0001";
const EMBEDDED_SNAPSHOT_VERSION: u32 = 1;

/// Shareable, immutable snapshot of an [`EmbeddedInstance`]'s compacted Wasm/GC
/// heap, globals, linear memories, tables, weak state, dynamically compiled
/// native JS modules (`eval` / `new Function`), and retained [`JsValue`]
/// handles. Can be restored directly in memory or serialized to portable bytes
/// via [`Self::to_bytes`] / [`Self::from_bytes`].
pub struct EmbeddedSnapshot {
    base_instance_count: usize,
    store_snapshot: wasmtime::StoreSnapshot,
    weak_snapshot: wasm_gc_weak_host::WeakGcSnapshot,
    values: Vec<CapturedJsValue>,
    dynamic_modules: Vec<WasmtimeModule>,
    // Admission evidence stays with live captures and adds no on-disk fields.
    entry_evaluated_normally: bool,
    shared_memory_clean: bool,
}

impl EmbeddedSnapshot {
    /// Returns the compacted GC heap byte size captured in this snapshot.
    pub fn heap_bytes_len(&self) -> usize {
        self.store_snapshot.heap_bytes_len()
    }

    /// Returns the number of dynamically compiled native JS modules bundled in
    /// this snapshot.
    pub fn dynamic_module_count(&self) -> usize {
        self.dynamic_modules.len()
    }

    /// Serializes this snapshot (including compacted GC heap, weak state,
    /// retained handles, and any dynamically compiled native JS modules) into
    /// portable bytes that can be persisted and restored in another Store,
    /// Engine, or process.
    pub fn to_bytes(&self) -> Result<Vec<u8>, EngineError> {
        let store_bytes = self.store_snapshot.to_bytes();
        let mut out = Vec::with_capacity(store_bytes.len() + 4096);
        out.extend_from_slice(EMBEDDED_SNAPSHOT_MAGIC);
        out.extend_from_slice(&EMBEDDED_SNAPSHOT_VERSION.to_le_bytes());
        out.extend_from_slice(&(self.base_instance_count as u32).to_le_bytes());
        out.extend_from_slice(&(store_bytes.len() as u32).to_le_bytes());
        out.extend_from_slice(&store_bytes);
        self.weak_snapshot.encode_bytes(&mut out);

        out.extend_from_slice(&(self.values.len() as u32).to_le_bytes());
        for cv in &self.values {
            out.extend_from_slice(&cv.tag.tag().to_le_bytes());
            out.extend_from_slice(&cv.scalar.to_le_bytes());
            match cv.root_idx {
                None => out.push(0),
                Some(idx) => {
                    out.push(1);
                    out.extend_from_slice(&(idx as u32).to_le_bytes());
                }
            }
        }

        out.extend_from_slice(&(self.dynamic_modules.len() as u32).to_le_bytes());
        for module in &self.dynamic_modules {
            let mod_bytes = module.serialize().map_err(|error| {
                EngineError::new(format!(
                    "snapshot dynamic module serialize failed: {error:#}"
                ))
            })?;
            out.extend_from_slice(&(mod_bytes.len() as u32).to_le_bytes());
            out.extend_from_slice(&mod_bytes);
        }
        Ok(out)
    }

    /// Decodes a serialized [`EmbeddedSnapshot`] produced by [`Self::to_bytes`]
    /// into `engine`.
    ///
    /// # Safety
    ///
    /// `bytes` must be the exact unchanged output of [`Self::to_bytes`]
    /// produced by a compatible compiler build and target architecture (any
    /// bundled dynamic native modules are loaded via `Module::deserialize`).
    pub unsafe fn from_bytes(engine: &wasmtime::Engine, bytes: &[u8]) -> Result<Self, EngineError> {
        let mut pos = 0usize;
        fn read_exact<'a>(
            buf: &'a [u8],
            pos: &mut usize,
            n: usize,
        ) -> Result<&'a [u8], EngineError> {
            let end = pos
                .checked_add(n)
                .ok_or_else(|| EngineError::new("EmbeddedSnapshot read overflow"))?;
            if end > buf.len() {
                return Err(EngineError::new("EmbeddedSnapshot unexpected EOF"));
            }
            let s = &buf[*pos..end];
            *pos = end;
            Ok(s)
        }
        let magic = read_exact(bytes, &mut pos, 8)?;
        if magic != EMBEDDED_SNAPSHOT_MAGIC {
            return Err(EngineError::new("invalid EmbeddedSnapshot magic"));
        }
        let version = u32::from_le_bytes(read_exact(bytes, &mut pos, 4)?.try_into().unwrap());
        if version != EMBEDDED_SNAPSHOT_VERSION {
            return Err(EngineError::new(format!(
                "unsupported EmbeddedSnapshot version {version}"
            )));
        }
        let base_instance_count =
            u32::from_le_bytes(read_exact(bytes, &mut pos, 4)?.try_into().unwrap()) as usize;
        let store_len =
            u32::from_le_bytes(read_exact(bytes, &mut pos, 4)?.try_into().unwrap()) as usize;
        let store_bytes = read_exact(bytes, &mut pos, store_len)?;
        let store_snapshot = wasmtime::StoreSnapshot::from_bytes(store_bytes).map_err(|error| {
            EngineError::new(format!("EmbeddedSnapshot store decode failed: {error:#}"))
        })?;
        let weak_snapshot = wasm_gc_weak_host::WeakGcSnapshot::decode_bytes(bytes, &mut pos)?;

        let val_len =
            u32::from_le_bytes(read_exact(bytes, &mut pos, 4)?.try_into().unwrap()) as usize;
        if val_len.saturating_mul(13) > bytes.len().saturating_sub(pos) {
            return Err(EngineError::new(
                "EmbeddedSnapshot values count exceeds remaining payload",
            ));
        }
        let mut values = Vec::with_capacity(val_len);
        for _ in 0..val_len {
            let raw_tag = i32::from_le_bytes(read_exact(bytes, &mut pos, 4)?.try_into().unwrap());
            let tag = JsValueKind::from_tag(raw_tag).ok_or_else(|| {
                EngineError::new(format!(
                    "EmbeddedSnapshot invalid JsValueKind tag {raw_tag}"
                ))
            })?;
            let scalar = i64::from_le_bytes(read_exact(bytes, &mut pos, 8)?.try_into().unwrap());
            let root_idx = match read_exact(bytes, &mut pos, 1)?[0] {
                0 => None,
                1 => Some(
                    u32::from_le_bytes(read_exact(bytes, &mut pos, 4)?.try_into().unwrap())
                        as usize,
                ),
                other => {
                    return Err(EngineError::new(format!(
                        "EmbeddedSnapshot invalid root_idx tag {other}"
                    )));
                }
            };
            values.push(CapturedJsValue {
                tag,
                scalar,
                root_idx,
            });
        }

        let dyn_len =
            u32::from_le_bytes(read_exact(bytes, &mut pos, 4)?.try_into().unwrap()) as usize;
        if dyn_len.saturating_mul(4) > bytes.len().saturating_sub(pos) {
            return Err(EngineError::new(
                "EmbeddedSnapshot dynamic module count exceeds remaining payload",
            ));
        }
        let mut dynamic_modules = Vec::with_capacity(dyn_len);
        for _ in 0..dyn_len {
            let mod_len =
                u32::from_le_bytes(read_exact(bytes, &mut pos, 4)?.try_into().unwrap()) as usize;
            let mod_bytes = read_exact(bytes, &mut pos, mod_len)?;
            // SAFETY: upheld by `EmbeddedSnapshot::from_bytes` caller contract.
            let module =
                unsafe { WasmtimeModule::deserialize(engine, mod_bytes) }.map_err(|error| {
                    EngineError::new(format!(
                        "EmbeddedSnapshot dynamic module deserialize failed: {error:#}"
                    ))
                })?;
            dynamic_modules.push(module);
        }
        if pos != bytes.len() {
            return Err(EngineError::new(
                "EmbeddedSnapshot has unexpected trailing bytes",
            ));
        }
        Ok(Self {
            base_instance_count,
            store_snapshot,
            weak_snapshot,
            values,
            dynamic_modules,
            entry_evaluated_normally: false,
            shared_memory_clean: false,
        })
    }
}

impl EmbeddedInstance {
    /// Returns this instance's configured maximum active JS source call depth.
    pub fn max_source_call_depth(
        &self,
        store: &mut WasmtimeStore<WasmStoreState>,
    ) -> Result<u32, EngineError> {
        let global = self
            .roots
            .get_global(
                &mut *store,
                scriptw_aot_wasm::EMBEDDING_MAX_SOURCE_CALL_DEPTH,
            )
            .ok_or_else(|| {
                EngineError::new("runtime instance is missing max source call depth global")
            })?;
        match global.get(&mut *store) {
            WasmtimeVal::I32(value) if value >= 1 => Ok(value as u32),
            other => Err(EngineError::new(format!(
                "invalid max source call depth global value: {other:?}"
            ))),
        }
    }

    /// Updates this instance's maximum active JS source call depth (must be in
    /// `1..=MAX_CONFIGURABLE_SOURCE_CALL_DEPTH` and at least the currently active
    /// depth). Returns the previous limit.
    pub fn set_max_source_call_depth(
        &self,
        store: &mut WasmtimeStore<WasmStoreState>,
        max_depth: u32,
    ) -> Result<u32, EngineError> {
        if max_depth == 0 || max_depth > scriptw_aot_wasm::MAX_CONFIGURABLE_SOURCE_CALL_DEPTH {
            return Err(EngineError::new(format!(
                "max_source_call_depth ({max_depth}) must be in 1..={}",
                scriptw_aot_wasm::MAX_CONFIGURABLE_SOURCE_CALL_DEPTH
            )));
        }
        let setter = self
            .roots
            .get_typed_func::<i32, i32>(
                &mut *store,
                scriptw_aot_wasm::EMBEDDING_SET_MAX_SOURCE_CALL_DEPTH,
            )
            .map_err(|error| {
                EngineError::new(format!(
                    "runtime instance is missing max source call depth setter: {error:#}"
                ))
            })?;
        let previous = run_on_execution_stack(|| setter.call(&mut *store, max_depth as i32))
            .map_err(embedded_error)?;
        if previous < 0 {
            return Err(EngineError::new(format!(
                "cannot set max_source_call_depth to {max_depth} below active call depth"
            )));
        }
        Ok(previous as u32)
    }

    /// Install one admitted Function template in this instance's Store.
    ///
    /// The template must use this instance's NativeHost runtime and actual
    /// Engine. A lookup key can be installed once. Reinstalling the same
    /// handle is idempotent. Installations are supplied by the embedder
    /// after restoring a snapshot.
    pub fn install_precompiled_dynamic_function(
        &self,
        store: &mut WasmtimeStore<WasmStoreState>,
        function: PrecompiledDynamicFunction,
    ) -> Result<(), EngineError> {
        let state = store
            .data()
            .embedding
            .as_ref()
            .filter(|state| {
                state.store == self.store
                    && matches!(
                        state.phase,
                        StorePhase::Instantiated
                            | StorePhase::Evaluated
                            | StorePhase::EvaluatedNormally
                    )
            })
            .ok_or_else(|| {
                EngineError::new("precompiled dynamic function requires this instance's live Store")
            })?;
        state
            .precompiled_functions
            .as_ref()
            .ok_or_else(|| {
                EngineError::new("precompiled dynamic function requires NativeHost embedding")
            })?
            .install(function)
    }

    fn require_retained_entry(&self) -> Result<(), EngineError> {
        if self.has_standalone_main_func {
            return Err(EngineError::new(
                "standalone program requires one-shot evaluate in a fresh Store",
            ));
        }
        Ok(())
    }

    /// Captures a shareable binary snapshot of this initialized instance's Store
    /// plus `values` (compacting the GC heap via Major GC first).
    pub fn capture_snapshot(
        &self,
        store: &mut WasmtimeStore<WasmStoreState>,
        values: &[&JsValue],
    ) -> Result<EmbeddedSnapshot, EngineError> {
        self.check_ready(store)?;
        let entry_evaluated_normally =
            store.data().embedding.as_ref().unwrap().phase == StorePhase::EvaluatedNormally;
        let shared_memory_clean = store
            .data()
            .shared_memory_backing
            .as_ref()
            .is_none_or(|backing| backing.is_untouched());
        for value in values {
            value.check(store)?;
        }
        let mut extra_roots: Vec<wasmtime::OwnedRooted<wasmtime::EqRef>> = Vec::new();
        let mut captured_values = Vec::with_capacity(values.len());
        for value in values {
            let root_idx = if let Some(ref r) = value.reference {
                let idx = extra_roots.len();
                extra_roots.push(r.clone());
                Some(idx)
            } else {
                None
            };
            captured_values.push(CapturedJsValue {
                tag: value.tag,
                scalar: value.scalar,
                root_idx,
            });
        }
        let weak_snapshot = store.data().weak.capture_snapshot()?;
        let total_instances = store.instance_count();
        let mut dynamic_modules =
            Vec::with_capacity(total_instances.saturating_sub(self.base_instance_count));
        for idx in self.base_instance_count..total_instances {
            let module = store.instance_module(idx).ok_or_else(|| {
                EngineError::new(format!(
                    "capture_snapshot missing dynamic module at instance index {idx}"
                ))
            })?;
            dynamic_modules.push(module);
        }
        // Wasmtime StoreSnapshot rejects any live non-null `exnref` global;
        // clear the cached JS throw signal (and active thrown value) first.
        if let Ok(clear_signal) = self.roots.get_typed_func::<(), ()>(
            &mut *store,
            scriptw_aot_wasm::EMBEDDING_CLEAR_JS_THROW_SIGNAL,
        ) {
            run_on_execution_stack(|| clear_signal.call(&mut *store, ()))
                .map_err(embedded_error)?;
        }
        let store_snapshot = store
            .capture_snapshot_with_externs(&extra_roots, wasm_gc_weak_host::encode_weak_extern)
            .map_err(embedded_error)?;
        Ok(EmbeddedSnapshot {
            base_instance_count: self.base_instance_count,
            store_snapshot,
            weak_snapshot,
            values: captured_values,
            dynamic_modules,
            entry_evaluated_normally,
            shared_memory_clean,
        })
    }

    /// Restores a previously captured [`EmbeddedSnapshot`] into this freshly
    /// instantiated (uninitialized) instance, returning reconstructed [`JsValue`]s
    /// bound to `store`.
    pub fn restore_snapshot(
        &mut self,
        store: &mut WasmtimeStore<WasmStoreState>,
        snapshot: &EmbeddedSnapshot,
    ) -> Result<Vec<JsValue>, EngineError> {
        self.require_retained_entry()?;
        {
            let state = store
                .data()
                .embedding
                .as_ref()
                .ok_or_else(|| EngineError::new("Store has no embedding authority"))?;
            if state.store != self.store
                || state.phase != StorePhase::Instantiated
                || store.instance_count() != self.base_instance_count
                || snapshot.base_instance_count != self.base_instance_count
            {
                return Err(EngineError::new(
                    "restore_snapshot requires a freshly instantiated Store for a compatible EmbeddedRuntime",
                ));
            }
        }
        for module in &snapshot.dynamic_modules {
            #[cfg(feature = "native-source-compiler")]
            if let Some(context) = store.data().native_source_compiler.clone() {
                wasm_native_program_template::restore_dynamic_instance(
                    &mut *store,
                    &context,
                    module,
                )
                .map_err(embedded_error)?;
                continue;
            }
            let context = store
                .data()
                .embedding
                .as_ref()
                .and_then(|state| state.precompiled_functions.clone())
                .ok_or_else(|| {
                    EngineError::new(
                        "restore_snapshot with dynamic modules requires NativeHost embedding",
                    )
                })?;
            context
                .instantiate(&mut *store, module)
                .map_err(embedded_error)?;
        }
        let restored_roots = store
            .restore_snapshot_with_externs(
                &snapshot.store_snapshot,
                wasm_gc_weak_host::decode_weak_extern,
            )
            .map_err(embedded_error)?;
        self.bind_restored_snapshot(store, snapshot, &restored_roots)
    }

    fn bind_restored_snapshot(
        &mut self,
        store: &mut WasmtimeStore<WasmStoreState>,
        snapshot: &EmbeddedSnapshot,
        restored_roots: &[wasmtime::OwnedRooted<wasmtime::EqRef>],
    ) -> Result<Vec<JsValue>, EngineError> {
        let rebind_eph = {
            let store_ref: &WasmtimeStore<WasmStoreState> = &*store;
            snapshot.weak_snapshot.clone_rebound(
                |slot_idx, gen_id| store_ref.ephemeron_from_raw_parts(slot_idx, gen_id),
                |slot_idx, gen_id| store_ref.weak_ref_from_raw_parts(slot_idx, gen_id),
            )
        };
        store.data_mut().weak = rebind_eph;
        store.data_mut().embedding.as_mut().unwrap().phase = StorePhase::Evaluated;

        let mut roots = wasmtime::RootScope::new(&mut *store);
        self.entry = operations::EntryContext::resolve(&self.bridges, &self.roots, &mut roots).ok();

        let mut out = Vec::with_capacity(snapshot.values.len());
        for cv in &snapshot.values {
            let reference = match cv.root_idx {
                Some(i) => Some(
                    restored_roots
                        .get(i)
                        .ok_or_else(|| {
                            EngineError::new(format!("EmbeddedSnapshot root_idx {i} out of bounds"))
                        })?
                        .clone(),
                ),
                None => None,
            };
            out.push(JsValue {
                tag: cv.tag,
                scalar: cv.scalar,
                reference,
                store: self.store,
            });
        }
        if snapshot.entry_evaluated_normally && self.entry.is_some() {
            roots
                .as_context_mut()
                .data_mut()
                .embedding
                .as_mut()
                .unwrap()
                .phase = StorePhase::EvaluatedNormally;
        }
        Ok(out)
    }

    /// Allows an embedder to resume calls after recovering from a host-triggered
    /// `InterruptHandle` preemption (e.g. `cancel_termination`).
    pub fn recover_after_interrupt(&self, store: &mut WasmtimeStore<WasmStoreState>) {
        if let Some(state) = store.data_mut().embedding.as_mut() {
            if state.store == self.store && state.phase == StorePhase::Failed {
                state.phase = StorePhase::Evaluated;
            }
        }
    }

    /// Initialize real compiled main once. Pending top-level await retains the
    /// instance; deliver host completions with `pump` until it settles.
    pub fn initialize(
        &mut self,
        store: &mut WasmtimeStore<WasmStoreState>,
    ) -> Result<EmbeddedEvaluation, EngineError> {
        run_on_execution_stack(|| self.initialize_inner(store, true))
    }

    /// Initialize with CPU time sampled on the actual execution worker.
    ///
    /// The span includes native main, synchronous host/GC work and retaining
    /// the completion. It excludes dispatch/waiting, subsequent pumps, caller
    /// observation/output collection and other workers. Clock failures are
    /// reported without changing execution. Sampling adds two clock reads;
    /// ordinary [`Self::initialize`] performs none.
    pub fn initialize_profiled(
        &mut self,
        store: &mut WasmtimeStore<WasmStoreState>,
    ) -> Result<(EmbeddedEvaluation, WasmThreadCpuObservation), EngineError> {
        self.initialize_profiled_inner(store, true)
    }

    fn initialize_profiled_inner(
        &mut self,
        store: &mut WasmtimeStore<WasmStoreState>,
        retain_entry_context: bool,
    ) -> Result<(EmbeddedEvaluation, WasmThreadCpuObservation), EngineError> {
        run_on_execution_stack(|| {
            let started = WasmThreadCpuInstant::now();
            let result = self.initialize_inner(store, retain_entry_context);
            let cpu = match started {
                Ok(started) => started.elapsed(),
                Err(reason) => WasmThreadCpuObservation::Unavailable(reason),
            };
            result.map(|evaluation| (evaluation, cpu))
        })
    }

    fn initialize_inner(
        &mut self,
        store: &mut WasmtimeStore<WasmStoreState>,
        retain_entry_context: bool,
    ) -> Result<EmbeddedEvaluation, EngineError> {
        if retain_entry_context {
            self.require_retained_entry()?;
        }
        let state = store
            .data_mut()
            .embedding
            .as_mut()
            .ok_or_else(|| EngineError::new("Store has no embedding authority"))?;
        if state.store != self.store || state.phase != StorePhase::Instantiated {
            return Err(EngineError::new(
                "instance belongs to a different Store or was already evaluated",
            ));
        }
        state.phase = StorePhase::Evaluated;
        let mut roots = wasmtime::RootScope::new(store);
        let completion = match self.main.call(&mut roots, ()) {
            Ok(completion) => completion,
            Err(error) => {
                roots
                    .as_context_mut()
                    .data_mut()
                    .embedding
                    .as_mut()
                    .unwrap()
                    .phase = StorePhase::Failed;
                return Err(embedded_error(error));
            }
        };
        if global_script_prelude::failed_global(self.bridges.prelude_phase, &mut roots)? {
            roots
                .as_context_mut()
                .data_mut()
                .embedding
                .as_mut()
                .unwrap()
                .phase = StorePhase::Failed;
            return Err(global_script_prelude::completion_error(
                &self.roots,
                &mut roots,
                completion,
            )?);
        }
        if retain_entry_context {
            // `main` has created the entry Realm and installed this program's
            // Module graph (also when its evaluation is pending or threw). If
            // entry left them unresolvable, every operation keeps reading them
            // afresh and reports exactly what it finds.
            self.entry =
                operations::EntryContext::resolve(&self.bridges, &self.roots, &mut roots).ok();
        }
        match module_entry_status(self.bridges.module_status.clone(), &mut roots)? {
            Some(WasmModuleEvaluationStatus::Pending) => Ok(EmbeddedEvaluation::Pending),
            Some(WasmModuleEvaluationStatus::NotStarted) => Err(EngineError::new(
                "embedded Module did not reach evaluation completion",
            )),
            Some(WasmModuleEvaluationStatus::Settled) | None => {
                let completion = retained_completion(&mut roots, completion)?;
                if matches!(&completion, JsCompletion::Normal(_)) && self.entry.is_some() {
                    roots
                        .as_context_mut()
                        .data_mut()
                        .embedding
                        .as_mut()
                        .unwrap()
                        .phase = StorePhase::EvaluatedNormally;
                }
                Ok(EmbeddedEvaluation::Settled(completion))
            }
        }
    }

    /// Convenience for a synchronously completing entry and diagnostic output.
    /// Use `initialize` to retain exports or resume asynchronous module entry.
    pub fn evaluate(
        mut self,
        store: &mut WasmtimeStore<WasmStoreState>,
    ) -> Result<ObservedRunOutcome, EngineError> {
        let evaluation = run_on_execution_stack(|| self.initialize_inner(store, false))?;
        Self::finish_evaluation(evaluation, store)
    }

    /// Evaluate with the actual worker CPU span from [`Self::initialize_profiled`].
    /// Completion observation and output collection remain on the caller, as
    /// in [`Self::evaluate`], and are outside this CPU span.
    pub fn evaluate_profiled(
        mut self,
        store: &mut WasmtimeStore<WasmStoreState>,
    ) -> Result<(ObservedRunOutcome, WasmThreadCpuObservation), EngineError> {
        let (evaluation, cpu) = self.initialize_profiled_inner(store, false)?;
        let outcome = Self::finish_evaluation(evaluation, store)?;
        Ok((outcome, cpu))
    }

    /// The execution profile this instance recorded since instantiation,
    /// as a training run of `training_requests` requests: the program must
    /// have been compiled with [`ExecutionProfileUse::Collect`] and
    /// initialized. Call it once the training run has ended; the profile's
    /// read-site kinds are what the site records learned until then.
    pub fn collect_profile(
        &self,
        store: &mut WasmtimeStore<WasmStoreState>,
        training_requests: std::num::NonZeroU32,
    ) -> Result<ExecutionProfile, EngineError> {
        let sites = self
            .profile_sites
            .as_ref()
            .ok_or_else(|| EngineError::from_execution_profile(ProfileError::NotCollecting))?;
        self.check_store(store)?;
        sites.collect(&self.program, store, training_requests)
    }

    fn finish_evaluation(
        evaluation: EmbeddedEvaluation,
        store: &mut WasmtimeStore<WasmStoreState>,
    ) -> Result<ObservedRunOutcome, EngineError> {
        let completion = match evaluation {
            EmbeddedEvaluation::Pending => {
                return Err(EngineError::from_execution_failure(
                    EngineExecutionFailure::IncompleteModuleEvaluation,
                    "embedded Module evaluation remained pending; use initialize and pump",
                ));
            }
            EmbeddedEvaluation::Settled(JsCompletion::Normal(value)) => {
                ObservedCompletion::Normal(value.observe(store)?)
            }
            EmbeddedEvaluation::Settled(JsCompletion::Throw(value)) => {
                ObservedCompletion::Throw(value.observe(store)?)
            }
        };
        Ok(ObservedRunOutcome {
            backend_used: ExecutionBackend::WasmAot,
            completion,
            output_events: store.data().output_events.take(),
            note: "embedder-owned Wasmtime Store/Linker execution".into(),
        })
    }
}

/// Throw the explicitly declared v1 numerical host-operation error. The P
/// wrapper catches only this tag and creates its ordinary JavaScript Error.
/// Returning any unrelated `wasmtime::Error` from a host function stays fatal.
pub fn throw_foreign_error<R>(
    mut caller: impl AsContextMut<Data = WasmStoreState>,
    code: i32,
) -> wasmtime::Result<R> {
    let tag = caller
        .as_context()
        .data()
        .embedding
        .as_ref()
        .and_then(|state| state.error_tag)
        .ok_or_else(|| {
            wasmtime::Error::msg(
                "foreign expected-error tag was not explicitly declared/registered",
            )
        })?;
    let ty = ExnType::from_tag_type(&tag.ty(&caller))?;
    let allocator = ExnRefPre::new(&mut caller, ty);
    let mut roots = wasmtime::RootScope::new(&mut caller);
    let exception = ExnRef::new(&mut roots, &allocator, &tag, &[WasmtimeVal::I32(code)])?;
    roots.as_context_mut().throw(exception)
}

#[cfg(all(test, feature = "native-source-compiler"))]
mod native_host_precompile_tests {
    use super::*;

    #[test]
    fn precompile_native_host_program_round_trips_with_dynamic_eval() {
        let mut config = wasmtime::Config::new();
        configure_wasm_runtime(
            &mut config,
            NativeCompilationPolicy::default(),
            CompilationJobs::current(),
        );
        config.cranelift_opt_level(wasmtime::OptLevel::SpeedAndSize);
        let engine = wasmtime::Engine::new(&config).expect("engine");
        let compiler = Engine::new(RealmBuilder::new().build());
        let artifact = compiler
            .compile_and_emit_module_native_host_cached(
                "export function run(x) { return eval('x + 22'); }",
                CompileOptions::default(),
            )
            .expect("emit native host");
        let bytes = EmbeddedRuntime::precompile_native_host_program(&engine, &artifact)
            .expect("precompile native host");
        assert!(!bytes.is_empty());

        let runtime = unsafe {
            EmbeddedRuntime::from_precompiled_native_host_program(
                &engine,
                &bytes,
                ForeignModuleRegistry::default(),
            )
        }
        .expect("load precompiled native host");

        let state = runtime
            .new_state(RealmBuilder::new().build(), ())
            .expect("state");
        let mut store = wasmtime::Store::new(&engine, state);
        let mut linker = wasmtime::Linker::new(&engine);
        runtime.register(&mut store, &mut linker).expect("register");
        let mut instance = runtime
            .instantiate(&mut store, &mut linker)
            .expect("instantiate");
        assert!(matches!(
            instance.initialize(&mut store).expect("init"),
            EmbeddedEvaluation::Settled(JsCompletion::Normal(_))
        ));
        let run_fn = match instance.get_export(&mut store, "run").expect("get run") {
            JsCompletion::Normal(v) => v,
            other => panic!("unexpected export: {other:?}"),
        };
        let arg = instance
            .value(&mut store, ForeignValue::Number(20.0))
            .expect("arg");
        let out = match instance
            .call(&mut store, &run_fn, None, &[arg])
            .expect("call run")
        {
            JsCompletion::Normal(v) => v,
            other => panic!("unexpected call outcome: {other:?}"),
        };
        assert_eq!(out.as_number(), Some(42.0));

        // Capture a binary StoreSnapshot of the initialized Realm + `run_fn` and restore it
        // into a brand-new Store WITHOUT calling `initialize()`!
        let snap = instance
            .capture_snapshot(&mut store, &[&run_fn])
            .expect("capture_snapshot");
        assert!(snap.heap_bytes_len() > 0);
        drop(store);

        let state2 = runtime
            .new_state(RealmBuilder::new().build(), ())
            .expect("state2");
        let mut store2 = wasmtime::Store::new(&engine, state2);
        let mut linker2 = wasmtime::Linker::new(&engine);
        runtime
            .register(&mut store2, &mut linker2)
            .expect("register2");
        let mut instance2 = runtime
            .instantiate(&mut store2, &mut linker2)
            .expect("instantiate2");
        let restored = instance2
            .restore_snapshot(&mut store2, &snap)
            .expect("restore_snapshot");
        assert_eq!(restored.len(), 1);
        let arg2 = instance2
            .value(&mut store2, ForeignValue::Number(100.0))
            .expect("arg2");
        let out2 = match instance2
            .call(&mut store2, &restored[0], None, &[arg2])
            .expect("call restored run")
        {
            JsCompletion::Normal(v) => v,
            other => panic!("unexpected restored call outcome: {other:?}"),
        };
        assert_eq!(out2.as_number(), Some(122.0));
    }

    #[test]
    fn portable_snapshot_bytes_hibernate_and_resume_async_eval_across_engines() {
        let make_engine = || {
            let mut config = wasmtime::Config::new();
            configure_wasm_runtime(
                &mut config,
                NativeCompilationPolicy::default(),
                CompilationJobs::current(),
            );
            config.cranelift_opt_level(wasmtime::OptLevel::SpeedAndSize);
            wasmtime::Engine::new(&config).expect("engine")
        };

        let engine_a = make_engine();
        let compiler = Engine::new(RealmBuilder::new().build());
        let artifact = compiler
            .compile_and_emit_module_native_host_cached(
                r#"
                const pending = new Map();
                const wm = new WeakMap();
                let nextId = 1;
                export function waitIo() {
                    const id = nextId++;
                    let resolveFn;
                    const p = new Promise((r) => { resolveFn = r; });
                    pending.set(id, resolveFn);
                    return p;
                }
                export function startDynamicWorker(src) {
                    const fn = new Function("waitIo", "wm", src);
                    return fn(waitIo, wm);
                }
                export function settleIo(id, value) {
                    const r = pending.get(id);
                    pending.delete(id);
                    r(value);
                }
                "#,
                CompileOptions::default(),
            )
            .expect("emit native host");
        let prog_bytes = EmbeddedRuntime::precompile_native_host_program(&engine_a, &artifact)
            .expect("precompile");

        let runtime_a = unsafe {
            EmbeddedRuntime::from_precompiled_native_host_program(
                &engine_a,
                &prog_bytes,
                ForeignModuleRegistry::default(),
            )
        }
        .expect("load runtime_a");

        let state_a = runtime_a
            .new_state(RealmBuilder::new().build(), ())
            .expect("state_a");
        let mut store_a = wasmtime::Store::new(&engine_a, state_a);
        let mut linker_a = wasmtime::Linker::new(&engine_a);
        runtime_a.register(&mut store_a, &mut linker_a).unwrap();
        let mut inst_a = runtime_a.instantiate(&mut store_a, &mut linker_a).unwrap();
        inst_a.initialize(&mut store_a).unwrap();

        let start_fn = inst_a
            .get_export(&mut store_a, "startDynamicWorker")
            .unwrap()
            .into_value();
        let settle_fn = inst_a
            .get_export(&mut store_a, "settleIo")
            .unwrap()
            .into_value();
        let worker_src = inst_a
            .value_str(
                &mut store_a,
                r#"
                const key = { label: "hibernated" };
                wm.set(key, 40);
                const wr = new WeakRef(key);
                const fr = new FinalizationRegistry(() => {});
                fr.register(key, "held", key);
                async function run() {
                    const prefix = "resumed";
                    const a = await waitIo();
                    const b = await waitIo();
                    const derefLabel = wr.deref()?.label ?? "gone";
                    return `${prefix}:${wm.get(key) + a + b}:${derefLabel}`;
                }
                return run();
                "#,
            )
            .unwrap();

        // Start dynamic async worker: executes up to first `await waitIo()` and suspends!
        let pending_promise = inst_a
            .call(&mut store_a, &start_fn, None, &[worker_src])
            .unwrap()
            .into_value();
        inst_a.pump(&mut store_a).unwrap();
        assert!(matches!(
            inst_a
                .promise_state(&mut store_a, &pending_promise)
                .unwrap(),
            JsPromiseState::Pending
        ));

        // Hibernate mid-`await` to portable bytes (bundling dynamic worker Wasm module!).
        let snap_a = inst_a
            .capture_snapshot(&mut store_a, &[&pending_promise, &settle_fn])
            .expect("capture mid-await snapshot");
        assert!(snap_a.dynamic_module_count() >= 1);
        let bytes = snap_a.to_bytes().expect("to_bytes");
        drop(store_a);
        drop(runtime_a);
        drop(engine_a);

        // Wake in a brand-new Engine + Runtime + Store from the portable bytes!
        let engine_b = make_engine();
        let runtime_b = unsafe {
            EmbeddedRuntime::from_precompiled_native_host_program(
                &engine_b,
                &prog_bytes,
                ForeignModuleRegistry::default(),
            )
        }
        .expect("load runtime_b");
        let snap_b = unsafe { EmbeddedSnapshot::from_bytes(&engine_b, &bytes) }
            .expect("from_bytes into engine_b");
        assert_eq!(snap_b.dynamic_module_count(), snap_a.dynamic_module_count());

        let state_b = runtime_b
            .new_state(RealmBuilder::new().build(), ())
            .expect("state_b");
        let mut store_b = wasmtime::Store::new(&engine_b, state_b);
        let mut linker_b = wasmtime::Linker::new(&engine_b);
        runtime_b.register(&mut store_b, &mut linker_b).unwrap();
        let mut inst_b = runtime_b.instantiate(&mut store_b, &mut linker_b).unwrap();
        let restored = inst_b
            .restore_snapshot(&mut store_b, &snap_b)
            .expect("restore_snapshot into engine_b");
        let (restored_promise, restored_settle) = (&restored[0], &restored[1]);

        // Resolve first `await waitIo()` with 2 -> advances to second `await waitIo()` and pauses again!
        let id1 = inst_b
            .value(&mut store_b, ForeignValue::Number(1.0))
            .unwrap();
        let v1 = inst_b
            .value(&mut store_b, ForeignValue::Number(2.0))
            .unwrap();
        inst_b
            .call(&mut store_b, restored_settle, None, &[id1, v1])
            .unwrap();
        inst_b.pump(&mut store_b).unwrap();
        assert!(matches!(
            inst_b
                .promise_state(&mut store_b, restored_promise)
                .unwrap(),
            JsPromiseState::Pending
        ));

        // Hibernate a SECOND time mid-second-`await`, wake in Engine C, and finish!
        let bytes2 = inst_b
            .capture_snapshot(&mut store_b, &[restored_promise, restored_settle])
            .unwrap()
            .to_bytes()
            .unwrap();
        drop(store_b);
        drop(runtime_b);
        drop(engine_b);

        let engine_c = make_engine();
        let runtime_c = unsafe {
            EmbeddedRuntime::from_precompiled_native_host_program(
                &engine_c,
                &prog_bytes,
                ForeignModuleRegistry::default(),
            )
        }
        .unwrap();
        let snap_c = unsafe { EmbeddedSnapshot::from_bytes(&engine_c, &bytes2) }.unwrap();
        let state_c = runtime_c
            .new_state(RealmBuilder::new().build(), ())
            .unwrap();
        let mut store_c = wasmtime::Store::new(&engine_c, state_c);
        let mut linker_c = wasmtime::Linker::new(&engine_c);
        runtime_c.register(&mut store_c, &mut linker_c).unwrap();
        let mut inst_c = runtime_c.instantiate(&mut store_c, &mut linker_c).unwrap();
        let restored_c = inst_c.restore_snapshot(&mut store_c, &snap_c).unwrap();
        let (promise_c, settle_c) = (&restored_c[0], &restored_c[1]);

        let id2 = inst_c
            .value(&mut store_c, ForeignValue::Number(2.0))
            .unwrap();
        let v2 = inst_c
            .value(&mut store_c, ForeignValue::Number(58.0))
            .unwrap();
        inst_c
            .call(&mut store_c, settle_c, None, &[id2, v2])
            .unwrap();
        inst_c.pump(&mut store_c).unwrap();

        match inst_c.promise_state(&mut store_c, promise_c).unwrap() {
            JsPromiseState::Fulfilled(val) => {
                let units = val.to_utf16(&mut store_c).unwrap();
                assert_eq!(
                    String::from_utf16(&units).unwrap(),
                    "resumed:100:hibernated"
                );
            }
            other => panic!("expected fulfilled promise after 2nd wake, got {other:?}"),
        }
    }
}
