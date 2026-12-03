//! Optional function placement hints for wtime's native compiler.

use crate::emitted_function::{FunctionIdentity, ModuleFunctionTable};
use crate::{ErrorIntrinsicConstructor, RuntimeHelperId};
use scriptw_ir::{HostBuiltinId, StandardBuiltinId};
use wasm_encoder::{CustomSection, Encode, Section};

pub(crate) const SECTION_NAME: &str = "squid:cold";

fn is_cold(identity: &FunctionIdentity) -> bool {
    use RuntimeHelperId as H;
    use StandardBuiltinId as B;

    match identity {
        FunctionIdentity::RuntimeHelper(helper) => matches!(
            helper,
            H::SourceDepthOverflow
                | H::RuntimeErrorObject
                | H::RuntimeErrorForThrow
                | H::RuntimeErrorInRealm
                | H::LexicalBindingUninitialized
                | H::ForOfAbruptClose
                | H::ModuleRejected
                | H::LegacyReflectionDescriptor
                | H::LegacyReflectionPublishCaller
                | H::LegacyReflectionRestore
                | H::DeferredLegacyWidePack
                | H::ProxyCall
                | H::ProxyConstruct
                | H::ObjectReadProxy
                | H::NativeDirectEvalFactory
                | H::CachedPropertyReadMiss
                | H::CachedPropertyWriteMiss
        ),
        FunctionIdentity::StandardBuiltin(builtin)
        | FunctionIdentity::NativeLocalArgumentsAdapter(builtin) => {
            ErrorIntrinsicConstructor::from_builtin(*builtin).is_some()
                || matches!(
                    builtin,
                    B::ThrowTypeError | B::EvalFunction | B::ProxyConstructor | B::ProxyRevocable
                )
        }
        FunctionIdentity::HostBuiltin(builtin) => matches!(builtin, HostBuiltinId::RealmEvalScript),
        // The lowering pass appends this suffix to the compiler-generated
        // function id of a guard's proof-free twin. JS names do not select it.
        FunctionIdentity::Script { id, .. }
        | FunctionIdentity::BinaryNumericSource { id, .. }
        | FunctionIdentity::LocalArgumentsAdapter { id, .. } => id.ends_with("$builtin-fallback"),
        FunctionIdentity::BodyChunk { owner, .. } => owner.ends_with("$builtin-fallback"),
        FunctionIdentity::Main
        | FunctionIdentity::ProgramInitialize
        | FunctionIdentity::PreparedScript { .. }
        | FunctionIdentity::ProfileDump => false,
    }
}

/// Compaction rebinds the table in code order. Its surviving physical
/// indices already include the final function-import prefix.
pub(crate) fn append(bytes: &mut Vec<u8>, table: &ModuleFunctionTable) {
    let indices: Vec<_> = table
        .records()
        .iter()
        .filter(|row| is_cold(&row.identity))
        .map(|row| row.wasm_index)
        .collect();
    if indices.is_empty() {
        return;
    }
    let mut payload = vec![1];
    indices.as_slice().encode(&mut payload);
    CustomSection {
        name: SECTION_NAME.into(),
        data: payload.into(),
    }
    .append_to(bytes);
}
