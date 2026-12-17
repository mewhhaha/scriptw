# Smaller Wasm functions for builtin dispatch

**First Flight used 36.2% less process CPU in local workerd.** The saving over 120 alternating Flight and HTML responses was 5.7%. Both comparisons used default engine settings. The split Wasm package grew by 1,805 bytes, from 5,330,809 to 5,332,614.

![Process CPU including startup in the React Router Worker](dispatch-worker.svg)

## What changed

Scriptw emits Wasm. In a Worker, workerd uses V8 to compile that Wasm to machine code. A frequently called method can trigger optimization of its entire containing function. In standalone native builds, wtime-aot compiles the Wasm before launch.

The [profiler](../../../tests/profile_worker_functions.py) found six builtin dispatch functions among the 93 functions optimized in the first ten responses. These six accounted for 29.9% of summed median optimization durations. These durations overlap and include scheduling delays. Use them to rank work. They cannot be counted as process CPU.

The [compiler change](https://github.com/mewhhaha/scriptw/commit/0fb6c10d2) groups complete builtin cases in separate Wasm functions. A branch table routes known IDs directly to a group. Unlisted IDs still follow the ordered search. Groups forward five arguments by tail call, with no live scratch state across the boundary. For example, typed-array metadata accessors now share a 182-byte body. They previously entered a 16,954-byte body that also implemented proxy and buffer operations.

| Through the first ten responses | Preview 4 | New compiler |
| --- | ---: | ---: |
| Distinct builtin dispatch functions optimized | 6 | 18 |
| Wasm bytes in those functions | 95,965 | 41,984 |
| Distinct functions optimized overall | 93 | 105 |
| Wasm bytes in those functions | 378,007 | 324,104 |

An intermediate split still grouped iterator helpers with common iteration and optimized 76,480 bytes of builtin code. Separating them and other large families brought this to 41,984 bytes. The compact runtime retains its original dispatch. All six standalone edge programs and their six warm-loop variants produced byte-identical Wasm to the reference.

## End-to-end results

We ran the same DD storefront on CPU 3 of a busy shared Linux x64 Ryzen 7 7800X3D on December 17, 2026. Each of 16 trials rotated the two compilers and two engine settings through fresh processes. All 7,680 timed responses passed the HTTP checks. This table compares only default workerd 2026-12-16. The other setting is the [Liftoff control](tiers.md). The measurements exclude tracing and per-thread sampling.

| Session including startup | Preview 4 wall | New wall | Paired wall change | Paired CPU change (95% interval) |
| --- | ---: | ---: | ---: | ---: |
| First Flight | 268.92 ms | 200.14 ms | −27.2% | −36.2% (−41.0 to −33.9%) |
| First Flight and HTML | 464.71 ms | 372.68 ms | −17.6% | −21.9% (−25.5 to −13.7%) |
| Ten responses | 810.83 ms | 700.32 ms | −9.9% | −9.4% (−13.7 to −7.6%) |
| 120 responses | 3,194.60 ms | 2,266.66 ms | −13.3% | −5.7% (−6.8 to −3.0%) |

Times are medians. Changes are medians of new/previous ratios within trials with 5,000 bootstrap resamples and seed 42. CPU for HTML responses two through five was inconclusive (+0.5%, −2.8 to +2.5%). After 36 warmup pairs, the next 24 HTML responses used 4.9% less CPU (−9.2 to −0.6%). Host load varied substantially, so compare builds within this experiment.

The native wtime-aot check used a bundled embedded app and one alternating run of 120 pairs. All 480 responses matched. Median warm CPU went from 3.065 to 2.869 ms for Flight and 11.105 to 10.441 ms for HTML. The shared library grew from 10,842,776 to 10,863,256 bytes. This single run is a cross-check. It does not establish a general native speedup.

## Finding the next target

The [archived profiles](dispatch-profile.json.xz) include function numbers, body sizes, compilation events and entry counts. All 105 functions in the final profile have a runtime symbol or JavaScript IR ID. The three largest median optimization durations came from these generated JavaScript functions.

| Chunk and function | JS name | Wasm bytes | Calls in first ten responses | Later Flight calls | Later HTML calls |
| --- | --- | ---: | ---: | ---: | ---: |
| 8#1299 | wt | 67,721 | 455 | 0 | 5,005 |
| 8#1494 | ya | 35,212 | 815 | 0 | 8,965 |
| 8#889 | Kr | 25,681 | 30 | 110 | 220 |

A small next experiment would count branches inside `wt` and `ya` across a broader set of HTML routes. A general compiler pass could move rarely executed branches into helpers where live values, exception handling and GC roots allow it. The extra arguments and calls could slow rendering. The present change is limited to compiler-generated builtins.

## Reproduction

Use the [DD setup](split.md#reproduction), Node 26.15.0 and WABT with exception handling and tail calls. Set `prev` to a separate release build of `1410f19aa`, which adds the diagnostic metadata to preview 4. Its split Worker hashes match the preview 4 archive build used for the HTTP comparison. Set `release` to the preview 4 CLI. Build the candidate at `0fb6c10d2`.

```bash
./build.sh --check && ./build.sh --jobs 1
common=(--dd ../dd --workerd "$w/node_modules/.bin/workerd")
taskset -c 3 python3 -Bu tests/profile_worker_functions.py "${common[@]}" --compiler "$prev" --json build/before.json
taskset -c 3 python3 -Bu tests/profile_worker_functions.py "${common[@]}" --json build/after.json
taskset -c 3 python3 -Bu tests/bench_worker_tiers.py "${common[@]}" --previous "$release" \
  --trials 16 --pairs 60 --no-threads --json build/worker.json
taskset -c 6 python3 -Bu tests/test_react.py --dd ../dd --previous "$prev" --rounds 120
python3 scripts/report_worker_tiers.py docs/benchmarks/2026-12-17/dispatch-worker.json.xz \
  --reference previous/default --at 1 2 10 120
```

The [HTTP samples](dispatch-worker.json.xz) record the checkout before the compiler commit. Both builds report preview 4. The profiler verifies the same Wasm hashes before instrumenting temporary copies. It joins module pointers to each module's function indices and body sizes, then uses `--explain` to resolve chunk offsets. The final profiler also joins names from `dump-ir`. Five fresh traces cover five Flight/HTML pairs each. Each trial contributes the sum of its TurboFan durations for a function, or zero when absent. A separate 60-pair run counts calls using exported i64 globals. Index zero is initialization. The next ten entries cover the early window, followed by 55 more pairs. The counts measure function entries, including calls before optimization completes.

All 348 differential and related checks passed with the Node 24.19.0 oracle. The CLI, embedding, GC, linker, UTF-8, runtime library and Wasm effects checks passed. The following [pinned Test262 subset](https://github.com/tc39/test262/tree/61dc4de40) on December 17, 2026 used wtime-aot x64 baseline in both applicable modes. All 5,569 executions across 2,801 files passed, with zero failures and zero unsupported cases. The run covered the extended runtime. Compact-only changes and diagnostic labels were finalized separately.

```bash
mkdir -p build/opt/hot
paths=built-ins/Array/isArray,built-ins/Array/prototype/with,built-ins/Array/prototype/toSpliced,built-ins/Array/prototype/toReversed,built-ins/Array/prototype/toSorted,built-ins/Array/prototype/copyWithin,built-ins/TypedArray/prototype,built-ins/Iterator,built-ins/ArrayIteratorPrototype,built-ins/RegExp/escape,built-ins/Function/prototype/apply,built-ins/Object/prototype/hasOwnProperty,built-ins/Object/getOwnPropertyNames,built-ins/Reflect,built-ins/Promise/resolve,built-ins/WeakMap/prototype,built-ins/Math/clz32
taskset -c 2,4,5,7,10,12 python3 -Bu scripts/run_test262.py --paths "$paths" --both-modes --runner wtime-aot --jobs 6 --timeout 60 --json build/opt/hot/262.json
```
