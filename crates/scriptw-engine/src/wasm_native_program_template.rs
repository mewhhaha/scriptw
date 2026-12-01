//! Shared native code with fresh per-P data and unchanged calling Store/Realm.
use super::*;
use crate::wasm_native_source_compiler::{CallbackTrace, NativeSourceCompilerContext, Phase};
use scriptw_aot_wasm::{NativeProgramTemplate, NATIVE_PROGRAM_DATA_MODULE};
use wasmtime::{
    ArrayRef, ArrayRefPre, AsContextMut, Func, HeapType, Instance, Mutability, StorageType,
    StructType, Val, ValType,
};
mod bindings;
mod cache;
pub(super) use bindings::NativeArrayConstructorCache;

mod initializer;
mod instance;
pub(super) use cache::module as compile_module;
pub(super) use initializer::arguments as initializer_arguments;
pub(super) use instance::{instantiate_with, restore_dynamic_instance};

pub(crate) fn instantiate(
    store: &mut impl AsContextMut<Data = WasmHostState>,
    engine: &WasmtimeEngine,
    context: &NativeSourceCompilerContext,
    template: &NativeProgramTemplate,
    trace: Option<&CallbackTrace<'_>>,
) -> wasmtime::Result<Instance> {
    instance::instantiate_with(
        store,
        engine,
        context,
        template,
        || {
            cache::module(engine, context.native_compilation_mode, template.bytes())
                .map(|(module, hit)| (module, Some(hit)))
        },
        trace,
    )
}
