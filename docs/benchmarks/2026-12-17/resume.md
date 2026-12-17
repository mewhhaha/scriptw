# Compiling the async React Router response handler

**The first ten storefront responses used 9.9% less process CPU in local workerd.** Through 120 responses the saving was 4.3%. The difference in wall time was inconclusive in both windows.

![Wasm body size, optimized machine code size and median optimization duration for Kr](resume.svg)

## Where the work went

After [outlining the Suspense case](exits.md), the next largest early compilation cost was `Kr`, the async React Router function that handles the server response, rendering HTML, redirects and recovery. It ranked first in the previous 18 storefront traces and in the 12 traces with 32 resolved Suspense boundaries. In chunk 8, function 889 corresponds to `js.970`. The dispatch table and counters explain why the function attracted so much work despite only two entries per Flight response and four per HTML response.

Scriptw used to jump back to the resume dispatcher for every basic block, even in a synchronous header loop. A protected block also needed its own exception handler. Now the compiler checks each structured region for suspension points and jumps to enclosing labels. If control stays inside the region until it finishes, returns or throws, Scriptw emits ordinary Wasm control flow. This applies to async functions and generators. External jumps and suspensions still use the existing resume mechanism.

| Inside `Kr` | Before | After |
| --- | ---: | ---: |
| Resume table entries excluding the default | 269 | 14 |
| Wasm `try_table` instructions | 232 | 18 |
| Taken branches back to the dispatcher per Flight response | 10 | 0 |
| Taken branches back to the dispatcher per HTML response | 75 | 1 |
| Wasm function body | 24,957 B | 16,544 B |
| Optimized machine code | 98,900 B | 78,028 B |

We counted branches to the dispatcher loop at line 706 in the flat WABT function body on instrumented copies. The counts held for every one of the first 60 pairs. They exclude the initial dispatch on entry. The split package shrank from 5,258,264 to 5,192,837 bytes.

## Compilation and rendering

The original `Kr` reached workerd's optimizing tier in all 16 ten-response traces. The candidate reached it in none. Extending the traces to 120 responses put both builds in that tier in all 12 trials. The median optimization duration for `Kr` fell from 112.92 to 76.16 ms, a **41.0% paired reduction** (95% interval 8.4–55.0%). This separates the actual reduction from the delay. Host optimization durations include scheduling delays and can overlap. They cannot be treated as process CPU.

The following measurements exclude tracing and instrumentation. Each process served alternating Flight and HTML requests for the DD storefront. We used one logical CPU per comparison on a busy shared Linux x64 Ryzen 7 7800X3D on December 17, 2026. Changes are medians of within-trial ratios, with 95% bootstrap intervals from 5,000 resamples and seed 42. Compare builds within a run because host load varied.

| Process CPU window | Before | After | Paired change (95% interval) |
| --- | ---: | ---: | ---: |
| [First 10 responses, 16 fresh starts](resume-normal.json.xz) | 444.92 ms | 406.03 ms | −9.9% (−11.2 to −6.2%) |
| [First 120 responses, same starts](resume-normal.json.xz) | 1,727.73 ms | 1,637.59 ms | −4.3% (−6.5 to −3.4%) |
| [Responses 121–180, 12 interleaved trials](resume-sustained.json.xz) | 494.75 ms | 515.93 ms | +4.1% (+2.9 to +5.7%) |
| [Responses 241–480, 10 interleaved trials](resume-steady.json.xz) | 2,052.93 ms | 2,059.94 ms | +0.31% (+0.004 to +0.86%) |
| [All 480 responses, same trials](resume-steady.json.xz) | 4,908.57 ms | 4,824.59 ms | −1.4% (−2.25 to −1.04%) |

The fresh-start comparison rotated complete processes. The interleaved runs rotated live Workers after every pair, with independent heaps and connections. All 22,560 timed HTTP responses passed the Node reference checks.

**The tradeoff is a period of higher background CPU.** The longer run reproduced the increase during responses 121–180 (+3.7%). A [separate run sampling threads](resume-threads.json.xz) found +3.8% process CPU in that window. Main-thread CPU changed by −0.4% (−1.4 to +1.5%). Median CPU on other threads rose from 40.19 to 61.56 ms. A diagnostic pass recorded the first visible optimization event for `Kr` around response 11 before and response 50 after. Several other functions also optimized later. Event visibility depends on logging and scheduling. The thread measurements include all background work, so attribution to compilation is approximate.

