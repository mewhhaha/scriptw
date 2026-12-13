//! Compile-time builtin and host-surface pruning for self-contained WASI artifacts.
//!
//! Ordinary linked `R.wasm`/`P.wasm` builds always use [`BuiltinFilter::All`] so
//! the shared runtime module stays byte-identical across programs. Self-contained
//! WASI builds compute a [`BuiltinFilter::Pruned`] selection from [`ScriptIr`] so
//! unused builtin families (Temporal, Intl, RegExp, Date, WebStreams, Atomics,
//! unused TypedArrays, etc.), unused prototype methods (such as
//! `String.prototype.normalize` and its 1 MB Unicode normalization table), and
//! unused runtime helpers are omitted before code emission.

use std::collections::BTreeSet;
use std::sync::Arc;

use crate::arguments_protocol::{ProgramLegacyReflectionAudit, UserFunctionActivationPlan};
use scriptw_ir::{HostBuiltinId, ScriptIr, StandardBuiltinId};

/// Controls how aggressively self-contained WASI builds prune unused standard
/// builtins before code emission.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum WasiBuiltinPruning {
    /// Sound family-level pruning plus static property/literal method pruning
    /// within live families (falls back to `Families` when dynamic global or
    /// reflection inspection is present).
    #[default]
    Auto,
    /// The caller has audited computed keys. All builtin names used at
    /// runtime occur as static names or literals in the program.
    Static,
    /// Prune entire unreferenced builtin families (Temporal, Intl, RegExp,
    /// Date, Map/Set, Promise, Atomics, WebStreams, unused TypedArrays, etc.)
    /// while retaining every method of referenced families.
    Families,
    /// Keep all standard builtins (still strips Intl sections if unused,
    /// removes debug/hint sections, and runs whole-module Wasm DCE).
    Full,
}

/// Reachable identifiers, property names, and syntax features observed in a
/// compiled [`ScriptIr`].
#[derive(Debug, Default)]
pub(crate) struct ScriptReachability {
    pub(crate) strings: BTreeSet<String>,
    pub(crate) has_regexp_literal: bool,
    pub(crate) has_bigint_literal: bool,
    pub(crate) has_for_of_or_spread: bool,
    pub(crate) has_dynamic_import: bool,
    pub(crate) has_with: bool,
    pub(crate) has_symbol: bool,
    pub(crate) has_class: bool,
    pub(crate) has_module_namespace: bool,
    pub(crate) has_instanceof: bool,
    pub(crate) has_computed_key: bool,
}

/// Concrete pruned builtin selection shared by a WASI build's `R_pruned` and `P`.
#[derive(Debug, Clone)]
pub(crate) struct PrunedBuiltins {
    pub(crate) standard_builtins: Vec<StandardBuiltinId>,
    pub(crate) host_builtins: Vec<HostBuiltinId>,
    pub(crate) uses_module_namespace: bool,
    pub(crate) uses_arguments_object: bool,
    pub(crate) uses_legacy_reflection: bool,
    pub(crate) optimize_for_size: bool,
}

/// Builtin selection policy passed to module assembly.
#[derive(Debug, Clone, Default)]
pub(crate) enum BuiltinFilter {
    /// Shared runtime default: compile every standard and host builtin.
    #[default]
    All,
    /// Self-contained WASI: compile only the script's reachable builtin subset.
    Pruned(Arc<PrunedBuiltins>),
}

impl BuiltinFilter {
    pub(crate) fn is_pruned(&self) -> bool {
        matches!(self, Self::Pruned(_))
    }

    pub(crate) fn standard_builtins(&self, uses_heap: bool) -> Vec<StandardBuiltinId> {
        if !uses_heap {
            return Vec::new();
        }
        match self {
            Self::All => StandardBuiltinId::all_functions().to_vec(),
            Self::Pruned(pruned) => pruned.standard_builtins.clone(),
        }
    }

    pub(crate) fn host_builtins(
        &self,
        uses_heap: bool,
        host_surface: &[HostBuiltinId],
    ) -> Vec<HostBuiltinId> {
        if !uses_heap {
            return host_surface.to_vec();
        }
        match self {
            Self::All => HostBuiltinId::ALL.to_vec(),
            Self::Pruned(pruned) => pruned.host_builtins.clone(),
        }
    }
}

