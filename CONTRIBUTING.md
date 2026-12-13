# Contributing to Scriptw

Read [AGENTS.md](AGENTS.md) for the compiler contract, runtime assumptions, and workspace boundaries.

## Prerequisites & toolchain

Scriptw is written in Goose (`src/*.goose`) and requires no Rust, Cargo, Clang, or LLVM toolchain to build.

`./build.sh` resolves two prebuilt tools automatically:

1. **`goosew`** (`v2026.6-2`, Goose-to-Wasm compiler + stdlib): checks `$GOOSEW_BIN`, a sibling `../goose-to-wasm/build/bin/goosew` checkout, `PATH`, or downloads the SHA-256-verified release archive into `build/toolchain/`.
2. **`wtime-aot`** (`v0.14.0`, Wasm-to-native AOT compiler): checks `$WTIME_AOT_BIN`, a sibling `../wtime/tools/wtime-aot/target/release/wtime-aot` checkout, `PATH`, or downloads the SHA-256-verified release binary into `build/toolchain/`.

Python 3 is used for the CLI driver (`scripts/scriptw`), differential suite (`tests/run_tests.py`), and Test262 runner (`scripts/run_test262.py`). Node.js (v24+/v26+) is used as the differential oracle and portable `node:wasi` check.

## Build & check

```sh
./build.sh --check   # fast Goose typecheck only (goosew --check)
./build.sh --dev     # dev compiler build (goosew -O0 + wtime-aot --baseline)
./build.sh           # release compiler build (goosew + wtime-aot)
```

Build outputs land in `build/` (gitignored):

- `build/scriptw-compiler.wasm` — compiled Goose compiler module
- `build/scriptw-compiler` — native AOT compiler executable
- `build/bin/scriptw` — CLI wrapper symlink to `scripts/scriptw`
- `build/toolchain.env` — resolved toolchain paths & backend

## Testing

### 1. Differential & conformance test suite

Runs every test through Node.js (oracle), `scriptw run` (`wtime-aot` native execution), and `scriptw run --runner node` (`node:wasi` portable Wasm), plus early-error rejection, explicit unsupported dynamic `eval` checks, and minimal `.wasm` binary size checks:

```sh
python3 tests/run_tests.py
```

### 2. Pinned Test262 conformance runner

Run targeted directories or the default core subset against the pinned Test262 corpus in `test262/vendor/test262/`:

```sh
python3 scripts/run_test262.py --paths built-ins/Math/abs,built-ins/Array/isArray --jobs 4
./build/bin/scriptw test262 --paths language/literals/boolean --jobs 4
```

Options:

- `--paths <p1,p2,...>` — comma-separated paths relative to `test262/vendor/test262/test/`
- `--runner wtime-aot|node` — native `wtime-aot` (default) or portable `node:wasi`
- `--both-modes` — run both sloppy and strict modes for dual-mode tests
- `--limit N` — bound the number of files for quick checks
- `--json <path>` — write a structured report with per-category counts, failures and unsupported cases

The runner supplies a test-only host for realm creation and buffer detachment. Normal builds omit it. Any failure or unsupported case results in a nonzero exit.

Never branch on Test262 file paths, source comments, or assertion strings to manufacture conformance, and never count unsupported dynamic `eval` tests as passing.

## Measured conformance

All runs below used the release Goose compiler on Linux x86-64 on 2026-12-13 with the pinned Test262 revision `6a4268a9354a545d41c3b62efebc478ed8c521f4`. The native runner used `wtime-aot --backend x64 --baseline`. A dual-mode file contributes two executions with `--both-modes`. The selections overlap and their totals cannot be added.

### Full run at `f854dd815`

The frozen compiler ran 53,616 files in 2,463 seconds. Of 102,994 executions, **51,171 passed, 48,182 failed and 3,641 explicitly reported unsupported dynamic evaluation**. That is 9,355 more passes than at `5948b5da9`. The failures include 81 runtime timeouts, eight Wasm validation failures and 1,412 missing early errors. Temporal accounts for 13,268 failures across `built-ins` and `intl402`.

```sh
ulimit -c 0
export TMPDIR="$PWD/tmp"
python3 scripts/run_test262.py --paths . --both-modes --jobs 8 --timeout 3 --json results.json >report 2>progress
```

### Targeted runs after `f854dd815`

