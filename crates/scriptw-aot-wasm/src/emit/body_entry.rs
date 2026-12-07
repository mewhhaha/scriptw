use super::*;

mod async_generator_structured_owner;
mod inline_route;
mod literal_roots;

impl<'a> FunctionBuilder<'a> {
    /// Ends every body-entry holder inside the body's exit, where ending
    /// one stores nothing: the locals die with the activation.
    pub(super) fn clear_body_entry_roots(&mut self, _exit: &ExitSequence, function: &mut Function) {
        if let Some(projected) = self.projected_arguments.take() {
            projected.clear(self.schema, function);
        }
        if let Some(activation) = self.source_activation.take() {
            activation.clear(function);
        }
        for binding in self.local_bindings.iter().flatten() {
            if let Some(list) = binding.private_argument_list() {
                list.set_null(self.schema, function);
            }
        }
        if let Some(context) = self.direct_eval_context.take() {
            context.clear(function);
        }
        if let Some(entry) = self.body_entry_locals.take() {
            entry.clear(self.schema, function);
        }
        self.clear_entry_program(function);
        self.current_private_environment
            .set_null(self.schema, function);
        self.current_environment.set_null(self.schema, function);
    }
    /// Bind the body to its registered declaration and disable its own inline route.
    /// Deliberately recursive serializers retain their registered call route.
    pub(crate) fn begin_helper_body(&mut self, helper: RuntimeHelperId) -> Function {
        assert!(
            matches!(self.module_state, FunctionModuleState::RuntimeOperation(actual) if actual == helper),
            "runtime helper body must use its registered declaration"
        );
        match helper {
            // Program-owned hooks have no inline facade in their caller.
            RuntimeHelperId::InitializeInstanceElements
            | RuntimeHelperId::NativeDirectEvalFactory => {}
            _ => self.disable_helper_inline_route(helper),
        }
        self.take_owned_body()
    }

    pub(super) fn compile_property_value_resolve_with_legacy_helper(
        &mut self,
    ) -> Result<Function, EmitError> {
        let mut function = self.take_owned_body();
        self.emit_legacy_reflection_resolver_prefix(&mut function)?;
        self.owned_body = Some(function);
        self.compile_property_value_resolve_helper()
    }

    // The indexed element read compiler lives beside its private kernel in objects.rs
    // so only the fallback arm and helper body can inline that operation.

