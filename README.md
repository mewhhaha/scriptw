# scriptw

**JavaScript compiled ahead of time to WebAssembly.** No interpreter, no JIT warmup: a precompiled program starts in a few milliseconds.

![Scriptw and Node 26 latency across six edge workloads: process launch, fresh tenant and warm execution](docs/rust-rewrite/assets/local-20261212/edge-latency.svg)

On 2026-12-12, six edge programs launched and finished in **3.47 ms** with precompiled Scriptw and **21.40 ms** with Node 26.15.0 (geometric means). [Against Porffor Alpha 27](#compared-with-other-compilers), standalone Scriptw WASI commands won all 17 single-call launches and all 17 batches in two runs.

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

For a standalone command on Linux x86-64, use this checkout and the [pinned wtime AOT tool](CONTRIBUTING.md#standalone-wasi-launch-comparison). With `wtime-aot` on your path, compile the WASI module once and launch the resulting executable.

```sh
./target/release/scriptw build wasi hello.js -o hello.wasm
app=$(wtime-aot build hello.wasm --backend x64 --jobs 1 --cache target/wtime-cache)
"$app"
```

The standard Scriptw host can run precompiled images directly.

```sh
./target/release/scriptw precompile hello.js -o hello.swep
./target/release/scriptw run hello.swep
```

For a smaller precompiled-only runner binary without the JS compiler or Test262 harness, build `scriptw-run` standalone (so Cargo does not unify `scriptw-cli` compiler features):

```sh
cargo build --locked --release -p scriptw-run --bin scriptw-run
./target/release/scriptw-run hello.swep
```

On Linux x86-64 with glibc, use [`cargo build-runner-static`](CONTRIBUTING.md#static-runner-for-linux-x86-64) for the fastest measured full runner. It supports linked images. If every image runs without the shared runtime, you can instead add `--features standalone-only` to the regular build to omit it. This smaller runner rejects linked images. [How to check an image](docs/rust-rewrite/runtime-requirements.md#standalone-images)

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
- **Emit portable Wasm.** `scriptw build wasm --standalone --compact hello.js -o hello.wasm` omits optional metadata and compacts program tables. [WASI commands](docs/rust-rewrite/runtime-requirements.md#wasi-commands-for-print-only-scripts) use Preview 1. Simple output and bounded clock-dependent calculations can run without GC. General programs can require GC, exceptions and tail calls.
- **Inspect the Wasm.** `SCRIPTW_WASM_DUMP=hello.wasm ./target/release/scriptw build wasm hello.js`.
- **Build an optimized compiler binary.** `scripts/build-dist.sh pgo` ([recipe and limits](CONTRIBUTING.md#dist-compiler-binary), [notices](THIRD-PARTY-NOTICES.md)).

## Compiler performance

On 2026-12-11, Scriptw could compute the final output of all 17 fixed-input benchmarks at compile time. The resulting Wasm programs needed no shared runtime or GC allocations. Compared with Scriptw at `b6e2685c1`, **execution was 98.5× faster** and **program Wasm was 98.2× smaller** by geometric mean. Including fresh Store setup, the speedup was **11.1×**.

With runtime inputs, Scriptw can keep private object fields in locals across branches and loops. On 2026-12-12, a [focused benchmark](docs/rust-rewrite/benchmarks.md#compile-time-layout-inference) used **27.9% fewer instructions** in a private loop and **18.0% fewer** when reading a large object in a loop. Early returns used 1.3% more instructions. The program grew by 889 bytes of Wasm.

In the [DD HTTP benchmark](docs/rust-rewrite/benchmarks.md#dd-worker-http-2026-12-12) on 2026-12-12, the local ABI 134 build used **17.4% less server CPU per text request** and **23.9% less per JSON request** than preview 15. With DD’s updated x86-64 bootstrap compression, the server shrank from 67.33 MB to **60.81 MB**. Compared with DD’s earlier ABI 128 build, the JavaScript thread executed 10.0% more instructions for text and 27.2% fewer for JSON.

## Compared with Node

On 2026-12-12 we compared the local ABI 134 build with [Node 26.15.0](https://nodejs.org/en/blog/release/v26.15.0) on one Ryzen 7 7800X3D CPU with a warm file cache. `scriptw-run` loaded precompiled images. Node ran source with its disk compile cache disabled.

| Six edge workloads, geometric mean | Scriptw | Node | Scriptw wins |
| --- | ---: | ---: | ---: |
| Launch to exit | 3.47 ms | 21.40 ms | 6/6 |
| Fresh tenant with code loaded | 281.66 µs | 591.03 µs | 6/6 |
| Warm call | 56.73 µs | 67.81 µs classic / 70.33 µs CommonJS | 5/6 in both |

Peak RSS ranged from 10.54 to 11.06 MiB for Scriptw and 60.75 to 61.56 MiB for Node. Middleware was the warm loss at 17.10 µs versus 11.36 / 12.16 µs. [Measurements and methods](docs/rust-rewrite/benchmarks.md#native-cold-start-and-edge-2026-12-12)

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

On 2026-12-12 the [full static runner](CONTRIBUTING.md#static-runner-for-linux-x86-64) launched one call with a live input in **1.915 ms** versus **2.000 ms** for [Porffor Alpha 27](https://github.com/CanadaHonk/porffor/releases/tag/alpha-27). It won **10/17** cases and **11/17** on repeat. One large win accounted for most of the first pass’s lead. The default dynamic runner won **1/17** and **2/17**.

Standalone WASI commands won **17/17** single calls and **17/17** batches on both passes. They also launched faster on all five comparable edge apps. Sharing JSON formatting cut their combined size from **7.75 MB to 5.41 MB** with wtime’s size setting. [Binaryen](CONTRIBUTING.md#smaller-standalone-wasi-commands) reduced that to **4.51 MB**, still **2.64×** Porffor’s **1.71 MB**. Times include process startup, output and exit.

![Single-call launches against Porffor Alpha 27 with the dynamic runner, static runner and standalone WASI commands](docs/rust-rewrite/assets/local-20261212/porffor-abi135.svg)

In the earlier comparison with runtime inputs on the same Wasm engine, Scriptw won 12 of 17 execution comparisons with Scriptc 0.5.2 and 9 of 13 with the earlier Porffor 0.61.13. Both peers won more fresh launches. [Native results and sizes](docs/rust-rewrite/benchmarks.md#porffor-alpha-27-2026-12-12) · [Wasm comparisons](docs/rust-rewrite/benchmarks.md#wasm-compilers-2026-12-12) · [Past runs](docs/rust-rewrite/benchmark-archive.md)

## Limits

- **One backend.** Scriptw builds use a pinned Git revision of `wtime-aot-host`. The WASI checks cover specific commands on wtime and Wasmtime 47. Browser support is unverified.
- **No runtime `eval`.** `eval` and `new Function` are unsupported in standalone Wasm ([runtime requirements](docs/rust-rewrite/runtime-requirements.md)).
- **Few Web APIs.** UTF-8 codecs, byte streams, events, abort signals and tasks work as far as the tested React Server Components fixtures need. Fetch, Request, URL and the DOM are unsupported.
- **Size limits.** Very large strings and BigInts, nesting beyond 1,000 levels and recursion beyond 4,096 frames throw `RangeError` or `SyntaxError` ([exact limits](docs/rust-rewrite/runtime-requirements.md#implementation-limits)).
- **Untrusted input.** Compilation has no internal memory limit or deadline, so compile untrusted code under an OS memory cap and timeout. Execution deadlines are exercised on Linux x86-64 only ([contract](docs/rust-rewrite/contracts/execution-deadlines.md)).
- **Runtime ABI 135.** Rebuild bundles and images made under an earlier ABI ([details](docs/rust-rewrite/runtime-requirements.md#runtime-abi)).
- **Opt-in extras.** Pooled GC heaps ([measurements](docs/rust-rewrite/benchmark-archive.md#pooled-gc-heaps-2026-11-19)) and profile-guided compilation ([contract](docs/rust-rewrite/contracts/profile-guided-compilation.md)) are experimental.

[Development and verification](CONTRIBUTING.md) · [Current work](docs/rust-rewrite/current-inventory.md) · [Compiler and runtime contracts](docs/rust-rewrite/contracts/README.md) · [Benchmark details](docs/rust-rewrite/benchmarks.md)
