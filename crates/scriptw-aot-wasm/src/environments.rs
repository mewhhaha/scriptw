use super::*;
use crate::functions::NonArrayRealmIntrinsicSlot;
use crate::gc_types::{
    ArgumentsObject, ArrayObject, BindingCell, BindingCellSchema, BindingCellTable,
    DeclarativeEnvironment, DeclarativeEnvironmentSchema, DirectEvalDerivedBindings,
    DirectEvalDerivedBindingsSchema, DirectEvalExecutionContext, DirectEvalExecutionContextSchema,
    Environment, EnvironmentSchema, EqRefLocal, FunctionObject, GcFieldNullability, GcIndex,
    GcLocal, GcOperand, I32Local, NamedBindingTable, NonNullable, Nullable, ObjectEnvironment,
    RealmRecord, ScalarValue, StoredValue, StringValue, ValueArray, ValueLocals,
};
use scriptw_ir::{LexicalEnvironmentIr, NativeErrorKind, DIRECT_EVAL_EXECUTION_CONTEXT_NAME};

mod arguments_projection;
pub(crate) use arguments_projection::ProjectedArgumentsLocals;
pub(crate) mod environment_reference;
mod eval_declaration_instantiation;
mod function_body_environment;
mod global_declaration_instantiation;
pub(crate) mod global_environment;
mod global_read_site;
pub(crate) use global_read_site::GlobalDeclarativeNames;
mod immutable_global_read;
pub(crate) use immutable_global_read::ImmutableGlobalValue;
mod lexical_binding_uninitialized;
mod named_binding_mutation;
pub(crate) mod named_environment;
mod packed_parameters;
mod resumable_block;
mod retained_array_iterator;
mod retained_for_in_enumerator;
mod with_has_binding;
use global_environment::GlobalBindingFailure;

/// Minted only after all ordinary parameter initializers have completed.
/// Environment cells and resumable frame bindings cannot acquire this proof.
pub(crate) struct InitializedParameterLocal(crate::emit::LocalBindingId);

impl InitializedParameterLocal {
    pub(crate) fn binding(self) -> crate::emit::LocalBindingId {
        self.0
    }
}

/// The TDZ obligation of one environment-slot use, derived only by
/// `FunctionBuilder::env_slot_initialization`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum EnvSlotInitialization {
    /// A read throws ReferenceError, and an assignment fails, while the cell
    /// is uninitialized.
    Checked,
    /// Declaration instantiation initialized the cell before any code able to
    /// name it runs, and nothing makes it uninitialized again: the
    /// initialized flag is always set, so no use tests it.
    BeforeAnyReference,
}

/// Slots of this body's own activation record that its declaration
/// instantiation initialized before any later body code is compiled: hoisted
/// `var` names and the parameters after the parameter producer completed.
///
/// The activation record is the root environment of every body that owns
/// slots and is never replaced, so a slot index names one cell for the whole
/// body. Only `record_instantiated_var` and `bind_parameters` add to it.
#[derive(Debug, Default)]
pub(crate) struct InstantiatedActivationSlots(std::collections::BTreeSet<u32>);

/// The cell table of each root-relative record a genuine ordinary, generator,
/// or async source body names (`hops - environment_depth`, see
/// `env_slot_initialization`): an eager non-nullable local for the body's own
/// activation record (`root_hops == 0` when `!owned_env_bindings.is_empty()`),
/// and one lazy nullable local per distinct captured root distance.
///
/// `Environment.PARENT`, `Environment.DECLARATIVE` and
/// `DeclarativeEnvironment.CELLS` are immutable fields, and such a body never
/// replaces its root record, so the table at one root distance is a single
/// value for the whole invocation. `reserve_root_cell_tables` initializes each
/// local at the body's top level, before any source code, so the write
/// dominates every use. When the body owns activation bindings,
/// `init_current_env` / `emit_borrow_mapped_parameter_environment` has already
/// installed its declarative root record (and on generator/async resumes loaded
/// `InvocationFrame.INVOCATION_ENVIRONMENT`), so `own_table` is populated
/// eagerly in a `(ref BindingCellTable)` local with no null check at uses.
/// Captured root distances fill lazily on first reach with the walk the use
/// would otherwise perform, so no record is dereferenced that uncached code
/// would not dereference at that same point: a captured name whose analyzed
/// record is not a declarative record at run time (a module instance's
/// nonlocal, resolved through its Realm's global environment) never reaches
/// the cache. The table is cached, never a cell, its value or its
/// initialization state: those stay mutable and every use still reads them
/// from the cell.
///
/// `lexical_mutable_slots` tracks, for each nested lexical environment pushed
/// inside the body (`environment_depth`), which slot indices have static
/// `EnvironmentBindingMutabilityIr::Mutable`.
/// Identity of an environment slot invariant across pushing/popping nested
/// lexical environments within a single function body.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum DefiniteEnvSlotKey {
    /// A slot in this body's root activation (`depth == 0`) or a nested
    /// lexical environment pushed inside this body (`depth >= 1`).
    /// For `hops <= environment_depth`: `depth = environment_depth - hops`.
    LocalEnv { depth: u32, slot: u32 },
    /// A slot in a captured enclosing environment (`hops > environment_depth`).
    /// `hops_above_root = hops - environment_depth` (`>= 1`).
    OuterEnv { hops_above_root: u32, slot: u32 },
}

/// Flow-sensitive set of non-captured locals and environment slots whose
/// initialization latch is guaranteed set on every CFG path reaching the
/// current Wasm instruction.
#[derive(Debug, Clone, Default)]
pub(crate) struct DefiniteInitState {
    locals: Vec<crate::emit::LocalBindingId>,
    env_slots: std::collections::BTreeSet<DefiniteEnvSlotKey>,
}

impl DefiniteInitState {
    fn contains_local(&self, id: crate::emit::LocalBindingId) -> bool {
        self.locals.contains(&id)
    }

    fn insert_local(&mut self, id: crate::emit::LocalBindingId) {
        if !self.locals.contains(&id) {
            self.locals.push(id);
        }
    }

    fn remove_local(&mut self, id: crate::emit::LocalBindingId) {
        self.locals.retain(|&existing| existing != id);
    }

    fn contains_env_slot(&self, key: DefiniteEnvSlotKey) -> bool {
        self.env_slots.contains(&key)
    }

    fn insert_env_slot(&mut self, key: DefiniteEnvSlotKey) {
        self.env_slots.insert(key);
    }

    fn remove_env_slot(&mut self, key: DefiniteEnvSlotKey) {
        self.env_slots.remove(&key);
    }

    fn clear_env_depth_from(&mut self, min_depth: u32) {
        self.env_slots.retain(|key| {
            !matches!(
                key,
                DefiniteEnvSlotKey::LocalEnv { depth, .. } if *depth >= min_depth
            )
        });
    }

    fn retain_env_depth_slots(&mut self, target_depth: u32, keep_slots: &[u32]) {
        self.env_slots.retain(|key| match key {
            DefiniteEnvSlotKey::LocalEnv { depth, slot } if *depth == target_depth => {
                keep_slots.contains(slot)
            }
            DefiniteEnvSlotKey::LocalEnv { depth, .. } if *depth > target_depth => false,
            _ => true,
        });
    }

    pub(crate) fn intersect_with(&mut self, other: &Self) {
        self.locals.retain(|id| other.locals.contains(id));
        self.env_slots.retain(|key| other.env_slots.contains(key));
    }
}

#[derive(Debug, Clone)]
struct FrameInitEntry {
    pre_state: DefiniteInitState,
    untracked_if: bool,
    then_exit_state: Option<DefiniteInitState>,
}

/// Tracks flow-sensitive definite initialization in lockstep with
/// `FunctionBuilder::control_stack`.
#[derive(Debug, Default)]
pub(crate) struct DefiniteInitTracker {
    current: DefiniteInitState,
    frames: Vec<FrameInitEntry>,
    untracked_if_depth: u32,
}

#[derive(Debug, Default)]
pub(crate) struct RootCellTables {
    own_table: Option<GcLocal<BindingCellTable, NonNullable>>,
    lazy_tables: Vec<(u32, GcLocal<BindingCellTable, Nullable>)>,
    lexical_mutable_slots: Vec<Vec<u32>>,
    pub(crate) definite_init: DefiniteInitTracker,
}

impl RootCellTables {
    fn has_cached_tables(&self) -> bool {
        self.own_table.is_some() || !self.lazy_tables.is_empty()
    }
}

impl<'a> FunctionBuilder<'a> {
    /// Environment References already own an object base and canonical key.
    /// Retain the complete internal-method completion until the caller releases
    /// the Reference and routes any Throw to its active handler.
    pub(super) fn emit_delete_environment_object_property(
        &mut self,
        object: &ValueLocals,
        key: &crate::operations::PropertyKeyLocals,
        output: I32Local,
        function: &mut Function,
    ) -> Result<(), EmitError> {
        let schema = self.runtime_schema();
        let pending = schema.reserve_completion(function);
        self.emit_object_delete(object, key, &pending, function)?;
        self.completion().copy_from(&pending, function);
        function.instruction(&Instruction::I32Const(0));
        output.store(function);
        pending.kind().load(function);
        function.instruction(&Instruction::I32Const(CompletionKind::Normal.code() as i32));
        function.instruction(&Instruction::I32Eq);
        self.open_frame(ControlFrameKind::If, function);
        self.compile_truthy_tagged_i32(pending.value(), function)?;
        output.store(function);
        self.pop_control(ControlFrameKind::If);
        function.instruction(&Instruction::End);
        pending.clear(function);
        Ok(())
    }

    /// Native failures publish the complete Throw record. A value output is
    /// copied only for existing Reference consumers that retain the exception.
    fn emit_environment_native_error(
        &mut self,
        kind: NativeErrorKind,
        message: RuntimeErrorMessage,
        error: &ValueLocals,
        function: &mut Function,
    ) -> Result<(), EmitError> {
        let pending = self.runtime_schema().reserve_completion(function);
        pending.initialize(function);
        self.emit_throw_runtime_error(kind, message, &pending, function)?;
        error.copy_from(pending.value(), function);
        self.completion().copy_from(&pending, function);
        pending.clear(function);
        Ok(())
    }

    pub(crate) fn emit_enter_for_in_of_tdz_scope(
        &mut self,
        mode: BindingMode,
        environment: &ForInOfEnvironmentIr,
        function: &mut Function,
    ) -> Result<(), EmitError> {
        self.push_scope();
        if let Some(runtime_environment) = &environment.tdz_environment {
            self.emit_enter_lexical_environment(runtime_environment, function)?;
        }
        for name in &environment.tdz_binding_names {
            let storage = self.lookup_current_scope_binding(name).unwrap_or_else(|| {
                self.allocate_binding(name.clone(), mode, ValueKind::Dynamic, function)
            });
            self.initialize_binding_uninitialized(storage, function);
        }
        Ok(())
    }

    pub(crate) fn emit_leave_for_in_of_tdz_scope(
        &mut self,
        environment: &ForInOfEnvironmentIr,
        function: &mut Function,
    ) {
        if environment.tdz_environment.is_some() {
            self.emit_leave_lexical_environment(function);
        }
        self.pop_scope();
    }

    pub(crate) fn emit_enter_lexical_environment(
        &mut self,
        environment: &LexicalEnvironmentIr,
        function: &mut Function,
    ) -> Result<(), EmitError> {
        self.emit_allocate_lexical_environment_record(environment, function)?;
        self.begin_existing_lexical_environment_scope(environment);
        Ok(())
    }

    /// Allocate one lexical Environment Record without changing the compiler's
    /// binding view. Resumable owners use this when a fresh runtime arm and a
    /// resumed runtime arm must converge on the same compile-time scope.
    pub(crate) fn emit_allocate_lexical_environment_record(
        &mut self,
        environment: &LexicalEnvironmentIr,
        function: &mut Function,
    ) -> Result<(), EmitError> {
        let schema = self.runtime_schema();
        let parent = self.resolve_env_handle_local(0, function);
        let record = if environment.eval_environment.is_none()
            && !environment.bindings.is_empty()
            && environment.bindings.len() <= 64
            && self.uses_heap
            && self.has_source_execution_environment()
            && self.runtime_helper_base.is_some()
        {
            self.emit_allocate_unexposed_environment_via_helper(
                &parent,
                &environment.bindings,
                function,
            )?
        } else {
            let cells = self.emit_allocate_environment_cells(&environment.bindings, function);
            let record = self.emit_initialize_named_environment_header(
                &parent,
                &cells,
                environment.eval_environment.as_ref(),
                function,
            )?;
            cells.clear(function);
            record
        };
        self.emit_initialize_function_body_bindings(environment, &record, &parent, function);
        self.replace_current_environment(record.load(schema, function).nullable(), function);
        record.clear(function);
        parent.clear(function);
        Ok(())
    }

    /// Attaches the compiler's binding view to an environment record that is
    /// already current at run time.
    ///
    /// Resumable loop bodies use this on their resume path: function entry has
    /// reloaded the exact per-iteration record from the activation, so
    /// allocating another record here would give the resumed body a different
    /// cell from closures created before the suspension. The ordinary entry
    /// path still uses [`Self::emit_enter_lexical_environment`].
    pub(crate) fn begin_existing_lexical_environment_scope(
        &mut self,
        environment: &LexicalEnvironmentIr,
    ) {
        let outer_scope_count = self.binding_scopes.len().saturating_sub(1);
        for scope in &mut self.binding_scopes[..outer_scope_count] {
            for storage in scope.values_mut() {
                if let BindingStorage::EnvSlot { hops, .. } = storage {
                    *hops += 1;
                }
            }
        }
        let scope = self
            .binding_scopes
            .last_mut()
            .expect("block environment requires an active binding scope");
        for binding in &environment.bindings {
            scope.insert(
                binding.name.clone(),
                BindingStorage::EnvSlot {
                    slot: binding.slot,
                    hops: 0,
                },
            );
        }
        self.root_cell_tables
            .lexical_mutable_slots
            .truncate(self.environment_depth as usize);
        let mutable_slots = environment
            .bindings
            .iter()
            .filter(|binding| {
                binding.mutability == scriptw_ir::EnvironmentBindingMutabilityIr::Mutable
            })
            .map(|binding| binding.slot)
            .collect();
        self.root_cell_tables
            .lexical_mutable_slots
            .push(mutable_slots);
        self.environment_depth += 1;
        self.root_cell_tables
            .definite_init
            .current
            .clear_env_depth_from(self.environment_depth);
    }

    pub(crate) fn emit_leave_lexical_environment(&mut self, function: &mut Function) {
        let schema = self.runtime_schema();
        let parent = schema
            .struct_type::<Environment>()
            .field(EnvironmentSchema::PARENT)
            .read(self.current_environment(), schema, function)
            .reference();
        self.replace_current_environment(parent, function);
        self.end_lexical_environment_scope();
    }

