use super::*;
use crate::environment_identifier::IdentifierReferenceFallbackIr;

/// A saved primitive keeps its value domain across later RHS suspensions;
/// heap-bearing operands fall back to unknown because a missing tracked shape
/// otherwise implies ordinary String conversion to the coercion analyser.
fn retained_declarative_old_value_info(binding: &BindingInfo) -> ValueInfo {
    if binding.initialization == Initialization::Initialized
        && binding.possible_kinds.is_subset_of(KindSet::PRIMITIVE_ONLY)
    {
        return ValueInfo {
            kind: binding.kind,
            possible_kinds: binding.possible_kinds,
            heap_shape: None,
            function_targets: FunctionTargetKnowledge::none(),
        };
    }
    unknown_runtime_value_info()
}

enum RetainedIdentifierTargetStorage {
    /// Static mutable initialized Declarative Environment Record binding (no
    /// runtime identifier environment, no preceding `with`, not an unshadowed
    /// script global, not `const`, not TDZ). `ResolveBinding` cannot change
    /// across RHS suspension, so no `EnvironmentIdentifierReferenceRecord` or
    /// retirement slot is needed.
    DirectDeclarative { binding: BindingInfo },
    /// General Reference capture retaining an `EnvironmentIdentifierReferenceRecord`
    /// across suspension for `with`/global/`eval`/`const`/TDZ targets.
    Captured {
        reference: CapturedIdentifierReferenceIr,
        static_declarative: Option<BindingInfo>,
    },
}

/// The selected Record or cell remains rooted separately from any old JS value.
#[must_use = "the retained Identifier Reference must supply the later PutValue or be released"]
pub(super) struct RetainedGeneratorIdentifierTarget {
    name: String,
    storage: RetainedIdentifierTargetStorage,
}

/// Compound/logical assignment owns GetValue; a write-only target cannot read it.
#[must_use = "the retained Identifier Reference must supply the later PutValue or be released"]
pub(super) struct RetainedGeneratorIdentifierReference {
    target: RetainedGeneratorIdentifierTarget,
    old_value: String,
    old_value_info: ValueInfo,
}

impl RetainedGeneratorIdentifierTarget {
    fn direct_mutable_declarative(
        lowerer: &ScriptLowerer<'_>,
        name: &str,
    ) -> Option<BindingInfo> {
        if lowerer.uses_runtime_identifier_environment()
            || lowerer.is_unshadowed_script_global_binding(name)
        {
            return None;
        }
        let (binding, location) = lowerer.lookup_binding_with_location(name)?;
        let position = lowerer.declarative_binding_position(&binding, location);
        if lowerer
            .with_environment_chain
            .select_preceding(Some(position))
            .is_some()
        {
            return None;
        }
        if lowerer
            .captured_binding_positions
            .contains_key(&binding.storage_name)
        {
            return None;
        }
        if binding.mode == BindingMode::Const || binding.initialization != Initialization::Initialized
        {
            return None;
        }
        Some(binding)
    }

