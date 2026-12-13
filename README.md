# scriptw

**JavaScript compiled ahead of time to WebAssembly — rewritten in [Goose](https://github.com/mewhhaha/goose-to-wasm) and compiled natively with `goosew` + [`wtime-aot`](https://github.com/mewhhaha/wtime).**

No Rust/Cargo toolchain, no LLVM/Clang, no embedded JS interpreter or VM: `./build.sh` compiles the entire JavaScript compiler from scratch in under a second (`~0.1–0.3 s` dev, `~0.6–1.6 s` release) and emits standalone WASI Preview 1 WebAssembly binaries that `wtime-aot` lowers directly to native executables.

## Architecture

```text
JavaScript source
  → src/lexer.goose + src/parser.goose      (ES2024 script & module parser)
  → src/early_errors.goose                  (static early error validation)
  → src/resolve.goose                       (lexical scopes, TDZ, flat-upvalue closures)
  → src/lower.goose + src/ir.goose          (structured Spec/Lowering IR)
  → src/opt.goose                           (constant folding, WASI fast paths, reachability)
  → src/codegen.goose + src/wasm_enc.goose  (WebAssembly 3.0 + try_table + WASI Preview 1)
  → wtime-aot --backend x64|aarch64         (standalone native executable)
```

- **Zero-overhead fast path:** Pure constant/print scripts compile to a **141-byte** standalone WASI `.wasm` (`11.3 KiB` static x64 ELF via `wtime-aot`, launching in `~1.1 ms`).
- **Real compiled Wasm:** Non-trivial scripts compile functions directly into Wasm functions with NaN-boxed 64-bit `JSVal` values, linear-memory objects/arrays/closures/TypedArrays, Wasm `try_table`/`throw` exceptions, and compiled runtime builtins (`Object`, `Array`, `String`, `Number`, `Boolean`, `Function`, `Math`, `JSON`, `Map`, `Set`, `RegExp`, `BigInt`, `Symbol`, `Promise`/`async`/`await`, `Date`, `ArrayBuffer`, TypedArrays).
- **Portable Wasm + native AOT:** Emitted `.wasm` runs natively via `wtime-aot` and portably in Node.js `node:wasi`.

## Get started

`./build.sh` resolves local `goosew` (`v2026.6-2`) and `wtime-aot` (`v0.14.0`) binaries (or downloads SHA-256-verified release binaries into `build/toolchain/`), builds `build/scriptw-compiler`, and links `build/bin/scriptw`.

```sh
./build.sh            # release build (~0.6-1.6 s)
./build.sh --dev      # fast dev build with goosew -O0 + wtime-aot --baseline (~0.1-0.3 s)

printf 'print("Hello Wasm");\n' > hello.js
./build/bin/scriptw run hello.js
```

Other CLI commands:

```sh
./build/bin/scriptw build wasi hello.js -o hello.wasm     # standalone WASI Preview 1 .wasm
./build/bin/scriptw precompile hello.js -o hello          # standalone native executable via wtime-aot
./build/bin/scriptw run --runner node hello.js            # run emitted .wasm via Node.js node:wasi
./build/bin/scriptw check hello.js                        # parse + early errors + scope resolution only
./build/bin/scriptw dump-ir hello.js                      # inspect Spec/Lowering IR
```

## Measured build & compile times

Measured on Linux x86-64 (2026-12-13) with `goosew v2026.6-2`, `wtime-aot v0.14.0`, and Node.js v26.13.1:

| Metric | Measured result |
| --- | ---: |
| Compiler build (`./build.sh --dev`) | **95–270 ms** (`goosew -O0` + `wtime-aot --baseline`) |
| Compiler build (`./build.sh` release) | **0.56–1.61 s** (`goosew` + `wtime-aot`) |
| `hello.js` → `.wasm` (`build/scriptw-compiler`) | **1.98 ms** median (**141 B** `.wasm`, **11.3 KiB** ELF) |
| `hello` precompiled native launch | **1.07 ms** median |
| `fib(30)` → `.wasm` (full runtime) | **6.34 ms** median (**67.2 KiB** `.wasm`, **144.4 KiB** ELF) |
| 974 pinned Test262 cases (compile + AOT + run, 6 jobs) | **5.16 s** (~189 cases/sec) |

## Test & conformance status

Differential fixture results and pinned Test262 results are tracked separately:

- **Differential & conformance fixture suite (`python3 tests/run_tests.py`):** **42/42 passed (0 failed)** in `3.7 s` — verified byte-for-byte against Node.js v26.13.1 on both `wtime-aot` native execution and `node:wasi` portable Wasm, covering arithmetic/IEEE-754, bitwise, coercion, strings/templates, control flow/labels, closures/`for (let)` captures, `this`/`call`/`apply`/`bind`/`arguments`, objects/prototypes/accessors, arrays, classes/`extends`/`super`/`#private`, destructuring/rest/spread/optional chaining, `try`/`catch`/`finally` abrupt completions, `for-in`/`for-of`/`[Symbol.iterator]`, `Map`/`Set`, `JSON`, `Math`, `RegExp`, `BigInt`/`Symbol`, `ArrayBuffer`/TypedArrays, `Promise`/`async`/`await`, strict mode/TDZ, ES modules, 12 compile-time early error checks, 3 explicit unsupported `eval`/`new Function` checks, and minimal `.wasm` size.
- **Pinned Test262 subset (`test262=6a4268a93`, 2026-12-13, `wtime-aot --baseline`):** **720/974 passed (73.9% overall; 79.4% of the 907 non-`eval` cases)**, `187` failed, `67` explicitly reported as unsupported dynamic `eval` (`0` timeouts) across 25 core `language/*` and `built-ins/*` directories (`literals`, `types`, `expressions/{addition,subtraction,multiplication,division,logical-not,conditional}`, `statements/{if,while,do-while,switch,try}`, `Math/{abs,floor,ceil,max,min,sqrt,pow}`, `JSON`, `Array/isArray`).
  - This is a **subset** of the pinned Test262 suite, not a full 102,994-execution run. Reproduce with:
    ```sh
    python3 scripts/run_test262.py --paths language/literals/boolean,language/literals/null,language/types/undefined,language/types/null,language/types/boolean,language/expressions/addition,language/expressions/subtraction,language/expressions/multiplication,language/expressions/division,language/expressions/logical-not,language/expressions/conditional,language/statements/if,language/statements/while,language/statements/do-while,language/statements/switch,language/statements/try,built-ins/Math/abs,built-ins/Math/floor,built-ins/Math/ceil,built-ins/Math/max,built-ins/Math/min,built-ins/Math/sqrt,built-ins/Math/pow,built-ins/JSON,built-ins/Array/isArray --jobs 6
    ```

## Limits & caveats

- **Early Goose rewrite:** This PR replaces the retired Rust implementation (preserved in Git at `999ae6f23`, `v0.1.0-preview.15` at `a52c0865a`; retired JS implementation at `2107dfe9a`) with a greenfield Goose compiler. Full Test262 coverage, `Proxy`/`Reflect`, `Intl`, `Temporal`, generators, arbitrary-precision BigInt (>64-bit), GC collection (currently bump-allocated linear memory), and specialized direct-call/numeric optimizations (e.g., `fib(30)` currently takes `1.07 s` vs `58 ms` in Node due to dynamic `rt_call` dispatch) remain active work.
- **No runtime `eval` / `new Function`:** Standalone Wasm ships no parser or interpreter; dynamic evaluation throws an explicit `EvalError` (`UnsupportedError`).
- **Supported hosts:** `wtime-aot` (`x64` / `aarch64`) and WASI Preview 1 runtimes supporting WebAssembly exception handling (`try_table`/`throw`, e.g., Node.js 26 `node:wasi`).

[Development & testing](CONTRIBUTING.md) · [Compiler contract](AGENTS.md) · [Third-party notices](THIRD-PARTY-NOTICES.md)
