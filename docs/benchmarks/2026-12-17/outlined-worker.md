# Smaller Wasm functions for generated JavaScript

**The first ten storefront responses used 21.3% less process CPU in local workerd.** The saving over 120 responses was 5.3%. The difference for first Flight alone was inconclusive.

![Worker process CPU through two, ten and 120 alternating responses](outlined-worker.svg)

The DD React Router Worker served alternating Flight and HTML requests for `/projects/runtime` on a shared Linux x64 Ryzen 7 7800X3D on December 17, 2026. Each of 16 trials rotated two compilers and two engine settings through fresh processes on CPU 3. All 7,680 timed responses passed the HTTP checks. The table compares default workerd settings only. The archive also includes the [Liftoff control](tiers.md).

| Session including startup | Before wall | After wall | Paired wall change | Paired CPU change (95% interval) |
| --- | ---: | ---: | ---: | ---: |
| First Flight | 142.30 ms | 132.16 ms | +2.8% | −3.8% (−14.3 to +7.0%) |
| First Flight and HTML | 277.69 ms | 228.99 ms | −9.7% | −12.0% (−19.2 to −3.8%) |
| Ten responses | 554.93 ms | 425.18 ms | −20.5% | −21.3% (−24.2 to −16.0%) |
| 120 responses | 1,673.83 ms | 1,506.65 ms | −4.9% | −5.3% (−10.5 to −1.3%) |

Times are medians. Changes are medians of within-trial ratios, so they can differ from ratios of the displayed medians. Intervals use 5,000 bootstrap resamples with seed 42. The timed run used neither tracing nor thread sampling. The wall-time change through 120 responses was inconclusive (−11.8 to +0.9%).

The first five HTML responses accounted for most of the benefit, with 26.5% lower CPU (−34.7 to −18.3%). After 36 warmup pairs, changes across the next 24 pairs were inconclusive for both HTML (+3.5%, −5.4 to +7.9%) and Flight (+2.1%, −3.3 to +2.9%).

## What changed

The [earlier dispatch profile](dispatch-worker.md) pointed to two generated React renderer functions. On this route, `wt` runs 91 times per HTML response and `ya` runs 163 times. Neither runs for Flight. A trace of whole functions includes branches the storefront never takes. We counted branch entries separately and found enough unused code to try splitting the functions.

