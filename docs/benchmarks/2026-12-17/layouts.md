# React property access and receiver layouts

Against [preview 6](https://github.com/mewhhaha/scriptw/releases/tag/v0.2.0-preview.6), the changes cut warm native thread CPU by **9.18% for Flight** and **3.49% for HTML**. Full sessions in local workerd used **1.54% less process CPU**. The split Wasm package grew by 32,699 bytes (0.63%).

## Which reads mattered?

The [site profiler](../../../tests/profile_property_sites.py) records the generated caller, Wasm call site, helper and key. These counts come from the fourth Flight and HTML pair in separate instrumented runs. A read can call several helpers, so rows overlap.

| Calls per response | [Preview 6](layouts-preview6.json.xz) Flight | [Current](layouts-current.json.xz) Flight | Preview 6 HTML | Current HTML |
|---|---:|---:|---:|---:|
| Generic Get | 15,979 | 7,202 | 36,891 | 22,714 |
| Of those, from the two `instanceof` helpers | 5,590 | 0 | 6,219 | 0 |
| Own descriptor searches | 29,188 | 19,211 | 64,030 | 52,803 |
| Named cache calls | 10,031 | 8,465 | 32,340 | 28,708 |
| Of those, for `keyPath` | 1,376 | 0 | 1,941 | 0 |

**Constructor checks.** Flight alone made 2,805 generic reads of `Symbol.hasInstance` and 2,785 reads of `prototype` through the two helpers. The [runtime](../../../src/rt_obj.goose) checks small function tables for shadowing symbols up to the current realm's immutable intrinsic. It reads a constructor's third descriptor only if its live key and flags still identify a data property named `prototype`. Proxies, getters, deleted slots and other layouts retain normal lookup. Bound functions still dispatch through their target.

The [first version](layouts-before-shadow.json.xz) found custom methods and then looked them up again, costing 7.80% CPU in the focused shadow case. The final version uses the live data value directly. Across [16 paired rounds](layouts-controls.json.xz), custom method CPU fell 36.17% and typed array instance checks fell 74.34% relative to preview 6. Array and string length reads fell 39.51%. The intervals for the isolated record cases included zero.

**Receiver layouts.** The [optimizer](../../../src/opt.goose) propagates array, string and literal record information through straight-line locals and aliases. It discards type facts at control joins and unknown operations. Known arrays and primitive strings use their own length implementations. A shared guard handles unknown receivers and preserves ordinary Get on a miss.

Propagating literals alone produced identical storefront Wasm to the length optimization alone. React often receives the record as a parameter. For example, the generated serializer `Y` (IR 2271) sent 992 `keyPath` reads through the named cache on Flight. It also read `implicitSlot` and `model` from the same local. A field unique to one small literal layout now suggests offsets for other fields on that local. Conflicting candidates cancel the suggestion. The [emitter](../../../src/codegen.goose) checks the live record flags and shape before a direct load or store. Assignments check after evaluating the right-hand side. Reordered layouts, redefinitions and frozen records can take the ordinary path.

## Checked end-to-end results

The [native harness](../../../tests/bench_react_pairs.py) rotated three fresh instances across 12 trials and reversed their order after each pair. Each instance rendered 24 warmup pairs followed by 64 measured Flight and HTML pairs. All 6,336 responses matched the reference after normalizing loader times. The intermediate build applied the [initial constructor patch](layouts-intermediate.patch.xz) to preview 6. The final build also includes the custom method fix. The last column therefore measures the combined follow-up work. Its incremental CPU benefit remains uncertain.

| [Native thread CPU](layouts-native.json.xz) | Preview 6 median ms | Intermediate ms | Final ms | Final vs preview 6 | Final vs intermediate |
|---|---:|---:|---:|---:|---:|
| 64 Flight | 133.06 | 120.63 | 119.80 | −9.18% [−12.55, −5.81] | +0.23% [−7.70, +2.74] |
| 64 HTML | 444.89 | 435.48 | 432.46 | −3.49% [−5.03, −1.48] | −2.00% [−4.00, +2.02] |
| All 128 | 578.71 | 557.63 | 551.14 | −5.13% [−6.75, −2.68] | −2.34% [−3.94, +2.08] |

In [12 paired workerd trials](layouts-worker.json.xz) over loopback HTTP, the current build used less CPU in 11 pairs. The median for 320 alternating responses including launch fell from 2,234.85 to 2,204.54 ms. Paired CPU changed by −1.54% [−2.45, −0.17] and wall time by −1.14% [−2.45, +0.87]. After discarding 60 pairs, Flight CPU changed by −5.0% [−7.7, −2.7] and HTML by −0.7% [−2.0, +0.4].

The first ten responses used 4.18% more CPU [0.14, 7.89] in that run. A [36-trial follow-up](layouts-cold.json.xz) with the same Wasm hashes measured +0.10% [−1.98, +1.11]. Pooling all 48 paired changes gave +0.82% [−1.07, +1.76]. The short-session result is inconclusive.

A [separate comparison with Node 26.15.0](layouts-node.json.xz) measured warm per-request wall time on the same production storefront. Across 192 measured requests per route and host, median Flight took 1.183 ms in Scriptw and 0.528 ms in Node. HTML took 4.416 ms and 2.099 ms respectively. All 528 responses per host matched including warmups. Use the paired measurements above for changes against preview 6. Load on the shared machine varied across runs.

## Reproduction

Measured December 17, 2026 on Linux x64, Ryzen 7 7800X3D, goosew v2026.6-2, wtime-aot v0.14.0, Node 26.15.0 and workerd 2026-12-16. Follow the [storefront setup](split.md#reproduction). Use WABT for the site profiler. Build this checkout and separate preview 6 and intermediate checkouts with `./build.sh --check && ./build.sh --jobs 1`. Apply the intermediate patch to the latter checkout before building. Set `prev` and `mid` to their absolute `build/bin/scriptw` paths. The current build retains the preview 6 version string. The reports include artifact hashes.

```sh
python3 tests/profile_property_sites.py --dd ../dd --compiler "$prev" --json build/base-sites.json
python3 tests/profile_property_sites.py --dd ../dd --json build/current-sites.json
taskset -c 1 python3 tests/bench_react_pairs.py --dd ../dd --previous "$prev" --intermediate "$mid" --json build/native.json
taskset -c 3 python3 tests/bench_react.py --dd ../dd --warmups 24 --rounds 64 --repeat 3 --json build/node.json
python3 tests/bench_property_cache.py --previous "$prev" --rounds 16 --cpu 5 --json build/controls.json
taskset -c 3 python3 tests/bench_worker_tiers.py --dd ../dd --workerd "$workerd" --previous "$prev" --interleave --default-only --pairs 160 --trials 12 --json build/worker.json
taskset -c 3 python3 tests/bench_worker_tiers.py --dd ../dd --workerd "$workerd" --previous "$prev" --interleave --default-only --pairs 5 --trials 36 --json build/cold.json
```

[Paired changes](../../../scripts/report_worker_tiers.py) use median trial ratios with 95% bootstrap intervals, 5,000 resamples and seed 42. The ratio of separately displayed medians can differ. The profiler counts direct calls and groups non-string keys and names longer than 64 bytes separately. Instrumented runs contributed no timings.

The differential suite passed 360 checks with Node 24.19.0. All 16 embedding tests passed. On December 17, 2026 the following [pinned Test262 subset](https://github.com/tc39/test262/tree/61dc4de40b466df629a796773055b825e7a9e8fe) ran under wtime-aot x64 baseline in both applicable modes. Across 109 files, 215 executions passed, 0 failed and 0 were unsupported.

```sh
python3 scripts/run_test262.py --paths language/expressions/instanceof,built-ins/Function/prototype/Symbol.hasInstance,built-ins/Array/length,language/expressions/property-accessors --both-modes --runner wtime-aot --jobs 3 --timeout 60 --json build/layouts-262.json
```
