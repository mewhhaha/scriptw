//! One declaration authority for fields, arrays, recursive indices and access.
//! Semantic declarations are encoded now; allocation waits for the atomic ABI.

use super::*;
use wasm_encoder::{ArrayType, CompositeInnerType, CompositeType, FieldType, StructType, SubType};

/// The stored value's closed tag determines which strong GC reference is live.
/// This is a reference storage marker, never a linear address or integer root.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum AnyGcRef {}
impl sealed::Sealed for AnyGcRef {}

/// Opaque host resource identity, distinct from the internal GC graph.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ExternalResourceRef {}
impl sealed::Sealed for ExternalResourceRef {}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum I8Value {}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum I16Value {}
impl sealed::Sealed for I8Value {}
impl sealed::Sealed for I16Value {}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum GcStorageGet {
    Unpacked,
    UnsignedPacked,
}

macro_rules! scalar_storage {
    ($value:ty, $($storage:tt)+) => {
        impl<Owner: GcHeapType> GcFieldValue<Owner, NonNullable> for $value {
            const GET_KIND: GcStorageGet = match $($storage)+ {
                StorageType::I8 | StorageType::I16 => GcStorageGet::UnsignedPacked,
                StorageType::Val(_) => GcStorageGet::Unpacked,
            };
            fn storage_type(_: &GcLayoutRegistry) -> StorageType {
                $($storage)+
            }
        }
        scalar_storage!(@marker $value, $($storage)+);
    };
    (@marker $value:ty, StorageType::Val(ValType::I32)) => { impl GcI32Field for $value {} };
    (@marker $value:ty, StorageType::Val(ValType::I64)) => { impl GcI64Field for $value {} };
    (@marker $value:ty, StorageType::Val(ValType::F64)) => { impl GcF64Field for $value {} };
    (@marker $value:ty, StorageType::I8) => { impl GcI32Field for $value {} };
    (@marker $value:ty, StorageType::I16) => { impl GcI32Field for $value {} };
}
scalar_storage!(I32Value, StorageType::Val(ValType::I32));
scalar_storage!(I64Value, StorageType::Val(ValType::I64));
scalar_storage!(F64Value, StorageType::Val(ValType::F64));
scalar_storage!(I8Value, StorageType::I8);
scalar_storage!(I16Value, StorageType::I16);

// Reuse the closed domains already validated by the actual builtin/provider
// producers. Optional scalar domains describe inactive slots, not nullable
// Wasm references. Their value encoding belongs to the atomic value ABI.
impl<T: sealed::Sealed> sealed::Sealed for Option<T> {}
macro_rules! closed_scalar_storage {
    ($($domain:ty),+ $(,)?) => { $(
        impl sealed::Sealed for $domain {}
        scalar_storage!($domain, StorageType::Val(ValType::I32));
        scalar_storage!(Option<$domain>, StorageType::Val(ValType::I32));
    )+ };
}
closed_scalar_storage!(
    ArrayIndexedStorageMode,
    bool,
    crate::builtins::AsyncDisposableStackDisposeCompletionKind,
    scriptw_ir::FunctionProtocolIr,
    scriptw_ir::ClassElementExecutionKind,
    scriptw_ir::ClassHeritageKind,
    scriptw_ir::StandardBuiltinId,
    scriptw_ir::HostBuiltinId,
    scriptw_intl::CollatorUsage,
    scriptw_intl::CollatorSensitivity,
    scriptw_intl::CollatorCaseFirst,
    scriptw_intl::CollatorCollationKind,
    scriptw_intl::ListType,
    scriptw_intl::ListStyle,
    scriptw_intl::DisplayNamesType,
    scriptw_intl::DisplayNamesStyle,
    scriptw_intl::DisplayNamesFallback,
    scriptw_intl::DisplayNamesLanguageDisplay,
    scriptw_intl::RelativeStyle,
    scriptw_intl::RelativeNumeric,
    scriptw_intl::RelativeUnit,
    scriptw_intl::DurationStyle,
    scriptw_intl::DurationUnitStyle,
    scriptw_intl::DurationDisplay,
    scriptw_intl::DurationFractionalDigits,
    scriptw_intl::SegmenterGranularity,
    scriptw_intl::PluralType,
    scriptw_intl::NumberPrecisionKind,
    scriptw_intl::NumberNumericKind,
    scriptw_intl::number_format::options::LocaleMatcher,
    scriptw_intl::number_format::options::RoundingPriority,
    scriptw_intl::number_format::options::StyleOption,
    scriptw_intl::number_format::options::CurrencyDisplay,
    scriptw_intl::number_format::options::CurrencySign,
    scriptw_intl::number_format::options::UnitDisplay,
    scriptw_intl::number_format::options::NotationOption,
    scriptw_intl::number_format::options::CompactDisplay,
    scriptw_intl::number_format::options::Grouping,
    scriptw_intl::number_format::options::SignDisplay,
    scriptw_intl::number_format::options::RoundingMode,
    scriptw_intl::number_format::options::TrailingZeroDisplay,
    scriptw_intl::number_format::options::IntegerDigitCount,
    scriptw_intl::number_format::options::FractionDigitCount,
    scriptw_intl::number_format::options::SignificantDigitCount,
    scriptw_intl::DateTimeCalendar,
    scriptw_intl::DateTimeHourCyclePreference,
    scriptw_intl::DateTimeLocaleMatcher,
    scriptw_intl::DateTimeFormatMatcher,
    scriptw_intl::DateTimeRequired,
    scriptw_intl::DateTimeDefaults,
    scriptw_intl::DateTimeValueKind,
    scriptw_intl::DateTimePartKind,
    scriptw_intl::DateTimeRangeSource,
    scriptw_intl::DateTimeHourCycle,
    scriptw_intl::DateTimeNumericWidth,
    scriptw_intl::DateTimeTextWidth,
    scriptw_intl::DateTimeMonthWidth,
    scriptw_intl::DateTimeFractionalDigits,
    scriptw_intl::DateTimeStyle,
    scriptw_intl::TimeZoneNameStyle,
    scriptw_intl::TimeZoneKind,
    crate::module::TypedArrayElementKind,
    crate::heap::GeneratorState,
    crate::heap::GeneratorResumeKind,
    crate::heap::AsyncGeneratorExecutionState,
    crate::heap::AsyncGeneratorBodyStatus,
    crate::heap::AsyncGeneratorResumeKind,
    crate::heap::AsyncGeneratorRequestCompletionKind,
    crate::heap::PromiseState,
    crate::heap::PromiseReactionType,
    crate::heap::PromiseReactionCallbackKind,
    crate::heap::TemporalInitializationState,
    crate::heap::IntlInitializationState,
    crate::heap::BinaryDataInitializationState,
    crate::heap::BinaryDataConstructor,
    crate::heap::ErrorInitializationState,
    crate::heap::DateInitializationState,
    crate::heap::RegExpInitializationState,
    crate::heap::ErrorIntrinsicConstructor,
    crate::heap::DemandGlobalRecipe,
    crate::heap::DisposableStackState,
    crate::heap::AsyncDisposableStackState,
    crate::heap::DisposableStackEntryKind,
    crate::heap::AsyncDisposableStackEntryKind,
    crate::heap::PromiseJobKind,
    crate::heap::ActivationAsyncDisposeCapabilityState,
    crate::heap::ActivationAsyncDisposeEntryKind,
    crate::emit::CompletionKind,
    crate::heap::ModuleEvaluationState,
    crate::heap::ModuleEvaluationCompletion,
    crate::heap::ModuleBodyState,
    crate::heap::ModuleActivationKind,
    crate::heap::ModuleRequestPhase,
    crate::heap::AsyncModuleEntryMode,
    crate::builtins::JsonParseFrameState,
    crate::builtins::JsonReviverFrameState,
    crate::builtins::JsonReviverPropertyRole,
    scriptw_intl::number_format::options::RoundingIncrement,
    scriptw_intl::PluralCategorySet,
);
impl sealed::Sealed for crate::heap::DescriptorWord {}
scalar_storage!(crate::heap::DescriptorWord, StorageType::Val(ValType::I32));
impl sealed::Sealed for scriptw_intl::DateTimeFormatAvailability {}
scalar_storage!(
    scriptw_intl::DateTimeFormatAvailability,
    StorageType::Val(ValType::I64)
);

