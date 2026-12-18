# Preview 7 edge benchmarks

The five README graphs use the [same measurement archive](measurements.json.xz). We tested [Scriptw v0.2.0-preview.7](https://github.com/mewhhaha/scriptw/releases/tag/v0.2.0-preview.7) on December 18, 2026. We measured the [compiler commit](https://github.com/mewhhaha/scriptw/commit/98167f13588552a1c4bf40e9fd2402fa8ac350e6) before adding the graphs. The source archive reproduced the compiler binary byte for byte. All three suites ran on logical CPU 3 of a shared Linux x64 Ryzen 7 7800X3D. Other jobs varied throughout the run. Compare engines within the same suite.

## Standalone edge apps

The [six fixtures](../../../../tests/bench_embedding.py) process batches of request records in memory. All programs matched the archived expected output byte for byte. Launch times cover process creation through exit, including printing the result. We rotated the order of apps and engines and retained 48 processes per combination after eight warmups. The file cache was warm. Node 26.15.0 (V8 14.6.202.34-node.58) ran source with its disk compile cache disabled.

| App | Scriptw ms | Porffor ms | Node ms | Scriptw build s | Porffor build s |
|---|---:|---:|---:|---:|---:|
| JSON API | 0.297 | 0.674 | 14.660 | 0.055 | 2.472 |
| Router | 0.236 | 0.614 | 14.512 | 0.053 | 2.352 |
| Query | 0.345 | 0.730 | 14.474 | 0.055 | 2.493 |
| Middleware | 0.244 | 0.611 | 14.516 | 0.056 | 2.422 |
| HTML | 0.336 | 1.018 | 15.346 | 0.053 | 2.428 |
| Nested result | 0.346 | 0.827 | 14.772 | 0.053 | 2.765 |
| Geometric mean of medians | 0.297 | 0.733 | 14.710 | 0.054 | 2.485 |

Build times are medians of three fresh processes per app and compiler. Each used a new home, cache and output directory. We timed JavaScript input through writing a native executable. Scriptw used Wasm and wtime-aot v0.14.0 on x64. Porffor Alpha 28 used `native -j1 -O3` and Clang 23.1.5. All three builds for each app and compiler matched the SHA-256 of the executable used for launch measurements.

| Executable bytes | Scriptw | Porffor | Porffor stripped |
|---|---:|---:|---:|
| JSON API | 317,280 | 348,344 | 326,152 |
| Router | 314,016 | 330,264 | 309,768 |
| Query | 354,720 | 374,392 | 346,648 |
| Middleware | 341,792 | 343,440 | 322,056 |
| HTML | 310,784 | 343,000 | 322,056 |
| Nested result | 319,104 | 360,640 | 338,448 |
| Total | 1,957,696 | 2,100,080 | 1,965,128 |

Scriptw links statically. Porffor links dynamically. Totals exclude shared system libraries and build tools. Both sets of executables also passed after `strip --strip-all`, which left Scriptw sizes unchanged. The six Node inputs including print adapters totaled 12,688 bytes plus the shared 152,966,624-byte Node binary.

## Warm edge handlers

The [warm harness](../../../../tests/bench_peers.py) rotated the engines through 13 measured rounds after two discarded rounds. Each process warmed up for 50 batches, timed 5,000 more and checked a checksum and the full final response against Node. Times are median wall microseconds per batch. The last two columns give the paired percentage change in Scriptw time with a 95% bootstrap interval. Negative values favor Scriptw. We used the [median of paired ratios](../../../../scripts/report_worker_tiers.py) with 5,000 resamples and seed 42.

| Handler | Scriptw µs | Node µs | Porffor µs | vs Node | vs Porffor |
|---|---:|---:|---:|---:|---:|
| JSON API | 28.4 | 45.2 | 45.4 | −37.2% [−37.7, −36.4] | −37.4% [−37.7, −37.0] |
| Router | 13.0 | 12.6 | 22.2 | +3.2% [−12.2, +4.8] | −42.0% [−42.0, −41.4] |
| Query | 57.8 | 80.2 | 75.0 | −27.9% [−28.3, −27.5] | −22.7% [−22.9, −22.7] |
| Middleware | 8.8 | 8.2 | 18.0 | +7.3% [+2.3, +10.0] | −51.1% [−51.7, −50.6] |
| HTML | 65.2 | 247.0 | 233.0 | −73.4% [−74.1, −73.4] | −72.1% [−72.2, −71.7] |
| Nested result | 46.0 | 49.8 | 79.6 | −7.6% [−8.4, −6.9] | −42.2% [−42.6, −42.1] |

## React Server Components

The [React Router benchmark](../../../../tests/bench_react.py) used the same 489,647-byte production [DD storefront](https://github.com/mewhhaha/dd/tree/e211adcd6cc96781ac50a3e5d03aaf938c4733b6/examples/vite-react-router-rsc) on both hosts. Each of three trials started a fresh Scriptw instance and Node process and alternated which host went first. We discarded 24 warmup pairs per trial and pooled 64 measured pairs per trial. Each host matched all 528 responses, including warmups, after normalizing displayed elapsed times. Both the native and Node WASI route checks passed.

| Route | Scriptw median / p95 ms | Node median / p95 ms |
|---|---:|---:|
| Flight | 1.091 / 1.110 | 0.420 / 1.697 |
| HTML | 3.741 / 4.923 | 1.626 / 4.216 |

The timer includes rendering, body consumption, serialization and transfer to the host. Storage was in memory. The [separate workerd comparison](../frames.md#release-comparison) includes HTTP and uses split Wasm.

| Build from JavaScript | Median of three builds | Bytes |
|---|---:|---:|
| Embedded Wasm | 166.803 ms | 4,972,896 |
| Native library including Wasm compilation | 917.601 ms | 10,166,936 |

## Reproduction

Run `python3 scripts/render_edge_comparison.py` from the repository root to regenerate the charts using only the archive. The renderer checks the compiler and peer identities across the three suites. The archive retains the raw samples, tool hashes and the standalone measurement sources.

To repeat the measurements, use a checkout of `v0.2.0-preview.7` with Git history through `f5d970a78` for the archived fixtures. Build the compiler with `./build.sh --check && ./build.sh --jobs 1`. Put Node 26.15.0 and Clang 23.1.5 on PATH, set `PORF` to the [Alpha 28](https://github.com/CanadaHonk/porffor/releases/tag/alpha-28) executable and follow the [DD setup](../../../../CONTRIBUTING.md#react-server-components-2026-12-16). Use the [measurement archive](measurements.json.xz) in the release checkout. Extract the standalone harness and inspect both files before running them.

```sh
python3 - <<'PY'
import json, lzma, pathlib
work = pathlib.Path("build/readme7")
work.mkdir(parents=True, exist_ok=True)
with lzma.open("docs/benchmarks/2026-12-18/preview7/measurements.json.xz") as f:
    scripts = json.load(f)["standalone"]["scripts"]
for name in ("run.py", "launch.c"):
    (work / name).write_text(scripts[name])
PY
```

```sh
cc -O2 build/readme7/launch.c -o build/readme7/launch
taskset -c 3 python3 -Bu build/readme7/run.py "$PWD/build/bin/scriptw" "$PORF" "$(command -v node)"
taskset -c 3 python3 -Bu tests/bench_react.py --dd ../dd --warmups 24 --rounds 64 --repeat 3 --json build/readme7/react.json
taskset -c 3 python3 -Bu tests/bench_peers.py --node "$(command -v node)" --porf "$PORF" --filter '^warm-edge-' --rounds 13 --batches 5000 --out build/readme7/handlers.json
```
