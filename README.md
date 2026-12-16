# scriptw

Scriptw compiles JavaScript ahead of time to WebAssembly, either as a standalone WASI Preview 1 command or a reusable [embedded module](docs/embedding.md). The compiler is written in [Goose](https://github.com/mewhhaha/goose-to-wasm). It resolves lexical bindings and closures, lowers the program to structured IR and emits Wasm functions with exception handling. [wtime-aot](https://github.com/mewhhaha/wtime) can turn the module into a native executable.

**Experimental rewrite.** The Goose compiler exceeds the recorded Test262 pass count of the [Rust baseline on main](https://github.com/mewhhaha/scriptw/tree/f5d970a78308067d6fc65f0e919be162d8bf5026). The host API differs and [implementation limits](#limits) remain.

## Get started

`build.sh` uses local tools or downloads verified releases of `goosew` v2026.6-2 and `wtime-aot` v0.14.0. The Bash CLI runs ordinary builds directly. Python 3 handles host registries (`--link`) and Test262.

```sh
./build.sh
printf 'print("Hello Wasm");\n' > hello.js
./build/bin/scriptw run hello.js
./build/bin/scriptw build wasi hello.js -o hello.wasm
./build/bin/scriptw precompile hello.js -o hello
./build/bin/scriptw run --runner node hello.js
./build/bin/scriptw check hello.js
./build/bin/scriptw dump-ir hello.js
```

For a reusable library, run `./build/bin/scriptw precompile --embedded app.mjs -o app.so`. The [embedding guide](docs/embedding.md) covers the Python host, portable Wasm calls, snapshots, typed host imports and worker threads with optional shared memory.

Use [`--preload` to add web or edge APIs](docs/embedding.md#adding-web-and-edge-apis) before application modules load. Combine it with `--link` for native host functions. The [React Router integration check](tests/test_react.py) compiles a Vite worker with an external web API implementation.

## Performance

On 2026-12-15, four joins of 2,048 values per native process took 21.38 → 0.63 ms CPU for numeric IDs and 25.01 → 0.61 ms for mixed values compared with `724d592d2`. Dense strings already used a single output allocation and took 0.41 → 0.39 ms. [The benchmark](tests/bench_strings.py) checks output against Node.js. These are medians of 15 alternating runs pinned to one Linux x64 CPU, including launch and output.

Across [six standalone edge applications](CONTRIBUTING.md#standalone-edge-applications) on Linux x64, Goose `36a0fad38` compiled JS to Wasm 28.7× faster than Rust main and built native executables 6.6× faster. Warm batches ran 4.12× faster (71.1 vs 292.7 µs). These are geometric means of per-app medians for CPU-only workloads. They exclude HTTP and framework overhead.

Linux x86-64, 2026-12-13. Each time below is the median of seven fresh processes including startup. Scriptw ran precompiled executables. Node.js v24.19.0 ran the same source with `node -e`. Outputs matched. These two examples measure the effect of guarded direct calls, numeric operations and binding checks on the Goose rewrite.

| Workload | Goose `90ca82430` | Goose `5948b5da9` | Node.js |
| --- | ---: | ---: | ---: |
| Recursive Fibonacci, n = 30 | 1,117.89 ms | 39.07 ms | 46.96 ms |
| Sum integers from 0 to 9,999,999 | 154.22 ms | 45.80 ms | 95.87 ms |

At `5948b5da9`, a dev compiler build took 229 ms and a release build took 806 ms. The Fibonacci program took 1.98 ms to compile to Wasm. Its module grew from 67,222 to 96,412 bytes as the runtime expanded. The hello example remained 141 bytes. Build times vary with machine load.

On 2026-12-14 the compiler at `646e0b6c3` emitted 474,925 bytes of Wasm for Fibonacci and 471,852 for the sum loop, about 42% smaller than at `0783c126f`. Reusing four isolated worker instances and restoring a snapshot between inputs reduced CPU time per batch by 47–68% across [six archived workloads](CONTRIBUTING.md#embedded-workers-and-memory). A synchronous loop allocating 96 one-MiB buffers used 12.1 MiB of Wasm memory, down from 97.9 MiB.

A separate lookup benchmark wrote 10,000 numeric keys on an ordinary object, read them back and summed the values. Adding a hash index for large property tables reduced the median from 1,217.88 ms at `93e937cce` to 6.44 ms at `e42baeeb7`. Node.js took 49.79 ms alongside the indexed build. Each median covers three fresh processes on the same host, including startup. All printed `49995000`. The index costs extra memory for large objects.

For `Array.from({ length: 10000 }, (x, i) => i + 1)`, writing directly into fresh intrinsic arrays cut the median from 9.45 ms at `aefed37d1` to 1.38 ms at `75e76701c`. Node.js v24.19.0 took 19.55 ms. These are seven interleaved process launches per version, including startup, with the length and first and last values checked. Custom constructors still use property descriptors.

## Correctness

On 2026-12-16, `python3 tests/run_tests.py` passed **306 of 306 checks**, including 223 programs compared against Node.js v24.19.0 on native `wtime-aot` and portable `node:wasi`. Four CLI tests and thirteen embedding and linker tests passed on Linux x64.

On 2026-12-14 the `language/eval-code` and `annexB/language/eval-code` directories passed **924 of 924 executions** on each of native `wtime-aot` at `4b96b564b` and portable `node:wasi` at `bd65b92eb` (816 files per run, both applicable modes, zero failures or unsupported executions).

On 2026-12-14 the [full pinned Test262 run](test262/reports/e1c88ec28.json) at `e1c88ec28` passed **102,993 of 102,994 executions (99.999%)** with one failure, zero unsupported executions and zero timeouts. The sole failure concerns [contradictory expectations for `arguments`](https://github.com/tc39/test262/issues/5113). Linux x64 `wtime-aot --baseline` ran both applicable modes across 53,616 files at pin `6a4268a93`. See [commands and comparison with Rust](CONTRIBUTING.md#measured-conformance).

## Limits

- Generators, async iteration, explicit resource management, modules, Unicode, RegExp, Proxy, decorators, private field branding and typed arrays have gaps. Intl includes Locale, Collator, NumberFormat, DateTimeFormat, RelativeTimeFormat, DurationFormat, ListFormat, PluralRules, DisplayNames, Segmenter and supported value lists. Segmenter uses 49,266 bytes of Unicode 17 root break tables. Dictionary segmentation and locale-specific break rules are missing. Locale tables add 971,432 bytes to modules that can reach locale services and expand by group on first use. DisplayNames includes Arabic, Chinese, English, French, German, Hindi, Italian, Japanese, Korean, Portuguese, Russian and Spanish. Formatting has gaps in large-number plurals, compound units, range patterns, currency names and calendar and time zone labels. Date local time uses UTC. Temporal implements parts of Instant, Duration, ZonedDateTime, Now and the ISO plain date and time types. Zoned calculations use IANA 2026a data for 598 identifiers, including historical offsets, recurring rules and daylight-saving transitions. Temporal recognizes 16 calendar identifiers and their aliases. Calendar support is partial. Chinese and Dangi use astronomical data for 1601–2598 and a mean solar term model outside that range. Umm al-Qura uses tabular civil rules outside 1300–1600 AH. Calendar tables add 18,920 bytes to non-minimal modules. Modules that can reach time zone services include 106,289 bytes of zone tables that expand on first use.
- RegExp has gaps in empty class strings and multi-code-point lookbehind. Nested classes are limited to 256 levels. Backtracking is capped at 64 MiB of choices and 20 million steps per match. Modules retaining the full runtime include 99,321 bytes of RegExp and identifier tables, 20,920 bytes of casing data and 85,160 bytes of normalization data. String comparison handles canonical equivalents, case, accents, numeric runs and German phonebook order. Other locale-specific tailoring is incomplete.
- The CLI links relative imports from files under the entry directory and accepts declared host modules for embedded builds. Computed specifiers must match a request discovered at compile time. Deferred evaluation and asynchronous cycles have limited coverage. Source-phase imports of `.bin` files expose opaque binary sources. JavaScript files have no source object. ShadowRealm.importValue uses separate instances of linked modules and transfers primitives and callable wrappers. Resolution uses the entry directory.
- Error.stack and legacy function introspection cover the first 64 synchronous frames. Stack traces omit line numbers and async parents. Ordinary recursion raises RangeError at 1,024 active JS frames. Strict tail transfers use Wasm tail calls and allocate argument snapshots.
- Standalone programs contain no interpreter or parser. The compiler prepares known strings for `eval`, function constructors, `ShadowRealm.evaluate` and host scripts. It checks the builtin identity and guards alternatives with exact string comparisons. It can trace assignments, aliases, captured arguments, bound constructors, bounded counters and finite alternatives from literal records and arrays. Runtime-generated and unmatched source raises `EvalError`. The Test262 host also reports caught unsupported calls.
- A non-moving collector runs between jobs after 8 MiB of allocation, including reused blocks. Conservative scanning can retain dead objects and weak symbol targets. Selected synchronous loops also collect newer allocations. Resumable frames, other loops and long stretches without checkpoints can still accumulate garbage. The allocator reuses small blocks and large buffers. Wasm memory cannot shrink. BigInt caps a single magnitude allocation at 16 MiB. Buffers reserve their maximum capacity up front, capped at 256 MiB. Guest-created shared buffers are local to one instance. Finite waits poll the monotonic clock and can use a full CPU core. The Test262 host schedules linked worker callbacks cooperatively. It shares bytes within one Wasm instance. It cannot run workers in parallel, propagate buffer growth across agents or suspend an arbitrary call stack.
- The embedded host accepts zero or one string argument per exported call and supports trusted, in-process snapshots. The [linker](docs/embedding.md#host-modules) connects typed functions and fixed-size shared buffers to independent heaps running in parallel. Native buffer sharing requires Linux x86-64. The new host API is incompatible with the earlier Rust API.

[Development and testing](CONTRIBUTING.md) · [Compiler contract](AGENTS.md) · [Third-party notices](THIRD-PARTY-NOTICES.md)
