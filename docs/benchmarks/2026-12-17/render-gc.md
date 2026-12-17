# Allocation and GC in the React Worker

**Reserving capacity for a counted array copy cut full-session CPU by 0.81%** in the 32-trial repeat. The change saved 178,912 requested bytes per HTML response and four collections per session. Warm Flight CPU rose 0.99% and peak Wasm memory grew by one 64 KiB page.

![Array allocation before and after the capacity hint](render-gc.svg)

## Tracing the cost

The [previous profile](byte-length.md) put GC at 16.93% of warm HTML Wasm samples and 18.31% on Flight. To separate the work, the [phase profiler](../../../tests/profile_render.py) temporarily moves indexing and sweeping into distinct Wasm functions. In the [baseline phase run](render-gc-base-phases.json.xz), indexing took 6.01% of HTML samples, sweeping 4.35%, the remaining collector and mark helper 5.07% and allocation 3.65%. The [capacity-hint run](render-gc-hint-phases.json.xz) measured 4.44%, 3.13%, 4.32% and 3.54% respectively. These shares vary with sampling, inlining and which requests trigger collection. Only the uninstrumented session comparison measures the CPU gain.

Across 320 requests, the baseline collector indexed 6,530,830 blocks, marked 819,341 and swept 6,523,397. A [prototype](render-gc-index.patch) replaced a conditional index write with a provisional entry that later blocks could overwrite. It added 4,443,228 provisional writes. The [12-trial comparison](render-gc-index.json.xz) showed 0.18% more session CPU (95% interval +0.08 to +1.06%). We reverted it.

The [allocation probe](../../../tests/profile_render_gc.py) recorded allocation sizes, checked each 256-byte index entry against the block headers and captured the nearest generated JavaScript caller for array growth of at least 4 KiB. Per HTML response, property tables requested 376,030 bytes, array growth 361,212 and initial arrays 307,846. Of the growth, 286,720 bytes came from `asciiBytesToString` (IR 146). Its inner loop appends bytes to an empty array before calling `String.fromCharCode.apply`. The DD runtime, the ordinary UTF-8 preload and the Worker source stayed unchanged.

## What changed

For a fresh array followed by a counted loop of the form `for (let i = start; i < end; i++) out.push(input[i])`, the compiler can use the estimated trip count as initial capacity. The estimate reads local slots without JavaScript coercion. Non-numeric, negative or excessive estimates fall back to ordinary growth. The cap is 4,096 elements. The array still starts at length zero. All condition checks, property reads and calls run in their original order. Only one site in this Worker matched. The split Wasm grew 18 bytes to 5,152,687 bytes.

[Heap counters and checks](render-gc-checks.json.xz) cover one session per build. Requested bytes exclude alignment and reuse. Marked blocks count repeated survivors again at each collection.

| Measurement | Baseline | Capacity hint |
| --- | ---: | ---: |
| Initial array storage per HTML | 307,846 B | 444,838 B |
| Array growth per HTML | 361,212 B | 45,308 B |
| Combined per HTML | 669,059 B | 490,147 B |
| Full / minor collections | 10 / 67 | 10 / 63 |
| Blocks indexed | 6,530,830 | 6,317,369 |
| Blocks marked | 819,341 | 728,269 |
| Blocks swept | 6,523,397 | 6,275,855 |
| Peak linear memory | 16,842,752 B | 16,908,288 B |

## Full-session CPU

Median process CPU in the [32-trial repeat](render-gc-repeat.json.xz). The percentage is the median paired change with a 95% bootstrap interval over trials (5,000 resamples, seed 42). It can differ from the ratio of the two medians.

