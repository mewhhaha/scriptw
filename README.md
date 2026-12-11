# scriptw

**JavaScript compiled ahead of time to WebAssembly.** No interpreter, no JIT warmup: a precompiled program starts in a few milliseconds.

![Scriptw and Node 26 latency across six edge workloads: process launch, fresh tenant and warm execution](docs/rust-rewrite/assets/local-20261204-p12/edge-latency.svg)

From process launch, precompiled Scriptw (`scriptw-run`) finished six edge workloads **6.13× faster than Node 26** (geometric mean, 2026-12-04), won **all 6 of 6** loaded fresh-tenant runs (**1.75×** geomean), and beat Node 26 on **5 of 6** classic and **5 of 6** CommonJS workloads in 1-CPU warm execution (**0.832×** / **0.788×** geomean, **48.2 µs** vs 57.9 / 61.2 µs).

## What it is

Scriptw is an experimental compiler, written in Rust, that turns JavaScript into real Wasm code. It aims for two things:

- **Correctness.** It passes the whole pinned Test262 suite apart from four tests we believe are faulty and the tests that need runtime `eval` ([details below](#conformance)).
- **Fast starts.** Compile once, then launch or create a fresh tenant with no parsing or warmup. This suits edge functions, CLIs and short-lived requests.

Scriptw is pre-1.0. Its CLI and Rust API run Wasm on wtime's native AOT host with Wasm GC. [Limits](#limits)

## Get started

You need Rust 1.99 or newer. Build from this checkout or from the [tagged preview source](https://github.com/mewhhaha/scriptw/releases/tag/v0.1.0-preview.15).

```sh
cargo build --locked --release -p scriptw-cli --bin scriptw

printf 'print("Hello Wasm");\n' > hello.js
./target/release/scriptw run hello.js
```

For fast starts, compile ahead of time and run the image:

```sh
./target/release/scriptw precompile hello.js -o hello.swep
./target/release/scriptw run hello.swep
```

For a smaller precompiled-only runner binary without the JS compiler or Test262 harness, build `scriptw-run` standalone (so Cargo does not unify `scriptw-cli` compiler features):

```sh
cargo build --locked --release -p scriptw-run --bin scriptw-run
./target/release/scriptw-run hello.swep
```

A precompiled image runs on the same Scriptw build and CPU features that produced it.
One-shot script execution can omit legacy `caller` and `arguments` bookkeeping when the compiler proves the whole script cannot observe them. Use `--standalone` with `build wasm` or `precompile` to enable this proof for an artifact used solely through its entry point.
For edge deployment, add `--native-only` to `precompile` to omit the portable Wasm copy from the image.
Add `--policy size` to use the shared ECMAScript runtime for generic property access paths and optimize native code for size (`OptLevel::SpeedAndSize`).
With an execution profile, the size policy also moves first-use cache setup for property reads that never ran during training into the shared runtime. [Profile-guided lowering results](docs/rust-rewrite/benchmarks.md#profile-guided-lowering)
Pass `--size-optimizer /path/to/wasm-opt` to shrink the native program and share repeated allocation code. [Typed-value and register allocation results](docs/rust-rewrite/benchmarks.md#typed-values-and-native-register-allocation)
On x86-64, `--native-layout-map` exports function locations for profiling, and `--native-layout` applies a first-use order during precompilation. [Native layout profiles](docs/rust-rewrite/benchmarks.md#native-layout-profiles)
On Linux x86-64, `--native-startup` packs first-use code next to the Store metadata. [Startup layout profiles](docs/rust-rewrite/benchmarks.md#startup-layout-profiles)
On Linux x86-64, `--native-outline` can share repeated native instructions at profiled cold sites. [Native outlining profiles](docs/rust-rewrite/benchmarks.md#native-outlining-profiles)
The optimizer runs during precompilation. [Deployment details](docs/rust-rewrite/contracts/foreign-modules.md#precompiled-execution)

Going further:

- **Embed in Rust.** Reuse prepared host bindings across fresh Stores, or supply your own Linker for sync and async host functions ([embedding guide](docs/rust-rewrite/contracts/foreign-modules.md), [precompiled flow](docs/rust-rewrite/contracts/foreign-modules.md#precompiled-execution)).
- **Deploy a runtime-only worker host.** Compile an ES module with `Engine::compile_embedded_wasm_program`. Use `scriptw-engine` with defaults disabled and features `native-host-only,external-native-image`, then load the Wasm with `EmbeddedRuntime::from_embedded_wasm_program`. Set `SCRIPTW_EXPORT_ASSETS_DIR` at build time to collect the matching `scriptw-runtime.so`, and set `SCRIPTW_RUNTIME_NATIVE_PATH` or call `configure_external_native_path` at runtime. Keep the mapped file immutable and publish replacements by rename.
- **Seed dynamic Function constructors.** Produce templates with `compile_precompiled_dynamic_function_wasm`, prepare them with `EmbeddedRuntime::precompile_dynamic_function_wasm`, and install them on each instance, including after snapshot restore. The constructor can use an exact compact lookup body while the template executes the compiled source.
- **Reuse compiled worker functions.** Keep a deployment's compiled functions through fresh NativeHost Stores. [Deployment guide](docs/rust-rewrite/contracts/foreign-modules.md#reuse-compiled-functions-in-fresh-stores)
- **Prefetch profiled worker pages on Linux.** Attach measured startup and first-request file ranges to a sealed native image. [Prefetch guide](docs/rust-rewrite/contracts/foreign-modules.md#prefetch-a-sealed-native-image)
- **Snapshot an initialized app.** Restore it into a fresh tenant Store with `EmbeddedRuntime::instantiate_from_snapshot`.
- **Emit a compact portable `P.wasm` or self-contained WASI module.** `scriptw build wasm --standalone --compact hello.js -o hello.wasm` omits optional metadata/debug sections and compacts program tables; `scriptw build wasi hello.js -o hello.wasi.wasm` links a single WASI Preview 1 module (`_start` + `memory`) with dead-builtin and GC-type compaction (`--pruning auto|families|full`, `--module` with `"stdin"` `readByte` import, requiring a Wasm GC + exception-handling + tail-call WASI runtime such as Wasmtime 47).
- **Inspect the Wasm.** `SCRIPTW_WASM_DUMP=hello.wasm ./target/release/scriptw build wasm hello.js`.
- **Build an optimized compiler binary.** `scripts/build-dist.sh pgo` ([recipe and limits](CONTRIBUTING.md#dist-compiler-binary), [notices](THIRD-PARTY-NOTICES.md)).

## Compiler performance

On 2026-12-11, Scriptw could compute the final output of all 17 fixed-input benchmarks at compile time. The resulting Wasm programs needed no shared runtime or GC allocations. Compared with Scriptw at `b6e2685c1`, **execution was 98.5× faster** and **program Wasm was 98.2× smaller** by geometric mean. Including fresh Store setup, the speedup was **11.1×**.

With runtime inputs, Scriptw can keep private object fields in locals when the object’s identity is unobservable. Across three separate object benchmarks, including one that returns the object, execution time and Wasm size each fell by **about 6%**. [Measurements and scope](docs/rust-rewrite/benchmarks.md#compiler-performance-2026-12-11)

## Compared with Node

Measured 2026-12-04 (`v0.1.0-preview.12`, Runtime ABI 121, `wtime v0.4.0`) on a Ryzen 7 7800X3D with a warm file cache against Node 26.13.1 (V8 14.6.202.34-node.40). Scriptw ran `--standalone --native-only` precompiled images with `scriptw-run`; Node ran the same JavaScript with its disk compile cache disabled. React SSR and Flight rows retain the 2026-11-29 panel.

| | Scriptw | Node |
| --- | ---: | ---: |
| Empty program, launch to exit | **1.29 ms** (4.6 MiB RSS) | 15.98 ms (48.5 MiB RSS) |
| Six edge workloads, launch to exit | **2.83–3.45 ms** (9.2–11.5 MiB RSS) | 17.31–20.97 ms (48.6–50.6 MiB RSS) |
| Six edge workloads, fresh tenant (geomean) | **383 µs** (6/6 wins) | 670 µs |
| Six edge workloads, warm `run()`, 1 CPU (geomean) | **48.2 µs** (5/6 classic, 5/6 CJS wins) | 57.9 µs classic / 61.2 µs CJS |
| Six edge workloads, warm `run()`, unpinned (geomean)* | **103.4 µs** (4/6 classic, 3/6 CJS wins) | 106.6 µs classic / **103.2 µs** CJS |
| React SSR, launch to first HTML (2026-11-29) | **35.4 ms** | 70.8 ms |
| React SSR, code loaded, fresh tenant to HTML (2026-11-29) | 4.4 ms | **2.6 ms** |
| React Flight request, warmed up median (2026-11-29) | 405 µs | **283 µs** |

Scriptw leads across fresh-process launches (**6.13×** geomean on the six edge apps; **5.30×** with the full `scriptw` CLI), loaded fresh-tenant creation (**1.75×** geomean, **6 of 6** wins), memory footprint (**~4.4–10.5×** lower Peak RSS, down to **4.6 MiB** on empty and **9.2–9.6 MiB** on four of six edge apps), and 1-CPU warm steady-state execution (**0.832×** Node 26 classic, **0.788×** CJS, **5 of 6** wins on both). *An external CPU burst (`loadavg 5.2 → 39.8`) inflated both engines during the unpinned multi-core panel; on an idle multi-core host V8's parallel TurboFan warmup retains a small unpinned lead. [Full results and methods](docs/rust-rewrite/benchmarks.md)

On the November 30 JSON benchmark, Scriptw materialized 128 repeated-key records in **77.5 ns per record**, compared with **88.5 ns** in Node 24.12.0. Node still led on escape-heavy strings and the larger CLDR document. [JSON parsing results](docs/rust-rewrite/benchmarks.md#json-parsing-and-materialization-2026-11-30)

In November 30–December 3 worker embeddings with DD, finite-source lowering deduplication and deployment-owned function reuse brought bundled React 19.3.1 Flight clean deployment from **14.38 s to 2.71 s** and fresh-Store first response from **13.99 s to 7.78 ms** ([React Flight results](docs/rust-rewrite/benchmarks.md#dd-react-flight-deployment-and-first-request)). On the warm `/text` worker with packed HTTP entry, typed method dispatch, and the fast `wtime` host path, DD reached **16.32 µs** p50 (**2.04×** paired p50 against Cloudflare `workerd` at **33.23 µs**), confirmed in an independent 24-pair repeat at **17.16 µs** vs **34.51 µs** (**2.01×**, 95% CI **1.98×–2.03×**; [DD warm-text results](docs/rust-rewrite/benchmarks.md#dd-warm-text-worker-2026-11-30)).

## Conformance

Scriptw passes **102,561 of 102,994** pinned Test262 executions. The rest fall into two groups:

- **4 tests we believe are faulty.** Each disagrees with the specification or with upstream data and is tracked upstream. They stay counted as failures ([reasons and upstream links](docs/rust-rewrite/test262-current.md#remaining-failures)).
- **429 tests that need `eval` or `new Function`.** Standalone Wasm ships no parser or interpreter, so compiling source at run time is out of scope by design ([scope policy](docs/rust-rewrite/runtime-requirements.md#out-of-scope-tests)).

Nothing else fails and nothing is unimplemented.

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

## Current Status
<!-- scriptw-status:start -->
Published Test262 (`wasm-aot`, `2026-11-29`): `102990/102994` passed; `4` failed.
Native-host conformance includes cases unsupported by standalone Wasm; it does not establish current HEAD coverage.
Pinned revisions: `ecma262=5345883164f463e87f8b40aca4956157ecba8783` `test262=6a4268a9354a545d41c3b62efebc478ed8c521f4`
Compiler build fingerprint: `2abffb5596dcd119067a2005e8e590b84d7d4e7a876cde6e2a6dbaf34b092413`; executing image SHA-256: `200c49561643b134b9f973019590e6b682ce4d8ad36bc998780313b97f116a35`
Published status artifacts: `test262/snapshots/local-bac35c4b8-reuse-20261128-aggregate-13327628081868727304.json` and `test262/snapshots/local-bac35c4b8-reuse-20261128-aggregate-13327628081868727304.txt`
[Full test details](docs/rust-rewrite/test262-current.md) · [Refresh workflow](CONTRIBUTING.md#test262).
<!-- scriptw-status:end -->

The full run covers compiler `bac35c4b8`. Later changes ran the affected Rust suites and CI checks, not a new full run ([current work](docs/rust-rewrite/current-inventory.md)).

## Compared with other compilers

**Porffor** (0.61.13) and Scriptw both compiled to Wasm for this comparison. On the same wtime AOT engine, Porffor had lower fresh-process latency on **10 of 13** kernels with matching output. Scriptw led on **9 of 13** with code loaded and a fresh tenant, and **10 of 13** on execution alone. Scriptw matched Node on all 17 kernels and six edge workloads. None of Porffor's six edge outputs qualified for timing.

![Scriptw and Porffor Wasm on wtime AOT across process launch, fresh tenant and execution](docs/rust-rewrite/assets/local-20261129/wasm-kernels.svg)

**Scriptc** (compiled to Wasm, same Wasmtime host) was last measured on 2026-11-17 against an older Scriptw. Scriptw was faster on 15 of 17 kernels, taking about 0.47× Scriptc's time. On the five edge workloads Scriptc completed, Scriptw took 0.9–2.6× its time.

[Porffor Wasm results](docs/rust-rewrite/benchmarks.md#wasm-comparison) · [Scriptc results](docs/rust-rewrite/benchmark-archive.md#runtime-comparison) · [Past benchmark runs](docs/rust-rewrite/benchmark-archive.md)

## Limits

- **One backend.** Scriptw builds use a pinned Git revision of `wtime-aot-host`. Browsers, bare WASI and other Wasm engines are unverified.
- **No runtime `eval`.** `eval` and `new Function` are unsupported in standalone Wasm ([runtime requirements](docs/rust-rewrite/runtime-requirements.md)).
- **Few Web APIs.** UTF-8 codecs, byte streams, events, abort signals and tasks work as far as the tested React Server Components fixtures need. Fetch, Request, URL and the DOM are unsupported.
- **Size limits.** Very large strings and BigInts, nesting beyond 1,000 levels and recursion beyond 4,096 frames throw `RangeError` or `SyntaxError` ([exact limits](docs/rust-rewrite/runtime-requirements.md#implementation-limits)).
- **Untrusted input.** Compilation has no internal memory limit or deadline, so compile untrusted code under an OS memory cap and timeout. Execution deadlines are exercised on Linux x86-64 only ([contract](docs/rust-rewrite/contracts/execution-deadlines.md)).
- **Runtime ABI 133.** Rebuild bundles and images made under an earlier ABI ([details](docs/rust-rewrite/runtime-requirements.md#runtime-abi)).
- **Opt-in extras.** Pooled GC heaps ([measurements](docs/rust-rewrite/benchmark-archive.md#pooled-gc-heaps-2026-11-19)) and profile-guided compilation ([contract](docs/rust-rewrite/contracts/profile-guided-compilation.md)) are experimental.

[Development and verification](CONTRIBUTING.md) · [Current work](docs/rust-rewrite/current-inventory.md) · [Compiler and runtime contracts](docs/rust-rewrite/contracts/README.md) · [Benchmark details](docs/rust-rewrite/benchmarks.md)