These results cover later commits. The eight validation failures all came from `yield` in computed class field names. The replay used the full report saved as `build/test262-f854dd815.json`. The `Reflect.set` tests follow the pinned receiver rules, including a case where Node.js v24.19.0 coerces a value that the pinned tests require leaving untouched.

| Revision | Selection | Files | Executions | Passed | Failed | Unsupported |
| --- | --- | ---: | ---: | ---: | ---: | ---: |
| `aedf1ade2` | Synchronous generators and yield | 703 | 1,347 | 1,301 | 0 | 46 |
| `19d77bd12` | Async generators | 995 | 1,944 | 1,909 | 0 | 35 |
| `19d77bd12` | Async functions and await | 207 | 374 | 359 | 0 | 15 |
| `85c3b467d` | for…of | 751 | 1,442 | 1,412 | 7 | 23 |
| `2ac082fb5` | for await…of | 1,234 | 2,431 | 2,431 | 0 | 0 |
| `cc353f62f` | Arguments and with | 444 | 642 | 618 | 2 | 22 |
| `2bfff781c` | Map, Set, WeakMap and WeakSet | 813 | 1,620 | 1,608 | 0 | 12 |
| `8a684e619` | Object and Reflect defineProperty | 1,143 | 2,274 | 2,214 | 54 | 6 |
| `ad06dc645` | Class element syntax | 502 | 1,004 | 1,004 | 0 | 0 |
| `ad06dc645` | All AOT errors at f854dd815 | 4 | 8 | 8 | 0 | 0 |
| `a2bfc025f` | WeakRef, BigInt views and typed array internals | 406 | 786 | 770 | 2 | 14 |
| `a2bfc025f` | Typed array slice and subarray | 159 | 318 | 304 | 0 | 14 |
| `cc353f62f` | TypedArray | 1,453 | 2,890 | 886 | 1,806 | 198 |
| `e616987bb` | TypedArray | 1,453 | 2,890 | 2,282 | 410 | 198 |

Commands in table order, run from the corresponding checkout with a writable temporary directory and a release compiler. Each report path is relative to that checkout.

```sh
python3 scripts/run_test262.py --paths built-ins/GeneratorPrototype,built-ins/GeneratorFunction,language/expressions/generators,language/expressions/yield,language/statements/generators --both-modes --jobs 6 --json ../gen13.json
python3 scripts/run_test262.py --paths built-ins/AsyncGeneratorPrototype,built-ins/AsyncGeneratorFunction,language/statements/async-generator,language/expressions/async-generator --both-modes --jobs 4 --json ../ag14.json
python3 scripts/run_test262.py --paths built-ins/AsyncFunction,language/statements/async-function,language/expressions/async-function,language/expressions/await --both-modes --jobs 3 --json ../af14.json
python3 scripts/run_test262.py --paths language/statements/for-of --both-modes --jobs 3 --json ../fo7.json
python3 scripts/run_test262.py --paths language/statements/for-await-of --both-modes --jobs 3 --json ../fa16.json
python3 scripts/run_test262.py --paths language/arguments-object,language/statements/with --both-modes --jobs 3 --json ../arg18.json
python3 scripts/run_test262.py --paths built-ins/WeakMap,built-ins/WeakSet,built-ins/Map,built-ins/Set --both-modes --jobs 4 --json ../weak17.json
python3 scripts/run_test262.py --paths built-ins/Object/defineProperty,built-ins/Reflect/defineProperty --both-modes --jobs 3 --json ../defs15.json
python3 scripts/run_test262.py --paths language/expressions/class/elements/syntax,language/statements/class/elements/syntax --both-modes --jobs 4 --json build/cl19.json
cases=$(python3 -c 'import json;print(",".join(sorted(set(x["test"].split(" [")[0] for x in json.load(open("build/test262-f854dd815.json"))["failures"] if x["category"]=="aot_error"))))'); python3 scripts/run_test262.py --paths "$cases" --both-modes --jobs 3 --json build/bad19.json
python3 scripts/run_test262.py --paths built-ins/WeakRef,built-ins/TypedArrayConstructors/BigInt64Array,built-ins/TypedArrayConstructors/BigUint64Array,built-ins/TypedArrayConstructors/ctors-bigint,built-ins/TypedArrayConstructors/internals --both-modes --jobs 3 --json ../ta21.json
python3 scripts/run_test262.py --paths built-ins/TypedArray/prototype/subarray,built-ins/TypedArray/prototype/slice --both-modes --jobs 3 --json ../sub21.json
python3 scripts/run_test262.py --paths built-ins/TypedArray --both-modes --jobs 5 --json ../tp18.json
python3 scripts/run_test262.py --paths built-ins/TypedArray --both-modes --jobs 5 --json ../tp23.json
```