    pub(crate) fn end_lexical_environment_scope(&mut self) {
        self.environment_depth = self
            .environment_depth
            .checked_sub(1)
            .expect("block environment depth must not underflow");
        self.root_cell_tables
            .lexical_mutable_slots
            .truncate(self.environment_depth as usize);
        self.root_cell_tables
            .definite_init
            .current
            .clear_env_depth_from(self.environment_depth + 1);
        let outer_scope_count = self.binding_scopes.len().saturating_sub(1);
        for scope in &mut self.binding_scopes[..outer_scope_count] {
            for storage in scope.values_mut() {
                if let BindingStorage::EnvSlot { hops, .. } = storage {
                    *hops = hops
                        .checked_sub(1)
                        .expect("outer environment binding must have at least one hop");
                }
            }
        }
    }

    pub(crate) fn emit_replace_lexical_environment(
        &mut self,
        environment: &ForLexicalEnvironmentIr,
        function: &mut Function,
    ) -> Result<(), EmitError> {
        if environment.per_iteration_slots.is_empty() {
            return Ok(());
        }
        let schema = self.runtime_schema();
        let previous = self.resolve_env_handle_local(0, function);
        let parent = schema
            .reserve_gc_local::<Environment, Nullable>(function)
            .initialize(
                schema
                    .struct_type::<Environment>()
                    .field(EnvironmentSchema::PARENT)
                    .read(&previous, schema, function)
                    .reference(),
                function,
            );
        let record = if environment.eval_environment.is_none()
            && !environment.bindings.is_empty()
            && environment.bindings.len() <= 64
            && self.uses_heap
            && self.has_source_execution_environment()
            && self.runtime_helper_base.is_some()
        {
            self.emit_allocate_unexposed_environment_via_helper(
                &parent,
                &environment.bindings,
                function,
            )?
        } else {
            let cells = self.emit_allocate_environment_cells(&environment.bindings, function);
            let record = self.emit_initialize_named_environment_header(
                &parent,
                &cells,
                environment.eval_environment.as_ref(),
                function,
            )?;
            cells.clear(function);
            record
        };
        let value = schema.reserve_value_local(function);
        for slot in &environment.per_iteration_slots {
            let old_cell = self.emit_environment_cell_local(&previous, *slot, function);
            let initialized = self.emit_read_environment_cell(&old_cell, &value, function);
            let new_cell = self.emit_environment_cell_local(&record, *slot, function);
            self.emit_write_environment_cell(&new_cell, &value, function);
            schema
                .struct_type::<BindingCell>()
                .field(BindingCellSchema::INITIALIZED)
                .write(
                    &new_cell,
                    GcOperand::boolean_local(initialized),
                    schema,
                    function,
                );
            new_cell.clear(function);
            schema.release_i32_local(initialized, function);
            old_cell.clear(function);
        }
        value.clear(function);
        self.replace_current_environment(record.load(schema, function).nullable(), function);
        let depth = self.environment_depth;
        let tracker = &mut self.root_cell_tables.definite_init;
        tracker
            .current
            .retain_env_depth_slots(depth, &environment.per_iteration_slots);
        for frame in &mut tracker.frames {
            frame
                .pre_state
                .retain_env_depth_slots(depth, &environment.per_iteration_slots);
            if let Some(then_exit) = &mut frame.then_exit_state {
                then_exit.retain_env_depth_slots(depth, &environment.per_iteration_slots);
            }
        }
        record.clear(function);
        parent.clear(function);
        previous.clear(function);
        Ok(())
    }

    fn emit_allocate_unexposed_environment_via_helper(
        &mut self,
        parent: &GcLocal<Environment, Nullable>,
        bindings: &[OwnedEnvBindingIr],
        function: &mut Function,
    ) -> Result<GcLocal<Environment>, EmitError> {
        let count = bindings.len();
        debug_assert!((1..=64).contains(&count));
        let mut immutable_mask = 0u64;
        let mut strict_mask = 0u64;
        for slot in 0..count {
            let binding = bindings
                .iter()
                .find(|binding| binding.slot as usize == slot)
                .expect("planned environment slots must be contiguous");
            if let scriptw_ir::EnvironmentBindingMutabilityIr::Immutable { strict } =
                binding.mutability
            {
                immutable_mask |= 1u64 << slot;
                if strict {
                    strict_mask |= 1u64 << slot;
                }
            }
        }
        let schema = self.runtime_schema();
        let immutable_local = schema.reserve_i64_local(function);
        function.instruction(&Instruction::I64Const(immutable_mask as i64));
        immutable_local.store(function);
        let strict_local = schema.reserve_i64_local(function);
        function.instruction(&Instruction::I64Const(strict_mask as i64));
        strict_local.store(function);
        let allocation = schema.call_helper(
            crate::runtime_helpers::ActivationEnvironmentAllocateArguments::new(
                parent,
                GcIndex::Constant(count as u32),
                immutable_local,
                strict_local,
            ),
            self.runtime_helper_base()?,
            function,
        );
        let record = schema
            .reserve_gc_local::<Environment, NonNullable>(function)
            .initialize(schema.helper_reference_on_stack(allocation), function);
        schema.release_i64_local(strict_local, function);
        schema.release_i64_local(immutable_local, function);
        Ok(record)
    }

    pub(crate) fn resolve_env_handle_local(
        &self,
        hops: u32,
        function: &mut Function,
    ) -> GcLocal<Environment, Nullable> {
        let schema = self.runtime_schema();
        let environment = schema
            .reserve_gc_local::<Environment, Nullable>(function)
            .initialize(self.current_environment().load(schema, function), function);
        for _ in 0..hops {
            environment.replace(
                schema
                    .struct_type::<Environment>()
                    .field(EnvironmentSchema::PARENT)
                    .read(&environment, schema, function)
                    .reference(),
                function,
            );
        }
        environment
    }

    pub(crate) fn emit_environment_cell_local<N: GcFieldNullability>(
        &mut self,
        environment: &GcLocal<Environment, N>,
        slot: u32,
        function: &mut Function,
    ) -> GcLocal<BindingCell> {
        let schema = self.runtime_schema();
        let declarative = schema
            .reserve_gc_local::<DeclarativeEnvironment, Nullable>(function)
            .initialize(
                schema
                    .struct_type::<Environment>()
                    .field(EnvironmentSchema::DECLARATIVE)
                    .read(environment, schema, function)
                    .reference(),
                function,
            );
        let cells = schema
            .reserve_gc_local::<BindingCellTable, NonNullable>(function)
            .initialize(
                schema
                    .struct_type::<DeclarativeEnvironment>()
                    .field(DeclarativeEnvironmentSchema::CELLS)
                    .read(&declarative, schema, function)
                    .reference(),
                function,
            );
        let cell = schema
            .reserve_gc_local::<BindingCell, NonNullable>(function)
            .initialize(
                schema
                    .array_type::<BindingCellTable>()
                    .read(&cells, GcIndex::Constant(slot), schema, function)
                    .reference(),
                function,
            );
        cells.clear(function);
        declarative.clear(function);
        cell
    }

    /// Whether `StrictArgumentsProjection` elided this activation's sole
    /// `LEXICAL_ARGUMENTS_NAME` environment record, leaving
    /// `current_environment` at the enclosing lexical environment.
    pub(crate) fn elided_activation_environment(&self) -> bool {
        self.owned_env_bindings.is_empty()
            && self.strict_arguments_projection.as_ref().is_some_and(
                crate::arguments_protocol::StrictArgumentsProjection::elides_activation_environment,
            )
    }

    /// Runtime hop count from this body's root environment to a captured
    /// binding's record, accounting for activation-environment elision.
    pub(crate) fn captured_binding_hops(&self, binding: &scriptw_ir::CapturedBindingIr) -> u32 {
        if self.elided_activation_environment() {
            binding.hops.checked_sub(1).expect(
                "elided activation environment requires every captured binding to have hops >= 1",
            )
        } else {
            binding.hops
        }
    }

    /// Creates this body's root cell table cache; see [`RootCellTables`].
    /// Called once, at the top level of the body before any source code, while
    /// the current environment is the root record. When this body owns
    /// activation slots, `own_table` (`root_hops == 0`) is populated eagerly
    /// into a non-nullable local; outer captured records remain lazy so nothing
    /// is dereferenced unless actually reached.
    fn reserve_root_cell_tables(&mut self, function: &mut Function) {
        let eligible = self.environment_depth == 0
            && !self.root_cell_tables.has_cached_tables()
            && self.uses_heap
            && self
                .planned_entry()
                .is_some_and(|entry| entry.has_source_activation())
            && self.current_function_meta().is_some_and(|meta| {
                matches!(
                    meta.protocol().execution_kind(),
                    scriptw_ir::FunctionExecutionKind::Ordinary
                        | scriptw_ir::FunctionExecutionKind::Generator
                        | scriptw_ir::FunctionExecutionKind::Async
                )
            })
            && self.direct_eval_execution_context_local().is_none()
            && !self.has_eval_environment()
            // Written here, outside every block, each local dominates every
            // later use.
            && function.at_function_level();
        if !eligible {
            return;
        }
        let schema = self.runtime_schema();
        let mut root_hops = self
            .captured_bindings
            .iter()
            .filter(|binding| {
                binding.name != DIRECT_EVAL_EXECUTION_CONTEXT_NAME && !binding.dead_after_folding
            })
            .map(|binding| self.captured_binding_hops(binding))
            .collect::<std::collections::BTreeSet<_>>();
        if !self.owned_env_bindings.is_empty() {
            let declarative = schema
                .reserve_gc_local::<DeclarativeEnvironment, Nullable>(function)
                .initialize(
                    schema
                        .struct_type::<Environment>()
                        .field(EnvironmentSchema::DECLARATIVE)
                        .read(self.current_environment(), schema, function)
                        .reference(),
                    function,
                );
            let table = schema
                .reserve_non_null_gc_local::<BindingCellTable>(function)
                .initialize(
                    schema
                        .struct_type::<DeclarativeEnvironment>()
                        .field(DeclarativeEnvironmentSchema::CELLS)
                        .read(&declarative, schema, function)
                        .reference(),
                    function,
                );
            declarative.clear(function);
            self.root_cell_tables.own_table = Some(table);
            root_hops.remove(&0);
        }
        self.root_cell_tables.lazy_tables = root_hops
            .into_iter()
            .map(|hops| {
                let table = schema
                    .reserve_gc_local::<BindingCellTable, Nullable>(function)
                    .initialize_null(schema, function);
                (hops, table)
            })
            .collect();
    }

    /// The cached cell table of the record `hops` records above the current
    /// environment, filled here by the walk this use would otherwise
    /// perform when no earlier use has filled it. `None` keeps the caller's
    /// full walk: block, body and head records inside the body
    /// (`hops < environment_depth`) and bodies without the cache.
    fn emit_root_cell_table(
        &self,
        hops: u32,
        function: &mut Function,
    ) -> Option<&GcLocal<BindingCellTable, Nullable>> {
        let root_hops = hops.checked_sub(self.environment_depth)?;
        let (_, table) = self
            .root_cell_tables
            .lazy_tables
            .iter()
            .find(|(cached, _)| *cached == root_hops)?;
        let schema = self.runtime_schema();
        table.load(schema, function).is_null(function);
        // No branch leaves this arm, so no builder control frame names it.
        function.instruction(&Instruction::If(BlockType::Empty));
        let environment = self.resolve_env_handle_local(hops, function);
        let declarative = schema
            .reserve_gc_local::<DeclarativeEnvironment, Nullable>(function)
            .initialize(
                schema
                    .struct_type::<Environment>()
                    .field(EnvironmentSchema::DECLARATIVE)
                    .read(&environment, schema, function)
                    .reference(),
                function,
            );
        table.replace(
            schema
                .struct_type::<DeclarativeEnvironment>()
                .field(DeclarativeEnvironmentSchema::CELLS)
                .read(&declarative, schema, function)
                .reference()
                .nullable(),
            function,
        );
        declarative.clear(function);
        environment.clear(function);
        function.instruction(&Instruction::End);
        Some(table)
    }

    /// The cell of a statically resolved environment slot: directly from the
    /// eager non-nullable root table for own activation slots, through the
    /// lazy cached root table where captured and root-relative, else by
    /// walking `hops` parent links from the current environment.
    pub(crate) fn emit_binding_cell_local(
        &mut self,
        slot: u32,
        hops: u32,
        function: &mut Function,
    ) -> GcLocal<BindingCell> {
        let schema = self.runtime_schema();
        if hops == self.environment_depth {
            if let Some(table) = &self.root_cell_tables.own_table {
                return schema
                    .reserve_gc_local::<BindingCell, NonNullable>(function)
                    .initialize(
                        schema
                            .array_type::<BindingCellTable>()
                            .read(table, GcIndex::Constant(slot), schema, function)
                            .reference(),
                        function,
                    );
            }
        }
        if let Some(table) = self.emit_root_cell_table(hops, function) {
            return schema
                .reserve_gc_local::<BindingCell, NonNullable>(function)
                .initialize(
                    schema
                        .array_type::<BindingCellTable>()
                        .read(table, GcIndex::Constant(slot), schema, function)
                        .reference(),
                    function,
                );
        }
        let environment = self.resolve_env_handle_local(hops, function);
        let cell = self.emit_environment_cell_local(&environment, slot, function);
        environment.clear(function);
        cell
    }

    /// Link the already allocated importing cell to its ultimate exporter.
    /// The importing binding is initialized independently of exporter TDZ.
    /// Whether a cell this body reads may be linked to another module's
    /// cell. Module linking sets a cell's TARGET for import bindings alone,
    /// so a source body of a program that declares none reads only unlinked
    /// cells; runtime helpers read the cells of any program.
    pub(crate) fn cells_may_be_linked(&self) -> bool {
        !self.has_source_execution_environment() || self.functions.declares_module_import_bindings()
    }

    pub(crate) fn emit_initialize_indirect_binding(
        &mut self,
        local_slot: u32,
        target: &GcLocal<BindingCell>,
        function: &mut Function,
    ) {
        let environment = self.resolve_env_handle_local(0, function);
        let cell = self.emit_environment_cell_local(&environment, local_slot, function);
        let schema = self.runtime_schema();
        let cell_type = schema.struct_type::<BindingCell>();
        cell_type.field(BindingCellSchema::TARGET).write(
            &cell,
            GcOperand::nullable_reference(target, schema),
            schema,
            function,
        );
        cell_type.field(BindingCellSchema::INITIALIZED).write(
            &cell,
            GcOperand::boolean(true),
            schema,
            function,
        );
        cell.clear(function);
        environment.clear(function);
    }

