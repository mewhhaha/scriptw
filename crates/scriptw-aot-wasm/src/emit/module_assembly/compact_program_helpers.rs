//! Select program-local array and literal helpers from the compilation plan.
use super::*;

pub(super) fn compile_compact_program_helpers<'a>(
    string_pool: &StringPool,
    function_metas: &FunctionMetaRegistry,
    helper_bodies: &mut BTreeMap<RuntimeHelperId, Function>,
    builder_for: impl Fn(RuntimeHelperId) -> FunctionBuilder<'a>,
) -> Result<(), EmitError> {
    helper_bodies.insert(
        RuntimeHelperId::ProgramEqPack,
        builder_for(RuntimeHelperId::ProgramEqPack).compile_program_eq_pack_helper()?,
    );
    helper_bodies.insert(
        RuntimeHelperId::ProgramEqUnpack,
        builder_for(RuntimeHelperId::ProgramEqUnpack).compile_program_eq_unpack_helper()?,
    );
    helper_bodies.insert(
        RuntimeHelperId::ProgramEqTruthy,
        builder_for(RuntimeHelperId::ProgramEqTruthy).compile_program_eq_truthy_helper()?,
    );
    let compact_array_body = if string_pool.has_compact_array_recipes() {
        let mut builder = builder_for(RuntimeHelperId::CompactArrayLiteral);
        builder.compile_compact_array_literal_helper()?
    } else {
        let mut body = Function::new(LocalDeclarations::from_types([]));
        body.instruction(&Instruction::Unreachable);
        body.instruction(&Instruction::End);
        body
    };
    helper_bodies.insert(RuntimeHelperId::CompactArrayLiteral, compact_array_body);
    let array_prototype_read = if function_metas.property_access.is_compact()
        && string_pool.has_intrinsic_property_layout(
            crate::intrinsics::IntrinsicPropertyLayoutId::ArrayPrototype,
        )? {
        let mut builder = builder_for(RuntimeHelperId::ArrayPrototypeDataRead);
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
        let body = if function_metas.property_access.is_compact()
            && (helper == RuntimeHelperId::LiteralAccessRuntime
                || string_pool.has_program_literals())
        {
            let mut builder = builder_for(helper);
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
    Ok(())
}
