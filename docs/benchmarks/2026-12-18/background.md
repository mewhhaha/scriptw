# Background Wasm compilation in the React Worker

**Saving fewer locals across suspensions cut background optimization CPU by 4.11% and full-session CPU by 1.24%.** Flight p95 process CPU fell 11.71%. There was no clear change in Flight wall time or warm native CPU. The split package shrank from 5,186,049 to 5,135,969 bytes.

## Results against main

We compared the compiler at `57a532d4d` with the [fixed-size frame change](background-compact-pad.patch.xz) on the DD React Router storefront. The first eight trials rotated four builds. A repeat compared just the baseline and candidate for 12 trials. The table pools only matching binaries, separately for each measurement method.

| Measurement | Baseline, ms | Fewer saves, ms | Paired change, 95% interval |
|---|---:|---:|---:|
| Background optimizing compiler CPU, traced | 663.05 | 628.15 | −4.11% [−7.93, −1.70] |
| Worker session CPU, 320 responses | 2,825.89 | 2,773.52 | −1.24% [−1.83, −0.92] |
| Worker warm Flight p95 CPU | 5.75 | 5.04 | −11.71% [−12.65, −4.32] |
| Worker warm HTML p95 CPU | 15.02 | 14.62 | −3.08% [−7.42, −1.24] |
| Worker warm Flight p95 wall time | 10.17 | 10.19 | +0.66% [−11.23, +22.39] |
| Native x64 CPU, 512 warm responses | 2,769.26 | 2,753.84 | −0.26% [−0.58, +0.32] |
| Native warm Flight p95 CPU | 2.64 | 2.59 | −0.47% [−2.08, +1.21] |

Times are medians. Changes are medians of within-trial ratios with 5,000 paired bootstrap resamples. Worker session CPU changed −1.34% in the first batch and −1.24% in the repeat. Background optimization CPU changed −2.53% and −5.84% respectively. CPU for a Worker interval includes background work since its previous response, even while another Worker ran.

## Measuring CPU directly

The [earlier completion trace](gc-cold.md) identified expensive functions but could only say when compilation finished. The [new profiler](../../../tests/profile_worker_cpu.py) samples Linux task-clock time every 50 µs on inherited threads. It joins samples by process, thread and boot-clock timestamp to workerd’s Perfetto `wasm.TopTierCompilation` intervals. It counts CPU during compilation and publication inside those intervals. It excludes foreground baseline compilation, unrelated background work and time descheduled. Sampling is approximate. In the pooled comparison, total sampled Worker time agreed with the independent process CPU clock to within 0.73% in every run.

Previously, a function taking 100 ms of elapsed time to compile could have waited for much of that interval. In the [initial eight baseline profiles](background-cpu.json.xz), optimization accounted for **22.79% of process CPU**. The share rose from 16.05% across warm Flight to **58.03% in the five most CPU-intensive Flight intervals** per trial. The corresponding pooled baseline shares were 22.29%, 14.65% and 54.83%. Ranking the initial profiles by total attributed CPU put `Qa`, `Kr`, `Ba`, `ft` and `ya` first.

The profiler verifies the multiset of published code lengths against the host compilation log, rounding machine code up to 64 bytes on x64. It assigns a function name only to single-function spans with a unique size and duration match within 250 µs. It resolves module-local indices against Wasm body lengths and maps the results through compiler symbols and IR. Batches and ambiguous matches still count toward total compiler CPU. The pooled baseline attributed 71.32% of that CPU to individual functions.

### Functions affected by the change

These chunk 8 results include only trials with a matched singleton in both builds. The smaller functions show the most consistent CPU reductions. The interval for `Kr` includes no change.

| Index | Source | Wasm bytes before → after | Matched pairs | Compilation CPU change, 95% interval |
|---:|---|---:|---:|---:|
| 891 | `Kr` | 16,544 → 14,498 | 18 | −9.95% [−16.59, +7.64] |
| 2172 | `l` | 5,834 → 4,767 | 18 | −15.99% [−21.74, −6.46] |
| 2253 | `cs` | 8,416 → 6,485 | 19 | −17.92% [−23.41, −10.45] |
| 2331 | `Hs` | 7,719 → 5,956 | 18 | −15.07% [−18.42, −6.73] |
| 2375 | `$s` | 6,034 → 5,167 | 16 | −10.32% [−15.05, −4.75] |

## What worked

The first experiment replaced repeated inline numeric checks with existing runtime helpers. Sharing comparisons in functions with at least 512 IR operations reduced compilation CPU 4.17%, but native session CPU rose 3.27%. Sharing arithmetic too raised native CPU 2.30%. Applying both changes to all functions removed 246,479 Wasm bytes and raised native CPU 3.12%. None clearly improved Worker session CPU. All three remain experiments.

The next cluster was async functions. The compiler previously saved every JavaScript local at every suspension. `Kr` alone contained 551 Wasm 64-bit stores, including long runs copying locals into the frame. The compiler now records save points, scans emitted instructions for writes followed by reads across a suspension, then emits a common set of saved locals. This includes implicit reads in captures, catch handlers and GC checkpoints. A loop that can jump back through the resume dispatcher or an unrecognized instruction keeps all slots. Operand stack values are always saved. A leading `GEN_START` has no prior local writes, so the first suspension and resume skip the copies.

