# Calls inside lazy Wasm chunks

**Local calls cut dispatch work and file size. We saw no reliable reduction in first-load latency.** Installing loaded functions directly in closure slots removed more work than local calls alone. The clearest timing benefit was on warm React Server Components requests.

## Where the calls went

The [React Router storefront](split.md) has 2,888 Wasm stubs across two lazy modules. A stub tests a table slot, asks the host to load the module if necessary, then tail-calls the target indirectly. The health check reached none of them. On the first Flight request, 360 distinct stubs ran 5,246 times in total. The host installed the two chunks once each.

![Stub calls per warm request in the original build, with local calls and with both changes](chunk-calls.svg)

| Build | First Flight | Warm Flight | Warm HTML | Stub share of Wasm CPU samples | Total Wasm bytes |
| --- | ---: | ---: | ---: | ---: | ---: |
| Original split, f2b8277bc | 5,246 | 4,825 | 17,112 | 370 / 17,361 (2.13%) | 5,992,033 |
| Local calls, f181ee08b | 4,407 | 4,026 | 13,162 | 305 / 19,120 (1.60%) | 5,969,704 |
| Local calls and direct closure dispatch, 357540627 | 706 | 560 | 5,931 | 31 / 19,271 (0.16%) | 5,974,008 |

The original chunk imported 738 of its own functions through the entry. Those targets accounted for at most 28% of warm Flight crossings and 58% of HTML crossings. Inspecting the compiled Worker with `wasm-objdump -x -d` showed 288 direct calls and 742 tail calls to those stubs. The compiler now resolves all 1,030 sites to local definitions once it knows the function import count. Entry exports fell from 1,368 to 630.

Closure calls still went through the original table. For example, stubs 3297 and 3275 together handled 2,030 calls per warm Flight response even with local calls. The second change installs the generic function bodies at the closures' existing table indices when a chunk loads. This costs 4,304 bytes in element segments. The resulting entry is 2,902,613 bytes. Total Wasm is 18,025 bytes smaller than the original split build and 3.0% larger than the 5,801,969-byte bundle.

Some shared call guards still live in the entry. For example, entry function 3857 tail-called stub 1818 on the path that accounted for 1,172 warm HTML crossings. A disposable build that inlined all shared guards removed every warm crossing but grew the large chunk by 296,202 bytes. We discarded it. Moving shared guards into the callers' chunks could remove more crossings without duplicating guard bodies. That would require tracking which modules use each guard and preserving the fallback for replaced functions. With just 0.16% of samples in the stubs, the potential direct CPU saving is small.

## HTTP results in local workerd

On December 17, 2026 we ran four builds in rotating order on CPU 3 of a shared Linux x64 Ryzen 7 7800X3D. Each of 24 trials started a fresh workerd process per build. We checked all 11,616 HTTP responses in this comparison. Each process served a health check, then 36 warmup pairs and 24 measured pairs of Flight and HTML responses. Every render matched Node 26.15.0 after normalizing elapsed milliseconds. The first Flight request includes both chunk installations. Workerd 2026-12-16 receives the compiled modules up front. These are local loopback times.

| Median wall ms | Original split | Local calls | Both changes | Bundled | Both / original, 95% interval |
| --- | ---: | ---: | ---: | ---: | ---: |
| Process launch through health check | 54.37 | 52.01 | 53.14 | 50.70 | 0.806–1.081 |
| First Flight after health check | 112.99 | 110.04 | 107.83 | 106.63 | 0.741–1.024 |
| Warm Flight | 2.54 | 2.50 | 2.07 | 1.96 | 0.705–1.094 |
| Warm HTML | 8.82 | 8.70 | 7.93 | 8.16 | 0.783–1.005 |

Each warm result uses the median per process, then the median across trials. All four ratio-of-medians intervals include parity. Host load changed during the run, with bundled warm HTML CPU rising from about 7 ms to 14 ms and falling back. As a sensitivity check, we also took the median of ratios **within each trial** so that each comparison uses nearby starts.

| Paired wall ratios, 95% intervals | Local / original | Both / original | Both / local |
| --- | ---: | ---: | ---: |
| First Flight | 0.984 (0.946–1.053) | 0.965 (0.938–1.009) | 0.974 (0.942–1.012) |
| Warm Flight | 0.969 (0.914–1.056) | 0.929 (0.815–0.974) | 0.955 (0.820–0.974) |
| Warm HTML | 0.996 (0.957–1.087) | 0.959 (0.863–1.013) | 0.960 (0.818–0.989) |