/// Minimal core builtins always retained when heap execution is enabled so
/// Realm bootstrap, core object/function/array/string/error invariants, and
/// runtime error reporting remain intact.
fn is_mandatory_core_builtin(builtin: StandardBuiltinId) -> bool {
    matches!(
        builtin,
        StandardBuiltinId::ObjectConstructor
            | StandardBuiltinId::ObjectPrototypeToString
            | StandardBuiltinId::ObjectPrototypeValueOf
            | StandardBuiltinId::FunctionConstructor
            | StandardBuiltinId::FunctionPrototype
            | StandardBuiltinId::FunctionPrototypeToString
            | StandardBuiltinId::ArrayConstructor
            | StandardBuiltinId::ErrorConstructor
            | StandardBuiltinId::ErrorPrototypeToString
            | StandardBuiltinId::TypeErrorConstructor
            | StandardBuiltinId::RangeErrorConstructor
            | StandardBuiltinId::ReferenceErrorConstructor
            | StandardBuiltinId::SyntaxErrorConstructor
            | StandardBuiltinId::ThrowTypeError
    )
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum BuiltinFamily {
    Temporal,
    Intl,
    Date,
    RegExp,
    PromiseAsync,
    Generator,
    Iterator,
    Map,
    Set,
    Weak,
    Proxy,
    Reflect,
    Atomics,
    SharedArrayBuffer,
    DataView,
    ArrayBuffer,
    TypedArrayBase,
    TypedArray(TypedArrayFamily),
    TextDecoder,
    TextEncoder,
    WebStreamsAndEvents,
    BigInt,
    Math,
    Json,
    ShadowRealm,
    Disposable,
    Symbol,
    Number,
    Boolean,
    Array,
    String,
    Object,
    Function,
    Error,
    GlobalHelper,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TypedArrayFamily {
    Int8,
    Uint8,
    Uint8Clamped,
    Int16,
    Uint16,
    Int32,
    Uint32,
    Float16,
    Float32,
    Float64,
    BigInt64,
    BigUint64,
}

impl TypedArrayFamily {
    fn global_name(self) -> &'static str {
        match self {
            Self::Int8 => "Int8Array",
            Self::Uint8 => "Uint8Array",
            Self::Uint8Clamped => "Uint8ClampedArray",
            Self::Int16 => "Int16Array",
            Self::Uint16 => "Uint16Array",
            Self::Int32 => "Int32Array",
            Self::Uint32 => "Uint32Array",
            Self::Float16 => "Float16Array",
            Self::Float32 => "Float32Array",
            Self::Float64 => "Float64Array",
            Self::BigInt64 => "BigInt64Array",
            Self::BigUint64 => "BigUint64Array",
        }
    }
}

fn classify_family(builtin: StandardBuiltinId) -> BuiltinFamily {
    let raw = builtin.debug_name();
    let name = raw
        .strip_prefix("get ")
        .or_else(|| raw.strip_prefix("set "))
        .unwrap_or(raw);
    if name.starts_with("Temporal") {
        return BuiltinFamily::Temporal;
    }
    if name.starts_with("Intl")
        || name.starts_with("%IntlSegmentsPrototype%")
        || name.starts_with("%IntlSegmentIteratorPrototype%")
    {
        return BuiltinFamily::Intl;
    }
    if name == "Date" || name.starts_with("Date.") {
        return BuiltinFamily::Date;
    }
    if name == "RegExp" || name.starts_with("RegExp.") || name.starts_with("RegExp ") {
        return BuiltinFamily::RegExp;
    }
    if name == "Promise"
        || name.starts_with("Promise.")
        || name.starts_with("Promise ")
        || name.starts_with("Array.fromAsync")
        || name.starts_with("AsyncFunction")
        || name.starts_with("Async ")
        || name == "queueMicrotask"
        || name == "embedAsyncContext"
    {
        return BuiltinFamily::PromiseAsync;
    }
    if name.starts_with("Generator") || name.starts_with("AsyncGenerator") {
        return BuiltinFamily::Generator;
    }
    if name == "Iterator"
        || name.starts_with("Iterator.")
        || name.starts_with("Iterator ")
        || name.starts_with("AsyncIterator")
        || name.starts_with("Async Iterator")
        || name.starts_with("%IteratorHelperPrototype%")
        || name.starts_with("%WrapForValidIteratorPrototype%")
    {
        return BuiltinFamily::Iterator;
    }
    if name == "Map" || name.starts_with("Map.") || name.starts_with("Map ") {
        return BuiltinFamily::Map;
    }
    if name == "Set" || name.starts_with("Set.") || name.starts_with("Set ") {
        return BuiltinFamily::Set;
    }
    if name.starts_with("WeakMap")
        || name.starts_with("WeakSet")
        || name.starts_with("WeakRef")
        || name.starts_with("FinalizationRegistry")
    {
        return BuiltinFamily::Weak;
    }
    if name == "Proxy" || name.starts_with("Proxy.") || name == "[[ProxyRevoke]]" {
        return BuiltinFamily::Proxy;
    }
    if name == "Reflect" || name.starts_with("Reflect.") {
        return BuiltinFamily::Reflect;
    }
    if name == "Atomics" || name.starts_with("Atomics.") {
        return BuiltinFamily::Atomics;
    }
    if name == "SharedArrayBuffer" || name.starts_with("SharedArrayBuffer.") {
        return BuiltinFamily::SharedArrayBuffer;
    }
    if name == "DataView" || name.starts_with("DataView.") {
        return BuiltinFamily::DataView;
    }
    if name == "ArrayBuffer" || name.starts_with("ArrayBuffer.") || name.starts_with("ArrayBuffer ")
    {
        return BuiltinFamily::ArrayBuffer;
    }
    if name == "%TypedArray%"
        || name.starts_with("TypedArray.")
        || name.starts_with("TypedArray ")
        || name == "TypedArray"
    {
        return BuiltinFamily::TypedArrayBase;
    }
    for (prefix, variant) in [
        ("Int8Array", TypedArrayFamily::Int8),
        ("Uint8ClampedArray", TypedArrayFamily::Uint8Clamped),
        ("Uint8Array", TypedArrayFamily::Uint8),
        ("Int16Array", TypedArrayFamily::Int16),
        ("Uint16Array", TypedArrayFamily::Uint16),
        ("Int32Array", TypedArrayFamily::Int32),
        ("Uint32Array", TypedArrayFamily::Uint32),
        ("Float16Array", TypedArrayFamily::Float16),
        ("Float32Array", TypedArrayFamily::Float32),
        ("Float64Array", TypedArrayFamily::Float64),
        ("BigInt64Array", TypedArrayFamily::BigInt64),
        ("BigUint64Array", TypedArrayFamily::BigUint64),
    ] {
        if name == prefix || name.starts_with(&format!("{prefix}.")) {
            return BuiltinFamily::TypedArray(variant);
        }
    }
    if name.starts_with("TextDecoder") {
        return BuiltinFamily::TextDecoder;
    }
    if name.starts_with("TextEncoder") {
        return BuiltinFamily::TextEncoder;
    }
    if name.starts_with("ReadableStream")
        || name.starts_with("ReadableByteStreamController")
        || name.starts_with("AbortController")
        || name.starts_with("AbortSignal")
        || name.starts_with("EventTarget")
        || name.starts_with("Event")
        || name.starts_with("DOMException")
        || name == "setTimeout"
        || name == "clearTimeout"
    {
        return BuiltinFamily::WebStreamsAndEvents;
    }
    if name == "BigInt" || name.starts_with("BigInt.") {
        return BuiltinFamily::BigInt;
    }
    if name == "Math" || name.starts_with("Math.") {
        return BuiltinFamily::Math;
    }
    if name == "JSON" || name.starts_with("JSON.") {
        return BuiltinFamily::Json;
    }
    if name.starts_with("ShadowRealm") || name.starts_with("%AbstractModuleSource%") {
        return BuiltinFamily::ShadowRealm;
    }
    if name.starts_with("DisposableStack") || name.starts_with("AsyncDisposableStack") {
        return BuiltinFamily::Disposable;
    }
    if name == "Symbol" || name.starts_with("Symbol.") {
        return BuiltinFamily::Symbol;
    }
    if name == "Number" || name.starts_with("Number.") {
        return BuiltinFamily::Number;
    }
    if name == "Boolean" || name.starts_with("Boolean.") {
        return BuiltinFamily::Boolean;
    }
    if name == "Array" || name.starts_with("Array.") || name.starts_with("Array ") {
        return BuiltinFamily::Array;
    }
    if name == "String" || name.starts_with("String.") || name.starts_with("String ") {
        return BuiltinFamily::String;
    }
    if name == "Object" || name.starts_with("Object.") {
        return BuiltinFamily::Object;
    }
    if name == "Function"
        || name.starts_with("Function.")
        || name.starts_with("%Function")
        || name == "%ThrowTypeError%"
    {
        return BuiltinFamily::Function;
    }
    if name.contains("Error") {
        return BuiltinFamily::Error;
    }
    BuiltinFamily::GlobalHelper
}

/// Extract the JS property/method name from a builtin's `debug_name()`, or
/// `None` if it is a constructor, internal helper, or symbol-keyed protocol.
fn builtin_method_property_name(builtin: StandardBuiltinId) -> Option<&'static str> {
    if builtin.global_name().is_some() {
        return None;
    }
    let raw = builtin.debug_name();
    let stripped = raw
        .strip_prefix("get ")
        .or_else(|| raw.strip_prefix("set "))
        .unwrap_or(raw);
    if stripped.contains("[Symbol.") || stripped.contains(' ') {
        return None;
    }
    let (_, member) = stripped.rsplit_once('.')?;
    if member.is_empty() {
        return None;
    }
    Some(member)
}

