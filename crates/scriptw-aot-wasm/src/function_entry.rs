//! The executable entry owned by one planned callable, and its actual inputs.
//!
//! Each declared role has one semantic input bundle and typed callable reference.
//! Activations never occupy a JavaScript value slot.

use super::*;
use crate::emit::{ControlFrameKind, FunctionBuilder};
use crate::emitted_function::FunctionIdentity;
use crate::function_layout::SourceBodyOwner;
use crate::module::StaticSignature;

mod binary_numeric;
mod body_entry_locals;
mod call_inputs;
mod executable_code;
pub(crate) use binary_numeric::PlannedBinaryNumericEntry;
mod local_argument_inputs;
mod local_arguments;
pub(crate) use local_argument_inputs::{LocalArgumentCallInputs, LocalArgumentsCallableRole};
pub(crate) use local_arguments::{
    plain_parameters_with_literal_defaults, LocalArgumentsArity, LocalArgumentsPlan,
    NativeLocalArgumentsBuiltin, PlannedLocalArgumentsEntry,
};
mod runtime_dispatch;
mod saved_activation_call;
pub(crate) use body_entry_locals::{BodyEntryLocals, ResumableEntryLocals};
pub(crate) use call_inputs::{
    AsyncBodyInputs, AsyncGeneratorBodyInputs, EntryArguments, GeneratorBodyInputs,
    OrdinaryBodyInputs, PreparedScriptInputs,
};
pub(crate) use runtime_dispatch::{
    RuntimeAsyncBodyEntry, RuntimeAsyncGeneratorBodyEntry, RuntimeFunctionEntryDispatch,
    RuntimeGeneratorBodyEntry, RuntimeOrdinaryBodyEntry,
};

#[derive(Debug, Clone)]
enum EntryOrigin {
    User {
        id: FunctionId,
        name: String,
        protocol: FunctionProtocolIr,
        /// The partition list the planner took this body from.
        owner: SourceBodyOwner,
        binary_numeric: Option<PlannedBinaryNumericEntry>,
        local_arguments: Option<PlannedLocalArgumentsEntry>,
    },
    PreparedScript {
        id: FunctionId,
        kind: PreparedScriptKind,
    },
    StandardBuiltin {
        builtin: StandardBuiltinId,
        local_arguments: Option<PlannedLocalArgumentsEntry>,
    },
    HostBuiltin(HostBuiltinId),
}

/// The planner owns the protocol and declared Wasm entry together. Its index
/// is private; code references and calls pass through the matching body role.
#[derive(Debug, Clone)]
pub(crate) struct PlannedFunctionEntry {
    origin: EntryOrigin,
    wasm_index: u32,
}

impl PlannedFunctionEntry {
    pub(crate) fn user(
        source: &FunctionIr,
        owner: SourceBodyOwner,
        wasm_index: u32,
        binary_numeric: Option<PlannedBinaryNumericEntry>,
        local_arguments: Option<PlannedLocalArgumentsEntry>,
    ) -> Self {
        if let Some(entry) = &binary_numeric {
            entry.require_source(source);
        }
        if let Some(entry) = &local_arguments {
            entry.require_source(source);
        }
        Self {
            origin: EntryOrigin::User {
                id: source.id.clone(),
                name: source.name.clone(),
                protocol: source.protocol,
                owner,
                binary_numeric,
                local_arguments,
            },
            wasm_index,
        }
    }

    /// The module half that emits a source body; `None` for every other
    /// entry.
    pub(crate) fn source_body_owner(&self) -> Option<SourceBodyOwner> {
        match &self.origin {
            EntryOrigin::User { owner, .. } => Some(*owner),
            EntryOrigin::PreparedScript { .. }
            | EntryOrigin::StandardBuiltin { .. }
            | EntryOrigin::HostBuiltin(_) => None,
        }
    }

    pub(crate) fn binary_numeric(&self) -> Option<&PlannedBinaryNumericEntry> {
        match &self.origin {
            EntryOrigin::User { binary_numeric, .. } => binary_numeric.as_ref(),
            EntryOrigin::PreparedScript { .. }
            | EntryOrigin::StandardBuiltin { .. }
            | EntryOrigin::HostBuiltin(_) => None,
        }
    }

