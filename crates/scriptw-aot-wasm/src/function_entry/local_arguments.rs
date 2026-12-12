//! One canonical body receives fixed argument lanes and optional projection inputs.

use super::*;
use crate::arguments_protocol::{
    sloppy_reflection_free_local_arguments, ClosedSloppyTransport, StrictArgumentsProjection,
    UnobservedSloppyArguments, UnobservedStrictArguments,
};
use crate::function_layout::LocalArgumentsFunctionIndex;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum LocalArgumentsArity {
    Narrow,
    Wide,
    Extended,
}

impl LocalArgumentsArity {
    pub(crate) const fn slot_count(self) -> usize {
        match self {
            Self::Narrow => 2,
            Self::Wide => 6,
            Self::Extended => 12,
        }
    }

    pub(crate) fn for_actuals(count: usize) -> Option<Self> {
        [Self::Narrow, Self::Wide, Self::Extended]
            .into_iter()
            .find(|arity| count <= arity.slot_count())
    }

    /// The wide ABI includes the actual count and a nullable original argv.
    /// A local call passes null and has at most six actuals. The adapter
    /// passes its original vector so it can forward any actual count.
    pub(crate) const fn projection_parameters(self) -> Option<(u32, u32)> {
        match self {
            Self::Narrow | Self::Extended => None,
            Self::Wide => {
                let argc = self.argument_parameters_end();
                Some((argc, argc + 1))
            }
        }
    }

    const fn argument_parameters_end(self) -> u32 {
        3 + self.slot_count() as u32
    }

    pub(super) const fn caller_realm_parameter(self) -> u32 {
        match self.projection_parameters() {
            Some((_, argv)) => argv + 1,
            None => self.argument_parameters_end(),
        }
    }

    fn signature(self) -> StaticSignature {
        match self {
            Self::Narrow => StaticSignature::LocalArgumentsFunction,
            Self::Wide => StaticSignature::WideLocalArgumentsFunction,
            Self::Extended => StaticSignature::ExtendedLocalArgumentsFunction,
        }
    }
}

/// The unobserved proof permits the small ABI to omit the actual count and
/// extra values. Counted entries keep the original argc and retain argv on
/// the vector route, including arguments beyond the formals.
#[derive(Debug, Clone)]
pub(crate) struct LocalArgumentsPlan {
    source: FunctionId,
    parameter_count: usize,
    arity: LocalArgumentsArity,
    needs_argument_snapshot: bool,
    binds_sloppy_this: bool,
}

#[derive(Clone, Copy)]
enum LocalArgumentsObservation {
    ClosedSloppy { binds_this: bool },
    Unobserved,
    Projected,
    DeferredLegacy { binds_this: bool },
}

/// These initializers cannot call user code or inspect the argument list.
pub(crate) fn plain_parameters_with_literal_defaults(params: &[FunctionParamIr]) -> bool {
    params.iter().all(|param| {
        !param.is_rest
            && param.bound_names() == [param.name.as_str()]
            && param.default_init.as_ref().is_none_or(|init| {
                matches!(
                    init.expr,
                    ExprIr::Null
                        | ExprIr::Undefined
                        | ExprIr::Boolean(_)
                        | ExprIr::Number(_)
                        | ExprIr::String(_)
                )
            })
    })
}

impl LocalArgumentsObservation {
    fn admit(source: &FunctionIr, transport: ClosedSloppyTransport) -> Option<Self> {
        let single_parameter_method = matches!(
            source.protocol,
            FunctionProtocolIr::ObjectMethod(FunctionExecutionKind::Ordinary)
        ) && source.params.len() == 1;
        if !(single_parameter_method
            || matches!(
                source.protocol,
                FunctionProtocolIr::OrdinaryCallAndConstruct | FunctionProtocolIr::Arrow
            ))
            || source.params.iter().any(|p| p.is_rest)
        {
            return None;
        }
        // Missing and explicitly undefined lanes both run the normal
        // parameter initializer. Only an unobserved strict argument list
        // can discard the distinction between those calls here.
        if source.params.iter().any(|p| p.default_init.is_some()) {
            if !source.strict || !plain_parameters_with_literal_defaults(&source.params) {
                return None;
            }
            return UnobservedStrictArguments::admit(source).map(|_| Self::Unobserved);
        }
        match transport {
            ClosedSloppyTransport::Local { binds_this } => {
                return Some(Self::ClosedSloppy { binds_this })
            }
            ClosedSloppyTransport::Vector => return None,
            ClosedSloppyTransport::Unaudited => {}
        }
        if UnobservedStrictArguments::admit(source).is_some()
            || sloppy_reflection_free_local_arguments(source)
        {
            Some(Self::Unobserved)
        } else if single_parameter_method {
            None
        } else if let Some(proof) = UnobservedSloppyArguments::admit(source)
            .filter(UnobservedSloppyArguments::admits_counted_transport)
        {
            Some(Self::DeferredLegacy {
                binds_this: proof.binds_this(),
            })
        } else {
            StrictArgumentsProjection::admit_local(source).map(|_| Self::Projected)
        }
    }