A [smaller allocation experiment](background-resume.patch.xz) saved 7.53% of compiler CPU and 1.97% of native session CPU, but Worker session CPU rose 0.60% and native Flight p95 CPU rose **73.47%**. Each native trial still ran 110 warm collections. Their distribution changed from 5 Flight and 105 HTML to 35 Flight and 75 HTML.

We isolated the effect by skipping the empty initial save and comparing two allocations with the same local selection. Reducing the allocation again gave 35 Flight collections and increased native Flight p95 by 98.42%. Preserving the allocation restored the 5/105 split in all 20 trials. This is why the compiler keeps the original allocation and argument offset while eliminating the redundant loads and stores.

**Next steps.** A small follow-up could measure groups of suspension points with identical saved locals and share their copy sequences. This may help large async bodies, with extra calls as the main risk. A longer project would compute liveness per suspension across loops and exception edges and evaluate smaller frames alongside GC scheduling. That could reduce memory use, but the measured shift in collection timing makes request-level checks essential.

## Builds and raw measurements

Each patch applies independently to `57a532d4d`. The candidate key is `split` for workerd and `current` for native. The unchanged build is always `previous`. The [reporting tool](../../../scripts/report_worker_cpu.py) reads compressed JSON directly.

| Batch | Intermediate | Candidate | Control | Raw results |
|---|---|---|---|---|
| Numeric, 8 trials | [Comparisons](background-cmp.patch.xz) | [Arithmetic too](background-math.patch.xz) | [All functions](background-all.patch.xz) | [CPU](background-cpu.json.xz), [Worker](background-worker.json.xz), [native](background-native.json.xz) |
| Async, 12 trials | — | [Compact allocation](background-resume.patch.xz) | — | [CPU](background-async-cpu.json.xz), [Worker](background-async-worker.json.xz), [native](background-async-native.json.xz) |
| Frame, 8 trials | [Empty start only](background-empty-pad.patch.xz) | [Fixed allocation](background-compact-pad.patch.xz) | [Reduced allocation](background-compact.patch.xz) | [CPU](background-frame-cpu.json.xz), [Worker](background-frame-worker.json.xz), [native](background-frame-native.json.xz) |
| Repeat, 12 trials | — | Fixed allocation | — | [CPU](background-repeat-cpu.json.xz), [Worker](background-repeat-worker.json.xz), [native](background-repeat-native.json.xz) |

## Reproduction

Use the [December 18 environment and storefront](gc-resume.md#correctness-and-reproduction). Build each compiler with `./build.sh --check && ./build.sh --jobs 1`. Run the following in Bash from the updated checkout with `base`, `candidate` and `workerd` set to the executable paths. The CPU profiler requires Linux x86-64, permission to sample the runner’s own task clock, a Perfetto-enabled workerd, WABT and GNU `stdbuf`. This run used workerd 2026-12-16, Node 26.15.0 and WABT 1.0.42.

```bash
uv venv build/cpu-env
uv pip install --python build/cpu-env/bin/python perfetto==0.59.1 protobuf==7.37.0
args=(--dd ../dd --previous "$base" --compiler "$candidate" --trials 12)
# For the four-build batches use --trials 8 and add both options below.
# args+=(--intermediate "$intermediate" --control "$control")
taskset -c 5 build/cpu-env/bin/python tests/profile_worker_cpu.py "${args[@]}" \
  --workerd "$workerd" --pairs 160 --json build/cpu.json
taskset -c 3 python3 tests/bench_worker_tiers.py "${args[@]}" --workerd "$workerd" \
  --interleave --default-only --pairs 160 --json build/worker.json
taskset -c 1 python3 tests/bench_react_pairs.py "${args[@]}" --pairs 256 --json build/native.json

d=docs/benchmarks/2026-12-18
python3 scripts/report_worker_cpu.py "$d"/background-{frame,repeat}-cpu.json.xz \
  --compare '8#891' '8#2172' '8#2253' '8#2331' '8#2375'
for host in worker native
do
  python3 scripts/report_gc_slices.py --reference previous --pool "$d"/background-{frame,repeat}-$host.json.xz
done
```

Profiles run one Worker at a time with compilation logging and Perfetto enabled. Flags invalidate the workerd bootstrap cache. Session timings use separate untraced default Workers interleaved by request pair. Each pair visits `/projects/runtime.rsc` then `/projects/runtime`. Workerd route statistics omit 60 warmup pairs, while session totals include launch. Native x64 uses thread CPU and omits 24 warmup pairs. Response content is checked against Node after loader-time normalization. A fresh compiler build reproduced the Wasm hashes from both the timing and profiling runs.

## Correctness

The retained compiler passed `./build.sh --check`, 366 differential checks (`python3 tests/run_tests.py`) and 16 embedding tests (`python3 tests/test_embedding.py`) with Node 24.19.0 and native wtime-aot. The new differential case exercises pending operands, captures, arguments, exceptions and loop backedges across suspensions.

On December 18, 2026 the following pinned Test262 subset completed 85 executions on wtime-aot with 85 passes, 0 failures and 0 unsupported. Here `bg` points to `build/opt/background`.

```sh
taskset -c 6 python3 scripts/run_test262.py --paths language/expressions/await,language/expressions/yield --runner wtime-aot --jobs 1 --json "$bg/main-262.json"
```
