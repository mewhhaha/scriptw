#[cfg(feature = "compiler")]
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::LazyLock,
};

#[cfg(feature = "compiler")]
use scriptw_ir::{
    AnnexBFunctionCopyTargetIr, ArithmeticBinaryOp, ArrayDestructuringElementIr,
    ArrayDestructuringPatternIr, BigIntBitwiseOp, BindingMode, BitwiseBinaryOp, BlockIr,
    CallableToStringRepresentation, CapturedOrdinaryPropertyWriteIr, ClassDefinitionIr,
    ClassElementDefinitionIr, ClassElementExecutionKind, ClassFieldKeyIr, ClassFieldNameIr,
    ClassFunctionKind, ClassHeritageKind, ClassInstanceElementIr, ClassInstanceElementPlanIr,
    ClassMethodPlacementIr, ClassNameInferenceIr, ClassStaticElementIr, DestructuringPropertyKeyIr,
    DestructuringTargetIr, DynamicFunctionKind, DynamicSourceIntrinsic, EqualityBinaryOp, ExprIr,
    ForInOfEnvironmentIr, ForInitIr, ForLexicalEnvironmentIr, ForOfIteratorHeadIr,
    FunctionExecutionKind, FunctionFlavor, FunctionId, FunctionIr, FunctionParamIr,
    FunctionProtocolIr, GeneratorResumeModeIr, GeneratorTryPlanIr, GlobalBindingPlan,
    GlobalPropertyInitializerIr, HeapShape, HostBuiltinId, IdentifierWriteDisposition, KindSet,
    LexicalEnvironmentIr, LogicalBinaryOp, NativeErrorKind, NumericUpdateOp,
    NumericUpdateValueKind, ObjectPropertyIr, ObjectShapeProperty, OrdinaryPropertyAssignmentIr,
    OrdinaryPropertyEagerCompoundAssignmentIr, OrdinaryPropertyGetCaptureIr,
    OrdinaryPropertyLogicalAssignmentIr, OrdinaryPropertyNumericUpdateIr, OwnedEnvBindingIr,
    PrivateNameId, PropertyKeyIr, RelationalBinaryOp, ScriptIr, SpecOperationIr, StandardBuiltinId,
    StatementIr, Strictness, SuspendedPropertyReferenceIr, SuspendedPropertyReferenceUse,
    SwitchCaseIr, ToPrimitiveHint, TypedExpr, UnaryBitwiseOp, UpdateReturnMode, ValueInfo,
    ValueKind, VarDeclaratorIr, WellKnownSymbol, YieldForm, AGGREGATE_ERROR_NAME,
    ARRAY_BUFFER_NAME, ARRAY_NAME, BOOLEAN_NAME, DATA_VIEW_NAME, DATE_NAME, ERROR_NAME,
    EVAL_ERROR_NAME, FLOAT16_ARRAY_NAME, FLOAT32_ARRAY_NAME, FLOAT64_ARRAY_NAME, FUNCTION_NAME,
    GLOBAL_THIS_NAME, INT16_ARRAY_NAME, INT32_ARRAY_NAME, INT8_ARRAY_NAME,
    INTL_NAMESPACE_CONSTRUCTORS, INTL_NAMESPACE_METHODS, IS_CONSTRUCTOR_NAME, JSON_NAME,
    LEXICAL_ARGUMENTS_NAME, LEXICAL_HOME_OBJECT_NAME, LEXICAL_NEW_TARGET_NAME, LEXICAL_THIS_NAME,
    MATH_NAME, NUMBER_NAME, OBJECT_NAME, PRINT_NAME, RANGE_ERROR_NAME, REFERENCE_ERROR_NAME,
    REFLECT_NAME, REGEXP_NAME, SCRIPTW_GENERATOR_THROW_SLOT, SHARED_ARRAY_BUFFER_NAME, STRING_NAME,
    SUPPRESSED_ERROR_NAME, SYNTAX_ERROR_NAME, TEMPORAL_NAMESPACE_CONSTRUCTORS, TEMPORAL_NOW_NAME,
    TEMPORAL_NOW_NAMESPACE_MEMBERS, TEMPORAL_ZONED_DATE_TIME_PROTOTYPE_METHODS, TYPE_ERROR_NAME,
    UINT16_ARRAY_NAME, UINT32_ARRAY_NAME, UINT8_ARRAY_NAME, UINT8_CLAMPED_ARRAY_NAME,
    URI_ERROR_NAME,
};
#[cfg(feature = "compiler")]
use scriptw_ir::{
    FunctionTargetKnowledge, PreparedScript, PreparedScriptKind, PreparedScriptOutcome,
    PreparedScriptUnit,
};
#[cfg(feature = "compiler")]
use scriptw_ir::{SuperPropertyMutationIr, SuperPropertyMutationOperationIr};
// `Function` is deliberately absent from this list. The name is bound below to
// `code_sink::Function`, the wrapper that counts real Wasm label depth, and
// every submodule of this crate reaches `Function` through this one binding
// (`use super::*` / `use super::super::*`). That is what lets ~600 `&mut
// Function` signatures and ~77,000 `function.instruction(..)` calls keep their
// exact text while the branch arithmetic underneath them becomes correct.
// See `code_sink.rs`.
#[cfg(feature = "compiler")]
use wasm_encoder::{BlockType, Ieee64, Instruction, MemArg, ValType};