    pub(super) fn init_current_env(&mut self, function: &mut Function) -> Result<(), EmitError> {
        use crate::gc_types::{
            EnvironmentSchema, FunctionContext, FunctionContextSchema, InvocationFrame,
            InvocationFrameSchema, NonNullable, StoredValue,
        };
        let schema = self.runtime_schema();
        let frame = self
            .body_entry_locals()
            .and_then(|entry| entry.resume_frame())
            .map(|frame| {
                schema
                    .reserve_gc_local::<InvocationFrame, NonNullable>(function)
                    .initialize(frame.load(schema, function), function)
            });
        let initialized = frame.as_ref().map(|frame| {
            let initialized = schema.reserve_i32_local(function);
            schema
                .struct_type::<InvocationFrame>()
                .field(InvocationFrameSchema::INITIALIZED)
                .read(frame, schema, function)
                .store(initialized, function);
            initialized.load(function);
            function.instruction(&Instruction::If(BlockType::Empty));
            let environment_field = match self
                .body_entry_locals()
                .expect("resumable body owns its entry")
                .resume_activation()
                .expect("resumable body owns its activation")
            {
                crate::function_entry::ResumableEntryLocals::Generator(_)
                | crate::function_entry::ResumableEntryLocals::Async(_) => {
                    // Structured regions restore children from the saved deepest
                    // chain, starting with this invocation's original outer.
                    InvocationFrameSchema::INVOCATION_ENVIRONMENT
                }
                crate::function_entry::ResumableEntryLocals::AsyncGenerator(_) => {
                    // Linear, foreign and implicit finalizer states retain the
                    // original saved-chain entry unless the source proves this
                    // exact resume state starts at the invocation outer.
                    InvocationFrameSchema::LEXICAL_ENVIRONMENT
                }
            };
            self.replace_current_environment(
                schema
                    .struct_type::<InvocationFrame>()
                    .field(environment_field)
                    .read(frame, schema, function)
                    .reference(),
                function,
            );
            if matches!(
                self.body_entry_locals()
                    .and_then(|entry| entry.resume_activation()),
                Some(crate::function_entry::ResumableEntryLocals::AsyncGenerator(
                    _
                ))
            ) {
                if let Some(plan) = self
                    .async_generator_resume_environment_plan
                    .as_ref()
                    .filter(|plan| {
                        !plan.invocation_resume_states().is_empty()
                            || !plan.enclosing_scope_resume_states().is_empty()
                    })
                {
                    async_generator_structured_owner::emit_scope_outer_resume_test(
                        plan,
                        self.body_entry_locals()
                            .and_then(|entry| entry.resume_point())
                            .expect("a resumable entry owns its resume point"),
                        function,
                    );
                    function.instruction(&Instruction::If(BlockType::Empty));
                    self.replace_current_environment(
                        schema
                            .struct_type::<InvocationFrame>()
                            .field(InvocationFrameSchema::INVOCATION_ENVIRONMENT)
                            .read(frame, schema, function)
                            .reference(),
                        function,
                    );
                    function.instruction(&Instruction::End);
                }
            }
            function.instruction(&Instruction::Else);
            // A fresh frame has no environment fields yet. Its activation
            // must descend from the actual callable's defining environment.
            let context = schema
                .reserve_gc_local::<FunctionContext, NonNullable>(function)
                .initialize(
                    self.body_entry_locals()
                        .expect("resumable body owns its entry")
                        .function_context()
                        .expect("resumable callable owns its context")
                        .load(schema, function),
                    function,
                );
            self.replace_current_environment(
                schema
                    .struct_type::<FunctionContext>()
                    .field(FunctionContextSchema::LEXICAL_ENVIRONMENT)
                    .read(&context, schema, function)
                    .reference(),
                function,
            );
            context.clear(function);
            function.instruction(&Instruction::End);
            initialized
        });
        if self
            .captured_bindings
            .iter()
            .any(|binding| binding.name == scriptw_ir::DIRECT_EVAL_EXECUTION_CONTEXT_NAME)
        {
            let context = self
                .direct_eval_context
                .as_ref()
                .expect("captured direct-eval context owns a typed root");
            let environment = schema
                .reserve_gc_local::<Environment, Nullable>(function)
                .initialize(self.current_environment().load(schema, function), function);
            function.instruction(&Instruction::Block(BlockType::Empty));
            function.instruction(&Instruction::Loop(BlockType::Empty));
            environment.load(schema, function);
            function.instruction(&Instruction::RefIsNull);
            function.instruction(&Instruction::BrIf(1));
            context.replace(
                schema
                    .struct_type::<Environment>()
                    .field(EnvironmentSchema::DIRECT_EVAL_CONTEXT)
                    .read(&environment, schema, function)
                    .reference(),
                function,
            );
            context.load(schema, function);
            function.instruction(&Instruction::RefIsNull);
            function.instruction(&Instruction::I32Eqz);
            function.instruction(&Instruction::BrIf(1));
            environment.replace(
                schema
                    .struct_type::<Environment>()
                    .field(EnvironmentSchema::PARENT)
                    .read(&environment, schema, function)
                    .reference(),
                function,
            );
            function.instruction(&Instruction::Br(0));
            function.instruction(&Instruction::End);
            function.instruction(&Instruction::End);
            environment.clear(function);
        }
        let has_function_body_environment = self.body.statements.iter().any(|statement| {
            matches!(statement, StatementIr::Block(body) if body.lexical_environment.as_ref().is_some_and(|environment|
                matches!(environment.initialization, scriptw_ir::LexicalEnvironmentInitializationIr::FunctionBody { .. })))
        });
        if self.owned_env_bindings.is_empty()
            && self.eval_environment.is_none()
            && !has_function_body_environment
            && frame.is_none()
        {
            return Ok(());
        }
        if let Some(initialized) = initialized {
            initialized.load(function);
            function.instruction(&Instruction::I32Eqz);
            function.instruction(&Instruction::If(BlockType::Empty));
        }
        if matches!(
            self.eval_environment,
            Some(scriptw_ir::EvalEnvironmentRoleIr::Declarative {
                kind: scriptw_ir::EvalDeclarativeEnvironmentKindIr::Parameters,
                ..
            })
        ) {
            self.emit_allocate_lexical_environment_record(
                &LexicalEnvironmentIr {
                    initialization: scriptw_ir::LexicalEnvironmentInitializationIr::Uninitialized,
                    eval_environment: Some(scriptw_ir::EvalEnvironmentRoleIr::Declarative {
                        kind: scriptw_ir::EvalDeclarativeEnvironmentKindIr::Variable,
                        bindings: Vec::new(),
                    }),
                    bindings: Vec::new(),
                },
                function,
            )?;
        }
        let inline_environment = if self.uses_two_cell_activation_environment() {
            let allocation = schema.call_helper(
                crate::runtime_helpers::ActivationEnvironment2Arguments::new(
                    self.current_environment(),
                ),
                self.runtime_helper_base()?,
                function,
            );
            self.replace_current_environment(
                schema.helper_reference_on_stack(allocation).nullable(),
                function,
            );
            None
        } else if let Some((count, immutable_mask, strict_mask)) =
            self.outlined_activation_environment_plan()
        {
            let immutable = schema.reserve_i64_local(function);
            immutable.set_constant(immutable_mask as i64, function);
            let strict = schema.reserve_i64_local(function);
            strict.set_constant(strict_mask as i64, function);
            let allocation = schema.call_helper(
                crate::runtime_helpers::ActivationEnvironmentAllocateArguments::new(
                    self.current_environment(),
                    crate::gc_types::GcIndex::Constant(count),
                    immutable,
                    strict,
                ),
                self.runtime_helper_base()?,
                function,
            );
            schema.release_i64_local(strict, function);
            schema.release_i64_local(immutable, function);
            self.replace_current_environment(
                schema.helper_reference_on_stack(allocation).nullable(),
                function,
            );
            None
        } else {
            let parent = schema
                .reserve_gc_local::<Environment, Nullable>(function)
                .initialize(self.current_environment().load(schema, function), function);
            let cells = self.emit_allocate_environment_cells(self.owned_env_bindings, function);
            let record = self.emit_initialize_named_environment_header(
                &parent,
                &cells,
                self.eval_environment,
                function,
            )?;
            self.replace_current_environment(record.load(schema, function).nullable(), function);
            Some((parent, cells, record))
        };
        if frame.is_some() {
            self.emit_prepare_resumable_function_body_environment(function)?;
        }
        if self.function_flavor == FunctionFlavor::Ordinary && !self.is_main() {
            if self.is_derived_constructor {
                let activation = self
                    .lexical_derived_activation
                    .expect("derived constructor must have activation metadata");
                self.initialize_derived_activation(activation, function)?;
            }
            let value = schema.reserve_value_local(function);
            if let Some(slot) = self.owned_env_slot(LEXICAL_THIS_NAME) {
                value.copy_from(
                    self.body_entry_locals()
                        .expect("callable owns its entry")
                        .this_value(),
                    function,
                );
                self.write_env_slot_from_locals(slot, 0, &value, function);
            }
            if let Some(slot) = self.owned_env_slot(LEXICAL_NEW_TARGET_NAME) {
                value.copy_from(
                    self.body_entry_locals()
                        .expect("callable owns its entry")
                        .new_target(),
                    function,
                );
                self.write_env_slot_from_locals(slot, 0, &value, function);
            }
            if let Some(slot) = self.owned_env_slot(LEXICAL_HOME_OBJECT_NAME) {
                let context = schema
                    .reserve_gc_local::<FunctionContext, NonNullable>(function)
                    .initialize(
                        self.body_entry_locals()
                            .expect("callable owns its entry")
                            .function_context()
                            .expect("source callable owns its context")
                            .load(schema, function),
                        function,
                    );
                let stored = schema
                    .reserve_gc_local::<StoredValue, NonNullable>(function)
                    .initialize(
                        schema
                            .struct_type::<FunctionContext>()
                            .field(FunctionContextSchema::HOME_OBJECT)
                            .read(&context, schema, function)
                            .reference(),
                        function,
                    );
                schema
                    .struct_type::<StoredValue>()
                    .read_into(&stored, &value, schema, function);
                stored.clear(function);
                context.clear(function);
                self.write_env_slot_from_locals(slot, 0, &value, function);
            }
            value.clear(function);
        }
        if let Some(frame) = &frame {
            for field in [
                InvocationFrameSchema::ENVIRONMENT,
                InvocationFrameSchema::INVOCATION_ENVIRONMENT,
                InvocationFrameSchema::LEXICAL_ENVIRONMENT,
            ] {
                schema.struct_type::<InvocationFrame>().field(field).write(
                    frame,
                    crate::gc_types::GcOperand::reference(self.current_environment(), schema),
                    schema,
                    function,
                );
            }
            function.instruction(&Instruction::End);
        }
        if let Some(initialized) = initialized {
            schema.release_i32_local(initialized, function);
        }
        if let Some((parent, cells, record)) = inline_environment {
            record.clear(function);
            cells.clear(function);
            parent.clear(function);
        }
        if let Some(frame) = frame {
            frame.clear(function);
        }
        Ok(())
    }

