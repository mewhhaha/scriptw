//! Strict pair preflight reuses exact equality and one ordered Number backedge.
use crate::{
    linked_bodies::module_bodies,
    property_read_plans::Module,
    scalar_masked_rows::{assert_linked_core_types, loops, read_only},
};
use scriptw_aot_wasm::{emit_with_rooted_snapshot, GcSnapshotLayout, PromiseRejectionPolicy};
use scriptw_front::{parse, ParseOptions};
use scriptw_ir::lower;
use wasmparser::{Operator, Validator, WasmFeatures};

fn bitset_write(body: &[Operator<'_>]) -> bool {
    body.windows(7).any(|ops| {
        matches!(
            ops,
            [
                Operator::I64ExtendI32U,
                Operator::LocalGet { .. },
                Operator::I64ExtendI32U,
                Operator::I64Shl,
                Operator::LocalGet { .. },
                Operator::I64Or,
                Operator::LocalSet { .. }
            ]
        )
    })
}

fn check(source: &str, names: &[(&str, Option<u32>)]) {
    let ir = lower(&parse(source, ParseOptions::module()).unwrap());
    assert!(ir.is_wasm_supported(), "{:?}", ir.diagnostics);
    let artifact = emit_with_rooted_snapshot(
        &ir,
        PromiseRejectionPolicy::Ignore,
        &scriptw_intl::IntlCompilationProfile::Minimal,
    )
    .unwrap();
    let r = artifact.runtime().unwrap().bytes();
    for bytes in [artifact.bytes.as_slice(), r] {
        Validator::new_with_features(WasmFeatures::all())
            .validate_all(bytes)
            .unwrap();
    }
    let program = Module::read(&artifact.bytes, true);
    let runtime = Module::read(r, false);
    assert_linked_core_types(&artifact.bytes, r);
    let numbers = runtime.witness_type(GcSnapshotLayout::ArrayNumbers);
    let values = runtime.witness_type(GcSnapshotLayout::ArrayValues);
    let (bigint_definition, _) = runtime.named("helper::bigint_equality");
    let bigint = program.imported_runtime_function(&runtime, bigint_definition);
    assert_eq!(
        program.function_type(bigint),
        runtime.function_type(bigint_definition)
    );
    let bodies = module_bodies(&artifact.bytes);
    for (name, period) in names {
        let admitted = period.is_some();
        let bitset = period.is_some_and(|period| period <= 64);
        let variants = bodies
            .iter()
            .filter(|body| body.name.starts_with(&format!("js::{name}#")))
            .collect::<Vec<_>>();
        assert!(!variants.is_empty(), "actual source body {name}");
        for variant in variants {
            let (_, body) = program.named(&variant.name);
            let regions = loops(body);
            let hot = regions.iter().filter(|region| read_only(region)
                && region.iter().any(|op| matches!(op, Operator::F64Add))
                && region.iter().any(|op| matches!(op, Operator::F64Sub))
                && (region.iter().any(|op| matches!(op, Operator::I64ShrU))
                    || region.iter().filter(|op| matches!(op, Operator::ArrayGet{array_type_index} if *array_type_index == numbers)).count() == 1)
            ).collect::<Vec<_>>();
            assert_eq!(
                hot.len(),
                usize::from(admitted),
                "closed projected strict pair: {}",
                variant.name
            );
            if !admitted {
                assert!(!body.iter().any(|op| matches!(op, Operator::ArrayNew { array_type_index } if *array_type_index == numbers)),
                    "a refused complete proof emits no speculative projection");
                assert!(
                    !bitset_write(body),
                    "a refused proof also emits no speculative bitset preflight"
                );
                continue;
            }
            let hot = hot[0];
            assert_eq!(
                hot.iter()
                    .filter(|op| matches!(op, Operator::F64Eq))
                    .count(),
                0,
                "the exact comparison is precomputed, never approximated in the hot loop"
            );
            assert!(hot.iter().any(|op| matches!(op, Operator::If { .. })));
            assert!(hot.iter().any(|op| matches!(op, Operator::Else)));
            assert!(hot.iter().any(|op| matches!(op, Operator::F64Add)));
            assert!(hot.iter().any(|op| matches!(op, Operator::F64Sub)));
            assert!(
                !hot.iter().any(|op| matches!(
                    op,
                    Operator::StructGet { .. }
                        | Operator::RefTestNonNull { .. }
                        | Operator::RefCastNonNull { .. }
                )),
                "the body only reads the private predicate projection"
            );
            assert_eq!(body.iter().filter(|op| matches!(op, Operator::ArrayNew{array_type_index} if *array_type_index == numbers)).count(), usize::from(!bitset),
                "small periods have no projection allocation; large periods use one existing NumberBits array");
            if bitset {
                assert!(
                    hot.iter().all(|op| !matches!(
                        op,
                        Operator::ArrayGet { .. } | Operator::ArrayLen | Operator::RefIsNull
                    )),
                    "the small hot loop has no GC projection access"
                );
                assert_eq!(
                    hot.iter()
                        .filter(|op| matches!(op, Operator::I64ShrU))
                        .count(),
                    1
                );
                assert!(
                    hot.windows(4).any(|ops| matches!(
                        ops,
                        [
                            Operator::I64ShrU,
                            Operator::I32WrapI64,
                            Operator::I32Const { value: 1 },
                            Operator::I32And
                        ]
                    )),
                    "unsigned extraction retains bit63 and publishes canonical i32 zero/one"
                );
            } else {
                assert!(!hot.iter().any(|op| matches!(op, Operator::I64ShrU)));
            }
            let preflight = regions
                .iter()
                .filter(|region| {
                    bitset_write(region) || region.iter().any(|op|
                matches!(op, Operator::ArraySet{array_type_index} if *array_type_index == numbers))
                })
                .collect::<Vec<_>>();
            assert_eq!(preflight.len(), 1, "one complete-period preflight");
            let preflight = preflight[0];
            assert_eq!(
                preflight
                    .iter()
                    .filter(|op| matches!(op, Operator::I64Shl))
                    .count(),
                usize::from(bitset)
            );
            assert_eq!(
                preflight
                    .iter()
                    .filter(|op| matches!(op, Operator::I64Or))
                    .count(),
                usize::from(bitset)
            );
            assert_eq!(preflight.iter().filter(|op| matches!(op, Operator::ArraySet { array_type_index } if *array_type_index == numbers)).count(), usize::from(!bitset));
            for backing in [numbers, values] {
                assert_eq!(preflight.iter().filter(|op| matches!(op, Operator::ArrayGet { array_type_index } if *array_type_index == backing)).count(), 2,
                    "each input supports its current canonical packed backing");
            }
            assert!(
                !preflight.iter().any(|op| matches!(
                    op,
                    Operator::F64Add
                        | Operator::F64Sub
                        | Operator::F64Mul
                        | Operator::F64Div
                        | Operator::StructNew { .. }
                        | Operator::ArrayNew { .. }
                )),
                "preflight compares current Values without source arithmetic or per-element allocation"
            );
            assert_eq!(preflight.iter().filter(|op| matches!(op, Operator::Call { function_index } if *function_index == bigint)).count(), 1,
                "the canonical all-kind kernel retains real BigInt equality");
            assert_eq!(
                preflight
                    .iter()
                    .filter(|op| matches!(op, Operator::F64Eq))
                    .count(),
                1,
                "the same canonical kernel retains exact Number equality"
            );
            assert!(
                preflight.iter().any(|op| matches!(op, Operator::RefEq)),
                "reference identity remains inside the exact kernel"
            );
            assert_eq!(
                hot.iter()
                    .filter(|op| matches!(op, Operator::I32LtU))
                    .count(),
                1
            );
            assert_eq!(
                hot.iter()
                    .filter(|op| matches!(op, Operator::I32Add))
                    .count(),
                2,
                "one phase addition and one canonical counter update; no induction mirror"
            );
            assert!(
                !hot.iter()
                    .any(|op| matches!(op, Operator::F64Lt | Operator::F64Le)),
                "the sealed bounded source counter supplies the one integer loop test"
            );
            assert_eq!(
                hot.iter()
                    .filter(|op| matches!(op, Operator::F64Add))
                    .count(),
                3,
                "both branch offsets plus the true-arm addition remain; no Number counter update"
            );
            assert_eq!(
                hot.iter()
                    .filter(|op| matches!(op, Operator::I64Eqz))
                    .count(),
                usize::from(!bitset),
                "large projections alone use Number zero/one bits"
            );
            assert!(
                regions.iter().any(|region| region
                    .iter()
                    .any(|op| matches!(op, Operator::Call { .. } | Operator::CallRef { .. }))
                    && region.iter().any(|op| matches!(op, Operator::F64Add))),
                "the original whole loop remains available on every entry miss"
            );
        }
    }
}

#[test]
fn unchanged_number_and_mixed_sources_share_one_projected_strict_backedge() {
    std::thread::Builder::new()
        .name("typed-number-inputs".into())
        .stack_size(64 * 1024 * 1024)
        .spawn(|| {
            check(
                include_str!("fixtures/strict-equality-numbers.mjs"),
                &[("run", Some(16))],
            );
            check(
                include_str!("fixtures/strict-equality-mixed.mjs"),
                &[("run", Some(32))],
            );
        })
        .unwrap()
        .join()
        .unwrap();
}

#[test]
fn strict_projection_requires_dominance_complete_period_and_private_effect_proof() {
    std::thread::Builder::new().name("typed-number-refusals".into()).stack_size(64*1024*1024).spawn(|| {
        check(r#"
export function local(left,right,phase) {var sum=0;for(var i=0;i<32;i++){var slot=(i+phase)&3;if(left[slot]===right[slot])sum+=(slot&3)+1;else sum-=(slot&1)+1;}return sum+i+slot;}
export function positiveFirst(left,right,phase) {var sum=0;for(var i=5;i<32;i++){var slot=(i+phase)&3;if(left[slot]!==right[slot])sum+=(slot&3)+1;else sum-=(slot&1)+1;}return sum+i+slot;}
export function boundedLast(left,right,phase) {var sum=0;for(var i=1048570;i<1048576;i++){var slot=(i+phase)&3;if(left[slot]===right[slot])sum+=(slot&3)+1;else sum-=(slot&1)+1;}return sum+i+slot;}
export function negativeFirst(left,right,phase) {var sum=0;for(var i=-0;i<32;i++){var slot=(i+phase)&3;if(left[slot]===right[slot])sum+=1/i;else sum-=1/i;}return sum+i+slot;}
export function loose(left,right,phase) {var sum=0;for(var i=0;i<32;i++){var slot=(i+phase)&3;if(left[slot]==right[slot])sum+=1;else sum-=1;}return sum;}
export function onePeriod(left,right,phase) {var sum=0;for(var i=0;i<4;i++){var slot=(i+phase)&3;if(left[slot]===right[slot])sum+=1;else sum-=1;}return sum;}
export function shortPeriod(left,right,phase) {var sum=0;for(var i=30;i<32;i++){var slot=(i+phase)&3;if(left[slot]===right[slot])sum+=1;else sum-=1;}return sum;}
export function overBound(left,right,phase) {var sum=0;for(var i=1048570;i<1048577;i++){var slot=(i+phase)&3;if(left[slot]===right[slot])sum+=1;else sum-=1;}return sum;}
export function numericElements(left,right,phase) {var sum=0;for(var i=0;i<32;i++){var slot=(i+phase)&3;if(left[slot]===right[slot])sum+=left[slot];else sum-=right[slot];}return sum;}
export function secondPair(left,right,third,phase) {var sum=0;for(var i=0;i<32;i++){var slot=(i+phase)&3;if(left[slot]===right[slot])sum+=1;else sum-=1;if(left[slot]===third[slot])sum+=2;else sum-=2;}return sum;}
export function callback(left,right,phase,observe) {var sum=0;for(var i=0;i<32;i++){var slot=(i+phase)&3;if(left[slot]===right[slot])sum+=1;else sum-=1;observe();}return sum;}
export function writeInput(left,right,phase) {var sum=0;for(var i=0;i<32;i++){var slot=(i+phase)&3;if(left[slot]===right[slot])sum+=1;else sum-=1;left[slot]=0;}return sum;}
export function movingIndex(left,right,phase) {var sum=0;for(var i=0;i<32;i++){var slot=(i+phase)&3;slot=0;if(left[slot]===right[slot])sum+=1;else sum-=1;}return sum;}
export function movingCounter(left,right,phase) {var sum=0;for(var i=0;i<32;i++){var slot=(i+phase)&3;if(left[slot]===right[slot])sum+=1;else sum-=1;i++;}return sum;}
export function movingPhase(left,right,phase) {var sum=0;for(var i=0;i<32;i++){var slot=(i+phase)&3;if(left[slot]===right[slot])sum+=1;else sum-=1;phase++;}return sum;}
export function capturedIndex(left,right,phase) {var sum=0;function read(){return slot;}for(var i=0;i<32;i++){var slot=(i+phase)&3;if(left[slot]===right[slot])sum+=1;else sum-=1;}return read;}
export function capturedSum(left,right,phase) {var sum=0;function read(){return sum;}for(var i=0;i<32;i++){var slot=(i+phase)&3;if(left[slot]===right[slot])sum+=1;else sum-=1;}return read;}
export function prefix(left,right,phase) {var sum=0;for(var i=0;i<32;i++){sum++;var slot=(i+phase)&3;if(left[slot]===right[slot])sum+=1;else sum-=1;}return sum;}
export function differentIndex(left,right,phase) {var sum=0;for(var i=0;i<32;i++){var slot=(i+phase)&3;if(left[slot]===right[i&3])sum+=1;else sum-=1;}return sum;}
export function noElse(left,right,phase) {var sum=0;for(var i=0;i<32;i++){var slot=(i+phase)&3;if(left[slot]===right[slot])sum+=1;}return sum;}
export function lexical(left,right,phase) {var sum=0;for(var i=0;i<32;i++){let slot=(i+phase)&3;if(left[slot]===right[slot])sum+=1;else sum-=1;}return sum;}
export function zero(left,right,phase) {var sum=0;for(var i=0;i<0;i++){var slot=(i+phase)&3;if(left[slot]===right[slot])sum+=1;else sum-=1;}return slot;}
"#, &[("local",Some(4)),("positiveFirst",Some(4)),("boundedLast",Some(4)),("negativeFirst",None),("loose",None),
("onePeriod",None),("shortPeriod",None),("overBound",None),("numericElements",None),
("secondPair",None),("callback",None),("writeInput",None),("movingIndex",None),
("movingCounter",None),("movingPhase",None),("capturedIndex",None),("capturedSum",None),
("prefix",None),("differentIndex",None),("noElse",None),("lexical",None),("zero",None)]);
    }).unwrap().join().unwrap();
}

