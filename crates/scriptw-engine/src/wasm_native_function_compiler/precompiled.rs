use super::*;
use scriptw_aot_wasm::{RuntimeArtifactKey, RUNTIME_IMPORT_NAMESPACE};
use wasmtime::{AsContextMut, Instance};

/// Store-local authority to instantiate admitted modules against its live R.
pub(crate) struct PrecompiledFunctionContext {
    linker: WasmtimeLinker<WasmHostState>,
    runtime: Instance,
    runtime_key: RuntimeArtifactKey,
    pub(crate) execution: Arc<WasmAgentExecutionControl>,
    functions: Mutex<std::collections::HashMap<[u8; 32], PrecompiledDynamicFunction>>,
}

impl PrecompiledFunctionContext {
    pub(crate) fn new(
        linker: WasmtimeLinker<WasmHostState>,
        runtime: Instance,
        runtime_key: RuntimeArtifactKey,
        execution: Arc<WasmAgentExecutionControl>,
    ) -> Self {
        Self {
            linker,
            runtime,
            runtime_key,
            execution,
            functions: Mutex::new(Default::default()),
        }
    }

    pub(crate) fn install(&self, function: PrecompiledDynamicFunction) -> Result<(), EngineError> {
        if function.0.runtime_key != self.runtime_key
            || !WasmtimeEngine::same(function.0.module.engine(), self.linker.engine())
        {
            return Err(EngineError::new(
                "precompiled dynamic function requires the same Engine and NativeHost runtime",
            ));
        }
        let mut functions = self
            .functions
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        match functions.entry(function.0.digest) {
            std::collections::hash_map::Entry::Vacant(slot) => {
                slot.insert(function);
                Ok(())
            }
            std::collections::hash_map::Entry::Occupied(slot)
                if Arc::ptr_eq(&slot.get().0, &function.0) =>
            {
                Ok(())
            }
            std::collections::hash_map::Entry::Occupied(_) => Err(EngineError::new(
                "precompiled dynamic function lookup key is already installed",
            )),
        }
    }

    pub(super) fn lookup(&self, request: &ConvertedRequest) -> Option<PrecompiledDynamicFunction> {
        let digest = request_digest(request.kind, &request.arguments);
        self.functions
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .get(&digest)
            .filter(|function| {
                function.0.kind == request.kind && function.0.arguments == request.arguments
            })
            .cloned()
    }

    pub(crate) fn instantiate(
        &self,
        store: &mut impl AsContextMut<Data = WasmHostState>,
        module: &WasmtimeModule,
    ) -> wasmtime::Result<Instance> {
        self.check_budget()?;
        if !WasmtimeEngine::same(module.engine(), self.linker.engine()) {
            return Err(abi_error(
                "precompiled dynamic function belongs to another Engine",
            ));
        }
        let imports = module
            .imports()
            .map(|import| {
                self.check_budget()?;
                resolve_import(
                    &self.linker,
                    self.runtime,
                    store,
                    import.module(),
                    import.name(),
                )
            })
            .collect::<wasmtime::Result<Vec<_>>>()?;
        let instance = Instance::new(&mut *store, module, &imports)?;
        self.check_budget()?;
        Ok(instance)
    }

    pub(super) fn check_budget(&self) -> wasmtime::Result<()> {
        self.execution
            .remaining()
            .map(|_| ())
            .map_err(wasmtime::Error::new)
    }
}

/// Shared resolver for persisted templates and the live compiler's templates.
pub(crate) fn resolve_import(
    linker: &WasmtimeLinker<WasmHostState>,
    runtime: Instance,
    store: &mut impl AsContextMut<Data = WasmHostState>,
    module: &str,
    name: &str,
) -> wasmtime::Result<WasmtimeExtern> {
    if !WasmtimeEngine::same(store.as_context().engine(), linker.engine()) {
        return Err(wasmtime::Error::msg(
            "native import belongs to a different actual Engine",
        ));
    }
    if module == RUNTIME_IMPORT_NAMESPACE {
        return runtime.get_export(&mut *store, name).ok_or_else(|| {
            wasmtime::Error::msg(format!(
                "native source lacks actual R export {module}.{name}"
            ))
        });
    }
    match linker.get(&mut *store, module, name) {
        Err(_) if module == WASM_HOST_IMPORT_NAMESPACE && !linker.has_definition(module, name) => {
            host_imports::resolve_fixed(&mut *store, name)
        }
        export => export,
    }
}