    fn locate(
        lowerer: &mut ScriptLowerer<'_>,
        prefix: &mut Vec<StatementIr>,
        name: String,
        access: IdentifierReferenceCaptureAccess,
    ) -> (Self, Option<TypedExpr>) {
        if let Some(binding) = Self::direct_mutable_declarative(lowerer, &name) {
            let value = match access {
                IdentifierReferenceCaptureAccess::WriteOnly => None,
                IdentifierReferenceCaptureAccess::ReadBeforeRhs => {
                    let info = retained_declarative_old_value_info(&binding);
                    Some(TypedExpr::from_info(
                        info,
                        ExprIr::Identifier(binding.storage_name.clone()),
                    ))
                }
            };
            return (
                Self {
                    name,
                    storage: RetainedIdentifierTargetStorage::DirectDeclarative { binding },
                },
                value,
            );
        }
        let storage = lowerer.alloc_suspension_owned_binding(
            CapturedIdentifierReferenceIr::SLOT_HINT,
            ValueInfo::undefined(),
        );
        prefix.push(StatementIr::Lexical {
            mode: BindingMode::Let,
            name: storage.clone(),
            init: TypedExpr::undefined(),
        });
        let reference = CapturedIdentifierReferenceIr::new(storage);
        let mut static_declarative = None;
        let capture = if lowerer.uses_runtime_identifier_environment() {
            IdentifierReferenceCaptureIr::runtime(reference.clone(), access)
        } else {
            let located = lowerer
                .lookup_binding_with_location(&name)
                .filter(|_| !lowerer.is_unshadowed_script_global_binding(&name));
            let position = located.as_ref().map(|(binding, location)| {
                lowerer.declarative_binding_position(binding, *location)
            });
            // ResolveBinding retains the actual cell without testing its TDZ.
            // ReadBeforeRhs tests it at GetValue; WriteOnly waits for PutValue.
            let fallback = match &located {
                Some((binding, _)) => {
                    IdentifierReferenceFallbackIr::declarative(binding.storage_name.clone())
                }
                None => IdentifierReferenceFallbackIr::global(),
            };
            if let Some(objects) = lowerer.with_environment_chain.select_preceding(position) {
                let selection = lowerer
                    .with_environment_reference_plan(name.clone(), objects)
                    .select_binding_object();
                IdentifierReferenceCaptureIr::with_object(
                    reference.clone(),
                    selection,
                    fallback,
                    access,
                )
            } else {
                if let Some((binding, _)) = located {
                    static_declarative = Some(binding);
                }
                IdentifierReferenceCaptureIr::located(reference.clone(), fallback, access)
            }
        };
        let value = lowerer.environment_identifier(
            name.clone(),
            EnvironmentIdentifierOperationIr::CaptureAssignmentReference { capture },
        );
        (
            Self {
                name,
                storage: RetainedIdentifierTargetStorage::Captured {
                    reference,
                    static_declarative,
                },
            },
            Some(value),
        )
    }

    fn static_declarative_binding(&self) -> Option<&BindingInfo> {
        match &self.storage {
            RetainedIdentifierTargetStorage::DirectDeclarative { binding } => Some(binding),
            RetainedIdentifierTargetStorage::Captured {
                static_declarative, ..
            } => static_declarative.as_ref(),
        }
    }

    pub(super) fn may_invoke_property_hooks(&self) -> bool {
        self.static_declarative_binding().is_none()
    }

    pub(super) fn capture_write_only(
        lowerer: &mut ScriptLowerer<'_>,
        prefix: &mut Vec<StatementIr>,
        name: String,
    ) -> Self {
        let (target, capture) = Self::locate(
            lowerer,
            prefix,
            name,
            IdentifierReferenceCaptureAccess::WriteOnly,
        );
        if let Some(capture) = capture {
            prefix.push(StatementIr::Expression(capture));
        }
        target
    }

    fn update_static_declarative_scope_facts(
        lowerer: &mut ScriptLowerer<'_>,
        name: &str,
        info: &ValueInfo,
    ) {
        let binding_info = match lowerer.lookup_binding(name) {
            Some(binding)
                if binding.mode != BindingMode::Var
                    && binding.kind != ValueKind::Dynamic
                    && binding.kind != ValueKind::Undefined
                    && info.kind != binding.kind =>
            {
                lowerer.merge_value_infos(
                    ValueInfo {
                        kind: binding.kind,
                        possible_kinds: binding.possible_kinds,
                        heap_shape: binding.heap_shape,
                        function_targets: binding.function_targets,
                    },
                    info.clone(),
                )
            }
            _ => info.clone(),
        };
        lowerer.set_binding_value_info(name, binding_info);
    }