pub(crate) fn uses_object_define_properties(compiled: &[StandardBuiltinId]) -> bool {
    compiled.iter().any(|id| {
        matches!(
            id,
            StandardBuiltinId::ObjectDefineProperties | StandardBuiltinId::ObjectCreate
        )
    })
}

impl PrunedBuiltins {
    pub(crate) fn for_script(
        script: &ScriptIr,
        mode: WasiBuiltinPruning,
        audit: &ProgramLegacyReflectionAudit,
    ) -> Result<Self, crate::EmitError> {
        Self::for_script_with_goal(script, mode, audit, true)
    }

    pub(crate) fn for_script_with_goal(
        script: &ScriptIr,
        mode: WasiBuiltinPruning,
        audit: &ProgramLegacyReflectionAudit,
        optimize_for_size: bool,
    ) -> Result<Self, crate::EmitError> {
        let mut host_builtins = script.host_builtins.clone();
        if host_builtins.contains(&HostBuiltinId::CreateHTMLDDA)
            && !host_builtins.contains(&HostBuiltinId::HTMLDDA)
        {
            host_builtins.push(HostBuiltinId::HTMLDDA);
        }
        if host_builtins.contains(&HostBuiltinId::CreateRealm) {
            for extra in [
                HostBuiltinId::RealmEvalScript,
                HostBuiltinId::DetachArrayBuffer,
            ] {
                if !host_builtins.contains(&extra) {
                    host_builtins.push(extra);
                }
            }
        }

        if mode == WasiBuiltinPruning::Full {
            // A complete Number layout aliases the realm's parseInt and parseFloat
            // even when the script never refers to either global by name.
            for extra in HostBuiltinId::every_realm_globals().chain([
                HostBuiltinId::GeneratorFunctionConstructor,
                HostBuiltinId::AsyncFunctionConstructor,
                HostBuiltinId::AsyncGeneratorFunctionConstructor,
                HostBuiltinId::AsyncDisposableStackSyncDispose,
            ]) {
                if !host_builtins.contains(&extra) {
                    host_builtins.push(extra);
                }
            }
            return Ok(Self {
                standard_builtins: StandardBuiltinId::all_functions().to_vec(),
                host_builtins,
                uses_module_namespace: true,
                uses_arguments_object: true,
                uses_legacy_reflection: true,
                optimize_for_size,
            });
        }

        let reach = crate::data::StringPool::collect_script_reachability(script);
        let mut guard_builtins: BTreeSet<StandardBuiltinId> = BTreeSet::new();
        let mut guard_names: BTreeSet<&str> = BTreeSet::new();
        for f in &script.functions {
            if let Some((facts, _)) = f.builtin_entry_guard() {
                for fact in facts {
                    match fact {
                        scriptw_ir::BuiltinEntryFactIr::Namespace(_) => {
                            guard_names.insert(fact.global_name());
                        }
                        scriptw_ir::BuiltinEntryFactIr::Function { function, .. } => {
                            if let Some(id) = StandardBuiltinId::from_function_id(function) {
                                guard_builtins.insert(id);
                            }
                        }
                        scriptw_ir::BuiltinEntryFactIr::GlobalThis => {}
                    }
                }
            }
        }
        let names = &reach.strings;
        let has_name = |key: &str| names.contains(key) || guard_names.contains(key);
        let has_class = reach.has_class
            || script.functions.iter().any(|f| {
                f.class_element_execution_kind != scriptw_ir::ClassElementExecutionKind::None
                    || f.is_derived_constructor
                    || f.class_instance_element_plan.is_some()
            });

        let has_async_fn = script.functions.iter().any(|f| {
            f.name != "$scriptw$module$realmImport"
                && matches!(
                    f.protocol.execution_kind(),
                    scriptw_ir::FunctionExecutionKind::Async
                        | scriptw_ir::FunctionExecutionKind::AsyncGenerator
                )
        });
        let has_generator_fn = script.functions.iter().any(|f| {
            !matches!(f.protocol, scriptw_ir::FunctionProtocolIr::ModuleActivation)
                && matches!(
                    f.protocol.execution_kind(),
                    scriptw_ir::FunctionExecutionKind::Generator
                        | scriptw_ir::FunctionExecutionKind::AsyncGenerator
                )
        });

        let dynamic_globals = script.top_level_this_uses > 0
            || !script.prepared_scripts.is_empty()
            || !script.prepared_dynamic_functions.is_empty()
            || reach.has_with
            || has_name("globalThis")
            || has_name("eval");

        let reflection_inspection = dynamic_globals
            || has_name("Reflect")
            || has_name("Proxy")
            || has_name("getOwnPropertyNames")
            || has_name("getOwnPropertyDescriptors")
            || has_name("getOwnPropertySymbols");

        let prune_methods = !reflection_inspection
            && match mode {
                WasiBuiltinPruning::Auto => !reach.has_computed_key,
                WasiBuiltinPruning::Static => true,
                WasiBuiltinPruning::Families | WasiBuiltinPruning::Full => false,
            };

        let guard_has_family = |pred: fn(BuiltinFamily) -> bool| {
            guard_builtins.iter().any(|&b| pred(classify_family(b)))
        };
        let uses_foreign_bytes = script.foreign_modules.functions().any(|(_, decl)| {
            decl.parameters()
                .iter()
                .any(|p| matches!(p, scriptw_ir::foreign::ForeignValueType::Bytes))
                || matches!(
                    decl.result(),
                    scriptw_ir::foreign::ForeignResultType::Bytes
                        | scriptw_ir::foreign::ForeignResultType::MemoryBuffer
                        | scriptw_ir::foreign::ForeignResultType::SharedBuffer
                )
        });
        let uses_foreign_async = script.foreign_modules.functions().any(|(_, decl)| {
            matches!(
                decl.mode(),
                scriptw_ir::foreign::ForeignFunctionMode::Asynchronous
            )
        });

        let uses_date =
            dynamic_globals || has_name("Date") || guard_has_family(|f| f == BuiltinFamily::Date);
        let uses_date_to_temporal_instant =
            uses_date && (!prune_methods || has_name("toTemporalInstant"));
        let uses_temporal = dynamic_globals
            || has_name("Temporal")
            || uses_date_to_temporal_instant
            || guard_has_family(|f| f == BuiltinFamily::Temporal);
        let uses_intl = dynamic_globals
            || has_name("Intl")
            || has_name("localeCompare")
            || has_name("toLocaleString")
            || has_name("toLocaleDateString")
            || has_name("toLocaleTimeString")
            || has_name("toLocaleLowerCase")
            || has_name("toLocaleUpperCase");
        let uses_regexp = dynamic_globals
            || reach.has_regexp_literal
            || has_name("RegExp")
            || has_name("match")
            || has_name("matchAll")
            || has_name("search")
            || guard_has_family(|f| f == BuiltinFamily::RegExp)
            || guard_builtins.iter().any(|b| {
                matches!(
                    b,
                    StandardBuiltinId::StringPrototypeMatch
                        | StandardBuiltinId::StringPrototypeMatchAll
                        | StandardBuiltinId::StringPrototypeSearch
                )
            });
        let uses_shadow_realm = dynamic_globals || has_name("ShadowRealm");
        let uses_disposable =
            dynamic_globals || has_name("DisposableStack") || has_name("AsyncDisposableStack");
        let uses_web_streams = dynamic_globals
            || has_name("ReadableStream")
            || has_name("AbortController")
            || has_name("AbortSignal")
            || has_name("EventTarget")
            || has_name("Event")
            || has_name("DOMException")
            || has_name("setTimeout")
            || has_name("clearTimeout");
        let uses_promise = dynamic_globals
            || has_async_fn
            || reach.has_dynamic_import
            || has_name("Promise")
            || has_name("fromAsync")
            || has_name("queueMicrotask")
            || uses_shadow_realm
            || uses_web_streams
            || uses_disposable
            || uses_foreign_async
            || guard_has_family(|f| f == BuiltinFamily::PromiseAsync)
            || script
                .module_entry_evaluation()
                .is_some_and(|_| has_async_fn);
        let uses_generator = dynamic_globals
            || has_generator_fn
            || guard_has_family(|f| f == BuiltinFamily::Generator);
        let uses_iterator = dynamic_globals || has_name("Iterator") || has_generator_fn;
        let uses_map = dynamic_globals || has_name("Map");
        let uses_set = dynamic_globals || has_name("Set");
        let uses_weak = dynamic_globals
            || has_name("WeakMap")
            || has_name("WeakSet")
            || has_name("WeakRef")
            || has_name("FinalizationRegistry");
        let uses_proxy =
            dynamic_globals || has_name("Proxy") || guard_has_family(|f| f == BuiltinFamily::Proxy);
        let uses_reflect = dynamic_globals || has_name("Reflect");
        let uses_atomics = dynamic_globals || has_name("Atomics");
        let uses_sab = dynamic_globals || uses_atomics || has_name("SharedArrayBuffer");
        let uses_dataview = dynamic_globals
            || has_name("DataView")
            || guard_has_family(|f| f == BuiltinFamily::DataView);
        let uses_text_decoder = dynamic_globals || has_name("TextDecoder");
        let uses_text_encoder = dynamic_globals || has_name("TextEncoder");
        let uses_bigint = dynamic_globals
            || reach.has_bigint_literal
            || has_name("BigInt")
            || has_name("BigInt64Array")
            || has_name("BigUint64Array")
            || uses_dataview
            || uses_temporal
            || guard_has_family(|f| {
                matches!(
                    f,
                    BuiltinFamily::BigInt
                        | BuiltinFamily::TypedArray(
                            TypedArrayFamily::BigInt64 | TypedArrayFamily::BigUint64
                        )
                )
            });
        let uses_math = dynamic_globals || has_name("Math");
        let uses_json = dynamic_globals || has_name("JSON");
        let uses_symbol = dynamic_globals || reach.has_symbol || has_name("Symbol");
        let uses_number = dynamic_globals
            || has_name("Number")
            || has_name("toFixed")
            || has_name("toExponential")
            || has_name("toPrecision");
        let uses_boolean = dynamic_globals || has_name("Boolean");

        let any_typed_array = dynamic_globals
            || [
                TypedArrayFamily::Int8,
                TypedArrayFamily::Uint8,
                TypedArrayFamily::Uint8Clamped,
                TypedArrayFamily::Int16,
                TypedArrayFamily::Uint16,
                TypedArrayFamily::Int32,
                TypedArrayFamily::Uint32,
                TypedArrayFamily::Float16,
                TypedArrayFamily::Float32,
                TypedArrayFamily::Float64,
                TypedArrayFamily::BigInt64,
                TypedArrayFamily::BigUint64,
            ]
            .into_iter()
            .any(|ta| has_name(ta.global_name()))
            || guard_has_family(|f| {
                matches!(
                    f,
                    BuiltinFamily::TypedArrayBase | BuiltinFamily::TypedArray(_)
                )
            });

        let uses_array_buffer = dynamic_globals
            || any_typed_array
            || uses_dataview
            || uses_sab
            || uses_text_decoder
            || uses_text_encoder
            || uses_web_streams
            || uses_foreign_bytes
            || has_name("ArrayBuffer");

        let mut push_host = |id: HostBuiltinId| {
            if !host_builtins.contains(&id) {
                host_builtins.push(id);
            }
        };
        if uses_disposable {
            push_host(HostBuiltinId::AsyncDisposableStackSyncDispose);
        }
        if uses_generator {
            push_host(HostBuiltinId::GeneratorFunctionConstructor);
        }
        if uses_promise {
            push_host(HostBuiltinId::AsyncFunctionConstructor);
        }
        if uses_generator && uses_promise {
            push_host(HostBuiltinId::AsyncGeneratorFunctionConstructor);
        }

        // URI codecs construct URIError on malformed input even when the
        // script only catches the exception and never names its constructor.
        let uses_uri_codec = [
            StandardBuiltinId::EncodeUri,
            StandardBuiltinId::EncodeUriComponent,
            StandardBuiltinId::DecodeUri,
            StandardBuiltinId::DecodeUriComponent,
        ]
        .into_iter()
        .any(|id| guard_builtins.contains(&id) || id.global_name().is_some_and(has_name));

        // An activation can materialize arguments even when no source
        // expression names it (for example a getter closing over a binding).
        // Its own @@iterator needs the realm's original Array.prototype.values.
        let mut uses_arguments_object = has_name("arguments")
            || !script.prepared_dynamic_functions.is_empty()
            || !script.prepared_scripts.is_empty();
        for function in &script.functions {
            if uses_arguments_object {
                break;
            }
            let plan = UserFunctionActivationPlan::in_program(function, audit.clone())?;
            let (_, binds_arguments) = plan.binding_storage();
            uses_arguments_object = binds_arguments;
        }

        let mut standard_builtins = Vec::new();
        for &builtin in StandardBuiltinId::all_functions() {
            if is_mandatory_core_builtin(builtin)
                || (uses_arguments_object && builtin == StandardBuiltinId::ArrayPrototypeValues)
                || guard_builtins.contains(&builtin)
                || (builtin == StandardBuiltinId::ObjectDefineProperty
                    && (has_class || has_name("defineProperty")))
            {
                standard_builtins.push(builtin);
                continue;
            }
            if !uses_intl
                && matches!(
                    builtin,
                    StandardBuiltinId::ArrayPrototypeToLocaleString
                        | StandardBuiltinId::DatePrototypeToLocaleString
                        | StandardBuiltinId::DatePrototypeToLocaleDateString
                        | StandardBuiltinId::DatePrototypeToLocaleTimeString
                        | StandardBuiltinId::NumberPrototypeToLocaleString
                        | StandardBuiltinId::BigIntPrototypeToLocaleString
                        | StandardBuiltinId::StringPrototypeLocaleCompare
                        | StandardBuiltinId::StringPrototypeToLocaleLowerCase
                        | StandardBuiltinId::StringPrototypeToLocaleUpperCase
                )
            {
                continue;
            }
            if !uses_regexp
                && matches!(
                    builtin,
                    StandardBuiltinId::StringPrototypeMatch
                        | StandardBuiltinId::StringPrototypeMatchAll
                        | StandardBuiltinId::StringPrototypeSearch
                )
            {
                continue;
            }
            if !uses_promise
                && matches!(
                    builtin,
                    StandardBuiltinId::AsyncIteratorPrototypeAsyncDispose
                        | StandardBuiltinId::AsyncIteratorPrototypeAsyncDisposeFulfilled
                )
            {
                continue;
            }
            if builtin == StandardBuiltinId::TemporalDurationFrom && uses_intl {
                standard_builtins.push(builtin);
                continue;
            }
            if matches!(
                builtin,
                StandardBuiltinId::ReflectOwnKeys
                    | StandardBuiltinId::ReflectGetOwnPropertyDescriptor
            ) && uses_promise
                && (!prune_methods || has_name("allKeyed") || has_name("allSettledKeyed"))
            {
                standard_builtins.push(builtin);
                continue;
            }
            let family = classify_family(builtin);
            let family_live = match family {
                BuiltinFamily::Temporal => uses_temporal,
                BuiltinFamily::Intl => uses_intl,
                BuiltinFamily::Date => uses_date,
                BuiltinFamily::RegExp => uses_regexp,
                BuiltinFamily::PromiseAsync => uses_promise,
                BuiltinFamily::Generator => uses_generator,
                BuiltinFamily::Iterator => uses_iterator,
                BuiltinFamily::Map => uses_map,
                BuiltinFamily::Set => uses_set,
                BuiltinFamily::Weak => uses_weak,
                BuiltinFamily::Proxy => uses_proxy,
                BuiltinFamily::Reflect => uses_reflect,
                BuiltinFamily::Atomics => uses_atomics,
                BuiltinFamily::SharedArrayBuffer => uses_sab,
                BuiltinFamily::DataView => uses_dataview,
                BuiltinFamily::ArrayBuffer => uses_array_buffer,
                BuiltinFamily::TypedArrayBase => {
                    any_typed_array
                        || uses_text_decoder
                        || uses_text_encoder
                        || uses_web_streams
                        || uses_foreign_bytes
                }
                BuiltinFamily::TypedArray(ta) => {
                    dynamic_globals
                        || has_name(ta.global_name())
                        || (ta == TypedArrayFamily::Uint8
                            && (uses_text_decoder
                                || uses_text_encoder
                                || uses_web_streams
                                || uses_foreign_bytes))
                }
                BuiltinFamily::TextDecoder => uses_text_decoder,
                BuiltinFamily::TextEncoder => uses_text_encoder,
                BuiltinFamily::WebStreamsAndEvents => uses_web_streams,
                BuiltinFamily::BigInt => uses_bigint,
                BuiltinFamily::Math => uses_math,
                BuiltinFamily::Json => uses_json,
                BuiltinFamily::ShadowRealm => uses_shadow_realm,
                BuiltinFamily::Disposable => uses_disposable,
                BuiltinFamily::Symbol => uses_symbol,
                BuiltinFamily::Number => uses_number,
                BuiltinFamily::Boolean => uses_boolean,
                BuiltinFamily::Array
                | BuiltinFamily::String
                | BuiltinFamily::Object
                | BuiltinFamily::Function => true,
                BuiltinFamily::Error => {
                    dynamic_globals
                        || builtin.global_name().is_some_and(has_name)
                        || (uses_uri_codec && builtin == StandardBuiltinId::URIErrorConstructor)
                }
                BuiltinFamily::GlobalHelper => {
                    dynamic_globals
                        || builtin.global_name().is_some_and(has_name)
                        || has_name(builtin.debug_name())
                }
            };
            if !family_live {
                continue;
            }

            if prune_methods {
                // Keep family constructors and mandatory iterator/protocol
                // entries; prune unreferenced prototype and static methods.
                if let Some(member) = builtin_method_property_name(builtin) {
                    let is_for_of_iterator_member = reach.has_for_of_or_spread
                        && (matches!(member, "next")
                            || (member == "values" && builtin != StandardBuiltinId::ObjectValues));
                    let keep_member = has_name(member)
                        || matches!(member, "toString" | "valueOf" | "constructor")
                        || builtin == StandardBuiltinId::ArrayPrototypeJoin
                        || is_for_of_iterator_member
                        || (uses_json && member == "toJSON")
                        || (uses_promise
                            && matches!(
                                member,
                                "then" | "catch" | "finally" | "resolve" | "reject"
                            ));
                    if !keep_member {
                        continue;
                    }
                } else {
                    // Internal helper/symbol builtins belonging to a live family:
                    // drop heavy internal helpers when their public method isn't referenced.
                    let debug = builtin.debug_name();
                    if builtin == StandardBuiltinId::StringConstructor
                        && !dynamic_globals
                        && !has_name("String")
                        && !has_name("constructor")
                    {
                        continue;
                    }
                    if builtin == StandardBuiltinId::FunctionPrototypeSymbolHasInstance
                        && !reach.has_instanceof
                        && !uses_symbol
                        && !has_name("hasInstance")
                    {
                        continue;
                    }
                    if debug.starts_with("Array.fromAsync") && !has_name("fromAsync") {
                        continue;
                    }
                    if debug.starts_with("Iterator zip helper ")
                        && !has_name("zip")
                        && !has_name("zipKeyed")
                    {
                        continue;
                    }
                    if debug.starts_with("Iterator flatMap helper ") && !has_name("flatMap") {
                        continue;
                    }
                    if debug.starts_with("Iterator concat helper ") && !has_name("concat") {
                        continue;
                    }
                    if debug.starts_with("Iterator filter helper ") && !has_name("filter") {
                        continue;
                    }
                    if debug.starts_with("Iterator map helper ") && !has_name("map") {
                        continue;
                    }
                    if debug.starts_with("Iterator take helper ") && !has_name("take") {
                        continue;
                    }
                    if debug.starts_with("Iterator drop helper ") && !has_name("drop") {
                        continue;
                    }
                    if debug.contains("[Symbol.iterator]")
                        && !reach.has_for_of_or_spread
                        && !has_name("iterator")
                        && !has_name("Symbol")
                    {
                        continue;
                    }
                    if debug.contains("[Symbol.asyncIterator]") && !uses_promise {
                        continue;
                    }
                }
            }

            standard_builtins.push(builtin);
        }

        // Number's two parser properties refer to the realm globals even
        // when there is no corresponding identifier read in the program.
        if standard_builtins.contains(&StandardBuiltinId::NumberConstructor) {
            for id in HostBuiltinId::every_realm_globals() {
                if !prune_methods || has_name(id.as_str()) {
                    push_host(id);
                }
            }
        }
        let uses_module_namespace = reach.has_module_namespace
            || reach.has_dynamic_import
            || standard_builtins.contains(&StandardBuiltinId::ShadowRealmConstructor);
        let uses_legacy_reflection = matches!(audit, ProgramLegacyReflectionAudit::Observable)
            || dynamic_globals
            || reflection_inspection
            || has_name("caller")
            || has_name("arguments");
        Ok(Self {
            standard_builtins,
            host_builtins,
            uses_module_namespace,
            uses_arguments_object,
            uses_legacy_reflection,
            optimize_for_size,
        })
    }
}

