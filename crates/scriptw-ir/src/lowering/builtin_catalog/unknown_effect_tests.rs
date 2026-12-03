use super::{flow_tests::with_lowerer, *};

#[test]
fn shared_unknown_effect_catalog_matches_row_writes_and_joins() {
    for (policy, dormant, delete_builtin) in [
        (HostSurfacePolicy::Product, false, false),
        (HostSurfacePolicy::Test262, true, false),
        (HostSurfacePolicy::Product, false, true),
    ] {
        with_lowerer(policy, |lowerer| {
            let mut initial = global_properties(policy);
            let function = |name| ValueInfo {
                kind: ValueKind::Function,
                possible_kinds: KindSet::from_kind(ValueKind::Function),
                heap_shape: None,
                function_targets: FunctionTargetKnowledge::exact(name),
            };
            initial.insert(
                MATH_NAME.to_owned(),
                GlobalPropertyInfo {
                    value_info: function("global-write".to_owned()),
                    proven_present: true,
                    configurable: true,
                    source: GlobalPropertySource::GlobalWrite,
                },
            );
            if dormant {
                forget_dormant_builtin_facts(&mut initial, policy);
            }
            if delete_builtin {
                initial.remove(JSON_NAME);
            }
            let mut bindings = VarBindings::default();
            for name in [MATH_NAME, "absent-script-var"] {
                bindings.insert(
                    name.to_owned(),
                    VarBindingInfo {
                        kind: ValueKind::Function,
                        possible_kinds: KindSet::from_kind(ValueKind::Function),
                        heap_shape: None,
                        function_targets: FunctionTargetKnowledge::exact("script-var".to_owned()),
                        is_script_global: true,
                        is_lexical_metadata: false,
                    },
                );
            }
            lowerer.current_owner_id = "nested-test".to_owned();
            lowerer.var_bindings = bindings.clone();
            lowerer.global_properties = initial.clone();
            lowerer.global_properties.discard_heap_shapes();
            lowerer.invalidate_all_possible_global_property_value_infos();
            lowerer.global_properties.forget_configurable_presence();
            let reference = std::mem::replace(&mut lowerer.global_properties, initial.clone());
            let reference_names = std::mem::take(&mut lowerer.invalidated_static_binding_names);
            let reference_nested = std::mem::take(&mut lowerer.nested_script_global_value_infos);
            let reference_bindings = std::mem::replace(&mut lowerer.var_bindings, bindings);

            lowerer.invalidate_unknown_global_facts();
            assert_eq!(lowerer.global_properties, reference);
            assert_eq!(lowerer.invalidated_static_binding_names, reference_names);
            assert!(lowerer
                .nested_script_global_value_infos
                .iter()
                .eq(reference_nested.iter()));
            assert!(lowerer.var_bindings.iter().eq(reference_bindings.iter()));
            assert!(lowerer.global_properties.same_baseline(&initial));
            assert_eq!(
                lowerer.merge_global_properties(&initial, &lowerer.global_properties),
                lowerer.merge_global_properties(&initial, &reference),
            );
        });
    }
}