    fn needs_argument_snapshot(self) -> bool {
        !matches!(self, Self::Unobserved | Self::ClosedSloppy { .. })
    }

    fn admits_counted_narrow(self) -> bool {
        matches!(self, Self::DeferredLegacy { .. })
    }

    fn binds_sloppy_this(self) -> bool {
        matches!(
            self,
            Self::DeferredLegacy { binds_this: true } | Self::ClosedSloppy { binds_this: true }
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use scriptw_front::{parse, ParseOptions};
    use scriptw_ir::BuiltinEntryRoleIr;
    use std::sync::Arc;

    fn sloppy_function(source: &str) -> FunctionIr {
        let parsed = parse(source, ParseOptions::script()).unwrap();
        let lowered = scriptw_ir::lower(&parsed);
        assert!(lowered.is_wasm_supported(), "{:?}", lowered.diagnostics);
        lowered
            .script
            .unwrap()
            .functions
            .into_iter()
            .find(|function| function.name == "make")
            .expect("source function make")
    }

    #[test]
    fn deferred_legacy_keeps_the_count_and_only_binds_an_observed_receiver() {
        for (source, binds_this) in [
            ("function make(row) { return row.value; }", false),
            ("function make(next, row) { return next(row); }", false),
            ("function make(row) { return (() => row)(); }", false),
            (
                "function make(row) { return function() { return this.value; }; }",
                false,
            ),
            (
                "function make(fn) { return [fn.caller, fn.arguments]; }",
                false,
            ),
            (
                r#"
                function make(request) {
                    let query;
                    try { query = JSON.parse(request.body); }
                    catch (error) { return {status: 400}; }
                    return {status: 200, body: JSON.stringify(query)};
                }
                "#,
                false,
            ),
            ("function make() { return this.value; }", true),
            ("function make(row) { return () => this.value; }", true),
            ("function make(a,b,c,d,e,next) { return next(a); }", false),
            ("function make(a,a,next) { return next(a); }", false),
        ] {
            let function = sloppy_function(source);
            let plan = LocalArgumentsPlan::for_function(&function).expect(source);
            assert_eq!(
                plan.arity,
                if function.params.len() <= 2 {
                    LocalArgumentsArity::Narrow
                } else {
                    LocalArgumentsArity::Wide
                },
                "{source}"
            );
            assert!(plan.needs_argument_snapshot, "{source}");
            assert!(plan.projects_arguments(), "{source}");
            assert_eq!(plan.binds_sloppy_this, binds_this, "{source}");
        }
    }

    #[test]
    fn counted_sloppy_transport_declines_unsupported_argument_observation() {
        for source in [
            "function make(a,b,c,d,e,f,next) { return next(a); }",
            "function make(row) { return arguments[0]; }",
            "function make(row) { return () => arguments[0]; }",
            "function make(row) { return eval('this'); }",
            "function make(row) { with (row) { return value; } }",
            "function make({value}) { return value; }",
            "function make(row = this) { return row; }",
        ] {
            let function = sloppy_function(source);
            assert!(
                LocalArgumentsPlan::for_function(&function).is_none(),
                "{source}"
            );
        }
        let mut function = sloppy_function("function make(row) { return row.value; }");
        function
            .owned_env_bindings
            .iter_mut()
            .find(|binding| binding.name == "row")
            .expect("mapped parameter cell")
            .slot = 254;
        assert!(LocalArgumentsPlan::for_function(&function).is_none());
    }

    #[test]
    fn a_guard_pair_keeps_its_shared_snapshot_and_receiver_contract() {
        let mut guarded = sloppy_function("function make(row) { return row; }");
        let mut fallback = sloppy_function("function make(row) { return this.value; }");
        let guard_source = Arc::new(guarded.clone());
        fallback.id.push_str("$guard_test_fallback");
        guarded.builtin_entry = Some(BuiltinEntryRoleIr::Guarded {
            facts: Vec::new(),
            fallback: Arc::new(fallback.clone()),
        });
        fallback.builtin_entry = Some(BuiltinEntryRoleIr::Fallback {
            guarded: guard_source,
        });
        for body in [&guarded, &fallback] {
            let plan = LocalArgumentsPlan::for_function(body).expect("paired plan");
            // The narrower counted route requires both twins to have a
            // deferred legacy recipe. The unobservable guard body does not.
            assert_eq!(plan.arity, LocalArgumentsArity::Wide);
            assert!(plan.needs_argument_snapshot);
            assert!(plan.binds_sloppy_this);
        }
    }

    #[test]
    fn local_transport_keeps_the_existing_observer_proof_and_bounds_formals() {
        for (source, expected) in [
            (
                "let state=0; export function make(a,b) { state+=a.x; return b(state); }",
                true,
            ),
            ("export function make() { return this; }", true),
            ("export function make(a,b,c) { return a+b+c; }", true),
            ("export function make(a,b,c,d,e) { return a+e; }", true),
            ("export function make(a,b,c,d,e,f) { return a+f; }", false),
            (
                "export function make(a,b,c,d,e) { return arguments[4]; }",
                true,
            ),
            (
                "export function make(a,b,c,d,e,f) { return arguments[5]; }",
                true,
            ),
            (
                "export function make(a,b,c,d,e,f,g) { return arguments[6]; }",
                false,
            ),
            (
                "export function make(a,b,c,d,e) { return () => arguments[4]; }",
                false,
            ),
            ("export function make(a,b,c,d,e=1) { return e; }", true),
            ("export function make(a) { return arguments.length; }", true),
            (
                "export function make(a) { return () => arguments[0]; }",
                false,
            ),
            (
                "export function make(a) { return eval('arguments[0]'); }",
                false,
            ),
            ("export function make(...a) { return a[0]; }", false),
            ("export function make(a=1) { return a; }", true),
            (
                "export function make(a=1) { return arguments.length; }",
                false,
            ),
            (
                "export function make(a=arguments.length) { return a; }",
                false,
            ),
            (
                "export function make(a,b,c,d,e,f,g,h=false) { this.h=h; }",
                true,
            ),
            ("export function make(a,b,c,d,e,f,g) { return g; }", true),
            (
                "export function make(a,b,c,d,e,f,g,h,i,j,k,l) { return l; }",
                true,
            ),
            (
                "export function make(a,b,c,d,e,f,g,h,i,j,k,l,m) { return m; }",
                false,
            ),
            ("export async function make(a) { return a; }", false),
        ] {
            let parsed = parse(source, ParseOptions::module()).unwrap();
            let lowered = scriptw_ir::lower(&parsed);
            let script = lowered.script.as_ref().unwrap();
            let function = script
                .functions
                .iter()
                .find(|function| function.name == "make")
                .unwrap();
            assert_eq!(
                LocalArgumentsPlan::for_function(function).is_some(),
                expected,
                "{source}"
            );
        }
    }

    #[test]
    fn object_pattern_formals_take_one_local_slot_each_under_the_same_proof() {
        for (source, expected) in [
            (
                "export function make({id}) { return id; }",
                Some(LocalArgumentsArity::Narrow),
            ),
            (
                "export function make({id}, x) { return id + x; }",
                Some(LocalArgumentsArity::Narrow),
            ),
            // A body `var` of a bound name is the parameter's binding, not
            // an observer of the argument list.
            (
                "export function make({id}, x) { var id, x; return id + x; }",
                Some(LocalArgumentsArity::Narrow),
            ),
            (
                "export function make({a: {b}, ...others}, {c = 1}) { return b + c; }",
                Some(LocalArgumentsArity::Narrow),
            ),
            (
                "export function make({a}, b, {c}) { return a + b + c; }",
                Some(LocalArgumentsArity::Wide),
            ),
            (
                "export function make({a}, {b}, {c}, {d}, {e}) { return a + e; }",
                Some(LocalArgumentsArity::Wide),
            ),
            // The bound counts formals, not the names they bind.
            (
                "export function make({a, b, c, d, e, f}) { return a + f; }",
                Some(LocalArgumentsArity::Narrow),
            ),
            (
                "export function make({a}, {b}, {c}, {d}, {e}, {f}) { return a + f; }",
                None,
            ),
            (
                "export function make({id}, x) { return arguments[1]; }",
                None,
            ),
            ("export function make({id}, x) { return () => id; }", None),
            ("export function make({id} = {}, x) { return id; }", None),
            ("export function make({id}, ...x) { return id; }", None),
            ("export function make([id], x) { return id; }", None),
            ("export function make({id}, [x]) { return id; }", None),
        ] {
            let parsed = parse(source, ParseOptions::module()).unwrap();
            let lowered = scriptw_ir::lower(&parsed);
            let script = lowered.script.as_ref().unwrap();
            let function = script
                .functions
                .iter()
                .find(|function| function.name == "make")
                .unwrap();
            let plan = LocalArgumentsPlan::for_function(function);
            assert_eq!(plan.as_ref().map(|plan| plan.arity), expected, "{source}");
            if let Some(plan) = plan {
                assert_eq!(plan.parameter_count, function.params.len(), "{source}");
            }
        }
    }

    #[test]
    fn native_local_entry_is_closed_and_keeps_the_existing_runtime_prefix() {
        use crate::function_layout::{FunctionIndexLayout, ModuleEntryRole};
        use crate::runtime_artifact::ModuleKind;
        let original = FunctionIndexLayout::new(
            2,
            1,
            3,
            4,
            5,
            0,
            0,
            0,
            0,
            ModuleKind::Runtime(crate::RuntimeSourceCompilationProfile::Portable),
            ModuleEntryRole::RuntimeOnly,
        );
        let builtin = StandardBuiltinId::FunctionPrototypeSymbolHasInstance;
        assert!(original.native_local_arguments_index(builtin).is_none());
        let layout = original.with_standard_builtin_local_arguments(&[builtin]);
        assert_eq!(
            layout.first_program_index(),
            original.first_program_index() + 1
        );
        assert_eq!(layout.standard_index(0), original.standard_index(0));
        assert_eq!(layout.host_index(0), original.host_index(0));
        for candidate in StandardBuiltinId::all_functions() {
            assert_eq!(
                layout.native_local_arguments_index(*candidate).is_some(),
                *candidate == builtin
            );
        }
        let index = layout.native_local_arguments_index(builtin).unwrap();
        index.assert_body_index(original.first_program_index());
        let entry = PlannedLocalArgumentsEntry::native_builtin(builtin, index);
        assert!(!entry.is_source());
        assert_eq!(entry.arity(), LocalArgumentsArity::Narrow);
        assert!(entry.source_site_owner().is_err());
        let planned = PlannedFunctionEntry::standard_with_local_arguments(builtin, 3, Some(entry));
        assert_eq!(planned.protocol(), FunctionProtocolIr::OrdinaryCallOnly);
        assert!(!planned.has_source_activation());
    }
}

impl LocalArgumentsPlan {
    pub(crate) fn for_function(source: &FunctionIr) -> Option<Self> {
        Self::with_observations(source, |body| {
            LocalArgumentsObservation::admit(body, ClosedSloppyTransport::Unaudited)
        })
    }

    pub(crate) fn with_activations(
        source: &FunctionIr,
        activations: &std::collections::BTreeMap<
            FunctionId,
            crate::arguments_protocol::UserFunctionActivationPlan<'_>,
        >,
    ) -> Option<Self> {
        Self::with_observations(source, |body| {
            let activation = activations.get(&body.id)?;
            LocalArgumentsObservation::admit(
                activation.source(),
                activation.closed_sloppy_transport(),
            )
        })
    }

    fn with_observations(
        source: &FunctionIr,
        observe: impl Fn(&FunctionIr) -> Option<LocalArgumentsObservation>,
    ) -> Option<Self> {
        let parameter_count = source.params.len();
        let formal_arity = LocalArgumentsArity::for_actuals(parameter_count)?;
        let observation = observe(source)?;
        // A builtin entry guard tail-calls its fallback with the parameters
        // it received. Both bodies take the same layout and receiver contract.
        let partner_observation = match &source.builtin_entry {
            Some(pair) if pair.partner().strict == source.strict => observe(pair.partner())?,
            Some(_) => return None,
            None => observation,
        };
        let needs_argument_snapshot =
            observation.needs_argument_snapshot() || partner_observation.needs_argument_snapshot();
        let arity = if needs_argument_snapshot {
            if formal_arity == LocalArgumentsArity::Extended {
                return None;
            }
            if formal_arity == LocalArgumentsArity::Narrow
                && observation.admits_counted_narrow()
                && partner_observation.admits_counted_narrow()
            {
                LocalArgumentsArity::Narrow
            } else {
                LocalArgumentsArity::Wide
            }
        } else {
            // Preserve the existing admission decisions for shorter bodies.
            if parameter_count == 6 {
                return None;
            }
            formal_arity
        };
        Some(Self {
            source: source.id.clone(),
            parameter_count,
            arity,
            needs_argument_snapshot,
            binds_sloppy_this: observation.binds_sloppy_this()
                || partner_observation.binds_sloppy_this(),
        })
    }

    /// Inline planners that cannot preserve a projected or deferred argument
    /// snapshot must keep the original source entry.
    pub(crate) fn projects_arguments(&self) -> bool {
        self.needs_argument_snapshot
    }
}

#[derive(Debug, Clone)]
pub(crate) struct PlannedLocalArgumentsEntry {
    owner: LocalArgumentsOwner,
    index: LocalArgumentsFunctionIndex,
}

#[derive(Debug, Clone)]
enum LocalArgumentsOwner {
    Source {
        proof: LocalArgumentsPlan,
        name: String,
    },
    Native(NativeLocalArgumentsBuiltin),
}

/// Native algorithms use padded argument lanes (2 for Narrow, 6 for Wide).
/// EmbedAsyncContext needs the Wide count and original adapter vector. A
/// zero-argument call reads the context, a one-argument call writes it, and
/// the nine-argument request projection inspects values beyond the lanes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum NativeLocalArgumentsBuiltin {
    FunctionPrototypeSymbolHasInstance,
    ObjectGetPrototypeOf,
    ObjectHasOwn,
    ObjectKeys,
    ObjectValues,
    ObjectEntries,
    ObjectFromEntries,
    ObjectPrototypeHasOwnProperty,
    ArrayIsArray,
    ArrayPrototypeMap,
    ArrayPrototypeFilter,
    ArrayPrototypeEvery,
    ArrayPrototypeSome,
    ArrayPrototypeFind,
    ArrayPrototypeFindIndex,
    ArrayPrototypeForEach,
    ArrayPrototypeSlice,
    ArrayPrototypeSort,
    NumberIsFinite,
    NumberIsInteger,
    NumberIsNaN,
    NumberIsSafeInteger,
    NumberPrototypeToString,
    MathAbs,
    MathCeil,
    MathFloor,
    MathRound,
    MathSqrt,
    MathTrunc,
    StringPrototypeCharCodeAt,
    StringPrototypeIndexOf,
    StringPrototypeIncludes,
    StringPrototypeStartsWith,
    StringPrototypeEndsWith,
    StringPrototypeSlice,
    StringPrototypeSplit,
    StringPrototypeTrim,
    StringPrototypeToLowerCase,
    StringPrototypeToUpperCase,
    StringPrototypeReplace,
    StringPrototypeReplaceAll,
    DecodeUriComponent,
    EncodeUriComponent,
    JsonParse,
    JsonStringify,
    MapPrototypeGet,
    MapPrototypeHas,
    MapPrototypeSet,
    MapPrototypeDelete,
    SetPrototypeHas,
    SetPrototypeAdd,
    SetPrototypeDelete,
    WeakMapPrototypeGet,
    WeakMapPrototypeHas,
    WeakMapPrototypeSet,
    ObjectGetOwnPropertyDescriptor,
    DataViewPrototypeGetUint32,
    DataViewPrototypeGetFloat64,
    TypedArrayPrototypeBufferGetter,
    EmbedAsyncContext,
}

impl NativeLocalArgumentsBuiltin {
    /// Declaration order is the order of the common R suffix of local bodies.
    pub(crate) const ALL: [Self; 60] = [
        Self::FunctionPrototypeSymbolHasInstance,
        Self::ObjectGetPrototypeOf,
        Self::ObjectHasOwn,
        Self::ObjectKeys,
        Self::ObjectValues,
        Self::ObjectEntries,
        Self::ObjectFromEntries,
        Self::ObjectPrototypeHasOwnProperty,
        Self::ArrayIsArray,
        Self::ArrayPrototypeMap,
        Self::ArrayPrototypeFilter,
        Self::ArrayPrototypeEvery,
        Self::ArrayPrototypeSome,
        Self::ArrayPrototypeFind,
        Self::ArrayPrototypeFindIndex,
        Self::ArrayPrototypeForEach,
        Self::ArrayPrototypeSlice,
        Self::ArrayPrototypeSort,
        Self::NumberIsFinite,
        Self::NumberIsInteger,
        Self::NumberIsNaN,
        Self::NumberIsSafeInteger,
        Self::NumberPrototypeToString,
        Self::MathAbs,
        Self::MathCeil,
        Self::MathFloor,
        Self::MathRound,
        Self::MathSqrt,
        Self::MathTrunc,
        Self::StringPrototypeCharCodeAt,
        Self::StringPrototypeIndexOf,
        Self::StringPrototypeIncludes,
        Self::StringPrototypeStartsWith,
        Self::StringPrototypeEndsWith,
        Self::StringPrototypeSlice,
        Self::StringPrototypeSplit,
        Self::StringPrototypeTrim,
        Self::StringPrototypeToLowerCase,
        Self::StringPrototypeToUpperCase,
        Self::StringPrototypeReplace,
        Self::StringPrototypeReplaceAll,
        Self::DecodeUriComponent,
        Self::EncodeUriComponent,
        Self::JsonParse,
        Self::JsonStringify,
        Self::MapPrototypeGet,
        Self::MapPrototypeHas,
        Self::MapPrototypeSet,
        Self::MapPrototypeDelete,
        Self::SetPrototypeHas,
        Self::SetPrototypeAdd,
        Self::SetPrototypeDelete,
        Self::WeakMapPrototypeGet,
        Self::WeakMapPrototypeHas,
        Self::WeakMapPrototypeSet,
        Self::ObjectGetOwnPropertyDescriptor,
        Self::DataViewPrototypeGetUint32,
        Self::DataViewPrototypeGetFloat64,
        Self::TypedArrayPrototypeBufferGetter,
        Self::EmbedAsyncContext,
    ];

