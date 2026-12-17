# Preview 6 edge benchmarks

The five README graphs use the [same measurement archive](measurements.json.xz). We tested [Scriptw v0.2.0-preview.6](https://github.com/mewhhaha/scriptw/releases/tag/v0.2.0-preview.6) on December 17, 2026. Its compiler matched the one built from the published source archive. All three suites ran on logical CPU 3 of a shared Linux x64 Ryzen 7 7800X3D. Other jobs varied throughout the run. Compare engines within the same suite.

## Standalone edge apps

The [six fixtures](../../../../tests/bench_embedding.py) process batches of request records in memory. All programs matched the archived expected output byte for byte. Launch times cover process creation through exit, including printing the result. We rotated the order of apps and engines and retained 48 processes per combination after eight warmups. The file cache was warm. Node 26.15.0 (V8 14.6.202.34-node.58) ran source with its disk compile cache disabled.

| App | Scriptw ms | Porffor ms | Node ms | Scriptw build s | Porffor build s |
|---|---:|---:|---:|---:|---:|
| JSON API | 0.590 | 1.291 | 30.074 | 0.081 | 6.197 |
| Router | 0.410 | 1.075 | 29.020 | 0.079 | 4.656 |
| Query | 0.658 | 1.300 | 30.021 | 0.097 | 4.430 |
| Middleware | 0.435 | 1.075 | 29.333 | 0.138 | 4.347 |
| HTML | 0.654 | 1.831 | 29.992 | 0.101 | 5.465 |
| Nested result | 0.688 | 1.525 | 30.479 | 0.098 | 6.230 |
| Geometric mean of medians | 0.561 | 1.325 | 29.816 | 0.097 | 5.162 |

Build times are medians of three fresh processes per app and compiler. Each used a new home, cache and output directory. We timed JavaScript input through writing a native executable. Scriptw used Wasm and wtime-aot v0.14.0 on x64. Porffor Alpha 28 used `native -j1 -O3` and Clang 23.1.5. All three builds for each app and compiler matched the SHA-256 of the executable used for launch measurements.

| Executable bytes | Scriptw | Porffor | Porffor stripped |
|---|---:|---:|---:|
| JSON API | 316,896 | 348,344 | 326,152 |
| Router | 313,632 | 330,264 | 309,768 |
| Query | 354,304 | 374,392 | 346,648 |
| Middleware | 341,440 | 343,440 | 322,056 |
| HTML | 310,304 | 343,000 | 322,056 |
| Nested result | 318,784 | 360,640 | 338,448 |
| Total | 1,955,360 | 2,100,080 | 1,965,128 |

Scriptw links statically. Porffor links dynamically. Totals exclude shared system libraries and build tools. Both sets of executables also passed after `strip --strip-all`, which left Scriptw sizes unchanged. The six Node inputs including print adapters totaled 12,688 bytes plus the shared 152,966,624-byte Node binary.

## Warm edge handlers

The [warm harness](../../../../tests/bench_peers.py) rotated the engines through 13 measured rounds after two discarded rounds. Each process warmed up for 50 batches, timed 5,000 more and checked a checksum and the full final response against Node. Times are median wall microseconds per batch. The last two columns give the paired percentage change in Scriptw time with a 95% bootstrap interval. Negative values favor Scriptw. We used the [median of paired ratios](../../../../scripts/report_worker_tiers.py) with 5,000 resamples and seed 42.

| Handler | Scriptw µs | Node µs | Porffor µs | vs Node | vs Porffor |
|---|---:|---:|---:|---:|---:|
| JSON API | 35.8 | 54.6 | 54.6 | −31.9% [−39.5, −28.0] | −34.5% [−36.9, −32.8] |
| Router | 21.8 | 17.6 | 33.6 | +31.8% [+9.5, +36.5] | −34.8% [−36.9, −30.1] |
| Query | 66.6 | 89.4 | 86.0 | −26.1% [−26.8, −24.9] | −22.3% [−25.1, −16.0] |
| Middleware | 9.4 | 8.6 | 19.2 | +9.3% [+7.1, +14.6] | −51.0% [−52.6, −44.3] |
| HTML | 73.6 | 271.2 | 257.4 | −72.5% [−73.8, −70.9] | −71.8% [−72.0, −70.5] |
| Nested result | 51.2 | 53.6 | 85.2 | −4.2% [−9.5, +1.2] | −40.8% [−43.7, −37.3] |

## React Server Components

The [React Router benchmark](../../../../tests/bench_react.py) used the same 489,647-byte production [DD storefront](https://github.com/mewhhaha/dd/tree/e211adcd6cc96781ac50a3e5d03aaf938c4733b6/examples/vite-react-router-rsc) on both hosts. Each of three trials started a fresh Scriptw instance and Node process and alternated which host went first. We discarded 24 warmup pairs per trial and pooled 64 measured pairs per trial. Each host matched all 528 responses, including warmups, after normalizing displayed elapsed times. Both the native and Node WASI route checks passed.

| Route | Scriptw median / p95 ms | Node median / p95 ms |
|---|---:|---:|
| Flight | 1.471 / 2.523 | 0.607 / 1.425 |
| HTML | 6.368 / 10.147 | 2.366 / 7.801 |

The timer includes rendering, body consumption, serialization and transfer to the host. Storage was in memory. The [separate workerd comparison](../pointers.md#release-comparison) includes HTTP and uses split Wasm.

| Build from JavaScript | Median of three builds | Bytes |
|---|---:|---:|
| Embedded Wasm | 176.338 ms | 4,989,712 |
| Native library including Wasm compilation | 1,071.556 ms | 10,289,816 |

## Reproduction

Run `python3 scripts/render_edge_comparison.py` from the repository root to regenerate the charts using only the archive. The renderer checks the compiler and peer identities across the three suites. The archive retains the raw samples, tool hashes and the standalone measurement sources.

To repeat the measurements, use a checkout of `v0.2.0-preview.6` with Git history through `f5d970a78` for the archived fixtures. Build the compiler with `./build.sh --check && ./build.sh --jobs 1`. Put Node 26.15.0 and Clang 23.1.5 on PATH, set `PORF` to the [Alpha 28](https://github.com/CanadaHonk/porffor/releases/tag/alpha-28) executable and follow the [DD setup](../../../../CONTRIBUTING.md#react-server-components-2026-12-16). Save [measurements.json.xz](measurements.json.xz) in the root of that checkout. The release tag predates this archive. Extract the standalone harness and inspect both files before running them.

```sh
python3 - <<'PY'
import json, lzma, pathlib
work = pathlib.Path("build/readme6")
work.mkdir(parents=True, exist_ok=True)
with lzma.open("measurements.json.xz") as f:
    scripts = json.load(f)["standalone"]["scripts"]
for name in ("run.py", "launch.c"):
    (work / name).write_text(scripts[name])
PY
```

```sh
cc -O2 build/readme6/launch.c -o build/readme6/launch
taskset -c 3 python3 -Bu build/readme6/run.py "$PWD/build/bin/scriptw" "$PORF" "$(command -v node)"
taskset -c 3 python3 -Bu tests/bench_react.py --dd ../dd --warmups 24 --rounds 64 --repeat 3 --json build/readme6/react.json
taskset -c 3 python3 -Bu tests/bench_peers.py --node "$(command -v node)" --porf "$PORF" --filter '^warm-edge-' --rounds 13 --batches 5000 --out build/readme6/handlers.json
```
