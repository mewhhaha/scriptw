# Can incremental GC recover the cost of array pair specialization?

**Keep the current collector.** Splitting the sweep reduced native Flight p95 CPU by up to 15.3% versus the [pair prototype](destructuring.md), but neither sweep policy improved full-session CPU in the actual split Worker. The best Flight latency result came from changing when a collection starts. That moved work to HTML and left the combined build 2.71% above the current compiler in workerd.

## Which requests paid?

![Number of Flight requests starting garbage collection or resuming a sweep](gc-slices.svg)

The [current compiler](gc-slices-main-phases.json.xz) started five collections on Flight and 105 on HTML. The [pair optimization](gc-slices-pair-phases.json.xz) started 38 on Flight and 71 on HTML. All four builds in each comparison served the same alternating storefront routes. The chart counts 256 Flight responses after 24 warmup pairs. A request that starts a collection and performs the first slice counts once.

The [phase probe](../../../tests/profile_gc_slices.py) placed markers around the index build, trace and sweep in temporary embedded Wasm. In the pair build, the median shares of a Flight collection were **30.3% indexing, 49.2% tracing and 20.5% sweeping**. The trace window includes weak processing and promotion. The sweep accounted for 20.2% on HTML. Even moving the entire sweep off a collecting request would leave roughly four fifths of its pause.

These percentages use elapsed time in a separate Node run. Each phase boundary crosses a host import. The CPU and latency results below come from uninstrumented builds. The collector still traces atomically, so none of these experiments imposes a hard time limit on an entire collection.

## Results

