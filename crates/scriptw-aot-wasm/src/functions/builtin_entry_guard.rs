//! The entry of a function body whose builtin facts are proofs.
//!
//! The body was lowered from facts about builtin globals that any earlier
//! statement may have falsified (`scriptw_ir::BuiltinEntryRoleIr`). Before
//! its first effect the entry proves each fact from live state, by reads
//! alone, and on a miss tail-calls the proof-free body of the same source
//! with the parameters it received.
//!
//! A fact about the global binding `name` holds when
//!
//! - the Global Environment Record declares no such name and `name` is an
//!   own data property of its global object: the global identifier read
//!   site's own proof (`environments/global_read_site.rs`), with the names
//!   compared once per name table, so the value read is the one an
//!   identifier read observes;
//! - that value is the current Realm's own intrinsic: a function object
//!   whose immutable native code is the builtin, created for this Realm, or
//!   an ordinary object still holding this Realm's intrinsic rows of the
//!   namespace's layout, or the Realm's global object;
//! - the intrinsic objects the fact's shape reads through still hold their
//!   intrinsic rows, which every edit replaces
//!   (`objects/realm_protectors.rs`): the namespace itself, a constructor
//!   with a complete layout, the protected prototype the constructor's
//!   instances and primitives read (%String.prototype%, %Array.prototype%),
//!   and %Object.prototype% and %Function.prototype%, which every function
//!   fact inherits from.
//!
//! A value the Realm has not made yet is read first: that read of an own data
//! property observes nothing. Every other state, another Realm's intrinsic
//! included, is a miss.
//!
//! An entry that proved every fact keeps the whole proof in a
//! `BuiltinEntryProof`: the Environment and Realm it ran for, the
//! Environment's declarative name table and the builtin fact epoch. The next
//! entry compares those four and reads no fact while they are unchanged:
//! every other state the facts are read from is immutable or has a writer
//! that advances the epoch (`objects/builtin_fact_epoch.rs`). The facts are
//! read again only at the guard's first entry and after the epoch advanced,
//! so an entry costs the same however many facts the guard has.
use super::*;
use crate::emit::ControlTarget;
use crate::environments::environment_reference::EnvironmentIdentifierRead;
use crate::environments::GlobalDeclarativeNames;
use crate::function_entry::PlannedBodyEntry;
use crate::gc_types::{
    BuiltinEntryProof, BuiltinEntryProofSchema, CompactDataStorage, Environment, EnvironmentSchema,
    ExecutableCodeKind, ExecutableCodeSchema, FunctionContextSchema, FunctionObject,
    FunctionObjectSchema, GcFieldNullability, GcI32Constant, GcLocal, GcOperand,
    GlobalReadSiteRecord, GlobalReadSiteRecordSchema, IntrinsicPropertyStorage,
    IntrinsicPropertyStorageSchema, NamedBinding, NamedBindingTable, NonNullable, Nullable,
    ObjectPropertyStorage, OrdinaryObject, OrdinaryObjectSchema, OrdinaryPropertyStorage,
    OrdinaryPropertyStorageSchema, PropertyEntry, PropertyEntrySchema, PropertyTable, RealmRecord,
    RealmRecordSchema, RuntimeSchema, SiteRecordGlobal, StoredValue, StoredValueSchema,
    StringValue, ValueLocals,
};
use crate::heap::{DemandConstructor, ErrorIntrinsicConstructor};
use crate::intrinsics::IntrinsicPropertyLayoutId;
use crate::objects::ProtectedPrototypeRows;
use scriptw_ir::{BuiltinEntryFactIr, BuiltinNamespaceIr};

#[derive(Clone, Copy)]
enum GuardedConstructorParent {
    FunctionPrototype,
    ErrorConstructor,
    TypedArrayConstructor,
}

#[derive(Clone, Copy)]
enum GuardedPrototypeParent {
    ObjectPrototype,
    EventTargetPrototype,
    ErrorPrototype,
    TypedArrayPrototype,
}

#[derive(Clone, Copy)]
enum GuardedLayoutPrototype {
    None,
    ProtectedObject,
    ProtectedFunction,
    ProtectedArray,
    ProtectedString,
    Layout {
        slot: NonArrayRealmIntrinsicSlot,
        layout: IntrinsicPropertyLayoutId,
        parent: GuardedPrototypeParent,
    },
}

#[derive(Clone, Copy)]
enum GuardedBuiltinPlan {
    /// Non-constructor global native function (`parseInt`, `isNaN`, `encodeURI`,
    /// host globals, etc.): keeps its initial `length`/`name` in a non-writable
    /// `CompactDataStorage` until the first own-property mutation promotes it.
    NonConstructorNative,
    /// Constructor allocated with a complete `IntrinsicPropertyLayoutId`.
    LayoutConstructor {
        layout: IntrinsicPropertyLayoutId,
        prototype: GuardedLayoutPrototype,
    },
    /// Demand-family constructor whose own and prototype properties live in
    /// watched `OrdinaryPropertyStorage` dictionaries.
    WatchedDictionaryConstructor {
        parent_constructor: GuardedConstructorParent,
        prototype_slot: NonArrayRealmIntrinsicSlot,
        parent_prototype: GuardedPrototypeParent,
    },
    /// Any builtin whose mutable own/prototype state cannot be proved here.
    Unprovable,
}