An independent 12-trial direct-start run also favored both changes on warm Flight (1.85 to 1.73 ms, ratio interval 0.896–0.973) and HTML (7.40 to 7.19 ms, 0.960–0.994). The HTML gain was less consistent in the four-way run. Bundling still has the lowest warm Flight median. The [archive](chunk-calls.json.xz) includes all five experiments, compiler revisions, output hashes, per-request wall and CPU samples, counter deltas and CPU sample counts. The earlier `cold` and `warm` experiments use the local-only compiler as `split`. The two `slots-*` experiments use both changes. The four-way `combined` run names the local-only compiler `intermediate`. The harness recorded the checkout HEAD before committing the candidates. The archive's `compilers` map identifies the actual builds, verified by matching output hashes across runs.

## Reproduction

Use the [DD checkout, Node version and workerd install](split.md#reproduction) from the storefront study. From this checkout run the following in Bash with an available logical CPU. The harness resamples paired trials 2,000 times for ratios of medians and 5,000 times for the sensitivity check.

```sh
./build.sh --jobs 1
bench=$(mktemp -d)
for rev in f2b8277bc f181ee08b; do
  mkdir "$bench/$rev"
  git archive "$rev" build.sh src scripts | tar -x -C "$bench/$rev"
  (cd "$bench/$rev" && ./build.sh --jobs 1)
done
taskset -c 3 python3 tests/bench_split_worker.py --dd ../dd --workerd "$w/node_modules/.bin/workerd" \
  --previous-split "$bench/f2b8277bc/build/bin/scriptw" --intermediate-split "$bench/f181ee08b/build/bin/scriptw" \
  --health-only --trials 24 --warmups 36 --rounds 24 --json "$bench/combined.json"
```

The counter and sample profiles used separate Node processes running the same embedded Worker. For counters, in disposable source copies insert the following lines after the declaration of `b` in `chunk_stub` in `src/chunks.goose`, then rebuild. Timed runs and CPU sampling use unmodified binaries.

```goose
let counter = wm_add_global_i32(wm, true, 0);
var label: u8[>..] = [];
format(label, "hit_", unit, "_", index);
wm_add_export(wm, label[..], DESC_GLOBAL, counter);
w_global_get(b, counter); w_i32_const(b, 1); w_i32_add(b); w_global_set(b, counter);
```

Set `compiler` to the compiler under test. Run the counter command on the instrumented build and the sampling command on a clean build. The [driver](../../../tests/fixtures/edge/profile-chunks.cjs) issues one health check followed by alternating Flight and HTML renders. Warm counts were identical on all five pairs after the first. For CPU sampling we counted leaf hits in the entry Wasm module at function indices 834–842 and 844–3722, divided by leaf hits across all Wasm modules. This estimates stub self time in Node's V8. It excludes time in callees and cannot attribute workerd startup costs.

```sh
cp tests/fixtures/edge/{lazy,request}.mjs "$bench/"
cp ../dd/examples/vite-react-router-rsc/dist/vite-react-router-rsc/worker.js "$bench/worker.mjs"
"$compiler" build embedded --split --preload tests/fixtures/edge/utf8.mjs \
  --preload tests/fixtures/edge/host.mjs --preload ../dd/src/dd_url.js \
  --preload ../dd/src/dd_web_runtime.js "$bench/lazy.mjs" -o "$bench/app.wasm"
node tests/fixtures/edge/profile-chunks.cjs "$bench/app.wasm"
taskset -c 6 node --cpu-prof --cpu-prof-interval=100 --cpu-prof-dir="$bench" \
  tests/fixtures/edge/profile-chunks.cjs "$bench/app.wasm" 2000
```

The release build passed 345 differential checks, 9 CLI tests and 16 embedding tests. On December 17, 2026 the following pinned Test262 module subset passed 2,529 executions across 1,626 files with 0 failures and 0 unsupported on wtime-aot x64 baseline. This subset checks bundled execution. The split path is covered by the Worker, CLI and portable embedding checks.

```sh
mkdir -p build/opt/stubs
taskset -c 0,1,6,7 python3 -Bu scripts/run_test262.py --paths language/expressions/dynamic-import,language/expressions/import.meta,language/module-code --both-modes --runner wtime-aot --jobs 4 --timeout 60 --json build/opt/stubs/mod262.json
```
