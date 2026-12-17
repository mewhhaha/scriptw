# Deferring SSR on Flight requests

**The first Flight response arrived 10.3% sooner in paired local workerd trials.** The first HTML response after Flight took 21.6% longer. The combined time through both responses showed no clear improvement.

The [prototype patch](../../../tests/fixtures/edge/defer-ssr.patch) changes the DD React Router example. When the URL pathname ends in `.rsc`, it calls React Router's `fetchServer` directly. The default entry already returns this response unchanged, but first imports the HTML renderer. All other paths still use the default entry. DD retains its request context, response handling and session headers. This uses the named export in the example's pinned React Router 8.5.3. It relies on that version's routing and initialization behavior.

## What moved

The [function map](flight-functions.md) identified the legacy and edge React DOM initializers and `routeRSCServerRequest`. In two Node 26.15.0 Liftoff traces per build, all three moved from first Flight to first HTML. Both builds still installed the same two Wasm chunks on Flight. Total Wasm grew by 895 bytes to 5,511,091 bytes. The optimization defers initialization and first-use compilation within the Worker.

| First-use compilation | Original functions | Deferred functions | Original native bytes | Deferred native bytes |
| --- | ---: | ---: | ---: | ---: |
| Flight | 676 | 625 | 2,876,104 | 2,323,912 |
| HTML after Flight | 606 | 659 | 2,419,744 | 2,975,276 |

The [separate HTML chunk prototype](html-chunk.md) builds on this patch and defers installing the renderer too.

## HTTP measurements

On December 17, 2026 both Workers ran with the preview 3 split compiler on local workerd 2026-12-16, CPU 3 of a shared Linux x64 Ryzen 7 7800X3D. Each trial alternated the order of two fresh processes. Timings include loopback HTTP. Launch starts before process creation. The first two columns of times are medians across processes. The ratio is the median of deferred/original **within each trial** with a 95% bootstrap interval over 5,000 resamples. These estimates can differ from dividing the displayed medians.

| Wall time | Pairs | Original ms | Deferred ms | Paired ratio (95% interval) |
| --- | ---: | ---: | ---: | ---: |
| Launch through Flight | 52 | 153.05 | 138.67 | 0.897 (0.863–0.933) |
| First Flight after health check | 24 | 123.12 | 91.74 | 0.831 (0.781–0.853) |
| First HTML after direct Flight | 24 | 83.79 | 104.03 | 1.216 (1.120–1.267) |
| Launch through Flight and HTML | 24 | 245.21 | 256.45 | 1.034 (0.964–1.112) |
| Launch through HTML first | 16 | 214.78 | 217.81 | 1.004 (0.978–1.061) |
| Flight only, requests 37–60 | 16 | 3.41 | 2.57 | 0.757 (0.722–0.796) |
| Flight only, requests 161–240 | 12 | 1.77 | 1.87 | 1.034 (0.947–1.088) |

The first row pools identical direct launches from the mixed and two Flight-only runs. Process CPU through Flight fell from 144.69 to 131.10 ms (paired ratio 0.901, interval 0.860–0.915). The initial 24 mixed trials alone had a wall ratio of 0.946 (0.863–1.027). For repeated requests we took each process's median in the indicated window. The early warmup gain faded in the longer run.

The [samples](defer-ssr.json.xz) include both builds' hashes, per-request wall and CPU nanoseconds, one trace per build and extra response checks. All 8,240 HTTP responses passed the harness checks. Renders matched the unmodified Node reference for status, content type, request counter and body after normalizing loader time. An additional six-request sequence compared all application response headers and normalized bodies across original and patched JavaScript and embedded Wasm. It covered a missing product (404), a second product, query strings including an HTML request with `.rsc` only in the query, and switching between Flight and HTML. The host uses serial in-memory bindings. Concurrent traffic, form submissions and production isolates remain unmeasured.

The [three-way benchmark](worker-e2e.md) compares the original Worker and both prototypes from launch through ten HTTP responses in one run.

## Reproduction

Use the [DD checkout and workerd setup](split.md#reproduction) with the original Worker already built. The following Bash commands keep the patched example in a temporary copy. Set `w` to the directory containing the workerd install. In the [harness](../../../tests/bench_split_worker.py), `previous` is the original Worker and `split` is the patched Worker. Both use the same compiler.

```sh
bench=$(mktemp -d)
cp -a ../dd "$bench/dd"
git -C "$bench/dd" apply "$PWD/tests/fixtures/edge/defer-ssr.patch"
example="$bench/dd/examples/vite-react-router-rsc"
(cd "$example" && node_modules/.bin/tsc -p tsconfig.json && node_modules/.bin/vite build)
run_worker_pair() {
  local name=$1
  shift
  taskset -c 3 python3 -Bu tests/bench_split_worker.py --dd ../dd \
    --workerd "$w/node_modules/.bin/workerd" --json "$bench/$name.json" \
    --candidate-worker "$example/dist/vite-react-router-rsc/worker.js" "$@"
}
run_worker_pair mixed --trials 24 --rounds 1 --warmups 1 --keep-builds "$bench/artifacts"
run_worker_pair only --trials 16 --routes flight --direct-only --warmups 36 --rounds 24
run_worker_pair reverse --trials 16 --routes html flight --direct-only --warmups 1 --rounds 1
run_worker_pair sustained --trials 12 --routes flight --direct-only --warmups 160 --rounds 80
for build in previous split; do
  TRACE_PHASE=1 taskset -c 4 node --no-wasm-tier-up --trace-wasm-compilation-times \
    tests/fixtures/edge/profile-cold.cjs "$bench/artifacts/$build/app.wasm" > "$bench/$build.trace"
done
```