    fn uses_two_cell_activation_environment(&self) -> bool {
        use scriptw_ir::EnvironmentBindingMutabilityIr::Mutable;
        let [first, second] = self.owned_env_bindings else {
            return false;
        };
        first.mutability == Mutable
            && second.mutability == Mutable
            && matches!((first.slot, second.slot), (0, 1) | (1, 0))
            && self.eval_environment.is_none()
            && self.planned_entry().is_some_and(|entry| {
                entry.source_body_owner() == Some(crate::function_layout::SourceBodyOwner::Program)
                    && entry.protocol().execution_kind() == FunctionExecutionKind::Ordinary
            })
    }

    fn outlined_activation_environment_plan(&self) -> Option<(u32, u64, u64)> {
        if self.eval_environment.is_some()
            || self.runtime_helper_base.is_none()
            || self.owned_env_bindings.len() > 64
        {
            return None;
        }
        let count = self.owned_env_bindings.len();
        let mut seen = 0u64;
        let mut immutable_mask = 0u64;
        let mut strict_mask = 0u64;
        for binding in self.owned_env_bindings {
            let slot = binding.slot as usize;
            if slot >= count {
                return None;
            }
            let bit = 1u64 << slot;
            if seen & bit != 0 {
                return None;
            }
            seen |= bit;
            match binding.mutability {
                scriptw_ir::EnvironmentBindingMutabilityIr::Mutable => {
                    strict_mask |= bit;
                }
                scriptw_ir::EnvironmentBindingMutabilityIr::Immutable { strict } => {
                    immutable_mask |= bit;
                    if strict {
                        strict_mask |= bit;
                    }
                }
            }
        }
        Some((count as u32, immutable_mask, strict_mask))
    }

