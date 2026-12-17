# Cold loading the React Router Worker

**Preview 3 cut split Wasm size by 7.8% and CPU through the first Flight response by 3.3%.** Wall times varied too much to establish a cold latency improvement. In a separate V8 probe, installing the two lazy modules consumed under 1 ms of CPU. Compiling functions on first use cost much more.

![Median startup through Flight and subsequent HTML response in local workerd](cold.svg)

## HTTP measurements

On December 17, 2026 we compared the split build at `0a0aa5045` with split and bundled builds of the preview 3 compiler at `8864d8a52`. The same production React Router storefront ran on local Cloudflare workerd 2026-12-16 on CPU 3 of a heavily shared Ryzen 7 7800X3D Linux host. The baseline already includes [local calls and direct closure dispatch](chunk-calls.md). Compare builds within this run. The earlier studies used different host loads.

| Median ms | Before, split | Preview 3 split | Preview 3 bundled | Split after / before, 95% interval |
| --- | ---: | ---: | ---: | ---: |
| Launch through Flight, CPU | 243.11 | 235.01 | 233.56 | 0.947–0.986 |
| Launch through Flight, wall | 335.79 | 325.29 | 322.54 | 0.877–1.041 |
| First HTML after Flight, CPU | 145.81 | 128.34 | 123.07 | 0.861–0.912 |
| First HTML after Flight, wall | 170.81 | 177.68 | 158.01 | 0.889–1.132 |
| Launch through health check, CPU | 67.05 | 63.54 | 62.85 | 0.928–0.983 |
| Launch through health check, wall | 143.70 | 145.42 | 137.88 | 0.859–1.111 |
| First Flight after health check, CPU | 173.43 | 171.51 | 167.27 | 0.964–1.056 |
| First Flight after health check, wall | 191.49 | 182.69 | 183.05 | 0.893–1.066 |

The split entry shrank from 2,902,613 to 2,851,834 bytes. Total uncompressed Wasm fell from 5,974,008 to 5,510,196 bytes, still 3.2% larger than the 5,338,245-byte bundle. The host received every module up front. The health check installed zero chunks and the first render installed two.

The final cold comparison checked 648 responses over 144 fresh processes. Each render matched the Node reference for status, content type, request count and body after normalizing loader time. On direct starts the second HTML response took 120.87 vs 106.59 ms wall (ratio interval 1.005–1.206), while its CPU interval included parity. This second request is still in warmup. A follow-up across 12 fresh starts per build checked 4,320 responses and measured 24 pairs after 36 warmup pairs per process. The HTML slowdown did not persist conclusively. Median warm HTML wall time was 33.47 vs 37.25 ms (0.728–1.183), with CPU of 14.40 vs 15.04 ms (0.922–1.004).

## Cold loading

The [first Flight function map](flight-functions.md) traces the most expensive Liftoff compilations to their JavaScript sources and compares the original trace with 25 fresh processes.

The [phase probe](../../../tests/bench_cold.py) uses Node 26.15.0 to time WebAssembly operations that workerd normally handles internally. Each sample starts a fresh process. We read all files before timing, construct each module synchronously, instantiate the entry and run its initializer. A health check precedes the first Flight and HTML responses. A second fresh instance uses the same compiled modules. Reuse includes any code V8 compiled while serving the first instance. These timings exclude file I/O, Node startup and HTTP.

| Median process CPU ms, default V8 settings | Before split optimizations | Preview 3 split | Preview 3 bundled |
| --- | ---: | ---: | ---: |
| Construct all Wasm modules | 18.38 | 16.42 | 14.36 |
| Instantiate entry | 1.81 | 1.79 | 0.81 |
| Initialize entry | 12.80 | 13.06 | 13.00 |
| First Flight, including chunk installation | 186.74 | 188.26 | 177.59 |
| Install both chunks within Flight | 0.83 | 0.86 | n/a |
| First Flight on another instance of the same modules | 27.36 | 28.12 | 24.35 |

Construction includes decoding and validation. V8 compiles functions on demand with its default settings. A separate Liftoff trace with `--no-wasm-tier-up` counted 676 first-use compilations during Flight and another 606 during HTML for both split builds. In the first HTML render, the Wasm bodies V8 had to compile fell from 678,360 to 511,822 bytes. The resulting baseline machine code fell from 2,517,984 to 2,419,744 bytes. On Flight, the machine code fell only 1.0%, from 2,905,648 to 2,876,104 bytes.

