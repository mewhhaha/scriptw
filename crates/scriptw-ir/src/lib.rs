#[cfg(feature = "compiler")]
use std::collections::{BTreeMap, BTreeSet, HashMap};
#[cfg(feature = "compiler")]
use std::ops::ControlFlow;
#[cfg(feature = "compiler")]
use std::sync::Arc;

#[cfg(feature = "compiler")]
use boa_ast::operations::{
    annex_b_function_declarations, contains, lexically_declared_names, ContainsSymbol,
};
#[cfg(feature = "compiler")]
use boa_ast::property::{MethodDefinitionKind, PropertyName};
#[cfg(test)]
#[cfg(feature = "compiler")]
use boa_ast::scope::Scope;
#[cfg(feature = "compiler")]
use boa_ast::visitor::{VisitWith, Visitor};
#[cfg(feature = "compiler")]
use boa_ast::{
    declaration::{Binding, ExportDeclaration, LexicalDeclaration, VarDeclaration, Variable},
    expression::access::{
        PrivatePropertyAccess, PropertyAccess, PropertyAccessField, SuperPropertyAccess,
    },
    expression::literal::{
        ArrayLiteral, LiteralKind, ObjectLiteral, ObjectMethodDefinition, PropertyDefinition,
        TemplateElement, TemplateLiteral,
    },
    expression::operator::{
        assign::{AssignOp, AssignTarget},
        binary::{ArithmeticOp, BinaryInPrivate, BinaryOp, BitwiseOp, LogicalOp, RelationalOp},
        unary::UnaryOp,
        update::{UpdateOp, UpdateTarget},
    },
    expression::New,
    expression::{
        Call, Expression, Optional, OptionalOperationKind, RegExpLiteral, SuperCall, TaggedTemplate,
    },
    function::{
        ArrowFunction, AsyncArrowFunction, AsyncFunctionDeclaration, AsyncFunctionExpression,
        AsyncGeneratorDeclaration, AsyncGeneratorExpression, ClassDeclaration, ClassElement,
        ClassElementName, ClassExpression, ClassMethodDefinition, FormalParameter,
        FormalParameterList, FunctionBody, FunctionDeclaration, FunctionExpression, PrivateName,
        StaticBlockBody,
    },
    function::{GeneratorDeclaration, GeneratorExpression},
    pattern::{ArrayPatternElement, ObjectPatternElement, Pattern},
    statement::{
        iteration::{
            Break as AstBreak, Continue as AstContinue, DoWhileLoop, ForLoop, ForLoopInitializer,
            ForOfLoop, IterableLoopInitializer, WhileLoop,
        },
        Block, If, Labelled as AstLabelled, LabelledItem, Return as AstReturn, Statement,
        Switch as AstSwitch, Throw as AstThrow, Try as AstTry,
    },
    Declaration, ModuleItem, Script, Spanned, StatementListItem,
};
#[cfg(feature = "compiler")]
use boa_interner::Interner;
#[cfg(test)]
#[cfg(feature = "compiler")]
use boa_parser::{Parser, Source};
#[cfg(feature = "compiler")]
use num_bigint::{BigInt, BigUint, Sign};
#[cfg(feature = "compiler")]
use num_traits::ToPrimitive;
#[cfg(feature = "compiler")]
use scriptw_front::{ParseGoal, ParsedModule, ParsedScript, ParsedSource, SourceUnit};

