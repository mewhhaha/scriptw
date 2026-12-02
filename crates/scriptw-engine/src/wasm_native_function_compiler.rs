//! Native compilation of already-converted Function source Strings in one Store.
//! Entry/ABI and AOT factory consumers are required before this can be merged.

use super::wasm_gc_host::TypedGcHostImport;
use super::*;
use scriptw_aot_wasm::GcHostImport;
#[cfg(feature = "native-source-compiler")]
use scriptw_ir::lower_runtime_function;
use wasmtime::{RootScope, Val};

mod factory;
#[cfg(all(test, feature = "native-source-compiler"))]
mod observer;
mod outcome;
mod signature;
mod sources;
#[cfg(all(test, feature = "native-source-compiler"))]
mod tests;

#[cfg(all(test, feature = "native-source-compiler"))]
pub(super) use observer::{NativeFunctionCompilationObserver, NativeFunctionCompilationSnapshot};
#[cfg(feature = "native-source-compiler")]
use outcome::CompileRejection;
use outcome::EscapedReply;
mod precompiled;
pub(crate) use factory::request_digest;
#[cfg(feature = "native-source-compiler")]
pub(super) use precompiled::resolve_import;
pub(crate) use precompiled::PrecompiledFunctionContext;
use signature::NativeFunctionSignature;
use sources::ConvertedRequest;

// The Function and global Script callbacks consume the same armed execution authority.
#[cfg(feature = "native-source-compiler")]
use crate::wasm_native_source_compiler::{
    CallbackTrace, Family, NativeSourceCompilerContext, Phase,
};

fn abi_error(message: impl std::fmt::Display) -> wasmtime::Error {
    wasmtime::Error::new(EngineError::new(format!(
        "invalid native Function compiler ABI: {message}"
    )))
}

pub(super) fn link(
    linker: &mut WasmtimeLinker<WasmHostState>,
    import: TypedGcHostImport<'_>,
) -> Result<(), EngineError> {
    let row = GcHostImport::CompileDynamicFunction;
    let Some(function) = import.into_func(
        "duplicate native Function compiler import",
        "native Function compiler import is not a function",
    )?
    else {
        return Ok(());
    };
    let signature = NativeFunctionSignature::validate(function).map_err(|error| {
        EngineError::new(format!("native Function compiler signature: {error:#}"))
    })?;
    linker
        .func_new(
            row.module(),
            row.name(),
            signature.function.clone(),
            move |caller, inputs, outputs| compile(caller, inputs, outputs, &signature),
        )
        .map_err(|error| {
            EngineError::new(format!("native Function compiler linkage: {error:#}"))
        })?;
    Ok(())
}

pub(super) fn validate_precompiled_module(
    module: &WasmtimeModule,
    initialize: &str,
    factory_export: &str,
) -> Result<(), EngineError> {
    let compiler = GcHostImport::CompileDynamicFunction;
    let validate = || {
        let import = module.imports().find(|import| {
            import.module() == compiler.module() && import.name() == compiler.name()
        });
        let Some(WasmtimeExternType::Func(compiler)) = import.map(|import| import.ty()) else {
            return Err(abi_error("P has no native Function compiler import"));
        };
        let signature = NativeFunctionSignature::validate(compiler)?;
        let Some(WasmtimeExternType::Func(initialize)) = module.get_export(initialize) else {
            return Err(abi_error("P has no declared program initializer export"));
        };
        let Some(WasmtimeExternType::Func(function)) = module.get_export(factory_export) else {
            return Err(abi_error("P has no declared function factory export"));
        };
        factory::validate_initializer_type(&initialize, &signature)?;
        factory::validate_factory_type(&function, &signature)
    };
    validate().map_err(|error| {
        EngineError::new(format!("precompiled dynamic Function signature: {error:#}"))
    })
}

