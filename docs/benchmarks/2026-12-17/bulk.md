# Guarded bulk conversion in asciiBytesToString

**Warm HTML used 3.8% less CPU and 4.7% less wall time** with DD’s optional byte-string hook and Scriptw’s guarded conversion. The hook alone accounted for much of the HTML saving. Across whole 240-response sessions, the combined change saved 2.5% CPU.

![Median CPU times for the decoder, warm HTML and the full session](bulk.svg)

The [strict UTF-8 follow-up](strict.md) compares validation and copying in Wasm with the guarded byte conversion measured here.

## Separating the two changes

The [GC experiment](decoder-gc.md) found little benefit from checking less often. This experiment keeps every check and removes the byte-by-byte copy. The DD storefront and web runtime sources were unchanged.

1. **Original** uses `e22ec0789` and DD’s ordinary JavaScript loop. It pushes each byte into a temporary array before calling `String.fromCharCode.apply`.
2. **Typed views only** uses the same compiler with the [optional preload](../../../tests/fixtures/edge/latin1.mjs). DD’s existing `$.latin1` hook passes 4,096-byte or smaller views of the original buffer to `apply`. The old compiler still materializes an argument list.
3. **Typed views and bulk conversion** uses the same preload with the [new compiler](https://github.com/mewhhaha/scriptw/commit/7be674eaa). It can copy the view straight into a Wasm string for ASCII. High bytes expand to U+0080 through U+00FF, preserving the binary strings returned by `atob`.

The preload is opt-in. The compiler optimization applies generally to eligible `apply` and `Reflect.apply` calls. It checks the unbound, same-realm intrinsic target and the actual Uint8Array type and bounds after reading the observable length once. The normal indexed reads handle mismatched lengths and invalid views. The fast path takes a private snapshot before checking for non-ASCII bytes, including for shared buffers.

In a [separate instrumented run](bulk-measurements.json.xz), each of 20 HTML responses called `asciiBytesToString` six times and took the bulk path eight times. The old compiler with the hook averaged 135,468 property reads per HTML response. Bulk conversion brought that back to 118,314, about 17,153 fewer reads. Flight did not enter the hook.

## Measurements

The table shows median process CPU per operation in milliseconds. Changes compare the combined version to the original using the median of paired ratios. Parentheses give 95% bootstrap intervals over 5,000 resamples with seed 42. A ratio of displayed medians can differ from the paired change.

| Workload | Original | Views only | Views + bulk | Paired change |
| --- | ---: | ---: | ---: | ---: |
| [Focused ASCII, workerd](bulk-measurements.json.xz) | 0.503 | 0.417 | 0.209 | −57.51% (−59.32 to −56.90%) |
| [Focused ASCII, native x64](bulk-measurements.json.xz) | 0.386 | 0.354 | 0.119 | −69.31% (−70.44 to −68.83%) |
| [Warm HTML, workerd](bulk-three.json.xz) | 7.951 | 7.712 | 7.606 | −3.80% (−4.56 to −2.94%) |
| [Whole session, workerd](bulk-three.json.xz) | 6.670 | 6.549 | 6.528 | −2.48% (−3.00 to −1.88%) |

The focused benchmark decoded 17,152 ASCII bytes with a fatal UTF-8 decoder, rotating four instances through 48 measured batches. The fourth instance used the new compiler without the hook. It stayed within 1% of the original on both hosts. Each workerd batch had 12 requests and each native batch had 100 calls. With the hook held constant, the compiler change saved **49.7%** in focused workerd CPU and **65.9%** in native CPU. After the native allocation stress test including three 1 MiB inputs, linear memory fell from 48.13 MiB to 35.38 MiB.

In the storefront, the compiler’s additional warm HTML gain over views alone was inconclusive (+0.08%, −1.48 to +1.80%). Across the full session, adding the compiler optimization to the hook saved 1.63% (0.59 to 2.10%). The [longer control](bulk-control.json.xz) used the **new** compiler without the hook as its reference. Adding the hook reduced warm HTML CPU by 3.77% (2.88 to 4.02%). Comparing the two compilers with the hook enabled again showed no clear warm HTML difference (+0.39%, −0.32 to +1.66%). The full-session difference between them narrowed to −0.82% (−1.13 to +0.01%). Flight timing varied despite having zero bulk calls. The measurements do not support attributing the entire storefront gain to the compiler.

Both comparisons used 12 trials on one logical CPU per comparison, on a shared Linux x64 Ryzen 7 7800X3D on December 17, 2026. Each trial rotated three independent workerd processes after every Flight and HTML pair. Warm results exclude the first 60 pairs. The first run used 120 pairs per process and the control used 200. All 23,040 timed HTTP responses matched the reference. The split package grew by 2,076 bytes to 5,153,113 bytes, including 156 bytes from the compiler change.

A separate native run matched 1,280 embedded responses across four instances. Excluding the first eight pairs, the combined version used 7.1% less median paired CPU for HTML. This was a single session. Both WASI hosts also matched the storefront output, round-tripped all 256 byte values through `btoa` and `atob`, and decoded a 4,097-byte subview surrounded by invalid bytes.

## What to try next

The low-effort follow-up is to compare larger view chunks against 4,096 bytes. Only eight conversions ran per HTML response, so the remaining benefit from fewer calls is likely small. A larger project could combine strict UTF-8 validation and copying in Wasm, avoiding the JavaScript ASCII scan. It would have to preserve fatal decoding errors, offsets and shared-buffer behavior. Neither improvement has been measured.

## Reproduction

Use the [storefront setup](split.md#reproduction), Node 26.15.0, workerd 2026-12-16 and WABT. Set `prev` to a separate release build of `e22ec0789`. The archives record that checkout with local compiler edits. The final compiler reproduced identical split Wasm hashes. The archive labels `previous`, `intermediate` and `split` denote the reference, old compiler with hook, and new compiler with hook. Focused runs also label the new compiler without the hook `unmodified`.

```bash
./build.sh --check && ./build.sh --jobs 1
common=(--dd ../dd --workerd "$w/node_modules/.bin/workerd")
bench=(python3 -Bu tests/bench_worker_tiers.py "${common[@]}" --latin1 --intermediate "$prev" --default-only --interleave --trials 12)
taskset -c 3 "${bench[@]}" --previous "$prev" --pairs 120 --json build/three.json
taskset -c 3 "${bench[@]}" --previous build/bin/scriptw --pairs 200 --no-threads --json build/control.json
aot=$(sed -n 's/^WTIME_AOT_BIN=//p' build/toolchain.env)
for mode in focused native; do
  taskset -c 6 python3 -Bu tests/bench_decoder_gc.py "$mode" "${common[@]}" --aot "$aot" --trials 48 --latin1-previous "$prev" --json "build/$mode.json"
done
python3 scripts/report_worker_tiers.py docs/benchmarks/2026-12-17/bulk-three.json.xz --reference previous/default --route html --skip-pairs 60 --at 60
```

All 351 differential and related checks passed with the Node 24.19.0 oracle. The CLI, embedding, GC, UTF-8, linker, runtime library and Wasm effects suites passed. A separate [typed-view test](../../../tests/test_utf8.py) checks a shadowed length getter, mutation, detachment and a thrown error on both WASI hosts. Node 24 and 26 skipped the own length getter in the direct JavaScript comparison, so that case uses explicit expectations for the single length lookup.

On December 17, 2026 the following [pinned Test262 subset](https://github.com/tc39/test262/tree/61dc4de40b466df629a796773055b825e7a9e8fe) ran under wtime-aot x64 baseline in both applicable modes. All 386 executions across 197 files passed, with zero failures and zero unsupported cases.

```bash
mkdir -p build/opt/latin
paths=built-ins/String/fromCharCode,built-ins/Reflect/apply,built-ins/Reflect/construct,built-ins/Function/prototype/apply,built-ins/TypedArray/prototype/length,built-ins/TypedArray/prototype/subarray,built-ins/TypedArrayConstructors/internals/Get
taskset -c 2,4,5,7 python3 -Bu scripts/run_test262.py --paths "$paths" --both-modes --runner wtime-aot --jobs 4 --timeout 60 --json build/opt/latin/262.json
```
