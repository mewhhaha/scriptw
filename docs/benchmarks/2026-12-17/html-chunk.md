# A lazy Wasm chunk for the HTML renderer

**Flight ran without the 1.65 MB HTML module.** Compared with [deferring SSR initialization alone](defer-ssr.md), the Wasm files needed through Flight shrank 30.1%. Local workerd still receives every compiled module up front. The extra split gave no conclusive latency improvement there.

## How it works

The [Vite patch](../../../tests/fixtures/edge/html-chunk.patch) groups React Router's `__ssr_build` modules in `html.mjs` and keeps the remaining modules in `worker.mjs`. The final Worker retains a literal dynamic import. Scriptw's existing `build embedded --split` turns it into a separate Wasm module sharing the entry's memory and function table. The [Flight shortcut](../../../tests/fixtures/edge/defer-ssr.patch) still matters. Without it the default request handler imports the renderer even on Flight.

| Uncompressed Wasm bytes | Deferred SSR | Separate HTML |
| --- | ---: | ---: |
| Entry | 2,851,972 | 2,845,643 |
| Request adapter (6) | 5,911 | 5,911 |
| Worker (8) | 2,653,208 | 1,000,232 |
| **Needed through first Flight** | **5,511,091** | **3,851,786** |
| HTML only (9) | — | 1,645,727 |
| Total | 5,511,091 | 5,497,513 |

The benchmark identifies the HTML chunk by its embedded module source. The host records every installed chunk ID. Health installed none, Flight installed 6 and 8, and the first HTML request added 9. HTML-first starts installed all three. No chunk was installed twice. In a separate workerd check we removed the HTML file, its configuration entry and its import. Health and five consecutive Flight requests still passed. This check only establishes independence of the Flight path.

## HTTP results

December 17, 2026 on a shared Ryzen 7 7800X3D, Linux x64, CPU 3, local workerd 2026-12-16. Both Workers used the same preview 3 compiler, serial in-memory bindings and loopback HTTP. Each pair used fresh processes and the harness rotated build order. Times are medians. Ratios are the median of separate HTML divided by deferred SSR within each trial, with 95% intervals from 5,000 paired bootstrap resamples.

| Wall time | Pairs | Deferred SSR ms | Separate HTML ms | Paired ratio (95% interval) |
| --- | ---: | ---: | ---: | ---: |
| Launch through Flight | 52 | 181.35 | 175.71 | 0.955 (0.922–1.009) |
| Flight after health check | 24 | 114.49 | 108.70 | 0.935 (0.809–1.090) |
| First HTML after direct Flight | 24 | 127.54 | 124.97 | 0.932 (0.851–1.097) |
| Launch through Flight and HTML | 24 | 311.65 | 315.06 | 0.927 (0.836–1.048) |
| Launch through HTML first | 16 | 351.81 | 348.47 | 0.977 (0.896–1.011) |
| Flight only, requests 37–60 | 16 | 3.42 | 4.22 | 1.097 (0.989–1.195) |
| Flight only, requests 161–240 | 12 | 3.54 | 3.14 | 0.966 (0.913–1.028) |

The first row pools identical starts from the mixed and two Flight-only experiments. Launch through Flight took 164.78 vs 155.66 ms of process CPU (paired ratio 0.974, interval 0.937–1.011). Repeated requests use the median within each process. Compare builds within this study because host load varied.

All 8,240 timed HTTP responses passed. The [harness](../../../tests/bench_split_worker.py) checked renders against the deferred SSR JavaScript Worker on Node for status, content type, request count and normalized body. Six additional cases matched on both JavaScript and embedded Wasm including all application headers, a 404, query strings and a second product. The [archive](html-chunk.json.xz) contains the timings, hashes, phase traces and extra checks.

## Host behavior

The [Node probe](../../../tests/fixtures/edge/profile-cold.cjs) also supports reading and compiling a chunk on its first load. It caches the compiled module across instances and installs it separately in each. Across 12 fresh Node 26.15.0 processes per build and mode on CPU 4, median process CPU for module construction through Flight was 10.77 vs 10.65 ms when all modules were supplied up front. With on-demand loading, construction plus chunk file reads took 11.12 vs 7.72 ms. Entry file I/O was outside both timers. Work through Flight including rendering in this latter mode took 109.56 vs 107.56 ms. The chunk read and compilation timers are nested in the request and counted once.

In a separate Liftoff trace, Flight compiled 625 vs 618 functions, producing 2,215,844 vs 2,117,256 native bytes. Node 26.15.0 still emitted background TurboFan events under the earlier `--no-wasm-tier-up` flag. One event interrupted a phase marker. The probe now uses `--liftoff-only` for the trace and isolated eager/lazy controls. Compare those code sizes only within this run. The HTTP and on-demand measurements used normal engine settings.

For a host that can fetch modules on demand, the split saves an HTML read on Flight-only instances. For workerd, the next larger opportunity is reducing the code compiled on first Flight, especially the remaining Worker initializer. This requires compiler work and its benefit is unmeasured.

The [three-way benchmark](worker-e2e.md) compares the original Worker and both prototypes from launch through ten HTTP responses in one run.

## Reproduction

Follow the [deferred SSR setup](defer-ssr.md#reproduction) through the Vite build. Keep that copy as the reference. In the same Bash shell run the following from the Scriptw root.

```sh
out=$(mktemp -d)
cp -a "$bench/dd" "$out/dd"
git -C "$out/dd" apply "$PWD/tests/fixtures/edge/html-chunk.patch"
candidate="$out/dd/examples/vite-react-router-rsc"
(cd "$candidate" && node_modules/.bin/tsc -p tsconfig.json && node_modules/.bin/vite build)
run_html_pair() {
  local name=$1
  shift
  taskset -c 3 python3 -Bu tests/bench_split_worker.py --dd "$bench/dd" \
    --workerd "$w/node_modules/.bin/workerd" --json "$out/$name.json" --html-chunk \
    --candidate-worker "$candidate/dist/vite-react-router-rsc/worker.mjs" "$@"
}
run_html_pair mixed --trials 24 --rounds 1 --warmups 1 --keep-builds "$out/artifacts"
run_html_pair only --trials 16 --routes flight --direct-only --warmups 36 --rounds 24
run_html_pair reverse --trials 16 --routes html flight --direct-only --warmups 1 --rounds 1
run_html_pair sustained --trials 12 --routes flight --direct-only --warmups 160 --rounds 80
taskset -c 4 python3 -Bu tests/bench_cold.py --json "$out/phases.json" --on-demand --trials 12 \
  previous="$out/artifacts/previous/app.wasm" split="$out/artifacts/split/app.wasm"
```
