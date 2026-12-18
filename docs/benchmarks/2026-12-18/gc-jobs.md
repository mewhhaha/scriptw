# Static call frames and per-job write barriers

**Keep the frame exemptions for future incremental GC experiments.** They eliminated 21.9% of the remaining checks and saved 1.21% of full-session CPU in the split React Worker. Selecting store helpers at job boundaries then cost 11.53% more CPU than that frame build. [Main at 0a2092caa](https://github.com/mewhhaha/scriptw/commit/0a2092caa6d958a3d871cd98570275182f925113) still has the best workerd session CPU. The production collector remains unchanged.

## Session CPU

Negative values mean lower CPU. Each comparison uses builds from the same rotating trials. Brackets show 95% paired bootstrap intervals.

| Change and reference | Split workerd, 320 responses | Native x64, 512 warm responses | workerd vs main | Native vs main |
|---|---:|---:|---:|---:|
| [Frame exemptions](gc-jobs-frame.patch.xz) vs [prior elision](gc-elision.md) | −1.21% [−1.76, −0.83] | −0.51% [−1.04, +0.54] | +5.08% | +2.65% |
| [Job selection](gc-jobs-table.patch.xz) vs frames | +11.53% [+10.41, +12.62] | +3.76% [+2.66, +4.66] | +16.94% | +6.02% |
| [Inline guard](gc-jobs-direct.patch.xz) vs frames | +4.84% [+4.36, +5.94] | −1.49% [−2.78, −0.21] | +9.49% | +0.53% |

The [eight workerd trials](gc-jobs-worker.json.xz) and [eight native trials](gc-jobs-native.json.xz) compared the first two changes. A second batch of [six workerd trials](gc-jobs-worker-direct.json.xz) and [six native trials](gc-jobs-native-direct.json.xz) tested inline guards against frames and main. The native inline result vs main had an interval of −0.09% to +1.81%. Native Flight p95 CPU remained 56.70% above main. The host was heavily shared, so compare CPU within batches. Flight wall times varied too much to claim a latency win.

## Where the savings came from

The [earlier function profile](gc-elision-typed-functions.json.xz) counted 1,117,000 checks in generic call dispatch over 40 warm Flight and HTML pairs. Tracing those writes led to the active frame table. Its 64 entries occupy static memory below the heap. The compiler exempts the target, argument count, argument pointer, bounded inline arguments and trace metadata. It keeps guards on heap writes and arguments outside a 48-byte frame. [Only 160 checks remained](gc-jobs-frame-functions.json.xz) in generic call dispatch. Across all functions the count fell from 8.58 million to 6.70 million in that sample.

| Diagnostic build, 256 warm pairs | Stores requiring a decision | Active barrier calls | Words inspected | Blocks queued |
|---|---:|---:|---:|---:|
| [Prior elision](gc-elision-typed-counts.json.xz) | 54,939,769 | 114,785 | 14,702 | 561 |
| [Frame exemptions](gc-jobs-frame-counts.json.xz) | 42,910,585 | 76,063 | 14,702 | 561 |
| [Job selection](gc-jobs-table-counts.json.xz) | 42,910,585 | 76,063 | 14,702 | 561 |
| [Inline guard](gc-jobs-direct-counts.json.xz) | 42,910,585 | 76,063 | 14,702 | 561 |

## Why selecting once still cost more

The job experiment emits plain and guarded versions of 11 scalar and bulk store helpers. A host reservation or Promise checkpoint can start or finish incremental marking. A forced collection can also end marking inside a job. Each transition selects the appropriate table slots, which persist across jobs until marking changes again. Snapshot restore rebuilds the selectors from the restored marking state. This took **194 selections for 97 incremental traces**. Every remaining store still needed an indirect call.

The direct control keeps a local branch at each store. Wasm block parameters preserve the original operands. The inactive arm executes the original store, and only the active arm calls a helper. It increased the three Wasm files from 5,210,290 bytes with frames to 5,344,398 bytes. Job selection used 5,253,914 bytes.

| workerd process CPU vs frames | Launch through pair 1 | Pairs 2–60 | Pairs 61–160 |
|---|---:|---:|---:|
| Job selection | +16.60% | +17.95% | +5.10% |
| Inline guard | +3.25% | +8.80% | +2.18% |

Both alternatives cost more after warmup. These windows include background compilation. They do not isolate dispatch cost from code size or changes in host compilation.

## Correctness

All three prototypes passed 16 embedding tests each. The diagnostic module checked every indirect dispatch against the actual marking state. All four incremental builds queued exactly the same ordered addresses on each of 560 checked responses. They also agreed on collection starts, resumes, allocation bytes and peak linear memory. Peak memory stayed at 18.38 MiB vs 15.94 MiB on main.

The [handoff probe](../../../tests/probe_gc_handoff.py) moves the last reference out of an object or array during marking. It switches from a suspended snapshot to an idle one, runs a different input, restores the first snapshot and forces completion. The child survived both cases. Disabling the barrier in a temporary module lost the child on each build. These checks cover the tested paths.

## What to try next

**Short term.** Audit the remaining checked push and Reflect stores, together 20.8% of the remaining checks. Distinguish unused storage from a reused array slot. This is a small investigation with limited CPU upside given the 1.21% saving from the last 21.9% reduction.

**Longer term.** Specialize entire mutation loops with one entry guard and a direct body for inactive marking. Start with loops where the compiler can exclude callbacks and collector transitions. This requires more compiler analysis and can increase Wasm size. The inline trial suggests limiting duplication to measured hot loops. The effect on session CPU is unmeasured.

## Reproduction

Use the [December 18 environment and storefront](gc-elision.md#reproduction) and separate checkouts at 0a2092caa. Apply the decompressed [marking patch](gc-resume-mark.patch.xz) and then the [field initialization patch](gc-elision-typed.patch.xz) for the prior elision build. Each patch in the first table applies independently on top of that build and includes the frame changes. Run `./build.sh --check && ./build.sh --jobs 1` and `python3 tests/test_embedding.py` in each checkout. Use the probes from this checkout.

```sh
for k in typed frame table direct
do
  cli="$builds/$k/build/bin/scriptw"
  python3 tests/probe_gc_handoff.py --compiler "$cli"
  taskset -c 6 python3 tests/profile_gc_refills.py --compiler "$cli" --dd ../dd --pairs 280 --json "build/$k-counts.json"
done
python3 scripts/report_gc_slices.py --check-queue build/{typed,frame,table,direct}-counts.json
taskset -c 7 python3 tests/profile_gc_stores.py --compiler "$builds/frame/build/bin/scriptw" --dd ../dd --pairs 64 --json build/frame-functions.json
```

Use the [native and workerd timing commands](gc-resume.md#correctness-and-reproduction) with main as previous. For the first batch set intermediate to typed, control to frame and candidate to table. For the second batch set intermediate to frame and candidate to direct, omit `--control`, use six trials and pin native to CPU 0 and workerd to CPU 4. Run `python3 scripts/report_gc_slices.py --reference intermediate` with the reports, then compare against previous and, for the first batch, control. Diagnostics use a fixed guest clock. Timings use real clocks and uninstrumented builds. Responses are compared with Node after normalizing loader times.
