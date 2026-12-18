# Await jobs and packed suspension frames

**Preview 7 keeps the existing frame and promise layouts.** Reusing the active request for await jobs and packing the live values at each suspension saved 49,912 requested bytes per Flight and HTML pair. The combined prototype reduced background compilation CPU by 5.57%, but full-session Worker CPU rose 2.17% and Flight p95 CPU rose 42.67%. The prototype patches below apply independently to `e49f1453a`.

## Release comparison

The release includes the [earlier frame-copy optimization](background.md), [temporary record and UTF-8 view elimination](https://github.com/mewhhaha/scriptw/commit/51912b59c) and [private iterator result elimination](https://github.com/mewhhaha/scriptw/commit/ec81ede3f). We compared the release build with the compiler from the preview 6 tag on the production DD storefront. The following gains are for the complete release. The experiments on this page are excluded.

| Measurement | Preview 6 | Preview 7 | Paired change and 95% interval |
|---|---:|---:|---:|
| [Worker CPU, 320 responses](frames-release-worker.json.xz) | 1,870.93 ms | 1,778.93 ms | −4.47% [−5.16, −4.26] |
| Warm Flight p95 wall time | 4.553 ms | 3.683 ms | −15.33% [−19.68, −12.51] |
| Warm HTML p95 wall time | 10.684 ms | 9.767 ms | −8.47% [−12.45, −1.63] |
| [Native x64 CPU, 512 warm responses](frames-release-native.json.xz) | 1,879.26 ms | 1,758.95 ms | −6.65% [−7.07, −6.26] |
| Split Wasm bytes | 5,153,350 | 5,135,969 | −17,381 bytes |

Each host ran 12 paired trials. Times are medians. Changes are medians of within-trial ratios with 5,000 paired bootstrap resamples. Worker timing includes startup, compilation and the HTTP session. Both hosts checked responses against Node with loader timing normalized.

## Where the allocations came from

The [allocation profiler](../../../tests/profile_render_allocations.py) now marks generator frame allocations and counts actual jobs as the queue advances. On each await resume it follows the generator's frame to the callee and maps its table slot to the unsplit program's IR function. The [report](../../../scripts/report_async_jobs.py) checks matching job totals and per-function resume counts for each route. The split build uses different function IDs.

The fourth checked pair had **545 promise jobs, including 248 await resumes**. The synchronous `entries` generator accounted for 22 frames requesting 5,808 bytes and no await jobs. The three HTML calls to `pipeTo` requested 648 frame bytes and resumed 48 times. The profiler attributes 11,232 bytes to `pipeTo` as the nearest compiled caller. Queue work outside that stack is counted separately.

| Counter profile | Requested allocations | Requested bytes | Frame bytes |
|---|---:|---:|---:|
| [Reference](frames-base.json.xz) | 32,012 | 3,331,270 | 43,960 |
| [Reuse await requests](frames-job.json.xz) | 31,764 | 3,311,430 | 43,960 |
| [Pack frames](frames-pack.json.xz) | 32,012 | 3,301,198 | 13,888 |
| [Both](frames-packjob.json.xz) | 31,764 | 3,281,358 | 13,888 |
| [Lazy reaction arrays](frames-lazy.json.xz) | 31,656 | 3,302,790 | 43,960 |
| [Lazy arrays and request reuse](frames-lazyjob.json.xz) | 31,408 | 3,282,950 | 43,960 |
| [All three](frames-lazypackjob.json.xz) | 31,408 | 3,252,878 | 13,888 |

**Request reuse.** The active request already owns an input slot that will be overwritten on resume. The prototype saves the awaited promise there and enqueues the generator in the existing FIFO. This removes one 80-byte array per await. The follow-up allocates a listener array only for a pending promise with subscribers and detaches it after settlement.

**Packing.** The [liveness analysis](suspension.md) follows normal and exceptional successors and loops, excluding GC-only spill reads. Each suspension assigns consecutive slots to its live locals and pending operands. Its continuation restores the same sequence. The frame reserves the largest simultaneous set and clears unused trailing words to prevent the conservative collector from retaining stale references. Arguments follow the packed area. This cuts requested frame storage by 68.4%. The collector still scans the remaining words conservatively. The byte reduction measures allocation, not time saved tracing roots.

## What happened to request CPU

Each row compares an independent build with `e49f1453a` in eight paired trials on the same host. Values are paired percentage changes. Flight and HTML p95 are warm Worker process CPU. The last column counts collections over 256 warm native pairs, identical in every trial for a given build.

| Prototype | Session CPU and 95% interval | Flight p95 | HTML p95 | Native CPU | Flight / HTML collections |
|---|---:|---:|---:|---:|---:|
| [Request reuse](frames-job.patch.xz) | +2.61% [+1.72, +3.85] | +3.56% | +7.56% | −3.91% | 35 / 75 |
| [Packed frames](frames-pack.patch.xz) | +3.23% [+1.67, +4.56] | +46.63% | +6.50% | −1.05% | 36 / 74 |
| [Both](frames-packjob.patch.xz) | +2.17% [+1.09, +3.27] | +42.67% | +2.72% | −1.87% | 31 / 77 |
| [Lazy arrays](frames-lazy.patch.xz) | +1.20% [+0.48, +2.02] | +28.41% | +1.97% | +1.10% | 36 / 74 |
| [Lazy arrays and reuse](frames-lazyjob.patch.xz) | −0.17% [−0.32, +0.34] | +30.01% | −5.02% | −3.24% | 31 / 77 |
| [All three](frames-lazypackjob.patch.xz) | +1.35% [+0.56, +2.38] | +24.41% | +1.75% | +0.08% | 28 / 80 |
| [Early GC](frames-early.patch.xz) | +1.38% [+0.95, +1.79] | +1.26% | −2.98% | +1.07% | 0 / 122 |
| [Early GC and all three](frames-earlylazypackjob.patch.xz) | +2.28% [+1.62, +2.58] | +5.78% | +6.81% | −0.11% | 0 / 115 |
| [Early GC and both](frames-earlypackjob.patch.xz) | +2.37% [+1.18, +3.45] | +2.03% | +5.55% | −0.43% | 0 / 116 |
| [Index change](frames-index.patch.xz) | −0.29% [−0.43, +0.78] | +0.42% | +1.29% | −0.19% | 5 / 105 |
| [Index, early GC and all three](frames-indexearlylazypackjob.patch.xz) | +2.09% [+0.96, +2.47] | +0.94% | +8.59% | −0.02% | 0 / 115 |
| [Index, early GC and both](frames-indexearlypackjob.patch.xz) | +1.92% [+1.33, +3.10] | −0.70% | +7.90% | −0.64% | 0 / 116 |

**Why the tail moved.** The [baseline](frames-base-gc.json.xz) collected on five Flight and 105 HTML requests. Changing the allocation stream moved collections onto Flight with [request reuse](frames-job-gc.json.xz), [packing](frames-pack-gc.json.xz) and [both](frames-packjob-gc.json.xz). The combined build reduced total collections from 110 to 108. The separate [compiler CPU trace](frames-cpu.json.xz) measured a change of −5.57% [−9.99, −0.57] for that build. Neither reduction offset the Worker regression.

**Scheduling.** The [early policy](frames-early-gc.json.xz) allows collection between jobs once the current call has allocated 2 MiB and the total charge reaches 7 MiB. The normal 8 MiB limit stays intact. [With both optimizations](frames-earlypackjob-gc.json.xz), the policy moved all collections to HTML but needed eight extra collections. Using 6 MiB instead moved the count to 128 both [alone](frames-earlyidle-gc.json.xz) and [with both](frames-earlyidlepackjob-gc.json.xz). These two [6 MiB](frames-earlyidle.patch.xz) [variants](frames-earlyidlepackjob.patch.xz) only ran the phase probe.

**Indexing.** Index construction accounted for 43.5% of the median phase share on baseline HTML collections. The [index variant](frames-index-gc.json.xz) tentatively writes the next entry and advances only if the block owns the boundary. This trades an extra scratch word and redundant stores for fewer unpredictable branches. Both [packed versions](frames-indexearlypackjob-gc.json.xz) with [early collection](frames-indexearlylazypackjob-gc.json.xz) still used more CPU overall. The phase profiles were collected separately and host load varied. Use the paired timings to compare builds.

## Reproduction and verification

Follow the [storefront setup and benchmark commands](background.md#reproduction) with the following substitutions. Apply one patch per build with `xz -dc "$patch" | git apply`. The reference for the four experimental rows is `e49f1453a`. Run with eight trials. Each name below corresponds to the suffix in `frames-<name>.patch.xz`. For the release comparison use 12 trials, preview 6 as the reference and preview 7 as the only candidate.

| Raw runs | `--compiler` | `--intermediate` | `--control` |
|---|---|---|---|
| [Worker](frames-worker.json.xz) and [native](frames-native.json.xz) | packjob | job | pack |
| [Worker](frames-lazy-worker.json.xz) and [native](frames-lazy-native.json.xz) | lazypackjob | lazy | lazyjob |
| [Worker](frames-early-worker.json.xz) and [native](frames-early-native.json.xz) | earlypackjob | early | earlylazypackjob |
| [Worker](frames-index-worker.json.xz) and [native](frames-index-native.json.xz) | indexearlypackjob | index | indexearlylazypackjob |

```bash
d=docs/benchmarks/2026-12-18
python3 tests/profile_render_allocations.py --dd ../dd --compiler "$compiler" --jobs --json build/profile.json
python3 tests/profile_gc_slices.py --dd ../dd --compiler "$compiler" --pairs 280 --json build/phases.json
python3 scripts/report_async_jobs.py "$d"/frames-{base,job,pack,packjob,lazy,lazyjob,lazypackjob}.json.xz
python3 scripts/report_gc_slices.py --skip-pairs 24 "$d"/frames-*-gc.json.xz
python3 scripts/report_worker_cpu.py "$d/frames-cpu.json.xz" --limit 0
python3 scripts/report_gc_slices.py --reference previous "$d"/frames-{release-,lazy-,early-,index-,}{worker,native}.json.xz
```

The combined request and frame build and the release build each passed 368 differential and related checks and 16 embedding tests with Node 24.19.0 and native wtime-aot. New cases cover reentrant requests, queued returns, catch and finally, conditional assignments and pending operands.

On December 18, 2026 the [combined prototype](frames-packjob-262.json.xz) passed 716 of 716 executions in its pinned Test262 subset with 0 failures and 0 unsupported. The [release build](frames-release-262.json.xz) passed 1,790 of 1,790 executions over 916 files in its pinned subset with 0 failures and 0 unsupported. Both ran with wtime-aot x64. These are separate subsets. The first command ran in the prototype checkout and the second from the release checkout.

```bash
python3 scripts/run_test262.py --paths language/expressions/await,language/expressions/yield,language/expressions/async-generator --runner wtime-aot --jobs 3 --json ../packjob-262.json
taskset -c 6,8,10,12 python3 -Bu scripts/run_test262.py --paths language/expressions/await,language/expressions/yield,language/expressions/async-generator,built-ins/Promise/prototype/then,built-ins/Promise/resolve,language/expressions/instanceof,language/expressions/array --both-modes --runner wtime-aot --jobs 4 --timeout 60 --json build/opt/framepack/release-262.json
```
