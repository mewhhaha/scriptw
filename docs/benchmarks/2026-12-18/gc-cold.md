# Which Wasm compilations overlap expensive Flight requests?

**React’s HTML flush function `Qa` was the largest recurring completion.** Its optimization finished during one of the five highest-CPU warm Flight responses in seven of eight trials on both GC prototypes. Moving its three largest unused branches into helpers reduced compilation work in isolation. On main, the change left full-session CPU and Flight p95 inconclusive. The compiler stays unchanged.

## Current compiler

We measured the split DD storefront Worker using the compiler at `20b881c75`. Each trial alternated two Workers for 160 Flight and HTML pairs apiece. Session CPU includes startup. Route statistics exclude the first 60 pairs. All 12,800 timed responses matched the Node reference after loader-time normalization.

| Process CPU | Main, ms | Three branches split, ms | Paired change, 95% interval |
|---|---:|---:|---:|
| Full session | 2,061.44 | 2,041.25 | +0.13% [−0.98, +1.02] |
| Warm Flight p95 | 4.43 | 4.20 | −3.86% [−4.80, +2.23] |
| Warm HTML p95 | 12.31 | 11.81 | −2.27% [−5.92, −0.70] |

Times are medians of 20 trials. Changes are medians of within-trial ratios, so their signs can differ from comparing the two medians. Intervals use 5,000 paired bootstrap resamples. Session CPU moved −0.98% in the [first eight trials](gc-cold-main.json.xz) and +0.67% in the [12-trial repeat](gc-cold-repeat.json.xz). The HTML p95 improvement was a secondary observation. Neither route showed a clear p95 wall-time gain.

## Identifying the functions

The [earlier Flight analysis](gc-lifetime.md) found no collection starts or marking resumptions during warm Flight requests. We repeated the two-Worker experiment with [line-buffered traces](gc-cold-profile.json.xz). We matched each module pointer to the full set of observed indices and Wasm body lengths, then joined compiler symbols to the generated JavaScript via `dump-ir`. Function numbers are local to each module and build.

On fixed ranges, optimizing compilations finished in **36 of 40** high-CPU Flight intervals and **164 of 800** warm Flight intervals overall. On static frames the counts were 28/40 and 156/800. We ranked by the sum of reported compilation durations for events in the five most expensive warm Flight intervals per trial. Selected fixed-range results follow.

| Chunk 8 index | Generated function | IR symbol | Completions in top five / all warm Flight | Sum in top five, ms |
|---:|---|---|---:|---:|
| 1560 | `Qa` | `js_fast.1446` | 7 / 7 | 1,198.6 |
| 2249 | `ss` | `js.1940` | 3 / 4 | 260.0 |
| 2364 | `Ys` | `js.2023` | 1 / 2 | 184.8 |
| 2008 | `get` | `js.1760` | 8 / 8 | 43.2 |
| 2184 | `d` | `js.1883` | 3 / 7 | 36.9 |
| 343 | `fe` | `js.543` | 1 / 5 | 36.1 |
| 2065 | `fn_1795` | `js.1795` | 4 / 7 | 24.0 |
| 2189 | `p` | `js.1888` | 2 / 2 | 10.8 |

A completion means the trace line ended between two response boundaries. Compilation can begin many requests earlier and run while another Worker serves a pair. The summed durations include scheduling delays and cannot be assigned to request CPU. For instance, `get` appeared more often than `Qa` but its median duration across warm Flight completions was only 1.58 ms. On frames, `Qa` had index 1559. The [main build](gc-cold-mainmap.json.xz) placed it at 1556.

## Splitting measured cold branches

A [separate counter run](gc-cold-arms.json.xz) examined 105 branches with at least 24 instructions across ten functions. Of these, 58 had zero entries during initialization and 320 responses, including 37 of 51 in `Qa`. Nested counts overlap. Zero hits describe this route mix only.

The [experimental pass](../../../tests/outline_cold_arms.py) checks the original chunk hash and WABT version. It moves the outermost eligible zero-hit arms into private functions, passes touched locals as parameters and returns changed locals alongside any block result. It restores changed locals before propagating a caught JavaScript exception. An unconditional final branch stays in the caller. The pass skips arms with other outward jumps, returns or nested exception handling. It runs only in the benchmark harness.

| Fixed-range build | Private helpers | `Qa` Wasm bytes | `Qa` optimized machine bytes | Chunk growth |
|---|---:|---:|---:|---:|
| Baseline | 0 | 19,003 | 63,320 | — |
| At least 180 instructions | 3 | 16,923 | 58,744 | 494 B |
| At least 60 instructions | 19 | 15,210 | 56,916 | 2,247 B |

The narrow split moved 191, 588 and 226 instructions from `Qa`. The broad split moved 13 branches from `Qa`, four from `p` and two from `Ys`. The latter two bodies shrank from 3,327 to 2,727 bytes and 4,103 to 3,783 bytes. The [main profile](gc-cold-mainarms.json.xz) selected three branches at the higher threshold, shrinking `Qa` from 18,980 to 16,905 bytes and adding 494 bytes to chunk 8.

In [eight longer traces](gc-cold-trace.json.xz) all three builds optimized `Qa` once per trial. Median completion moved from response 139.5 to 145.5 and 151. Traced compilation duration varied too much to establish a reduction.

A [12-trial control](gc-cold-sync.json.xz) allowed only index 1560 to optimize, synchronously, with a tenth of the normal tiering budget. The traces confirmed exactly one optimization per session. It occurred on HTML response number seven for the baseline and eight for both splits. Summing main-thread CPU for **both** HTML responses in every case kept the work in the same window. Median CPU fell from 62.62 ms to 59.75 ms (−3.96% [−7.62, −1.54]) and 57.10 ms (−4.77% [−11.78, −3.00]). These totals include rendering. This control estimates the effect of compiling less code under forced conditions.