    /// The common two-slot activation retains two distinct, initially
    /// uninitialized cells, including when a legacy arguments map escapes.
    pub(crate) fn compile_activation_environment_2_helper(
        &mut self,
    ) -> Result<Function, EmitError> {
        use crate::runtime_helpers::{ActivationEnvironment2Parameters, HelperParameters};
        let mut f = self.begin_helper_body(RuntimeHelperId::ActivationEnvironment2);
        let params = self.helper_parameters::<ActivationEnvironment2Parameters>(&mut f);
        let schema = self.runtime_schema();
        let packed_undefined = schema.reserve_eqref_local(&mut f);
        let _ = schema.packed_undefined(&mut f);
        packed_undefined.store(&mut f);
        let first = self.emit_allocate_environment_cell_with_packed(
            &packed_undefined,
            false,
            true,
            true,
            &mut f,
        );
        let second = self.emit_allocate_environment_cell_with_packed(
            &packed_undefined,
            false,
            true,
            true,
            &mut f,
        );
        let cells = schema.reserve_gc_local(&mut f).initialize(
            schema.array_type::<BindingCellTable>().fixed(
                [
                    GcOperand::reference(&first, schema),
                    GcOperand::reference(&second, schema),
                ],
                &mut f,
            ),
            &mut f,
        );
        first.clear(&mut f);
        second.clear(&mut f);
        packed_undefined.release(&mut f);
        let record =
            self.emit_initialize_named_environment_header(&params.parent, &cells, None, &mut f)?;
        record.load(schema, &mut f);
        record.clear(&mut f);
        cells.clear(&mut f);
        params.release(&mut f);
        f.instruction(&Instruction::End);
        Ok(self.finish_function(f))
    }

