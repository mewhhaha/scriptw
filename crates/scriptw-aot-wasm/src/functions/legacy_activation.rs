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
    previous_function: GcLocal<FunctionObject, Nullable>,
    reflection: Option<GcLocal<LegacyActivationFrame>>,
    deferred_arguments: Option<crate::arguments_protocol::DeferredLegacyArgumentsPlan>,
    reusable_parameters: Option<parameter_environment::ReusableParameterSlots>,
}

impl SourceActivation {
    pub(crate) fn clear(self, function: &mut Function) {
        if let Some(reflection) = self.reflection {
            reflection.clear(function);
        }
        self.previous_function.clear(function);
        self.depth.clear(function);
    }
}

impl FunctionBuilder<'_> {
    /// The one Throw of every rejected source entry, outlined from each
    /// source body's depth guard: a RangeError of the rejected body's
    /// execution Realm, returned as that body's Throw completion. The body
    /// tail-calls it before any parameter, activation or reflection effect.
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
        overflow.emit(&mut function);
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
            if runtime_owned {
                let overflow = schema.reserve_completion(function);
                self.emit_throw_runtime_error(
                    NativeErrorKind::RangeError,
                    RuntimeErrorMessage::MAXIMUM_SOURCE_CALL_STACK_SIZE_EXCEEDED,
                    &overflow,
                    function,
                )?;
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
        let callable = schema.reserve_gc_local(function).initialize(
            self.body_entry_locals()
                .expect("source activation owns body-entry roles")
                .function_object()
                .expect("source activation owns an actual callable")
                .load(schema, function),
            function,
        );
        let previous_function = schema
            .reserve_gc_local::<FunctionObject, Nullable>(function)
            .initialize(schema.load_active_source_function(function), function);
        let reflection = if (runtime_owned
            || !self.function_arguments_protocol.omits_legacy_reflection())
            && self.current_function_meta().is_some_and(|meta| {
                !meta.strict && meta.protocol() == FunctionProtocolIr::OrdinaryCallAndConstruct
            }) {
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
        self.source_activation = Some(SourceActivation {
            depth,
            previous_function,
            reusable_parameters: None,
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
        if let Some(reflection) = &owner.reflection {
            if let Some(count) = owner.reusable_parameters {
                self.emit_return_mapped_parameter_environment(reflection, count, function);
            }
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
            schema
                .field(LegacyActivationFrameSchema::MATERIALIZED)
                .write(reflection, GcOperand::null(schema), schema, function);
            if let Some(plan) = owner.deferred_arguments {
                self.emit_clear_legacy_recipe(reflection, function);
                if self
                    .body_entry_locals()
                    .is_some_and(|entry| entry.counted_local_arguments().is_some())
                {
                    self.emit_clear_legacy_lanes(reflection, plan.packed_slots(), function);
                }
            }
        }
        schema.replace_active_source_function(&owner.previous_function, function);
        owner.depth.restore(function);
    }
}
