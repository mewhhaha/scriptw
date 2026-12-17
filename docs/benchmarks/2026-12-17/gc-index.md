# GC region flags and incremental indexing

**The [flag guard](https://github.com/mewhhaha/scriptw/commit/9bd9a1b6718fbd8f867d29d3a807cee1937d55a0) eliminated all 554,889 redundant stores in the React Worker trace.** Full-session CPU changed by +0.14% across 24 paired trials, with a 95% interval of −0.34% to +0.73%. We kept the guard for the reduction in writes. There was no measurable speedup.

## What changed

The [region sweep](regions.md) uses the low bit of one aligned index pointer per 4 KiB group. Previously, every large block, cached block and traced object wrote the flag even if an earlier block had already set it. The guard checks the bit in the pointer we already load. Only the first pin writes it back. The next collection initializes every pointer again.

| One 320-response session | [Baseline](index-base-profile.json.xz) | [Guard](index-guard-profile.json.xz) | [On demand](index-lazy-profile.json.xz) | [512 B](index-wideguard-profile.json.xz) |
|---|---:|---:|---:|---:|
| Flag stores | 649,933 | 95,044 | 95,044 | 95,044 |
| Duplicate stores | 554,889 | 0 | 0 | 0 |
| Entries built eagerly | 3,085,763 | 3,085,763 | 771,463 | 1,542,901 |
| Entries filled on demand | 0 | 0 | 208,648 | 0 |
| Header reads to resolve mark candidates | 2,969,361 | 2,969,361 | 4,236,542 | 4,335,144 |
| Split Wasm bytes | 5,153,284 | 5,153,317 | 5,153,404 | 5,153,317 |

All four builds indexed 6,001,236 blocks, marked 549,501 and made 2,886,179 sweep header reads. The nine full and 60 minor collections occurred at the same request positions with matching live heap bounds. Peak linear memory was 15,728,640 bytes throughout. The 512-byte variant reached different intermediate memory sizes at 20 positions.

## Can we reuse the previous index?

The [diagnostic host](../../../tests/profile_render_gc.py) reconstructs the owner of every 256-byte boundary by walking block headers. It compares each entry with the previous collection at the same heap address. Pointers are compared without the region flag. When the trace base moves by a nonmultiple of 256 bytes the boundaries no longer align.

* Of 3,085,763 entries, 2,250,776 had a comparable predecessor and 1,121,592 had the same owner address.
* All 16 pointers matched in 45,371 of 192,827 complete 4 KiB groups. These groups contained just **180,989 of 6,001,236 block starts (3.02%)**. Large buffers cover many boundaries with very few headers.
* Marking made 1,019,187 lookups but used just 278,720 distinct slots across collections (9.03%). Of those slots, 100,655 had the same owner address as before.

These are opportunities to reuse pointer values. A split or a reallocation can change headers between boundaries without changing any sampled pointer. The collector also clears free links and recognizes cached blocks during indexing. Safe cross-collection reuse would require dirty tracking for these actions, a persistent location for the scratch index and explicit invalidation on a change of trace base. Given the limited coverage we tested two simpler alternatives.

**[On-demand prototype](index-lazy.patch.xz)** — Clear the scratch index, build one anchor per KiB and fill missing 256-byte entries on the first lookup. Each miss walks from the anchor to the block crossing the requested boundary. The owner of that boundary may precede the target object. We checked every populated slot and verified that unused slots stayed zero. This saved 68.24% of pointer initializations but added 42.68% more header reads during marking, plus a bulk clear. It still visits every block during index construction.

**[Wider index](index-wideguard.patch.xz)** — Build one entry every 512 bytes and scan farther on each lookup. This halved the number of entries but raised header reads during marking by 46.00%. Both experiments included the flag guard. We retained the eager 256-byte index.

## Timing

![Full process CPU through 10, 80 and 320 Worker responses](index-worker.svg)

The [baseline](https://github.com/mewhhaha/scriptw/commit/2a1cc62db520711117d4d91415f061e94d95dbe0) already skips dead regions. Timed Workers carried no probes. Each process served 160 alternating Flight and HTML pairs, including startup and background compilation in process CPU. The harness rotated the starting order and interleaved Workers after every pair. All 26,880 responses matched Node.

| Run | Paired full-session CPU change and 95% interval |
|---|---:|
| [Guard vs baseline](index-guard.json.xz), 12 trials | +0.26% [−0.20, +0.90] |
| [Three-way](index-tri.json.xz), guard vs baseline, 12 trials | −0.33% [−0.77, +1.01] |
| Three-way, on demand vs baseline | +0.33% [−0.82, +1.46] |
| Three-way, on demand vs guard | +0.59% [−0.48, +0.90] |
| [512 B vs baseline](index-compare.json.xz), 12 trials | +0.02% [−0.96, +0.31] |

After 60 warmup pairs, the pooled guard result was −1.07% [−3.29, +2.58] on Flight and +0.12% [−0.94, +2.07] on HTML.

![Native paired CPU by survivor spacing and edge workload](index-native.svg)

We repeated the [native region workloads](regions.md#native-x64) on x64. The guard ran [12 pairs](index-guard-native.json.xz) and [28 more](index-guard-repeat.json.xz) per case. All ten pooled intervals included zero. The [on-demand trial](index-lazy-native.json.xz) cost 6.82% more CPU [5.23, 8.48] when keeping every 16th record. The [512-byte trial](index-wideguard-native.json.xz) cost 2.39% more [0.04, 25.01] on every 128th record and 5.16% more [0.36, 24.83] on HTML. These two exploratory runs used 12 pairs each. The shared host was busy and some intervals were wide.

## What to try next

* **Small experiment** — Count how often successive mark candidates resolve to the same block. A one-entry cache would be cheap to prototype. Its opportunity is some fraction of the 2.97 million owner-search reads. Extra comparisons on one million lookups could outweigh savings if candidates rarely repeat.
* **Larger change** — Separate known allocation starts from interior pointers when tracing compiler-proven roots. Direct marking could bypass the index for those roots while conservative words still need owner resolution. This needs a compiler and runtime audit of every pointer source and tests covering views, split reservations and weak references. Measure the share of proven starts before changing the root format.

The [pointer lookup study](pointers.md) tested both ideas and measured preview 6 against preview 5.

## Reproduction

Measured December 17, 2026 on shared Linux x64, Ryzen 7 7800X3D, goosew v2026.6-2, wtime-aot v0.14.0, Node 26.15.0 and workerd 2026-12-16. Changes use the median of paired ratios and 95% bootstrap intervals over 5,000 resamples, seed 42. Pooled results combine pairs before resampling. Compare within pairs because host load varied.

Use the [storefront setup](split.md#reproduction). Build the baseline, guard and two experimental checkouts with `./build.sh --check && ./build.sh --jobs 1`. Apply each linked patch to a separate baseline checkout with `xz -dc FILE | git apply -`. Set `base`, `guard`, `lazy` and `wide` to absolute paths to the four `build/bin/scriptw` files. Use the retained checkout for the tools.

```bash
common=(--dd build/rsc/dd --workerd build/opt/worker/node_modules/.bin/workerd)
for name in base guard lazy wide; do
  step=1
  if [[ $name == lazy ]]; then step=4; fi
  taskset -c 6 python3 -Bu tests/profile_render_gc.py "${common[@]}" --compiler "${!name}" --lifetimes --index --index-step "$step" --json "build/$name-index.json"
  python3 scripts/report_lifetimes.py "build/$name-index.json"
done
timing=("${common[@]}" --default-only --interleave --previous "$base" --pairs 160 --trials 12)
taskset -c 3 python3 -Bu tests/bench_worker_tiers.py "${timing[@]}" --compiler "$guard" --json build/guard.json
taskset -c 5 python3 -Bu tests/bench_worker_tiers.py "${timing[@]}" --intermediate "$guard" --compiler "$lazy" --json build/tri.json
taskset -c 3 python3 -Bu tests/bench_worker_tiers.py "${timing[@]}" --compiler "$wide" --json build/wide.json
for name in guard lazy wide; do
  python3 -Bu tests/bench_gc_regions.py --previous "$base" --current "${!name}" --cpu 4 --rounds 12 --json "build/$name-native.json"
done
python3 -Bu tests/bench_gc_regions.py --previous "$base" --current "$guard" --cpu 4 --rounds 28 --json build/guard-repeat.json
d=docs/benchmarks/2026-12-17
python3 scripts/report_lifetimes.py "$d/index-guard-profile.json.xz" --worker "$d/index-final-samples.json.xz" --control "$d/index-final-control.json.xz" --sessions "$d"/index-{guard,tri}.json.xz
python3 scripts/report_worker_tiers.py "$d/index-tri.json.xz" --reference previous/default --label previous/default Baseline --label intermediate/default Guard --label split/default "On demand" --at 10 80 320 --svg "$d/index-worker.svg"
python3 scripts/report_native.py --series Guard "$d/index-guard-native.json.xz" --series "Guard repeat" "$d/index-guard-repeat.json.xz" --series "On demand" "$d/index-lazy-native.json.xz" --series "512 B" "$d/index-wideguard-native.json.xz" --svg "$d/index-native.svg"
```

The [independent allocation counters](index-final-samples.json.xz) and [GC control](index-final-control.json.xz) agreed with the detailed profile over their shared windows. The final compiler emitted identical Wasm to the measured guard for all Worker chunks and all ten native inputs. With Node 24.19.0 it passed 358 differential and related checks, 15 GC loop tests, 16 embedding tests and three Wasm effect checks.

On December 17, 2026 the following [pinned Test262 subset](https://github.com/tc39/test262/tree/61dc4de40b466df629a796773055b825e7a9e8fe) ran under wtime-aot x64 baseline in both applicable modes. Across 402 files, 803 executions passed, 0 failed and 0 were unsupported.

```bash
mkdir -p build/opt/index-gc
paths=built-ins/WeakMap,built-ins/WeakSet,built-ins/WeakRef,built-ins/FinalizationRegistry,built-ins/TypedArray/prototype/subarray,built-ins/ArrayBuffer/prototype/slice
taskset -c 8,9,10,15 python3 -Bu scripts/run_test262.py --paths "$paths" --both-modes --runner wtime-aot --jobs 4 --timeout 60 --json build/opt/index-gc/subset.json
```
