use super::*;
const DEPLOYMENT_LIMIT: usize = 32 * 1024 * 1024;
const ALL_DEPLOYMENTS_LIMIT: usize = 128 * 1024 * 1024;
static DEPLOYMENT_BYTES: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// Immutable code and literal data collected while validating one deployment.
/// Clones share a bounded collection, which is sealed after successful initialization.
/// Stores match exact source, compilation policy, and admitted runtime owner before reuse.
#[derive(Clone, Default)]
pub struct NativeFunctionArtifacts(Arc<Mutex<DeploymentArtifacts>>);

#[derive(Default)]
struct DeploymentArtifacts {
    entries: Vec<CompiledFunction>,
    bytes: usize,
    sealed: bool,
}

struct CompiledFunction {
    entry: Arc<CachedNativeFunction>,
    module: WasmtimeModule,
    mode: WasmNativeCompilationMode,
}

impl Drop for DeploymentArtifacts {
    fn drop(&mut self) {
        DEPLOYMENT_BYTES.fetch_sub(self.bytes, std::sync::atomic::Ordering::Relaxed);
    }
}

impl NativeFunctionArtifacts {
    /// Stops admitting new entries and retains the artifacts already collected.
    pub fn seal(&self) {
        self.0.lock().unwrap_or_else(|e| e.into_inner()).sealed = true;
    }
    /// Total charged code, source, table, and payload bytes in this collection.
    pub fn retained_bytes(&self) -> usize {
        self.0.lock().unwrap_or_else(|e| e.into_inner()).bytes
    }

    pub(super) fn find(
        &self,
        context: &NativeSourceCompilerContext,
        matches: impl Fn(&CachedNativeFunction) -> bool,
    ) -> Option<MatchedFunction> {
        let state = self.0.lock().unwrap_or_else(|e| e.into_inner());
        state
            .entries
            .iter()
            .find(|e| {
                e.mode == context.native_compilation_mode
                    && WasmtimeEngine::same(e.module.engine(), context.linker.engine())
                    && matches(&e.entry)
            })
            .map(|e| MatchedFunction {
                entry: Arc::clone(&e.entry),
                module: Some(e.module.clone()),
            })
    }

    pub(super) fn retain(
        &self,
        context: &NativeSourceCompilerContext,
        entry: &Arc<CachedNativeFunction>,
        module: &WasmtimeModule,
    ) {
        use std::sync::atomic::Ordering::Relaxed;
        let mut state = self.0.lock().unwrap_or_else(|e| e.into_inner());
        if state.sealed
            || state.entries.len() >= MAX_CACHED_NATIVE_FUNCTIONS
            || state.entries.iter().any(|e| {
                WasmtimeModule::same(&e.module, module)
                    && e.entry.digest == entry.digest
                    && e.entry.kind == entry.kind
                    && e.entry.policy == entry.policy
                    && Arc::ptr_eq(e.entry.template.runtime(), entry.template.runtime())
                    && e.entry.arguments == entry.arguments
            })
        {
            return;
        }
        let Some(native_bytes) = crate::memory_module_cache::module_image_bytes(module) else {
            return;
        };
        let mut bytes = std::mem::size_of::<CachedNativeFunction>()
            + 2 * std::mem::size_of::<usize>()
            + entry.arguments.capacity() * std::mem::size_of::<Vec<u16>>()
            + entry.program_initialize_export.capacity()
            + entry.factory_export.capacity()
            + entry.template.bytes().len();
        for arg in &entry.arguments {
            bytes = bytes.saturating_add(arg.capacity().saturating_mul(2));
        }
        for image in entry.template.data_images() {
            bytes = bytes.saturating_add(
                std::mem::size_of_val(image) + image.bytes().len() + image.import_name().len(),
            );
        }
        for item in entry.template.literal_operands() {
            bytes = bytes.saturating_add(std::mem::size_of_val(item) + item.import_name().len());
        }
        for item in entry.template.array_factories() {
            bytes = bytes.saturating_add(std::mem::size_of_val(item) + item.import_name().len());
        }
        if let Some(payload) = entry.template.program_payload() {
            bytes = bytes.saturating_add(std::mem::size_of_val(payload) + payload.bytes().len());
        }
        // Charge the mapped image and allow another image of the same size for the in-memory ELF backing.
        bytes = bytes
            .saturating_add(native_bytes.saturating_mul(2))
            .saturating_add(std::mem::size_of::<CompiledFunction>());
        if bytes > DEPLOYMENT_LIMIT - state.bytes {
            return;
        }
        if DEPLOYMENT_BYTES
            .fetch_update(Relaxed, Relaxed, |live| {
                live.checked_add(bytes)
                    .filter(|sum| *sum <= ALL_DEPLOYMENTS_LIMIT)
            })
            .is_err()
        {
            return;
        }
        state.bytes += bytes;
        state.entries.push(CompiledFunction {
            entry: Arc::clone(entry),
            module: module.clone(),
            mode: context.native_compilation_mode,
        });
    }
}
