# Warm edge handlers

Scriptw led both peers on three of six warm handlers. Node led on router and middleware. Nested result remained inconclusive against Node. [Issue #73](https://github.com/mewhhaha/scriptw/issues/73) tracks the remaining gaps.

[Raw samples](handlers.json.xz) compare e91268c39 (`audit`) with first-field projection, primitive string and URI dispatch and short Map lookups (`lookup`). Median µs per complete batch on Linux x64, Ryzen 7 7800X3D CPU 3, optimized wtime-aot v0.14.0, Node 26.15.0 with disk cache disabled and Porffor alpha 28 with Clang 23.1.5, `-j1 -O3`. All outputs matched. The four engines or builds rotated through nine rounds after two discards. Each ran 50 warmup batches and 5,000 measured batches with varying input order. The [peer study](peers.md) describes the output checks and paired bootstrap. A lead requires the 95% upper ratio bound below 0.98 for each peer. The shared machine's absolute times vary between runs.

| Workload | Before | Scriptw | Node | Porffor | Scriptw vs Node 95% | Scriptw vs Porffor 95% |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| JSON API | 49.0 | 46.6 | 57.0 | 58.8 | 0.662–0.888 | 0.676–0.889 |
| Router | 38.6 | 29.4 | 18.4 | 32.0 | 1.485–2.023 | 0.821–1.150 |
| Query | 126.6 | 89.4 | 117.2 | 104.8 | 0.708–0.871 | 0.713–0.909 |
| Middleware | 24.4 | 22.6 | 12.8 | 27.4 | 1.403–2.173 | 0.740–0.893 |
| HTML | 97.4 | 101.8 | 346.0 | 321.6 | 0.238–0.330 | 0.285–0.365 |
| Nested result | 72.2 | 73.6 | 72.2 | 108.4 | 0.890–1.115 | 0.601–0.737 |

## Middleware

After [string dispatch](dispatch.md), we measured four variants across 21 rotated processes, each with 2,050 batches including warmup, on CPU 5. Median child CPU per middleware batch was 20.14 µs before, 20.48 with direct Math.floor, 17.69 with just Map.get and 18.59 with both. Only Map.get shipped. An ordinary Map with at most eight entries including deleted slots can compare primitive strings directly. It respects tombstones and falls back on larger maps, other key types, proxies and replaced methods. On the full wall-time comparison the change from the original middleware baseline remains inconclusive.

A separate CPU 6 experiment prepared eight rotating request arrays up front, preserving the checked outputs for these particular fixtures. Across 13 alternating pairs of 2,050 batches this reduced median child CPU per batch from 35.13 to 27.49 µs for routing and 19.72 to 16.82 µs for middleware. The production compiler cannot assume that requests are immutable or that repeated calls share identities. A longer-term approach would analyze how request objects escape across callback boundaries before trying to reuse storage. Even the prebuilt input experiment left most of the work in the handlers.

The differential suite passed 336 fixtures. On December 17, 2026 this separate pinned x64 wtime-aot subset ran 33 files with 66 passed, 0 failed and 0 unsupported executions.

```sh
python3 -Bu scripts/run_test262.py --paths built-ins/Map/prototype/get,built-ins/Map/prototype/delete,built-ins/Map/prototype/clear --both-modes --runner wtime-aot --jobs 1 --timeout 60 --json build/opt/peers/lookup262.json
```

## React Server Components

The [production DD and React setup](../../../CONTRIBUTING.md#react-server-components-2026-12-16) used CPU 6 on the same host. Three alternating trials checked 176 responses per host per trial. Each trial discarded 24 warmup pairs and measured 64 Flight and HTML pairs. Node 26.15.0 and Scriptw returned equivalent normalized responses. A Porffor integration remains unavailable. The raw report records UTC December 16, local December 17 and a dirty checkout with the then-uncommitted Map change. The compiler SHA-256 begins with `505cdea48df3`.

| Route | Scriptw median / p95 ms | Node median / p95 ms |
| --- | ---: | ---: |
| Flight | 2.297 / 3.027 | 0.630 / 2.682 |
| HTML | 10.124 / 15.123 | 2.471 / 7.374 |

The median of three builds was 232.086 ms for 5,811,941 Wasm bytes and 1,377.863 ms for the 11,674,264-byte native library including Wasm compilation. Use Node 26.15.0 on PATH.

```sh
taskset -c 6 python3 tests/bench_react.py --dd build/rsc/dd --warmups 24 --rounds 64 --repeat 3 --json build/react.json
```
