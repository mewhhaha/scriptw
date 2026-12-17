# Split loading in workerd

The [follow-up benchmark](chunk-calls.md) measures the newer compiler with local calls and direct closure dispatch.

**Original split implementation.** Splitting halved its entry size, but the first Flight response after a health check took 11.06 ms longer. The local host received all three WebAssembly modules up front. Loading on demand deferred instantiation of the route code.

![Median time to serve the first Flight response after a health check](split.svg)

## Request times

On December 17, 2026 we ran DD's production Vite React Router Worker in Cloudflare workerd 2026-12-16 (V8 16.0.141.12) over loopback HTTP. The table shows median wall milliseconds per response. The last column gives the split / bundled ratio on Scriptw [27dc4cc43](https://github.com/mewhhaha/scriptw/commit/27dc4cc4311bdf87164e18a9bb2bdaf4c116df8c) with a 95% paired bootstrap interval. A ratio above 1 means splitting took longer.

| Request | Preview 2 | Main bundled | Main split | Ratio (95% interval) |
| --- | ---: | ---: | ---: | ---: |
| Launch through health check | 87.20 | 85.88 | 91.90 | 1.07 (0.90–1.25) |
| First Flight after health check | 174.02 | 168.95 | 180.01 | 1.07 (1.02–1.17) |
| Launch directly into Flight | 252.45 | 247.23 | 283.72 | 1.15 (0.99–1.21) |
| Warm Flight | 5.01 | 5.41 | 5.48 | 1.01 (0.77–1.46) |
| Warm HTML | 21.46 | 21.08 | 20.63 | 0.98 (0.84–1.32) |

The two launch intervals include parity. After a health check, the first Flight request also used more workerd process CPU, 172.27 vs 157.17 ms. The early HTML gap led us to extend the run. In the first experiment, timing just six pairs after three warmup pairs gave 36.95 vs 30.17 ms for HTML on direct starts. In the longer runs shown above, neither warm wall-time difference was conclusive. Warm Flight still consumed more CPU when split, 3.88 vs 3.36 ms (ratio 1.155, interval 1.074–1.190). HTML used 14.30 vs 13.84 ms (1.033, interval 0.983–1.097).

Across 144 processes the harness checked 54 health responses and 6,264 storefront responses. Every storefront response matched Node 26.15.0 on status, content type, request count and body after normalizing the loader's elapsed milliseconds.

## What loads

The [entry](../../../tests/fixtures/edge/lazy.mjs) handles health checks and calls `import("./request.mjs")` for the storefront. Each build uses the same dynamic import. The existing [request adapter](../../../tests/fixtures/edge/request.mjs) passes each path to the unmodified Worker with in-memory bindings. The [HTTP host](../../../tests/fixtures/edge/workerd.mjs) forwards the status, content type, request count and body. As in [Cloudflare's Wasm model](https://developers.cloudflare.com/workers/runtime-apis/webassembly/), the host imports precompiled Wasm modules. The split loader installed zero chunks on health checks and two on the first render. The count stayed at two through every subsequent request.

| Uncompressed Wasm | Entry bytes | Chunk bytes | Total bytes |
| --- | ---: | ---: | ---: |
| Preview 2 | 5,834,428 | 0 | 5,834,428 |
| Main bundled | 5,801,969 | 0 | 5,801,969 |
| Main split | 2,909,230 | 5,884 + 3,076,919 | 5,992,033 |

The entry shrank 49.9% and total Wasm grew 3.3%. The two chunks contain 2,888 functions. Their entry stubs check table slots even after loading, and the entry exports 1,368 items vs 10 when bundled. These are possible sources of overhead. The benchmark measures their combined effect with loading and V8 compilation.

For this app, leaving the renderer bundled avoids the measured first-use penalty with no engineering work, at the cost of a larger entry. A next compiler experiment would keep same-chunk calls local and measure the remaining cost of crossing the table. This requires changing call relocation and checking recursion and live bindings. A larger host change would defer compiling unused modules. That could help health-only starts, but it moves work onto the first render and needs a host that can supply compiled modules on demand. Neither potential gain has been measured.

## Published source verification

GitHub published [preview 2](https://github.com/mewhhaha/scriptw/releases/tag/v0.2.0-preview.2) as source at `1238f96f6676a2a218ba57d2a5a98d9e6079c61b`. This release predates `--split`. We downloaded the GitHub tarball, checked its tracked files against the tag and built the release compiler. Its 340 differential checks and 15 embedding tests passed. A second build using the downloaded, checksum-verified goosew v2026.6-2 and wtime-aot v0.14.0 produced identical compiler Wasm (SHA-256 `5e7587c0f00f3428d9de14fa907ab33c94c92c999d8da10756b60dfa694509ca`) and identical storefront Wasm when given the same source paths.

Use Node 24.19.0 for the release differential suite, matching the CI major version. An additional run on Node 26.14.0 reported 339 passes and one oracle error. In `sloppy_caller_and_arguments_lifetime`, Node lacked the own `caller` property descriptor the fixture reads and threw before producing a reference result. The Worker comparison uses a different Node reference program.

## Reproduction

Use Linux x64. Start with Node 24.19.0 for verification and switch to 26.15.0 for the benchmark. Build [DD at e211adcd6](https://github.com/mewhhaha/dd/tree/e211adcd6cc96781ac50a3e5d03aaf938c4733b6) with pnpm 12.8.1. The [raw samples](split.json.xz) include input hashes and Wasm sizes for both runs. Absolute source paths can change the emitted bytes.

```sh
./build.sh --jobs 1
w=$(mktemp -d)
npm install --prefix "$w" workerd@1.20261216.1
mkdir "$w/published"
gh api repos/mewhhaha/scriptw/tarball/v0.2.0-preview.2 > "$w/source.tar.gz"
tar xzf "$w/source.tar.gz" -C "$w/published" --strip-components=1
git --work-tree="$w/published" diff --exit-code v0.2.0-preview.2 --
(cd "$w/published" && ./build.sh --check && ./build.sh --jobs 1 &&
  python3 tests/test_embedding.py && python3 tests/run_tests.py)
# With Node 26.15.0
(cd ../dd && pnpm install --frozen-lockfile --ignore-scripts --filter dd-vite-react-router-rsc-example... &&
  pnpm --filter dd-vite-react-router-rsc-example build)
taskset -c 3 python3 tests/bench_split_worker.py --dd ../dd --workerd "$w/node_modules/.bin/workerd" \
  --published "$w/published/build/bin/scriptw" --json "$w/launch.json"
taskset -c 3 python3 tests/bench_split_worker.py --dd ../dd --workerd "$w/node_modules/.bin/workerd" \
  --published "$w/published/build/bin/scriptw" --json "$w/sustained.json" \
  --direct-only --trials 12 --warmups 36 --rounds 24
```

The [harness](../../../tests/bench_split_worker.py) ran the client and workerd on CPU 3 of a shared Ryzen 7 7800X3D. Each trial rotates build order, reversing it every other trial. The launch study used 18 trials per start path, each with a fresh process and an inherited listening socket. Timing begins before spawning workerd and ends after reading the complete first response. Subsequent requests reuse the connection. The sustained study took the median of 24 Flight/HTML pairs per process after 36 warmup pairs, then the median across 12 trials. The intervals resample paired trials 2,000 times. Samples store wall and workerd process CPU nanoseconds for each request in order, including warmups. Local startup includes loading the config and V8 compilation. Cloudflare network and production isolate startup times are outside this measurement.
