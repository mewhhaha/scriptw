use super::*;
#[cfg(feature = "native-source-compiler")]
use crate::wasm_native_source_compiler::CallbackTrace;
#[cfg(feature = "native-source-compiler")]
use scriptw_aot_wasm::NativeProgramTemplate;
#[cfg(feature = "native-source-compiler")]
use scriptw_ir::RuntimeFunctionProgram;
use sha2::{Digest, Sha256};
#[cfg(feature = "native-source-compiler")]
use std::collections::VecDeque;
#[cfg(feature = "native-source-compiler")]
use std::sync::{Arc, Mutex, OnceLock};
use wasmtime::{AsContextMut, FuncType, HeapType, StructType, ValType};

#[cfg(feature = "native-source-compiler")]
const MAX_CACHED_NATIVE_FUNCTIONS: usize = 64;
#[cfg(feature = "native-source-compiler")]
const MAX_CACHED_TEMPLATE_BYTES: usize = 16 * 1024 * 1024;
#[cfg(feature = "native-source-compiler")]
const MAX_SINGLE_CACHED_TEMPLATE_BYTES: usize = 2 * 1024 * 1024;

#[cfg(feature = "native-source-compiler")]
pub(super) struct CachedNativeFunction {
    digest: [u8; 32],
    kind: DynamicFunctionKind,
    arguments: Vec<Vec<u16>>,
    policy: WasmCompilationPolicy,
    pub(super) template: NativeProgramTemplate,
    pub(super) program_initialize_export: String,
    pub(super) factory_export: String,
}

#[cfg(feature = "native-source-compiler")]
#[derive(Default)]
struct NativeFunctionTemplateCache {
    entries: VecDeque<Arc<CachedNativeFunction>>,
    total_bytes: usize,
}

#[cfg(feature = "native-source-compiler")]
mod deployment;
#[cfg(feature = "native-source-compiler")]
pub use deployment::NativeFunctionArtifacts;

#[cfg(feature = "native-source-compiler")]
pub(super) struct MatchedFunction {
    pub(super) entry: Arc<CachedNativeFunction>,
    module: Option<WasmtimeModule>,
}

#[cfg(feature = "native-source-compiler")]
fn template_cache() -> &'static Mutex<NativeFunctionTemplateCache> {
    static CACHE: OnceLock<Mutex<NativeFunctionTemplateCache>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(NativeFunctionTemplateCache::default()))
}

pub(crate) fn request_digest(kind: DynamicFunctionKind, arguments: &[Vec<u16>]) -> [u8; 32] {
    let mut hasher = Sha256::new();
    hasher.update([kind.wire()]);
    hasher.update((arguments.len() as u64).to_le_bytes());
    for arg in arguments {
        hasher.update((arg.len() as u64).to_le_bytes());
        for &unit in arg {
            hasher.update(unit.to_le_bytes());
        }
    }
    hasher.finalize().into()
}

#[cfg(feature = "native-source-compiler")]
pub(super) fn lookup_cached_template(
    context: &NativeSourceCompilerContext,
    request: &ConvertedRequest,
) -> wasmtime::Result<Option<MatchedFunction>> {
    let runtime = context.validated_runtime()?;
    let digest = request_digest(request.kind, &request.arguments);
    let matches = |entry: &CachedNativeFunction| {
        entry.digest == digest
            && entry.kind == request.kind
            && entry.policy == context.policy
            && Arc::ptr_eq(entry.template.runtime(), runtime.runtime())
            && entry.arguments == request.arguments
    };
    if let Some(hit) = context
        .deployment_artifacts
        .get()
        .and_then(|owner| owner.find(context, matches))
    {
        return Ok(Some(hit));
    }
    let existing = template_cache()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .entries
        .iter()
        .find(|e| matches(e))
        .cloned();
    if let Some(entry) = existing {
        return Ok(Some(MatchedFunction {
            entry,
            module: None,
        }));
    }
    Ok(None)
}

#[cfg(feature = "native-source-compiler")]
fn retain_cached_template(entry: Arc<CachedNativeFunction>) {
    let bytes = entry.template.bytes().len();
    if bytes > MAX_SINGLE_CACHED_TEMPLATE_BYTES {
        return;
    }
    let mut cache = template_cache()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if cache.entries.iter().any(|existing| {
        existing.digest == entry.digest
            && existing.kind == entry.kind
            && existing.policy == entry.policy
            && Arc::ptr_eq(existing.template.runtime(), entry.template.runtime())
            && existing.arguments == entry.arguments
    }) {
        return;
    }
    while cache.entries.len() >= MAX_CACHED_NATIVE_FUNCTIONS
        || cache.total_bytes.saturating_add(bytes) > MAX_CACHED_TEMPLATE_BYTES
    {
        let Some(evicted) = cache.entries.pop_front() else {
            break;
        };
        cache.total_bytes = cache
            .total_bytes
            .saturating_sub(evicted.template.bytes().len());
    }
    cache.total_bytes = cache.total_bytes.saturating_add(bytes);
    cache.entries.push_back(entry);
}