    /// Resolve the sole strong import target before GetBindingValue. The local
    /// importing cell keeps its own initialized and immutability state for writes.
    pub(crate) fn emit_read_environment_cell(
        &mut self,
        cell: &GcLocal<BindingCell>,
        value: &ValueLocals,
        function: &mut Function,
    ) -> I32Local {
        let schema = self.runtime_schema();
        if !self.cells_may_be_linked() {
            let initialized = schema.reserve_i32_local(function);
            schema
                .struct_type::<BindingCell>()
                .field(BindingCellSchema::INITIALIZED)
                .read(cell, schema, function)
                .store(initialized, function);
            if self.in_static_property_loop() {
                schema.struct_type::<BindingCell>().read_value_fast(
                    cell,
                    value,
                    schema,
                    self.runtime_helper_base,
                    function,
                );
            } else {
                schema.struct_type::<BindingCell>().read_value(
                    cell,
                    value,
                    schema,
                    self.runtime_helper_base,
                    function,
                );
            }
            return initialized;
        }
        let source = schema
            .reserve_gc_local::<BindingCell, Nullable>(function)
            .initialize(cell.load(schema, function).nullable(), function);
        let target = schema
            .reserve_gc_local::<BindingCell, Nullable>(function)
            .initialize(
                schema
                    .struct_type::<BindingCell>()
                    .field(BindingCellSchema::TARGET)
                    .read(cell, schema, function)
                    .reference(),
                function,
            );
        target.load(schema, function);
        function.instruction(&Instruction::RefIsNull);
        function.instruction(&Instruction::I32Eqz);
        self.open_frame(ControlFrameKind::If, function);
        source.replace(target.load(schema, function), function);
        self.pop_control(ControlFrameKind::If);
        function.instruction(&Instruction::End);
        let initialized = schema.reserve_i32_local(function);
        schema
            .struct_type::<BindingCell>()
            .field(BindingCellSchema::INITIALIZED)
            .read(&source, schema, function)
            .store(initialized, function);
        if self.in_static_property_loop() {
            schema.struct_type::<BindingCell>().read_value_fast(
                &source,
                value,
                schema,
                self.runtime_helper_base,
                function,
            );
        } else {
            schema.struct_type::<BindingCell>().read_value(
                &source,
                value,
                schema,
                self.runtime_helper_base,
                function,
            );
        }
        target.clear(function);
        source.clear(function);
        initialized
    }

    /// The value half of `emit_read_environment_cell` for a cell whose
    /// initialized flag is proven set: it follows the same import TARGET.
    fn emit_read_environment_cell_value(
        &mut self,
        cell: &GcLocal<BindingCell>,
        value: &ValueLocals,
        function: &mut Function,
    ) {
        let schema = self.runtime_schema();
        if !self.cells_may_be_linked() {
            if self.in_static_property_loop() {
                schema.struct_type::<BindingCell>().read_value_fast(
                    cell,
                    value,
                    schema,
                    self.runtime_helper_base,
                    function,
                );
            } else {
                schema.struct_type::<BindingCell>().read_value(
                    cell,
                    value,
                    schema,
                    self.runtime_helper_base,
                    function,
                );
            }
            return;
        }
        let source = schema
            .reserve_gc_local::<BindingCell, Nullable>(function)
            .initialize(cell.load(schema, function).nullable(), function);
        let target = schema
            .reserve_gc_local::<BindingCell, Nullable>(function)
            .initialize(
                schema
                    .struct_type::<BindingCell>()
                    .field(BindingCellSchema::TARGET)
                    .read(cell, schema, function)
                    .reference(),
                function,
            );
        target.load(schema, function);
        function.instruction(&Instruction::RefIsNull);
        function.instruction(&Instruction::I32Eqz);
        self.open_frame(ControlFrameKind::If, function);
        source.replace(target.load(schema, function), function);
        self.pop_control(ControlFrameKind::If);
        function.instruction(&Instruction::End);
        if self.in_static_property_loop() {
            schema.struct_type::<BindingCell>().read_value_fast(
                &source,
                value,
                schema,
                self.runtime_helper_base,
                function,
            );
        } else {
            schema.struct_type::<BindingCell>().read_value(
                &source,
                value,
                schema,
                self.runtime_helper_base,
                function,
            );
        }
        target.clear(function);
        source.clear(function);
    }

    pub(crate) fn emit_read_environment_cell_packed_eq(
        &mut self,
        cell: &GcLocal<BindingCell>,
        dest: &EqRefLocal,
        function: &mut Function,
    ) -> I32Local {
        let schema = self.runtime_schema();
        if !self.cells_may_be_linked() {
            let initialized = schema.reserve_i32_local(function);
            schema
                .struct_type::<BindingCell>()
                .field(BindingCellSchema::INITIALIZED)
                .read(cell, schema, function)
                .store(initialized, function);
            schema
                .struct_type::<BindingCell>()
                .emit_read_binding_cell_packed_eq(cell, dest, schema, function);
            return initialized;
        }
        let source = schema
            .reserve_gc_local::<BindingCell, Nullable>(function)
            .initialize(cell.load(schema, function).nullable(), function);
        let target = schema
            .reserve_gc_local::<BindingCell, Nullable>(function)
            .initialize(
                schema
                    .struct_type::<BindingCell>()
                    .field(BindingCellSchema::TARGET)
                    .read(cell, schema, function)
                    .reference(),
                function,
            );
        target.load(schema, function);
        function.instruction(&Instruction::RefIsNull);
        function.instruction(&Instruction::I32Eqz);
        self.open_frame(ControlFrameKind::If, function);
        source.replace(target.load(schema, function), function);
        self.pop_control(ControlFrameKind::If);
        function.instruction(&Instruction::End);
        let initialized = schema.reserve_i32_local(function);
        schema
            .struct_type::<BindingCell>()
            .field(BindingCellSchema::INITIALIZED)
            .read(&source, schema, function)
            .store(initialized, function);
        schema
            .struct_type::<BindingCell>()
            .emit_read_binding_cell_packed_eq(&source, dest, schema, function);
        target.clear(function);
        source.clear(function);
        initialized
    }

    fn emit_read_environment_cell_packed_eq_value(
        &mut self,
        cell: &GcLocal<BindingCell>,
        dest: &EqRefLocal,
        function: &mut Function,
    ) {
        let schema = self.runtime_schema();
        if !self.cells_may_be_linked() {
            schema
                .struct_type::<BindingCell>()
                .emit_read_binding_cell_packed_eq(cell, dest, schema, function);
            return;
        }
        let source = schema
            .reserve_gc_local::<BindingCell, Nullable>(function)
            .initialize(cell.load(schema, function).nullable(), function);
        let target = schema
            .reserve_gc_local::<BindingCell, Nullable>(function)
            .initialize(
                schema
                    .struct_type::<BindingCell>()
                    .field(BindingCellSchema::TARGET)
                    .read(cell, schema, function)
                    .reference(),
                function,
            );
        target.load(schema, function);
        function.instruction(&Instruction::RefIsNull);
        function.instruction(&Instruction::I32Eqz);
        self.open_frame(ControlFrameKind::If, function);
        source.replace(target.load(schema, function), function);
        self.pop_control(ControlFrameKind::If);
        function.instruction(&Instruction::End);
        schema
            .struct_type::<BindingCell>()
            .emit_read_binding_cell_packed_eq(&source, dest, schema, function);
        target.clear(function);
        source.clear(function);
    }

    pub(crate) fn is_resumable_function(&self) -> bool {
        self.current_function_meta().is_some_and(|meta| {
            matches!(
                meta.protocol().execution_kind(),
                scriptw_ir::FunctionExecutionKind::Generator
                    | scriptw_ir::FunctionExecutionKind::Async
                    | scriptw_ir::FunctionExecutionKind::AsyncGenerator
            )
        })
    }

    pub(crate) fn definite_init_recording_enabled(&self) -> bool {
        self.root_cell_tables.definite_init.untracked_if_depth == 0 && !self.is_resumable_function()
    }

    pub(crate) fn is_unchecked_lexical_storage(&self, storage: BindingStorage) -> bool {
        matches!(
            storage,
            BindingStorage::Local(id) if self.local_binding(id).is_unchecked_lexical()
        )
    }

    fn definite_env_slot_key(&self, slot: u32, hops: u32) -> DefiniteEnvSlotKey {
        if let Some(hops_above_root) = hops.checked_sub(self.environment_depth) {
            if hops_above_root == 0 {
                DefiniteEnvSlotKey::LocalEnv { depth: 0, slot }
            } else {
                DefiniteEnvSlotKey::OuterEnv {
                    hops_above_root,
                    slot,
                }
            }
        } else {
            DefiniteEnvSlotKey::LocalEnv {
                depth: self.environment_depth - hops,
                slot,
            }
        }
    }

    pub(crate) fn is_local_definitely_initialized(&self, id: crate::emit::LocalBindingId) -> bool {
        !self.is_resumable_function()
            && self
                .root_cell_tables
                .definite_init
                .current
                .contains_local(id)
    }

    pub(crate) fn is_env_slot_definitely_initialized(&self, slot: u32, hops: u32) -> bool {
        if self.is_resumable_function() {
            return false;
        }
        let key = self.definite_env_slot_key(slot, hops);
        self.root_cell_tables
            .definite_init
            .current
            .contains_env_slot(key)
    }

    pub(crate) fn mark_local_definitely_initialized(&mut self, id: crate::emit::LocalBindingId) {
        if self.definite_init_recording_enabled() {
            self.root_cell_tables.definite_init.current.insert_local(id);
        }
    }

    pub(crate) fn mark_env_slot_definitely_initialized(&mut self, slot: u32, hops: u32) {
        if self.definite_init_recording_enabled() {
            let key = self.definite_env_slot_key(slot, hops);
            self.root_cell_tables
                .definite_init
                .current
                .insert_env_slot(key);
        }
    }

    pub(crate) fn clear_definitely_initialized_local(&mut self, id: crate::emit::LocalBindingId) {
        let tracker = &mut self.root_cell_tables.definite_init;
        tracker.current.remove_local(id);
        for frame in &mut tracker.frames {
            frame.pre_state.remove_local(id);
            if let Some(then_exit) = &mut frame.then_exit_state {
                then_exit.remove_local(id);
            }
        }
    }

    pub(crate) fn clear_definitely_initialized_env_slot(&mut self, slot: u32, hops: u32) {
        let key = self.definite_env_slot_key(slot, hops);
        let tracker = &mut self.root_cell_tables.definite_init;
        tracker.current.remove_env_slot(key);
        for frame in &mut tracker.frames {
            frame.pre_state.remove_env_slot(key);
            if let Some(then_exit) = &mut frame.then_exit_state {
                then_exit.remove_env_slot(key);
            }
        }
    }

    pub(crate) fn push_definite_init_frame(&mut self, untracked_if: bool) {
        let tracker = &mut self.root_cell_tables.definite_init;
        let pre_state = tracker.current.clone();
        if untracked_if {
            tracker.untracked_if_depth += 1;
        }
        tracker.frames.push(FrameInitEntry {
            pre_state,
            untracked_if,
            then_exit_state: None,
        });
    }

    pub(crate) fn pop_definite_init_frame_restore(&mut self) {
        let tracker = &mut self.root_cell_tables.definite_init;
        let entry = tracker
            .frames
            .pop()
            .expect("definite-init frame stack must match control_stack");
        if entry.untracked_if {
            tracker.untracked_if_depth = tracker
                .untracked_if_depth
                .checked_sub(1)
                .expect("untracked_if_depth must not underflow");
        }
        tracker.current = entry.pre_state;
    }

    pub(crate) fn enter_definite_init_tracked_if_else(&mut self) {
        let tracker = &mut self.root_cell_tables.definite_init;
        let entry = tracker
            .frames
            .last_mut()
            .expect("tracked if frame must be open before else");
        debug_assert!(!entry.untracked_if);
        let pre_state = entry.pre_state.clone();
        let then_exit = std::mem::replace(&mut tracker.current, pre_state);
        entry.then_exit_state = Some(then_exit);
    }

    pub(crate) fn pop_definite_init_tracked_if_with_else(
        &mut self,
        then_exits: bool,
        else_exits: bool,
    ) {
        let recording = self.definite_init_recording_enabled();
        let tracker = &mut self.root_cell_tables.definite_init;
        let entry = tracker
            .frames
            .pop()
            .expect("tracked if frame stack must match control_stack");
        debug_assert!(!entry.untracked_if);
        let then_exit = entry
            .then_exit_state
            .expect("tracked else must precede tracked if close");
        let else_exit = std::mem::replace(&mut tracker.current, entry.pre_state);
        if !recording {
            return;
        }
        match (then_exits, else_exits) {
            (false, false) => {
                let mut joined = then_exit;
                joined.intersect_with(&else_exit);
                tracker.current = joined;
            }
            (false, true) => {
                tracker.current = then_exit;
            }
            (true, false) => {
                tracker.current = else_exit;
            }
            (true, true) => {}
        }
    }

    pub(crate) fn snapshot_definite_init(&self) -> DefiniteInitState {
        self.root_cell_tables.definite_init.current.clone()
    }

    pub(crate) fn restore_definite_init(&mut self, state: DefiniteInitState) {
        if self.definite_init_recording_enabled() {
            self.root_cell_tables.definite_init.current = state;
        }
    }

    /// Whether a use of the slot `hops` records above the current environment
    /// must test the cell's initialized flag.
    ///
    /// A slot at or beyond the body's root (`hops >= environment_depth`) names
    /// a root-relative cell: `root_hops == 0` is the body's own activation
    /// record (or, for a body without one, the captured record at hop 0), and
    /// every other root distance is the analyzed captured chain whose
    /// `CapturedBindingIr` records the same slot and hops. Flow-sensitive
    /// definite initialization also proves slots already initialized or checked
    /// along all paths reaching the current program point.
    pub(crate) fn env_slot_initialization(&self, slot: u32, hops: u32) -> EnvSlotInitialization {
        if self.is_env_slot_definitely_initialized(slot, hops) {
            return EnvSlotInitialization::BeforeAnyReference;
        }
        let Some(root_hops) = hops.checked_sub(self.environment_depth) else {
            return EnvSlotInitialization::Checked;
        };
        let own = root_hops == 0 && self.instantiated_activation_slots.0.contains(&slot);
        let captured = self.captured_bindings.iter().any(|binding| {
            binding.slot == slot
                && self.captured_binding_hops(binding) == root_hops
                && binding.name != DIRECT_EVAL_EXECUTION_CONTEXT_NAME
                && binding.name != LEXICAL_ARGUMENTS_NAME
                && binding.initialization
                    == scriptw_ir::CapturedBindingInitializationIr::BeforeAnyReference
        });
        if own || captured {
            EnvSlotInitialization::BeforeAnyReference
        } else {
            EnvSlotInitialization::Checked
        }
    }

