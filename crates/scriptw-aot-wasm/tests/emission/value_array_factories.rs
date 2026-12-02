use scriptw_aot_wasm::{ProfileMode, PromiseRejectionPolicy, RuntimeArtifactInputs};
use wasmparser::Operator;

use super::property_read_plans::{calls, Module};

#[test]
fn compact_source_packs_six_snapshots_locally_and_keeps_seven_inline() {
    let parsed = scriptw_front::parse(
        "function pack(fn, a, b, c, d, e, f, g) {
             const six = fn(a, b, c, d, e, f);
             return fn(six, b, c, d, e, f, g);
         } pack(globalThis.sink, 1, 2, 3, 4, 5, 6, 7);",
        scriptw_front::ParseOptions::script(),
    )
    .unwrap();
    let ir = scriptw_ir::lower(&parsed);
    for compact in [true, false] {
        let emitter = if compact {
            scriptw_aot_wasm::emit_compact_program_with_runtime_inputs
        } else {
            scriptw_aot_wasm::emit_with_intl_profile_and_runtime_inputs
        };
        let artifact = emitter(
            &ir,
            PromiseRejectionPolicy::default(),
            &scriptw_intl::IntlCompilationProfile::default(),
            RuntimeArtifactInputs::new(None),
            ProfileMode::None,
        )
        .unwrap();
        let module = Module::read(&artifact.bytes, true);
        let (_, pack) = module.named("js::pack#f0");
        assert!(pack
            .iter()
            .any(|op| matches!(op, Operator::ArrayNewFixed { array_size: 7, .. })));
        if !compact {
            assert!(crate::linked_bodies::module_bodies(&artifact.bytes)
                .iter()
                .all(|body| body.name != "helper::value_array_6"));
            assert!(pack
                .iter()
                .any(|op| matches!(op, Operator::ArrayNewFixed { array_size: 6, .. })));
            continue;
        }
        let (factory, factory_body) = module.named("helper::value_array_6");
        assert!(calls(pack, factory));
        assert_eq!(
            factory_body
                .iter()
                .filter(|op| matches!(op, Operator::ArrayNewFixed { array_size: 6, .. }))
                .count(),
            1
        );
    }
}
