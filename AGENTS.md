# AGENTS.md

## Product and compiler contract

- Scriptw is a greenfield Goose JavaScript-to-WebAssembly AOT compiler rewrite until 1.0, built with [`goosew`](https://github.com/mewhhaha/goose-to-wasm) and [`wtime-aot`](https://github.com/mewhhaha/wtime) for sub-second compiler builds and standalone native WASI execution. Breaking changes are welcome when they improve compiler architecture or ECMAScript correctness; do not preserve legacy APIs, layouts or behavior merely for compatibility.
- WebAssembly is the sole product compilation target. C/native JavaScript output and a REPL are outside scope.
- Compile JavaScript through lexing, parsing, early errors, lexical/closure scope resolution, Spec/Lowering IR, IR optimization, and real WebAssembly binary emission (`src/*.goose`). Never ship an interpreter or VM compiled to Wasm, or emit an evaluator blob instead of the compiled program.
- Compile known source strings ahead of time through the standard compiler pipeline. Guard each prepared call against replaced builtins and preserve the JavaScript scope and error timing. Runtime-generated source remains explicitly unsupported in standalone Wasm. Report it clearly (`EvalError` / `UnsupportedError`) and never silently skip or count unsupported executions as passing.

## Runtime and correctness

- Standalone modules target WebAssembly 3.0 Core + linear memory + exception handling (`try_table`/`throw`) + bulk memory + WASI Preview 1 (`wasi_snapshot_preview1`), compiled to standalone native executables via `wtime-aot` (`--backend x64` / `--backend aarch64`) and verified for portability against Node.js `node:wasi`.
- Embedded modules use the same compiled functions and heap with the [Scriptw host interface](docs/embedding.md). Verify with `python3 tests/test_embedding.py` on native and portable hosts.
- Maintain one backend and one NaN-boxed linear-memory object/runtime ABI (`src/rt_layout.goose`). Do not add parallel heaps, compatibility backends, or fallback interpreters.
- Target literal 100% ECMAScript and pinned Test262 conformance. Correctness comes before speed. Every failure needs a real root cause; permanent skip lists, silent expected failures, and Test262 path/message special-casing are unacceptable.
- Keep differential fixture results (`tests/run_tests.py`), pinned Test262 subsets (`scripts/run_test262.py`), and full pinned Test262 runs strictly distinct. A green differential suite is not 100% ECMAScript or full Test262 conformance.

## Enforce invariants in code

- Keep compiler phases strongly separated (`model` → `ast` → `lexer` → `parser` → `early_errors` → `resolve` → `ir` → `lower` → `opt` → `wasm_enc` / `rt_*` → `codegen` → `main`).
- Validate early errors once in `early_errors.goose` before scope resolution and IR lowering.
- Keep Goose source clean under `goosew --check` with zero warnings and deterministic struct field initialization order.
- Avoid speculative abstractions; prefer flat arenas, explicit opcode tables, and direct helpers.

## Development and verification

- Build and check with `./build.sh`:
  - `./build.sh --check` typechecks `src/main.goose` via `goosew --check`.
  - `./build.sh --dev` builds a fast dev compiler (`goosew -O0` + `wtime-aot --baseline`, ~100–270 ms).
  - `./build.sh` builds the release compiler (`build/scriptw-compiler`) and links `build/bin/scriptw`.
- Run verification after changes:
  - `python3 tests/run_tests.py` (differential oracle vs Node.js across both `wtime-aot` native execution and `node:wasi` portable Wasm, plus early-error, unsupported-eval, and minimal-Wasm checks).
  - `python3 scripts/run_test262.py --paths ...` against the pinned corpus in `test262/vendor/test262/`.
- [CONTRIBUTING.md](CONTRIBUTING.md) owns checkout, toolchain resolution, build, and test commands.

## README and published status

- Keep `README.md` short: project intent, getting started, measured build/runtime benchmarks, honest test/Test262 status, and limits.
- Never hand-invent or conflate Test262 numbers. Always record the exact command, subset/scope, runner, date, pass count, failure count, and explicitly reported unsupported count.

## Workspace and retirement boundary

- Compiler source: `src/*.goose`; build script: `build.sh`; CLI driver: `scripts/scriptw`; differential test suite: `tests/run_tests.py`; Test262 runner: `scripts/run_test262.py`; pinned Test262 corpus: `test262/vendor/test262/`.
- Keep packages, commands, configuration, caches, and host interfaces under the canonical Scriptw identity.
- Retired implementations live only in Git history and must not be restored in the working tree:
  - Retired Rust implementation: commit `f5d970a78`, original rewrite base `999ae6f23` (`v0.1.0-preview.15` at `a52c0865a`).
  - Retired JavaScript implementation: commit `2107dfe9ad58c730e3d19b0cc1c73ed4390602f8`.
- Do not restore Cargo crates, a Rust build dependency, or a JavaScript compiler/runtime in the working tree. JavaScript may remain only as pinned Test262 content, embedded harness data, or test fixtures.