    /// FunctionDeclarationInstantiation (10.2.11 step 27) has just initialized
    /// this hoisted `var`'s own activation cell, before any body statement is
    /// compiled. `arguments` keeps its check.
    pub(crate) fn record_instantiated_var(&mut self, name: &str, storage: BindingStorage) {
        if name != "arguments" {
            self.record_instantiated_activation_slot(storage);
        }
    }

    /// Only an own activation cell (`hops == environment_depth`) is recorded.
    fn record_instantiated_activation_slot(&mut self, storage: BindingStorage) {
        if let BindingStorage::EnvSlot { slot, hops } = storage {
            if hops == self.environment_depth {
                self.instantiated_activation_slots.0.insert(slot);
            }
        }
    }

    pub(crate) fn emit_write_environment_cell(
        &mut self,
        cell: &GcLocal<BindingCell>,
        value: &ValueLocals,
        function: &mut Function,
    ) {
        let schema = self.runtime_schema();
        schema.struct_type::<BindingCell>().write_value(
            cell,
            value,
            schema,
            self.runtime_helper_base,
            function,
        );
    }

    pub(crate) fn emit_write_environment_cell_packed_eq(
        &mut self,
        cell: &GcLocal<BindingCell>,
        value: &EqRefLocal,
        function: &mut Function,
    ) {
        let schema = self.runtime_schema();
        schema
            .struct_type::<BindingCell>()
            .emit_write_binding_cell_packed_eq(cell, value, schema, function);
    }

    pub(crate) fn emit_allocate_environment_cells(
        &mut self,
        bindings: &[OwnedEnvBindingIr],
        function: &mut Function,
    ) -> GcLocal<BindingCellTable> {
        let schema = self.runtime_schema();
        let packed_undefined = schema.reserve_eqref_local(function);
        let _ = schema.packed_undefined(function);
        packed_undefined.store(function);
        let mut cells = Vec::with_capacity(bindings.len());
        for slot in 0..bindings.len() {
            let binding = bindings
                .iter()
                .find(|binding| binding.slot as usize == slot)
                .expect("planned environment slots must be contiguous");
            let (mutable, immutable_strict) = match binding.mutability {
                scriptw_ir::EnvironmentBindingMutabilityIr::Mutable => (true, true),
                scriptw_ir::EnvironmentBindingMutabilityIr::Immutable { strict } => (false, strict),
            };
            cells.push(self.emit_allocate_environment_cell_with_packed(
                &packed_undefined,
                false,
                mutable,
                immutable_strict,
                function,
            ));
        }
        let array = schema
            .reserve_gc_local::<BindingCellTable, NonNullable>(function)
            .initialize(
                schema.array_type::<BindingCellTable>().fixed(
                    cells.iter().map(|cell| GcOperand::reference(cell, schema)),
                    function,
                ),
                function,
            );
        for cell in cells.into_iter().rev() {
            cell.clear(function);
        }
        packed_undefined.release(function);
        array
    }

    fn emit_environment_record(
        &mut self,
        parent: &GcLocal<Environment, Nullable>,
        cells: &GcLocal<BindingCellTable>,
        named_bindings: &GcLocal<NamedBindingTable, Nullable>,
        object: &GcLocal<ObjectEnvironment, Nullable>,
        kind: named_environment::NamedEnvironmentKind,
        function: &mut Function,
    ) -> GcLocal<Environment> {
        let schema = self.runtime_schema();
        let defining_realm = schema
            .reserve_gc_local::<RealmRecord, Nullable>(function)
            .initialize_null(schema, function);
        let parent_absent = self.open_frame(ControlFrameKind::Block, function);
        let parent_reference = parent
            .load(schema, function)
            .non_null_or_branch(self.local_branch_label(parent_absent), function);
        defining_realm.replace(
            schema
                .struct_type::<Environment>()
                .field(EnvironmentSchema::DEFINING_REALM)
                .read_top(parent_reference, function)
                .reference(),
            function,
        );
        self.pop_control(ControlFrameKind::Block);
        function.instruction(&Instruction::End);
        let declarative = schema
            .reserve_gc_local::<DeclarativeEnvironment, NonNullable>(function)
            .initialize(
                schema
                    .struct_type::<DeclarativeEnvironment>()
                    .construct((GcOperand::reference(cells, schema),), function),
                function,
            );
        let environment = schema
            .reserve_gc_local::<Environment, NonNullable>(function)
            .initialize(
                schema.struct_type::<Environment>().construct(
                    (
                        GcOperand::reference(&defining_realm, schema),
                        GcOperand::reference(named_bindings, schema),
                        GcOperand::i32(kind.code() as i32),
                        GcOperand::reference(parent, schema),
                        GcOperand::null(schema),
                        GcOperand::nullable_reference(&declarative, schema),
                        GcOperand::reference(object, schema),
                        GcOperand::null(schema),
                        GcOperand::null(schema),
                    ),
                    function,
                ),
                function,
            );
        declarative.clear(function);
        defining_realm.clear(function);
        environment
    }

    pub(crate) fn emit_allocate_environment_cell(
        &mut self,
        initial_value: &ValueLocals,
        initialized: bool,
        mutable: bool,
        immutable_strict: bool,
        function: &mut Function,
    ) -> GcLocal<BindingCell> {
        let schema = self.runtime_schema();
        let packed = schema.reserve_eqref_local(function);
        self.emit_pack_value_to_eqref(initial_value, &packed, function);
        let cell = self.emit_allocate_environment_cell_with_packed(
            &packed,
            initialized,
            mutable,
            immutable_strict,
            function,
        );
        packed.release(function);
        cell
    }

    pub(crate) fn emit_allocate_environment_cell_with_packed(
        &mut self,
        packed_value: &EqRefLocal,
        initialized: bool,
        mutable: bool,
        immutable_strict: bool,
        function: &mut Function,
    ) -> GcLocal<BindingCell> {
        let schema = self.runtime_schema();
        schema
            .reserve_gc_local::<BindingCell, NonNullable>(function)
            .initialize(
                schema.struct_type::<BindingCell>().construct(
                    (
                        GcOperand::eq_reference(packed_value),
                        GcOperand::boolean(initialized),
                        GcOperand::boolean(mutable),
                        GcOperand::boolean(immutable_strict),
                        GcOperand::i64(0),
                        GcOperand::null(schema),
                        GcOperand::null(schema),
                        GcOperand::null(schema),
                        GcOperand::null(schema),
                        GcOperand::null(schema),
                        GcOperand::null(schema),
                        GcOperand::null(schema),
                        GcOperand::null(schema),
                    ),
                    function,
                ),
                function,
            )
    }

    pub(crate) fn emit_initialize_environment_cell(
        &mut self,
        cell: &GcLocal<BindingCell>,
        value: &ValueLocals,
        function: &mut Function,
    ) {
        self.emit_write_environment_cell(cell, value, function);
        let schema = self.runtime_schema();
        schema
            .struct_type::<BindingCell>()
            .field(BindingCellSchema::INITIALIZED)
            .write(cell, GcOperand::boolean(true), schema, function);
    }

    pub(crate) fn emit_initialize_environment_cell_packed_eq(
        &mut self,
        cell: &GcLocal<BindingCell>,
        value: &EqRefLocal,
        function: &mut Function,
    ) {
        self.emit_write_environment_cell_packed_eq(cell, value, function);
        let schema = self.runtime_schema();
        schema
            .struct_type::<BindingCell>()
            .field(BindingCellSchema::INITIALIZED)
            .write(cell, GcOperand::boolean(true), schema, function);
    }

    pub(crate) fn read_env_slot_to_locals(
        &mut self,
        slot: u32,
        hops: u32,
        value: &ValueLocals,
        function: &mut Function,
    ) -> I32Local {
        let cell = self.emit_binding_cell_local(slot, hops, function);
        let initialized = self.emit_read_environment_cell(&cell, value, function);
        cell.clear(function);
        initialized
    }

    /// Reads a statically resolved slot for a region that runs no source
    /// code between this read and the uses of `value`. The initialized flag
    /// is returned only where the slot's TDZ obligation is
    /// [`EnvSlotInitialization::Checked`]; the caller decides what an
    /// uninitialized cell means (no ReferenceError is raised here).
    pub(crate) fn read_env_slot_snapshot(
        &mut self,
        slot: u32,
        hops: u32,
        value: &ValueLocals,
        function: &mut Function,
    ) -> Option<I32Local> {
        match self.env_slot_initialization(slot, hops) {
            EnvSlotInitialization::Checked => {
                Some(self.read_env_slot_to_locals(slot, hops, value, function))
            }
            EnvSlotInitialization::BeforeAnyReference => {
                let cell = self.emit_binding_cell_local(slot, hops, function);
                self.emit_read_environment_cell_value(&cell, value, function);
                cell.clear(function);
                None
            }
        }
    }

    pub(crate) fn write_env_slot_from_locals(
        &mut self,
        slot: u32,
        hops: u32,
        value: &ValueLocals,
        function: &mut Function,
    ) {
        let cell = self.emit_binding_cell_local(slot, hops, function);
        self.emit_initialize_environment_cell(&cell, value, function);
        cell.clear(function);
        self.mark_env_slot_definitely_initialized(slot, hops);
    }

    pub(crate) fn write_env_slot_from_packed_eq(
        &mut self,
        slot: u32,
        hops: u32,
        value: &EqRefLocal,
        function: &mut Function,
    ) {
        let cell = self.emit_binding_cell_local(slot, hops, function);
        self.emit_initialize_environment_cell_packed_eq(&cell, value, function);
        cell.clear(function);
        self.mark_env_slot_definitely_initialized(slot, hops);
    }

    pub(crate) fn binding_storage_prefers_packed(&self, storage: BindingStorage) -> bool {
        match storage {
            BindingStorage::Local(id) => self.local_binding(id).is_packed(),
            BindingStorage::EnvSlot { .. } => self.uses_heap,
        }
    }

    /// FunctionDeclarationInstantiation reuses the initialized arguments value
    /// for a source `var arguments`; other newly created var cells start empty.
    pub(crate) fn initialize_function_var_binding(
        &mut self,
        name: &str,
        storage: BindingStorage,
        function: &mut Function,
    ) -> Result<(), EmitError> {
        if name == "arguments" && self.function_arguments_protocol.present().is_some() {
            let arguments = self
                .lookup_binding(LEXICAL_ARGUMENTS_NAME)
                .expect("bound arguments protocol owns its initialized binding");
            let schema = self.runtime_schema();
            if self.binding_storage_prefers_packed(arguments)
                && self.binding_storage_prefers_packed(storage)
            {
                let eq = schema.reserve_eqref_local(function);
                self.read_binding_to_packed_eq(arguments, &eq, function)?;
                self.write_binding_from_packed_eq(storage, &eq, function);
                eq.release(function);
            } else {
                let value = schema.reserve_value_local(function);
                self.read_binding_to_locals(arguments, &value, function)?;
                self.write_binding_from_locals(storage, &value, function);
                value.clear(function);
            }
        } else {
            self.initialize_binding_undefined(storage, function);
        }
        Ok(())
    }

    pub(crate) fn initialize_binding_undefined(
        &mut self,
        storage: BindingStorage,
        function: &mut Function,
    ) {
        match storage {
            BindingStorage::Local(id) => {
                self.emit_set_local_binding_undefined(id, function);
                self.local_binding(id).mark_initialized(function);
                self.mark_local_definitely_initialized(id);
            }
            BindingStorage::EnvSlot { slot, hops } => {
                let schema = self.runtime_schema();
                let packed = schema.reserve_eqref_local(function);
                packed.set_undefined(schema, function);
                self.write_env_slot_from_packed_eq(slot, hops, &packed, function);
                packed.release(function);
            }
        }
    }

    pub(crate) fn initialize_binding_uninitialized(
        &mut self,
        storage: BindingStorage,
        function: &mut Function,
    ) {
        let schema = self.runtime_schema();
        match storage {
            BindingStorage::Local(id) => {
                self.clear_definitely_initialized_local(id);
                self.emit_set_local_binding_undefined(id, function);
                function.instruction(&Instruction::I32Const(0));
                self.local_binding(id)
                    .initialization_check()
                    .expect("only checked lexical storage can be uninitialized")
                    .store(function);
            }
            BindingStorage::EnvSlot { slot, hops } => {
                self.clear_definitely_initialized_env_slot(slot, hops);
                let cell = self.emit_binding_cell_local(slot, hops, function);
                let packed = schema.reserve_eqref_local(function);
                packed.set_undefined(schema, function);
                self.emit_write_environment_cell_packed_eq(&cell, &packed, function);
                schema
                    .struct_type::<BindingCell>()
                    .field(BindingCellSchema::INITIALIZED)
                    .write(&cell, GcOperand::boolean(false), schema, function);
                packed.release(function);
                cell.clear(function);
            }
        }
    }

    pub(crate) fn write_binding_from_locals(
        &mut self,
        storage: BindingStorage,
        value: &ValueLocals,
        function: &mut Function,
    ) {
        match storage {
            BindingStorage::Local(id) => {
                self.emit_write_local_binding_from_value(id, value, function);
                self.local_binding(id).mark_initialized(function);
                self.mark_local_definitely_initialized(id);
            }
            BindingStorage::EnvSlot { slot, hops } => {
                self.write_env_slot_from_locals(slot, hops, value, function);
            }
        }
    }

    pub(crate) fn write_binding_from_packed_eq(
        &mut self,
        storage: BindingStorage,
        source: &EqRefLocal,
        function: &mut Function,
    ) {
        match storage {
            BindingStorage::Local(id) => {
                self.emit_write_local_binding_from_packed_eq(id, source, function);
                self.local_binding(id).mark_initialized(function);
                self.mark_local_definitely_initialized(id);
            }
            BindingStorage::EnvSlot { slot, hops } => {
                self.write_env_slot_from_packed_eq(slot, hops, source, function);
            }
        }
    }