    pub(crate) fn local_arguments(&self) -> Option<&PlannedLocalArgumentsEntry> {
        match &self.origin {
            EntryOrigin::User {
                local_arguments, ..
            }
            | EntryOrigin::StandardBuiltin {
                local_arguments, ..
            } => local_arguments.as_ref(),
            EntryOrigin::PreparedScript { .. } | EntryOrigin::HostBuiltin(_) => None,
        }
    }

    pub(crate) fn local_arguments_adapter_identity(&self) -> FunctionIdentity {
        let entry = self
            .local_arguments()
            .expect("vector adapter requires a local arguments body");
        entry.adapter_identity()
    }

    pub(crate) fn prepared(source: &PreparedScriptUnit, wasm_index: u32) -> Self {
        Self {
            origin: EntryOrigin::PreparedScript {
                id: source.id.function_id(),
                kind: source.kind.clone(),
            },
            wasm_index,
        }
    }

    #[cfg(test)]
    pub(crate) fn standard(builtin: StandardBuiltinId, wasm_index: u32) -> Self {
        Self::standard_with_local_arguments(builtin, wasm_index, None)
    }

    pub(crate) fn standard_with_local_arguments(
        builtin: StandardBuiltinId,
        wasm_index: u32,
        local_arguments: Option<PlannedLocalArgumentsEntry>,
    ) -> Self {
        if let Some(entry) = &local_arguments {
            entry.require_builtin(builtin);
        }
        Self {
            origin: EntryOrigin::StandardBuiltin {
                builtin,
                local_arguments,
            },
            wasm_index,
        }
    }

    pub(crate) fn host(builtin: HostBuiltinId, wasm_index: u32) -> Self {
        Self {
            origin: EntryOrigin::HostBuiltin(builtin),
            wasm_index,
        }
    }

    /// Only a genuine source callable contributes a reflection activation.
    /// Prepared eval Scripts and native forwarding bodies are transparent.
    pub(crate) fn has_source_activation(&self) -> bool {
        match self.origin {
            EntryOrigin::User { .. } => true,
            EntryOrigin::PreparedScript { .. }
            | EntryOrigin::StandardBuiltin { .. }
            | EntryOrigin::HostBuiltin(_) => false,
        }
    }

    /// A function index contributes to a checked, program-local source-site pair.
    pub(crate) fn source_site_owner(&self) -> Result<u32, EmitError> {
        self.wasm_index
            .checked_add(1)
            .ok_or_else(|| EmitError::unsupported("source-site owner exceeds u32"))
    }

    pub(crate) fn emit_ref_func(&self, function: &mut Function) {
        function.instruction(&Instruction::RefFunc(self.wasm_index));
    }

    pub(crate) fn emit_direct_call_instruction(&self, function: &mut Function) {
        function.instruction(&Instruction::Call(self.wasm_index));
    }

    pub(crate) fn emit_direct_return_call_instruction(&self, function: &mut Function) {
        function.instruction(&Instruction::ReturnCall(self.wasm_index));
    }

    pub(crate) fn assert_body_index(&self, wasm_index: u32) {
        assert_eq!(
            self.wasm_index, wasm_index,
            "planned entry and emitted body occupy the same function index"
        );
    }

    /// Existing lexical/construct metadata is projected from its one owner.
    /// Prepared Script metadata is ordinary for lexical lookup only; its
    /// executable body projection below is always the separate Script role.
    pub(crate) fn protocol(&self) -> FunctionProtocolIr {
        match &self.origin {
            EntryOrigin::User { protocol, .. } => *protocol,
            EntryOrigin::PreparedScript { .. } => FunctionProtocolIr::OrdinaryCallOnly,
            EntryOrigin::StandardBuiltin { builtin, .. } => {
                if builtin.constructable() {
                    FunctionProtocolIr::OrdinaryCallAndConstruct
                } else {
                    FunctionProtocolIr::OrdinaryCallOnly
                }
            }
            EntryOrigin::HostBuiltin(builtin) => {
                if DynamicSourceIntrinsic::from_function_id(&builtin.function_id())
                    .is_some_and(DynamicSourceIntrinsic::constructable)
                {
                    FunctionProtocolIr::OrdinaryCallAndConstruct
                } else {
                    FunctionProtocolIr::OrdinaryCallOnly
                }
            }
        }
    }

