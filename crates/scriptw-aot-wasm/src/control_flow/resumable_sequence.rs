//! Statement gates consume the actual typed body activation.

use super::*;
use crate::function_entry::ResumableEntryLocals;
use crate::gc_types::I32Local;

impl FunctionBuilder<'_> {
    pub(crate) fn emit_load_resumable_resume_point(
        &self,
        function: &mut Function,
    ) -> Result<(), EmitError> {
        let point = self
            .body_entry_locals()
            .and_then(|entry| entry.resume_point())
            .ok_or_else(|| {
                EmitError::unsupported(
                    "compiler invariant: resumable statement has no body activation",
                )
            })?;
        point.load(function);
        Ok(())
    }

    pub(crate) fn emit_resumable_resume_point(
        &self,
        function: &mut Function,
    ) -> Result<I32Local, EmitError> {
        let schema = self.runtime_schema();
        let cached = self
            .body_entry_locals()
            .and_then(|entry| entry.resume_point())
            .ok_or_else(|| {
                EmitError::unsupported(
                    "compiler invariant: resumable statement has no body activation",
                )
            })?;
        let point = schema.reserve_i32_local(function);
        cached.load(function);
        point.store(function);
        Ok(point)
    }

    pub(crate) fn compile_resumable_statement_sequence(
        &mut self,
        statements: &[StatementIr],
        entry_state: u32,
        function: &mut Function,
    ) -> Result<(), EmitError> {
        let generator = match self
            .body_entry_locals()
            .and_then(|entry| entry.resume_activation())
            .ok_or_else(|| {
                EmitError::unsupported(
                    "compiler invariant: resumable sequence has no source activation",
                )
            })? {
            ResumableEntryLocals::Generator(_) => true,
            ResumableEntryLocals::Async(_) | ResumableEntryLocals::AsyncGenerator(_) => false,
        };
        self.emit_generator_statement_list_entry(entry_state, function)?;
        let mut segment_state = entry_state;
        let mut index = 0;
        while index < statements.len() {
            let statement = &statements[index];
            let (statement_entry, statement_exit) = if generator {
                (
                    Self::generator_statement_entry_state(statement),
                    Self::generator_statement_exit_state(statement),
                )
            } else {
                (
                    Self::async_statement_entry_state(statement),
                    Self::async_statement_exit_state(statement),
                )
            };
            if let Some(exit) = statement_exit {
                if statement_entry != Some(segment_state) {
                    return Err(EmitError::unsupported(
                        "compiler invariant: resumable statement does not continue its preceding segment"));
                }
                self.compile_statement(statement, function)?;
                segment_state = exit;
                index += 1;
            } else {
                let run_start = index;
                index += 1;
                while index < statements.len() {
                    let next_exit = if generator {
                        Self::generator_statement_exit_state(&statements[index])
                    } else {
                        Self::async_statement_exit_state(&statements[index])
                    };
                    if next_exit.is_some() {
                        break;
                    }
                    index += 1;
                }
                self.emit_resumable_state_equals(segment_state, function)?;
                self.open_frame(ControlFrameKind::If, function);
                for stmt in &statements[run_start..index] {
                    self.compile_statement(stmt, function)?;
                }
                self.pop_control(ControlFrameKind::If);
                function.instruction(&Instruction::End);
            }
        }
        Ok(())
    }
}
