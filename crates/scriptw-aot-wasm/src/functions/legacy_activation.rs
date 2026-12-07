//! Optional legacy reflection is owned by actual source-body activations.
//!
//! No JavaScript binding, function name, property containing the callable or
//! depth estimate selects an activation. The ordinary entry owns its actual
//! FunctionObject. Legacy properties resolve against reusable depth slots,
//! and native entries retain their existing caller visibility barriers.

use super::*;
use crate::gc_types::{
    ArgumentsObject, FunctionObject, GcLocal, GcOperand, LegacyActivationFrame,
    LegacyActivationFrameSchema, Nullable, SourceActivationDepth, SourceDepthOverflow,
};

mod parameter_environment;
mod property;
mod receiver;
mod recipe;
#[cfg(test)]
mod tests;

/// One source-body entry and its matching exit. Strict and non-ordinary source
/// bodies still install their identity: a strict caller is an opaque barrier,
/// rather than a frame which a sloppy callee may skip to reveal an older one.
/// Native entries have a separate invocation-bound barrier; forwarding
/// intrinsics and prepared Scripts are transparent.
#[must_use = "source activations must be restored on every body exit"]
pub(crate) struct SourceActivation {
    depth: SourceActivationDepth,
    previous_function: Option<GcLocal<FunctionObject, Nullable>>,
    reflection: Option<GcLocal<LegacyActivationFrame>>,
    deferred_arguments: Option<crate::arguments_protocol::DeferredLegacyArgumentsPlan>,
    reusable_parameters: Option<parameter_environment::ReusableParameterSlots>,
}

impl SourceActivation {
    pub(crate) fn clear(self, function: &mut Function) {
        if let Some(reflection) = self.reflection {
            reflection.clear(function);
        }
        if let Some(previous_function) = self.previous_function {
            previous_function.clear(function);
        }
        self.depth.clear(function);
    }
}

