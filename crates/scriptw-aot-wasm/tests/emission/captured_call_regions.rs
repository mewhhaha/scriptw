//! Real dynamic closures fuse only inside a fully guarded numeric region.
use crate::{
    property_read_plans::Module,
    scalar_masked_rows::{loops, read_only},
};
use scriptw_aot_wasm::{emit, emit_with_rooted_snapshot, GcSnapshotLayout, PromiseRejectionPolicy};
use scriptw_front::{parse, ParseOptions};
use scriptw_ir::lower;
use wasmparser::{Operator, Validator, WasmFeatures};

#[test]
fn unchanged_captured_call_programs_have_scalar_loops_and_real_call_fallbacks() {
    std::thread::Builder::new().name("captured-call-regions".into()).stack_size(64 * 1024 * 1024).spawn(|| {
        for (source, alias_comparisons) in [(include_str!("fixtures/numeric_body_args_unused.mjs"), 0), (include_str!("../fixtures/strict_arguments_observed.js"), 0), (include_str!("fixtures/numeric_body_frame_compact.mjs"), 8)] {
            let ir = lower(&parse(source, ParseOptions::module()).unwrap());
            assert!(ir.is_wasm_supported(), "{:?}", ir.diagnostics);
            let artifact = emit(&ir).unwrap();
            for bytes in [artifact.bytes.as_slice(), artifact.runtime().unwrap().bytes()] {
                Validator::new_with_features(WasmFeatures::all()).validate_all(bytes).unwrap();
            }
            let p = Module::read(&artifact.bytes, true);
            let (_, body) = p.named("js::run#");
            assert!(loops(body).iter().any(|body| read_only(body)
                && body.iter().any(|op| matches!(op, Operator::F64Add))
                && body.iter().any(|op| matches!(op, Operator::ArrayGet { .. }))),
                "an actual captured-call loop must have a projected scalar body with no calls, allocation or heap writes");
            let region = loops(body).into_iter().find(|body| read_only(body)
                && body.iter().any(|op| matches!(op, Operator::ArrayGet { .. }))
                && body.iter().any(|op| matches!(op, Operator::F64Add))).unwrap();
            assert_eq!(region.windows(3).filter(|ops| matches!(ops,
                [Operator::LocalGet { .. }, Operator::LocalGet { .. }, Operator::I32Eq])).count(), alias_comparisons,
                "only cross-site captures need a per-write alias comparison; inactive source alternatives cannot alias");
            assert!(body.iter().any(|op| matches!(op, Operator::CallRef { .. })), "the original dynamic call still owns every declined entry");
            assert!(body.iter().any(|op| matches!(op, Operator::RefEq)), "actual cell/callable identities guard aliases and code ownership");
        }
    }).unwrap().join().unwrap();
}

#[test]
fn observed_arguments_and_uncovered_forwarding_switches_keep_source_calls() {
    std::thread::Builder::new()
        .name("captured-call-controls".into())
        .stack_size(64 * 1024 * 1024)
        .spawn(|| {
            let original = include_str!("fixtures/numeric_body_args_unused.mjs");
            // Literal-index and length reads are projected; the object itself
            // and computed keys are not.
            let observed = original.replace(
                "var original = value;",
                "var original = arguments[index & 1];",
            );
            let frame = include_str!("fixtures/numeric_body_frame_compact.mjs");
            let mut branches = String::from("switch(index & 511) {");
            for index in 0..256 {
                branches.push_str(&format!("case {index}: return steps[{}](row);", index & 1));
            }
            branches.push('}');
            let large = frame.replace("return steps[index & 1](row);", &branches);
            assert_ne!(original, observed);
            assert_ne!(frame, large);
            for source in [observed, large] {
                let ir = lower(&parse(&source, ParseOptions::module()).unwrap());
                let artifact = emit(&ir).unwrap();
                let p = Module::read(&artifact.bytes, true);
                let (_, body) = p.named("js::run#");
                assert!(
                    !loops(body).iter().any(|body| read_only(body)
                        && body.iter().any(|op| matches!(op, Operator::F64Add))
                        && body
                            .iter()
                            .any(|op| matches!(op, Operator::ArrayGet { .. }))),
                    "argument observers and possible implicit returns keep the original call"
                );
            }
        })
        .unwrap()
        .join()
        .unwrap();
}

