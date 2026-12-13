use super::*;
use crate::environments::GlobalDeclarativeNames;
use crate::gc_types::{GcIndex, GlobalReadSiteRecord, SiteRecordGlobal, StoredValueSchema};
use crate::runtime_helpers::{
    GlobalIdentifierReadSloppyArguments, GlobalIdentifierReadSloppyParameters,
    GlobalIdentifierReadStrictArguments, GlobalIdentifierReadStrictParameters,
    GlobalIdentifierTypeofSloppyArguments, GlobalIdentifierTypeofSloppyParameters,
    GlobalIdentifierTypeofStrictArguments, GlobalIdentifierTypeofStrictParameters,
    GlobalReadSiteMissArguments, HelperParameters,
};

// Strictness and typeof behavior are closed helper declarations. Every body
// reuses the actual Reference owner; no Reference crosses this call boundary.
macro_rules! global_identifier_read_helpers {
    ($($compile:ident, $id:ident => $parameters:ident, $strictness:ident => $read:ident;)+) => {
        $(pub(crate) fn $compile(&mut self) -> Result<Function, EmitError> {
            let mut function = self.begin_helper_body(RuntimeHelperId::$id);
            let parameters = self.helper_parameters::<$parameters>(&mut function);
            self.push_scope();
            self.completion().initialize(&mut function);
            self.emit_global_identifier_read_body(
                &parameters.name,
                &parameters.global_environment,
                Strictness::$strictness,
                EnvironmentIdentifierRead::$read,
                &mut function,
            )?;
            self.pop_scope();
            self.clear_helper_execution_realm(&mut function);
            parameters.release(&mut function);
            self.completion().emit(&mut function);
            function.instruction(&Instruction::End);
            Ok(self.finish_function(function))
        })+
    };
}

