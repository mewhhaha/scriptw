# scriptw

**JavaScript compiled ahead of time to WebAssembly.** No interpreter, no JIT warmup: a precompiled program starts in a few milliseconds.

![Scriptw and Node 26 latency across six edge workloads: process launch, fresh tenant and warm execution](docs/rust-rewrite/assets/local-20261213/edge-latency.svg)

On 2026-12-13, standalone WASI commands on wtime v0.15.0 [beat Porffor Alpha 27](#compared-with-other-compilers) on all 17 live calls, 17 batches and five comparable edge launches by combined medians. The five executables totaled **1.581 MB** against Porffor’s **1.708 MB** as built and **1.606 MB** stripped.

## What it is

Scriptw is an experimental compiler, written in Rust, that turns JavaScript into real Wasm code. It aims for two things:

- **Correctness.** We measure the full pinned Test262 suite and track [every failure](docs/rust-rewrite/test262-current.md#remaining-failures).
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

On supported Linux x86-64 systems the release build selects [static PIE linking](CONTRIBUTING.md#static-runner-for-linux-x86-64) automatically. Set `SCRIPTW_RUN_DYNAMIC=1` when building to retain dynamic linking. Both builds support linked images. If every image runs without the shared runtime, you can instead add `--features standalone-only` to the regular build to omit it. This smaller runner rejects linked images. [How to check an image](docs/rust-rewrite/runtime-requirements.md#standalone-images)

A precompiled image runs on the same Scriptw build and CPU features that produced it.
One-shot script execution can omit legacy `caller` and `arguments` bookkeeping when the compiler proves the whole script cannot observe them. Use `--standalone` with `build wasm` or `precompile` to enable this proof for an artifact used solely through its entry point.
For edge deployment, add `--native-only` to `precompile` to omit the portable Wasm copy from the image.
When every builtin name occurs literally in the source, [static pruning](docs/rust-rewrite/runtime-requirements.md#standalone-programs-with-static-builtin-names) can reduce startup time at the cost of a larger image. Use `precompile --standalone --pruning static` or `build wasi --pruning static` only after checking that assumption.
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

In the [December 13 comparison](docs/rust-rewrite/benchmarks.md#compiler-performance-2026-12-13) against `b6e2685c1`, Scriptw precomputed all 17 fixed outputs. Execution was **115.4× faster**, or **26.4×** including fresh Store setup. The geometric mean program size fell from 19,962 to **189 bytes** of Wasm. On three changing-input programs, execution took 0.9% longer under heavy load and Wasm was 5.6% smaller.

Compared with the ABI 134 build before [object layout inference](docs/rust-rewrite/benchmarks.md#object-layout-on-wtime-v0150-2026-12-13), the current build used **28.1% fewer instructions** in a private loop and **18.1% fewer** when reading a large object in a loop. Early returns used 1.2% more instructions. The program grew by 911 bytes of Wasm.

In the [December 13 DD HTTP rerun](docs/rust-rewrite/benchmarks.md#dd-worker-http-2026-12-13), ABI 135 used **11.6% less server CPU per text request** and **18.8% less per JSON request** than preview 15. Against ABI 134, CPU fell 1.05% for text and 0.78% for JSON, within run-to-run variation. The server measured **60.76 MB**, compared with 60.81 MB on ABI 134 and 67.33 MB on preview 15.

## Compared with Node

On 2026-12-13 we compared Scriptw on wtime v0.15.0 with [Node 26.15.0](https://nodejs.org/en/blog/release/v26.15.0) on one Ryzen 7 7800X3D CPU with a warm file cache. `scriptw-run` loaded precompiled images. Node ran source with its disk compile cache disabled.

| Six edge workloads, geometric mean | Scriptw | Node | Scriptw wins |
| --- | ---: | ---: | ---: |
| Launch to exit | 3.15 ms | 26.23 ms | 6/6 |
| Fresh tenant with code loaded | 332.91 µs | 688.43 µs | 6/6 |
| Warm call | 65.13 µs | 81.47 µs classic / 79.82 µs CommonJS | 5/6 in both |

Peak RSS ranged from 9.71 to 10.24 MiB for Scriptw and 51.88 to 52.48 MiB for Node. Middleware was the warm loss at 18.20 µs versus 15.69 / 16.13 µs. [Measurements and methods](docs/rust-rewrite/benchmarks.md#native-cold-start-and-edge-2026-12-13)

## Conformance

The full run recorded four known disagreements, four worker exits, two timeouts and one compiler limit. The worker-exit cases passed in fresh processes. They remain failures in the [original results](docs/rust-rewrite/test262-current.md#remaining-failures).

The chart separates dynamic source compilation from standalone Wasm because standalone programs ship without a JavaScript parser. The native-host total below includes those cases.

<!-- scriptw-test-graph:start -->
![Test262: 102,554 passing in scope, 11 failing, 0 not implemented, 429 out of standalone Wasm scope](docs/rust-rewrite/assets/test262-status.svg)

**Published full run, 2026-12-13:** 102,994 mode-specific
executions at pin `6a4268a93`, compiler `999ae6f23`.
The **429 out-of-scope executions** passed through the native host;
standalone Wasm excludes their dynamic source compilation. All four categories
retain the full denominator, including every failure.
[Scope inventory](docs/rust-rewrite/test262-chart-full-20261022.json) · [Published result](test262/snapshots/published-status-wasm-aot-ff745d0defff76116c29ab6de0b62a1a75eda9ec57bbd8aee4a1aacfd076156e.json) ·
[Scope policy](docs/rust-rewrite/runtime-requirements.md#out-of-scope-tests).
<!-- scriptw-test-graph:end -->

## Current Status
<!-- scriptw-status:start -->
Published Test262 (`wasm-aot`, `2026-12-13`): `102983/102994` passed; `11` failed.
Native-host conformance includes cases unsupported by standalone Wasm; it does not establish current HEAD coverage.
Pinned revisions: `ecma262=5345883164f463e87f8b40aca4956157ecba8783` `test262=6a4268a9354a545d41c3b62efebc478ed8c521f4`
Compiler build fingerprint: `9f029ef3b26de6e73578b3f3020d20c281262d70e93179d0991afbe874a936b5`; executing image SHA-256: `839d55c338b55d76712e2e8becff49d3526c55cd13eff0365625ce6851a113cb`
Published status artifacts: `test262/snapshots/barrier-aggregate-13327628081868727304.json` and `test262/snapshots/barrier-aggregate-13327628081868727304.txt`
[Full test details](docs/rust-rewrite/test262-current.md) · [Refresh workflow](CONTRIBUTING.md#test262).
<!-- scriptw-status:end -->

The published run predates the standalone optimizations and wtime update. Later verification covered focused Rust suites and output comparisons ([current work](docs/rust-rewrite/current-inventory.md)).

## Compared with other compilers

On 2026-12-13 the [default Linux x86-64 runner](CONTRIBUTING.md#static-runner-for-linux-x86-64) beat [Porffor Alpha 27](https://github.com/CanadaHonk/porffor/releases/tag/alpha-27) on **15/17** live single calls, **17/17** batches and **0/5** comparable edge launches by combined medians. Static pruning cut the geometric mean edge launch time from 6.973 to 3.855 ms. Porffor took 3.045 ms.

Standalone WASI won **17/17**, **17/17** and **5/5** respectively by combined medians. Edge wins varied from 3/5 to 5/5 per pass under heavy host load. With [Binaryen inlining disabled](CONTRIBUTING.md#smaller-standalone-wasi-commands), Scriptw produced smaller executables on **5/5** apps against Porffor as built and **3/5** against stripped Porffor. Times include process startup, output and exit. Query is excluded because Porffor produced different text.

Updating wtime reduced CPU time for compiling and loading Wasm by **17.8%** on six edge apps and **20.8%** on 17 GC-free live inputs. The full CLI precompile on edge apps used about the same CPU and took longer under load. The five standalone executables grew by 2,160 bytes.

![Compilation and launch times with wtime v0.15.0 and the previous revision](docs/rust-rewrite/assets/local-20261213/wtime-015.svg)

[Current results and methods](docs/rust-rewrite/benchmarks.md#wtime-v0150-2026-12-13) · [Launch times by program](docs/rust-rewrite/assets/local-20261213/wtime-015-launch.svg) · [Edge sizes and times](docs/rust-rewrite/assets/local-20261213/wtime-015-edge.svg)

In the [same-engine Wasm comparison](docs/rust-rewrite/benchmarks.md#wasm-compilers-2026-12-13), Scriptw won execution on **17/17** bounded runtime inputs against Scriptc 0.5.2 and **13/13** matching cases against Porffor 0.61.13. It won 16/17 and 10/13 fresh launches respectively. These inputs vary loop bounds over 16 values, which lets Scriptw simplify the work. Scriptc launched faster on all five matched edge apps. [Past runs](docs/rust-rewrite/benchmark-archive.md)

## Limits

- **One backend.** Scriptw builds use [wtime v0.15.0](https://github.com/mewhhaha/wtime/tree/2fe6f4850de0eab6749ca071e729f93364f92e9d) for native AOT execution. The WASI checks cover specific commands on wtime and Wasmtime 47. Browser support is unverified.
- **No runtime `eval`.** `eval` and `new Function` are unsupported in standalone Wasm ([runtime requirements](docs/rust-rewrite/runtime-requirements.md)).
- **Few Web APIs.** UTF-8 codecs, byte streams, events, abort signals and tasks work as far as the tested React Server Components fixtures need. Fetch, Request, URL and the DOM are unsupported.
- **Size limits.** Very large strings and BigInts, nesting beyond 1,000 levels and recursion beyond 4,096 frames throw `RangeError` or `SyntaxError` ([exact limits](docs/rust-rewrite/runtime-requirements.md#implementation-limits)).
- **Untrusted input.** Compilation has no internal memory limit or deadline, so compile untrusted code under an OS memory cap and timeout. Execution deadlines are exercised on Linux x86-64 only ([contract](docs/rust-rewrite/contracts/execution-deadlines.md)).
- **Runtime ABI 135.** Rebuild bundles and images made under an earlier ABI ([details](docs/rust-rewrite/runtime-requirements.md#runtime-abi)).
- **Opt-in extras.** Pooled GC heaps ([measurements](docs/rust-rewrite/benchmark-archive.md#pooled-gc-heaps-2026-11-19)) and profile-guided compilation ([contract](docs/rust-rewrite/contracts/profile-guided-compilation.md)) are experimental.

[Development and verification](CONTRIBUTING.md) · [Current work](docs/rust-rewrite/current-inventory.md) · [Compiler and runtime contracts](docs/rust-rewrite/contracts/README.md) · [Benchmark details](docs/rust-rewrite/benchmarks.md)