#[test]
fn dense_forwarding_switches_share_two_captured_call_bodies() {
    std::thread::Builder::new()
        .name("captured-call-switches".into())
        .stack_size(64 * 1024 * 1024)
        .spawn(|| {
            let frame = include_str!("fixtures/numeric_body_frame_compact.mjs");
            for count in [32, 128, 512] {
                let mut branches = format!("switch(index & {}) {{", count - 1);
                for index in 0..count {
                    use std::fmt::Write as _;
                    write!(branches, "case {index}: return steps[{}](row);", index & 1).unwrap();
                }
                branches.push('}');
                let source = frame.replace("return steps[index & 1](row);", &branches);
                let ir = lower(&parse(&source, ParseOptions::module()).unwrap());
                let artifact = emit(&ir).unwrap();
                Validator::new_with_features(WasmFeatures::all())
                    .validate_all(&artifact.bytes)
                    .unwrap();
                let program = Module::read(&artifact.bytes, true);
                let (_, body) = program.named("js::run#");
                assert!(
                    loops(body).into_iter().any(|region| {
                        read_only(region)
                            && !region
                                .iter()
                                .any(|op| matches!(op, Operator::BrTable { .. }))
                            && region.windows(4).any(|window| {
                                matches!(
                                    window,
                                    [
                                        Operator::I32Const { value: 1 },
                                        Operator::I32And,
                                        Operator::BrIf { relative_depth: 1 },
                                        Operator::Br { relative_depth: 0 },
                                    ]
                                )
                            })
                    }),
                    "the scalar loop dispatches directly to the two distinct method bodies"
                );
                assert!(body.iter().any(|op| matches!(op, Operator::CallRef { .. })));
            }
        })
        .unwrap()
        .join()
        .unwrap();
}

#[test]
fn call_domains_remove_only_redundant_number_modulo_and_singleton_dispatch() {
    std::thread::Builder::new()
        .name("captured-call-domains".into())
        .stack_size(64 * 1024 * 1024)
        .spawn(|| {
            for (step, modulo, branches) in [
                (
                    "tick=row.x|0;var value=tick;value=(value+3)|0;return (value+tick)|0;",
                    1,
                    0,
                ),
                (
                    "var value=row.x|0;if(row.x<0)value=row.x>>>0;return (value+1)|0;",
                    3,
                    1,
                ),
                (
                    "tick=row.x|0;if(row.y<0)tick=row.y;return (tick+1)|0;",
                    2,
                    1,
                ),
            ] {
                let source = format!(
                    "var rows,step;export function prepare(input){{rows=[{{x:input,y:input}},{{x:2,y:3}},{{x:4,y:5}},{{x:6,y:7}}];var tick=input;step=function(row){{{step}}};}}export function run(){{var sum=0;for(var i=0;i<32;i++)sum+=step(rows[i&3]);return sum;}}"
                );
                let ir = lower(&parse(&source, ParseOptions::module()).unwrap());
                let artifact = emit(&ir).unwrap();
                Validator::new_with_features(WasmFeatures::all())
                    .validate_all(&artifact.bytes)
                    .unwrap();
                let p = Module::read(&artifact.bytes, true);
                let (_, body) = p.named("js::run#");
                let regions: Vec<_> = loops(body)
                    .into_iter()
                    .filter(|body| {
                        read_only(body)
                            && body.iter().any(|op| matches!(op, Operator::ArrayGet { .. }))
                            && body.iter().any(|op| matches!(op, Operator::I32Or))
                    })
                    .collect();
                // Each retained full ToUint32 first takes its saturating
                // truncation below 2^63, one branch of its own.
                assert!(regions.iter().any(|region| {
                    region.iter().filter(|op| matches!(op, Operator::F64Floor)).count() == modulo
                        && region.iter().filter(|op| matches!(op, Operator::If { .. })).count()
                            == branches + modulo
                }), "the ordered Number path keeps only source branches and required conversions: {step}");
                assert!(body.iter().any(|op| matches!(op, Operator::CallRef { .. })));
            }
        })
        .unwrap()
        .join()
        .unwrap();
}