#[cfg(feature = "compiler")]
mod analysis;
#[cfg(feature = "compiler")]
pub use analysis::{ProvenBindingCellIr, ProvenBindingCellOrigin};
pub mod foreign;
mod language_features;
pub use language_features::{LanguageFeaturePolicy, PrivateElementExtensibility};
#[cfg(feature = "compiler")]
mod async_array_destructuring;
#[cfg(feature = "compiler")]
mod async_generator_array_destructuring;
#[cfg(feature = "compiler")]
mod async_pattern_source;
#[cfg(feature = "compiler")]
pub use async_generator_array_destructuring::AsyncGeneratorArrayDestructuringIr;
#[cfg(feature = "compiler")]
mod async_generator_for_in;
#[cfg(feature = "compiler")]
mod async_generator_for_of;
#[cfg(feature = "compiler")]
pub use async_generator_for_of::{AsyncGeneratorForOfIr, AsyncGeneratorIteratorProtocolIr};
#[cfg(feature = "compiler")]
mod async_generator_loop_control;
#[cfg(feature = "compiler")]
mod resumable_region;
#[cfg(feature = "compiler")]
pub use resumable_region::{ResumableExpressionIr, ResumableRegionIr, ResumableRegionProtocolIr};
#[cfg(feature = "compiler")]
mod async_generator_resource;
#[cfg(feature = "compiler")]
pub use async_generator_resource::{
    AsyncGeneratorForOfResourceIr, AsyncGeneratorResourceCapabilityIr,
    AsyncGeneratorResourceRegistrationIr, AsyncGeneratorResourceScopeIr,
    AsyncGeneratorScopedResourceIr, ResourceDisposalHintIr,
};
#[cfg(feature = "compiler")]
mod async_generator_source;
#[cfg(feature = "compiler")]
mod async_generator_switch;
#[cfg(feature = "compiler")]
mod async_generator_with;
#[cfg(feature = "compiler")]
mod async_with;
#[cfg(feature = "compiler")]
mod async_with_source;
#[cfg(feature = "compiler")]
mod for_in_storage;
#[cfg(feature = "compiler")]
pub use async_with::AsyncFunctionWithIr;
#[cfg(feature = "compiler")]
mod async_for_of_body;
#[cfg(feature = "compiler")]
mod for_in_initialization;
#[cfg(feature = "compiler")]
pub use async_array_destructuring::AsyncFunctionArrayDestructuringIr;
#[cfg(feature = "compiler")]
mod async_if;
#[cfg(feature = "compiler")]
mod async_labelled;
#[cfg(feature = "compiler")]
mod async_switch;
#[cfg(feature = "compiler")]
mod async_while;
#[cfg(feature = "compiler")]
mod generator_array_destructuring;
#[cfg(feature = "compiler")]
mod generator_for_of_body;
#[cfg(feature = "compiler")]
mod generator_for_of_iterator;
#[cfg(feature = "compiler")]
mod generator_loop_control;
#[cfg(feature = "compiler")]
mod generator_loop_source;
#[cfg(feature = "compiler")]
mod generator_switch;
#[cfg(feature = "compiler")]
mod generator_value_branch_source;
#[cfg(feature = "compiler")]
mod generator_with;
#[cfg(feature = "compiler")]
pub use generator_array_destructuring::OrdinaryGeneratorArrayDestructuringIr;
#[cfg(feature = "compiler")]
pub use generator_with::OrdinaryGeneratorWithIr;
#[cfg(feature = "compiler")]
mod resumable_for_of_control;
#[cfg(feature = "compiler")]
mod synchronous_loop_body;
#[cfg(feature = "compiler")]
pub use synchronous_loop_body::{SynchronousLoopBodyError, SynchronousLoopBodyIr};
/// Environment Record binding lifecycle (ECMA-262 9.1.1.1): the `Initialization`
/// state that lives on `BindingInfo`, and the `$tdz.` name domain. See
/// `docs/rust-rewrite/contracts/environment-record-tdz.md`.
#[cfg(feature = "compiler")]
mod binding_lifecycle;
#[cfg(feature = "compiler")]
mod binding_names;
#[cfg(feature = "compiler")]
mod builtins;
#[cfg(feature = "compiler")]
mod captured_arguments;
#[cfg(feature = "compiler")]
mod prepared_super_construct;
#[cfg(feature = "compiler")]
pub use prepared_super_construct::PreparedSuperConstructIr;
#[cfg(feature = "compiler")]
mod class_name_source;
#[cfg(feature = "compiler")]
pub use captured_arguments::{
    ArgumentListCaptureIr, CapturedArgumentListIr, CapturedCallReceiverIr,
    OptionalCallReferenceCaptureIr,
};
#[cfg(feature = "compiler")]
pub(crate) use class_name_source::SourceClassName;
#[cfg(feature = "compiler")]
mod diagnostics;
mod dynamic_source;
mod runtime_semantics;
// The `EarlyErrorCode` -> rejection-stage map. UNRELATED to `early_errors`
// below, despite the adjacency: this is the diagnostic taxonomy, that is
// derived-constructor validation over `ExprIr` arms.
#[cfg(feature = "compiler")]
mod array_destructuring_operation;
#[cfg(feature = "compiler")]
mod delete_optional_property_chain;
#[cfg(feature = "compiler")]
mod direct_eval_context;
#[cfg(feature = "compiler")]
mod import_call_source_origin;
#[cfg(feature = "compiler")]
pub use import_call_source_origin::ImportCallSourceOriginIr;
#[cfg(feature = "compiler")]
mod environment_identifier;
#[cfg(feature = "compiler")]
mod object_destructuring_operation;
#[cfg(feature = "compiler")]
pub use array_destructuring_operation::{
    ArrayDestructuringOperationIr, ArrayDestructuringOperationKindIr,
    ArrayDestructuringOperationView, ArrayIteratorStorageIr,
};
#[cfg(feature = "compiler")]
mod object_property_definition;
#[cfg(feature = "compiler")]
pub use delete_optional_property_chain::{
    DeleteOptionalPropertyChainIr, InvalidDeleteOptionalPropertyChainIr,
};
#[cfg(feature = "compiler")]
pub use environment_identifier::{
    CapturedIdentifierReferenceIr, EnvironmentCompoundOperationIr, EnvironmentIdentifierIr,
    EnvironmentIdentifierOperationIr, EnvironmentIdentifierResolutionStart,
    IdentifierReferenceCaptureAccess, IdentifierReferenceCaptureDisposition,
    IdentifierReferenceCaptureIr, IdentifierReferenceFallbackDisposition,
};
#[cfg(feature = "compiler")]
pub use object_destructuring_operation::{
    ObjectDestructuringKeyIr, ObjectDestructuringOperationIr, ObjectDestructuringOperationView,
    ObjectDestructuringSourceIr,
};
#[cfg(feature = "compiler")]
pub use object_property_definition::{ObjectPropertyDefinitionError, ObjectPropertyDefinitionIr};
#[cfg(feature = "compiler")]
mod early_error_code;
#[cfg(feature = "compiler")]
mod early_errors;
#[cfg(feature = "compiler")]
mod eval_environment;
#[cfg(feature = "compiler")]
pub use direct_eval_context::{DirectEvalContextIr, DirectEvalDerivedOwner};
mod function_protocol;
#[cfg(feature = "compiler")]
mod ir;
#[cfg(feature = "compiler")]
mod iterator_obligations;
#[cfg(feature = "compiler")]
mod lowering;
#[cfg(feature = "compiler")]
mod lowering_helpers;
#[cfg(feature = "compiler")]
mod modules;
#[cfg(feature = "compiler")]
mod names;
mod native_error;
#[cfg(feature = "compiler")]
mod operations;
#[cfg(feature = "compiler")]
mod optimize;
#[cfg(feature = "compiler")]
pub use optimize::strip_non_direct_guarded_inlines;
#[cfg(feature = "compiler")]
mod prepared_function;
#[cfg(feature = "compiler")]
mod runtime_direct_eval;
#[cfg(feature = "compiler")]
mod runtime_global_script;
#[cfg(feature = "compiler")]
pub use runtime_direct_eval::{
    lower_runtime_direct_eval, EmptyRuntimeDirectEval, PrimitiveRuntimeDirectEval,
    RuntimeDirectEvalCaller, RuntimeDirectEvalCallerDescriptor, RuntimeDirectEvalCallerError,
    RuntimeDirectEvalCompileError, RuntimeDirectEvalDerivedOwner, RuntimeDirectEvalImportOrigin,
    RuntimeDirectEvalPrimitive, RuntimeDirectEvalPrivateScope, RuntimeDirectEvalProgram,
    StaticRegExpRuntimeDirectEval,
};
#[cfg(feature = "compiler")]
pub use runtime_global_script::{
    lower_runtime_global_script, RuntimeGlobalScriptCompileError, RuntimeGlobalScriptKind,
    RuntimeGlobalScriptProgram,
};
#[cfg(feature = "compiler")]
mod runtime_function;
#[cfg(feature = "compiler")]
pub use runtime_function::{
    lower_runtime_function, RuntimeFunctionCompileError, RuntimeFunctionProgram,
};
#[cfg(feature = "compiler")]
mod robustness;
#[cfg(feature = "compiler")]
pub use eval_environment::{
    EvalBindingDeclarationIr, EvalDeclarativeEnvironmentKindIr, EvalEnvironmentRoleIr,
    EvalVisibleBindingIr,
};
mod ownership;
#[cfg(feature = "compiler")]
mod prepared_script;
#[cfg(feature = "compiler")]
mod prepared_source_cache;
/// The Property Descriptor lattice (ECMA-262 6.2.6). See
/// `docs/rust-rewrite/contracts/property-descriptor-lattice.md`.
#[cfg(feature = "compiler")]
pub mod property_descriptor;
#[cfg(feature = "compiler")]
mod regexp;
#[cfg(feature = "compiler")]
mod regexp_unicode17;
#[cfg(feature = "compiler")]
mod source_call_flow_proof;
#[cfg(feature = "compiler")]
mod switch_storage;
#[cfg(feature = "compiler")]
mod template_site;
#[cfg(feature = "compiler")]
pub use template_site::{TemplateSiteId, TemplateSourceId, TemplateSourceIr};
mod well_known;
#[cfg(feature = "compiler")]
mod with_object_environment;
#[cfg(feature = "compiler")]
pub(crate) use analysis::*;
#[cfg(feature = "compiler")]
pub(crate) use async_for_of_body::AsyncFunctionForOfBodyError;
#[cfg(feature = "compiler")]
pub use async_for_of_body::AsyncFunctionForOfBodyIr;
#[cfg(feature = "compiler")]
pub use async_generator_for_in::AsyncGeneratorForInIr;
#[cfg(feature = "compiler")]
pub use async_generator_loop_control::{
    AsyncGeneratorIfIr, AsyncGeneratorLoopExpressionIr, AsyncGeneratorLoopIr,
    AsyncGeneratorLoopRegionIr,
};
#[cfg(feature = "compiler")]
pub use async_generator_switch::{AsyncGeneratorSwitchCaseIr, AsyncGeneratorSwitchIr};
#[cfg(feature = "compiler")]
pub use async_generator_with::AsyncGeneratorWithIr;
#[cfg(feature = "compiler")]
pub use async_if::AsyncFunctionIfPlanIr;
#[cfg(feature = "compiler")]
pub use async_labelled::AsyncFunctionLabelledPlanIr;
#[cfg(feature = "compiler")]
pub use async_switch::{
    AsyncFunctionSwitchCaseIr, AsyncFunctionSwitchIr, AsyncFunctionSwitchSelectorContinuationIr,
    AsyncFunctionSwitchSelectorIr,
};
#[cfg(feature = "compiler")]
pub use async_while::AsyncFunctionWhileConditionIr;
#[cfg(feature = "compiler")]
pub(crate) use binding_lifecycle::*;
#[cfg(feature = "compiler")]
pub use builtins::{
    CallableToStringRepresentation, HostBuiltinExposure, HostBuiltinId, HostBuiltinSurface,
    StandardBuiltinId, StandardBuiltinInstaller,
};
#[cfg(feature = "compiler")]
pub use diagnostics::{
    IrDiagnostic, IrDiagnosticKind, IrDiagnosticPhase, LoweringStage, UnsupportedFeature,
};
#[cfg(feature = "compiler")]
pub use dynamic_source::{
    DynamicSourceGap, DynamicSourceIntrinsic, DynamicSourceKind, DynamicSourceRequirement,
};
#[cfg(feature = "compiler")]
pub(crate) use early_errors::validate_derived_constructor_body;
#[cfg(feature = "compiler")]
pub(crate) use function_protocol::LexicalSuperOwnerRole;
#[cfg(feature = "compiler")]
pub use generator_for_of_body::GeneratorForOfBodyIr;
#[cfg(feature = "compiler")]
pub use generator_for_of_iterator::GeneratorForOfIteratorPlanIr;
#[cfg(feature = "compiler")]
pub use generator_loop_control::{
    GeneratorLoopExpressionIr, GeneratorLoopKindIr, GeneratorLoopRegionIr, OrdinaryGeneratorIfIr,
    OrdinaryGeneratorLoopIr,
};
#[cfg(feature = "compiler")]
pub use generator_switch::{
    EmptyStatementCompletionIr, OrdinaryGeneratorSwitchCaseIr, OrdinaryGeneratorSwitchIr,
};
#[cfg(feature = "compiler")]
pub use ir::*;
#[cfg(feature = "compiler")]
pub(crate) use ir::{read_heap_shape_property, summarize_block};
/// The iterator-protocol obligations of 7.4 and the witness a for-of
/// specialization carries. See
/// `docs/rust-rewrite/contracts/iterator-protocol.md`.
#[cfg(feature = "compiler")]
pub use iterator_obligations::{
    ArrayPatternProtocol, ArraySpreadProtocol, EmissionSite, GeneratorDelegationProtocol,
    GetIteratorDischarge, IntactnessPremise, IteratorCloseDischarge, IteratorObligation,
    IteratorProtocolWitness, IteratorStepDischarge, IteratorValueDischarge, ObligationDischarge,
    PremiseKind, SpreadArgumentProtocol,
};
#[cfg(feature = "compiler")]
pub use lowering::{lower, lower_complete_module_catalog, lower_module_graph, lower_script_graph};
#[cfg(feature = "compiler")]
pub use lowering::{
    lower_module_graph_with_host_surface_policy, lower_module_graph_with_prelude,
    lower_script_graph_with_host_surface_policy, lower_with_host_surface_policy,
};
#[cfg(feature = "compiler")]
pub(crate) use lowering_helpers::*;
#[cfg(feature = "compiler")]
pub use modules::{
    classify_outer_script_module_dependency, evaluation_components, parse_module_record,
    scan_module_requests, scan_script_module_requests, scan_script_realm_module_requests,
    script_has_dynamic_import, source_writes_dynamic_import, DynamicComponentIr,
    DynamicImportAttributesIr, DynamicImportSiteIr, ImportEntryIr, ImportNameIr, ImportPhaseIr,
    IndirectExportEntryIr, LinkedProgram, LocalExportEntryIr, ModuleBindingKindIr,
    ModuleBindingNameIr, ModuleEnvBindingIr, ModuleEvaluationModeIr, ModuleGraphIr,
    ModuleGraphSources, ModuleLinkErrorIr, ModuleNamespaceExportIr, ModuleNamespaceIr,
    ModuleRecordIr, ModuleRequestIr, ModuleSourceIr, ModuleUnitId, ModuleUnitIr,
    OuterScriptModuleDependency, RealmModuleResolutionIr, ResolvedBindingIr, StarExportEntryIr,
};
#[cfg(feature = "compiler")]
pub use modules::{
    BytesModuleValueIr, DeferredModuleEvaluationIr, JsonModuleValueIr, JsonValue,
    ModuleActivationIr, ModuleActivationKindIr, ModuleCellIr, ModuleEntryEvaluationIr,
    ModuleEntryEvaluationKindIr, ModuleEvaluationIr, ModuleExecutionGraphIr,
    ModuleExecutionRequestIr, ModuleImportBindingIr, ModuleRequestPhaseIr, ModuleSourceRecordIr,
};
#[cfg(feature = "compiler")]
pub use operations::{
    find_spec_operation, spec_operation_catalog, AbruptCapability, ArithmeticBinaryOp,
    BackendEmitterEvidence, BackendSpecOperation, BigIntBitwiseOp, BindingMode, BitwiseBinaryOp,
    CompletionAbruptKind, CompletionRecordIr, DoneSlot, EmitterEvidence, EqualityBinaryOp,
    IteratorRecordIr, IteratorSlot, LogicalBinaryOp, NextMethodSlot, NormalResult, NumericUpdateOp,
    NumericUpdateValueKind, OperationDescriptor, OperationDomain, OperationLoweringStatus,
    RelationalBinaryOp, RowSource, SpecOperationCatalogEntry, SpecOperationFamily, SpecOperationIr,
    ToPrimitiveHint, TrackedGapReason, UnaryBitwiseOp, UpdateReturnMode, SPEC_OPERATION_CATALOG,
    SPEC_OPERATION_ROW_COUNT,
};
pub use ownership::{ConformanceOwner, ParseConformanceOwnerError};
#[cfg(feature = "compiler")]
pub(crate) use prepared_function::DynamicFunctionSource;
#[cfg(feature = "compiler")]
pub use prepared_function::{PreparedDynamicFunction, PreparedDynamicFunctionOutcome};
#[cfg(feature = "compiler")]
pub use prepared_script::{
    AnnexBGlobalDeclarationIr, GlobalFunctionDeclarationIr, GlobalScriptEntryIr, PreparedScript,
    PreparedScriptAdmission, PreparedScriptKind, PreparedScriptOutcome, PreparedScriptUnit,
    RuntimeGlobalDeclarationPlan, StaticScriptId,
};
#[cfg(feature = "compiler")]
pub(crate) use prepared_script::{DynamicScriptSource, ScriptInstantiation};
#[cfg(feature = "compiler")]
pub use prepared_source_cache::LoweringSession;
#[cfg(feature = "compiler")]
pub use regexp::{
    escape_regexp_pattern_utf16, regexp_character_escape, regexp_hex_digit_value,
    regexp_unicode_property_catalog, CaseFolding as RegExpCaseFolding, RegExpCompileError,
    RegExpCompileErrorKind, RegExpControlFlow, RegExpFlags, RegExpIdentifierPosition,
    RegExpInputProgress, RegExpInstruction, RegExpModifierOverride, RegExpNamedGroup,
    RegExpNatural, RegExpOpcode, RegExpOperandRule, RegExpProgram, RegExpProgramValidationError,
    RegExpProgramWord, RegExpRepeatBoundWord, RegExpRepeatBounds, RegExpRepeatMaximum,
    RegExpRepeatMaximumKind, RegExpRepeatStateWord, RegExpScopedModifier, RegExpUnicodeMode,
    RegExpUnicodePropertyCatalogEntry, RegExpUnicodePropertyCatalogValue, ValidatedRegExpProgram,
    REGEXP_BACKREFERENCE_IGNORE_CASE, REGEXP_BACKREFERENCE_NONEMPTY, REGEXP_CHARACTER_ESCAPES,
    REGEXP_DIGIT_RANGES, REGEXP_EMPTY_SOURCE, REGEXP_HEX_DIGIT_RANGES, REGEXP_INSTRUCTION_WIDTH,
    REGEXP_LEGACY_THREE_DIGIT_OCTAL_LAST, REGEXP_MAX_INSTRUCTIONS, REGEXP_MAX_RANGE_ENTRIES,
    REGEXP_NAMED_GROUP_TABLE_MAGIC_VERSION, REGEXP_OPCODE_ACCEPT, REGEXP_OPCODE_ASSERT_END,
    REGEXP_OPCODE_ASSERT_START, REGEXP_OPCODE_CAPTURE_END, REGEXP_OPCODE_CAPTURE_START,
    REGEXP_OPCODE_CLEAR_CAPTURE_RANGE, REGEXP_OPCODE_DOT, REGEXP_OPCODE_JUMP,
    REGEXP_OPCODE_LITERAL_ASCII, REGEXP_OPCODE_LITERAL_CODE_POINT, REGEXP_OPCODE_LOOKAROUND_END,
    REGEXP_OPCODE_LOOKAROUND_FAILURE, REGEXP_OPCODE_LOOKAROUND_START,
    REGEXP_OPCODE_NAMED_BACKREFERENCE, REGEXP_OPCODE_NEGATIVE_ASCII_CLASS,
    REGEXP_OPCODE_NOT_WHITESPACE, REGEXP_OPCODE_NUMBERED_BACKREFERENCE,
    REGEXP_OPCODE_POSITIVE_ASCII_CLASS, REGEXP_OPCODE_PROGRESS_CHECK, REGEXP_OPCODE_PROGRESS_SPLIT,
    REGEXP_OPCODE_REPEAT_BEGIN, REGEXP_OPCODE_REPEAT_END, REGEXP_OPCODE_REPEAT_EXIT,
    REGEXP_OPCODE_REPEAT_GUARD, REGEXP_OPCODE_SPLIT, REGEXP_OPCODE_UNICODE_PROPERTY,
    REGEXP_OPCODE_WHITESPACE, REGEXP_OPCODE_WORD_BOUNDARY, REGEXP_PROGRAM_HEADER_SIZE,
    REGEXP_PROGRAM_MAGIC_VERSION, REGEXP_RANGE_ENTRY_WIDTH, REGEXP_REPEAT_BOUND_RECORD_SIZE,
    REGEXP_REPEAT_COUNTER_DECIMAL_DIGITS, REGEXP_REPEAT_COUNTER_LIMB_WIDTH,
    REGEXP_REPEAT_COUNTER_RADIX, REGEXP_REPEAT_STATE_HEADER_SIZE, REGEXP_SOURCE_LINE_ESCAPES,
    REGEXP_SOURCE_SLASH_ESCAPE, REGEXP_WHITESPACE_RANGES, REGEXP_WORD_RANGES,
};
#[cfg(feature = "compiler")]
pub use robustness::{IrRobustnessError, IrRobustnessInput};
pub use runtime_semantics::{
    RuntimeSemanticGap, RuntimeSemanticRejection, RuntimeUnavailableCapability,
    WasmWeakReachabilityCapability, PRODUCT_WASM_WEAK_REACHABILITY,
};

