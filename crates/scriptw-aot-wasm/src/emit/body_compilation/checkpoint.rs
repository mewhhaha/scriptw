//! R owns nonblocking waiter polls and final diagnostics. Each entry supplies
//! its current program, realm, environment and pending completion.
use super::*;
use crate::runtime_helpers::{
    HelperParameters, ProgramCheckpointDiagnosticsArguments,
    ProgramCheckpointDiagnosticsParameters, ProgramWaiterPollArguments,
    ProgramWaiterPollParameters,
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
    pub(crate) fn emit_checkpoint_waiter_poll(
        &mut self,
        f: &mut Function,
    ) -> Result<(), EmitError> {
        if self.functions.agent_call_import_function_index().is_none()
            || self
                .functions
                .monotonic_clock_nanos_import_function_index()
                .is_none()
        {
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
        if self.functions.agent_call_import_function_index().is_none()
            || self
                .functions
                .monotonic_clock_nanos_import_function_index()
                .is_none()
        {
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