mod abi;
#[cfg(feature = "compiler")]
mod arguments_protocol;
#[cfg(feature = "compiler")]
mod backend_operation_evidence;
#[cfg(feature = "compiler")]
mod bigint;
#[cfg(feature = "compiler")]
mod branch_hints;
#[cfg(feature = "compiler")]
mod builtin_pruning;
#[cfg(feature = "compiler")]
pub use builtin_pruning::WasiBuiltinPruning;
#[cfg(feature = "compiler")]
mod builtins;
#[cfg(feature = "compiler")]
mod call_rows;
#[cfg(feature = "compiler")]
mod code_sink;
#[cfg(feature = "compiler")]
mod cold_functions;
#[cfg(feature = "compiler")]
mod control_flow;
#[cfg(feature = "compiler")]
mod data;
mod embedding_bridge;
#[cfg(feature = "compiler")]
mod emission_sites;
#[cfg(feature = "compiler")]
mod emit;
pub use embedding_bridge::{
    DEFAULT_MAX_SOURCE_CALL_DEPTH, EMBEDDING_ASYNC_CONTEXT, EMBEDDING_BYTES, EMBEDDING_BYTES_READ,
    EMBEDDING_CALL, EMBEDDING_CANCEL, EMBEDDING_CHECKPOINT, EMBEDDING_CHECKPOINT_QUEUE_HEADS,
    EMBEDDING_CLEAR_JS_THROW_SIGNAL, EMBEDDING_EXPORT, EMBEDDING_HTTP_REQUEST,
    EMBEDDING_HTTP_REQUEST_ADMISSION, EMBEDDING_MAX_SOURCE_CALL_DEPTH, EMBEDDING_OWNED_BYTES,
    EMBEDDING_PROMISE, EMBEDDING_READ, EMBEDDING_SET_MAX_SOURCE_CALL_DEPTH, EMBEDDING_STRING,
    MAX_CONFIGURABLE_SOURCE_CALL_DEPTH,
};
mod descriptor_flags;
#[cfg(feature = "compiler")]
mod emitted_function;
#[cfg(feature = "compiler")]
mod environments;
#[cfg(feature = "compiler")]
mod expressions;
#[cfg(feature = "compiler")]
mod function_entry;
#[cfg(feature = "compiler")]
mod function_layout;
#[cfg(feature = "compiler")]
mod functions;
mod gc_types;
mod realm_intrinsic_slot;
pub use gc_types::{
    check_gc_main_completion, snapshot_array_storage_mode, snapshot_descriptor_flags,
    snapshot_function_protocol, snapshot_intrinsic_index, snapshot_symbol_index,
    ArrayIndexedStorageMode, GcHostField, GcHostFieldDefinition, GcHostImport, GcHostLayout,
    GcHostStorage, GcHostValue, GcHostValueStorage, GcSnapshotField, GcSnapshotLayout,
    SNAPSHOT_COMPACT_PROPERTY_LIMIT, SNAPSHOT_ENSURE_PROPERTY_STORAGE_EXPORT,
    SNAPSHOT_ENTRY_REALM_EXPORT, SNAPSHOT_REALMS_EXPORT, SNAPSHOT_RESOLVE_PROPERTY_VALUE_EXPORT,
    SNAPSHOT_SYMBOLS_EXPORT,
};
#[cfg(feature = "compiler")]
mod generator_delegation;
#[cfg(feature = "compiler")]
mod generator_reference;
#[cfg(feature = "compiler")]
mod heap;
#[cfg(feature = "compiler")]
mod intrinsics;
#[cfg(feature = "compiler")]
mod module;
#[cfg(feature = "compiler")]
pub use module::WasmArtifact;
mod emit_error;
pub use emit_error::EmitError;
mod module_entry_completion;
pub use module_entry_completion::{WasmModuleEvaluationStatus, MODULE_EVALUATION_STATUS_EXPORT};
#[cfg(feature = "compiler")]
mod modules;
#[cfg(feature = "compiler")]
mod objects;
#[cfg(feature = "compiler")]
mod operations;
#[cfg(feature = "compiler")]
mod planning;
#[cfg(feature = "compiler")]
mod prepared_script;
mod profile;
pub use profile::{
    AdmittedProfile, CompactStorageLayout, ExecutionProfile, PlaceHolder, ProfileError,
    ProfileMismatch, ProfileMode, ProgramKey, ReadSiteObservation, ReadSpecialisation,
    ReceiverHeader, SiteBody, SiteKind, SiteMap, SiteMapDigest, SiteRef,
    HOT_READ_EXECUTIONS_PER_REQUEST, PROFILE_DUMP_EXPORT, PROFILE_FORMAT_VERSION,
    PROFILE_MEMORY_EXPORT, PROFILE_SITES_SECTION, PROFILE_SITES_SECTION_VERSION,
};
#[cfg(feature = "compiler")]
mod program_hooks;
mod promise_rejection_policy;
mod runtime_abi;
#[cfg(feature = "compiler")]
mod runtime_artifact;
mod runtime_identity;
#[cfg(feature = "compiler")]
mod runtime_private_memory;
mod source_compilation;
pub use runtime_identity::{
    runtime_execution_layout_version, RuntimeArtifactKey, RUNTIME_IMPORT_NAMESPACE,
};
pub use source_compilation::{
    RuntimeSourceCompilationProfile, RUNTIME_SOURCE_COMPILATION_PROFILE_CUSTOM_SECTION,
};

