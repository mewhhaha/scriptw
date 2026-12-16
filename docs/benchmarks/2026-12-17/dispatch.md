# String and URI dispatch

A 21-process repeat of the query benchmark on CPU 3 measured **118.2 µs per Scriptw batch**, 152.6 for Node and 129.6 for Porffor. Scriptw's median ratio to Node had a paired 95% bootstrap interval of 0.747–0.840. Against Porffor the interval was 0.847–0.964. This repeat cleared the [two-peer threshold](peers.md). The first run's interval against Porffor included a tie.

[Raw samples](dispatch.json.xz) include the intermediate and final builds and separate React results. The [first-field study](first.md) identified string builtin dispatch as the largest query sample group. Dispatch now recognizes the actual builtins after proxy and realm handling. It forwards ASCII string slices with numeric bounds, single-string indexOf on ASCII receivers and decodeURIComponent on string inputs directly to the existing helpers. Replaced builtins, other types and observable conversions retain the ordinary path. The decoder still validates escapes and throws URIError.

## Controlled experiments

The first comparison added ASCII slice and indexOf (`dispatch`) to the first-field optimization (`first`). The second added URI dispatch (`uri`). On CPU 6 the median child CPU per query batch fell from 167.95 to 143.42 µs for the first change and 143.50 to 116.22 µs for the second. Both measurements rotated two binaries for 13 processes after two discards, including process startup and output divided by 1,050 batches.

The table covers all six controls relative to e91268c39 (`audit`). It uses the [same varying workloads and output checks](peers.md), nine rotated processes after two discards, 50 warmup batches and 5,000 measured batches per process. Values are median µs per batch on a shared Ryzen 7 7800X3D, Linux x64 CPU 6, wtime-aot v0.14.0, Node 26.15.0, Porffor alpha 28 with Clang 23.1.5. JSON API and HTML had higher wall medians in this run. The separate 13-process child CPU comparison on CPU 7 did not resolve a regression for either row. Router and middleware still trail Node.

| Handler | Before | After | Node | Porffor |
| --- | ---: | ---: | ---: | ---: |
| JSON API | 101.4 | 116.6 | 151.6 | 114.8 |
| Router | 77.4 | 70.4 | 41.2 | 58.2 |
| Query | 183.0 | 134.6 | 198.0 | 157.6 |
| Middleware | 29.8 | 31.0 | 15.4 | 32.4 |
| HTML | 130.6 | 150.2 | 512.4 | 450.6 |
| Nested result | 87.8 | 81.2 | 89.4 | 135.4 |

On the separate embedded DD worker, three trials each matched 176 normalized responses per host. Median Flight latency was 2.785 ms versus Node's 0.788 ms. HTML took 13.111 ms versus 3.377 ms. These include the worker and host boundary. Porffor lacks a comparable integration.

```sh
taskset -c 7 python3 tests/bench_react.py --dd build/rsc/dd --warmups 24 --rounds 64 --repeat 3 --json build/rsc.json
```

The differential suite passed 335 fixtures. On December 17, 2026 a separate pinned x64 wtime-aot subset ran 141 files with 282 passed, 0 failed and 0 unsupported executions. The following command ran in the isolated URI build.

```sh
python3 -Bu scripts/run_test262.py --paths built-ins/decodeURIComponent,built-ins/String/prototype/slice,built-ins/String/prototype/indexOf --both-modes --runner wtime-aot --jobs 1 --timeout 60 --json build/uri262.json
```