fn guarded_builtin_plan(meta: &WasmFunctionMeta) -> Result<GuardedBuiltinPlan, EmitError> {
    if meta.host_builtin.is_some() && meta.standard_builtin.is_none() {
        return Ok(
            if IntrinsicPropertyLayoutId::for_constructor(meta)?.is_none() {
                GuardedBuiltinPlan::NonConstructorNative
            } else {
                GuardedBuiltinPlan::Unprovable
            },
        );
    }
    let Some(standard) = meta.standard_builtin else {
        return Ok(GuardedBuiltinPlan::Unprovable);
    };
    if meta.host_builtin.is_some() {
        return Ok(GuardedBuiltinPlan::Unprovable);
    }
    if let Some(demand) = DemandConstructor::from_builtin(standard) {
        let Some(layout) = IntrinsicPropertyLayoutId::for_constructor(meta)? else {
            return Ok(GuardedBuiltinPlan::Unprovable);
        };
        let prototype = match demand {
            DemandConstructor::Object => GuardedLayoutPrototype::ProtectedObject,
            DemandConstructor::Function => GuardedLayoutPrototype::ProtectedFunction,
            DemandConstructor::Array => GuardedLayoutPrototype::ProtectedArray,
            DemandConstructor::String => GuardedLayoutPrototype::ProtectedString,
            DemandConstructor::Proxy => GuardedLayoutPrototype::None,
            DemandConstructor::AbortSignal => GuardedLayoutPrototype::Layout {
                slot: NonArrayRealmIntrinsicSlot::AbortSignalPrototype,
                layout: IntrinsicPropertyLayoutId::AbortSignalPrototype,
                parent: GuardedPrototypeParent::EventTargetPrototype,
            },
            other => {
                let Some(slot) = other.prototype_slot() else {
                    return Ok(GuardedBuiltinPlan::Unprovable);
                };
                let Some(proto_layout) = IntrinsicPropertyLayoutId::for_prototype(slot) else {
                    return Ok(GuardedBuiltinPlan::Unprovable);
                };
                GuardedLayoutPrototype::Layout {
                    slot,
                    layout: proto_layout,
                    parent: GuardedPrototypeParent::ObjectPrototype,
                }
            }
        };
        return Ok(GuardedBuiltinPlan::LayoutConstructor { layout, prototype });
    }
    if standard == StandardBuiltinId::DOMExceptionConstructor {
        let Some(layout) = IntrinsicPropertyLayoutId::for_constructor(meta)? else {
            return Ok(GuardedBuiltinPlan::Unprovable);
        };
        return Ok(GuardedBuiltinPlan::LayoutConstructor {
            layout,
            prototype: GuardedLayoutPrototype::Layout {
                slot: NonArrayRealmIntrinsicSlot::DOMExceptionPrototype,
                layout: IntrinsicPropertyLayoutId::DOMExceptionPrototype,
                parent: GuardedPrototypeParent::ErrorPrototype,
            },
        });
    }
    if let Some(error) = ErrorIntrinsicConstructor::from_builtin(standard) {
        let parent_constructor = if error == ErrorIntrinsicConstructor::Error {
            GuardedConstructorParent::FunctionPrototype
        } else {
            GuardedConstructorParent::ErrorConstructor
        };
        let parent_prototype = if error == ErrorIntrinsicConstructor::Error {
            GuardedPrototypeParent::ObjectPrototype
        } else {
            GuardedPrototypeParent::ErrorPrototype
        };
        return Ok(GuardedBuiltinPlan::WatchedDictionaryConstructor {
            parent_constructor,
            prototype_slot: error.prototype_slot(),
            parent_prototype,
        });
    }
    if let Some(kind) = crate::module::TypedArrayElementKind::from_constructor(standard) {
        return Ok(GuardedBuiltinPlan::WatchedDictionaryConstructor {
            parent_constructor: GuardedConstructorParent::TypedArrayConstructor,
            prototype_slot: NonArrayRealmIntrinsicSlot::prototype_identity(kind),
            parent_prototype: GuardedPrototypeParent::TypedArrayPrototype,
        });
    }
    Ok(match standard {
        StandardBuiltinId::DateConstructor => GuardedBuiltinPlan::WatchedDictionaryConstructor {
            parent_constructor: GuardedConstructorParent::FunctionPrototype,
            prototype_slot: NonArrayRealmIntrinsicSlot::DatePrototype,
            parent_prototype: GuardedPrototypeParent::ObjectPrototype,
        },
        StandardBuiltinId::RegExpConstructor => GuardedBuiltinPlan::WatchedDictionaryConstructor {
            parent_constructor: GuardedConstructorParent::FunctionPrototype,
            prototype_slot: NonArrayRealmIntrinsicSlot::RegExpPrototype,
            parent_prototype: GuardedPrototypeParent::ObjectPrototype,
        },
        StandardBuiltinId::ArrayBufferConstructor => {
            GuardedBuiltinPlan::WatchedDictionaryConstructor {
                parent_constructor: GuardedConstructorParent::FunctionPrototype,
                prototype_slot: NonArrayRealmIntrinsicSlot::ArrayBufferPrototype,
                parent_prototype: GuardedPrototypeParent::ObjectPrototype,
            }
        }
        StandardBuiltinId::SharedArrayBufferConstructor => {
            GuardedBuiltinPlan::WatchedDictionaryConstructor {
                parent_constructor: GuardedConstructorParent::FunctionPrototype,
                prototype_slot: NonArrayRealmIntrinsicSlot::SharedArrayBufferPrototype,
                parent_prototype: GuardedPrototypeParent::ObjectPrototype,
            }
        }
        StandardBuiltinId::DataViewConstructor => {
            GuardedBuiltinPlan::WatchedDictionaryConstructor {
                parent_constructor: GuardedConstructorParent::FunctionPrototype,
                prototype_slot: NonArrayRealmIntrinsicSlot::DataViewPrototype,
                parent_prototype: GuardedPrototypeParent::ObjectPrototype,
            }
        }
        StandardBuiltinId::EvalFunction
        | StandardBuiltinId::GlobalIsFinite
        | StandardBuiltinId::GlobalIsNaN
        | StandardBuiltinId::Escape
        | StandardBuiltinId::Unescape
        | StandardBuiltinId::EncodeUri
        | StandardBuiltinId::EncodeUriComponent
        | StandardBuiltinId::DecodeUri
        | StandardBuiltinId::DecodeUriComponent
        | StandardBuiltinId::QueueMicrotask
        | StandardBuiltinId::SetTimeout
        | StandardBuiltinId::ClearTimeout => GuardedBuiltinPlan::NonConstructorNative,
        _ => GuardedBuiltinPlan::Unprovable,
    })
}

/// The guard of the body a builder compiles.
#[derive(Clone, Copy)]
pub(crate) struct BuiltinEntryGuard<'a> {
    facts: &'a [BuiltinEntryFactIr],
    fallback: &'a str,
}

impl<'a> BuiltinEntryGuard<'a> {
    pub(crate) fn admit(function: &'a FunctionIr) -> Option<Self> {
        let (facts, fallback) = function.builtin_entry_guard()?;
        Some(Self {
            facts,
            fallback: fallback.id.as_str(),
        })
    }
}

fn namespace_layout(namespace: BuiltinNamespaceIr) -> IntrinsicPropertyLayoutId {
    match namespace {
        BuiltinNamespaceIr::Math => IntrinsicPropertyLayoutId::Math,
        BuiltinNamespaceIr::Json => IntrinsicPropertyLayoutId::Json,
        BuiltinNamespaceIr::Reflect => IntrinsicPropertyLayoutId::Reflect,
        BuiltinNamespaceIr::Atomics => IntrinsicPropertyLayoutId::Atomics,
    }
}

