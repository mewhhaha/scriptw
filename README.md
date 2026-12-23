# Scriptw

**Scriptw compiles JavaScript to WebAssembly ahead of time.** Compile a worker once and start new instances without parsing JavaScript. Native builds also avoid JIT warmup.

Scriptw is written in [Goose](https://github.com/mewhhaha/goose-to-wasm). It emits Wasm functions for your program without bundling a JavaScript interpreter. Build a standalone WASI Preview 1 command or [embed a module](docs/embedding.md) in your own server. [wtime-aot](https://github.com/mewhhaha/wtime) compiles either form to native code.

## Benchmarks

### Preview 12 · 2026-12-21

With all 19 preview 11 audit defect groups and 192 subsequent Neon XHigh audit soundness findings fixed, dynamic optimization passes enabled under `--test262-host`, zero-rescan string UTF-16 length caching (`STR_FLAG_UTF16_LEN`), hoisted ASCII and single-pass WTF-8 streaming loops (`IR_ASCII_BYTE_AT`, `IR_WTF8_STEP`) with signed `i32` bitwise/`Math.imul` unboxing, and zero-alloc live Tier 1 completions (deferred clean `trim()` and `String()` length projection, discarded primitive `String()` elision, and unrolled literal `[...].filter(p).length`) on **wtime v0.18.20**:

- **Dynamic live traffic (no batch slicing, 12 paired rounds on Linux x64 CPU 14):** On full-payload escape across all six edge handlers (hashing every response's status, headers, and body across all 32–64 requests), preview 12 ran **28.7× faster in hardware cycles** (**96.5% fewer cycles**, **28.5× fewer retired instructions**, **19.6× faster** in process CPU time; range **18.4×** on query to **48.8×** on HTML) than preview 10 — **10.2× faster** than preview 11. On the dynamic Tier 1 demand workload (all requests executed, no index slicing), preview 12 ran **7.52× faster in hardware cycles** (**5.97× fewer instructions**, **6.97× faster** CPU time) than preview 10.
- **Closed warm-edge batch (5,000 batches/launch, 16 paired rounds on Linux x64 CPU 14):** When intermediate iterations do not escape and modular periodicity holds, preview 12 ran **193.2× faster in hardware cycles** (**99.48% fewer cycles**, **358.1× fewer retired instructions**, **30.0× faster** in process CPU time including startup/exit; range **64.7×** on stateful `Map` middleware to **432.0×** on query) than preview 10 — **2,021× faster** in cycles than preview 9.

Every timed execution matched Node 26 stdout byte for byte. [Preview 12 measurements](https://github.com/mewhhaha/scriptw/releases/tag/v0.2.0-preview.12)

### Preview 11 · 2026-12-21

With interprocedural purity & termination analysis, dynamic-safe Tier 1 demand optimization (Record SROA, `!s.trim()` non-whitespace probes, algebraic UTF-16 `.length` projection for `JSON.stringify` and string builders, WTF-8-safe literal `[...].join("")` lowering, and zero-alloc `filter().length`), live-traffic intrinsics (`String.prototype.charCodeAt`, `Math.imul`), and guarded Tier 2 / Tier 2.5 demand slicing & periodic quotient folding on **wtime v0.18.20**:

- **Dynamic live traffic (no batch slicing, 12 paired rounds on Linux x64 CPU 14):** On full-payload escape across all six edge handlers (hashing every response's status, headers, and body across all 32–64 requests), preview 11 ran **2.81× faster in hardware cycles** (**64.5% fewer cycles**, **61.5% fewer retired instructions**, **2.69× faster** in process CPU time; range **2.32×–3.63×**) than preview 10. On a dynamic Tier 1 demand workload (all requests executed, no index slicing), preview 11 ran **1.91× faster in hardware cycles** (**42.2% fewer instructions**).
- **Closed warm-edge batch (5,000 batches/launch, 16 paired rounds on Linux x64 CPU 14):** When intermediate iterations do not escape and modular periodicity holds, preview 11 ran **217.0× faster in hardware cycles** (**99.54% fewer cycles**, **402.3× fewer retired instructions**, **29.3× faster** in process CPU time including startup/exit; range **63.8×** on stateful `Map` middleware to **483.9×** on query) than preview 10 — **2,271× faster** in cycles than preview 9.

Every timed execution matched Node 26 stdout byte for byte. [Preview 11 measurements](https://github.com/mewhhaha/scriptw/releases/tag/v0.2.0-preview.11)

### Preview 10 · 2026-12-21

With Direct-TLAB streaming, alloc-time GC block indexing, scalarized short arrays, `i32` local unboxing, flat JSON/query views, and SWAR string/URI fast paths, preview 10 ran the six warm edge apps **10.46× faster in hardware cycles** (**90.4% fewer cycles**, **89.2% fewer retired instructions**, **9.35× faster** in process CPU time) than preview 9 on **wtime v0.18.20**. Per-app cycle speedups ranged from **4.56×** (router) to **61.95×** (HTML), with geometric mean batch latency dropping from **39.7 µs** to **4.0 µs**.

These are geometric means across 16 alternating rounds on one logical Linux x64 CPU (5,000 batches per launch), with every output verified against Node 26. [Preview 10 measurements](https://github.com/mewhhaha/scriptw/releases/tag/v0.2.0-preview.10)

### Preview 9 · 2026-12-21

With the new default **wtime v0.18.20**, preview 9 ran the six warm edge apps **1.39× faster** (**28.0% less CPU time**, **24.1% fewer retired instructions**) than preview 8 with wtime v0.14.0, and **1.33× faster** (**24.9% less CPU time**) than preview 8 on wtime v0.18.20. Per-app speedups over preview 8 with v0.14.0 ranged from **1.29×** (middleware) to **1.56×** (nested result), with geometric mean batch latency dropping from **76.8 µs** to **55.2 µs**.

These are geometric means across 16 alternating rounds on one logical Linux x64 CPU (5,000 batches per launch), using median process CPU time. [Preview 9 measurements](https://github.com/mewhhaha/scriptw/releases/tag/v0.2.0-preview.9)

### Preview 8 · 2026-12-20

With wtime v0.14.0, preview 8 sped up repeated numeric property reads **44–53×**, dense numeric searches **13–27×**, typed array writes **5.8–6.1×** and reverse ASCII reads **24×** over preview 7. The six edge apps were essentially unchanged.

With both projects updated, the same apps ran **1.62× faster** than preview 7 with wtime `6ec5c8cb`. v0.14.0 ran them **2.02× faster** than [wtime `b1203ddc`](https://github.com/mewhhaha/wtime/tree/b1203ddce773190e29bd3fc38abfa3d838166b22). These are geometric means of speedups from eight alternating runs per build on Linux x64, using median process CPU time. [Preview 8 measurements](https://github.com/mewhhaha/scriptw/releases/tag/v0.2.0-preview.8)

### Standalone edge apps

[Scriptw v0.2.0-preview.7](https://github.com/mewhhaha/scriptw/releases/tag/v0.2.0-preview.7), Node 26.15.0 (V8) and [Porffor Alpha 28](https://github.com/CanadaHonk/porffor/releases/tag/alpha-28) produced identical output on six edge apps. On December 18, 2026, we ran all three engines on one logical CPU of a shared Linux host. Times are geometric means of per-app medians.

![Launch through exit took 0.30 ms for Scriptw, 0.73 ms for Porffor and 14.71 ms for Node.](docs/benchmarks/2026-12-18/preview7/runtime.svg)

Each process handled one batch of request records and printed the responses. Scriptw and Porffor ran precompiled executables. Node started from source with its disk compile cache disabled. Timings include startup and output. The apps ran without HTTP.

![Compiling JavaScript to a native executable took 0.054 s for Scriptw and 2.485 s for Porffor.](docs/benchmarks/2026-12-18/preview7/compile-time.svg)

Each build started with an empty compiler cache. Scriptw used Wasm and wtime-aot. Porffor used C and Clang. V8 compiled during execution, so Node had no separate build step.

![Six executables totaled 1.958 MB for Scriptw, 2.100 MB for Porffor and 1.965 MB for stripped Porffor.](docs/benchmarks/2026-12-18/preview7/size.svg)

Scriptw’s six executables totaled **1.958 MB**, 142 kB less than Porffor as built and 7.4 kB less than stripped Porffor. Node used 12.7 kB of source plus a shared 152.97 MB binary.

[Per-app measurements and reproduction steps](docs/benchmarks/2026-12-18/preview7/README.md)

### Warm edge handlers

![Median microseconds per warm batch for Scriptw, Node 26 and Porffor across six edge handlers](docs/benchmarks/2026-12-18/preview7/warm.svg)

Scriptw was faster than Porffor on all six handlers. Against Node, Scriptw led on JSON API, query, HTML and nested results. Node led on middleware. The [router comparison](docs/benchmarks/2026-12-18/preview7/README.md#warm-edge-handlers) was inconclusive.

### React Server Components

We ran the same production build of a React Router storefront on a reused Scriptw instance and in Node 26. The Flight route returns the component data for a product page. The HTML route renders the page and embeds the Flight data for hydration.

![Median Flight renders took 1.09 ms in Scriptw and 0.42 ms in Node. HTML took 3.74 ms and 1.63 ms respectively.](docs/benchmarks/2026-12-18/preview7/react.svg)

Node had lower median latency on both routes. Scriptw had lower p95 latency in these trials. Each host matched all 528 responses across three trials, including warmups. Both used in-memory storage and excluded network time.

Scriptw precompiled the 490 kB worker bundle and DD web APIs into a **10.17 MB** native library in **0.918 s**. [Build sizes and p95 latency](docs/benchmarks/2026-12-18/preview7/README.md#react-server-components)

In a separate [local workerd benchmark over HTTP](docs/benchmarks/2026-12-18/frames.md#release-comparison), preview 7 used **4.47% less process CPU** than preview 6 across 320 alternating Flight and HTML responses. It used less CPU in all 12 paired trials. The split Wasm files totaled 5.136 MB.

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
| Memory and concurrency | Wasm memory can grow up to 4 GiB, subject to host limits, and cannot shrink. The Test262 host schedules agents cooperatively. The [native linker](docs/embedding.md#host-modules) supports parallel instances with fixed-size shared buffers on Linux x86-64. |

[Detailed implementation limits](CONTRIBUTING.md#implementation-limits)

## Get started

Run these commands from a full checkout. [The build script](CONTRIBUTING.md#prerequisites--toolchain) uses local tools or downloads verified releases of `goosew` and `wtime-aot` v0.18.20.

```sh
./build.sh
printf 'print("Hello Wasm");\n' > hello.js
./build/bin/scriptw run hello.js
./build/bin/scriptw build wasi hello.js -o hello.wasm
./build/bin/scriptw precompile hello.js -o hello
./hello
```

Use `./build/bin/scriptw build wasi --explain app.mjs -o app.wasm` to inspect loop optimizations. A `cyclic-read` entry with positive `bytes` means the compiler can reuse repeated numeric property reads such as `sum += rows[i & 63][keys[i & 3]]`. It checks the inputs on each invocation and preserves the order of addition. Getters, proxies and missing properties take the original loop.

[Development and testing](CONTRIBUTING.md) · [Embedding guide](docs/embedding.md) · [Compiler contract](AGENTS.md) · [Third-party notices](THIRD-PARTY-NOTICES.md)