The [compiler pass](https://github.com/mewhhaha/scriptw/commit/9ca561780) extracts large branches ending in a return into private Wasm functions. These helpers share the original JS stack frame and stay in the same module. Each call passes the original parameters and any locals the branch can read before assigning them. Loops use a fresh collection floor and spill only the receiver and the branch's JS slots. That matters for `wt`, where every loop previously included code to spill 556 locals and the receiver.

| Renderer | Original body | New parent | Parent + helpers | Helpers | Never entered | Helper calls per HTML |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| `wt` | 67,721 B | 9,359 B | 40,057 B | 16 | 7 | 29 |
| `ya` | 35,212 B | 24,920 B | 33,062 B | 5 | 3 | 28 |

The two parents shrank by 66.7% combined. Including helpers, the reduction was 29.0%. Five fresh workerd compilation traces covered ten responses each. None of the 21 helpers appeared in the optimizing tier. Across the entire application, the set of functions seen in that tier went from 324,104 to 255,450 Wasm bytes. This counts each body once. Compilation durations overlap and include scheduling delays. In these traces the median duration fell from 189 to 33 ms for `wt` but rose from 117 to 144 ms for `ya`, which remains the largest entry. The HTTP comparison measures process CPU independently.

A separate run counted entries across 60 Flight/HTML pairs. The [profiler](../../../tests/profile_worker_functions.py) now records helpers and parents absent from the compilation traces in `unoptimized`. In `arm.1274.3612`, the first number is the JavaScript IR function ID and the second is the branch's byte offset in the original instruction stream before chunk relocation. The pass also split two other functions, `G` and `rr`, that never ran on these routes.

## Limits and the rejected experiment

The compiler uses size and control flow. It needs no function names or training run. It considers bodies of at least 16 KiB, disjoint void branches of at least 768 bytes, and signatures of at most 24 parameters. It skips resumable functions, functions with certified scalar loop offsets, branches protected by a user catch, and transfers that could leave the helper. The original JS frame handles escaping exceptions. The split package shrank from 5,332,614 to 5,274,017 bytes. Type information and unused function declarations added 344 bytes to the entry module.

We also tried extracting branches that fall through to a final return of undefined. This reduced the `ya` parent to 12,753 bytes and added 110 calls per HTML response. Over ten paired trials of 24 responses against the explicit-return version, CPU changed by −0.7% (−3.2 to +4.5%) and wall time rose 11.4% (+1.8 to +25.1%). We dropped that version.

A low-effort next step is to count the same branches on more HTML routes to see how often the extra calls matter. A larger compiler change could track which values are needed after a switch exit. That could allow splitting more of `ya`, where one large case branches outside the proposed helper. It would also require preserving every observable local on those exits. The gain is unmeasured.

## Native cross-check

The bundled wtime-aot application matched all 480 responses. The table shows median CPU for five interleaved builds after warmup and one alternating run of 120 request pairs per build. Both instances used 15 MiB of linear memory. Warm differences under 1% are too small to claim a native rendering speedup.

| Measurement | Before | After |
| --- | ---: | ---: |
| Compile JavaScript to embedded Wasm | 253.41 ms | 224.03 ms |
| Precompile to a shared library, including Wasm generation | 1,269.33 ms | 1,280.53 ms |
| Embedded Wasm | 5,169,430 B | 5,110,355 B |
| Native shared library | 10,863,256 B | 10,637,976 B |
| Warm Flight | 2.635 ms | 2.616 ms |
| Warm HTML | 9.634 ms | 9.587 ms |

## How to reproduce

Use the [storefront setup](split.md#reproduction), Node 26.15.0, workerd 2026-12-16 and WABT with exception handling and tail calls. Set `prev` to the release CLI built from `067989ddb` in a separate checkout. Build the candidate from `9ca561780`. The timing archive records the checkout before the compiler commit. Both CLIs report preview 4. The [HTTP samples](outlined-worker.json.xz) include the module hashes. The [function profiles](outlined-profile.json.xz) match those hashes before instrumentation and include the native summary, the additional experiment and the subset report.

```bash
./build.sh --check && ./build.sh --jobs 1
common=(--dd ../dd --workerd "$w/node_modules/.bin/workerd")
taskset -c 3 python3 -Bu tests/bench_worker_tiers.py "${common[@]}" --previous "$prev" \
  --trials 16 --pairs 60 --no-threads --json build/worker.json
taskset -c 3 python3 -Bu tests/profile_worker_functions.py "${common[@]}" --compiler "$prev" --json build/before.json
taskset -c 3 python3 -Bu tests/profile_worker_functions.py "${common[@]}" --json build/after.json
taskset -c 6 python3 -Bu tests/test_react.py --dd ../dd --previous "$prev" --rounds 120 --build-rounds 5
report=docs/benchmarks/2026-12-17/outlined-worker.json.xz
python3 scripts/report_worker_tiers.py "$report" --reference previous/default --at 1 2 10 120
python3 scripts/report_worker_tiers.py "$report" --reference previous/default --route html --at 1 5
for route in html flight; do
  python3 scripts/report_worker_tiers.py "$report" --reference previous/default --route "$route" --skip-pairs 36 --at 24
done
```

All 348 differential and related checks passed with the Node 24.19.0 oracle. The CLI, embedding, GC, linker, UTF-8, runtime library and Wasm effects checks passed. The new switch fixture covers live values across a collection in a helper, nested and escaping exceptions, and a break to a surrounding block.

On December 17, 2026 the following [pinned Test262 subset](https://github.com/tc39/test262/tree/61dc4de40b466df629a796773055b825e7a9e8fe) ran under wtime-aot x64 baseline in both applicable modes. All 865 executions across 455 files passed, with zero failures and zero unsupported cases.

```bash
mkdir -p build/opt/outline
paths=language/statements/switch,language/statements/if,language/statements/return,language/statements/try,language/statements/break,language/statements/labeled,language/statements/throw
taskset -c 2,4,5,7 python3 -Bu scripts/run_test262.py --paths "$paths" --both-modes --runner wtime-aot --jobs 4 --timeout 60 --json build/opt/outline/262.json
```
