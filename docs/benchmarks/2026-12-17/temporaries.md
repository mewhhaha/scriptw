# Temporary objects and escape analysis

The compiler now skips **33 temporary views per Flight response and 425 per HTML response** in the DD React Router storefront. Against [9d4134527](https://github.com/mewhhaha/scriptw/commit/9d413452744919e17b8866681a628d793a517221), native thread CPU fell **2.28%** over 512 warm alternating responses. Full workerd sessions showed no clear CPU change. The split package grew 257 bytes to 5,186,306 bytes.

## Which objects can disappear?

The [storefront codec](../../../tests/fixtures/edge/utf8.mjs) immediately takes `encode(s).buffer`. The [allocation profiler](../../../tests/profile_render_allocations.py) attributed 850 object allocations to that path in the fourth HTML render. Each call created both an ArrayBuffer and a Uint8Array. Only the buffer reached the caller. Removing one 48-byte view per call could eliminate 1.7% of HTML allocation requests and 0.8% of requested bytes.

The [emitter](../../../src/rt_utf8.goose) checks the evaluated encoder, primitive string, realm, Uint8Array prototype and live buffer getter. A match builds a fresh buffer directly around the encoded bytes. A miss runs the ordinary call and property read, so a custom getter can retain the real view. The following counts cover the fourth pair after three warmups. All eight responses matched Node after normalizing loader times. Requested sizes exclude allocator headers and rounding.

| Route | [Original calls](temporaries-base.json.xz) | [Current calls](temporaries-current.json.xz) | Original bytes | Current bytes |
|---|---:|---:|---:|---:|
| Flight | 7,500 | 7,467 | 776,436 | 774,852 |
| HTML | 24,974 | 24,549 | 2,577,330 | 2,556,930 |

The [optimizer](../../../src/opt.goose) also follows chains and branches of private local copies of records and small dense arrays. An assignment in the entry block can dominate uses in later blocks. The pass checks every alias before replacing the container with local values. Captures, mutation, unknown uses and reads of inherited properties keep the object intact. Initializers still run in order, even for discarded fields.

This broader analysis produced identical storefront Wasm to the view change alone. The serializer builds arrays and records that callers retain. Treat the following gains as results for [focused loops](../../../tests/bench_objects.py) only. Each ran 70,000 iterations. The [allocation counts](temporaries-control-counts.json.xz) include startup. Each eligible loop avoided two collections.

| [20 paired native runs](temporaries-controls.json.xz) | Allocations removed | CPU change and 95% interval |
|---|---:|---:|
| Record with multiple aliases | 70,000 | −91.51% [−91.82, −91.09] |
| Array with chained aliases | 70,000 | −93.57% [−94.01, −93.35] |
| Record read across a branch | 70,000 | −53.68% [−55.38, −52.29] |
| Mutation through an alias | 0 | −0.33% [−3.80, +3.25] |
| Already optimized record | 0 | +0.20% [−0.40, +1.04] |

## End-to-end results

The [native harness](../../../tests/bench_react_pairs.py) rotated fresh instances, checked every response and read collection counters outside the timed interval. It discarded 24 warmup pairs per instance. The two runs had different machine load. Compare builds within each row. Changes use the median paired ratio with 95% bootstrap intervals, 5,000 resamples and seed 42.

| Warm requests per trial | Flight CPU | HTML CPU | Combined CPU | Collections before → after |
|---|---:|---:|---:|---:|
| [128, 16 trials](temporaries-native.json.xz) | −4.80% [−5.98, −3.68] | −1.86% [−4.07, −0.44] | −2.10% [−4.37, −1.55] | 28 → 27 |
| [512, 12 trials](temporaries-extended.json.xz) | +0.43% [−0.48, +1.26] | −2.89% [−3.31, −2.26] | −2.28% [−2.40, −1.58] | 110 → 110 |

In the shorter run, Flight incurred two collections before and zero after. Over 512 responses both versions charged five collections to Flight and 105 to HTML. The longer run isolates the HTML improvement more clearly.

Across [16 paired workerd sessions](temporaries-worker.json.xz) with 320 alternating requests including launch, process CPU changed by −0.8% [−1.3, +0.2] and wall time by −0.9% [−2.6, +0.1]. After 60 warmup pairs, Flight CPU changed by −5.4% [−7.7, −0.8] and HTML by +0.2% [−0.6, +1.5].

**Startup tradeoff.** The first ten responses used 1.81% more CPU [0.27, 2.78]. A [40-trial repeat](temporaries-cold.json.xz) with identical Wasm hashes measured +0.64% [−1.68, +1.22]. Pooling all 56 paired ratios gives +0.74% [0.05, 1.61] CPU and +0.94% [−1.19, +2.39] wall time.

## Why tail-call storage still allocates

The generated encode wrapper, renderer helpers and callbacks allocated hundreds of short argument vectors. A [prototype](temporaries-tail.json.xz) shared four slots when the target consumed every argument before any reentrant operation. It removed another 1,780 allocations per HTML response. Over 512 responses the total stayed at 110 collections, but Flight incurred 36 instead of five. Flight CPU rose 16.87% [14.32, 27.60]. The [split Worker experiment](temporaries-tail-worker.json.xz) also showed no clear overall improvement. A [second version](temporaries-known.json.xz) restricted reuse to guarded known targets and still raised Flight CPU by 15.38% over 128 responses. Both experiments were discarded. In these three-way runs, previous is the baseline, intermediate removes the temporary views and current (split in workerd) also changes tail transfers.

For the next experiment, profile how many iterator results are consumed only through `done` and `value`. A compiler proof of private use could eliminate those records. It would also need guards for replacement methods and tests for iterator closing on abrupt exits. Check collection timing per route before judging the benefit.

## Reproduction

Measured December 17, 2026 on Linux x64, Ryzen 7 7800X3D, goosew v2026.6-2, wtime-aot v0.14.0, Node 26.15.0 and workerd 2026-12-16. Follow the [storefront setup](split.md#reproduction). Build each checkout with `./build.sh --check && ./build.sh --jobs 1`. Set `prev` to the baseline's absolute `build/bin/scriptw` path and `workerd` to the local executable. Both compilers report preview 6. The reports include artifact hashes. Use WABT for the probes. Instrumented runs contributed no timings.

```sh
python3 tests/profile_render_allocations.py --dd ../dd --compiler "$prev" --json build/base.json
python3 tests/profile_render_allocations.py --dd ../dd --json build/current.json
PYTHONPATH=tests python3 -c 'from bench_objects import benchmark, programs; benchmark([(k,v) for k,v in programs() if "alias" in k or k=="records"], "Alias escape")' --previous "$prev" --cpu 5 --rounds 20 --json build/objects.json
taskset -c 1 python3 tests/bench_react_pairs.py --dd ../dd --previous "$prev" --trials 16 --json build/native.json
taskset -c 1 python3 tests/bench_react_pairs.py --dd ../dd --previous "$prev" --trials 12 --pairs 256 --json build/extended.json
taskset -c 3 python3 tests/bench_worker_tiers.py --dd ../dd --workerd "$workerd" --previous "$prev" --interleave --default-only --pairs 160 --trials 16 --json build/worker.json
taskset -c 3 python3 tests/bench_worker_tiers.py --dd ../dd --workerd "$workerd" --previous "$prev" --interleave --default-only --pairs 5 --trials 40 --json build/cold.json
```

For the focused allocation counts, run [measure](../../../tests/profile_allocations.py) on the same programs with `print(0);` prepended for the harness timing line. The [stack probe](../../../tests/fixtures/edge/profile-allocations.cjs) groups by the nearest visible compiled JS caller. Tail transfers can remove a caller from the stack.

The differential suite passed 361 checks with Node 24.19.0. All 16 embedding, 16 loop GC, three Wasm effects and two UTF-8 tests passed. On December 17, 2026, the following [Test262 subset](temporaries-262.json) at [pin 61dc4de40](https://github.com/tc39/test262/tree/61dc4de40b466df629a796773055b825e7a9e8fe) ran under wtime-aot x64 baseline in both applicable modes. Across 1,342 files, 2,583 executions passed, zero failed and zero were unsupported.

```sh
python3 scripts/run_test262.py --paths language/expressions/call,language/expressions/object,language/expressions/array,built-ins/TypedArray/prototype/buffer --both-modes --runner wtime-aot --jobs 3 --timeout 60 --json build/temporaries-262.json
```
