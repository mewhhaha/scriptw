//! R owns timer and waiter drains, nonblocking polls and final diagnostics. Each entry supplies
//! its current program, realm, environment and pending completion.
use super::*;
use crate::runtime_helpers::{
    HelperParameters, ProgramCheckpointDiagnosticsArguments,
    ProgramCheckpointDiagnosticsParameters, ProgramWaiterDrainArguments,
    ProgramWaiterDrainParameters, ProgramWaiterPollArguments, ProgramWaiterPollParameters,
};

impl PromiseRejectionPolicy {
    const fn checkpoint_operand(self) -> GcIndex {
        GcIndex::Constant(match self {
            Self::Ignore => 0,
            Self::FailRun => 1,
        })
    }
}

impl FunctionBuilder<'_> {
    fn has_waiter_scheduling_imports(&self) -> bool {
        self.functions.agent_call_import_function_index().is_some()
            && self
                .functions
                .monotonic_clock_nanos_import_function_index()
                .is_some()
    }

    pub(crate) fn emit_checkpoint_waiter_drain(
        &mut self,
        f: &mut Function,
    ) -> Result<I32Local, EmitError> {
        if !self.has_waiter_scheduling_imports() {
            return Err(EmitError::unsupported(
                "waitAsync drain requires agent and monotonic clock imports",
            ));
        }
        let schema = self.runtime_schema();
        let progressed = schema.reserve_i32_local(f);
        progressed.set_constant(0, f);
        let done = self.open_frame(ControlFrameKind::Block, f);
        let head = schema.load_atomics_async_waiter_queue(RuntimeQueueEnd::Head, f);
        head.load(schema, f).is_null(f);
        head.clear(f);
        self.emit_branch_if_to_target(done, f);
        let realm = self.emit_execution_realm(f);
        schema
            .call_helper(
                ProgramWaiterDrainArguments::new(
                    self.completion(),
                    &realm,
                    self.current_environment(),
                    self.current_program(),
                ),
                self.runtime_helper_base()?,
                f,
            )
            .store(progressed, f);
        realm.clear(f);
        self.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);
        Ok(progressed)
    }

    pub(crate) fn compile_program_waiter_drain(&mut self) -> Result<Function, EmitError> {
        let mut f = self.begin_helper_body(RuntimeHelperId::ProgramWaiterDrain);
        if self.has_waiter_scheduling_imports() {
            let params = self.helper_parameters::<ProgramWaiterDrainParameters>(&mut f);
            self.completion().copy_from(&params.pending, &mut f);
            let progressed = self.emit_blocking_waiter_drain_inner(&mut f)?;
            progressed.load(&mut f);
            self.runtime_schema().release_i32_local(progressed, &mut f);
            self.clear_helper_execution_realm(&mut f);
            params.release(&mut f);
        } else {
            f.instruction(&Instruction::Unreachable);
        }
        f.instruction(&Instruction::End);
        Ok(self.finish_function(f))
    }

    pub(crate) fn emit_checkpoint_waiter_poll(
        &mut self,
        f: &mut Function,
    ) -> Result<(), EmitError> {
        if !self.has_waiter_scheduling_imports() {
            return Ok(());
        }
        let schema = self.runtime_schema();
        let done = self.open_frame(ControlFrameKind::Block, f);
        let head = schema.load_atomics_async_waiter_queue(RuntimeQueueEnd::Head, f);
        head.load(schema, f).is_null(f);
        head.clear(f);
        self.emit_branch_if_to_target(done, f);
        let realm = self.emit_execution_realm(f);
        schema.call_helper(
            ProgramWaiterPollArguments::new(
                self.completion(),
                &realm,
                self.current_environment(),
                self.current_program(),
            ),
            self.runtime_helper_base()?,
            f,
        );
        realm.clear(f);
        self.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);
        Ok(())
    }

    pub(crate) fn compile_program_waiter_poll(&mut self) -> Result<Function, EmitError> {
        let mut f = self.begin_helper_body(RuntimeHelperId::ProgramWaiterPoll);
        if !self.has_waiter_scheduling_imports() {
            // Callers gate polling on scheduling imports. Keep the R slot dense.
            f.instruction(&Instruction::Unreachable);
            f.instruction(&Instruction::End);
            return Ok(self.finish_function(f));
        }
        let params = self.helper_parameters::<ProgramWaiterPollParameters>(&mut f);
        // The caller retains its completion throughout the poll. Start with
        // the same pending completion that the inline operation would see.
        self.completion().copy_from(&params.pending, &mut f);
        self.emit_poll_atomics_wait_async_timeouts(&mut f)?;
        self.clear_helper_execution_realm(&mut f);
        params.release(&mut f);
        f.instruction(&Instruction::End);
        Ok(self.finish_function(f))
    }

    pub(crate) fn emit_program_checkpoint_diagnostics(
        &mut self,
        policy: PromiseRejectionPolicy,
        f: &mut Function,
    ) -> Result<(), EmitError> {
        let schema = self.runtime_schema();
        self.completion().kind().load(f);
        f.instruction(&Instruction::I32Const(CompletionKind::Throw.code() as i32));
        f.instruction(&Instruction::I32Eq);
        let queue = schema.load_unhandled_promise_queue(RuntimeQueueEnd::Head, f);
        queue.load(schema, f).is_null(f);
        queue.clear(f);
        f.instruction(&Instruction::I32Eqz);
        f.instruction(&Instruction::I32Or);
        self.open_frame(ControlFrameKind::If, f);
        let realm = self.emit_execution_realm(f);
        schema
            .call_helper(
                ProgramCheckpointDiagnosticsArguments::new(
                    self.completion(),
                    policy.checkpoint_operand(),
                    &realm,
                    self.current_environment(),
                    self.current_program(),
                ),
                self.runtime_helper_base()?,
                f,
            )
            .store(self.completion(), f);
        realm.clear(f);
        f.instruction(&Instruction::Else);
        self.emit_clear_throw_diagnostic(ThrowDiagnosticRole::ConstructorName, f);
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);
        Ok(())
    }

    pub(crate) fn compile_program_checkpoint_diagnostics(&mut self) -> Result<Function, EmitError> {
        let mut f = self.begin_helper_body(RuntimeHelperId::ProgramCheckpointDiagnostics);
        let params = self.helper_parameters::<ProgramCheckpointDiagnosticsParameters>(&mut f);
        self.completion().copy_from(&params.pending, &mut f);
        params.policy.load(&mut f);
        self.open_frame(ControlFrameKind::If, &mut f);
        self.emit_report_unhandled_rejection(PromiseRejectionPolicy::FailRun, &mut f)?;
        f.instruction(&Instruction::Else);
        self.emit_report_unhandled_rejection(PromiseRejectionPolicy::Ignore, &mut f)?;
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);
        self.emit_capture_final_throw_constructor_name(&mut f)?;
        self.completion().emit(&mut f);
        self.clear_helper_execution_realm(&mut f);
        params.release(&mut f);
        f.instruction(&Instruction::End);
        Ok(self.finish_function(f))
    }
}

