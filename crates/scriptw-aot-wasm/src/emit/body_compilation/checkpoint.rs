//! R runs the job checkpoint against the caller's completion, realm, environment and program.
use super::*;
use crate::runtime_helpers::{
    EmbeddingCheckpointParameters, HelperParameters, ProgramCheckpointDiagnosticsArguments,
    ProgramCheckpointDiagnosticsParameters, ProgramCheckpointRunArguments,
    ProgramCheckpointRunParameters, ProgramWaiterDrainArguments, ProgramWaiterDrainParameters,
    ProgramWaiterPollArguments, ProgramWaiterPollParameters,
};

/// Retained operations drain jobs without consuming the unhandled rejection queue.
#[derive(Clone, Copy)]
#[repr(u32)]
enum CheckpointMode {
    EmbeddingOperation = 0,
    EmbeddingCheckpoint,
    Main,
}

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

    pub(crate) fn compile_embedding_checkpoint(
        &mut self,
        policy: PromiseRejectionPolicy,
    ) -> Result<Function, EmitError> {
        let mut f = self.begin_helper_body(RuntimeHelperId::EmbeddingCheckpoint);
        let params = self.helper_parameters::<EmbeddingCheckpointParameters>(&mut f);
        self.replace_current_realm(&params.caller_execution_realm, &mut f);
        self.completion().initialize(&mut f);
        let module = self
            .functions
            .module_graph()
            .and_then(|graph| graph.module_entry())
            .is_some();
        self.runtime_schema().return_call_helper(
            ProgramCheckpointRunArguments::new(
                self.completion(),
                GcIndex::Constant(CheckpointMode::EmbeddingCheckpoint as u32),
                policy.checkpoint_operand(),
                GcIndex::Constant(u32::from(module)),
                &params.caller_execution_realm,
                self.current_environment(),
                self.current_program(),
            ),
            self.runtime_helper_base()?,
            &mut f,
        );
        self.clear_helper_execution_realm(&mut f);
        params.release(&mut f);
        f.instruction(&Instruction::End);
        Ok(self.finish_function(f))
    }

    /// Main's diagnostics observe the final completion, after the blocking drain
    /// and (for linked modules) adoption of the entry evaluation Promise.
    pub(super) fn emit_program_checkpoint_diagnostics(
        &mut self,
        policy: PromiseRejectionPolicy,
        f: &mut Function,
    ) -> Result<(), EmitError> {
        self.emit_program_checkpoint_call(CheckpointMode::Main, policy, self.has_entry_promise(), f)
    }

    /// The same linker witness governs initialization and settlement in main.
    pub(super) fn has_entry_promise(&self) -> bool {
        match scriptw_ir::ModuleEntryEvaluationIr::in_root_block(self.body)
            .map(|entry| entry.kind())
        {
            Some(scriptw_ir::ModuleEntryEvaluationKindIr::Promise) => true,
            None => false,
        }
    }

    pub(crate) fn emit_embedding_drain(&mut self, f: &mut Function) -> Result<(), EmitError> {
        self.emit_program_checkpoint_call(
            CheckpointMode::EmbeddingOperation,
            PromiseRejectionPolicy::Ignore,
            false,
            f,
        )
    }

    fn emit_program_checkpoint_call(
        &mut self,
        mode: CheckpointMode,
        policy: PromiseRejectionPolicy,
        module: bool,
        f: &mut Function,
    ) -> Result<(), EmitError> {
        let realm = self.emit_execution_realm(f);
        self.runtime_schema()
            .call_helper(
                ProgramCheckpointRunArguments::new(
                    self.completion(),
                    GcIndex::Constant(mode as u32),
                    policy.checkpoint_operand(),
                    GcIndex::Constant(u32::from(module)),
                    &realm,
                    self.current_environment(),
                    self.current_program(),
                ),
                self.runtime_helper_base()?,
                f,
            )
            .store(self.completion(), f);
        realm.clear(f);
        Ok(())
    }

    pub(crate) fn compile_program_checkpoint_run(&mut self) -> Result<Function, EmitError> {
        let mut f = self.begin_helper_body(RuntimeHelperId::ProgramCheckpointRun);
        let params = self.helper_parameters::<ProgramCheckpointRunParameters>(&mut f);
        self.completion().copy_from(&params.pending, &mut f);
        self.emit_finish_weak_job(&mut f)?;
        // Weak-job cleanup may use the working completion. The parameters
        // still root the exact five incoming lanes, including a pending Throw.
        self.completion().copy_from(&params.pending, &mut f);
        if self
            .functions
            .monotonic_clock_nanos_import_function_index()
            .is_some()
        {
            params.mode.load(&mut f);
            f.instruction(&Instruction::I32Const(CheckpointMode::Main as i32));
            f.instruction(&Instruction::I32Eq);
            self.open_frame(ControlFrameKind::If, &mut f);
            self.emit_blocking_checkpoint_jobs(&mut f)?;
            f.instruction(&Instruction::Else);
            // A waitAsync deadline can expire while the Promise job queue is empty.
            self.emit_checkpoint_waiter_poll(&mut f)?;
            self.emit_drain_promise_jobs(&mut f)?;
            self.emit_timer_checkpoint(false, &mut f)?;
            self.pop_control(ControlFrameKind::If);
            f.instruction(&Instruction::End);
        } else {
            self.emit_drain_promise_jobs(&mut f)?;
        }
        params.module_promise.load(&mut f);
        self.open_frame(ControlFrameKind::If, &mut f);
        self.emit_module_entry_checkpoint(
            scriptw_ir::ModuleEntryEvaluationKindIr::Promise,
            &mut f,
        )?;
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);
        params.mode.load(&mut f);
        self.open_frame(ControlFrameKind::If, &mut f);
        self.emit_checkpoint_diagnostics_if_needed(params.policy, &mut f)?;
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);
        self.completion().emit(&mut f);
        self.clear_helper_execution_realm(&mut f);
        params.release(&mut f);
        f.instruction(&Instruction::End);
        Ok(self.finish_function(f))
    }

    fn emit_checkpoint_diagnostics_if_needed(
        &mut self,
        policy: I32Local,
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
                    policy,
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
        if !self.is_pruned_runtime()
            || self.has_standard_builtin(StandardBuiltinId::PromiseConstructor)
        {
            params.policy.load(&mut f);
            self.open_frame(ControlFrameKind::If, &mut f);
            self.emit_report_unhandled_rejection(PromiseRejectionPolicy::FailRun, &mut f)?;
            f.instruction(&Instruction::Else);
            self.emit_report_unhandled_rejection(PromiseRejectionPolicy::Ignore, &mut f)?;
            self.pop_control(ControlFrameKind::If);
            f.instruction(&Instruction::End);
        }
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
        HOST_IMPORT_AGENT_CALL, HOST_IMPORT_MONOTONIC_CLOCK_NANOS, HOST_IMPORT_SLEEP_NANOS,
    };
    use crate::runtime_helpers::{HelperOwner, RuntimeHelperId};
    use crate::HOST_IMPORT_MODULE;
    use scriptw_front::{parse, ParseOptions};
    use wasmparser::{Parser, Payload, TypeRef};

    #[test]
    fn runtime_owns_scheduling_and_weak_job_checkpoint_imports() {
        let script = parse(
            "var callbacks = [setTimeout, Atomics.waitAsync];",
            ParseOptions::script(),
        )
        .unwrap();
        let artifact = crate::emit(&scriptw_ir::lower(&script)).unwrap();
        for helper in [
            RuntimeHelperId::ProgramCheckpointRun,
            RuntimeHelperId::ProgramTimerDrain,
            RuntimeHelperId::ProgramWaiterDrain,
        ] {
            assert_eq!(helper.owner(), HelperOwner::Runtime);
        }
        let checkpoint_imports = [
            crate::GcHostImport::WeakJobFinish.name(),
            crate::GcHostImport::FinalizationNextRegistry.name(),
            crate::GcHostImport::FinalizationTargetAlive.name(),
            HOST_IMPORT_AGENT_CALL,
            HOST_IMPORT_MONOTONIC_CLOCK_NANOS,
            HOST_IMPORT_SLEEP_NANOS,
        ];
        for (bytes, owns_drains) in [
            (artifact.runtime().unwrap().bytes(), true),
            (artifact.bytes.as_slice(), false),
        ] {
            let mut found = std::collections::BTreeSet::new();
            for payload in (|mut p: wasmparser::Parser| {
                p.set_features(crate::runtime_identity::required_wasm_features());
                p
            })(Parser::new(0))
            .parse_all(bytes)
            {
                if let Payload::ImportSection(imports) = payload.unwrap() {
                    for import in imports.into_imports() {
                        let import = import.unwrap();
                        if import.module == HOST_IMPORT_MODULE
                            && matches!(import.ty, TypeRef::Func(_) | TypeRef::FuncExact(_))
                            && checkpoint_imports.contains(&import.name)
                        {
                            found.insert(import.name);
                        }
                    }
                }
            }
            assert_eq!(
                found.len(),
                if owns_drains {
                    checkpoint_imports.len()
                } else {
                    0
                }
            );
        }
    }
}
