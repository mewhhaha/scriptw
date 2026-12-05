//! Filtered assembly entry used only by WASI pruned module compilation.

use super::*;

#[allow(clippy::too_many_arguments)]
pub(crate) fn emit_script_module_with_filter(
    script: &ScriptIr,
    audit: ProgramLegacyReflectionAudit,
    kind: ModuleKind<'_>,
    promise_rejection_policy: PromiseRejectionPolicy,
    intl_selection: &IntlDataSelection,
    profile: crate::profile::ProfileUse,
    property_access: ProgramPropertyAccess,
    builtin_filter: &crate::builtin_pruning::BuiltinFilter,
) -> Result<EmittedModule, EmitError> {
    emit_script_module_with_factory(
        script,
        audit,
        kind,
        promise_rejection_policy,
        intl_selection,
        None,
        None,
        profile,
        property_access,
        builtin_filter,
    )
}