    pub(crate) const fn arity(self) -> LocalArgumentsArity {
        match self {
            Self::JsonStringify | Self::EmbedAsyncContext => LocalArgumentsArity::Wide,
            _ => LocalArgumentsArity::Narrow,
        }
    }

    pub(crate) const fn builtin(self) -> StandardBuiltinId {
        match self {
            Self::FunctionPrototypeSymbolHasInstance => {
                StandardBuiltinId::FunctionPrototypeSymbolHasInstance
            }
            Self::ObjectGetPrototypeOf => StandardBuiltinId::ObjectGetPrototypeOf,
            Self::ObjectHasOwn => StandardBuiltinId::ObjectHasOwn,
            Self::ObjectKeys => StandardBuiltinId::ObjectKeys,
            Self::ObjectValues => StandardBuiltinId::ObjectValues,
            Self::ObjectEntries => StandardBuiltinId::ObjectEntries,
            Self::ObjectFromEntries => StandardBuiltinId::ObjectFromEntries,
            Self::ObjectPrototypeHasOwnProperty => StandardBuiltinId::ObjectPrototypeHasOwnProperty,
            Self::ArrayIsArray => StandardBuiltinId::ArrayIsArray,
            Self::ArrayPrototypeMap => StandardBuiltinId::ArrayPrototypeMap,
            Self::ArrayPrototypeFilter => StandardBuiltinId::ArrayPrototypeFilter,
            Self::ArrayPrototypeEvery => StandardBuiltinId::ArrayPrototypeEvery,
            Self::ArrayPrototypeSome => StandardBuiltinId::ArrayPrototypeSome,
            Self::ArrayPrototypeFind => StandardBuiltinId::ArrayPrototypeFind,
            Self::ArrayPrototypeFindIndex => StandardBuiltinId::ArrayPrototypeFindIndex,
            Self::ArrayPrototypeForEach => StandardBuiltinId::ArrayPrototypeForEach,
            Self::ArrayPrototypeSlice => StandardBuiltinId::ArrayPrototypeSlice,
            Self::ArrayPrototypeSort => StandardBuiltinId::ArrayPrototypeSort,
            Self::NumberIsFinite => StandardBuiltinId::NumberIsFinite,
            Self::NumberIsInteger => StandardBuiltinId::NumberIsInteger,
            Self::NumberIsNaN => StandardBuiltinId::NumberIsNaN,
            Self::NumberIsSafeInteger => StandardBuiltinId::NumberIsSafeInteger,
            Self::NumberPrototypeToString => StandardBuiltinId::NumberPrototypeToString,
            Self::MathAbs => StandardBuiltinId::MathAbs,
            Self::MathCeil => StandardBuiltinId::MathCeil,
            Self::MathFloor => StandardBuiltinId::MathFloor,
            Self::MathRound => StandardBuiltinId::MathRound,
            Self::MathSqrt => StandardBuiltinId::MathSqrt,
            Self::MathTrunc => StandardBuiltinId::MathTrunc,
            Self::StringPrototypeCharCodeAt => StandardBuiltinId::StringPrototypeCharCodeAt,
            Self::StringPrototypeIndexOf => StandardBuiltinId::StringPrototypeIndexOf,
            Self::StringPrototypeIncludes => StandardBuiltinId::StringPrototypeIncludes,
            Self::StringPrototypeStartsWith => StandardBuiltinId::StringPrototypeStartsWith,
            Self::StringPrototypeEndsWith => StandardBuiltinId::StringPrototypeEndsWith,
            Self::StringPrototypeSlice => StandardBuiltinId::StringPrototypeSlice,
            Self::StringPrototypeSplit => StandardBuiltinId::StringPrototypeSplit,
            Self::StringPrototypeTrim => StandardBuiltinId::StringPrototypeTrim,
            Self::StringPrototypeToLowerCase => StandardBuiltinId::StringPrototypeToLowerCase,
            Self::StringPrototypeToUpperCase => StandardBuiltinId::StringPrototypeToUpperCase,
            Self::StringPrototypeReplace => StandardBuiltinId::StringPrototypeReplace,
            Self::StringPrototypeReplaceAll => StandardBuiltinId::StringPrototypeReplaceAll,
            Self::DecodeUriComponent => StandardBuiltinId::DecodeUriComponent,
            Self::EncodeUriComponent => StandardBuiltinId::EncodeUriComponent,
            Self::JsonParse => StandardBuiltinId::JsonParse,
            Self::JsonStringify => StandardBuiltinId::JsonStringify,
            Self::MapPrototypeGet => StandardBuiltinId::MapPrototypeGet,
            Self::MapPrototypeHas => StandardBuiltinId::MapPrototypeHas,
            Self::MapPrototypeSet => StandardBuiltinId::MapPrototypeSet,
            Self::MapPrototypeDelete => StandardBuiltinId::MapPrototypeDelete,
            Self::SetPrototypeHas => StandardBuiltinId::SetPrototypeHas,
            Self::SetPrototypeAdd => StandardBuiltinId::SetPrototypeAdd,
            Self::SetPrototypeDelete => StandardBuiltinId::SetPrototypeDelete,
            Self::WeakMapPrototypeGet => StandardBuiltinId::WeakMapPrototypeGet,
            Self::WeakMapPrototypeHas => StandardBuiltinId::WeakMapPrototypeHas,
            Self::WeakMapPrototypeSet => StandardBuiltinId::WeakMapPrototypeSet,
            Self::ObjectGetOwnPropertyDescriptor => {
                StandardBuiltinId::ObjectGetOwnPropertyDescriptor
            }
            Self::DataViewPrototypeGetUint32 => StandardBuiltinId::DataViewPrototypeGetUint32,
            Self::DataViewPrototypeGetFloat64 => StandardBuiltinId::DataViewPrototypeGetFloat64,
            Self::TypedArrayPrototypeBufferGetter => {
                StandardBuiltinId::TypedArrayPrototypeBufferGetter
            }
            Self::EmbedAsyncContext => StandardBuiltinId::EmbedAsyncContext,
        }
    }