// Closed target state domains whose current emitter definitions are private
// to builtin bodies. These are storage contracts, not copied wire offsets.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum MapIterationKind {
    Key,
    Value,
    KeyAndValue,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SetIterationKind {
    Value,
    KeyAndValue,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ArrayIterationKind {
    Key,
    Value,
    KeyAndValue,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PrivateElementKind {
    Brand,
    Field,
    Method,
    Accessor,
}
/// The complete virtual wrapper-method family consumed by for-await and
/// async yield-star. Its methods return the actual intrinsic Promise.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum AsyncFromSyncIteratorMethod {
    Next,
    Return,
    Throw,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum AwaitCompletionKind {
    Normal,
    Throw,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum AsyncGeneratorReturnStage {
    Unawaited,
    Awaited,
}
/// Method result currently awaited by an async yield-star/transparent loop.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum GeneratorDelegatePending {
    Normal,
    Return,
    Throw,
    MissingThrowClose,
    ReturnValue,
    YieldValue,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum BufferOwnerKind {
    ArrayBuffer,
    SharedArrayBuffer,
}
closed_scalar_storage!(
    MapIterationKind,
    SetIterationKind,
    ArrayIterationKind,
    PrivateElementKind,
    scriptw_ir::LanguageFeaturePolicy,
    AwaitCompletionKind,
    AsyncGeneratorReturnStage,
    GeneratorDelegatePending,
    BufferOwnerKind
);

/// Validated chunk/window modes remain closed in every persisted helper.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum IteratorBufferMode {
    Chunks,
    WindowsOnlyFull,
    WindowsAllowPartial,
}

/// Validated Iterator.zip/zipKeyed options become this closed state domain.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum IteratorZipMode {
    Shortest,
    Longest,
    Strict,
}
/// Call/construct capability survives Proxy revocation independently of target.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ProxyCallCapability {
    ObjectOnly,
    CallOnly,
    CallAndConstruct,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ExecutableCodeKind {
    JavaScript,
    StandardBuiltin,
    HostBuiltin,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum BuiltinClosureCaptureKind {
    ReadableStreamController,
    IntlCollator,
    IntlNumberFormat,
    IntlDateTimeFormat,
    PromiseResolving,
    PromiseCapabilityExecutor,
    PromiseElement,
    PromiseKeyedElement,
    PromiseFinally,
    PromiseFinallyValue,
    ArrayFromAsync,
    ProxyRevocation,
    AsyncDisposableStackDisposal,
    AsyncDisposableStackSyncDispose,
    RegExpLegacyAccessor,
    ShadowRealmWrappedFunction,
    ShadowRealmImport,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RegExpLegacySlot {
    Input,
    LastMatch,
    LastParen,
    LeftContext,
    RightContext,
    Paren1,
    Paren2,
    Paren3,
    Paren4,
    Paren5,
    Paren6,
    Paren7,
    Paren8,
    Paren9,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ArrayFromAsyncStage {
    InputValue,
    MappedValue,
    AsyncIteratorResult,
    AsyncCloseResult,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ArrayFromAsyncSourceMode {
    ArrayLike,
    AsyncIterator,
    SyncIterator,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum HostResourceKind {
    SharedBuffer,
    WeakRef,
    FinalizationCell,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ReadableStreamState {
    Readable,
    Closed,
    Errored,
}
closed_scalar_storage!(
    ReadableStreamState,
    HostResourceKind,
    IteratorZipMode,
    IteratorBufferMode,
    ProxyCallCapability,
    ExecutableCodeKind,
    BuiltinClosureCaptureKind,
    RegExpLegacySlot,
    ArrayFromAsyncStage,
    ArrayFromAsyncSourceMode
);

macro_rules! abstract_reference_storage {
    ($value:ty, $reference:expr) => {
        impl<Owner: GcHeapType, N: GcFieldNullability> GcFieldValue<Owner, N> for $value {
            const GET_KIND: GcStorageGet = GcStorageGet::Unpacked;
            fn storage_type(_: &GcLayoutRegistry) -> StorageType {
                StorageType::Val(ValType::Ref(($reference).nullable(N::NULLABLE)))
            }
        }
    };
}
abstract_reference_storage!(AnyGcRef, RefType::EQREF);
abstract_reference_storage!(ExternalResourceRef, RefType::EXTERNREF);

impl<Owner: GcHeapType, Target: GcHeapType, N: GcFieldNullability> GcFieldValue<Owner, N>
    for GcRef<Target>
{
    const GET_KIND: GcStorageGet = GcStorageGet::Unpacked;
    fn storage_type(layouts: &GcLayoutRegistry) -> StorageType {
        StorageType::Val(ValType::Ref(RefType {
            nullable: N::NULLABLE,
            heap_type: HeapType::Concrete(layouts.index::<Target>().raw()),
        }))
    }
}

/// Struct and array owners are disjoint: an array cannot name a struct field.
pub(crate) trait GcStructHeapType: GcHeapType + sealed::Struct {
    #[cfg(test)]
    const FIELD_COUNT: u32;
}
pub(crate) trait GcArrayHeapType: GcHeapType + sealed::Array {
    type Element: GcFieldValue<Self, Self::Nullability>;
    type Mutability: GcFieldMutability;
    type Nullability: GcFieldNullability;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct GcStructType<Owner: GcStructHeapType> {
    type_index: GcTypeIndex<Owner>,
}

impl<Owner: GcStructHeapType> GcStructType<Owner> {
    const fn new(type_index: GcTypeIndex<Owner>) -> Self {
        Self { type_index }
    }
    pub(super) const fn type_index(self) -> GcTypeIndex<Owner> {
        self.type_index
    }

    pub(super) fn emit_new(self, function: &mut Function) {
        function.instruction(&Instruction::StructNew(self.type_index.raw()));
    }

    pub(crate) fn field<V, M, N>(
        self,
        field: GcField<Owner, V, M, N>,
    ) -> GcFieldAccessor<Owner, V, M, N>
    where
        V: GcFieldValue<Owner, N>,
        M: GcFieldMutability,
        N: GcFieldNullability,
    {
        GcFieldAccessor {
            owner: self.type_index,
            field,
        }
    }
}

impl GcStructType<LegacyActivationFrame> {
    pub(super) fn emit_new_empty_frame(self, function: &mut Function) {
        function.instruction(&Instruction::StructNewDefault(self.type_index.raw()));
    }
}

/// Declaration-generated field identity bound to its registered owner.
pub(crate) struct GcFieldAccessor<Owner, V, M, N>
where
    Owner: GcStructHeapType,
    V: GcFieldValue<Owner, N>,
    M: GcFieldMutability,
    N: GcFieldNullability,
{
    owner: GcTypeIndex<Owner>,
    field: GcField<Owner, V, M, N>,
}

impl<Owner, V, M, N> GcFieldAccessor<Owner, V, M, N>
where
    Owner: GcStructHeapType,
    V: GcFieldValue<Owner, N>,
    M: GcFieldMutability,
    N: GcFieldNullability,
{
    pub(super) fn emit_get(&self, function: &mut Function) {
        let instruction = match V::GET_KIND {
            GcStorageGet::Unpacked => Instruction::StructGet {
                struct_type_index: self.owner.raw(),
                field_index: self.field.ordinal().raw(),
            },
            GcStorageGet::UnsignedPacked => Instruction::StructGetU {
                struct_type_index: self.owner.raw(),
                field_index: self.field.ordinal().raw(),
            },
        };
        function.instruction(&instruction);
    }
}

impl<Owner, V, N> GcFieldAccessor<Owner, V, Mutable, N>
where
    Owner: GcStructHeapType,
    V: GcFieldValue<Owner, N>,
    N: GcFieldNullability,
{
    pub(super) fn emit_set(&self, function: &mut Function) {
        function.instruction(&Instruction::StructSet {
            struct_type_index: self.owner.raw(),
            field_index: self.field.ordinal().raw(),
        });
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct GcArrayType<Owner, V, M, N>
where
    Owner: GcArrayHeapType,
    V: GcFieldValue<Owner, N>,
    M: GcFieldMutability,
    N: GcFieldNullability,
{
    type_index: GcTypeIndex<Owner>,
    element: PhantomData<fn() -> (V, M, N)>,
}

impl<Owner, V, M, N> GcArrayType<Owner, V, M, N>
where
    Owner: GcArrayHeapType,
    V: GcFieldValue<Owner, N>,
    M: GcFieldMutability,
    N: GcFieldNullability,
{
    const fn new(type_index: GcTypeIndex<Owner>) -> Self {
        Self {
            type_index,
            element: PhantomData,
        }
    }

    pub(super) const fn type_index(&self) -> GcTypeIndex<Owner> {
        self.type_index
    }

    pub(super) fn emit_get(&self, function: &mut Function) {
        match V::GET_KIND {
            GcStorageGet::UnsignedPacked => {
                function.instruction(&Instruction::ArrayGetU(self.type_index.raw()));
            }
            GcStorageGet::Unpacked => {
                function.instruction(&Instruction::ArrayGet(self.type_index.raw()));
            }
        }
    }
}

impl<Owner, V, N> GcArrayType<Owner, V, Mutable, N>
where
    Owner: GcArrayHeapType,
    V: GcFieldValue<Owner, N>,
    N: GcFieldNullability,
{
    pub(super) fn emit_set(&self, function: &mut Function) {
        function.instruction(&Instruction::ArraySet(self.type_index.raw()));
    }
}

/// Concrete function references retain the registry that owns their signature.
/// Program hooks reuse their helper row; they do not copy it into StaticSignature.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum GcFunctionSignature {
    Entry(crate::module::StaticSignature),
    Scalar(crate::module::StaticSignature),
    ProgramHook(crate::runtime_helpers::ProgramHook),
    ContextHook(crate::runtime_helpers::RuntimeHelperId),
}
impl GcFunctionSignature {
    pub(crate) const fn type_index(self) -> u32 {
        match self {
            Self::Entry(signature) | Self::Scalar(signature) => signature.type_index(),
            Self::ProgramHook(hook) => hook.helper().type_index(),
            Self::ContextHook(helper) => helper.type_index(),
        }
    }
}
pub(crate) trait GcFunctionRole: sealed::Sealed + 'static {
    const SIGNATURE: GcFunctionSignature;
}
/// JavaScript/native callable entry roles (both ordinary single-word EqRef-ABI
/// and resumable 5-lane Completion-ABI). Hook roles retain their own result shapes.
pub(crate) trait GcEntryFunctionRole: GcFunctionRole {}
/// Ordinary JS/native callable roles returning single-word `EQREF_TYPES` (throwing `$t0`).
pub(crate) trait GcEqEntryRole: GcEntryFunctionRole {}
/// Resumable JS callable roles returning 5-lane `COMPLETION_TYPES`.
pub(crate) trait GcCompletionEntryRole: GcEntryFunctionRole {}
macro_rules! callable_roles {
    ($abi_trait:ident: $($role:ident => $signature:ident),+ $(,)?) => { $(
        pub(crate) enum $role {}
        impl sealed::Sealed for $role {}
        impl GcFunctionRole for $role { const SIGNATURE: GcFunctionSignature = GcFunctionSignature::Entry(crate::module::StaticSignature::$signature); }
        impl GcEntryFunctionRole for $role {}
        impl $abi_trait for $role {}
    )+ };
}
callable_roles!(GcEqEntryRole:
    OrdinaryCallable => JavaScriptFunction,
    LocalArgumentsCallable => LocalArgumentsFunction,
    CountedNarrowCallable => CountedNarrowFunction,
    WideLocalArgumentsCallable => WideLocalArgumentsFunction,
    ExtendedLocalArgumentsCallable => ExtendedLocalArgumentsFunction
);
callable_roles!(GcCompletionEntryRole:
    GeneratorCallable => GeneratorFunction,
    AsyncCallable => AsyncFunction,
    AsyncGeneratorCallable => AsyncGeneratorFunction
);

/// A scalar attempt has no Completion ABI and cannot pass through call_entry.
pub(crate) enum BinaryNumericCallback {}
impl BinaryNumericCallback {
    /// Source-depth admitted, with a proved first-parameter minus second-parameter body.
    pub(crate) const SUBTRACTION_ADMITTED: i32 = 2;
}
impl sealed::Sealed for BinaryNumericCallback {}
impl GcFunctionRole for BinaryNumericCallback {
    const SIGNATURE: GcFunctionSignature =
        GcFunctionSignature::Scalar(crate::module::StaticSignature::BinaryNumericCallback);
}

/// Only the six closed hook roles can select one ProgramInstance hook field.
pub(crate) trait GcProgramHookRole: GcFunctionRole + Sized {
    const HOOK: crate::runtime_helpers::ProgramHook;
    fn field() -> GcField<ProgramInstance, GcFunctionRef<Self>, Immutable, Nullable>;
}
macro_rules! program_hook_roles {
    ($($role:ident => $hook:ident, $field:ident);+ $(;)?) => { $(
        pub(crate) enum $role {}
        impl sealed::Sealed for $role {}
        impl GcFunctionRole for $role {
            const SIGNATURE: GcFunctionSignature = GcFunctionSignature::ProgramHook(crate::runtime_helpers::ProgramHook::$hook);
        }
        impl GcProgramHookRole for $role {
            const HOOK: crate::runtime_helpers::ProgramHook = crate::runtime_helpers::ProgramHook::$hook;
            fn field() -> GcField<ProgramInstance, GcFunctionRef<Self>, Immutable, Nullable> {
                ProgramInstanceSchema::$field
            }
        }
    )+ };
}
program_hook_roles! {
    PreparedDynamicFunctionHook => PreparedDynamicFunction, PREPARED_DYNAMIC_FUNCTION;
    PreparedScriptHook => PreparedScript, PREPARED_SCRIPT;
    RealmModuleImportHook => RealmModuleImport, REALM_MODULE_IMPORT;
    ModuleBodyReactionHook => ModuleBodyReaction, MODULE_BODY_REACTION;
    RegExpProgramCandidateHook => RegExpProgramCandidate, REGEXP_PROGRAM_CANDIDATE;
    ProgramLiteralResolveHook => ProgramLiteralResolve, LITERAL_RESOLVE;
}
/// A constructor retains this P-owned initializer independently of its caller.
pub(crate) enum InitializeInstanceElementsHook {}
impl sealed::Sealed for InitializeInstanceElementsHook {}
impl GcFunctionRole for InitializeInstanceElementsHook {
    const SIGNATURE: GcFunctionSignature = GcFunctionSignature::ContextHook(
        crate::runtime_helpers::RuntimeHelperId::InitializeInstanceElements,
    );
}
pub(crate) struct GcFunctionRef<R: GcFunctionRole>(PhantomData<fn() -> R>);
impl<R: GcFunctionRole> sealed::Sealed for GcFunctionRef<R> {}
impl<O: GcHeapType, R: GcFunctionRole, N: GcFieldNullability> GcFieldValue<O, N>
    for GcFunctionRef<R>
{
    const GET_KIND: GcStorageGet = GcStorageGet::Unpacked;
    fn storage_type(_: &GcLayoutRegistry) -> StorageType {
        StorageType::Val(ValType::Ref(RefType {
            nullable: N::NULLABLE,
            heap_type: HeapType::Concrete(R::SIGNATURE.type_index()),
        }))
    }
}

/// A row generates the marker, registered schema, field ordinals and encoder.
/// No layout or field can be added without its complete storage contract.
fn object_header_field<T: GcHeapType>(
    field: GcField<T, GcRef<OrdinaryObject>, Immutable, NonNullable>,
) -> GcFieldOrdinal {
    field.ordinal()
}

// Every object projection must have the actual-object supertype at compile time.
fn require_javascript_object_subtype<T: GcSubtype<JavaScriptObject>>() {}

macro_rules! gc_layout_registry {
    ($($kind:ident $owner:ident $(: $parent:ident)? => $schema:ident {
        $($field:ident: $value:ty, $mutability:ident, $nullability:ty;)*
    })+) => {
        impl GcLayout {
            pub(crate) const ALL: &'static [Self] = &[$(Self::$owner),+];
            pub(super) fn object_projection(self) -> Option<ObjectHeaderProjection> {
                match self { $(Self::$owner => gc_layout_registry!(@object_projection $kind $owner; $($field:$value,$mutability,$nullability;)*)),+ }
            }
            pub(crate) fn javascript_tag(self) -> Option<crate::WasmRuntimeValueTag> {
                match self { $(Self::$owner => gc_layout_registry!(@value_tag $kind $owner; $($field:$value,$mutability,$nullability;)*)),+ }
            }
            /// Open layouts are the declared sums. Their schemas have no
            /// allocating constructor, so every instance has a sealed layout.
            const fn is_final(self) -> bool {
                !matches!(self, Self::ObjectPropertyStorage | Self::PropertyValue | Self::JavaScriptObject | Self::PendingJob | Self::StringValue)
            }
            const fn parent(self) -> Option<Self> {
                match self { $(Self::$owner => gc_layout_registry!(@parent $($parent)?)),+ }
            }
            pub(super) fn definition(self, layouts: &GcLayoutRegistry) -> SubType {
                let inner = match self {
                    $(Self::$owner => gc_layout_registry!(@definition $kind $owner
                        layouts; $($field: $value, $mutability, $nullability;)*)),+
                };
                let is_final = self.is_final();
                let supertype_idx = self.parent().map(|parent| layouts.layout_index(parent));
                SubType { is_final, supertype_idx,
                    composite_type: CompositeType { inner, shared: false,
                        descriptor: None, describes: None } }
            }
        }
        $(
            #[derive(Debug, Clone, Copy, PartialEq, Eq)]
            pub(crate) enum $owner {}
            impl sealed::Sealed for $owner {}
            impl GcHeapType for $owner { const LAYOUT: GcLayout = GcLayout::$owner; }
            gc_layout_registry!(@subtype $owner; $($parent)?);
            gc_layout_registry!(@schema $kind $owner $schema;
                $($field: $value, $mutability, $nullability;)*);
            gc_layout_registry!(@javascript_reference $kind $owner; $($field:$value,$mutability,$nullability;)*);
            gc_layout_registry!(@object_subtype_proof $kind $owner; $($field:$value,$mutability,$nullability;)*);
        )+
    };
    (@parent) => { None };
    (@parent $parent:ident) => { Some(GcLayout::$parent) };
    (@subtype $owner:ident;) => {};
    (@subtype $owner:ident; $parent:ident) => {
        impl sealed::Subtype<$parent> for $owner {}
        impl GcSubtype<$parent> for $owner {}
    };
    (@object_subtype_proof struct OrdinaryObject; $($fields:tt)+) => {
        const _: fn() = require_javascript_object_subtype::<OrdinaryObject>;
    };
    (@object_subtype_proof struct $owner:ident; OBJECT:$value:ty,$mutable:ident,$null:ty; $($rest:tt)*) => {
        const _: fn() = require_javascript_object_subtype::<$owner>;
    };
    (@object_subtype_proof $kind:ident $owner:ident; $($fields:tt)*) => {};
    (@object_projection struct OrdinaryObject; $($fields:tt)+) => { Some(ObjectHeaderProjection::Own) };
    (@object_projection struct $owner:ident; OBJECT:$value:ty,$mutable:ident,$null:ty; $($rest:tt)*) => {
        Some(ObjectHeaderProjection::Field(object_header_field(GcStructType::<$owner>::OBJECT)))
    };
    (@object_projection $kind:ident $owner:ident; $($fields:tt)*) => { None };
    (@value_tag struct StringValue; $($fields:tt)+) => { Some(crate::WasmRuntimeValueTag::String) };
    (@value_tag struct Latin1String; $($fields:tt)+) => { Some(crate::WasmRuntimeValueTag::String) };
    (@value_tag struct Utf16String; $($fields:tt)+) => { Some(crate::WasmRuntimeValueTag::String) };
    (@value_tag struct BigIntValue; $($fields:tt)+) => { Some(crate::WasmRuntimeValueTag::BigInt) };
    (@value_tag struct SymbolValue; $($fields:tt)+) => { Some(crate::WasmRuntimeValueTag::Symbol) };
    (@value_tag struct OrdinaryObject; $($fields:tt)+) => { Some(crate::WasmRuntimeValueTag::Object) };
    (@value_tag struct ArrayObject; $($fields:tt)+) => { Some(crate::WasmRuntimeValueTag::Array) };
    (@value_tag struct FunctionObject; $($fields:tt)+) => { Some(crate::WasmRuntimeValueTag::Function) };
    (@value_tag struct BoundFunction; $($fields:tt)+) => { Some(crate::WasmRuntimeValueTag::Function) };
    (@value_tag struct ArgumentsObject; $($fields:tt)+) => { Some(crate::WasmRuntimeValueTag::Arguments) };
    (@value_tag struct $owner:ident; OBJECT:$value:ty,$mutable:ident,$null:ty; $($rest:tt)*) => { Some(crate::WasmRuntimeValueTag::Object) };
    (@value_tag $kind:ident $owner:ident; $($fields:tt)*) => { None };
    (@javascript_reference struct StringValue; $($fields:tt)+) => { impl JavaScriptReference for StringValue { const TAG: crate::WasmRuntimeValueTag = crate::WasmRuntimeValueTag::String; } };
    (@javascript_reference struct Latin1String; $($fields:tt)+) => { impl JavaScriptReference for Latin1String { const TAG: crate::WasmRuntimeValueTag = crate::WasmRuntimeValueTag::String; } };
    (@javascript_reference struct Utf16String; $($fields:tt)+) => { impl JavaScriptReference for Utf16String { const TAG: crate::WasmRuntimeValueTag = crate::WasmRuntimeValueTag::String; } };
    (@javascript_reference struct BigIntValue; $($fields:tt)+) => { impl JavaScriptReference for BigIntValue { const TAG: crate::WasmRuntimeValueTag = crate::WasmRuntimeValueTag::BigInt; } };
    (@javascript_reference struct SymbolValue; $($fields:tt)+) => { impl JavaScriptReference for SymbolValue { const TAG: crate::WasmRuntimeValueTag = crate::WasmRuntimeValueTag::Symbol; } };
    (@javascript_reference struct OrdinaryObject; $($fields:tt)+) => { impl JavaScriptReference for OrdinaryObject { const TAG: crate::WasmRuntimeValueTag = crate::WasmRuntimeValueTag::Object; } };
    (@javascript_reference struct ArrayObject; $($fields:tt)+) => { impl JavaScriptReference for ArrayObject { const TAG: crate::WasmRuntimeValueTag = crate::WasmRuntimeValueTag::Array; } };
    (@javascript_reference struct FunctionObject; $($fields:tt)+) => { impl JavaScriptReference for FunctionObject { const TAG: crate::WasmRuntimeValueTag = crate::WasmRuntimeValueTag::Function; } };
    (@javascript_reference struct BoundFunction; $($fields:tt)+) => { impl JavaScriptReference for BoundFunction { const TAG: crate::WasmRuntimeValueTag = crate::WasmRuntimeValueTag::Function; } };
    (@javascript_reference struct ArgumentsObject; $($fields:tt)+) => { impl JavaScriptReference for ArgumentsObject { const TAG: crate::WasmRuntimeValueTag = crate::WasmRuntimeValueTag::Arguments; } };
    (@javascript_reference struct $owner:ident; OBJECT:$value:ty,$mutable:ident,$null:ty; $($rest:tt)*) => { impl JavaScriptReference for $owner { const TAG: crate::WasmRuntimeValueTag = crate::WasmRuntimeValueTag::Object; } };
    (@javascript_reference $kind:ident $owner:ident; $($fields:tt)*) => {};
    (@schema struct ObjectPropertyStorage ObjectPropertyStorageSchema;) => {
        impl sealed::Struct for ObjectPropertyStorage {}
        impl GcStructHeapType for ObjectPropertyStorage { #[cfg(test)] const FIELD_COUNT: u32 = 0; }
        // The non-final base is fieldless and has no allocating constructor.
        pub(crate) type ObjectPropertyStorageSchema = GcStructType<ObjectPropertyStorage>;
    };
    (@schema struct JavaScriptObject JavaScriptObjectSchema;) => {
        impl sealed::Struct for JavaScriptObject {}
        impl GcStructHeapType for JavaScriptObject { #[cfg(test)] const FIELD_COUNT: u32 = 0; }
        // The object sum cannot allocate an object without its actual payload.
        pub(crate) type JavaScriptObjectSchema = GcStructType<JavaScriptObject>;
    };
    (@schema struct PropertyValue PropertyValueSchema;) => {
        impl sealed::Struct for PropertyValue {}
        impl GcStructHeapType for PropertyValue { #[cfg(test)] const FIELD_COUNT: u32 = 0; }
        // The fieldless sum has no allocating constructor.
        pub(crate) type PropertyValueSchema = GcStructType<PropertyValue>;
    };
    (@schema struct PendingJob PendingJobSchema; $($fields:tt)+) => {
        impl sealed::Struct for PendingJob {}
        impl GcStructHeapType for PendingJob {
            #[cfg(test)]
            const FIELD_COUNT: u32 = gc_layout_registry!(@field_count $($fields)+);
        }
        pub(crate) type PendingJobSchema = GcStructType<PendingJob>;
        impl GcStructType<PendingJob> {
            gc_layout_registry!(@fields PendingJob 0; $($fields)+);
        }
    };
    (@schema struct StringValue StringValueSchema; $($fields:tt)+) => {
        impl sealed::Struct for StringValue {}
        impl GcStructHeapType for StringValue {
            #[cfg(test)]
            const FIELD_COUNT: u32 = gc_layout_registry!(@field_count $($fields)+);
        }
        // Non-final string sum: only sealed Latin1String and Utf16String construct.
        pub(crate) type StringValueSchema = GcStructType<StringValue>;
        impl GcStructType<StringValue> {
            gc_layout_registry!(@fields StringValue 0; $($fields)+);
        }
    };
    (@schema struct $owner:ident $schema:ident; $($fields:tt)+) => {
        impl sealed::Struct for $owner {}
        impl GcStructHeapType for $owner {
            #[cfg(test)]
            const FIELD_COUNT: u32 = gc_layout_registry!(@field_count $($fields)+);
        }
        pub(crate) type $schema = GcStructType<$owner>;
        impl GcStructType<$owner> {
            gc_layout_registry!(@fields $owner 0; $($fields)+);
            gc_layout_registry!(@construct $owner; $($fields)+);
        }
    };
    (@schema array $owner:ident $schema:ident;
        $field:ident: $value:ty, $mutability:ident, $nullability:ty;) => {
        impl sealed::Array for $owner {}
        impl GcArrayHeapType for $owner {
            type Element = $value;
            type Mutability = $mutability;
            type Nullability = $nullability;
        }
        pub(crate) type $schema = GcArrayType<$owner, $value, $mutability, $nullability>;
        gc_layout_registry!(@writable_array $owner, $mutability);
    };
    (@writable_array CodeUnitArray, $mutability:ident) => {};
    (@writable_array BigIntLimbArray, $mutability:ident) => {};
    (@writable_array PropertyKeyTable, $mutability:ident) => {};
    (@writable_array ArrayIndexKeyTable, $mutability:ident) => {};
    (@writable_array IteratorConcatEntries, $mutability:ident) => {};
    (@writable_array IteratorZipEntries, $mutability:ident) => {};
    (@writable_array SegmentBoundaryTable, $mutability:ident) => {};
    (@writable_array ImmutableByteArray, $mutability:ident) => {};
    (@writable_array CompactShapeKeys, $mutability:ident) => {};
    (@writable_array $owner:ident, Mutable) => {
        impl sealed::WritableArray for $owner {}
        impl GcWritableArray for $owner {}
    };
    (@writable_array $owner:ident, Immutable) => {};
    (@construct CompactDataShape; $($field:ident: $value:ty, $mutability:ident, $nullability:ty;)+) => {
        #[allow(non_snake_case)]
        pub(crate) fn construct_with_key_cache(self, fields: ($(GcOperand<'_, $value, $nullability>,)+), function: &mut Function) -> GcStackReference<CompactDataShape> {
            let ($($field,)+) = fields;
            $($field.emit(function);)+
            self.emit_new(function);
            self.construction_result()
        }
        // Intrinsic shapes start with no JSON key cache. Derive their constructor
        // operands from the same layout row, excluding only the trailing cache.
        gc_layout_registry!(@compact_shape_constructor []; $($field: $value, $mutability, $nullability;)+);
    };
    (@compact_shape_constructor [$($field:ident: $value:ty, $mutability:ident, $nullability:ty;)*];
        JSON_KEY_CACHE: $cache:ty, Mutable, $cache_nullability:ty;) => {
        #[allow(non_snake_case)]
        pub(crate) fn construct(self, fields: ($(GcOperand<'_, $value, $nullability>,)*), function: &mut Function) -> GcStackReference<CompactDataShape> {
            let ($($field,)*) = fields;
            $($field.emit(function);)*
            // The GC bottom reference inhabits every nullable internal reference field.
            function.instruction(&Instruction::RefNull(wasm_encoder::HeapType::Abstract {
                shared: false,
                ty: wasm_encoder::AbstractHeapType::None,
            }));
            self.emit_new(function);
            self.construction_result()
        }
    };
    (@compact_shape_constructor [$($known:tt)*];
        $field:ident: $value:ty, $mutability:ident, $nullability:ty; $($rest:tt)+) => {
        gc_layout_registry!(@compact_shape_constructor [
            $($known)* $field: $value, $mutability, $nullability;
        ]; $($rest)+);
    };
    (@construct ArrayObject; $($field:ident: $value:ty, $mutability:ident, $nullability:ty;)+) => {
        #[allow(non_snake_case)]
        pub(super) fn construct(self, fields: ($(GcOperand<'_, $value, $nullability>,)+), function: &mut Function) -> GcStackReference<ArrayObject> {
            let ($($field,)+) = fields;
            $($field.emit(function);)+ self.emit_new(function); self.construction_result()
        }
    };
    (@construct ExecutableCode; $($field:ident: $value:ty, $mutability:ident, $nullability:ty;)+) => {
        #[allow(non_snake_case)]
        pub(super) fn construct(self, fields: ($(GcOperand<'_, $value, $nullability>,)+), function: &mut Function) -> GcStackReference<ExecutableCode> {
            let ($($field,)+) = fields;
            $($field.emit(function);)+ self.emit_new(function); self.construction_result()
        }
    };
    (@construct Latin1String; $($field:ident: $value:ty, $mutability:ident, $nullability:ty;)+) => {
        #[allow(non_snake_case)]
        pub(super) fn construct_raw(self, fields: ($(GcOperand<'_, $value, $nullability>,)+), function: &mut Function) -> GcStackReference<Latin1String> {
            let ($($field,)+) = fields;
            $($field.emit(function);)+ self.emit_new(function); self.construction_result()
        }
    };
    (@construct Utf16String; $($field:ident: $value:ty, $mutability:ident, $nullability:ty;)+) => {
        #[allow(non_snake_case)]
        pub(super) fn construct_raw(self, fields: ($(GcOperand<'_, $value, $nullability>,)+), function: &mut Function) -> GcStackReference<Utf16String> {
            let ($($field,)+) = fields;
            $($field.emit(function);)+ self.emit_new(function); self.construction_result()
        }
    };
    (@construct BigIntValue; $($field:ident: $value:ty, $mutability:ident, $nullability:ty;)+) => {
        #[allow(non_snake_case)]
        pub(super) fn construct(self, fields: ($(GcOperand<'_, $value, $nullability>,)+), function: &mut Function) -> GcStackReference<BigIntValue> {
            let ($($field,)+) = fields;
            $($field.emit(function);)+ self.emit_new(function); self.construction_result()
        }
    };
    (@construct StoredValue; $($field:ident: $value:ty, $mutability:ident, $nullability:ty;)+) => {
        #[allow(non_snake_case)]
        pub(super) fn construct(self, fields: ($(GcOperand<'_, $value, $nullability>,)+), function: &mut Function) -> GcStackReference<StoredValue> {
            let ($($field,)+) = fields;
            $($field.emit(function);)+ self.emit_new(function); self.construction_result()
        }
    };
    (@construct HostResource; $($field:ident: $value:ty, $mutability:ident, $nullability:ty;)+) => {
        #[allow(non_snake_case)]
        pub(super) fn construct(self, fields: ($(GcOperand<'_, $value, $nullability>,)+), function: &mut Function) -> GcStackReference<HostResource> {
            let ($($field,)+) = fields;
            $($field.emit(function);)+ self.emit_new(function); self.construction_result()
        }
    };
    (@construct BuiltinClosureCapture; $($field:ident: $value:ty, $mutability:ident, $nullability:ty;)+) => {
        #[allow(non_snake_case)]
        pub(super) fn construct(self, fields: ($(GcOperand<'_, $value, $nullability>,)+), function: &mut Function) -> GcStackReference<BuiltinClosureCapture> {
            let ($($field,)+) = fields;
            $($field.emit(function);)+ self.emit_new(function); self.construction_result()
        }
    };
    (@construct $owner:ident; $($field:ident: $value:ty, $mutability:ident, $nullability:ty;)+) => {
        #[allow(non_snake_case)]
        pub(crate) fn construct(self, fields: ($(GcOperand<'_, $value, $nullability>,)+), function: &mut Function) -> GcStackReference<$owner> {
            let ($($field,)+) = fields;
            $($field.emit(function);)+
            self.emit_new(function);
            self.construction_result()
        }
    };
    (@field_count $($field:ident: $value:ty, $mutability:ident, $nullability:ty;)+) => {
        [$(stringify!($field)),+].len() as u32
    };
    (@fields $owner:ident $ordinal:expr;) => {};
    (@fields $owner:ident $ordinal:expr;
        $field:ident: $value:ty, $mutability:ident, $nullability:ty; $($rest:tt)*) => {
        pub(crate) const $field: GcField<$owner, $value, $mutability, $nullability> =
            GcField::new(GcFieldOrdinal::new($ordinal));
        gc_layout_registry!(@fields $owner ($ordinal + 1); $($rest)*);
    };
    (@definition struct $owner:ident $layouts:ident;
        $($field:ident: $value:ty, $mutability:ident, $nullability:ty;)*) => {
        CompositeInnerType::Struct(StructType { fields: vec![$(
            FieldType { element_type: <$value as GcFieldValue<$owner, $nullability>>
                ::storage_type($layouts), mutable: <$mutability as GcFieldMutability>::MUTABLE }
        ),*].into_boxed_slice() })
    };
    (@definition array $owner:ident $layouts:ident;
        $field:ident: $value:ty, $mutability:ident, $nullability:ty;) => {
        CompositeInnerType::Array(ArrayType(FieldType {
            element_type: <$value as GcFieldValue<$owner, $nullability>>::storage_type($layouts),
            mutable: <$mutability as GcFieldMutability>::MUTABLE,
        }))
    };
}

with_gc_layout_schema!(gc_layout_registry);

impl GcLayout {
    /// The sealed layouts below an open layout; empty for a sealed layout.
    ///
    /// Open layouts are never allocated, so a reference has an open layout
    /// exactly when it has one of these. Wasmtime answers a test against a
    /// sealed type with one inline header comparison, but calls the host
    /// subtype query for every reference whose type is not the tested type
    /// itself, which for an open layout is every reference.
    pub(super) fn sealed_descendants(self) -> Vec<Self> {
        if self.is_final() {
            return Vec::new();
        }
        Self::ALL
            .iter()
            .copied()
            .filter(|layout| layout.is_final() && layout.descends_from(self))
            .collect()
    }

    fn descends_from(self, ancestor: Self) -> bool {
        let mut current = self.parent();
        while let Some(layout) = current {
            if layout == ancestor {
                return true;
            }
            current = layout.parent();
        }
        false
    }
}

/// Indices are assigned before encoding the one mutually recursive graph.
/// The input section contains only singleton function types; registration
/// consumes it and never permits using its rec-entry count as a type index.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct GcLayoutRegistry {
    first_type_index: u32,
}

impl GcLayoutRegistry {
    pub(super) fn layout_index(&self, layout: GcLayout) -> u32 {
        self.first_type_index
            .checked_add(layout.ordinal())
            .expect("GC schema type-index overflow")
    }
    pub(crate) fn reference(&self, layout: GcLayout, nullable: GcNullability) -> RefType {
        RefType {
            nullable: nullable.is_nullable(),
            heap_type: HeapType::Concrete(self.layout_index(layout)),
        }
    }
    pub(super) fn assigned(first_type_index: u32) -> Self {
        Self { first_type_index }
    }

    fn index<T: GcHeapType>(&self) -> GcTypeIndex<T> {
        GcTypeIndex::new(
            self.first_type_index
                .checked_add(T::LAYOUT.ordinal())
                .expect("GC schema type-index overflow"),
        )
    }

    pub(super) fn struct_type<T: GcStructHeapType>(&self) -> GcStructType<T> {
        GcStructType::new(self.index())
    }

    pub(super) fn array_type<T: GcArrayHeapType>(
        &self,
    ) -> GcArrayType<T, T::Element, T::Mutability, T::Nullability> {
        GcArrayType::new(self.index())
    }
}