/// Initializes a native source program's P-owned state in its calling Store.
pub const PROGRAM_INITIALIZE_EXPORT: &str = "scriptw.program_init";
/// Selects and allocates the compiled function for the converted request.
pub const RUNTIME_FUNCTION_FACTORY_EXPORT: &str = "scriptw.runtime_function_factory";
/// Standalone one-shot script entry export (rejected by retained embedder APIs).
pub const STANDALONE_MAIN_EXPORT: &str = "scriptw.standalone.main";
#[cfg(feature = "compiler")]
mod wasi;
#[cfg(feature = "compiler")]
pub use wasi::{emit_host_standalone_pruned, emit_wasi, WasiEmitOptions};

/// Program-local execution phase; this never extends the shared runtime layout.
pub const GLOBAL_SCRIPT_PRELUDE_PHASE_EXPORT: &str = "scriptw.global_prelude_phase";

#[cfg(feature = "compiler")]
pub use runtime_artifact::{
    admit_portable_runtime_package, build_runtime_artifact,
    build_runtime_artifact_with_source_compilation_profile, encode_portable_runtime_package,
    runtime_artifact, runtime_artifact_with_cache, runtime_artifact_with_inputs, RuntimeArtifact,
    RuntimeArtifactCache, RuntimeArtifactCacheKey, RuntimeArtifactInputs, RuntimeBuildArtifact,
    ValidatedRuntimeArtifact, NATIVE_REGEXP_LITERAL_FACTORY_EXPORT,
};
#[cfg(feature = "compiler")]
mod runtime_direct_eval;
#[cfg(feature = "compiler")]
mod runtime_function;
#[cfg(feature = "compiler")]
mod runtime_global_script;
#[cfg(feature = "compiler")]
pub use runtime_direct_eval::{
    emit_runtime_direct_eval, emit_runtime_direct_eval_with_validated_runtime,
    RuntimeDirectEvalArtifact,
};
#[cfg(feature = "compiler")]
pub use runtime_function::{
    emit_runtime_function, emit_runtime_function_with_validated_runtime, RuntimeFunctionArtifact,
};
#[cfg(feature = "compiler")]
pub use runtime_global_script::{
    emit_runtime_global_script, emit_runtime_global_script_with_validated_runtime,
    RuntimeGlobalScriptArtifact,
};
#[cfg(feature = "compiler")]
mod runtime_helpers;
#[cfg(feature = "compiler")]
use abi::{COMPLETION_KIND_BREAK, COMPLETION_KIND_CONTINUE, COMPLETION_KIND_RETURN};
use abi::{COMPLETION_KIND_NORMAL, COMPLETION_KIND_THROW};
#[cfg(feature = "compiler")]
use arguments_protocol::*;
#[cfg(feature = "compiler")]
use bigint::BigIntHelperOp;
#[cfg(feature = "compiler")]
use builtins::*;
#[cfg(feature = "compiler")]
use code_sink::{ExitSequence, Function, LabelDepth, LocalDeclarations};
#[cfg(feature = "compiler")]
use data::*;
#[cfg(feature = "compiler")]
pub use emit::emit;
#[cfg(feature = "compiler")]
pub use emit::emit_standalone_with_runtime_inputs;
#[cfg(feature = "compiler")]
pub use emit::emit_with_intl_profile;
#[cfg(feature = "compiler")]
pub use emit::emit_with_promise_rejection_policy;
#[cfg(feature = "compiler")]
pub use emit::emit_with_rooted_snapshot;
#[cfg(feature = "compiler")]
pub use emit::{
    emit_compact_program_with_runtime_inputs, emit_with_intl_profile_and_runtime_cache,
    emit_with_intl_profile_and_runtime_inputs,
};
#[cfg(feature = "compiler")]
pub use emit::{
    emit_with_rooted_snapshot_and_runtime_cache, emit_with_rooted_snapshot_and_runtime_inputs,
};
#[cfg(feature = "compiler")]
pub(crate) use emit::{
    AccessorThrowRouting, BindingStorage, CompletionKind, ControlFrameKind, ControlTarget,
    FunctionBuilder, LabelTargets, LoopTargets, PropagateCallThrow,
};
pub use promise_rejection_policy::PromiseRejectionPolicy;
// `FunctionBodySize` and `FunctionLocalCount` are part of the public face
// because `EmittedFunctionSummary` carries them: a `pub` struct whose fields
// name crate-private types is a `private_interfaces` warning, and flattening
// them back to `u32` at the boundary would give the two figures the same type
// again — which is exactly what this module's newtypes exist to prevent.
#[cfg(feature = "compiler")]
pub(crate) use emitted_function::{
    emit_size_report_requested, write_size_report_file_if_requested, EmittedFunction,
    FunctionBodyBudget, ModuleCode,
};
#[cfg(feature = "compiler")]
pub use emitted_function::{EmittedFunctionSummary, FunctionBodySize, FunctionLocalCount};
#[cfg(feature = "compiler")]
use function_layout::{FunctionIndexLayout, SourceFunctions};
mod foreign;
pub use foreign::{
    foreign_registry_from_module, inspect_linked_program_metadata, FOREIGN_MODULES_CUSTOM_SECTION,
};
#[cfg(feature = "compiler")]
pub(crate) use functions::NonArrayRealmIntrinsicSlot;
#[cfg(feature = "compiler")]
use heap::*;
#[cfg(feature = "compiler")]
use intrinsics::*;
#[cfg(feature = "compiler")]
use module::*;
#[cfg(feature = "compiler")]
use modules::module_unit_guard_count;
#[cfg(feature = "compiler")]
pub(crate) use operations::ToPrimitiveAbruptRoute;
#[cfg(feature = "compiler")]
use planning::*;
#[cfg(feature = "compiler")]
use program_hooks::ProvidedHooks;
pub use runtime_abi::WasmRuntimeValueTag;
use runtime_abi::HOST_IMPORT_MODULE;
#[cfg(feature = "compiler")]
pub(crate) use runtime_helpers::{RuntimeHelperEmission, RuntimeHelperFact, RuntimeHelperId};

