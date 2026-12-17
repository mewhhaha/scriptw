# Warm edge handlers

Scriptw led Porffor on all six handlers. It led Node on JSON API, query and HTML. Node led on routing and middleware. The nested response was inconclusive against Node. [Issue #73](https://github.com/mewhhaha/scriptw/issues/73) remains open.

## Repeated requests

Each cell gives median µs per complete batch. Smaller is faster. The last three columns give paired 95% bootstrap intervals for the Scriptw time divided by the comparator time. A lead requires an upper bound below 0.98. All checksums and final responses matched.

| Workload | Before | Scriptw | Node | Porffor | vs before | vs Node | vs Porffor |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| JSON API | 37.8 | 37.2 | 46.4 | 45.6 | 0.979–0.989 | 0.788–0.819 | 0.802–0.820 |
| Router | 21.6 | 19.0 | 12.4 | 22.4 | 0.870–0.880 | 1.462–1.532 | 0.839–0.856 |
| Query | 71.4 | 72.6 | 95.0 | 84.2 | 0.837–1.161 | 0.691–0.890 | 0.717–0.946 |
| Middleware | 20.2 | 17.0 | 10.6 | 24.0 | 0.750–0.9798 | 1.436–1.837 | 0.640–0.808 |
| HTML | 101.6 | 119.8 | 335.2 | 308.0 | 0.838–1.503 | 0.267–0.445 | 0.297–0.457 |
| Nested result | 52.6 | 53.2 | 55.8 | 82.8 | 0.908–1.035 | 0.892–1.039 | 0.626–0.667 |

[Raw samples, output hashes, allocation profiles and React trials](warm.json.xz) compare 8b4eb6bba with 1e5a82a57. The warm run started on d58bea181 with the JSON change in the working tree. Its compiler SHA-256 starts with `6e85b48f227d`, the same as the React run. The latter records an uncommitted benchmark driver change. The [peer methodology](peers.md) describes the output checks and bootstrap.

On December 17, 2026, we rotated all four processes on CPU 3 of a shared Linux x64 Ryzen 7 7800X3D for 13 rounds after two discards. Each process warmed up for 50 batches and timed 5,000 more with varying request order. These fixtures exclude HTTP. We used optimized wtime-aot v0.14.0, Node 26.15.0 with disk cache disabled and Porffor alpha 28 with Clang 23.1.5, `-j1 -O3`.

Router improved 12% and middleware 16% against the previous build. The larger HTML median prompted a separate check. An initial 21-pair CPU run on core 6 also showed variable query and HTML times. To reduce drift we alternated ABBA and BAAB on CPU 4 over 64 blocks, with two processes per build per block and 450 batches per process including warmup. We averaged child CPU time within each build and block, including startup and output. Median µs per batch went from 103.43 to 104.87 for query and 132.00 to 133.02 for HTML. Both intervals include parity, at 0.976–1.055 and 0.997–1.019 respectively.

## Where the allocations went

See the [router and middleware CPU profiles](handler-profile.md) for native cycle samples and experiments isolating request setup, path processing and Map operations.

We counted direct allocator requests in portable Wasm on Node 26.15.0, subtracting an eight-batch control from 1,008 measured batches. Bytes are requested payload per batch. Collections cover the 1,000-batch difference. Instrumentation ran separately from the native timers.

| Workload | Calls before → after | Bytes before → after | Collections before → after |
| --- | ---: | ---: | ---: |
| JSON API | 669 → 613 | 48,809 → 46,829 | 26 → 24 |
| Router | 658 → 482 | 38,667 → 30,945 | 21 → 17 |
| Query | 981 → 965 | 49,866 → 49,483 | 28 → 28 |
| Middleware | 404 → 344 | 28,035 → 24,157 | 15 → 13 |
| HTML | 1,900 → 1,900 | 112,056 → 112,056 | 59 → 59 |
| Nested result | 805 → 805 | 71,650 → 71,650 | 37 → 37 |

- Router called `endsWith("/")` 64 times. Comparing the bytes directly removed 128 UTF-16 buffers at site `174.0` and 7,072 requested bytes. The fast path checks the actual builtin, realm, primitive strings, one argument and an ASCII needle. Explicit positions and non-ASCII needles still use the UTF-16 path.
- Reusing the empty string removed 40 router allocations at `str_alloc.0` and eight each on JSON API and query.
- Small literal records with one or two primitive fields can reuse a previous JSON string after checking prototype hooks, shape and all values. The 32 slots cost 768 bytes in modules with checked serialization. Collection clears them before recycling addresses. Buffer allocations fell from 64 to 4 on middleware (`278.0`), 64 to 16 on JSON API (`282.0`), 56 to 48 on router (`280.0`) and 64 to 56 on query (`285.0`), rounded per batch.

The focused 21-process CPU rotation on CPU 3 measured middleware at 14.94 µs after the string changes and 13.33 µs with the final cache. An earlier cache indexed only by shape repeatedly evicted alternating error values. Mixing in the first field lets those results coexist. Specializing callback targets changed router and middleware by less than 1%. A separate single-argument push experiment had no clear middleware win. Neither shipped.

Middleware still requests 19,017 bytes per batch at literal constructors. Across callbacks, reuse requires proving which requests can escape while preserving observable object identity. Earlier experiments with [prebuilt requests](handlers.json.xz) suggest that eliminating request construction alone would still leave a gap. See also the [first-field](first.md) and [dispatch](dispatch.md) experiments.

## Reproduction and verification

Set `BEFORE` to the built `build/bin/scriptw` at 8b4eb6bba and `NODE` and `PORF` to the pinned executables. Use a release build in the current checkout.

```sh
taskset -c 3 python3 -Bu tests/bench_peers.py --node "$NODE" --porf "$PORF" --baseline-cli "$BEFORE" --filter '^warm-edge-' --rounds 13 --batches 5000 --out build/handlers.json
python3 -B tests/profile_allocations.py --node "$NODE" --batches 1008 --cli "$BEFORE" --out build/before.json
python3 -B tests/profile_allocations.py --node "$NODE" --batches 1008 --cli build/bin/scriptw --out build/after.json
```

The final differential suite passed 338 fixtures. All 15 embedding tests and seven loop collection tests passed. Disabling weak result clearing in a diagnostic build caused the pressure test to report a changed response.

On December 17, 2026 the following separate pinned x64 wtime-aot subsets ran in both modes. The string change passed 412 executions across 206 files with 0 failed and 0 unsupported. The JSON change passed 134 executions across 67 files with 0 failed and 0 unsupported. These are targeted subsets.

```sh
python3 -Bu scripts/run_test262.py --paths built-ins/String/prototype/startsWith,built-ins/String/prototype/endsWith,built-ins/String/prototype/slice,built-ins/String/prototype/split --both-modes --runner wtime-aot --jobs 1 --timeout 60 --json build/opt/peers/edges262.json
python3 -Bu scripts/run_test262.py --paths built-ins/JSON/stringify --both-modes --runner wtime-aot --jobs 1 --timeout 60 --json build/opt/peers/hashed262.json
```

## React Server Components

The [production DD and React setup](../../../CONTRIBUTING.md#react-server-components-2026-12-16) used CPU 6 on the same host. Three alternating trials checked 176 responses per host per trial. Each trial discarded 24 warmup pairs and measured 64 Flight and HTML pairs. Node 26.15.0 and Scriptw returned equivalent normalized responses. A Porffor integration remains unavailable.

| Route | Scriptw median / p95 ms | Node median / p95 ms |
| --- | ---: | ---: |
| Flight | 1.507 / 2.904 | 0.446 / 1.845 |
| HTML | 6.303 / 11.950 | 1.837 / 4.727 |

The median of three builds was 165.511 ms for 5,812,115 Wasm bytes and 986.699 ms for the 11,674,264-byte native library including Wasm compilation. Use Node 26.15.0 on PATH.

```sh
taskset -c 6 python3 -Bu tests/bench_react.py --dd build/rsc/dd --warmups 24 --rounds 64 --repeat 3 --json build/opt/peers/hashed-react.json
```
