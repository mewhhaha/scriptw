# One marking check per mutation loop

**Keep the current collector on main.** Seven specialized loops removed 14.4% of marking decisions from the [experimental frame build](gc-jobs.md). The split React Worker used 0.98% less session CPU, with a 95% interval spanning a 2.29% saving to a 0.79% increase. It still used 4.99% more CPU than [main at 3f7bde062](https://github.com/mewhhaha/scriptw/commit/3f7bde062). The compiler changes are archived as experiments.

## Session CPU

Each row compares against the frame build in the same eight rotating trials. Negative changes mean less CPU. Brackets give paired 95% bootstrap intervals. The last two columns compare with main's synchronous collector.

| Experiment | Split workerd, 320 responses | Native x64, 512 warm responses | workerd vs main | Native vs main |
|---|---:|---:|---:|---:|
| [Seven loops](gc-loops-narrow.patch.xz) | −0.98% [−2.29, +0.79] | +0.15% [−0.27, +2.32] | +4.99% | +4.05% |
| [140 loops](gc-loops-broad.patch.xz) | −0.81% [−4.14, +2.21] | −1.09% [−3.31, +2.55] | +5.20% | +3.61% |
| [ASCII loop alone](gc-loops-single.patch.xz) | +0.29% [−0.53, +1.10] | −0.16% [−1.92, +1.05] | +4.62% | +0.87% |
| [Fresh bytes without a guard](gc-loops-bytes.patch.xz) | +0.65% [−0.99, +1.43] | −0.61% [−2.57, +1.67] | +4.65% | +1.34% |

The first batch compared both compiler passes in [workerd](gc-loops-worker.json.xz) and [native x64](gc-loops-native.json.xz). The second isolated the busiest loop in [workerd](gc-loops-worker-focus.json.xz) and [native x64](gc-loops-native-focus.json.xz). The machine was shared and CPU times shifted between batches. Compare paired changes within each batch. Workerd includes launch, background compilation and all 160 Flight and HTML pairs. Native excludes 24 warmup pairs.

## Why seven loops saved more checks than 140

The [frame profile](gc-loops-frame.json.xz) counted 6,704,882 checks over 40 warm pairs. Of these, 4,197,590 occurred outside loops. Each remaining check was attributed to its innermost loop in the function containing the store. A counter before the loop counts entries including zero-trip loops. Branches back to the loop header bypass it.

The busiest three candidates were the ASCII path in [String.fromCharCode applied to a dense array](../../../src/rt_string.goose#L405) with 686,205 checks in 320 entries, record expansion with 188,880 in 10,200, and collection rehashing with 98,724 in 1,402. By contrast, the 133 loops without other calls or nested loops had only 124,583 checks across 544,319 entries.

The narrow pass duplicates small innermost loops that call the UTF-8 encoder, property bucket lookup or collection hash helper. It checks their direct callees recursively for marking-state changes and rejects unknown targets, imports and exhausted analysis budgets. The broad pass also accepts loops without other calls. Both require a backedge and a void loop of at most 256 bytes. They exclude indirect calls, exception tables, branch tables and global writes in the loop. Each selected loop tests the marking flag once. While marking, its stores call unconditional deletion barriers. Otherwise they write directly. Calls inside helpers retain their own protections.

| Build and diagnostic data | Per-store checks | Entry checks | Total decisions | Reduction | Split Wasm bytes |
|---|---:|---:|---:|---:|---:|
| [Frames](gc-jobs-frame-counts.json.xz) | 42,910,585 | 0 | 42,910,585 | — | 5,210,290 |
| [Seven loops](gc-loops-narrow-counts.json.xz) | 36,518,784 | 219,909 | 36,738,693 | 14.38% | 5,211,456 |
| [140 loops](gc-loops-broad-counts.json.xz) | 35,720,251 | 3,703,801 | 39,424,052 | 8.13% | 5,219,068 |
| [ASCII loop](gc-loops-single-counts.json.xz) | 38,518,468 | 2,048 | 38,520,516 | 10.23% | 5,210,365 |
| [Fresh bytes](gc-loops-bytes-counts.json.xz) | 38,518,468 | 0 | 38,518,468 | 10.24% | 5,210,288 |

The extra 133 loops replaced 798,533 per-store checks with 3,483,892 entry checks. The focused variants isolate the ASCII write in the second pass over validated bytes. One duplicates just that loop. The other exempts the write because the destination is a newly allocated string payload and no callback or collection can intervene before publication. Both leave the multibyte encoder unchanged. Removing the guard entirely changed workerd session CPU by +0.33% [−0.69, +1.13] relative to the single guard. Neither approach reliably improved CPU.

## Correctness

All four compiler builds passed typechecking and 16 embedding tests each. The loop profile matched the prior store totals on every overlapping response. Each prototype matched the frame build's ordered queue additions, allocation bytes, collection counts and active barrier calls on all 560 checked responses. During 256 warm pairs they each ran 76,063 active barriers, inspected 14,702 words and queued 561 blocks. Peak native linear memory stayed at 18.38 MiB versus 15.94 MiB on main.

The seven-loop build executed 2,558 specialized stores while marking. The isolated ASCII loop never entered during marking in the warm sample. The [handoff probe](../../../tests/probe_gc_handoff.py) therefore also converts mixed ASCII and Latin-1 bytes during a suspended trace and checks that the active loop executes on the single-loop build. On all five incremental builds the child survived object and array transfers, snapshot restore and forced collection. Disabling the barrier lost the child in both cases. These checks cover the exercised paths.

Separately, the unchanged production compiler passed the pinned String.fromCharCode and Reflect.apply subset on December 18, 2026. The wtime-aot x64 baseline runner reported 26 passed, 0 failed and 0 unsupported for the following command.

```sh
python3 scripts/run_test262.py --paths built-ins/String/fromCharCode,built-ins/Reflect/apply --runner wtime-aot --jobs 3 --json build/opt/mutation-loops/test262.json
```

## Next steps

**Short term.** Measure the cost of the remaining array push path with separate counters for unused slots and reused slots after truncation. This is a small experiment. Expect limited session savings from eliminating another subset of checks. A reused slot can still contain the last reference to an object.

**Longer term.** Repeat the [synchronous cost isolation experiment](gc-resume.md) with the frame exemptions. If the remaining barriers still explain most of the gap, try one pre-write scan for a whole contiguous range. This could amortize helper calls without duplicating loop bodies. It requires the compiler to prove the range and exclude callbacks and collector transitions before the final write. Scanning extra slots could increase marking pauses. The CPU impact is unknown.

## Reproduction

Use the [December 18 environment](gc-elision.md#reproduction) and separate checkouts at 3f7bde062. Apply the decompressed [marking](gc-resume-mark.patch.xz), [field initialization](gc-elision-typed.patch.xz) and [frame](gc-jobs-frame.patch.xz) patches in order. Apply one patch from the CPU table on top for each variant. Run `./build.sh --check && ./build.sh --jobs 1` and `python3 tests/test_embedding.py` in each build. Use the probes from this checkout.

```sh
taskset -c 6 python3 tests/profile_gc_loops.py --compiler "$builds/frame/build/bin/scriptw" --dd ../dd --pairs 64 --json build/loops.json
python3 scripts/report_gc_slices.py build/loops.json
for k in frame narrow broad single bytes
do
  cli="$builds/$k/build/bin/scriptw"
  python3 tests/probe_gc_handoff.py --compiler "$cli"
  taskset -c 6 python3 tests/profile_gc_refills.py --compiler "$cli" --dd ../dd --pairs 280 --json "build/$k-counts.json"
done
python3 scripts/report_gc_slices.py --check-queue build/{frame,narrow,broad,single,bytes}-counts.json
```

Use the [native and workerd timing commands](gc-resume.md#correctness-and-reproduction) with main as previous and frame as intermediate. Set control and candidate to narrow and broad for the first batch, then single and bytes for the second. Run `scripts/report_gc_slices.py` with each batch using `--reference intermediate` and `--reference previous`. Counter runs fix the guest clock. Timing uses real clocks and uninstrumented Wasm. Responses are checked against Node after normalizing loader times.