    /// Allocates an unexposed declarative activation environment with `count`
    /// (`0..=64`) distinct, initially uninitialized cells whose per-slot
    /// `MUTABLE` and `IMMUTABLE_STRICT` flags are unpacked from bitmasks.
    pub(crate) fn compile_activation_environment_allocate_helper(
        &mut self,
    ) -> Result<Function, EmitError> {
        use crate::runtime_helpers::{ActivationEnvironmentAllocateParameters, HelperParameters};
        let mut f = self.begin_helper_body(RuntimeHelperId::ActivationEnvironmentAllocate);
        let params = self.helper_parameters::<ActivationEnvironmentAllocateParameters>(&mut f);
        let schema = self.runtime_schema();
        let cells_slot = schema
            .reserve_gc_local::<BindingCellTable, Nullable>(&mut f)
            .initialize_null(schema, &mut f);
        params.count.load(&mut f);
        self.open_frame(ControlFrameKind::If, &mut f);
        let packed_undefined = schema.reserve_eqref_local(&mut f);
        let _ = schema.packed_undefined(&mut f);
        packed_undefined.store(&mut f);
        let index = schema.reserve_i32_local(&mut f);
        let mutable = schema.reserve_i32_local(&mut f);
        let immutable_strict = schema.reserve_i32_local(&mut f);
        index.set_constant(0, &mut f);
        self.open_frame(ControlFrameKind::Block, &mut f);
        self.open_frame(ControlFrameKind::Loop, &mut f);
        index.load(&mut f);
        params.count.load(&mut f);
        f.instruction(&Instruction::I32GeU);
        f.instruction(&Instruction::BrIf(1));
        params.immutable_mask.load(&mut f);
        index.load(&mut f);
        f.instruction(&Instruction::I64ExtendI32U);
        f.instruction(&Instruction::I64ShrU);
        f.instruction(&Instruction::I64Const(1));
        f.instruction(&Instruction::I64And);
        f.instruction(&Instruction::I64Eqz);
        mutable.store(&mut f);
        params.strict_mask.load(&mut f);
        index.load(&mut f);
        f.instruction(&Instruction::I64ExtendI32U);
        f.instruction(&Instruction::I64ShrU);
        f.instruction(&Instruction::I64Const(1));
        f.instruction(&Instruction::I64And);
        f.instruction(&Instruction::I32WrapI64);
        immutable_strict.store(&mut f);
        let cell = schema
            .reserve_gc_local::<BindingCell, NonNullable>(&mut f)
            .initialize(
                schema.struct_type::<BindingCell>().construct(
                    (
                        GcOperand::eq_reference(&packed_undefined),
                        GcOperand::boolean(false),
                        GcOperand::boolean_local(mutable),
                        GcOperand::boolean_local(immutable_strict),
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
                    &mut f,
                ),
                &mut f,
            );
        index.load(&mut f);
        f.instruction(&Instruction::I32Eqz);
        self.open_frame(ControlFrameKind::If, &mut f);
        cells_slot.replace(
            schema
                .array_type::<BindingCellTable>()
                .filled(GcOperand::reference(&cell, schema), params.count, &mut f)
                .nullable(),
            &mut f,
        );
        f.instruction(&Instruction::Else);
        schema.array_type::<BindingCellTable>().write(
            &cells_slot,
            index,
            GcOperand::reference(&cell, schema),
            schema,
            &mut f,
        );
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);
        cell.clear(&mut f);
        index.load(&mut f);
        f.instruction(&Instruction::I32Const(1));
        f.instruction(&Instruction::I32Add);
        index.store(&mut f);
        f.instruction(&Instruction::Br(0));
        self.pop_control(ControlFrameKind::Loop);
        f.instruction(&Instruction::End);
        self.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);
        schema.release_i32_local(immutable_strict, &mut f);
        schema.release_i32_local(mutable, &mut f);
        schema.release_i32_local(index, &mut f);
        packed_undefined.release(&mut f);
        f.instruction(&Instruction::Else);
        cells_slot.replace(
            schema
                .array_type::<BindingCellTable>()
                .fixed([], &mut f)
                .nullable(),
            &mut f,
        );
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);
        let cells = schema
            .reserve_gc_local::<BindingCellTable, NonNullable>(&mut f)
            .initialize(
                cells_slot.load(schema, &mut f).require_non_null(&mut f),
                &mut f,
            );
        cells_slot.clear(&mut f);
        let record =
            self.emit_initialize_named_environment_header(&params.parent, &cells, None, &mut f)?;
        record.load(schema, &mut f);
        record.clear(&mut f);
        cells.clear(&mut f);
        params.release(&mut f);
        f.instruction(&Instruction::End);
        Ok(self.finish_function(f))
    }

    /// Derived-constructor state belongs to this invocation's actual cells;
    /// immutable function context never stores a recursive invocation's `this`.
    fn initialize_derived_activation(
        &mut self,
        activation: &DerivedConstructorActivationIr,
        function: &mut Function,
    ) -> Result<(), EmitError> {
        let slot = |name: &str| {
            self.owned_env_slot(name).ok_or_else(|| {
                EmitError::unsupported(format!(
                    "derived constructor activation has no `{name}` cell"
                ))
            })
        };
        let this = slot(&activation.this_binding)?;
        let status = slot(&activation.this_status_binding)?;
        let new_target = slot(&activation.new_target_binding)?;
        let active_function = slot(&activation.active_function_binding)?;
        let schema = self.runtime_schema();
        let value = schema.reserve_value_local(function);
        value.set_undefined(function);
        self.write_env_slot_from_locals(this, 0, &value, function);
        value.set_scalar(crate::gc_types::ScalarValue::Boolean(false), function);
        self.write_env_slot_from_locals(status, 0, &value, function);
        let entry = "derived constructor owns an entry";
        value.copy_from(
            self.body_entry_locals().expect(entry).new_target(),
            function,
        );
        self.write_env_slot_from_locals(new_target, 0, &value, function);
        let fn_obj = self
            .body_entry_locals()
            .expect(entry)
            .function_object()
            .expect("derived constructor owns its function");
        value.set_reference(fn_obj, schema, function);
        self.write_env_slot_from_locals(active_function, 0, &value, function);
        value.clear(function);
        Ok(())
    }
}