    pub(crate) fn admits(builtin: Option<StandardBuiltinId>) -> bool {
        builtin.and_then(Self::from_builtin).is_some()
    }

    pub(crate) fn from_builtin_option(builtin: Option<StandardBuiltinId>) -> Option<Self> {
        builtin.and_then(Self::from_builtin)
    }

    pub(crate) fn from_builtin(builtin: StandardBuiltinId) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|candidate| candidate.builtin() == builtin)
    }

    pub(crate) const fn position(self) -> u32 {
        self as u32
    }
}

impl PlannedLocalArgumentsEntry {
    pub(crate) fn new(
        source: &FunctionIr,
        proof: LocalArgumentsPlan,
        index: LocalArgumentsFunctionIndex,
    ) -> Self {
        let entry = Self {
            owner: LocalArgumentsOwner::Source {
                proof,
                name: source.name.clone(),
            },
            index,
        };
        entry.require_source(source);
        entry
    }

    pub(crate) fn native_builtin(
        builtin: StandardBuiltinId,
        index: LocalArgumentsFunctionIndex,
    ) -> Self {
        let native = NativeLocalArgumentsBuiltin::from_builtin(builtin)
            .expect("native local entry belongs to the closed admitted set");
        Self {
            owner: LocalArgumentsOwner::Native(native),
            index,
        }
    }

