//! R-only shared literal roots and one private literal/data image for every P.

use super::*;
use crate::data::{PooledLiteralDomain, PooledStringIndex};
use crate::gc_types::{GcIndex, ProgramInstanceImage, ProgramLiteralRoots, ProgramMetadataBytes};
use crate::runtime_helpers::{
    HelperParameters, LiteralAccessProgramArguments, LiteralAccessProgramParameters,
    LiteralAccessRuntimeArguments, LiteralAccessRuntimeParameters,
};
mod program_strings;
mod runtime_strings;

impl FunctionBuilder<'_> {
    /// Only genuine runtime constants and the shared Symbol tables are gated
    /// by R initialization. P publication has a separate unconditional producer.
    pub(in crate::emit) fn initialize_runtime_literal_roots(
        &self,
        function: &mut Function,
    ) -> Result<(), EmitError> {
        if !(self.is_main() || self.is_program_initialize()) || !self.uses_heap {
            return Ok(());
        }
        let schema = self.schema;
        schema.pooled_strings_initialized(function);
        function.instruction(&Instruction::I32Eqz);
        function.instruction(&Instruction::If(BlockType::Empty));
        schema.call_helper(
            crate::runtime_helpers::PooledStringsInitializeArguments::new(),
            self.runtime_helper_base()?,
            function,
        );
        function.instruction(&Instruction::End);
        Ok(())
    }

    /// The dedicated P bootstrap constructs resources before any source function.
    /// The checked image and both returned roots go directly to publish; no
    /// global P table or initialized bit can suppress a later P instance.
    pub(in crate::emit) fn produce_program_literal_roots<'image, 'pool>(
        &self,
        image: &'image ProgramInstanceImage<'pool>,
        function: &mut Function,
    ) -> Result<
        (
            ProgramLiteralRoots<'image, 'pool>,
            ProgramMetadataBytes<'image, 'pool>,
        ),
        EmitError,
    > {
        if !self.is_program_initialize() || !self.uses_heap {
            return Err(EmitError::unsupported(
                "P literal publication requires a linked heap program entry",
            ));
        }
        image.require_pool(self.strings)?;
        let literals = self.initialize_program_string_roots(image, function);
        let metadata = ProgramMetadataBytes::from_program_segment(self.schema, image, function);
        Ok((literals, metadata))
    }

    /// Both source literals and source-specific diagnostic strings use this
    /// route. Native R bodies resolve their R prefix without needing a P frame.
    pub(crate) fn emit_pooled_string_reference(
        &self,
        index: PooledStringIndex,
        function: &mut Function,
    ) -> Result<GcStackReference<StringValue>, EmitError> {
        let domain = self.strings.pooled_string_domain(index)?;
        let base = self.runtime_helper_base()?;
        if self.functions.property_access == ProgramPropertyAccess::SharedOutsideLoops {
            let result = match domain {
                PooledLiteralDomain::Runtime(index) => self.schema.call_helper(
                    LiteralAccessRuntimeArguments::new(GcIndex::Constant(index.ordinal())),
                    base,
                    function,
                ),
                PooledLiteralDomain::Program(index) => self.schema.call_helper(
                    LiteralAccessProgramArguments::new(
                        self.current_program(),
                        GcIndex::Literal(index),
                    ),
                    base,
                    function,
                ),
            };
            return Ok(self.schema.helper_reference_on_stack(result));
        }
        match domain {
            PooledLiteralDomain::Runtime(index) => {
                Ok(self.schema.pooled_string_reference(index, base, function))
            }
            PooledLiteralDomain::Program(index) => {
                Ok(self
                    .current_program()
                    .literal(self.schema, index, base, function))
            }
        }
    }

    /// Populate the bounded prefix from this P's own passive image. The hook
    /// publishes each result into the same table used by subsequent lazy reads.
    pub(crate) fn compile_program_literals_initialize_helper(
        &mut self,
    ) -> Result<Function, EmitError> {
        use crate::gc_types::ProgramLiteralResolveHook;
        use crate::runtime_helpers::{
            ProgramLiteralResolveArguments, ProgramLiteralsInitializeParameters,
        };
        let mut f = self.begin_helper_body(RuntimeHelperId::ProgramLiteralsInitialize);
        let p = self.helper_parameters::<ProgramLiteralsInitializeParameters>(&mut f);
        let schema = self.schema;
        // Count down so the parameter also serves as the ordinal. The caller
        // omits the entire call for an empty prefix.
        f.instruction(&Instruction::Block(BlockType::Empty));
        f.instruction(&Instruction::Loop(BlockType::Empty));
        p.count.load(&mut f);
        f.instruction(&Instruction::I32Eqz);
        f.instruction(&Instruction::BrIf(1));
        p.count.load(&mut f);
        f.instruction(&Instruction::I32Const(1));
        f.instruction(&Instruction::I32Sub);
        p.count.store(&mut f);
        self.emit_program_hook_dispatch::<ProgramLiteralResolveHook>(
            |_, hook, f| {
                schema.call_hook(hook, ProgramLiteralResolveArguments::new(p.count), f);
                f.instruction(&Instruction::Drop);
                Ok(())
            },
            |_, f| {
                f.instruction(&Instruction::Unreachable);
                Ok(())
            },
            &mut f,
        )?;
        f.instruction(&Instruction::Br(0));
        f.instruction(&Instruction::End);
        f.instruction(&Instruction::End);
        self.clear_entry_program(&mut f);
        p.release(&mut f);
        f.instruction(&Instruction::End);
        Ok(self.finish_function(f))
    }

    /// A direct P-local read of a shared R string, including its lazy resolver.
    pub(crate) fn compile_runtime_literal_access_helper(&mut self) -> Result<Function, EmitError> {
        let mut function = self.begin_helper_body(RuntimeHelperId::LiteralAccessRuntime);
        let parameters = self.helper_parameters::<LiteralAccessRuntimeParameters>(&mut function);
        let _ = self.schema.read_pooled_string_reference(
            parameters.ordinal.into(),
            self.runtime_helper_base()?,
            &mut function,
        );
        parameters.release(&mut function);
        function.instruction(&Instruction::End);
        Ok(self.finish_function(function))
    }

    /// The ordinal is relocated at the site and refers only to its supplied owner.
    pub(crate) fn compile_program_literal_access_helper(&mut self) -> Result<Function, EmitError> {
        let mut function = self.begin_helper_body(RuntimeHelperId::LiteralAccessProgram);
        let parameters = self.helper_parameters::<LiteralAccessProgramParameters>(&mut function);
        let _ = self.current_program().read_literal(
            self.schema,
            parameters.ordinal.into(),
            self.runtime_helper_base()?,
            &mut function,
        );
        self.clear_entry_program(&mut function);
        parameters.release(&mut function);
        function.instruction(&Instruction::End);
        Ok(self.finish_function(function))
    }
}