#[cfg(feature = "compiler")]
pub use names::*;
#[cfg(feature = "compiler")]
pub(crate) use names::{
    PrivateBindingName, AUTO_ACCESSOR_VALUE_NAME, MAX_ARRAY_INDEX, MAX_STATIC_ARRAY_SHAPE_INDEX,
    SCRIPT_OWNER_ID, TDZ_BINDING_STORAGE_PREFIX,
};

/// The three module binding-name domains. See
/// `docs/rust-rewrite/contracts/module-binding-names.md`.
#[cfg(feature = "compiler")]
pub use binding_names::*;
#[cfg(feature = "compiler")]
pub(crate) use binding_names::{
    DEFAULT_BINDING_ASSIGN, DEFAULT_BINDING_LET, DEFAULT_BINDING_VAR, IMPORT_META_HEAD,
    IMPORT_META_TAIL,
};

/// The two closed spec name domains. See
/// `docs/rust-rewrite/contracts/closed-name-domains.md`.
pub use native_error::NativeErrorKind;

/// The closed domain of pre-evaluation rejection codes, re-exported from
/// `scriptw-front` so consumers of `IrDiagnostic::code` have one path to it. See
/// `docs/rust-rewrite/contracts/early-error-taxonomy.md`.
#[cfg(feature = "compiler")]
pub use early_error_code::{EarlyErrorCode, ParseClassified};
#[cfg(feature = "compiler")]
pub use well_known::shape_namespace_key;

