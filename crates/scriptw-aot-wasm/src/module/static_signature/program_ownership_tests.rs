use super::*;

#[test]
fn callable_entry_program_operands_are_nonnull_and_follow_existing_semantic_slots() {
    use GcLayout as L;
    use StaticSignature as S;
    assert_eq!(S::JavaScriptFunction.parameter_count(), 7);
    assert_eq!(S::LocalArgumentsFunction.parameter_count(), 7);
    assert_eq!(S::CountedNarrowFunction.parameter_count(), 8);
    assert_eq!(S::WideLocalArgumentsFunction.parameter_count(), 13);
    assert_eq!(S::ExtendedLocalArgumentsFunction.parameter_count(), 17);
    for (signature, program_position, context_position, context_layout, expected_results) in [
        (
            S::JavaScriptFunction,
            6,
            5,
            L::RealmRecord,
            &EQREF_TYPES[..],
        ),
        (
            S::LocalArgumentsFunction,
            6,
            5,
            L::RealmRecord,
            &EQREF_TYPES[..],
        ),
        (
            S::CountedNarrowFunction,
            7,
            6,
            L::RealmRecord,
            &EQREF_TYPES[..],
        ),
        (
            S::WideLocalArgumentsFunction,
            12,
            11,
            L::RealmRecord,
            &EQREF_TYPES[..],
        ),
        (
            S::ExtendedLocalArgumentsFunction,
            16,
            15,
            L::RealmRecord,
            &EQREF_TYPES[..],
        ),
        (
            S::GeneratorFunction,
            7,
            4,
            L::GeneratorActivation,
            &COMPLETION_TYPES[..],
        ),
        (
            S::AsyncFunction,
            7,
            4,
            L::AsyncActivation,
            &COMPLETION_TYPES[..],
        ),
        (
            S::AsyncGeneratorFunction,
            7,
            4,
            L::AsyncGeneratorActivation,
            &COMPLETION_TYPES[..],
        ),
        (
            S::PreparedScript,
            12,
            11,
            L::DirectEvalExecutionContext,
            &COMPLETION_TYPES[..],
        ),
    ] {
        let parameters = signature.parameter_types();
        assert_eq!(parameters.len(), program_position + 1);
        assert!(matches!(
            parameters.last(),
            Some(Gc(L::ProgramInstance, NonNullable))
        ));
        assert!(matches!(parameters[context_position], Gc(layout, _) if layout == context_layout));
        assert_eq!(signature.result_types(), expected_results);
    }
}

#[test]
fn program_publication_and_host_source_compilation_have_distinct_result_domains() {
    assert!(StaticSignature::ProgramInitialize
        .parameter_types()
        .is_empty());
    assert!(matches!(
        StaticSignature::ProgramInitialize.result_types(),
        [Gc(GcLayout::ProgramInstance, NonNullable)]
    ));
    assert!(StaticSignature::Main.parameter_types().is_empty());
    assert_eq!(StaticSignature::Main.result_types(), &COMPLETION_TYPES);
    let host = StaticSignature::HostCompileDynamicFunction;
    assert!(matches!(
        host.parameter_types(),
        [
            I32,
            I32,
            I64,
            EqRef,
            Gc(GcLayout::ValueArray, NonNullable),
            Gc(GcLayout::FunctionContext, NonNullable),
            Gc(GcLayout::Environment, Nullable)
        ]
    ));
    assert_eq!(&host.result_types()[..5], &COMPLETION_TYPES);
    assert!(matches!(
        host.result_types()[5],
        Gc(GcLayout::StringValue, Nullable)
    ));
    assert_eq!(host.result_types().len(), 6);
}
