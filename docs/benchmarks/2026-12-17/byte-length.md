# React Worker byteLength reads

**The dedicated Uint8Array read reduced full-session process CPU by 1.57% in the 32-trial interleaved comparison.** It won 27 of 32 trials. The separate sequential comparison was inconclusive.

![HTML fallback counts by generated JavaScript function](byte-length.svg)

## What the writer does

The [call-site probe](../../../tests/profile_byte_length.py) found the same 5,905 HTML and 141 Flight fallbacks in every one of 20 pairs. Every receiver was a `Uint8Array` with no own properties on an attached, fixed, unshared buffer. The original property cache sent typed arrays to generic lookup. Each read searched the view, `Uint8Array.prototype` and the shared typed-array prototype before dispatching the getter.

- The HTML output writer `j` (IR 1231) checked chunk sizes at four sites, with 1,172, 1,162, 1,162 and 1,162 reads. Together they accounted for 78.9% of misses.
- `Ra` (IR 1435) added 944. These two functions accounted for 94.9% of all HTML misses. Neither ran on Flight.
- `E` (IR 2187) accounted for 128 of the 141 Flight misses. The remaining 13 came from `concatBytes` and `utf8Decode`.

The [first prototype](byte-length-inline.patch) added a branch to the shared cache and still looked up both prototype descriptors. The [12-trial comparison](byte-length-bench.json.xz) put full-session CPU at −0.81% (95% interval −1.46 to +0.13%).

The dedicated helper runs only for static `.byteLength` sites. It checks the view kind, absence of own properties, both prototype links and the original property count on `Uint8Array.prototype`. Adding a property increases that count even after deletion. It reloads the getter from the current shared prototype table, checks the descriptor and intrinsic identity, and uses the existing live view-length calculation. A detached or out-of-bounds view returns zero. Any failed guard uses normal lookup. The split Wasm grew 372 bytes to 5,152,669 bytes.

[Separate counters](byte-length-checks.json.xz) confirmed that every profiled miss became a direct read. Per HTML response, the change removed 5,905 generic reads, 17,715 property-table searches and 5,905 getter calls. Allocations held at 25,810. In the [original](render-current.json.xz) and [new](byte-length-profile.json.xz) CPU profiles, the share of HTML Wasm samples including `j` fell from 4.77% to 2.74%. Sampling excludes host and background compiler work.

## Full-session CPU

Each process served 160 alternating Flight and HTML pairs. Process CPU runs from launch through the final HTTP response, including compilation on background threads. Warm figures discard 60 pairs. Uninstrumented builds alternated after every pair, with starting order rotated across trials. Each response was checked against Node. Times are medians. Changes are medians of paired ratios with 95% bootstrap intervals over trials (5,000 resamples, seed 42). Negative values mean less CPU.

| Interleaved repeat | Baseline | Dedicated | Paired change (95% interval) |
| --- | ---: | ---: | ---: |
| Full session (s) | 2.718 | 2.672 | −1.57% (−1.80 to −1.15%) |
| Warm HTML (ms) | 10.742 | 10.484 | −2.24% (−2.65 to −1.89%) |
| Warm Flight (ms) | 3.881 | 3.846 | +0.29% (−1.27 to +0.90%) |
| First 10 responses (ms each) | 36.744 | 36.208 | +0.62% (−2.01 to +1.46%) |

The [initial 12 trials](byte-length-dedicated.json.xz) gave −1.02% (−1.82 to +0.05%) for full sessions. The table shows the independent [32-trial repeat](byte-length-repeat.json.xz). Across both interleaved runs, CPU fell 1.51% (−1.74 to −1.01%) with 36 wins in 44 trials and 28,160 checked HTTP responses.

A [separate scheduling check](byte-length-confirm.json.xz) ran one whole session at a time on CPU 9 for 20 trials. Its estimate went the other way at +5.22% (−1.08 to +12.42%). Individual changes ranged from −12.7% to +38.7%. The shared machine was busy. Interleaving on CPU 3 kept corresponding requests close together in time. These measurements do not establish a gain on a dedicated host.

On native x64, two embedded instances alternated through 280 pairs each. After eight warmup pairs, HTML CPU fell 6.57% from 7.598 to 7.023 ms. This was a single session. Both WASI hosts also matched Node.

## Next steps

**Short term**, keep the specialization narrow. A second key would need its own evidence. The entire direct helper accounted for 0.99% of warm HTML Wasm samples, limiting the potential benefit from simplifying guards.

**Longer term**, test sharing a validated prototype lookup across repeated reads. The writer has four sites, but calls that can run user code may change a prototype or detach a buffer. Proving which calls preserve the lookup would require compiler effect analysis. It could also benefit other inherited accessors. The gain beyond this helper is unmeasured.

## Reproduction

Measured December 17, 2026 on Linux x64, Ryzen 7 7800X3D, workerd 2026-12-16, Node 26.15.0 and WABT. Follow the [storefront setup](split.md#reproduction). Set `prev` to a separate release build of `5a56e2278`. The [sampling procedure](render.md#reproduction-and-limits) was unchanged. All measured dedicated builds matched the three Wasm hashes from the probe before instrumentation.

```bash
./build.sh --check && ./build.sh --jobs 1
common=(--dd ../dd --workerd "$w/node_modules/.bin/workerd")
python3 -Bu tests/profile_byte_length.py "${common[@]}" --compiler "$prev" --json build/misses.json
python3 -Bu tests/profile_byte_length.py "${common[@]}" --json build/hits.json
taskset -c 5 python3 -Bu tests/profile_render.py "${common[@]}" --json build/profile.json
timing=("${common[@]}" --default-only --previous "$prev" --pairs 160 --no-threads)
taskset -c 3 python3 -Bu tests/bench_worker_tiers.py "${timing[@]}" --interleave --trials 12 --json build/dedicated.json
taskset -c 3 python3 -Bu tests/bench_worker_tiers.py "${timing[@]}" --interleave --trials 32 --json build/repeat.json
taskset -c 9 python3 -Bu tests/bench_worker_tiers.py "${timing[@]}" --trials 20 --json build/confirm.json
```

All 354 differential and related checks passed. The added fixtures exercise shadowing, prototype replacement, table growth, bound and custom getters, proxies, resize and detachment. On December 17, 2026 the following [pinned Test262 subset](https://github.com/tc39/test262/tree/61dc4de40b466df629a796773055b825e7a9e8fe) ran under wtime-aot x64 baseline in both applicable modes. Across 84 files, 168 executions passed, 0 failed and 0 were unsupported.

```bash
mkdir -p build/opt/byte-length
paths=built-ins/TypedArray/prototype/byteLength,built-ins/ArrayBuffer/prototype/byteLength,built-ins/SharedArrayBuffer/prototype/byteLength,built-ins/DataView/prototype/byteLength,built-ins/TypedArray/prototype/byteOffset,built-ins/TypedArray/prototype/length
taskset -c 4,5,6,7 python3 -Bu scripts/run_test262.py --paths "$paths" --both-modes --runner wtime-aot --jobs 4 --timeout 60 --json build/opt/byte-length/262.json
```