    /// Whether the statically resolved cell at `(slot, hops)` is guaranteed to
    /// have `BindingCell.MUTABLE == true` at run time.
    ///
    /// `BindingCell.MUTABLE` is an immutable GC field populated solely from
    /// `OwnedEnvBindingIr.mutability` (`Mutable` iff the binding's analyzed
    /// `BindingMode` is not `Const`; `const`, `using`, `await using`, module
    /// imports, class-body self-names and named function expression self-names
    /// all carry `BindingMode::Const` / `Immutable`). Returns `false`
    /// conservatively whenever mutability is not statically proved.
    pub(crate) fn env_slot_is_statically_mutable(&self, slot: u32, hops: u32) -> bool {
        let Some(root_hops) = hops.checked_sub(self.environment_depth) else {
            let stack = &self.root_cell_tables.lexical_mutable_slots;
            return stack.len() == self.environment_depth as usize
                && stack[(self.environment_depth - 1 - hops) as usize].contains(&slot);
        };
        if root_hops == 0 && !self.owned_env_bindings.is_empty() {
            return self.owned_env_bindings.iter().any(|binding| {
                binding.slot == slot
                    && binding.mutability == scriptw_ir::EnvironmentBindingMutabilityIr::Mutable
            });
        }
        let mut matched = false;
        for binding in self.captured_bindings {
            if binding.slot == slot
                && self.captured_binding_hops(binding) == root_hops
                && binding.name != DIRECT_EVAL_EXECUTION_CONTEXT_NAME
                && binding.name != LEXICAL_ARGUMENTS_NAME
            {
                if binding.mode == BindingMode::Const {
                    return false;
                }
                matched = true;
            }
        }
        matched
    }

    /// Reads an already-resolved environment `cell` with its TDZ obligation,
    /// leaving the value in `value` and throwing ReferenceError if
    /// uninitialized. Follows import `TARGET` when cells may be linked.
    pub(crate) fn read_resolved_env_cell_to_locals(
        &mut self,
        cell: &GcLocal<BindingCell>,
        slot: u32,
        hops: u32,
        value: &ValueLocals,
        function: &mut Function,
    ) -> Result<(), EmitError> {
        match self.env_slot_initialization(slot, hops) {
            EnvSlotInitialization::BeforeAnyReference => {
                self.emit_read_environment_cell_value(cell, value, function);
            }
            EnvSlotInitialization::Checked => {
                let schema = self.runtime_schema();
                let initialized = self.emit_read_environment_cell(cell, value, function);
                initialized.load(function);
                schema.release_i32_local(initialized, function);
                function.instruction(&Instruction::I32Eqz);
                self.open_frame(ControlFrameKind::If, function);
                self.emit_lexical_binding_uninitialized(function)?;
                self.emit_propagate_current_throw(function);
                self.pop_control(ControlFrameKind::If);
                function.instruction(&Instruction::End);
                // Normal fallthrough proves BindingCell.INITIALIZED (following
                // any import TARGET) is true, and it is a monotonic latch.
                self.mark_env_slot_definitely_initialized(slot, hops);
            }
        }
        Ok(())
    }

    /// Writes an already-resolved environment `cell` with SetMutableBinding
    /// TDZ and immutability checks on the own cell (never following import
    /// `TARGET`). Callers that already read `cell` in the same operation
    /// (`i++`, `sum += x`) pass `already_initialized = true` to skip the
    /// redundant second TDZ test.
    pub(crate) fn write_resolved_env_cell_checked(
        &mut self,
        cell: &GcLocal<BindingCell>,
        slot: u32,
        hops: u32,
        already_initialized: bool,
        value: &ValueLocals,
        function: &mut Function,
    ) -> Result<(), EmitError> {
        let schema = self.runtime_schema();
        if !already_initialized
            && self.env_slot_initialization(slot, hops) == EnvSlotInitialization::Checked
        {
            schema
                .struct_type::<BindingCell>()
                .field(BindingCellSchema::INITIALIZED)
                .read(cell, schema, function);
            function.instruction(&Instruction::I32Eqz);
            self.open_frame(ControlFrameKind::If, function);
            self.emit_lexical_binding_uninitialized(function)?;
            self.emit_propagate_current_throw(function);
            self.pop_control(ControlFrameKind::If);
            function.instruction(&Instruction::End);
            // A linked module import cell checks its own INITIALIZED flag on
            // write rather than TARGET.INITIALIZED; record only cells that
            // cannot be indirect imports.
            if !self.cells_may_be_linked() || hops < self.environment_depth {
                self.mark_env_slot_definitely_initialized(slot, hops);
            }
        }
        if self.env_slot_is_statically_mutable(slot, hops) {
            self.emit_write_environment_cell(cell, value, function);
            return Ok(());
        }
        self.open_frame(ControlFrameKind::Block, function);
        schema
            .struct_type::<BindingCell>()
            .field(BindingCellSchema::MUTABLE)
            .read(cell, schema, function);
        function.instruction(&Instruction::I32Eqz);
        self.open_frame(ControlFrameKind::If, function);
        if !self.is_current_function_strict() {
            schema
                .struct_type::<BindingCell>()
                .field(BindingCellSchema::IMMUTABLE_STRICT)
                .read(cell, schema, function);
            function.instruction(&Instruction::I32Eqz);
            function.instruction(&Instruction::BrIf(1));
        }
        self.emit_lexical_binding_immutable(function)?;
        self.emit_propagate_current_throw(function);
        self.pop_control(ControlFrameKind::If);
        function.instruction(&Instruction::End);
        self.emit_write_environment_cell(cell, value, function);
        self.pop_control(ControlFrameKind::Block);
        function.instruction(&Instruction::End);
        Ok(())
    }

    /// An assignment checks the own cell before any import TARGET read. The
    /// unchecked write remains solely for declaration/head initialization.
    pub(crate) fn write_binding_from_locals_checked(
        &mut self,
        storage: BindingStorage,
        value: &ValueLocals,
        function: &mut Function,
    ) -> Result<(), EmitError> {
        match storage {
            BindingStorage::Local(_) => {
                // Ordinary local TDZ/const and named-self failure/no-op prefixes
                // are already owned by the checked lowering assignment.
                self.write_binding_from_locals(storage, value, function);
            }
            BindingStorage::EnvSlot { slot, hops } => {
                let cell = self.emit_binding_cell_local(slot, hops, function);
                self.write_resolved_env_cell_checked(&cell, slot, hops, false, value, function)?;
                cell.clear(function);
            }
        }
        Ok(())
    }

    pub(crate) fn read_resolved_env_cell_to_packed_eq(
        &mut self,
        cell: &GcLocal<BindingCell>,
        slot: u32,
        hops: u32,
        dest: &EqRefLocal,
        function: &mut Function,
    ) -> Result<(), EmitError> {
        match self.env_slot_initialization(slot, hops) {
            EnvSlotInitialization::BeforeAnyReference => {
                self.emit_read_environment_cell_packed_eq_value(cell, dest, function);
            }
            EnvSlotInitialization::Checked => {
                let schema = self.runtime_schema();
                let initialized = self.emit_read_environment_cell_packed_eq(cell, dest, function);
                initialized.load(function);
                schema.release_i32_local(initialized, function);
                function.instruction(&Instruction::I32Eqz);
                self.open_frame(ControlFrameKind::If, function);
                self.emit_lexical_binding_uninitialized(function)?;
                self.emit_propagate_current_throw(function);
                self.pop_control(ControlFrameKind::If);
                function.instruction(&Instruction::End);
                self.mark_env_slot_definitely_initialized(slot, hops);
            }
        }
        Ok(())
    }

    pub(crate) fn write_resolved_env_cell_packed_eq_checked(
        &mut self,
        cell: &GcLocal<BindingCell>,
        slot: u32,
        hops: u32,
        already_initialized: bool,
        value: &EqRefLocal,
        function: &mut Function,
    ) -> Result<(), EmitError> {
        let schema = self.runtime_schema();
        if !already_initialized
            && self.env_slot_initialization(slot, hops) == EnvSlotInitialization::Checked
        {
            schema
                .struct_type::<BindingCell>()
                .field(BindingCellSchema::INITIALIZED)
                .read(cell, schema, function);
            function.instruction(&Instruction::I32Eqz);
            self.open_frame(ControlFrameKind::If, function);
            self.emit_lexical_binding_uninitialized(function)?;
            self.emit_propagate_current_throw(function);
            self.pop_control(ControlFrameKind::If);
            function.instruction(&Instruction::End);
            if !self.cells_may_be_linked() || hops < self.environment_depth {
                self.mark_env_slot_definitely_initialized(slot, hops);
            }
        }
        if self.env_slot_is_statically_mutable(slot, hops) {
            self.emit_write_environment_cell_packed_eq(cell, value, function);
            return Ok(());
        }
        self.open_frame(ControlFrameKind::Block, function);
        schema
            .struct_type::<BindingCell>()
            .field(BindingCellSchema::MUTABLE)
            .read(cell, schema, function);
        function.instruction(&Instruction::I32Eqz);
        self.open_frame(ControlFrameKind::If, function);
        if !self.is_current_function_strict() {
            schema
                .struct_type::<BindingCell>()
                .field(BindingCellSchema::IMMUTABLE_STRICT)
                .read(cell, schema, function);
            function.instruction(&Instruction::I32Eqz);
            function.instruction(&Instruction::BrIf(1));
        }
        self.emit_lexical_binding_immutable(function)?;
        self.emit_propagate_current_throw(function);
        self.pop_control(ControlFrameKind::If);
        function.instruction(&Instruction::End);
        self.emit_write_environment_cell_packed_eq(cell, value, function);
        self.pop_control(ControlFrameKind::Block);
        function.instruction(&Instruction::End);
        Ok(())
    }

    pub(crate) fn write_binding_from_packed_eq_checked(
        &mut self,
        storage: BindingStorage,
        source: &EqRefLocal,
        function: &mut Function,
    ) -> Result<(), EmitError> {
        match storage {
            BindingStorage::Local(_) => {
                self.write_binding_from_packed_eq(storage, source, function);
            }
            BindingStorage::EnvSlot { slot, hops } => {
                let cell = self.emit_binding_cell_local(slot, hops, function);
                self.write_resolved_env_cell_packed_eq_checked(
                    &cell, slot, hops, false, source, function,
                )?;
                cell.clear(function);
            }
        }
        Ok(())
    }

    pub(crate) fn bind_captured_bindings(&mut self, function: &mut Function) {
        self.reserve_root_cell_tables(function);
        let schema = self.runtime_schema();
        let can_promote_immutable = !self.cells_may_be_linked()
            && !self.has_eval_environment()
            && self.direct_eval_execution_context_local().is_none();
        for binding in self.captured_bindings {
            // The retained direct-eval context is a strong typed Environment
            // edge cached by the entry owner, never a JavaScript binding value.
            if binding.name == DIRECT_EVAL_EXECUTION_CONTEXT_NAME || binding.dead_after_folding {
                continue;
            }
            let hops = self.captured_binding_hops(binding);
            let storage = if binding.name == LEXICAL_ARGUMENTS_NAME {
                let storage = if self.should_pack_local_binding(ValueKind::Dynamic) {
                    self.allocate_packed_local_binding(binding.mode, function)
                } else {
                    self.allocate_local_binding(binding.mode, function)
                };
                if self.binding_storage_prefers_packed(storage) {
                    let packed = schema.reserve_eqref_local(function);
                    let cell = self.emit_binding_cell_local(binding.slot, hops, function);
                    let initialized =
                        self.emit_read_environment_cell_packed_eq(&cell, &packed, function);
                    cell.clear(function);
                    self.write_binding_from_packed_eq(storage, &packed, function);
                    if let BindingStorage::Local(id) = storage {
                        initialized.load(function);
                        self.local_binding(id)
                            .initialization_check()
                            .expect("captured arguments preserve their source initialization state")
                            .store(function);
                        self.clear_definitely_initialized_local(id);
                    }
                    schema.release_i32_local(initialized, function);
                    packed.release(function);
                } else {
                    let value = schema.reserve_value_local(function);
                    let initialized =
                        self.read_env_slot_to_locals(binding.slot, hops, &value, function);
                    self.write_binding_from_locals(storage, &value, function);
                    if let BindingStorage::Local(id) = storage {
                        initialized.load(function);
                        self.local_binding(id)
                            .initialization_check()
                            .expect("captured arguments preserve their source initialization state")
                            .store(function);
                        self.clear_definitely_initialized_local(id);
                    }
                    schema.release_i32_local(initialized, function);
                    value.clear(function);
                }
                storage
            } else if can_promote_immutable
                && binding.immutable_before_use
                && binding.initialization
                    == scriptw_ir::CapturedBindingInitializationIr::BeforeAnyReference
            {
                if self.should_pack_local_binding(ValueKind::Dynamic) {
                    let storage = self.allocate_packed_unchecked_lexical_binding(function);
                    let packed = schema.reserve_eqref_local(function);
                    let cell = self.emit_binding_cell_local(binding.slot, hops, function);
                    self.emit_read_environment_cell_packed_eq_value(&cell, &packed, function);
                    cell.clear(function);
                    self.write_binding_from_packed_eq(storage, &packed, function);
                    packed.release(function);
                    storage
                } else {
                    let storage = self.allocate_unchecked_lexical_binding(function);
                    let value = schema.reserve_value_local(function);
                    let cell = self.emit_binding_cell_local(binding.slot, hops, function);
                    self.emit_read_environment_cell_value(&cell, &value, function);
                    cell.clear(function);
                    self.write_binding_from_locals(storage, &value, function);
                    value.clear(function);
                    storage
                }
            } else {
                BindingStorage::EnvSlot {
                    slot: binding.slot,
                    hops,
                }
            };
            self.binding_scopes
                .last_mut()
                .expect("binding scope stack must exist")
                .insert(binding.name.clone(), storage);
        }
    }

