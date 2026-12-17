# Scriptw

**Scriptw compiles JavaScript to WebAssembly ahead of time.** Compile a worker once and start new instances without parsing JavaScript. Native builds also avoid JIT warmup.

Scriptw is written in [Goose](https://github.com/mewhhaha/goose-to-wasm). It emits Wasm functions for your program without bundling a JavaScript interpreter. Build a standalone WASI Preview 1 command or [embed a module](docs/embedding.md) in your own server. [wtime-aot](https://github.com/mewhhaha/wtime) compiles either form to native code.

## Benchmarks

### Standalone edge apps

On December 16, 2026, Scriptw, V8 in Node 26.15.0 and [Porffor Alpha 28](https://github.com/CanadaHonk/porffor/releases/tag/alpha-28) produced identical output on six edge apps. We measured each on one logical CPU of a busy Linux host. Times are geometric means of per-app medians.

![Runtime from process launch through exit for Scriptw, Porffor and Node](docs/benchmarks/2026-12-16/runtime.svg)

Each process handled one batch of request records and printed the responses. Scriptw and Porffor ran precompiled executables. Node started from source with its disk compile cache disabled. These timings include startup and output. The apps ran without HTTP.

![Fresh compilation from JavaScript to native executables for Scriptw and Porffor](docs/benchmarks/2026-12-16/compile-time.svg)

Each build started with an empty compiler cache. Scriptw used Wasm and wtime-aot. Porffor used C and Clang. Node had no separate build step because V8 compiled during execution.

![Total size of six Scriptw and Porffor executables, including stripped Porffor](docs/benchmarks/2026-12-16/size.svg)

Across six apps, Scriptw used 189 kB less than Porffor as built and 54 kB less than stripped Porffor. Node used 12.7 kB of source plus a shared 152.97 MB binary.

[Per-app measurements and methods](CONTRIBUTING.md#edge-apps-2026-12-16) · [Fresh and warm results for all 76 workloads](docs/benchmarks/2026-12-17/peers.md)

### Warm edge handlers

![Median microseconds per warm batch for Scriptw, Node 26 and Porffor across six edge handlers](docs/benchmarks/2026-12-17/warm.svg)

Scriptw led Porffor on all six handlers and Node on JSON API, query and HTML. Node led on router and middleware. The nested result was inconclusive against Node. Compared with preview 2, router used **8.6% less CPU** per batch and middleware used **8.8% less**. [Profiles, confidence intervals and allocator counts](docs/benchmarks/2026-12-17/arrays.md)

### React Server Components

We ran the same production build of a React Router storefront on a reused Scriptw instance and in Node 26. The Flight route returns the component data for a product page. The HTML route renders the page and embeds the Flight data for hydration.

![Median Flight renders took 1.49 ms in Scriptw and 0.48 ms in Node. HTML took 5.88 ms and 1.82 ms respectively.](docs/benchmarks/2026-12-17/react.svg)

Node was faster on both routes. Each of three trials matched all 176 responses per host. Both hosts used in-memory storage and excluded network time.

Scriptw precompiled the 490 kB worker bundle and DD web APIs into an **11.67 MB** native library in **964 ms**. [Build sizes, p95 latency and reproduction steps](docs/benchmarks/2026-12-17/arrays.md#react-server-components)

In [local workerd over HTTP](docs/benchmarks/2026-12-17/outlined-worker.md), splitting large generated JavaScript functions into smaller Wasm functions cut process CPU by **21.3% over the first ten responses** and **5.3% over 120** compared with the preceding build. The split storefront shrank from 5.33 MB to 5.27 MB. Warm rendering results were inconclusive.

## Embedding Scriptw in a workerd-like server

Scriptw runs the JavaScript handler. Your host routes HTTP requests, supplies Web APIs and manages I/O.

1. **Deploy once.** Run `./build/bin/scriptw precompile --embedded worker.mjs -o worker.so`. Install [Web APIs with `--preload`](docs/embedding.md#adding-web-and-edge-apis) and [typed host functions with `--link`](docs/embedding.md#host-modules). Import `scriptw:utf8` to encode and decode directly in Wasm.
2. **Start a worker.** Load the library as a `Program`. Create an `Instance` for each worker so they share compiled code and keep separate JavaScript heaps. Capture a clean snapshot before handling requests.
3. **Serve requests.** Call an exported handler with `app.call("render", path)`. Reuse the instance to keep state, or restore the snapshot between requests. Run concurrent requests on separate instances.

The [native host](docs/embedding.md#native-host) requires trusted libraries and snapshots. Memory limits cover guest linear memory only. The server must provide CPU deadlines and process isolation. [React Router integration example](tests/test_react.py)

## ECMAScript coverage on Test262

On December 16, 2026, Scriptw `142e3df0e` passed **103,864 of 103,864 executions** across 54,056 files at [Test262 `61dc4de40`](https://github.com/tc39/test262/tree/61dc4de40b466df629a796773055b825e7a9e8fe). The Linux x64 `wtime-aot --baseline` runner used both modes where applicable and recorded zero failures, unsupported executions or timeouts.

The table counts files in the pinned suite. A file can run in both strict and non-strict mode.

| Test262 area | Files | Examples |
| --- | ---: | --- |
| Language | 23,980 | Modules, classes, generators and destructuring |
| Built-ins | 23,964 | Promises, proxies, typed arrays and RegExp |
| Internationalization | 3,421 | Number formatting, collation and Temporal |
| Annex B | 1,087 | Legacy syntax and web compatibility |
| Staging | 1,487 | Proposals and engine regression tests |
| Harness | 117 | Test helpers and assertions |

[Full report](test262/reports/142e3df0e.json) · [Reproduction command](CONTRIBUTING.md#goose-preview-1)

## Limits

| Area | Caveat |
| --- | --- |
| Dynamic source | `eval` and function constructors can use source prepared at compile time. Unmatched strings raise `EvalError`. |
| Modules | [Dynamic imports and optional Wasm chunks](docs/embedding.md#dynamic-imports-and-code-splitting) require build-time candidates. Async cycles have limited coverage. |
| Language and built-ins | Generators, async iteration, explicit resource management, proxies and typed arrays have gaps. RegExp support is incomplete for multi-code-point lookbehind. |
| Intl and Temporal | Dictionary segmentation, locale-specific formatting and some calendar calculations are incomplete. Local time for `Date` uses UTC. |
| Memory and concurrency | Wasm memory can grow but cannot shrink. The Test262 host schedules agents cooperatively. The [native linker](docs/embedding.md#host-modules) supports parallel instances with fixed-size shared buffers on Linux x86-64. |

[Detailed implementation limits](CONTRIBUTING.md#implementation-limits)

## Get started

Run these commands from a full checkout. [The build script](CONTRIBUTING.md#prerequisites--toolchain) uses local tools or downloads verified releases of `goosew` and `wtime-aot`.

```sh
./build.sh
printf 'print("Hello Wasm");\n' > hello.js
./build/bin/scriptw run hello.js
./build/bin/scriptw build wasi hello.js -o hello.wasm
./build/bin/scriptw precompile hello.js -o hello
./hello
```

[Development and testing](CONTRIBUTING.md) · [Embedding guide](docs/embedding.md) · [Compiler contract](AGENTS.md) · [Third-party notices](THIRD-PARTY-NOTICES.md)
