# Deferred SSR and lazy HTML in one Worker benchmark

**The two prototypes finished ten requests within 0.51 ms of each other at the median.** The lazy HTML build finished first in 25 of 48 matched trials. Its paired wall-time estimate ranged from 4.3% faster to 3.8% slower at 95% confidence. This run establishes no speed winner.

![Median time from workerd launch through one, two and ten responses](worker-e2e.svg)

## Results

Each process served five consecutive Flight and HTML pairs. Cumulative rows measure from launch through the specified response. The first HTML row measures just the second request. All times are medians across processes in milliseconds. Cumulative medians come from whole runs, so they can differ from sums of the individual medians.

| Measure | Original | Deferred SSR | Lazy HTML chunk | Lazy / deferred, paired (95% interval) |
| --- | ---: | ---: | ---: | ---: |
| Launch through first Flight, wall | 221.87 | 210.07 | 199.71 | 0.990 (0.917–1.139) |
| First HTML alone, wall | 135.30 | 142.28 | 146.45 | 1.026 (0.960–1.125) |
| Launch through first pair, wall | 359.45 | 362.12 | 352.10 | 0.998 (0.949–1.121) |
| **Launch through all ten, wall** | **636.55** | **619.20** | **618.69** | **0.990 (0.957–1.038)** |
| Launch through first Flight, CPU | 197.95 | 184.56 | 182.69 | 0.974 (0.920–1.055) |
| First HTML alone, CPU | 127.90 | 136.30 | 139.13 | 1.011 (0.895–1.088) |
| Launch through first pair, CPU | 326.93 | 333.06 | 317.50 | 0.977 (0.912–1.049) |
| Launch through all ten, CPU | 581.41 | 574.72 | 573.31 | 0.998 (0.948–1.044) |

Host load varied. We divided the lazy time by the deferred time **within each trial** and took the median of those ratios. The intervals resample the 48 ratios 5,000 times with replacement. This explains why the paired estimates differ from dividing the displayed medians.

Against the original Worker, both prototypes reduced CPU through first Flight. The paired ratios were 0.898 (0.854–0.956) for deferred SSR and 0.879 (0.849–0.974) for lazy HTML. Neither had a clear advantage over the original in total wall time. The respective ratios were 0.982 (0.913–1.045) and 0.989 (0.914–1.035).

**For this workerd setup, deferred SSR is the simpler choice.** It needs only the routing patch. For hosts that can load modules on demand, the separate renderer cuts the uncompressed Wasm required through Flight from 5,511,091 to 3,851,786 bytes (30.1%). The full builds are nearly the same size, 5,511,091 and 5,497,513 bytes respectively.

All 1,440 HTTP responses passed checks for status, content type, request count, normalized body and installed chunk IDs. Only loader elapsed times were normalized. The lazy build installed chunks 6 and 8 for Flight, added 9 for HTML and reused them for the remaining eight requests.

## Method

On December 17, 2026 we ran 48 matched trials of the DD React Router storefront on a shared Linux x64 Ryzen 7 7800X3D. Each trial launched a fresh local workerd 2026-12-16 process for each build. All six build orders ran eight times. The client and server used CPU 3, loopback HTTP, a persistent connection and serial in-memory bindings. Node 26.15.0 provided the expected responses from the original JavaScript Worker.

The client queued the first request immediately, then alternated `/projects/runtime.rsc` and `/projects/runtime` five times. Timing started before process creation and ended when the client finished reading the tenth body. This includes startup, compilation on first use and any work between requests. The harness validated responses after timing. The first pair counts toward the total even though the runner labels it a warmup for the later-request statistics. This measures a short cold session. It excludes application build time, production network latency and concurrent traffic.

The [raw results](worker-e2e.json.xz) include input and Wasm hashes, trial order and consecutive wall and CPU deltas in nanoseconds. The [runner](../../../tests/bench_split_worker.py) calls the original build `previous`, the [deferred SSR build](defer-ssr.md) `deferred`, and the [lazy HTML build](html-chunk.md) `split`. All three use the same preview 3 split compiler. The last build includes both patches. Workerd receives all Wasm modules up front. The lazy build installs the renderer only on the first HTML request.

## Reproduction

Use the [DD checkout and workerd setup](split.md#reproduction) with the original Worker built in `../dd`. Set `w` to the directory containing the workerd install. Run from the Scriptw root with Node 26.15.0.

```sh
bench=$(mktemp -d)
example=examples/vite-react-router-rsc
dist=$example/dist/vite-react-router-rsc
for variant in deferred lazy; do
  cp -a ../dd "$bench/$variant"
  git -C "$bench/$variant" apply "$PWD/tests/fixtures/edge/defer-ssr.patch"
  if [ "$variant" = lazy ]; then
    git -C "$bench/$variant" apply "$PWD/tests/fixtures/edge/html-chunk.patch"
  fi
  (cd "$bench/$variant/$example" && node_modules/.bin/vite build)
done
taskset -c 3 python3 -Bu tests/bench_split_worker.py --dd ../dd \
  --workerd "$w/node_modules/.bin/workerd" --direct-only --routes flight html \
  --deferred-worker "$bench/deferred/$dist/worker.js" --html-chunk \
  --candidate-worker "$bench/lazy/$dist/worker.mjs" \
  --trials 48 --warmups 1 --rounds 4 --json "$bench/http.json"
```
