# Eliminating write barriers in the incremental marking prototype

**The compiler removed 72.4% of store checks.** Session CPU fell 6.14% in workerd and 5.17% on native x64 compared with [guarding every store](gc-resume.md). The optimized prototype still cost 6.42% more in workerd and 3.18% more on native than [main at aa488d318](https://github.com/mewhhaha/scriptw/commit/aa488d3184359bbc4d3704da0e7cf7eed4d709c6). Keep the current synchronous collector. All builds use main's JavaScript lowering, without the experimental array-pair optimization.

## Which checks could be removed?

The deletion barrier saves the object reachable through an overwritten word during a suspended minor trace. The relevant question is whether the **destination could contain a snapshot reference**. Storing a number or null over a reference can still require the barrier.

| Cumulative experiment | Warm store checks | Removed | Calls during marking | Words inspected | Blocks queued |
|---|---:|---:|---:|---:|---:|
| [Fully guarded](gc-elision-guard-counts.json.xz) | 199,202,965 | — | 742,962 | 15,155 | 561 |
| [Audited helpers](gc-elision-effects-counts.json.xz) | 106,775,602 | 46.4% | 226,348 | 15,155 | 561 |
| [Address tracking](gc-elision-proof-counts.json.xz) | 81,232,174 | 59.2% | 163,813 | 15,155 | 561 |
| [Field initialization](gc-elision-typed-counts.json.xz) | 54,939,769 | 72.4% | 114,785 | 14,702 | 561 |

1. [Helper contracts](gc-elision-effects.patch.xz) cover direct stores in audited runtime helpers. When marking suspends, free lists are empty. Allocation writes above the snapshot. Other cases include private regex scratch space, newly allocated arrays, static caches and JSON output bytes. Calls inside those helpers retain the callee's own checks. These contracts require manual review if the emitters change.
2. [Automatic address tracking](gc-elision-proof.patch.xz) follows allocator results, checked argument windows and constant addresses through the Wasm operand stack and locals. It checks access width and offset for bounded regions. Unrecognized calls, loops, exceptions and control-flow joins discard facts. An unknown destination retains its barrier.
3. [Emitter annotations](gc-elision-typed.patch.xz) identify numeric length and capacity fields and initial writes to unused property slots. The rewrite consumes each annotation immediately before its store. Replacing backing pointers, clearing old tables and overwriting array elements remain guarded. Shortening an array can leave an older reference in the slot a later push reuses.

The [function profile](gc-elision-guard-functions.json.xz) found 7.56 million of 31.08 million checks in the allocator alone over 40 warm pairs. [Helper exemptions](gc-elision-effects-functions.json.xz) cut the total to 16.68 million. [Address tracking](gc-elision-proof-functions.json.xz) reduced it to 12.69 million. In the [final profile](gc-elision-typed-functions.json.xz), property append fell from 2.29 million to 133,200 checks. The largest remaining groups were generic calls (13.0%), checked push (8.3%) and Reflect builtins (8.0%).

## CPU and latency

Each batch includes main and the fully guarded prototype. The middle two columns show session CPU vs full guarding. The last column compares the final build in that row with main. Intervals are paired 95% bootstrap intervals over eight trials.

| Batch | First change vs full guards | Combined change vs full guards | Combined vs main |
|---|---:|---:|---:|
| [workerd, helpers then addresses](gc-elision-worker.json.xz) | −3.38% | −5.37% [−5.93, −5.03] | +6.61% |
| [Native, helpers then addresses](gc-elision-native.json.xz) | −3.65% | −4.31% [−6.11, −3.33] | +4.14% |
| [workerd, addresses then fields](gc-elision-worker-typed.json.xz) | −4.75%¹ | −6.14% [−6.67, −5.55] | +6.42% |
| [Native, addresses then fields](gc-elision-native-typed.json.xz) | −4.05%¹ | −5.17% [−5.50, −4.20] | +3.18% |

¹ Address tracking includes the helper contracts. Compare within each row. Host load varied across batches. Field annotations alone saved a further 0.97% [0.27, 2.48] in workerd relative to address tracking. The native change of −0.50% [−2.14, +0.84] was inconclusive.

In the last workerd batch, full guards cost 13.03% over main. Warm Flight and HTML CPU dropped 7.83% and 6.67% with all three changes relative to full guards. Flight p95 wall time was noisy at −13.34% [−35.70, +15.36]. Native Flight p95 CPU remained 59.02% above main. Peak linear memory stayed at 18.38 MiB vs 15.94 MiB on main. The three split Wasm files totaled 5,212,737 bytes vs 5,226,182 with full guards and 5,186,049 on main.

## Correctness

All four marking builds added the same block addresses in the same order on every one of 560 checked responses. During the warm window they started 97 incremental traces in 110 collections and resumed 473 times. The final build inspected 453 fewer words without changing the queue. The per-function counts also sum to the wrapper counters on every overlapping response.

An initial comparison using the real guest clock diverged on response 10. Cumulative allocation had already diverged by 1,248 bytes on response 8, shifting both queued addresses by exactly that amount. The loader includes elapsed time in rendered strings. Counter runs now freeze the guest clock for repeatable allocation comparisons. Timed runs use the real clock and uninstrumented Wasm.

Each optimized compiler passed all 16 embedding tests. The [handoff probe](../../../tests/probe_gc_handoff.py) moves the only reference from an object property or an array into a new array during marking. It verifies normal resumption and forced collection after snapshot restore. Turning off the barrier in a temporary module lost the child in both cases on all four builds. These workload checks cannot establish correctness for all programs.

## Next experiments

**Short term.** Audit frame writes within generic calls. This is a small emitter change. Even removing every check in that helper would cover at most 13% of remaining checks and a smaller fraction of total CPU. Expect diminishing returns.

**Longer term.** Test selecting guarded code once per job so inactive periods avoid per-store checks. This requires proving that a trace cannot start inside an unguarded region, including callbacks and loop checkpoints. Duplicating code may increase cold compilation and module size. The remaining 6.42% workerd gap includes collection and memory costs, so the potential CPU gain from changing dispatch alone is uncertain.

## Reproduction

Use the [December 18 environment and storefront](gc-resume.md#correctness-and-reproduction). Start with separate checkouts at aa488d318. For the guarded compiler apply the decompressed [marking patch](gc-resume-mark.patch.xz). Apply **one** of the three cumulative patches above on top for each optimized build. Run `./build.sh --check && ./build.sh --jobs 1` and `python3 tests/test_embedding.py` with Node 24.19.0. Use the probes from this checkout with Node 26.15.0 and WABT.

```sh
for k in guard effects proof typed
do
  cli="$builds/$k/build/bin/scriptw"
  python3 tests/probe_gc_handoff.py --compiler "$cli"
  taskset -c 6 python3 tests/profile_gc_refills.py --compiler "$cli" --dd ../dd --pairs 280 --json "build/$k-counts.json"
  taskset -c 7 python3 tests/profile_gc_stores.py --compiler "$cli" --dd ../dd --pairs 64 --json "build/$k-functions.json"
done
python3 scripts/report_gc_slices.py --check-queue build/{guard,effects,proof,typed}-counts.json
python3 scripts/report_gc_slices.py build/{guard,effects,proof,typed}-functions.json
```

Use the [same two timing commands](gc-resume.md#correctness-and-reproduction) with main as previous and guard as intermediate. For the first batch set control to effects and candidate to proof. For the second set control to proof and candidate to typed. Compare with `scripts/report_gc_slices.py --reference intermediate` and repeat with `--reference previous`. Native uses 512 warm responses after 24 warmup pairs. Workerd session CPU includes launch and all 320 responses. Route statistics omit 60 pairs. Responses were checked against Node after normalizing loader times.