#[cfg(feature = "compiler")]
fn read_static_heap_shape_property(shape: &HeapShape, key: &str) -> Option<ObjectShapeProperty> {
    match shape {
        HeapShape::Object(object) => object.properties.get(key).cloned().or_else(|| {
            object
                .prototype
                .as_deref()
                .and_then(|prototype| read_static_heap_shape_property(prototype, key))
        }),
        HeapShape::Array(array) => array.properties.get(key).cloned().or_else(|| {
            array
                .prototype
                .as_deref()
                .and_then(|prototype| read_static_heap_shape_property(prototype, key))
        }),
    }
}

#[cfg(feature = "compiler")]
static EMPTY_BLOCK: LazyLock<BlockIr> = LazyLock::new(|| BlockIr {
    statements: Vec::new(),
    result_kind: ValueKind::Undefined,
    lexical_environment: None,
});

#[cfg(feature = "compiler")]
#[cfg(test)]
mod tests;

#[cfg(feature = "compiler")]
mod native_program_contexts;
#[cfg(feature = "compiler")]
mod native_program_template;
#[cfg(feature = "compiler")]
mod native_size;
#[cfg(feature = "compiler")]
pub use native_size::{optimize_native_program_for_size, NativeSizeOptimizedProgram};
#[cfg(feature = "compiler")]
mod program_imports;
#[cfg(feature = "compiler")]
mod program_literal_operands;
#[cfg(feature = "compiler")]
pub use native_program_template::{
    NativeProgramArrayConstruction, NativeProgramArrayFactory, NativeProgramArrayWidth,
    NativeProgramDataImage, NativeProgramLiteralOperand, NativeProgramPayload,
    NativeProgramPayloadDirectory, NativeProgramTemplate, NativeProgramTemplateError,
    NATIVE_PROGRAM_DATA_MODULE,
};