impl FunctionBuilder<'_> {
    /// Tail-calls the guard's fallback unless every fact holds. Nothing
    /// before this point of the body is observable, and the parameters are
    /// still the caller's.
    pub(crate) fn emit_builtin_entry_guard(
        &mut self,
        guard: BuiltinEntryGuard<'_>,
        function: &mut Function,
    ) -> Result<(), EmitError> {
        let functions = self.functions;
        let fallback = functions.get(guard.fallback).ok_or_else(|| {
            EmitError::unsupported("compiler invariant: builtin entry guard without its fallback")
        })?;
        let own = self
            .planned_entry()
            .ok_or_else(|| {
                EmitError::unsupported(
                    "compiler invariant: builtin entry guard outside a source body",
                )
            })?
            .clone();
        if !matches!(own.body(), PlannedBodyEntry::Ordinary(_))
            || !matches!(fallback.entry.body(), PlannedBodyEntry::Ordinary(_))
        {
            return Err(EmitError::unsupported(
                "compiler invariant: builtin entry guard requires ordinary bodies",
            ));
        }
        let hold = self.open_frame(ControlFrameKind::Block, function);
        let miss = self.open_frame(ControlFrameKind::Block, function);
        self.emit_builtin_entry_facts_or_branch(guard.facts, miss, function)?;
        self.emit_branch_to_target(hold, function);
        self.pop_control(ControlFrameKind::Block);
        function.instruction(&Instruction::End);
        // Only after an intrinsic was replaced or edited.
        function.rarely_reached();
        let parameters = u32::try_from(function.parameter_types().len())
            .map_err(|_| EmitError::unsupported("function parameters exceed u32"))?;
        for parameter in 0..parameters {
            function.instruction(&Instruction::LocalGet(parameter));
        }
        // Both bodies of a pair take one argument layout
        // (`LocalArgumentsPlan::for_function`).
        match (own.local_arguments(), fallback.entry.local_arguments()) {
            (Some(own), Some(other)) if own.slot_count() == other.slot_count() => {
                other.emit_return_call_instruction(function);
            }
            (None, None) => fallback.entry.emit_direct_return_call_instruction(function),
            _ => {
                return Err(EmitError::unsupported(
                    "compiler invariant: builtin entry guard pair disagrees on its argument layout",
                ));
            }
        }
        self.pop_control(ControlFrameKind::Block);
        function.instruction(&Instruction::End);
        Ok(())
    }

    fn emit_builtin_entry_facts_or_branch(
        &mut self,
        facts: &[BuiltinEntryFactIr],
        miss: ControlTarget,
        function: &mut Function,
    ) -> Result<(), EmitError> {
        let schema = self.runtime_schema();
        let global = self.emit_source_global_environment_to_local(function);
        let environment = schema
            .reserve_gc_local::<Environment, Nullable>(function)
            .initialize(global.load(schema, function).nullable(), function);
        let realm = self.load_current_realm(function);
        let whole = self.next_site_record::<BuiltinEntryProof>()?;
        let proved = self.open_frame(ControlFrameKind::Block, function);
        let unproved = self.open_frame(ControlFrameKind::Block, function);
        self.emit_builtin_entry_proof_current_or_branch(
            whole,
            &environment,
            &realm,
            unproved,
            function,
        );
        self.emit_branch_to_target(proved, function);
        self.pop_control(ControlFrameKind::Block);
        function.instruction(&Instruction::End);
        // The guard's first use, and its first after the epoch advanced.
        self.emit_no_global_lexical_or_branch(facts, &environment, miss, function)?;
        let value = schema.reserve_value_local(function);
        let mut protected = ProtectedPrototypeRows::default();
        let mut sites = Vec::with_capacity(facts.len());
        for fact in facts {
            let name = fact.global_name();
            let site = self.next_site_record::<GlobalReadSiteRecord>()?;
            sites.push(site);
            // The value cell the binding held when this guard last proved
            // the fact. A value cell never changes, so while the binding
            // still holds that cell, in this Environment, it holds the
            // intrinsic; only the storage of the intrinsic's own objects is
            // read again below.
            let cell = self.next_site_record::<StoredValue>()?;
            let proved = self.open_frame(ControlFrameKind::Block, function);
            let unproved = self.open_frame(ControlFrameKind::Block, function);
            let kept = schema
                .reserve_gc_local::<StoredValue, Nullable>(function)
                .initialize(cell.load(schema, function), function);
            kept.load(schema, function).is_null(function);
            self.emit_branch_if_to_target(unproved, function);
            let record = schema
                .reserve_gc_local::<GlobalReadSiteRecord, Nullable>(function)
                .initialize(site.load(schema, function), function);
            record.load(schema, function).is_null(function);
            self.emit_branch_if_to_target(unproved, function);
            let data = self.emit_global_read_record_data_or_branch(
                &record,
                &environment,
                GlobalDeclarativeNames::ProvedOther,
                unproved,
                function,
            );
            record.clear(function);
            let _ = data.load(schema, function);
            let _ = kept.load(schema, function);
            function.instruction(&Instruction::RefEq);
            function.instruction(&Instruction::I32Eqz);
            self.emit_branch_if_to_target(unproved, function);
            data.clear(function);
            schema
                .field(StoredValueSchema::REFERENCE)
                .read(&kept, schema, function)
                .store_eq(value.reference(), function);
            kept.clear(function);
            self.emit_branch_to_target(proved, function);
            self.pop_control(ControlFrameKind::Block);
            function.instruction(&Instruction::End);
            // The guard's first use, and after the binding's value changed.
            function.rarely_reached();
            let found = self.emit_global_read_site_with_i32(
                site,
                &environment,
                name,
                EnvironmentIdentifierRead::Value,
                GlobalDeclarativeNames::ProvedOther,
                &value,
                function,
            )?;
            found.load(function);
            function.instruction(&Instruction::I32Eqz);
            schema.release_i32_local(found, function);
            self.open_frame(ControlFrameKind::If, function);
            // The site's record did not answer. It still proves the binding
            // an own data property of the global object, with no declarative
            // name to shadow it, when the value is one the Realm has not
            // made yet: reading such a property runs no source code and
            // cannot throw, so the complete read only makes the intrinsic.
            function.rarely_reached();
            let record = schema
                .reserve_gc_local::<GlobalReadSiteRecord, Nullable>(function)
                .initialize(site.load(schema, function), function);
            record.load(schema, function).is_null(function);
            self.emit_branch_if_to_target(miss, function);
            let data = self.emit_global_read_record_data_or_branch(
                &record,
                &environment,
                GlobalDeclarativeNames::ProvedOther,
                miss,
                function,
            );
            record.clear(function);
            data.load(schema, function).is_null(function);
            self.emit_branch_if_to_target(miss, function);
            data.clear(function);
            self.emit_global_identifier_read_at(
                site,
                name,
                EnvironmentIdentifierRead::Value,
                &value,
                function,
            )?;
            self.pop_control(ControlFrameKind::If);
            function.instruction(&Instruction::End);
            match fact {
                BuiltinEntryFactIr::Function {
                    function: builtin, ..
                } => {
                    self.emit_realm_builtin_function_identity_or_branch(
                        &value, builtin, &realm, miss, function,
                    )?;
                }
                BuiltinEntryFactIr::Namespace(namespace) => {
                    let layout = namespace_layout(*namespace);
                    let header = schema
                        .reserve_gc_local::<OrdinaryObject, NonNullable>(function)
                        .initialize(
                            value.sealed_reference_or_branch::<OrdinaryObject>(
                                schema,
                                self.local_branch_label(miss),
                                function,
                            ),
                            function,
                        );
                    self.emit_realm_intrinsic_rows_or_branch(
                        &header,
                        Some(layout),
                        &realm,
                        miss,
                        function,
                    )?;
                    header.clear(function);
                }
                BuiltinEntryFactIr::GlobalThis => {
                    let stored = schema
                        .struct_type::<RealmRecord>()
                        .field(RealmRecordSchema::GLOBAL_THIS)
                        .read(&realm, schema, function)
                        .reference();
                    schema
                        .field(StoredValueSchema::REFERENCE)
                        .read_top(stored, function);
                    value.reference().load(function);
                    function.instruction(&Instruction::RefEq);
                    function.instruction(&Instruction::I32Eqz);
                    self.emit_branch_if_to_target(miss, function);
                }
            }
            // Keep the cell that now holds the proved intrinsic.
            let record = schema
                .reserve_gc_local::<GlobalReadSiteRecord, Nullable>(function)
                .initialize(site.load(schema, function), function);
            record.load(schema, function).is_null(function);
            self.emit_branch_if_to_target(miss, function);
            let data = self.emit_global_read_record_data_or_branch(
                &record,
                &environment,
                GlobalDeclarativeNames::ProvedOther,
                miss,
                function,
            );
            record.clear(function);
            let stored = schema
                .reserve_gc_local::<StoredValue, NonNullable>(function)
                .initialize(
                    data.sealed_subtype_or_branch::<StoredValue>(
                        schema,
                        self.local_branch_label(miss),
                        function,
                    ),
                    function,
                );
            data.clear(function);
            // The cell must hold the value just proved.
            schema
                .field(StoredValueSchema::REFERENCE)
                .read(&stored, schema, function);
            value.reference().load(function);
            function.instruction(&Instruction::RefEq);
            function.instruction(&Instruction::I32Eqz);
            self.emit_branch_if_to_target(miss, function);
            cell.store(stored.load(schema, function), function);
            stored.clear(function);
            self.pop_control(ControlFrameKind::Block);
            function.instruction(&Instruction::End);
            // Live on every re-proof (first entry and after any epoch advance):
            // verify the intrinsic's mutable own properties, [[Prototype]] link,
            // and prototype chain (without materializing dormant prototype slots).
            self.emit_fact_mutable_state_or_branch(
                fact,
                &value,
                &realm,
                &mut protected,
                miss,
                function,
            )?;
        }
        value.clear(function);
        self.emit_protected_prototype_rows_unchanged_or_branch(protected, miss, function);
        self.emit_keep_builtin_entry_proof_or_branch(
            whole, &sites, &global, &realm, miss, function,
        );
        self.pop_control(ControlFrameKind::Block);
        function.instruction(&Instruction::End);
        realm.clear(function);
        environment.clear(function);
        global.clear(function);
        Ok(())
    }

    /// Falls through while the guard's last whole proof still stands: it
    /// was made for this Environment and Realm, the Environment still has
    /// the declarative name table it had then, and the builtin fact epoch
    /// has not advanced. Every state the facts below are read from either
    /// is one of those three or cannot change without advancing the epoch
    /// (`objects/builtin_fact_epoch.rs`), so each fact would be proved again.
    fn emit_builtin_entry_proof_current_or_branch(
        &mut self,
        whole: SiteRecordGlobal<BuiltinEntryProof>,
        environment: &GcLocal<Environment, Nullable>,
        realm: &GcLocal<RealmRecord>,
        unproved: ControlTarget,
        function: &mut Function,
    ) {
        let schema = self.runtime_schema();
        function.rarely_taken(self.local_branch_label(unproved));
        let proof = schema
            .reserve_gc_local::<BuiltinEntryProof, Nullable>(function)
            .initialize(whole.load(schema, function), function);
        proof.load(schema, function).is_null(function);
        self.emit_branch_if_to_target(unproved, function);
        schema
            .field(BuiltinEntryProofSchema::EPOCH)
            .read(&proof, schema, function);
        schema.emit_builtin_fact_epoch(function);
        function.instruction(&Instruction::I64Ne);
        self.emit_branch_if_to_target(unproved, function);
        let _ = schema
            .field(BuiltinEntryProofSchema::ENVIRONMENT)
            .read(&proof, schema, function)
            .reference();
        let _ = environment.load(schema, function);
        function.instruction(&Instruction::RefEq);
        function.instruction(&Instruction::I32Eqz);
        self.emit_branch_if_to_target(unproved, function);
        let _ = schema
            .field(BuiltinEntryProofSchema::REALM)
            .read(&proof, schema, function)
            .reference();
        let _ = realm.load(schema, function);
        function.instruction(&Instruction::RefEq);
        function.instruction(&Instruction::I32Eqz);
        self.emit_branch_if_to_target(unproved, function);
        let _ = schema
            .field(BuiltinEntryProofSchema::NAMES)
            .read(&proof, schema, function)
            .reference();
        let _ = schema
            .struct_type::<Environment>()
            .field(EnvironmentSchema::NAMED_BINDINGS)
            .read(environment, schema, function)
            .reference();
        function.instruction(&Instruction::RefEq);
        function.instruction(&Instruction::I32Eqz);
        self.emit_branch_if_to_target(unproved, function);
        proof.clear(function);
    }

    /// Keeps the whole proof just made, for the current epoch, after marking
    /// the entry each fact was read from as one whose descriptor edits
    /// advance the epoch. Each site's record is the one its fact was just
    /// proved from, for this Environment. Nothing between the facts' reads
    /// and this point runs source code, so the epoch read here is the one
    /// the facts held in.
    fn emit_keep_builtin_entry_proof_or_branch(
        &mut self,
        whole: SiteRecordGlobal<BuiltinEntryProof>,
        sites: &[SiteRecordGlobal<GlobalReadSiteRecord>],
        environment: &GcLocal<Environment>,
        realm: &GcLocal<RealmRecord>,
        miss: ControlTarget,
        function: &mut Function,
    ) {
        let schema = self.runtime_schema();
        for site in sites {
            let record = schema
                .reserve_gc_local::<GlobalReadSiteRecord, Nullable>(function)
                .initialize(site.load(schema, function), function);
            record.load(schema, function).is_null(function);
            self.emit_branch_if_to_target(miss, function);
            let _ = schema
                .field(GlobalReadSiteRecordSchema::ENVIRONMENT)
                .read(&record, schema, function)
                .reference();
            let _ = environment.load(schema, function);
            function.instruction(&Instruction::RefEq);
            function.instruction(&Instruction::I32Eqz);
            self.emit_branch_if_to_target(miss, function);
            // A record that names an Environment holds an entry.
            let entry = schema
                .reserve_gc_local::<PropertyEntry, Nullable>(function)
                .initialize(
                    schema
                        .field(GlobalReadSiteRecordSchema::ENTRY)
                        .read(&record, schema, function)
                        .reference(),
                    function,
                );
            record.clear(function);
            schema.field(PropertyEntrySchema::WATCHED).write(
                &entry,
                GcOperand::boolean(true),
                schema,
                function,
            );
            entry.clear(function);
        }
        let names = schema
            .reserve_gc_local::<NamedBindingTable, Nullable>(function)
            .initialize(
                schema
                    .struct_type::<Environment>()
                    .field(EnvironmentSchema::NAMED_BINDINGS)
                    .read(environment, schema, function)
                    .reference(),
                function,
            );
        let epoch = schema.reserve_i64_local(function);
        schema.emit_builtin_fact_epoch(function);
        epoch.store(function);
        whole.store(
            schema.struct_type::<BuiltinEntryProof>().construct(
                (
                    GcOperand::reference(environment, schema),
                    GcOperand::reference(realm, schema),
                    GcOperand::reference(&names, schema),
                    GcOperand::i64_local(epoch),
                ),
                function,
            ),
            function,
        );
        schema.release_i64_local(epoch, function);
        names.clear(function);
    }

    /// Falls through when the Global Environment Record `environment`
    /// declares none of the facts' names, so that each is the global object's
    /// property. The guard keeps the name table it last proved so: a table
    /// is replaced whenever a name joins it, and a name it holds stays
    /// declared, so the same table declares the same names.
    fn emit_no_global_lexical_or_branch(
        &mut self,
        facts: &[BuiltinEntryFactIr],
        environment: &GcLocal<Environment, Nullable>,
        miss: ControlTarget,
        function: &mut Function,
    ) -> Result<(), EmitError> {
        let schema = self.runtime_schema();
        let proved = self.next_site_record::<NamedBindingTable>()?;
        let names = schema
            .reserve_gc_local::<NamedBindingTable, Nullable>(function)
            .initialize(
                schema
                    .struct_type::<Environment>()
                    .field(EnvironmentSchema::NAMED_BINDINGS)
                    .read(environment, schema, function)
                    .reference(),
                function,
            );
        names.load(schema, function).is_null(function);
        function.instruction(&Instruction::I32Eqz);
        self.open_frame(ControlFrameKind::If, function);
        let _ = names.load(schema, function);
        let _ = proved.load(schema, function);
        function.instruction(&Instruction::RefEq);
        function.instruction(&Instruction::I32Eqz);
        self.open_frame(ControlFrameKind::If, function);
        // Once per table: a Script's global lexical declarations.
        function.rarely_reached();
        let entry = schema
            .reserve_gc_local::<NamedBinding, Nullable>(function)
            .initialize_null(schema, function);
        for fact in facts {
            let key = schema
                .reserve_gc_local::<StringValue, NonNullable>(function)
                .initialize(
                    self.emit_interned_string_reference(fact.global_name(), function)?,
                    function,
                );
            self.emit_find_own_named_binding(environment, &key, &entry, function);
            key.clear(function);
            entry.load(schema, function).is_null(function);
            function.instruction(&Instruction::I32Eqz);
            self.emit_branch_if_to_target(miss, function);
        }
        entry.clear(function);
        proved.store(
            names.load(schema, function).require_non_null(function),
            function,
        );
        self.pop_control(ControlFrameKind::If);
        function.instruction(&Instruction::End);
        self.pop_control(ControlFrameKind::If);
        function.instruction(&Instruction::End);
        names.clear(function);
        Ok(())
    }

    /// Falls through when `value` is the function object the current Realm
    /// created for `builtin` (an immutable identity check cached per cell).
    fn emit_realm_builtin_function_identity_or_branch(
        &mut self,
        value: &ValueLocals,
        builtin: &str,
        realm: &GcLocal<RealmRecord>,
        miss: ControlTarget,
        function: &mut Function,
    ) -> Result<(), EmitError> {
        let schema = self.runtime_schema();
        let functions = self.functions;
        let meta = functions.get(builtin).ok_or_else(|| {
            EmitError::unsupported("compiler invariant: builtin entry fact names no builtin")
        })?;
        enum NativeBuiltinKey {
            Standard(scriptw_ir::StandardBuiltinId),
            Host(scriptw_ir::HostBuiltinId),
        }
        let native_key = match (meta.standard_builtin, meta.host_builtin) {
            (Some(standard), None) => NativeBuiltinKey::Standard(standard),
            (None, Some(host)) => NativeBuiltinKey::Host(host),
            _ => {
                return Err(EmitError::unsupported(
                    "compiler invariant: builtin entry fact names no native builtin",
                ));
            }
        };
        let callable = self.emit_native_code_identity_or_branch(
            value,
            realm,
            miss,
            function,
            |code_local, schema, function| {
                let (kind, code) = match native_key {
                    NativeBuiltinKey::Standard(standard) => {
                        schema
                            .field(ExecutableCodeSchema::STANDARD_BUILTIN)
                            .read(code_local, schema, function);
                        (ExecutableCodeKind::StandardBuiltin, standard.encode())
                    }
                    NativeBuiltinKey::Host(host) => {
                        schema
                            .field(ExecutableCodeSchema::HOST_BUILTIN)
                            .read(code_local, schema, function);
                        (ExecutableCodeKind::HostBuiltin, host.encode())
                    }
                };
                function.instruction(&Instruction::I32Const(code));
                function.instruction(&Instruction::I32Ne);
                schema
                    .field(ExecutableCodeSchema::KIND)
                    .read(code_local, schema, function);
                function.instruction(&Instruction::I32Const(kind.encode()));
                function.instruction(&Instruction::I32Ne);
                function.instruction(&Instruction::I32Or);
            },
        )?;
        callable.clear(function);
        Ok(())
    }

    /// Live mutable-state verification for a fact whose binding identity in
    /// `value` (note: only `value.reference()` is guaranteed populated) is
    /// already proved for `realm`.
    fn emit_fact_mutable_state_or_branch(
        &mut self,
        fact: &BuiltinEntryFactIr,
        value: &ValueLocals,
        realm: &GcLocal<RealmRecord>,
        protected: &mut ProtectedPrototypeRows,
        miss: ControlTarget,
        function: &mut Function,
    ) -> Result<(), EmitError> {
        let schema = self.runtime_schema();
        match fact {
            BuiltinEntryFactIr::GlobalThis => Ok(()),
            BuiltinEntryFactIr::Namespace(namespace) => {
                let layout = namespace_layout(*namespace);
                let header = schema
                    .reserve_gc_local::<OrdinaryObject, NonNullable>(function)
                    .initialize(
                        value.sealed_reference_or_branch::<OrdinaryObject>(
                            schema,
                            self.local_branch_label(miss),
                            function,
                        ),
                        function,
                    );
                self.emit_realm_intrinsic_rows_or_branch(
                    &header,
                    Some(layout),
                    realm,
                    miss,
                    function,
                )?;
                self.emit_header_prototype_is_slot_or_branch(
                    &header,
                    realm,
                    NonArrayRealmIntrinsicSlot::ObjectPrototype,
                    miss,
                    function,
                );
                header.clear(function);
                protected.object = true;
                Ok(())
            }
            BuiltinEntryFactIr::Function {
                function: builtin, ..
            } => {
                let meta = self.functions.get(builtin.as_str()).ok_or_else(|| {
                    EmitError::unsupported(
                        "compiler invariant: builtin entry fact names no builtin",
                    )
                })?;
                let plan = guarded_builtin_plan(meta)?;
                protected.object = true;
                protected.function = true;
                let callable = value.sealed_reference_or_branch::<FunctionObject>(
                    schema,
                    self.local_branch_label(miss),
                    function,
                );
                let header = schema
                    .reserve_gc_local::<OrdinaryObject, NonNullable>(function)
                    .initialize(
                        schema
                            .field(FunctionObjectSchema::OBJECT)
                            .read_top(callable, function)
                            .reference(),
                        function,
                    );
                match plan {
                    GuardedBuiltinPlan::NonConstructorNative => {
                        let storage = schema.reserve_gc_local(function).initialize(
                            schema
                                .field(OrdinaryObjectSchema::PROPERTIES)
                                .read(&header, schema, function)
                                .reference(),
                            function,
                        );
                        storage.is_subtype::<CompactDataStorage>(schema, function);
                        storage.clear(function);
                        function.instruction(&Instruction::I32Eqz);
                        self.emit_branch_if_to_target(miss, function);
                        self.emit_header_prototype_is_slot_or_branch(
                            &header,
                            realm,
                            NonArrayRealmIntrinsicSlot::FunctionPrototype,
                            miss,
                            function,
                        );
                    }
                    GuardedBuiltinPlan::LayoutConstructor { layout, prototype } => {
                        self.emit_realm_intrinsic_rows_or_branch(
                            &header,
                            Some(layout),
                            realm,
                            miss,
                            function,
                        )?;
                        self.emit_header_prototype_is_slot_or_branch(
                            &header,
                            realm,
                            NonArrayRealmIntrinsicSlot::FunctionPrototype,
                            miss,
                            function,
                        );
                        match prototype {
                            GuardedLayoutPrototype::None
                            | GuardedLayoutPrototype::ProtectedObject
                            | GuardedLayoutPrototype::ProtectedFunction => {}
                            GuardedLayoutPrototype::ProtectedArray => protected.array = true,
                            GuardedLayoutPrototype::ProtectedString => protected.string = true,
                            GuardedLayoutPrototype::Layout {
                                slot,
                                layout: proto_layout,
                                parent,
                            } => {
                                self.emit_raw_slot_layout_prototype_or_branch(
                                    slot,
                                    proto_layout,
                                    parent,
                                    realm,
                                    miss,
                                    function,
                                )?;
                            }
                        }
                    }
                    GuardedBuiltinPlan::WatchedDictionaryConstructor {
                        parent_constructor,
                        prototype_slot,
                        parent_prototype,
                    } => {
                        self.emit_watched_dictionary_unchanged_or_branch(&header, miss, function);
                        self.emit_constructor_parent_or_branch(
                            &header,
                            parent_constructor,
                            realm,
                            miss,
                            function,
                        );
                        self.emit_raw_slot_watched_prototype_or_branch(
                            prototype_slot,
                            parent_prototype,
                            realm,
                            miss,
                            function,
                        )?;
                    }
                    GuardedBuiltinPlan::Unprovable => {
                        self.emit_branch_to_target(miss, function);
                    }
                }
                header.clear(function);
                Ok(())
            }
        }
    }

    /// Falls through while `header.PROTOTYPE` is the already-materialized
    /// Realm intrinsic at `expected_slot`.
    fn emit_header_prototype_is_slot_or_branch<N: GcFieldNullability>(
        &mut self,
        header: &GcLocal<OrdinaryObject, N>,
        realm: &GcLocal<RealmRecord>,
        expected_slot: NonArrayRealmIntrinsicSlot,
        miss: ControlTarget,
        function: &mut Function,
    ) {
        let schema = self.runtime_schema();
        let expected = schema.reserve_value_local(function);
        self.emit_try_load_ready_non_array_realm_intrinsic_or_branch(
            realm,
            expected_slot,
            &expected,
            miss,
            function,
        );
        schema
            .field(OrdinaryObjectSchema::PROTOTYPE)
            .read(header, schema, function);
        expected.reference().load(function);
        function.instruction(&Instruction::RefEq);
        function.instruction(&Instruction::I32Eqz);
        expected.clear(function);
        self.emit_branch_if_to_target(miss, function);
    }

    /// Checks a layout-backed prototype slot WITHOUT materializing it: if the
    /// raw slot still holds `Undefined`, it was never observed or mutated
    /// (though any non-`Object.prototype` parent is still checked raw if
    /// already materialized); if materialized, verifies its intrinsic rows for
    /// `realm` and its `[[Prototype]]` chain.
    fn emit_raw_slot_layout_prototype_or_branch(
        &mut self,
        slot: NonArrayRealmIntrinsicSlot,
        layout: IntrinsicPropertyLayoutId,
        parent: GuardedPrototypeParent,
        realm: &GcLocal<RealmRecord>,
        miss: ControlTarget,
        function: &mut Function,
    ) -> Result<(), EmitError> {
        if !self.strings.has_intrinsic_property_layout(layout)? {
            self.emit_branch_to_target(miss, function);
            return Ok(());
        }
        let schema = self.runtime_schema();
        let proto_val = schema.reserve_value_local(function);
        let done = self.open_frame(ControlFrameKind::Block, function);
        let not_materialized = self.open_frame(ControlFrameKind::Block, function);
        self.emit_try_load_ready_non_array_realm_intrinsic_or_branch(
            realm,
            slot,
            &proto_val,
            not_materialized,
            function,
        );
        let proto_header = schema.reserve_gc_local(function).initialize(
            self.emit_object_header_projection(&proto_val, function),
            function,
        );
        self.emit_realm_intrinsic_rows_or_branch(
            &proto_header,
            Some(layout),
            realm,
            miss,
            function,
        )?;
        self.emit_prototype_parent_or_branch(&proto_header, parent, realm, miss, function)?;
        proto_header.clear(function);
        self.emit_branch_to_target(done, function);
        self.pop_control(ControlFrameKind::Block);
        function.instruction(&Instruction::End);
        self.emit_raw_parent_prototype_if_materialized_or_branch(parent, realm, miss, function)?;
        self.pop_control(ControlFrameKind::Block);
        function.instruction(&Instruction::End);
        proto_val.clear(function);
        Ok(())
    }

    /// Checks a watched-dictionary prototype slot WITHOUT materializing it:
    /// passes if still `Undefined` (while still checking any non-`Object.prototype`
    /// parent raw if already materialized); if materialized, verifies every
    /// entry in its dictionary is live and `WATCHED` and its `[[Prototype]]`
    /// chain is unchanged.
    fn emit_raw_slot_watched_prototype_or_branch(
        &mut self,
        slot: NonArrayRealmIntrinsicSlot,
        parent: GuardedPrototypeParent,
        realm: &GcLocal<RealmRecord>,
        miss: ControlTarget,
        function: &mut Function,
    ) -> Result<(), EmitError> {
        let schema = self.runtime_schema();
        let proto_val = schema.reserve_value_local(function);
        let done = self.open_frame(ControlFrameKind::Block, function);
        let not_materialized = self.open_frame(ControlFrameKind::Block, function);
        self.emit_try_load_ready_non_array_realm_intrinsic_or_branch(
            realm,
            slot,
            &proto_val,
            not_materialized,
            function,
        );
        let proto_header = schema.reserve_gc_local(function).initialize(
            self.emit_object_header_projection(&proto_val, function),
            function,
        );
        self.emit_watched_dictionary_unchanged_or_branch(&proto_header, miss, function);
        self.emit_prototype_parent_or_branch(&proto_header, parent, realm, miss, function)?;
        proto_header.clear(function);
        self.emit_branch_to_target(done, function);
        self.pop_control(ControlFrameKind::Block);
        function.instruction(&Instruction::End);
        self.emit_raw_parent_prototype_if_materialized_or_branch(parent, realm, miss, function)?;
        self.pop_control(ControlFrameKind::Block);
        function.instruction(&Instruction::End);
        proto_val.clear(function);
        Ok(())
    }

    /// When a derived prototype slot is still unmaterialized, its parent
    /// (`EventTarget.prototype`, `Error.prototype`, or `%TypedArray%.prototype`)
    /// may already have been materialized and mutated before the child is built.
    fn emit_raw_parent_prototype_if_materialized_or_branch(
        &mut self,
        parent: GuardedPrototypeParent,
        realm: &GcLocal<RealmRecord>,
        miss: ControlTarget,
        function: &mut Function,
    ) -> Result<(), EmitError> {
        match parent {
            GuardedPrototypeParent::ObjectPrototype => Ok(()),
            GuardedPrototypeParent::EventTargetPrototype => self
                .emit_raw_slot_layout_prototype_or_branch(
                    NonArrayRealmIntrinsicSlot::EventTargetPrototype,
                    IntrinsicPropertyLayoutId::EventTargetPrototype,
                    GuardedPrototypeParent::ObjectPrototype,
                    realm,
                    miss,
                    function,
                ),
            GuardedPrototypeParent::ErrorPrototype => self
                .emit_raw_slot_watched_prototype_or_branch(
                    NonArrayRealmIntrinsicSlot::ErrorPrototype,
                    GuardedPrototypeParent::ObjectPrototype,
                    realm,
                    miss,
                    function,
                ),
            GuardedPrototypeParent::TypedArrayPrototype => self
                .emit_raw_slot_watched_prototype_or_branch(
                    NonArrayRealmIntrinsicSlot::TypedArrayPrototype,
                    GuardedPrototypeParent::ObjectPrototype,
                    realm,
                    miss,
                    function,
                ),
        }
    }

    fn emit_constructor_parent_or_branch<N: GcFieldNullability>(
        &mut self,
        header: &GcLocal<OrdinaryObject, N>,
        parent: GuardedConstructorParent,
        realm: &GcLocal<RealmRecord>,
        miss: ControlTarget,
        function: &mut Function,
    ) {
        let schema = self.runtime_schema();
        match parent {
            GuardedConstructorParent::FunctionPrototype => {
                self.emit_header_prototype_is_slot_or_branch(
                    header,
                    realm,
                    NonArrayRealmIntrinsicSlot::FunctionPrototype,
                    miss,
                    function,
                );
            }
            GuardedConstructorParent::ErrorConstructor
            | GuardedConstructorParent::TypedArrayConstructor => {
                let parent_slot = match parent {
                    GuardedConstructorParent::ErrorConstructor => {
                        NonArrayRealmIntrinsicSlot::ErrorConstructor
                    }
                    GuardedConstructorParent::TypedArrayConstructor => {
                        NonArrayRealmIntrinsicSlot::TypedArrayConstructor
                    }
                    GuardedConstructorParent::FunctionPrototype => unreachable!(),
                };
                let parent_val = schema.reserve_value_local(function);
                self.emit_try_load_ready_non_array_realm_intrinsic_or_branch(
                    realm,
                    parent_slot,
                    &parent_val,
                    miss,
                    function,
                );
                schema
                    .field(OrdinaryObjectSchema::PROTOTYPE)
                    .read(header, schema, function);
                parent_val.reference().load(function);
                function.instruction(&Instruction::RefEq);
                function.instruction(&Instruction::I32Eqz);
                self.emit_branch_if_to_target(miss, function);
                let parent_header = schema.reserve_gc_local(function).initialize(
                    self.emit_object_header_projection(&parent_val, function),
                    function,
                );
                parent_val.clear(function);
                self.emit_watched_dictionary_unchanged_or_branch(&parent_header, miss, function);
                self.emit_header_prototype_is_slot_or_branch(
                    &parent_header,
                    realm,
                    NonArrayRealmIntrinsicSlot::FunctionPrototype,
                    miss,
                    function,
                );
                parent_header.clear(function);
            }
        }
    }

    fn emit_prototype_parent_or_branch<N: GcFieldNullability>(
        &mut self,
        header: &GcLocal<OrdinaryObject, N>,
        parent: GuardedPrototypeParent,
        realm: &GcLocal<RealmRecord>,
        miss: ControlTarget,
        function: &mut Function,
    ) -> Result<(), EmitError> {
        let schema = self.runtime_schema();
        match parent {
            GuardedPrototypeParent::ObjectPrototype => {
                self.emit_header_prototype_is_slot_or_branch(
                    header,
                    realm,
                    NonArrayRealmIntrinsicSlot::ObjectPrototype,
                    miss,
                    function,
                );
                Ok(())
            }
            GuardedPrototypeParent::EventTargetPrototype => {
                let parent_val = schema.reserve_value_local(function);
                self.emit_try_load_ready_non_array_realm_intrinsic_or_branch(
                    realm,
                    NonArrayRealmIntrinsicSlot::EventTargetPrototype,
                    &parent_val,
                    miss,
                    function,
                );
                schema
                    .field(OrdinaryObjectSchema::PROTOTYPE)
                    .read(header, schema, function);
                parent_val.reference().load(function);
                function.instruction(&Instruction::RefEq);
                function.instruction(&Instruction::I32Eqz);
                self.emit_branch_if_to_target(miss, function);
                let parent_header = schema.reserve_gc_local(function).initialize(
                    self.emit_object_header_projection(&parent_val, function),
                    function,
                );
                parent_val.clear(function);
                self.emit_realm_intrinsic_rows_or_branch(
                    &parent_header,
                    Some(IntrinsicPropertyLayoutId::EventTargetPrototype),
                    realm,
                    miss,
                    function,
                )?;
                self.emit_header_prototype_is_slot_or_branch(
                    &parent_header,
                    realm,
                    NonArrayRealmIntrinsicSlot::ObjectPrototype,
                    miss,
                    function,
                );
                parent_header.clear(function);
                Ok(())
            }
            GuardedPrototypeParent::ErrorPrototype
            | GuardedPrototypeParent::TypedArrayPrototype => {
                let parent_slot = match parent {
                    GuardedPrototypeParent::ErrorPrototype => {
                        NonArrayRealmIntrinsicSlot::ErrorPrototype
                    }
                    GuardedPrototypeParent::TypedArrayPrototype => {
                        NonArrayRealmIntrinsicSlot::TypedArrayPrototype
                    }
                    GuardedPrototypeParent::ObjectPrototype
                    | GuardedPrototypeParent::EventTargetPrototype => unreachable!(),
                };
                let parent_val = schema.reserve_value_local(function);
                self.emit_try_load_ready_non_array_realm_intrinsic_or_branch(
                    realm,
                    parent_slot,
                    &parent_val,
                    miss,
                    function,
                );
                schema
                    .field(OrdinaryObjectSchema::PROTOTYPE)
                    .read(header, schema, function);
                parent_val.reference().load(function);
                function.instruction(&Instruction::RefEq);
                function.instruction(&Instruction::I32Eqz);
                self.emit_branch_if_to_target(miss, function);
                let parent_header = schema.reserve_gc_local(function).initialize(
                    self.emit_object_header_projection(&parent_val, function),
                    function,
                );
                parent_val.clear(function);
                self.emit_watched_dictionary_unchanged_or_branch(&parent_header, miss, function);
                self.emit_header_prototype_is_slot_or_branch(
                    &parent_header,
                    realm,
                    NonArrayRealmIntrinsicSlot::ObjectPrototype,
                    miss,
                    function,
                );
                parent_header.clear(function);
                Ok(())
            }
        }
    }

    /// Falls through while `header` still holds a non-empty dictionary whose
    /// entries in `0..LENGTH` are all non-null and `WATCHED`: every initial
    /// bootstrap entry of a demand-family intrinsic is marked `WATCHED`, and
    /// any write, redefinition, deletion, or new property addition either
    /// clears `WATCHED`, leaves a null tombstone, or appends an unwatched entry.
    fn emit_watched_dictionary_unchanged_or_branch<N: GcFieldNullability>(
        &mut self,
        header: &GcLocal<OrdinaryObject, N>,
        miss: ControlTarget,
        function: &mut Function,
    ) {
        let schema = self.runtime_schema();
        let base = schema.reserve_gc_local(function).initialize(
            schema
                .field(OrdinaryObjectSchema::PROPERTIES)
                .read(header, schema, function)
                .reference(),
            function,
        );
        let dict = schema.reserve_gc_local(function).initialize(
            base.sealed_subtype_or_branch::<OrdinaryPropertyStorage>(
                schema,
                self.local_branch_label(miss),
                function,
            ),
            function,
        );
        base.clear(function);
        let length = schema.reserve_i32_local(function);
        schema
            .field(OrdinaryPropertyStorageSchema::LENGTH)
            .read(&dict, schema, function)
            .store(length, function);
        length.load(function);
        function.instruction(&Instruction::I32Eqz);
        self.emit_branch_if_to_target(miss, function);
        let entries = schema.reserve_gc_local(function).initialize(
            schema
                .field(OrdinaryPropertyStorageSchema::ENTRIES)
                .read(&dict, schema, function)
                .reference(),
            function,
        );
        dict.clear(function);
        let index = schema.reserve_i32_local(function);
        index.set_constant(0, function);
        let done = self.open_frame(ControlFrameKind::Block, function);
        let repeat = self.open_frame(ControlFrameKind::Loop, function);
        index.load(function);
        length.load(function);
        function.instruction(&Instruction::I32GeU);
        self.emit_branch_if_to_target(done, function);
        let maybe = schema
            .reserve_gc_local::<PropertyEntry, Nullable>(function)
            .initialize(
                schema
                    .array_type::<PropertyTable>()
                    .read(&entries, index, schema, function)
                    .reference(),
                function,
            );
        maybe.load(schema, function).is_null(function);
        self.emit_branch_if_to_target(miss, function);
        let entry = schema.reserve_gc_local(function).initialize(
            maybe.load(schema, function).require_non_null(function),
            function,
        );
        maybe.clear(function);
        schema
            .field(PropertyEntrySchema::WATCHED)
            .read(&entry, schema, function);
        entry.clear(function);
        function.instruction(&Instruction::I32Eqz);
        self.emit_branch_if_to_target(miss, function);
        index.load(function);
        function.instruction(&Instruction::I32Const(1));
        function.instruction(&Instruction::I32Add);
        index.store(function);
        self.emit_branch_to_target(repeat, function);
        self.pop_control(ControlFrameKind::Loop);
        function.instruction(&Instruction::End);
        self.pop_control(ControlFrameKind::Block);
        function.instruction(&Instruction::End);
        schema.release_i32_local(index, function);
        entries.clear(function);
        schema.release_i32_local(length, function);
    }

    /// The function object `value` is, after branching to `miss` unless it
    /// is one whose context is `realm` and whose immutable code passes
    /// `differs`, which leaves on the stack whether the code is another's.
    fn emit_native_code_identity_or_branch(
        &mut self,
        value: &ValueLocals,
        realm: &GcLocal<RealmRecord>,
        miss: ControlTarget,
        function: &mut Function,
        differs: impl FnOnce(&GcLocal<crate::gc_types::ExecutableCode>, &RuntimeSchema, &mut Function),
    ) -> Result<GcLocal<FunctionObject>, EmitError> {
        let schema = self.runtime_schema();
        let callable = schema.reserve_non_null_gc_local(function).initialize(
            value.sealed_reference_or_branch::<FunctionObject>(
                schema,
                self.local_branch_label(miss),
                function,
            ),
            function,
        );
        let context = schema.reserve_gc_local(function).initialize(
            schema
                .field(FunctionObjectSchema::CONTEXT)
                .read(&callable, schema, function)
                .reference(),
            function,
        );
        schema
            .field(FunctionContextSchema::REALM)
            .read(&context, schema, function);
        context.clear(function);
        let _ = realm.load(schema, function);
        function.instruction(&Instruction::RefEq);
        function.instruction(&Instruction::I32Eqz);
        self.emit_branch_if_to_target(miss, function);
        let code = schema.reserve_gc_local(function).initialize(
            schema
                .field(FunctionObjectSchema::CODE)
                .read(&callable, schema, function)
                .reference(),
            function,
        );
        differs(&code, schema, function);
        code.clear(function);
        self.emit_branch_if_to_target(miss, function);
        Ok(callable)
    }

    /// Falls through while `header` still holds intrinsic rows made for
    /// `realm`, of `layout` when the header's identity is not already known.
    /// An intrinsic header never regains rows it lost, and no other header
    /// is allocated with a Realm's rows of that layout.
    fn emit_realm_intrinsic_rows_or_branch<N: GcFieldNullability>(
        &mut self,
        header: &GcLocal<OrdinaryObject, N>,
        layout: Option<IntrinsicPropertyLayoutId>,
        realm: &GcLocal<RealmRecord>,
        miss: ControlTarget,
        function: &mut Function,
    ) -> Result<(), EmitError> {
        let schema = self.runtime_schema();
        let address = match layout {
            Some(layout) => {
                if !self.strings.has_intrinsic_property_layout(layout)? {
                    // No rows to compare with: the fact is never proved.
                    self.emit_branch_to_target(miss, function);
                    return Ok(());
                }
                Some(
                    self.strings
                        .intrinsic_property_layout_span(layout)?
                        .address(),
                )
            }
            None => None,
        };
        let storage = schema
            .reserve_gc_local::<ObjectPropertyStorage, Nullable>(function)
            .initialize(
                schema
                    .field(OrdinaryObjectSchema::PROPERTIES)
                    .read(header, schema, function)
                    .reference()
                    .nullable(),
                function,
            );
        let rows = schema
            .reserve_gc_local::<IntrinsicPropertyStorage, Nullable>(function)
            .initialize(
                storage
                    .sealed_subtype_or_branch::<IntrinsicPropertyStorage>(
                        schema,
                        self.local_branch_label(miss),
                        function,
                    )
                    .nullable(),
                function,
            );
        storage.clear(function);
        schema
            .field(IntrinsicPropertyStorageSchema::REALM)
            .read(&rows, schema, function);
        let _ = realm.load(schema, function);
        function.instruction(&Instruction::RefEq);
        function.instruction(&Instruction::I32Eqz);
        self.emit_branch_if_to_target(miss, function);
        if let Some(address) = address {
            schema
                .field(IntrinsicPropertyStorageSchema::ADDRESS)
                .read(&rows, schema, function);
            function.instruction(&Instruction::I32Const(address as i32));
            function.instruction(&Instruction::I32Ne);
            self.emit_branch_if_to_target(miss, function);
        }
        rows.clear(function);
        Ok(())
    }
}
