# Strict UTF-8 validation and copying in Wasm

**Moving fatal decoding into Wasm cut focused ASCII CPU by 55% in workerd and 91% on native x64.** Fusing validation with the copy gave mixed results. The [new API](../../embedding.md) uses the simpler copy-first implementation. The React Worker still uses its existing decoder by default.

![Three-way comparison of focused CPU per decode](strict.svg)

The [shared decoder profile](views.md) follows the 142 ordinary decodes per HTML response and measures the cost of rebuilding typed views.

## What changed

The [previous optimization](bulk.md) sped up byte conversion after DD had scanned every byte in JavaScript. At about 17 KB of ASCII per HTML response, we estimated that removing the remaining scan could save 1–2% of HTML CPU. A separate [instrumented run](strict-measurements.json.xz) counted six strict calls per HTML response, zero for Flight and 142 ordinary replacement decodes per HTML response. The experiment leaves those 142 calls alone.

- **DD + bulk** uses `05e117e3f` with the [Latin-1 preload](../../../tests/fixtures/edge/latin1.mjs) in every comparison.
- **Copy then validate** uses [`196a99b08`](https://github.com/mewhhaha/scriptw/commit/196a99b08). `decodeStrict(view)` copies the visible bytes once with Wasm `memory.copy`, skips ASCII eight bytes at a time and shares the existing scalar validator. It returns that private string or throws `TypeError`. A shared buffer cannot change the string after validation.
- **Fused words** stores each eight-byte load and checks that same word. When a word contains high bytes, it validates scalars in the private copy until fewer than four bytes remain. The next word can overlap only unvalidated bytes. The [prototype patch](strict-word.patch) applies to the copy-first commit.

The [benchmark](../../../tests/bench_worker_tiers.py) inserts a fatal hook into a temporary copy of DD and supplies a [preload](../../../tests/fixtures/edge/strict-utf8.mjs). DD still handles BOM policy. The Node reference and the DD checkout stay unchanged. Calling `decodeStrict` directly preserves the BOM. Ordinary `decode` still replaces malformed sequences.

## Focused results

Median process CPU in microseconds per decode, including the host round trip. Percentages use median paired ratios, so they can differ from ratios of the displayed medians. Intervals are 95% bootstrap intervals over 5,000 resamples with seed 42. Negative changes mean less CPU.

| Input and host | DD + bulk | Copy first | Fused words | Fusion vs copy first |
| --- | ---: | ---: | ---: | ---: |
| ASCII, workerd | 210.9 | 96.1 | 95.8 | −0.22% (−0.77 to +1.53%) |
| Mixed, workerd | 584.4 | 190.7 | 179.6 | −5.99% (−6.65 to −5.47%) |
| ASCII, native | 117.3 | 10.3 | 11.0 | +6.34% (+4.74 to +8.08%) |
| Mixed, native | 495.7 | 47.0 | 44.9 | +3.63% (−0.08 to +8.92%) |

Both inputs contain 17,152 bytes. The mixed input repeats `éAAAAAA`. Each of 48 batches rotates the three instances, with 12 HTTP responses in workerd or 100 native calls per instance. Every output is checked. An earlier [ASCII-prefix prototype](strict-prefix.patch) switched to copy-first at the first non-ASCII word. It gave no clear gain over copy-first on ASCII. Its mixed input immediately took the fallback, so any difference there cannot be attributed to fused ASCII work.

After 256 KiB and 32 consecutive 1 MiB ASCII calls, native linear memory stabilized at 35.38 MiB for DD and 38.44 MiB for both Wasm versions. This measures allocated linear memory. Live object size was not measured. The native storefront finished at 15.13 MiB for DD and 15.06 MiB for both Wasm versions. The split package grew from 5,153,113 to 5,154,549 bytes with the copy-first hook and to 5,154,653 bytes with fused words.

## React Router storefront

All 37,760 timed HTTP responses matched the reference. Each trial rotated independent workerd processes after every Flight and HTML pair on a single logical CPU. Warm HTML excludes the first 60 pairs. Session CPU includes startup work during requests and both routes. Compare within each row because system load varied between runs.

| Workerd experiment | Trials × pairs | Warm HTML CPU | Full session CPU |
| --- | ---: | ---: | ---: |
| [Fused words vs DD](strict-word-three.json.xz) | 12 × 120 | −0.11% (−2.39 to +0.98%) | +0.05% (−0.43 to +0.26%) |
| [Fused words vs copy first](strict-word-three.json.xz) | Same trials | −0.76% (−1.92 to −0.11%) | −0.69% (−0.99 to +0.52%) |
| [ASCII prefix vs DD](strict-three.json.xz) | 12 × 120 | −0.79% (−2.63 to +2.22%) | −0.93% (−1.44 to +0.59%) |
| [Copy first vs DD](strict-control.json.xz) | 16 × 200 | +1.04% (−0.91 to +2.20%) | +0.47% (+0.16 to +1.31%) |
| [Copy-first hook on vs off](strict-flag.json.xz) | 12 × 160 | −0.07% (−1.41 to +1.28%) | +0.51% (+0.32 to +0.77%) |

The last comparison held compiler, imports and module sizes constant. Seven bytes differed across the split modules, including preload metadata. The first ten responses used 2.60% less CPU (1.71 to 3.73%), but the whole session cost slightly more. Neither strict implementation showed a reliable warm HTML advantage over DD.

In a [single native embedded session](strict-measurements.json.xz), 960 responses matched. After eight warmup pairs, HTML took 5.178 ms with DD, 4.807 ms with copy-first and 4.877 ms with fused words. Paired savings were 6.85% and 5.75%. Flight varied despite zero strict calls. This session provides weaker evidence than the repeated Worker trials.

**Recommendation.** Keep the one-shot API available for applications needing fatal decoding. Opting in is a small integration change. The fused loop adds complexity and slows native ASCII, so both fusion experiments remain patches. For broader gains, profile the 142 replacement calls and their view allocations before attempting to batch them. That larger change would need to respect decoder state, buffer mutation and error timing. Its potential savings are unmeasured.

## Reproduction and verification

Measured December 17, 2026 on a shared Linux x64 Ryzen 7 7800X3D with Node 26.15.0 and workerd 2026-12-16. Follow the [storefront setup](split.md#reproduction). Use three separate release builds. Set `prev` to the compiler executable built from `05e117e3f`, `copy` to the one built from `196a99b08` and apply the word patch to a clean checkout of this report for the third build. For the earlier comparison, substitute the prefix patch. Each patch applies independently.

```bash
git apply docs/benchmarks/2026-12-17/strict-word.patch
./build.sh --check && ./build.sh --jobs 1
common=(--dd ../dd --workerd "$w/node_modules/.bin/workerd")
bench=(python3 -Bu tests/bench_worker_tiers.py "${common[@]}" --strict-utf8 --default-only --interleave)
taskset -c 6 "${bench[@]}" --previous "$prev" --intermediate "$copy" --trials 12 --pairs 120 --json build/three.json
taskset -c 3 "${bench[@]}" --compiler "$copy" --previous "$prev" --trials 16 --pairs 200 --no-threads --json build/control.json
taskset -c 6 "${bench[@]}" --compiler "$copy" --strict-control --trials 12 --pairs 160 --no-threads --json build/flag.json
source build/toolchain.env
for mode in focused native; do
  focus=(python3 -Bu tests/bench_decoder_gc.py "$mode" "${common[@]}" --aot "$WTIME_AOT_BIN" --trials 48 --strict-previous "$prev" --strict-intermediate "$copy")
  taskset -c 6 "${focus[@]}" --json "build/$mode.json"
  taskset -c 6 "${focus[@]}" --mixed --json "build/$mode-mixed.json"
done
```

The [raw measurements](strict-measurements.json.xz) include the focused results, counters, native session, extended memory probe and targeted Test262 report. In three-way runs `previous` means DD, `intermediate` means copy-first and `split` means the fusion experiment. The `word-` entries and native render use fused words. The other focused runs use the ASCII prefix. The extended memory probe swaps the two Wasm labels. In both two-way controls `split` means copy-first. Worker archives record the base revision with local changes. Rebuilding the committed copy-first compiler reproduced the hashes of all three split Wasm files.

The [codec tests](../../../tests/test_utf8.py) compare with Node’s fatal decoder on both WASI hosts, including overlong sequences, encoded surrogates, the U+10FFFF boundary, incomplete sequences, unaligned subviews and shared buffers. They also check detached and out-of-bounds inputs. The 351 differential and related checks passed with Node 24.19.0. The CLI, embedding, GC, UTF-8, linker, runtime library and Wasm effects suites passed.

On December 17, 2026, the [pinned Test262 subset](https://github.com/tc39/test262/tree/61dc4de40b466df629a796773055b825e7a9e8fe) ran in both applicable modes on wtime-aot x64 baseline. Across 163 files, 326 executions passed, 0 failed and 0 were unsupported. This covers related ECMAScript behavior. The custom codec has separate tests.

```bash
mkdir -p build/opt/strict
paths=built-ins/TypedArray/prototype/byteOffset,built-ins/TypedArray/prototype/byteLength,built-ins/TypedArray/prototype/length,built-ins/decodeURIComponent,built-ins/decodeURI
taskset -c 2,4,5,7 python3 -Bu scripts/run_test262.py --paths "$paths" --both-modes --runner wtime-aot --jobs 4 --timeout 60 --json build/opt/strict/262.json
```