### Full baseline at `5948b5da9`

The frozen build ran all 53,616 files in 1,789 seconds. Of 102,994 executions, 41,816 passed, 57,874 failed and 3,304 reported unsupported dynamic evaluation. The failures include 226 timeouts, 152 AOT validation errors, 3,065 missing early errors and 4,159 incomplete async tests. Temporal accounts for 13,268 failures across `built-ins` and `intl402`. Module loading, test host coverage and runtime behavior all affect these results.

```sh
ulimit -c 0
python3 scripts/run_test262.py --paths . --both-modes --jobs 8 --timeout 3 --json results.json >report 2>progress
```

### Targeted runs after the baseline

| Revision | Selection | Files | Executions | Passed | Failed | Unsupported |
| --- | --- | ---: | ---: | ---: | ---: | ---: |
| `c81c2b133` | Object, Proxy, Reflect and Array.isArray | 724 | 724 | 679 | 32 | 13 |
| `c81c2b133` | Symbol, Reflect and Proxy.ownKeys | 278 | 552 | 550 | 0 | 2 |
| `c81c2b133` | DataView | 561 | 1,122 | 1,118 | 0 | 4 |
| `bac0b84b8` | Class element syntax | 502 | 1,004 | 196 | 808 | 0 |
| `c81c2b133` | Class element syntax | 502 | 1,004 | 1,004 | 0 | 0 |
| `c81c2b133` | JSON, BigInt and BigInt expression files | 384 | 768 | 768 | 0 | 0 |
| `c81c2b133` | Core language and builtins | 974 | 974 | 875 | 30 | 69 |
| `036be4517` | ArrayBuffer and SharedArrayBuffer | 325 | 650 | 504 | 142 | 4 |
| `c81c2b133` | ArrayBuffer and SharedArrayBuffer | 325 | 650 | 646 | 0 | 4 |
| `c81c2b133` | Array iterators and String trim methods | 238 | 468 | 450 | 0 | 18 |
| `98a43a290` | `for…of` statements | 751 | 1,442 | 949 | 470 | 23 |
| `4b2e656bc` | `for…of` statements | 751 | 1,442 | 1,005 | 414 | 23 |
| `c81c2b133` | `for…of` statements | 751 | 1,442 | 1,171 | 248 | 23 |
| `9528b5f8c` | `for…of` statements | 751 | 1,442 | 1,189 | 230 | 23 |

The `for…of` selection had 10 timeouts at `98a43a290`. Lazy destructuring and iterator cleanup eliminated all ten at `4b2e656bc`. Further changes checked loop syntax, inferred function names, enforced binding initialization and evaluated assignment references before stepping iterators.

Run the following commands separately from the repository root at the indicated revision after `./build.sh`.

```sh
python3 scripts/run_test262.py --paths built-ins/Array/isArray,built-ins/Object/isFrozen,built-ins/Object/isSealed,built-ins/Object/isExtensible,built-ins/Object/seal,built-ins/Object/freeze,built-ins/Object/preventExtensions,built-ins/Object/getOwnPropertyNames,built-ins/Object/getOwnPropertySymbols,built-ins/Object/getOwnPropertyDescriptors,built-ins/Proxy/get,built-ins/Proxy/set,built-ins/Proxy/has,built-ins/Proxy/deleteProperty,built-ins/Proxy/apply,built-ins/Proxy/construct,built-ins/Proxy/revocable,built-ins/Reflect --jobs 6 --show-failures 200

python3 scripts/run_test262.py --paths built-ins/Symbol,built-ins/Reflect,built-ins/Proxy/ownKeys --both-modes --jobs 3

python3 scripts/run_test262.py --paths built-ins/DataView --both-modes --jobs 4

python3 scripts/run_test262.py --paths language/expressions/class/elements/syntax,language/statements/class/elements/syntax --both-modes --jobs 4

python3 scripts/run_test262.py --paths "built-ins/JSON,built-ins/BigInt,$(cd test262/vendor/test262/test && find language/expressions -name 'bigint*.js' | sort | paste -sd,)" --both-modes --jobs 4

python3 scripts/run_test262.py --paths language/literals/boolean,language/literals/null,language/types/undefined,language/types/null,language/types/boolean,language/expressions/addition,language/expressions/subtraction,language/expressions/multiplication,language/expressions/division,language/expressions/logical-not,language/expressions/conditional,language/statements/if,language/statements/while,language/statements/do-while,language/statements/switch,language/statements/try,built-ins/Math/abs,built-ins/Math/floor,built-ins/Math/ceil,built-ins/Math/max,built-ins/Math/min,built-ins/Math/sqrt,built-ins/Math/pow,built-ins/JSON,built-ins/Array/isArray --jobs 6

python3 scripts/run_test262.py --paths built-ins/ArrayBuffer,built-ins/SharedArrayBuffer --both-modes --jobs 4

python3 scripts/run_test262.py --paths built-ins/Array/prototype/entries,built-ins/Array/prototype/keys,built-ins/Array/prototype/values,built-ins/ArrayIteratorPrototype,built-ins/String/prototype/trim,built-ins/String/prototype/trimStart,built-ins/String/prototype/trimEnd --both-modes --jobs 4

python3 scripts/run_test262.py --paths language/statements/for-of --both-modes --jobs 3 --json for-of.json
```