    pub(crate) fn bind_parameters(&mut self, function: &mut Function) -> Result<(), EmitError> {
        let parameter_initializers = self
            .body
            .statements
            .iter()
            .filter_map(|statement| {
                let StatementIr::ParameterInitialization {
                    parameter_index,
                    statements,
                } = statement
                else {
                    return None;
                };
                Some((*parameter_index, statements.clone()))
            })
            .collect::<Vec<_>>();
        let arguments_protocol = self.function_arguments_protocol.take_for_binding()?;
        match arguments_protocol.into_action() {
            crate::arguments_protocol::ArgumentsBindingAction::None => {}
            crate::arguments_protocol::ArgumentsBindingAction::DeferredLegacy(plan) => {
                self.emit_publish_deferred_source_activation_arguments(plan, function);
            }
            crate::arguments_protocol::ArgumentsBindingAction::Present(arguments_protocol) => {
                let arguments_storage =
                    self.allocate_dynamic_binding_storage(LEXICAL_ARGUMENTS_NAME, function);
                self.binding_scopes
                    .last_mut()
                    .expect("binding scope stack must exist")
                    .insert(LEXICAL_ARGUMENTS_NAME.to_string(), arguments_storage);
                if let Some(proof) = self.strict_arguments_projection.clone() {
                    self.initialize_projected_arguments_binding(
                        proof,
                        arguments_storage,
                        arguments_protocol,
                        function,
                    )?;
                } else {
                    self.initialize_arguments_binding(
                        arguments_storage,
                        arguments_protocol,
                        function,
                    )?;
                }
            }
        }

        let packed = self.packed_parameters();
        for (index, param) in self.params.iter().enumerate() {
            let storage =
                if packed.get(index) == Some(&true) && self.owned_env_slot(&param.name).is_none() {
                    self.allocate_packed_local_binding(BindingMode::Let, function)
                } else {
                    self.allocate_dynamic_binding_storage(&param.name, function)
                };
            self.binding_scopes
                .last_mut()
                .expect("binding scope stack must exist")
                .insert(param.name.clone(), storage);
        }

        for (index, param) in self.params.iter().enumerate() {
            let storage = self.lookup_binding(&param.name).ok_or_else(|| {
                EmitError::unsupported(format!(
                    "unsupported in scriptw wasm-aot first slice: missing parameter binding `{}`",
                    param.name
                ))
            })?;
            if param.is_rest {
                self.initialize_rest_parameter(index, storage, function)?;
            } else {
                self.initialize_parameter(index, param, storage, function)?;
            }
            if let Some((_, statements)) = parameter_initializers
                .iter()
                .find(|(parameter_index, _)| *parameter_index == index)
            {
                for statement in statements {
                    self.compile_statement(statement, function)?;
                }
            }
        }
        // The same completed producer initialized every parameter's own
        // activation cell, and nothing makes it uninitialized again. Code the
        // body compiles from here on reads it without a test; default and
        // pattern initializers above were emitted with the check. A closure
        // reaches the cell only through its analyzed capture proof.
        for param in self.params {
            if let Some(storage) = self.lookup_binding(&param.name) {
                self.record_instantiated_activation_slot(storage);
            }
        }
        // Only normal fallthrough reaches the body after every parameter and
        // destructuring/default initializer completed. Local bindings cannot
        // become uninitialized again. Captured cells and resumable entries
        // retain their existing initialization/lifetime protocol.
        if self.current_function_meta().is_some_and(|meta| {
            meta.protocol().execution_kind() == scriptw_ir::FunctionExecutionKind::Ordinary
        }) {
            for param in self.params {
                match self.lookup_binding(&param.name) {
                    Some(BindingStorage::Local(id)) => {
                        self.seal_initialized_parameter_local(
                            InitializedParameterLocal(id),
                            function,
                        );
                    }
                    Some(BindingStorage::EnvSlot { .. }) => {}
                    None => unreachable!("completed parameter retains its binding"),
                }
            }
        }
        Ok(())
    }

    pub(crate) fn allocate_dynamic_binding_storage(
        &mut self,
        name: &str,
        function: &mut Function,
    ) -> BindingStorage {
        self.activation_owned_binding_storage(name)
            .unwrap_or_else(|| {
                if self.should_pack_local_binding(ValueKind::Dynamic) {
                    self.allocate_packed_local_binding(BindingMode::Let, function)
                } else {
                    self.allocate_local_binding(BindingMode::Let, function)
                }
            })
    }

    pub(crate) fn initialize_arguments_binding(
        &mut self,
        storage: BindingStorage,
        protocol: PresentArgumentsObjectProtocol,
        function: &mut Function,
    ) -> Result<(), EmitError> {
        let schema = self.runtime_schema();
        let arguments = schema
            .reserve_gc_local::<ArgumentsObject, NonNullable>(function)
            .initialize(
                self.emit_arguments_object_payload(&protocol, function)?,
                function,
            );
        // Retain the actual object before a parameter or source write can
        // replace the visible `arguments` binding.
        self.emit_publish_source_activation_arguments(&arguments, function);
        if self.binding_storage_prefers_packed(storage) {
            let eq = schema.reserve_eqref_local(function);
            eq.set_reference(&arguments, schema, function);
            arguments.clear(function);
            self.write_binding_from_packed_eq(storage, &eq, function);
            eq.release(function);
        } else {
            let value = schema.reserve_value_local(function);
            value.set_reference(&arguments, schema, function);
            arguments.clear(function);
            self.write_binding_from_locals(storage, &value, function);
            value.clear(function);
        }
        Ok(())
    }

    pub(crate) fn initialize_parameter(
        &mut self,
        index: usize,
        param: &FunctionParamIr,
        storage: BindingStorage,
        function: &mut Function,
    ) -> Result<(), EmitError> {
        let schema = self.runtime_schema();
        if self.uses_heap && self.binding_storage_prefers_packed(storage) {
            let eq = schema.reserve_eqref_local(function);
            self.emit_builtin_arg_to_packed_eq(index, &eq, function);
            if let Some(default_init) = &param.default_init {
                eq.is_undefined(schema, function);
                self.open_frame(ControlFrameKind::If, function);
                self.emit_compile_expr_to_packed_eq(default_init, &eq, function)?;
                self.pop_control(ControlFrameKind::If);
                function.instruction(&Instruction::End);
            }
            self.write_binding_from_packed_eq(storage, &eq, function);
            eq.release(function);
            return Ok(());
        }
        let value = schema.reserve_value_local(function);
        self.read_argument_at_index(index, &value, function);
        if let Some(default_init) = &param.default_init {
            value.tag().load(function);
            function.instruction(&Instruction::I32Const(
                WasmRuntimeValueTag::Undefined as i32,
            ));
            function.instruction(&Instruction::I32Eq);
            self.open_frame(ControlFrameKind::If, function);
            self.compile_expr_to_value(default_init, &value, function)?;
            self.emit_propagate_current_throw_if_needed(function);
            self.pop_control(ControlFrameKind::If);
            function.instruction(&Instruction::End);
        }
        self.write_binding_from_locals(storage, &value, function);
        value.clear(function);
        Ok(())
    }

    pub(crate) fn initialize_rest_parameter(
        &mut self,
        index: usize,
        storage: BindingStorage,
        function: &mut Function,
    ) -> Result<(), EmitError> {
        let schema = self.runtime_schema();
        let array = schema
            .reserve_gc_local::<ArrayObject, NonNullable>(function)
            .initialize(self.emit_rest_array_payload(index, function)?, function);
        if self.binding_storage_prefers_packed(storage) {
            let eq = schema.reserve_eqref_local(function);
            eq.set_reference(&array, schema, function);
            array.clear(function);
            self.write_binding_from_packed_eq(storage, &eq, function);
            eq.release(function);
        } else {
            let value = schema.reserve_value_local(function);
            value.set_reference(&array, schema, function);
            array.clear(function);
            self.write_binding_from_locals(storage, &value, function);
            value.clear(function);
        }
        Ok(())
    }

    pub(crate) fn bind_self_function(&mut self, function: &mut Function) -> Result<(), EmitError> {
        let Some(name) = self.self_binding_name.clone() else {
            return Ok(());
        };
        let storage = if let Some(slot) = self.owned_env_slot(&name) {
            BindingStorage::EnvSlot { slot, hops: 0 }
        } else if !self.is_resumable_function() {
            if self.should_pack_local_binding(ValueKind::Function) {
                self.allocate_packed_unchecked_lexical_binding(function)
            } else {
                self.allocate_unchecked_lexical_binding(function)
            }
        } else {
            self.allocate_local_binding(BindingMode::Const, function)
        };
        self.binding_scopes
            .last_mut()
            .expect("binding scope stack must exist")
            .insert(name, storage);
        let schema = self.runtime_schema();
        if self.binding_storage_prefers_packed(storage) {
            let eq = schema.reserve_eqref_local(function);
            eq.set_reference(
                self.body_entry_locals()
                    .expect("named callable owns an entry")
                    .function_object()
                    .expect("named callable owns a function object"),
                schema,
                function,
            );
            self.write_binding_from_packed_eq(storage, &eq, function);
            eq.release(function);
        } else {
            let value = schema.reserve_value_local(function);
            value.set_reference(
                self.body_entry_locals()
                    .expect("named callable owns an entry")
                    .function_object()
                    .expect("named callable owns a function object"),
                schema,
                function,
            );
            self.write_binding_from_locals(storage, &value, function);
            value.clear(function);
        }
        Ok(())
    }

    pub(crate) fn emit_direct_eval_context_root(
        &self,
        function: &mut Function,
    ) -> Option<GcLocal<DirectEvalExecutionContext>> {
        let context = self.direct_eval_execution_context_local()?;
        let schema = self.runtime_schema();
        Some(
            schema
                .reserve_gc_local::<DirectEvalExecutionContext, NonNullable>(function)
                .initialize(
                    context.load(schema, function).require_non_null(function),
                    function,
                ),
        )
    }

    fn emit_direct_eval_derived_bindings(
        &self,
        context: &GcLocal<DirectEvalExecutionContext>,
        function: &mut Function,
    ) -> GcLocal<DirectEvalDerivedBindings> {
        let schema = self.runtime_schema();
        schema
            .reserve_gc_local::<DirectEvalDerivedBindings, NonNullable>(function)
            .initialize(
                schema
                    .struct_type::<DirectEvalExecutionContext>()
                    .field(DirectEvalExecutionContextSchema::DERIVED_BINDINGS)
                    .read(context, schema, function)
                    .reference()
                    .require_non_null(function),
                function,
            )
    }

    pub(crate) fn compile_this_to_locals(
        &mut self,
        value: &ValueLocals,
        function: &mut Function,
    ) -> Result<(), EmitError> {
        let schema = self.runtime_schema();
        if let Some(context) = self.emit_direct_eval_context_root(function) {
            let derived = schema
                .reserve_gc_local::<DirectEvalDerivedBindings, Nullable>(function)
                .initialize(
                    schema
                        .struct_type::<DirectEvalExecutionContext>()
                        .field(DirectEvalExecutionContextSchema::DERIVED_BINDINGS)
                        .read(&context, schema, function)
                        .reference(),
                    function,
                );
            derived.load(schema, function);
            function.instruction(&Instruction::RefIsNull);
            self.open_frame(ControlFrameKind::If, function);
            let stored = schema
                .reserve_gc_local::<StoredValue, NonNullable>(function)
                .initialize(
                    schema
                        .struct_type::<DirectEvalExecutionContext>()
                        .field(DirectEvalExecutionContextSchema::THIS_SNAPSHOT)
                        .read(&context, schema, function)
                        .reference(),
                    function,
                );
            self.emit_stored_value_to_locals(&stored, value, function);
            stored.clear(function);
            function.instruction(&Instruction::Else);
            let status_cell = schema
                .reserve_gc_local::<BindingCell, NonNullable>(function)
                .initialize(
                    schema
                        .struct_type::<DirectEvalDerivedBindings>()
                        .field(DirectEvalDerivedBindingsSchema::THIS_STATUS_CELL)
                        .read(&derived, schema, function)
                        .reference(),
                    function,
                );
            let status = schema.reserve_value_local(function);
            let initialized = self.emit_read_environment_cell(&status_cell, &status, function);
            schema.release_i32_local(initialized, function);
            status_cell.clear(function);
            self.compile_truthy_tagged_i32(&status, function)?;
            status.clear(function);
            function.instruction(&Instruction::I32Eqz);
            self.open_frame(ControlFrameKind::If, function);
            self.emit_derived_this_reference_error(
                RuntimeErrorMessage::MUST_CALL_SUPER_BEFORE_ACCESSING_THIS,
                value,
                function,
            )?;
            self.pop_control(ControlFrameKind::If);
            function.instruction(&Instruction::End);
            let this_cell = schema
                .reserve_gc_local::<BindingCell, NonNullable>(function)
                .initialize(
                    schema
                        .struct_type::<DirectEvalDerivedBindings>()
                        .field(DirectEvalDerivedBindingsSchema::THIS_CELL)
                        .read(&derived, schema, function)
                        .reference(),
                    function,
                );
            let initialized = self.emit_read_environment_cell(&this_cell, value, function);
            schema.release_i32_local(initialized, function);
            this_cell.clear(function);
            self.pop_control(ControlFrameKind::If);
            function.instruction(&Instruction::End);
            derived.clear(function);
            context.clear(function);
            return Ok(());
        }
        match self.function_flavor {
            FunctionFlavor::Ordinary => {
                if self.lexical_derived_activation.is_some() {
                    return self.emit_get_derived_this_to_locals(value, function);
                }
                let helper_base = self.runtime_helper_base;
                if let Some(entry) = self.body_entry_locals() {
                    entry.copy_this_value_into_value(value, schema, helper_base, function);
                } else if self.is_main() {
                    self.emit_execution_global_object_to_locals(value, function);
                } else {
                    return Err(EmitError::unsupported(
                        "callable this requires its declared entry",
                    ));
                }
            }
            FunctionFlavor::Arrow => {
                if self.lexical_derived_activation.is_some() {
                    self.emit_get_derived_this_to_locals(value, function)?;
                } else if let Some(storage) = self.lookup_binding(LEXICAL_THIS_NAME) {
                    self.read_binding_to_locals(storage, value, function)?;
                } else {
                    self.emit_execution_global_object_to_locals(value, function);
                }
            }
        }
        Ok(())
    }

    pub(crate) fn compile_this_to_packed_eq(
        &mut self,
        dest: &EqRefLocal,
        function: &mut Function,
    ) -> Result<(), EmitError> {
        let schema = self.runtime_schema();
        if self.direct_eval_execution_context_local().is_some()
            || self.lexical_derived_activation.is_some()
        {
            let value = schema.reserve_value_local(function);
            self.compile_this_to_locals(&value, function)?;
            self.emit_pack_value_to_eqref(&value, dest, function);
            value.clear(function);
            return Ok(());
        }
        match self.function_flavor {
            FunctionFlavor::Ordinary => {
                let helper_base = self.runtime_helper_base;
                if let Some(entry) = self.body_entry_locals() {
                    entry.copy_this_value_into_packed_eq(dest, schema, helper_base, function);
                } else if self.is_main() {
                    let value = schema.reserve_value_local(function);
                    self.emit_execution_global_object_to_locals(&value, function);
                    dest.copy_from(value.reference(), function);
                    value.clear(function);
                } else {
                    return Err(EmitError::unsupported(
                        "callable this requires its declared entry",
                    ));
                }
            }
            FunctionFlavor::Arrow => {
                if let Some(storage) = self.lookup_binding(LEXICAL_THIS_NAME) {
                    self.read_binding_to_packed_eq(storage, dest, function)?;
                } else {
                    let value = schema.reserve_value_local(function);
                    self.emit_execution_global_object_to_locals(&value, function);
                    dest.copy_from(value.reference(), function);
                    value.clear(function);
                }
            }
        }
        Ok(())
    }

