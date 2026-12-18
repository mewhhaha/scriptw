# Suspension costs in the React Worker

**Selecting locals separately for each save and reload removed 68.8% of frame copies.** Across 16 paired trials the estimated Worker CPU change was −0.48% with a 95% interval of −0.99% to +0.14%. HTML p95 CPU improved. The Flight p95 improvement from the first eight trials did not repeat.

The reference is [the current frame layout](background.md) at `43f669df0`. All variants preserve allocation size, argument offsets and operand stack values. The workload is the DD React Router storefront running on workerd with 160 alternating Flight and HTML pairs. Native x64 measurements use a separate unsplit build.

## Where the copies come from

The [profiler](../../../tests/profile_suspensions.py) counts frame writes after each continuation number is stored. It independently counts reloads because a generator can be abandoned and the common entry code can load more slots than the previous suspension wrote. Counts include pending operands and exclude frame metadata. The [report](../../../scripts/report_suspensions.py) checks that the same 379 sites ran the same number of times per route across builds, including never-taken sites. There were 79,224 suspension events, including initial entries.

| Build and counter data | Save slots across distinct exits | Executed saves | Executed reloads | Split Wasm bytes |
|---|---:|---:|---:|---:|
| [Reference](suspension-base.json.xz) | 2,139 | 569,782 | 577,782 | 5,135,969 |
| [Eight-value helper](suspension-share.json.xz) | 2,139 | 569,782 | 577,782 | 5,129,517 |
| [Shared return block](suspension-join.json.xz) | 1,295 | 569,782 | 577,782 | 5,128,889 |
| [Per-site saves](suspension-live.json.xz) | 1,236 | 430,098 | 505,459 | 5,128,084 |
| [Per-site saves with helper](suspension-fused.json.xz) | 1,236 | 430,098 | 505,459 | 5,125,066 |
| [Exclude GC spills alone](suspension-trim.json.xz) | 1,943 | 548,342 | 556,342 | 5,133,855 |
| [Per-site saves excluding GC spills](suspension-clean.json.xz) | 725 | 179,218 | 263,219 | 5,122,216 |
| [Same with helper](suspension-batch.json.xz) | 725 | 179,218 | 263,219 | 5,121,428 |
| [Per-site saves and reloads excluding GC spills](suspension-restore.json.xz) | 725 | 179,218 | 179,218 | 5,123,064 |

**Sharing.** Grouping nonempty save sequences by function and local IDs revealed 44 repeated groups across 124 sites. Counting one copy of each sequence leaves 1,135 duplicate stores. The helper moves eight contiguous stores at a time into a Wasm function, adding 55,360 dynamic calls. The shared block instead branches to one exit for repeated yields matching the first yield’s kind and stack depth. It consolidates 844 stores without adding calls. Both still copy every value at runtime.

**Liveness.** After the initial entry, the compiler generally restores the union of locals across resumptions. The prototype follows normal successors, loop backedges and exception handlers backwards through dispatcher blocks. Only unconditional writes kill incoming values. A handler can observe the old value if a throw precedes the write. Unknown instructions, incomplete regions or an exhausted analysis budget fall back to the common set. The reload variant moves loads into the continuation before rebuilding the operand stack.

**GC checkpoints.** Loop checkpoints read locals to publish roots. Counting those reads as future JavaScript uses obscures which values a continuation really needs. Ignoring just the checkpoint spans during analysis leaves the checkpoints themselves intact. In `Kr`, the three yield sites saved 98, 98 and 98 slots. Per-site analysis alone gave 98, 98 and 96. Excluding GC reads gave **25, 23 and 11**. Its Wasm body fell from 14,498 to 12,052 bytes. In 18 matched traces, its background compilation CPU changed −9.20% [−13.96, +1.30].

The highest traffic came from `entries` and `pipeTo`. Together they accounted for 344,960 saves, down to 98,240 with per-site analysis excluding GC reads. Across the whole program only 54 duplicate stores remained. Adding the helper then saved just 788 bytes. Moving reloads to each continuation removed another 84,001 executed loads at a cost of 848 bytes.

## End-to-end results

Each change is the median paired percentage against the reference, with a 95% bootstrap interval from 5,000 resamples. Lower is better. The first column links independent experimental patches. Sampled background optimization CPU and untraced Worker process CPU come from separate runs. HTML and Flight p95 describe warm request CPU, including concurrent background work.

| Prototype | Trials | Background compiler CPU | Worker session CPU | Worker Flight p95 CPU | Warm native session CPU |
|---|---:|---:|---:|---:|---:|
| [Helper](suspension-share.patch.xz) | 8 | −3.69 [−9.92, +0.76] | −0.30 [−0.89, +0.32] | +4.76 [+0.15, +7.79] | −0.03 [−1.97, +1.67] |
| [Shared return block](suspension-join.patch.xz) | 8 | −0.26 [−2.10, +0.95] | +0.08 [−0.18, +1.18] | +2.97 [−0.26, +15.71] | −0.16 [−1.11, +0.16] |
| [Per-site saves](suspension-live.patch.xz) | 8 | −3.68 [−11.08, +14.35] | −0.56 [−1.25, +0.38] | +13.67 [+8.12, +16.80] | −0.84 [−2.28, −0.10] |
| [Saves with helper](suspension-fused.patch.xz) | 8 | −3.43 [−6.96, +1.55] | −0.30 [−1.89, +0.41] | +1.67 [−6.39, +7.97] | −0.38 [−3.03, +0.57] |
| [Exclude GC spills](suspension-trim.patch.xz) | 8 | +0.04 [−2.46, +6.24] | +0.07 [−0.38, +0.91] | −8.95 [−14.77, −0.08] | −1.67 [−3.35, +0.60] |
| [Saves excluding GC spills](suspension-clean.patch.xz) | 24 | +1.09 [−0.25, +2.92] | −0.02 [−0.23, +0.22] | −2.35 [−3.99, +1.56] | −1.18 [−2.17, +0.37] |
| [Same with helper](suspension-batch.patch.xz) | 8 | −2.25 [−5.24, +3.55] | +0.18 [−0.31, +1.30] | −4.26 [−15.33, +1.29] | −1.43 [−1.69, −0.55] |
| [Selective reloads](suspension-restore.patch.xz) | 16 | −1.35 [−3.03, +2.37] | −0.48 [−0.99, +0.14] | −1.72 [−12.92, +3.55] | −0.39 [−1.93, +0.56] |