    pub(super) fn require_builtin(&self, builtin: StandardBuiltinId) {
        let LocalArgumentsOwner::Native(native) = self.owner else {
            panic!("source local arguments proof cannot authorize a native body");
        };
        assert_eq!(native.builtin(), builtin);
    }

    pub(crate) fn is_source(&self) -> bool {
        matches!(self.owner, LocalArgumentsOwner::Source { .. })
    }

    pub(super) fn require_source(&self, source: &FunctionIr) {
        let LocalArgumentsOwner::Source { proof, .. } = &self.owner else {
            panic!("native local arguments proof cannot authorize a source body");
        };
        assert_eq!(
            proof.source, source.id,
            "local arguments proof belongs to its source"
        );
        assert_eq!(
            proof.parameter_count,
            source.params.len(),
            "local arguments proof retains its formal list"
        );
    }

    pub(crate) fn arity(&self) -> LocalArgumentsArity {
        match &self.owner {
            LocalArgumentsOwner::Source { proof, .. } => proof.arity,
            LocalArgumentsOwner::Native(native) => native.arity(),
        }
    }

    pub(crate) fn slot_count(&self) -> usize {
        self.arity().slot_count()
    }

    pub(super) fn needs_argument_snapshot(&self) -> bool {
        match &self.owner {
            LocalArgumentsOwner::Source { proof, .. } => proof.needs_argument_snapshot,
            LocalArgumentsOwner::Native(native) => {
                *native == NativeLocalArgumentsBuiltin::EmbedAsyncContext
            }
        }
    }

