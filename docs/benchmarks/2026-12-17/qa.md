# Compiling React’s HTML flush function

**Trimming the GC code in `Qa` cut its Wasm body by 36.7%.** Once workerd optimized the function, the paired reduction in optimization time was 45.6% (95% interval 34.6–50.2%). The first 120 responses used 2.8% less process CPU. Some compilation moved into the following 60 responses, which used 6.4% more CPU.

![Wasm body, machine code and optimization duration for Qa](qa.svg)

## What ran

After the [async handler change](resume.md), `Qa` had the largest median optimization duration in the baseline’s 300-response traces. It maps to `js_fast.1446` in chunk 8, function 1554. It flushes React’s preamble, resource chunks and completed segments to the HTML destination. On the DD storefront it ran once per HTML request and never on Flight.

For each of 17 loops, Scriptw emitted a path that saved all 203 JavaScript locals before a possible collection. None of those paths ran in 61 measured Flight and HTML pairs. The host still had to compile them. In separate instrumented builds, the per-request counts at all 707 control transfers matched. Of those, 566 never fired. The first HTML chunk loop took its backedge 13 times per HTML response, the viewport loop 12 times and the body loop seven times.

## Which roots to keep

The compiler now scans the generated Wasm for the first potentially heap-valued write and the last read of each local. It excludes the root saves themselves. A local outside that interval cannot hold a value the function needs at that checkpoint. Each outer loop and every loop nested inside it share one position, since a late write can reach an earlier read on the next iteration. All forward exits, including exception paths, stay in the scan. The receiver is always saved.

| Static work in `Qa` | Baseline | First and last access | Also recognize primitive writes |
| --- | ---: | ---: | ---: |
| Local saves across 17 checkpoints, excluding receiver | 3,451 | 777 | 226 |
| Wasm body in bytes | 29,940 | 20,770 | 18,938 |

The first experiment counted every assignment as a possible reference, including initializing a variable to `undefined`. Ignoring writes directly from the immutable primitive globals removed another 551 saves. The final version saves 7–31 locals per loop. It retains all 17 collection checks and the original allocation thresholds.

The pass uses the existing 16 KiB threshold for large ordinary functions, requires at least two checkpoints and keeps the original body if it is smaller or the scan cannot decode it. It skips resumable functions, certified scalar loops with published offsets and functions changed by outlining. Three bodies shrank in this split build. The package fell from 5,192,837 to 5,165,773 bytes.

## Compilation and Worker CPU

The shorter traces alone give a misleading result. Through 120 responses, workerd optimized `Qa` in all 14 baseline traces and none of the 14 candidate traces. A separate diagnostic run first saw the event at response 70 before and 142 after. Log visibility depends on scheduling. Through 300 responses, **both builds reached the optimizing tier in all 12 trials**. Median duration fell from 120.32 to 73.58 ms and optimized machine code fell from 97,724 to 62,368 bytes. These elapsed durations can overlap other work and include scheduling delays.

Timing sessions used independent local workerd processes pinned to the same logical CPU, switching builds after each pair of Flight and HTML requests. Traces and counters ran separately. The table gives median process CPU and median within-trial percentage changes with 95% bootstrap intervals (5,000 resamples, seed 42). Host load varied on this shared Linux x64 Ryzen 7 7800X3D. Compare builds within each row.

| Window | Before | After | Paired change (95% interval) |
| --- | ---: | ---: | ---: |
| [First 120 responses, 14 trials](qa-normal.json.xz) | 1,657.14 ms | 1,633.30 ms | −2.81% (−3.76 to −1.50%) |
| [Responses 121–180, same trials](qa-normal.json.xz) | 539.88 ms | 572.01 ms | +6.44% (+4.82 to +7.39%) |
| [Responses 241–360, 12 trials](qa-sustained.json.xz) | 773.14 ms | 778.99 ms | +0.23% (−0.61 to +1.17%) |
| [All 360 responses, same trials](qa-sustained.json.xz) | 3,035.67 ms | 3,012.25 ms | −0.49% (−1.70 to +0.19%) |
| [All 420 responses, 10 trials with thread sampling](qa-threads.json.xz) | 3,148.23 ms | 3,133.86 ms | −0.16% (−0.93 to +0.31%) |

The thread samples show where the cost moved. Median CPU on other threads fell from 418.84 to 374.87 ms through 120 responses, then rose from 48.54 to 69.16 ms over responses 121–180. This includes all background activity. Main-thread CPU was inconclusive in both windows. Across 420 responses the wall-time change was −0.06% (−0.79 to +0.80%). The evidence supports a smaller function and cheaper optimization. It does not establish a sustained throughput gain or rule out a small regression.