| Window | Baseline | Capacity hint | Paired change |
| --- | ---: | ---: | ---: |
| Launch through response 320 | 1.810 s | 1.797 s | −0.81% (−1.26 to −0.54%) |
| Warm HTML per response | 6.709 ms | 6.621 ms | −0.82% (−1.80 to −0.14%) |
| Warm Flight per response | 2.346 ms | 2.394 ms | +0.99% (+0.39 to +2.59%) |
| First 10 per response | 24.754 ms | 24.732 ms | −0.07% (−0.73 to +0.36%) |

The [first 12 trials](render-gc-hint.json.xz) saved 0.75% of session CPU. The capacity hint won 37 of 44 trials across both runs. All 28,160 HTTP responses matched the reference. In a separate native x64 session of 280 pairs, the warm HTML estimate was −1.58% after eight warmup pairs, with an interval spanning zero. Both WASI hosts matched Node.

Flight never used the hint. In the counter pass, 13 warm Flight responses triggered GC in each build, at different positions. Those collections marked 135,830 blocks with the hint, up from 123,812. Warm HTML triggered 33 collections instead of 35. This is consistent with work moving between requests. The timing runs had no probes, so the exact cause of the Flight regression is uncertain. These results apply to alternating routes.

**Short term**, retain the narrow hint for the measured session gain. A low-effort follow-up would test other request mixes to quantify the cost for Flight-heavy deployments. **Longer term**, use loop analysis to infer bounds across more forms of append loops. That takes more compiler work and can reserve unused memory on early exits. The remaining 45 KB of HTML array growth limits the upside for this workload.

## Reproduction

Measured December 17, 2026 on a shared Linux x64 Ryzen 7 7800X3D, workerd 2026-12-16, Node 26.15.0 and WABT. Follow the [storefront setup](split.md#reproduction) and set `prev` to a separate release build of `94611a9cb`. Each process served 160 Flight and HTML pairs. Trials rotated starting order and interleaved processes after every pair. Full sessions include background compiler CPU. Warm results discard 60 pairs. The phase runs use the [same warm sampling procedure](render.md#reproduction-and-limits). The original Wasm hashes matched between probes and timed builds.

```bash
./build.sh --check && ./build.sh --jobs 1
common=(--dd ../dd --workerd "$w/node_modules/.bin/workerd")
python3 -Bu tests/profile_render_gc.py "${common[@]}" --compiler "$prev" --json build/gc-base.json
python3 -Bu tests/profile_render_gc.py "${common[@]}" --json build/gc-hint.json
taskset -c 6 python3 -Bu tests/profile_render.py "${common[@]}" --gc-phases --compiler "$prev" --json build/base-phases.json
taskset -c 5 python3 -Bu tests/profile_render.py "${common[@]}" --gc-phases --json build/hint-phases.json
timing=("${common[@]}" --default-only --interleave --previous "$prev" --pairs 160 --no-threads)
taskset -c 3 python3 -Bu tests/bench_worker_tiers.py "${timing[@]}" --trials 12 --json build/hint.json
taskset -c 3 python3 -Bu tests/bench_worker_tiers.py "${timing[@]}" --trials 32 --json build/repeat.json
```

All 355 differential and related checks, 14 loop GC tests and 16 embedding tests passed. The added fixture covers mutable bounds, coercion, replacement of `push` during indexed access and sizes around the reservation limit. On December 17, 2026 the following [pinned Test262 subset](https://github.com/tc39/test262/tree/61dc4de40b466df629a796773055b825e7a9e8fe) ran under wtime-aot x64 baseline in both applicable modes. Across 242 files, 484 executions passed, 0 failed and 0 were unsupported.

```bash
mkdir -p build/opt/render-gc
paths=built-ins/Array/prototype/push,built-ins/Array/prototype/pop,built-ins/Array/prototype/shift,built-ins/Array/prototype/unshift,built-ins/Array/prototype/slice,built-ins/Array/prototype/splice
taskset -c 4,5,6,7 python3 -Bu scripts/run_test262.py --paths "$paths" --both-modes --runner wtime-aot --jobs 4 --timeout 60 --json build/opt/render-gc/262.json
```