We passed `--no-wasm-tier-up` to both compilation controls. A [later trace](html-chunk.md#host-behavior) showed that this flag can still allow background optimization on Node 26. The current probe uses `--liftoff-only` for these controls. For preview 3 split, eager compilation reduced Flight CPU from 188.78 to 48.39 ms, but module construction rose from 16.72 to 257.73 ms. Total CPU through Flight increased from 220.13 to 310.15 ms. These are medians of per-run totals, with chunk installation counted once. We kept lazy compilation. The difference between the two controls gives a better indication of the cost of compiling on first use than the reuse comparison, which also includes warmed runtime state.

## Compiler experiments

The [archive](cold.json.xz) includes each experiment, input and Wasm hashes, per-process wall and CPU nanoseconds and trace records. The tested revisions are recorded at the top level. Individual runs captured the checkout HEAD while experimental changes were uncommitted.

* In one HTML function, 7,798 stores accounted for much of the 143,563-byte body. Loop checkpoints repeatedly stored each local's low word for GC. A shared helper now writes groups of eight, leaving the receiver, remainder and optional generator frame in the same root positions. No collection happens during these writes.
* Strict comparisons with a string, boolean, null or undefined literal on the right can skip the numeric path. Strings still use content equality. The compiler retains IEEE 754 handling for number comparisons.
* In the first workerd run, groups of 32 alone removed 332,338 bytes of Wasm. Literal comparisons saved another 109,634 bytes. Across a separate group-size probe, eight roots per call produced less Liftoff machine code than four or 32. The probe also included shared closure helpers, so its timings cannot isolate the release build.
* Sharing closure initialization reduced file size further but cost 3.2% more median paired CPU on direct Flight starts in the 16-trial comparison (95% interval 1.005–1.053). We dropped those helpers. This result is specific to that experiment.

For a host serving repeated requests, reusing compiled modules avoids repeating module construction. Reusing an initialized instance also preserves its JavaScript state, so it only fits a workload that permits sharing that state. A longer-term compiler experiment would identify live roots at each loop to avoid generating stores for dead values. That requires liveness analysis across exceptions and suspension, with a higher risk of collecting live objects. Its benefit is unmeasured.

## Reproduction

Use the [DD checkout and workerd installation](split.md#reproduction), Linux x64 and Node 26.15.0. Set `w` to the directory containing the workerd npm install. The [HTTP harness](../../../tests/bench_split_worker.py) retains the exact application files for the phase probe.

```sh
./build.sh --jobs 1
bench=$(mktemp -d)
mkdir "$bench/before"
git archive 0a0aa5045 build.sh src scripts | tar -x -C "$bench/before"
(cd "$bench/before" && ./build.sh --jobs 1)
taskset -c 3 python3 -Bu tests/bench_split_worker.py --dd ../dd \
  --workerd "$w/node_modules/.bin/workerd" --previous-split "$bench/before/build/bin/scriptw" \
  --keep-builds "$bench/artifacts" --trials 24 --rounds 1 --warmups 1 --json "$bench/http.json"
taskset -c 4 python3 -Bu tests/bench_cold.py --json "$bench/phases.json" \
  previous="$bench/artifacts/previous/app.wasm" split="$bench/artifacts/split/app.wasm" \
  bundled="$bench/artifacts/bundled/app.wasm"
```

For the sustained check, omit `--keep-builds`, use a fresh JSON output path and replace the trial options with `--direct-only --trials 12 --warmups 36 --rounds 24`.

The HTTP runner rotates the order of three builds and reverses it on alternate trials. Each trial starts a fresh workerd process per build per scenario using an inherited loopback socket. It measures from before process launch through the full first response and then uses the same connection. The first HTML request always follows Flight. Both scenarios include a second pair of responses for correctness. The intervals use 2,000 paired bootstrap resamples of the ratio of medians. Each phase probe used 12 trials, with separate Node processes for default settings, lazy and eager compilation. Trace rows contain the function index, compiler time in microseconds, body bytes and machine-code bytes. Timed runs disable tracing.