impl FunctionBuilder<'_> {
    pub(crate) fn emit_global_identifier_read(
        &mut self,
        name: &str,
        read: EnvironmentIdentifierRead,
        value: &ValueLocals,
        function: &mut Function,
    ) -> Result<(), EmitError> {
        if self.compact_source_operations()
            || !self.functions.allows_cached_executable_code_globals()
        {
            return self.emit_global_identifier_read_inner(None, name, read, value, function);
        }
        let site = self.cached_global_read_site(name)?;
        self.emit_global_identifier_read_at(site, name, read, value, function)
    }

    /// `emit_global_identifier_read` at a record global the caller took.
    pub(crate) fn emit_global_identifier_read_at(
        &mut self,
        site: SiteRecordGlobal<GlobalReadSiteRecord>,
        name: &str,
        read: EnvironmentIdentifierRead,
        value: &ValueLocals,
        function: &mut Function,
    ) -> Result<(), EmitError> {
        self.emit_global_identifier_read_inner(Some(site), name, read, value, function)
    }

    fn emit_global_identifier_read_inner(
        &mut self,
        site: Option<SiteRecordGlobal<GlobalReadSiteRecord>>,
        name: &str,
        read: EnvironmentIdentifierRead,
        value: &ValueLocals,
        function: &mut Function,
    ) -> Result<(), EmitError> {
        let schema = self.runtime_schema();
        let global = self.emit_source_global_environment_to_local(function);
        if let Some(site) = site {
            let record = schema
                .reserve_gc_local::<GlobalReadSiteRecord, Nullable>(function)
                .initialize(site.load(schema, function), function);
            let done = self.open_frame(ControlFrameKind::Block, function);
            let miss = self.open_frame(ControlFrameKind::Block, function);
            self.rarely_taken(miss, function);
            self.emit_global_data_fast_path_or_branch(
                &record,
                &global,
                GlobalDeclarativeNames::Unknown,
                value,
                miss,
                function,
            );
            self.emit_branch_to_target(done, function);
            self.pop_control(ControlFrameKind::Block);
            function.instruction(&Instruction::End);
            function.rarely_reached();
            let key = schema
                .reserve_gc_local::<StringValue, NonNullable>(function)
                .initialize(
                    self.emit_interned_string_reference(name, function)?,
                    function,
                );
            let realm = self.emit_execution_realm(function);
            let mode = (u32::from(matches!(read, EnvironmentIdentifierRead::Typeof)) << 1)
                | u32::from(self.is_current_function_strict());
            let updated = schema
                .call_helper(
                    GlobalReadSiteMissArguments::new(
                        &record,
                        &key,
                        &global,
                        GcIndex::Constant(mode),
                        &realm,
                        self.current_environment(),
                        self.current_program(),
                    ),
                    self.runtime_helper_base()?,
                    function,
                )
                .bind(schema, self.completion(), function);
            realm.clear(function);
            key.clear(function);
            let keep = self.open_frame(ControlFrameKind::Block, function);
            let fresh = updated.non_null_or_branch(self.local_branch_label(keep), function);
            site.store(fresh, function);
            self.pop_control(ControlFrameKind::Block);
            function.instruction(&Instruction::End);
            updated.clear(function);
            self.emit_propagate_current_throw_if_needed(function);
            value.copy_from(self.completion().value(), function);
            self.pop_control(ControlFrameKind::Block);
            function.instruction(&Instruction::End);
            record.clear(function);
            global.clear(function);
            return Ok(());
        }
        let key = schema
            .reserve_gc_local::<StringValue, NonNullable>(function)
            .initialize(
                self.emit_interned_string_reference(name, function)?,
                function,
            );
        let realm = self.emit_execution_realm(function);
        let base = self.runtime_helper_base()?;
        macro_rules! call {
            ($arguments:ident) => {
                schema
                    .call_helper(
                        $arguments::new(
                            &key,
                            &global,
                            &realm,
                            self.current_environment(),
                            self.current_program(),
                        ),
                        base,
                        function,
                    )
                    .store(self.completion(), function)
            };
        }
        match (self.is_current_function_strict(), read) {
            (false, EnvironmentIdentifierRead::Value) => call!(GlobalIdentifierReadSloppyArguments),
            (true, EnvironmentIdentifierRead::Value) => call!(GlobalIdentifierReadStrictArguments),
            (false, EnvironmentIdentifierRead::Typeof) => {
                call!(GlobalIdentifierTypeofSloppyArguments)
            }
            (true, EnvironmentIdentifierRead::Typeof) => {
                call!(GlobalIdentifierTypeofStrictArguments)
            }
        }
        realm.clear(function);
        key.clear(function);
        self.emit_propagate_current_throw_if_needed(function);
        value.copy_from(self.completion().value(), function);
        global.clear(function);
        Ok(())
    }

    fn emit_global_identifier_read_body(
        &mut self,
        name: &GcLocal<StringValue>,
        global: &GcLocal<Environment>,
        strictness: Strictness,
        read: EnvironmentIdentifierRead,
        function: &mut Function,
    ) -> Result<(), EmitError> {
        let schema = self.runtime_schema();
        let value = schema.reserve_value_local(function);
        let done = self.open_frame(ControlFrameKind::Block, function);
        // The source Global Environment's declarative record takes priority, including TDZ.
        let entry = schema
            .reserve_gc_local(function)
            .initialize_null(schema, function);
        self.emit_find_own_named_binding(global, name, &entry, function);
        entry.load(schema, function).is_null(function);
        function.instruction(&Instruction::I32Eqz);
        self.open_frame(ControlFrameKind::If, function);
        self.emit_global_lexical_read(&entry, &value, function)?;
        self.emit_branch_to_target(done, function);
        self.pop_control(ControlFrameKind::If);
        function.instruction(&Instruction::End);
        entry.clear(function);

        if !self.is_pruned_for_size() {
            let miss = self.open_frame(ControlFrameKind::Block, function);
            let realm = schema
                .field(EnvironmentSchema::DEFINING_REALM)
                .read(global, schema, function)
                .reference();
            let object = schema
                .field(RealmRecordSchema::GLOBAL_OBJECT)
                .read_top(realm, function)
                .reference();
            // Every completion path writes the result, so borrow its reference slot here.
            schema
                .field(StoredValueSchema::REFERENCE)
                .read_top(object, function)
                .store_eq(value.reference(), function);
            let label = self.local_branch_label(miss);
            let header =
                value.sealed_reference_or_branch::<OrdinaryObject>(schema, label, function);
            let header = schema
                .reserve_gc_local(function)
                .initialize(header, function);
            let key = PropertyKeyLocals::from_string(schema, name, function);
            let found = schema.reserve_i32_local(function);
            found.set_constant(0, function);
            self.emit_global_object_identifier_read(
                &header, name, &key, read, &value, found, function,
            )?;
            key.clear(function);
            header.clear(function);
            found.load(function);
            schema.release_i32_local(found, function);
            self.emit_branch_if_to_target(done, function);
            self.pop_control(ControlFrameKind::Block);
            function.instruction(&Instruction::End);
        }

        // Accessors, inherited properties and unresolvable value reads need a Reference.
        function.rarely_reached();
        let record = schema
            .reserve_gc_local::<Environment, Nullable>(function)
            .initialize(global.load(schema, function).nullable(), function);
        let reference = self
            .emit_resolve_environment_identifier_from_record(name, strictness, record, function)?;
        self.emit_environment_identifier_get(&reference, read, &value, function)?;
        self.release_environment_identifier_reference(reference, function);
        self.pop_control(ControlFrameKind::Block);
        function.instruction(&Instruction::End);
        self.completion().commit_if_normal(&value, function);
        value.clear(function);
        Ok(())
    }

    global_identifier_read_helpers! {
        compile_global_identifier_read_sloppy_helper,
        GlobalIdentifierReadSloppy => GlobalIdentifierReadSloppyParameters,
        Sloppy => Value;
        compile_global_identifier_read_strict_helper,
        GlobalIdentifierReadStrict => GlobalIdentifierReadStrictParameters,
        Strict => Value;
        compile_global_identifier_typeof_sloppy_helper,
        GlobalIdentifierTypeofSloppy => GlobalIdentifierTypeofSloppyParameters,
        Sloppy => Typeof;
        compile_global_identifier_typeof_strict_helper,
        GlobalIdentifierTypeofStrict => GlobalIdentifierTypeofStrictParameters,
        Strict => Typeof;
    }
}
