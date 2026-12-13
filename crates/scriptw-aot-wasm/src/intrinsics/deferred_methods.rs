//! Internal data-property values whose native product has not been observed.
//!
//! A recipe is shared by an installation's aliases. It captures its defining
//! Realm, never a public constructor/prototype lookup or the caller's Realm.
//! Canonical-slot intrinsics use their Realm table as their identity authority;
//! namespace recipes initialize their complete defining-Realm graph together.

use super::*;
use crate::functions::NonArrayRealmIntrinsicSlot;
use crate::gc_types::*;
use crate::runtime_helpers::{
    DeferredIntrinsicInstallArguments, HelperParameters, IntrinsicDataPublishArguments,
    RealmEnsureIntlArguments, RealmEnsureTemporalArguments, RuntimeHelperId,
    RuntimeHelperPropertyLayoutRow,
};

mod installation;
mod installation_runs;
mod materialization;
use materialization::{MethodPlan, Selection};

/// Only actual data observations retain an owner to normalize. Descriptor
/// snapshots, promotion and accessor invocation results keep the unowned path.
enum PropertyValueOwner<'a> {
    None,
    DescriptorValue(&'a GcLocal<PropertyDescriptor, Nullable>),
    IntrinsicDataGroup {
        storage: &'a GcLocal<IntrinsicPropertyStorage>,
        row: &'a RuntimeHelperPropertyLayoutRow,
    },
}

#[derive(Clone, Copy)]
pub(crate) struct DeferredIntrinsicMethod(StandardBuiltinId);

impl DeferredIntrinsicMethod {
    pub(crate) fn builtin(self) -> StandardBuiltinId {
        self.0
    }

    pub(crate) fn validated(
        builtin: StandardBuiltinId,
        meta: &WasmFunctionMeta,
    ) -> Result<Option<Self>, EmitError> {
        let Some(method) = Self::new(builtin) else {
            return Ok(None);
        };
        MethodPlan::new(method, meta.clone())?;
        Ok(Some(method))
    }

    pub(super) fn new(builtin: StandardBuiltinId) -> Option<Self> {
        (crate::module::standard_builtin_function_realm_slot(builtin).is_none()
            && !builtin.constructable()
            && !StandardBuiltinId::all_globals().contains(&builtin))
        .then_some(Self(builtin))
    }

    /// An ordinary global function, such as isNaN or encodeURI, whose global
    /// property holds a recipe until its first observation. eval stays eager:
    /// direct-eval detection compares against the Realm's %eval% identity.
    pub(super) fn global(builtin: StandardBuiltinId) -> Option<Self> {
        (builtin != StandardBuiltinId::EvalFunction
            && crate::module::standard_builtin_function_realm_slot(builtin).is_none()
            && !builtin.constructable()
            && StandardBuiltinId::all_globals().contains(&builtin))
        .then_some(Self(builtin))
    }

    /// Either deferred domain: a method row or an ordinary global function.
    fn any(builtin: StandardBuiltinId) -> Option<Self> {
        Self::new(builtin).or_else(|| Self::global(builtin))
    }

    pub(crate) fn validated_global(
        builtin: StandardBuiltinId,
        meta: &WasmFunctionMeta,
    ) -> Result<Option<Self>, EmitError> {
        let Some(method) = Self::global(builtin) else {
            return Ok(None);
        };
        MethodPlan::new(method, meta.clone())?;
        Ok(Some(method))
    }
}

