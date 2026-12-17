# When does Wasm optimization pay back on a Worker?

**Delaying V8 optimization saved CPU on both short and long local sessions.** With preview 4 and a tiering budget of 416 million, paired CPU fell 40.3% over ten responses and 11.4% over 200. Disabling optimization saved more upfront but cost 24.6% extra CPU by response 200.

These are controls for local workerd. The compiler, generated Wasm and application stayed fixed across the V8 settings. We changed no deployment defaults. The results do not establish which controls a managed host exposes or predict its latency.

## The cost behind early HTML

In the [direct comparison](tiers-direct.json.xz), preview 4 used a median 128.95 ms of process CPU for HTML responses two through five combined. The main thread used 35.75 ms and the other threads used 93.72 ms. With only V8's baseline Wasm compiler, Liftoff, those totals became 54.02, 54.00 and 0.01 ms. More work on the main thread paid for a much larger reduction elsewhere.

The same comparison found no clear difference in total CPU between previews 3 and 4 at default settings over ten or 120 responses. This helps explain why [reducing closure allocation](cells.md) could have a clear effect in isolation and a much smaller effect on a Worker.

## How long the process lives matters

In the [budget experiment](tiers-sweep.json.xz), we sent a health request before the first Flight to separate startup from rendering. A larger `--wasm-tiering-budget` lets more work run in baseline code before V8 considers optimizing a function. The budget is an engine heuristic, not a byte limit on the module. Each chart group has its own scale.

![Main and other thread CPU for health, ten renders and 200 renders](tiers.svg)

| V8 configuration | TurboFan compilations through ten renders | CPU through ten | CPU through 200 | Responses to recover cost vs Liftoff only |
| --- | ---: | ---: | ---: | ---: |
| Default | 93 | 310.50 ms | 1,297.71 ms | 112 |
| Liftoff only | 0 | 120.55 ms | 1,611.61 ms | — |
| 52 million | 58 | 261.60 ms | 1,209.78 ms | 78 |
| 104 million | 44 | 204.25 ms | 1,145.35 ms | 70 |
| 208 million | 27 | 177.63 ms | 1,125.77 ms | 62 |
| 416 million | 18 | 169.45 ms | 1,132.03 ms | 63 |

All six separate diagnostic traces recorded 1,122 Liftoff compilations. The timed runs exclude tracing. The last column is the median across trials of the first completed Flight/HTML pair from which cumulative CPU stayed below Liftoff alone through response 200. Two middle observations can average to an odd count. This describes the observed sessions only.

## Check without thread sampling

We [repeated the comparison](tiers-check.json.xz) from direct starts without reading per-thread counters. Times include process startup. The intervals show paired percentage changes for the 416 million budget against default V8.

| Responses | Default CPU | Delayed CPU | CPU change (95% interval) | Default wall | Delayed wall |
| --- | ---: | ---: | ---: | ---: | ---: |
| First Flight | 130.03 ms | 61.97 ms | −52.6% (−56.2 to −50.3%) | 137.38 ms | 68.92 ms |
| 10 | 353.17 ms | 211.22 ms | −40.3% (−41.4 to −37.2%) | 363.06 ms | 220.12 ms |
| 80 | 803.44 ms | 650.20 ms | −19.0% (−20.4 to −14.1%) | 823.38 ms | 668.79 ms |
| 200 | 1,337.59 ms | 1,183.70 ms | −11.4% (−12.6 to −2.6%) | 1,372.13 ms | 1,215.03 ms |

Doubling the budget to 832 million saved 41.7% through ten responses but only 6.7% through 200. Over the final 24 HTML responses it used 6.5% more CPU than default. The 416 million setting showed no clear difference on those late HTML responses (+1.1%, −0.7 to +8.4%). We stopped increasing the budget.

**For the next small experiment**, compare default V8 with 416 million on the actual distribution of session lengths and available CPUs in a self-hosted deployment. This takes a configuration change and a replay. The tradeoff is slower baseline code before optimization. For a longer-term compiler change, rank functions by early TurboFan work and later execution frequency, then try separating rarely executed branches from hot helpers. This requires function-level profiles and code generation changes. Smaller hot bodies could reduce compilation cost across hosts, but extra calls can slow steady rendering. The benefit of that change is unmeasured.

## Reproduce or compare another compiler

Use Linux with procfs, Python 3.10+, Node 26.15.0 and the [DD and workerd setup](split.md#reproduction). We used workerd 2026-12-16 with V8 16.0.141.12 on CPU 3 of a shared Ryzen 7 7800X3D on December 17, 2026. We built the source archives of previews 3 and 4 with pinned goosew v2026.6-2 and wtime-aot v0.14.0 using `./build.sh --check && ./build.sh --jobs 1`. Set `prev` and `current` to their respective `build/bin/scriptw` paths. The archive's revision field records the checkout before the harness commit. Absolute paths can affect emitted bytes. The preview 4 Wasm hashes matched across all three runs.

```bash
bench=(taskset -c 3 python3 -Bu tests/bench_worker_tiers.py --dd ../dd
  --workerd "$w/node_modules/.bin/workerd" --compiler "$current" --trials 12)
"${bench[@]}" --previous "$prev" --budget 52000000 --pairs 60 --json direct.json
"${bench[@]}" --health --budget 52000000 --budget 104000000 --budget 208000000 \
  --budget 416000000 --pairs 100 --json sweep.json
"${bench[@]}" --budget 416000000 --budget 832000000 --pairs 100 --no-threads --json check.json
```

The [reporter](../../../scripts/report_worker_tiers.py) runs offline on the saved samples. It also reads the runner's plain JSON. A build named `split` is the candidate and `previous` is the reference compiler. The number after the slash is the budget. Change `--reference` to compare either compiler at a fixed setting, or change the setting for one compiler.

```sh
d=docs/benchmarks/2026-12-17
python3 scripts/report_worker_tiers.py "$d/tiers-direct.json.xz" --reference previous/default --at 10 120
python3 scripts/report_worker_tiers.py "$d/tiers-sweep.json.xz" --reference split/liftoff --at 10 200 --svg tiers.svg
python3 scripts/report_worker_tiers.py "$d/tiers-check.json.xz" --route html --skip-pairs 76 --at 24
```

The [runner](../../../tests/bench_worker_tiers.py) rotates all cases through each position, then reverses the order after a complete cycle. Each of 12 trials per study used fresh processes and one serial HTTP connection per case. All 32,712 timed responses and 166 trace responses passed the [existing checks](../../../tests/bench_split_worker.py) for health, installed chunks, status and Node reference renders including MIME, counters and normalized bodies.

The process clock includes every thread. The main-thread estimate uses Linux task scheduler runtime. Other CPU is their difference and includes any background task. These clocks are sampled sequentially, so small residuals can be negative. Table medians are independent. The bars divide the middle process totals by the corresponding thread contributions. The reporter computes ratios within trials and resamples those ratios 5,000 times with seed 42. Intervals describe individual comparisons on this host. We searched several settings and make no claim of a universal optimum.

All nondefault timed settings invalidated workerd's bootstrap compile cache. The runner records that warning. The health-first run separates the initial cost, while direct runs include it. We stop measuring when the last response arrives, so later background work falls outside the session.