    pub(crate) fn compile_new_target_to_locals(
        &mut self,
        value: &ValueLocals,
        function: &mut Function,
    ) -> Result<(), EmitError> {
        let schema = self.runtime_schema();
        if let Some(context) = self.emit_direct_eval_context_root(function) {
            let stored = schema
                .reserve_gc_local::<StoredValue, NonNullable>(function)
                .initialize(
                    schema
                        .struct_type::<DirectEvalExecutionContext>()
                        .field(DirectEvalExecutionContextSchema::NEW_TARGET_SNAPSHOT)
                        .read(&context, schema, function)
                        .reference(),
                    function,
                );
            self.emit_stored_value_to_locals(&stored, value, function);
            stored.clear(function);
            context.clear(function);
            return Ok(());
        }
        if self.function_flavor == FunctionFlavor::Arrow {
            if let Some(storage) = self.lookup_binding(LEXICAL_NEW_TARGET_NAME) {
                self.read_binding_to_locals(storage, value, function)?;
                return Ok(());
            }
        }
        let helper_base = self.runtime_helper_base;
        if let Some(entry) = self.body_entry_locals() {
            if entry.resume_activation().is_some() {
                value.set_undefined(function);
            } else {
                entry.copy_new_target_into_value(value, schema, helper_base, function);
            }
        } else {
            value.set_undefined(function);
        }
        Ok(())
    }

    pub(crate) fn compile_new_target_to_packed_eq(
        &mut self,
        dest: &EqRefLocal,
        function: &mut Function,
    ) -> Result<(), EmitError> {
        let schema = self.runtime_schema();
        if self.direct_eval_execution_context_local().is_some() {
            let value = schema.reserve_value_local(function);
            self.compile_new_target_to_locals(&value, function)?;
            self.emit_pack_value_to_eqref(&value, dest, function);
            value.clear(function);
            return Ok(());
        }
        if self.function_flavor == FunctionFlavor::Arrow {
            if let Some(storage) = self.lookup_binding(LEXICAL_NEW_TARGET_NAME) {
                self.read_binding_to_packed_eq(storage, dest, function)?;
                return Ok(());
            }
        }
        let helper_base = self.runtime_helper_base;
        if let Some(entry) = self.body_entry_locals() {
            if entry.resume_activation().is_some() {
                dest.set_undefined(schema, function);
            } else {
                entry.copy_new_target_into_packed_eq(dest, schema, helper_base, function);
            }
        } else {
            dest.set_undefined(schema, function);
        }
        Ok(())
    }

    pub(crate) fn is_current_function_strict(&self) -> bool {
        self.strict
    }

    pub(crate) fn read_argument_at_index(
        &mut self,
        index: usize,
        value: &ValueLocals,
        function: &mut Function,
    ) {
        self.emit_builtin_arg_to_value(index, value, function);
    }

    pub(crate) fn read_binding_to_locals(
        &mut self,
        storage: BindingStorage,
        value: &ValueLocals,
        function: &mut Function,
    ) -> Result<(), EmitError> {
        match storage {
            BindingStorage::Local(id) => {
                self.check_local_binding_initialized(id, function)?;
                self.emit_read_local_binding_into_value(id, value, function);
            }
            BindingStorage::EnvSlot { slot, hops } => {
                let cell = self.emit_binding_cell_local(slot, hops, function);
                self.read_resolved_env_cell_to_locals(&cell, slot, hops, value, function)?;
                cell.clear(function);
            }
        }
        Ok(())
    }

    pub(crate) fn read_binding_to_packed_eq(
        &mut self,
        storage: BindingStorage,
        dest: &EqRefLocal,
        function: &mut Function,
    ) -> Result<(), EmitError> {
        match storage {
            BindingStorage::Local(id) => {
                self.check_local_binding_initialized(id, function)?;
                self.emit_read_local_binding_into_packed_eq(id, dest, function);
            }
            BindingStorage::EnvSlot { slot, hops } => {
                let cell = self.emit_binding_cell_local(slot, hops, function);
                self.read_resolved_env_cell_to_packed_eq(&cell, slot, hops, dest, function)?;
                cell.clear(function);
            }
        }
        Ok(())
    }

    /// Both tagged reads and proven scalar reads share the same live lexical
    /// initialization check. The error value exists only on the abrupt edge.
    pub(crate) fn check_local_binding_initialized(
        &mut self,
        id: crate::emit::LocalBindingId,
        function: &mut Function,
    ) -> Result<(), EmitError> {
        if self.is_local_definitely_initialized(id) {
            return Ok(());
        }
        if let Some(initialized) = self.local_binding(id).initialization_check() {
            initialized.load(function);
            function.instruction(&Instruction::I32Eqz);
            self.open_frame(ControlFrameKind::If, function);
            self.emit_lexical_binding_uninitialized(function)?;
            self.emit_propagate_current_throw(function);
            self.pop_control(ControlFrameKind::If);
            function.instruction(&Instruction::End);
            self.mark_local_definitely_initialized(id);
        }
        Ok(())
    }

    pub(crate) fn allocate_unchecked_binding(
        &mut self,
        name: String,
        mode: BindingMode,
        kind: ValueKind,
        function: &mut Function,
    ) -> BindingStorage {
        let storage = match mode {
            BindingMode::Let | BindingMode::Const if self.owned_env_slot(&name).is_some() => self
                .activation_owned_binding_storage(&name)
                .expect("owned env slot must exist"),
            BindingMode::Let | BindingMode::Const => {
                if self.should_pack_local_binding(kind) {
                    self.allocate_packed_unchecked_lexical_binding(function)
                } else {
                    self.allocate_unchecked_lexical_binding(function)
                }
            }
            BindingMode::Var => panic!("var bindings are hoisted"),
        };
        self.binding_scopes
            .last_mut()
            .expect("binding scope stack must exist")
            .insert(name, storage);
        storage
    }

    pub(crate) fn allocate_binding(
        &mut self,
        name: String,
        mode: BindingMode,
        kind: ValueKind,
        function: &mut Function,
    ) -> BindingStorage {
        let storage = match mode {
            BindingMode::Let | BindingMode::Const if self.owned_env_slot(&name).is_some() => self
                .activation_owned_binding_storage(&name)
                .expect("owned env slot must exist"),
            BindingMode::Let | BindingMode::Const => {
                if self.should_pack_local_binding(kind) {
                    self.allocate_packed_local_binding(mode, function)
                } else {
                    self.allocate_local_binding(mode, function)
                }
            }
            BindingMode::Var => panic!("var bindings are hoisted"),
        };
        self.binding_scopes
            .last_mut()
            .expect("binding scope stack must exist")
            .insert(name, storage);
        storage
    }

    pub(crate) fn lookup_binding(&self, name: &str) -> Option<BindingStorage> {
        self.binding_scopes
            .iter()
            .rev()
            .find_map(|scope| scope.get(name).copied())
    }

    /// Resolve the active identity before classifying its storage. Ordinary
    /// function locals may shadow a declared Script-global name. Only the
    /// exact owner-scope mirror also published by mirror_binding_to_global_object
    /// must retain its observable global write path.
    pub(crate) fn private_local_binding(&self, name: &str) -> Option<crate::emit::LocalBindingId> {
        if name == LEXICAL_THIS_NAME {
            return None;
        }
        let BindingStorage::Local(id) = self.lookup_binding(name)? else {
            return None;
        };
        if self.has_global_script_bindings()
            && self.is_script_global_binding(name)
            && self.lookup_owner_binding(name) == Some(BindingStorage::Local(id))
        {
            return None;
        }
        Some(id)
    }

    pub(crate) fn lookup_current_scope_binding(&self, name: &str) -> Option<BindingStorage> {
        self.binding_scopes
            .last()
            .and_then(|scope| scope.get(name).copied())
    }

    pub(crate) fn lookup_owner_binding(&self, name: &str) -> Option<BindingStorage> {
        self.binding_scopes
            .first()
            .and_then(|scope| scope.get(name).copied())
    }

    pub(crate) fn push_scope(&mut self) {
        self.binding_scopes.push(BTreeMap::new());
    }

    pub(crate) fn pop_scope(&mut self) {
        self.binding_scopes.pop();
    }

    pub(crate) fn owned_env_slot(&self, name: &str) -> Option<u32> {
        self.owned_env_bindings
            .iter()
            .find(|binding| binding.name == name)
            .map(|binding| binding.slot)
    }

    /// Attach an already checked invocation cell to the current compiler scope.
    /// This publishes no runtime write and preserves the cell across suspension.
    pub(crate) fn bind_owned_environment_alias(&mut self, binding: &OwnedEnvBindingIr) {
        debug_assert!(self.owned_env_bindings.contains(binding));
        let storage = BindingStorage::EnvSlot {
            slot: binding.slot,
            hops: self.environment_depth,
        };
        self.binding_scopes
            .last_mut()
            .expect("a checked source owner has a binding scope")
            .insert(binding.name.clone(), storage);
    }

    /// Resolves a compiler-private derived-constructor activation binding.
    /// The owner has an owned slot; arrows reach the same slot through their
    /// recorded captured binding and hop count.
    pub(crate) fn derived_activation_storage(
        &self,
        name: &str,
    ) -> Result<BindingStorage, EmitError> {
        self.owned_env_slot(name)
            .map(|slot| BindingStorage::EnvSlot {
                slot,
                hops: self.environment_depth,
            })
            .or_else(|| self.lookup_binding(name))
            .ok_or_else(|| {
                EmitError::unsupported(format!(
                    "derived constructor activation is missing compiler-private binding `{name}`"
                ))
            })
    }

    fn emit_derived_this_reference_error(
        &mut self,
        message: RuntimeErrorMessage,
        error: &ValueLocals,
        function: &mut Function,
    ) -> Result<(), EmitError> {
        self.emit_environment_native_error(
            NativeErrorKind::ReferenceError,
            message,
            error,
            function,
        )?;
        if let Some(target) = self.active_throw_target() {
            self.emit_branch_to_target(target, function);
        } else {
            self.emit_return_current_completion(function);
        }
        Ok(())
    }

    /// Resolve the derived result while its own this/status cells are still
    /// live. Post-body errors belong to the restored caller context's Realm.
    pub(crate) fn emit_derived_constructor_body_result(
        &mut self,
        function: &mut Function,
    ) -> Result<(), EmitError> {
        if !self.is_derived_constructor {
            return Ok(());
        }
        let activation = self
            .lexical_derived_activation
            .expect("derived constructor body must have activation metadata");
        let this_storage = self.derived_activation_storage(&activation.this_binding)?;
        let status_storage = self.derived_activation_storage(&activation.this_status_binding)?;
        let schema = self.runtime_schema();
        let caller_realm = schema.reserve_gc_local(function).initialize(
            self.body_entry_locals()
                .and_then(|entry| entry.caller_realm())
                .expect("ordinary constructor entry retains its actual caller Realm")
                .load(schema, function),
            function,
        );
        let value = schema.reserve_value_local(function);
        let prototype = schema.reserve_value_local(function);
        let pending = schema.reserve_completion(function);
        let exit = self.open_frame(ControlFrameKind::Block, function);
        self.completion().kind().load(function);
        function.instruction(&Instruction::I32Const(COMPLETION_KIND_NORMAL as i32));
        function.instruction(&Instruction::I32Eq);
        self.completion().kind().load(function);
        function.instruction(&Instruction::I32Const(COMPLETION_KIND_RETURN as i32));
        function.instruction(&Instruction::I32Eq);
        self.completion().value().tag().load(function);
        function.instruction(&Instruction::I32Const(
            WasmRuntimeValueTag::Undefined as i32,
        ));
        function.instruction(&Instruction::I32Eq);
        function.instruction(&Instruction::I32And);
        function.instruction(&Instruction::I32Or);
        self.open_frame(ControlFrameKind::If, function);
        self.read_binding_to_locals(status_storage, &value, function)?;
        self.compile_truthy_tagged_i32(&value, function)?;
        function.instruction(&Instruction::I32Eqz);
        self.open_frame(ControlFrameKind::If, function);
        self.emit_load_non_array_realm_intrinsic(
            &caller_realm,
            NonArrayRealmIntrinsicSlot::ReferenceErrorPrototype,
            &prototype,
            function,
        );
        self.emit_throw_runtime_error_with_prototype(
            NativeErrorKind::ReferenceError,
            RuntimeErrorMessage::MUST_CALL_SUPER_BEFORE_ACCESSING_THIS,
            &prototype,
            &pending,
            function,
        )?;
        self.completion().copy_from(&pending, function);
        self.emit_branch_to_target(exit, function);
        self.pop_control(ControlFrameKind::If);
        function.instruction(&Instruction::End);
        self.read_binding_to_locals(this_storage, &value, function)?;
        self.completion().value().copy_from(&value, function);
        self.completion().set_kind(CompletionKind::Return, function);
        function.instruction(&Instruction::Else);
        self.completion().kind().load(function);
        function.instruction(&Instruction::I32Const(COMPLETION_KIND_RETURN as i32));
        function.instruction(&Instruction::I32Eq);
        self.emit_is_heap_object_like_tag_i32(self.completion().value().tag(), function);
        function.instruction(&Instruction::I32Eqz);
        function.instruction(&Instruction::I32And);
        self.open_frame(ControlFrameKind::If, function);
        self.emit_load_non_array_realm_intrinsic(
            &caller_realm,
            NonArrayRealmIntrinsicSlot::TypeErrorPrototype,
            &prototype,
            function,
        );
        self.emit_throw_runtime_error_with_prototype(
            NativeErrorKind::TypeError,
            RuntimeErrorMessage::DERIVED_CONSTRUCTOR_MAY_ONLY_RETURN_OBJECT_OR_UNDEFINED,
            &prototype,
            &pending,
            function,
        )?;
        self.completion().copy_from(&pending, function);
        self.pop_control(ControlFrameKind::If);
        function.instruction(&Instruction::End);
        self.pop_control(ControlFrameKind::If);
        function.instruction(&Instruction::End);
        self.pop_control(ControlFrameKind::Block);
        function.instruction(&Instruction::End);
        pending.clear(function);
        prototype.clear(function);
        value.clear(function);
        caller_realm.clear(function);
        Ok(())
    }

    pub(crate) fn emit_get_derived_this_to_locals(
        &mut self,
        value: &ValueLocals,
        function: &mut Function,
    ) -> Result<(), EmitError> {
        let activation = self.lexical_derived_activation.ok_or_else(|| {
            EmitError::unsupported("derived this requested without activation metadata")
        })?;
        let status_storage = self.derived_activation_storage(&activation.this_status_binding)?;
        let this_storage = self.derived_activation_storage(&activation.this_binding)?;
        let schema = self.runtime_schema();
        let status = schema.reserve_value_local(function);
        self.read_binding_to_locals(status_storage, &status, function)?;
        self.compile_truthy_tagged_i32(&status, function)?;
        status.clear(function);
        function.instruction(&Instruction::I32Eqz);
        self.open_frame(ControlFrameKind::If, function);
        self.emit_derived_this_reference_error(
            RuntimeErrorMessage::MUST_CALL_SUPER_BEFORE_ACCESSING_THIS,
            value,
            function,
        )?;
        self.pop_control(ControlFrameKind::If);
        function.instruction(&Instruction::End);
        self.read_binding_to_locals(this_storage, value, function)
    }