impl FunctionBuilder<'_> {
    /// The one Throw of every rejected Value-ABI source entry, outlined from
    /// each source body's depth guard: a RangeError of the rejected body's
    /// execution Realm, thrown via `JsThrowValue`. The body tail-calls it
    /// before any parameter, activation or reflection effect.
    pub(crate) fn compile_source_depth_overflow_helper(&mut self) -> Result<Function, EmitError> {
        let mut function =
            self.begin_helper_body(crate::runtime_helpers::RuntimeHelperId::SourceDepthOverflow);
        let parameters = self
            .helper_parameters::<crate::runtime_helpers::SourceDepthOverflowParameters>(
                &mut function,
            );
        let overflow = self.runtime_schema().reserve_completion(&mut function);
        self.emit_throw_runtime_error(
            NativeErrorKind::RangeError,
            RuntimeErrorMessage::MAXIMUM_SOURCE_CALL_STACK_SIZE_EXCEEDED,
            &overflow,
            &mut function,
        )?;
        self.emit_js_throw_value(overflow.value(), &mut function);
        overflow.clear(&mut function);
        self.clear_helper_execution_realm(&mut function);
        crate::runtime_helpers::HelperParameters::release(parameters, &mut function);
        function.instruction(&Instruction::End);
        Ok(self.finish_function(function))
    }

    pub(crate) fn emit_enter_source_activation(
        &mut self,
        function: &mut Function,
    ) -> Result<(), EmitError> {
        if !self
            .planned_entry()
            .is_some_and(|entry| entry.has_source_activation())
        {
            return Ok(());
        }
        assert!(
            self.source_activation.is_none(),
            "one owner per source body"
        );
        let schema = self.runtime_schema();
        // Admission happens before parameter initialization or reflection
        // publication. The rejected body never owns or retires its caller's
        // depth or legacy properties, and its Throw remains catchable in JS.
        // R-owned bodies (the partition's runtime list) cannot call a
        // program-owned helper.
        let runtime_owned = match self
            .planned_entry()
            .and_then(|entry| entry.source_body_owner())
            .expect("only a source body owns a source activation")
        {
            crate::function_layout::SourceBodyOwner::Runtime => true,
            crate::function_layout::SourceBodyOwner::Program => false,
        };
        if self
            .planned_entry()
            .and_then(|entry| entry.local_arguments())
            .is_some_and(|entry| entry.binds_sloppy_this())
        {
            self.emit_bind_local_sloppy_receiver(function)?;
        }
        let depth = schema.enter_source_activation_depth(function, |function| {
            if runtime_owned || !self.is_value_return_abi() {
                let overflow = schema.reserve_completion(function);
                self.emit_throw_runtime_error(
                    NativeErrorKind::RangeError,
                    RuntimeErrorMessage::MAXIMUM_SOURCE_CALL_STACK_SIZE_EXCEEDED,
                    &overflow,
                    function,
                )?;
                if self.is_value_return_abi() {
                    self.emit_js_throw_value(overflow.value(), function);
                    overflow.clear(function);
                    return Ok::<_, EmitError>(SourceDepthOverflow::Terminal);
                }
                return Ok::<_, EmitError>(SourceDepthOverflow::Inline(overflow));
            }
            // A rejected entry is the rare arm.
            function.rarely_reached();
            let base = self.runtime_helper_base()?;
            let realm = self.emit_execution_realm(function);
            let tail = schema.return_call_source_depth_overflow(&realm, base, function);
            realm.clear(function);
            Ok(SourceDepthOverflow::ProgramHelper(tail))
        })?;
        // `active_source_function` is read solely to populate
        // `LegacyActivationFrame.CALLER` for legacy `.caller` reflection (Error
        // stack capture does not inspect it). When legacy reflection is proven
        // unobservable (`UnobservableLeaf` cannot invoke any callee; closed
        // standalone scripts cannot observe `.caller`/`.arguments`), neither
        // `LegacyActivationFrame` nor `active_source_function` is observable.
        let tracks_legacy_reflection =
            runtime_owned || !self.function_arguments_protocol.omits_legacy_reflection();
        let (previous_function, reflection, reusable_parameters) = if tracks_legacy_reflection {
            let callable = schema.reserve_gc_local(function).initialize(
                self.body_entry_locals()
                    .expect("source activation owns body-entry roles")
                    .function_object()
                    .expect("source activation owns an actual callable")
                    .load(schema, function),
                function,
            );
            let is_sloppy_ordinary = self.current_function_meta().is_some_and(|meta| {
                !meta.strict && meta.protocol() == FunctionProtocolIr::OrdinaryCallAndConstruct
            });
            let mapped_slots = if !runtime_owned
                && is_sloppy_ordinary
                && !self.has_body_chunk_plan()
                && self
                    .function_arguments_protocol
                    .pending_legacy_arguments()
                    .is_some()
            {
                self.reusable_mapped_parameter_slots()
            } else {
                None
            };
            if let Some(slots) = mapped_slots {
                let base = self.runtime_helper_base()?;
                let (frame, previous_function, environment) = schema
                    .call_helper(
                        crate::runtime_helpers::LegacyActivationEnterMappedArguments::new(
                            &callable,
                            self.current_environment(),
                        ),
                        base,
                        function,
                    )
                    .bind(schema, function);
                self.replace_current_environment(
                    environment.load(schema, function).nullable(),
                    function,
                );
                environment.clear(function);
                callable.clear(function);
                (Some(previous_function), Some(frame), Some(slots))
            } else {
                let previous_function = schema
                    .reserve_gc_local::<FunctionObject, Nullable>(function)
                    .initialize(schema.load_active_source_function(function), function);
                let reflection = if is_sloppy_ordinary {
                    let frame = schema
                        .reserve_gc_local(function)
                        .initialize(depth.legacy_frame(schema, function), function);
                    schema.field(LegacyActivationFrameSchema::CALLEE).write(
                        &frame,
                        GcOperand::nullable_reference(&callable, schema),
                        schema,
                        function,
                    );
                    schema.field(LegacyActivationFrameSchema::CALLER).write(
                        &frame,
                        GcOperand::reference(&previous_function, schema),
                        schema,
                        function,
                    );
                    Some(frame)
                } else {
                    None
                };
                schema.replace_active_source_function(&callable, function);
                callable.clear(function);
                (Some(previous_function), reflection, None)
            }
        } else {
            (None, None, None)
        };
        self.source_activation = Some(SourceActivation {
            depth,
            previous_function,
            reusable_parameters,
            deferred_arguments: self.function_arguments_protocol.pending_legacy_arguments(),
            reflection,
        });
        Ok(())
    }

    pub(crate) fn emit_publish_source_activation_arguments(
        &self,
        arguments: &GcLocal<ArgumentsObject>,
        function: &mut Function,
    ) {
        let Some(reflection) = self
            .source_activation
            .as_ref()
            .and_then(|owner| owner.reflection.as_ref())
        else {
            return;
        };
        let schema = self.runtime_schema();
        schema
            .field(LegacyActivationFrameSchema::MATERIALIZED)
            .write(
                reflection,
                GcOperand::nullable_reference(arguments, schema),
                schema,
                function,
            );
    }

    /// This emits restoration, without releasing the compile-time owner: a
    /// return in one branch must not retire locals needed by another branch.
    pub(crate) fn emit_leave_source_activation(&self, function: &mut Function) {
        let Some(owner) = &self.source_activation else {
            return;
        };
        let schema = self.runtime_schema();
        if let (Some(reflection), Some(previous_function), Some(plan), Some(slots)) = (
            &owner.reflection,
            &owner.previous_function,
            owner.deferred_arguments,
            owner.reusable_parameters,
        ) {
            if let Ok(base) = self.runtime_helper_base() {
                let mut unmapped_mask = 0u32;
                if let Some(actuals) = self
                    .body_entry_locals()
                    .and_then(|entry| entry.counted_local_arguments())
                {
                    for index in 0..actuals.lanes().len() {
                        if (plan.packed_slots() >> (index * 8)) & 0xff == 0 {
                            unmapped_mask |= 1u32 << index;
                        }
                    }
                }
                let spec = (slots.count() & 0xff) | (unmapped_mask << 8);
                schema.call_helper(
                    crate::runtime_helpers::LegacyActivationLeaveMappedArguments::new(
                        reflection,
                        previous_function,
                        crate::gc_types::GcIndex::Constant(spec),
                    ),
                    base,
                    function,
                );
                owner.depth.restore(function);
                return;
            }
        }
        if let Some(reflection) = &owner.reflection {
            schema.field(LegacyActivationFrameSchema::CALLEE).write(
                reflection,
                GcOperand::null(schema),
                schema,
                function,
            );
            schema.field(LegacyActivationFrameSchema::CALLER).write(
                reflection,
                GcOperand::null(schema),
                schema,
                function,
            );
            if let Some(plan) = owner.deferred_arguments {
                self.emit_retire_deferred_legacy_arguments(owner, reflection, plan, function);
            } else {
                schema
                    .field(LegacyActivationFrameSchema::MATERIALIZED)
                    .write(reflection, GcOperand::null(schema), schema, function);
            }
        }
        if let Some(previous_function) = &owner.previous_function {
            schema.replace_active_source_function(previous_function, function);
        }
        owner.depth.restore(function);
    }

    /// Outlined entry for Embeddable sloppy mapped-parameter functions:
    /// installs `active_source_function`, fetches/allocates the depth frame,
    /// records `CALLEE`/`CALLER`, and borrows the reusable parameter environment.
    pub(crate) fn compile_legacy_activation_enter_mapped_helper(
        &mut self,
    ) -> Result<Function, EmitError> {
        use crate::runtime_helpers::{
            HelperParameters, LegacyActivationEnterMappedParameters, RuntimeHelperId,
        };
        let mut f = self.begin_helper_body(RuntimeHelperId::LegacyActivationEnterMapped);
        let p = self.helper_parameters::<LegacyActivationEnterMappedParameters>(&mut f);
        let s = self.runtime_schema();
        let base = self.runtime_helper_base()?;
        let previous_function = s
            .reserve_gc_local::<FunctionObject, Nullable>(&mut f)
            .initialize(s.load_active_source_function(&mut f), &mut f);
        s.replace_active_source_function(&p.callable, &mut f);
        let frame = s
            .reserve_gc_local::<LegacyActivationFrame, crate::gc_types::NonNullable>(&mut f)
            .initialize(s.legacy_activation_frame_at_current_depth(&mut f), &mut f);
        s.field(LegacyActivationFrameSchema::CALLEE).write(
            &frame,
            GcOperand::nullable_reference(&p.callable, s),
            s,
            &mut f,
        );
        s.field(LegacyActivationFrameSchema::CALLER).write(
            &frame,
            GcOperand::reference(&previous_function, s),
            s,
            &mut f,
        );
        let environment = self.emit_borrow_mapped_parameter_environment_for_frame(
            &frame,
            &p.parent_environment,
            base,
            &mut f,
        );
        let _ = frame.load(s, &mut f);
        let _ = previous_function.load(s, &mut f);
        let _ = environment.load(s, &mut f);
        environment.clear(&mut f);
        frame.clear(&mut f);
        previous_function.clear(&mut f);
        p.release(&mut f);
        f.instruction(&Instruction::End);
        Ok(self.finish_function(f))
    }

    /// Outlined exit for Embeddable sloppy mapped-parameter functions:
    /// clears `CALLEE`/`CALLER`, retires deferred legacy arguments, returns
    /// the borrowed mapped parameter environment (clearing slots `0..(spec & 0xff)`
    /// and any unmapped inline lanes specified by `spec >> 8`), and restores
    /// `active_source_function`.
    pub(crate) fn compile_legacy_activation_leave_mapped_helper(
        &mut self,
    ) -> Result<Function, EmitError> {
        use crate::gc_types::{
            BindingCell, BindingCellSchema, BindingCellTable, DeclarativeEnvironmentSchema,
            EnvironmentSchema,
        };
        use crate::runtime_helpers::{
            HelperParameters, LegacyActivationLeaveMappedParameters, RuntimeHelperId,
        };
        use LegacyActivationFrameSchema as Frame;
        let mut f = self.begin_helper_body(RuntimeHelperId::LegacyActivationLeaveMapped);
        let p = self.helper_parameters::<LegacyActivationLeaveMappedParameters>(&mut f);
        let s = self.runtime_schema();
        s.field(Frame::CALLEE)
            .write(&p.frame, GcOperand::null(s), s, &mut f);
        s.field(Frame::CALLER)
            .write(&p.frame, GcOperand::null(s), s, &mut f);
        s.field(Frame::MATERIALIZED)
            .read(&p.frame, s, &mut f)
            .reference()
            .is_null(&mut f);
        f.likely(&Instruction::If(BlockType::Empty));
        s.field(Frame::HAS_RECIPE)
            .write(&p.frame, GcOperand::boolean(false), s, &mut f);
        let environment = s.reserve_gc_local(&mut f).initialize(
            s.field(Frame::REUSABLE_PARAMETER_ENVIRONMENT)
                .read(&p.frame, s, &mut f)
                .reference(),
            &mut f,
        );
        s.field(EnvironmentSchema::PARENT)
            .write(&environment, GcOperand::null(s), s, &mut f);
        s.field(EnvironmentSchema::DEFINING_REALM).write(
            &environment,
            GcOperand::null(s),
            s,
            &mut f,
        );
        let declarative = s.reserve_gc_local(&mut f).initialize(
            s.field(EnvironmentSchema::DECLARATIVE)
                .read(&environment, s, &mut f)
                .reference(),
            &mut f,
        );
        let cells = s.reserve_gc_local(&mut f).initialize(
            s.field(DeclarativeEnvironmentSchema::CELLS)
                .read(&declarative, s, &mut f)
                .reference(),
            &mut f,
        );
        declarative.clear(&mut f);
        environment.clear(&mut f);
        let slots = s.reserve_i32_local(&mut f);
        p.spec.load(&mut f);
        f.instruction(&Instruction::I32Const(0xff));
        f.instruction(&Instruction::I32And);
        slots.store(&mut f);
        let undef = s.reserve_eqref_local(&mut f);
        let _ = s.packed_undefined(&mut f);
        undef.store(&mut f);
        let cursor = s.reserve_i32_local(&mut f);
        cursor.set_constant(0, &mut f);
        f.instruction(&Instruction::Block(BlockType::Empty));
        let done = f.label_depth();
        f.instruction(&Instruction::Loop(BlockType::Empty));
        let next = f.label_depth();
        cursor.load(&mut f);
        slots.load(&mut f);
        f.instruction(&Instruction::I32GeU);
        f.branch_if_to_label(done);
        let cell = s.reserve_gc_local::<BindingCell, _>(&mut f).initialize(
            s.array_type::<BindingCellTable>()
                .read(&cells, cursor, s, &mut f)
                .reference(),
            &mut f,
        );
        s.field(BindingCellSchema::VALUE)
            .write(&cell, GcOperand::eq_reference(&undef), s, &mut f);
        s.field(BindingCellSchema::INITIALIZED)
            .write(&cell, GcOperand::boolean(false), s, &mut f);
        cell.clear(&mut f);
        cursor.load(&mut f);
        f.instruction(&Instruction::I32Const(1));
        f.instruction(&Instruction::I32Add);
        cursor.store(&mut f);
        f.branch_to_label(next);
        f.instruction(&Instruction::End);
        f.instruction(&Instruction::End);
        s.release_i32_local(cursor, &mut f);
        undef.release(&mut f);
        s.release_i32_local(slots, &mut f);
        cells.clear(&mut f);

        s.field(Frame::VECTOR)
            .read(&p.frame, s, &mut f)
            .reference()
            .is_null(&mut f);
        f.instruction(&Instruction::If(BlockType::Empty));
        let mask = s.reserve_i32_local(&mut f);
        p.spec.load(&mut f);
        f.instruction(&Instruction::I32Const(8));
        f.instruction(&Instruction::I32ShrU);
        mask.store(&mut f);
        mask.load(&mut f);
        f.instruction(&Instruction::If(BlockType::Empty));
        for (index, field) in [
            (0u32, Frame::ARG0_REF),
            (1u32, Frame::ARG1_REF),
            (2u32, Frame::ARG2_REF),
            (3u32, Frame::ARG3_REF),
            (4u32, Frame::ARG4_REF),
            (5u32, Frame::ARG5_REF),
        ] {
            mask.load(&mut f);
            f.instruction(&Instruction::I32Const(1 << index));
            f.instruction(&Instruction::I32And);
            f.instruction(&Instruction::If(BlockType::Empty));
            s.field(field)
                .write(&p.frame, GcOperand::null_eq(), s, &mut f);
            f.instruction(&Instruction::End);
        }
        f.instruction(&Instruction::End);
        s.release_i32_local(mask, &mut f);
        f.instruction(&Instruction::Else);
        s.field(Frame::VECTOR)
            .write(&p.frame, GcOperand::null(s), s, &mut f);
        f.instruction(&Instruction::End);

        f.instruction(&Instruction::Else);
        f.rarely_reached();
        s.field(Frame::MATERIALIZED)
            .write(&p.frame, GcOperand::null(s), s, &mut f);
        f.instruction(&Instruction::End);

        s.replace_active_source_function(&p.previous_function, &mut f);
        p.release(&mut f);
        f.instruction(&Instruction::End);
        Ok(self.finish_function(f))
    }
}