impl FunctionBuilder<'_> {
    /// The recipe an ordinary global function's binding publishes. It
    /// captures the defining Realm and an empty cache, as an installation's.
    pub(crate) fn emit_deferred_global_function_value(
        &mut self,
        method: DeferredIntrinsicMethod,
        realm: &crate::functions::RealmFunctionMaterializationContext,
        f: &mut Function,
    ) -> GcLocal<PropertyValue> {
        let s = self.runtime_schema();
        let recipe = s.reserve_gc_local(f).initialize(
            s.struct_type::<DeferredIntrinsicValue>().construct(
                (
                    GcOperand::reference(realm.realm(), s),
                    GcOperand::constant(method.0),
                    GcOperand::null(s),
                ),
                f,
            ),
            f,
        );
        let value = s
            .reserve_gc_local(f)
            .initialize(recipe.load(s, f).upcast(), f);
        recipe.clear(f);
        value
    }

    pub(super) fn emit_install_deferred_intrinsic_method_aliases(
        &mut self,
        target: &ValueLocals,
        keys: &[IntrinsicKey<'_>],
        method: DeferredIntrinsicMethod,
        realm: &crate::functions::RealmFunctionMaterializationContext,
        writable: bool,
        configurable: bool,
        f: &mut Function,
    ) -> Result<(), EmitError> {
        let (&first, aliases) = keys.split_first().ok_or_else(|| {
            EmitError::unsupported("deferred intrinsic installation requires a property key")
        })?;
        // Admit the exact native entry before emitting any installation code,
        // rather than discovering an invalid entry on first observation. When
        // compile-time builtin pruning omitted this method, skip installation.
        let Some(meta) = self.functions.get(&method.0.function_id()).cloned() else {
            return Ok(());
        };
        let plan = MethodPlan::new(method, meta)?;
        let key = crate::operations::IntrinsicInstallationKey::new(first, self.strings)?;
        let s = self.runtime_schema();
        let writable_flag = s.reserve_i32_local(f);
        writable_flag.set_constant(i32::from(writable), f);
        let configurable_flag = s.reserve_i32_local(f);
        configurable_flag.set_constant(i32::from(configurable), f);
        // One call owns the original recipe allocation, target projection,
        // first key resolution and first fresh-descriptor publication.
        let value = s.reserve_gc_local(f).initialize(
            s.helper_reference_on_stack(s.call_helper(
                DeferredIntrinsicInstallArguments::new(
                    target,
                    realm.realm(),
                    plan.method.0.into(),
                    (&key).into(),
                    writable_flag,
                    configurable_flag,
                ),
                self.runtime_helper_base()?,
                f,
            )),
            f,
        );
        if !aliases.is_empty() {
            let enumerable_flag = s.reserve_i32_local(f);
            enumerable_flag.set_constant(0, f);
            let header = s
                .reserve_gc_local(f)
                .initialize(self.emit_object_header_projection(target, f), f);
            for &key in aliases {
                let key = self.intrinsic_key(key, f)?;
                // Later aliases resolve and publish in order. They share only
                // the recipe, never its independently mutable descriptors.
                s.call_helper(
                    IntrinsicDataPublishArguments::new(
                        &header,
                        &key,
                        &value,
                        writable_flag,
                        enumerable_flag,
                        configurable_flag,
                    ),
                    self.runtime_helper_base()?,
                    f,
                );
                key.clear(f);
            }
            header.clear(f);
            s.release_i32_local(enumerable_flag, f);
        }
        value.clear(f);
        s.release_i32_local(configurable_flag, f);
        s.release_i32_local(writable_flag, f);
        Ok(())
    }

    /// Ordinary stored values keep their direct read. Recipes enter the one
    /// shared resolver for function materialization or namespace initialization.
    pub(crate) fn emit_property_value_into(
        &self,
        value: &GcLocal<PropertyValue>,
        out: &ValueLocals,
        f: &mut Function,
    ) {
        self.emit_property_value_into_with_owner(value, out, PropertyValueOwner::None, f);
    }

    /// The caller has established a present DATA descriptor. Reading its own
    /// VALUE here keeps the recipe and writeback location bound together.
    pub(crate) fn emit_descriptor_data_value_into(
        &self,
        descriptor: &GcLocal<PropertyDescriptor, Nullable>,
        out: &ValueLocals,
        f: &mut Function,
    ) {
        let s = self.runtime_schema();
        let value = s.reserve_gc_local(f).initialize(
            s.field(PropertyDescriptorSchema::VALUE)
                .read(descriptor, s, f)
                .reference(),
            f,
        );
        self.emit_property_value_into_with_owner(
            &value,
            out,
            PropertyValueOwner::DescriptorValue(descriptor),
            f,
        );
        value.clear(f);
    }

    /// The validated row is the caller's present DATA row at `index` in this
    /// storage. Recipe creation remains lazy; only this observation resolves it.
    pub(crate) fn emit_intrinsic_data_value_into(
        &self,
        storage: &GcLocal<IntrinsicPropertyStorage>,
        index: I32Local,
        row: &RuntimeHelperPropertyLayoutRow,
        out: &ValueLocals,
        f: &mut Function,
    ) -> Result<(), EmitError> {
        let value = self.emit_intrinsic_property_value(storage, index, false, f)?;
        self.emit_property_value_into_with_owner(
            &value,
            out,
            PropertyValueOwner::IntrinsicDataGroup { storage, row },
            f,
        );
        value.clear(f);
        Ok(())
    }

    fn emit_property_value_into_with_owner(
        &self,
        value: &GcLocal<PropertyValue>,
        out: &ValueLocals,
        owner: PropertyValueOwner<'_>,
        f: &mut Function,
    ) {
        let s = self.runtime_schema();
        value.if_subtype_else::<StoredValue, _>(
            s,
            &mut (),
            f,
            |stored_ref, _, f| {
                let stored = s.reserve_gc_local(f).initialize(stored_ref, f);
                s.struct_type::<StoredValue>().read_into(&stored, out, s, f);
                stored.clear(f);
            },
            |_, f| {
                let stored = s.reserve_gc_local(f).initialize(
                    s.helper_reference_on_stack(
                        s.call_helper(
                            crate::runtime_helpers::PropertyValueResolveArguments::new(value),
                            self.runtime_helper_base()
                                .expect("property reads require the registered runtime helpers"),
                            f,
                        ),
                    ),
                    f,
                );
                s.struct_type::<StoredValue>().read_into(&stored, out, s, f);
                // The resolver invokes no JavaScript or provider callbacks. The owner
                // cannot be replaced during resolution, so publish the exact completed
                // record without a lookup or mutation guard. Other aliases may still
                // retain the old recipe; its cache/canonical Realm slot owns this same
                // immutable value. Frozen DATA attributes do not prevent normalization.
                match owner {
                    PropertyValueOwner::None => {}
                    PropertyValueOwner::DescriptorValue(descriptor) => {
                        // Keep a DeferredLegacyArguments token in `descriptor.VALUE` so
                        // `LegacyReflectionPropertyState.EXPECTED_VALUE` retains exact
                        // identity until exit; `MATERIALIZED` caches the resolved
                        // `StoredValue` on the token itself.
                        value.is_subtype::<DeferredLegacyArguments>(s, f);
                        f.instruction(&Instruction::I32Eqz);
                        f.instruction(&Instruction::If(BlockType::Empty));
                        s.field(PropertyDescriptorSchema::VALUE).write(
                            descriptor,
                            GcOperand::subtype_reference(&stored, s),
                            s,
                            f,
                        );
                        // The descriptor's object is not known here, so this ends
                        // the builtin fact epoch for any: once per recipe.
                        s.emit_advance_builtin_fact_epoch(f);
                        f.instruction(&Instruction::End);
                    }
                    PropertyValueOwner::IntrinsicDataGroup { storage, row } => {
                        // IntrinsicPropertyValue has already established this cache.
                        // Keep these extra reads and roots out of the StoredValue arm.
                        let cache = s.reserve_gc_local(f).initialize(
                            s.field(IntrinsicPropertyStorageSchema::CACHE)
                                .read(storage, s, f)
                                .reference()
                                .require_non_null(f),
                            f,
                        );
                        let resolved = s
                            .reserve_gc_local(f)
                            .initialize(stored.load(s, f).upcast::<PropertyValue>(), f);
                        s.array_type::<IntrinsicPropertyValueCache>().write(
                            &cache,
                            row.group(),
                            GcOperand::nullable_reference(&resolved, s),
                            s,
                            f,
                        );
                        resolved.clear(f);
                        cache.clear(f);
                    }
                }
                stored.clear(f);
            },
        );
    }

    /// Vector calls already own their argument list. A narrow local call
    /// stores its exact actuals inline until the first observation. Restore
    /// the vector here, where the existing mapped materializer can consume
    /// it before returning to JavaScript.
    fn emit_restore_deferred_legacy_argv(
        &mut self,
        recipe: &GcLocal<DeferredLegacyArguments>,
        f: &mut Function,
    ) {
        use DeferredLegacyArgumentsSchema as Recipe;

        let s = self.runtime_schema();
        s.field(Recipe::ARGUMENTS)
            .read(recipe, s, f)
            .reference()
            .is_null(f);
        self.open_frame(ControlFrameKind::If, f);
        let argc = s.reserve_i32_local(f);
        s.field(Recipe::ARGC).read(recipe, s, f).store(argc, f);
        argc.load(f);
        f.instruction(&Instruction::I32Const(2));
        f.instruction(&Instruction::I32GtU);
        self.open_frame(ControlFrameKind::If, f);
        // Only a narrow local call can publish a pending recipe with no argv.
        f.instruction(&Instruction::Unreachable);
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);

        let vector = s
            .reserve_gc_local::<ValueArray, Nullable>(f)
            .initialize_null(s, f);
        argc.load(f);
        f.instruction(&Instruction::I32Eqz);
        self.open_frame(ControlFrameKind::If, f);
        vector.replace(s.empty_value_array(f).nullable(), f);
        f.instruction(&Instruction::Else);
        let value = s.reserve_value_local(f);
        s.field(Recipe::ARG0_TAG)
            .read(recipe, s, f)
            .store(value.tag(), f);
        s.field(Recipe::ARG0_SCALAR)
            .read(recipe, s, f)
            .store_i64(value.scalar(), f);
        s.field(Recipe::ARG0_REF)
            .read(recipe, s, f)
            .store_eq(value.reference(), f);
        let first = s
            .reserve_gc_local(f)
            .initialize(s.struct_type::<StoredValue>().from_value(&value, f), f);
        let array = s.array_type::<ValueArray>();
        argc.load(f);
        f.instruction(&Instruction::I32Const(1));
        f.instruction(&Instruction::I32Eq);
        self.open_frame(ControlFrameKind::If, f);
        vector.replace(
            array.fixed([GcOperand::reference(&first, s)], f).nullable(),
            f,
        );
        f.instruction(&Instruction::Else);
        s.field(Recipe::ARG1_TAG)
            .read(recipe, s, f)
            .store(value.tag(), f);
        s.field(Recipe::ARG1_SCALAR)
            .read(recipe, s, f)
            .store_i64(value.scalar(), f);
        s.field(Recipe::ARG1_REF)
            .read(recipe, s, f)
            .store_eq(value.reference(), f);
        let second = s
            .reserve_gc_local(f)
            .initialize(s.struct_type::<StoredValue>().from_value(&value, f), f);
        vector.replace(
            array
                .fixed(
                    [
                        GcOperand::reference(&first, s),
                        GcOperand::reference(&second, s),
                    ],
                    f,
                )
                .nullable(),
            f,
        );
        second.clear(f);
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);
        first.clear(f);
        value.clear(f);
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);
        s.field(Recipe::ARGUMENTS)
            .write(recipe, GcOperand::reference(&vector, s), s, f);
        vector.clear(f);
        s.release_i32_local(argc, f);
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);
    }

    fn is_demand_global_recipe_live(&self, recipe: crate::heap::DemandGlobalRecipe) -> bool {
        match recipe {
            crate::heap::DemandGlobalRecipe::Constructor(demand) => self
                .functions
                .get(&demand.builtin().function_id())
                .is_some(),
            crate::heap::DemandGlobalRecipe::HostFunction(demand) => self
                .functions
                .get(&demand.builtin().function_id())
                .is_some(),
            crate::heap::DemandGlobalRecipe::Namespace(demand) => self
                .strings
                .intrinsic_property_layout_span(demand.layout())
                .is_ok_and(|span| span.count() > 0),
            crate::heap::DemandGlobalRecipe::ArrayPrototypeToString => self
                .functions
                .get(
                    &crate::heap::DemandCallable::ArrayPrototypeToString
                        .builtin()
                        .function_id(),
                )
                .is_some(),
        }
    }

    pub(crate) fn compile_property_value_resolve_helper(&mut self) -> Result<Function, EmitError> {
        let mut f = self.begin_helper_body(RuntimeHelperId::PropertyValueResolve);
        let parameters = self
            .helper_parameters::<crate::runtime_helpers::PropertyValueResolveParameters>(&mut f);
        let s = self.runtime_schema();
        // Snapshot readers may call this entry with an already stored value.
        parameters
            .value
            .if_subtype::<StoredValue>(s, &mut f, |stored, f| {
                let _ = stored;
                f.instruction(&Instruction::Return);
            });
        let pruned = self.is_pruned_runtime();
        if self.runtime_bootstrap_plan.uses_legacy_reflection() {
            parameters.value.try_if_subtype::<DeferredLegacyArguments>(
                s,
                &mut f,
                |recipe_ref, f| {
                    let recipe = s.reserve_gc_local(f).initialize(recipe_ref, f);
                    let cached = s.reserve_gc_local::<StoredValue, Nullable>(f).initialize(
                        s.field(DeferredLegacyArgumentsSchema::MATERIALIZED)
                            .read(&recipe, s, f)
                            .reference(),
                        f,
                    );
                    cached.load(s, f).is_null(f);
                    self.open_frame(ControlFrameKind::If, f);
                    self.emit_restore_deferred_legacy_argv(&recipe, f);
                    let arguments = s.reserve_gc_local(f).initialize(
                        self.emit_materialize_deferred_legacy_arguments(&recipe, f)?,
                        f,
                    );
                    let value = s.reserve_value_local(f);
                    value.set_reference(&arguments, s, f);
                    let stored = s
                        .reserve_gc_local(f)
                        .initialize(s.struct_type::<StoredValue>().from_value(&value, f), f);
                    s.field(DeferredLegacyArgumentsSchema::MATERIALIZED).write(
                        &recipe,
                        GcOperand::nullable_reference(&stored, s),
                        s,
                        f,
                    );
                    // Clear pending recipe inputs immediately once materialized so a
                    // frozen `fn.arguments` descriptor cannot retain deleted argument
                    // elements or activation environments past observation.
                    s.field(DeferredLegacyArgumentsSchema::CALLABLE).write(
                        &recipe,
                        GcOperand::null(s),
                        s,
                        f,
                    );
                    s.field(DeferredLegacyArgumentsSchema::ARGUMENTS).write(
                        &recipe,
                        GcOperand::null(s),
                        s,
                        f,
                    );
                    s.field(DeferredLegacyArgumentsSchema::ENVIRONMENT).write(
                        &recipe,
                        GcOperand::null(s),
                        s,
                        f,
                    );
                    for field in [
                        DeferredLegacyArgumentsSchema::ARG0_REF,
                        DeferredLegacyArgumentsSchema::ARG1_REF,
                    ] {
                        s.field(field).write(&recipe, GcOperand::null_eq(), s, f);
                    }
                    cached.replace(stored.load(s, f).nullable(), f);
                    stored.clear(f);
                    value.clear(f);
                    arguments.clear(f);
                    self.pop_control(ControlFrameKind::If);
                    f.instruction(&Instruction::End);
                    cached.load(s, f).require_non_null(f);
                    cached.clear(f);
                    recipe.clear(f);
                    f.instruction(&Instruction::Return);
                    Ok(())
                },
            )?;
        }
        if self.has_standard_builtin(StandardBuiltinId::DateConstructor) {
            parameters
                .value
                .if_subtype::<DeferredDateConstructor>(s, &mut f, |recipe_ref, f| {
                    let recipe = s.reserve_gc_local(f).initialize(recipe_ref, f);
                    let realm = s.reserve_gc_local(f).initialize(
                        s.field(DeferredDateConstructorSchema::REALM)
                            .read(&recipe, s, f)
                            .reference(),
                        f,
                    );
                    let stored = self.emit_load_non_array_realm_intrinsic_stored(
                        &realm,
                        NonArrayRealmIntrinsicSlot::DateConstructor,
                        f,
                    );
                    stored.load(s, f);
                    stored.clear(f);
                    realm.clear(f);
                    recipe.clear(f);
                    f.instruction(&Instruction::Return);
                });
        }
        if self.has_regexp() {
            parameters
                .value
                .if_subtype::<DeferredRegExpConstructor>(s, &mut f, |recipe_ref, f| {
                    let recipe = s.reserve_gc_local(f).initialize(recipe_ref, f);
                    let realm = s.reserve_gc_local(f).initialize(
                        s.field(DeferredRegExpConstructorSchema::REALM)
                            .read(&recipe, s, f)
                            .reference(),
                        f,
                    );
                    let stored = self.emit_load_non_array_realm_intrinsic_stored(
                        &realm,
                        NonArrayRealmIntrinsicSlot::RegExpConstructor,
                        f,
                    );
                    stored.load(s, f);
                    stored.clear(f);
                    realm.clear(f);
                    recipe.clear(f);
                    f.instruction(&Instruction::Return);
                });
        }
        parameters
            .value
            .if_subtype::<DeferredErrorConstructor>(s, &mut f, |recipe_ref, f| {
                let recipe = s.reserve_gc_local(f).initialize(recipe_ref, f);
                let realm = s.reserve_gc_local(f).initialize(
                    s.field(DeferredErrorConstructorSchema::REALM)
                        .read(&recipe, s, f)
                        .reference(),
                    f,
                );
                let constructor = s.reserve_i32_local(f);
                s.field(DeferredErrorConstructorSchema::CONSTRUCTOR)
                    .read(&recipe, s, f)
                    .store(constructor, f);
                for identity in crate::heap::ErrorIntrinsicConstructor::ALL {
                    if pruned
                        && self
                            .functions
                            .get(&identity.builtin().function_id())
                            .is_none()
                    {
                        continue;
                    }
                    constructor.load(f);
                    f.instruction(&Instruction::I32Const(identity.word() as i32));
                    f.instruction(&Instruction::I32Eq);
                    self.open_frame(ControlFrameKind::If, f);
                    let stored =
                        self.emit_load_non_array_realm_intrinsic_stored(&realm, identity.slot(), f);
                    stored.load(s, f);
                    stored.clear(f);
                    f.instruction(&Instruction::Return);
                    self.pop_control(ControlFrameKind::If);
                    f.instruction(&Instruction::End);
                }
                // The recipe discriminator is a closed compiler-owned domain.
                f.instruction(&Instruction::Unreachable);
                s.release_i32_local(constructor, f);
                realm.clear(f);
                recipe.clear(f);
            });
        parameters
            .value
            .if_subtype::<DeferredDemandConstructor>(s, &mut f, |recipe_ref, f| {
                let recipe = s.reserve_gc_local(f).initialize(recipe_ref, f);
                let realm = s.reserve_gc_local(f).initialize(
                    s.field(DeferredDemandConstructorSchema::REALM)
                        .read(&recipe, s, f)
                        .reference(),
                    f,
                );
                let constructor = s.reserve_i32_local(f);
                s.field(DeferredDemandConstructorSchema::CONSTRUCTOR)
                    .read(&recipe, s, f)
                    .store(constructor, f);
                for identity in crate::heap::DemandGlobalRecipe::all() {
                    if pruned && !self.is_demand_global_recipe_live(identity) {
                        continue;
                    }
                    constructor.load(f);
                    f.instruction(&Instruction::I32Const(identity.word()));
                    f.instruction(&Instruction::I32Eq);
                    self.open_frame(ControlFrameKind::If, f);
                    let stored =
                        self.emit_load_non_array_realm_intrinsic_stored(&realm, identity.slot(), f);
                    stored.load(s, f);
                    stored.clear(f);
                    f.instruction(&Instruction::Return);
                    self.pop_control(ControlFrameKind::If);
                    f.instruction(&Instruction::End);
                }
                // The recipe discriminator is a closed compiler-owned domain.
                f.instruction(&Instruction::Unreachable);
                s.release_i32_local(constructor, f);
                realm.clear(f);
                recipe.clear(f);
            });
        if self.has_typed_array() {
            parameters
                .value
                .if_subtype::<DeferredBinaryDataConstructor>(s, &mut f, |recipe_ref, f| {
                    let recipe = s.reserve_gc_local(f).initialize(recipe_ref, f);
                    let realm = s.reserve_gc_local(f).initialize(
                        s.field(DeferredBinaryDataConstructorSchema::REALM)
                            .read(&recipe, s, f)
                            .reference(),
                        f,
                    );
                    let constructor = s.reserve_i32_local(f);
                    s.field(DeferredBinaryDataConstructorSchema::CONSTRUCTOR)
                        .read(&recipe, s, f)
                        .store(constructor, f);
                    for identity in crate::heap::BinaryDataConstructor::ALL {
                        constructor.load(f);
                        f.instruction(&Instruction::I32Const(identity.word() as i32));
                        f.instruction(&Instruction::I32Eq);
                        self.open_frame(ControlFrameKind::If, f);
                        let stored = self.emit_load_non_array_realm_intrinsic_stored(
                            &realm,
                            identity.slot(),
                            f,
                        );
                        stored.load(s, f);
                        stored.clear(f);
                        f.instruction(&Instruction::Return);
                        self.pop_control(ControlFrameKind::If);
                        f.instruction(&Instruction::End);
                    }
                    // The recipe discriminator is a closed compiler-owned domain.
                    f.instruction(&Instruction::Unreachable);
                    s.release_i32_local(constructor, f);
                    realm.clear(f);
                    recipe.clear(f);
                });
        }
        if !pruned
            || self
                .runtime_bootstrap_plan
                .intl_namespace_members()
                .is_some()
        {
            parameters.value.try_if_subtype::<DeferredIntlNamespace>(
                s,
                &mut f,
                |recipe_ref, f| {
                    let recipe = s.reserve_gc_local(f).initialize(recipe_ref, f);
                    let realm = s.reserve_gc_local(f).initialize(
                        s.field(DeferredIntlNamespaceSchema::REALM)
                            .read(&recipe, s, f)
                            .reference(),
                        f,
                    );
                    let stored = s.reserve_gc_local(f).initialize(
                        s.helper_reference_on_stack(s.call_helper(
                            RealmEnsureIntlArguments::new(&realm),
                            self.runtime_helper_base()?,
                            f,
                        )),
                        f,
                    );
                    stored.load(s, f);
                    stored.clear(f);
                    realm.clear(f);
                    recipe.clear(f);
                    f.instruction(&Instruction::Return);
                    Ok(())
                },
            )?;
        }
        if !pruned
            || self
                .runtime_bootstrap_plan
                .temporal_namespace_members()
                .is_some()
        {
            parameters
                .value
                .try_if_subtype::<DeferredTemporalNamespace>(s, &mut f, |recipe_ref, f| {
                    let recipe = s.reserve_gc_local(f).initialize(recipe_ref, f);
                    let realm = s.reserve_gc_local(f).initialize(
                        s.field(DeferredTemporalNamespaceSchema::REALM)
                            .read(&recipe, s, f)
                            .reference(),
                        f,
                    );
                    let stored = s.reserve_gc_local(f).initialize(
                        s.helper_reference_on_stack(s.call_helper(
                            RealmEnsureTemporalArguments::new(&realm),
                            self.runtime_helper_base()?,
                            f,
                        )),
                        f,
                    );
                    stored.load(s, f);
                    stored.clear(f);
                    realm.clear(f);
                    recipe.clear(f);
                    f.instruction(&Instruction::Return);
                    Ok(())
                })?;
        }
        let recipe = s.reserve_gc_local(&mut f).initialize(
            parameters
                .value
                .load(s, &mut f)
                .cast_subtype::<DeferredIntrinsicValue>(s, &mut f),
            &mut f,
        );
        let cached = s.reserve_gc_local(&mut f).initialize(
            s.field(DeferredIntrinsicValueSchema::CACHED)
                .read(&recipe, s, &mut f)
                .reference(),
            &mut f,
        );
        cached.load(s, &mut f).is_null(&mut f);
        self.open_frame(ControlFrameKind::If, &mut f);
        let realm = s.reserve_gc_local(&mut f).initialize(
            s.field(DeferredIntrinsicValueSchema::REALM)
                .read(&recipe, s, &mut f)
                .reference(),
            &mut f,
        );
        let context = self.emit_realm_function_materialization_context_from_realm(&realm, &mut f);
        let builtin = s.reserve_i32_local(&mut f);
        s.field(DeferredIntrinsicValueSchema::BUILTIN)
            .read(&recipe, s, &mut f)
            .store(builtin, &mut f);
        let value = s.reserve_value_local(&mut f);
        let mut methods: Vec<_> = self
            .functions
            .values()
            .filter_map(|meta| {
                meta.standard_builtin
                    .and_then(DeferredIntrinsicMethod::any)
                    .map(|method| MethodPlan::new(method, meta.clone()))
            })
            .collect::<Result<Vec<_>, _>>()?;
        methods.sort_by_key(|plan| plan.method.0);
        let selected = self.emit_deferred_method_selection(&methods, builtin, &mut f)?;
        let callable = s.reserve_gc_local(&mut f).initialize(
            self.emit_materialize_selected_method(&selected, builtin, &context, &mut f)?,
            &mut f,
        );
        value.set_reference(&callable, s, &mut f);
        callable.clear(&mut f);
        selected.release(s, &mut f);
        let stored = s.reserve_gc_local(&mut f).initialize(
            s.struct_type::<StoredValue>().from_value(&value, &mut f),
            &mut f,
        );
        // Allocation has no JavaScript calls. Publish only the completed
        // function; all aliases now resolve the same immutable snapshot.
        s.field(DeferredIntrinsicValueSchema::CACHED).write(
            &recipe,
            GcOperand::nullable_reference(&stored, s),
            s,
            &mut f,
        );
        cached.replace(stored.load(s, &mut f).nullable(), &mut f);
        stored.clear(&mut f);
        value.clear(&mut f);
        s.release_i32_local(builtin, &mut f);
        self.release_realm_function_materialization_context(context, &mut f);
        realm.clear(&mut f);
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);
        cached.load(s, &mut f).require_non_null(&mut f);
        cached.clear(&mut f);
        recipe.clear(&mut f);
        parameters.release(&mut f);
        f.instruction(&Instruction::End);
        Ok(self.finish_function(f))
    }

    // A balanced native-ID decision tree keeps cold first reads logarithmic.
    // The leaf checks exact identity too; invalid/unplanned IDs branch to `trap`.
    fn emit_deferred_intrinsic_dispatch(
        &mut self,
        methods: &[MethodPlan],
        builtin: I32Local,
        selected: &Selection,
        trap: ControlTarget,
        f: &mut Function,
    ) -> Result<(), EmitError> {
        match methods {
            [] => {
                self.emit_branch_to_target(trap, f);
            }
            [plan] => {
                builtin.load(f);
                f.instruction(&Instruction::I32Const(plan.method.0 as i32));
                f.instruction(&Instruction::I32Ne);
                self.emit_branch_if_to_target(trap, f);
                self.emit_select_deferred_method(plan, selected, f)?;
            }
            _ => {
                let middle = methods.len() / 2;
                builtin.load(f);
                f.instruction(&Instruction::I32Const(methods[middle].method.0 as i32));
                f.instruction(&Instruction::I32LtU);
                self.open_frame(ControlFrameKind::If, f);
                self.emit_deferred_intrinsic_dispatch(
                    &methods[..middle],
                    builtin,
                    selected,
                    trap,
                    f,
                )?;
                f.instruction(&Instruction::Else);
                self.emit_deferred_intrinsic_dispatch(
                    &methods[middle..],
                    builtin,
                    selected,
                    trap,
                    f,
                )?;
                self.pop_control(ControlFrameKind::If);
                f.instruction(&Instruction::End);
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod legacy_arguments_tests {
    use super::*;
    use wasmparser::{
        AbstractHeapType, CompositeInnerType, HeapType, KnownCustom, Name, Operator, Parser,
        Payload, RefType, StorageType, UnpackedIndex, ValType,
    };

    #[test]
    fn resolver_rebuilds_exact_nonempty_vectors_and_releases_inline_roots() {
        std::thread::Builder::new()
            .stack_size(64 * 1024 * 1024)
            .spawn(|| {
                let source = scriptw_front::parse(
                    "function read(x) { return x.value; } read({ value: 1 });",
                    scriptw_front::ParseOptions::script(),
                )
                .unwrap();
                let artifact = crate::emit_with_rooted_snapshot(
                    &scriptw_ir::lower(&source),
                    crate::PromiseRejectionPolicy::Ignore,
                    &scriptw_intl::IntlCompilationProfile::Minimal,
                )
                .unwrap();
                let bytes = artifact.runtime().expect("legacy resolver is in R").bytes();
                wasmparser::Validator::new_with_features(
                    crate::runtime_artifact::program_validation_features(),
                )
                .validate_all(bytes)
                .expect("resolver validates with both argv representations");
                let runtime =
                    RuntimeModuleTypes::register(crate::runtime_artifact::ModuleKind::Runtime(
                        crate::RuntimeSourceCompilationProfile::Portable,
                    ))
                    .finalize_globals(GlobalLedger::new(), false, 0);
                let schema = runtime.globals().schema();
                let recipe_type = type_index::<DeferredLegacyArguments>(schema);
                let stored_type = type_index::<StoredValue>(schema);
                let vector_type = type_index::<ValueArray>(schema);
                let materialized_field = materialized_field_index(bytes, recipe_type, stored_type);
                let operators = resolver_body(bytes);
                let materialized_read = operators
                    .iter()
                    .position(|op| {
                        matches!(
                            op,
                            Operator::StructGet {
                                struct_type_index,
                                field_index,
                            } if *struct_type_index == recipe_type
                                && *field_index == materialized_field
                        )
                    })
                    .expect("resolver reads the materialized value before reconstructing");
                let publication = operators
                    .iter()
                    .position(|op| {
                        matches!(op, Operator::StructSet {
                        struct_type_index,
                        field_index,
                    } if *struct_type_index == recipe_type && *field_index == materialized_field)
                    })
                    .expect("resolver publishes the materialized value");
                assert!(
                    materialized_read < publication,
                    "resolver checks the cached materialized value before publishing"
                );
                let vector_sizes = operators[materialized_read..publication]
                    .iter()
                    .filter_map(|op| match op {
                        Operator::ArrayNewFixed {
                            array_type_index,
                            array_size,
                        } if *array_type_index == vector_type => Some(*array_size),
                        _ => None,
                    })
                    .collect::<Vec<_>>();
                assert_eq!(
                    vector_sizes,
                    [1, 2],
                    "only nonempty inline actuals allocate exact vectors"
                );
                let released_fields = operators[publication + 1..]
                    .windows(2)
                    .filter_map(|pair| match pair {
                        [Operator::RefNull {
                            hty:
                                HeapType::Abstract {
                                    shared: false,
                                    ty: AbstractHeapType::Eq,
                                },
                        }, Operator::StructSet {
                            struct_type_index,
                            field_index,
                        }] if *struct_type_index == recipe_type => Some(*field_index),
                        _ => None,
                    })
                    .collect::<std::collections::BTreeSet<_>>();
                assert_eq!(
                    released_fields.len(),
                    2,
                    "both stored reference lanes are cleared on the token"
                );
            })
            .unwrap()
            .join()
            .unwrap();
    }

    fn materialized_field_index(bytes: &[u8], recipe_type: u32, stored_type: u32) -> u32 {
        let mut types = Vec::new();
        for payload in crate::runtime_identity::wasm_parser_with_compact_imports().parse_all(bytes)
        {
            if let Payload::TypeSection(groups) = payload.unwrap() {
                for group in groups {
                    types.extend(group.unwrap().types().cloned());
                }
            }
        }
        let CompositeInnerType::Struct(record) = &types[recipe_type as usize].composite_type.inner
        else {
            panic!("DeferredLegacyArguments must be a concrete struct type");
        };
        let expected = StorageType::Val(ValType::Ref(
            RefType::new(true, HeapType::Concrete(UnpackedIndex::Module(stored_type))).unwrap(),
        ));
        let matches: Vec<_> = record
            .fields
            .iter()
            .enumerate()
            .filter_map(|(ordinal, field)| {
                (field.mutable && field.element_type == expected).then_some(ordinal as u32)
            })
            .collect();
        assert_eq!(
            matches.len(),
            1,
            "DeferredLegacyArguments owns one mutable StoredValue cache field"
        );
        matches[0]
    }

    fn type_index<T: GcHeapType>(schema: &RuntimeSchema) -> u32 {
        let wasm_encoder::HeapType::Concrete(index) = schema
            .reference_type::<T>(GcNullability::NonNullable)
            .heap_type
        else {
            panic!("GC layouts use concrete types");
        };
        index
    }

    fn resolver_body(bytes: &[u8]) -> Vec<Operator<'_>> {
        let mut imports = 0;
        let mut resolver = None;
        for payload in crate::runtime_identity::wasm_parser_with_compact_imports().parse_all(bytes)
        {
            match payload.unwrap() {
                Payload::ImportSection(reader) => {
                    imports += reader
                        .into_imports()
                        .filter(|import| {
                            matches!(
                                import.as_ref().unwrap().ty,
                                wasmparser::TypeRef::Func(_) | wasmparser::TypeRef::FuncExact(_)
                            )
                        })
                        .count();
                }
                Payload::CustomSection(section) => {
                    if let KnownCustom::Name(subsections) = section.as_known() {
                        for subsection in subsections {
                            if let Name::Function(names) = subsection.unwrap() {
                                resolver = names
                                    .into_iter()
                                    .map(Result::unwrap)
                                    .find(|name| name.name == "helper::property_value_resolve")
                                    .map(|name| name.index as usize)
                                    .or(resolver);
                            }
                        }
                    }
                }
                _ => {}
            }
        }
        let body = crate::runtime_identity::wasm_parser_with_compact_imports()
            .parse_all(bytes)
            .filter_map(|payload| match payload.unwrap() {
                Payload::CodeSectionEntry(body) => Some(body),
                _ => None,
            })
            .nth(resolver.expect("R names the shared resolver") - imports)
            .unwrap();
        crate::tests::emitted_operators(&body)
    }
}
