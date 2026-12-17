# Skipping dead regions during GC

**The [4 KiB sweep](https://github.com/mewhhaha/scriptw/commit/2cc14a074c9adf1dcf11aec7850db4e9e399ba9d) eliminated 53.66% of sweep header reads.** Native routing used 3.53% less CPU and HTML used 2.88% less. The React Worker showed no clear full-session speedup. Across 32 paired trials, process CPU changed by −0.13% with a 95% interval of −0.67% to +0.19%.

## What the collector can skip

We repeated the [occupancy analysis](heap.md) on the [baseline with RegExp caching](https://github.com/mewhhaha/scriptw/commit/a82ffb731583cac4d6f767b7493ef3974110ae23). Of 5,992,719 block headers below the live ends, 4,240,911 were in complete, aligned 4 KiB regions with no live bytes. Large buffers need their own free-list entries. Excluding regions with any header that prevents coalescing left 3,381,730 potential skips (56.43%). At 64 KiB, only 230,929 qualified (3.85%).

The [collector](../../../src/rt_gc.goose) already indexes the block overlapping each 256-byte boundary to resolve interior pointers. The first pointer in every group of 16 now carries one flag in its low bit. Indexing flags the groups where large or cached blocks start. Tracing flags groups where live blocks start, including those reached through weak collections. Marking masks the bit before following the pointer.

While merging dead small blocks, sweep can jump to the block crossing the next flagged boundary and resume its usual checks. It never splits a block at the boundary. The last live block bounds the search. Groups start at the current trace base, which can move during minor collections. This alignment and conservative treatment of large free runs explain why the measured savings differ from the occupancy estimate.

| React Worker including initialization | [Baseline](regions-base-profile.json.xz) | [Regions](regions-tuned-profile.json.xz) |
|---|---:|---:|
| Full / minor collections | 9 / 60 | 9 / 60 |
| Blocks indexed | 6,001,236 | 6,001,236 |
| Blocks marked | 549,501 | 549,501 |
| Sweep header reads | 6,228,524 | 2,886,179 |
| Peak linear memory, bytes | 15,728,640 | 15,728,640 |
| Split Wasm bytes | 5,153,097 | 5,153,284 |

The [probe](../../../tests/profile_render_gc.py) counts executed 64-bit header loads. A header that stops a run can be read again by the outer loop. The probe verifies each index pointer and checks that every marked or large block starts in a flagged group. All 69 collection snapshots and per-request allocation counts matched the baseline. The [GC control](regions-tuned-control.json.xz) and [independent allocation counters](regions-tuned-samples.json.xz) also agreed over their shared windows.

## Worker sessions

![Process CPU through 10, 80 and 320 responses](regions.svg)

Every timed process served 160 alternating Flight and HTML pairs. Trials rotated the starting order and interleaved Workers after each pair. The timings include launch and background compilation. All 73,600 responses across the seven runs matched Node. The timed Workers carried no probes.

| Session comparison | Trials | Paired process CPU change and 95% interval |
|---|---:|---:|
| [Regions](regions-tuned.json.xz) vs baseline | 12 | +0.02% [−0.47, +1.57] |
| [Three-way](regions-confirm.json.xz), regions vs baseline | 20 | −0.39% [−0.87, +0.19] |
| Three-way, compact loop vs baseline | 20 | −0.04% [−1.29, +1.11] |
| [Compact repeat](regions-repeat.json.xz) vs baseline | 16 | −0.56% [−1.09, +0.23] |

The retained version used less CPU in 19 of 32 pairs. After dropping 60 warmup pairs, Flight changed by −0.51% [−1.35, +1.65] and HTML by −0.26% [−1.13, +0.65]. At the 69 request positions where the separate probe collected, CPU changed by −0.91% [−2.20, +0.64]. This last comparison uses request positions as a proxy because timed sessions do not report collections.

An [early prototype](regions-tagged.json.xz) measured −0.17% over 10 pairs. That small gain did not hold up consistently. We also tested two ways to reduce bookkeeping.

* [Pinning blocks that span two index boundaries](regions-stream.patch.xz) left [3,727,349 reads](regions-stream-profile.json.xz). The [12-pair run](regions-stream.json.xz) measured +0.27% [−1.21, +0.70]. In a [14-trial comparison](regions-tri.json.xz) against the [same loop without skipping](regions-control.patch.xz), the change was +0.21% [−0.70, +1.49].
* A [separate flag map](regions-side.patch.xz) measured [−0.20% over 14 pairs](regions-side.json.xz) [−0.48, +0.15]. Its [heap trace](regions-side-profile.json.xz) showed two more Wasm pages at peak and 13,848 more conservative marks. We kept the existing memory layout.

## Native x64

The [native harness](../../../tests/bench_gc_regions.py) checks stdout against Node. Four loops create 500,000 records and keep every Nth record in a rotating array of up to 2,048 roots. The six edge programs perform 50 warmup batches and 1,024 further batches. Child CPU includes startup, warmup and output. Each comparison alternates execution order and discards two warmup pairs.

| Native workload | Regions, 40 pairs with 95% interval | Compact, 40 pairs |
|---|---:|---:|
| Keep every record | −2.26% [−3.55, −1.22] | −2.20% |
| Every 16th | −4.61% [−8.08, +1.63] | +0.55% |
| Every 128th | +0.80% [−0.26, +1.66] | +0.48% |
| Every 1,024th | −1.48% [−2.39, −0.35] | −1.11% |
| JSON API | −0.20% [−1.42, +6.06] | −0.22% |
| Router | −3.53% [−4.50, −1.03] | −3.15% |
| Query | −3.54% [−7.87, −0.17] | −1.74% |
| Middleware | −3.93% [−10.97, +1.65] | −2.18% |
| HTML | −2.88% [−7.29, −1.89] | −1.17% |
| Nested result | −0.12% [−3.14, +1.79] | +3.42% |

The [compact loop](regions-compact.patch.xz) saved five Wasm bytes and achieved the [same read count](regions-compact-profile.json.xz). It regressed nested results by 3.42% [0.83, 7.28] and every 16th record by 0.55% [0.19, 2.00]. We kept the version with the explicit live-end check. The native data includes [12 pairs](regions-tuned-native.json.xz) and [28 more](regions-tuned-repeat.json.xz) for regions, plus the compact [first run](regions-compact-native.json.xz) and [repeat](regions-compact-repeat.json.xz).

![Native CPU changes in each run](regions-native.svg)

## Remaining cost

Separate sampling runs attributed 6.09% of Flight and 3.60% of HTML Wasm samples to indexing at [baseline](regions-base-phases.json.xz), 6.66% and 5.39% with [regions](regions-tuned-phases.json.xz), and 6.45% and 5.07% with the [compact loop](regions-compact-phases.json.xz). The sample totals varied substantially. These shares locate work but cannot establish an absolute time change. Indexing still walks all six million blocks and marking now writes region flags.

* **Near term** — Count duplicate flag stores and try suppressing them within a group. This is a small experiment with a limited ceiling. The 549,501 marks touched at most 95,044 flagged groups, but a branch or extra load can cost more than a cached store.
* **Longer term** — Maintain the interior-pointer index across collections and rebuild only changed ranges. This could remove part of a phase responsible for roughly 5–7% of sampled Wasm work. It requires tracking splits, reused holes, coalescing, rewinds and moving trace bases. Measure the extra allocation cost before adopting it.

The [indexing follow-up](gc-index.md) eliminated the duplicate flag stores and tested how much of the index can be reused or built on demand.

## Reproduction

Measured December 17, 2026 on shared Linux x64, Ryzen 7 7800X3D, goosew v2026.6-2, wtime-aot v0.14.0, Node 26.15.0 and workerd 2026-12-16. Checks and other jobs overlapped some runs. Compare within each pair. Changes use the median of paired ratios and a 95% bootstrap interval over 5,000 resamples with seed 42. For pooled estimates concatenate the pairs before resampling. Intervals are per workload.

Follow the [storefront setup](split.md#reproduction). Build the baseline, retained version and compact patch in separate checkouts with `./build.sh --check && ./build.sh --jobs 1`. Each patch applies to the baseline with `xz -dc FILE | git apply -`. Set `prev`, `regions` and `compact` to absolute paths to their respective `build/bin/scriptw` files. Run the new tools from the retained checkout.

```bash
common=(--dd build/rsc/dd --workerd build/opt/worker/node_modules/.bin/workerd)
for name in prev regions compact; do
  extra=()
  if [[ $name == prev ]]; then extra+=(--untagged-index); fi
  taskset -c 6 python3 -Bu tests/profile_render_gc.py "${common[@]}" --compiler "${!name}" "${extra[@]}" --lifetimes --json "build/$name-profile.json"
  taskset -c 6 python3 -Bu tests/profile_render.py "${common[@]}" --compiler "${!name}" --gc-phases --json "build/$name-phases.json"
done
for name in regions compact; do
  for rounds in 12 28; do
    python3 -Bu tests/bench_gc_regions.py --previous "$prev" --current "${!name}" --cpu 4 --rounds "$rounds" --json "build/$name-$rounds.json"
  done
done
timing=("${common[@]}" --default-only --interleave --previous "$prev" --pairs 160)
taskset -c 3 python3 -Bu tests/bench_worker_tiers.py "${timing[@]}" --trials 12 --compiler "$regions" --json build/regions.json
taskset -c 5 python3 -Bu tests/bench_worker_tiers.py "${timing[@]}" --trials 20 --intermediate "$regions" --compiler "$compact" --json build/confirm.json
taskset -c 3 python3 -Bu tests/bench_worker_tiers.py "${timing[@]}" --trials 16 --compiler "$compact" --json build/repeat.json
d=docs/benchmarks/2026-12-17
python3 scripts/report_lifetimes.py "$d/regions-tuned-profile.json.xz" --worker "$d/regions-tuned-samples.json.xz" --control "$d/regions-tuned-control.json.xz" --sessions "$d"/regions-{tuned,confirm}.json.xz
python3 scripts/report_worker_tiers.py "$d/regions-confirm.json.xz" --reference previous/default --label previous/default Baseline --label intermediate/default Regions --label split/default Compact --at 10 80 320 --svg "$d/regions.svg"
python3 scripts/report_native.py --series Regions "$d/regions-tuned-native.json.xz" --series "Regions repeat" "$d/regions-tuned-repeat.json.xz" --series Compact "$d/regions-compact-native.json.xz" --series "Compact repeat" "$d/regions-compact-repeat.json.xz" --svg "$d/regions-native.svg"
```

With Node 24.19.0 the retained compiler passed 358 differential and related checks, 15 GC loop tests, 16 embedding tests and three Wasm effect checks. The new [view stress test](../../../tests/test_gc_loops.py) checks sparse references to buffers that cross multiple boundaries and verifies their contents after reuse on both native and portable hosts.

On December 17, 2026 the following [pinned Test262 subset](https://github.com/tc39/test262/tree/61dc4de40b466df629a796773055b825e7a9e8fe) ran under wtime-aot x64 baseline in both applicable modes. Across 402 files, 803 executions passed, 0 failed and 0 were unsupported.

```bash
mkdir -p build/opt/region-gc
paths=built-ins/WeakMap,built-ins/WeakSet,built-ins/WeakRef,built-ins/FinalizationRegistry,built-ins/TypedArray/prototype/subarray,built-ins/ArrayBuffer/prototype/slice
taskset -c 8,9,10,15 python3 -Bu scripts/run_test262.py --paths "$paths" --both-modes --runner wtime-aot --jobs 4 --timeout 60 --json build/opt/region-gc/subset.json
```