#[cfg(feature = "native-source-compiler")]
pub(super) fn instantiate_and_create(
    store: &mut impl AsContextMut<Data = WasmHostState>,
    engine: &WasmtimeEngine,
    context: &NativeSourceCompilerContext,
    request: &ConvertedRequest,
    program: &RuntimeFunctionProgram,
    signature: &NativeFunctionSignature,
    trace: Option<&CallbackTrace<'_>>,
) -> wasmtime::Result<[Val; 5]> {
    let emit = trace.map(|trace| trace.phase(Phase::Emit));
    let runtime = context.validated_runtime()?;
    let artifact = scriptw_aot_wasm::emit_runtime_function_with_validated_runtime(program, runtime);
    context.check_budget()?;
    let artifact = artifact.map_err(|error| {
        wasmtime::Error::new(EngineError::from_wasm_emit_error(program.program(), error))
    })?;
    drop(emit);
    let checks = trace.map(|trace| trace.phase(Phase::ArtifactChecks));
    // The artifact producer retains this exact immutable runtime owner. Identity
    // proves the same key, layout and bytes without rescanning R on every call.
    if !Arc::ptr_eq(artifact.runtime(), runtime.runtime()) {
        return Err(abi_error(
            "fresh P was emitted against a different actual runtime",
        ));
    }
    context.check_budget()?;
    // Uses the existing bounded native compilation pool and the same Engine.
    // Only this P reaches Module::new; the admitted R is never compiled here.
    drop(checks);
    let canonicalize = trace.map(|trace| trace.phase(Phase::TemplateCanonicalize));
    let template = NativeProgramTemplate::for_function(&artifact)
        .map_err(|e| wasmtime::Error::new(EngineError::new(e.to_string())))?;
    context.check_budget()?;
    drop(canonicalize);
    let program_initialize_export = artifact.program_initialize_export().to_string();
    let factory_export = artifact.factory_export().to_string();
    let entry = Arc::new(CachedNativeFunction {
        digest: request_digest(request.kind, &request.arguments),
        kind: request.kind,
        arguments: request.arguments.clone(),
        policy: context.policy.clone(),
        template,
        program_initialize_export,
        factory_export,
    });
    retain_cached_template(Arc::clone(&entry));
    instantiate_and_create_from_template(
        store,
        engine,
        context,
        request,
        &MatchedFunction {
            entry,
            module: None,
        },
        signature,
        trace,
    )
}

#[cfg(feature = "native-source-compiler")]
#[allow(clippy::too_many_arguments)]
pub(super) fn instantiate_and_create_from_template(
    store: &mut impl AsContextMut<Data = WasmHostState>,
    engine: &WasmtimeEngine,
    context: &NativeSourceCompilerContext,
    request: &ConvertedRequest,
    matched: &MatchedFunction,
    signature: &NativeFunctionSignature,
    trace: Option<&CallbackTrace<'_>>,
) -> wasmtime::Result<[Val; 5]> {
    let entry = &matched.entry;
    let template = &entry.template;
    let instance = crate::wasm_native_program_template::instantiate_with(
        &mut *store,
        engine,
        context,
        template,
        || {
            if let Some(module) = &matched.module {
                return Ok((module.clone(), None));
            }
            let (module, hit) = crate::wasm_native_program_template::compile_module(
                engine,
                context.native_compilation_mode,
                template.bytes(),
            )?;
            if let Some(owner) = context.deployment_artifacts.get() {
                owner.retain(context, entry, &module);
            }
            Ok((module, Some(hit)))
        },
        trace,
    )?;
    context.check_budget()?;
    let _invoke = trace.map(|trace| trace.phase(Phase::FactoryInvoke));
    invoke_factory(
        store,
        instance,
        [&entry.program_initialize_export, &entry.factory_export],
        request,
        signature,
        |store, initialize| {
            crate::wasm_native_program_template::initializer_arguments(
                store,
                template,
                initialize,
                &signature.program,
            )
        },
        || context.check_budget(),
    )
}