/// The Property Descriptor lattice: one closed 6.2.6 type, one derived
/// classification, and the two carriers that share them. See
/// `docs/rust-rewrite/contracts/property-descriptor-lattice.md`.
#[cfg(feature = "compiler")]
pub use crate::property_descriptor::{
    classify, complete_property_descriptor, AccessorSide, BothDataAndAccessor, CompleteDescriptor,
    CompletionDefaults, DataSide, DescriptorCarrier, DescriptorClassification, DescriptorField,
    DescriptorSide, DescriptorSideMarker, DescriptorSourceText, KindTerms, KnownPresence,
    PartialDescriptor, Presence, PropertyDescriptorKind, SourceText, ValidateError,
    ValidatedDescriptor, TO_PROPERTY_DESCRIPTOR_ORDER,
};

#[cfg(test)]
#[cfg(feature = "compiler")]
mod tests;

#[cfg(test)]
#[cfg(feature = "compiler")]
mod global_script_prelude_tests;

mod host_surface_policy;
mod module_identity;
mod runtime_abi;

pub use dynamic_source::{DynamicFunctionKind, DynamicSourceRuntimeOperation};
pub use function_protocol::{
    ClassFunctionKind, FunctionExecutionKind, FunctionFlavor, FunctionProtocolIr,
};
pub use host_surface_policy::HostSurfacePolicy;
pub use module_identity::{
    DuplicateImportAttributeKeyIr, ImportAttributeIr, ModuleKey, ModuleKindIr, ModuleRecordKey,
    ModuleRequestAttributesIr, ModuleRequestKeyIr, ANONYMOUS_MODULE_KEY,
};
pub use runtime_abi::{
    completion_abi_slot, completion_abi_slots, CompletionAbiSlot, CompletionKindIr,
    EcmaLanguageType, ValueKind, COMPLETION_ABI_SLOTS,
};
pub use well_known::{is_symbol_description, SymbolDescription, SymbolMemberName, WellKnownSymbol};
