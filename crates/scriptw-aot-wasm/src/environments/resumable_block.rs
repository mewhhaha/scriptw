use super::*;
use crate::gc_types::{InvocationFrame, InvocationFrameSchema};
use crate::runtime_helpers::{
    FrameReattachChildEnvironmentArguments, FrameReattachChildEnvironmentParameters,
    HelperParameters,
};

impl FunctionBuilder<'_> {
    pub(crate) fn emit_enter_resumable_lexical_environment(
        &mut self,
        environment: &LexicalEnvironmentIr,
        entry_state: u32,
        function: &mut Function,
    ) -> Result<(), EmitError> {
        match self
            .current_function_meta()
            .map(|meta| meta.protocol().execution_kind())
        {
            Some(FunctionExecutionKind::Async | FunctionExecutionKind::Generator) => {}
            Some(FunctionExecutionKind::AsyncGenerator)
                if self.checked_async_generator_environment_owner.is_some() => {}
            Some(FunctionExecutionKind::Ordinary | FunctionExecutionKind::AsyncGenerator)
            | None => {
                return Err(EmitError::unsupported(
                    "saved lexical environment requires a plain async function, generator or checked mixed region",
                ));
            }
        }
        let source_scope = self
            .checked_async_generator_environment_owner
            .is_some_and(|owner| !owner.is_region());
        let schema = self.runtime_schema();
        let resume_point = self.emit_resumable_resume_point(function)?;
        resume_point.load(function);
        schema.release_i32_local(resume_point, function);
        function.instruction(&Instruction::I32Const(entry_state as i32));
        function.instruction(&Instruction::I32Ne);
        if source_scope {
            // Unscoped Saved-chain states keep their original fresh allocation;
            // only scoped resumes past `entry_state` reattach the saved child.
            self.emit_checked_async_generator_scope_resume(function)?;
            function.instruction(&Instruction::I32And);
        }
        self.open_frame(ControlFrameKind::If, function);
        self.emit_reattach_saved_child_lexical_environment(function)?;
        function.instruction(&Instruction::Else);
        self.emit_allocate_lexical_environment_record(environment, function)?;
        self.pop_control(ControlFrameKind::If);
        function.instruction(&Instruction::End);
        self.begin_existing_lexical_environment_scope(environment);
        Ok(())
    }

    pub(crate) fn emit_enter_checked_async_generator_catch_environment(
        &mut self,
        environment: &LexicalEnvironmentIr,
        entry_state: u32,
        function: &mut Function,
    ) -> Result<(), EmitError> {
        let schema = self.runtime_schema();
        let scope_resume = schema.reserve_i32_local(function);
        self.emit_checked_async_generator_scope_resume(function)?;
        scope_resume.store(function);
        let resume_point = self.emit_resumable_resume_point(function)?;
        scope_resume.load(function);
        resume_point.load(function);
        schema.release_i32_local(resume_point, function);
        function.instruction(&Instruction::I32Const(entry_state as i32));
        function.instruction(&Instruction::I32Ne);
        function.instruction(&Instruction::I32And);
        self.open_frame(ControlFrameKind::If, function);
        self.emit_reattach_saved_child_lexical_environment(function)?;
        function.instruction(&Instruction::Else);
        // Either this is a scoped fresh catch entry (`scope_resume != 0`, and
        // `resume_point == entry_state` because reattach was false), or the
        // original unscoped Saved path which enters its catch record only on
        // Throw (a normal catch resume already owns the saved lexical chain).
        scope_resume.load(function);
        self.completion().kind().load(function);
        function.instruction(&Instruction::I32Const(CompletionKind::Throw.code() as i32));
        function.instruction(&Instruction::I32Eq);
        function.instruction(&Instruction::I32Or);
        self.open_frame(ControlFrameKind::If, function);
        self.emit_allocate_lexical_environment_record(environment, function)?;
        self.pop_control(ControlFrameKind::If);
        function.instruction(&Instruction::End);
        self.pop_control(ControlFrameKind::If);
        function.instruction(&Instruction::End);
        schema.release_i32_local(scope_resume, function);
        self.begin_existing_lexical_environment_scope(environment);
        Ok(())
    }

    /// Both checked source scopes and a retained foreign iteration use the
    /// original saved record whose parent is the reconstructed current scope.
    pub(crate) fn emit_reattach_saved_child_lexical_environment(
        &mut self,
        function: &mut Function,
    ) -> Result<(), EmitError> {
        let schema = self.runtime_schema();
        let entry = self
            .body_entry_locals()
            .expect("a resumable scope owns a callable entry");
        let frame = entry
            .resume_frame()
            .expect("a resumable scope owns a frame");
        let child = schema.call_helper(
            FrameReattachChildEnvironmentArguments::new(frame, self.current_environment()),
            self.runtime_helper_base()?,
            function,
        );
        self.replace_current_environment(schema.helper_reference_on_stack(child), function);
        Ok(())
    }

    pub(crate) fn compile_frame_reattach_child_environment_helper(
        &mut self,
    ) -> Result<Function, EmitError> {
        let mut function = self.begin_helper_body(RuntimeHelperId::FrameReattachChildEnvironment);
        let parameters =
            self.helper_parameters::<FrameReattachChildEnvironmentParameters>(&mut function);
        let schema = self.runtime_schema();
        // An inner block may own the saved record. Reattach this block's
        // existing child of `target_parent` before restoring its bindings.
        let saved = schema
            .reserve_gc_local::<Environment, Nullable>(&mut function)
            .initialize(
                schema
                    .struct_type::<InvocationFrame>()
                    .field(InvocationFrameSchema::LEXICAL_ENVIRONMENT)
                    .read(&parameters.frame, schema, &mut function)
                    .reference(),
                &mut function,
            );
        let parent = schema
            .reserve_gc_local::<Environment, Nullable>(&mut function)
            .initialize_null(schema, &mut function);
        self.open_frame(ControlFrameKind::Block, &mut function);
        self.open_frame(ControlFrameKind::Loop, &mut function);
        saved.load(schema, &mut function);
        function.instruction(&Instruction::RefIsNull);
        self.open_frame(ControlFrameKind::If, &mut function);
        function.instruction(&Instruction::Unreachable);
        self.pop_control(ControlFrameKind::If);
        function.instruction(&Instruction::End);
        parent.replace(
            schema
                .struct_type::<Environment>()
                .field(EnvironmentSchema::PARENT)
                .read(&saved, schema, &mut function)
                .reference(),
            &mut function,
        );
        parent.load(schema, &mut function);
        parameters.target_parent.load(schema, &mut function);
        function.instruction(&Instruction::RefEq);
        function.instruction(&Instruction::BrIf(1));
        saved.replace(parent.load(schema, &mut function), &mut function);
        function.instruction(&Instruction::Br(0));
        self.pop_control(ControlFrameKind::Loop);
        function.instruction(&Instruction::End);
        self.pop_control(ControlFrameKind::Block);
        function.instruction(&Instruction::End);
        saved.load(schema, &mut function);
        parent.clear(&mut function);
        saved.clear(&mut function);
        parameters.release(&mut function);
        function.instruction(&Instruction::End);
        Ok(self.finish_function(function))
    }
}
