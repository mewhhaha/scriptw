# Warm React Worker hotspots

**The largest verified opportunity was the Flight row parser’s byte search during HTML rendering.** Direct Wasm byte loads reduced warm HTML process CPU by 5.93% and full-session CPU by 3.54%. The next targets are property access and garbage collection.

![Exclusive shares of warm Wasm samples after the byte scan change](render.svg)

## What changed

[Before](render-before.json.xz), 1,121 of 19,601 HTML Wasm samples included the typed-array search dispatcher. Every one of those stacks led back to the generated JavaScript function `r` (IR 1212). The row parser repeatedly searches a byte view for a line feed, starting at its current cursor. Separate counters measured 136 such calls and 68,245.6 element comparisons per HTML response. Each element went through property lookup and strict equality.

The [change](https://github.com/mewhhaha/scriptw/commit/cb52e6c37) specializes `Uint8Array.prototype.indexOf` on attached, fixed, unshared buffers with an unsigned integer search value. It checks attachment after the observable conversion of `fromIndex`. A bounded loop compares bytes directly from the view’s data address. Other inputs keep the generic algorithm.

[After](render-current.json.xz), search occupied 89 of 20,333 HTML samples (0.44%, down from 5.72%). All 136 calls still ran, with zero generic comparisons. Calls to `prop_get` fell from 118,322 to 50,077 per HTML response. The split package grew 123 bytes to 5,152,297 bytes. Flight requests made no such searches.

## End-to-end results

Median milliseconds per response. Changes use the median of paired ratios and can differ from ratios of the displayed medians. Intervals use 5,000 bootstrap resamples with seed 42. A negative change means faster.

| Measurement | Before | After | Paired change (95% interval) |
| --- | ---: | ---: | ---: |
| Warm HTML CPU | 10.928 | 10.107 | −5.93% (−7.37 to −5.21%) |
| Warm HTML wall | 11.638 | 10.893 | −6.02% (−8.80 to −1.95%) |
| Warm Flight CPU | 3.668 | 3.746 | +0.92% (−1.53 to +3.39%) |
| Whole session CPU | 8.610 | 8.272 | −3.54% (−4.11 to −2.50%) |

The [uninstrumented workerd comparison](render-timings.json.xz) rotated processes after each Flight and HTML pair for 12 trials of 160 pairs per build. Warm results discard 60 pairs. All 7,680 HTTP responses matched the reference. The [native x64 check](render-checks.json.xz) rotated two embedded instances through 280 pairs each. After eight warmup pairs, HTML CPU fell 7.92% from 8.531 to 7.879 ms. Flight had no clear change. The native result is a single session. Both WASI hosts also matched Node.

## Where to look next

The chart groups **exclusive** Wasm samples. Each sample contributes to one leaf. Inclusive figures below count the function and descendants once per sample and can overlap. They exclude host execution and work on compiler threads. All figures below are after the change.

- **Property reads** account for 22.89% of Flight and 19.03% of HTML samples across `get_receiver`, `prop_get`, `prop_find_own`, `prop_scan`, `prop_bucket` and `cached_get`. On HTML, 19,678 of 38,308 cached reads fell back to the generic getter. The most frequent key was `byteLength` at 5,905 fallbacks. React’s output writer `j` (IR 1231) repeatedly checks chunk lengths and accounted for 634 samples through `cached_get`. On Flight, `get`, `set` and `$$typeof` led the fallback counts. The model serializer `ft` (IR 2287) accounted for 572 samples through `get_receiver`.
- **Garbage collection** accounted for 19.10% of Flight and 17.06% of HTML samples across `gc_collect` and `gc_mark`. The allocator took another 3.99% and 3.74%. Flight averaged 8,206 allocation requests totaling 891,028 bytes. HTML averaged 25,810 requests totaling 2,915,269 bytes. On HTML, `prop_append` requested 379,267 bytes, `arr_set` 361,635 and `new_arr` 308,339. These are requested bytes before alignment and reuse. They do not measure live memory.
- **String indexing** took 4.49% on HTML. Of the 501 samples in `str_offset`, 498 led back to `Lc` (IR 2118), which finds and rearranges script blocks. Separately, regex execution (`rx_run`) took 3.76% inclusive. The HTML escaping helper `z` (IR 1239) accounted for 597 of those samples.
- **UTF-8 encoding** averaged 428 calls on HTML, including 381 inputs of at most 64 bytes. There were 203 repeated byte strings per response, but repeats accounted for just 2,333 of 82,199 input bytes. The Wasm encoder itself took 0.16% of samples. DD’s `utf8Encode` wrapper (IR 149) took 3.13% including descendants. A byte cache would still need to return independent mutable results.

**Short term**, benchmark a guarded typed-array length read in the output writer. The 634 samples above put the observed path at about 3.1% of HTML Wasm execution. Only part of that is recoverable. Preserve shadowing, prototype changes, detachment and resizable bounds. **Longer term**, attribute array growth and property table allocation to JavaScript creation sites and test capacity hints. The three allocation helpers above account for 36% of HTML allocation bytes. Savings depend on retained capacity and collection frequency. Neither estimate is a measured speedup.

## Reproduction and limits

Measured December 17, 2026 on a shared Linux x64 Ryzen 7 7800X3D with workerd 2026-12-16, Node 26.15.0 and WABT. Follow the [storefront setup](split.md#reproduction). Set `prev` to a separate release build of `4e061c9f9`. The timing run used a separate experimental compiler. The final compiler reproduced all three measured Wasm hashes. The archives record the base revision.

The [profiler](../../../tests/profile_render.py) attaches to the local test Worker’s loopback DevTools endpoint after 80 warmup pairs. Three fresh processes per build requested 93, 137 and 211 µs sampling intervals. Each process alternated four blocks of 300 requests, reversing the starting route on the second run. The report pools leaf hits across processes. Inspector overhead, inlining and tail calls can affect attribution. The [counter pass](../../../tests/profile_render_counts.py) uses temporary Wasm copies for 20 separate pairs per build. Every allocation call is reconciled to its direct caller. The profiler checks responses against Node, including status, content type, request count and body apart from displayed elapsed times.

```bash
./build.sh --check && ./build.sh --jobs 1
common=(--dd ../dd --workerd "$w/node_modules/.bin/workerd")
taskset -c 3 python3 -Bu tests/profile_render.py "${common[@]}" --compiler "$prev" --json build/before.json
taskset -c 5 python3 -Bu tests/profile_render.py "${common[@]}" --json build/current.json
python3 scripts/report_render.py build/current.json --top 15
taskset -c 3 python3 -Bu tests/bench_worker_tiers.py "${common[@]}" --default-only --interleave --previous "$prev" --pairs 160 --trials 12 --no-threads --json build/render-timings.json
```

All 352 differential and related checks passed. The added fixture covers subviews, signed zero, non-numeric and fractional needles, shared buffers, mutation, shrinkage and detachment during index conversion. On December 17, 2026 the following [pinned Test262 subset](https://github.com/tc39/test262/tree/61dc4de40b466df629a796773055b825e7a9e8fe) ran under wtime-aot x64 baseline in both applicable modes. Across 145 files, 290 executions passed, 0 failed and 0 were unsupported.

```bash
mkdir -p build/opt/render-hot
paths=built-ins/TypedArray/prototype/indexOf,built-ins/TypedArray/prototype/lastIndexOf,built-ins/TypedArray/prototype/includes,built-ins/TypedArray/prototype/at
taskset -c 0,1,6,7 python3 -Bu scripts/run_test262.py --paths "$paths" --both-modes --runner wtime-aot --jobs 4 --timeout 60 --json build/opt/render-hot/main-262.json
```
