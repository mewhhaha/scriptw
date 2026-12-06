use super::*;

pub(super) fn compile(
    schema: &RuntimeSchema,
    strings: &StringPool,
    functions: &FunctionMetaRegistry,
    uses_heap: bool,
    bootstrap: &RuntimeBootstrapPlan,
    base: Option<crate::runtime_helpers::RuntimeHelperFunctionBase>,
) -> Result<BTreeMap<RuntimeHelperId, Function>, EmitError> {
    let mut bodies = BTreeMap::new();
    macro_rules! register {
        ($($helper:ident, $compile:ident);+ $(;)?) => {$({
            let mut builder = FunctionBuilder::new_runtime_operation_helper(
                schema,
                RuntimeHelperId::$helper,
                strings,
                functions,
                uses_heap,
                bootstrap.clone(),
                base,
            );
            bodies.insert(RuntimeHelperId::$helper, builder.$compile()?);
        })+};
    }

    macro_rules! register_if_builtin {
        ($($builtin:ident => $helper:ident, $compile:ident);+ $(;)?) => {$({
            if functions
                .metas()
                .contains_key(&scriptw_ir::StandardBuiltinId::$builtin.function_id())
            {
                let mut builder = FunctionBuilder::new_runtime_operation_helper(
                    schema,
                    RuntimeHelperId::$helper,
                    strings,
                    functions,
                    uses_heap,
                    bootstrap.clone(),
                    base,
                );
                bodies.insert(RuntimeHelperId::$helper, builder.$compile()?);
            } else {
                bodies.insert(RuntimeHelperId::$helper, stub_unreachable_helper());
            }
        })+};
    }

    register!(
        LegacyReflectionResolve, compile_legacy_reflection_resolve_helper;
        LegacyParameterEnvironmentAllocate, compile_legacy_parameter_environment_allocate_helper;
        ActivationEnvironment2, compile_activation_environment_2_helper;
        ActivationEnvironmentAllocate, compile_activation_environment_allocate_helper;
        ProgramLiteralsInitialize, compile_program_literals_initialize_helper;
        MainFunctionAllocate, compile_main_function_allocate_helper;
        ForOfArrayAcquire, compile_for_of_array_acquire_helper;
        ForOfDenseHoleRead, compile_for_of_dense_hole_read_helper;
        ForOfIteratorAcquire, compile_for_of_iterator_acquire_helper;
        ForOfIteratorStep, compile_for_of_iterator_step_helper;
        ArrayIndexedPublishDefaultData, compile_array_indexed_publish_default_data_helper;
        ArrayPackedJoin, compile_array_packed_join_helper;
        ArrayPackedPush1, compile_array_packed_push1_helper;
        ArrayPackedPush2, compile_array_packed_push2_helper;
        ArrayPackedPush3, compile_array_packed_push3_helper;
        ArrayIndexedPublish, compile_array_indexed_publish_helper;
        ArrayIndexedDelete, compile_array_indexed_delete_helper;
        LocalCall0, compile_local_call_0_helper;
        LocalCall1, compile_local_call_1_helper;
        LocalCall2, compile_local_call_2_helper;
        StringCoerceGuarded1, compile_string_coerce_guarded1_helper
    );
    register_if_builtin!(
        JsonStringify => JsonStringifyGuarded1, compile_json_stringify_guarded1_helper;
        JsonParse => JsonParseGuarded1, compile_json_parse_guarded1_helper;
        MapPrototypeGet => MapGetGuarded, compile_map_get_guarded_helper;
        MapPrototypeSet => MapSetGuarded, compile_map_set_guarded_helper;
        ObjectHasOwn => ObjectHasOwnGuarded2, compile_object_has_own_guarded2_helper;
        NumberIsInteger => NumberIsIntegerGuarded1, compile_number_is_integer_guarded1_helper;
        NumberIsFinite => NumberIsFiniteGuarded1, compile_number_is_finite_guarded1_helper;
        ArrayPrototypePush => ArrayGuardedPush1, compile_array_guarded_push1_helper;
        StringPrototypeIndexOf => StringGuardedIndexOf1, compile_string_guarded_index_of1_helper;
        StringPrototypeEndsWith => StringGuardedEndsWith1, compile_string_guarded_ends_with1_helper;
        StringPrototypeSplit => StringGuardedSplit1, compile_string_guarded_split1_helper;
        StringPrototypeSlice => StringGuardedSlice1, compile_string_guarded_slice1_helper;
        StringPrototypeSlice => StringGuardedSlice2, compile_string_guarded_slice2_helper;
        StringPrototypeTrim => StringGuardedTrim0, compile_string_guarded_trim0_helper;
        StringPrototypeToLowerCase => StringGuardedToLowerCase0, compile_string_guarded_to_lower_case0_helper;
        DecodeUriComponent => DecodeUriComponentPlusToSpace, compile_decode_uri_component_plus_to_space_helper
    );
    Ok(bodies)
}
