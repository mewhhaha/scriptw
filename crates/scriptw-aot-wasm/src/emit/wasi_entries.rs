//! WASI-only pruned runtime/program entry facades kept separate from the
//! canonical full-runtime assembly entries in `emit.rs`.

use super::*;

pub(crate) fn emit_runtime_module_with_filter(
    script: &ScriptIr,
    intl_selection: &scriptw_intl::IntlDataSelection,
    source_compilation_profile: crate::RuntimeSourceCompilationProfile,
    builtin_filter: &crate::builtin_pruning::BuiltinFilter,
    include_empty_dynamic_bodies: bool,
) -> Result<EmittedModule, EmitError> {
    let mut script = script.clone();
    if include_empty_dynamic_bodies {
        super::builtins::append_empty_dynamic_function_bodies(&mut script);
    }
    module_assembly::emit_script_module_with_filter(
        &script,
        ProgramLegacyReflectionAudit::Observable,
        ModuleKind::Runtime(source_compilation_profile),
        PromiseRejectionPolicy::default(),
        intl_selection,
        crate::profile::ProfileUse::None,
        ProgramPropertyAccess::Inline,
        builtin_filter,
    )
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn emit_program_module_with_filter(
    script: &ScriptIr,
    audit: ProgramLegacyReflectionAudit,
    kind: ModuleKind<'_>,
    promise_rejection_policy: PromiseRejectionPolicy,
    intl_selection: &scriptw_intl::IntlDataSelection,
    profile: crate::profile::ProfileUse,
    property_access: ProgramPropertyAccess,
    builtin_filter: &crate::builtin_pruning::BuiltinFilter,
) -> Result<EmittedModule, EmitError> {
    module_assembly::emit_script_module_with_filter(
        script,
        audit,
        kind,
        promise_rejection_policy,
        intl_selection,
        profile,
        property_access,
        builtin_filter,
    )
}

pub(crate) fn admit_standalone_primitive(
    script: &ScriptIr,
) -> Option<runtime_requirement::StandalonePrimitive> {
    runtime_requirement::StandalonePrimitive::admit(script)
}

pub(crate) fn admit_standalone_print(
    script: &ScriptIr,
) -> Option<runtime_requirement::StandalonePrint> {
    runtime_requirement::StandalonePrint::admit(script)
}

pub(crate) fn admit_standalone_runtime_free<'s>(
    script: &'s ScriptIr,
) -> Option<runtime_requirement::StandaloneAdmission<'s>> {
    runtime_requirement::StandaloneAdmission::new(script)
}

pub(crate) fn emit_standalone_for_wasi(
    standalone: &runtime_requirement::StandaloneAdmission<'_>,
    intl_selection: &scriptw_intl::IntlDataSelection,
) -> Result<EmittedModule, EmitError> {
    module_assembly::emit_script_module_with_filter(
        standalone.script(),
        ProgramLegacyReflectionAudit::Observable,
        ModuleKind::Standalone(standalone),
        PromiseRejectionPolicy::default(),
        intl_selection,
        crate::profile::ProfileUse::None,
        ProgramPropertyAccess::SharedAll,
        &crate::builtin_pruning::BuiltinFilter::All,
    )
}