The native wtime-aot cross-check matched all 480 embedded responses. Across five interleaved builds, median CPU for JavaScript to Wasm changed from 252.49 to 252.03 ms. Including native precompilation it changed from 1,316.80 to 1,279.13 ms. The shared library shrank from 10,605,208 to 10,474,136 bytes. In one alternating run, warm Flight went from 2.683 to 2.630 ms CPU and HTML from 9.663 to 9.756 ms. These small differences do not establish a general native throughput gain.

## What to measure next

The [compiler change](https://github.com/mewhhaha/scriptw/commit/9ffbd318e) is worth keeping for the reduction in early CPU and total work over the tested sessions. For longer sessions, `Qa` (chunk 8, function 1554) had the largest median optimization duration in the candidate's 120-response traces. The [follow-up profile](qa.md) traces the cost to repeated GC root saves inside its loops. A larger compiler project could reduce the number of locals saved across suspensions. `Kr` still has 551 static `i64.store` instructions, including frame saves. That approach requires proving which values survive every resume and exception path. The potential gain is unmeasured.

## Verification and reproduction

Use the [storefront setup](split.md#reproduction), Node 26.15.0, workerd 2026-12-16 and WABT. Set `prev` to a separate release build of `30e66598c`. Both compilers report preview 4. The archives record the checkout before the compiler commit and include the exact module hashes. The [function profiles and diagnostics](resume-profiles.json.xz) include entry and branch counts, a separate trace of compilation progress, native measurements and the pinned subset report.

```bash
./build.sh --check && ./build.sh --jobs 1
common=(--dd ../dd --workerd "$w/node_modules/.bin/workerd")
bench=(python3 -Bu tests/bench_worker_tiers.py "${common[@]}" --previous "$prev" --default-only)
taskset -c 3 "${bench[@]}" --no-threads --trials 16 --pairs 60 --compile-trials 16 --trace-pairs 5 --json build/normal.json
taskset -c 6 "${bench[@]}" --no-threads --interleave --trials 12 --pairs 90 --compile-trials 12 --trace-pairs 60 --json build/sustained.json
taskset -c 6 "${bench[@]}" --no-threads --interleave --trials 10 --pairs 240 --json build/steady.json
taskset -c 3 "${bench[@]}" --interleave --trials 10 --pairs 120 --json build/threads.json
profile=(python3 -Bu tests/profile_worker_functions.py "${common[@]}" --exits '8#889')
taskset -c 3 "${profile[@]}" --compiler "$prev" --trials 5 --json build/before.json
taskset -c 3 "${profile[@]}" --early 60 --pairs 61 --trials 2 --json build/after.json
taskset -c 3 python3 -Bu tests/test_react.py --dd ../dd --previous "$prev" --rounds 120 --build-rounds 5
reports=docs/benchmarks/2026-12-17
report=(python3 scripts/report_worker_tiers.py --reference previous/default)
"${report[@]}" "$reports/resume-sustained.json.xz" --function '8#889' --skip-pairs 60 --at 60
"${report[@]}" "$reports/resume-steady.json.xz" --skip-pairs 120 --at 240
"${report[@]}" "$reports/resume-threads.json.xz" --skip-pairs 60 --at 60
```

All 350 differential and related checks passed with the Node 24.19.0 oracle, including a new generator case combining a nested catch, labeled jumps, suspension and abrupt completion. The CLI, embedding, GC, linker, UTF-8, runtime library and Wasm effects checks passed. We also injected an error after the first await and a redirect into separate temporary Worker copies. Both WASI hosts matched Node's exception name and message or 302 response after normalizing the embedded loader duration.

On December 17, 2026 the following [pinned Test262 subset](https://github.com/tc39/test262/tree/61dc4de40b466df629a796773055b825e7a9e8fe) ran under wtime-aot x64 baseline in both applicable modes. All 6,120 executions across 3,160 files passed, with zero failures and zero unsupported cases.

```bash
mkdir -p build/opt/next
paths=language/statements/generators,language/statements/async-function,language/statements/async-generator,language/statements/for-await-of,language/statements/await-using,language/expressions/async-generator,language/expressions/async-function,language/expressions/generators,language/expressions/yield,language/expressions/await,language/expressions/async-arrow-function
taskset -c 2,4,5,7,10,12 python3 -Bu scripts/run_test262.py --paths "$paths" --both-modes --runner wtime-aot --jobs 6 --timeout 60 --json build/opt/next/262.json
```