On the bundled native path, five alternating builds measured 258.36 to 259.69 ms median CPU for JavaScript to Wasm, or 1,317.40 to 1,299.04 ms including wtime-aot precompilation. The shared library shrank from 10,474,136 to 10,363,544 bytes. Warm median CPU in one run changed from 2.765 to 2.776 ms for Flight and 10.104 to 10.044 ms for HTML.

## Safety checks

All 22,080 timed HTTP responses and 480 native embedded responses matched the reference. On separate temporary Wasm copies we replaced the condition before setting the collection floor at each of the 17 checkpoints in `Qa` with `drop i32.const 1` after the original condition. Both builds entered the collection path 62 times per HTML response across five pairs and matched Node. Two loop heads were never reached on this route. The [profiles and diagnostics](qa-profiles.json.xz) include the original module hashes, control transfers, forced checkpoint counts and native results.

A [regression test](../../../tests/test_gc_loops.py) allocates twenty 512 KiB buffers and keeps separate objects alive through nested loop backedges, a catch and a finally block. Both WASI hosts matched Node. Final linear memory on the portable host fell from 22,151,168 to 2,949,120 bytes. Wasm memory grows monotonically in this test. The differential suite passed all 350 checks with Node 24.19.0. GC, embedding, CLI, linker, UTF-8, runtime library and Wasm effects suites also passed.

## Next steps

Keep the [compiler change](https://github.com/mewhhaha/scriptw/commit/b8c04d9bc) for the measured size and compilation savings. A low-effort follow-up is to measure the same analysis on smaller functions with many loops. It could save more bytes but adds a scan during JavaScript compilation. For `Qa`, just 226 static root saves remain. A larger project would compute liveness across suspension, exception and resume edges in the IR to shrink the frames of async functions such as `Kr`. That would cover more code but requires validating every way a suspended function can resume. Both follow-up gains are unmeasured.

## Reproduction

Use the [storefront setup](split.md#reproduction), Node 26.15.0, workerd 2026-12-16 and WABT. Set `prev` to a separate release build of `62e0060ed`. The archives record the baseline checkout with the compiler change applied locally. The profiles and timed sessions used identical module hashes for each build.

```bash
./build.sh --check && ./build.sh --jobs 1
common=(--dd ../dd --workerd "$w/node_modules/.bin/workerd")
bench=(python3 -Bu tests/bench_worker_tiers.py "${common[@]}" --previous "$prev" --default-only --interleave)
taskset -c 3 "${bench[@]}" --no-threads --trials 14 --pairs 90 --compile-trials 14 --trace-pairs 60 --json build/normal.json
taskset -c 6 "${bench[@]}" --no-threads --trials 12 --pairs 180 --compile-trials 12 --trace-pairs 150 --json build/sustained.json
taskset -c 3 "${bench[@]}" --trials 10 --pairs 210 --json build/threads.json
profile=(python3 -Bu tests/profile_worker_functions.py "${common[@]}" --exits '8#1554' --early 60 --pairs 61 --trials 2)
taskset -c 3 "${profile[@]}" --compiler "$prev" --json build/before.json
taskset -c 3 "${profile[@]}" --json build/after.json
taskset -c 8 python3 -Bu tests/test_react.py --dd ../dd --previous "$prev" --rounds 120 --build-rounds 5
reports=docs/benchmarks/2026-12-17
report=(python3 scripts/report_worker_tiers.py --reference previous/default)
"${report[@]}" "$reports/qa-normal.json.xz" --skip-pairs 60 --at 60
"${report[@]}" "$reports/qa-sustained.json.xz" --function '8#1554' --skip-pairs 120 --at 120
"${report[@]}" "$reports/qa-threads.json.xz" --skip-pairs 60 --at 60
```

On December 17, 2026 the following [pinned Test262 subset](https://github.com/tc39/test262/tree/61dc4de40b466df629a796773055b825e7a9e8fe) ran under wtime-aot x64 baseline in both applicable modes. All 2,977 executions across 1,556 files passed, with zero failures and zero unsupported cases.

```bash
mkdir -p build/opt/qa
paths=language/statements/for,language/statements/for-in,language/statements/for-of,language/statements/while,language/statements/do-while,language/statements/try,language/statements/labeled
taskset -c 2,4,5,7,10,12 python3 -Bu scripts/run_test262.py --paths "$paths" --both-modes --runner wtime-aot --jobs 6 --timeout 60 --json build/opt/qa/262.json
```