The 79 files with AOT validation errors at `5948b5da9` were also replayed at `bac0b84b8`. All 152 executions compiled to valid Wasm. Of these, 116 passed, 36 failed at runtime and none reported unsupported evaluation. Reproduce this diagnostic selection with the full baseline's JSON file.

```sh
cases=$(python3 - <<'PY'
import json
with open("results.json") as report:
    failures = json.load(report)["failures"]
print(",".join(sorted({case["test"].split(" [")[0] for case in failures if case["category"] == "aot_error"})))
PY
)
python3 scripts/run_test262.py --paths "$cases" --both-modes --jobs 3 --json replay.json
```

## Compiler layout (`src/`)

| File | Responsibility |
| --- | --- |
| `src/model.goose` | String atom interner, diagnostics, line/column mapping, compile options |
| `src/ast.goose` | Flat-arena AST node definitions and scratch stacks |
| `src/lexer.goose` | ECMAScript tokenizer (Unicode escapes, regex rescan, templates, BigInt, ASI) |
| `src/parser.goose` | Recursive-descent + precedence-climbing script/module parser |
| `src/early_errors.goose` | Static early error and strict-mode validation |
| `src/resolve.goose` | Lexical scope analysis, hoisting, TDZ flags, flat-upvalue closure capture |
| `src/ir.goose` | Structured Spec/Lowering IR opcodes, capability bitmask, IR pretty-printer |
| `src/lower.goose` | AST → IR lowering (destructuring, classes, `try`/`catch`/`finally`, async/await) |
| `src/opt.goose` | Constant folding, direct WASI print fast path, capability analysis |
| `src/wasm_enc.goose` | WebAssembly 3.0 binary encoder (`try_table`, `call_indirect`, bulk memory) |
| `src/rt_layout.goose` | NaN-boxed `JSVal` tags, linear-memory object/array/TypedArray ABI, `RtPlan` |
| `src/rt_core.goose` | Bump allocator, WASI I/O, `ToPrimitive`/`ToNumber`/`ToString`, IEEE-754 math, operators |
| `src/rt_obj.goose` | Strings, objects, prototypes, arrays, iterators, closures, calls, classes |
| `src/rt_bigint.goose` | Variable-width BigInt arithmetic, binary64 conversion and decimal formatting |
| `src/rt_buffer.goose` | ArrayBuffer, single-instance SharedArrayBuffer and DataView operations |
| `src/generator.goose` | Suspension points, resume blocks and operand stack preservation |
| `src/rt_collection.goose` | Collection storage, iterators, grouping and Set operations |
| `src/rt_typed.goose` | Typed array view creation, element algorithms and species checks |
| `src/rt_extra.goose` | `JSON.stringify`/`parse`, `RegExp`, `Promise` + microtask queue |
| `src/rt_builtins.goose` | Realm initialization (`rt_init_realm`) and builtin method dispatch |
| `src/codegen.goose` | IR → Wasm function emission, minimal WASI fast path, `_start` entry point |
| `src/main.goose` | `scriptw-compiler` CLI entrypoint (`build`, `check`, `dump-ir`, `version`) |