    pub(crate) fn counted_narrow_formals(&self) -> Option<usize> {
        match &self.owner {
            LocalArgumentsOwner::Source { proof, .. }
                if proof.arity == LocalArgumentsArity::Narrow && proof.needs_argument_snapshot =>
            {
                Some(proof.parameter_count)
            }
            _ => None,
        }
    }

    // Counted narrow bodies use the distinct 8-parameter CountedNarrowFunction
    // signature: fast calls pass argc in 0..=2 at param 2, newTarget at 3, and
    // arg0/arg1 at 4/5. The argv adapter passes this sentinel (-1) at param 2,
    // the nullable ValueArray vector at 3, newTarget at 4, and undefined at 5.
    pub(crate) const COUNTED_NARROW_VECTOR: i32 = -1;

    pub(crate) fn binds_sloppy_this(&self) -> bool {
        match &self.owner {
            LocalArgumentsOwner::Source { proof, .. } => proof.binds_sloppy_this,
            LocalArgumentsOwner::Native(_) => false,
        }
    }

    pub(crate) fn signature(&self) -> StaticSignature {
        if self.counted_narrow_formals().is_some() {
            StaticSignature::CountedNarrowFunction
        } else {
            self.arity().signature()
        }
    }

    pub(super) fn caller_realm_parameter(&self) -> u32 {
        if self.counted_narrow_formals().is_some() {
            6
        } else {
            self.arity().caller_realm_parameter()
        }
    }