/// Summary of which optional builtin families are present in the compiled
/// standard-builtin set, used to stub unreachable runtime helpers.
pub(crate) struct CompiledBuiltinFeatures {
    pub(crate) regexp: bool,
    pub(crate) date: bool,
    pub(crate) temporal: bool,
    pub(crate) binary_data: bool,
    pub(crate) bigint: bool,
    pub(crate) proxy: bool,
    pub(crate) map: bool,
    pub(crate) set: bool,
    pub(crate) promise: bool,
    pub(crate) intl: bool,
}

impl CompiledBuiltinFeatures {
    pub(crate) fn from_builtins(compiled: &[StandardBuiltinId]) -> Self {
        let has = |id: StandardBuiltinId| compiled.contains(&id);
        let binary_data = compiled.iter().any(|b| {
            matches!(
                b,
                StandardBuiltinId::ArrayBufferConstructor
                    | StandardBuiltinId::SharedArrayBufferConstructor
                    | StandardBuiltinId::DataViewConstructor
                    | StandardBuiltinId::TypedArrayConstructor
            ) || matches!(
                b.debug_name(),
                "Int8Array"
                    | "Uint8Array"
                    | "Uint8ClampedArray"
                    | "Int16Array"
                    | "Uint16Array"
                    | "Int32Array"
                    | "Uint32Array"
                    | "Float16Array"
                    | "Float32Array"
                    | "Float64Array"
                    | "BigInt64Array"
                    | "BigUint64Array"
            )
        });
        Self {
            regexp: has(StandardBuiltinId::RegExpConstructor),
            date: has(StandardBuiltinId::DateConstructor),
            temporal: compiled
                .iter()
                .any(|b| b.debug_name().starts_with("Temporal")),
            binary_data,
            bigint: has(StandardBuiltinId::BigIntConstructor),
            proxy: has(StandardBuiltinId::ProxyConstructor),
            map: has(StandardBuiltinId::MapConstructor),
            set: has(StandardBuiltinId::SetConstructor),
            promise: has(StandardBuiltinId::PromiseConstructor),
            intl: has(StandardBuiltinId::IntlLocaleConstructor),
        }
    }
}

