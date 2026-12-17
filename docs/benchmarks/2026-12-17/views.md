# Avoiding redundant UTF-8 views

**Both adapters removed 284 allocations per HTML response.** With unmodified DD, the new buffer-range adapter reduced CPU by 6.9% in a focused workerd replay and 1.25% on warm storefront HTML in the release comparison. Passing the original view was faster in the replay and requires a change to DD.

![Median CPU per replay and median allocation calls per HTML response](views.svg)

The [normalization and BOM profile](normalization.md) measures the two checks that remain before decoding.

## Profile

The [strict UTF-8 investigation](strict.md) found six fatal decodes per HTML response. This experiment targets the ordinary replacement decoder used by both Flight and HTML. In 20 measured pairs, each HTML response made **142 calls** totaling 134,834–134,858 bytes. Of those calls, 89 had at most 64 bytes, 108 had an address unaligned to eight bytes, and three contained non-ASCII text. None took the malformed-input recovery path. Flight used the ordinary decoder once per response.

[DD’s original adapter](../../../tests/fixtures/edge/utf8.mjs) receives a buffer, offset and length from a normalized `Uint8Array`. It creates another view of the same range before entering Wasm. With 142 calls, a per-call saving of even 0.1 µs would save about 14 µs per HTML response. We tested two ways to remove that work without changing validation or string ownership.

| Adapter | Behavior | Fewer allocations per HTML | Fewer property reads |
| --- | --- | ---: | ---: |
| [Buffer range](views-range-profile.json.xz) | Call `decodeRange(buffer, offset, length)` directly from DD’s existing hook | 284 | 284 |
| [Existing view](views-view-profile.json.xz) | Add a hook to a temporary DD copy and pass the original view to `decode` | 284 | 710 |

Both save 142 object creations. The [original profile](views-original-profile.json.xz) and both variants have identical call lengths, address residues and positions of non-ASCII inputs. Counters ran separately from timed trials. The raw profiles contain metadata only.

## Focused replay

The [replay](../../../tests/bench_utf8_views.py) recreates the first HTML response’s 142 lengths and offsets modulo eight. Synthetic data uses one `é` in each of the three non-ASCII inputs, with ASCII elsewhere. Bytes outside the requested ranges are filled with 0xFF. The harness checks the full concatenated result once on each host, then stores every output and returns the first string on timed calls to limit response serialization.

[Median process CPU per replay](views-measurements.json.xz) in microseconds, including host overhead. Changes use the median of paired ratios and can differ from ratios of the displayed medians. Parentheses give 95% bootstrap intervals over 5,000 resamples with seed 42. A negative change means less CPU.

| Host | Original | Range | Range change | Existing view | View change |
| --- | ---: | ---: | ---: | ---: | ---: |
| workerd | 181.5 | 167.3 | −6.87% (−8.31 to −5.85%) | 151.0 | −15.33% (−16.55 to −13.36%) |
| Native x64 | 119.1 | 99.4 | −16.43% (−20.42 to −12.45%) | 80.9 | −36.22% (−40.24 to −28.67%) |

Five instances rotated through 50 batches after eight warmups. Each batch used 12 HTTP requests or 32 native calls per instance. The new compiler with the original adapter changed CPU by +0.24% on workerd and −6.12% on native, so some native variation is unrelated to the adapter. A diagnostic loop calling `decode(view)` directly cost 118.1 µs on workerd and 45.9 µs on native. That loop bypasses DD’s input normalization and BOM handling and is only a comparison for these fixed inputs.

## React Router storefront

All 20,160 timed HTTP responses in the two comparisons matched Node. Each comparison rotated three live workerd processes after every Flight and HTML pair across 12 trials on one logical CPU. Warm HTML excludes the first 60 pairs. Compare within each experiment because machine load varied.

| Experiment | Warm HTML CPU | Full session CPU |
| --- | ---: | ---: |
| [Range vs original, 160 pairs](views-range.json.xz) | −1.25% (−1.81 to −0.11%) | −0.69% (−1.57 to +0.40%) |
| [Existing view vs original, 160 pairs](views-range.json.xz) | −1.54% (−2.03 to −0.88%) | −0.30% (−1.50 to +0.04%) |
| [Range, same compiler, 120 pairs](views-same.json.xz) | −1.63% (−2.29 to +0.69%) | −1.10% (−2.09 to −0.16%) |
| [Existing view, same compiler, 120 pairs](views-same.json.xz) | −2.97% (−4.61 to −1.06%) | −1.45% (−2.33 to −0.98%) |