    pub(crate) fn emit_get_derived_new_target_to_locals(
        &mut self,
        value: &ValueLocals,
        function: &mut Function,
    ) -> Result<(), EmitError> {
        if let Some(context) = self.emit_direct_eval_context_root(function) {
            let schema = self.runtime_schema();
            let derived = self.emit_direct_eval_derived_bindings(&context, function);
            let cell = schema
                .reserve_gc_local::<BindingCell, NonNullable>(function)
                .initialize(
                    schema
                        .struct_type::<DirectEvalDerivedBindings>()
                        .field(DirectEvalDerivedBindingsSchema::NEW_TARGET_CELL)
                        .read(&derived, schema, function)
                        .reference(),
                    function,
                );
            let initialized = self.emit_read_environment_cell(&cell, value, function);
            schema.release_i32_local(initialized, function);
            cell.clear(function);
            derived.clear(function);
            context.clear(function);
            return Ok(());
        }
        let activation = self.lexical_derived_activation.ok_or_else(|| {
            EmitError::unsupported("derived new.target requested without activation metadata")
        })?;
        let storage = self.derived_activation_storage(&activation.new_target_binding)?;
        self.read_binding_to_locals(storage, value, function)
    }

    pub(crate) fn emit_get_derived_active_function_to_locals(
        &mut self,
        value: &ValueLocals,
        function: &mut Function,
    ) -> Result<(), EmitError> {
        if let Some(context) = self.emit_direct_eval_context_root(function) {
            let schema = self.runtime_schema();
            let derived = self.emit_direct_eval_derived_bindings(&context, function);
            let cell = schema
                .reserve_gc_local::<BindingCell, NonNullable>(function)
                .initialize(
                    schema
                        .struct_type::<DirectEvalDerivedBindings>()
                        .field(DirectEvalDerivedBindingsSchema::ACTIVE_FUNCTION_CELL)
                        .read(&derived, schema, function)
                        .reference(),
                    function,
                );
            let initialized = self.emit_read_environment_cell(&cell, value, function);
            schema.release_i32_local(initialized, function);
            cell.clear(function);
            derived.clear(function);
            context.clear(function);
            return Ok(());
        }
        let activation = self.lexical_derived_activation.ok_or_else(|| {
            EmitError::unsupported("derived active function requested without activation metadata")
        })?;
        let storage = self.derived_activation_storage(&activation.active_function_binding)?;
        self.read_binding_to_locals(storage, value, function)
    }

    /// Initializes the same per-invocation this/status cells exactly once.
    /// Original derived status is separate from BindingCell INITIALIZED.
    pub(crate) fn emit_bind_derived_this_from_locals(
        &mut self,
        value: &ValueLocals,
        error: &ValueLocals,
        function: &mut Function,
    ) -> Result<(), EmitError> {
        let schema = self.runtime_schema();
        let status = schema.reserve_value_local(function);
        if let Some(context) = self.emit_direct_eval_context_root(function) {
            let derived = self.emit_direct_eval_derived_bindings(&context, function);
            let this_cell = schema
                .reserve_gc_local::<BindingCell, NonNullable>(function)
                .initialize(
                    schema
                        .struct_type::<DirectEvalDerivedBindings>()
                        .field(DirectEvalDerivedBindingsSchema::THIS_CELL)
                        .read(&derived, schema, function)
                        .reference(),
                    function,
                );
            let status_cell = schema
                .reserve_gc_local::<BindingCell, NonNullable>(function)
                .initialize(
                    schema
                        .struct_type::<DirectEvalDerivedBindings>()
                        .field(DirectEvalDerivedBindingsSchema::THIS_STATUS_CELL)
                        .read(&derived, schema, function)
                        .reference(),
                    function,
                );
            let initialized = self.emit_read_environment_cell(&status_cell, &status, function);
            schema.release_i32_local(initialized, function);
            self.compile_truthy_tagged_i32(&status, function)?;
            self.open_frame(ControlFrameKind::If, function);
            self.emit_derived_this_reference_error(
                RuntimeErrorMessage::SUPER_CALLED_TWICE_IN_DERIVED_CONSTRUCTOR,
                error,
                function,
            )?;
            self.pop_control(ControlFrameKind::If);
            function.instruction(&Instruction::End);
            self.emit_initialize_environment_cell(&this_cell, value, function);
            status.set_scalar(ScalarValue::Boolean(true), function);
            self.emit_initialize_environment_cell(&status_cell, &status, function);
            status_cell.clear(function);
            this_cell.clear(function);
            derived.clear(function);
            context.clear(function);
        } else {
            let activation = self.lexical_derived_activation.ok_or_else(|| {
                EmitError::unsupported("derived this bind requested without activation metadata")
            })?;
            let status_storage =
                self.derived_activation_storage(&activation.this_status_binding)?;
            let this_storage = self.derived_activation_storage(&activation.this_binding)?;
            self.read_binding_to_locals(status_storage, &status, function)?;
            self.compile_truthy_tagged_i32(&status, function)?;
            self.open_frame(ControlFrameKind::If, function);
            self.emit_derived_this_reference_error(
                RuntimeErrorMessage::SUPER_CALLED_TWICE_IN_DERIVED_CONSTRUCTOR,
                error,
                function,
            )?;
            self.pop_control(ControlFrameKind::If);
            function.instruction(&Instruction::End);
            self.write_binding_from_locals(this_storage, value, function);
            status.set_scalar(ScalarValue::Boolean(true), function);
            self.write_binding_from_locals(status_storage, &status, function);
        }
        status.clear(function);
        Ok(())
    }

    /// GetValue of an identifier that static resolution leaves to the Global
    /// Environment Record. Knowing the name as a global at compile time proves
    /// nothing at run time: ResolveBinding's HasBinding decides, so a deleted
    /// global is unresolvable. Reading it throws a ReferenceError; typeof
    /// reads undefined. The global identifier read answers an own data
    /// property of an ordinary global object from one probe that observes
    /// nothing, and leaves everything else to the complete Reference path.
    pub(crate) fn emit_global_property_read(
        &mut self,
        name: &str,
        read: environment_reference::EnvironmentIdentifierRead,
        value: &ValueLocals,
        function: &mut Function,
    ) -> Result<(), EmitError> {
        if self.emit_immutable_global_read(name, value, function) {
            return Ok(());
        }
        self.emit_global_identifier_read(name, read, value, function)
    }

    pub(crate) fn emit_global_property_write(
        &mut self,
        name: &str,
        value: &ValueLocals,
        function: &mut Function,
    ) -> Result<(), EmitError> {
        let schema = self.runtime_schema();
        let key = schema
            .reserve_gc_local::<StringValue, NonNullable>(function)
            .initialize(
                self.emit_interned_string_reference(name, function)?,
                function,
            );
        let entry = schema
            .reserve_gc_local::<crate::gc_types::NamedBinding, Nullable>(function)
            .initialize_null(schema, function);
        self.emit_global_lexical_entry_to_local(&key, &entry, function);
        entry.load(schema, function);
        function.instruction(&Instruction::RefIsNull);
        self.open_frame(ControlFrameKind::If, function);
        let object = schema.reserve_value_local(function);
        self.emit_execution_global_object_to_locals(&object, function);
        let property_key =
            crate::operations::PropertyKeyLocals::from_string(schema, &key, function);
        let strict = schema.reserve_i32_local(function);
        if let Some(reference_strictness) = self.object_write_strict_flag_local {
            reference_strictness.load(function);
        } else {
            function.instruction(&Instruction::I32Const(i32::from(
                self.is_current_function_strict(),
            )));
        }
        strict.store(function);
        schema
            .call_helper(
                crate::runtime_helpers::ObjectWriteArguments::new(
                    &object,
                    &property_key,
                    value,
                    strict,
                    self.current_environment(),
                    self.current_program(),
                ),
                self.runtime_helper_base()?,
                function,
            )
            .store(self.completion(), function);
        self.emit_propagate_current_throw_if_needed(function);
        schema.release_i32_local(strict, function);
        property_key.clear(function);
        object.clear(function);
        function.instruction(&Instruction::Else);
        self.emit_global_lexical_write(&entry, value, function)?;
        self.pop_control(ControlFrameKind::If);
        function.instruction(&Instruction::End);
        entry.clear(function);
        key.clear(function);
        Ok(())
    }

    /// Strictness belongs to this source Reference. A missing strict
    /// identifier rejects before Set; sloppy PutValue may create a property.
    pub(crate) fn emit_global_property_write_checked(
        &mut self,
        name: &str,
        value: &ValueLocals,
        strictness: Strictness,
        function: &mut Function,
    ) -> Result<(), EmitError> {
        if !strictness.throws_on_failed_set() {
            return self.emit_global_property_write(name, value, function);
        }
        let schema = self.runtime_schema();
        let key = schema
            .reserve_gc_local::<StringValue, NonNullable>(function)
            .initialize(
                self.emit_interned_string_reference(name, function)?,
                function,
            );
        let entry = schema
            .reserve_gc_local::<crate::gc_types::NamedBinding, Nullable>(function)
            .initialize_null(schema, function);
        self.emit_global_lexical_entry_to_local(&key, &entry, function);
        entry.load(schema, function);
        function.instruction(&Instruction::RefIsNull);
        self.open_frame(ControlFrameKind::If, function);
        let object = schema.reserve_value_local(function);
        self.emit_execution_global_object_to_locals(&object, function);
        let property_key =
            crate::operations::PropertyKeyLocals::from_string(schema, &key, function);
        let base = self.runtime_helper_base()?;
        schema
            .call_helper(
                crate::runtime_helpers::ObjectHasPropertyArguments::new(
                    &object,
                    &property_key,
                    self.current_environment(),
                    self.current_program(),
                ),
                base,
                function,
            )
            .store(self.completion(), function);
        self.emit_propagate_current_throw_if_needed(function);
        self.completion().value().scalar().load(function);
        function.instruction(&Instruction::I64Eqz);
        self.open_frame(ControlFrameKind::If, function);
        let error = schema.reserve_value_local(function);
        self.emit_throw_global_binding_error(
            GlobalBindingFailure::Unresolvable(&key),
            &error,
            function,
        )?;
        self.emit_propagate_current_throw_if_needed(function);
        error.clear(function);
        self.pop_control(ControlFrameKind::If);
        function.instruction(&Instruction::End);
        let strict = schema.reserve_i32_local(function);
        function.instruction(&Instruction::I32Const(1));
        strict.store(function);
        schema
            .call_helper(
                crate::runtime_helpers::ObjectWriteArguments::new(
                    &object,
                    &property_key,
                    value,
                    strict,
                    self.current_environment(),
                    self.current_program(),
                ),
                base,
                function,
            )
            .store(self.completion(), function);
        self.emit_propagate_current_throw_if_needed(function);
        schema.release_i32_local(strict, function);
        property_key.clear(function);
        object.clear(function);
        function.instruction(&Instruction::Else);
        self.emit_global_lexical_write(&entry, value, function)?;
        self.pop_control(ControlFrameKind::If);
        function.instruction(&Instruction::End);
        entry.clear(function);
        key.clear(function);
        Ok(())
    }

    pub(crate) fn emit_global_identifier_delete(
        &mut self,
        name: &str,
        result: I32Local,
        strictness: Strictness,
        function: &mut Function,
    ) -> Result<(), EmitError> {
        let schema = self.runtime_schema();
        let key = schema
            .reserve_gc_local::<StringValue, NonNullable>(function)
            .initialize(
                self.emit_interned_string_reference(name, function)?,
                function,
            );
        let reference = self.emit_resolve_global_identifier(&key, strictness, function)?;
        self.emit_environment_identifier_delete(&reference, result, function)?;
        self.release_environment_identifier_reference(reference, function);
        key.clear(function);
        Ok(())
    }

    pub(crate) fn mirror_binding_to_global_object(
        &mut self,
        name: &str,
        storage: BindingStorage,
        function: &mut Function,
    ) -> Result<(), EmitError> {
        if !self.has_global_script_bindings() || !self.is_script_global_binding(name) {
            return Ok(());
        }
        if self
            .binding_scopes
            .first()
            .and_then(|scope| scope.get(name))
            .is_none_or(|global_storage| *global_storage != storage)
        {
            return Ok(());
        }
        let saved = self.save_statement_list_value(function);
        let value = self.runtime_schema().reserve_value_local(function);
        self.read_binding_to_locals(storage, &value, function)?;
        let strictness = if self.is_current_function_strict() {
            Strictness::Strict
        } else {
            Strictness::Sloppy
        };
        self.emit_global_property_write_checked(name, &value, strictness, function)?;
        value.clear(function);
        self.restore_statement_list_value(saved, function)
    }

    /// Writes a bare `for-in` / `for-of` loop head binding.
    ///
    /// For an unshadowed script-global `var`, ECMA-262 14.7.5.7 step 7.d
    /// evaluates `ResolveBinding(name)` and `PutValue(lhsRef, nextValue)` on
    /// each iteration so Proxy prototype `has` traps and strict deletion
    /// rechecks remain observable.
    pub(crate) fn write_for_in_of_binding_from_locals(
        &mut self,
        mode: BindingMode,
        name: &str,
        storage: BindingStorage,
        value: &ValueLocals,
        function: &mut Function,
    ) -> Result<(), EmitError> {
        if mode == BindingMode::Var
            && self.has_global_script_bindings()
            && self.is_script_global_binding(name)
            && self.lookup_owner_binding(name) == Some(storage)
        {
            let schema = self.runtime_schema();
            let strictness = if self.is_current_function_strict() {
                Strictness::Strict
            } else {
                Strictness::Sloppy
            };
            let saved = self.save_statement_list_value(function);
            let key = schema
                .reserve_gc_local::<StringValue, NonNullable>(function)
                .initialize(
                    self.emit_interned_string_reference(name, function)?,
                    function,
                );
            let reference = self.emit_resolve_global_identifier(&key, strictness, function)?;
            key.clear(function);
            self.emit_environment_identifier_put(&reference, value, function)?;
            self.write_binding_from_locals(storage, value, function);
            self.release_environment_identifier_reference(reference, function);
            return self.restore_statement_list_value(saved, function);
        }
        self.write_binding_from_locals(storage, value, function);
        self.mirror_binding_to_global_object(name, storage, function)
    }
}
