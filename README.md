# scriptw

Scriptw is an experimental JavaScript-to-WebAssembly compiler written in Rust.
The goal is ECMAScript correctness with competitive compilation and execution.
Programs and builtins compile to real Wasm; WebAssembly is the sole output target.

## Try it

Download the [tagged preview source](https://github.com/mewhhaha/scriptw/releases/tag/v0.1.0-preview.1) or build from this checkout. The native runtime uses the pinned `wtime-aot-host` backend and requires Rust 1.99 or newer.

```sh
cargo build --locked --release -p scriptw-cli --bin scriptw
printf 'print("Hello Wasm");\n' > hello.js
./target/release/scriptw run hello.js
SCRIPTW_WASM_DUMP=hello.wasm ./target/release/scriptw build wasm hello.js
```

Rust applications can [embed Scriptw](docs/rust-rewrite/contracts/foreign-modules.md)
in their own Engine, Store and Linker with synchronous and async host
functions (two `CompilationJobs` by default). Embedders can inspect borrowed
UTF-16 and batch host-supplied JavaScript arguments. For production servers or direct
precompiled CLI execution, precompile once with `scriptw precompile app.mjs -o app.swep`
and run `scriptw run app.swep` or load the native image without a compiler on the
same Scriptw build and CPU features
([flow](docs/rust-rewrite/contracts/foreign-modules.md#precompiled-execution)).
Servers can restore a captured, initialized Portable application directly into a fresh tenant Store with `EmbeddedRuntime::instantiate_from_snapshot`.
Optional fat-LTO + jemalloc + PGO builds are available via `scripts/build-dist.sh pgo`
([recipe and limits](CONTRIBUTING.md#dist-compiler-binary), [notices](THIRD-PARTY-NOTICES.md));
CI releases and Test262 publication use `--release`.
Synchronous host functions can return live ArrayBuffer and SharedArrayBuffer views of native Wasm memory on Linux.

## Benchmarks

Compare engines within one cohort only. Full numbers, methods and limits live in
[benchmark details](docs/rust-rewrite/benchmarks.md).

### Native cold start and edge (2026-11-29)

Across six edge programs, precompiled Scriptw was **1.64× faster than the previous Scriptw build** and **4.67× faster than Node 24** from process launch on a Ryzen 7 7800X3D with a warm filesystem. With both programs loaded, Scriptw won **5/6** including fresh Store or V8 context creation and **1/6** on execution alone. In a second panel of 17 kernels, Porffor native matched the reference output on seven. Scriptw led on 1 of those seven. [Methods, React results and Porffor coverage](docs/rust-rewrite/benchmarks.md#native-cold-start-and-edge-2026-11-29)

![Cold and loaded-program latency for six edge workloads](docs/rust-rewrite/assets/local-20261129/edge-latency.svg)

### Cold start & edge workloads (2026-11-28, Runtime ABI 99)

Local `--release` build (`2abffb5596dc`, `bac35c4b8`, `SCRWEP05`) vs **Node 24.19.0** (`V8 13.6.233.17-node.51`)
on AMD Ryzen 7 7800X3D (CPUs 6–7, 4 GiB cap, exact stdout verified;
[full tables](docs/rust-rewrite/benchmarks.md#2026-11-28-local-benchmarks-runtime-abi-99-scrwep05-warm-rsc-process-density-edge-react-ssr-focused-situations-and-wtime)).

![CLI cold start: Scriptw vs Node 24.19.0](docs/rust-rewrite/assets/local-20261126/cli-cold-start.svg)

![Edge workloads: Scriptw vs V8 (80w)](docs/rust-rewrite/assets/local-20261126/edge-kernels.svg)

### Runtime kernels vs V8 (2026-11-28, Runtime ABI 99)

![Runtime kernels: Scriptw speedup over Node 24 / V8 (80w)](docs/rust-rewrite/assets/local-20261126/runtime-kernels-v8.svg)

### Scriptw vs Porffor 0.61.13 (2026-11-28, Runtime ABI 99)

![Scriptw vs Porffor 0.61.13 runtime kernels](docs/rust-rewrite/assets/local-20261126/porffor-comparison.svg)

![JS to Wasm compilation: Scriptw vs Porffor 0.61.13](docs/rust-rewrite/assets/local-20261126/porffor-compile.svg)

### Wasm runtimes: Wasmtime 47 vs `../wtime` (2026-11-28, Runtime ABI 99)

Benchmark-only peer comparison against `../wtime` (`wtime-runtime v0.1.17`, `Decoded` and `Register` interpreters)
via standalone `scripts/wasm_peer_wtime/`. This November 28 cohort used Wasmtime 47 for Scriptw.

![Wasm runtimes: Wasmtime 47 vs wtime](docs/rust-rewrite/assets/local-20261126/wtime-runtimes.svg)

![Scriptw Portable vs Porffor on wtime Register](docs/rust-rewrite/assets/local-20261126/wtime-scriptw-vs-porffor.svg)

### Process density (2026-11-28, Runtime ABI 99)

![Process density: memory per added process](docs/rust-rewrite/assets/local-20261126/process-density.svg)

[2026-11-28 ABI 99 density table](docs/rust-rewrite/benchmarks.md#process-density-abi-99-scrwep05-n--1-8-32) ·
[earlier 2026-11-25 method and limits](docs/rust-rewrite/benchmarks.md#process-density) ·
[earlier data](docs/rust-rewrite/process-density-current.json).

### React Server Components (2026-11-28, Runtime ABI 99)

![React 19.3.1 Server Components: Scriptw ABI 99 vs Node 24 / V8](docs/rust-rewrite/assets/local-20261126/rsc-runtime.svg)

[Full 2026-11-28 ABI 99 RSC table](docs/rust-rewrite/benchmarks.md#react-1931-server-components-abi-99-warm-retained-and-scrwep05-precompiled) ·
[earlier 2026-11-17 cloud RSC panel](docs/rust-rewrite/benchmarks.md#react-server-components) ·
[cloud data](docs/rust-rewrite/rsc-current.json).

<details>
<summary>Earlier cloud comparison panels (2026-11-17, Xeon 4-vCPU)</summary>

<!-- runtime-comparison:start -->
**Runtime kernels · 2026-11-17**, compiler `697c47c22eb0`; Node **24.22.1**, V8 **13.6.233.17-node.58**.
Scriptw is faster than Scriptc in **15/17 workloads** in both blocks; block execution geometric means are **0.465–0.471× Scriptc**.
Scriptw is faster than V8 in **7/17 workloads** in both blocks; block execution geometric means are **0.778–0.787× V8**.
Wasm is compiled before timing; Scriptw entry includes Realm bootstrap. V8 creates a fresh context before timing; entry checks outputs.
See [measurement details and charts](docs/rust-rewrite/benchmarks.md#runtime-comparison), [data and identities](docs/rust-rewrite/execution-current.json), and [workflow](CONTRIBUTING.md#benchmark-charts).
<!-- runtime-comparison:end -->

<!-- application-benchmarks:start -->
**Edge kernels · 2026-11-17**, compiler `697c47c22eb0`, Intel(R) Xeon(R) Processor @ 2.30GHz (4 vCPUs), two pinned CPUs for every actor, inherited 13.4 GiB cloud memory cap:
Scriptw takes **0.9–2.6× Scriptc time** across 5 completed comparisons.
These use plain request/response records; networking and Web APIs are outside the workload.
[Application charts and failed attempts](docs/rust-rewrite/benchmarks.md#application-workloads) ·
[Data](docs/rust-rewrite/applications-current.json).
<!-- application-benchmarks:end -->

Compilation vs Scriptc ([data](docs/rust-rewrite/compilation-current.json)),
focused performance situations ([details](docs/rust-rewrite/benchmarks.md#focused-performance-situations) · [data](docs/rust-rewrite/situations-current.json)),
and the earlier 2026-11-25 Porffor panel ([details](docs/rust-rewrite/benchmarks.md#2026-11-25-comparison-with-porffor) · [data](docs/rust-rewrite/wasm-peer-current.json))
are archived in [benchmark details](docs/rust-rewrite/benchmarks.md).

</details>

## Current Status
<!-- scriptw-status:start -->
Published Test262 (`wasm-aot`, `2026-11-29`): `102990/102994` passed; `4` failed.
Native-host conformance includes cases unsupported by standalone Wasm; it does not establish current HEAD coverage.
Pinned revisions: `ecma262=5345883164f463e87f8b40aca4956157ecba8783` `test262=6a4268a9354a545d41c3b62efebc478ed8c521f4`
Compiler build fingerprint: `2abffb5596dcd119067a2005e8e590b84d7d4e7a876cde6e2a6dbaf34b092413`; executing image SHA-256: `200c49561643b134b9f973019590e6b682ce4d8ad36bc998780313b97f116a35`
Published status artifacts: `test262/snapshots/local-bac35c4b8-reuse-20261128-aggregate-13327628081868727304.json` and `test262/snapshots/local-bac35c4b8-reuse-20261128-aggregate-13327628081868727304.txt`
[Full test details](docs/rust-rewrite/test262-current.md) · [Refresh workflow](CONTRIBUTING.md#test262).
<!-- scriptw-status:end -->

<!-- scriptw-test-graph:start -->
![Test262: 102,561 passing in scope, 4 failing, 0 not implemented, 429 out of standalone Wasm scope](docs/rust-rewrite/assets/test262-status.svg)

**Published full run, 2026-11-29:** 102,994 mode-specific
executions at pin `6a4268a93`, compiler `bac35c4b8`.
The **429 out-of-scope executions** passed through the native host;
standalone Wasm excludes their dynamic source compilation. All four categories
retain the full denominator, including every failure.
[Scope inventory](docs/rust-rewrite/test262-chart-full-20261022.json) · [Published result](test262/snapshots/published-status-wasm-aot-39ffd14a736f24012b3dfd55b78a01b3a3282b13127cc33f06b82579d7159c54.json) ·
[Scope policy](docs/rust-rewrite/runtime-requirements.md#out-of-scope-tests).
<!-- scriptw-test-graph:end -->

The published full Test262 run covers ancestor `bac35c4b8` (Runtime ABI 99 on
vendored Wasmtime 47) across all 748 matrix nodes and 102,994 executions; the
subsequent merge onto `wtime-aot-host` (`d8083e4c9`) ran affected Rust suites
and CI checks ([current work](docs/rust-rewrite/current-inventory.md)).

## Caveats

- **Experimental backend:** Requires Wasm GC, typed function references, exception
  handling, tail calls, multi-memory and threads via vendored Wasmtime 47. Browser,
  bare WASI and other Wasm engines are unverified.
- **Incomplete conformance:** Remaining failures stay counted. Published full-suite
  numbers belong to their recorded compiler; targeted subtrees do not replace a
  full Test262 publication.
- **Dynamic source compilation:** Standalone Wasm has no parser or general runtime
  `eval`/`new Function`; prepared-source and native-host limits are documented in
  [runtime requirements](docs/rust-rewrite/runtime-requirements.md).
- **Bounded Web APIs:** UTF-8 codecs, byte streams with default readers, events,
  abort signals and tasks support the tested RSC fixtures; Fetch/Request/URL, DOM
  and full WHATWG APIs are unsupported.
- **Deadlines:** Execution timeouts revoke access to the Store's GC heap and
  private linear memory via Unix signals (exercised on Linux x86-64;
  [contract](docs/rust-rewrite/contracts/execution-deadlines.md)).
- **Pooled stores & PGO (opt-in):** Precompiled embedders can reuse kept-resident
  GC heaps via `PooledStores::engine`
  ([measurements](docs/rust-rewrite/benchmarks.md#pooled-gc-heaps-2026-11-19)).
  Profile-guided compilation is experimental and off by default
  ([contract](docs/rust-rewrite/contracts/profile-guided-compilation.md)).
- **Implementation & compile limits:** Strings/BigInts (> `2^27 - 6 * 2^20`
  units/bits), nesting (> 1,000 levels; 8 less in modules), recursion (> 4,096
  frames), and > 65,535 parameters throw `RangeError`/`SyntaxError`. Compilation
  itself has no internal memory limit or deadline — compile untrusted input under
  an OS memory cap and timeout
  ([limits](docs/rust-rewrite/runtime-requirements.md#implementation-limits)).
- **Runtime ABI 100:** Rebuild Portable bundles and native images built under an
  earlier ABI ([details](docs/rust-rewrite/runtime-requirements.md#runtime-abi)).

[Development and verification](CONTRIBUTING.md) ·
[Current work](docs/rust-rewrite/current-inventory.md) ·
[Compiler/runtime contracts](docs/rust-rewrite/contracts/README.md) ·
[Benchmark details](docs/rust-rewrite/benchmarks.md).