Excluding GC spills and specializing saves improved Worker HTML p95 CPU by 3.44% [2.36, 5.40]. Specializing reloads as well improved it by 3.68% [0.09, 5.56] against the reference. With selective reloads the Flight p95 CPU change went from −7.41% to +0.91% on repeat. Native warm collections stayed at five for Flight and 105 for HTML. No variant here tests smaller allocations.

## Recommendation

Keep the existing compiler and the new counters. For a low-effort follow-up, measure the allocations and promise jobs behind `entries` and `pipeTo` before changing their lowering. Those functions account for 61% of baseline saves. The measurements suggest limited session gains from further copy reduction alone.

A larger project could reuse continuation liveness to pack non-overlapping locals into the same frame slots and describe the live roots at each resume PC. This could reduce allocation and scanning, which this experiment kept fixed. It would require validating exceptional control flow, retained references in dead slots and the [effect of allocation size on collection timing](background.md). The CPU impact is unknown.

## Raw runs and reproduction

Each row represents eight trials per measurement method. The reference is always `--previous`. The native runner calls the `--compiler` build `current` and the Worker tools call it `split`. Only identical binaries were pooled. Two shared-block traces failed validation with 353 published lengths and 354 compilation events. The first run restarted. After the second mismatch we retained five complete pairs and resumed the remaining three in the original order. Only validated pairs are included.

| Batch | `--compiler` | `--intermediate` | `--control` | Raw measurements |
|---|---|---|---|---|
| Sharing | live | share | fused | [CPU](suspension-cpu.json.xz), [Worker](suspension-worker.json.xz), [native](suspension-native.json.xz) |
| GC spills | clean | trim | batch | [CPU](suspension-gc-cpu.json.xz), [Worker](suspension-gc-worker.json.xz), [native](suspension-gc-native.json.xz) |
| Reloads | clean | restore | — | [CPU](suspension-last-cpu.json.xz), [Worker](suspension-last-worker.json.xz), [native](suspension-last-native.json.xz) |
| Repeat | clean | restore | — | [CPU](suspension-repeat-cpu.json.xz), [Worker](suspension-repeat-worker.json.xz), [native](suspension-repeat-native.json.xz) |
| Shared block | join | — | — | [CPU](suspension-join-cpu.json.xz), [Worker](suspension-join-worker.json.xz), [native](suspension-join-native.json.xz) |

Use the [same environment and benchmark commands](background.md#reproduction) with eight trials and the options above. For each prototype, start from `43f669df0` and apply one patch with `xz -dc "$patch" | git apply`. Build with `./build.sh --check && ./build.sh --jobs 1`. Run the following from the checkout containing the profiling tools. Set `compiler` and `workerd` to the corresponding executables. Counter collection runs separately from performance measurements.

```bash
python3 tests/profile_suspensions.py --dd ../dd --compiler "$compiler" \
  --workerd "$workerd" --pairs 160 --json build/counts.json
d=docs/benchmarks/2026-12-18
python3 scripts/report_suspensions.py \
  "$d"/suspension-{base,share,join,live,fused,trim,clean,batch,restore}.json.xz
python3 scripts/report_worker_cpu.py "$d"/suspension-{gc,last,repeat}-cpu.json.xz \
  --compare '8#891' '8#2172' '8#2253' '8#2331' '8#2375'
for host in worker native
do
  python3 scripts/report_gc_slices.py --reference previous --pool \
    "$d"/suspension-{gc,last,repeat}-$host.json.xz
  python3 scripts/report_gc_slices.py --reference previous --pool \
    "$d"/suspension-{last,repeat}-$host.json.xz
done
```

## Verification

Every counter run and timing run checked the storefront responses against the Node reference. The shared block, per-site saves excluding GC spills and selective reloads were also tested with Node 24.19.0 and native wtime-aot using `python3 tests/run_tests.py` and `python3 tests/test_embedding.py`. Each passed 367 differential checks including an [extra case](suspension-case.patch.xz) covering abrupt completion, exception handlers, loops and pending operands, plus 16 embedding tests.

On December 18, 2026 the following pinned Test262 subset ran in the isolated `clean` and `restore` builds. Each completed 716 executions on wtime-aot with 716 passes, 0 failures and 0 unsupported. The command ran from each build checkout with `k` set to its name.

```bash
python3 scripts/run_test262.py --paths language/expressions/await,language/expressions/yield,language/expressions/async-generator --runner wtime-aot --jobs 1 --json "../$k-262.json"
```