## Original workload

In the default, untraced Worker, the narrow split’s session gain in the first batch did not repeat reliably. Each row compares the same fixed-range compiler with its unchanged output. All 19,200 timed responses passed the reference and chunk checks.

| Schedule | Split | Session CPU | Warm Flight p95 CPU |
|---|---|---:|---:|
| [Three Workers interleaved, 8 trials](gc-cold-worker.json.xz) | Narrow | −0.78% [−1.15, −0.33] | +1.08% [−1.52, +6.52] |
| Same | Broad | −0.21% [−0.70, +0.69] | +1.31% [−13.38, +4.24] |
| [One Worker at a time, 12 trials](gc-cold-solo.json.xz) | Narrow | −1.66% [−12.98, +4.88] | +2.47% [−22.03, +14.05] |
| Same | Broad | −3.54% [−11.93, +5.47] | −10.79% [−17.31, +12.43] |

**Short term.** Keep the tracing tools and measure the CPU consumed by background compiler threads across the entire optimization window. This is a small profiling change. A single completion in 100 warm Flight intervals has limited leverage on p95. Even saving 5 ms once would cover about 0.24% of a 2.06 s session.

**Longer term.** Before implementing outlining in the compiler, test a profile covering several routes and rank groups of functions by combined compilation CPU. This requires stable branch identifiers and live-local analysis. The potential gain scales with the number of costly compilations avoided, while extra calls on unprofiled routes and larger chunks are real costs. The current data supports keeping this experimental.

## Reproduction and verification

Use the [storefront setup](gc-elision.md#reproduction), [frame and fixed-range builds](gc-ranges.md#reproduction), WABT 1.0.42, GNU `stdbuf`, Node 26.15.0 and workerd 2026-12-16 on Linux. Set `frame`, `ranges`, `main` to the corresponding compiler CLIs and `workerd` to the executable. Commands use Bash. Regenerate profiles if inputs or Wasm hashes change. The trace flag invalidates the workerd bootstrap cache, so timed trials use the default configuration.

```bash
inputs=(--dd ../dd --workerd "$workerd")
profiler=(python3 tests/profile_flight_compiles.py "${inputs[@]}")
taskset -c 3 "${profiler[@]}" --previous "$frame" --compiler "$ranges" --json build/profile.json
python3 scripts/report_flight_compiles.py build/profile.json
taskset -c 6 python3 tests/profile_cold_arms.py "${inputs[@]}" --compiler "$ranges" --chunk 8 \
  --targets 1560 2008 2249 2364 2184 343 2065 2189 2370 2412 --json build/arms.json
compare=(--previous "$ranges" --compiler "$ranges" --cold-arms build/arms.json)
taskset -c 5 "${profiler[@]}" "${compare[@]}" --intermediate-minimum 180 --pairs 210 --json build/trace.json
taskset -c 2 "${profiler[@]}" "${compare[@]}" --intermediate-minimum 180 --sync-index 1560 \
  --pairs 16 --trials 12 --json build/sync.json
python3 scripts/report_flight_compiles.py build/sync.json --compare '8#1560'

timing=(python3 tests/bench_worker_tiers.py "${inputs[@]}" --default-only --pairs 160)
taskset -c 3 "${timing[@]}" "${compare[@]}" --intermediate "$ranges" --interleave --trials 8 --json build/worker.json
taskset -c 3 "${timing[@]}" "${compare[@]}" --intermediate "$ranges" --trials 12 --json build/solo.json
python3 scripts/report_gc_slices.py --reference previous build/{worker,solo}.json

taskset -c 5 "${profiler[@]}" --previous "$ranges" --compiler "$main" --pairs 100 --trials 1 --json build/mainmap.json
taskset -c 5 python3 tests/profile_cold_arms.py "${inputs[@]}" --compiler "$main" --chunk 8 \
  --targets 1556 --json build/mainarms.json
current=(--previous "$main" --compiler "$main" --cold-arms build/mainarms.json --cold-minimum 180 --interleave)
taskset -c 5 "${timing[@]}" "${current[@]}" --trials 8 --json build/main.json
taskset -c 5 "${timing[@]}" "${current[@]}" --trials 12 --json build/repeat.json
python3 scripts/report_gc_slices.py --reference previous --pool build/{main,repeat}.json
```

`previous` is the unchanged compiler in the timing runs. The fixed-range comparisons use `intermediate` for the narrow split and `split` for the broad one. Main uses `split` for the narrow split. Raw JSON files linked above use xz compression. Both reporting scripts accept compressed inputs.

The [Wasm control-flow test](../../../tests/test_cold_arms.py) executes both arms of a typed conditional, a caught exception after a local write and a branch to an outer block. Run `python3 tests/test_cold_arms.py`. Replaying the counter and forced compilation probes reproduced the selected sites, symbols and Wasm hashes. The experimental transformation was evaluated on split Wasm only.

Separately, the unchanged compiler passed `./build.sh --check`, 365 differential checks and 16 embedding tests with Node 24.19.0 and native wtime-aot. On December 18, 2026 the following pinned Test262 subset passed 180 executions with zero failures and zero unsupported results on wtime-aot.

```sh
taskset -c 6 python3 scripts/run_test262.py --paths language/statements/if,language/statements/switch --runner wtime-aot --jobs 1 --json "$cb/test262.json"
```

Here `cb` is the output directory `build/opt/flight-cold`.