pub(crate) fn is_demand_prototype_live(
    demand: crate::heap::DemandPrototype,
    functions: &crate::planning::FunctionMetaRegistry,
) -> bool {
    use crate::heap::DemandPrototype;
    let has = |id: StandardBuiltinId| functions.get(&id.function_id()).is_some();
    let has_host = |id: HostBuiltinId| functions.get(&id.function_id()).is_some();
    match demand {
        // `Promise`, `Generator`, `GeneratorFunction`, and `AsyncFunction`
        // prototypes stay live because ES modules execute via resumable
        // generator/async entry machinery even when `Promise`/generators are
        // unused in user source, and pruned `R` compiles without module metadata.
        DemandPrototype::Iterator
        | DemandPrototype::ArrayIterator
        | DemandPrototype::StringIterator
        | DemandPrototype::Promise
        | DemandPrototype::Generator
        | DemandPrototype::GeneratorFunction
        | DemandPrototype::AsyncFunction => true,
        DemandPrototype::IteratorHelper | DemandPrototype::IteratorFromWrapper => {
            has(StandardBuiltinId::IteratorHelperNext) || has(StandardBuiltinId::IteratorFrom)
        }
        DemandPrototype::RegExpStringIterator => has(StandardBuiltinId::RegExpConstructor),
        DemandPrototype::MapIterator | DemandPrototype::Map => {
            has(StandardBuiltinId::MapConstructor)
        }
        DemandPrototype::SetIterator | DemandPrototype::Set => {
            has(StandardBuiltinId::SetConstructor)
        }
        DemandPrototype::AsyncIterator => has(StandardBuiltinId::PromiseConstructor),
        DemandPrototype::AsyncGeneratorFunction | DemandPrototype::AsyncGenerator => {
            has(StandardBuiltinId::AsyncGeneratorPrototypeNext)
                || has_host(HostBuiltinId::AsyncGeneratorFunctionConstructor)
        }
        DemandPrototype::WeakMap => has(StandardBuiltinId::WeakMapConstructor),
        DemandPrototype::WeakSet => has(StandardBuiltinId::WeakSetConstructor),
        DemandPrototype::WeakRef => has(StandardBuiltinId::WeakRefConstructor),
        DemandPrototype::FinalizationRegistry => {
            has(StandardBuiltinId::FinalizationRegistryConstructor)
        }
        DemandPrototype::AsyncDisposableStack => {
            has(StandardBuiltinId::AsyncDisposableStackConstructor)
        }
        DemandPrototype::DisposableStack => has(StandardBuiltinId::DisposableStackConstructor),
        DemandPrototype::AbortController => has(StandardBuiltinId::AbortControllerConstructor),
        DemandPrototype::EventTarget => has(StandardBuiltinId::EventTargetConstructor),
        DemandPrototype::Event => has(StandardBuiltinId::EventConstructor),
        DemandPrototype::AbortSignal => has(StandardBuiltinId::AbortSignalConstructor),
        DemandPrototype::TextEncoder => has(StandardBuiltinId::TextEncoderConstructor),
        DemandPrototype::TextDecoder => has(StandardBuiltinId::TextDecoderConstructor),
        DemandPrototype::Symbol => has(StandardBuiltinId::SymbolConstructor),
        DemandPrototype::BigInt => has(StandardBuiltinId::BigIntConstructor),
        DemandPrototype::ShadowRealm
        | DemandPrototype::AbstractModuleSource
        | DemandPrototype::ModuleSource => has(StandardBuiltinId::ShadowRealmConstructor),
        DemandPrototype::ReadableStream
        | DemandPrototype::ReadableStreamDefaultReader
        | DemandPrototype::ReadableByteStreamController => {
            has(StandardBuiltinId::ReadableStreamConstructor)
        }
    }
}

