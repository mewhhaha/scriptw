//! The Engine's consumed projections of the emitted GC schema.

use super::projection as schema;
use super::projection::{GcLayout, ProjectedField};
#[cfg(feature = "compiler")]
use super::{
    ByteArray, GcLocal, HostResource, HostResourceSchema, I64Local, Nullable, RuntimeSchema,
};
#[cfg(feature = "compiler")]
use crate::module::StaticSignature;
#[cfg(feature = "compiler")]
use crate::Function;
use crate::WasmRuntimeValueTag;
#[cfg(feature = "compiler")]
use wasm_encoder::Instruction;

// Host layout names select a concrete row of the shared GC schema.
macro_rules! host_layouts {
    ($($kind:ident $layout:ident => $owner:ident, $schema:ident;)+) => {
        /// Layouts consumed by the structured completion and native compiler boundaries.
        #[derive(Debug, Clone, Copy, PartialEq, Eq)]
        pub enum GcHostLayout { $($layout,)+ }

        impl GcHostLayout {
            pub(super) const fn from_gc_layout(layout: GcLayout) -> Option<Self> {
                match layout {
                    $(GcLayout::$owner => Some(Self::$layout),)+
                    _ => None,
                }
            }

            pub const fn field_count(self) -> Option<u32> {
                match self { $(Self::$layout => host_layouts!(@count $kind $schema),)+ }
            }

            pub const fn array_mutable(self) -> Option<bool> {
                match self { $(Self::$layout => host_layouts!(@mutable $kind $schema),)+ }
            }

            pub const fn array_element(self) -> Option<GcHostStorage> {
                match self { $(Self::$layout => host_layouts!(@element $kind $schema),)+ }
            }
        }
    };
    (@count struct $schema:ident) => { Some(schema::$schema::FIELD_COUNT) };
    (@count array $schema:ident) => { None };
    (@mutable struct $schema:ident) => { None };
    (@mutable array $schema:ident) => { Some(schema::$schema::ELEMENT.mutable()) };
    (@element struct $schema:ident) => { None };
    (@element array $schema:ident) => { Some(const { schema::$schema::ELEMENT.storage() }) };
}
host_layouts! {
    struct String => StringValue, StringValueSchema;
    struct Latin1String => Latin1String, Latin1StringSchema;
    struct Utf16String => Utf16String, Utf16StringSchema;
    array CodeUnits => CodeUnitArray, CodeUnitArraySchema;
    struct BigInt => BigIntValue, BigIntValueSchema;
    array BigIntLimbs => BigIntLimbArray, BigIntLimbArraySchema;
    array ByteArray => ByteArray, ByteArraySchema;
    array ImmutableByteArray => ImmutableByteArray, ImmutableByteArraySchema;
    array PrivateNameTable => PrivateNameTable, PrivateNameTableSchema;
    struct PrivateEnvironment => PrivateEnvironment, PrivateEnvironmentSchema;
    struct FunctionObject => FunctionObject, FunctionObjectSchema;
    struct DirectEvalExecutionContext => DirectEvalExecutionContext, DirectEvalExecutionContextSchema;
    struct DirectEvalDerivedBindings => DirectEvalDerivedBindings, DirectEvalDerivedBindingsSchema;
    struct BindingCell => BindingCell, BindingCellSchema;
    struct PrivateName => PrivateName, PrivateNameSchema;
    struct StoredValue => StoredValue, StoredValueSchema;
    struct Completion => CompletionRecord, CompletionRecordSchema;
    array ValueArray => ValueArray, ValueArraySchema;
    struct FunctionContext => FunctionContext, FunctionContextSchema;
    struct Environment => Environment, EnvironmentSchema;
    struct ProgramInstance => ProgramInstance, ProgramInstanceSchema;
    struct RealmRecord => RealmRecord, RealmRecordSchema;
    struct ModuleGraph => ModuleGraph, ModuleGraphSchema;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GcHostStorage {
    I32,
    I64,
    PackedU8,
    PackedU16,
    NullableEqRef,
    FunctionReference {
        nullable: bool,
    },
    Reference {
        layout: GcHostLayout,
        nullable: bool,
    },
}

/// Closed field names replace host string lookup and duplicated numeric indices.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GcHostField {
    StringRawKeyHash,
    StringLength,
    StringEntryHint,
    Latin1StringRawKeyHash,
    Latin1StringLength,
    Latin1StringEntryHint,
    Latin1StringBytes,
    Latin1StringOffset,
    Utf16StringRawKeyHash,
    Utf16StringLength,
    Utf16StringEntryHint,
    Utf16StringUnits,
    Utf16StringOffset,
    BigIntNegative,
    BigIntLimbs,
    StoredTag,
    StoredScalar,
    StoredReference,
    CompletionKind,
    CompletionValue,
    CompletionTarget,
    CompletionNext,
    CompletionReturnStage,
    ContextDefiningProgram,
    ContextRealm,
    ContextInstanceElementsInitializer,
    PrivateEnvironmentParent,
    PrivateEnvironmentClassScope,
    PrivateEnvironmentNames,
    PrivateNameDescription,
    DirectEvalClassContext,
    DirectEvalHomeObject,
    DirectEvalDerivedBindings,
    DirectEvalThisSnapshot,
    DirectEvalNewTargetSnapshot,
    DerivedThisCell,
    DerivedThisStatusCell,
    DerivedNewTargetCell,
    DerivedActiveFunctionCell,
    BindingCellValue,
    ContextActiveFunction,
    FunctionObjectContext,
    FunctionObjectDerivedConstructor,
    RealmModules,
    RealmGlobalEnvironment,
    ModuleGraphProgram,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GcHostFieldDefinition {
    layout: GcHostLayout,
    index: u32,
    storage: GcHostStorage,
    mutable: bool,
}
impl GcHostFieldDefinition {
    pub const fn layout(self) -> GcHostLayout {
        self.layout
    }
    pub const fn index(self) -> u32 {
        self.index
    }
    pub const fn storage(self) -> GcHostStorage {
        self.storage
    }
    pub const fn mutable(self) -> bool {
        self.mutable
    }
}

const fn field_definition(field: ProjectedField) -> GcHostFieldDefinition {
    let Some(layout) = GcHostLayout::from_gc_layout(field.owner()) else {
        panic!("GC field owner is outside of the host projection");
    };
    GcHostFieldDefinition {
        layout,
        index: field.ordinal(),
        storage: field.storage(),
        mutable: field.mutable(),
    }
}

impl GcHostField {
    pub const fn definition(self) -> GcHostFieldDefinition {
        match self {
            Self::RealmModules => const { field_definition(schema::RealmRecordSchema::MODULES) },
            Self::RealmGlobalEnvironment => {
                const { field_definition(schema::RealmRecordSchema::GLOBAL_ENVIRONMENT) }
            }
            Self::ModuleGraphProgram => {
                const { field_definition(schema::ModuleGraphSchema::PROGRAM) }
            }
            Self::ContextInstanceElementsInitializer => {
                const { field_definition(schema::FunctionContextSchema::INSTANCE_ELEMENTS_INITIALIZER) }
            }
            Self::StringRawKeyHash => {
                const { field_definition(schema::StringValueSchema::RAW_KEY_HASH) }
            }
            Self::StringLength => {
                const { field_definition(schema::StringValueSchema::LENGTH) }
            }
            Self::StringEntryHint => {
                const { field_definition(schema::StringValueSchema::ENTRY_HINT) }
            }
            Self::Latin1StringRawKeyHash => {
                const { field_definition(schema::Latin1StringSchema::RAW_KEY_HASH) }
            }
            Self::Latin1StringLength => {
                const { field_definition(schema::Latin1StringSchema::LENGTH) }
            }
            Self::Latin1StringEntryHint => {
                const { field_definition(schema::Latin1StringSchema::ENTRY_HINT) }
            }
            Self::Latin1StringBytes => {
                const { field_definition(schema::Latin1StringSchema::BYTES) }
            }
            Self::Latin1StringOffset => {
                const { field_definition(schema::Latin1StringSchema::OFFSET) }
            }
            Self::Utf16StringRawKeyHash => {
                const { field_definition(schema::Utf16StringSchema::RAW_KEY_HASH) }
            }
            Self::Utf16StringLength => {
                const { field_definition(schema::Utf16StringSchema::LENGTH) }
            }
            Self::Utf16StringEntryHint => {
                const { field_definition(schema::Utf16StringSchema::ENTRY_HINT) }
            }
            Self::Utf16StringUnits => {
                const { field_definition(schema::Utf16StringSchema::UNITS) }
            }
            Self::Utf16StringOffset => {
                const { field_definition(schema::Utf16StringSchema::OFFSET) }
            }
            Self::BigIntNegative => const { field_definition(schema::BigIntValueSchema::NEGATIVE) },
            Self::BigIntLimbs => const { field_definition(schema::BigIntValueSchema::LIMBS) },
            Self::StoredTag => const { field_definition(schema::StoredValueSchema::TAG) },
            Self::StoredScalar => const { field_definition(schema::StoredValueSchema::SCALAR) },
            Self::StoredReference => {
                const { field_definition(schema::StoredValueSchema::REFERENCE) }
            }
            Self::CompletionKind => {
                const { field_definition(schema::CompletionRecordSchema::KIND) }
            }
            Self::CompletionValue => {
                const { field_definition(schema::CompletionRecordSchema::VALUE) }
            }
            Self::CompletionTarget => {
                const { field_definition(schema::CompletionRecordSchema::TARGET) }
            }
            Self::CompletionNext => {
                const { field_definition(schema::CompletionRecordSchema::NEXT) }
            }
            Self::CompletionReturnStage => {
                const { field_definition(schema::CompletionRecordSchema::RETURN_STAGE) }
            }
            Self::PrivateEnvironmentParent => {
                const { field_definition(schema::PrivateEnvironmentSchema::PARENT) }
            }
            Self::PrivateEnvironmentClassScope => {
                const { field_definition(schema::PrivateEnvironmentSchema::CLASS_SCOPE) }
            }
            Self::PrivateEnvironmentNames => {
                const { field_definition(schema::PrivateEnvironmentSchema::NAMES) }
            }
            Self::PrivateNameDescription => {
                const { field_definition(schema::PrivateNameSchema::DESCRIPTION) }
            }
            Self::DirectEvalClassContext => {
                const { field_definition(schema::DirectEvalExecutionContextSchema::CLASS_CONTEXT) }
            }
            Self::DirectEvalHomeObject => {
                const { field_definition(schema::DirectEvalExecutionContextSchema::HOME_OBJECT) }
            }
            Self::DirectEvalDerivedBindings => {
                const { field_definition(schema::DirectEvalExecutionContextSchema::DERIVED_BINDINGS) }
            }
            Self::DirectEvalThisSnapshot => {
                const { field_definition(schema::DirectEvalExecutionContextSchema::THIS_SNAPSHOT) }
            }
            Self::DirectEvalNewTargetSnapshot => {
                const { field_definition(schema::DirectEvalExecutionContextSchema::NEW_TARGET_SNAPSHOT) }
            }
            Self::DerivedThisCell => {
                const { field_definition(schema::DirectEvalDerivedBindingsSchema::THIS_CELL) }
            }
            Self::DerivedThisStatusCell => {
                const { field_definition(schema::DirectEvalDerivedBindingsSchema::THIS_STATUS_CELL) }
            }
            Self::DerivedNewTargetCell => {
                const { field_definition(schema::DirectEvalDerivedBindingsSchema::NEW_TARGET_CELL) }
            }
            Self::DerivedActiveFunctionCell => {
                const { field_definition(schema::DirectEvalDerivedBindingsSchema::ACTIVE_FUNCTION_CELL) }
            }
            Self::BindingCellValue => {
                const { field_definition(schema::BindingCellSchema::VALUE) }
            }
            Self::ContextActiveFunction => {
                const { field_definition(schema::FunctionContextSchema::ACTIVE_FUNCTION) }
            }
            Self::FunctionObjectContext => {
                const { field_definition(schema::FunctionObjectSchema::CONTEXT) }
            }
            Self::FunctionObjectDerivedConstructor => {
                const { field_definition(schema::FunctionObjectSchema::DERIVED_CONSTRUCTOR) }
            }
            Self::ContextRealm => const { field_definition(schema::FunctionContextSchema::REALM) },
            Self::ContextDefiningProgram => {
                const { field_definition(schema::FunctionContextSchema::DEFINING_PROGRAM) }
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GcHostValueStorage {
    Scalar,
    String,
    BigInt,
    ReferenceCategory,
}

/// A host value is checked once before the Engine inspects its rooted reference.
/// The reference stays owned by the Store/RootScope, never in this scalar record.
#[derive(Debug)]
pub struct GcHostValue {
    tag: WasmRuntimeValueTag,
    scalar: i64,
    storage: GcHostValueStorage,
}
impl GcHostValue {
    pub fn check(tag: i32, scalar: i64, has_reference: bool) -> Result<Self, &'static str> {
        let tag = WasmRuntimeValueTag::from_tag(tag).ok_or("unknown Wasm value tag")?;
        let storage = match tag {
            WasmRuntimeValueTag::Undefined | WasmRuntimeValueTag::Null => {
                if scalar != 0 {
                    return Err("undefined/null scalar must be zero");
                }
                GcHostValueStorage::Scalar
            }
            WasmRuntimeValueTag::Boolean => {
                if !matches!(scalar, 0 | 1) {
                    return Err("Boolean scalar must be zero or one");
                }
                GcHostValueStorage::Scalar
            }
            WasmRuntimeValueTag::Number => GcHostValueStorage::Scalar,
            WasmRuntimeValueTag::String => GcHostValueStorage::String,
            WasmRuntimeValueTag::BigInt => GcHostValueStorage::BigInt,
            WasmRuntimeValueTag::Symbol
            | WasmRuntimeValueTag::Object
            | WasmRuntimeValueTag::Array
            | WasmRuntimeValueTag::Function
            | WasmRuntimeValueTag::Arguments => GcHostValueStorage::ReferenceCategory,
        };
        match storage {
            GcHostValueStorage::Scalar if has_reference => {
                return Err("scalar value has a GC reference");
            }
            GcHostValueStorage::Scalar => {}
            GcHostValueStorage::String
            | GcHostValueStorage::BigInt
            | GcHostValueStorage::ReferenceCategory => {
                if !has_reference {
                    return Err("reference value has no GC reference");
                }
                if scalar != 0 {
                    return Err("reference value scalar must be zero");
                }
            }
        }
        Ok(Self {
            tag,
            scalar,
            storage,
        })
    }
    pub const fn tag(&self) -> WasmRuntimeValueTag {
        self.tag
    }
    pub const fn scalar(&self) -> i64 {
        self.scalar
    }
    pub const fn storage(&self) -> GcHostValueStorage {
        self.storage
    }
}

/// Main exposes only Normal/Throw and never an unresolved local control target.
pub fn check_gc_main_completion(
    kind: i32,
    target: i32,
) -> Result<scriptw_ir::CompletionKindIr, &'static str> {
    if target != 0 {
        return Err("Main completion has a local control target");
    }
    match i64::from(kind) {
        crate::COMPLETION_KIND_NORMAL => Ok(scriptw_ir::CompletionKindIr::Normal),
        crate::COMPLETION_KIND_THROW => Ok(scriptw_ir::CompletionKindIr::Throw),
        _ => Err("Main completion is neither Normal nor Throw"),
    }
}

/// Native imports carry explicit resource operations or typed GC references.
/// JavaScript references never cross this boundary as scalar handles.
macro_rules! gc_host_imports {
    ($($import:ident => ($name:literal, $signature:ident)),+ $(,)?) => {
        #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
        pub enum GcHostImport { $($import),+ }
        impl GcHostImport {
            pub const ALL: &'static [Self] = &[$(Self::$import),+];
            pub const fn module(self) -> &'static str { crate::HOST_IMPORT_MODULE }
            pub const fn name(self) -> &'static str {
                match self { $(Self::$import => $name),+ }
            }
            #[cfg(feature = "compiler")]
            pub(crate) const fn signature(self) -> StaticSignature {
                match self { $(Self::$import => StaticSignature::$signature),+ }
            }
        }
    };
}
impl GcHostImport {
    /// The source-compiler imports, in their profile slot order. A
    /// NativeHost module imports all of them and a Portable one none
    /// (`RuntimeSourceCompilationProfile::from_module`); the engine selects
    /// its native source compiler by them, and P keeps them even uncalled.
    pub const SOURCE_COMPILERS: [Self; 3] = [
        Self::CompileDynamicFunction,
        Self::CompileGlobalScript,
        Self::CompileDirectEval,
    ];
}
gc_host_imports! {
    CollectGc => ("collect_gc", HostCollectGc),
    ByteArrayAllocate => ("byte_array_allocate", HostByteArrayAllocate),
    SharedBufferAllocate => ("shared_buffer_allocate", HostSharedBufferAllocate),
    SharedBufferSameBacking => ("shared_buffer_same_backing", HostSharedBufferSameBacking),
    SharedBufferBase => ("shared_buffer_base", HostSharedBufferBase),
    SharedBufferLength => ("shared_buffer_length", HostSharedBufferLength),
    SharedBufferMaximum => ("shared_buffer_maximum", HostSharedBufferMaximum),
    SharedBufferGrowable => ("shared_buffer_growable", HostSharedBufferGrowable),
    SharedBufferGrow => ("shared_buffer_grow", HostSharedBufferGrow),
    AgentBroadcastResource => ("agent_broadcast_resource", HostAgentBroadcastResource),
    AgentReceiveResource => ("agent_receive_resource", HostAgentReceiveResource),
    RegisterAsyncWaiter => ("register_async_waiter", HostRegisterAsyncWaiter),
    NotifyAsyncWaiters => ("notify_async_waiters", HostNotifyAsyncWaiters),
    IntlProviderCall => ("intl_provider_call", HostIntlProviderCall),
    SystemTimeZoneSnapshot => ("system_time_zone_snapshot", HostSystemTimeZoneSnapshot),
    SharedBufferWait => ("shared_buffer_wait", HostSharedBufferWait),
    WeakEntryPut => ("weak_entry_put", HostWeakEntryPut),
    WeakMapRegisterTable => ("weak_map_register_table", HostWeakMapRegisterTable),
    WeakEntryHas => ("weak_entry_has", HostWeakEntryHas),
    WeakEntryDelete => ("weak_entry_delete", HostWeakEntryDelete),
    WeakRefAllocate => ("weak_ref_allocate", HostWeakRefAllocate),
    WeakRefDeref => ("weak_ref_deref", HostWeakRefDeref),
    WeakJobFinish => ("weak_job_finish", HostWeakJobFinish),
    FinalizationTrack => ("finalization_track", HostFinalizationTrack),
    FinalizationNextRegistry => ("finalization_next_registry", HostFinalizationNextRegistry),
    FinalizationCellAllocate => ("finalization_cell_allocate", HostFinalizationCellAllocate),
    FinalizationTargetAlive => ("finalization_target_alive", HostFinalizationTargetAlive),
    FinalizationTokenMatches => ("finalization_token_matches", HostFinalizationTokenMatches),
    FinalizationCellRemove => ("finalization_cell_remove", HostFinalizationCellRemove),
    ReportCleanupException => ("report_cleanup_exception", HostReportCleanupException),
    CompileDynamicFunction => ("compile_dynamic_function", HostCompileDynamicFunction),
    CompileGlobalScript => ("compile_global_script", HostCompileGlobalScript),
    CompileDirectEval => ("compile_direct_eval", HostCompileDirectEval),
}
/// Only declaration assigns a function index, together with its closed import
/// role. A native call cannot mistake this token for a JavaScript entry.
#[cfg(feature = "compiler")]
#[derive(Debug, Clone, Copy)]
pub(crate) struct DeclaredGcHostImport {
    import: GcHostImport,
    function_index: u32,
}
#[cfg(feature = "compiler")]
impl DeclaredGcHostImport {
    pub(crate) fn emit_call_instruction(self, function: &mut Function) {
        function.instruction(&Instruction::Call(self.function_index));
    }
    pub(crate) fn broadcast_shared_buffer(
        self,
        resource: &GcLocal<HostResource>,
        id: I64Local,
        bigint: &GcLocal<ByteArray, Nullable>,
        result: I64Local,
        schema: &RuntimeSchema,
        function: &mut Function,
    ) {
        assert_eq!(self.import, GcHostImport::AgentBroadcastResource);
        let _ = schema
            .field(HostResourceSchema::RESOURCE)
            .read(resource, schema, function);
        id.load(function);
        bigint.load(schema, function);
        self.emit_call_instruction(function);
        result.store(function);
    }

    pub(crate) const fn import(self) -> GcHostImport {
        self.import
    }
}

#[cfg(feature = "compiler")]
pub(crate) struct GcHostImports {
    declarations: Vec<DeclaredGcHostImport>,
    source_compilation_profile: crate::RuntimeSourceCompilationProfile,
}
#[cfg(feature = "compiler")]
impl GcHostImports {
    pub(crate) const fn empty() -> Self {
        Self {
            declarations: Vec::new(),
            source_compilation_profile: crate::RuntimeSourceCompilationProfile::Portable,
        }
    }
    pub(crate) fn plan(
        next_function_index: &mut u32,
        shared_memory: bool,
        agents: bool,
        wait_async: bool,
        wait_sync: bool,
        intl_provider: bool,
        system_time_zone: bool,
        weak: bool,
        source_compilation_profile: crate::RuntimeSourceCompilationProfile,
    ) -> Self {
        let mut declarations = Vec::new();
        for import in GcHostImport::ALL {
            let needed = match import {
                GcHostImport::CollectGc | GcHostImport::ByteArrayAllocate
                // Web event callbacks and finalization cleanups share reporting.
                | GcHostImport::ReportCleanupException => true,
                GcHostImport::CompileDynamicFunction
                | GcHostImport::CompileGlobalScript
                | GcHostImport::CompileDirectEval => {
                    source_compilation_profile == crate::RuntimeSourceCompilationProfile::NativeHost
                }
                GcHostImport::SharedBufferAllocate
                | GcHostImport::SharedBufferSameBacking
                | GcHostImport::SharedBufferBase
                | GcHostImport::SharedBufferLength
                | GcHostImport::SharedBufferMaximum
                | GcHostImport::SharedBufferGrowable
                | GcHostImport::SharedBufferGrow
                | GcHostImport::NotifyAsyncWaiters => shared_memory,
                GcHostImport::AgentBroadcastResource | GcHostImport::AgentReceiveResource => agents,
                GcHostImport::RegisterAsyncWaiter => wait_async,
                GcHostImport::SharedBufferWait => wait_sync,
                GcHostImport::IntlProviderCall => intl_provider,
                GcHostImport::SystemTimeZoneSnapshot => system_time_zone,
                GcHostImport::WeakEntryPut
                | GcHostImport::WeakMapRegisterTable
                | GcHostImport::WeakEntryHas
                | GcHostImport::WeakEntryDelete
                | GcHostImport::WeakRefAllocate
                | GcHostImport::WeakRefDeref
                | GcHostImport::WeakJobFinish
                | GcHostImport::FinalizationTrack
                | GcHostImport::FinalizationNextRegistry
                | GcHostImport::FinalizationCellAllocate
                | GcHostImport::FinalizationTargetAlive
                | GcHostImport::FinalizationTokenMatches
                | GcHostImport::FinalizationCellRemove => weak,
            };
            if needed {
                declarations.push(DeclaredGcHostImport {
                    import: *import,
                    function_index: *next_function_index,
                });
                *next_function_index = next_function_index
                    .checked_add(1)
                    .expect("native GC import function-index overflow");
            }
        }
        Self {
            declarations,
            source_compilation_profile,
        }
    }
    pub(crate) const fn source_compilation_profile(
        &self,
    ) -> crate::RuntimeSourceCompilationProfile {
        self.source_compilation_profile
    }
    pub(crate) fn get(&self, import: GcHostImport) -> Option<DeclaredGcHostImport> {
        self.declarations
            .iter()
            .find(|entry| entry.import == import)
            .copied()
    }
    pub(crate) fn imports(&self) -> impl Iterator<Item = GcHostImport> + '_ {
        self.declarations.iter().map(|entry| entry.import)
    }
    pub(crate) fn emit_declarations(&self, imports: &mut wasm_encoder::ImportSection) {
        for entry in &self.declarations {
            imports.import(
                entry.import.module(),
                entry.import.name(),
                wasm_encoder::EntityType::Function(entry.import.signature().type_index()),
            );
        }
    }
}
