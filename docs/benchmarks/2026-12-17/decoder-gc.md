# How often should the decoder check the GC budget?

**Keep the current checks.** Checking every 64 visits cut focused ASCII decoding CPU by 4.0% in local workerd. A separate 16-trial storefront comparison found no clear gain for warm HTML or the entire session. The compiler remains unchanged.

![Paired CPU changes and 95% intervals for an ASCII decode and warm storefront HTML](decoder-gc.svg)

## Which work changed

The [loop profile](loop-roots.md) identified two hot sites. In `utf8Decode` (app#519) the first loop scans the input for non-ASCII bytes. In `asciiBytesToString` (app#510) the inner loop copies bytes into a temporary array. The outer 4,096-byte chunk loop and the multibyte decoding loop kept their checks throughout.

The [benchmark](../../../tests/bench_decoder_gc.py) builds the split DD storefront once. It locates both functions from the compiler’s IR and symbol map, then edits temporary Wasm copies. Each sampled site checks on its first visit and every N visits thereafter, using a local counter and mask. The counter resets on function entry. The 64-visit version adds 36 Wasm bytes. A diagnostic control removes these two checks entirely. This control could delay collection indefinitely on other workloads.

Timed modules preserve all other function bodies and sections. The every-visit control must match the original binary byte for byte. Counter runs use separate instrumented copies. In 20 Flight and HTML pairs, both sites combined saw 686,416 visits, all during HTML. None triggered collection. This experiment measures the cost of checking the budget. It cannot establish the safety of delaying an actual collection.

## Results

Changes are medians of paired process CPU ratios against checking every visit. Parentheses give 95% bootstrap intervals over 5,000 resamples with seed 42. Each row uses the same fixed input and request order within a test. The intervals are exploratory and do not adjust for multiple comparisons.

| Interval | Budget checks in 20 pairs | [Focused workerd CPU](decoder-gc-focused.json.xz) | [Warm storefront HTML CPU](decoder-gc-worker.json.xz) |
| --- | ---: | ---: | ---: |
| Every visit | 686,416 | Reference | Reference |
| 8 | 85,920 | −3.81% (−5.48 to −1.41%) | −0.68% (−2.59 to +1.53%) |
| 64 | 10,840 | −4.02% (−5.20 to −2.11%) | +0.22% (−2.04 to +1.71%) |
| 256 | 2,800 | −3.82% (−6.74 to +0.59%) | −1.34% (−1.97 to +1.31%) |
| Omitted | 0 | −7.00% (−9.42 to −5.56%) | −0.66% (−1.86 to +1.89%) |

The focused Worker decoded 17,152 ASCII bytes with DD’s fatal UTF-8 decoder, exercising both loops. Each result includes serving the decoded text over loopback HTTP. After eight warmup rounds we rotated nine live instances through 72 batches of 12 decodes each. Testing interval 64 in only the byte copy gave +0.08% (−1.61 to +3.71%). Testing only the ASCII scan gave −1.83% (−6.02 to +1.55%). The two individual effects were inconclusive.

The initial storefront run used ten trials of 120 pairs per variant. We compared HTML responses after the first 60 pairs. A [second run](decoder-gc-confirm.json.xz) compared only the original and interval 64 across 16 trials of 180 pairs. Warm HTML CPU changed by **−0.53% (−0.98 to +0.59%)**, warm HTML wall time by −0.94% (−3.04 to +0.94%), and CPU across the full session by +0.10% (−0.93 to +1.22%). All 23,520 timed storefront responses matched the Node reference. Flight and HTML alternated within each Worker, with process order rotating after each pair.

The [native x64 test](decoder-gc-native.json.xz) used 36 rotating batches of 100 calls per variant after four warmups. At interval 64 the CPU change was −5.85% (−17.39 to +2.74%). Native checks covered malformed UTF-8, multibyte text, empty input and lengths around the sampling and chunk boundaries. After an additional 256 KiB decode and three 1 MiB decodes, all nine instances reached the same 47.94 MiB linear memory high-water mark. This is a workload-specific check. It does not bound memory growth when an iteration allocates more.

## What to try next

A low-cost next experiment is to count temporary array growth and bulk character conversion in the 4,096-byte copy loop. It could identify work that matters more than the guard. A longer project could compile a guarded bulk byte-to-string operation for verified typed arrays, avoiding the temporary array and argument expansion. That needs a fallback for replaced builtins, detached buffers and observable calls. Neither proposal has a measured speedup.

## Reproduction

Use the [storefront setup](split.md#reproduction), the compiler at `3fb57b980`, Node 26.15.0, workerd 2026-12-16 and WABT. The measurements ran on December 17, 2026 on a shared Linux x64 Ryzen 7 7800X3D, pinned to one logical CPU per comparison.

```bash
./build.sh --jobs 1
bench=(python3 -Bu tests/bench_decoder_gc.py)
common=(--dd ../dd --workerd "$w/node_modules/.bin/workerd")
taskset -c 3 "${bench[@]}" worker "${common[@]}" --trials 10 --pairs 120 --json build/sweep.json
taskset -c 3 "${bench[@]}" worker "${common[@]}" --trials 16 --pairs 180 --intervals 1 64 --json build/confirm.json
taskset -c 3 "${bench[@]}" focused "${common[@]}" --trials 72 --json build/focused.json
aot=$(sed -n 's/^WTIME_AOT_BIN=//p' build/toolchain.env)
taskset -c 6 "${bench[@]}" native --dd ../dd --aot "$aot" --trials 36 --json build/native.json
```

The compressed JSON archives contain the per-trial samples and module hashes. Worker samples are rows of wall, process CPU and main-thread CPU nanoseconds. Warm HTML uses rows `[121::2]` with zero-based indexing. Focused and native samples give mean process CPU nanoseconds per decode for each batch. Use `paired(candidate, baseline)` in [the reporting script](../../../scripts/report_worker_tiers.py) on matched trial means to reproduce the intervals.