impl crate::emit::FunctionBuilder<'_> {
    /// Returns `true` unless compiling a heap-backed pruned runtime in which
    /// `id` was excluded. Always `true` for `BuiltinFilter::All` (shared `R`
    /// and ordinary `P`) so ordinary emission stays byte-identical.
    #[inline]
    pub(crate) fn has_standard_builtin(&self, id: StandardBuiltinId) -> bool {
        !self.uses_heap
            || self.runtime_bootstrap_plan.full_standard_globals
            || self.functions.get(&id.function_id()).is_some()
    }

    #[inline]
    pub(crate) fn has_proxy(&self) -> bool {
        self.has_standard_builtin(StandardBuiltinId::ProxyConstructor)
    }

    #[inline]
    pub(crate) fn has_bigint(&self) -> bool {
        self.has_standard_builtin(StandardBuiltinId::BigIntConstructor)
    }

    #[inline]
    pub(crate) fn has_regexp(&self) -> bool {
        self.has_standard_builtin(StandardBuiltinId::RegExpConstructor)
    }

    #[inline]
    pub(crate) fn has_temporal(&self) -> bool {
        !self.uses_heap
            || self.runtime_bootstrap_plan.full_standard_globals
            || self.functions.values().any(|meta| {
                meta.standard_builtin
                    .is_some_and(|b| classify_family(b) == BuiltinFamily::Temporal)
            })
    }

    #[inline]
    pub(crate) fn has_intl(&self) -> bool {
        !self.uses_heap
            || self.runtime_bootstrap_plan.full_standard_globals
            || self.functions.values().any(|meta| {
                meta.standard_builtin
                    .is_some_and(|b| classify_family(b) == BuiltinFamily::Intl)
            })
    }

    #[inline]
    pub(crate) fn has_typed_array(&self) -> bool {
        !self.uses_heap
            || self.runtime_bootstrap_plan.full_standard_globals
            || [
                StandardBuiltinId::TypedArrayConstructor,
                StandardBuiltinId::ArrayBufferConstructor,
                StandardBuiltinId::SharedArrayBufferConstructor,
                StandardBuiltinId::DataViewConstructor,
                StandardBuiltinId::Int8ArrayConstructor,
                StandardBuiltinId::Uint8ArrayConstructor,
                StandardBuiltinId::Uint8ClampedArrayConstructor,
                StandardBuiltinId::Int16ArrayConstructor,
                StandardBuiltinId::Uint16ArrayConstructor,
                StandardBuiltinId::Int32ArrayConstructor,
                StandardBuiltinId::Uint32ArrayConstructor,
                StandardBuiltinId::Float16ArrayConstructor,
                StandardBuiltinId::Float32ArrayConstructor,
                StandardBuiltinId::Float64ArrayConstructor,
                StandardBuiltinId::BigInt64ArrayConstructor,
                StandardBuiltinId::BigUint64ArrayConstructor,
                StandardBuiltinId::TextEncoderConstructor,
                StandardBuiltinId::TextDecoderConstructor,
                StandardBuiltinId::ReadableStreamConstructor,
            ]
            .into_iter()
            .any(|id| self.functions.get(&id.function_id()).is_some())
    }
}