#[test]
fn strict_projection_uses_scalar_bits_through_bit63_and_array_storage_afterward() {
    std::thread::Builder::new().name("strict-predicate-carriers".into()).stack_size(64*1024*1024).spawn(|| {
        check(r#"
export function one(left,right,phase) {var sum=0;for(var i=0;i<8;i++){var slot=(i+phase)&0;if(left[slot]===right[slot])sum+=(slot&3)+1;else sum-=(slot&1)+1;}return sum+i+slot;}
export function sixtyFour(left,right,phase) {var sum=0;for(var i=0;i<131;i++){var slot=(i+phase)&63;if(left[slot]===right[slot])sum+=(slot&3)+1;else sum-=(slot&1)+1;}return sum+i+slot;}
export function oneTwentyEight(left,right,phase) {var sum=0;for(var i=0;i<259;i++){var slot=(i+phase)&127;if(left[slot]===right[slot])sum+=(slot&3)+1;else sum-=(slot&1)+1;}return sum+i+slot;}
export function invalidMask(left,right,phase) {var sum=0;for(var i=0;i<259;i++){var slot=(i+phase)&64;if(left[slot]===right[slot])sum+=(slot&3)+1;else sum-=(slot&1)+1;}return sum+i+slot;}
"#, &[("one",Some(1)),("sixtyFour",Some(64)),("oneTwentyEight",Some(128)),("invalidMask",None)]);
    }).unwrap().join().unwrap();
}

#[test]
fn packed_dispatch_projects_singletons_and_typeof_before_the_scalar_backedge() {
    std::thread::Builder::new()
        .name("packed-dispatch".into())
        .stack_size(64 * 1024 * 1024)
        .spawn(|| {
            let source = r#"
var values, seed;
export function prepare(input) {
  seed = input;
  var revoked = Proxy.revocable(function () {}, {});
  revoked.revoke();
  values = [void 0, null, false, 17, 23n, 'value', Symbol('kind'), revoked.proxy];
}
export function singletons() {
  var sum = seed;
  for (var i = 0; i < 4096; i++) {
    var value = values[(i + seed) & 7];
    if (value === null) sum += 1; else sum += 2;
    if (void 0 !== value) sum += 4; else sum += 8;
    if (undefined == value) sum += 16; else sum -= 32;
    if (value != null) sum += 64; else sum += 128;
  }
  return [sum, i, value];
}
export function types() {
  var sum = seed;
  for (var i = 0; i < 4096; i++) {
    var value = values[(i + seed) & 7];
    if (typeof value === 'undefined') sum += 1;
    else if (typeof value == 'object') sum += 2;
    else if ('boolean' === typeof value) sum += 3;
    else if (typeof value == 'number') sum += 4;
    else if (typeof value === 'bigint') sum += 5;
    else if (typeof value == 'string') sum += 6;
    else if (typeof value == 'symbol') sum += 7;
    else if ('function' == typeof value) sum += 8;
    else sum -= 1000;
  }
  return sum;
}
export function wide(array, seed) {
  var sum = seed;
  for (var i = 2; i < 131; i++) {
    var value = array[(i + seed) & 63];
    if (value === void 0) sum += 1; else sum -= 2;
  }
  return [sum, value];
}
export function rounded(array, phase, sum) {
  for (var i = 1; i < 34; i++) {
    var value = array[(i + phase) & 3];
    if (value === null) {
      sum += 1;
      sum -= 1;
    }
  }
  return [sum, i, value];
}
export function wideDelta(array, phase, sum) {
  for (var i = 0; i < 32; i++) {
    var value = array[(i + phase) & 3];
    if (value === null) {
      sum += 2147483647;
      sum += 1;
    }
  }
  return sum;
}
export function zero(array, seed) {
  var sum = seed, value = 42;
  for (var i = 0; i < 0; i++) {
    var value = array[(i + seed) & 7];
    if (value === null) sum += 1; else sum -= 2;
  }
  return [sum, value];
}
export function effects(array, seed, effect) {
  var sum = seed;
  for (var i = 0; i < 4096; i++) {
    var value = array[(i + seed) & 7];
    if (value === void effect()) sum += 1; else sum -= 2;
  }
  return sum;
}
export function moving(array, seed) {
  var sum = seed;
  for (var i = 0; i < 4096; i++) {
    var value = array[(i + seed) & 7];
    if (value === null) sum += 1; else sum -= 2;
    i++;
  }
  return sum;
}
"#;
            let ir = lower(&parse(source, ParseOptions::module()).unwrap());
            assert!(ir.is_wasm_supported(), "{:?}", ir.diagnostics);
            let artifact = emit_with_rooted_snapshot(
                &ir,
                PromiseRejectionPolicy::Ignore,
                &scriptw_intl::IntlCompilationProfile::Minimal,
            )
            .unwrap();
            let runtime = artifact.runtime().unwrap().bytes();
            for bytes in [artifact.bytes.as_slice(), runtime] {
                Validator::new_with_features(WasmFeatures::all())
                    .validate_all(bytes)
                    .unwrap();
            }
            assert_linked_core_types(&artifact.bytes, runtime);
            let program = Module::read(&artifact.bytes, true);
            let bodies = module_bodies(&artifact.bytes);
            for (name, predicates, whole_periods, has_tail) in [
                ("singletons", 4, Some(512), false),
                ("types", 8, Some(512), false),
                ("wide", 1, Some(2), true),
                ("rounded", 1, Some(8), true),
                ("wideDelta", 1, None, false),
                ("zero", 0, None, false),
                ("effects", 0, None, false),
                ("moving", 0, None, false),
            ] {
                let mut found = false;
                let integer_delta = whole_periods.is_some() || has_tail;
                for variant in bodies
                    .iter()
                    .filter(|body| body.name.starts_with(&format!("js::{name}#")))
                {
                    found = true;
                    let (_, body) = program.named(&variant.name);
                    let regions = loops(body);
                    if let Some(periods) = whole_periods {
                        assert!(
                            body.windows(3).any(|ops| matches!(ops, [
                            Operator::I64Const { value },
                            Operator::I64Mul,
                            Operator::I64Add,
                        ] if *value == periods)),
                            "{} folds the complete classified periods",
                            variant.name
                        );
                    }
                    let integer = regions
                        .iter()
                        .filter(|region| {
                            read_only(region)
                                && region.iter().any(|op| matches!(op, Operator::I64Add))
                                && region
                                    .iter()
                                    .any(|op| matches!(op, Operator::ArrayGet { .. }))
                        })
                        .collect::<Vec<_>>();
                    assert_eq!(integer.len(), usize::from(has_tail), "{}", variant.name);
                    if let Some(integer) = integer.first() {
                        assert_eq!(
                            integer
                                .iter()
                                .filter(|op| matches!(op, Operator::ArrayGet { .. }))
                                .count(),
                            1
                        );
                        assert_eq!(
                            integer
                                .iter()
                                .filter(|op| matches!(op, Operator::I64Add))
                                .count(),
                            1
                        );
                        assert!(integer.iter().all(|op| !matches!(
                            op,
                            Operator::F64Add | Operator::F64Sub | Operator::If { .. }
                        )));
                    }
                    let hot = regions
                        .iter()
                        .filter(|region| {
                            read_only(region)
                                && region.iter().any(|op| matches!(op, Operator::F64Add))
                                && region.iter().any(|op| matches!(op, Operator::I64ShrU))
                        })
                        .collect::<Vec<_>>();
                    assert_eq!(hot.len(), usize::from(predicates > 0), "{}", variant.name);
                    if let Some(hot) = hot.first() {
                        assert_eq!(
                            hot.iter()
                                .filter(|op| matches!(op, Operator::I64ShrU))
                                .count(),
                            predicates,
                            "{}",
                            variant.name,
                        );
                        assert!(hot.iter().all(|op| !matches!(
                            op,
                            Operator::ArrayGet { .. }
                                | Operator::ArrayLen
                                | Operator::StructGet { .. }
                                | Operator::RefIsNull
                                | Operator::RefTestNonNull { .. }
                                | Operator::RefCastNonNull { .. }
                        )));
                        assert!(regions.iter().any(|region| {
                            region
                                .iter()
                                .any(|op| matches!(op, Operator::ArrayGet { .. }))
                                && region.iter().any(|op| matches!(op, Operator::I64Shl))
                                && region
                                    .iter()
                                    .any(|op| matches!(op, Operator::ArraySet { .. }))
                                    == integer_delta
                        }));
                        assert!(regions.iter().any(|region| !read_only(region)));
                    }
                    if name == "rounded" {
                        // Although the net delta is zero, every individual
                        // addition must fit. Larger initial values can round
                        // on the first add and cannot use the collapsed step.
                        let max_initial = ((1_i64 << 52) - 33 * 2) as f64;
                        assert!(body.windows(3).any(|ops| matches!(ops, [
                            Operator::F64Abs,
                            Operator::F64Const { value },
                            Operator::F64Le,
                        ] if value.bits() == max_initial.to_bits())));
                        // A saturated conversion alone would accept NaN and
                        // fractions. The returned local remains a Number for
                        // both those cases and the distinct -0 bit pattern.
                        assert!(body
                            .iter()
                            .any(|op| matches!(op, Operator::I64TruncSatF64S)));
                        assert!(body.windows(3).any(|ops| matches!(
                            ops,
                            [
                                Operator::F64ConvertI64S,
                                Operator::LocalGet { .. },
                                Operator::F64Eq,
                            ]
                        )));
                        assert!(body.windows(3).any(|ops| matches!(
                            ops,
                            [
                                Operator::I64ReinterpretF64,
                                Operator::I64Const { value: i64::MIN },
                                Operator::I64Ne,
                            ]
                        )));
                    }
                }
                assert!(found, "actual source body {name}");
            }
        })
        .unwrap()
        .join()
        .unwrap();
}