    pub(super) fn put_value(self, lowerer: &mut ScriptLowerer<'_>, value: TypedExpr) -> TypedExpr {
        let mut info = value.value_info();
        match self.storage {
            RetainedIdentifierTargetStorage::DirectDeclarative { binding } => {
                Self::update_static_declarative_scope_facts(lowerer, &self.name, &info);
                TypedExpr::from_info(
                    info,
                    ExprIr::AssignIdentifier {
                        name: binding.storage_name,
                        value: Box::new(value),
                    },
                )
            }
            RetainedIdentifierTargetStorage::Captured {
                reference,
                static_declarative,
            } => {
                if let Some(static_binding) = static_declarative {
                    if static_binding.mode != BindingMode::Const {
                        Self::update_static_declarative_scope_facts(lowerer, &self.name, &info);
                    }
                } else {
                    // An Object Environment setter may mutate the returned RHS object.
                    // PutValue preserves its whole value and kind, not its heap facts.
                    info.heap_shape = None;
                    if let Some(binding) = lowerer
                        .lookup_binding(&self.name)
                        .filter(|_| !lowerer.is_unshadowed_script_global_binding(&self.name))
                    {
                        if binding.mode != BindingMode::Const {
                            let written =
                                if info.possible_kinds.is_subset_of(KindSet::PRIMITIVE_ONLY) {
                                    info.clone()
                                } else {
                                    unknown_runtime_value_info()
                                };
                            let joined = lowerer.merge_value_infos(
                                ValueInfo {
                                    kind: binding.kind,
                                    possible_kinds: binding.possible_kinds,
                                    heap_shape: binding.heap_shape,
                                    function_targets: binding.function_targets,
                                },
                                written,
                            );
                            lowerer.set_binding_value_info(&self.name, joined);
                        }
                    }
                }
                let write = lowerer.environment_identifier(
                    self.name,
                    EnvironmentIdentifierOperationIr::PutCapturedReference {
                        reference,
                        value: Box::new(value),
                    },
                );
                TypedExpr::from_info(info, write.expr)
            }
        }
    }

    fn release_operation(&self) -> Option<(String, EnvironmentIdentifierOperationIr)> {
        match &self.storage {
            RetainedIdentifierTargetStorage::DirectDeclarative { .. } => None,
            RetainedIdentifierTargetStorage::Captured { reference, .. } => Some((
                self.name.clone(),
                EnvironmentIdentifierOperationIr::ReleaseCapturedReference {
                    reference: reference.clone(),
                },
            )),
        }
    }
}

impl RetainedGeneratorIdentifierReference {
    pub(super) fn capture(
        lowerer: &mut ScriptLowerer<'_>,
        prefix: &mut Vec<StatementIr>,
        name: String,
    ) -> Self {
        let (target, value) = RetainedGeneratorIdentifierTarget::locate(
            lowerer,
            prefix,
            name,
            IdentifierReferenceCaptureAccess::ReadBeforeRhs,
        );
        let value = value.expect("ReadBeforeRhs always produces the pre-RHS value expression");
        let old_value_info = target
            .static_declarative_binding()
            .map(retained_declarative_old_value_info)
            .unwrap_or_else(unknown_runtime_value_info);
        let old_value = lowerer
            .alloc_suspension_owned_binding("generator.compound.old.", old_value_info.clone());
        prefix.push(StatementIr::Lexical {
            mode: BindingMode::Let,
            name: old_value.clone(),
            init: TypedExpr::from_info(old_value_info.clone(), value.expr),
        });
        Self {
            target,
            old_value,
            old_value_info,
        }
    }

    pub(super) fn may_invoke_property_hooks(&self) -> bool {
        self.target.may_invoke_property_hooks()
    }

    pub(super) fn old_value(&self) -> TypedExpr {
        TypedExpr::from_info(
            self.old_value_info.clone(),
            ExprIr::Identifier(self.old_value.clone()),
        )
    }

    pub(super) fn put_value(self, lowerer: &mut ScriptLowerer<'_>, value: TypedExpr) -> TypedExpr {
        self.target.put_value(lowerer, value)
    }

    pub(super) fn release_operation(&self) -> Option<(String, EnvironmentIdentifierOperationIr)> {
        self.target.release_operation()
    }
}
