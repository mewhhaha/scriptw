# Array slot reuse and pre-write range scans

**Fixed ranges are worth keeping for further incremental GC experiments.** Combining adjacent writes saved 2.05% of split workerd session CPU across 16 paired trials against the [static frame build](gc-jobs.md). It still cost 3.15% more than [main at fb3b483d8](https://github.com/mewhhaha/scriptw/commit/fb3b483d8). Native CPU was inconclusive and Flight p95 process CPU rose. Main retains synchronous GC.

## End-to-end results

Negative changes mean lower CPU. Brackets give 95% paired bootstrap intervals. The reference for the first two columns is the frame build. The last two columns compare with main in the same trials.

| Change | Split workerd, 320 responses | Native x64, 512 warm responses | workerd vs main | Native vs main |
|---|---:|---:|---:|---:|
| [Dense slot check](gc-ranges-slots.patch.xz) | +0.25% [−3.61, +1.75] | −1.23% [−1.95, +1.42] | +5.72% | +3.95% |
| [Fixed ranges](gc-ranges-fixed.patch.xz) | −2.05% [−2.97, −0.31] | +0.18% [−3.02, +2.02] | +3.15% | +2.63% |
| [Fixed ranges plus record expansion](gc-ranges-records.patch.xz) | −2.05% [−2.83, −1.00] | +0.40% [−2.70, +3.74] | +3.67% | +3.28% |

The [first workerd](gc-ranges-worker.json.xz) and [native](gc-ranges-native.json.xz) batch compared slots and fixed ranges. The [second workerd](gc-ranges-worker-record.json.xz) and [native](gc-ranges-native-record.json.xz) batch compared fixed ranges and record expansion. Each used eight rotating trials. Only the fixed-range comparison pools both batches. The Wasm hashes for that build, frames and main match across the two batches. Workerd session CPU for fixed ranges changed by −1.36% [−3.91, +0.44] in the first batch and −2.37% [−3.08, −0.24] in the second. Adding record expansion to fixed ranges changed CPU by +0.40% [−1.10, +2.15].

### Flight tail cost

For Flight after 60 warmup pairs, fixed ranges increased workerd p95 process CPU by **10.22% [+5.79, +20.27]** against frames. Main-thread p95 CPU changed by −0.80% [−2.42, +1.02] and p95 wall time by +5.32% [−3.18, +15.33]. These are separate percentiles. Process CPU includes background work. Native Flight p95 CPU stayed 28.44% above main.

A [six-trial control](gc-ranges-worker-tiers.json.xz) ran one Worker at a time. Flight p95 process CPU changed by +1.28% [−10.04, +17.59] with default compilation and −0.15% [−13.91, +63.64] with baseline compilation only. These wide intervals leave the cause unresolved. Keep this control separate from the interleaved results.

## Where the cost came from

The [workerd](gc-ranges-worker-cost.json.xz) and [native](gc-ranges-native-cost.json.xz) controls kept the incremental heap layout and disabled yielding. Turning on [guarded writes](gc-ranges-idle.patch.xz) relative to [direct stores](gc-ranges-plain.patch.xz) cost 4.25% [+3.18, +5.09] on workerd and 3.28% [+0.93, +5.25] on native. Allowing marking to yield with those same guards changed CPU by +0.11% [−1.01, +2.01] and +0.80% [−2.49, +1.95] respectively. The controls include the code size and compilation effects of changing the stores.

### Array writes

The [slot profiler](../../../tests/profile_gc_slots.py) records writes in a diagnostic shadow memory with one byte per guest byte, reset on allocation. This distinguishes a slot that has held +0 from a slot never written. The [profile](gc-ranges-profile.json.xz) covers 256 warm Flight and HTML pairs. Counts exclude push fallback calls handled by the general setter from the checked push row.

| Write site | First write | Reused | Reused with zero bits | Reused during marking |
|---|---:|---:|---:|---:|
| Checked push with spare capacity | 4,539,061 | 11,776 | 0 | 30 |
| General array setter, final slot | 2,554,624 | 537,344 | 256 | 2,061 |

An array length reduction can leave the old value in its backing store. Even the fast push path can overwrite the last reference in the snapshot. The experiment keeps a marking check at both sites and looks at the aligned old value only when marking is active. Zero bits cannot contain a heap reference. This avoided 4,519 barrier calls but only 184 scanned words. Most avoided calls already returned before scanning.

### Batching writes

The fixed pass identifies adjacent 4- and 8-byte writes through the same base local at consecutive offsets. It accepts self-contained value expressions and stops at calls, control flow, local writes and gaps. One helper tests marking and scans the original words before the first write. The original store order is preserved. The pass matched 572 static runs in the embedded storefront. Split Wasm shrank from 5,210,290 to 5,204,793 bytes.

The record variant also scans the variable-length inline payload before clearing it. The new descriptor table is freshly allocated and bucket lookup cannot invoke JavaScript or collect. This avoids checking the new fields individually. The 65,280 expansions moved 201,472 slots and 85 expansions occurred during marking.

| Diagnostic build | Individual checks | Fixed ranges | Record ranges | Total decisions | Active barrier calls | Words scanned |
|---|---:|---:|---:|---:|---:|---:|
| [Frames](gc-jobs-frame-counts.json.xz) | 42,910,585 | 0 | 0 | 42,910,585 | 76,063 | 14,702 |
| [Slots](gc-ranges-slots-counts.json.xz) | 42,910,585 | 0 | 0 | 42,910,585 | 71,544 | 14,518 |
| [Fixed](gc-ranges-fixed-counts.json.xz) | 36,676,593 | 1,720,799 | 0 | 38,397,392 | 63,586 | 14,702 |
| [Fixed plus records](gc-ranges-records-counts.json.xz) | 36,475,121 | 1,317,855 | 65,280 | 37,858,256 | 63,059 | 14,702 |

## Verification

All five prototypes passed typechecking and 16 embedding tests each. The three incremental candidates matched the frame build's ordered queue additions, allocation bytes and collection counts on all 560 checked responses including warmup. During the warm period they each queued 561 blocks. Peak native linear memory stayed at 18.38 MiB versus 15.94 MiB on main.

The [handoff probe](../../../tests/probe_gc_handoff.py) moves the last reference to a child during marking. It tests property replacement, array truncation followed by push, and a record whose last slot holds the child. The child survived normal resumption and forced collection after snapshot restore. Disabling barriers lost the child. In the record build, deliberately shortening only the payload scan by eight bytes also lost the child.

Separately, main passed 365 differential checks. On December 18, 2026 the following pinned Test262 subset on wtime-aot x64 baseline reported 36 passed, 0 failed and 0 unsupported.

```sh
taskset -c 6 python3 scripts/run_test262.py --paths built-ins/Array/prototype/push,built-ins/Reflect/deleteProperty --runner wtime-aot --jobs 1 --json build/opt/gc-ranges/test262.json
```

## Next steps

**Short term.** Separate Flight requests with collector work from those with background compilation, using thread CPU and existing collection counters. This is a small profiling change that could identify which requests account for the regression. It adds measurement overhead and has no direct CPU benefit.

**Longer term.** Track destination identity and initialization in lowering so the compiler can prove more writes target fresh storage before it groups the remaining ranges. This would require lifetime analysis across calls and a conservative fallback at unknown effects. The fixed pass saved about two percentage points in workerd. The remaining three-point gap to main includes other costs, so the potential additional saving is smaller and unmeasured.

## Reproduction

Use the [December 18 environment and storefront](gc-elision.md#reproduction) and separate checkouts at fb3b483d8. Build the frame reference by applying the decompressed [marking](gc-resume-mark.patch.xz), [field initialization](gc-elision-typed.patch.xz) and [frame](gc-jobs-frame.patch.xz) patches in order. Apply just one additional patch per variant. The records patch includes fixed ranges. Run `./build.sh --check && ./build.sh --jobs 1` and `python3 tests/test_embedding.py` in each build. Use the probes from this checkout.

```sh
taskset -c 6 python3 tests/profile_gc_slots.py --compiler "$builds/frame/build/bin/scriptw" --dd ../dd --pairs 280 --json build/slots-profile.json
for k in frame slots fixed records
do
  cli="$builds/$k/build/bin/scriptw"
  python3 tests/probe_gc_handoff.py --compiler "$cli"
  taskset -c 6 python3 tests/profile_gc_refills.py --compiler "$cli" --dd ../dd --pairs 280 --json "build/$k-counts.json"
done
python3 scripts/report_gc_slices.py --check-queue build/{frame,slots,fixed,records}-counts.json
```

Use the [native and workerd timing commands](gc-resume.md#correctness-and-reproduction) with main as previous and frames as intermediate. Set control and candidate to plain and idle for the cost comparison, slots and fixed for the first batch, then fixed and records for the second batch. The tier control uses frame as previous and fixed as candidate. Omit intermediate, control, `--interleave` and `--default-only` for that run and use six trials. Timings use real clocks and uninstrumented builds. The counter runs fix the guest clock. Responses were checked against Node after normalizing loader times.

Run the following from the repository root to reproduce the pooled comparisons and tier control. The reporter matches builds by their Wasm hashes and preserves each trial's pairing.

```sh
d=docs/benchmarks/2026-12-18
for host in worker native
do
  for ref in intermediate previous
  do
    python3 scripts/report_gc_slices.py --pool --reference "$ref" "$d/gc-ranges-$host.json.xz" "$d/gc-ranges-$host-record.json.xz"
  done
done
for mode in default liftoff
do
  python3 scripts/report_gc_slices.py --mode "$mode" "$d/gc-ranges-worker-tiers.json.xz"
done
```
