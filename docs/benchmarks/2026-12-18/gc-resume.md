# Sweeping on demand and incremental marking on React Server Components

**Keep the current collector.** Both prototypes helped some slow Flight requests in the [array-pair experiment](destructuring.md). Both increased CPU over a full workerd session, including when applied independently to main. The experimental patches below leave the production compiler unchanged.

## What changed for users?

Each row compares a GC change plus array-pair specialization against the pair build in the same eight trials. Negative means lower cost. The next column compares the combined build against [main at 9927cc26d](https://github.com/mewhhaha/scriptw/commit/9927cc26d48d16dae3c2fe3705e166618047d4a4). The last column isolates the GC change on main without the pair specialization.

| Host and policy | Flight p95 vs pair | Session CPU vs pair, 95% interval | Session CPU vs main | GC alone vs main CPU |
|---|---:|---:|---:|---:|
| [workerd, sweep assist](gc-resume-worker-assist.json.xz) | +4.92% | +1.88% [+0.54, +2.36] | +3.18% | +3.00% |
| [workerd, incremental mark](gc-resume-worker-mark.json.xz) | −13.46% | +10.14% [+9.10, +11.53] | +12.68% | +14.40% |
| [Native, sweep assist](gc-resume-native-assist.json.xz) | −18.10% | −1.96% [−6.07, −0.63] | −2.01% | +4.25% |
| [Native, incremental mark](gc-resume-native-mark.json.xz) | −7.74% | +4.65% [+3.41, +7.62] | +6.48% | +9.19% |

Workerd Flight p95 is wall time. Incremental marking took it from a median 8.38 to 7.16 ms across trials, with a paired interval of −25.99% to −6.19%. Main measured 5.23 ms. The sweep assist interval included zero [−5.55%, +10.30%]. Native Flight p95 is thread CPU. The assist reduced it from 5.32 to 4.50 ms, still above main at 2.57 ms. The machine was shared. Compare within each row, since load varied across runs.

## Why earlier reuse fell short

The [previous sweep policy](gc-slices.md) ran in 2 MiB slices charged to allocation. On the pair build, 5,648 requests for fresh blocks totaling 13.54 MiB occurred while a sweep was pending. Reusing those blocks sooner might recover some of the 4.75 MiB increase in peak memory. The [assist](gc-resume-assist.patch.xz) scans up to a 256 KiB target on a bin miss and retries once. It finishes whole blocks. Several misses can trigger several assists in one request.

| Checked build | Peak linear MiB | Fresh allocations | Fresh MiB | Fresh MiB while sweep pending |
|---|---:|---:|---:|---:|
| [Main](gc-resume-main.json.xz) | 15.94 | 20,921 | 3.27 | — |
| [Main with charged sweeps](gc-resume-charged-main.json.xz) | 20.31 | 14,802 | 3.12 | 2.41 |
| [Main with assists](gc-resume-assist-main.json.xz) | 20.31 | 7,019 | 6.45 | 5.33 |
| [Pair](gc-resume-pair.json.xz) | 15.69 | 89,065 | 17.88 | — |
| [Pair with charged sweeps](gc-resume-charged-pair.json.xz) | 20.44 | 15,945 | 14.62 | 13.54 |
| [Pair with assists](gc-resume-assist-pair.json.xz) | 18.25 | 12,678 | 25.69 | 21.94 |

The pair build made 2,208 assists. Pending misses dropped to 1,866, but the average remaining miss grew from 2.46 to 12.04 KiB. Finding small free blocks sooner cannot satisfy a large request for a different size class. The counts cover calls from the ordinary allocator to the bump allocator after rounding. Cumulative bytes and peak linear memory measure different things.

## What incremental marking distributed

[Tracing accounted for 49.2%](gc-slices.md) of Flight GC time in the pair experiment. That is an upper bound on the pause this approach could distribute. The [marking prototype](gc-resume-mark.patch.xz) takes a snapshot of the roots and scans the old generation synchronously. A 256 KiB owner index supports a young span of up to 16 MiB. An eligible minor trace yields its worklist and resumes at Promise or host reservation checkpoints, targeting 256 KiB per slice. Large objects finish in one slice. Full traces, large spans, weak processing and final sweeping remain synchronous. An explicit collection drains outstanding work first.

A deletion barrier marks overwritten references in the young snapshot before scalar stores, copies and fills. Newly allocated blocks append above the snapshot and survive this cycle. Reuse resumes after the sweep. The region scan stops at the last live block. When new allocations follow the snapshot, the collector links the unused tail separately. Extending the region scan across that tail broke its stopping condition in an early version.

| Warm responses | Incremental starts / collections | Resumes | Store checks | Active barrier calls | Words inspected | Newly queued blocks | Peak MiB |
|---|---:|---:|---:|---:|---:|---:|---:|
| [Main with marking](gc-resume-mark-main.json.xz) | 97 / 110 | 473 | 199,202,965 | 742,962 | 15,155 | 561 | 18.38 |
| [Pair with marking](gc-resume-mark-pair.json.xz) | 50 / 109 | 210 | 197,711,400 | 305,440 | 20,231 | 449 | 20.69 |

Only 9 of 38 Flight collections in the pair build used incremental marking. The other 41 incremental starts occurred on HTML. Neither build needed a forced drain in the warm profile. These are counts from a separate instrumented module. The timed modules contain no probes.

## Where the CPU went

A [separate workerd comparison](gc-resume-worker-cost.json.xz) kept the main JavaScript lowering and the prototype heap layout constant. Both synchronous variants built the same index and drained the trace immediately. Adding the guarded store helpers increased session CPU by **12.20% [+10.45, +13.45]**. Letting the guarded build yield added **0.64% [−1.40, +1.07]**. This measures the cost of the helper calls, checks and changed Wasm code together. Only 0.15% of store checks reached the active barrier on the pair build.

For this comparison previous is main, intermediate is [synchronous without store wrappers](gc-resume-plain.patch.xz), control is [synchronous with wrappers](gc-resume-idle.patch.xz) and split is incremental marking on main. Relative to main their session CPU changes were +0.27%, +11.73% and +13.09% respectively. Each patch applies independently.

**Next steps, estimated.** A small allocator experiment could count misses by size class and reserve assists for classes that frequently yield a usable block. It might limit wasted scanning, though the current results give little reason to expect a large session win. The larger opportunity is to have the compiler identify stores into fresh blocks and non-reference storage. Skipping those guards could recover part of the measured 12.20% cost. That requires proof across runtime helpers, aliases and bulk writes. The handoff test demonstrates how missing one necessary barrier can lose live data.

## Correctness and reproduction

Both GC policies passed all 16 embedding tests with and without the pair optimization on Node 24.19.0 and native x64. The [handoff probe](../../../tests/probe_gc_handoff.py) moves the only reference to a child into a new array during a suspended trace. Both marking builds returned `kept:123/124` after normal resumption and after restoring the suspended snapshot and forcing collection. Turning off the barrier in a temporary module returned `undefined/undefined` on both builds. These checks cover the tested paths. The prototypes provide no hard pause bound or general conformance guarantee.

Use the [December 18 setup and commands](gc-slices.md#reproduction) on Linux x64. Build each variant in a separate checkout with `./build.sh --check && ./build.sh --jobs 1`. Each GC patch is complete relative to main. For the combined version apply the [pair patch](destructuring-pair.patch.xz) first. Use the [charged sweep patch](gc-slices-charged.patch.xz) alone for the earlier policy. Use the scripts from this checkout.

```sh
taskset -c 5 python3 tests/profile_gc_refills.py --dd ../dd --compiler "$candidate" --pairs 280 --json build/refills.json
python3 tests/probe_gc_handoff.py --compiler "$marking"
taskset -c 1 python3 tests/bench_react_pairs.py --dd ../dd --previous "$base" --intermediate "$pair" --control "$control" --compiler "$candidate" --pairs 256 --trials 8 --json build/native.json
taskset -c 3 python3 tests/bench_worker_tiers.py --dd ../dd --workerd "$workerd" --previous "$base" --intermediate "$pair" --control "$control" --compiler "$candidate" --trials 8 --interleave --default-only --pairs 160 --json build/worker.json
python3 scripts/report_gc_slices.py --reference intermediate build/refills.json build/native.json build/worker.json
```

Repeat the counter probe per build and run the handoff probe on each marking build. The baseline is previous, the pair build intermediate, the GC-only build control and the combined build current or split. The cost isolation run uses the alternative labels above. Native and counter runs discard 24 warmup pairs and use the next 512 responses. Workerd session CPU covers launch and all 320 responses. Route metrics omit the first 60 pairs. Responses were checked against Node with loader times normalized. Percentages are medians of paired changes over eight rotating trials with 5,000 bootstrap resamples and seed 42.
