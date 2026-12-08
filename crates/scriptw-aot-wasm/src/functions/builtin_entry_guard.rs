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
    BuiltinEntryProof, BuiltinEntryProofSchema, Environment, EnvironmentSchema, ExecutableCodeKind,
    ExecutableCodeSchema, FunctionContextSchema, FunctionObject, FunctionObjectSchema,
    GcFieldNullability, GcI32Constant, GcLocal, GcOperand, GlobalReadSiteRecord,
    GlobalReadSiteRecordSchema, I32Local, IntrinsicPropertyStorage, IntrinsicPropertyStorageSchema,
    NamedBinding, NamedBindingTable, NonNullable, Nullable, ObjectPropertyStorage, OrdinaryObject,
    OrdinaryObjectSchema, OrdinaryPropertyStorage, OrdinaryPropertyStorageSchema,
    PropertyDescriptorSchema, PropertyEntry, PropertyEntrySchema, PropertyTable, RealmRecord,
    RealmRecordSchema, RuntimeSchema, SiteRecordGlobal, StoredValueSchema, StringValue,
    ValueLocals,
};
use crate::heap::{DemandConstructor, DescriptorMask, ErrorIntrinsicConstructor};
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
    /// host globals, etc.): keeps its initial `length`/`name` in inline-compact
    /// storage (`INLINE_SHAPE != null`) until the first own-property mutation promotes it.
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
            // On a miss the site may just have installed its record, or the
            // live entry may hold a recipe. Check the refreshed record before
            // observing the descriptor. Only the data arm can resolve a
            // recipe, and the resolver runs no source code.
            function.rarely_reached();
            let record = schema
                .reserve_gc_local::<GlobalReadSiteRecord, Nullable>(function)
                .initialize(site.load(schema, function), function);
            record.load(schema, function).is_null(function);
            self.emit_branch_if_to_target(miss, function);
            schema
                .field(GlobalReadSiteRecordSchema::ENVIRONMENT)
                .read(&record, schema, function);
            let _ = environment.load(schema, function);
            function.instruction(&Instruction::RefEq);
            function.instruction(&Instruction::I32Eqz);
            self.emit_branch_if_to_target(miss, function);
            let entry = schema
                .field(GlobalReadSiteRecordSchema::ENTRY)
                .read(&record, schema, function)
                .reference();
            let descriptor = schema.reserve_gc_local(function).initialize(
                schema
                    .field(PropertyEntrySchema::DESCRIPTOR)
                    .read_top(entry, function)
                    .reference()
                    .nullable(),
                function,
            );
            record.clear(function);
            schema
                .field(PropertyDescriptorSchema::FLAGS)
                .read(&descriptor, schema, function);
            function.instruction(&Instruction::I32Const(DescriptorMask::ACCESSOR.as_i32()));
            function.instruction(&Instruction::I32And);
            self.emit_branch_if_to_target(miss, function);
            self.emit_descriptor_data_value_into(&descriptor, &value, function);
            descriptor.clear(function);
            self.pop_control(ControlFrameKind::If);
            function.instruction(&Instruction::End);
            self.emit_fact_identity_and_shape_or_branch(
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
        self.emit_keep_builtin_entry_proof(whole, &sites, &global, &realm, function);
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
    fn emit_keep_builtin_entry_proof(
        &mut self,
        whole: SiteRecordGlobal<BuiltinEntryProof>,
        sites: &[SiteRecordGlobal<GlobalReadSiteRecord>],
        environment: &GcLocal<Environment>,
        realm: &GcLocal<RealmRecord>,
        function: &mut Function,
    ) {
        let schema = self.runtime_schema();
        for site in sites {
            // Each private site still holds the record that answered its fact.
            let entry = schema.reserve_gc_local(function).initialize(
                schema
                    .field(GlobalReadSiteRecordSchema::ENTRY)
                    .read_top(site.load(schema, function), function)
                    .reference(),
                function,
            );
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

    /// Returns the callable after verifying its Realm and native code.
    fn emit_realm_builtin_function_identity_or_branch(
        &mut self,
        value: &ValueLocals,
        meta: &WasmFunctionMeta,
        realm: &GcLocal<RealmRecord>,
        miss: ControlTarget,
        function: &mut Function,
    ) -> Result<GcLocal<FunctionObject>, EmitError> {
        let schema = self.runtime_schema();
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
        self.emit_native_code_identity_or_branch(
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
        )
    }

    fn emit_fact_identity_and_shape_or_branch(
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
            BuiltinEntryFactIr::GlobalThis => {
                let stored = schema
                    .field(RealmRecordSchema::GLOBAL_THIS)
                    .read(realm, schema, function)
                    .reference();
                schema
                    .field(StoredValueSchema::REFERENCE)
                    .read_top(stored, function);
                value.reference().load(function);
                function.instruction(&Instruction::RefEq);
                function.instruction(&Instruction::I32Eqz);
                self.emit_branch_if_to_target(miss, function);
                Ok(())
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
                let callable = self.emit_realm_builtin_function_identity_or_branch(
                    value, meta, realm, miss, function,
                )?;
                let header = schema.reserve_gc_local(function).initialize(
                    schema
                        .field(FunctionObjectSchema::OBJECT)
                        .read(&callable, schema, function)
                        .reference(),
                    function,
                );
                callable.clear(function);
                match plan {
                    GuardedBuiltinPlan::NonConstructorNative => {
                        schema
                            .field(OrdinaryObjectSchema::INLINE_SHAPE)
                            .read(&header, schema, function)
                            .reference()
                            .is_null(function);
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
        let base = schema
            .reserve_gc_local::<ObjectPropertyStorage, Nullable>(function)
            .initialize(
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
                    .reference(),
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

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum IntrinsicMethodReceiver {
    MapPrototype,
    ObjectConstructor,
    NumberConstructor,
    Math,
    Json,
    ArrayPrototype,
    StringPrototype,
}

impl IntrinsicMethodReceiver {
    pub(super) fn layout(self) -> IntrinsicPropertyLayoutId {
        match self {
            Self::MapPrototype => IntrinsicPropertyLayoutId::MapPrototype,
            Self::ObjectConstructor => IntrinsicPropertyLayoutId::ObjectConstructor,
            Self::NumberConstructor => IntrinsicPropertyLayoutId::NumberConstructor,
            Self::Math => IntrinsicPropertyLayoutId::Math,
            Self::Json => IntrinsicPropertyLayoutId::Json,
            Self::ArrayPrototype => IntrinsicPropertyLayoutId::ArrayPrototype,
            Self::StringPrototype => IntrinsicPropertyLayoutId::StringPrototype,
        }
    }
}

#[derive(Clone, Copy)]
pub(super) enum IntrinsicMethodReadTarget {
    Single {
        owner: IntrinsicMethodReceiver,
        property: crate::data::RNamedDataProperty,
        require_current_realm: bool,
    },
    StringOrArray {
        string_property: crate::data::RNamedDataProperty,
        array_property: crate::data::RNamedDataProperty,
    },
}

impl FunctionBuilder<'_> {
    /// Acquire the actual data property's resolved value before arguments. Row
    /// promotion, an unmaterialized group, or a different layout takes the Get.
    /// When `proven` is supplied, writes `1` on an inline cache hit (which
    /// proves the current Realm's unmodified intrinsic method when
    /// `require_current_realm` is set or the receiver is a current-Realm
    /// prototype) and `0` on the fallback Get.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn compile_intrinsic_method_read(
        &mut self,
        target_plan: IntrinsicMethodReadTarget,
        expression: &TypedExpr,
        target: &TypedExpr,
        name: &str,
        callee: &ValueLocals,
        proven: Option<I32Local>,
        f: &mut Function,
    ) -> Result<(), EmitError> {
        let s = self.runtime_schema();
        let receiver = s.reserve_value_local(f);
        self.compile_expr_to_value(target, &receiver, f)?;
        self.emit_propagate_current_throw_if_needed(f);
        let done = self.open_frame(ControlFrameKind::Block, f);
        let miss = self.open_frame(ControlFrameKind::Block, f);
        self.rarely_taken(miss, f);
        let label = self.local_branch_label(miss);
        match target_plan {
            IntrinsicMethodReadTarget::Single {
                owner: IntrinsicMethodReceiver::ArrayPrototype,
                property,
                ..
            } => {
                self.emit_cached_array_prototype_method(&receiver, property, callee, miss, f);
            }
            IntrinsicMethodReadTarget::Single {
                owner: IntrinsicMethodReceiver::StringPrototype,
                property,
                ..
            } => {
                self.emit_cached_string_prototype_method(&receiver, property, callee, miss, f);
            }
            IntrinsicMethodReadTarget::Single {
                owner,
                property,
                require_current_realm,
            } => {
                let header = match owner {
                    IntrinsicMethodReceiver::MapPrototype => {
                        self.emit_unshadowed_map_prototype(&receiver, miss, f)
                    }
                    IntrinsicMethodReceiver::Math | IntrinsicMethodReceiver::Json => {
                        s.reserve_non_null_gc_local(f).initialize(
                            receiver.sealed_reference_or_branch::<OrdinaryObject>(s, label, f),
                            f,
                        )
                    }
                    IntrinsicMethodReceiver::ObjectConstructor
                    | IntrinsicMethodReceiver::NumberConstructor => {
                        let constructor = s.reserve_non_null_gc_local(f).initialize(
                            receiver.sealed_reference_or_branch::<FunctionObject>(s, label, f),
                            f,
                        );
                        let header = s.reserve_non_null_gc_local(f).initialize(
                            s.field(FunctionObjectSchema::OBJECT)
                                .read(&constructor, s, f)
                                .reference(),
                            f,
                        );
                        constructor.clear(f);
                        header
                    }
                    IntrinsicMethodReceiver::ArrayPrototype
                    | IntrinsicMethodReceiver::StringPrototype => unreachable!(),
                };
                // MapPrototype already verified `header` is this Realm's
                // canonical %Map.prototype%, so only namespace/constructor
                // reads need an explicit IntrinsicPropertyStorage::REALM check.
                let check_realm =
                    require_current_realm && owner != IntrinsicMethodReceiver::MapPrototype;
                self.emit_cached_intrinsic_method(&header, property, callee, check_realm, miss, f);
                header.clear(f);
            }
            IntrinsicMethodReadTarget::StringOrArray {
                string_property,
                array_property,
            } => {
                debug_assert!(
                    proven.is_none(),
                    "polymorphic StringOrArray read does not witness a single builtin"
                );
                let not_string = self.open_frame(ControlFrameKind::Block, f);
                self.emit_cached_string_prototype_method(
                    &receiver,
                    string_property,
                    callee,
                    not_string,
                    f,
                );
                self.emit_branch_to_target(done, f);
                self.pop_control(ControlFrameKind::Block);
                f.instruction(&Instruction::End);
                self.emit_cached_array_prototype_method(&receiver, array_property, callee, miss, f);
            }
        }
        if let Some(flag) = proven {
            flag.set_constant(1, f);
        }
        self.emit_branch_to_target(done, f);
        self.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);
        f.rarely_reached();
        if let Some(flag) = proven {
            flag.set_constant(0, f);
        }
        match &expression.expr {
            ExprIr::PropertyRead { key, .. } => {
                self.compile_property_read_from_locals(target, key, &receiver, callee, f)?
            }
            ExprIr::SpecOperation {
                operation,
                operands,
            } => {
                if self.plans_static_read(target, &PropertyKeyIr::StaticString(name.to_owned())) {
                    // Same static GetV site as the unspecialized expression, allocated once.
                    self.emit_planned_property_read(target, name, &receiver, callee, f)?;
                } else {
                    // Preserve GetV's ToObject and receiver semantics with the base
                    // already acquired. Its original type facts determine site allocation.
                    self.push_scope();
                    let (saved, binding) =
                        self.retain_expression_operand("\0intrinsic.method.base", &receiver, f);
                    let base = TypedExpr::from_info(target.value_info(), saved.expr);
                    self.compile_spec_operation_to_locals(
                        *operation,
                        &[base, operands[1].clone()],
                        callee,
                        f,
                    )?;
                    self.pop_scope();
                    self.release_local_binding(binding, f);
                }
            }
            _ => unreachable!("intrinsic method lookup requires a static member"),
        }
        self.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);
        receiver.clear(f);
        Ok(())
    }

    /// The Map header starts with an empty own dictionary. Only the original
    /// current-Realm prototype can supply a cached inherited method.
    fn emit_unshadowed_map_prototype(
        &mut self,
        receiver: &ValueLocals,
        miss: ControlTarget,
        f: &mut Function,
    ) -> GcLocal<OrdinaryObject> {
        use crate::gc_types::{MapObject, MapObjectSchema};
        let s = self.runtime_schema();
        let label = self.local_branch_label(miss);
        let map = s.reserve_non_null_gc_local(f).initialize(
            receiver.sealed_reference_or_branch::<MapObject>(s, label, f),
            f,
        );
        let header = s.reserve_non_null_gc_local(f).initialize(
            s.field(MapObjectSchema::OBJECT)
                .read(&map, s, f)
                .reference(),
            f,
        );
        map.clear(f);
        let properties = s
            .reserve_gc_local::<ObjectPropertyStorage, Nullable>(f)
            .initialize(
                s.field(OrdinaryObjectSchema::PROPERTIES)
                    .read(&header, s, f)
                    .reference(),
                f,
            );
        let dictionary = s.reserve_non_null_gc_local(f).initialize(
            properties.sealed_subtype_or_branch::<OrdinaryPropertyStorage>(s, label, f),
            f,
        );
        properties.clear(f);
        s.field(OrdinaryPropertyStorageSchema::LENGTH)
            .read(&dictionary, s, f);
        dictionary.clear(f);
        self.emit_branch_if_to_target(miss, f);

        let realm = self.load_current_realm(f);
        let prototype = s.reserve_value_local(f);
        self.emit_try_load_ready_non_array_realm_intrinsic_or_branch(
            &realm,
            NonArrayRealmIntrinsicSlot::MapPrototype,
            &prototype,
            miss,
            f,
        );
        realm.clear(f);
        s.field(OrdinaryObjectSchema::PROTOTYPE).read(&header, s, f);
        header.clear(f);
        prototype.reference().load(f);
        f.instruction(&Instruction::RefEq);
        f.instruction(&Instruction::I32Eqz);
        self.emit_branch_if_to_target(miss, f);
        let parent = s.reserve_non_null_gc_local(f).initialize(
            prototype.sealed_reference_or_branch::<OrdinaryObject>(s, label, f),
            f,
        );
        prototype.clear(f);
        parent
    }

    /// Arrays start with an empty own dictionary. When an actual ArrayObject
    /// inherits directly from the current Realm's untouched %Array.prototype%,
    /// its cached prototype method is read directly in P and proves the
    /// current Realm's canonical builtin.
    fn emit_cached_array_prototype_method(
        &mut self,
        receiver: &ValueLocals,
        property: crate::data::RNamedDataProperty,
        callee: &ValueLocals,
        miss: ControlTarget,
        f: &mut Function,
    ) {
        use crate::gc_types::{ArrayObject, ArrayObjectSchema, RealmProtectorsSchema};
        let s = self.runtime_schema();
        let label = self.local_branch_label(miss);
        let array = s.reserve_non_null_gc_local(f).initialize(
            receiver.sealed_reference_or_branch::<ArrayObject>(s, label, f),
            f,
        );
        let header = s.reserve_non_null_gc_local(f).initialize(
            s.field(ArrayObjectSchema::OBJECT)
                .read(&array, s, f)
                .reference(),
            f,
        );
        array.clear(f);
        let properties = s
            .reserve_gc_local::<ObjectPropertyStorage, Nullable>(f)
            .initialize(
                s.field(OrdinaryObjectSchema::PROPERTIES)
                    .read(&header, s, f)
                    .reference(),
                f,
            );
        let dictionary = s.reserve_non_null_gc_local(f).initialize(
            properties.sealed_subtype_or_branch::<OrdinaryPropertyStorage>(s, label, f),
            f,
        );
        properties.clear(f);
        s.field(OrdinaryPropertyStorageSchema::LENGTH)
            .read(&dictionary, s, f);
        dictionary.clear(f);
        self.emit_branch_if_to_target(miss, f);

        let realm = self.load_current_realm(f);
        let protectors = s.reserve_non_null_gc_local(f).initialize(
            s.field(RealmRecordSchema::PROTECTORS)
                .read(&realm, s, f)
                .reference()
                .non_null_or_branch(label, f),
            f,
        );
        realm.clear(f);
        let array_proto = s.reserve_non_null_gc_local(f).initialize(
            s.field(RealmProtectorsSchema::ARRAY_PROTOTYPE)
                .read(&protectors, s, f)
                .reference(),
            f,
        );
        s.field(OrdinaryObjectSchema::PROTOTYPE).read(&header, s, f);
        header.clear(f);
        let _ = array_proto.load(s, f);
        f.instruction(&Instruction::RefEq);
        f.instruction(&Instruction::I32Eqz);
        self.emit_branch_if_to_target(miss, f);

        let rows = s.reserve_non_null_gc_local(f).initialize(
            s.field(RealmProtectorsSchema::ARRAY_PROTOTYPE_ROWS)
                .read(&protectors, s, f)
                .reference()
                .non_null_or_branch(label, f),
            f,
        );
        protectors.clear(f);
        let proto_header = s
            .field(ArrayObjectSchema::OBJECT)
            .read(&array_proto, s, f)
            .reference();
        array_proto.clear(f);
        s.field(OrdinaryObjectSchema::PROPERTIES)
            .read_top(proto_header, f);
        let _ = rows.load(s, f);
        f.instruction(&Instruction::RefEq);
        f.instruction(&Instruction::I32Eqz);
        self.emit_branch_if_to_target(miss, f);

        self.emit_read_cached_intrinsic_slot(&rows, property, callee, miss, f);
        rows.clear(f);
    }

    /// Primitive Strings have no own non-index named properties, so an
    /// untouched current-Realm %String.prototype% answers cached method reads
    /// directly without boxing or calling into R.
    fn emit_cached_string_prototype_method(
        &mut self,
        receiver: &ValueLocals,
        property: crate::data::RNamedDataProperty,
        callee: &ValueLocals,
        miss: ControlTarget,
        f: &mut Function,
    ) {
        use crate::gc_types::{PrimitiveBoxSchema, RealmProtectorsSchema};
        let s = self.runtime_schema();
        let label = self.local_branch_label(miss);
        receiver.tag().load(f);
        f.instruction(&Instruction::I32Const(WasmRuntimeValueTag::String.tag()));
        f.instruction(&Instruction::I32Ne);
        self.emit_branch_if_to_target(miss, f);

        let realm = self.load_current_realm(f);
        let protectors = s.reserve_non_null_gc_local(f).initialize(
            s.field(RealmRecordSchema::PROTECTORS)
                .read(&realm, s, f)
                .reference()
                .non_null_or_branch(label, f),
            f,
        );
        realm.clear(f);
        let rows = s.reserve_non_null_gc_local(f).initialize(
            s.field(RealmProtectorsSchema::STRING_PROTOTYPE_ROWS)
                .read(&protectors, s, f)
                .reference()
                .non_null_or_branch(label, f),
            f,
        );
        let string_proto = s
            .field(RealmProtectorsSchema::STRING_PROTOTYPE)
            .read(&protectors, s, f)
            .reference();
        protectors.clear(f);
        let string_header = s
            .field(PrimitiveBoxSchema::OBJECT)
            .read_top(string_proto, f)
            .reference();
        s.field(OrdinaryObjectSchema::PROPERTIES)
            .read_top(string_header, f);
        let _ = rows.load(s, f);
        f.instruction(&Instruction::RefEq);
        f.instruction(&Instruction::I32Eqz);
        self.emit_branch_if_to_target(miss, f);

        self.emit_read_cached_intrinsic_slot(&rows, property, callee, miss, f);
        rows.clear(f);
    }

    fn emit_cached_intrinsic_method(
        &mut self,
        header: &GcLocal<OrdinaryObject>,
        property: crate::data::RNamedDataProperty,
        callee: &ValueLocals,
        require_current_realm: bool,
        miss: ControlTarget,
        f: &mut Function,
    ) {
        let s = self.runtime_schema();
        let label = self.local_branch_label(miss);
        let base = s
            .reserve_gc_local::<ObjectPropertyStorage, Nullable>(f)
            .initialize(
                s.field(OrdinaryObjectSchema::PROPERTIES)
                    .read(header, s, f)
                    .reference(),
                f,
            );
        let rows = s.reserve_non_null_gc_local(f).initialize(
            base.sealed_subtype_or_branch::<IntrinsicPropertyStorage>(s, label, f),
            f,
        );
        base.clear(f);
        s.field(IntrinsicPropertyStorageSchema::ADDRESS)
            .read(&rows, s, f);
        f.instruction(&Instruction::I32Const(property.span().address() as i32));
        f.instruction(&Instruction::I32Ne);
        self.emit_branch_if_to_target(miss, f);
        if require_current_realm {
            let realm = self.load_current_realm(f);
            s.field(IntrinsicPropertyStorageSchema::REALM)
                .read(&rows, s, f);
            let _ = realm.load(s, f);
            realm.clear(f);
            f.instruction(&Instruction::RefEq);
            f.instruction(&Instruction::I32Eqz);
            self.emit_branch_if_to_target(miss, f);
        }
        self.emit_read_cached_intrinsic_slot(&rows, property, callee, miss, f);
        rows.clear(f);
    }

    fn emit_read_cached_intrinsic_slot(
        &mut self,
        rows: &GcLocal<IntrinsicPropertyStorage>,
        property: crate::data::RNamedDataProperty,
        callee: &ValueLocals,
        miss: ControlTarget,
        f: &mut Function,
    ) {
        use crate::gc_types::{GcIndex, IntrinsicPropertyValueCache, StoredValue};
        let s = self.runtime_schema();
        let label = self.local_branch_label(miss);
        let groups = s.reserve_non_null_gc_local(f).initialize(
            s.field(IntrinsicPropertyStorageSchema::CACHE)
                .read(rows, s, f)
                .reference()
                .non_null_or_branch(label, f),
            f,
        );
        let slot = s.reserve_gc_local(f).initialize(
            s.array_type::<IntrinsicPropertyValueCache>()
                .read(&groups, GcIndex::Constant(property.group().index()), s, f)
                .reference(),
            f,
        );
        groups.clear(f);
        let stored = s
            .reserve_non_null_gc_local(f)
            .initialize(slot.sealed_subtype_or_branch::<StoredValue>(s, label, f), f);
        slot.clear(f);
        s.struct_type::<StoredValue>()
            .read_into(&stored, callee, s, f);
        stored.clear(f);
    }
}

macro_rules! guarded_map_helper {
    ($method:ident, $params:ident, $builtin:ident,
     $fallback:ident [$($extra:ident)?],
     |$builder:ident, $p:ident, $map:ident, $f:ident| $kernel:block) => {
        impl FunctionBuilder<'_> {
            pub(crate) fn $method(&mut self) -> Result<Function, EmitError> {
                use crate::gc_types::MapObject;
                use crate::runtime_helpers::{HelperParameters, $params, $fallback};
                let $builder = self;
                let s = $builder.runtime_schema();
                let mut $f = $builder.begin_helper_body($params::ID);
                let $p = $builder.helper_parameters::<$params>(&mut $f);
                let miss = $builder.open_frame(ControlFrameKind::Block, &mut $f);
                $builder.rarely_taken(miss, &mut $f);
                $builder.emit_standard_builtin_eq_or_branch(
                    &$p.callee,
                    StandardBuiltinId::$builtin,
                    miss,
                    &mut $f,
                );
                let $map = s.reserve_non_null_gc_local(&mut $f).initialize(
                    $p.this_value.sealed_reference_or_branch::<MapObject>(
                        s,
                        $builder.local_branch_label(miss),
                        &mut $f,
                    ),
                    &mut $f,
                );
                $kernel
                $map.clear(&mut $f);
                $f.instruction(&Instruction::Return);
                $builder.pop_control(ControlFrameKind::Block);
                $f.instruction(&Instruction::End);
                $f.rarely_reached();
                s.return_call_eq_helper(
                    $fallback::new(
                        &$p.callee,
                        &$p.this_value,
                        &$p.first,
                        $(&$p.$extra,)?
                        &$p.caller_execution_realm,
                        &$p.caller_environment,
                        $builder.current_program(),
                    ),
                    $builder.runtime_helper_base()?,
                    &mut $f,
                );
                $builder.clear_helper_execution_realm(&mut $f);
                $p.release(&mut $f);
                $f.instruction(&Instruction::End);
                Ok($builder.finish_function($f))
            }
        }
    };
}

guarded_map_helper!(
    compile_map_get_guarded_helper,
    MapGetGuardedParameters,
    MapPrototypeGet,
    LocalCall1Arguments [],
    |builder, p, map, f| {
        let s = builder.runtime_schema();
        let key_val = s.reserve_value_local(&mut f);
        builder.emit_unpack_eqref_into_value(&p.first, &key_val, &mut f);
        let value = s.reserve_value_local(&mut f);
        builder.emit_collection_get_map_value(&map, &key_val, &value, &mut f)?;
        key_val.clear(&mut f);
        let out_eq = s.reserve_eqref_local(&mut f);
        builder.emit_pack_value_to_eqref(&value, &out_eq, &mut f);
        value.clear(&mut f);
        out_eq.load(&mut f);
        out_eq.release(&mut f);
    }
);

guarded_map_helper!(
    compile_map_set_guarded_helper,
    MapSetGuardedParameters,
    MapPrototypeSet,
    LocalCall2Arguments[second],
    |builder, p, map, f| {
        let s = builder.runtime_schema();
        let key_val = s.reserve_value_local(&mut f);
        builder.emit_unpack_eqref_into_value(&p.first, &key_val, &mut f);
        let val_val = s.reserve_value_local(&mut f);
        builder.emit_unpack_eqref_into_value(&p.second, &val_val, &mut f);
        builder.emit_collection_put_map(&map, &key_val, &val_val, &mut f)?;
        val_val.clear(&mut f);
        key_val.clear(&mut f);
        p.this_value.load(&mut f);
    }
);

#[cfg(test)]
mod tests {
    use crate::gc_types::{BuiltinEntryProof, PropertyDescriptor, PropertyEntry, RuntimeSchema};
    use crate::gc_types::{GcHeapType, GcNullability, GlobalLedger, RuntimeModuleTypes};
    use scriptw_front::{parse, ParseOptions};
    use wasmparser::{Operator, Parser, Payload, Validator, WasmFeatures};

    fn type_index<T: GcHeapType>(schema: &RuntimeSchema) -> u32 {
        match schema
            .reference_type::<T>(GcNullability::NonNullable)
            .heap_type
        {
            wasm_encoder::HeapType::Concrete(index) => index,
            _ => unreachable!("schema heap types have concrete indices"),
        }
    }

    #[test]
    fn guarded_one_argument_calls_select_only_continuing_fixed_arity_sites() {
        std::thread::Builder::new()
            .stack_size(64 * 1024 * 1024)
            .spawn(check_guarded_call_sites)
            .unwrap()
            .join()
            .unwrap();
    }

    fn check_guarded_call_sites() {
        let source = include_str!("guarded_builtin_call/tests/patched_globals.js");
        let ir = scriptw_ir::lower(&parse(source, ParseOptions::script()).unwrap());
        let artifact = crate::emit(&ir).unwrap();
        let runtime = artifact.runtime().unwrap();
        let names = crate::tests::function_names_in_bytes(runtime.bytes());
        let imports = crate::runtime_identity::wasm_parser_with_compact_imports()
            .parse_all(&artifact.bytes)
            .filter_map(|p| match p.unwrap() {
                Payload::ImportSection(reader) => Some(reader.into_imports()),
                _ => None,
            })
            .flatten()
            .map(Result::unwrap)
            .filter(|import| {
                matches!(
                    import.ty,
                    wasmparser::TypeRef::Func(_) | wasmparser::TypeRef::FuncExact(_)
                )
            })
            .collect::<Vec<_>>();
        use crate::runtime_helpers::RuntimeHelperId;
        let helpers = [
            RuntimeHelperId::JsonStringifyGuarded1,
            RuntimeHelperId::JsonParseGuarded1,
            RuntimeHelperId::StringCoerceGuarded1,
        ]
        .map(|helper| {
            let name = format!("helper::{}", helper.debug_name());
            let (index, _) = names
                .iter()
                .find(|(_, n)| **n == name)
                .unwrap_or_else(|| panic!("R defines {name}"));
            let export = format!("f{index}");
            imports
                .iter()
                .position(|import| {
                    import.module == crate::RUNTIME_IMPORT_NAMESPACE && import.name == export
                })
                .unwrap_or_else(|| panic!("P imports {name}")) as u32
        });
        let bodies = crate::runtime_identity::wasm_parser_with_compact_imports()
            .parse_all(&artifact.bytes)
            .filter_map(|p| match p.unwrap() {
                Payload::CodeSectionEntry(body) => Some(body),
                _ => None,
            })
            .collect::<Vec<_>>();
        for (prefix, expected) in [
            ("js::callAll#", 1),
            ("js::otherArities#", 0),
            ("js::tail#", 0),
        ] {
            let mut matching = artifact
                .function_sizes
                .iter()
                .zip(&bodies)
                .filter(|(function, _)| function.name.starts_with(prefix));
            let (summary, body) = matching.next().expect("source body");
            if expected > 0 {
                assert!(matching.next().is_none(), "{prefix} has a builtin fallback");
            }
            let operators = crate::tests::emitted_operators(body);
            for helper in helpers {
                let count = operators
                    .iter()
                    .filter(|op| {
                        matches!(op,
                    Operator::Call { function_index } | Operator::ReturnCall { function_index }
                        if *function_index == helper)
                    })
                    .count();
                assert_eq!(count, expected, "{} helper {helper}", summary.name);
            }
        }
    }

    #[test]
    fn namespace_reproof_checks_both_descriptor_paths_before_installing_one_watch() {
        let source = "function run() { return Math.imul(2, 3) + 1; } run();";
        let parsed = parse(source, ParseOptions::script()).unwrap();
        let ir = scriptw_ir::lower(&parsed);
        let artifact = crate::emit(&ir).unwrap();
        Validator::new_with_features(WasmFeatures::all())
            .validate_all(&artifact.bytes)
            .expect("guard and tail fallback validate");
        let body_position = artifact
            .function_sizes
            .iter()
            .position(|body| {
                body.name.starts_with("js::run#") && !body.name.ends_with("$builtin-fallback")
            })
            .expect("guarded run");
        let fallback = artifact
            .function_sizes
            .iter()
            .find(|body| {
                body.name.starts_with("js::run#") && body.name.ends_with("$builtin-fallback")
            })
            .expect("run fallback")
            .wasm_index;
        let body = crate::runtime_identity::wasm_parser_with_compact_imports()
            .parse_all(&artifact.bytes)
            .filter_map(|payload| match payload.unwrap() {
                Payload::CodeSectionEntry(body) => Some(body),
                _ => None,
            })
            .nth(body_position)
            .unwrap();
        let ops = crate::tests::emitted_operators(&body);
        let fallback_call = ops.iter().position(|op| {
            matches!(op, Operator::ReturnCall { function_index } if *function_index == fallback)
        }).expect("failed proof tail-calls its proof-free twin");
        let guard = &ops[..fallback_call];
        let types = RuntimeModuleTypes::register(crate::tests::standalone_kind()).finalize_globals(
            GlobalLedger::new(),
            false,
            0,
        );
        let schema = types.globals().schema();
        let descriptor = type_index::<PropertyDescriptor>(schema);
        let entry = type_index::<PropertyEntry>(schema);
        let proof = type_index::<BuiltinEntryProof>(schema);
        let publish = guard.iter().position(|op| {
            matches!(op, Operator::StructNew { struct_type_index } if *struct_type_index == proof)
        }).expect("successful proof is published");
        let mut writes = guard[..publish].iter().enumerate().filter(|(_, op)| {
            matches!(op, Operator::StructSet { struct_type_index, .. } if *struct_type_index == entry)
        });
        let (watch, _) = writes
            .next()
            .expect("proved entry is watched before publication");
        assert!(
            writes.next().is_none(),
            "one proved binding receives one watch"
        );
        let flags = crate::GcSnapshotField::DescriptorFlags.index();
        let data_checks = guard[..watch]
            .windows(4)
            .filter(|ops| {
                matches!(ops, [
                Operator::StructGet { struct_type_index, field_index },
                Operator::I32Const { value },
                Operator::I32And,
                Operator::BrIf { .. }
            ] if *struct_type_index == descriptor && *field_index == flags
                && *value == crate::heap::DescriptorMask::ACCESSOR.as_i32())
            })
            .count();
        assert_eq!(
            data_checks, 2,
            "cached and refreshed records each check the descriptor once"
        );
    }
}
