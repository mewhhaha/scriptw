//! A global identifier read site's record in P.
//!
//! A read that starts at the Global Environment Record keeps a record in a
//! global of the module that compiles it, made by R for the record's global
//! object: the entry that holds the name's property. Three facts
//! let P read the descriptor without repeating property lookup.
//!
//! - A Global Environment Record keeps its Realm, and a Realm its global
//!   object, for life, so the same Environment means the same object.
//! - A property keeps its one entry record while it lives. Dictionary
//!   compaction moves the record; a live builtin row realizes the record
//!   on demand. Redefinition updates the descriptor in the record.
//! - Deletion retires the entry with an accessor descriptor whose getter
//!   is the immutable stored undefined (a null reference).
//!
//! A matching record can answer when no global declarative name shadows
//! the property. R checks for that binding when making the record. New
//! declarative bindings replace the name table, so its identity preserves
//! the proof. A speculative snapshot requires a data descriptor. At
//! the source GetValue, P can also call a live ordinary JavaScript getter
//! with the binding object as receiver. Every miss precedes any callback.
//!
//! A `typeof` site also answers a name that is nowhere: its record then
//! holds a witness that the global object and its sole ordinary prototype
//! both lacked the key. A missing or deleted builtin row cannot become
//! live again. Insertion creates the append dictionary, grows a dictionary's
//! extent, or replaces its table. The witness checks both dictionary
//! observations and the prototype edges before answering undefined.
//!
//! A site whose record misses asks for a new one, a bounded number of times,
//! so a name defined after the site first ran, or deleted and defined again,
//! is answered inline once more.
use super::environment_reference::EnvironmentIdentifierRead;
use super::*;
use crate::emit::ControlTarget;
use crate::function_entry::{
    EntryArguments, LocalArgumentCallInputs, LocalArgumentsCallableRole, OrdinaryBodyInputs,
    RuntimeFunctionEntryDispatch,
};
use crate::gc_types::{
    CompletionLocals, ExecutableCodeKind, ExecutableCodeSchema, FunctionContextSchema,
    FunctionObjectSchema, FunctionProtocolCode, GcI32Constant, GcOperand, GlobalAbsenceWitness,
    GlobalAbsenceWitnessSchema, GlobalBuiltinBacking, GlobalBuiltinBackingSchema,
    GlobalReadSiteRecord, GlobalReadSiteRecordSchema, IntrinsicPropertyStorage, JavaScriptObject,
    LocalArgumentsCallable, NamedBinding, NamedBindingTable, ObjectPropertyStorage, OrdinaryObject,
    OrdinaryObjectSchema, OrdinaryPropertyStorage, OrdinaryPropertyStorageSchema,
    PropertyDescriptor, PropertyDescriptorSchema, PropertyEntry, PropertyEntrySchema,
    PropertyTable, PropertyValue, RealmRecord, RealmRecordSchema, SiteRecordGlobal,
    StoredValueSchema,
};
use crate::heap::DescriptorMask;
use crate::operations::PropertyKeyLocals;
use crate::runtime_helpers::{
    GlobalGetterOrMissArguments, GlobalGetterOrMissParameters, GlobalIdentifierReadSloppyArguments,
    GlobalIdentifierReadStrictArguments, GlobalIdentifierTypeofSloppyArguments,
    GlobalIdentifierTypeofStrictArguments, GlobalReadRecordArguments, GlobalReadRecordParameters,
    GlobalReadSiteMissParameters, HelperParameters,
};

/// How many records a site asks for after its first.
const GLOBAL_READ_RECORD_REMAKES: i32 = 8;

/// What a read through a site's record knows of the Global Environment
/// Record's declarative names, any of which could shadow the property.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum GlobalDeclarativeNames {
    /// The record must prove no declarative binding shadows the read.
    Unknown,
    /// The caller proved that none of them is the name read.
    ProvedOther,
}

enum GlobalReadUse {
    DataSnapshot(GlobalDeclarativeNames),
    Identifier,
}

enum AbsenceDictionarySide {
    Global,
    Parent,
}