#[cfg(test)]
mod tests {
    use crate::module::{
        HOST_IMPORT_AGENT_CALL, HOST_IMPORT_MODULE, HOST_IMPORT_MONOTONIC_CLOCK_NANOS,
        HOST_IMPORT_SLEEP_NANOS,
    };
    use crate::runtime_helpers::{HelperOwner, RuntimeHelperId};
    use scriptw_front::{parse, ParseOptions};
    use wasmparser::{Parser, Payload, TypeRef};

    #[test]
    fn program_with_scheduling_has_no_inline_host_clock_sleep_or_waiter_poll() {
        let script = parse(
            "var callbacks = [setTimeout, Atomics.waitAsync];",
            ParseOptions::script(),
        )
        .unwrap();
        let artifact = crate::emit(&scriptw_ir::lower(&script)).unwrap();
        for helper in [
            RuntimeHelperId::ProgramTimerDrain,
            RuntimeHelperId::ProgramWaiterDrain,
        ] {
            assert_eq!(helper.owner(), HelperOwner::Runtime);
        }
        let scheduling = [
            HOST_IMPORT_AGENT_CALL,
            HOST_IMPORT_MONOTONIC_CLOCK_NANOS,
            HOST_IMPORT_SLEEP_NANOS,
        ];
        for (bytes, owns_drains) in [
            (artifact.runtime().unwrap().bytes(), true),
            (artifact.bytes.as_slice(), false),
        ] {
            let mut found = std::collections::BTreeSet::new();
            for payload in Parser::new(0).parse_all(bytes) {
                if let Payload::ImportSection(imports) = payload.unwrap() {
                    for import in imports.into_imports() {
                        let import = import.unwrap();
                        if import.module == HOST_IMPORT_MODULE
                            && matches!(import.ty, TypeRef::Func(_) | TypeRef::FuncExact(_))
                            && scheduling.contains(&import.name)
                        {
                            found.insert(import.name);
                        }
                    }
                }
            }
            assert_eq!(found.len(), if owns_drains { scheduling.len() } else { 0 });
        }
    }
}
