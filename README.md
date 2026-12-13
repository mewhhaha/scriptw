# scriptw

Scriptw compiles JavaScript ahead of time to standalone WASI Preview 1 WebAssembly. The compiler is written in [Goose](https://github.com/mewhhaha/goose-to-wasm). It resolves lexical bindings and closures, lowers the program to structured IR and emits Wasm functions with exception handling. [wtime-aot](https://github.com/mewhhaha/wtime) can turn the module into a native executable.

**Experimental rewrite.** The Goose compiler still has substantial language and host gaps compared with the Rust implementation preserved at `999ae6f23`.

## Get started

`build.sh` uses local tools or downloads verified releases of `goosew` v2026.6-2 and `wtime-aot` v0.14.0. The CLI uses Python 3.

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

## Performance

Linux x86-64, 2026-12-13. Each time below is the median of seven fresh processes including startup. Scriptw ran precompiled executables. Node.js v24.19.0 ran the same source with `node -e`. Outputs matched. These two examples measure the effect of guarded direct calls, numeric operations and binding checks on the Goose rewrite.

| Workload | Goose `90ca82430` | Goose `5948b5da9` | Node.js |
| --- | ---: | ---: | ---: |
| Recursive Fibonacci, n = 30 | 1,117.89 ms | 39.07 ms | 46.96 ms |
| Sum integers from 0 to 9,999,999 | 154.22 ms | 45.80 ms | 95.87 ms |

At `5948b5da9`, a dev compiler build took 229 ms and a release build took 806 ms. The Fibonacci program took 1.98 ms to compile to Wasm. Its module grew from 67,222 to 96,412 bytes as the runtime expanded. The hello example remained 141 bytes. Build times vary with machine load.

## Correctness

On 2026-12-13 at `9528b5f8c`, `python3 tests/run_tests.py` passed **72 of 72 checks**, including 40 programs compared against Node.js on both native `wtime-aot` and portable `node:wasi`.

The full pinned Test262 baseline at **`5948b5da9`** passed **41,816 of 102,994 executions** (40.6%), with 57,874 failures and 3,304 explicitly unsupported executions. The full baseline predates the class, buffer and iterator changes.

At `c81c2b133`, the class element syntax selection passed 1,004 of 1,004 executions and the BigInt and JSON selection passed 768 of 768. Both had zero failures and zero unsupported cases. See [the verification report](CONTRIBUTING.md#measured-conformance) for the exact commands, modes and other selections. All Test262 runs used pinned revision `6a4268a93` and native x64 `wtime-aot --baseline`.

## Limits

- Generators, async iteration, explicit resource management, modules, Unicode, RegExp, Proxy, private field branding and typed arrays have gaps. Intl and Temporal remain unimplemented.
- Standalone programs contain no interpreter or parser. Dynamic source evaluation through `eval` or `Function` is explicitly unsupported.
- Linear memory uses a bump allocator without garbage collection. BigInt caps a single magnitude allocation at 16 MiB. Buffers reserve their maximum capacity up front, capped at 256 MiB. SharedArrayBuffer views share bytes within one instance. Cross-agent sharing and Atomics remain open.
- The target is a WASI command. The earlier embedding and snapshot APIs remain unavailable.

[Development and testing](CONTRIBUTING.md) · [Compiler contract](AGENTS.md) · [Third-party notices](THIRD-PARTY-NOTICES.md)