Changes in both tables are relative to the pair build **in the same trial**. Negative means lower cost. The final column compares the combined build to [main at 8b8ddb864](https://github.com/mewhhaha/scriptw/commit/8b8ddb864e0171a76d660bfe55d3bfec8b87fe49).

| Split workerd, 320 responses | Warm Flight CPU | Flight p95 wall time | Warm HTML CPU | Full CPU vs pair | Full CPU vs main |
|---|---:|---:|---:|---:|---:|
| [4 MiB slices](gc-slices-worker-fixed.json.xz) | +3.77% | −0.58% | +0.03% | +0.61% [−1.03, +2.59] | +2.30% |
| [Allocation-based slices](gc-slices-worker-charged.json.xz) | +2.33% | +6.17% | +0.80% | +2.18% [+1.48, +3.91] | +3.05% |
| [Job scheduling](gc-slices-worker-jobs.json.xz) | −13.44% | −21.72% | +4.56% | −0.36% [−0.38, +1.50] | +2.71% |

Job scheduling reduced warm Flight p95 wall time from a median 9.05 to 7.09 ms across trials. Its paired interval was −35.26% to −14.02%. The current compiler measured 6.53 ms in those trials. The 4 MiB and allocation-based latency intervals both included zero. On the current compiler **without** pair specialization, adding these sweep policies raised workerd session CPU by 4.24% and 3.80% respectively. The scheduling change alone measured +0.18% [−2.15, +1.30].

| Native x64, 512 warm responses | Flight CPU | Flight p95 CPU | HTML CPU | Combined CPU vs pair | Combined CPU vs main |
|---|---:|---:|---:|---:|---:|
| [4 MiB slices](gc-slices-fixed.json.xz) | −0.99% | −15.31% | −2.72% | −2.34% [−4.77, +0.31] | −2.18% |
| [Allocation-based slices](gc-slices-charged.json.xz) | −5.02% | −10.48% | −2.32% | −3.15% [−4.58, −0.96] | −1.86% |
| [Job scheduling](gc-slices-jobs.json.xz) | −11.00% | −11.84% | +3.01% | −1.34% [−1.89, +0.72] | +0.59% |

The 4 MiB native Flight p95 fell from 4.48 to 3.75 ms of thread CPU. Main measured 2.29 ms. Slicing reduced the highest costs but left the original regression visible. The [report tool](../../../scripts/report_gc_slices.py) also compares the fourth build, which applies each GC policy to main without the pair specialization.

## Why the sweep fell behind

The prototype completes marking and weak processing before JavaScript can resume. It copies one flagged index entry per 4 KiB into snapshot-backed storage and saves a sweep cursor. Only swept blocks can enter the free lists. Full collections, reachable weak slots and spans beyond the metadata capacity use synchronous sweeping. A new trace must drain any unfinished sweep first. Budgets are targets in bytes of heap scanned. A slice finishes the whole block it reaches.

* **[Fixed slices](gc-slices-fixed.patch.xz)** perform a first slice of up to about 4 MiB, then resume at the next request reservation. The [combined build](gc-slices-split-phases.json.xz) split 96 of 109 sweeps. Another 113 Flight requests resumed sweeping, bringing the number with GC work to 151. Peak linear memory rose from 15.69 to 16.63 MiB. The [GC-only control](gc-slices-control-phases.json.xz) grew from 15.94 to 20.31 MiB and split only 11 of 110 sweeps.
* **[Allocation-based slices](gc-slices-charged.patch.xz)** start at 2 MiB and resume between jobs as allocations catch up, aiming for two bytes swept per byte allocated. Resumes stop after three ordinary slices in a call. A new collection can still force completion. The [combined build](gc-slices-sharepair-phases.json.xz) reduced Flight resumes to 45. It reached 20.44 MiB and split just 30 of 109 sweeps. The [control](gc-slices-sharemain-phases.json.xz) split four of 110. Delayed reuse leaves fewer blocks available for new allocations, increasing the span to sweep.
* **[Doubling coverage](gc-slices-wide.patch.xz)** from 16 to 32 MiB let the [combined build](gc-slices-widepair-phases.json.xz) split 80 sweeps. It also reached 36.44 MiB and forced 54 drains. One HTML request swept 22,086,856 bytes across slices and a drain. The [control](gc-slices-widemain-phases.json.xz) reached 36.81 MiB. These are diagnostic runs only.
* A [smaller allocation threshold](gc-slices-small.patch.xz) alone increased collections from 41 to 80 over [192 warm native responses](gc-slices-small.json.xz). The 4 MiB threshold raised CPU by 3.36% [+0.04, +9.88] versus the pair build across six trials. Collecting more frequently did not solve the scheduling problem.

## Scheduling controls

The [first attempt](gc-slices-delay.patch.xz) allowed two additional MiB at request reservation and between jobs. Below this upper threshold the active call had to contribute at least one MiB before a collection could start. Both the [combined](gc-slices-pace-phases.json.xz) and [GC-only](gc-slices-pacedmain-phases.json.xz) versions moved all 103 collections to HTML. The pair build failed two of 16 embedding tests, `test_idle_maintenance_preserves_automatic_budget` and `test_old_references_across_automatic_collections`. The next reservation could skip a required collection after a 9 MiB request. The [native](gc-slices-delay.json.xz) and [workerd](gc-slices-worker-delay.json.xz) measurements document that rejected behavior.

The [corrected version](gc-slices-jobs.patch.xz) preserves the 8 MiB reservation check and uses the contribution rule only between jobs. Explicit collection requests still take priority. It recorded [20 Flight and 86 HTML collections](gc-slices-jobpair-phases.json.xz) with the pair optimization, and [zero Flight and 110 HTML](gc-slices-jobmain-phases.json.xz) without it. It passed the embedding checks. The cost moved between routes, with no clear full-session benefit.

**Next experiment.** Instrument the bytes requested from the bump allocator while an unfinished sweep still holds dead blocks. A small experiment could resume on a bin miss and measure whether earlier reuse offsets the extra allocator checks. Longer term, incremental marking addresses a larger share of the pause. It requires barriers for mutations of already scanned objects, explicit root handling and correct weak processing. The measured 49.2% trace share is an upper bound on the portion of a Flight pause this could distribute.

## Reproduction

Measured December 18, 2026 on Linux x64, Ryzen 7 7800X3D, goosew v2026.6-2, wtime-aot v0.14.0, Node 26.15.0 and workerd 2026-12-16. Follow the [storefront setup](../2026-12-17/split.md#reproduction). Use the scripts from this checkout. Build each compiler with `./build.sh --check && ./build.sh --jobs 1`. The baseline compiler source is unchanged since the [destructuring study](destructuring.md).

Set `base` to the baseline CLI path. Apply the [pair patch](destructuring-pair.patch.xz) for `pair`. Apply one decompressed GC patch to a separate baseline checkout for `control` and to a pair checkout for `candidate`. Each GC patch is independent. The small threshold trial omitted the fourth build. Use absolute CLI paths, the local workerd binary and WABT for the probes.

```sh
taskset -c 5 python3 tests/profile_gc_slices.py --dd ../dd --compiler "$candidate" --pairs 280 --json build/phases.json
taskset -c 1 python3 tests/bench_react_pairs.py --dd ../dd --previous "$base" --intermediate "$pair" --control "$control" --compiler "$candidate" --pairs 256 --trials 8 --json build/native.json
taskset -c 3 python3 tests/bench_worker_tiers.py --dd ../dd --workerd "$workerd" --previous "$base" --intermediate "$pair" --control "$control" --compiler "$candidate" --trials 8 --interleave --default-only --pairs 160 --json build/worker.json
python3 scripts/report_gc_slices.py --reference intermediate build/phases.json build/native.json build/worker.json
```

Repeat the probe for each build. Use CPU 6 for the corrected native scheduling run. The small threshold trial used 96 pairs. Raw reports label the baseline previous, the pair build intermediate and the combined version current in native data or split in workerd. Control is the GC change alone. The phase event payloads are indexed span, heap ceiling, sweep span, live end, slice budget and bytes advanced respectively. Budget 4,294,967,295 indicates a forced drain.

Native and diagnostic runs discard 24 warmup pairs. Workerd route windows omit 60 pairs. Session CPU includes launch and all 320 responses for workerd. Native CPU uses the calling thread, and workerd CPU covers the process. Peak linear bytes measure Wasm memory in embedded instances. All storefront runs compare responses with Node after normalizing loader times. Trial order rotates. Numbers are medians of paired ratios with 95% bootstrap intervals over 5,000 resamples, seed 42. Host load varied between experiments, so compare builds within each row.

The current compiler and the pair builds with fixed slices, allocation-based slices or corrected scheduling passed all 16 embedding tests with Node 24.19.0. For each of those three experimental builds, four native storefront snapshots were restored both directly and with an immediate explicit collection. All eight subsequent responses per restore matched Node. These checks cover the tested paths only. The compiler patches remain experiments.