#[test]
fn nested_projection_precedes_both_loops_and_publishes_captures_afterward() {
    std::thread::Builder::new()
        .name("captured-call-nested-projection".into())
        .stack_size(64 * 1024 * 1024)
        .spawn(|| {
            let fixture = include_str!("fixtures/numeric_body_frame_compact.mjs");
            let (setup, _) = fixture.split_once("export function run()").unwrap();
            let source = format!(
                "{setup}{}",
                r#"
export function closed(seed) {
    var sum = seed, i = -1;
    for (var call = 1; call < 4; call++) {
        for (var i = 3; i < 128; i++) sum += frame(i, rows[i & 63]);
    }
    return sum + i + call;
}
export function zeroOuter(seed) {
    var sum = seed, i = -1;
    for (var call = 1; call < 1; call++) {
        for (var i = 3; i < 128; i++) sum += frame(i, rows[i & 63]);
    }
    return sum + i + call;
}
export function zeroInner(seed) {
    var sum = seed, i = -1;
    for (var call = 1; call < 4; call++) {
        for (var i = 3; i < 3; i++) sum += frame(i, rows[i & 63]);
    }
    return sum + i + call;
}
export function mutatesRows(seed) {
    var sum = seed;
    for (var call = 1; call < 4; call++) {
        for (var i = 3; i < 128; i++) sum += frame(i, rows[i & 63]);
        rows[3].x = call;
    }
    return sum;
}
"#
            );
            let ir = lower(&parse(&source, ParseOptions::module()).unwrap());
            let artifact = emit_with_rooted_snapshot(
                &ir,
                PromiseRejectionPolicy::Ignore,
                &scriptw_intl::IntlCompilationProfile::Minimal,
            )
            .unwrap();
            let runtime = artifact.runtime().unwrap().bytes();
            Validator::new_with_features(WasmFeatures::all())
                .validate_all(&artifact.bytes)
                .unwrap();
            let program = Module::read(&artifact.bytes, true);
            let numbers = Module::read(runtime, false).witness_type(GcSnapshotLayout::ArrayNumbers);
            let is_projection =
                |op: &Operator<'_>| matches!(op, Operator::ArrayNew { array_type_index } if *array_type_index == numbers);
            let (_, closed) = program.named("js::closed#");
            let allocations: Vec<_> = closed.iter().filter(|op| is_projection(op)).collect();
            assert_eq!(allocations.len(), 1, "only the guarded route projects rows");
            let regions = loops(closed);
            let outer = regions
                .iter()
                .find(|region| {
                    read_only(region)
                        && region.iter().any(|op| matches!(op, Operator::Loop { .. }))
                        && region.iter().any(|op| matches!(op, Operator::ArrayGet { .. }))
                        && region.iter().any(|op| matches!(op, Operator::I64Add))
                })
                .expect("integer row and accumulator paths are nested and read only");
            assert!(outer.iter().all(|op| !matches!(
                op,
                Operator::F64Add | Operator::F64Floor | Operator::I64TruncSatF64S
            )), "the row fields, call index, and exact Add/Sub temporaries stay in integer registers");
            let after_outer = closed
                .iter()
                .position(|op| std::ptr::eq(op, outer.last().unwrap()))
                .unwrap();
            assert!(closed[..after_outer].iter().any(is_projection));
            assert!(closed[after_outer..].iter().any(|op| matches!(op, Operator::StructSet { .. })));
            assert!(regions.iter().any(|region| {
                region.iter().any(|op| matches!(op, Operator::Loop { .. }))
                    && region.iter().any(|op| {
                        matches!(op, Operator::Call { .. } | Operator::CallRef { .. })
                    })
            }), "the entry miss still emits the two source loops and calls");

            for name in ["zeroOuter", "zeroInner", "mutatesRows"] {
                let (_, body) = program.named(&format!("js::{name}#"));
                let regions = loops(body);
                for projection in body.iter().filter(|op| is_projection(op)) {
                    assert!(
                        regions.iter().any(|region| {
                            region.iter().any(|op| std::ptr::eq(op, projection))
                        }),
                        "{name} cannot project before the outer backedge"
                    );
                }
                assert!(!regions.iter().any(|region| {
                    read_only(region)
                        && region.iter().any(|op| matches!(op, Operator::Loop { .. }))
                        && region.iter().any(|op| matches!(op, Operator::ArrayGet { .. }))
                }));
            }
        })
        .unwrap()
        .join()
        .unwrap();
}