    pub(crate) fn body(&self) -> PlannedBodyEntry<'_> {
        match &self.origin {
            EntryOrigin::PreparedScript { kind, .. } => {
                PlannedBodyEntry::PreparedScript(PreparedScriptEntry(self, kind))
            }
            EntryOrigin::User { protocol, .. } => match protocol.execution_kind() {
                FunctionExecutionKind::Ordinary => {
                    PlannedBodyEntry::Ordinary(OrdinaryBodyEntry(self))
                }
                FunctionExecutionKind::Generator => {
                    PlannedBodyEntry::Generator(GeneratorBodyEntry(self))
                }
                FunctionExecutionKind::Async => PlannedBodyEntry::Async(AsyncBodyEntry(self)),
                FunctionExecutionKind::AsyncGenerator => {
                    PlannedBodyEntry::AsyncGenerator(AsyncGeneratorBodyEntry(self))
                }
            },
            EntryOrigin::StandardBuiltin { .. } | EntryOrigin::HostBuiltin(_) => {
                PlannedBodyEntry::Ordinary(OrdinaryBodyEntry(self))
            }
        }
    }

    pub(crate) fn prepared_script(&self) -> Result<PreparedScriptEntry<'_>, EmitError> {
        match self.body() {
            PlannedBodyEntry::PreparedScript(entry) => Ok(entry),
            PlannedBodyEntry::Ordinary(_)
            | PlannedBodyEntry::Generator(_)
            | PlannedBodyEntry::Async(_)
            | PlannedBodyEntry::AsyncGenerator(_) => Err(entry_error(
                "prepared Script call requires a prepared Script entry",
            )),
        }
    }

    pub(crate) fn identity(&self) -> FunctionIdentity {
        match &self.origin {
            EntryOrigin::User { id, name, .. } => FunctionIdentity::Script {
                id: id.clone(),
                name: name.clone(),
            },
            EntryOrigin::PreparedScript { id, .. } => FunctionIdentity::PreparedScript {
                id: id.clone(),
                name: id.clone(),
            },
            EntryOrigin::StandardBuiltin { builtin, .. } => {
                FunctionIdentity::StandardBuiltin(*builtin)
            }
            EntryOrigin::HostBuiltin(id) => FunctionIdentity::HostBuiltin(*id),
        }
    }

    pub(crate) fn signature(&self) -> StaticSignature {
        match self.body() {
            PlannedBodyEntry::PreparedScript(_) => StaticSignature::PreparedScript,
            PlannedBodyEntry::Ordinary(_) => StaticSignature::JavaScriptFunction,
            PlannedBodyEntry::Generator(_) => StaticSignature::GeneratorFunction,
            PlannedBodyEntry::Async(_) => StaticSignature::AsyncFunction,
            PlannedBodyEntry::AsyncGenerator(_) => StaticSignature::AsyncGeneratorFunction,
        }
    }
}

fn entry_error(message: &'static str) -> EmitError {
    EmitError::unsupported(format!("compiler entry-role invariant: {message}"))
}

pub(crate) enum PlannedBodyEntry<'a> {
    Ordinary(OrdinaryBodyEntry<'a>),
    Generator(GeneratorBodyEntry<'a>),
    Async(AsyncBodyEntry<'a>),
    AsyncGenerator(AsyncGeneratorBodyEntry<'a>),
    PreparedScript(PreparedScriptEntry<'a>),
}

impl PlannedBodyEntry<'_> {
    /// ABI6 appends the program owner after each role's existing operands.
    /// It never occupies a JS value, activation, Realm or eval-context slot.
    pub(super) fn program_parameter_index(&self) -> u32 {
        match self {
            Self::Ordinary(_) => 6,
            Self::Generator(_) | Self::Async(_) | Self::AsyncGenerator(_) => 7,
            Self::PreparedScript(_) => 12,
        }
    }
}

pub(crate) struct OrdinaryBodyEntry<'a>(&'a PlannedFunctionEntry);
pub(crate) struct GeneratorBodyEntry<'a>(&'a PlannedFunctionEntry);
pub(crate) struct AsyncBodyEntry<'a>(&'a PlannedFunctionEntry);
pub(crate) struct AsyncGeneratorBodyEntry<'a>(&'a PlannedFunctionEntry);
pub(crate) struct PreparedScriptEntry<'a>(&'a PlannedFunctionEntry, &'a PreparedScriptKind);