fn compile(
    mut caller: WasmtimeCaller<'_, WasmHostState>,
    inputs: &[Val],
    outputs: &mut [Val],
    signature: &NativeFunctionSignature,
) -> wasmtime::Result<()> {
    let installed = caller
        .data()
        .embedding
        .as_ref()
        .and_then(|state| state.precompiled_functions.clone());
    let execution = installed
        .as_ref()
        .map(|context| Arc::clone(&context.execution));
    #[cfg(feature = "native-source-compiler")]
    let context = caller.data().native_source_compiler.clone();
    #[cfg(feature = "native-source-compiler")]
    let execution = context
        .as_ref()
        .map(|context| Arc::clone(context.execution()))
        .or(execution);
    let Some(execution) = execution else {
        return Err(unavailable());
    };
    #[cfg(feature = "native-source-compiler")]
    if let Some(context) = &context {
        if !WasmtimeEngine::same(caller.engine(), context.linker.engine()) {
            return Err(abi_error("compiler linker belongs to another Engine"));
        }
    }
    let check_budget = || {
        execution
            .remaining()
            .map(|_| ())
            .map_err(wasmtime::Error::new)
    };
    check_budget()?;
    #[cfg(all(test, feature = "native-source-compiler"))]
    if let Some(observer) = context
        .as_ref()
        .and_then(|context| context.function_test_observer.as_ref())
    {
        observer.request();
    }
    #[cfg(feature = "native-source-compiler")]
    let trace = context
        .as_ref()
        .and_then(|context| context.begin_trace(Family::Function));
    #[cfg(feature = "native-source-compiler")]
    let engine = caller.engine().clone();
    let reply = {
        let mut roots = RootScope::new(&mut caller);
        #[cfg(feature = "native-source-compiler")]
        let decode = trace.as_ref().map(|trace| trace.phase(Phase::Decode));
        let request = ConvertedRequest::decode(&mut roots, inputs, signature, &execution)?;
        #[cfg(feature = "native-source-compiler")]
        drop(decode);
        check_budget()?;
        let precompiled = installed
            .as_ref()
            .and_then(|owner| owner.lookup(&request).map(|template| (owner, template)));
        if let Some((owner, template)) = precompiled {
            let completion = factory::instantiate_precompiled(
                &mut roots, owner, &request, &template, signature,
            )?;
            EscapedReply::completion(&mut roots, completion)?
        } else {
            #[cfg(feature = "native-source-compiler")]
            {
                let context = context.as_ref().ok_or_else(unavailable)?;
                compile_live(
                    &mut roots,
                    &engine,
                    context,
                    &request,
                    signature,
                    trace.as_ref(),
                )?
            }
            #[cfg(not(feature = "native-source-compiler"))]
            return Err(unavailable());
        }
    };
    check_budget()?;
    reply.write(&mut caller, outputs)
}

fn unavailable() -> wasmtime::Error {
    #[cfg(feature = "native-source-compiler")]
    return abi_error("linked execution has no armed native compiler context");
    #[cfg(not(feature = "native-source-compiler"))]
    wasmtime::Error::new(EngineError::source_compilation_disabled())
}

#[cfg(feature = "native-source-compiler")]
fn compile_live(
    store: &mut impl wasmtime::AsContextMut<Data = WasmHostState>,
    engine: &WasmtimeEngine,
    context: &NativeSourceCompilerContext,
    request: &ConvertedRequest,
    signature: &NativeFunctionSignature,
    trace: Option<&CallbackTrace<'_>>,
) -> wasmtime::Result<EscapedReply> {
    let completion = if let Some(cached) = factory::lookup_cached_template(context, request)? {
        factory::instantiate_and_create_from_template(
            store,
            engine,
            context,
            request,
            &cached.template,
            &cached.program_initialize_export,
            &cached.factory_export,
            signature,
            trace,
        )?
    } else {
        let parse_lower = trace.map(|trace| trace.phase(Phase::ParseLower));
        let lowered = lower_runtime_function(
            request.kind,
            &request.arguments,
            context.policy.host_surface_policy(),
        )
        .map(|program| program.with_language_features(context.policy.language_features()));
        drop(parse_lower);
        context.check_budget()?;
        let program = match lowered {
            Ok(program) => program,
            Err(error) => {
                let CompileRejection::Syntax(message) = CompileRejection::classify(error)?;
                let reply = EscapedReply::syntax(store, &message, signature)?;
                context.check_budget()?;
                #[cfg(test)]
                if let Some(observer) = &context.function_test_observer {
                    observer.syntax_rejection();
                }
                return Ok(reply);
            }
        };
        factory::instantiate_and_create(
            store, engine, context, request, &program, signature, trace,
        )?
    };
    let reply = EscapedReply::completion(store, completion)?;
    #[cfg(test)]
    if let Some(observer) = &context.function_test_observer {
        observer.completed_factory();
    }
    Ok(reply)
}