    pub(super) fn program_parameter(&self) -> u32 {
        self.caller_realm_parameter() + 1
    }

    pub(crate) fn identity(&self) -> FunctionIdentity {
        match &self.owner {
            LocalArgumentsOwner::Source { proof, name } => FunctionIdentity::Script {
                id: proof.source.clone(),
                name: name.clone(),
            },
            LocalArgumentsOwner::Native(native) => {
                FunctionIdentity::StandardBuiltin(native.builtin())
            }
        }
    }

    pub(super) fn adapter_identity(&self) -> FunctionIdentity {
        match &self.owner {
            LocalArgumentsOwner::Source { proof, name } => {
                FunctionIdentity::LocalArgumentsAdapter {
                    id: proof.source.clone(),
                    name: name.clone(),
                }
            }
            LocalArgumentsOwner::Native(native) => {
                FunctionIdentity::NativeLocalArgumentsAdapter(native.builtin())
            }
        }
    }

    pub(crate) fn source_site_owner(&self) -> Result<u32, EmitError> {
        if !self.is_source() {
            return Err(EmitError::unsupported(
                "native local entry cannot own a program source site",
            ));
        }
        self.index.source_site_owner()
    }

    pub(crate) fn assert_body_index(&self, actual: u32) {
        self.index.assert_body_index(actual);
    }

    pub(crate) fn emit_ref_func(&self, function: &mut Function) {
        self.index.emit_ref_func(function);
    }

    pub(crate) fn emit_direct_call_instruction(&self, function: &mut Function) {
        self.index.emit_call(function);
    }

    pub(crate) fn emit_return_call_instruction(&self, function: &mut Function) {
        self.index.emit_return_call(function);
    }
}