pub(super) fn instantiate_precompiled(
    store: &mut impl AsContextMut<Data = WasmHostState>,
    context: &PrecompiledFunctionContext,
    request: &ConvertedRequest,
    function: &PrecompiledDynamicFunction,
    signature: &NativeFunctionSignature,
) -> wasmtime::Result<[Val; 5]> {
    let template = &function.0;
    let instance = context.instantiate(store, &template.module)?;
    invoke_factory(
        store,
        instance,
        [
            &template.program_initialize_export,
            &template.factory_export,
        ],
        request,
        signature,
        |_, _| Ok(Vec::new()),
        || context.check_budget(),
    )
}

fn invoke_factory<S: AsContextMut<Data = WasmHostState>>(
    store: &mut S,
    instance: wasmtime::Instance,
    [program_initialize_export, factory_export]: [&str; 2],
    request: &ConvertedRequest,
    signature: &NativeFunctionSignature,
    initializer_arguments: impl FnOnce(&mut S, &wasmtime::Func) -> wasmtime::Result<Vec<Val>>,
    check_budget: impl Fn() -> wasmtime::Result<()>,
) -> wasmtime::Result<[Val; 5]> {
    let initialize = instance
        .get_func(&mut *store, program_initialize_export)
        .ok_or_else(|| abi_error("P has no declared program initializer export"))?;
    let factory = instance
        .get_func(&mut *store, factory_export)
        .ok_or_else(|| abi_error("P has no declared function factory export"))?;
    let initialization = initializer_arguments(&mut *store, &initialize)?;
    if initialization.is_empty() {
        validate_initializer_type(&initialize.ty(&*store), signature)?;
    }
    validate_factory_type(&factory.ty(&*store), signature)?;
    let mut owner = [Val::AnyRef(None)];
    initialize.call(&mut *store, &initialization, &mut owner)?;
    check_budget()?;
    let Val::AnyRef(Some(reference)) = owner[0] else {
        return Err(abi_error("program initializer returned no program owner"));
    };
    let reference = reference
        .as_struct(&*store)?
        .ok_or_else(|| abi_error("program owner is not a struct"))?;
    if !StructType::eq(&reference.ty(&*store)?, &signature.program) {
        return Err(abi_error(
            "program initializer returned an incompatible GC schema",
        ));
    }
    let [kind, tag, scalar, target, sources, constructor, environment] = request.operands;
    let arguments = [
        owner[0],
        kind,
        tag,
        scalar,
        target,
        sources,
        constructor,
        environment,
    ];
    let mut output = [Val::I32(0); 6];
    factory.call(&mut *store, &arguments, &mut output)?;
    check_budget()?;
    let [tag, scalar, reference, kind, target, Val::I32(1)] = output else {
        return Err(abi_error(
            "compiled request factory did not match its actual source row",
        ));
    };
    Ok([tag, scalar, reference, kind, target])
}

fn program_reference(value: &ValType, signature: &NativeFunctionSignature) -> bool {
    matches!(value, ValType::Ref(reference) if !reference.is_nullable()
        && matches!(reference.heap_type(), HeapType::ConcreteStruct(ty) if StructType::eq(ty, &signature.program)))
}

pub(super) fn validate_initializer_type(
    ty: &FuncType,
    signature: &NativeFunctionSignature,
) -> wasmtime::Result<()> {
    let parameters: Vec<_> = ty.params().collect();
    let results: Vec<_> = ty.results().collect();
    if !parameters.is_empty()
        || !matches!(results.as_slice(), [owner] if program_reference(owner, signature))
    {
        return Err(abi_error(
            "program initializer has an incompatible typed signature",
        ));
    }
    Ok(())
}

pub(super) fn validate_factory_type(
    ty: &FuncType,
    signature: &NativeFunctionSignature,
) -> wasmtime::Result<()> {
    let parameters: Vec<_> = ty.params().collect();
    let results: Vec<_> = ty.results().collect();
    if parameters.len() != signature.arguments.len() + 1
        || !program_reference(&parameters[0], signature)
        || !parameters[1..]
            .iter()
            .zip(&signature.arguments)
            .all(|(actual, expected)| ValType::eq(actual, expected))
        || results.len() != signature.completion.len() + 1
        || !results[..signature.completion.len()]
            .iter()
            .zip(&signature.completion)
            .all(|(actual, expected)| ValType::eq(actual, expected))
        || !matches!(results.last(), Some(ValType::I32))
    {
        return Err(abi_error(
            "native function factory has an incompatible typed signature",
        ));
    }
    Ok(())
}
