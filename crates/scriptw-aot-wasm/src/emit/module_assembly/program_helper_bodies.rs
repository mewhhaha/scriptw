//! Body selection is independent of registration order; assembly still emits
//! the one RuntimeHelperId::ALL order for stable physical indices.
use super::*;

#[allow(clippy::too_many_arguments)]
pub(super) fn compile_program_helper_bodies(
    schema: &RuntimeSchema,
    string_pool: &StringPool,
    function_metas: &FunctionMetaRegistry,
    uses_heap: bool,
    runtime_bootstrap_plan: &RuntimeBootstrapPlan,
    runtime_helper_base: Option<crate::runtime_helpers::RuntimeHelperFunctionBase>,
    provided_hooks: ProvidedHooks,
    promise_rejection_policy: PromiseRejectionPolicy,
    helper_bodies: &mut BTreeMap<RuntimeHelperId, Function>,
) -> Result<(), EmitError> {
    let export = if function_metas
        .module_graph()
        .and_then(|graph| graph.module_entry())
        .is_some()
    {
        let mut builder = FunctionBuilder::new_runtime_operation_helper(
            schema,
            RuntimeHelperId::EmbeddingExport,
            string_pool,
            function_metas,
            uses_heap,
            runtime_bootstrap_plan.clone(),
            runtime_helper_base,
        );
        builder.compile_embedding_export()?
    } else {
        let mut body = Function::new(LocalDeclarations::from_types([]));
        body.instruction(&Instruction::Unreachable);
        body.instruction(&Instruction::End);
        body
    };
    helper_bodies.insert(RuntimeHelperId::EmbeddingExport, export);
    let mut checkpoint = FunctionBuilder::new_runtime_operation_helper(
        schema,
        RuntimeHelperId::EmbeddingCheckpoint,
        string_pool,
        function_metas,
        uses_heap,
        runtime_bootstrap_plan.clone(),
        runtime_helper_base,
    );
    helper_bodies.insert(
        RuntimeHelperId::EmbeddingCheckpoint,
        checkpoint.compile_embedding_checkpoint(promise_rejection_policy)?,
    );

    let mut depth_overflow = FunctionBuilder::new_runtime_operation_helper(
        schema,
        RuntimeHelperId::SourceDepthOverflow,
        string_pool,
        function_metas,
        uses_heap,
        runtime_bootstrap_plan.clone(),
        runtime_helper_base,
    );
    helper_bodies.insert(
        RuntimeHelperId::SourceDepthOverflow,
        depth_overflow.compile_source_depth_overflow_helper()?,
    );

    let compact_array_body = if string_pool.has_compact_array_recipes() {
        let mut builder = FunctionBuilder::new_runtime_operation_helper(
            schema,
            RuntimeHelperId::CompactArrayLiteral,
            string_pool,
            function_metas,
            uses_heap,
            runtime_bootstrap_plan.clone(),
            runtime_helper_base,
        );
        builder.compile_compact_array_literal_helper()?
    } else {
        let mut body = Function::new(LocalDeclarations::from_types([]));
        body.instruction(&Instruction::Unreachable);
        body.instruction(&Instruction::End);
        body
    };
    helper_bodies.insert(RuntimeHelperId::CompactArrayLiteral, compact_array_body);
    let array_prototype_read = if function_metas.property_access
        == ProgramPropertyAccess::SharedOutsideLoops
        && string_pool.has_intrinsic_property_layout(
            crate::intrinsics::IntrinsicPropertyLayoutId::ArrayPrototype,
        )? {
        let mut builder = FunctionBuilder::new_runtime_operation_helper(
            schema,
            RuntimeHelperId::ArrayPrototypeDataRead,
            string_pool,
            function_metas,
            uses_heap,
            runtime_bootstrap_plan.clone(),
            runtime_helper_base,
        );
        builder.compile_array_prototype_data_read_helper()?
    } else {
        let mut body = Function::new(LocalDeclarations::from_types([]));
        body.instruction(&Instruction::Unreachable);
        body.instruction(&Instruction::End);
        body
    };
    helper_bodies.insert(
        RuntimeHelperId::ArrayPrototypeDataRead,
        array_prototype_read,
    );
    for helper in [
        RuntimeHelperId::LiteralAccessRuntime,
        RuntimeHelperId::LiteralAccessProgram,
    ] {
        let body = if function_metas.property_access == ProgramPropertyAccess::SharedOutsideLoops
            && (helper == RuntimeHelperId::LiteralAccessRuntime
                || string_pool.has_program_literals())
        {
            let mut builder = FunctionBuilder::new_runtime_operation_helper(
                schema,
                helper,
                string_pool,
                function_metas,
                uses_heap,
                runtime_bootstrap_plan.clone(),
                runtime_helper_base,
            );
            match helper {
                RuntimeHelperId::LiteralAccessRuntime => {
                    builder.compile_runtime_literal_access_helper()?
                }
                RuntimeHelperId::LiteralAccessProgram => {
                    builder.compile_program_literal_access_helper()?
                }
                _ => unreachable!(),
            }
        } else {
            let mut body = Function::new(LocalDeclarations::from_types([]));
            body.instruction(&Instruction::Unreachable);
            body.instruction(&Instruction::End);
            body
        };
        helper_bodies.insert(helper, body);
    }
    for operation in crate::modules::ModuleRuntimeOperation::ALL {
        let body = if function_metas.module_graph().is_some() {
            let mut builder = FunctionBuilder::new_runtime_operation_helper(
                schema,
                operation.helper(),
                string_pool,
                function_metas,
                uses_heap,
                runtime_bootstrap_plan.clone(),
                runtime_helper_base,
            );
            builder.compile_module_runtime_operation(operation)?
        } else {
            // No trusted module operation may occur without its graph witness.
            // Keep indices stable without rooting unused async execution machinery.
            let mut body = Function::new(LocalDeclarations::from_types([]));
            body.instruction(&Instruction::Unreachable);
            body.instruction(&Instruction::End);
            body
        };
        helper_bodies.insert(operation.helper(), body);
    }
    for hook in ProgramHook::ALL {
        let body = if provided_hooks.provides(hook) {
            let mut builder = FunctionBuilder::new_runtime_operation_helper(
                schema,
                hook.helper(),
                string_pool,
                function_metas,
                uses_heap,
                runtime_bootstrap_plan.clone(),
                runtime_helper_base,
            );
            builder.compile_program_hook(hook)?
        } else {
            // No ProgramInstance field selects this absent body: keep the slot dense.
            let mut body = Function::new(LocalDeclarations::from_types([]));
            body.instruction(&Instruction::Unreachable);
            body.instruction(&Instruction::End);
            body
        };
        helper_bodies.insert(hook.helper(), body);
    }
    let mut initializer = FunctionBuilder::new_runtime_operation_helper(
        schema,
        RuntimeHelperId::InitializeInstanceElements,
        string_pool,
        function_metas,
        uses_heap,
        runtime_bootstrap_plan.clone(),
        runtime_helper_base,
    );
    helper_bodies.insert(
        RuntimeHelperId::InitializeInstanceElements,
        initializer.compile_initialize_instance_elements_hook()?,
    );
    let mut factory = FunctionBuilder::new_runtime_operation_helper(
        schema,
        RuntimeHelperId::NativeDirectEvalFactory,
        string_pool,
        function_metas,
        uses_heap,
        runtime_bootstrap_plan.clone(),
        runtime_helper_base,
    );
    helper_bodies.insert(
        RuntimeHelperId::NativeDirectEvalFactory,
        factory.compile_native_direct_eval_factory()?,
    );
    for helper in FunctionBuilder::VALUE_ARRAY_FACTORIES {
        let body = if function_metas.property_access == ProgramPropertyAccess::SharedOutsideLoops {
            let mut builder = FunctionBuilder::new_runtime_operation_helper(
                schema,
                helper,
                string_pool,
                function_metas,
                uses_heap,
                runtime_bootstrap_plan.clone(),
                runtime_helper_base,
            );
            builder.compile_value_array_factory(helper)
        } else {
            let mut body = Function::new(LocalDeclarations::from_types([]));
            body.instruction(&Instruction::Unreachable);
            body.instruction(&Instruction::End);
            body
        };
        helper_bodies.insert(helper, body);
    }
    Ok(())
}
