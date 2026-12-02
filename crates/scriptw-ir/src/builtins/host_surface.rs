use super::{HostBuiltinExposure, HostBuiltinId, HostBuiltinSurface};
use crate::{DynamicSourceIntrinsic, HostSurfacePolicy};

impl HostBuiltinExposure {
    pub(super) const fn realm_scope(self) -> super::HostBuiltinRealmScope {
        match self {
            Self::EcmaGlobal => super::HostBuiltinRealmScope::EveryRealm,
            Self::ProductExtension | Self::Test262Capability => {
                super::HostBuiltinRealmScope::EntryRealmOnly
            }
        }
    }
}

impl HostSurfacePolicy {
    pub const fn allows(self, builtin: HostBuiltinId) -> bool {
        let HostBuiltinSurface::Global(exposure) = builtin.surface() else {
            return false;
        };
        match self {
            Self::Product => match exposure {
                HostBuiltinExposure::EcmaGlobal | HostBuiltinExposure::ProductExtension => true,
                HostBuiltinExposure::Test262Capability => false,
            },
            Self::Test262 => match exposure {
                HostBuiltinExposure::EcmaGlobal
                | HostBuiltinExposure::ProductExtension
                | HostBuiltinExposure::Test262Capability => true,
            },
        }
    }

    pub fn global_builtins(self) -> impl Iterator<Item = HostBuiltinId> {
        HostBuiltinId::global_builtins().filter(move |builtin| self.allows(*builtin))
    }

    pub fn resolve_global(self, name: &str) -> Option<HostBuiltinId> {
        HostBuiltinId::from_global_name(name).filter(|builtin| self.allows(*builtin))
    }

    /// Resolves host callables requiring dynamic-source capability accounting
    /// when lowering retains their identity.
    pub fn resolve_dynamic_source_intrinsic(self, name: &str) -> Option<DynamicSourceIntrinsic> {
        self.resolve_global(name)
            .and_then(|builtin| DynamicSourceIntrinsic::from_function_id(&builtin.function_id()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn policy_is_the_authority_for_test262_globals() {
        assert_eq!(HostBuiltinId::ALL.len(), 24);
        assert_eq!(HostBuiltinId::global_builtins().count(), 19);
        assert_eq!(
            HostBuiltinId::ALL
                .iter()
                .filter(|builtin| builtin.global_name().is_none())
                .count(),
            5,
        );
        for builtin in [
            HostBuiltinId::Print,
            HostBuiltinId::Gc,
            HostBuiltinId::ParseInt,
        ] {
            assert_eq!(
                HostSurfacePolicy::Product.resolve_global(builtin.as_str()),
                Some(builtin)
            );
            assert_eq!(
                HostSurfacePolicy::Test262.resolve_global(builtin.as_str()),
                Some(builtin)
            );
        }

        assert_eq!(
            HostSurfacePolicy::Product.resolve_global(HostBuiltinId::CreateRealm.as_str()),
            None
        );
        assert_eq!(
            HostSurfacePolicy::Test262.resolve_global(HostBuiltinId::CreateRealm.as_str()),
            Some(HostBuiltinId::CreateRealm)
        );
        assert_eq!(
            HostSurfacePolicy::Product
                .resolve_global(HostBuiltinId::GetAbstractModuleSource.as_str()),
            None
        );
        assert_eq!(
            HostSurfacePolicy::Test262
                .resolve_global(HostBuiltinId::GetAbstractModuleSource.as_str()),
            Some(HostBuiltinId::GetAbstractModuleSource)
        );
        for builtin in [
            HostBuiltinId::HTMLDDA,
            HostBuiltinId::GeneratorFunctionConstructor,
            HostBuiltinId::AsyncFunctionConstructor,
            HostBuiltinId::AsyncGeneratorFunctionConstructor,
            HostBuiltinId::AsyncDisposableStackSyncDispose,
        ] {
            assert!(!HostSurfacePolicy::Test262.allows(builtin));
            assert!(HostSurfacePolicy::Product
                .resolve_global(builtin.as_str())
                .is_none());
            assert!(HostSurfacePolicy::Test262
                .resolve_global(builtin.as_str())
                .is_none());
        }

        let realm_eval = DynamicSourceIntrinsic::RealmEvalScript;
        let name = HostBuiltinId::RealmEvalScript
            .global_name()
            .expect("realm eval must have its internal harness name");
        assert_eq!(
            HostBuiltinId::from_global_name(name),
            Some(HostBuiltinId::RealmEvalScript),
        );
        assert_eq!(
            HostBuiltinId::from_function_id(realm_eval.function_id()),
            Some(HostBuiltinId::RealmEvalScript),
        );
        assert_eq!(
            HostSurfacePolicy::Product.resolve_dynamic_source_intrinsic(name),
            None
        );
        assert_eq!(
            HostSurfacePolicy::Test262.resolve_dynamic_source_intrinsic(name),
            Some(realm_eval),
        );
    }
}