The range adapter’s warm HTML gain was inconclusive in the same-compiler control. The original comparison also showed no clear full-session benefit. The split Wasm package grew from 5,151,648 to 5,151,848 bytes with the range adapter. Keeping the original adapter on the new compiler yielded 5,152,174 bytes. A separate [native session](views-measurements.json.xz) checked 1,280 responses. Excluding eight warmup pairs, HTML CPU fell 2.04% with ranges and 1.72% with existing views.

**Short term.** The [range preload](../../../tests/fixtures/edge/utf8-range.mjs) works with unchanged DD. It requires a compiler with [`decodeRange`](../../embedding.md), which checks the attached buffer and exact numeric bounds before using the same snapshot and replacement decoder as `decode`. The benchmark leaves the default adapter unchanged.

**Longer term.** Pass the normalized view directly if DD can expose a view hook. The [prototype](../../../tests/fixtures/edge/utf8-view.mjs) saves additional property reads. Moving the hook earlier to avoid a second normalization would require preserving BOM policy, fatal errors and observable property accesses. The direct-loop timings suggest room to improve, but the additional gain is unmeasured.

## Reproduction

Measured December 17, 2026 on a shared Linux x64 Ryzen 7 7800X3D. Follow the [storefront setup](split.md#reproduction) with Node 26.15.0, workerd 2026-12-16 and WABT. Set `prev` to a separate release build of `a989c3cef`. The timing archives record this base revision with local changes. The committed [compiler](https://github.com/mewhhaha/scriptw/commit/761193529) reproduced the range profile and all its Wasm hashes.

In the archived runs, `previous` uses the original adapter, `intermediate` passes the existing view and `split` uses ranges. The first Worker comparison and focused replay used the old compiler for the original adapter and view. The same-compiler control used the new compiler for all three. The replay labels `direct` and `unchanged` denote the bare decoder loop and the original adapter on the new compiler. The focused archive keys are `worker2` and `native2`.

```bash
./build.sh --check && ./build.sh --jobs 1
source build/toolchain.env
common=(--dd ../dd --workerd "$w/node_modules/.bin/workerd")
for adapter in original view range; do
  compiler="$prev"
  if [[ "$adapter" == range ]]; then compiler=build/bin/scriptw; fi
  taskset -c 4 python3 -Bu tests/profile_utf8_views.py "${common[@]}" --compiler "$compiler" --adapter "$adapter" --pairs 20 --json "build/profile-$adapter.json"
done
focus=(python3 -Bu tests/bench_utf8_views.py --dd ../dd --profile build/profile-original.json --previous "$prev" --trials 50)
taskset -c 6 "${focus[@]}" --workerd "$w/node_modules/.bin/workerd" --json build/worker.json
taskset -c 6 "${focus[@]}" --aot "$WTIME_AOT_BIN" --json build/native.json
bench=(python3 -Bu tests/bench_worker_tiers.py "${common[@]}" --utf8-range --default-only --interleave --trials 12)
taskset -c 3 "${bench[@]}" --previous "$prev" --intermediate "$prev" --pairs 160 --no-threads --json build/range.json
taskset -c 6 "${bench[@]}" --previous build/bin/scriptw --intermediate build/bin/scriptw --pairs 120 --json build/same.json
```

All 351 differential and related checks passed with the Node 24.19.0 oracle. The CLI, embedding, GC, UTF-8, linker, runtime library and Wasm effects suites passed. The [codec tests](../../../tests/test_utf8.py) cover shared and resizable buffers, detachment, invalid types, fractional and overflowing indices, malformed bytes and snapshot ownership on native and portable WASI.

On December 17, 2026, the [pinned Test262 subset](https://github.com/tc39/test262/tree/61dc4de40b466df629a796773055b825e7a9e8fe) ran under wtime-aot x64 baseline in both applicable modes. Across 99 files, 198 executions passed, 0 failed and 0 were unsupported. This covers related ECMAScript buffer behavior. The custom API is tested separately.

```bash
mkdir -p build/opt/shared
paths=built-ins/TypedArray/prototype/byteOffset,built-ins/TypedArray/prototype/byteLength,built-ins/ArrayBuffer/prototype/byteLength,built-ins/ArrayBuffer/prototype/resize,built-ins/ArrayBuffer/prototype/transfer,built-ins/SharedArrayBuffer/prototype/byteLength
taskset -c 2,4,5,7 python3 -Bu scripts/run_test262.py --paths "$paths" --both-modes --runner wtime-aot --jobs 4 --timeout 60 --json build/opt/shared/262.json
```
