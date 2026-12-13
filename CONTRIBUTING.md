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
- `--json <path>` — write a structured report with per-category counts and sample failures

Never branch on Test262 file paths, source comments, or assertion strings to manufacture conformance, and never count unsupported dynamic `eval` tests as passing.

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
| `src/rt_obj.goose` | Strings, objects, prototypes, arrays, iterators, closures, calls, classes, BigInt |
| `src/rt_extra.goose` | `JSON.stringify`/`parse`, `RegExp`, `Promise` + microtask queue |
| `src/rt_builtins.goose` | Realm initialization (`rt_init_realm`) and builtin method dispatch |
| `src/codegen.goose` | IR → Wasm function emission, minimal WASI fast path, `_start` entry point |
| `src/main.goose` | `scriptw-compiler` CLI entrypoint (`build`, `check`, `dump-ir`, `version`) |