impl FunctionBuilder<'_> {
    /// Reads the global binding `name` into `value` from this site's record
    /// and reports whether it did; a `typeof` read of a name the record
    /// proves unresolvable reads undefined. A miss leaves `value` untouched
    /// and has observed nothing.
    pub(crate) fn emit_global_read_site_i32(
        &mut self,
        global: &GcLocal<Environment, Nullable>,
        name: &str,
        read: EnvironmentIdentifierRead,
        value: &ValueLocals,
        function: &mut Function,
    ) -> Result<I32Local, EmitError> {
        let site = if self.functions.allows_cached_executable_code_globals() {
            self.cached_global_read_site(name)?
        } else {
            self.next_site_record::<GlobalReadSiteRecord>()?
        };
        self.emit_global_read_site_with_i32(
            site,
            global,
            name,
            read,
            GlobalDeclarativeNames::Unknown,
            value,
            function,
        )
    }

    /// `emit_global_read_site_i32` for a record global the caller already
    /// took, so that it can also read the record itself.
    pub(crate) fn emit_global_read_site_with_i32(
        &mut self,
        site: SiteRecordGlobal<GlobalReadSiteRecord>,
        global: &GcLocal<Environment, Nullable>,
        name: &str,
        read: EnvironmentIdentifierRead,
        names: GlobalDeclarativeNames,
        value: &ValueLocals,
        function: &mut Function,
    ) -> Result<I32Local, EmitError> {
        self.emit_global_read_site(
            site,
            global,
            name,
            read,
            GlobalReadUse::DataSnapshot(names),
            value,
            function,
        )
    }

    /// The actual GetValue at a source identifier. A getter may run here.
    pub(crate) fn emit_global_identifier_site_i32(
        &mut self,
        site: SiteRecordGlobal<GlobalReadSiteRecord>,
        global: &GcLocal<Environment, Nullable>,
        name: &str,
        read: EnvironmentIdentifierRead,
        value: &ValueLocals,
        function: &mut Function,
    ) -> Result<I32Local, EmitError> {
        self.emit_global_read_site(
            site,
            global,
            name,
            read,
            GlobalReadUse::Identifier,
            value,
            function,
        )
    }

    fn emit_global_read_site(
        &mut self,
        site: SiteRecordGlobal<GlobalReadSiteRecord>,
        global: &GcLocal<Environment, Nullable>,
        name: &str,
        read: EnvironmentIdentifierRead,
        usage: GlobalReadUse,
        value: &ValueLocals,
        function: &mut Function,
    ) -> Result<I32Local, EmitError> {
        let schema = self.runtime_schema();
        let found = schema.reserve_i32_local(function);
        found.set_constant(0, function);
        let record = schema
            .reserve_gc_local::<GlobalReadSiteRecord, Nullable>(function)
            .initialize(site.load(schema, function), function);
        let done = self.open_frame(ControlFrameKind::Block, function);
        let miss = self.open_frame(ControlFrameKind::Block, function);
        let label = self.local_branch_label(miss);
        record.load(schema, function).is_null(function);
        self.emit_branch_if_to_target(miss, function);
        let names = match usage {
            GlobalReadUse::DataSnapshot(names) => names,
            GlobalReadUse::Identifier => GlobalDeclarativeNames::Unknown,
        };
        let descriptor =
            self.emit_global_read_descriptor_or_branch(&record, global, names, miss, function);
        self.emit_global_entry_accessor_flag(&descriptor, function);
        match usage {
            GlobalReadUse::DataSnapshot(_) => self.emit_branch_if_to_target(miss, function),
            GlobalReadUse::Identifier => {
                self.open_frame(ControlFrameKind::If, function);
                self.emit_global_getter_or_miss(&descriptor, global, value, miss, function)?;
                found.set_constant(1, function);
                self.emit_branch_to_target(done, function);
                self.pop_control(ControlFrameKind::If);
                function.instruction(&Instruction::End);
            }
        }
        let data = self.emit_global_entry_data(&descriptor, function);
        descriptor.clear(function);
        let stored = schema
            .reserve_gc_local::<StoredValue, Nullable>(function)
            .initialize(
                data.sealed_subtype_or_branch::<StoredValue>(schema, label, function)
                    .nullable(),
                function,
            );
        data.clear(function);
        schema
            .struct_type::<StoredValue>()
            .read_into(&stored, value, schema, function);
        stored.clear(function);
        found.set_constant(1, function);
        self.emit_branch_to_target(done, function);
        self.pop_control(ControlFrameKind::Block);
        function.instruction(&Instruction::End);
        if matches!(read, EnvironmentIdentifierRead::Typeof) {
            self.emit_global_absence_site(&record, global, value, found, done, function);
        }
        // The site's first use, and a bounded number of later misses, ask R
        // for a record of what the name is now.
        let remakes = schema.reserve_i32_local(function);
        remakes.set_constant(0, function);
        record.load(schema, function).is_null(function);
        function.instruction(&Instruction::I32Eqz);
        self.open_frame(ControlFrameKind::If, function);
        schema
            .field(GlobalReadSiteRecordSchema::REMAKES)
            .read(&record, schema, function);
        function.instruction(&Instruction::I32Const(1));
        function.instruction(&Instruction::I32Add);
        remakes.store(function);
        self.pop_control(ControlFrameKind::If);
        function.instruction(&Instruction::End);
        remakes.load(function);
        function.instruction(&Instruction::I32Const(GLOBAL_READ_RECORD_REMAKES));
        function.instruction(&Instruction::I32LeU);
        self.open_frame(ControlFrameKind::If, function);
        // Bounded per site: its first use and a few remakes.
        function.rarely_reached();
        let key = schema
            .reserve_gc_local::<StringValue, NonNullable>(function)
            .initialize(
                self.emit_interned_string_reference(name, function)?,
                function,
            );
        let made = schema.helper_reference_on_stack(schema.call_helper(
            GlobalReadRecordArguments::new(&key, global, remakes),
            self.runtime_helper_base()?,
            function,
        ));
        site.store(made, function);
        key.clear(function);
        self.pop_control(ControlFrameKind::If);
        function.instruction(&Instruction::End);
        schema.release_i32_local(remakes, function);
        self.pop_control(ControlFrameKind::Block);
        function.instruction(&Instruction::End);
        record.clear(function);
        Ok(found)
    }

    /// The current data value of the property a non-null record's entry
    /// holds, after branching to `miss` unless the record is for the
    /// Environment `global`, that Environment has no declarative name that
    /// could shadow the property (`names`) and the entry's descriptor is a
    /// data descriptor: the value, or the recipe that will make it, of the
    /// binding the site reads.
    pub(crate) fn emit_global_read_record_data_or_branch(
        &mut self,
        record: &GcLocal<GlobalReadSiteRecord, Nullable>,
        global: &GcLocal<Environment, Nullable>,
        names: GlobalDeclarativeNames,
        miss: ControlTarget,
        function: &mut Function,
    ) -> GcLocal<PropertyValue, Nullable> {
        let descriptor =
            self.emit_global_read_descriptor_or_branch(record, global, names, miss, function);
        self.emit_global_entry_accessor_flag(&descriptor, function);
        self.emit_branch_if_to_target(miss, function);
        let data = self.emit_global_entry_data(&descriptor, function);
        descriptor.clear(function);
        data
    }

    /// Pure inline own-data-descriptor fast path: checks non-null record,
    /// matching `(global, global.named_bindings)`, non-accessor flags, and a
    /// `StoredValue` payload, unpacking into `value` or branching to `miss`.
    pub(crate) fn emit_global_data_fast_path_or_branch<N: GcFieldNullability>(
        &mut self,
        record: &GcLocal<GlobalReadSiteRecord, Nullable>,
        global: &GcLocal<Environment, N>,
        names: GlobalDeclarativeNames,
        value: &ValueLocals,
        miss: ControlTarget,
        function: &mut Function,
    ) {
        let schema = self.runtime_schema();
        let label = self.local_branch_label(miss);
        record.load(schema, function).is_null(function);
        self.emit_branch_if_to_target(miss, function);
        let descriptor =
            self.emit_global_read_descriptor_or_branch(record, global, names, miss, function);
        self.emit_global_entry_accessor_flag(&descriptor, function);
        self.emit_branch_if_to_target(miss, function);
        let data = self.emit_global_entry_data(&descriptor, function);
        descriptor.clear(function);
        let stored = schema
            .reserve_gc_local::<StoredValue, Nullable>(function)
            .initialize(
                data.sealed_subtype_or_branch::<StoredValue>(schema, label, function)
                    .nullable(),
                function,
            );
        data.clear(function);
        schema
            .struct_type::<StoredValue>()
            .read_into(&stored, value, schema, function);
        stored.clear(function);
    }

    /// Cold path for a global identifier read site miss: attempts a live
    /// accessor hit, checks an absence witness for `typeof`, remakes the cached
    /// site record up to the bounded budget, and falls back to the complete
    /// global identifier read helper for `mode` (bit 0 = strict, bit 1 = typeof).
    /// Returns `(completion, updated_record)` where `updated_record` is non-null
    /// only when a new record was constructed for P to store in its site global.
    pub(crate) fn compile_global_read_site_miss_helper(&mut self) -> Result<Function, EmitError> {
        let mut body = self.begin_helper_body(RuntimeHelperId::GlobalReadSiteMiss);
        let p = self.helper_parameters::<GlobalReadSiteMissParameters>(&mut body);
        let f = &mut body;
        let s = self.runtime_schema();
        self.push_scope();
        self.completion().initialize(f);
        let updated = s
            .reserve_gc_local::<GlobalReadSiteRecord, Nullable>(f)
            .initialize_null(s, f);
        let global_nullable = s
            .reserve_gc_local::<Environment, Nullable>(f)
            .initialize(p.global_environment.load(s, f).nullable(), f);
        let base = self.runtime_helper_base()?;
        let done = self.open_frame(ControlFrameKind::Block, f);

        // 1. Live ordinary JavaScript getter on a matching cached record.
        let getter_result = s.reserve_completion(f);
        getter_result.initialize(f);
        let hit = s.reserve_i32_local(f);
        let getter_miss = self.open_frame(ControlFrameKind::Block, f);
        p.record.load(s, f).is_null(f);
        self.emit_branch_if_to_target(getter_miss, f);
        let descriptor = self.emit_global_read_descriptor_or_branch(
            &p.record,
            &global_nullable,
            GlobalDeclarativeNames::Unknown,
            getter_miss,
            f,
        );
        self.emit_global_entry_accessor_flag(&descriptor, f);
        f.instruction(&Instruction::I32Eqz);
        self.emit_branch_if_to_target(getter_miss, f);
        s.call_helper(
            GlobalGetterOrMissArguments::new(
                &descriptor,
                &global_nullable,
                self.current_environment(),
                self.current_program(),
            ),
            base,
            f,
        )
        .store(&getter_result, hit, f);
        descriptor.clear(f);
        hit.load(f);
        f.instruction(&Instruction::I32Eqz);
        self.emit_branch_if_to_target(getter_miss, f);
        self.completion().copy_from(&getter_result, f);
        self.emit_branch_to_target(done, f);
        self.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);
        s.release_i32_local(hit, f);
        getter_result.clear(f);

        // 2. For `typeof` (mode & 2 != 0), answer undefined if the absence witness holds.
        p.mode.load(f);
        f.instruction(&Instruction::I32Const(2));
        f.instruction(&Instruction::I32And);
        self.open_frame(ControlFrameKind::If, f);
        let absence_value = s.reserve_value_local(f);
        let found = s.reserve_i32_local(f);
        found.set_constant(0, f);
        let absence_done = self.open_frame(ControlFrameKind::Block, f);
        self.emit_global_absence_site(
            &p.record,
            &global_nullable,
            &absence_value,
            found,
            absence_done,
            f,
        );
        self.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);
        found.load(f);
        s.release_i32_local(found, f);
        self.open_frame(ControlFrameKind::If, f);
        self.completion().set_normal(&absence_value, f);
        self.emit_branch_to_target(done, f);
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);
        absence_value.clear(f);
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);

        // 3. Bounded record remake for first use and redefinitions.
        let remakes = s.reserve_i32_local(f);
        remakes.set_constant(0, f);
        p.record.load(s, f).is_null(f);
        f.instruction(&Instruction::I32Eqz);
        self.open_frame(ControlFrameKind::If, f);
        s.field(GlobalReadSiteRecordSchema::REMAKES)
            .read(&p.record, s, f);
        f.instruction(&Instruction::I32Const(1));
        f.instruction(&Instruction::I32Add);
        remakes.store(f);
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);
        remakes.load(f);
        f.instruction(&Instruction::I32Const(GLOBAL_READ_RECORD_REMAKES));
        f.instruction(&Instruction::I32LeU);
        self.open_frame(ControlFrameKind::If, f);
        let made = s.helper_reference_on_stack(s.call_helper(
            GlobalReadRecordArguments::new(&p.name, &global_nullable, remakes),
            base,
            f,
        ));
        updated.replace(made.nullable(), f);
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);
        s.release_i32_local(remakes, f);

        // 4. Complete global identifier read fallback.
        macro_rules! call_read {
            ($arguments:ident) => {
                s.call_helper(
                    $arguments::new(
                        &p.name,
                        &p.global_environment,
                        &p.caller_execution_realm,
                        self.current_environment(),
                        self.current_program(),
                    ),
                    base,
                    f,
                )
                .store(self.completion(), f)
            };
        }
        p.mode.load(f);
        f.instruction(&Instruction::I32Const(2));
        f.instruction(&Instruction::I32And);
        self.open_frame(ControlFrameKind::If, f);
        p.mode.load(f);
        f.instruction(&Instruction::I32Const(1));
        f.instruction(&Instruction::I32And);
        self.open_frame(ControlFrameKind::If, f);
        call_read!(GlobalIdentifierTypeofStrictArguments);
        f.instruction(&Instruction::Else);
        call_read!(GlobalIdentifierTypeofSloppyArguments);
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);
        f.instruction(&Instruction::Else);
        p.mode.load(f);
        f.instruction(&Instruction::I32Const(1));
        f.instruction(&Instruction::I32And);
        self.open_frame(ControlFrameKind::If, f);
        call_read!(GlobalIdentifierReadStrictArguments);
        f.instruction(&Instruction::Else);
        call_read!(GlobalIdentifierReadSloppyArguments);
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);

        self.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);
        global_nullable.clear(f);
        self.pop_scope();
        self.clear_helper_execution_realm(f);
        self.clear_entry_program(f);
        self.current_environment().set_null(s, f);
        p.release(f);
        self.completion().emit(f);
        let _ = updated.load(s, f);
        updated.clear(f);
        f.instruction(&Instruction::End);
        Ok(self.finish_function(body))
    }

    fn emit_global_read_descriptor_or_branch<N: GcFieldNullability>(
        &mut self,
        record: &GcLocal<GlobalReadSiteRecord, Nullable>,
        global: &GcLocal<Environment, N>,
        names: GlobalDeclarativeNames,
        miss: ControlTarget,
        function: &mut Function,
    ) -> GcLocal<PropertyDescriptor> {
        let schema = self.runtime_schema();
        // A declined record names no Environment; a null one never matches.
        let _ = schema
            .field(GlobalReadSiteRecordSchema::ENVIRONMENT)
            .read(record, schema, function)
            .reference();
        let _ = global.load(schema, function);
        function.instruction(&Instruction::RefEq);
        function.instruction(&Instruction::I32Eqz);
        match names {
            GlobalDeclarativeNames::Unknown => {
                let _ = schema
                    .field(GlobalReadSiteRecordSchema::NAMES)
                    .read(record, schema, function)
                    .reference();
                let _ = schema
                    .struct_type::<Environment>()
                    .field(EnvironmentSchema::NAMED_BINDINGS)
                    .read(global, schema, function)
                    .reference();
                function.instruction(&Instruction::RefEq);
                function.instruction(&Instruction::I32Eqz);
                function.instruction(&Instruction::I32Or);
            }
            GlobalDeclarativeNames::ProvedOther => {}
        }
        self.emit_branch_if_to_target(miss, function);
        // A record that names an Environment holds an entry.
        let entry = schema
            .field(GlobalReadSiteRecordSchema::ENTRY)
            .read(record, schema, function)
            .reference();
        schema.reserve_gc_local(function).initialize(
            schema
                .field(PropertyEntrySchema::DESCRIPTOR)
                .read_top(entry, function)
                .reference(),
            function,
        )
    }

    fn emit_global_entry_accessor_flag(
        &self,
        descriptor: &GcLocal<PropertyDescriptor>,
        function: &mut Function,
    ) {
        let schema = self.runtime_schema();
        schema
            .field(PropertyDescriptorSchema::FLAGS)
            .read(descriptor, schema, function);
        function.instruction(&Instruction::I32Const(DescriptorMask::ACCESSOR.as_i32()));
        function.instruction(&Instruction::I32And);
    }

    fn emit_global_entry_data(
        &self,
        descriptor: &GcLocal<PropertyDescriptor>,
        function: &mut Function,
    ) -> GcLocal<PropertyValue, Nullable> {
        let schema = self.runtime_schema();
        schema.reserve_gc_local(function).initialize(
            schema
                .field(PropertyDescriptorSchema::VALUE)
                .read(descriptor, schema, function)
                .reference()
                .nullable(),
            function,
        )
    }

    /// Every bailout precedes the call. After entry, even a Throw consumes
    /// the read: redoing GetValue could invoke an accessor a second time.
    fn emit_global_getter_or_miss(
        &mut self,
        descriptor: &GcLocal<PropertyDescriptor>,
        global: &GcLocal<Environment, Nullable>,
        value: &ValueLocals,
        miss: ControlTarget,
        function: &mut Function,
    ) -> Result<(), EmitError> {
        let schema = self.runtime_schema();
        let result = schema.reserve_completion(function);
        if let Ok(base) = self.runtime_helper_base() {
            let hit = schema.reserve_i32_local(function);
            schema
                .call_helper(
                    GlobalGetterOrMissArguments::new(
                        descriptor,
                        global,
                        self.current_environment(),
                        self.current_program(),
                    ),
                    base,
                    function,
                )
                .store(&result, hit, function);
            hit.load(function);
            schema.release_i32_local(hit, function);
            function.instruction(&Instruction::I32Eqz);
            self.emit_branch_if_to_target(miss, function);
        } else {
            self.emit_global_getter_completion_or_miss(
                descriptor, global, &result, miss, function,
            )?;
        }
        self.emit_propagate_pending_throw(&result, &[], function);
        value.copy_from(result.value(), function);
        result.clear(function);
        Ok(())
    }

    /// Invokes a live ordinary JavaScript getter on a global property
    /// descriptor with the Realm's global object as receiver. Returns
    /// `(completion, 1)` once the getter is entered (including abrupt Throw
    /// completions), or `(normal undefined, 0)` on any pre-call bailout.
    pub(crate) fn compile_global_getter_or_miss_helper(&mut self) -> Result<Function, EmitError> {
        let mut body = self.begin_helper_body(RuntimeHelperId::GlobalGetterOrMiss);
        let p = self.helper_parameters::<GlobalGetterOrMissParameters>(&mut body);
        let f = &mut body;
        let s = self.runtime_schema();
        let result = s.reserve_completion(f);
        result.initialize(f);
        let hit = s.reserve_i32_local(f);
        hit.set_constant(0, f);
        let miss = self.open_frame(ControlFrameKind::Block, f);
        self.emit_global_getter_completion_or_miss(&p.descriptor, &p.global, &result, miss, f)?;
        hit.set_constant(1, f);
        self.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);
        self.clear_entry_program(f);
        self.current_environment().set_null(s, f);
        p.release(f);
        result.emit(f);
        hit.load(f);
        s.release_i32_local(hit, f);
        result.clear(f);
        f.instruction(&Instruction::End);
        Ok(self.finish_function(body))
    }

    fn emit_global_getter_completion_or_miss(
        &mut self,
        descriptor: &GcLocal<PropertyDescriptor>,
        global: &GcLocal<Environment, Nullable>,
        result: &CompletionLocals,
        miss: ControlTarget,
        function: &mut Function,
    ) -> Result<(), EmitError> {
        let schema = self.runtime_schema();
        let getter = schema
            .field(PropertyDescriptorSchema::GETTER)
            .read(descriptor, schema, function)
            .reference();
        let reference = schema.reserve_value_local(function);
        schema
            .field(StoredValueSchema::REFERENCE)
            .read_top(getter, function)
            .store_eq(reference.reference(), function);
        // The retired descriptor and a live getterless descriptor both hold
        // stored undefined. Its null reference fails the sealed layout test.
        let callable = self.emit_local_argument_callable_or_branch(&reference, miss, function);
        reference.clear(function);
        let code = schema.reserve_gc_local(function).initialize(
            schema
                .field(FunctionObjectSchema::CODE)
                .read(&callable, schema, function)
                .reference(),
            function,
        );
        schema
            .field(ExecutableCodeSchema::KIND)
            .read(&code, schema, function);
        function.instruction(&Instruction::I32Const(
            ExecutableCodeKind::JavaScript.encode(),
        ));
        function.instruction(&Instruction::I32Ne);
        schema
            .field(ExecutableCodeSchema::PROTOCOL)
            .read(&code, schema, function);
        function.instruction(&Instruction::I32Const(
            FunctionProtocolCode::ClassConstructor.encoding(),
        ));
        function.instruction(&Instruction::I32Eq);
        function.instruction(&Instruction::I32Or);
        self.emit_branch_if_to_target(miss, function);
        let local = LocalArgumentsCallable::load_optional_entry(&code, schema, function);
        code.clear(function);

        let realm = schema
            .field(EnvironmentSchema::DEFINING_REALM)
            .read(global, schema, function)
            .reference();
        let object = schema.reserve_gc_local(function).initialize(
            schema
                .field(RealmRecordSchema::GLOBAL_OBJECT)
                .read_top(realm, function)
                .reference(),
            function,
        );
        let receiver = schema.reserve_eqref_local(function);
        self.emit_pack_stored_value_to_eqref(&object, &receiver, function);
        object.clear(function);
        let context = schema
            .field(FunctionObjectSchema::CONTEXT)
            .read(&callable, schema, function)
            .reference();
        let callee_realm = schema.reserve_gc_local(function).initialize(
            schema
                .field(FunctionContextSchema::REALM)
                .read_top(context, function)
                .reference(),
            function,
        );
        let caller_realm = self.load_current_realm(function);
        let helper_base = self.runtime_helper_base()?;
        let called = self.open_frame(ControlFrameKind::Block, function);
        local.load(function).is_null(function);
        function.instruction(&Instruction::I32Eqz);
        self.open_frame(ControlFrameKind::If, function);
        let entry = schema
            .reserve_function_local(function)
            .initialize(local.load(function).require_non_null(function), function);
        self.replace_current_realm(&callee_realm, function);
        function.instruction(&Instruction::Block(BlockType::Empty));
        let unwind_done = function.label_depth();
        function.instruction(&Instruction::Block(BlockType::Result(ValType::Ref(
            wasm_encoder::RefType::EXNREF,
        ))));
        function.instruction(&Instruction::TryTable(
            BlockType::Empty,
            std::borrow::Cow::Borrowed(&[wasm_encoder::Catch::AllRef { label: 0 }]),
        ));
        LocalArgumentCallInputs::<LocalArgumentsCallable>::call(
            &callable,
            &receiver,
            &[],
            &caller_realm,
            self.current_program(),
        )
        .call_published_catching(&entry, schema, Some(helper_base), result, function);
        function.instruction(&Instruction::End);
        function.branch_to_label(unwind_done);
        function.instruction(&Instruction::End);
        function.rarely_reached();
        self.replace_current_realm(&caller_realm, function);
        function.instruction(&Instruction::ThrowRef);
        function.instruction(&Instruction::End);
        entry.clear(function);
        self.emit_branch_to_target(called, function);
        self.pop_control(ControlFrameKind::If);
        function.instruction(&Instruction::End);

        let dispatch = RuntimeFunctionEntryDispatch::from_function(&callable, schema, function);
        dispatch.ordinary(self, function, |entry, builder, function| {
            builder.replace_current_realm(&callee_realm, function);
            let arguments = builder.emit_pre_evaluated_arg_vector(&[], function);
            function.instruction(&Instruction::Block(BlockType::Empty));
            let unwind_done = function.label_depth();
            function.instruction(&Instruction::Block(BlockType::Result(ValType::Ref(
                wasm_encoder::RefType::EXNREF,
            ))));
            function.instruction(&Instruction::TryTable(
                BlockType::Empty,
                std::borrow::Cow::Borrowed(&[wasm_encoder::Catch::AllRef { label: 0 }]),
            ));
            entry.emit_call_catching(
                OrdinaryBodyInputs::call(
                    &receiver,
                    EntryArguments::new(&arguments),
                    &caller_realm,
                    builder.current_program(),
                ),
                result,
                schema,
                helper_base,
                function,
            );
            function.instruction(&Instruction::End);
            function.branch_to_label(unwind_done);
            function.instruction(&Instruction::End);
            function.rarely_reached();
            builder.replace_current_realm(&caller_realm, function);
            function.instruction(&Instruction::ThrowRef);
            function.instruction(&Instruction::End);
            arguments.clear(function);
            builder.emit_branch_to_target(called, function);
            Ok(())
        })?;
        // No ordinary entry (for example a generator).
        self.emit_branch_to_target(miss, function);
        self.pop_control(ControlFrameKind::Block);
        function.instruction(&Instruction::End);
        dispatch.release(function);
        self.replace_current_realm(&caller_realm, function);
        caller_realm.clear(function);
        callee_realm.clear(function);
        receiver.release(function);
        local.clear(function);
        callable.clear(function);
        Ok(())
    }

    /// Answers undefined into `value`, sets `found` and branches to `done`
    /// when the record's witness still proves the name absent from the
    /// Global Environment Record `global`; otherwise falls through. A
    /// witness holds the ordinary headers it reads.
    fn emit_global_absence_site(
        &mut self,
        record: &GcLocal<GlobalReadSiteRecord, Nullable>,
        global: &GcLocal<Environment, Nullable>,
        value: &ValueLocals,
        found: I32Local,
        done: ControlTarget,
        function: &mut Function,
    ) {
        let schema = self.runtime_schema();
        let unproved = self.open_frame(ControlFrameKind::Block, function);
        record.load(schema, function).is_null(function);
        self.emit_branch_if_to_target(unproved, function);
        let witness = schema
            .reserve_gc_local::<GlobalAbsenceWitness, Nullable>(function)
            .initialize(
                schema
                    .field(GlobalReadSiteRecordSchema::ABSENCE)
                    .read(record, schema, function)
                    .reference(),
                function,
            );
        witness.load(schema, function).is_null(function);
        self.emit_branch_if_to_target(unproved, function);
        // The site's own Environment, with no declarative names.
        let _ = schema
            .field(GlobalAbsenceWitnessSchema::ENVIRONMENT)
            .read(&witness, schema, function)
            .reference();
        let _ = global.load(schema, function);
        function.instruction(&Instruction::RefEq);
        function.instruction(&Instruction::I32Eqz);
        let _ = schema
            .struct_type::<Environment>()
            .field(EnvironmentSchema::NAMED_BINDINGS)
            .read(global, schema, function)
            .reference()
            .is_null(function);
        function.instruction(&Instruction::I32Eqz);
        function.instruction(&Instruction::I32Or);
        self.emit_branch_if_to_target(unproved, function);
        // Its [[Prototype]] is still the witnessed parent, whose storage is
        // the witnessed one and whose own [[Prototype]] is still null.
        let header = schema
            .reserve_gc_local::<OrdinaryObject, Nullable>(function)
            .initialize(
                schema
                    .field(GlobalAbsenceWitnessSchema::HEADER)
                    .read(&witness, schema, function)
                    .reference(),
                function,
            );
        let parent = schema
            .reserve_gc_local::<OrdinaryObject, Nullable>(function)
            .initialize(
                schema
                    .field(GlobalAbsenceWitnessSchema::PARENT)
                    .read(&witness, schema, function)
                    .reference(),
                function,
            );
        let storage = schema
            .reserve_gc_local::<ObjectPropertyStorage, Nullable>(function)
            .initialize(
                schema
                    .field(OrdinaryObjectSchema::PROPERTIES)
                    .read(&header, schema, function)
                    .reference(),
                function,
            );
        let dictionary =
            self.emit_absence_dictionary_or_branch(&storage, false, unproved, function);
        storage.clear(function);
        self.emit_check_absence_dictionary_unchanged(
            &dictionary,
            &witness,
            AbsenceDictionarySide::Global,
            unproved,
            function,
        );
        dictionary.clear(function);
        let _ = schema
            .field(OrdinaryObjectSchema::PROTOTYPE)
            .read(&header, schema, function)
            .reference();
        let _ = parent.load(schema, function);
        function.instruction(&Instruction::RefEq);
        function.instruction(&Instruction::I32Eqz);
        header.clear(function);
        let parent_storage = schema
            .reserve_gc_local::<ObjectPropertyStorage, Nullable>(function)
            .initialize(
                schema
                    .field(OrdinaryObjectSchema::PROPERTIES)
                    .read(&parent, schema, function)
                    .reference(),
                function,
            );
        let _ = parent_storage.load(schema, function);
        let _ = schema
            .field(GlobalAbsenceWitnessSchema::PARENT_STORAGE)
            .read(&witness, schema, function)
            .reference()
            .non_null_or_branch(self.local_branch_label(unproved), function);
        function.instruction(&Instruction::RefEq);
        function.instruction(&Instruction::I32Eqz);
        function.instruction(&Instruction::I32Or);
        let _ = schema
            .field(OrdinaryObjectSchema::PROTOTYPE)
            .read(&parent, schema, function)
            .reference()
            .is_null(function);
        function.instruction(&Instruction::I32Eqz);
        function.instruction(&Instruction::I32Or);
        parent.clear(function);
        self.emit_branch_if_to_target(unproved, function);
        let parent_dictionary =
            self.emit_absence_dictionary_or_branch(&parent_storage, true, unproved, function);
        parent_storage.clear(function);
        self.emit_check_absence_dictionary_unchanged(
            &parent_dictionary,
            &witness,
            AbsenceDictionarySide::Parent,
            unproved,
            function,
        );
        parent_dictionary.clear(function);
        witness.clear(function);
        value.set_undefined(function);
        found.set_constant(1, function);
        self.emit_branch_to_target(done, function);
        self.pop_control(ControlFrameKind::Block);
        function.instruction(&Instruction::End);
    }

    fn emit_check_absence_dictionary_unchanged(
        &mut self,
        dictionary: &GcLocal<OrdinaryPropertyStorage, Nullable>,
        witness: &GcLocal<GlobalAbsenceWitness, Nullable>,
        side: AbsenceDictionarySide,
        unproved: ControlTarget,
        f: &mut Function,
    ) {
        let s = self.runtime_schema();
        let (dictionary_field, table_field, length_field) = match side {
            AbsenceDictionarySide::Global => (
                GlobalAbsenceWitnessSchema::DICTIONARY,
                GlobalAbsenceWitnessSchema::TABLE,
                GlobalAbsenceWitnessSchema::LENGTH,
            ),
            AbsenceDictionarySide::Parent => (
                GlobalAbsenceWitnessSchema::PARENT_DICTIONARY,
                GlobalAbsenceWitnessSchema::PARENT_TABLE,
                GlobalAbsenceWitnessSchema::PARENT_LENGTH,
            ),
        };
        let _ = dictionary.load(s, f);
        let _ = s.field(dictionary_field).read(witness, s, f).reference();
        f.instruction(&Instruction::RefEq);
        f.instruction(&Instruction::I32Eqz);
        self.emit_branch_if_to_target(unproved, f);
        dictionary.load(s, f).is_null(f);
        f.instruction(&Instruction::I32Eqz);
        self.open_frame(ControlFrameKind::If, f);
        let _ = s
            .field(OrdinaryPropertyStorageSchema::ENTRIES)
            .read(dictionary, s, f)
            .reference();
        let _ = s.field(table_field).read(witness, s, f).reference();
        f.instruction(&Instruction::RefEq);
        f.instruction(&Instruction::I32Eqz);
        s.field(OrdinaryPropertyStorageSchema::LENGTH)
            .read(dictionary, s, f);
        s.field(length_field).read(witness, s, f);
        f.instruction(&Instruction::I32Ne);
        f.instruction(&Instruction::I32Or);
        self.emit_branch_if_to_target(unproved, f);
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);
    }

    /// Project the mutable portion of a storage that supports a negative
    /// witness. An intrinsic layout has no mutable portion while it remains
    /// installed. A global backing may acquire its first append dictionary.
    fn emit_absence_dictionary_or_branch(
        &mut self,
        storage: &GcLocal<ObjectPropertyStorage, Nullable>,
        intrinsic_allowed: bool,
        declined: ControlTarget,
        f: &mut Function,
    ) -> GcLocal<OrdinaryPropertyStorage, Nullable> {
        let s = self.runtime_schema();
        let dictionary = s
            .reserve_gc_local::<OrdinaryPropertyStorage, Nullable>(f)
            .initialize_null(s, f);
        storage.is_subtype::<GlobalBuiltinBacking>(s, f);
        self.open_frame(ControlFrameKind::If, f);
        let backing = s.reserve_gc_local(f).initialize(
            storage
                .load(s, f)
                .cast_subtype::<GlobalBuiltinBacking>(s, f),
            f,
        );
        dictionary.replace(
            s.field(GlobalBuiltinBackingSchema::APPEND)
                .read(&backing, s, f)
                .reference(),
            f,
        );
        backing.clear(f);
        f.instruction(&Instruction::Else);
        if intrinsic_allowed {
            storage.is_subtype::<IntrinsicPropertyStorage>(s, f);
            f.instruction(&Instruction::I32Eqz);
            self.open_frame(ControlFrameKind::If, f);
        }
        dictionary.replace(
            storage
                .sealed_subtype_or_branch::<OrdinaryPropertyStorage>(
                    s,
                    self.local_branch_label(declined),
                    f,
                )
                .nullable(),
            f,
        );
        if intrinsic_allowed {
            self.pop_control(ControlFrameKind::If);
            f.instruction(&Instruction::End);
        }
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);
        dictionary
    }

    fn emit_absence_dictionary_extent(
        &mut self,
        dictionary: &GcLocal<OrdinaryPropertyStorage, Nullable>,
        f: &mut Function,
    ) -> (GcLocal<PropertyTable, Nullable>, I32Local) {
        let s = self.runtime_schema();
        let table = s
            .reserve_gc_local::<PropertyTable, Nullable>(f)
            .initialize_null(s, f);
        let length = s.reserve_i32_local(f);
        length.set_constant(0, f);
        dictionary.load(s, f).is_null(f);
        f.instruction(&Instruction::I32Eqz);
        self.open_frame(ControlFrameKind::If, f);
        table.replace(
            s.field(OrdinaryPropertyStorageSchema::ENTRIES)
                .read(dictionary, s, f)
                .reference()
                .nullable(),
            f,
        );
        s.field(OrdinaryPropertyStorageSchema::LENGTH)
            .read(dictionary, s, f)
            .store(length, f);
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);
        (table, length)
    }

    /// Cache an own property's stable entry, or record a closed chain that
    /// lacks the key. Other lookups leave a declined record.
    pub(crate) fn compile_global_read_record_helper(&mut self) -> Result<Function, EmitError> {
        let mut body = self.begin_helper_body(RuntimeHelperId::GlobalReadRecord);
        let p = self.helper_parameters::<GlobalReadRecordParameters>(&mut body);
        let f = &mut body;
        let s = self.runtime_schema();
        let declined = self.open_frame(ControlFrameKind::Block, f);
        let label = self.local_branch_label(declined);
        // A lexical binding shadows the object even during its TDZ.
        let shadow = s
            .reserve_gc_local::<NamedBinding, Nullable>(f)
            .initialize_null(s, f);
        self.emit_find_own_named_binding(&p.global_environment, &p.name, &shadow, f);
        shadow.load(s, f).is_null(f);
        f.instruction(&Instruction::I32Eqz);
        self.emit_branch_if_to_target(declined, f);
        shadow.clear(f);
        let realm = s.reserve_gc_local::<RealmRecord, Nullable>(f).initialize(
            s.struct_type::<Environment>()
                .field(EnvironmentSchema::DEFINING_REALM)
                .read(&p.global_environment, s, f)
                .reference(),
            f,
        );
        realm.load(s, f).is_null(f);
        self.emit_branch_if_to_target(declined, f);
        let slot = s.reserve_gc_local::<StoredValue, Nullable>(f).initialize(
            s.struct_type::<RealmRecord>()
                .field(RealmRecordSchema::GLOBAL_OBJECT)
                .read(&realm, s, f)
                .reference(),
            f,
        );
        realm.clear(f);
        slot.load(s, f).is_null(f);
        self.emit_branch_if_to_target(declined, f);
        let base = s.reserve_value_local(f);
        s.field(StoredValueSchema::REFERENCE)
            .read(&slot, s, f)
            .store_eq(base.reference(), f);
        slot.clear(f);
        let header = s
            .reserve_gc_local::<OrdinaryObject, NonNullable>(f)
            .initialize(
                base.sealed_reference_or_branch::<OrdinaryObject>(s, label, f),
                f,
            );
        base.clear(f);
        let storage = s
            .reserve_gc_local::<ObjectPropertyStorage, Nullable>(f)
            .initialize(
                s.field(OrdinaryObjectSchema::PROPERTIES)
                    .read(&header, s, f)
                    .reference(),
                f,
            );
        let key = PropertyKeyLocals::from_string(s, &p.name, f);
        let entry = s
            .reserve_gc_local::<PropertyEntry, Nullable>(f)
            .initialize_null(s, f);
        storage.is_subtype::<GlobalBuiltinBacking>(s, f);
        self.open_frame(ControlFrameKind::If, f);
        let backing = s.reserve_gc_local(f).initialize(
            storage
                .load(s, f)
                .cast_subtype::<GlobalBuiltinBacking>(s, f),
            f,
        );
        let (observed, row) = self.emit_global_builtin_own_entry_or_row(&backing, &key, f)?;
        entry.replace(observed.load(s, f), f);
        observed.clear(f);
        entry.load(s, f).is_null(f);
        row.load(f);
        f.instruction(&Instruction::I32Const(0));
        f.instruction(&Instruction::I32GeS);
        f.instruction(&Instruction::I32And);
        self.open_frame(ControlFrameKind::If, f);
        let realized = self.emit_global_builtin_ensure_entry(&backing, row, &key, f)?;
        entry.replace(realized.load(s, f).nullable(), f);
        realized.clear(f);
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);
        s.release_i32_local(row, f);
        backing.clear(f);
        f.instruction(&Instruction::Else);
        storage.is_subtype::<OrdinaryPropertyStorage>(s, f);
        f.instruction(&Instruction::I32Eqz);
        self.emit_branch_if_to_target(declined, f);
        let observed = self.emit_ordinary_property_entry(&header, &key, f)?;
        entry.replace(observed.load(s, f), f);
        observed.clear(f);
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);
        entry.load(s, f).is_null(f);
        f.instruction(&Instruction::I32Eqz);
        self.open_frame(ControlFrameKind::If, f);
        let names = s
            .reserve_gc_local::<NamedBindingTable, Nullable>(f)
            .initialize(
                s.struct_type::<Environment>()
                    .field(EnvironmentSchema::NAMED_BINDINGS)
                    .read(&p.global_environment, s, f)
                    .reference(),
                f,
            );
        let _ = s.struct_type::<GlobalReadSiteRecord>().construct(
            (
                GcOperand::reference(&p.global_environment, s),
                GcOperand::reference(&entry, s),
                GcOperand::null(s),
                GcOperand::i32_local(p.remakes),
                GcOperand::reference(&names, s),
            ),
            f,
        );
        f.instruction(&Instruction::Return);
        names.clear(f);
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);
        entry.clear(f);
        // No live original row or appended property for the name. Capture
        // dictionary insertion state and require a closed ordinary prototype.
        let dictionary = self.emit_absence_dictionary_or_branch(&storage, false, declined, f);
        storage.clear(f);
        let (table, length) = self.emit_absence_dictionary_extent(&dictionary, f);
        let edge = s
            .reserve_gc_local::<JavaScriptObject, Nullable>(f)
            .initialize(
                s.field(OrdinaryObjectSchema::PROTOTYPE)
                    .read(&header, s, f)
                    .reference(),
                f,
            );
        let parent = s
            .reserve_gc_local::<OrdinaryObject, NonNullable>(f)
            .initialize(
                edge.sealed_subtype_or_branch::<OrdinaryObject>(s, label, f),
                f,
            );
        edge.clear(f);
        let _ = s
            .field(OrdinaryObjectSchema::PROTOTYPE)
            .read(&parent, s, f)
            .reference()
            .is_null(f);
        f.instruction(&Instruction::I32Eqz);
        self.emit_branch_if_to_target(declined, f);
        let absent = self.emit_ordinary_header_own_property_absent_i32(&parent, &key, f)?;
        key.clear(f);
        absent.load(f);
        f.instruction(&Instruction::I32Eqz);
        s.release_i32_local(absent, f);
        self.emit_branch_if_to_target(declined, f);
        let parent_storage = s
            .reserve_gc_local::<ObjectPropertyStorage, Nullable>(f)
            .initialize(
                s.field(OrdinaryObjectSchema::PROPERTIES)
                    .read(&parent, s, f)
                    .reference(),
                f,
            );
        let parent_dictionary =
            self.emit_absence_dictionary_or_branch(&parent_storage, true, declined, f);
        let (parent_table, parent_length) =
            self.emit_absence_dictionary_extent(&parent_dictionary, f);
        let witness = s
            .reserve_gc_local::<GlobalAbsenceWitness, Nullable>(f)
            .initialize(
                s.struct_type::<GlobalAbsenceWitness>()
                    .construct(
                        (
                            GcOperand::reference(&p.global_environment, s),
                            GcOperand::reference(&dictionary, s),
                            GcOperand::reference(&table, s),
                            GcOperand::i32_local(length),
                            GcOperand::nullable_reference(&header, s),
                            GcOperand::nullable_reference(&parent, s),
                            GcOperand::reference(&parent_storage, s),
                            GcOperand::reference(&parent_dictionary, s),
                            GcOperand::reference(&parent_table, s),
                            GcOperand::i32_local(parent_length),
                        ),
                        f,
                    )
                    .nullable(),
                f,
            );
        let _ = s.struct_type::<GlobalReadSiteRecord>().construct(
            (
                GcOperand::null(s),
                GcOperand::null(s),
                GcOperand::reference(&witness, s),
                GcOperand::i32_local(p.remakes),
                GcOperand::null(s),
            ),
            f,
        );
        f.instruction(&Instruction::Return);
        witness.clear(f);
        parent.clear(f);
        header.clear(f);
        s.release_i32_local(parent_length, f);
        parent_table.clear(f);
        parent_dictionary.clear(f);
        parent_storage.clear(f);
        s.release_i32_local(length, f);
        table.clear(f);
        dictionary.clear(f);
        self.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);
        let _ = s.struct_type::<GlobalReadSiteRecord>().construct(
            (
                GcOperand::null(s),
                GcOperand::null(s),
                GcOperand::null(s),
                GcOperand::i32_local(p.remakes),
                GcOperand::null(s),
            ),
            f,
        );
        p.release(f);
        f.instruction(&Instruction::End);
        Ok(self.finish_function(body))
    }
}
