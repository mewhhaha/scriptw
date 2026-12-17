# GC pointer lookups and preview 6

**Marking caller blocks directly saved 2.73% CPU in a nested loop with 16,384 caller records.** The [retained change](https://github.com/mewhhaha/scriptw/commit/625890af1980bd84e815422f64c751e31e413cc3) did not measurably change React Worker CPU. That workload collected between jobs and never entered the caller loop.

## Release comparison

![Process CPU for preview 5 and preview 6](pointers-worker.svg)

[Preview 6 vs preview 5](pointers-release.json.xz) used **4.08% less process CPU** [−4.82, −3.71] over 320 responses and won all 16 pairs. Median process CPU time fell from 2,745 ms in preview 5 to 2,599 ms in preview 6. The first ten responses changed by +0.71% [−2.22, +4.27]. After discarding 60 warmup pairs, Flight changed by −10.77% [−13.27, −9.36] and HTML by −3.19% [−3.98, −1.77]. Split Wasm grew from 5,152,687 to 5,153,350 bytes.

The release comparison includes [property caches](cache.md), [typed array reads](set.md), [RegExp reuse](rx.md), [region sweeping](regions.md), [flag guards](gc-index.md) and direct marking. The isolated comparisons below use the [build immediately before direct marking](https://github.com/mewhhaha/scriptw/commit/371142d9308d4fe67ba0df4b49bb567e81d669b0).

## Where the pointers came from

The [instrumented baseline](pointers-base-index.json.xz) recorded each in-range index lookup in order, labeled by call site. The host replayed the offsets against the intact heap immediately before sweep. Replayed search lengths matched the independent Wasm load counters in every collection.

| Source | Index lookups | Header reads | Exact payload starts |
|---|---:|---:|---:|
| Traced heap words | 1,010,512 | 2,950,715 | 822,298 |
| Old prefix | 6,751 | 14,025 | 3,931 |
| Globals | 1,074 | 2,811 | 1,074 |
| Weak collection values | 850 | 1,810 | 850 |
| All | 1,019,187 | 2,969,361 | 828,153 |

Of the remaining candidates, 409 landed on block headers and 190,625 elsewhere. Conservative scanning can encounter arbitrary integers and interior pointers. Even an aligned address can point inside a buffer. Observing a payload start in a trace does not prove that the compiler can subtract eight bytes from the next candidate.

Within collections, 469,607 lookups revisited a block. Only 92,864 immediately revisited the same block, covering 159,735 header reads. Just 9,419 repeated the exact previous pointer. Two experiments tested whether wider coverage would help.

* A [64-slot cache](pointers-cache.patch.xz) reused the cleared property cache during tracing and cleared it again before sweep. Its [measured counters](pointers-cache-index.json.xz) matched the simulation exactly. It avoided 201,231 lookups and 575,681 reads, but added hashing and a comparison to every candidate.
* A [temporary start bitmap](pointers-bitmap.patch.xz) recorded one bit per aligned header during indexing. It checked the range, alignment and bit before subtracting the header size. The [probe](pointers-bitprobe.patch.xz) validated every mask. Only [191,034 lookups](pointers-bitmap-index.json.xz) still used the index, with 345,807 search reads. The shortcut itself still loaded a header, and constructing the bitmap touched all six million blocks. Peak memory rose by three pages, from 15,728,640 to 15,925,248 bytes.

| Isolated change vs baseline | Worker process CPU, 12 paired trials | Native controls |
|---|---:|---|
| [Pointer cache](pointers-cache.json.xz) | −0.02% [−0.87, +0.68] | [12 pairs](pointers-cache-native.json.xz) |
| [Bitmap](pointers-bitmap.json.xz) | −0.37% [−1.15, +1.13] | [12 pairs](pointers-bitmap-native.json.xz) |
| [Direct caller marking](pointers-direct.json.xz) | −0.14% [−0.62, +0.63] | [12 pairs](pointers-direct-native.json.xz) |
| [Direct with local worklist head](pointers-local.json.xz) | +0.16% [−0.65, +1.08] | [12 pairs](pointers-local-native.json.xz) and [36 more](pointers-local-native2.json.xz) |

All builds agreed on the live bounds, marked counts and sweep reads across 69 collections. The [retained profile](pointers-release-index.json.xz) had the same pointer counts as baseline. We dropped the cache and bitmap. For the retained change the initial native run showed a 23.60% regression on every 1,024th record. The pooled result was −0.97% [−4.12, +1.41]. All six native edge control intervals included zero.

## When the compiler knows the boundary

The [compiler](../../../src/codegen.goose) saves the heap limit at frame entry. At a loop checkpoint, the [collector](../../../src/rt_gc.goose) walks from the first header up to that limit or the current heap end, whichever comes first. Advancing by whole block sizes proves each address is a header. The collector skips free holes and already marked cache blocks, links the others with a local worklist head and publishes the head before scanning spills. Arbitrary pointers still use the existing index.

The [nested loop](../../../tests/bench_gc_pointers.py) allocates 500,000 records, replaces children of caller objects and checks their contents after collection. The [first version](pointers-direct.patch.xz) updated the global worklist head per block. It showed no clear improvement on large heaps and cost 1.84% [0.04, 3.12] on the smallest. We kept the local head.

| Caller records | [Baseline reads](pointers-base-counts.json.xz) | [Retained reads](pointers-release-counts.json.xz) | Native CPU, 72 pairs |
|---|---:|---:|---:|
| 32 | 81,855 | 61,050 | +0.08% [−0.93, +1.31] |
| 4,096 | 1,299,661 | 905,896 | −1.79% [−2.61, −0.50] |
| 16,384 | 2,613,929 | 1,692,460 | −2.73% [−3.98, −1.74] |

![Paired native CPU by caller size](pointers-native.svg)

Counts come from temporary WASI modules. Timings use separate uninstrumented native executables. The initial prototype ran [18](pointers-direct-caller.json.xz) and [40](pointers-direct-repeat.json.xz) pairs. The retained version ran [40](pointers-local-repeat.json.xz) and [32](pointers-local-caller.json.xz) pairs. All ten native cases and the three caller programs check output against Node.

A small next experiment would count candidates by originating allocation kind to find pointer-free payloads. The ceiling is some fraction of the 1.01 million heap lookups. A larger change would emit precise tracing layouts for compiler-owned records. That could avoid scanning non-pointer words altogether, at the cost of layout metadata and a correctness audit of every affected allocation path.

## Reproduction

Measured December 17, 2026 on shared Linux x64, Ryzen 7 7800X3D, goosew v2026.6-2, wtime-aot v0.14.0, Node 26.15.0 and workerd 2026-12-16. Each Worker process served 160 alternating Flight and HTML pairs. Trials rotated the starting order, interleaved Workers after every pair and included launch and background compilation. All 40,960 timed responses matched Node. Changes are medians of paired ratios with 95% bootstrap intervals over 5,000 resamples, seed 42. We pooled matching pairs before resampling. Shared host load varied and some checks overlapped timing.

Follow the [storefront setup](split.md#reproduction). Build each checkout with `./build.sh --check && ./build.sh --jobs 1`. Set `prev`, `base`, `current` to absolute paths to preview 5, the isolated baseline and preview 6 `build/bin/scriptw` respectively. Set `cache`, `bitmap` and `direct` to the corresponding compilers built by applying the individual patches to that baseline with `xz -dc FILE | git apply -`. Use the new tools. For the bitmap trace only, apply the separate probe patch to these tools in a disposable checkout.

```bash
common=(--dd build/rsc/dd --workerd build/opt/worker/node_modules/.bin/workerd)
for name in base current cache; do
  taskset -c 6 python3 -Bu tests/profile_render_gc.py "${common[@]}" --compiler "${!name}" --index --lifetimes --json "build/$name-pointers.json"
  python3 scripts/report_lifetimes.py "build/$name-pointers.json"
done
for name in base current; do
  python3 tests/profile_gc_pointers.py --compiler "${!name}" --json "build/$name-counts.json"
done
for rounds in 40 32; do
  python3 tests/bench_gc_pointers.py --previous "$base" --current "$current" --cpu 4 --rounds "$rounds" --json "build/caller-$rounds.json"
done
timing=("${common[@]}" --pairs 160 --default-only --interleave)
for name in cache bitmap direct current; do
  cpu=3
  if [[ $name == direct || $name == current ]]; then cpu=5; fi
  taskset -c "$cpu" python3 -Bu tests/bench_worker_tiers.py "${timing[@]}" --previous "$base" --compiler "${!name}" --trials 12 --json "build/$name-worker.json"
done
taskset -c 3 python3 -Bu tests/bench_worker_tiers.py "${timing[@]}" --previous "$prev" --compiler "$current" --trials 16 --json build/preview6.json
d=docs/benchmarks/2026-12-17
python3 scripts/report_worker_tiers.py "$d/pointers-release.json.xz" --reference previous/default --label previous/default "Preview 5" --label split/default "Preview 6" --at 10 80 320 --svg "$d/pointers-worker.svg"
python3 scripts/report_native.py --series Direct "$d/pointers-direct-caller.json.xz" --series "Direct repeat" "$d/pointers-direct-repeat.json.xz" --series "Local head" "$d/pointers-local-repeat.json.xz" --series "Local head repeat" "$d/pointers-local-caller.json.xz" --svg "$d/pointers-native.svg"
```

With Node 24.19.0 the release passed 358 differential and related checks, 15 GC loop tests, 16 embedding tests, nine CLI tests, seven linker tests and three Wasm effect checks. On December 17, 2026 the following [pinned Test262 subset](https://github.com/tc39/test262/tree/61dc4de40b466df629a796773055b825e7a9e8fe) ran under wtime-aot x64 baseline in both applicable modes. Across 595 files, 1,189 executions passed, 0 failed and 0 were unsupported.

```bash
mkdir -p build/opt/pointer-gc
paths=built-ins/RegExp/prototype/exec,built-ins/TypedArray/prototype/set,built-ins/WeakMap,built-ins/WeakSet,built-ins/WeakRef,built-ins/FinalizationRegistry,built-ins/TypedArray/prototype/subarray,built-ins/ArrayBuffer/prototype/slice
taskset -c 8,9,10,15 python3 -Bu scripts/run_test262.py --paths "$paths" --both-modes --runner wtime-aot --jobs 4 --timeout 60 --json build/opt/pointer-gc/subset.json
```
