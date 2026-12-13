# Benchmark details

[Node](#native-cold-start-and-edge-2026-12-13) · [Object layout](#object-layout-on-wtime-v0150-2026-12-13) · [Native launches and size](#wtime-v0150-2026-12-13) · [Wasm compilers](#wasm-compilers-2026-12-13) · [Compiler performance](#compiler-performance-2026-12-13) · [DD HTTP](#dd-worker-http-2026-12-13) · [Earlier runs](#earlier-benchmark-data)

## Native cold start and edge (2026-12-13)

On six [edge fixtures](../../crates/scriptw-cli/tests/fixtures/edge_rendering), the local ABI 135 build on wtime v0.15.0 took **3.15 ms** from launch to exit with `scriptw-run` against **26.23 ms** for Node 26.15.0 (V8 14.6.202.34-node.58). These are geometric means of workload medians. Node took **8.31×** as long as `scriptw-run` and **6.41×** as long as `scriptw run`. With code loaded, Scriptw took less time to create a tenant and run the program in **6 of 6** workloads. Warm `run()` calls favored Scriptw in **5 of 6** against Node classic and **5 of 6** against CommonJS.

![Median edge latency from launch, with a fresh tenant and after warmup](assets/local-20261213/edge-latency.svg)

All three panels used CPU 7 of a Ryzen 7 7800X3D on Linux, with a warm file cache and Node’s disk compile cache disabled. One-minute host load at panel boundaries ranged from 28.1 to 46.2. Other work on this host can affect elapsed time, so compare engines within this run. The two Scriptw binaries were built separately with the Rust emitter override `profile.release.package.scriptw-aot-wasm.opt-level=0`. We reused the verified v0.15.0 build from the [wtime comparison](#wtime-v0150-2026-12-13). The host and compiler fingerprints are in the archive. [Raw samples, build fingerprints and measurement details](assets/local-20261213/edge-measurements.json.xz)

### Launch and peak memory

Scriptw ran `--standalone --native-only` speed images compiled ahead of time. Node ran CommonJS source with a `print` shim. The compiler folded the fixed numeric and string controls to constant results. Those rows measure startup and output. Each row gives the median of 27 launch-to-exit timings after 4 warmups, rotating and reversing the engine order. The harness captured stdout and checked every result byte for byte, including Scriptw’s completion line. Peak RSS uses `wait4` on the first 15 measured launches.

| Workload | `scriptw-run` · ms | `scriptw run` · ms | Node · ms | Runner RSS · MiB | Node RSS · MiB | Speed / size image · B |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| empty | 0.761 | 1.194 | 24.607 | 4.93 | 48.18 | 13,241 / — |
| startup | 0.748 | 1.330 | 24.722 | 4.93 | 51.61 | 13,241 / 13,241 |
| numeric-loop-50000 | 0.815 | 1.340 | 28.428 | 4.93 | 58.07 | 13,241 / 13,241 |
| dynamic-string-4096 | 0.741 | 1.277 | 26.585 | 4.93 | 52.17 | 13,241 / 13,241 |
| html | 3.433 | 4.708 | 27.388 | 10.24 | 52.20 | 238,521 / 201,657 |
| json-api | 3.161 | 3.910 | 25.352 | 10.20 | 52.18 | 283,577 / 230,329 |
| middleware | 3.058 | 4.017 | 25.566 | 9.89 | 52.07 | 320,441 / 267,193 |
| nested-result | 3.135 | 3.996 | 25.832 | 10.15 | 52.48 | 328,633 / 259,001 |
| query | 3.135 | 4.064 | 26.058 | 10.07 | 52.05 | 275,385 / 201,657 |
| router | 3.023 | 3.925 | 27.237 | 9.71 | 51.88 | 373,689 / 291,769 |

The stripped Linux x86-64 binaries were 23,840,680 B for `scriptw-run` and 115,333,368 B for `scriptw`. The six edge programs totaled 1,820,246 B as speed images and 1,451,606 B as size images. The portable program modules totaled 369,242 B by default and 504,119 B with `--standalone`. Both figures exclude the shared 11,356,267 B runtime sidecar.

### Fresh tenants with loaded code

Each engine ran 7 fresh processes. Each process measured 21 fresh tenants after 5 Scriptw or 80 V8 warmups, with output checks outside the timer. The Scriptw host used `runtime_precompiled` with prepared linkage and `on-demand` allocation. For each process, we summed the median times for Store and linker setup, registration, instantiation and execution, excluding diagnostic memory snapshots. For Node, we summed context creation and execution of a compiled `vm.Script` for each tenant before taking the process median. The table shows medians across the seven processes. Execution columns isolate the first run in each tenant.

| Workload · µs | Scriptw fresh Store | Node fresh context | Scriptw execution | Node execution |
| --- | ---: | ---: | ---: | ---: |
| html | 528.45 | 1170.94 | 436.27 | 831.37 |
| json-api | 304.45 | 681.31 | 210.79 | 276.99 |
| middleware | 205.46 | 500.81 | 115.41 | 141.74 |
| nested-result | 413.82 | 541.47 | 311.89 | 259.14 |
| query | 414.66 | 782.83 | 318.98 | 481.35 |
| router | 240.00 | 628.61 | 138.65 | 186.11 |
| Geomean | 332.91 | 688.43 | 229.57 | 301.94 |

### Warm execution on one CPU

Each of 24 interleaved rounds per engine and workload used a fresh process. The harness warmed `run()` 50 times and measured 500 calls between two print markers using Linux socket timestamps. It serialized the final result outside that interval and verified every output byte against Node. Classic mode used `vm.runInThisContext`. CommonJS ran the same loop in a `.cjs` file.

| Workload · µs per call | Scriptw | Node classic | Node CommonJS |
| --- | ---: | ---: | ---: |
| html | 197.06 | 398.62 | 382.53 |
| json-api | 69.43 | 92.04 | 87.14 |
| middleware | 18.20 | 15.69 | 16.13 |
| nested-result | 95.27 | 101.26 | 97.61 |
| query | 116.99 | 143.86 | 140.04 |
| router | 27.50 | 34.86 | 35.17 |
| Geomean | 65.13 | 81.47 | 79.82 |

## Object layout on wtime v0.15.0 (2026-12-13)

The current build used **28.1% fewer instructions** per private loop and **18.1% fewer** per direct loop over a large object, relative to the ABI 134 compiler before layout inference. The early-return instruction count changed by **+1.2%**. Program Wasm changed from 95,855 to 96,766 bytes. The current shared runtime is 11,356,267 bytes.

![Change in user instructions and cycles for six object access patterns](assets/local-20261213/layout-inference.svg)

We reran the [original experiment](#compile-time-layout-inference) using its three archived test executables and checked the emitted module sizes and hashes against the earlier receipts. The first three columns use ABI 134 with wtime `dd42e74`. “Selected” is the implementation chosen on December 12. “Current” uses ABI 135 with wtime v0.15.0. All four test hosts use Rust engine optimization level 0. “Release” shows the current engine at level 3 on identical Wasm. Changes since the prior build include engine, runtime and compiler work beyond layout inference.

| Instructions per exported call | Prior | Two keys | Selected | Current | Release | Paired instructions | Paired cycles |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Private loop | 45,767 | 33,269 | 32,987 | 32,890 | 7,096 | −28.1% | −11.3% |
| Early returns | 111,186 | 130,580 | 112,652 | 112,540 | 86,747 | +1.2% | −0.9% |
| Predicted layout | 137,459 | 116,726 | 119,286 | 119,199 | 93,447 | −13.3% | −13.0% |
| Alternating layouts | 154,114 | 143,746 | 127,051 | 126,960 | 101,210 | −17.6% | −12.9% |
| Small object | 151,597 | 151,606 | 115,629 | 115,545 | 89,797 | −23.8% | −19.9% |
| Direct large | 133,347 | 106,465 | 109,282 | 109,201 | 83,451 | −18.1% | −18.7% |
| Direct small | 106,530 | 141,291 | 106,530 | 106,449 | 80,699 | — | — |

The first five numeric columns use one retained instance per build and fixture on CPU 7 of the Ryzen 7 7800X3D. Each export ran 20 warmups and five batches of 64 calls. We checked every result and divided the median user-space counter total by 64. Counts include the host call and checks. The final two columns use a separate 12-pair comparison of Prior and Current, reversing order after each pair. The direct small-object control changes the receiver in a separate module and has no paired result.

[Workload totals](assets/local-20261213/layout-inference.csv) · [Paired counts](assets/local-20261213/layout-pairs.csv) · [Raw samples, source, harnesses and identities](assets/local-20261213/layout-measurements.json.xz)

## wtime v0.15.0 (2026-12-13)

We rebuilt the CLI, runtime, runner and standalone commands with [wtime v0.15.0](https://github.com/mewhhaha/wtime/releases/tag/v0.15.0) (`2fe6f48`). All 58 inputs produced the same WASI bytes as the [previous build](#porffor-alpha-27-2026-12-13) (`dd42e74`). Scriptw matched the Node output for all 58. Porffor Alpha 27 returned a different Unicode string on query, so we kept it in compilation measurements and excluded it from paired launches and size totals.

![Compilation and launch time for Scriptw with two wtime versions](assets/local-20261213/wtime-015.svg)

### Compiling six edge apps

**The speedup was in Wasm compilation and loading.** Across six edge modules, `Module::new` fell from 158.05 to 123.78 ms. A second run with process CPU accounting confirmed a 17.8% CPU reduction. The full CLI precompile used almost the same CPU and took more wall time under load. It works from JavaScript and emits a different kind of image, so subtracting these measurements would not isolate frontend cost.

| Operation | Wall before | Wall v0.15 | CPU before | CPU v0.15 |
| --- | ---: | ---: | ---: | ---: |
| Edge Store modules, repeat | 117.79 ms | 98.11 ms | 98.07 ms | 80.57 ms |
| Live Store modules, repeat | 0.787 ms | 0.656 ms | 0.684 ms | 0.542 ms |
| CLI default | 153.41 ms | 165.18 ms | 83.78 ms | 84.09 ms |
| CLI pruned | 1,506.62 ms | 1,526.36 ms | 934.03 ms | 937.08 ms |

On the 17 live-input modules the first Store run took 0.689 ms before and 0.563 ms after, with 20 timed samples per module following one warmup. We repeated both Store measurements with the same sample counts. wtime’s x64 admission data shows that 52 of 58 WASI modules avoid GC, including all 17 live inputs. All six edge modules use GC, exceptions and typed reference calls. These exclude them from [per-function optimization](https://github.com/mewhhaha/wtime/blob/2fe6f4850de0eab6749ca071e729f93364f92e9d/tools/wtime-aot/src/x64/compile/baseline/mod.rs#L21-L41). The comparison spans multiple wtime releases, so it cannot isolate that optimization.

Each process ran on CPU 3 of a shared Linux x86-64 Ryzen 7 7800X3D host. For the Store measurement we timed `Module::new` with the same unoptimized WASI bytes and Scriptw’s speed configuration, excluding file reads, engine creation and serialization. Each app had one warmup and ten samples per version. The CLI comparison timed a fresh `scriptw --jobs 1 precompile --policy speed --native-only` process through exit, including writing the file. The pruned variant added `--standalone --pruning static` for audited inputs. We alternated versions, ran one warmup and six timed samples per app and version, and checked each resulting image on the matching runner. Results use the geometric mean of app medians.

### Launching precompiled programs

![Launch time for each of the 17 fixed, variable and batch programs against Porffor Alpha 27](assets/local-20261213/wtime-015-launch.svg)

| Wall time (ms) | Default before | Default v0.15 | Pruned before | Pruned v0.15 | WASI before | WASI v0.15 | Porffor | Stripped |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Fixed input | 1.349 | 1.408 | 1.331 | 1.365 | 0.352 | 0.347 | 1.690 | 1.743 |
| Live input | 1.386 | 1.404 | 1.393 | 1.350 | 0.350 | 0.362 | 1.820 | 1.834 |
| 64 calls | 1.922 | 1.879 | 1.872 | 1.908 | 0.526 | 0.618 | 10.872 | 10.909 |
| Five matched edge apps | 7.043 | 6.973 | 4.137 | 3.855 | 2.176 | 2.150 | 3.045 | 3.144 |
| Print control | 1.419 | 1.502 | 1.494 | 1.608 | 0.338 | 0.380 | 1.365 | 1.638 |

The default static PIE runner won 15/17 live calls, 17/17 batches and 0/5 edge launches against Porffor as built. Standalone WASI won 17/17, 17/17 and 5/5 against both Porffor builds by combined medians. Edge wins against unstripped Porffor varied from 5 to 3 to 5 across passes. A separate repeat with only standalone executables used eight warmups and 120 samples per build and app in each of three passes. Both Scriptw versions beat both Porffor builds 5/5 in every pass. Wall times were 1.287 ms before and 1.257 ms on v0.15, against 1.630 ms for Porffor and 1.631 ms stripped. Scriptw CPU time was nearly unchanged at 0.941 and 0.944 ms.

**Timing uncertainty.** The one-minute load average ranged from about 56 to 70 at pass boundaries. All 52 non-edge WASI executables had identical hashes across versions, yet the batch timings differed by 17%. Treat small wall-time changes cautiously. For the five matched apps, child CPU time fell from 3.458 to 3.409 ms for the default runner, 1.876 to 1.837 ms for pruned images and 0.978 to 0.956 ms for WASI. Porffor used 1.330 ms as built and 1.358 ms stripped.

### Five matched edge executables

![Size and launch time of standalone WASI commands against Porffor Alpha 27 as built and stripped](assets/local-20261213/wtime-015-edge.svg)

| Complete file (bytes) | WASI before | WASI v0.15 | Porffor | Stripped |
| --- | ---: | ---: | ---: | ---: |
| HTML | 319,384 | 318,840 | 342,120 | 322,056 |
| JSON API | 326,760 | 326,512 | 347,144 | 326,152 |
| Middleware | 305,208 | 308,816 | 338,224 | 317,960 |
| Nested result | 332,720 | 332,536 | 351,496 | 330,256 |
| Router | 295,208 | 294,736 | 329,504 | 309,768 |
| **Total** | **1,579,280** | **1,581,440** | **1,708,488** | **1,606,192** |

Four files shrank. Middleware’s read-only data grew by 1,160 bytes, moving the page-aligned code start from `0x11000` to `0x12000` even though the code shrank by 484 bytes. That added 3,608 bytes to the file, leaving a **2,160-byte increase** overall. Scriptw still wins 5/5 as built and 3/5 stripped. JSON API and nested result exceed stripped Porffor by 360 and 2,280 bytes.

For `scriptw-run`, the five default images stayed at 1,221,277 bytes. Pruned speed images shrank from 4,620,957 to 4,604,573 bytes. These counts exclude the shared runner, which changed from 23,841,000 to 23,840,680 bytes stripped. Comparing those images directly with complete executables would omit the shared cost.

**Method.** We reused the [earlier inputs and Porffor binaries](#porffor-alpha-27-2026-12-13). Both Scriptw builds used the Rust emitter override `profile.release.package.scriptw-aot-wasm.opt-level=0` and separate release builds of the runner. We checked hashes before reusing the same Binaryen outputs with each x64 `wtime-aot --opt-size` build. Edge commands used the [no-inlining recipe](../../CONTRIBUTING.md#smaller-standalone-wasi-commands). Other commands used the earlier type optimization recipe. Scriptw commands are statically linked. Porffor uses Clang -O3 with dynamic linking. System libraries are excluded.

The harness rotated all eight builds with a warm file cache, captured output through process exit and checked every result. Each of three passes used four warmups and 40 measured launches per program and build, or 24 for batches. Each comparison combines the per-program, per-pass medians by geometric mean. The CSV names default images `before` and `runner`, pruned images `oldpruned` and `pruned`, and WASI executables `old` and `new`.

[Per-case results](assets/local-20261213/wtime-015.csv) · [Raw samples, identities, inputs and scripts](assets/local-20261213/wtime-015.json.xz)

## Wasm compilers (2026-12-13)

On runtime inputs, Scriptw won execution and fresh-tenant comparisons for all **13** matching programs against Porffor 0.61.13 and all **17** against Scriptc 0.5.2. Launching the whole process was closer. Scriptc had the lower median launch time on all five matched edge apps. Scriptw won all five once code was loaded.

| Peer and input | Matched | Scriptw launch wins · ratio | Fresh tenant | Execution |
| --- | ---: | ---: | ---: | ---: |
| Porffor 0.61.13, runtime | 13/17 | 10 · 1.28× | 13 · 177.5× | 13 · 664.3× |
| Scriptc 0.5.2, runtime | 17/17 | 16 · 1.25× | 17 · 132.8× | 17 · 474.2× |
| Porffor 0.61.13, fixed | 13/17 | 11 · 1.30× | 13 · 40.7× | 13 · 641.2× |
| Scriptc 0.5.2, fixed | 17/17 | 16 · 1.22× | 17 · 27.4× | 17 · 419.9× |
| Scriptc 0.5.2, edge | 5/6 | 0 · 0.69× | 5 · 1.73× | 5 · 2.50× |

**What the ratios measure.** Each ratio divides the peer’s time by Scriptw’s time and takes the geometric mean across matching programs. Runtime inputs vary a loop bound by `Date.now() % 16`. Scriptw reads the clock at execution and [reduces these bounded computations to arithmetic](../../crates/scriptw-aot-wasm/src/control_flow/scalar_number_loop/closed/prefix_sum.rs). For fixed inputs it can print the answer directly. These optimizations explain why the execution ratios are so large. They do not predict performance on arbitrary input sizes or general JavaScript.

The 17 runtime-input programs now total **4,445 bytes of Scriptw Wasm** with no shared runtime or Wasm GC. The [earlier run](#wasm-compilers-2026-12-12) needed 382,177 bytes plus one 11,725,666-byte runtime. Scriptc’s separate WASI modules totaled 7,989,381 bytes. These counts exclude the host and native images.

![Runtime and fixed inputs on wtime v0.15.0 against Porffor 0.61.13](assets/local-20261213/porffor-wasm.svg)

**Porffor.** This repeats the older Wasm comparison with 0.61.13. The [native comparison](#wtime-v0150-2026-12-13) uses Alpha 27. Runtime-input launches took 3.255 ms for Scriptw and 4.159 ms for Porffor. Porffor still launched faster on both numeric loops and sorted input. For both fixed and runtime inputs Porffor returned the wrong output on `integer`, `join-1024` and `join-4096` and threw on `retained-objects`. No edge pair qualified. HTML and router returned incorrect output, middleware threw, and wtime could not compile JSON API, nested result or query.

![Runtime and fixed inputs on wtime v0.15.0 against Scriptc 0.5.2](assets/local-20261213/scriptc-wasm.svg)

**Scriptc.** Runtime-input launches took 3.249 ms for Scriptw and 4.067 ms for Scriptc. Scriptc won the 10,000-iteration numeric loop. Nested result failed at runtime. Across the remaining five edge apps, Scriptw and Scriptc took 5.969 and 4.109 ms to launch, 333 and 575 µs for a fresh tenant and 210 and 526 µs for execution.

**Method.** All 41 Scriptw cases passed against Node’s reference bytes. We checked the hashes of the earlier peer Wasm files and compiled them to new native images on wtime v0.15.0 (`2fe6f48`, speed policy). A single Rust host ran both sides of each pair on CPU 3 of a shared Linux x86-64 Ryzen 7 7800X3D machine. The launch panel times that host through exit and output capture. The loaded panel uses a fresh Store and instance per observation, with execution timed separately from setup. We rotated case and actor order and checked each result against the expected output for the reported seed. Paired actors can sample different seeds.

Launch figures are medians of 30 processes after four warmups. Each loaded result takes the median of eight process medians, with 21 fresh observations after ten warmups per process. The archive includes the host sources, sample counts, build identities, raw measurements and hashes linking back to the [Porffor](assets/local-20261212/porffor.json.xz), [Scriptc](assets/local-20261212/scriptc-kernels.json.xz) and [Scriptw](assets/local-20261213/wtime-015.json.xz) inputs.

[Per-case results and exclusions](assets/local-20261213/wasm-compilers.csv) · [Raw samples and scripts](assets/local-20261213/wasm-compilers.json.xz)

## Compiler performance (2026-12-13)

The compiler can compute the final output of all [17 fixed-input programs](../../crates/scriptw-cli/tests/fixtures/v8_execution_hotpaths/manifest.json) at compile time. Their Wasm totals **3,217 bytes**, down from **342,182 bytes** in the [December 11 baseline](#compiler-performance-2026-12-11). Each module prints a constant result without a shared runtime or Wasm GC.

![Fixed-program execution and size measurements with matching benchmark instrumentation](assets/local-20261213/compiler-fixed.svg)

| Geometric mean across 17 programs | Baseline | Current | Baseline ÷ current |
| --- | ---: | ---: | ---: |
| Execution alone | 56.10 µs | 0.486 µs | 115.4× |
| Fresh Store setup and execution | 173.35 µs | 6.56 µs | 26.4× |
| Program Wasm | 19,962 B | 189 B | 105.5× |
| Image including portable Wasm | 140,668 B | 13,430 B | 10.5× |

**Changing inputs.** Three programs passed changing values through a squared-distance calculation, field reads on a mutable input and a function that returned an object. Across these three, mean execution time rose **0.9%** from 5.265 to 5.310 ms while mean program Wasm fell **5.6%** from 20,867 to 19,700 bytes. These are geometric means. The one-minute load average exceeded 50 at both ends of this run, so small time differences are uncertain.

**Method.** This compares two complete builds. The [original control](https://github.com/mewhhaha/scriptw/commit/b6e2685c1bbc1ad5645882793a4166d4bf72d517) used wtime `c994c4b2` and the current build used v0.15.0. We verified the archived baseline images and reran them with their matching host. Both sides used the same host source, with process-residency sampling and thread CPU clocks disabled. We excluded a preliminary run that left those probes enabled on one side.

Each round compared exact output and took the median of 81 measured executions after 20 warmups. We alternated build order on CPU 3, then used the median of six rounds per fixed case and 18 per changing-input case. The execution interval covers `EmbeddedInstance::evaluate`. The longer interval begins with Store setup and includes host bindings, instantiation and evaluation. Both omit launch, image loading, compilation and Store teardown. Sizes exclude the shared runtime and host. The benchmark host uses size optimization with backtracking register allocation.

[Per-program medians and sizes](assets/local-20261213/compiler.csv) · [Raw samples, identities, inputs and scripts](assets/local-20261213/compiler.json.xz)

## DD worker HTTP (2026-12-13)

On the [DD HTTP worker](https://github.com/mewhhaha/dd/blob/e3f6e0c21e0f67838b77882ce97f8fa2d7caf9cc/benchmarks/worker-http/worker.js), Scriptw `640ab23d6` with wtime v0.15.0 used **11.6% less server CPU per text request** and **18.8% less per JSON request** than preview 15. The previous ABI 134 build is the closer comparison because it uses the same DD bootstrap compression.

![Server CPU per verified text and JSON request and server size across four builds of DD](assets/local-20261213/dd-worker.svg)

| Per request | Current median | vs. ABI 134 | vs. preview 15 | vs. ABI 128 |
| --- | ---: | ---: | ---: | ---: |
| Text server CPU, µs | 63.41 | −1.05% | −11.58% | +3.35% |
| Text JS instructions | 62,226 | −0.05% | −18.17% | +9.91% |
| Text p50, µs | 151.62 | −0.83% | −7.48% | +1.66% |
| Text p95, µs | 361.78 | −11.40% | −25.46% | −0.49% |
| JSON server CPU, µs | 85.09 | −0.78% | −18.76% | −7.62% |
| JSON JS instructions | 253,060 | −0.16% | −35.93% | −27.30% |
| JSON p50, µs | 176.82 | −0.71% | −11.21% | −4.21% |
| JSON p95, µs | 587.71 | −9.36% | −17.33% | −6.90% |
| Health p50, µs | 63.82 | −2.94% | −5.23% | −0.56% |

The chart shows medians across 64 rounds. The table computes the percentage change within each round, then takes the median of those changes. The current server used less CPU than preview 15 in every round on both routes. Against ABI 134, it used less CPU in 37 of 64 rounds on each route. CPU sums the server’s threads. Instructions count user-space work on the JavaScript thread. Latency includes the client and network stack. Small changes in timing are sensitive to contention. The text route returns a constant string. The JSON route parses 128 rows, sums IDs and serializes the result. The Rust health route bypasses JavaScript.

| Bytes | Earlier DD pin | Preview 15 | ABI 134 | ABI 135 |
| --- | ---: | ---: | ---: | ---: |
| Server | 63,242,168 | 67,331,400 | 60,811,336 | 60,755,848 |
| Deploy CLI | 43,632,744 | 44,404,968 | 40,954,600 | 41,043,688 |
| Native bootstrap | 39,457,586 | 55,894,834 | 35,955,506 | 34,751,282 |
| Compressed bootstrap | 5,141,465 | 8,100,287 | 5,034,005 | 4,846,684 |
| Packaged worker | 26,794 | 30,569 | 27,469 | 27,473 |

Compared with ABI 134, the compressed bootstrap shrank by 187,321 bytes. The entire server shrank by 55,488 bytes, while the CLI grew by 89,088 bytes. Both Wasm modules in the worker grew by 22 bytes each. The compressed package grew by four bytes.

**Method.** This run reused the three archived server and CLI pairs from the [prior DD comparison](#dd-worker-http-2026-12-12) after verifying their hashes. Server code comes from DD v0.1.18. We checked the current build against local DD revision `36fc2e6`, which adds the preview pins and a benchmark CLI option to the public `e3f6e0c` tree. Only three Cargo files and the three files implementing the earlier local bootstrap compression changes differed. The archive includes file hashes and the measurement scripts. Reproducing the exact local builds also requires the DD compression patch and the ABI 134 source snapshot. All builds used DD’s `dist` profile, embedded assets and matching deployment CLIs. We checked the bootstrap source digest on every build. The controls used wtime `dd42e74`. These comparisons include both Scriptw and wtime changes.

On a shared Linux x86-64 Ryzen 7 7800X3D, the client and all servers shared logical CPU 6. Only one server received requests at a time. This differs from the previous split-CPU comparison, so compare timings within this run. Each group started four fresh servers, then rotated and reversed their order across eight rounds. Every route used 80 warmups followed by 900 requests per round for the first 32 rounds and 1,600 for the last 32. The client verified HTTP status and body over persistent HTTP/1.1 connections for all 80,000 measured requests per route and build, including the health control.

[Per-round results](assets/local-20261213/dd-worker.csv) · [Raw measurements, artifact identities and scripts](assets/local-20261213/dd-worker.json.xz)

## Earlier benchmark data

The December 4 preview 12 comparison used `fa96592f3b41`, Runtime ABI 121 and `wtime v0.4.0` (`713b38f2c756`) on Linux. The compressed data for earlier comparisons includes source and executable identities, output checks and individual timings. [2026-12-04 preview 12 data](assets/local-20261204-p12/measurements.json.xz) · [2026-12-04 preview 11 data](assets/local-20261204/measurements.json.xz) · [2026-12-03 data](assets/local-20261203/measurements.json.xz) · [2026-11-29 data](assets/local-20261129/measurements.json.xz) · [Reproduction commands](../../CONTRIBUTING.md#benchmark-charts) · [Earlier benchmark campaigns](benchmark-archive.md)

## Porffor Alpha 27 (2026-12-13)

This earlier run used wtime `dd42e74`. The [v0.15.0 comparison](#wtime-v0150-2026-12-13) includes the updated launch and size charts.

The standalone WASI build launched faster than [Porffor Alpha 27](https://github.com/CanadaHonk/porffor/releases/tag/alpha-27) on every matching program in three passes, with and without stripping Porffor. The standard runner still lost the five edge launches. This comparison uses the same Alpha 27 binaries as December 12. GitHub’s latest release and npm’s `latest` tag still pointed to Alpha 27 (`0.0.0-alpha.27`, `09fd45a`).

![Single-call launches by program, previous and current Scriptw runner and standalone WASI](assets/local-20261213/porffor-live.svg)

| Launch through exit, ms | Previous runner | Default runner | Pruned speed image | Pruned size image | Previous WASI | New WASI | Porffor | Porffor stripped |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Fixed input | 0.799 | 0.743 | 0.739 | 0.767 | 0.219 | 0.221 | 0.868 | 0.854 |
| Live input | 0.766 | 0.732 | 0.684 | 0.740 | 0.218 | 0.219 | 0.864 | 0.841 |
| 64 calls | 0.713 | 0.651 | 0.629 | 0.654 | 0.246 | 0.254 | 4.552 | 4.526 |
| Five matched edge apps | 3.187 | 3.001 | 1.727 | 2.323 | 0.684 | 0.976 | 1.286 | 1.290 |
| Print control | 0.688 | 0.619 | 0.690 | 0.731 | 0.214 | 0.214 | 0.612 | 0.647 |

New WASI in this table uses extra type optimization. Each number combines the per-program, per-pass medians by geometric mean. The full runner won 13/17 live comparisons in each pass and 14/17 when combining each program’s three medians. It lost the 10,000-iteration loop, empty join and singleton join. The last gap was only 5 µs. Individual wins depend on scheduling. The three image modes use the same scalar fast path on the live inputs, so differences between them show noise.

**Host load matters.** All passes are included. The first ran under heavier contention. Across the three passes the full runner took 1.724 / 0.479 / 0.475 ms for a live call and Porffor took 2.190 / 0.544 / 0.541 ms. Standalone WASI took 0.308 / 0.186 / 0.185 ms. Edge launches were 2.442 / 0.624 / 0.611 ms for WASI and 3.040 / 0.838 / 0.834 ms for Porffor. Child CPU time also rose for the new size-focused WASI edge build, from 0.407 to 0.610 ms overall. Smaller code here shares more helpers and does less work inline.

### Edge deployment size

![Complete files and fresh-process time for five matching edge apps](assets/local-20261213/porffor-edge.svg)

| Executable bytes | Previous + Binaryen | wtime only | Original flags | Extra type optimization | No inlining | Porffor | Porffor stripped |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| HTML | 701,216 | 365,912 | 337,528 | 336,536 | 319,384 | 342,120 | 322,056 |
| JSON API | 737,072 | 373,840 | 344,064 | 338,976 | 326,760 | 347,144 | 326,152 |
| Middleware | 674,416 | 351,216 | 325,384 | 319,992 | 305,208 | 338,224 | 317,960 |
| Nested result | 765,208 | 381,328 | 350,656 | 345,240 | 332,720 | 351,496 | 330,256 |
| Router | 727,728 | 342,696 | 313,008 | 311,800 | 295,208 | 329,504 | 309,768 |
| **Total** | **3,605,640** | **1,814,992** | **1,670,640** | **1,652,544** | **1,579,280** | **1,708,488** | **1,606,192** |

The compiler removes unreachable runtime functions and GC types, packs literals, shares conversion code and uses smaller JSON and array implementations. Keeping the original Binaryen flags isolates the compiler improvement. Extra type optimization saved another 18,096 bytes. Disabling Binaryen inlining and merging similar functions before the first optimization pass saved another 73,264. All five commands beat Porffor as built. After stripping Porffor, Scriptw is **26,912 bytes smaller overall**, with two losses of 608 bytes on JSON API and 2,464 on nested result. Scriptw files are statically linked and already stripped. Porffor uses Clang `-O3` and dynamic linking. Both totals exclude system libraries.

The graph shows a **separate edge-only comparison** that added the no-inlining variant. We remeasured the same binaries alongside it, using three passes with six warmups and 60 samples per app and build. The new smallest files won all five matching launches against both Porffor builds on every pass. The geometric means were 1.318 ms for Scriptw and 1.693 ms for stripped Porffor. The larger previous Scriptw commands took 0.879 ms. This tradeoff matters if launch time is more important than disk space. Compare times within one panel because host load varied.

[Edge-only timings and sizes](assets/local-20261213/porffor-size.csv) · [Raw samples, flags and experiments](assets/local-20261213/porffor-size.json.xz). The edge-only CSV uses `old` for the previous Binaryen commands, `strong` for extra type optimization and `new` for the no-inlining variant.

The standard runner uses a verified mapping for one launch and exits after flushing output on Linux. It retains static PIE, guarded execution stacks and the full runtime. Its stripped file is 23,841,000 bytes, down from 24,166,184. Add it once to the five image totals of 1,221,277 bytes for the default build, 4,620,957 for pruned speed and 2,359,965 for pruned size. The larger pruned images avoid attaching a shared runtime on these inputs. Speed mode cut 42% off default edge launch time, leaving a 0.442 ms gap to Porffor.

A separate 50-sample linking experiment preserved the full runner’s stack checks and output handling. Safe identical code folding produced the exact same file as the static PIE control. Fixed-address linking increased live launch time from 0.505 to 0.524 ms. The release build kept PIE.

### Method and reproduction

- Linux x86-64, Ryzen 7 7800X3D, CPU 3, warm filesystem cache, one worker. Each pass rotated case and deployment order, checked output, warmed up four times, then collected 40 fresh launches per case or 20 for batches. A signal deadline allowed blocking waits for all programs. The previous day's main harness used timeout polling, so the table remeasures the archived binaries alongside the candidates. No launch overhead was subtracted.
- All 58 Scriptw inputs matched the Node reference. Both Porffor versions of query produced `cafÉ` instead of `café`. The archive retains that failure and Scriptw’s six edge results. Live runs check the seed and output. A separate deterministic check exercised all 544 clock cases on the emitted WASI modules. Fixed inputs allow compile-time evaluation. The live programs read the clock and can use arithmetic reductions.
- Both runners used `--native-only` images and emitted the full completion line. The pruned alternatives add [`--standalone --pruning static`](runtime-requirements.md#standalone-programs-with-static-builtin-names). WASI used `--pruning static`, Binaryen 133 and the pinned wtime x64 size setting. The inputs use literal builtin names. Automatic pruning protects computed method access but can retain extra code. On the separate stdin sorting fixture, automatic mode emitted 1,726,525 bytes and static mode emitted 245,849. Both returned 30. Only the audited static build beat the 451,157-byte Scriptc reference.
- The release build used `profile.release.package.scriptw-aot-wasm.opt-level=0` for the Rust emitter and regular release settings for the runner. The archive records the working-tree compiler fingerprint and executable hashes. The previous build is the December 12 measurement checkpoint. This is a focused comparison, separate from the published Test262 run.

[Per-case timing and sizes](assets/local-20261213/porffor-launch.csv) · [Raw samples, code, inputs, outputs and identities](assets/local-20261213/porffor-launch.json.xz) · [Build commands](../../CONTRIBUTING.md#smaller-standalone-wasi-commands)

In the CSV, `old` and `runner` are the previous and current full runner. `pruned` and `compact` are speed and size images. `prior` is the previous Binaryen WASI build. `raw`, `original` and `new` use wtime alone, the original Binaryen flags and the additional type optimization, respectively. `porffor` and `stripped` differ only by symbol stripping.

## Porffor Alpha 27 (2026-12-12)

[Alpha 27](https://github.com/CanadaHonk/porffor/releases/tag/alpha-27) was the latest GitHub release and npm `latest` (`0.0.0-alpha.27`, commit `09fd45a`). It compiles JavaScript through C to native code. We compared it with two ways of deploying Scriptw Wasm. The [separate Wasm comparison](#wasm-compilers-2026-12-12) uses the older Porffor compiler.

### Three launch passes and edge size

The default runner won **14, 13 and 11** of 17 live single-call comparisons with Porffor. The preceding static runner won **14, 13 and 12** in those same passes. Both won all batches and lost every comparable edge app. The earlier 2/17 and 5/17 results came from a different run. The new measurements show how sensitive these counts are to conditions on this shared host.

![Single live call against Porffor, geometric mean of three pass medians](assets/local-20261212/porffor-roadmap.svg)

| Launch through exit, ms | Prior runner | Current runner | Standalone WASI | Porffor |
| --- | ---: | ---: | ---: | ---: |
| Fixed input | 1.620 / 1.624 / 1.633 | 1.622 / 1.640 / 1.634 | 1.264 / 1.268 / 1.275 | 1.699 / 1.706 / 1.724 |
| Live input | 1.609 / 1.622 / 1.620 | 1.604 / 1.621 / 1.637 | 1.264 / 1.269 / 1.275 | 1.710 / 1.721 / 1.734 |
| 64 calls | 1.628 / 1.667 / 1.662 | 1.632 / 1.677 / 1.669 | 1.266 / 1.285 / 1.283 | 4.910 / 5.108 / 4.976 |
| Matched edge apps | 3.263 / 3.373 / 3.384 | 3.260 / 3.313 / 3.363 | 1.518 / 1.527 / 1.535 | 1.952 / 1.986 / 1.982 |
| Print control | 1.585 / 1.622 / 1.651 | 1.632 / 1.616 / 1.642 | 1.272 / 1.274 / 1.276 | 1.551 / 1.569 / 1.558 |

Each entry gives three geometric means of per-program medians. The figure combines the three medians for each case. The four remaining live losses on that measure are both numeric loops, empty join and reverse sort at 128 items. A lower median can be within measurement noise. The 95% paired bootstrap intervals favor the runner over Porffor on 9, 9 and 8 live cases, favor Porffor on 0, 1 and 1, and overlap zero on the rest. Against the previous runner only 2, 1 and 0 favor the new runner. Standalone WASI leads Porffor on all 17 live cases in all three passes even with that interval check. Intervals use 1,000 resamples of aligned rounds per case, without correction for multiple comparisons or host drift. They describe this machine only.

**Timing boundary.** The main comparison keeps Python's original 20-second subprocess timeout. An empty child took 1.403 ms with that timeout and 0.309 ms with a blocking wait. A separate diagnostic used a signal deadline with the blocking wait, still capturing output and waiting for process exit. Live input times were 0.481 ms for the runner, 0.182 ms for WASI and 0.541 ms for Porffor. First-pass child CPU times in the original harness were 0.427, 0.101 and 0.509 ms. No baseline time was subtracted.

#### Complete edge executables

The compiler now shares repeated typed allocation sequences after linking and reuses property descriptor handling in pruned commands. The five matched executables shrank **8.5%** with wtime's size flag and **5.5%** with Binaryen plus that flag. Even the smaller set still exceeds Porffor by **1,897,152 bytes**. The earlier set was 2,107,776 bytes over, so these changes closed **10.0%** of that gap.

![Complete standalone size and time by deployment](assets/local-20261212/porffor-roadmap-edge.svg)

| Bytes | Prior size build | Size build | Prior with Binaryen | With Binaryen | Porffor |
| --- | ---: | ---: | ---: | ---: | ---: |
| HTML | 903,528 | 820,688 | 743,984 | 701,216 | 342,120 |
| JSON API | 941,552 | 863,024 | 781,968 | 737,072 | 347,144 |
| Middleware | 870,072 | 797,472 | 711,456 | 674,416 | 338,224 |
| Nested result | 971,320 | 892,368 | 811,616 | 765,208 | 351,496 |
| Router | 922,704 | 842,384 | 767,240 | 727,728 | 329,504 |
| Matched total | 4,609,176 | 4,215,936 | 3,816,264 | 3,605,640 | 1,708,488 |
| Query, excluded | 954,720 | 875,344 | 784,544 | 739,376 | 352,392 |

All six Scriptw outputs matched Node. Porffor produced `cafÉ` instead of `café` on query. The totals count whole files and exclude shared system libraries. The separate runner deployment uses 1,225,373 image bytes for the five apps plus one 24,166,184-byte stripped runner, down from 24,171,432. The dynamic runner is 23,199,064 bytes. The 17 live single-call WASI size builds remain 197,632 bytes combined versus 3,663,848 bytes for Porffor.

#### What the profiles show

- **Startup.** On the 10,000-iteration loop, startup through argument handling took 189 µs of CPU, attachment 59 µs and linking 4.8 µs. Keeping print and clock imports inline removed one Rust allocation from linking. On router and JSON API, attachment took 1.12 and 1.13 ms with 11,535 and 11,574 Rust allocations. These are medians of 20 instrumented launches after four warmups. The [profiler](../../CONTRIBUTING.md#diagnosing-launch-costs-and-standalone-size) tracks Rust heap activity separately from managed GC.
- **Host experiment.** A separate wtime patch shares registry snapshots until mutation and stores consecutive canonical IDs compactly. Across five matched apps, attachment allocations fell from 11,566 to 8,434 and attachment CPU time from 1.18 to 1.00 ms. End-to-end wall time fell from 2.240 to 2.020 ms in a two-way comparison with a blocking wait. Each build used 64 timed launches after four warmups, alternating order. Live stores can still force a copy when the registry grows. The patch and test are inside the raw archive. The default runner and eight-way comparison use unmodified wtime.
- **Code size.** Instrumented wtime emitted byte-identical executables. The five Binaryen builds contain 2,807,968 bytes of generated function bodies, 69,780 of GC descriptors, 389,368 of safepoint tables, 8,412 of function-local data and 330,112 other bytes. Before Binaryen, the router's JSON value formatter alone used 64,472 native bytes, with a further 19,749 for primitive formatting. The archive includes first-level callers and function references, including self-references. These costs overlap across callers.
- **Objects and GC.** For a private record with two proven own keys the compiler can select a local at the read site. On `property-dynamic`, the size build fell from 489,824 to 434,032 bytes and launch CPU from 158.5 to 143 µs across 40 trials. This compares the whole change set. Escaping records still use the ordinary object model. All 58 runner cases reported zero automatic collections in a separate diagnostic launch. Requests to collect after instantiation and evaluation preserved output on all 58. The six linked edge apps reported two collections each. The 52 scalar cases reported none.
- **Costs.** In five compile trials after one warmup, router WASI compilation went from 275 to 292 ms of CPU and peak RSS from 56,336 to 59,624 KiB. JSON API went from 287 to 283 ms and 55,900 to 59,056 KiB. With an already linked runtime and a fresh store and realm each time, the current router and JSON API medians were 158 and 223 µs over 384 executions each, including output and store drop.

**Reproduction.** The [comparison procedure](../../CONTRIBUTING.md#comparison-with-porffor) uses a shared Linux x86-64 host, CPU 3, warm files and fresh processes. Rotate eight deployments over four warmups and 32 timed rounds per case, or two warmups and 16 rounds for batches. Check every output, including runner completion, against the same Node references. The 544 single-call and batch clock combinations also passed a deterministic WASI check. Scriptw used source fingerprint `bff66b21022c` on `999ae6f23`, with Rust emitter opt-level 0 to fit local memory. Previous images use `f5f07988a0e7`. Wtime x64 at `dd42e74` links statically. Binaryen 133 uses the [closed-world size settings](../../CONTRIBUTING.md#smaller-standalone-wasi-commands). Porffor uses Clang `-O3` and dynamic linking. Build time is outside launch timing.

**Build identity.** A subsequent fix for strict inlined callers changed the source fingerprint to `9f029ef3b26d`. Rebuilding all 58 inputs produced identical WASI bytes and identical native image payloads before the 126-byte admission footer. The new runner passed all 58 output checks. Timings above remain attached to the original measured binaries.

[All cases and sizes](assets/local-20261212/porffor-roadmap.csv) · [Medians, p95 and paired intervals](assets/local-20261212/porffor-roadmap-intervals.csv) · [Raw samples, identities, maps, experiments and scripts](assets/local-20261212/porffor-roadmap.json.xz) · [Remaining work](performance-roadmap.md)

### Runner and WASI deployment options

On this Linux x86-64 machine the [default release build](../../CONTRIBUTING.md#static-runner-for-linux-x86-64) now links the full runner as a static PIE. Across the 17 live inputs, single-call launch time fell **16.7%** on the first pass. The previous default won **1/17** against Porffor on both passes. The new default won **2/17** and **5/17**. Without the largest win (`retained-objects`), Porffor leads 1.833 to 1.891 ms and 1.830 to 1.900 ms on repeat. The stripped executable grew from 23,204,344 to 24,171,432 bytes. Both current builds load identical images and support programs that need the shared runtime.

![Previous and current default runners and standalone WASI launches compared with Porffor](assets/local-20261212/porffor-startup.svg)

| Launch through exit, ms | Prior default | Dynamic opt-out | Default | WASI | Porffor | Default repeat | WASI repeat | Porffor repeat |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Fixed input | 2.297 | 2.306 | 1.913 (2/17) | 1.322 (17/17) | 1.889 | 1.904 (4/17) | 1.319 (17/17) | 1.924 |
| Runtime input | 2.272 | 2.287 | 1.892 (2/17) | 1.332 (17/17) | 1.908 | 1.901 (5/17) | 1.327 (17/17) | 1.909 |
| 64 calls | 2.333 | 2.336 | 1.904 (17/17) | 1.342 (17/17) | 6.052 | 2.050 (17/17) | 1.376 (17/17) | 6.467 |
| Edge apps | 4.800 | 4.825 | 4.353 (0/5) | 1.786 (5/5) | 2.363 | 4.357 (0/5) | 1.791 (5/5) | 2.474 |
| Print control | 2.260 | 2.418 | 1.900 (0/1) | 1.319 (1/1) | 1.667 | 1.909 (0/1) | 1.318 (1/1) | 1.855 |

Parentheses count lower medians against Porffor within that pass. The print control runs a single program. Fixed inputs allow constant folding. The live inputs use the clock, with a separate check covering all 544 possible case and seed combinations for single calls and batches. Single-call child CPU time on the first pass was 0.973 ms for the previous runner, 0.625 ms for the new default, 0.119 ms for WASI and 0.618 ms for Porffor.

**Launch variability.** A separate four-way trial on the same host compared the default runner, two experimental links and Porffor. The unchanged default won 12 and 11 cases in that trial. Ordering functions by a startup trace saved 23–28 µs of child CPU time versus its matching control, but wall time improved in only 8 and 9 cases. The default build omits the profile. The archive keeps this trial separate from the eight-way comparison above.

#### Standalone edge size

Pruned commands share one JSON traversal and reuse the property definition helper for updates and new properties. The shared runtime retains the extra fast paths. Pruning keeps the array iterator when an activation creates an arguments object, even for getters and methods that never name it.

![Complete executable size and launch time for five edge apps](assets/local-20261212/porffor-startup-edge.svg)

| Bytes | WASI Wasm | Default executable | Prior size build | Size build | Prior Binaryen + size | Binaryen + size | Porffor |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Fixed input | 3,149 | 193,936 | 184,416 | 184,416 | 184,416 | 184,416 | 3,658,488 |
| Runtime input | 8,710 | 212,832 | 197,632 | 197,632 | 196,832 | 196,832 | 3,663,848 |
| 64 calls | 9,424 | 213,808 | 198,560 | 198,560 | 197,792 | 197,792 | 3,677,360 |
| Edge apps | 2,086,885 | 4,807,656 | 5,411,520 | 4,609,176 | 4,508,576 | 3,816,264 | 1,708,488 |

The five edge executables shrank **14.8%** using the same wtime size flag. With [Binaryen 133](../../CONTRIBUTING.md#smaller-standalone-wasi-commands) before wtime, they shrank **15.4%** and remain **2.23×** Porffor’s size. The size builds took 1.777 ms before and 1.788 ms after, then 1.775 and 1.792 ms on repeat. The Binaryen builds took 1.766 and 1.778 ms. The five runner images occupy 1,225,373 bytes in addition to the shared runner. Neither executable totals nor image sizes include system libraries.

**Method.** We rotated eight deployments on CPU 3 of a shared Linux x86-64 machine with a warm file cache. Each pass used four warmups and 32 samples per program, or two warmups and 16 samples for batches. Times are geometric means of per-program medians and include process creation, stdout capture and exit. Every output must match Node, with the expected completion line for runners. Porffor emitted `cafÉ` instead of `café` on query, so the five matched apps exclude it. The chart uses the first pass. The compiler build used opt-level 0 for the Rust emitter crate to fit local memory. This does not change the wtime code generation flags. Compilation time is excluded. Scriptw used the working tree based on `999ae6f23` with source fingerprint `f5f07988a0e7`. Wtime x64 produced static commands. Porffor used Clang `-O3` and dynamic linking.

[Per-case results](assets/local-20261212/porffor-startup.csv) · [Raw samples, identities and scripts](assets/local-20261212/porffor-startup.json.xz) · [Reproduction](../../CONTRIBUTING.md#standalone-wasi-launch-comparison)

### Earlier ABI 135 link and JSON comparison

The full static PIE runner took **1.915 ms** for a single call with a runtime input, down from **1.992 ms** for the previous static runner. Porffor took **2.000 ms**. Scriptw won 10 of 17 cases, then 11 of 17 on repeat. Removing the largest win (`retained-objects`) leaves 1.915 versus 1.920 ms on the first pass, effectively a tie. On repeat, the same 16 cases took 2.399 versus 2.608 ms. The dynamic runner won only one and then two of the 17 cases.

![Full runner and standalone single-call launches versus Porffor Alpha 27](assets/local-20261212/porffor-abi135.svg)

Both runner builds execute the same `.swep` images. The [static PIE link](../../CONTRIBUTING.md#static-runner-for-linux-x86-64) includes libc and supports linked programs. It weighs 24,176,232 bytes stripped, compared with 23,204,344 for the dynamic build. ABI 135 standalone programs with proven scalar results no longer return an unused reference or initialize a GC heap. Bounded integer output uses a typed host import, avoiding linear memory for formatting. On Linux, checking small image files also reuses their original mapping. Single-call child CPU time fell from 0.668 to 0.625 ms for the full static runner. Porffor used 0.665 ms.

| Launch through exit, ms | Previous static | Dynamic | Static | WASI | Porffor | Static repeat | Porffor repeat |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Fixed input | 1.916 | 2.406 | 1.910 | 1.335 | 1.985 | 2.341 | 2.333 |
| Runtime input | 1.992 | 2.386 | 1.915 | 1.360 | 2.000 | 2.400 | 2.704 |
| 64 calls | 2.030 | 2.558 | 1.974 | 1.421 | 6.981 | 1.745 | 5.175 |
| Edge apps | 4.524 | 5.172 | 4.338 | 1.812 | 2.559 | 5.426 | 3.224 |
| Print control | 2.040 | 2.403 | 1.938 | 1.313 | 1.763 | 2.501 | 2.281 |

Standalone WASI commands won all 57 paired launches twice. With runtime inputs, Porffor took 1.47× as long for a single call and 4.91× as long for 64 calls on the first pass. The repeat ratios were 1.74× and 3.99×. These commands use the pinned wtime x64 AOT tool. The full runner loads a separate precompiled image on every launch.

#### Earlier standalone edge size

ABI 135 shares one primitive formatter and string quoting routine across JSON traversal paths. Pruned commands also reuse the compact-object fast path inside the builtin. With the same wtime `--opt-size` flag, the five paired executables shrank **30.2%**. The optional [Binaryen 133 pass](../../CONTRIBUTING.md#smaller-standalone-wasi-commands) reduced them by **41.8%** overall. The resulting 4,508,576 bytes are still 2.64× Porffor’s total. Each file includes its own runtime. Scriptw links statically and Porffor dynamically. All executable sizes count complete files and exclude system libraries.

![Launch time and complete executable size for the five matched edge applications](assets/local-20261212/porffor-abi135-edge.svg)

| Bytes | WASI Wasm | Default executable | Previous size build | Size build | Binaryen + size build | Porffor |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Fixed input, 17 | 3,149 | 193,936 | 184,416 | 184,416 | 184,416 | 3,658,488 |
| Runtime input, 17 | 8,710 | 212,832 | 197,632 | 197,632 | 196,832 | 3,663,848 |
| 64 calls, 17 | 9,424 | 213,808 | 198,560 | 198,560 | 197,792 | 3,677,360 |
| Edge apps, 5 | 2,431,518 | 5,636,040 | 7,751,992 | 5,411,520 | 4,508,576 | 1,708,488 |

For edge apps, the previous size build, new size build and Binaryen build took **1.818, 1.845 and 1.835 ms** respectively. On repeat they took **2.162, 2.077 and 2.080 ms**. The timing differences changed direction between passes. Smaller files are the consistent benefit. The five underlying Wasm modules shrank from 3,522,492 to 2,431,518 bytes before Binaryen, and to 1,802,334 bytes after it. The five runner images occupy 1,225,373 bytes plus a shared runner.

**Measurement.** We rotated eight deployments on CPU 3 on Linux x86-64 with a warm file cache. Each pass used four warmups and 32 samples per program, or two warmups and 16 samples for batches. Tables report geometric means of per-program medians. Host load varied, so compare builds within each pass. The two compiler fingerprints start with `82b792ec2f8b` (ABI 134) and `afa1dc800a64` (ABI 135). Both used the same compiler profile as the [earlier WASI comparison](#standalone-wasi-launch). Unchanged Wasm and native executables were reused only after checking hashes. Every launch was checked against Node 26.15.0 output, including the sampled input, and the runner completion line was checked separately. All Scriptw builds passed all 58 programs. Porffor returned `cafÉ` instead of `café` on query, so the CSV lists its failure and the paired numbers exclude it.

[Per-case results](assets/local-20261212/porffor-abi135.csv) · [Raw samples, identities and scripts](assets/local-20261212/porffor-abi135.json.xz) · [Reproduction](../../CONTRIBUTING.md#standalone-wasi-launch-comparison)

### Earlier ABI 134 deployment comparison

The standalone WASI commands won all **57 paired launches** against Alpha 27 on both passes. On a single runtime input, the full static runner cut the previous dynamic runner’s launch time by **18.2%**. Porffor still led that static runner by 2.0% on the first pass and 1.8% on repeat. The three columns below use the same JavaScript kernels and include process startup and exit.

![Single-call launches with two full Scriptw runners and standalone WASI compared to Porffor](assets/local-20261212/porffor-deployment.svg)

| Process time, ms | Previous runner | Dynamic runner | Static runner | WASI | WASI size build | Porffor | Porffor time / WASI, first and repeat |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Fixed input | 2.534 | 2.519 | 2.040 | 1.403 | 1.402 | 2.016 | 1.44× / 1.43× |
| Runtime input | 2.524 | 2.468 | 2.065 | 1.389 | 1.388 | 2.025 | 1.46× / 1.45× |
| 64 calls | 2.610 | 2.481 | 2.019 | 1.388 | 1.370 | 6.525 | 4.70× / 4.64× |
| Edge apps | 5.321 | 5.141 | 4.614 | 1.859 | 1.864 | 2.598 | 1.40× / 1.31× |
| Print control | 2.522 | 2.419 | 1.899 | 1.387 | 1.352 | 1.697 | 1.22× / 1.32× |

**Full runners.** Both current links load identical `.swep` files, including programs that require the shared runtime. The guarded stack cache now defers CPU discovery until more than 16 slots are needed. The [static PIE link](../../CONTRIBUTING.md#static-runner-for-linux-x86-64) uses packed relative relocations and increases the stripped runner from 23,657,728 to 24,629,672 bytes. For the 17 runtime inputs, child CPU time was 1.171 ms with the previous runner, 1.104 ms with the new dynamic link, 0.704 ms with the static link, 0.664 ms with Porffor and 0.126 ms with WASI. Repeated launch times were 2.371, 1.986, 1.951 and 1.349 ms for the current dynamic runner, static runner, Porffor and WASI respectively.

**Standalone size.** Scriptw now reconstructs the multiplier for number formatting from compact Ryū tables and removes unused local writes during WASI linking. The stdin top-three-product module fell from 476,793 to **430,454 bytes**, below the existing 451,157-byte Scriptc test limit. Wasmtime 47 produced the expected result. The size build below adds `--opt-size` to wtime’s x64 compilation. All three executable columns count the complete files excluding system libraries.

| Total bytes | Previous WASI Wasm | Current WASI Wasm | Previous executables | Current executables | Size build | Porffor |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Fixed input, 17 | 3,149 | 3,149 | 193,936 | 193,936 | 184,416 | 3,658,488 |
| Runtime input, 17 | 8,710 | 8,710 | 212,832 | 212,832 | 197,632 | 3,663,848 |
| 64 calls, 17 | 9,424 | 9,424 | 213,808 | 213,808 | 198,560 | 3,677,360 |
| Edge apps, 5 | 3,742,868 | 3,522,492 | 8,209,736 | 8,121,256 | 7,751,992 | 1,708,488 |

The five paired edge executables shrank **5.6%** with both changes and the size build. They still occupy **4.54×** the space of Porffor’s files. Each carries its own runtime. Their five speed images occupy 1,225,373 bytes before adding a full runner. The sixth app, query, passed on all Scriptw deployments. Porffor still returned `cafÉ` instead of `café`, so its timing is excluded.

**Measurement.** We built Scriptw `82b792ec2f8b` with the same compiler profile as the [previous WASI comparison](#standalone-wasi-launch). We rotated the six deployments on CPU 3, including the previous standard runner and the original Porffor native executables. Both passes used the same warmups, sample counts, correctness checks and geometric means of case medians described below. Each Scriptw deployment passed all 58 programs. We reused unchanged standalone files only after checking their Wasm and executable hashes. Host load varied between campaigns. Use the paired observations within this run to compare wall times.

[Per-case results](assets/local-20261212/porffor-deployment.csv) · [Raw samples, build identities and scripts](assets/local-20261212/porffor-deployment.json.xz) · [Reproduction](../../CONTRIBUTING.md#standalone-wasi-launch-comparison)

### Standalone WASI launch

The WASI command took **2.015 ms** for one call with a runtime input, against **4.003 ms** for Porffor and **5.419 ms** for the standard Scriptw runner. All three ran the same kernels with the same output checks. This measures the effect of packaging and launching each program as well as running its code.

![Standalone WASI commands and native Porffor executables across the 17 kernels](assets/local-20261212/porffor-wasi.svg)

| Launch through exit, ms | Scriptw runner | Scriptw WASI | Porffor | WASI wins | Porffor time / WASI time | Repeat wins | Repeat ratio |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Fixed input | 5.296 | 1.926 | 3.679 | 17/17 | 1.91× | 17/17 | 1.64× |
| Runtime input | 5.419 | 2.015 | 4.003 | 17/17 | 1.99× | 17/17 | 1.64× |
| 64 calls | 4.448 | 1.901 | 10.033 | 17/17 | 5.28× | 17/17 | 5.39× |
| Edge applications | 11.609 | 3.242 | 5.253 | 5/5 | 1.62× | 5/5 | 1.49× |
| Print control | 5.317 | 1.997 | 2.729 | 1/1 | 1.37× | 1/1 | 1.42× |

**Launch boundary.** Scriptw `f10b03f0769d` emitted Preview 1 Wasm with `build wasi`. The external [wtime AOT tool](https://github.com/mewhhaha/wtime/tree/dd42e745d32f1d63ec9139d58401c9d80f8826b3/tools/wtime-aot) precompiled each module with `--backend x64`. Each resulting static Linux executable contains its own entry point and WASI operations. It starts without loading an image into `scriptw-run`. The standard runner column reuses the images and runner from the [previous build](#bounded-loops-with-runtime-inputs). Porffor used the same `porf native -j1 -O3` executables as before. Those are dynamically linked PIEs. Wtime emits static, fixed-address executables. These deployment differences matter for startup. The release build used `--config profile.release.package.scriptw-aot-wasm.opt-level=0` for the producer crate to limit local build cost. Wtime’s code generator used its release build. No compilation or installation time is included.

**Deployment choice.** For existing images, the smallest change is rebuilding with [`standalone-only`](runtime-requirements.md#standalone-images). It cuts the runner from 23.66 MB to 8.70 MB, rejects linked images and showed little launch benefit. Linking the smaller runner statically in a five-case trial also left four losses against Porffor. Moving host operations into generated WASI adapters and precompiling the resulting module took more compiler work and adds a platform-specific build step. It cut single-call launch time by **2.69×** relative to the standard runner in this comparison. Applications that need a reusable host or a shared runtime can still use images.

**Programs and checks.** The compiler simplifies private loops under the same proofs as the standard runner. Each varying command reads the real clock, prints its seed and computes the result from that input. Each batch executes the 64-call outer loop. Fixed Scriptw outputs are precomputed. All 52 kernel and control commands matched the reference. We also exercised each of the 34 varying Wasm modules with all 16 possible seeds, checking all 544 results against Node while accepting only one byte per write.

**Edge applications.** Five of six qualified for timing. The query fixture exposed two different failures. Porffor printed `cafÉ` instead of `café`. Scriptw’s WASI command trapped on the malformed percent escape because pruning removed the `URIError` constructor. The same Wasm trapped on wtime and Wasmtime 47. Scriptw `0760b696cea8` keeps the constructor for URI codecs. The original query fixture then matched Node on both hosts. All **58/58** Scriptw commands now pass on wtime. All 57 timed Wasm files rebuilt byte for byte, so we retained their original samples and build IDs. The query has no paired time or win.

**Method.** We rotated all three executables and the case order on CPU 3 of a shared Ryzen 7 7800X3D under Linux. Wall time includes process creation, output capture and exit. The two standalone executables must match reference stdout exactly. The runner must also emit its normal completion line. The first run supplies the chart. Each run uses geometric means of case medians from 30 launches after four warmups, or 12 after two for batches. Wins count lower medians. For single calls with runtime inputs, child CPU time was 0.141 ms for WASI, 0.757 ms for Porffor and 1.381 ms for the runner.

| Total bytes per panel | Scriptw WASI modules | wtime executables | Porffor executables | Porffor bytes / wtime bytes |
| --- | ---: | ---: | ---: | ---: |
| Fixed input | 3,149 | 193,936 | 3,658,488 | 18.86× |
| Runtime input | 8,710 | 212,832 | 3,663,848 | 17.21× |
| 64 calls | 9,424 | 213,808 | 3,677,360 | 17.20× |
| Edge applications | 3,742,868 | 8,209,736 | 1,708,488 | 0.21× |

Each kernel panel counts 17 complete executables. The edge row counts five. The static commands are smaller on the kernels, but the five edge executables take **4.81×** as many bytes as Porffor’s. Each carries its own runtime. Totals exclude system libraries, build caches and intermediate Wasm. The Wasm module column shows an alternative shipping format requiring a host.

For runtime inputs, the standard deployment was 229,193 bytes of images plus a 23,657,728-byte runner. After `strip --strip-all` on both sets of standalone executables, wtime totaled **212,832 bytes** and Porffor **3,394,056 bytes**. We checked the stripped outputs separately. Timings use the original executables.

The host was shared. Single-call wall times changed on repeat to 1.608 ms for WASI, 2.637 ms for Porffor and 3.413 ms for the runner. Compare within each run. Both passes favored WASI for all 57 paired cases.

[Per-case results](assets/local-20261212/porffor-wasi.csv) · [Raw samples and scripts](assets/local-20261212/porffor-wasi.json.xz) · [Original sources and references](assets/local-20261212/porffor.json.xz) · [Reproduction](../../CONTRIBUTING.md#standalone-wasi-launch-comparison)

### Bounded loops with runtime inputs

With 64 calls per process, Scriptw went from 12.239 to **3.689 ms** and beat Porffor in **15 of 17** cases. With one call, Scriptw improved by **2.10×**, but Porffor was still **1.26×** faster overall. The print control shows how much process startup matters at this scale.

![Launch through exit on the optimized build against Porffor Alpha 27](assets/local-20261212/porffor-optimized.svg)

| Launch through exit, ms | Previous Scriptw | New Scriptw | Porffor | New Scriptw wins | Leader | Repeat wins | Repeat leader |
| --- | ---: | ---: | ---: | ---: | --- | ---: | --- |
| Fixed | 2.507 | 2.419 | 1.905 | 1/17 | Porffor 1.27× | 1/17 | Porffor 1.29× |
| Runtime input | 5.197 | 2.475 | 1.962 | 1/17 | Porffor 1.26× | 1/17 | Porffor 1.26× |
| 64 calls | 12.239 | 3.689 | 8.093 | 15/17 | Scriptw 2.19× | 17/17 | Scriptw 2.33× |
| Edge | 5.217 | 5.024 | 2.394 | 0/5 | Porffor 2.10× | 0/5 | Porffor 2.00× |
| Print control | 2.527 | 2.465 | 1.676 | 0/1 | Porffor 1.47× | 0/1 | Porffor 1.40× |

The first run supplies the chart and times. We interleaved all three executables on CPU 3, rotated the order and repeated the full run on the same binaries. Times are geometric means of case medians, including process startup and output capture. We used 30 samples after four warmups, or 12 after two warmups for batches. Wins count lower medians without a significance threshold. The host was shared. On the first run, child CPU time for the 64-call group was 8.240 ms before, 1.463 ms after and 4.807 ms for Porffor.

Scriptw improved on its previous build in all 17 runtime-input cases and all 17 batches in both runs. The largest gain was `retained-objects`, where the batch dropped from 239.15 to 4.30 ms. It was also the only single-call win over Porffor in both runs. Porffor won the first batch run on `join-empty-1024` and `numeric-loop-10000`. Both flipped on the repeat, though Porffor still used less CPU on those two.

**What changed.** The previous build loaded the shared runtime for all 17 changing inputs. The new one emits standalone Wasm for all 17 and their batches. It reads the clock once, computes the actual bound, and can replace a private loop with a formula, a short remainder loop or a sequence of integer operations. It can also compute array projections and UTF-16 lengths without allocating the underlying objects. The 64-call outer loop still runs. These programs reward algebraic simplification and say little about workloads that expose their intermediate objects. The fixed panel still measures printing precomputed answers.

We kept the [same programs, references and native executables](assets/local-20261212/porffor.json.xz). Both Scriptw builds passed all 58 cases. Porffor passed 57. The `edge-query` mismatch described below remains excluded from the head-to-head timings. An additional 1,088 executions of the new images matched Node 26.15.0 at each clock value from −16 through 15 milliseconds.

| Totals for 17 programs, bytes | New Wasm | Previous images | New images | With standard runner | With standalone-only runner | Porffor executables |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Fixed | 3,455 | 225,097 | 225,097 | 23,882,825 | 8,925,337 | 3,658,488 |
| Runtime input | 7,894 | 2,305,865 | 229,193 | 23,886,921 | 8,929,433 | 3,663,848 |
| 64 calls | 8,608 | 2,645,833 | 229,193 | 23,886,921 | 8,929,433 | 3,677,360 |

The main comparison used the standard stripped runner and `precompile --policy speed --native-only`. The new runner is 23,657,728 bytes. The optional [standalone-only build](runtime-requirements.md#standalone-images) is 8,700,240 bytes. It ran all 52 self-contained images and rejected the six linked ones. Each deployment total includes the runner once and excludes compilers and system libraries. The raw Wasm column is separate from the precompiled images.

**Remaining startup cost.** With the same 17 runtime-input images, the smaller runner took 2.5% less time in one run and 2.4% more on repeat. Its advantage is size. For one-shot launches, the 2.465 ms print control already exceeds Porffor’s 1.962 ms runtime-input average. Further loop simplification has little room to close that gap. Reusing the engine and prepared module across requests can amortize setup at the cost of a resident process. A faster cold path would require reducing module loading and instantiation work while retaining image validation.

The new local compiler has fingerprint `1a60ef49bbd1` and the previous one `1d2221b5f603`. We set Rust `profile.release.package.scriptw-aot-wasm.opt-level=0` for the new build to limit producer build cost. Both use the same Wasm speed policy. The compilation times below apply only to the earlier build. [Per-case results](assets/local-20261212/porffor-optimized.csv) · [Raw samples, checks, hashes and scripts](assets/local-20261212/porffor-optimized.json.xz) · [Reproduction](../../CONTRIBUTING.md#comparison-with-porffor)

### Earlier build before bounded loop optimization

![Launch through exit for fixed kernels, changing trip counts and batches of 64 calls](assets/local-20261212/porffor-native.svg)

| Launch through exit | Matched | Scriptw wins | Scriptw | Porffor | Porffor lead | Repeat lead |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Fixed inputs | 17/17 | 1 | 2.332 ms | 1.901 ms | 1.23× | 1.28× |
| Runtime inputs | 17/17 | 0 | 4.681 ms | 1.906 ms | 2.46× | 2.51× |
| 64 calls with runtime inputs | 17/17 | 4 | 7.884 ms | 5.578 ms | 1.41× | 1.43× |
| Edge workloads | 5/6 | 0 | 4.634 ms | 2.279 ms | 2.03× | 1.99× |

The first run supplies the chart and medians. A full repeat on the same binaries took longer on this shared host. Scriptw won five batches in the repeat. Three wins held in both runs, on `join-4096`, `join-small-1024` and `sort-reverse-512`. Counts use lower medians without a significance threshold. The startup control took 2.240 ms in Scriptw and 1.651 ms in Porffor.

### Inputs and correctness

- **Fixed.** Scriptw evaluated all [17 kernels](../../crates/scriptw-cli/tests/fixtures/v8_execution_hotpaths/manifest.json) during compilation. These runs measure how quickly it can return a known answer.
- **Runtime.** Each program adds `Date.now() % 16` to its main loop bound and prints that increment and its answer. Node 26.15.0 supplied exact reference output for each of the 16 inputs. Seeds vary independently between processes. Each engine saw at least ten different seeds per kernel in the primary single-launch sample.
- **Batched.** Each process calls one workload 64 times. Each input size occurs four times in a rotated order. The program prints the seed and a position-weighted checksum, checked against both Node and the individual reference results. This also changes how the loop receives its bound and how the result is printed. Dividing by 64 gives an amortized cost including startup.
- **Coverage.** Scriptw matched all 41 single-program references and all 17 batches. Porffor matched 40 and 17. On `edge-query`, the first differing byte was at offset 241. Lowercasing `CAFÉ` yielded `cafÉ` instead of `café`. Both timing runs excluded that pair. The [per-case CSV](assets/local-20261212/porffor.csv) retains every attempted case.

### Measurement and size

We used Linux x86-64 on CPU 3 of a Ryzen 7 7800X3D, a warm filesystem cache and one compilation job. Scriptw used `precompile --policy speed --native-only` and a stripped, separately built runner. Porffor used `porf native -j1 -O3` with Clang 23.1.5 and a `console.log(String(value))` print adapter. Compilation finished before launch timing. The harness rotated case and engine order, captured output through exit and checked every result, including the runner’s completion line. Each median uses 30 launches after four warmups, or 12 after two for batches. Group times are geometric means of case medians. The [raw data and harness](assets/local-20261212/porffor.json.xz) include both runs, child CPU time, sources, reference outputs, tool versions and hashes. The local build includes changes since `a52c0865a` and has source fingerprint `1d2221b5f603`.

| 17 separate programs | Scriptw images | Images + one runner | Porffor executables |
| --- | ---: | ---: | ---: |
| Fixed | 225,097 B | 23,873,369 B | 3,658,488 B |
| Runtime | 2,305,865 B | 25,954,137 B | 3,663,848 B |
| Batched | 2,645,833 B | 26,294,105 B | 3,677,360 B |

The stripped runner contributes 23,648,272 bytes once. Scriptw’s incremental images are smaller in all three groups. Porffor has the smaller complete deployment in each. These file totals exclude compilers and system libraries.

### Compilation

Across the 17 runtime-input programs, Scriptw produced its native-only image in **40.79 ms** and Porffor produced its executable in **2,736.40 ms** (67.1×, geometric mean of medians). Scriptw compiled faster in all 17 cases. Child CPU time was 24.17 ms versus 2,461.99 ms. Five of the 51 Scriptw builds took over half a second on this shared host. The wall-clock estimate uses only three samples per compiler and case.

Each compiler built the startup control once, then ran in a new process per program with a fresh output directory and alternating order. Scriptw uses a prebuilt runtime in the installed runner. Porffor invokes Clang and links a native executable. After each timed build, we verified the output and compared the artifact digest with the file used for launch measurements. All 102 matched. [Reproduction commands](../../CONTRIBUTING.md#comparison-with-porffor)

### What accounted for the losses

**Process startup.** Across the 17 runtime cases, child CPU time averaged 3.14 ms geometrically for Scriptw and 0.60 ms for Porffor. A separate instrumented Scriptw runner measured 1.236 ms of CPU to attach the runtime and program on the 10,000-iteration loop, then 0.108 ms to evaluate it. The fixed version spent 0.115 ms attaching and 0.006 ms evaluating. Even eliminating the entire attachment cost would leave a gap on this workload. A retained host can pay it once across requests. A single-launch improvement would need to reduce the code and metadata loaded eagerly while preserving every observable builtin.

**Build choices.** Building the runner separately kept compiler features out of the binary. Against a stripped runner linked with the compiler’s dependencies, median CPU time fell from 4.72 to 3.74 ms on the variable 10,000-iteration loop and from 5.34 to 4.30 ms on HTML in a separate probe. Packing relative relocations saved 130,968 bytes with mixed timing results. In an 11-case probe, `--standalone` alone gave mixed results. Adding `--policy size` reduced the 50,000-iteration image from 119,737 to 111,545 bytes and raised median launch time from 2.64 to 3.34 ms.

**Runtime work.** These are diagnostic source variations. None replace the scored programs.

| Probe | Original | Variation | Interpretation |
| --- | ---: | ---: | --- |
| Numeric loops, 10k / 50k | 114.49 / 440.58 µs | 46.70 / 88.46 µs | Passing the bound as a local argument helped both loops. A compiler needs proof that repeated reads of the outer binding are unobservable. |
| Empty / singleton / small join | 85.53 / 91.67 / 98.47 µs | 26.67 / 30.12 / 31.98 µs | The same change helped repeated joins. Mixed join slowed from 82.41 to 90.48 µs. |
| Integer, 64 calls | 27.57 ms | 3.92 ms | Multiplication is exact for this unsigned 32-bit state and constant before the final unsigned truncation. General `Math.imul` lowering must guard builtin identity and conversions. |
| Retained objects, 64 calls | 296.35 ms | 224.57 ms | Dropping the unread name saved 24%. Dropping the outer record as well reached 224.21 ms. Most cost remained in the workload with arrays. |
| Dynamic string, 64 calls | 8.26 ms | 7.01 ms | Summing lengths avoided concatenation for two known strings. |
| Objects, 64 calls | 2.55 ms | 3.51 ms | Splitting two fields into parallel arrays made this case slower. |

The argument probe covered all 17 runtime kernels with eight paired processes per version and 21 fresh executions after ten warmups. The four batch probes used six processes per version and five fresh evaluations after two warmups. Both report median execution times with code loaded, checked against the original outputs. These timings isolate opportunities and cannot be subtracted from the separate launch measurements.

## DD worker HTTP (2026-12-12)

This local comparison used [DD v0.1.18’s HTTP worker](https://github.com/mewhhaha/dd/blob/e3f6e0c/benchmarks/worker-http/worker.js) on Linux x86-64, a Ryzen 7 7800X3D and logical CPUs 4–7. All builds used the same bootstrap JavaScript, `dist` profile, embedded asset configuration and wtime at `dd42e745`. Each server deployed the worker with its own matching CLI. DD previously used Scriptw [`c58fba550`](https://github.com/mewhhaha/scriptw/commit/c58fba550ef93f7ae4874c423baeab5158ff754c) (ABI 128). [Preview 15](https://github.com/mewhhaha/scriptw/releases/tag/v0.1.0-preview.15) uses ABI 133. The local development build uses ABI 134.

### Compile-time layout inference

For a private literal, Scriptw checks the whole function before replacing the record with locals. Each field initializer still runs once, in order, even when its result is unused. Branches and loops can read those locals without allocating the object or looking up its properties. A possible escape, an earlier read of the binding or an unsupported use keeps the object intact.

When an object crosses a function boundary, the compiler compares fields read from the same binding with the ordered assignments in constructor bodies. The prediction selects a slot. The generated code checks that the receiver is an ordinary object, its live storage is array-backed and its shape is identical to the expected immutable shape. Aliases can change the object between reads. A shape mismatch, proxy or accessor follows normal JavaScript lookup.

**Focused measurements.** The [instruction counts](assets/local-20261212/layout-inference.csv) are medians per exported call in a retained Wasmtime instance. We checked each result during 20 warmups and five measured batches of 64 calls per build. The private record has two fields read from the input. The large record has 20 fields, and each read group sums four of them. The small object contains those four fields in reverse order. The direct loops repeat the reads 64 times. The final row uses a separate build of the same program with only the direct loop's receiver changed.

| Workload | Prior | Two-key prediction | Selected | Change vs. prior |
| --- | ---: | ---: | ---: | ---: |
| Private record, 128 loop iterations | 45,767 | 33,270 | 32,987 | −27.9% |
| Private record, 64 early returns | 111,181 | 130,580 | 112,653 | +1.3% |
| 64 calls with the predicted layout | 137,459 | 116,726 | 119,286 | −13.2% |
| 64 calls alternating two layouts | 154,114 | 143,746 | 127,042 | −17.6% |
| 64 calls with the smaller object | 151,597 | 151,598 | 115,638 | −23.7% |
| Direct loop over the large record | 133,347 | 106,475 | 109,292 | −18.0% |
| Direct loop over the smaller object | 106,530 | 141,283 | 106,530 | 0.0% |

The two-key prediction mistook the private record’s input for the large record. Renaming just those two input fields reduced the early-return penalty from 17.45% to 1.3%. We now require three distinct matching fields. A separate problem appeared when all four names matched an unrelated small object. Checking the existing inline slots first protects that case. The main program went from 95,855 to 96,744 bytes of Wasm. Its shared runtime stayed at 11,725,666 bytes.

The private function body shrank from 2,603 to 2,116 bytes, while the two functions with guarded reads grew by 1,372 bytes combined. In [12 additional paired runs](assets/local-20261212/layout-pairs.csv) with alternating build order, the median change in CPU cycles was −14.2% for the private loop, −9.1% for the predicted layout, −13.8% for alternating layouts and −18.6% for the direct loop over the large record. The early return used 1.3% more instructions in every pair. Its cycle count fell in five pairs and rose in seven (median +0.5%).

**DD results.** In this comparison, `prior` is the build with the [earlier object and JSON optimizations](#earlier-object-and-json-optimizations) below. The `optimized` build adds layout inference. Both use ABI 134 and the same compression settings. The bootstrap contains 253 guarded reads of constant slots, including 14 in `executeWorker` and five in `tryTakeDefaultResponseText`. Those counts describe generated code. The frequency of hits depends on the request. The two worker Wasm modules were byte-identical across these builds.

| Size in bytes | Prior | With inference | Difference |
| --- | ---: | ---: | ---: |
| Bootstrap Wasm | 14,796,257 | 14,808,700 | +12,443 |
| Native bootstrap before compression | 35,926,834 | 35,955,506 | +28,672 |
| Compressed bootstrap | 5,032,312 | 5,034,005 | +1,693 |
| Server | 60,764,616 | 60,811,336 | +46,720 |
| Deploy CLI | 40,908,264 | 40,954,600 | +46,336 |
| Packaged worker | 27,473 | 27,469 | −4 |

We repeated the [64-round HTTP comparison](assets/local-20261212/dd-layouts.csv) with the client on CPU 4 and servers on CPU 6. Each round rotated or reversed build order and verified the responses. Each route received 80 warmups, then 900 measured requests in each of the first 32 rounds and 1,600 in each of the last 32. We restarted the servers every eight rounds. Percentages are medians of the changes within each round. Instructions count user-space work on the JavaScript execution thread. CPU time sums all server threads.

| With inference | vs. prior | vs. preview 15 | vs. DD previous pin |
| --- | ---: | ---: | ---: |
| Text instructions | −1.68% | −18.12% | +10.02% |
| Text server CPU | −0.35% | −17.44% | +4.66% |
| Text p50 | −0.92% | −12.39% | +1.89% |
| JSON instructions | −0.44% | −35.82% | −27.18% |
| JSON server CPU | −0.04% | −23.86% | −8.20% |
| JSON p50 | +0.24% | −17.07% | −5.88% |
| Health check p50 | +0.56% | +0.81% | +2.21% |

Compared with the prior build, instructions fell in every round for both routes. Server CPU fell in 34 of 64 rounds for text and 32 of 64 for JSON. This run establishes a reduction in JavaScript work. Timing changes of this size were within the variation on the shared machine.

A [second comparison](assets/local-20261212/dd-layouts-paired.csv) paired the two ABI 134 builds on one logical CPU. Each group started both servers and the client on the same CPU and ran 16 pairs in balanced order, cycling through CPUs 6, 7, 4 and 5 twice. Each route received 80 warmups and 512 measured requests per batch. Instructions fell in all 128 pairs on each route (text −1.59%, JSON −0.45%). Text server CPU fell in 89 pairs (median −1.66%). JSON server CPU fell in 72 pairs (median −0.67%). Text and JSON p50 changed by −0.66% and −0.28%, respectively.

### Earlier object and JSON optimizations

In this earlier comparison, the first ABI 134 build (`prior` in the data below) passed packed arguments and results across eligible calls. The next build (`optimized`) specialized construction and property reads for large records and parsed repeated JSON records directly into ordinary objects. The [object layout experiments](#object-layout-experiments) compare these changes with other field access and parsing strategies.

The DD bootstrap program shrank from 14,820,195 to 14,796,257 bytes of Wasm. Together the two constructor bodies for `RequestContext` and `ResponseState` fell from 15,835 to 4,613 bytes. Static calls to the unpack helper across the program fell by 114. These counts include fallback branches.

| Size in bytes | DD previous pin | Preview 15 | Prior ABI 134 | Object and JSON optimizations |
| --- | ---: | ---: | ---: | ---: |
| Server | 63,242,168 | 67,331,400 | 60,761,800 | 60,764,616 |
| Deploy CLI | 43,632,744 | 44,404,968 | 40,899,688 | 40,908,264 |
| Native bootstrap before compression | 39,457,586 | 55,894,834 | 35,959,602 | 35,926,834 |
| Compressed bootstrap inside server | 5,141,465 | 8,100,287 | 5,035,960 | 5,032,312 |
| Packaged worker | 26,794 | 30,569 | 27,474 | 27,473 |

Compared with the prior build, the compressed bootstrap shrank by 3,648 bytes. The complete server grew by 2,816 bytes and the CLI grew by 8,576 bytes. Both ABI 134 builds use DD’s reversible x86-64 branch transform before zstd compression and reuse the embedded Intl data pack as a compression dictionary for the runtime. DD restores the bootstrap and verifies its SHA-256 digest on extraction.

**Warm HTTP requests.** We pinned the client to logical CPU 4 and the four servers to CPU 6. Only one server received requests at a time. We rotated and reversed build order and restarted all servers every eight rounds. The client verified each response over persistent HTTP/1.1 connections. Each route received 80 warmups followed by 900 requests per round for 32 rounds and 1,600 for another 32. The text route returns a constant string. The JSON route parses 128 rows, sums selected IDs and serializes the result.

The table reports median within-round percentage changes across 64 rounds. Server CPU sums thread CPU time per request. Hardware counters measure user-space instructions retired on the JavaScript execution thread. Latency includes the client and network stack. The Rust health check bypasses JavaScript. Scheduling delays on the shared host occasionally pushed even p50 past 1 ms. Treat p95 and small timing differences as inconclusive. [Per-round measurements](assets/local-20261212/dd-worker.csv)

| Object and JSON optimizations | vs. prior ABI 134 | vs. preview 15 | vs. DD previous pin |
| --- | ---: | ---: | ---: |
| Rust health check p50 | −2.0% | −0.2% | −1.8% |
| Text p50 | −0.8% | −7.9% | +6.5% |
| Text p95 | +5.8% | −1.1% | +14.3% |
| Text server CPU per request | +2.1% | −14.4% | +6.8% |
| Text instructions per request | −0.4% | −16.7% | +11.9% |
| JSON p50 | −7.4% | −16.2% | −5.0% |
| JSON p95 | −1.2% | −3.8% | −4.4% |
| JSON server CPU per request | −13.1% | −22.3% | −7.3% |
| JSON instructions per request | −31.6% | −35.5% | −26.9% |

Compared with the prior build, the JavaScript thread retired fewer instructions in 63 of 64 paired rounds for text and 64 for JSON. Server CPU was lower in 29 rounds for text and 58 for JSON.

**Fresh servers.** A separate [32-round run](assets/local-20261212/dd-worker-fresh.csv) used CPUs 4–7, one server at a time, 80 warmups and 1,600 requests per route. The new build used 16.4% less CPU per text request and 23.4% less per JSON request than preview 15. Compared with the prior ABI 134 build, the changes were −3.1% for text and −16.8% for JSON. Idle proportional set size (PSS) after the requests changed by −1.9% against the prior build, −9.1% against preview 15 and −5.4% against ABI 128.

**Text follow-up.** The 2.1% warm CPU increase against the prior build did not repeat on fresh servers. A [two-build check](assets/local-20261212/dd-worker-text.csv) paired 128 text batches in balanced order. Each group started both servers on the client’s logical CPU and ran 16 pairs, cycling through CPUs 6, 7, 4 and 5 twice. Each batch used 80 warmups and 512 measured requests. After the temporary filesystem filled during setup for one group, we restarted the whole check with disk-backed work directories. Only the complete run is included. Instructions fell in all 128 pairs (median −0.36%). Server CPU fell in 73 pairs (median −0.81%) and p50 changed by −0.28%. The CPU results across the three runs do not establish a consistent change for text.

The earlier [same-core](assets/local-20261212/dd-worker-same-core.csv) and [JSON-only](assets/local-20261212/dd-worker-json.csv) data compare the two builds preceding this experiment. Their optimized build is the prior ABI 134 build in the tables above.

### Object layout experiments

We changed three parts of the compiler and runtime. Record constructors share the receiver conversion and strict failure exit across ordered writes. Reads on larger objects can return a packed field after checking the live storage, cached shape and slot. The JSON parser can build a fresh object directly from up to four local values when the previous record’s keys match. The regular parser handles revivers and any unsupported fields. Both paths use the same object layout.

[Focused results](assets/local-20261212/object-experiments.csv) are medians of five batches of 64 calls after 20 warmups per exported function. Each variant ran in a separate process with the same Wasmtime optimization policy. We checked every return value. The counters include the retained call and result check, excluding compilation and warmup. Instruction counts were more repeatable than cycles on the shared machine.

The table shows changes against the prior compiler. Percentages measure instructions per call. Program and runtime sizes are raw Wasm bytes for the focused module. Each read loop visits 128 objects with keys in either a fixed or alternating order. The large-record loop reads four fields 64 times. The constructor loop creates 64 twenty-field objects with a frozen, empty prototype.

| Experiment | Program bytes | Runtime bytes | DD JSON loop | Fixed reads | Alternating reads | Large reads | Construction |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Share constructor fallback | −16,913 | 0 | 0.0% | 0.0% | 0.0% | 0.0% | −1.0% |
| Read array-backed fields directly | 0 | +49 | 0.0% | 0.0% | 0.0% | −2.1% | −0.3% |
| Inline one shape per site | −427 | 0 | −0.1% | −0.5% | +10.2% | 0.0% | 0.0% |
| Share all property reads | −3,459 | 0 | +2.5% | +9.5% | +11.8% | −7.1% | −1.3% |
| Shared reads with direct array access | −3,459 | +49 | +3.0% | +11.3% | +13.6% | −9.2% | −1.6% |
| Use a slot jump table | +84 | +257 | 0.0% | +0.6% | +0.7% | +0.2% | +0.1% |
| Use a balanced slot decision tree | +42 | +129 | +0.1% | +0.2% | +0.4% | +0.2% | +0.1% |
| Parse matching records directly | 0 | +2,879 | −34.2% | +0.3% | +0.3% | +0.2% | +0.1% |
| Limit retries and follow shape transitions | −16,913 | +2,918 | −32.1% | 0.0% | 0.0% | −2.1% | −1.2% |
| Selected changes with two recent layouts | −16,913 | +2,959 | −31.8% | 0.0% | 0.0% | −2.1% | −1.2% |

Sharing every read saved space but sent common two-field reads through the general helper. Inlining only one shape increased the cost of alternating layouts. Neither slot dispatch replacement reduced code size or instruction count.

**Parser misses.** The first version retried at every opening brace. When the last field was a fraction, that repeated work added 31.8% to the instruction count. The next version waited 15 objects before retrying and followed shape transitions from the empty object when the first key changed. The selected version also remembers a second layout. It verifies the complete key sequence before reusing that layout. For the most recent layout it can use the checks made while scanning the keys, followed by a length check. The first prototype required Latin-1 input. Both subsequent versions also accept UTF-16. The following cases parse 128 records per call.

| Input | First prototype | Limited retries | Two layouts |
| --- | ---: | ---: | ---: |
| Alternating key order with DD loop | +2.3% | −22.4% | −21.3% |
| Four immediate values | −48.2% | −45.0% | −44.3% |
| UTF-16 key | −0.1% | −43.9% | −43.6% |
| Last field is a string | +29.7% | +0.9% | −0.4% |
| Last field is fractional | +31.8% | +1.0% | −0.1% |
| Last field is a nested record | +27.8% | +2.1% | −0.9% |
| Last key alternates | +20.7% | +0.8% | −6.9% |

The direct path accepts one to four unescaped keys without intervening whitespace. Values can be booleans, null or nonnegative integers of up to nine digits. It validates the closing brace before publishing the object. On the DD input, 127 matching rows bypass a parser frame and a stored container box each. That removes 254 temporary allocations by construction. The returned array and objects remain independently mutable and garbage collected. These counts do not measure GC pauses.

## Wasm compilers (2026-12-12)

Both comparisons used precompiled modules on wtime `dd42e745` with speed optimization. Ratios below show **peer time divided by Scriptw time**. Above 1× favors Scriptw. Win counts include only programs producing matching output. Launch includes process startup. A fresh tenant includes setup, instantiation and execution with code already loaded. Execution alone starts at entry.

| Compiler and inputs | Matched | Scriptw launch wins · ratio | Fresh tenant | Execution |
| --- | ---: | ---: | ---: | ---: |
| Porffor 0.61.13, runtime | 13/17 | 3 · 0.70× | 9 · 2.24× | 9 · 4.50× |
| Scriptc 0.5.2, runtime | 17/17 | 1 · 0.68× | 11 · 1.16× | 12 · 2.03× |
| Porffor 0.61.13, fixed | 13/17 | 10 · 1.26× | 13 · 16.87× | 13 · 711× |
| Scriptc 0.5.2, fixed | 17/17 | 14 · 1.19× | 17 · 11.49× | 17 · 449× |

The large fixed-input execution ratios reflect Scriptw printing precomputed answers. Use the runtime rows for actual loop work.

### Porffor 0.61.13 on wtime

![Earlier Wasm compiler comparison with runtime inputs](assets/local-20261212/porffor-wasm-runtime.svg)

On runtime inputs, Scriptw took 5.087 ms per launch against 3.583 ms, 167.54 µs per fresh tenant against 374.84 µs and 69.69 µs in execution against 313.69 µs. The four execution losses were the 10k and 50k numeric loops (about 7× slower), mixed join and sorted input (about 1.5× slower). The shared host measured 30 launches after four warmups, then eight processes with 21 fresh tenants after ten warmups each. We used the median of process medians for each loaded case.

With both fixed and runtime inputs, Porffor produced incorrect output on `integer`, `join-1024` and `join-4096` and threw on `retained-objects`. HTML and router produced incorrect output, middleware threw, and the host could not compile JSON API, nested result or query. No edge pair qualified. [Fixed-input chart](assets/local-20261212/porffor-wasm-fixed.svg) · [Per-case timings and exclusions](assets/local-20261212/porffor.csv)

### Scriptc 0.5.2 on wtime

[Scriptc 0.5.2](https://www.npmjs.com/package/scriptc/v/0.5.2) with the matching WASI runtime passed 40 of 41 cases. The nested-result fixture failed on a dynamic end index for `slice`. Scriptw lost all five matched edge launches and won all five fresh-tenant and execution comparisons. Its 17 variable-input Wasm files totaled 382,177 bytes, or **12,107,843 bytes** including one shared runtime, against **7,989,381 bytes** for Scriptc’s separate WASI modules. [All timings, sizes and raw data](assets/local-20261212/scriptc-kernels.md)

![Scriptc and Scriptw on fixed and runtime inputs](assets/local-20261212/scriptc-kernels.svg)

## Compiler performance (2026-12-11)

This local comparison used the same precompiled Wasm host on Linux, with one CPU on a Ryzen 7 7800X3D. The baseline was [Scriptw at `b6e2685c1`](https://github.com/mewhhaha/scriptw/commit/b6e2685c1bbc1ad5645882793a4166d4bf72d517). The optimized build used scalar replacement and compile-time evaluation of proven loop results. Both builds used wtime `c994c4b2`, before preview 15 integrated DD’s wtime and ICU revisions.

The compiler could determine the final output of all [17 fixed-input programs](../../crates/scriptw-cli/tests/fixtures/v8_execution_hotpaths/manifest.json) from their source. These include arithmetic, numeric sorts, string joins and sums over private records. The emitted programs print the result directly. All 17 validated without GC allocation instructions or a shared runtime dependency. Their combined Wasm size fell from **342,182 to 3,455 bytes**.

| Geometric mean across 17 programs | Baseline | Optimized | Baseline ÷ optimized |
| --- | ---: | ---: | ---: |
| Execution alone | 35.66 µs | 0.362 µs | 98.5× |
| Fresh Store setup and execution | 110.51 µs | 9.96 µs | 11.1× |
| Program Wasm | 19,962 B | 203 B | 98.2× |
| Precompiled image including portable Wasm | 140,668 B | 13,404 B | 10.5× |

**Runtime inputs.** Three separate programs passed changing values into functions. One computed a squared distance, one read and reused fields from a mutable input, and one returned the object to its caller. The first two could keep private fields in locals. The third retained the allocation and produced identical Wasm. Across these three, geometric mean execution time fell from 2.180 to 2.052 ms and program Wasm from 20,867 to 19,646 bytes, a ratio of 1.06× for each.

**Method.** The host loaded each image before timing. Execution measured `EmbeddedInstance::evaluate`. The longer interval also included creating a fresh Store, preparing host bindings and instantiating the program. Both exclude compilation, process launch, image loading and Store teardown. Sizes exclude the host and any separately shared runtime. Each round checked exact output and took the median of 81 measurements after 20 warmups. We used the median across six interleaved rounds per fixed-input program and 18 per runtime-input program, then calculated geometric means within each group. [Per-program medians and sizes (CSV)](assets/local-20261211/measurements.csv)

## Native cold start and edge (2026-12-12)

On six [edge fixtures](../../crates/scriptw-cli/tests/fixtures/edge_rendering), the local ABI 134 build took **3.47 ms** from launch to exit with `scriptw-run` against **21.40 ms** for Node 26.15.0 (V8 14.6.202.34-node.58). These are geometric means of workload medians. Node took **6.17×** as long as `scriptw-run` and **5.36×** as long as `scriptw run`. With code loaded, Scriptw took less time to create a tenant and run the program in **6 of 6** workloads. Warm `run()` calls favored Scriptw in **5 of 6** against Node classic and **5 of 6** against CommonJS.

![Median edge latency from launch, with a fresh tenant and after warmup](assets/local-20261212/edge-latency.svg)

All three panels used CPU 7 of a Ryzen 7 7800X3D on Linux, with a warm file cache and Node’s disk compile cache disabled. One-minute host load at panel boundaries ranged from 15.7 to 19.3. Other work on this host can affect elapsed time, so compare engines within this run. [Raw samples, build fingerprints and measurement details](assets/local-20261212/edge-measurements.json.xz)

### Launch and peak memory

Scriptw ran `--standalone --native-only` speed images compiled ahead of time. Node ran CommonJS source with a `print` shim. The compiler folded the fixed numeric and string controls to constant results. Those rows measure startup and output. Each row gives the median of 27 launch-to-exit timings after 4 warmups, rotating and reversing the engine order. The harness captured stdout and checked every result byte for byte, including Scriptw’s completion line. Peak RSS uses `wait4` on the first 15 measured launches.

| Workload | `scriptw-run` · ms | `scriptw run` · ms | Node · ms | Runner RSS · MiB | Node RSS · MiB | Speed / size image · B |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| empty | 1.199 | 1.268 | 19.658 | 6.54 | 55.34 | 13,241 / — |
| startup | 1.235 | 1.299 | 21.199 | 6.53 | 60.91 | 13,241 / 13,241 |
| numeric-loop-50000 | 1.250 | 1.163 | 22.033 | 6.53 | 66.47 | 13,241 / 13,241 |
| dynamic-string-4096 | 1.139 | 1.254 | 21.344 | 6.51 | 61.58 | 13,241 / 13,241 |
| html | 3.803 | 4.290 | 22.681 | 10.91 | 61.52 | 242,617 / 209,849 |
| json-api | 3.479 | 3.849 | 21.355 | 11.06 | 61.12 | 283,577 / 242,617 |
| middleware | 2.948 | 3.532 | 20.713 | 10.80 | 60.75 | 320,441 / 263,097 |
| nested-result | 3.668 | 4.332 | 22.440 | 10.95 | 61.56 | 324,537 / 271,289 |
| query | 3.654 | 3.793 | 20.781 | 10.93 | 61.05 | 279,481 / 213,945 |
| router | 3.333 | 4.206 | 20.536 | 10.54 | 60.89 | 373,689 / 299,961 |

The stripped Linux x86-64 binaries were 23,648,272 B for `scriptw-run` (separate release build) and 105,741,960 B for `scriptw` (built jointly with the runner). The six edge programs totaled 1,824,342 B as speed images and 1,500,758 B as size images. The portable program modules totaled 378,287 B by default and 514,681 B with `--standalone`. Both figures exclude the shared 11,725,666 B runtime sidecar.

### Fresh tenants with loaded code

Each engine ran 7 fresh processes. Each process measured 21 fresh tenants after 5 Scriptw or 80 V8 warmups, with output checks outside the timer. The Scriptw host used `runtime_precompiled` with prepared linkage and `on-demand` allocation. For each process, we summed the median times for Store and linker setup, registration, instantiation and execution, excluding diagnostic memory snapshots. For Node, we summed context creation and execution of a compiled `vm.Script` for each tenant before taking the process median. The table shows medians across the seven processes. Execution columns isolate the first run in each tenant.

| Workload · µs | Scriptw fresh Store | Node fresh context | Scriptw execution | Node execution |
| --- | ---: | ---: | ---: | ---: |
| html | 483.27 | 1076.86 | 402.94 | 717.47 |
| json-api | 281.14 | 530.70 | 196.03 | 226.53 |
| middleware | 203.64 | 492.48 | 117.44 | 113.62 |
| nested-result | 292.64 | 462.52 | 211.10 | 226.31 |
| query | 306.70 | 736.96 | 230.83 | 466.01 |
| router | 201.06 | 444.31 | 118.14 | 137.84 |
| Geomean | 281.66 | 591.03 | 194.05 | 253.98 |

### Warm execution on one CPU

Each of 24 interleaved rounds per engine and workload used a fresh process. The harness warmed `run()` 50 times and measured 500 calls between two print markers using Linux socket timestamps. It serialized the final result outside that interval and verified every output byte against Node. Classic mode used `vm.runInThisContext`. CommonJS ran the same loop in a `.cjs` file.

| Workload · µs per call | Scriptw | Node classic | Node CommonJS |
| --- | ---: | ---: | ---: |
| html | 176.33 | 345.04 | 345.63 |
| json-api | 58.33 | 77.33 | 80.35 |
| middleware | 17.10 | 11.36 | 12.16 |
| nested-result | 77.17 | 85.51 | 88.01 |
| query | 101.72 | 125.05 | 127.07 |
| router | 24.14 | 29.99 | 32.03 |
| Geomean | 56.73 | 67.81 | 70.33 |

## Native cold start and edge (2026-12-04, preview 12)

Precompiled Scriptw (`scriptw-run` on `--standalone --native-only` speed images) completed all six edge workloads from process launch with a **6.13× geometric mean speedup** over Node 26.13.1 (V8 14.6.202.34-node.40; **5.30×** with the full `scriptw` CLI, and **6.22×** against Node 24.19.0). With code already loaded (`on-demand` Store allocation with prepared tenant linkage reuse), Scriptw won **all 6 of 6** fresh-tenant edge runs (**1.75×** geomean, **382.74 µs** vs **670.09 µs**, and **1.86×** vs Node 24) and took first execution alone (**248.11 µs** vs **287.59 µs**, **1.16×**). In 1-CPU warm steady-state execution (`run()`, 50 warmups / 500 timed calls on CPU 7), Scriptw reached **48.19 µs** geomean — **0.832×** Node 26 classic (**1.20×** faster, **5 of 6** wins) and **0.788×** Node 26 CommonJS (**1.27×** faster, **5 of 6** wins).

![Process launch, fresh tenant and warm execution medians on six edge workloads (2026-12-04, preview 12)](assets/local-20261204-p12/edge-latency.svg)

### Process launch, footprint, and Peak RSS (2026-12-04, preview 12)

Each fresh-process timing ran from launch through exit with stdout capture and byte-exact verification on CPU 7 (27 interleaved rounds after 4 warmups, rotated and reversed engine order; Ryzen 7 7800X3D, warm file cache, host loadavg 4.5–5.3 during Panels A, B, and 1-CPU pinned Panel C). Node ran with `NODE_DISABLE_COMPILE_CACHE=1` and ordinary flags. Peak RSS is the median of 15 `vfork` + `wait4` (`ru_maxrss`) launches. Stripped Linux x86-64 release binaries are **52.80 MB** for standalone `scriptw-run` (`52,800,384 B`) and **166.18 MB** for `scriptw` (`166,184,184 B`).

| Workload | `scriptw-run` · ms | `scriptw run` · ms | Node 26 · ms | Node 24 · ms | `scriptw-run` RSS · MiB | Node 26 RSS · MiB | `--standalone --native-only` spd / size `.swep` · B |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| empty | **1.288** | 1.451 | 15.983 | 15.634 | **4.62** | 48.48 | 13,197 / — |
| startup | **1.344** | 1.465 | 17.799 | 17.970 | **4.69** | 50.24 | 13,197 / 13,197 |
| numeric-loop-50000 | **2.671** | 3.157 | 19.455 | 20.130 | **10.25** | 54.86 | 107,405 / 103,309 |
| dynamic-string-4096 | **3.046** | 3.527 | 21.512 | 22.030 | **10.24** | 50.90 | 107,405 / 107,405 |
| html | **3.061** | 3.465 | 19.556 | 18.443 | **9.62** | 49.00 | 193,421 / 177,037 |
| json-api | **2.919** | 3.466 | 17.894 | 18.114 | **11.46** | 50.64 | 226,189 / 201,613 |
| middleware | **2.831** | 3.310 | 17.311 | 18.037 | **11.06** | 48.60 | 205,709 / 185,229 |
| nested-result | **3.028** | 3.493 | 18.416 | 18.472 | **9.43** | 48.83 | 275,341 / 238,477 |
| query | **3.291** | 4.000 | 19.670 | 21.239 | **9.32** | 48.87 | 209,805 / 185,229 |
| router | **3.451** | 3.758 | 20.969 | 21.274 | **9.18** | 48.68 | 205,709 / 185,229 |

Whole-program sloppy legacy reflection elision, stable global direct typed calls, and prepared tenant linkage reuse reduced `empty` Peak RSS to **4.62 MiB** (**10.5×** lower than Node 26), dropped four of six edge workloads below **10 MiB** (**9.18–9.62 MiB**), shrank combined 6-edge portable `P.wasm` from `429,650 B` to **411,729 B**, and shrank combined 6-edge `--native-only` images to **1,316,174 B** (speed) and **1,172,814 B** (size, **−57.3 KiB** vs preview 11). All six edge programs and `startup` emitted `fb = 0`, and `empty.js` remained **125 B** of portable Wasm.

### Loaded code: fresh tenant and first execution (2026-12-04, preview 12)

Both engines started with the program already attached to Scriptw’s `Engine` (`runtime_precompiled`, `SCRIPTW_PRECOMPILED_STORE_ALLOCATION=on-demand` with prepared tenant linkage) or compiled as a V8 `vm.Script`. Each cell is the median of 7 fresh processes on CPU 7, with 21 measured tenants per process after 5 Scriptw or 80 V8 warmups, checking exact output bytes outside the timer. Scriptw fresh-tenant times sum the four real tenant phases (`state_linker + register + instantiate + execution`), excluding `runtime_precompiled`’s diagnostic `/proc` residency snapshots.

| Edge workload · µs | Scriptw fresh Store | Node 26 fresh context | Node 24 fresh context | Scriptw 1st execution | Node 26 1st execution |
| --- | ---: | ---: | ---: | ---: | ---: |
| html | **555.07** | 1151.73 | 1131.76 | **426.06** | 777.25 |
| json-api | **383.25** | 542.58 | 590.52 | 256.94 | **237.07** |
| middleware | **283.58** | 540.45 | 544.87 | 152.09 | **141.84** |
| nested-result | **435.51** | 560.51 | 681.98 | 308.76 | **260.43** |
| query | **413.53** | 843.14 | 913.60 | **288.20** | 504.03 |
| router | **289.37** | 567.24 | 581.12 | **157.46** | 164.93 |
| **Geomean** | **382.74** | 670.09 | 713.42 | **248.11** | 287.59 |

### Warm steady-state execution (`run()`, 2026-12-04, preview 12)

Each process warmed up `run()` 50 times and timed 500 consecutive `run()` calls in-process, verifying the final serialized JSON output byte-for-byte against Node on every round (24 interleaved rounds per regime). **1-CPU pinned** ran on CPU 7 at host loadavg `5.3 → 5.2`. During the **unpinned multi-core** phase immediately after, an external host CPU burst raised loadavg from `5.2` to `39.8`, roughly doubling absolute wall-clock times for both engines; both regimes are reported verbatim from the same dataset.

| Edge workload · µs/op | 1-CPU Scriptw | 1-CPU Node 26 classic | 1-CPU Node 26 CJS | 1-CPU vs classic / CJS | Unpinned Scriptw* | Unpinned Node 26 classic* | Unpinned Node 26 CJS* |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| html | **112.28** | 279.38 | 277.34 | **0.402×** / **0.405×** | **233.88** | 561.96 | 625.43 |
| json-api | **49.05** | 68.12 | 64.24 | **0.720×** / **0.764×** | **103.36** | 110.79 | 111.25 |
| middleware | 20.48 | **9.91** | **12.60** | 2.067× / 1.625× | 43.72 | **16.67** | **19.53** |
| nested-result | **57.96** | 75.25 | 73.75 | **0.770×** / **0.786×** | **127.74** | 131.91 | **120.19** |
| query | **78.02** | 100.27 | 99.87 | **0.778×** / **0.781×** | **165.76** | 275.73 | 209.83 |
| router | **24.56** | 26.48 | 31.67 | **0.927×** / **0.775×** | 54.69 | **38.89** | **35.33** |
| **Geomean** | **48.19** | 57.90 | 61.17 | **0.832×** / **0.788×** | **103.42** | 106.61 | **103.24** |

## Native cold start and edge (2026-12-04, preview 11)

Precompiled Scriptw (`scriptw-run` on `--native-only` speed images) completed all six edge workloads under 3 ms from process launch, with a **6.18× geometric mean speedup** over Node 26.13.1 (V8 14.6.202.34-node.40; **5.52×** with the full `scriptw` CLI, and **6.11×** against Node 24.19.0). With code already loaded, Scriptw won **all 6 of 6** fresh-tenant edge runs (**1.57×** geomean, **283.02 µs** vs **443.95 µs**), and took the geomean on first execution alone (**171.71 µs** vs **184.77 µs**). In 1-CPU warm steady-state execution (`run()`, 50 warmups / 500 timed calls), Scriptw reached **49.50 µs** geomean — **0.888×** Node 26 classic (**1.13×** faster; **4 of 6** wins plus a 0.04 µs virtual tie on `router`) and **0.871×** Node 26 CommonJS (**1.15×** faster; **5 of 6** wins).

![Process launch, fresh tenant and warm execution medians on six edge workloads (2026-12-04)](assets/local-20261204/edge-latency.svg)

### Process launch, footprint, and Peak RSS (2026-12-04)

Each fresh-process timing ran from launch through exit with stdout capture and byte-exact verification on CPU 6 (27 interleaved rounds after 4 warmups, rotated and reversed engine order; Ryzen 7 7800X3D, warm file cache, host loadavg 8.2 → 4.1 during the run). Node ran with `NODE_DISABLE_COMPILE_CACHE=1` and ordinary flags. Peak RSS is the median of 15 `vfork` + `wait4` (`ru_maxrss`) launches. Stripped Linux x86-64 release binaries are **53.29 MB** for standalone `scriptw-run` (`53,293,552 B`) and **166.88 MB** for `scriptw` (`166,878,840 B`).

| Workload | `scriptw-run` · ms | `scriptw run` · ms | Node 26 · ms | Node 24 · ms | `scriptw-run` RSS · MiB | Node 26 RSS · MiB | `--native-only` spd / size `.swep` · B |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| empty | **1.213** | 1.316 | 15.086 | 14.409 | **6.29** | 48.42 | 13,197 / — |
| startup | **1.211** | 1.355 | 17.075 | 16.458 | **6.34** | 50.15 | 13,197 / 13,197 |
| numeric-loop-50000 | **2.785** | 2.849 | 19.096 | 18.449 | **9.94** | 56.55 | 107,405 / 103,309 |
| dynamic-string-4096 | **2.503** | 2.722 | 17.560 | 17.663 | **9.79** | 50.91 | 107,405 / 103,309 |
| html | **2.987** | 3.314 | 18.238 | 17.296 | **11.10** | 50.91 | 201,613 / 185,229 |
| json-api | **2.838** | 3.217 | 17.206 | 17.514 | **11.04** | 50.63 | 234,381 / 205,709 |
| middleware | **2.767** | 3.084 | 17.258 | 17.323 | **10.80** | 50.38 | 213,901 / 193,421 |
| nested-result | **2.809** | 3.244 | 17.034 | 16.942 | **11.00** | 50.61 | 283,533 / 250,765 |
| query | **2.869** | 3.230 | 18.088 | 17.833 | **11.05** | 50.67 | 226,189 / 201,613 |
| router | **2.908** | 3.148 | 18.335 | 18.021 | **10.77** | 50.49 | 213,901 / 193,421 |

Replacing eager legacy activation frame allocation at Store bootstrap with a lazy depth stack reduced edge Peak RSS by **1.2–1.9 MiB** compared with `v0.1.0-preview.10` (down to **10.77–11.10 MiB**). All six edge programs emitted zero `$builtin-fallback` twins (`fb = 0`), `empty.js` emitted **125 B** of portable Wasm, and total 6-edge `--policy size --native-only` images occupied **1,230,158 B** (**1,373,518 B** under speed policy).

### Loaded code: fresh tenant and first execution (2026-12-04)

Both engines started with the program already attached to Scriptw’s `Engine` (`runtime_precompiled`) or compiled as a V8 `vm.Script`. Each cell is the median of 7 fresh processes on CPU 6, with 21 measured tenants per process after 5 Scriptw or 80 V8 warmups, checking exact output bytes outside the timer. Scriptw fresh-tenant times sum the four real tenant phases (`state_linker + register + instantiate + execution`), excluding `runtime_precompiled`’s two diagnostic `/proc` residency snapshots (the full raw rows including diagnostic snapshots are retained in `measurements.json.xz`).

| Edge workload · µs | Scriptw fresh Store | Node 26 fresh context | Node 24 fresh context | Scriptw 1st execution | Node 26 1st execution |
| --- | ---: | ---: | ---: | ---: | ---: |
| html | **375.74** | 710.23 | 678.71 | **274.22** | 447.76 |
| json-api | **371.54** | 521.88 | 381.89 | 237.80 | **228.28** |
| middleware | **202.64** | 346.43 | 349.19 | 98.77 | **87.47** |
| nested-result | **307.71** | 354.82 | 416.87 | 203.23 | **164.73** |
| query | **290.28** | 487.07 | 553.74 | **189.98** | 292.35 |
| router | **203.39** | 345.02 | 343.76 | 103.09 | **92.42** |
| **Geomean** | **283.02** | 443.95 | 439.24 | **171.71** | 184.77 |

### Warm steady-state execution (`run()`, 2026-12-04)

Each process warmed up `run()` 50 times and timed 500 consecutive `run()` calls in-process, verifying the final serialized JSON output byte-for-byte against Node on every round (24 interleaved rounds per regime). We report both **1-CPU pinned** (matching single-vCPU edge containers) and **unpinned multi-core** (where V8’s background TurboFan threads compile concurrently on additional cores during warmup):

| Edge workload · µs/op | 1-CPU Scriptw | 1-CPU Node 26 classic | 1-CPU Node 26 CJS | 1-CPU vs classic / CJS | Unpinned Scriptw | Unpinned Node 26 classic | Unpinned Node 26 CJS |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| html | **118.19** | 272.63 | 272.36 | **0.434×** / **0.434×** | **121.71** | 258.78 | 261.38 |
| json-api | **50.35** | 65.03 | 62.92 | **0.774×** / **0.800×** | 53.19 | **51.53** | **50.16** |
| middleware | 19.87 | **9.20** | **10.94** | 2.159× / 1.817× | 20.52 | **8.51** | **8.54** |
| nested-result | **61.63** | 75.03 | 71.87 | **0.821×** / **0.858×** | 63.91 | **57.82** | **56.14** |
| query | **81.70** | 99.10 | 96.52 | **0.824×** / **0.846×** | **84.44** | 91.34 | 89.75 |
| router | 24.69 | **24.65** | 25.83 | 1.002× / **0.956×** | 26.12 | **13.29** | **14.03** |
| **Geomean** | **49.50** | 55.71 | 56.80 | **0.888×** / **0.871×** | 51.53 | **44.69** | **44.64** |

## Native cold start and edge (2026-12-03)

Precompiled Scriptw (`scriptw-run` on `--native-only` speed images) completed all six edge workloads faster than Node 26.13.1 (V8 14.6.202.34-node.40) from process launch, with a **6.38× geometric mean speedup** (**5.61×** with the full `scriptw` CLI, and **6.14×** against Node 24.19.0). With code already loaded, Scriptw led on **5 of 6** fresh-tenant edge runs (**1.42×** geomean). In 1-CPU warm steady-state execution (`run()`, 50 warmups / 500 timed calls), Scriptw reached **0.965×** Node 26 classic (**4 of 6** wins) and **0.950×** Node 26 CommonJS (**5 of 6** wins).

![Process launch, fresh tenant and warm execution medians on six edge workloads (2026-12-03)](assets/local-20261203/edge-latency.svg)

### Process launch, footprint, and Peak RSS

Each fresh-process timing ran from launch through exit with stdout capture and byte-exact verification on CPU 6 (27 interleaved rounds after 4 warmups, rotated and reversed engine order; Ryzen 7 7800X3D, warm file cache, host loadavg 9.8–11.9 during the run). Node ran with `NODE_DISABLE_COMPILE_CACHE=1` and ordinary flags. Peak RSS is the median of 15 `vfork` + `wait4` (`ru_maxrss`) launches. Stripped Linux x86-64 release binaries are **53.23 MB** for standalone `scriptw-run` (`53,228,016 B`) and **166.43 MB** for `scriptw` (`166,429,416 B`).

| Workload | `scriptw-run` · ms | `scriptw run` · ms | Node 26 · ms | Node 24 · ms | `scriptw-run` RSS · MiB | Node 26 RSS · MiB | `--native-only` spd / size `.swep` · B |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| empty | **1.543** | 1.759 | 19.491 | 18.987 | **6.30** | 48.29 | 13,197 / — |
| startup | **1.505** | 1.741 | 20.911 | 21.696 | **6.35** | 49.95 | 13,197 / 13,197 |
| numeric-loop-50000 | **3.852** | 3.794 | 27.354 | 26.957 | **11.09** | 56.42 | 107,405 / 103,309 |
| dynamic-string-4096 | **3.412** | 4.243 | 23.715 | 22.522 | **11.11** | 50.83 | 111,501 / 107,405 |
| html | **3.561** | 3.851 | 22.299 | 20.732 | **12.96** | 50.66 | 209,805 / 193,421 |
| json-api | **3.189** | 3.782 | 20.214 | 19.049 | **12.99** | 50.54 | 230,285 / 205,709 |
| middleware | **2.818** | 3.256 | 18.800 | 18.486 | **12.08** | 50.27 | 217,997 / 201,613 |
| nested-result | **3.443** | 3.795 | 20.970 | 20.152 | **12.21** | 50.54 | 246,669 / 217,997 |
| query | **3.110** | 3.589 | 19.849 | 19.188 | **12.35** | 50.44 | 230,285 / 205,709 |
| router | **3.178** | 3.640 | 20.805 | 20.644 | **12.28** | 50.23 | 217,997 / 201,613 |

All six edge programs emitted zero `$builtin-fallback` twins (`fb = 0`), `empty.js` emitted **125 B** of portable Wasm, and total 6-edge `--policy size --native-only` images occupied **1,226,062 B** (**1,353,038 B** under speed policy).

### Loaded code: fresh tenant and first execution

Both engines started with the program already attached to Scriptw’s `Engine` (`runtime_precompiled`) or compiled as a V8 `vm.Script`. Each cell is the median of 7 fresh processes on CPU 6, with 21 measured tenants per process after 5 Scriptw or 80 V8 warmups, checking exact output bytes outside the timer. Scriptw fresh-tenant times sum the four real tenant phases (`state_linker + register + instantiate + execution`), excluding `runtime_precompiled`’s two diagnostic `/proc` residency snapshots (the full raw rows including diagnostic snapshots are retained in `measurements.json.xz`).

| Edge workload · µs | Scriptw fresh Store | Node 26 fresh context | Node 24 fresh context | Scriptw 1st execution | Node 26 1st execution |
| --- | ---: | ---: | ---: | ---: | ---: |
| html | **435.75** | 889.62 | 847.48 | **331.52** | 613.59 |
| json-api | **459.66** | 511.24 | 591.98 | 318.10 | **219.58** |
| middleware | **342.23** | 520.29 | 541.78 | 201.47 | **130.15** |
| nested-result | 583.56 | **572.26** | 705.62 | 433.97 | **262.70** |
| query | **488.99** | 811.22 | 930.78 | **348.70** | 482.47 |
| router | **256.68** | 368.80 | 381.38 | 150.52 | **107.69** |
| **Geomean** | **413.80** | 586.04 | 642.19 | 280.20 | **249.17** |

### Warm steady-state execution (`run()`)

Each process warmed up `run()` 50 times and timed 500 consecutive `run()` calls in-process, verifying the final serialized JSON output byte-for-byte against Node on every round (24 interleaved rounds per regime). We report both **1-CPU pinned** (matching single-vCPU edge containers) and **unpinned multi-core** (where V8’s background TurboFan threads compile concurrently on additional cores during warmup):

| Edge workload · µs/op | 1-CPU Scriptw | 1-CPU Node 26 classic | 1-CPU Node 26 CJS | 1-CPU vs classic / CJS | Unpinned Scriptw | Unpinned Node 26 classic | Unpinned Node 26 CJS |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| html | **132.32** | 288.05 | 280.69 | **0.459×** / **0.471×** | **150.35** | 289.64 | 285.44 |
| json-api | **57.65** | 67.62 | 67.45 | **0.853×** / **0.855×** | **60.02** | 60.83 | 58.89 |
| middleware | 22.00 | **9.27** | **9.65** | 2.374× / 2.281× | 27.13 | **9.71** | **9.87** |
| nested-result | **77.67** | 78.02 | 78.22 | **0.995×** / **0.993×** | 86.63 | **65.52** | **64.22** |
| query | **85.62** | 102.08 | 102.57 | **0.839×** / **0.835×** | **93.91** | 102.28 | 94.53 |
| router | 26.78 | **25.78** | 27.84 | 1.039× / **0.962×** | 29.12 | **17.48** | **18.17** |
| **Geomean** | **55.71** | 57.74 | 58.67 | **0.965×** / **0.950×** | 62.21 | **52.12** | **51.34** |

## Native cold start and edge (2026-11-29)

Precompiled Scriptw completed all six edge workloads faster than Node 24 from process launch, with a **4.67× geometric mean speedup**. Once code was loaded, Scriptw had lower latency on **five of six** workloads including fresh tenant creation, and on **one of six** for execution alone.

![Process launch, fresh tenant and execution medians on six edge workloads](assets/local-20261129/edge-latency.svg)

### Process launch and loaded code

Each fresh-process measurement ran from launch through exit and included stdout capture. Scriptw used a Speed image compiled before timing. Node 24.19.0 (V8 13.6.233.17-node.51) ran the same JavaScript with its disk compilation cache disabled. Porffor 0.61.13 produced native executables for the three smaller workloads. Its compiler failed on all six edge programs.

| Workload · ms | Scriptw | Node 24 | Porffor native |
| --- | ---: | ---: | ---: |
| startup | 5.428 | 75.276 | 1.911 |
| numeric-loop-50000 | 8.799 | 54.408 | 2.277 |
| dynamic-string-4096 | 6.089 | 41.056 | 1.841 |
| html | 8.739 | 41.411 | compile failed |
| json-api | 7.322 | 34.738 | compile failed |
| middleware | 7.007 | 32.822 | compile failed |
| nested-result | 7.829 | 34.429 | compile failed |
| query | 7.059 | 34.847 | compile failed |
| router | 10.933 | 49.675 | compile failed |

Each cell is the median of 27 fresh processes after four warmups per engine. The harness rotated and reversed engine order and checked the output bytes. The AMD Ryzen 7 7800X3D was under heavy load, the OS file cache was warm, and the processes shared CPU 6 under a 4 GiB limit with swap disabled. A separate print-only check on CPU 4 used 240 launches per engine and measured **4.257 ms for Scriptw** and **1.611 ms for Porffor**.

The loaded-code table starts with the same program already attached to Scriptw’s Engine or compiled in V8. The fresh-tenant columns include creation of a Scriptw Store or V8 context through evaluation. The execution columns start at evaluation. Each cell is the median of seven process medians. Each process measured 21 fresh tenants after five Scriptw or 80 V8 warmups, and the harness checked output outside the clock.

| Edge workload · µs | Scriptw fresh Store | V8 fresh context | Scriptw execution | V8 execution |
| --- | ---: | ---: | ---: | ---: |
| html | 1,200.75 | 1,411.04 | 788.67 | 1,017.80 |
| json-api | 584.63 | 1,249.57 | 413.21 | 388.47 |
| middleware | 394.42 | 610.88 | 231.76 | 157.51 |
| nested-result | 1,502.31 | 799.05 | 1,191.41 | 409.08 |
| query | 979.87 | 1,111.45 | 775.26 | 671.49 |
| router | 412.78 | 680.60 | 257.10 | 215.02 |

### Wasm comparison

Scriptw v0.1.0-preview.1 (`8b6920a85`) and Porffor 0.61.13 both targeted Wasm and ran in one Rust harness on wtime AOT `0ba716ae` with Speed compilation. The harness admitted Scriptw's precompiled Wasm runtime and program through its standard `.swep` embedding path, and admitted Porffor's precompiled Wasm program and output adapter as wtime modules. Independently emitted Scriptw Wasm matched the program bytes embedded in every measured `.swep`. Porffor used its default `-O1` and a `print` adapter based on `console.log(String(value))`. Node 24.19.0 supplied the JavaScript output reference. [Samples, artifact hashes and harness source](assets/local-20261129/wasm-kernels.json.xz)

![Latency ratios for 13 matching Wasm kernels on wtime AOT](assets/local-20261129/wasm-kernels.svg)

| Timing boundary | Scriptw wins | Geometric mean across 13 kernels |
| --- | ---: | --- |
| Fresh process, launch to exit | 3 / 13 | Porffor 1.32× faster |
| Loaded code, fresh tenant through execution | 9 / 13 | Scriptw 2.78× faster |
| Execution in a ready instance | 10 / 13 | Scriptw 11.26× faster |

Both sides precompiled before timing. The parent measured launch through exit and output capture. With code loaded, the harness timed fresh state, Store setup, import binding, and instantiation through evaluation. The execution column starts at the entry call. The harness checked every warmup and sample against the reference bytes outside the guest-entry timer. Fresh-process results are medians of 30 launches after four warmups. Loaded results are medians of eight process medians, each with 21 observations after 10 warmups. Actors alternated order and used CPU 3 on an AMD Ryzen 7 7800X3D with a warm filesystem cache.

| Kernel | Fresh process Scriptw · ms | Porffor · ms | Fresh tenant Scriptw · µs | Porffor · µs | Execution Scriptw · µs | Porffor · µs |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| dynamic-string-4096 | 4.011 | 2.785 | 126.210 | 460.774 | 37.035 | 442.519 |
| folded-string-4096 | 3.970 | 2.985 | 130.494 | 663.947 | 38.950 | 642.293 |
| join-empty-1024 | 3.954 | 2.959 | 112.010 | 587.543 | 14.750 | 567.538 |
| join-mixed-1024 | 4.047 | 2.333 | 134.195 | 47.140 | 42.735 | 29.745 |
| join-singleton-1024 | 3.960 | 4.267 | 103.969 | 1625.415 | 14.560 | 1601.005 |
| join-small-1024 | 4.020 | 4.339 | 102.100 | 1684.854 | 14.205 | 1656.005 |
| numeric-loop-10000 | 4.005 | 2.326 | 101.645 | 28.740 | 13.225 | 12.329 |
| numeric-loop-50000 | 3.966 | 2.390 | 100.469 | 56.970 | 13.220 | 39.710 |
| objects | 4.023 | 3.280 | 134.109 | 804.907 | 46.085 | 781.562 |
| sort-reverse-128 | 4.044 | 2.437 | 109.120 | 130.294 | 19.420 | 112.565 |
| sort-reverse-512 | 4.000 | 4.071 | 120.029 | 1632.970 | 25.245 | 1604.690 |
| sort-sorted-512 | 3.992 | 2.397 | 116.924 | 36.139 | 24.530 | 19.220 |
| to-sorted-512 | 4.069 | 4.005 | 125.159 | 1699.289 | 33.235 | 1676.134 |
| Print-only control | 2.363 | 2.377 | 12.285 | 20.865 | 0.285 | 3.554 |

Scriptw matched the reference on all 17 kernels and six edge apps. Porffor emitted Wasm for all 23. Three kernels produced different output (`join-1024`, `join-4096`, `integer`) and `retained-objects` threw. On the edge fixtures, wtime rejected three of Porffor's Wasm modules (`json-api`, `nested-result`, `query`), two produced different output (`html`, `router`), and `middleware` threw. None of those six fixtures matched the reference when running Porffor's Wasm on Node's Wasm engine either. The print-only control is outside the 17-kernel denominator.

### Porffor native kernels

Scriptw matched Node’s output and had lower fresh-process latency on all 17 kernels. Porffor’s native output matched on seven. **Porffor was faster on six of those seven**, and Scriptw was faster on `join-empty-1024`. Porffor produced different output on eight kernels and exited with an error on two. Each timing is the median of 30 launches on CPU 7 after four warmups, with the launch order rotated. The table reports times for executions that matched the reference output.

| Kernel · ms | Scriptw | Node 24 | Porffor native |
| --- | ---: | ---: | ---: |
| sort-reverse-128 | 11.115 | 68.713 | output differed |
| sort-reverse-512 | 11.315 | 67.112 | output differed |
| sort-sorted-512 | 12.325 | 66.925 | 3.798 |
| to-sorted-512 | 10.969 | 71.365 | output differed |
| join-1024 | 11.332 | 68.057 | output differed |
| join-4096 | 10.829 | 71.926 | runtime error |
| join-mixed-1024 | 11.139 | 65.030 | 4.034 |
| numeric-loop-10000 | 11.473 | 67.624 | 3.298 |
| numeric-loop-50000 | 11.053 | 76.250 | 3.765 |
| folded-string-4096 | 10.448 | 69.934 | 3.353 |
| dynamic-string-4096 | 10.815 | 65.766 | 3.784 |
| integer | 10.013 | 64.344 | output differed |
| objects | 11.022 | 64.639 | output differed |
| retained-objects | 20.806 | 80.608 | runtime error |
| join-empty-1024 | 10.660 | 63.863 | 20.281 |
| join-singleton-1024 | 10.661 | 63.937 | output differed |
| join-small-1024 | 11.065 | 70.047 | output differed |

![Fresh-process latency on the seven kernels with matching output from all three engines](assets/local-20261129/native-kernels.svg)

### React server rendering

The production React bundle rendered 1,703 bytes of HTML. From process launch to the first complete response, restoring a saved Scriptw snapshot took **35.360 ms** and Node 26.13.1 with a persisted V8 code cache took **70.755 ms**. With code resident, making a fresh tenant and rendering took **4.394 ms** and **2.577 ms**, respectively.

| React SSR · ms | Scriptw initialization | Scriptw instantiate then restore | Scriptw direct restore | Node 26 |
| --- | ---: | ---: | ---: | ---: |
| Process launch to first complete HTML | 43.458 | 33.394 | 35.360 | 70.755 |
| Persisted asset handling and render | 18.330 | 10.920 | 12.380 | 6.735 |
| Resident code, fresh tenant to HTML | 14.861 | 4.725 | 4.394 | 2.577 |

The first row ends when the parent receives the complete HTML line. The second starts after Scriptw has admitted its image, and includes reading and decoding the snapshot when used. Node starts that clock before reading its source and cached code. The resident row starts with the Scriptw snapshot or V8 script already in memory. The snapshot occupies 1,094,615 bytes.

The Scriptw modes ran in two Rust embedding hosts linked against the same release libraries. Each mode used 12 processes on CPU 7. Each resident process measured 24 fresh tenants after three warmups. Every HTML response was checked byte for byte. The evidence identifies the producer CLI, library paths, native archive and generated assets. Executable hashes for the embedding hosts are unavailable.

### Retained React Flight requests

| Flight handler · µs | Scriptw median | Node 24 median | Scriptw p99 | Node 24 p99 |
| --- | ---: | ---: | ---: | ---: |
| sync | 405.1 | 282.5 | 3,699.5 | 8,169.9 |
| async | 441.1 | 303.4 | 3,757.6 | 9,417.2 |

Each engine processed 125 warmups and 151 timed requests in each of 16 processes per handler on CPU 6. The median and p99 are the medians of the corresponding within-process statistics. Both engines produced the expected complete sync and async Flight streams. V8’s helper threads shared the same core, and the tail latencies reflect the load on this machine.

### DD React Flight deployment and first request

The bundled React 19.3.1 worker deployed in **2.71 s** with an empty native cache and served its first complete Flight response from a fresh Store in **7.78 ms** with deployment-owned code reuse. Both optimized clean deployments finished within DD’s default five-second deadline.

| Measure | Baseline | Faster lowering | Faster lowering and deployment reuse |
| --- | ---: | ---: | ---: |
| Deployment, empty Scriptw native disk cache | 14.38 s | 2.84 s | 2.71 s |
| Fresh Store through the first complete HTTP response | 13.99 s | 1.44 s | 7.78 ms |
| Warm `/sync` over loopback HTTP | 0.960 ms | 0.935 ms | 0.924 ms |
| Warm `/async` over loopback HTTP | 1.013 ms | 0.992 ms | 0.951 ms |

The direct replay of DD’s `AsyncFunction` body took 11.80 s before the lowering fix and 0.782 s after it across three paired runs. The final function pass fell from 11.45 s to 0.478 s, and the lowered IR was byte-identical. Candidate ordering now skips recursive comparisons of nodes that share the same allocation and still compares distinct nodes structurally.

During validation, the worker’s template was 4,821,338 bytes against a 2,097,152-byte admission limit. A fresh Store therefore lowered it again before reaching the native module cache. Raising only the template admission limit for a diagnostic run reduced Flight constructor emissions from three to one across validation and two fresh Stores. With the [deployment-owned artifact API](contracts/foreign-modules.md#reuse-compiled-functions-in-fresh-stores), a separate test forced three fresh Stores after evicting their modules from the process cache and removing the native disk cache. All three hit the deployment-owned module and performed zero source lowering. Each response matched the supplied Flight stream byte for byte, including the 2,508-byte sync and 2,604-byte async bodies.

| Source pins | DD | Scriptw |
| --- | --- | --- |
| Baseline | `55fe6f2eda437684568420c0db84c54e2271d0be` | `876d8c5b65c552065ff67063c53969a17e4c7e03` |
| Faster lowering | `55fe6f2eda437684568420c0db84c54e2271d0be` | `df23203d3f6a421c17d2855cddb30d61172dbed2` |
| Faster lowering and deployment reuse | `3e954a69f591e6f85241976c86f73697a19d1132` | `575eda5c197d71a49f67b3fd001d4391bb813886` |

All three used wtime `576f13adf016314c993746bfe2868910bd8bc3ac`.

The empty-cache deployment row uses two processes per configuration. The other rows use three fresh processes per configuration with a populated native disk cache. Warm rows report the median of each process’s median after 10 warmups and 25 timed requests per route. All runs used CPU 6 on an AMD Ryzen 7 7800X3D. The baseline used a 90-second deployment deadline to let the measurement finish. The optimized processes used the default deadline. [Raw timings, fixture digests, traces and exact source revisions](assets/local-20261130/dd-react-flight-startup.json.xz)

### Native loading and package size

For `numeric-loop-50000`, attaching the runtime and program to a new Engine took **1.65 ms** using an immutable file or **2.23 ms** using a caller-owned byte buffer. Both are medians from seven processes. The Linux release CLI was 216,998,824 bytes (56,789,112 bytes after gzip -6). Its linked runtime archive was 118,033,126 bytes.

| Process | Peak RSS · KiB | Minor faults | Major faults |
| --- | ---: | ---: | ---: |
| startup | 12,482 | 192 | 0 |
| nested-result | 21,994 | 1,180 | 0 |

RSS and fault counts are medians from 16 fresh processes per workload.

### Native layout profiles

On x86-64, profile an ordinary precompiled image of the same program and build settings. Add `--native-layout-map worker-map.json` to `scriptw precompile` to record the image SHA-256, the SHA-256 of the final Wasm native compiler input, and the file ranges of its defined functions.

Check the image digest against the file you profiled. Convert sampled instruction addresses to file offsets using the worker's executable mapping, then match them to ranges in `worker-map.json`. Each range starts at `file_offset` and extends for `span` bytes. Keep each `defined_ordinal` once, ordered by first use across the startup or request paths you want to prioritize.

Save the order as a JSON object with `format` set to `scriptw-native-layout-v1`, `wasm_sha256` copied from the map, and `defined_order` set to the array of ordinals. Rebuild with `--native-layout profile.json` and the same input, policy, and optional size optimizer. The compiler places the selected functions and their local read-only data early in their respective file sections. A changed compiler input requires a new profile. Capture a fresh snapshot from the resulting image when deploying it with saved state.

On the 7.87 MB React SSR worker, ordering 95 functions from startup and restored-request traces lowered median storage reads from 2.52 MB to 2.30 MB with the worker file evicted. Across 45 paired launches, time through the first checked HTML fell from 9.23 to 8.67 ms after snapshot restore and from 9.61 to 9.13 ms from fresh initialization. Warm render time was comparable across 40 pairs. All tested layouts had the same installed size and produced the same 1,703-byte HTML.

An embedding build with an applied execution profile reached 7.42 MB installed and 1.53 MB compressed for upload. The compact compiler routes static reads recorded with zero executions through the shared property lookup. Profiling this smaller image's native layout separately gave 8.86 ms to the first checked response after a cold snapshot restore in another 45-pair run. A separate fixture also verified getter side effects on requests that reached a site omitted from the training runs.

#### Packing code and data used by the first response

The first-use placement profile works at whole-function granularity. In the
React SSR worker, 92 functions with observed native blocks contained 3.52 MB
of code before branch relaxation. The blocks observed during startup and
the first response accounted for 805 KB. The largest function occupied 187
mapped pages and touched 13 in the cold-start traces.

An experimental x86-64 compiler placed observed basic blocks at the front of
their functions. It preserved the 1,703-byte React response from fresh
initialization, after snapshot restore, and across 25 retained renders. Across
60 paired launches from sealed, evicted Btrfs files using the actual prefetch
API, process reads fell from 1,220,608 to 1,134,592 bytes for fresh initialization
and from 987,136 to 901,120 bytes after restore. The median paired restored
launch was 1.2% faster. The fresh launch and steady render confidence intervals
included parity. Branch distances increased the logical file size by 8 KiB.

An external page-layout experiment put the observed executable and read-only
pages together in the file while keeping their runtime addresses stable.
Across 30 paired launches through the prefetch and React execution path with
a mapping adapter, the exact page layout cut process reads to 667,648 bytes
from fresh initialization and 425,984 bytes after restore. The adapter issued
206 mapping runs, up from three. Launch-time intervals included parity and
every response matched. Grouping 16 KiB at a time reduced mapping runs to 79
and yielded 884,736 fresh and 634,880 restored bytes read.

Combining basic-block placement and exact page packing cut reads to **524,288
bytes fresh and 360,448 bytes restored**, down 57% and 63% from the original
function layout. The combined prototype needed 181 mapping runs and spent about
0.4–0.5 ms more attaching the module than the block-only build. Paired launch
intervals included parity. The results support moving hot block fragments and
referenced data at link time so the worker can keep contiguous runtime mappings.

A second compiler prototype linked the first-use fragments from different
functions into one executable region, along with their return paths and
context-restore stubs. It kept the existing mappings. With training from
startup, the first response, and 25 retained renders, fresh process reads fell
to **1,048,576 bytes** and restored process reads to **847,872 bytes**. In 30
pairs against placement within functions, fresh launch was 1.9% faster and
restored launch was within measurement noise. The 25-render process read 6.0%
more than placement within functions, down from the 31.0% increase with
first-response training alone. Steady render time was comparable. Every React
response matched. A separate property fixture exercised effects beyond its
training calls.

The prototype then moved the 94,547-byte Store metadata into the read-only
pages immediately before the executable region. In a final 30-pair comparison
against whole-function placement, the code-and-metadata layout reduced fresh
reads from 1,220,608 to **995,328 bytes** and restored reads from 987,136 to
**843,776 bytes**. Paired launch time fell 7.0% fresh and 5.9% restored. The
fresh prefetch list shrank from 99 file ranges to 62 and the restored list
from 70 to 45. The
25-render cold process read 2.8% more, finished 3.4% faster, and rendered each
steady request about 2.4% faster. All HTML matched. The prototype used the
ordinary native mappings and was 8 KiB larger than the whole-function image.

### Startup layout profiles

On Linux x86-64, add `--native-startup-map worker-map.json` to an ordinary
precompile to record native file offsets for each reachable block and the
Store metadata. Use the same compilation policy, Wasm optimizer, and optional
`--native-layout` order when training and rebuilding. Check the map's
`image_sha256` against the file you profiled.

Translate sampled native PCs to file offsets and look for the corresponding
range in each function's `blocks` array. Each range has an inclusive `start`
and exclusive `end`. Include startup, common first requests, and a sample of
retained requests. Save the result as JSON with `format` set to
`scriptw-native-startup-v1` and `wasm_sha256` copied from the map. Set
`metadata_adjacent` to `true` to place Store metadata next to executable code.
For every selected function, record its `defined_ordinal`, the length of its
`blocks` array as `block_count`, and ascending `hot_blocks` indices including
entry block `0`.
An empty `functions` array applies metadata placement on its own.

Rebuild with `--native-startup profile.json`. The optional
`--native-startup-map` from that build reports both the entry region and any
detached `cold` range. Capture a new snapshot and file-prefetch plan for the
resulting image. When combining startup placement and native outlining,
collect the outline sites and digests after applying the startup layout.

The release compiler at `8cf8d3136` replayed all four configurations on the
complete 113,442-byte React SSR bundle. Each configuration returned the same
1,703 bytes of HTML from fresh initialization, after snapshot restore, and
across 25 retained renders. The test evicted the sealed Btrfs worker file and
kept the shared runtime warm. Each row used 60 paired cold launches per mode.

| Native worker layout | Installed bytes | zstd -19 bytes | Fresh first HTML | Restored first HTML | Fresh reads | Restored reads |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Whole-function profile | 7,418,765 | 1,530,797 | 8.32 ms | 7.54 ms | 1,220,608 B | 987,136 B |
| With cold outlining | 6,873,997 | 1,645,040 | 8.33 ms | 7.51 ms | 1,294,336 B | 1,056,768 B |
| With startup packing | 7,426,957 | 1,548,318 | 8.00 ms | 7.31 ms | 995,328 B | 843,776 B |
| With startup packing and outlining | 6,886,285 | 1,658,425 | 8.02 ms | 7.34 ms | 1,064,960 B | 913,408 B |

The combined layout was 3.9% faster fresh and 2.5% faster after restore by
paired medians. Steady renders improved from 369 to 355 µs. A cold process
serving 25 renders read 9.0% more, with total wall time within measurement
noise. A separate late-property fixture preserved all 66 responses, including
both post-training getter cases, and fell from 304,013 to 295,821 bytes.

The checked direct-mapped builds reached about 6.9 MB installed, down 45%
from the 12.49 MB baseline, with compressed transfers around 1.55–1.66 MB.
The most aggressive experimental sharing cut the image further at the cost
of 22% more retained-render CPU. Register allocation changes saved 16–20 KiB
on the checked outlined image, and a packed GC table reduced the separate
backend prototype by 116 KiB.

### Profile-guided lowering

In a size build with an execution profile, Scriptw emits one shared-runtime
call for each static property read with a recorded count of zero. The shared
runtime creates the site's cache on first use. The cache belongs to one
program instance, and the call preserves getter, proxy and exception
behavior. The React training run recorded zero executions at 2,293 of 2,647
static reads.

Wtime's compact Store lowering can also reuse a nearby conditional branch
with the same condition and cold trap destination. A taken trap can execute
one extra branch. This runs after outline validation, so the same native
outlines work with either branch encoding. [Wtime lowering](https://github.com/mewhhaha/wtime/commit/9f065dc67d3c4b60b1af7e174cbbd4f284bb912b)

| React SSR with startup packing and outlining | Installed bytes |
| --- | ---: |
| Same-bundle control | 6,886,285 |
| Shared first-use property lowering | 6,615,949 |
| Shared property lowering and compact trap branches | **6,521,741** |

The two changes saved 364,544 installed bytes (5.3%). Binaryen 133's optimized
Wasm fell from 2,512,139 to 2,434,497 bytes. The worker used newly collected
execution, startup and outline profiles. Applying the trap change with the
same profiles saved a further 94,208 installed bytes. The shared ECMAScript
runtime and the optional snapshot are separate from these worker sizes.

The release compiler at `ee1f47081` rebuilt the worker from the exact
113,442-byte React SSR bundle. It returned the same 1,703 bytes of HTML
from fresh initialization, after snapshot restore and across retained
requests. Each measurement used 60 randomized pairs with the sealed Btrfs
worker file evicted. The shared runtime stayed warm. Transfer sizes use
Zstd 1.5.7 at level 19 with one compression thread in both arms.

| React SSR measurement | Same-bundle control | Both lowering changes |
| --- | ---: | ---: |
| Transfer with zstd -19 | 1,657,120 B | 1,570,593 B |
| Cold launch through fresh initialization | 8.06 ms | 7.93 ms |
| Cold launch through snapshot restore | 7.44 ms | 7.31 ms |
| Fresh storage reads | 1,064,960 B | 1,024,000 B |
| Restored storage reads | 913,408 B | 827,392 B |
| Retained render | 358 µs | 355 µs |

The paired timing ratios and 95% intervals were 0.981 (0.9759–1.0021)
for fresh launch, 0.980 (0.9687–1.0005) after restore, and
0.991 (0.9860–0.9947) for retained render. Both cold-launch
intervals included parity. The separate late-property worker shrank from
304,013 to 299,917 bytes and matched all 66 responses, including both
post-training getter calls.

### Typed values and native register allocation

Scriptw carries an exact i32 value along the Wasm branch that proved it.
A subsequent read can use that constant. The emitter drops the proof on
writes and at control-flow joins where the value can differ. On its own the
source change saved 20,031 optimized Wasm bytes and 20,480 installed bytes
in the packed worker.

Wtime assigns a shared register or stack location to values joined by a
branch when their live ranges are disjoint. It builds precise GC maps from
the final locations and retains the original allocation if the search or
stack frame reaches its limit. On the same React Wasm, allocation alone
saved 225,280 installed bytes and removed 150,882 bytes of stack moves.
The ten largest native bodies and their detached fragments fell from
2,262,703 to 2,163,565 bytes. Across 13 paired runs, the release native
compile-and-serialize step used 3.1% more CPU. Peak RSS rose about 1%.
[Wtime allocation](https://github.com/mewhhaha/wtime/commit/7bf3848927d409ac48d32e6e08cb878b35c51e8d)

Release compiler `9fe5cd173` saved 217,088 installed bytes (3.3%)
on the unchanged 113,442-byte React SSR bundle with startup packing and
outlining. Both builds returned the exact 1,703-byte HTML. Each cold mode
used 60 randomized pairs with the sealed Btrfs worker file evicted and the
shared runtime warm. Transfer uses Zstd 1.5.7 level 19 with one thread.

| React SSR | Same-bundle control | Both changes |
| --- | ---: | ---: |
| Installed worker | 6,521,741 B | 6,304,653 B |
| Transfer with zstd -19 | 1,570,593 B | 1,473,162 B |
| Cold launch from fresh initialization | 8.16 ms | 8.02 ms |
| Cold launch after snapshot restore | 7.26 ms | 7.17 ms |
| Fresh storage reads | 1,024,000 B | 1,044,480 B |
| Restored storage reads | 827,392 B | 925,696 B |
| Storage reads through 25 renders | 2,039,808 B | 2,179,072 B |
| Retained render | 357 µs | 349 µs |

The paired ratios and 95% intervals were 0.987 (0.9758–0.9949) for
fresh launch, 0.987 (0.9789–0.9964) after restore, and
0.977 (0.9734–0.9800) for retained render. All 66 responses
from the separate late-property worker matched, including the getters
first reached after training. The first late getter used 7.47 → 8.22 µs of
CPU. The late-property worker fell from 299,917 to 295,821 bytes.

In a separate 60-pair replay, the allocator alone produced a 6,296,461-byte
worker. Adding the Wasm change increased installed size by 8,192 bytes and
first-response storage reads by 4.9% fresh and 5.6% restored. Reads through
25 renders fell by 5.8%. All paired timing intervals included parity in
that comparison.

A four-lane expression ABI reduced optimized Wasm by 21,206 bytes and kept
the installed worker at 6,521,741 bytes. Encoding a throw in the value tag
increased the installed worker by 98,304 bytes. Both ABI trials stayed in
the experiment. The measured release uses the existing runtime ABI.

### Worker admission and repeated JSON keys (2026-11-30)

Reusing the admitted, shared Portable ECMAScript runtime on the same
compiler-disabled Engine reduced worker admission time by 34.6–35.8%.
Across all six edge fixtures, time from opening the worker through its first
checked output fell 20.2–26.7%. For example, the JSON API fixture went from
968 to 730 µs. The worker image, fresh Store and output checks were the same
in both arms. Thirty randomized pairs used one CPU and warm filesystem pages.
Each process observed each fixture 21 times after the first pass. One arm
used a byte budget too small to retain the shared runtime. The first runtime
attachment in a new process still pays the full load cost.

In the same-Wtime Wasm comparison with Porffor 0.61.13, the size policy with
Binaryen 133 and native-only images reduced installed size by 48–57% across
the six fixtures compared with the native-only Speed builds. On 30 randomized
process pairs, five size builds launched 2–3% faster and the JSON API interval
included parity. The size build won 4 of 13 matching kernels from launch,
9 of 13 with code loaded and a fresh tenant, and 11 of 13 on execution alone.
Scriptw matched the oracle on all six edge apps. Three Porffor edge modules
were rejected by Wtime, two had different output and one threw.

In a host-only experiment on frozen preview 2 Wasm and native images, Wtime
canonicalized type groups without deep-copying their keys and shared the
published type records with new Stores. Fresh-process attachment dropped
from 968 to 821 µs across the matching linked kernels. The median of the
13 process medians moved from 2.658 to 2.511 ms, with the median paired
improvement bounded at 145–159 µs. There were still four process-launch
wins against Porffor. The two host binaries shared the frontend, native
artifacts and compiler flags, and each case had 40 interleaved launches
per actor. The print-only control's interval included parity.

On the DD JSON kernel, each parse builds 128 two-property records. Scriptw
compares incoming UTF-16 text with the preceding compact shape's key before
allocating or hashing it. A match reuses the canonical key. When all key
references still match in order, the parser also reuses the known shape
without walking its transitions again. Escapes, changed keys, duplicate keys
and malformed text retain the ordinary parser and definition path. The parser
also carries the token already read by whitespace scanning into dispatch.

| Repeated-key parse kernel · µs per parse | Control | Raw key matching | Keys and token reuse |
| --- | ---: | ---: | ---: |
| DD's prior Wtime `fbf56fc` | 17.95 | 13.20 | 12.13 |
| DD's current Wtime `576f13a` | 18.05 | 13.19 | 12.11 |
| Node 24.12.0 / V8 | 11.32 | | |

Each Wtime revision compiled and ran byte-identical program and runtime
Wasm within a column. The program Wasm was also identical across columns.
Only the shared runtime Wasm changed with the parser. The measurement timed
seven checked batches of 5,000 parses per process, with eight randomized
process blocks. On `576f13a` the
paired ratio for key matching was 0.736 (95% bootstrap interval
0.724–0.748). Reusing tokens lowered this a further 8.3%. The identical-Wasm
backend comparison was at parity. Node ran the same JavaScript kernel
through its retained function entry.

On the six complete edge fixtures with the size policy, both parser changes
together improved process launch by 0.7–1.1% on five fixtures. The router's
interval included parity. Loaded HTML improved 2.1%. Loaded nested-result
and query took 0.4% and 0.9% longer respectively. All checked bytes matched.

### JSON parsing and materialization (2026-11-30)

On an AMD Ryzen 7 7800X3D, Scriptw parsed the DD repeated-key workload in
**77.5 ns per record**, compared with **88.5 ns** in Node 24.12.0. The
original fixture creates 128 two-property objects per parse. Scriptw reuses
the completed container's stored value and advances directly from the
object's opening brace or comma to its next key. The heterogeneous nested
fixture was at parity with Node.

| Input · median µs per parse | Baseline | Scriptw | Scriptw with Wtime SIMD load | Node |
| --- | ---: | ---: | ---: | ---: |
| 19-byte object | 0.212 | 0.186 | 0.194 | 0.144 |
| 128 repeated records | 11.534 | 9.924 | 10.044 | 11.331 |
| Heterogeneous nested records | 25.809 | 23.831 | 24.078 | 23.862 |
| Long unescaped UTF-16 strings | 6.674 | 5.292 | 3.694 | 2.235 |
| Dense escapes | 35.213 | 34.361 | 34.316 | 6.163 |
| 2,048 small integers | 38.246 | 35.974 | 37.632 | 16.685 |
| 1,024 mixed numbers | 151.525 | 25.062 | 26.103 | 19.223 |
| 1,024 unique decimals | 1,153.840 | 50.936 | 52.663 | 25.543 |
| CLDR time zone data, 160,640 bytes | 1,586.011 | 1,587.981 | 1,567.960 | 503.688 |
| One early escape in a long string | 24.874 | 23.156 | 21.419 | 3.579 |
| Sparse escapes in long strings | 20.014 | 18.271 | 16.410 | 4.225 |

Each cell is the median of eight process medians. Actor and fixture order
were shuffled on one CPU, with two warmups and five checked samples per
process. Timing covers JavaScript parsing, allocation, field reads and the
batch checksum, with compilation, process launch and Store setup outside
the clock. The Wasm program bytes were identical between Scriptw arms.
The default native runtime image grew by 12 KiB. [Inputs, identities and raw measurements](assets/local-20261130/json-materialization.json.xz)

The integer rounding interval improved the held-out unique decimal
workload by **22.7×** against the baseline. The precise decimal converter
still handles ambiguous rounding and tokens outside the interval's domain.
All 2,183 binary64 reference cases matched Node and Python. The parser
scans unescaped UTF-16 in eight-unit vectors and copies long runs between
sparse escapes. The separate Wtime change at `7d883230` fuses the eight
packed array reads into a checked native load for the same Wasm. It helped
the long-string cases most. Its short-request and mixed-number results
were about 4% slower than the default compiler in this campaign.

For a Wasm-to-Wasm comparison on the same release Wtime host, two
closure-free fixtures produced identical checked output on Scriptw and
Porffor 0.61.13. The 19-byte object took 266 ns per parse in Scriptw and
4,919 ns in Porffor. The 128-record array took 18.58 µs and 600.18 µs,
respectively. These runs used a different loop, with 8,000 and 32 parses
per sample. Each actor had 16 paired processes, two warmups and five
samples per process. Porffor threw on the unique-decimal fixture and
returned a different result on dense escapes.

Dense escapes, sparse escapes and the larger CLDR document leave the most
room for improvement against V8. The larger parser change is to classify
structural UTF-16 in blocks and feed validated spans to object and string
construction. That could reduce repeated input walks and parser dispatch.
It requires preserving reviver source ranges, exact conversion and
observable property order throughout materialization.

### DD warm text worker (2026-11-30)

The acceptance test deployed the unchanged worker from DD `93c61c4`
and requested `/text` over a retained HTTP connection. Every timed
request checked status 200 and body `hello`. The control used Scriptw
`876d8c5`, and the candidate used its downstream integration of
`3b6119198` at `4f87c37`. Both used Wtime `576f13a`.

| Warm request · µs | DD control | DD candidate | Paired reduction (95% interval) |
| --- | ---: | ---: | ---: |
| HTTP p50 | 210.95 | 204.67 | 6.80 (6.50–7.57) |
| HTTP p95 | 235.14 | 226.78 | 8.17 (7.69–9.62) |
| Isolate CPU | 85.04 | 77.95 | 6.93 (6.59–7.14) |
| All server CPU | 143.08 | 134.50 | 8.73 (4.94–10.07) |

Each of 24 pairs launched two fresh servers on one Ryzen 7 7800X3D core.
After 350 warm requests per server, 500-request blocks alternated in
counterbalanced order, with 2,000 measured requests per arm. CPU time uses
server thread scheduler counters. Quantiles are medians of process
quantiles and intervals use the paired process deltas. A 16-pair
same-binary control put the median HTTP p50 difference at −0.07 µs, with
an interval of −0.35 to +0.89 µs. A separate 12-pair comparison
measured workerd at 101.53 µs HTTP p50 against the stock DD server.

Calling the full worker through DD's RuntimeService, including streaming
the response, reduced p50 from 82.44 to 73.63 µs over 16 process pairs.
The paired reduction was 8.97 µs (8.29–10.02 µs interval).

| Checked JavaScript probe · µs | DD control | DD candidate | Warm Node 24.12 |
| --- | ---: | ---: | ---: |
| Flatten one header pair | 1.690 | 1.394 | 0.236 |
| Ten captured DataView reads | 1.003 | 0.798 | 0.099 |
| Create and track a request record | 0.693 | 0.296 | 0.057 |
| Track an existing record | 0.172 | 0.175 | 0.051 |

Across 16 paired probe runs, the median elapsed time fell by 17.5%,
20.5%, and 57.3% on the first three rows. The existing-record control
interval included parity. The Node reference used the same JavaScript,
with 32 warmup batches and one probe per process.

Cycle samples of the unmodified probes attributed 44% of the DataView
probe to call dispatch and 18% of the header probe to property preparation
and append. The captured-call path folds transparent bound calls through
the real intrinsic and builds one argument suffix after forwarding.
Packed numeric Array descriptors bypass the intermediate descriptor
record. Nonpacked arrays, proxies, and coercing keys use the usual lookup.
The returned JavaScript descriptor retains its Realm and prototype.

In a fixed-input header ablation, reusing public descriptors lowered the
probe from 1.69 to 1.19 µs. Direct field reads took 0.98 µs. These bound
the opportunity for skipping descriptor construction in this probe.
A fresh compact shape for each public descriptor recovered only 3%,
compared with 9% for the retained packed lookup.

The DD constructors publish complete compact property storage once on a
fresh receiver with a safe prototype. If an operand could run JavaScript
or the receiver could observe inherited writes, the original assignments
execute in source order. The separate receiver and storage arrays still
allocate as GC objects. In the isolated replay, the two constructor
bodies took 1.85 → 0.98 µs per pair. The 18-field null-prototype defaults
literal took 0.91 → 0.42 µs. The packaged DD bootstrap grew from
53,531,398 to 53,691,142 bytes.

A compiler escape proof for public descriptors would need to account for
inherited getters that can retain the descriptor as their receiver.
The fixed-input ablation puts the upper bound at about 0.7 µs for
this header probe, including the field checks it removed. Keeping the
public object preserves those observations in the measured build.
[Inputs, identities and raw measurements](assets/local-20261130/dd-warm-text.json.xz)

#### Warm text parity experiments

DD `e91624d` ran the unchanged worker with the HTTP connection on the
owning isolate’s reactor and dispatched admitted requests from its HTTP
poll. Its `dist` build used Scriptw `5d263d1c` and the separately measured
Wtime host-buffer trial `53c1907b`. The workerd reference was
`2026-11-23`. Each client ran 24 pairs on CPU 5, with 350 warmups and
four blocks of 500 timed requests per server and pair.

| HTTP client | DD p50 / p95 | workerd p50 / p95 | DD / workerd server CPU |
| --- | ---: | ---: | ---: |
| Checked native keepalive | 30.66 / 35.85 µs | 31.56 / 38.39 µs | 23.18 / 26.20 µs |
| Python keepalive | 105.83 / 117.75 µs | 101.71 / 116.47 µs | 43.81 / 44.70 µs |

DD was 0.93 µs ahead at paired p50 with the native client and 4.21 µs
behind with Python. Status `200`, body `hello`, `Content-Type`, and
`Content-Length` matched. DD inserted an HTTP `Date` header in these
default-configuration runs. The DD isolate lane, which also services HTTP
in this configuration, took 23.12 µs of CPU per native request and 43.63 µs
per Python request.

A second 24-pair run per client configured workerd to emit the same
`Date` as DD. Every timed response matched status, body, and all three
field values under case-insensitive header names. All eight timed blocks
in a pair fit within the same wall-clock second. The Python run used 256
requests per block for that clock window.

| HTTP client with all fields matched | DD p50 / p95 | workerd p50 / p95 |
| --- | ---: | ---: |
| Checked native keepalive | 31.40 / 37.67 µs | 32.84 / 40.74 µs |
| Python keepalive | 111.78 / 129.38 µs | 111.62 / 134.01 µs |

The paired native p50 lead was 1.51 µs, with a distribution-free 95%
interval of 1.16–1.85 µs. The paired Python p50 gap was 0.04 µs, with an
interval spanning zero. A 20-pair control using the same workerd binary
in both arms found that adding its `Date` field increased Python p50 by
2.65 µs. The linked `e91624d` RuntimeService took 12.90 µs at p50 and
14.02 µs at p95. The probes use the same distribution build.

| Same-source probe | Scriptw p50 | Node/V8 p50 |
| --- | ---: | ---: |
| Captured header flattening | 1.379 µs | 0.232 µs |
| Ten bound DataView reads | 0.797 µs | 0.119 µs |
| Request record construction and tracking | 0.306 µs | 0.127 µs |

On the same source and byte-identical native guest images, switching
from `release` to `dist` saved 4.63 µs at native p50 and 6.62 µs at
p95 across 20 pairs. The Python p50 saving was 6.94 µs across 16
pairs. The server executable shrank from 245.16 MB to 192.55 MB.

Direct access to the native async-context slot and one owned reply on
the admitted HTTP path together saved 2.37 µs native HTTP p50 and
2.63 µs p95. The paired Python p50 saving was 2.77 µs.

Skipping request spans in default local logging saved 3.47 µs native
HTTP p50 and 4.20 µs p95 in a separate DD-only comparison. Explicit
local filters and active trace export retained request spans. At fixed
Wtime `576f13a`, an independent Scriptw typed `worker.fetch` entry
removed 33 guest allocations per request and saved 0.60 µs at
RuntimeService p50 and 0.82 µs at Python HTTP p50. The native HTTP
interval included zero.

An instrumented check on the earlier release build put 7.75 µs between
DD and workerd from server receive completion to response write. A
blocking C loopback control with a fixed response took 10.16 µs p50.
That control measures transport overhead and executes no worker.
DD’s colocated mailbox handoff took about 1.5 µs. Building the HTTP
response after guest return took about 2.9 µs, including its task handoff.
Same-lane dispatch in `0214c66` saved 2.13 µs at native HTTP p50,
5.96 µs at native p95, and 2.88 µs at Python p50 against DD `1c3e644`
in separate paired runs. With a four-millisecond probe window in
`e91624d`, 3 of 24 connections returned to the independent executor
during injected 2.3 ms scheduling pauses, down from 13 of 24. Native
HTTP p50 improved by 0.40 µs in the isolated comparison and the
Python difference was inconclusive. The independent executor
reclaimed a genuinely stalled guest’s socket within 5.06 ms, and the
30-second watchdog retired the isolate. All 636 requests pipelined
behind 48 inline promise rejections saw fresh isolate state.

On the same `e91624d` binary, preloading the system tcmalloc reduced
native HTTP p50 by 0.60 µs in 20 DD-only pairs and added 3.64 MiB of
process proportional memory. Jemalloc saved 0.61 µs and added 13.48 MiB.
Both trials used opt-in library preloading. With tcmalloc and all three
response fields matched, native DD measured 31.36 / 38.95 µs at
p50 / p95 against workerd's 33.96 / 43.67 µs across 24 pairs.

A later DD `47d1cf2` build integrated guarded Symbol storage and
first-prototype getter lookup from Scriptw `c6ba536`. The DD-only
comparison held Wtime `53c1907b` fixed. It saved 0.83 µs at native p50
across 32 pairs and 1.92 µs at Python p50 across 24 pairs. The getter
also saved 0.80 µs native and 1.18 µs Python in a separate compiler
experiment with Wtime `576f13a`. In 24 full-field workerd pairs per
client on CPU 4, the composed DD and workerd reached 31.36 / 34.73 µs
native p50 and 111.60 / 112.89 µs Python p50. Native p95 was
41.48 / 47.92 µs and Python p95 was 131.72 / 133.49 µs. A repeat on
CPU 5 confirmed paired p50 leads of 2.75 µs native and 1.77 µs Python.
The linked `47d1cf2` RuntimeService took 12.32 µs at p50 and 13.73 µs at p95.
On the composed build, tcmalloc saved a further 0.59 µs at paired
native p50 and added 3.79 MiB. A separate exact-field run on CPU 6 with
that allocator measured 29.91 / 35.50 µs at native p50 / p95 against
workerd's 33.27 / 41.31 µs.

Rust profile-guided optimization on DD `e91624d` trained the
`dd_server`, `runtime`, and `dd_v8` crates on 45,000 text requests,
1,800 JSON requests, and 11 response holdouts. The emitted guest
images were byte-identical. In 24 DD-only pairs per client, the
profiled build saved 6.41 µs at native p50, 7.85 µs at native p95, and
15.38 µs at Python p50. The following full-field workerd rerun used
24 pairs per client on CPU 5 and the default process allocator.

| HTTP client with all fields matched | DD PGO p50 / p95 | workerd p50 / p95 |
| --- | ---: | ---: |
| Checked native keepalive | 24.89 / 30.18 µs | 32.94 / 41.61 µs |
| Python keepalive | 98.18 / 120.23 µs | 113.84 / 137.25 µs |

The linked PGO RuntimeService took 11.89 µs at p50 and 12.77 µs at p95
across 24 process pairs. In that run, the paired p50 saving was 1.31 µs.

Retraining PGO on DD `47d1cf2` with the verified Scriptw Symbol and
getter optimization saved 0.81 µs at paired native p50
[0.45, 1.10] and 0.55 µs at paired p95 across 32 DD-only pairs.
Server and isolate CPU fell by 0.79 and 0.80 µs per request. In a separate
24-pair exact-response run, native p50 / p95 was **24.46 / 29.20 µs**
against workerd's **33.43 / 42.41 µs**. Native server CPU was
17.37 µs for DD and 28.18 µs for workerd. With the Python client,
DD took 95.74 / 116.41 µs against workerd's 114.42 / 140.13 µs.
The linked RuntimeService took 11.47 / 12.37 µs across 24 process pairs.
The exact linked bridge measured 1.391 / 0.233 µs for captured header
flattening, 0.807 / 0.115 µs for ten bound DataView reads, and
0.298 / 0.121 µs for request-record creation against Node/V8.

On profiled `e91624d`, preloading tcmalloc saved 0.41 µs at paired
native p50 and added 3.75 MiB. A separate 24-pair run on CPU 6 measured
24.73 / 29.66 µs at p50 / p95 against workerd's 33.32 / 41.78 µs.
On profiled `47d1cf2`, the paired native p50 saving from the same
allocator was 0.13 µs [−0.19, 0.54].

Extending PGO to 11 additional Rust dependencies in DD `e91624d`
saved another 2.34 µs at native p50 [2.01, 2.57] and 2.95 µs at p95
across 24 pairs. Both builds used the same training profile. The narrow
build applied it to three DD crates, and both loaded byte-identical
bootstrap, runtime, and compiled worker images. Against the previous
best profiled `47d1cf2` build, the wider build saved 1.54 µs at native
p50 [1.34, 1.79] and 2.44 µs at p95 across 24 DD-only pairs.
With the same unified profile, profiling only the Scriptw embedding
and Wtime host dependencies saved 0.99 µs at paired native p50
[0.59, 1.67] over the three DD crates. Including the HTTP and reactor
dependencies saved a further 1.04 µs [0.82, 1.36]. Each comparison
used 24 pairs.

| HTTP client with all fields matched | DD wider PGO p50 / p95 | workerd p50 / p95 |
| --- | ---: | ---: |
| Checked native keepalive | 22.83 / 27.46 µs | 33.43 / 41.88 µs |
| Python keepalive | 90.63 / 113.91 µs | 115.35 / 139.74 µs |

These are 24 pairs per client on CPU 5. Native server CPU was
15.99 µs for DD and 28.33 µs for workerd. DD isolate CPU was 15.92 µs.
The linked RuntimeService took 11.05 / 11.84 µs across 24 process pairs.
Against Node/V8, the exact linked bridge took 1.389 / 0.229 µs for
captured header flattening, 0.812 / 0.152 µs for ten bound DataView reads,
and 0.311 / 0.082 µs for request-record creation.
Separate 12,000-request samples on the same core recorded 5,728 DD
host executable samples with narrow PGO and 4,043 with wider PGO.
The compiled bootstrap, runtime and worker together accounted for
5,876 and 6,133 samples.

The wider-profile Symbol and getter build on DD `47d1cf2` saved
0.86 µs at paired native p50 [0.71, 1.23] and 1.27 µs at p95
over wider-profile `e91624d` across 24 DD-only pairs.

| HTTP client with all fields matched | DD wider PGO with Symbol and getter changes p50 / p95 | workerd p50 / p95 |
| --- | ---: | ---: |
| Checked native keepalive | 21.80 / 25.93 µs | 33.69 / 42.52 µs |
| Python keepalive | 88.27 / 108.96 µs | 113.69 / 136.97 µs |

These are 24 pairs per client on CPU 7. DD used 14.96 µs of server
CPU and 14.92 µs of isolate CPU per native request, against
28.41 µs of server CPU for workerd.
The exact linked RuntimeService took 10.81 / 11.57 µs at p50 and p95
across 24 process pairs on CPU 5. The paired savings over wider-profile
`e91624d` were 0.36 and 0.42 µs, respectively. The same linked bridge
took 1.409 / 0.233 µs against Node/V8 for captured header flattening,
0.811 / 0.130 µs for ten bound DataView reads, and 0.304 / 0.132 µs for
request-record creation across 12 paired rounds.

A separate 24,000-request cycle sample on the same DD executable
resolved 7,812 of 21,142 sampled isolate PCs to DD host code, 5,431
to the bootstrap, 4,105 to the Scriptw runtime, and 371 to the worker.
The other 3,423 PCs were outside those executable text ranges.

Capturing Fetch branding's frozen built-ins in DD `87ae725` saved
0.25 µs at paired native p50 [0.12, 0.47] and 0.45 µs at p95
in a 48-pair repeat on CPU 2. The initial 24 native pairs
were inconclusive, and 24 Python pairs saved 1.15 µs at p50 [0.85, 1.47].
Both DD builds used the same wide LLVM profile and native runtime image.

| HTTP client with all fields matched | DD captured Fetch built-ins p50 / p95 | workerd p50 / p95 |
| --- | ---: | ---: |
| Checked native keepalive | 21.73 / 25.49 µs | 33.42 / 40.69 µs |
| Python keepalive | 85.87 / 101.26 µs | 112.89 / 131.48 µs |

These are 24 pairs per client on CPU 7. DD used 14.73 µs of server CPU
and 14.69 µs of isolate CPU per native request, against 28.01 µs of
server CPU for workerd. The holdouts cover live Symbol access, Proxy
prototype traversal, request cancellation, and streaming responses.
The linked RuntimeService took 10.74 / 11.42 µs at p50 and p95.
The paired p50 change against the previous wide build was under 0.01 µs.
The paired primitive replay used the same executable SHA-256 as the
previous wide build. Its Scriptw/Node medians were 1.398 / 0.233 µs for
header flattening, 0.809 / 0.133 µs for ten bound DataView reads, and
0.304 / 0.127 µs for request-record creation.

Rebuilding wider-profile `e91624d` with Zen 4-specific code generation
and the same LLVM profile increased native HTTP p50 by a paired 4.33 µs
[3.99, 4.92] and p95 by 6.06 µs [5.33, 6.84] across 24 pairs on CPU 3.
The comparison held both guest images byte-identical. The matched
Scriptw and workerd results above use generic host code generation.

A guarded indexed-read change saved 1.14 µs at paired native p50
[0.65, 1.43] in a fixed-Wtime `576f13a` compiler replay. In a separate
production composition with Wtime `53c1907` and fresh wide host profiles,
it saved 1.37 µs [0.15, 1.98] at Python p50. Native p50 changed by
+0.08 µs [−0.05, 0.24] across 40 pairs, so the existing build remains the
native reference. Both production arms ran the same worker image and
the indexed path replaced the targeted calls on all 400 checked requests.
Using direct lexical binding cells in generated class bodies removed
five generic lookups per `/text` request with Wtime `576f13a` fixed.
The 64-pair native confirmation saved 0.72 µs at p50 [0.42, 0.95].
Pooling the initial and confirmation cohorts gave 0.56 µs [0.39, 0.81]
across 104 pairs. The linked RuntimeService saved 0.37 µs [0.19, 0.61]
and the native bootstrap shrank by 216 KiB. These are compiler-replay
results with the same native runtime image. The wide-PGO workerd
comparison above used the earlier compiler. The first production build
with the class change reused the old host profile. Its native p50
increased by 4.74 µs [4.57, 4.85] over 40 pairs, and host executable text
grew by 3.19 MB. Both production arms had identical runtime and worker
images. This build remains a control for the fresh-profile comparison.
Skipping an empty guest checkpoint saved 0.74 µs at paired native p50
[0.32, 1.03] within one executable. The enabled build was still 5.33 µs
slower at p50 than the earlier profiled `e91624d` control, so it remains
a diagnostic result.

A separate same-binary control kept DD admission, response completion,
and keepalive transport, then supplied the text response directly from
Rust. Across 24 pairs using the regular request form, p50 fell from
32.10 to 16.76 µs and server CPU from 24.69 to 9.96 µs. The absolute-form
request control reached 16.72 µs at p50. Both controls keep the host
completion and event loop and bypass the guest call and argument transfer.
Retraining the same diagnostic with PGO brought the same-binary control
from 24.39 to 15.08 µs p50 and server CPU from 17.24 to 8.26 µs across
24 pairs. With wider PGO, the same control brought p50 from 22.39 to
14.75 µs and server CPU from 15.42 to 7.94 µs across 24 pairs. That
leaves about 2 µs between this diagnostic and half the matched workerd
p50. The 2× gate applies to the complete worker.
On the profiled `e91624d` build, the byte-identical linker map resolved
5,646 host samples out of 13,855 isolate-lane user-mode cycle samples.
The bootstrap and Scriptw runtime accounted for 5,855 samples.
An independent 4,000-request allocation trace on that build counted
49.66 host allocator calls per request, including four in worker-name
handling during direct dispatch and idle admission.
Reusing those names removed exactly four allocations and 20 requested
bytes per request in an instrumented build. The profiled latency
comparison showed a 0.04 µs paired native p50 saving [−0.20, 0.45].
Deferring the admitted-command box until mailbox delivery removed one
512-byte allocation per direct request. The regular distribution build
saved 0.56 µs at paired native p50 [0.34, 0.89] across 32 pairs.
Fresh PGO on that version showed a 0.20 µs paired native p50 saving
[−0.13, 0.32]. The Python client and native p95 results were inconclusive.
Reusing header buffers on the parked isolate removed five allocator
calls and 140 requested bytes per request against the regular `47d1cf2`
distribution build. It saved 1.12 µs at paired native p50 [0.39, 1.38]
and 1.36 µs at p95 [0.06, 3.00] across 32 pairs. The Python client
results were inconclusive. Reusing the earlier wide profile for this
change discarded profile counts for both changed hot functions and
regressed Python p50 by 1.32 µs [0.78, 2.17]. The wide-PGO builds above
retain the original request header path.
Fresh wide training recovered the lost profile counts. Native p50
saved 0.175 µs [−0.015, 0.265] across 32 pairs and p95 saved
0.27 µs [0.05, 0.69]. A separate 64-pair native confirmation saved
0.20 µs at p50 [0.14, 0.32] and 0.15 µs of server CPU [0.07, 0.29].
The confirmation's p95 and the initial Python comparisons were
inconclusive. Both native cohorts compared with the earlier wide
Symbol and getter build and held the guest images byte-identical.
Combining the change with the Fetch build saved 0.22 µs at native p50
[0.05, 0.36] and 0.25 µs at p95 [0.06, 0.61] across 48 pairs.
Carrying a known response Content-Type to HTTP assembly as a static
value removed five allocator calls and 120 requested bytes per request
in the regular build. Within the same executable, the 32-pair native
p50 saving was 0.557 µs [0.002, 0.872] and the 24-pair Python p50 saving
was 0.795 µs [0.059, 1.130]. Tests covered arbitrary headers, malformed
arguments, the decoded-value byte budget, and backpressure fallback.
Storing the buffered response and request guard inline removed two
allocator calls and 64 requested bytes per request in the regular build.
Across 32 native pairs and 24 Python pairs, both p50 intervals crossed
zero. The focused response-body lifecycle test passed after restoring
opaque debug formatting. The measured reference retains the existing
response body.
In a separate Wtime host experiment on profiled `47d1cf2`, batching
rooted host arguments saved 0.38 µs at same-binary native p50
[0.15, 0.64] across 32 pairs. Native server CPU fell by 0.37 µs and
the linked RuntimeService p50 fell by 0.36 µs in separate paired runs.
With wider PGO, the same-binary RuntimeService p50 saving was 0.13 µs
[0.07, 0.20] and the native server CPU saving was 0.09 µs [0.01, 0.25].
Native and Python HTTP p50 intervals crossed zero in that same-binary
comparison. Batching remains opt-in.
On the profiled `47d1cf2` build, a separate long-run diagnostic split
server CPU into 12.2 µs in userspace and 5.4 µs in the kernel.
An independent socket call count observed one receive, one vectored
response write, and about one readiness poll per checked request.
A Linux trial joined two response slices of at most 256 bytes before
the socket write. It replaced `writev` with one `send` on all 4,000
checked requests and emitted the same bytes. In the 64-pair native
same-binary confirmation, p50 fell by 0.25 µs [0.09, 0.42] and p95 by
0.45 µs [0.08, 0.98]. Compared with the frozen Fetch build, the enabled
binary saved 0.19 µs at native p50 [0.09, 0.29] over 40 pairs. That
comparison's p95 interval crossed zero.
With the small-write path enabled, DD `d7192dc` measured
21.22 / 25.02 µs at native p50 and p95 against workerd's
32.73 / 40.75 µs. The paired Python cohort measured
83.73 / 97.91 µs against 109.61 / 126.94 µs. Both cohorts used
24 pairs on CPU 7 and matched status, body and all response fields.
Native server CPU was 14.52 µs for DD and 27.36 µs for workerd.
DD isolate CPU was 14.48 µs. Large responses, streaming, pipelining,
deadline retirement and hibernation passed the holdouts.
The linked small-write build measured 10.78 / 11.54 µs at RuntimeService
p50 and p95. The bound header-pair, ten DataView-read and request-record
probes took 1.411 / 0.805 / 0.297 µs on Scriptw and
0.231 / 0.115 / 0.077 µs on Node. Twelve alternating probe rounds checked
the same input and result checksums. The linked RuntimeService executable
was byte-identical to the preceding Fetch build because the write change
is in the HTTP transport.

Reusing request-header storage alone was tied with scalar writes in the
40-pair native comparison. It added 0.20 µs [0.005, 0.635] at paired
Python p50. Combining the changes saved 0.14 µs [0.01, 0.37] at paired
native p50 versus scalar writes over 40 pairs. An independent 64-pair
repeat saved 0.13 µs [0.03, 0.23] versus header reuse alone. Both kept the
same generated worker and runtime images. The combined build measured
21.57 / 26.19 µs at native p50 and p95 against workerd's 33.70 / 41.88 µs
with the same wire checks. The linked RuntimeService p50 was 10.68 µs.
Changing the allocator in this executable left the p50 comparison
inconclusive for both tcmalloc and jemalloc. Jemalloc added 0.45 µs
[0.21, 0.89] at paired p95.

The fresh-profile static response header build removed five allocations
per checked request. It saved 0.09 µs [0.06, 0.17] at paired native p50
against scalar writes alone. Its 40-pair comparison against the combined
header-reuse and scalar-write build was inconclusive. In matched native
HTTP, this build measured 21.20 / 25.20 µs at p50 and p95 against
workerd's 33.02 / 40.93 µs. Native server CPU was 14.56 versus 27.91 µs.
The paired Python cohort measured 84.09 / 101.32 µs against
109.63 / 130.02 µs. Both cohorts matched status, body and all response
field values on every timed request.

The exact scalar-write binary's lane profile attributed 7,932 of 21,312
user-mode samples to the DD host, 5,983 to the bootstrap, 3,945 to the
Scriptw runtime and 350 to the worker. Across 4,000 checked requests it
made 49.65 allocation calls and requested 10,790 bytes per request. A
single allocation in the connection-serving future accounted for 8,192
of those bytes. The sample and allocation data use the same byte-verified
executable and linker map.
Reusing Hyper's writable read tail while a response is in progress removed
two allocation calls and 8,232 requested bytes per request. Partial and
pipelined requests, streaming and cancellation passed in both transport
modes. The same executable saved 0.66 µs [0.26, 1.04] at paired Python p50
with the switch enabled. The native toggle was inconclusive. The enabled
build added 0.31 µs [0.19, 0.37] at paired native p50 versus the qualified
scalar-write binary. With the switch disabled, the new build added
0.52 µs [0.38, 0.60], so the scalar-write binary remains the faster
transport reference.

A guarded read of the live default text Response record replaced the
repeated header, status and body lookups in the fixed-Wtime `576f13a`
replay. Across 24 native pairs it saved 1.39 µs [0.89, 1.57] at p50 and
1.96 µs [1.09, 2.33] at p95. The same-runtime linked comparison saved
0.61 µs [0.43, 0.85] at p50. Both arms used the same host executable and
runtime image. The replay checked the running program image and exercised
Proxy, accessor, reentrancy, custom-header and body-consumption fallbacks.

With a fresh host profile, the guarded Response build saved 0.25 µs
[0.14, 0.36] at paired native p50 versus the scalar-write build and
2.04 µs [1.33, 2.63] at paired Python p50. It also saved 0.23 µs against
the combined header and write build and 0.20 µs against the static header
build in separate 40-pair native comparisons. In 24 full-wire pairs on
CPU 0, DD measured **20.88 / 24.60 µs** at native p50 and p95 against
workerd's **32.85 / 40.83 µs**. Native server CPU was 14.07 versus 27.43 µs,
and DD isolate CPU was 14.04 µs. The paired Python cohort measured
83.17 / 101.09 µs against 112.60 / 133.45 µs. The production comparison
used the same Wtime host revision as the prior scalar-write build. The
linked RuntimeService measured 10.19 / 10.95 µs at p50 and p95.
Across twelve exact-linked probe pairs, Scriptw and Node took
1.407 / 0.232 µs for header pairs, 0.818 / 0.118 µs for ten bound
DataView reads, and 0.303 / 0.106 µs for request records.

A separate replay moved four repeated numeric checks out of the known
text response wrapper. It saved another 0.73 µs [0.38, 1.05] at native
p50 and 0.19 µs in the linked RuntimeService p50 on the benchmark inputs.
The replay used the fixture's valid handles. The production candidate
checks the full signed-number domain and transfer-size limits in the host
decoder. The exact linked test also checks negative zero, fractional and
out-of-range values, nonfinite numbers, coercion and budget fallback. The
fresh production build saved 0.42 µs [0.27, 0.59] at paired native p50
against scalar writes alone. The guarded Response build was 0.19 µs
faster than this standalone decoder build in a direct 40-pair comparison.
An independent replay omitted per-request `ExecutionContext` construction
and passed `undefined` in its place. The unchanged worker ignores that
argument. The fixture-only timing saved 0.99 µs [0.28, 1.62] at paired
native p50 and 0.52 µs at RuntimeService p50. This isolates a construction
cost that a general optimization would have to remove while preserving
prototype effects and the behavior of workers that use the context.

The guarded `Request.url` getter reads the live Request state when the
receiver, own Symbol properties and record shape match. It skipped the
generic state lookup on all 400 counted requests. Eleven proxy, accessor,
subclass, live-update and reentrancy cases matched the original behavior.
Eight more cases kept the actual Request's Symbol storage inline and
checked nested accessors, inherited Proxy reads and reentrant writes.
Hibernation restored the same Request and Headers values in both arms.
Across five requests after wake, the old getter called the generic state
lookup 15 times and the guarded getter called it zero times.
In the 48-pair fixed-Wtime confirmation, it saved 0.92 µs [0.64, 1.14] at
native p50 on top of the Response guard. Its standalone RuntimeService
comparison was flat. The two guards together saved 2.26 µs [1.88, 2.58]
at native p50 and 0.59 µs at RuntimeService p50 in the same-host replay.

In the production comparison, the Request URL guard on its own saved
0.13 µs at paired native p50 against the qualified Response build. The
interval crossed zero. The build combining both guards, checked numeric
response decoding and header reuse saved 0.39 µs [0.27, 0.55] at paired
native p50 and 0.60 µs [0.43, 0.77] at p95 across 40 pairs. The exact
runtime test exercised negative zero, conversion failure and the
inline response size budget. The unmodified worker and the existing
request- and response-observation cases matched.

The qualified idle-checkpoint build measured **18.28 / 21.82 µs** at
native p50 and p95 against workerd's **32.96 / 41.80 µs**. Each of the
24 CPU 7 pairs checked the unchanged worker's full response, including
`Date`. Native server CPU was 11.55 versus 27.35 µs per request, and
the DD isolate used 11.51 µs. The paired Python cohort measured
**74.08 / 90.38 µs** against **112.38 / 132.85 µs**. The workerd native
p50 was 1.80× DD's, with a 1.80 µs gap to half workerd's median. The
median of the paired gaps was 1.65 µs [1.32, 1.91].

A second 24-pair CPU 7 cohort used the same server and workerd
executables with a rebuilt native client. It checked the full response
in the same Date window and measured **17.95 / 20.18 µs** at DD p50 and
p95 against **31.66 / 38.73 µs** for workerd. Server CPU was 11.18 versus
26.38 µs per request, and the DD isolate used 11.15 µs. The p50 ratio was
1.76× with a 2.12 µs gap to half the workerd median.

A follow-up on the same executable measured 0.47 µs from the host
argument wrapper to the Wasm embedding entry. The inline response
callback took 0.69 µs, including about 0.57 µs in DD's terminal
callback. The idle guard itself took about 0.05 µs. These are calibrated
interval timings. They include required work and cannot be added to
predict an HTTP saving.

Separate guest intervals measured about 0.25 µs for the worker's
Response construction, 0.085 µs for synchronous thenable classification,
and 0.13 µs for guarded default-text extraction. A compiled fresh
Response path could address those intervals together, subject to the
cost of preserving constructor and prototype behavior.

A fixed-Wtime native fixture derived from the worker saved about
0.20 µs in two ten-pair runs when it skipped fresh Response construction
and carried the text to a modeled terminal operation. A separate
differential exercised DD's actual settlement code with modeled host
operations. All 17 cases matched in Node and in a harness linked against
the packed pilot's release libraries. The cases covered inline denial,
buffered and streaming responses, HEAD, aborts, and clock and cleanup
order. Header materialization also preserved an inherited Array setter.
The unchanged worker still needs a private compiled result path and a
paired HTTP run.

A separate fixed-Wtime ABI fixture measured a **63 ns** saving from a
typed outgoing callback, with identical numeric and UTF-16 checks and
delivery before both clock reads. The exact packed pilot measured
about 260 ns gross in Wtime argument and result staging across the
outgoing HTTP call. DD's terminal was a separate 1.22 µs interval,
including delivery and cleanup. The ABI fixture has no measured
whole-request benefit.

A fixed-Wtime compiler replay removed the eight argument boxes and
their array at the internal worker dispatch. Across 40 pairs, native
HTTP p50 changed by −0.028 µs [−0.106, +0.048], and the bootstrap
native image shrank by 28,672 bytes. A separate diagnostic that guarded
the private fetch admission by Store and object identity removed one
WeakSet host crossing. It saved 0.085 µs [0.060, 0.110] at paired p50
over 192,000 checked requests. The diagnostic ran in scratch processes.
A Wtime-only relink eliminated one allocation and free in that callback.
With the same host profile and byte-identical guest images, the relink
was 0.115 µs [0.049, 0.244] slower at paired p50.

The packed request entry passes rooted strings and the original handles,
limits and clocks to the same worker dispatcher without building the
ordinary host argument array. With Wtime `576f13a` fixed, the same
release executable measured 26.83 → 25.78 µs at native p50 across 40
CPU 3 pairs. The paired saving was **1.07 µs [0.78, 1.30]** at p50 and
**1.48 µs [1.07, 1.91]** at p95. Isolate CPU fell by 1.06 µs
[0.91, 1.35] per request. Every timed response matched status, body and
all headers, including the live `Date`. A separate 40-pair CPU 4 run
saved 1.12 µs [0.86, 1.44] at p50. Both compared the unchanged worker
with the entry toggled in one executable.

Hardware counters measured 400 ordinary and zero packed entries before the
switch, then zero ordinary and 400 packed. Both options kept the ordinary
path for streamed POST and custom methods. Separate HTTP tests matched
15 responses and 23 ordered worker side effects, covering synchronous
throws, rejected promises, timers, thenables, HEAD cancellation,
backpressure and the 64 MiB response limit. The fixed-Wtime experiment
used a standard release host. Its matching RuntimeService link saved
0.725 µs at paired p50 across 24 pairs. The program and runtime images
matched the HTTP executable byte for byte. The original probes measured
1.373 / 0.237 µs for header pairs, 0.801 / 0.118 µs for ten bound
DataView reads, and 0.303 / 0.103 µs for request records in Scriptw and
Node respectively.

The qualified profile-guided build with the packed entry saved
**0.38 µs [0.28, 0.46] at paired p50** and
**1.49 µs [0.05, 2.98] at p95** over the previous qualified build
across 40 CPU 4 pairs. Both production builds used Wtime `53c1907b`.
The fixed-Wtime576 compiler pilot remains a separate comparison.
Across 24 CPU 7 pairs against workerd, the packed build measured
**18.03 / 21.45 µs** at p50 and p95 versus **33.12 / 42.75 µs**.
Server CPU was **11.29 / 27.79 µs** per request, and the DD isolate used
**11.25 µs**. The p50 ratio was **1.84×** with **1.47 µs** to reach
half the workerd median. All timed replies matched status, body and all
headers, including `Date`. The same-wire Python cohort measured
74.63 / 87.35 µs against 111.46 / 128.46 µs.

The packed build's exact linked RuntimeService measured 9.03 / 10.54 µs
at p50 and p95 against 9.33 / 11.50 µs in the paired run with the
previous link. Its original Scriptw / Node probes measured 1.408 / 0.234 µs
for header pairs, 0.803 / 0.148 µs for ten bound DataView reads, and
0.311 / 0.127 µs for request records. Route, pipeline, fatal-error
ordering, cancellation, redeploy, reclaim and hibernation checks passed.
A separate 3,072-response fallback audit found one spontaneous POST
socket close in the opposite arm from the first check. Controlled
partial uploads closed in both modes, and complete uploads kept the
connection reusable. All fallback calls had zero packed entries.

On the packed release pilot, the full Hyper HTTP/1 parse call took
443 ns gross, including 170 ns in the request parser. A pinned-Hyper
fixture saved 118 ns by matching an identical head and cloning the
parsed result. It also checked mismatches and preservation of pipelined
bytes. A per-connection cache still needs an end-to-end measurement.

A separate fixed-Wtime576 replay changed only the native worker image
on the packed release, with a checked remap of literal indices to the
original payload. Publishing a typed entry for the unchanged strict
`fetch` method saved **0.47 µs [0.15, 0.65] at paired p50** and
**0.38 µs [0.20, 0.62] of isolate CPU** across 40 pairs. The compiler
preserved the member receiver and removed the unused ArgumentsObject
prologue along with the bootstrap's generic argument vector. All 400
counted calls used the typed path, and the same worker's JSON branch
matched byte for byte. The full profile-guided composition is separate.

The narrower guarded outcome fixture retained Response construction and
combined its thenability proof with the usual default-text state read.
Two fixed-Wtime576 runs saved 111 and 113 ns per fixture iteration. Tests
covered ordinary Promise and Proxy outcomes, inherited getters, and six
verified guard misses. On the fixed-Wtime576 DD release executable, the
guarded outcome then saved **0.16 µs [0.01, 0.44] at paired HTTP p50**
across 40 CPU 3 pairs with full Date and response checks. The p95 and
isolate CPU intervals crossed zero. The 40-pair CPU 6 repeat saved
**0.30 µs [0.11, 0.72] at p50** and **0.30 µs [0.03, 0.53] of isolate
CPU**, with an inconclusive p95 change. The guard succeeded on all 400 counted
unchanged requests and declined on all 400 requests whose Response had
an own `then` getter. Thirteen live response cases matched between modes.

On the packed PGO control executable, calibrated instruction brackets
measured **2.94 µs** through `executeWorker`, including **0.77 µs** before
the worker call, **0.59 µs** in that call and **1.43 µs** in settlement.
The Response constructor took **0.165 µs** inside the worker call.
The response crossed Wtime and DD in **0.72 µs** within settlement.
DD spent **0.30 µs** delivering the response and **0.16 µs** cleaning up
after delivery. The four Memory table sweeps accounted for **90 ns** of
that cleanup and found empty tables on all 400 counted warm requests.
The weak-job registry poll took **30 ns** and found no pending sweep on
all 400 counted requests. These scopes overlap and include work that a
replacement must still perform. They bound the opportunity for grouping
empty cleanup checks and for a private compiler continuation that carries
the original worker's text into settlement. The archived receipts include
the exact executing code identities and counted instruction sites.

The selected typed-method PGO build saved **0.35 µs [0.23, 0.38] at
paired p50** and **0.53 µs [0.28, 0.78] at p95** over that packed control
in 40 CPU 2 pairs. Isolate CPU fell by **0.39 µs [0.30, 0.45]** per request.
The exact running worker took the typed entry on all 400 counted
requests. The ordinary adapter and argument-vector allocation both had
zero hits. Both production builds used Wtime `53c1907b`.

In 24 matched CPU 7 pairs against workerd, the typed build measured
**17.67 / 19.77 µs** at p50 and p95 versus **32.37 / 38.99 µs**.
Server CPU was **10.86 / 26.58 µs** and DD isolate CPU was **10.83 µs**.
The p50 ratio was **1.83×**, leaving **1.48 µs** to half the matched
workerd median. Its reference ran faster in this cohort. The paired DD
comparison above measures the improvement over the previous build.
The Python client measured **70.80 / 82.32 µs** versus **110.69 / 127.31 µs**.
Both comparisons checked the complete response, including the live `Date`.

The exact linked RuntimeService measured **8.89 / 9.50 µs** against the
packed control's **9.01 / 9.64 µs** across 24 pairs. The Scriptw / Node
probes measured **1.383 / 0.237 µs** for header pairs, **0.804 / 0.114 µs**
for ten bound DataView reads and **0.303 / 0.122 µs** for request records.
The production binaries also matched every response across 144 paired
text, JSON and HEAD checks on the original worker. Route, pipeline,
fatal-error ordering, cancellation, redeploy, reclaim and real
hibernation checks passed.

The combined typed-call and guarded-outcome build was **0.61 µs
[0.52, 0.68] slower at paired p50** than the selected typed build across
40 CPU 4 pairs. Turning on the guard within the combined executable
saved **0.14 µs [0.06, 0.25]**. Live counters still verified the typed
entry, guarded outcome and observable `.then` fallback. Both comparisons
checked every response field, including `Date`.

Matched CPU 3 isolate profiles found the largest increase in the bootstrap
settlement function. Its native extent grew from 157,440 to 235,872
bytes, and both guard modes showed extra sampled work in its parameter
setup. The optional `= undefined` parameter caused additional environment
and slot allocations. Removing it and an internal `= false` default
reduced the settlement extent to 163,520 bytes using the exact combined
emitter. Its first profile-guided composition measured **0.10 µs
[0.01, 0.25]** slower at paired p50 than the selected typed build across
40 CPU 3 pairs. The later host experiments used the smaller artifact
with identical guest images across their three stages.

The selected typed build's Wtime root maps and hardware counters identified
three warm direct-call sites with simple native leaf callees. Their maps
list 14 live root slots per request. A value can still need its stack slot
at another collecting call. Frame offsets used in any root map of the same
function accounted for 653 user PCs across 38,400 requests, about 0.25 µs
of sampled CPU per request at 4.5 GHz. This attribution includes ordinary
frame accesses and offers an estimate for further register-allocation work.

Three independently qualified host and runtime passes then pushed the
unchanged warm `/text` worker past the **2× workerd** stretch target while
holding the native bootstrap (`P.wtmn`) and runtime (`R.wtmn`) images
byte-identical across all three stages (Scriptw `77910bf2`, simple-formals
bootstrap):

1. **DD host allocation, syscall and poll churn (`host-zero-churn-pgo`):**
   DD `f2168618` on fixed Wtime `53c1907b` eliminated synchronous `Request<Incoming>`
   retention across Hyper's keep-alive `ReadBuf` reserve, replaced `BoxBody`
   with an unboxed `ResponseBody`, added a thread-local RFC 8439 ChaCha20
   UUIDv4 generator, replaced `oneshot::channel` with a reusable per-isolate
   `LocalReplySlot` that skips redundant waker wakes during synchronous
   `run_pending()`, inlined `CompactToken`, `HandleTable` single-slot,
   `InlineResponseHeaders::KnownContentType`, `TypeIdHasher` for `OpState`,
   `MemoryHandlesTouched` empty-sweep guards, and recycled request buffers.
   Across 40 Date-exact CPU 3 pairs versus the prior typed baseline, paired
   native p50 fell by **1.42 µs [1.26, 1.58]** (`17.73 → 16.44 µs`), p95 fell
   by **1.95 µs [1.52, 2.55]**, and server CPU fell by **1.37 µs** (`11.06 → 9.84 µs`).
   Per-request glibc allocations fell from **43.01 to 5.01 `malloc`s**
   (`10,714 → 837 B`, zero `realloc`s).

2. **Wtime host-call fast path (`wtime-host-fast-pgo`):**
   Wtime `646c5a38` on fixed DD `f2168618` removed `Arc::clone`/`drop` fences
   in `store_host_call_cb` and `invoke_store_func_raw`, deferred caller
   instance resolution to `Caller::get_export`, cached `stamp_stack_floors`,
   left `ActiveWasmFrame::jmp_buf` uninitialized before `sigsetjmp`, used
   compact stack buffers in `Func::call` and `TypedFunc::call`, and skipped
   GC root scopes on scalar non-`Caller` host callbacks. Wtime host unit tests
   and focused integration tests passed. Across 40 Date-exact CPU 3 pairs
   over `host-zero-churn-pgo`,
   paired p50 saved **0.106 µs [0.021, 0.198]**, server CPU saved **0.058 µs
   [0.005, 0.164]**, isolate CPU saved **0.053 µs [0.012, 0.151]**, and
   `malloc`/req dropped from **5.01 to 4.01** (`837 → 773 B`).

3. **Flat public service future and recycled `HeaderMap` (`sync-service-fast-pgo`):**
   DD `20551e48` on fixed Wtime `646c5a38` replaced the nested `service_fn`
   async state machine with a flat `PublicServiceFuture` and synchronous
   `try_start_direct_public_stream` / `PendingDirectStream` (preserving
   cancellation-on-drop and streaming cancel guards), borrowed `&AppState` on
   the hot path, recycled the cleared request `HeaderMap` backing storage into
   the outgoing response while still releasing request `Bytes` synchronously,
   skipped redundant single-`Host` header probes, and inlined fixed-array
   `CompactToken` equality. Across 40 Date-exact CPU 3 pairs over
   `wtime-host-fast-pgo`, paired p50 saved a further **0.255 µs [0.175, 0.325]**
   (`16.38 → 16.12 µs`, min `15.50 µs`), server CPU saved **0.315 µs
   [0.195, 0.381]**, and per-request glibc traffic fell to **2.01 `malloc`s
   (117 B/req**: Hyper's 112 B timer box plus the 5 B `"hello"` body, **−95.3%
   allocations and −98.9% bytes** versus the prior typed build). Against the
   prior qualified typed build (`packed-method-dist`), `sync-service-fast-pgo`
   won **40/40 CPU 3 pairs** by **1.62 µs [1.52, 1.67]** at p50 (`17.69 → 16.05 µs`),
   **1.98 µs [1.50, 2.47]** at p95, **1.43 µs [1.35, 1.56]** server CPU (−13.0%),
   and **+5,429 RPS** (`53,968 → 59,644 RPS`).

In 24 Date-exact CPU 7 pairs against Cloudflare `workerd` `2026-11-23`, the
selected `sync-service-fast-pgo` build measured **16.32 / 19.45 µs** at p50
and p95 versus **33.23 / 43.39 µs** on `workerd`, achieving a **2.04× paired
p50 speedup [2.02×, 2.06×]** (**2.035×** ratio of medians, **−0.331 µs**
paired stretch gap, **22/24 pairs ≥ 2.00×**), **2.24×** faster p95
**[2.18×, 2.37×]**, **2.92×** less server CPU (**9.69 vs 27.98 µs**, DD
isolate **9.66 µs**), and **2.12×** higher throughput (**58,735 vs 27,733 RPS**,
peak **61,241 RPS**). The matched 24-pair Python client measured **65.44 / 88.67 µs**
versus **112.02 / 144.55 µs** (**1.71×** p50, **2.57×** less server CPU).
The exact linked `RuntimeService` measured **8.29 / 10.50 µs** against the
prior typed link's **8.85 / 10.57 µs** (paired p50 saving **0.58 µs**), and
the Scriptw / Node probes measured **1.388 / 0.227 µs** for header pairs,
**0.816 / 0.163 µs** for ten bound DataView reads, and **0.304 / 0.123 µs**
for request records. Every timed wire response checked status, body and all
headers including live `Date`, and all route, pipeline, fatal-error ordering,
OTLP logging, cancellation, redeploy, watchdog/reclaim and real hibernation
gates passed.

An independent 24-pair CPU 7 repeat on December 3 used the same DD and
workerd binaries, worker and native client. DD measured **17.16 / 19.24 µs**
at p50 and p95 versus **34.51 / 43.02 µs** on workerd. The ratio of p50
medians was **2.01×**, and the median paired ratio was **2.01×** with a 95%
interval of **1.98×–2.03×**. Both cohorts met the 2× p50 target by their
point estimates. Server CPU was **10.38 / 28.63 µs** per request, and the DD
isolate used **10.35 µs**. The sealed DD binary also matched all 144 paired
text, JSON and HEAD responses against the previous qualified build on the
original worker.

The preceding Request projection build measured 18.73 / 22.40 µs
against workerd's 33.02 / 41.99 µs on CPU 7, and 18.83 / 23.55 µs
against 33.25 / 44.67 µs in an independent CPU 3 cohort. Both runs
checked every response field.

In a separate 24-pair run, the exact linked RuntimeService measured
9.11 / 11.22 µs at p50 and p95. Across twelve exact-linked probe pairs,
Scriptw and Node took 1.447 / 0.248 µs for header pairs,
0.841 / 0.139 µs for ten bound DataView reads, and 0.292 / 0.126 µs
for request records.

On the same qualified Response source, LLVM basic-block placement and
cold splitting saved 0.26 µs [0.11, 0.38] at paired native p50. Python
p50 was inconclusive. The build retained byte-identical guest images,
and measured frontend-stalled cycles per request fell from 18,572 to
15,985. Applying the same flags atop the combined guard build gave
no repeatable native p50 gain across 40 pairs. The Python p50 saved
1.10 µs [0.02, 1.87] across 24 pairs.

A fixed-Wtime replay of guarded two-argument base-class construction
saved 0.81 µs [0.29, 1.20] at paired native p50 and 0.35 µs at
RuntimeService p50. Hardware counters measured two fewer generic
construction calls per request, with the same two live constructor
bodies and number of private-field initializations. The native
bootstrap grew by 0.57 MB in this replay. A separate diagnostic for
bodyless ingress preserved fresh Request objects and their abort-signal
closures and saved 0.65 µs [0.15, 0.99] at native p50 before the cost
of checking eligibility. With the new Rust admission logic in both
arms, the fixed-Wtime replay of the guarded bootstrap saved 0.45 µs
[0.09, 0.82] of paired isolate CPU. The native HTTP p50 interval
crossed zero and linked RuntimeService p50 was unchanged within
measurement resolution.

The qualified Response build's isolate profile captured 19,961 user
instruction samples over 24,000 checked requests, including 7,794 in
the DD executable's host code, 5,407 in the bootstrap and 3,683 in
Scriptw's guest runtime. The host moved an 8,248-byte Hyper service
future once per request on a reused connection. Separate instruction
counts confirmed this on all 400 checked requests.

On the later combined build, 964 of 1,027 samples in strict binding
lookup matched direct call sites in the Request URL getter and Response
constructor. Reusing the compiler's finalized lexical cells removed nine
named binding reads per request while preserving live values and
initialization checks. With Wtime held at `576f13a`, the change saved **0.65 µs
[0.21, 1.08]** at paired native HTTP p50 and **0.34 µs** at linked
RuntimeService p50. The bootstrap shrank by 212 KiB. Both bodies
executed on all 400 checked requests in each arm. The compiler replay
also checked TDZ, shadowing, live mutation and direct eval.

The class-binding change also held in a separately trained production
build on wtime `53c1907`. Across 40 native HTTP pairs, it saved
**0.66 µs [0.54, 0.79]** at p50, **0.95 µs [0.71, 1.09]** at p95,
and **0.64 µs [0.43, 0.69]** of server CPU per request. A separate
24-pair Python client run saved **1.60 µs [0.89, 2.01]** at p50.
The executing worker and native runtime matched byte-for-byte, and
the bootstrap matched the compiler replay. Forty focused payload,
header and property-observation checks passed.

The separately profiled two-argument constructor port was 0.34 µs
[0.13, 0.44] slower at paired native p50 than the combined build. It
adds 548 KiB to the native bootstrap. Sharing one mailbox wait shrank
the Hyper service future from 8,248 to 7,240 bytes and removed one stack
page probe in a separate ordinary build. Its 24-pair native p50 interval
crossed zero. The unchanged script and mapped Wasm program and runtime
images were checked in both mailbox builds, alongside public and private
HTTP/1.1 and HTTP/2, routing, cancellation and redeployment.

The combined build's public invocation handler accounted for an
estimated 0.58 µs of sampled isolate CPU. URL formatting and setup
accounted for about 0.07 µs, internal request ID formatting for 0.06 µs,
and asset and cache checks together for 0.04 µs. A separate fixed-Wtime
replay of synchronous invocation with steady worker selection and live
request context produced no repeatable HTTP p50 gain.

The 16 live reads of private `RequestContext` fields already take compact
slot paths. Their guards and loads accounted for about 0.20 µs of sampled
isolate CPU per request in the exact scalar-write binary. A fixed-Wtime
replay of a fresh record literal with the same prototype was 2.16 µs
[1.71, 2.58] slower at paired native p50.

A fixed-Wtime diagnostic passed the complete worker a plain record with
the incoming URL. It saved **3.11 µs [2.32, 3.30]** at paired native HTTP
p50 and **1.16 µs** at linked RuntimeService p50. Omitting the public
execution context too increased the native p50 saving to **4.11 µs
[3.61, 4.80]**. These measurements price allocations and work that a
compiler may be able to remove. The diagnostic changes Request identity
and can skip observable property operations. A separate parser prototype
confirmed that the unchanged worker reads the parameter's `url` before
any other observable operation and has no other use of the parameter.

Checking live prototypes, accessors and the current `fetch` via guest
reflection made the diagnostic **1.82 µs [1.35, 2.31] slower** than the
ordinary path. The guarded fallback matched live URL and `fetch` getters,
inherited Symbol and `requestId` setters, and Proxy observations. A
scalar entry would need an exact compiler proof and allocation-free
runtime guards to capture the measured savings while preserving those
fallbacks. The reported projection timings use the same host and wtime
`576f13a` in both arms.

The live native Request guard and parser proof saved **0.77 µs
[0.53, 1.01]** at paired native HTTP p50, **1.20 µs [0.81, 1.62]** at
p95, and **0.74 µs [0.50, 0.90]** of isolate CPU with wtime `576f13a`.
The 40-pair comparison toggled proof enrollment in the same binary.
All 400 counted requests used projection when enrolled. Full live
bootstrap, runtime, and worker text matched across arms, and six
observable fallback cases and 11 HTTP payload and header checks passed.
Linked RuntimeService p50 saved 0.35 µs.

After Request projection, omitting the unused public `ExecutionContext`
saved another **1.27 µs [1.08, 1.55]** at paired native p50. Hardware
counters confirmed that all 400 counted requests skipped its constructor.
The fallback worker that captures `arguments` still received a real
context on all 400 requests in both arms. Staged fallback checks observed
the original setters, read-only properties, Proxy effects and receiver.

A fresh 40-pair comparison toggled both optimizations together in the
same binary and bootstrap. It saved **2.32 µs [1.98, 2.56]** at native
p50, **3.13 µs [2.87, 3.64]** at p95, and **2.17 µs [1.93, 2.46]** of
server CPU. Linked RuntimeService p50 saved 0.61 µs. Reusing the small
projected object for repeated URLs had a near-zero point estimate with
an interval spanning a 0.38 µs gain to a 0.43 µs regression.

The freshly profiled production build with Request projection and
context elision saved **0.92 µs [0.74, 1.00]** at paired native p50
and **1.30 µs [0.93, 1.61]** at p95 against the class-binding build.
Production uses wtime `53c1907` in both arms. The same worker source
produced distinct native images against the two runtime builds. A
24,000-request profile verified the live bootstrap, runtime and worker
images. Samples in both skipped construction paths fell to zero.

Restoring the original async context value let Scriptw clear an absent
context without allocating a boxed null. Two 40-pair replays with
wtime `576f13a` saved **0.31 µs [0.06, 0.49]** at paired native p50
using a bootstrap interval stratified by CPU. The p95 interval crossed
zero and linked RuntimeService p50 saved 0.06 µs. The same 400 checked
requests boxed the context 800 times before and 400 times after.
Nested async-local stores, thenables, exceptions, and background
callbacks produced the same results. Replacing only the embedded
bootstrap in a local copy of the exact production ELF confirmed the
allocation reduction but saved less than 0.01 µs at paired p50 across
40 pairs. That control used identical host instructions, runtime and
worker code. The qualified build retains the original restoration path.

Using the known string and headers after the default text Response
guard saved 0.63 µs [0.43, 0.83] in a 40-pair standalone replay. The
40-pair replay with async-context restoration already enabled instead
increased paired p50 by 0.22 µs, with an interval spanning a 0.10 µs
gain to a 0.50 µs regression. Both changes together saved 0.07 µs
against the original projection build, with an interval crossing zero.
The typed Response arm alone also matched the context restoration arm
within measurement uncertainty.

On the unchanged worker, calibrated native brackets put URL projection
and reading the URL at about 0.06 µs of guest work per request. Generic
dispatch plus the unused arguments object accounted for about 0.30 µs.
These are gross costs measured at instruction boundaries. A compiler
change proved that the worker's synchronous `for…of` loop cannot
observe `arguments`. Rebuilding only that worker with wtime
`576f13a` saved **0.59 µs [0.49, 0.98]** at paired native p50 across 64
pairs. The separate worker-only replay on the profiled production host
saved **0.18 µs [0.15, 0.33]** at paired p50 and 0.42 µs at p95 across
40 pairs. Both replay arms used identical host, bootstrap and runtime
code. Each unchanged request dropped one object allocation and three
property appends. Compiled fallback cases kept the original observed
arguments, receiver, Proxy calls and iterator closing. Re-emitting the
bootstrap and runtime at the benchmark's compiler fingerprint confirmed
that neither image changed.

The full strict-iteration build used the same host profile data as the
qualified Request projection build. It verified the exact worker text
from the replay and byte-identical bootstrap and runtime code. The exact
response, URL, and request-observation cases passed. Across 40 native
HTTP pairs, the rebuilt server was **3.46 µs [3.27, 3.60] slower** at
paired p50 and **4.29 µs [3.91, 4.57] slower** at p95. The 24-pair
Python comparison regressed by 17.75 µs [17.27, 18.66] at p50.
Host executable text grew by **3.19 MB**. Four counterbalanced
hardware-counter runs put isolate user cycles at **41.6k versus 56.6k**
and retired instructions at **68.7k versus 78.6k** per request.
Front-end stalled cycles rose from **13.6k to 28.0k**. In separate
24,000-request captures, the host accounted for 72% of the additional
cycle samples and the worker's share fell. Retraining with the same request mix
produced only **40.9% edge-profile overlap** with the inherited profile.

The freshly profiled strict-iteration build removed that regression.
Comparing two builds of the same strict-iteration source, retraining
reduced isolate user cycles from **57.1k to 38.5k** per request.
Against the qualified projection build, native HTTP p50 changed by
+0.035 µs [−0.107, +0.108] across 40 pairs on CPU 4 and −0.003 µs
[−0.098, +0.090] across 64 pairs on CPU 7. Python HTTP p50 saved
0.70 µs [0.50, 1.25] on CPU 4. The response and fallback checks
passed. The native comparisons gave no repeatable p50 gain, so the
qualified workerd reference still uses the projection build.

Passing one argument after the existing Request projection proof
removed two **40-byte indexed descriptors per request**. The unchanged
worker passed the `/text` and `/json` response checks and 25 fallback
cases. With wtime fixed at `576f13a`, paired native p50 changed by
−0.335 µs [−0.498, +0.033] across 64 pairs on CPU 2 and +0.330 µs
[−0.148, +0.485] across 48 pairs on CPU 6. The latency gain did not
replicate.

After retraining the host profile, skipping a proven idle checkpoint
saved **0.32 µs [0.20, 0.40]** at paired native HTTP p50 and
**0.75 µs [0.31, 1.08]** at p95 across 40 pairs with one executable.
The rebuilt executable beat the qualified DD build by **0.75 µs
[0.63, 0.84]** at paired p50 and **0.79 µs [0.30, 1.16]** at p95 in
a separate 40-pair comparison. Both used the same worker source and native
worker image. Pending timers and foreign operations kept the normal
checkpoint, and the fatal-response ordering tests passed in both modes.
An independent 40-pair repeat on CPU 3 saved 0.83 µs [0.72, 0.92] at
p50 and 0.97 µs [0.64, 1.33] at p95.

A separate wtime experiment removed barriers from scalar stores of
proven null references. The serialized bootstrap shrank by **876,544
bytes (1.84%)**. With the earlier DD host fixed, paired native HTTP p50
saved 0.258 µs [0.158, 0.300] across 40 pairs. With the idle-checkpoint
host fixed, the p50 change was **+0.095 µs [−0.040, +0.185]** across
another 40 pairs. Both kept the same executing runtime and worker images.

The preceding Request projection build's native 2× gap was **2.26 µs [2.01, 2.40]**
at the median of the paired differences. None of the 24 pairs
reached 2×. Its host profile attributed about **1.02 µs of user CPU**
to local admission, launch, completion, resource cleanup and idle
publication, including work that a shared request record would still
have to do. A calibrated diagnostic timed the four intervals most
directly affected by that record across 28,800 checked responses. Their
median gross costs summed to **125 ns per request**, before any new
work. The diagnostic did not measure an HTTP latency gain.
In a separate isolated OpState probe, using a faster hash
for trusted TypeId keys saved **64 ns [57, 86] per ten lookups**.
The OpState probe does not measure HTTP latency.

With wtime held at `576f13a`, moving thirteen frequently sampled
bootstrap functions together reduced their native address span from
39.39 MB to **418 KB**. Paired HTTP p50 changed by +0.064 µs
[−0.273, +0.288] across 40 pairs. Packing only the sampled and
branch-observed blocks reduced the entry span further to **49.9 KB**
and increased paired p50 by **3.88 µs [3.60, 4.16]** and p95 by
**4.74 µs [4.06, 5.50]**. The host, Wasm, native runtime and worker
were identical in each comparison. Both layouts passed 11 HTTP
response checks. Hardware counters for the block split recorded 21%
more front-end stalled cycles with nearly unchanged retired instructions.

A fixed-wtime replay also moved generic response settlement into a
separate function. Native code in the hot settlement function shrank
from **187 KB to 42 KB**, and the fallback ran when a four-byte budget
rejected inline completion. Compared with the inline typed replay,
paired p50 changed by −0.10 µs [−0.24, +0.43] over 40 pairs on CPU 2
and −0.13 µs [−0.51, +0.27] over 48 pairs on CPU 1. Both intervals
crossed zero. Response state, waitUntil, cancellation, backpressure
and redeploy checks matched.

The selected combined production build performs one readiness wait, one
receive and one send per warmed request. Scheduler code sampled at about
0.40 µs of user CPU includes required work. Four quiet weak-reference
crossings together took about 0.17–0.19 µs in calibrated diagnostic
brackets. Those paths leave less room than the request materialization
experiment.

Direct writing of host argument fields, independently tested on the
combined build, increased paired native p50 and isolate CPU by 0.10 µs
each. The separate Python p50 interval crossed zero.

Retraining the host profile for the generated class binding cells
removed the regression seen with the earlier profile. The fresh build
saved 0.30 µs [0.18, 0.47] at paired native p50 against the Fetch build.
The Python p50 interval crossed zero, as did both native p50 trials
against the combined header and write build. The class compiler and
loaded worker image match the original class experiment.

Replaying the exact linker inputs for wider-profile `e91624d`
packed 88 sampled host functions into an address span below 580 KB.
The first frequency-order comparison saved 0.21 µs at paired native
p50 [−0.05, 0.29]. A 40-pair repeat and a branch-neighbor ordering
also gave inconclusive results. The raw data records the linker input
hash, measured layout and response checks.
[Paired runs, hashes and diagnostic data](assets/local-20261130/dd-warm-text-parity.json.xz)

### Packed literals and GC safepoint metadata (2026-11-30)

The React SSR replay used the complete 113,442-byte bundle, its profiled
startup layout and native outlining. Latin-1 source literals use fewer
bytes in the program's passive segment and widen when first read. Wtime's
direct page index narrows the GC safepoint rows while keeping the same
27,193 return PCs and 362,662 root slots.

| React SSR image | Installed bytes | Zstd -19 bytes |
| --- | ---: | ---: |
| Preview 2 | 6,304,653 | 1,473,162 |
| Compiler-emitted Latin-1 literals | 6,206,349 | 1,476,643 |
| Direct GC safepoint index | 6,128,525 | 1,449,198 |
| Both | 6,034,317 | 1,452,221 |

Both changes together returned the exact 1,703-byte HTML from fresh
initialization, snapshot restore and each of 25 retained renders. The
separate direct-index A/B used 60 launch pairs with the Btrfs worker file
evicted, fs-verity enabled, the shared runtime warm and profile-based
prefetch. Fresh storage reads fell from 1,044,480 to 897,024 bytes and
restored reads fell from 925,696 to 860,160 bytes. Both first-response timing
intervals included parity. Retained render medians were 350 and 349 µs.
In a separate replay of a Latin-1 prototype, adding the same index increased
fresh reads from 909,312 to 974,848 bytes and restored reads from 860,160 to
888,832 bytes. The profile and layout therefore matter for deployment reads.
The new index uses a descriptor version that requires a matching Wtime
loader for those workers.

Preview 2's executable text alone occupies 5.50 MB. Reaching 2 MB as a
directly mapped image would require removing at least 3.50 MB of text even
if all other sections were empty. The next scope that could reach that
target is typed lowering and shared cold code across large function bodies,
or an installed representation that can page compressed cold code.

### Native outlining profiles

On Linux x86-64, pass `--native-outline outline.json` to share repeated
instruction sequences at selected native sites. Builds can apply both an
outline profile and a first-use layout. Benchmark both with representative
requests, since sharing code can cause more pages to be read during startup.

The JSON uses `format: "scriptw-native-outline-v1"`, `wasm_sha256` from
the layout map, and a `functions` array. Each function has `defined_ordinal`,
`body_sha256` for its assembler output before branch relaxation, and `sites`
as ascending `[start, end, group]` triples with exclusive end offsets.
Use offline compiler instrumentation to collect native instruction spans and
body digests. The native compiler validates each span and emits one shared
sequence for sites in the same group. Use the layout map from the build before
outlining for profiling. The last physical function range in an outlined image
extends through the shared helper code. Keep the compiler, target features, and
optimization settings identical when building from a profile. Capture a new
snapshot and prefetch plan for the resulting image.

On the complete React SSR bundle, the release CLI produced a **6,873,997-byte**
native worker, down 7.3% from 7,418,765 bytes with first-use function placement
alone. Across 60 pairs with the worker evicted and the shared runtime warm,
first checked HTML after restore took 7.24 → 7.27 ms and fresh initialization
took 8.33 → 8.38 ms. First-response storage reads rose 6–7%. Steady render
time stayed within 1.1% at the upper end of the paired confidence interval.
The separate late-property worker shrank from 304,013 to 295,821 bytes and
preserved all 66 expected responses. Both post-training calls had comparable
CPU time across 60 paired launches.

### Btrfs compression for the mapped worker

The same 7,418,765-byte profiled native image can be mapped directly from Btrfs
with transparent compression. A full cold read of the sealed file at zstd
level 15 read **1,990,656 bytes** of file data from storage. The worker still
has the same logical file size, and the storage count excludes filesystem and
fs-verity metadata.

| Btrfs storage for the same React worker | Full cold file data read | Cold process to HTML after snapshot restore | Cold process to HTML from fresh initialization |
| --- | ---: | ---: | ---: |
| Uncompressed extents | 7.42 MB | 10.25 ms | 9.77 ms |
| zstd level 3 | 2.31 MB | 10.04 ms | 10.38 ms |
| zstd level 9 | 2.11 MB | 9.97 ms | 10.36 ms |
| zstd level 15 | 1.99 MB | 10.12 ms | 10.51 ms |

The launch runs used 40 randomized pairs per comparison on the same x86-64
host. Each worker file was evicted and verified nonresident. The shared runtime,
snapshot and host executable were warm. Every response matched the complete
1,703-byte HTML. At level 15 the snapshot-restore ratio was 0.987 with a 95%
paired interval of 0.963–1.023. Fresh initialization was slower with a paired
interval of 1.044–1.094. With the worker file warm, fresh process timings were
comparable for both paths. The embedding host used the same fs-verity
admission and native mappings in all four cases.
[Deployment steps](contracts/foreign-modules.md#precompiled-execution)

### Prefetch from the first-request profile

`from_fs_verity_with_prefetch` starts reading measured file ranges during
admission. A second paired run used the same profiled React image and the
same host for both arms. Separate 4 KiB traces supplied ranges for a restored
request and for fresh initialization followed by a request.

| Cold worker to exact HTML | Demand paging | Profiled prefetch | Process storage reads before → after |
| --- | ---: | ---: | ---: |
| Uncompressed, snapshot restore | 10.43 ms | 7.01 ms | 7.22 → 1.45 MB |
| Uncompressed, fresh initialization | 11.38 ms | 7.85 ms | 7.22 → 2.26 MB |
| Btrfs zstd level 15, snapshot restore | 9.38 ms | 7.32 ms | 2.02 → 0.99 MB |
| Btrfs zstd level 15, fresh initialization | 10.36 ms | 8.54 ms | 2.02 → 1.22 MB |

Each row covers 40 randomized pairs across three verified inodes per filesystem
mode. The worker began with zero pages resident. The shared runtime and snapshot
were warm. Prefetch cut restored and fresh Btrfs launch latency by 20.9% and
18.1% by paired medians. With an already-resident Btrfs worker file, each launch
took about 0.8% longer. In the 25-response run, Btrfs reads rose to 1.90 MB as
later requests reached pages outside the first-response trace. Steady renders
remained around 375 µs. The full HTML and both late getter results matched.
[Use a prefetch profile](contracts/foreign-modules.md#prefetch-a-sealed-native-image)
