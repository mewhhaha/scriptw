# Contributing to Scriptw

Read [AGENTS.md](AGENTS.md) for the compiler contract, runtime assumptions, and workspace boundaries.

## Prerequisites & toolchain

Scriptw is written in Goose (`src/*.goose`) and requires no Rust, Cargo, Clang, or LLVM toolchain to build.

`./build.sh` resolves two prebuilt tools automatically:

1. **`goosew`** (`v2026.6-37`, Goose-to-Wasm compiler + stdlib): checks `$GOOSEW_BIN`, a sibling `../goose-to-wasm/build/bin/goosew` checkout, `PATH`, or downloads the SHA-256-verified release archive into `build/toolchain/`.
2. **`wtime-aot`** (`v0.18.63`, Wasm-to-native AOT compiler): checks `$WTIME_AOT_BIN`, a sibling `../wtime/build/wtime-aot` checkout, `PATH`, or downloads the SHA-256-verified release binary into `build/toolchain/`.

The CLI (`scripts/scriptw`) uses Bash and GNU coreutils on Linux. On Linux with procfs and a host C compiler, `./build.sh` also builds an optional launcher for file-based WASI builds and precompilation. It passes the source directory to the Goose compiler and stages cross-directory and native builds in an anonymous memory file. Other commands use the shell script. Set `SCRIPTW_NO_NATIVE_LAUNCHER=1` when building to use the shell for all commands. `CC` can select an alternative C compiler. Python 3 handles build timing, JSON host registries (`scripts/host_registry.py`), the differential suite (`tests/run_tests.py`) and Test262 (`scripts/run_test262.py`). Node.js (v24+/v26+) is used as the differential oracle and portable `node:wasi` check.

## Build & check

```sh
./build.sh --check   # fast Goose typecheck only (goosew --check)
./build.sh --dev     # dev compiler build (goosew -O0 + wtime-aot --baseline)
./build.sh           # release compiler build (goosew + wtime-aot)
```

Build outputs land in `build/` (gitignored):

- `build/scriptw-compiler.wasm` — compiled Goose compiler module
- `build/scriptw-compiler` — native AOT compiler executable
- `build/bin/scriptw` — optional Linux launcher or symlink to `scripts/scriptw`
- `build/toolchain.env` — resolved toolchain paths & backend

## Reusing native builds

`scriptw run` uses wtime-aot's cache in `build/run-cache`. Changing wtime versions selects a separate executable even when Scriptw emits identical Wasm.

Pass `--cache DIR` to `precompile` to share wtime-aot work across builds. Both launchers use the same path for this option. Omit it for an ordinary one-off build.

```sh
build/bin/scriptw precompile --cache build/native-cache -o build/app app.js
WTIME_AOT_TIMINGS=1 build/bin/scriptw precompile --cache build/native-cache -o build/other other.js
```

Use a dedicated private directory on local storage. Scriptw still compiles the JavaScript to Wasm on each invocation. The backend verifies cached native artifacts and keys them by Wasm, code generator, CPU target, output kind and code generation options. With optimized x64 builds, the timing log reports `fns` and `reused` for newly linked modules. A `warm` line indicates a complete artifact hit. The baseline backend can reuse complete outputs. The published executable or shared library is an independent copy. This directory is separate from the run cache and any embedding host cache.

There is no overall disk quota. Budget for an executable per distinct build plus the backend's function cache. Check disk use with `du -sh build/native-cache`. Remove that dedicated directory between builds to reclaim its space. The next cached invocation repopulates it.

On December 16, 2026 we ran `taskset -c 3 python3 tests/bench_precompile.py` on Linux x64. Medians cover five rounds starting with empty caches, rotating sources and alternating paths. Each measurement starts at CLI launch and ends after the output is published. All 190 cached executables matched their direct counterparts byte for byte and all 38 programs matched Node stdout.

| Distinct sources | First direct / cached ms | Total direct / cached ms | Same input cached ms | Cache bytes |
| --- | ---: | ---: | ---: | ---: |
| 18 JSON | 118.10 / 116.74 | 1,996.46 / 1,122.80 | 35.48 | 7,093,256 |
| 20 string | 116.21 / 115.53 | 2,290.60 / 1,717.27 | 38.55 | 9,995,377 |

The first build showed little difference on this host. A separate edit to the numeric pair example reused 247 of 248 functions. A shared cache saves the most time when multiple inputs contain compatible runtime code.

## Testing

### 1. Differential & conformance test suite

Use Node 24 for the differential suite. Node 26 changed the legacy `Function.caller` descriptor used by the `sloppy_caller_and_arguments_lifetime` reference. Differential programs run through Node.js as an oracle, native `wtime-aot` and portable `node:wasi`. The suite also checks early errors, explicit unsupported dynamic `eval` reports, minimal Wasm size and CLI behavior. The signed Temporal rounding checks use fixed expected results on both Wasm runtimes because Node.js 24 does not expose Temporal by default.

```sh
python3 tests/run_tests.py
python3 tests/test_cli.py
python3 tests/test_embedding.py
python3 tests/test_utf8.py
python3 tests/test_linker.py
```

For a quick edit and test loop, list fixture names and pass one or more exact names to the same runner. A selected differential fixture still checks Node, native and portable output. Unknown names fail before any execution.

```sh
python3 tests/run_tests.py --list | grep json
python3 tests/run_tests.py json_parse_trailing_tokens reviver_descriptors_and_utf16_spacing
python3 tests/run_tests.py --jobs 1  # full suite, serial execution
```

By default up to two checks run concurrently and results print in declaration order. On a busy machine, use `--jobs 1` to avoid competing for CPU during timed checks. Run `python3 tests/run_tests.py` without fixture names for the full gate. The pinned Test262 runner below is separate.

The [embedding tests](tests/test_embedding.py) use native shared libraries and a separate Node.js host that drives the Wasm exports directly. The [linker tests](tests/test_linker.py) also require Linux x86-64 for native shared memory. See the [host interface](docs/embedding.md).

On 2026-12-14, the Linux x64 `wtime-aot --baseline` run below passed all 1,588 applicable executions of 1,092 files at pin `6a4268a93` with zero failures and zero unsupported cases. This tests the standalone runtime. Parallel native sharing is exercised separately by the linker tests.

```sh
python3 scripts/run_test262.py --paths built-ins/Atomics,built-ins/SharedArrayBuffer,language/module-code --both-modes --jobs 6 --timeout 15 --json build/host-t262.json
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

The runner supplies a test-only host for realm creation, buffer detachment and cooperative agents. The compiler links literal worker scripts and templates with numeric expression parameters. Direct broadcast callbacks suspend on loop iterations and direct Atomics.wait calls. Agents have separate globals and job queues, with shared storage for broadcast buffers. Normal builds omit it. Any failure or unsupported case results in a nonzero exit.

`src/early_errors.goose` records possible call sites and their lexical context during validation. `src/source_text.goose` reads syntax without executing expressions. `src/prepare.goose` compiles the candidate strings into functions in the same AST as their callers before scope resolution. When a program can create realms, host scripts and indirect code use the realm’s global lexical environment. The compiler retains local slots and cells for ordinary single-realm entry scripts.

Known source runs through the normal parser, early-error checks, resolver, IR and Wasm emitter. A prepared call checks the realm's intrinsic before using a compiled body. Empty completions and thrown syntax errors remain observable at the call site. Direct eval captures caller bindings. Indirect eval and Function use the global scope. Sloppy eval can add deletable declarations. An unsupported runtime string raises EvalError and the Test262 host reports it even when caught.

Async and generator constructors parse formal parameters separately from function bodies. The compiler checks the identity of both the method and receiver for calls through Function.prototype.call. Prepared ShadowRealm evaluation restores the caller's realm before wrapping results and translating exceptions. Host script bindings persist within a realm. A later script can shadow a configurable global property with a lexical binding.

For non-simple parameter lists the pinned direct eval cases require a SyntaxError if a var declaration conflicts with the implicit arguments binding in a default initializer. Node.js v24.19.0 and v26.13.1 allowed the declaration in a local probe. Scriptw follows the pinned cases.

The runner compiles the harness as a separate script. Its declarations are available to the test without changing the directive prologue or strictness of the test script. For spread calls, the first value after actual iteration controls source selection. The pinned call tests require direct eval for a bare intrinsic `eval(...iter)`. Node.js v24.19.0 used the global environment for that form in a local probe.

The compiler can prepare alternatives from literal assignments, default parameters, captured arguments, regular expression sources, raw templates, fixed string replacements, array iteration and destructuring. Combinations from literal for-of lists are bounded at three names and 256 rows. Joined arguments can share up to four independent choices and 2,048 combinations. Beyond 256 combinations the compiler requires the total predicted text to fit in 1 MiB. It can trace rest arguments from literal rows through slices and joins, and predict string appends in source order. These limits bound speculative compilation. Array iteration, argument coercion and getters still execute normally. Unmatched text remains unsupported. A default constructor derived from a function constructor checks the actual superclass, argument count and string values before creating the compiled closure with the original new target.

The compiler checks both methods for nested `call` and `apply` invocations. It can trace up to 16 chained bound functions. Arguments are converted in the order received by the constructor, with bound parameters first. A failed match never repeats a user conversion.

A call through `bind` can combine parameter names fixed at binding time with a body supplied at invocation. The compiler checks the stored target, argument count and string values before using a prepared function. For `apply`, `Reflect.apply` and `Reflect.construct`, it snapshots the argument list once after verifying the adapter and target. Indexed getters run before constructor argument conversion. Replaced builtins still receive the original arguments.

For a literal constructor body, a parameter object can supply names made from a constant prefix and a literal-initialized counter. The compiler predicts just the finite parameter list at that call. It first considers argument expressions that concatenate strings, then objects converted inside the constructor. The runtime still performs the real conversions once, in order, and checks the resulting strings before invoking the compiled body. A changed counter or method producing an unmatched name raises `EvalError`.

Counted loops with a literal start, a constant upper bound and a unit increment can supply a series of up to 4,096 appends. A single pushed value can also flow through a for-of loop into a helper template. The compiler traces parameter choices together, including Boolean options that guard a local counter. Every branch, update and call still executes in the guest.

For a finite set of character codes in a comment or standalone unflagged RegExp literal, the compiler can check up to 65,536 values at a site. It tokenizes the candidate strings and validates the patterns ahead of time. The emitted code checks the full prefix, suffix, UTF-16 length and membership in the prevalidated set. An empty program yields undefined. A matched RegExp literal creates a fresh object. Exceptional variants, such as a line terminator that ends a comment, go through ordinary compilation. The compiler allows at most 262,144 code-unit predictions across a program.

A joined text prediction normally has a 1 MiB limit. Repetitions and self-appends too large for this limit draw from a shared 32 MiB expansion budget. The compiler reserves up to 65,535 virtual Wasm pages so the Goose regions can hold large source atoms. Physical memory grows on demand. This setting applies only to the compiler. Speculative preparation never calls user code. The run still evaluates the expressions, so a replacement method or a changed record can produce a different value. Only a value with a compiled match for that call and grammar can run. Unsupported text raises `EvalError` even if it would otherwise be valid JavaScript.

Bound eval and array methods can call the intrinsic indirectly without a JavaScript call site. A realm-local table maps prepared callback text to closures over the global environment. Direct eval never uses this table. Spreads into function constructors are checked against the actual iterator output. When a loop calls more than one type of function constructor, each grammar gets a separate compiled result or deferred syntax error.

In sloppy code, resolving a `var` declaration inside `with` precedes the initializer. In object binding patterns, resolving an identifier target precedes the property read. This follows the pinned binding order even where Node.js v24.19.0 selected a different object after an initializer deleted a property. A legacy function’s stack-dependent `caller` and `arguments` properties are configurable until fixed by a descriptor or integrity operation. Once non-configurable and non-writable, they retain a stable value. Node.js v24.19.0 exposed changing values through such data descriptors in a local probe.

The [current FunctionDeclarationInstantiation algorithm](https://tc39.es/ecma262/multipage/ordinary-and-exotic-objects-behaviours.html#sec-functiondeclarationinstantiation) tests the formal parameter names when deciding whether to copy a sloppy block function to the enclosing variable environment. A formal parameter named `arguments` prevents that copy. The implicit binding does not. The pinned [2017 test](test262/vendor/test262/test/annexB/language/function-code/block-decl-func-skip-arguments.js) expects the older behavior, in conflict with the staging cases for [block functions](test262/vendor/test262/test/staging/sm/lexical-environment/block-scoped-functions-annex-b-arguments.js) and [direct eval](test262/vendor/test262/test/staging/sm/regress/regress-602621.js). Scriptw keeps all three enabled. See [Test262 issue 5113](https://github.com/tc39/test262/issues/5113).

The pinned [native function matcher](test262/vendor/test262/harness/nativeFunctionMatcher.js) accepts bracketed computed names. Scriptw includes well-known symbol keys in native function source and omits invalid identifier spellings on legacy accessors such as `$&`. Their original `name` properties are preserved.

Never branch on Test262 file paths, source comments, or assertion strings to manufacture conformance, and never count unsupported dynamic `eval` tests as passing.

### 3. Comparing JSON, object and array performance

Build both revisions in release mode using the same toolchain and CLI launcher. Keep the two build directories separate. On Linux, run the following commands from the new checkout.

```sh
python3 tests/bench_json.py --previous /path/to/previous/build/bin/scriptw --rounds 14 --json build/json-times.json
python3 tests/bench_objects.py --previous /path/to/previous/build/bin/scriptw --rounds 20 --json build/object-times.json
```

Add `--cpu N` to pin timed runs to one available logical CPU. Each row reports median child CPU milliseconds for a complete native process, including startup and output. The benchmark alternates the order of the builds, discards two warmups per build and checks every output against Node. Compare columns within a row because iteration counts vary.

The parse and stringify loops use integers, prices, long fractions, arrays of records, nested data, wide objects and escaped strings. The last two rows run the archived JSON API and nested-result handlers for 400 batches each, including validation, business logic and response construction. These CPU workloads exclude network I/O. Use `tests/bench_standalone.py` with the same `--previous` argument to compare compile times and artifact sizes.

The object benchmark starts with the same two API handlers. It then measures computed reads, enumeration, integrity changes, descriptors, array iteration, closures and adding a property to literals of different sizes. Compare several widths because table growth costs depend on the initial capacity.

The [cross-workload profiler](docs/benchmarks/2026-12-17/preview5.md) ranks shared Wasm helpers across six native edge handlers and two React Worker routes. It also reports builtin dispatch, property fallbacks by receiver and allocation counts.

### 4. Inspecting generated Wasm

Use the [effect audit](docs/benchmarks/2026-12-17/numeric.md#independent-artifact-audit) to inspect guarded loop ranges and call paths to allocation, collection and host calls. The [optional runtime linker](docs/benchmarks/2026-12-17/runtime-library.md) measures the size and build-time tradeoff of removing unreachable helpers. Both tools require WABT.

## Measured conformance

### Goose preview 1

On 2026-12-16, the Goose compiler at `142e3df0e` passed **103,864 of 103,864 executions** across 54,056 files with zero failures, zero unsupported executions and zero timeouts. The Linux x64 `wtime-aot --baseline` runner used both applicable modes at [Test262 commit `61dc4de40`](https://github.com/tc39/test262/tree/61dc4de40b466df629a796773055b825e7a9e8fe). The [full run](test262/reports/142e3df0e.json) took 2,694.35 seconds. The vendored tree is `c97dc5329887e2afc68c590f1731c34d520c1432`. It includes the [upstream Annex B correction](https://github.com/tc39/test262/pull/5112) and new coverage, so its totals differ from the historical runs below.

To reproduce the run on Linux x64, use an executable temporary directory and the release compiler. The recorded run used a local wrapper around this runner to pin one CPU per worker and log each result. It started with an empty result log.

```sh
./build.sh
python3 scripts/run_test262.py --paths . --both-modes --jobs 14 --timeout 60 --json results.json
```

### Earlier Test262 pin

Dates are local to Europe/Warsaw. Unless a later date is indicated, runs completed on 2026-12-13. Unless otherwise noted, the runs below used the release Goose compiler on Linux x86-64 with the previous Test262 tree `6a4268a9354a545d41c3b62efebc478ed8c521f4`. The native runner used `wtime-aot --backend x64 --baseline`. A dual-mode file contributes two executions with `--both-modes`. The selections overlap and their totals cannot be added.

Set `TMPDIR` to an existing writable temporary directory that permits execution before running the commands below. The historical full runs used the compiler revisions shown below.

The [archived Rust implementation at f5d970a78](https://github.com/mewhhaha/scriptw/blob/f5d970a78308067d6fc65f0e919be162d8bf5026/docs/rust-rewrite/test262-current.md) recorded 102,983 passes, five bugs and six crashes on this pin. Its 60-second deadline and [native compilation of dynamic source](https://github.com/mewhhaha/scriptw/blob/f5d970a78308067d6fc65f0e919be162d8bf5026/docs/rust-rewrite/runtime-requirements.md#dynamic-source-eval-and-function-constructors) differ from the standalone runs here. That revision also preserves the Rust size maps and edge benchmarks. Its measurement scripts depend on archived build outputs and compiler metadata.

### Full run at `e1c88ec28`

On 2026-12-14 the [full report](test262/reports/e1c88ec28.json) recorded **102,993 passes in 102,994 executions (99.999%)** across all 53,616 files, with one failure, zero unsupported executions, zero crashes and zero timeouts. Linux x64 `wtime-aot --baseline` ran both applicable modes at pin `6a4268a93` in 3,091.43 seconds. The command exits nonzero because the failure is included.

```sh
ulimit -c 0
mkdir -p "$TMPDIR/test262-e1c88ec28"
export TMPDIR="$TMPDIR/test262-e1c88ec28"
python3 scripts/run_test262.py --paths . --both-modes --jobs 8 --timeout 60 --json results.json >report 2>progress
cp results.json ../test262-e1c88ec28.json
```

All 44 previous failures and unsupported executions now pass. The newly failing [implicit arguments test](test262/vendor/test262/test/annexB/language/function-code/block-decl-func-skip-arguments.js) expects a prior version of the binding rules. It also failed on the archived Rust implementation. The net gain was 43 passes over `edd912f7d` and 10 over the archived Rust report. These counts compare the same pin with different hosts. Runtime-generated code without a compiled match remains unsupported.

### Finite source and binding checks at `e1c88ec28`

On 2026-12-14 I replayed every failure and unsupported case from the previous full report at `edd912f7d`. All 44 executions across 23 files passed on each of Linux x64 `wtime-aot --baseline` and portable `node:wasi` with Node.js v24.19.0. Both reported zero failures and zero unsupported cases. This selection omits the conflicting Annex B case, which had passed on the older compiler. The expanded selection below includes it and passed 445 of 446 executions across 327 files on Linux x64, with one failure and zero unsupported cases.

```sh
python3 scripts/run_test262.py --paths "$(python3 -c 'import json;data=json.load(open("test262/reports/edd912f7d.json")); print(",".join(dict.fromkeys(t.split(" [")[0] for t in data["unsupported_cases"]+[f["test"] for f in data["failures"]])))')" --both-modes --jobs 4 --timeout 60 --json build/tail-report.json --show-failures 10
python3 scripts/run_test262.py --paths "$(python3 -c 'import json;data=json.load(open("test262/reports/edd912f7d.json")); print(",".join(dict.fromkeys(t.split(" [")[0] for t in data["unsupported_cases"]+[f["test"] for f in data["failures"]])))')" --both-modes --runner node --jobs 2 --timeout 60 --json build/portable-report.json --show-failures 10
python3 scripts/run_test262.py --paths annexB/language/function-code,staging/sm/lexical-environment,staging/sm/regress/regress-602621.js,built-ins/Function/prototype/toString,staging/sm/Function --both-modes --jobs 3 --timeout 60 --json build/arguments-report.json
```

[Upstream PR 5112](https://github.com/tc39/test262/pull/5112) proposes changing the 2017 expectation and testing an explicit parameter named `arguments`. I checked its unmerged version at `1f3d994e2` separately on 2026-12-14. The single non-strict execution passed on each host with no failures or unsupported cases. It is excluded from all pinned results.

```sh
gh api -H 'Accept: application/vnd.github.raw+json' 'repos/tc39/test262/contents/test/annexB/language/function-code/block-decl-func-skip-arguments.js?ref=1f3d994e2658c2934a64781ffbb7a9b3782d3310' >build/arguments-proposed.js
PYTHONPATH=scripts python3 - <<'PY'
from pathlib import Path
import run_test262 as t
src = Path("build/arguments-proposed.js").read_text()
meta = t.parse_frontmatter(src)
assert "noStrict" in meta["flags"]
for runner in ("wtime-aot","node"):
    result = t.run_one_case("proposed.js", src, meta, False, runner, t.resolve_wtime_aot(), t.default_backend(), True, 60)
    print(runner, result)
    assert result[0] == "pass"
PY
```

### Full run at `edd912f7d`

On 2026-12-14 Linux x64 `wtime-aot --baseline` ran 53,616 files in both applicable modes in 3,931.56 seconds. The [full report](test262/reports/edd912f7d.json) records **102,950 of 102,994 passing (99.96%)**, four staging failures, 40 explicitly unsupported executions and zero timeouts. The 60-second per-stage deadline matches the duration used in the archived Rust report. The pass count is 33 below Rust's. The two implementations support different sources, so the count difference does not identify a set of 33 individual tests.

```sh
ulimit -c 0
mkdir -p "$TMPDIR/test262-edd912f7d"
export TMPDIR="$TMPDIR/test262-edd912f7d"
python3 scripts/run_test262.py --paths . --both-modes --jobs 8 --timeout 60 --json results.json >report 2>progress
cp results.json ../test262-edd912f7d.json
```

All four failures matched the report at `1d45dc251`, including the diagnostics. Two expect a computed name in a native function's source and two expect a block function to overwrite the implicit arguments binding. See the [earlier comparison](#full-run-at-1d45dc251). Exactly 14 constructor executions moved from unsupported to passing. At that revision the 40 unsupported executions covered eight files generating comments and regular expressions from character codes and twelve files assembling source inside loops, each in both modes. The runner includes unsupported cases in the denominator and exits nonzero.

### Loop collection regression and verification

The [intermediate full run](test262/reports/9614c55c9.json) on 2026-12-14 at `9614c55c9` with Linux x64 `wtime-aot --baseline` took 3,623.91 seconds for the same 53,616 files and 102,994 executions. It recorded 102,940 passes, 14 failures including ten execution timeouts, and 40 explicitly unsupported cases. The original loop checkpoint repeatedly traced large caller heaps in small inner functions. A two-worker replay of those ten executions with a 35-second deadline yielded eight passes, two timeouts and zero unsupported cases. At `edd912f7d`, the five affected files passed all ten executions in 6.33 seconds with two workers at the original 15-second deadline, zero failures and zero unsupported cases. CI runs the same selection.

```sh
ulimit -c 0
mkdir -p "$TMPDIR/test262-9614c55c9"
export TMPDIR="$TMPDIR/test262-9614c55c9"
python3 scripts/run_test262.py --paths . --both-modes --jobs 12 --timeout 15 --json results.json >report 2>progress
cp results.json ../test262-9614c55c9.json

cases=built-ins/Function/prototype/toString/built-in-function-object.js
copy=built-ins/TypedArray/prototype/copyWithin
cases="$cases,$copy/coerced-values-end-detached-prototype.js,$copy/coerced-values-end-detached.js,$copy/coerced-values-start-detached.js"
cases="$cases,staging/sm/TypedArray/element-setting-converts-using-ToNumber.js"
python3 scripts/run_test262.py --paths "$cases" --both-modes --jobs 2 --timeout 35 --json retry.json
# After switching to the corrected release build at edd912f7d
python3 scripts/run_test262.py --paths "$cases" --both-modes --jobs 2 --timeout 15 --json build/retryT.json
```

### Numbered constructor parameters

On 2026-12-14 the seven files below went from 14 explicitly unsupported executions at `80b7cdbeb` (zero passes or failures) to 14 passes at `9614c55c9` (zero failures or unsupported executions). The focused comparison used the dev compiler with the Linux x64 native runner in both modes. The arguments still undergo the actual JavaScript conversions. The differential suite also checks the conversion order and rejection of changed strings.

```sh
cases=built-ins/Function/S15.3.2.1_A2_T4.js,built-ins/Function/S15.3.2.1_A2_T5.js,built-ins/Function/S15.3.2.1_A2_T6.js
cases="$cases,built-ins/Function/prototype/apply/S15.3.4.3_A7_T3.js,built-ins/Function/prototype/apply/S15.3.4.3_A7_T4.js"
cases="$cases,built-ins/Function/prototype/call/S15.3.4.4_A6_T3.js,built-ins/Function/prototype/call/S15.3.4.4_A6_T4.js"
python3 scripts/run_test262.py --paths "$cases" --both-modes --jobs 6 --timeout 15 --json build/ctcases.json
```

### Full run at `1d45dc251`

On 2026-12-14, the full pinned Test262 run at `1d45dc251` passed **102,936 of 102,994 executions (99.94%)**. Four staging executions failed and 54 explicitly reported unsupported runtime-generated source. The [full report](test262/reports/1d45dc251.json) lists every outstanding case. The Linux x64 `wtime-aot --baseline` runner completed 53,616 files in 3,145.05 seconds. Both Unicode mapping executions now pass. All other outcomes match `0783c126f`. The runner counted no unexpected compile errors, validation errors or timeouts. Its 15-second timeout applies separately to compilation, native linking and execution.

```sh
ulimit -c 0
mkdir -p "$TMPDIR/test262-1d45dc251"
export TMPDIR="$TMPDIR/test262-1d45dc251"
python3 scripts/run_test262.py --paths . --both-modes --jobs 8 --timeout 15 --json results.json >report 2>progress
cp results.json ../test262-1d45dc251.json
```

The four failures span three staging files. `staging/sm/Function/function-toString-builtin-name.js` expects the optional spelling `[Symbol.split]` in both modes. At this revision Scriptw omitted the computed name. The matcher also accepts bracketed names. The other two cases, `staging/sm/lexical-environment/block-scoped-functions-annex-b-arguments.js` and `staging/sm/regress/regress-602621.js`, expect a block function to overwrite the enclosing arguments object. At this revision Scriptw preserved it as expected by `annexB/language/function-code/block-decl-func-skip-arguments.js`.

The 54 unsupported executions come from 27 files, each run in two modes. Seven use mutable counters in Function argument conversions. Eight scan character codes to generate comments and regular expressions. Twelve build source in loops in the test or its helpers. These calls still report unsupported evaluation even if the script catches the error. The report is a record of results and is never read by the test runner.

### Full run at `0783c126f`

On 2026-12-14 the frozen compiler ran 53,616 files in 3,369.67 seconds on Linux x64 using `wtime-aot --baseline`. Of 102,994 executions, 102,934 passed (99.94%), six failed and 54 explicitly reported unsupported dynamic evaluation. The four runtime failures and all 54 unsupported executions matched the replay of `99cbc8416`. Two new compile failures came from `staging/sm/String/string-upper-lower-mapping.js`. That file contains a 65,536-row array. Source metadata was using four 64-bit fields on every expression. The Goose allocation region reserved for expressions filled up during parsing.

```sh
ulimit -c 0
mkdir -p "$TMPDIR/test262-0783c126f"
export TMPDIR="$TMPDIR/test262-0783c126f"
python3 scripts/run_test262.py --paths . --both-modes --jobs 8 --timeout 15 --json results.json >report 2>progress
cp results.json ../test262-0783c126f.json
```

At `1d45dc251`, checked 32-bit fields for the two enums, index and count reduced expression storage from 104 to 88 bytes. The compiler's maximum page count stayed at 32,768. A binary search over `var x=[1,1,...];` with a trailing comma, using `build/scriptw-compiler check -`, raised the maximum number of literal elements from 191,064 to 225,803. The six edge fixtures, Fibonacci and the sum loop produced byte-for-byte identical Wasm before and after the change.

On 2026-12-14 the following pinned command on that Unicode file ran both modes with `wtime-aot --baseline`. At `0783c126f` both failed to compile (0 passed, 2 failed, 0 unsupported). At `1d45dc251` both the dev and release compiler passed each mode (2 passed, 0 failed, 0 unsupported per build). The release command below writes `unicode294.json`. The earlier and dev runs used `unicode293.json` and `devunicode294.json` respectively.

```sh
python3 scripts/run_test262.py --paths staging/sm/String/string-upper-lower-mapping.js --both-modes --jobs 2 --timeout 15 --json build/unicode294.json
```

On the same date the `1d45dc251` release compiler replayed all affected files using the [replay commands](#replaying-previously-unsupported-source) with input `test262-0783c126f.json` and both applicable modes under the same native baseline runner.

| Selection | Output | Files | Executions | Passed | Failed | Unsupported |
| --- | --- | ---: | ---: | ---: | ---: | ---: |
| Failures | `fail294.json` | 4 | 6 | 2 | 4 | 0 |
| Unsupported | `us294.json` | 27 | 54 | 0 | 0 | 54 |

### Full run at `99cbc8416`

The full pinned Test262 run at `99cbc8416` on 2026-12-14 passed **102,864 of 102,994 executions** (99.87%), with 8 failures and 122 explicitly unsupported executions. That is 4,240 more passes than at `e0fc24513`. This run included prepared source and cooperative agents. It predates the latest source, binding and code generation changes.

The Linux x64 `wtime-aot --baseline` run covered 53,616 files in 5,624.52 seconds. I increased the timeout from 10 to 15 seconds per stage because this host was running several workloads. The Rust report above used a 60-second timeout.

```sh
ulimit -c 0
mkdir -p "$TMPDIR/test262-99cbc8416"
export TMPDIR="$TMPDIR/test262-99cbc8416"
python3 scripts/run_test262.py --paths . --both-modes --jobs 8 --timeout 15 --json results.json >report 2>progress
cp results.json ../test262-99cbc8416.json
```

On 2026-12-14 at `0783c126f`, I replayed every file with a failure or unsupported execution from the `99cbc8416` run using the same native x64 baseline runner and pin. The two selections use the [replay commands](#replaying-previously-unsupported-source) with input `test262-99cbc8416.json` and both applicable modes. They include passing modes of affected files. They are separate measurements and cannot be added to the full result.

| Selection | Output | Files | Executions | Passed | Failed | Unsupported |
| --- | --- | ---: | ---: | ---: | ---: | ---: |
| Failures | `fail292.json` | 7 | 10 | 6 | 4 | 0 |
| Unsupported | `us292.json` | 64 | 122 | 68 | 0 | 54 |

The newer compiler passed the binding-order checks and the legacy caller and arguments descriptor tests. Four failures remained in three staging files. Two executions check the optional spelling of computed native function names. The other two expect a block function to overwrite the enclosing arguments object. Only the binding expectations conflict with another pinned test. The native syntax matcher accepts both name formats. All 54 unsupported executions generated source at runtime. The 27 files use mutable counters in conversions, character scans, or strings assembled in loops. The compiler does not execute those loops or user conversions while preparing source.

### Portable eval verification

On 2026-12-14 at `746420422`, the Node.js v24.19.0 WASI runner passed all 924 executions from 816 files with zero failures and zero unsupported cases. Both Node runners propagate the exit status returned by `WASI.start`. The same command at `bd65b92eb` on 2026-12-14, writing `../node286.json`, again passed 924 of 924 executions from 816 files with zero failures and zero unsupported cases. This version identifies the dedicated host diagnostic, so a user exception mentioning unsupported evaluation is reported as an ordinary exception. Both runs are separate from the native measurements.

```sh
python3 scripts/run_test262.py --paths language/eval-code,annexB/language/eval-code --runner node --both-modes --jobs 3 --timeout 15 --json ../node273.json
```

### Locale table size and compilation cost

At `167ae3687` the 19 locale data groups used 1,051,236 bytes. Group compression at `5dbf00885` reduced them to 430,839 bytes. The recursive `fib(30)` Wasm module shrank from 1,845,583 to 1,224,784 bytes. The compiler expands no tables when emitting a program. Each running instance expands the groups it uses and retains those copies.

Two passes of 31 alternating launches per version on Linux x64 measured median child CPU time for `build/scriptw-compiler build wasi -` (user plus system, CPU 10). Compiling `function fib(n){return n<=1?n:fib(n-1)+fib(n-2)} print(fib(30));` took 9.89 and 12.08 ms before compression, then 8.92 and 10.36 ms after. For `print(new Intl.NumberFormat("de-DE",{style:"currency",currency:"EUR"}).format(12345.6));` the medians were 10.67 and 11.87 ms before, then 9.65 and 9.98 ms after. Native output matched Node.js v24.19.0 for both programs. Execution time showed no consistent improvement.

### Preparing many source strings

On 2026-12-14, seven interleaved release compiler invocations on Linux x64 compared `0b82a0783` with `81dd4c6f5`. Each compiled a script containing `let x=2,s=0;`, then `let tI="x+I"; s+=eval(tI);` with each I replaced by a successive integer starting at zero, then `print(s);`. The figures are median child CPU milliseconds for `build/scriptw-compiler build wasi -`, excluding native compilation. Wasm bytes matched across versions. Each output ran through `wtime-aot --backend x64 --baseline` and returned the expected sum.

| Variables | Before | Indexed | Wasm bytes | Sum |
| ---: | ---: | ---: | ---: | ---: |
| 16 | 14.15 | 14.55 | 1,933,198 | 152 |
| 256 | 25.25 | 20.71 | 2,154,085 | 33,152 |
| 1,024 | 112.06 | 48.36 | 2,861,478 | 525,824 |
| 2,048 | 365.14 | 103.05 | 3,805,608 | 2,100,224 |

Indexing declarations and assignments removes a repeated scan at each site. Small scripts saw little change. Large scripts still pay for separate parsing, scope resolution and code generation for each prepared body.

A repeat on 2026-12-14 comparing `0b82a0783` with `059b9355d` measured 14.27 vs 14.24 ms at 16 variables, 23.88 vs 21.29 ms at 256, 115.19 vs 50.49 ms at 1,024 and 362.12 vs 111.13 ms at 2,048. The same seven-run protocol checked the sums on both builds. The later modules were 65 bytes larger after the realm changes.

At `63a77cf02`, the README repeat used seven invocations of `build/scriptw-compiler build wasi -`, checking byte-for-byte determinism for each script. One `wtime-aot --backend x64` invocation produced each executable. Seven interleaved process launches per engine compared each result with the expected stdout. CPU time includes user and system time of the child process. The sources were as follows.

```js
function fib(n){return n<=1?n:fib(n-1)+fib(n-2)}
print(fib(30));
```

```js
let s=0;for(let i=0;i<10000000;i++)s+=i;print(s);
```

### Edge apps (2026-12-16)

Scriptw (release compiler SHA-256 `c71b08d9e9ee…`, working tree based on `cb962733e`), [Porffor Alpha 28](https://github.com/CanadaHonk/porffor/releases/tag/alpha-28) and Node 26.15.0 (V8 14.6.202.34-node.58) ran the same six [edge fixtures](tests/bench_embedding.py) from `f5d970a78`. Each app processes a batch of request records in memory and prints JSON. The harness checked every output byte against the archived manifest. The test excludes HTTP and framework overhead.

**Runtime.** Each cell is the median of 48 fresh processes after eight warmups with a warm file cache. The harness rotated application and engine order and timed process creation through exit with stdout captured. Scriptw and Porffor ran native executables. Node ran CommonJS source with its disk compile cache disabled. Porffor and Node used small print adapters.

| Launch to exit (ms) | Scriptw | Porffor | Node |
| --- | ---: | ---: | ---: |
| JSON API | 0.524 | 1.107 | 22.335 |
| Router | 0.407 | 1.022 | 22.820 |
| Query | 0.650 | 1.139 | 23.550 |
| Middleware | 0.409 | 0.983 | 21.420 |
| HTML | 0.527 | 1.669 | 22.900 |
| Nested result | 0.615 | 1.368 | 23.478 |
| Overall | 0.514 | 1.193 | 22.739 |

**Compile time.** Each of three builds per app and compiler started in a fresh process with new home, cache and output directories. We timed JavaScript input through writing the native executable. Scriptw used `./build.sh --jobs 1` for the release compiler, then `scriptw precompile` with the optimized x64 wtime backend. Porffor used `porf native -j1 -O3` with Clang 23.1.5. We verified each build produced the same SHA-256 as the file timed at launch. V8 compiled during execution.

| Median build time (s) | Scriptw | Porffor |
| --- | ---: | ---: |
| JSON API | 0.062 | 3.273 |
| Router | 0.065 | 3.519 |
| Query | 0.063 | 3.847 |
| Middleware | 0.070 | 3.748 |
| HTML | 0.075 | 3.844 |
| Nested result | 0.059 | 4.143 |
| Overall | 0.065 | 3.719 |

Both timing tables report geometric means of the app medians in the last row. We pinned all processes to logical CPU 3 on a shared Linux x86-64 Ryzen 7 7800X3D. Host load and the small compile sample limit timing precision.

**Size.** The last row sums all six files. Scriptw links statically. Porffor links dynamically. We also verified output after `strip --strip-all` on both sets of executables. Stripping left Scriptw file sizes unchanged. These totals exclude system libraries, build tools and the Node installation.

| Executable bytes | Scriptw | Porffor | Porffor stripped |
| --- | ---: | ---: | ---: |
| JSON API | 309,248 | 348,344 | 326,152 |
| Router | 303,552 | 330,264 | 309,768 |
| Query | 346,432 | 374,392 | 346,648 |
| Middleware | 332,800 | 343,440 | 322,056 |
| HTML | 305,856 | 343,000 | 322,056 |
| Nested result | 313,376 | 360,640 | 338,448 |
| Overall | 1,911,264 | 2,100,080 | 1,965,128 |

Regenerate the README charts with `python3 scripts/render_edge_comparison.py`. See the [preview 6 measurements and commands](docs/benchmarks/2026-12-17/preview6/README.md) for the current charts. The [December 16 archive](docs/benchmarks/2026-12-16/comparison.json.xz) contains raw samples, tool and artifact hashes, and the launcher and measurement sources. The renderer reads the data without executing the archived code.

### Measuring V8 tiering in local workerd

The [per-function profiler](docs/benchmarks/2026-12-17/dispatch-worker.md) pairs Wasm compilation traces with later Flight and HTML call counts. Use the [Worker CPU guide](docs/benchmarks/2026-12-17/tiers.md) to compare split compilers, vary V8 tiering budgets and see when optimization pays back. Run this offline example to compare the first ten and 120 responses on the archived release builds.

```sh
mkdir -p build
python3 scripts/report_worker_tiers.py docs/benchmarks/2026-12-17/tiers-direct.json.xz \
  --reference previous/default --at 10 120 --svg build/tiers.svg
```

### React Server Components (2026-12-16)

We ran the production Vite build of [DD’s React Router storefront](https://github.com/mewhhaha/dd/tree/e211adcd6cc96781ac50a3e5d03aaf938c4733b6/examples/vite-react-router-rsc) on Scriptw and Node 26.15.0. The release compiler came from the working tree based on `cb962733e` with the UTF-8 module and property cache. Its SHA-256 starts with `c71b08d9e9ee`. The build used React 19.3.0, React Router 8.5.3 and Vite 8.4.1. Both hosts ran the same worker, DD web APIs and [request handler](tests/fixtures/edge/request.mjs). The loader reads an in-memory product record and increments a session counter. The HTML response includes the Flight payload.

| Warm response | Scriptw median | Scriptw p95 | Node median | Node p95 |
| --- | ---: | ---: | ---: | ---: |
| `/projects/runtime.rsc` | 2.59 ms | 5.35 ms | 0.63 ms | 2.44 ms |
| `/projects/runtime` | 10.53 ms | 15.95 ms | 2.47 ms | 6.70 ms |

The [benchmark](tests/bench_react.py) ran four trials on logical CPU 3 of a shared Linux x86-64 Ryzen 7 7800X3D, alternating host order. Each trial started a new Scriptw instance and a new Node process. For each host we alternated Flight and HTML, discarding 32 warmup pairs and measuring 64 pairs. The table pools 256 samples per route and host and uses the nearest rank for p95. [Raw render and build timings](docs/benchmarks/2026-12-16/react.json)

The timer covers the handler, body consumption, serialization and transfer of the result to the host. Scriptw uses the Python embedding API with [UTF-8 conversion compiled into Wasm](docs/embedding.md#adding-web-and-edge-apis). Node uses native text codecs and materializes the response in a Buffer. Instance creation, process startup, validation and stdout are outside the timer. The serial [test host](docs/embedding.md#react-router-integration-check) schedules timers as microtasks and uses in-memory storage. These measurements exclude real timer delays, the HTTP server, network and persistent storage.

All 768 responses per host, including warmups, matched a separate Node reference for status, content type, request counter and full body after normalizing displayed elapsed milliseconds. We also checked both routes on native WASI and Node’s WASI runner before timing.

**Build cost.** Starting with the 489,647-byte Vite bundle, Scriptw compiled the application, DD web APIs and test entry to a 5,761,573-byte embedded Wasm module in 236 ms. Precompiling from the same sources to an 11,551,384-byte native library took 1.402 s. Both are medians of three builds and exclude Vite.

**Sustained load.** The [queue benchmark](tests/bench_react_gc.py) kept four requests outstanding on one serial Scriptw instance, replacing each completed request immediately. Across four runs of 128 alternating requests, throughput ranged from 133.6 to 175.9 requests/s and per-run p95 latency including queueing ranged from 28.5 to 36.5 ms. The two maintenance settings had no idle gaps in these runs. The [queue samples](docs/benchmarks/2026-12-16/react-queue.json.xz) also include four separate runs with 10 ms gaps between bursts, excluded from these ranges.

**Reproduction.** Use the [DD checkout](https://github.com/mewhhaha/dd/tree/e211adcd6cc96781ac50a3e5d03aaf938c4733b6) at `e211adcd6` in a sibling directory, with Node 26.15.0 and pnpm 12.8.1. From the Scriptw root on Linux, select an available logical CPU for both commands.

```sh
(cd ../dd && pnpm install --frozen-lockfile --ignore-scripts --filter dd-vite-react-router-rsc-example... &&
  pnpm --filter dd-vite-react-router-rsc-example build)
./build.sh --jobs 1
taskset -c 3 python3 tests/bench_react.py --dd ../dd --json build/react.json
taskset -c 3 python3 tests/bench_react_gc.py --dd ../dd --rounds 64 --depth 4 --repeat 2 \
  --gap-ms 10 --min-idle-ms 5 --json build/react-queue.json
```

### Standalone edge applications

On 2026-12-15, `python3 tests/bench_standalone.py --rust build/parity-times/rustmain --rounds 9 --native-rounds 7` compared release Goose `36a0fad38` with the archived Rust release built from the same tree as main `f5d970a78`. Both used the same optimized x64 `wtime-aot` on Linux. All six apps matched the archived expected output on cold launches and after each timed loop. These CPU-only batches contain 32–64 request records. They exclude network and framework overhead.

| Warm batch (µs) | Rust main | Goose | Speedup |
|---|---:|---:|---:|
| JSON API | 246.82 | 72.48 | 3.41× |
| Router | 171.64 | 40.97 | 4.19× |
| Query | 516.00 | 113.58 | 4.54× |
| Middleware | 140.87 | 29.96 | 4.70× |
| HTML | 607.51 | 115.66 | 5.25× |
| Nested result | 335.81 | 110.50 | 3.04× |
| Geometric mean of medians | 292.65 | 71.09 | 4.12× |

The same run measured 111.76 vs 3.90 ms for CLI compilation to Wasm, 127.07 vs 19.13 ms for native builds and 0.727 vs 0.454 ms for a fresh launch with one batch. Geometric mean size fell from 253,513 to 176,552 bytes for Wasm and from 547,418 to 360,785 bytes for native executables. Use paired measurements for comparisons between revisions because host load varies.

On 2026-12-15, `ccf48a46f` reduced six-app warm elapsed time by 2.7–3.0% and CPU time by 3.1% across two paired, single-CPU comparisons with `05d075fd2`. HTML and query improved most. On the shared host with unrestricted scheduling, warm time rose 2.7% in the first run and fell 0.8% in the repeat. Compilation to Wasm was quicker in both runs. Native build and launch timings changed direction. Wasm grew 0.15% and native executables grew 0.40%. Both Goose builds used the same local `goosew` (checkout `2ac9298`) and all three variants used the same optimized x64 `wtime-aot` (checkout `6946bfe6`). The reference was the archived release compiler with the Rust tree at `f5d970a78`. All native runs matched the six fixtures in the archived portable manifest on a Linux x64 Ryzen 7 7800X3D.

The first comparison ran under heavy contention. The one-minute load average started at 55.90 and ended at 36.72. Middleware took 65.6% longer and query took 24.0% less time with the new compiler.

| Six archived edge apps | Rust main | Goose `05d075fd2` | Goose `ccf48a46f` |
|---|---:|---:|---:|
| CLI JS to Wasm (ms) | 231.88 | 13.94 | 12.27 |
| Direct Goose compiler (ms) | — | 11.79 | 10.14 |
| JS to native (ms) | 350.69 | 95.34 | 107.31 |
| Wasm bytes | 253,513 | 176,257 | 176,527 |
| Native bytes | 547,418 | 359,316 | 360,753 |
| Fresh launch with one batch (ms) | 3.063 | 2.443 | 2.571 |
| Warm batch (µs) | 658.83 | 213.87 | 219.64 |

The repeat used the same command after the load average fell to 25.87. It ended at 18.57. HTML took 14.7% less time and query took 10.1% less, while JSON API took 28.4% longer.

| Six archived edge apps | Rust main | Goose `05d075fd2` | Goose `ccf48a46f` |
|---|---:|---:|---:|
| CLI JS to Wasm (ms) | 141.40 | 7.12 | 5.60 |
| Direct Goose compiler (ms) | — | 5.08 | 3.88 |
| JS to native (ms) | 174.62 | 29.71 | 27.73 |
| Wasm bytes | 253,513 | 176,257 | 176,527 |
| Native bytes | 547,418 | 359,316 | 360,753 |
| Fresh launch with one batch (ms) | 1.009 | 0.626 | 0.624 |
| Warm batch (µs) | 384.05 | 103.16 | 102.36 |

Each table shows geometric means of per-app medians from one interleaved release run. Run `python3 tests/bench_standalone.py --previous /path/to/05d075fd2/build/bin/scriptw --rust /path/to/archived/scriptw` with the default counts. After one warm-up round, each app and compiler contributed nine CLI builds, seven optimized native builds, eighteen process launches and nine warm samples. Each Goose build also had nine direct compiler timings with byte-identical Wasm. All six current Wasm modules matched the manifest under Node.js v24.19.0 WASI.

Warm samples time 500 calls after 50 warm-ups using Linux socket timestamps and exclude the final serialization. A batch handles 32 requests for HTML, 48 for nested results and 64 for the others. Fresh launches include the final serialization. The first two timing columns below use the lighter-load repeat. Each cell lists Rust, previous Goose and current Goose in that order.

| App | Fresh launch (ms) | Warm batch (µs) | Separate launch check (µs) |
|---|---:|---:|---:|
| json-api | 1.459 / 0.869 / 0.708 | 378.4 / 115.2 / 147.9 | 2555 / 1662 / 1868 |
| router | 0.761 / 0.473 / 0.460 | 232.9 / 55.3 / 55.0 | 1556 / 1182 / 916 |
| query | 1.211 / 0.754 / 0.859 | 659.1 / 178.6 / 160.5 | 3207 / 2235 / 1236 |
| middleware | 0.666 / 0.419 / 0.404 | 171.8 / 39.6 / 38.4 | 1611 / 1016 / 1169 |
| html | 1.184 / 0.622 / 0.651 | 739.4 / 173.2 / 147.7 | 3712 / 2057 / 1839 |
| nested-result | 0.999 / 0.745 / 0.804 | 434.9 / 154.7 / 155.5 | 3210 / 1528 / 2106 |

For the separate launch check, precompile each app once per compiler, rotate app and compiler order for 62 rounds and discard the first two. Verify stdout after every launch. The geometric means were 2.501, 1.553, 1.457 ms respectively. This check ran shortly after the first comparison, while the host was busy. The launch difference was much smaller in the lighter-load repeat.

A separate run measured child user plus system time using `getrusage(RUSAGE_CHILDREN)` around each process. It used five measured rounds after one warm-up, three native builds and the same rotating order. Previous and current Goose consumed 8.12 and 6.51 ms for the CLI build to Wasm, 88.73 and 88.84 ms across all threads for a native build, and 165.24 and 168.20 µs per batch including startup and final output amortized over all 550 calls. Both three-way comparisons use elapsed time.

For a paired comparison, pin both Goose variants to logical CPU 3, rotate the six apps and alternate compiler order on each of 18 rounds. Discard two warm-up rounds. With the same socket timing and output checks, the geometric mean fell from 152.34 to 147.83 µs (3.0% lower). CPU time across the whole process divided by 550 calls fell from 144.18 to 139.67 µs (3.1% lower). The table shows elapsed time on CPU 3.

On logical CPU 6 the same procedure gave 92.37 and 89.86 µs elapsed (2.7% lower) and 94.25 and 91.36 µs CPU time (3.1% lower). Elapsed time improved most on HTML (14.3%) and query (7.8%). JSON API took 2.7% longer, router 2.8% longer, middleware 0.2% longer and nested results 1.3% longer. The differences in absolute time between CPUs illustrate how much the shared host varied.

| App | Previous Goose (µs) | New Goose (µs) | Change |
|---|---:|---:|---:|
| json-api | 152.22 | 156.43 | +2.8% |
| router | 86.55 | 82.33 | -4.9% |
| query | 240.95 | 234.60 | -2.6% |
| middleware | 59.19 | 57.30 | -3.2% |
| html | 283.31 | 248.63 | -12.2% |
| nested-result | 234.81 | 242.49 | +3.3% |

The compiler combines literal ASCII `split` and `join` chains in reverse order so a later substitution also applies to earlier output. It keeps the original calls for changed methods and non-string receivers. Each compiled group covers at most 16 pairs, bounds newly composed data to 4 KiB and reserves a 1 KiB lookup table in linear memory. Only populated entries are serialized. JSON parsing now allocates one destination per escaped string. URI decoding copies ordinary ASCII runs and can return an unchanged input directly. Both decoders share hexadecimal and surrogate handling.

The runtime reserves another 4 KiB for 256 write-once string slots. Strings of one to eight bytes can share storage after a length and byte comparison. A collision uses normal heap allocation. Instrumented builds counted calls to the allocator from the string copy, concatenation, split/join, JSON string decoding and URI helpers for one batch including the final output. These counts exclude other allocations and the size of static storage.

| Application | Previous allocations | New allocations |
|---|---:|---:|
| JSON API | 584 | 41 |
| Router | 407 | 154 |
| Query | 1,176 | 323 |
| Middleware | 226 | 58 |
| HTML | 2,596 | 1,123 |
| Nested results | 504 | 109 |

The focused string benchmark improved in all 12 cases. CPU time dropped 30.6% for plain JSON parsing, 89.6% for escape-heavy JSON, 77.5% for the HTML replacement chain and 15.6–63.1% for URI decoding.

To reproduce the separate string measurements, run `python3 tests/bench_strings.py --previous /path/to/05d075fd2/build/bin/scriptw --cpu 5`. Each row shows median child user plus system milliseconds for a whole process. The benchmark alternates the order of the two optimized native builds over 16 rounds, omits the first two and checks every output against Node.js. The cases run different iteration counts, so compare columns within each row.

| Case | Previous Goose (ms) | New Goose (ms) | Change |
|---|---:|---:|---:|
| `plain` | 8.29 | 5.75 | -30.6% |
| `escape` | 19.19 | 2.00 | -89.6% |
| `tiny` | 5.53 | 3.39 | -38.7% |
| `uni` | 13.20 | 1.99 | -84.9% |
| `clean` | 9.45 | 4.37 | -53.7% |
| `html` | 55.46 | 12.50 | -77.5% |
| `cascade` | 39.61 | 16.95 | -57.2% |
| `plainuri` | 10.43 | 3.85 | -63.1% |
| `early` | 13.23 | 6.37 | -51.8% |
| `late` | 12.46 | 5.88 | -52.9% |
| `dense` | 8.01 | 5.76 | -28.1% |
| `uniuri` | 4.79 | 4.04 | -15.6% |

#### Earlier JSON streaming comparison

On 2026-12-14, the Linux x64 comparison used a Ryzen 7 7800X3D, release compilers, `goosew` v2026.6-2 and the same optimized `wtime-aot` v0.15.0 x64 backend. The Rust checkout had an identical source tree to `f5d970a78`. Read the six execution entries and their expected stdout from `crates/scriptw-cli/tests/fixtures/edge_rendering/portable-manifest.json` at that revision using `git show`. All native results matched byte for byte.

On 2026-12-14, `1f9f70c1a` reduced warm time by 5.5% across the six apps compared with `14bf40846`. Nested results took 26.9% less time. Query took 30.4% longer in this run, a slowdown that did not recur in either paired check. Wasm grew by 0.43% and native executables by 0.38%. Compiling to Wasm took 5.5% less elapsed time and building a native executable took 7.5% longer. The CPU measurements moved in the opposite direction for both builds, so the evidence for a compile speed change is weak.

| Six archived edge apps | Rust main | Goose `14bf40846` | Goose `1f9f70c1a` |
|---|---:|---:|---:|
| CLI JS to Wasm (ms) | 128.18 | 4.90 | 4.63 |
| Direct Goose compiler (ms) | — | 3.68 | 3.47 |
| JS to native (ms) | 164.35 | 27.17 | 29.22 |
| Wasm bytes | 253,513 | 175,501 | 176,257 |
| Native bytes | 547,515 | 358,468 | 359,834 |
| Fresh launch with one batch (ms) | 0.868 | 0.596 | 0.603 |
| Warm batch (µs) | 334.15 | 97.67 | 92.26 |

The table shows geometric means of per-app medians from one interleaved release run. Run `python3 tests/bench_standalone.py --previous /path/to/14bf40846/build/bin/scriptw --rust /path/to/archived/scriptw` with the default counts. After one warm-up round, each app and compiler contributed nine CLI builds, seven optimized native builds, eighteen process launches and nine warm samples. Each Goose build also had nine direct compiler timings with byte-identical Wasm. All six current Wasm modules matched the manifest under Node.js v24.19.0 WASI.

Warm samples time 500 calls after 50 warm-ups using Linux socket timestamps and exclude the final serialization. A batch handles 32 requests for HTML, 48 for nested results and 64 for the others. Fresh launches include the final serialization. Each cell below lists Rust, previous Goose and current Goose in that order.

| App | Fresh launch (ms) | Warm batch (µs) | Separate launch check (µs) |
|---|---:|---:|---:|
| json-api | 0.818 / 0.559 / 0.595 | 262.7 / 92.7 / 87.3 | 720 / 524 / 520 |
| router | 0.626 / 0.447 / 0.453 | 191.6 / 53.3 / 48.2 | 536 / 396 / 355 |
| query | 1.176 / 0.776 / 1.040 | 634.6 / 157.3 / 205.2 | 1093 / 625 / 564 |
| middleware | 0.716 / 0.436 / 0.429 | 171.3 / 38.3 / 36.6 | 505 / 387 / 346 |
| html | 1.161 / 0.678 / 0.579 | 686.4 / 167.0 / 153.2 | 1064 / 636 / 569 |
| nested-result | 0.856 / 0.786 / 0.689 | 370.8 / 174.2 / 127.3 | 856 / 742 / 592 |

For the separate launch check, precompile each app once per compiler, rotate app and compiler order for 62 rounds and discard the first two. Verify stdout after every launch. The geometric means were 0.761, 0.536, 0.479 ms respectively. The launch results changed direction between the two runs on this shared host.

A second run measured child user plus system time using `getrusage(RUSAGE_CHILDREN)` around each process. It used five measured rounds after one warm-up, three native builds and the same rotating order. Previous and current Goose consumed 4.86 and 5.10 ms for the CLI build to Wasm, 89.61 and 88.42 ms across all threads for a native build, and 111.16 and 110.06 µs per batch including startup and final output amortized over all 550 calls. The main table uses elapsed time.

For a separate warm check, pin the two Goose variants to Linux CPU 3, rotate the six apps and alternate compiler order on each of 18 rounds. Discard two warm-up rounds. With the same socket timing and output checks, the geometric mean fell from 92.11 to 80.88 µs (12.2%). CPU time across the full process divided by 550 calls fell from 94.52 to 84.12 µs. The table below shows elapsed time on CPU 3.

Repeating on CPU 6 gave 132.43 and 124.81 µs (5.7% lower). Nested results took 25.8% less time and query took 3.3% less time on that CPU. Middleware took 5.9% longer and JSON API took 1.3% longer. The strongest repeatable improvement was in nested results.

| App | Previous Goose (µs) | New Goose (µs) | Change |
|---|---:|---:|---:|
| json-api | 88.24 | 82.21 | -6.8% |
| router | 50.68 | 43.41 | -14.3% |
| query | 140.17 | 137.58 | -1.8% |
| middleware | 34.03 | 31.22 | -8.2% |
| html | 161.63 | 149.35 | -7.6% |
| nested-result | 177.15 | 122.28 | -31.0% |

Each `JSON.stringify` call now writes nested containers into one growable buffer. Siblings can reuse a frame, and a call from a getter or replacer gets independent storage. The serializer checks live array elements and prototype changes and runs hooks before committing a key. The string encoder copies ordinary bytes eight at a time and handles escapes and surrogate sequences individually. Counting allocation sites in instrumented builds for one nested-result batch including the final print showed 494 initial output buffers falling to 49, 435 buffer growths falling to 91 and 494 child frames falling to 220.

To isolate serialization, build each case below with `scriptw precompile` and the default optimized x64 backend. Construct the input once, stringify it in a loop and print just the last result. Pin to CPU 3, alternate compiler order over ten rounds, discard the first two and compare every result with Node.js. Times are median child user plus system milliseconds for the whole process from `getrusage(RUSAGE_CHILDREN)`.

| Value | Calls | Previous Goose (ms) | New Goose (ms) | Change |
|---|---:|---:|---:|---:|
| `{id:123,ok:true,score:42,tag:"test"}` | 70,000 | 17.97 | 13.84 | −23.0% |
| `{x:1}` wrapped 48 times as `{next:value,k:j}` with j from 0 to 47 | 1,600 | 45.21 | 16.20 | −64.2% |
| Array of 128 records `{id:j,name:"entry",done:false}` with j from 0 to 127 | 450 | 11.59 | 9.35 | −19.3% |
| `{x:"abcdefghijklmnopqrstuvwxyz".repeat(12),y:"a\nb".repeat(50)}` | 15,000 | 22.99 | 18.82 | −18.1% |

#### Earlier record layout comparison

On 2026-12-14, `10ad12f26` reduced warm time by 3.8% across the six apps in this run. The nested-result batch improved by 18.6%. Query took 12.4% longer and JSON API took 0.9% longer. The new shape metadata and guards increased Wasm size by 1.1% and native size by 0.6%. CLI compilation to Wasm took 5.1% longer, while compilation to native took 6.1% less time. The compiler timings changed direction across runs, so there is no clear compilation speedup over the previous PR head.

| Six archived edge apps | Rust main | Goose `c7a4ec68e` | Goose `10ad12f26` |
|---|---:|---:|---:|
| CLI JS to Wasm (ms) | 155.40 | 5.88 | 6.18 |
| Direct Goose compiler (ms) | — | 4.58 | 4.34 |
| JS to native (ms) | 194.70 | 37.19 | 34.91 |
| Wasm bytes | 253,513 | 173,604 | 175,501 |
| Native bytes | 547,515 | 356,268 | 358,468 |
| Fresh launch with one batch (ms) | 1.289 | 1.011 | 0.895 |
| Warm batch (µs) | 426.29 | 159.15 | 153.06 |

The table shows geometric means of per-app medians from one interleaved release run. Run `python3 tests/bench_standalone.py --previous /path/to/c7a4ec68e/build/bin/scriptw --rust /path/to/archived/scriptw` with the default counts. After one warm-up round, each app and compiler contributed nine CLI builds, seven optimized native builds, eighteen process launches and nine warm samples. Each Goose build also had nine direct compiler timings with byte-identical Wasm. All six current Wasm modules matched the manifest under Node.js v24.19.0 WASI.

Warm samples time 500 calls after 50 warm-ups using Linux socket timestamps and exclude the final serialization. A batch handles 32 requests for HTML, 48 for nested results and 64 for the others. Fresh launches include the final serialization. Each cell below lists Rust, previous Goose and current Goose in that order.

| App | Fresh launch (ms) | Warm batch (µs) | Separate launch check (µs) |
|---|---:|---:|---:|
| json-api | 1.459 / 1.140 / 0.905 | 395.1 / 139.6 / 140.8 | 764 / 570 / 561 |
| router | 1.529 / 1.564 / 1.512 | 310.4 / 94.1 / 92.6 | 564 / 420 / 407 |
| query | 1.658 / 0.835 / 0.741 | 702.4 / 196.0 / 220.4 | 1093 / 645 / 624 |
| middleware | 0.743 / 0.581 / 0.590 | 190.9 / 74.4 / 69.7 | 535 / 414 / 401 |
| html | 1.411 / 1.060 / 0.706 | 803.7 / 201.6 / 187.4 | 1066 / 674 / 654 |
| nested-result | 1.180 / 1.169 / 1.214 | 454.0 / 420.5 / 342.3 | 889 / 800 / 746 |

For the separate launch check, precompile each app once per compiler, rotate app and compiler order for 62 rounds and discard the first two. Verify stdout after every launch. The geometric means were 0.788, 0.571, 0.551 ms respectively. Both 60-launch checks favored the new build on all six apps. The first check gave 0.774, 0.571 and 0.540 ms. The two full comparisons ran under variable host load with identical compiled CLI launchers for both Goose builds. In the first comparison, warm time fell from 252.88 to 228.30 µs, while CLI time to Wasm fell 14.2% and native build time rose 9.5%. The table uses the second full comparison. An initial setup with mismatched launchers was excluded.

A second run measured child user plus system time using `getrusage(RUSAGE_CHILDREN)` around each process. It used five measured rounds after one warm-up, three native builds and the same rotating order. Previous and current Goose consumed 4.63 and 4.74 ms for the CLI build to Wasm, 91.49 and 92.12 ms across all threads for a native build, and 119.55 and 118.60 µs per batch including startup and final output amortized over all 550 calls. The main table uses elapsed time.

For a separate warm check, pin the two Goose variants to Linux CPU 3, rotate the six apps and alternate compiler order on each of 18 rounds. Discard two warm-up rounds. With the same socket timing and output checks, the geometric mean fell from 127.51 to 119.99 µs (5.9%). CPU time across the full process divided by 550 calls fell from 129.00 to 122.24 µs. Individual results varied across runs. Nested results improved in both full comparisons and this check, while the HTML and middleware results changed direction.

| App | Previous Goose (µs) | New Goose (µs) | Change |
|---|---:|---:|---:|
| json-api | 107.58 | 105.02 | -2.4% |
| router | 65.00 | 52.08 | -19.9% |
| query | 194.54 | 180.83 | -7.0% |
| middleware | 48.21 | 53.19 | +10.3% |
| html | 206.42 | 215.45 | +4.4% |
| nested-result | 317.55 | 263.35 | -17.1% |

The compiler shares ordered keys across ordinary object literals and emits guarded loads and stores for fields with predictable offsets. A change to a descriptor, deletion or a new property restores generic access. JSON serialization can reuse immutable keys and prequoted prefixes, while reading each value at the time it is visited. Objects with a hook, a replacer function or a changed layout still use the ordinary JavaScript operations where required.

#### Earlier string and async runtime comparison

On 2026-12-14, `0e28306b1` reduced CLI time to Wasm by 24.3%, time to native by 9.9% and warm batch time by 10.6% against the previous PR head in the run below. All six apps beat Rust on both fresh and warm execution. Wasm and native executables shrank by 9.8% and 10.2% against previous Goose. Router and middleware still produced larger Wasm files than Rust. All six native files were smaller than Rust’s.

| Six archived edge apps | Rust main | Goose `8763534ab` | Goose `0e28306b1` |
|---|---:|---:|---:|
| CLI JS to Wasm (ms) | 129.13 | 6.29 | 4.76 |
| Direct Goose compiler (ms) | — | 4.62 | 3.62 |
| JS to native (ms) | 150.64 | 30.07 | 27.10 |
| Wasm bytes | 253,513 | 192,443 | 173,604 |
| Native bytes | 547,515 | 396,876 | 356,268 |
| Fresh launch with one batch (ms) | 0.845 | 0.687 | 0.597 |
| Warm batch (µs) | 348.23 | 118.94 | 106.34 |

The table shows geometric means of per-app medians from one interleaved release run. Run `python3 tests/bench_standalone.py --previous /path/to/8763534ab/build/bin/scriptw --rust /path/to/archived/scriptw` with the default counts. After one warm-up round, each app and compiler contributed nine CLI builds, seven optimized native builds, eighteen process launches and nine warm samples. Each Goose build also had nine direct compiler timings with byte-identical Wasm. All six current Wasm modules matched the manifest under Node.js v24.19.0 WASI.

Warm samples time 500 calls after 50 warm-ups using Linux socket timestamps and exclude the final serialization. A batch handles 32 requests for HTML, 48 for nested results and 64 for the others. Fresh launches include the final serialization. Each cell below lists Rust, previous Goose and current Goose in that order.

| App | Fresh launch (ms) | Warm batch (µs) | Separate launch check (µs) |
|---|---:|---:|---:|
| json-api | 0.795 / 0.592 / 0.590 | 265.4 / 103.5 / 95.7 | 776 / 613 / 576 |
| router | 0.552 / 0.442 / 0.423 | 185.1 / 60.3 / 52.5 | 578 / 438 / 421 |
| query | 1.163 / 0.789 / 0.678 | 653.7 / 189.9 / 157.3 | 1086 / 788 / 664 |
| middleware | 0.662 / 0.482 / 0.462 | 170.5 / 51.6 / 42.7 | 544 / 428 / 415 |
| html | 1.155 / 1.196 / 0.731 | 829.8 / 217.7 / 215.5 | 1115 / 711 / 680 |
| nested-result | 0.937 / 0.885 / 0.795 | 392.2 / 212.8 / 199.2 | 927 / 790 / 794 |

For the separate launch check, precompile each app once per compiler, rotate app and compiler order for 62 rounds and discard the first two. Verify stdout after every launch. The geometric means were 0.806, 0.609, 0.575 ms respectively. Host load varied. The first, busier benchmark measured 1.648 ms for previous Goose and 1.893 ms for current Goose, followed by 0.554 and 0.526 ms in its separate launch check. We repeated the complete comparison after load fell. Both 60-launch checks showed roughly 5% lower launch times overall. In the repeat check the nested-result median increased by 4 µs. Treat small per-app differences as uncertain.

A separate CPU check measured child user plus system time with `getrusage(RUSAGE_CHILDREN)` around each process. It used five measured rounds after one warm-up, three native builds and the same rotating order. Previous and current Goose consumed 6.28 and 4.55 ms for the CLI build to Wasm, 95.54 and 88.06 ms across all threads for a native build, and 118.88 and 109.60 µs per batch including startup and final output amortized over all 550 calls. This check corroborates the direction of the changes. The main table uses elapsed time.

The compiler now omits async runtime code when it can rule out access. Three synthetic empty function bodies used to keep that code reachable even in synchronous apps. The ordinary empty `Function()` body remains available. The runtime can search and slice ASCII strings by byte offset and split on single-byte separators without decoding the entire input. The UTF-16 paths still handle searches and slices on non-ASCII text.

#### Previous run on a quieter host

On 2026-12-14, `209f3031b` reduced fresh launch time by 14.8% and warm batch time by 19.6% against the previous PR head. HTML had the largest warm improvement at 30.1%. All six apps beat both references on both measures. Compilation times changed by less than 0.5%. Wasm and native executables shrank by 0.34% and 0.96%. The JSON API accounts for most of the size advantage over Rust. Four individual Wasm files were larger than Rust’s.

| Six archived edge apps | Rust main | Goose `6dd2dfdb4` | Goose `209f3031b` |
|---|---:|---:|---:|
| CLI JS to Wasm (ms) | 111.90 | 4.38 | 4.36 |
| Direct Goose compiler (ms) | — | 3.30 | 3.31 |
| JS to native (ms) | 130.53 | 23.70 | 23.66 |
| Wasm bytes | 253,513 | 193,092 | 192,443 |
| Native bytes | 547,515 | 400,715 | 396,876 |
| Fresh launch with one batch (ms) | 0.731 | 0.630 | 0.537 |
| Warm batch (µs) | 291.98 | 124.71 | 100.29 |

The table shows geometric means of per-app medians from one interleaved release run. Run `python3 tests/bench_standalone.py --previous /path/to/6dd2dfdb4/build/bin/scriptw --rust /path/to/archived/scriptw` with the default counts. After one warm-up round, each app and compiler contributed nine CLI builds, seven optimized native builds, eighteen process launches and nine warm samples. Each Goose build also had nine direct compiler timings with byte-identical Wasm. All six current Wasm modules matched the manifest under Node.js v24.19.0 WASI.

Warm samples time 500 calls after 50 warm-ups using Linux socket timestamps and exclude the final serialization. A batch handles 32 requests for HTML, 48 for nested results and 64 for the others. Fresh launches include the final serialization. Each cell below lists Rust, previous Goose and current Goose in that order.

| App | Fresh launch (ms) | Warm batch (µs) | Separate launch check (µs) |
|---|---:|---:|---:|
| json-api | 0.814 / 0.581 / 0.554 | 241.2 / 103.4 / 87.2 | 685 / 573 / 526 |
| router | 0.508 / 0.474 / 0.395 | 168.8 / 65.3 / 56.7 | 507 / 454 / 395 |
| query | 0.976 / 0.769 / 0.673 | 516.3 / 215.5 / 172.6 | 1017 / 782 / 679 |
| middleware | 0.495 / 0.473 / 0.396 | 142.1 / 48.6 / 37.7 | 487 / 432 / 386 |
| html | 0.972 / 0.744 / 0.583 | 621.2 / 251.0 / 175.4 | 1043 / 831 / 669 |
| nested-result | 0.787 / 0.841 / 0.706 | 334.1 / 212.0 / 180.7 | 812 / 802 / 727 |

For the separate launch check, precompile each app once per compiler, rotate app and compiler order for 62 rounds and discard the first two. Verify stdout after every launch. The geometric means were 0.725, 0.623 and 0.546 ms respectively. The new build had the lowest median for all six apps in this check as well.

The runtime reuses short JSON tokens until their parent consumes them, joins dense string arrays in one allocation and avoids creating iterator results when only the value and completion flag are observable. Holes, accessors and custom iterator methods still use ordinary JavaScript operations. Instrumented Node WASI runs showed 28–41% fewer heap allocations across the apps. Compact built-in method tables preserve per-realm identity and installation order.

A separate prototype captured each app’s initialized heap and globals before user code ran. Embedding the full heap image saved 9–14 µs per launch against the compact tables in a single-core check with 60 measured launches after six warm-ups. It added 81,364–105,436 bytes per Wasm file. The release compiler keeps the compact tables and creates mutable objects at startup.

#### Earlier comparisons

| Geometric mean of per-app medians | Rust | Goose `19ad62d5c` | Goose with selective runtime emission |
| --- | ---: | ---: | ---: |
| Public CLI to Wasm | 112.02 ms | 38.25 ms | 10.03 ms |
| JS to native executable | 128.42 ms | 112.08 ms | 31.63 ms |
| Wasm bytes | 253,513 | 1,933,959 | 414,753 |
| Native executable bytes | 547,515 | 2,501,567 | 726,219 |
| Process launch including one batch | 0.79 ms | 2.19 ms | 1.53 ms |
| Warm batch | 293.44 µs | 280.85 µs | 258.26 µs |

Rotate compiler order across rounds, discard one warm-up, then take seven wall-clock samples per app for `scriptw build wasi input.js -o output.wasm` and five for `scriptw precompile input.js -o command`. Use the source directory for both outputs. For Rust, time `build wasi` plus `wtime-aot output.wasm --backend x64 -o command` to produce the equivalent executable. The Goose compiler alone took 4.38 ms using `build/scriptw-compiler --allow-files "$dir" -- build wasi "$dir/input.js" -o "$dir/output.wasm"`, down from 8.33 ms.

Measure seven launches of each precompiled executable. For warm execution replace the final print with 50 warm-up calls to `run()`, then 500 calls between stdout markers. Time those markers over a pipe, divide by 500 and serialize the final result after the second marker. One call processes 32 requests for HTML, 48 for nested results and 64 for each other app. Warm results vary by workload. HTML took 899 µs on Goose and 617 µs on Rust.

The optimizer checks globals and property reads across all functions before selecting runtime services. Computed keys that might name a method retain locale, normalization and regular expression support. Programs that can access the global object retain the full realm. The native backend can compile separate builtin families in parallel.

On 2026-12-14 the same machine and toolchain ran three interleaved comparisons of Rust, Goose `6573b5c4d` and Goose `a42a9d603`. The table uses geometric means of the six per-app medians. All native launches and final warm results matched the manifest. The six new Wasm modules also produced the expected stdout under Node.js v24.19.0 WASI.

| Six archived edge apps | Rust main | Goose `6573b5c4d` | Goose `a42a9d603` |
|---|---:|---:|---:|
| CLI JS to Wasm (ms) | 143.37 | 8.38 | 5.49 |
| JS to native (ms) | 169.15 | 44.79 | 36.55 |
| Wasm bytes | 253,513 | 279,533 | 192,845 |
| Native bytes | 547,515 | 558,070 | 400,114 |
| Fresh launch with one batch (ms) | 1.000 | 1.102 | 1.008 |
| Warm batch (µs) | 382.94 | 288.84 | 204.65 |

The host was busy with concurrent builds. Fresh launch rankings changed between runs. Compare columns within this experiment. Absolute times varied substantially with scheduling. In particular, the fresh measurements include startup, one batch, output serialization and process exit. Goose beat Rust on all six warm batches and two of six fresh launches. The Rust JSON API module was unusually large, so individual size comparisons differ from the aggregate.

Each cell below lists Rust, previous Goose and current Goose in that order.

| App | JS to Wasm (ms) | JS to native (ms) | Fresh (ms) | Warm (µs) | Wasm bytes | Native bytes |
|---|---:|---:|---:|---:|---:|---:|
| JSON API | 353.55 / 10.50 / 6.84 | 436.86 / 72.94 / 60.43 | 1.323 / 1.215 / 1.582 | 446.6 / 318.9 / 228.4 | 1,546,578 / 265,109 / 186,074 | 2,068,000 / 544,576 / 389,128 |
| Router | 117.28 / 8.37 / 4.69 | 148.97 / 39.53 / 30.66 | 0.672 / 0.727 / 0.676 | 216.6 / 164.3 / 100.9 | 156,529 / 262,595 / 183,503 | 385,664 / 539,520 / 384,072 |
| Query | 119.56 / 7.34 / 5.38 | 156.83 / 46.88 / 36.90 | 1.543 / 1.454 / 1.249 | 615.6 / 405.6 / 350.4 | 229,139 / 372,946 / 217,139 | 494,144 / 650,784 / 430,632 |
| Middleware | 109.33 / 8.18 / 5.35 | 116.69 / 37.05 / 32.38 | 0.596 / 0.787 / 0.647 | 166.2 / 119.9 / 87.8 | 164,590 / 262,164 / 201,199 | 395,008 / 538,592 / 418,568 |
| HTML | 114.75 / 6.94 / 4.55 | 145.93 / 36.13 / 30.06 | 1.245 / 1.228 / 0.958 | 673.3 / 455.9 / 277.0 | 167,663 / 263,892 / 184,826 | 410,400 / 538,656 / 387,304 |
| Nested result | 139.65 / 9.43 / 6.48 | 134.76 / 44.63 / 35.82 | 0.984 / 1.441 / 1.271 | 473.1 / 499.9 / 374.0 | 173,419 / 265,611 / 186,550 | 421,648 / 544,576 / 393,256 |

Run `python3 tests/bench_standalone.py` from a release checkout on Linux x64 with local history for `f5d970a78`. To compare with existing binaries, add `--previous /path/to/previous/build/bin/scriptw --rust /path/to/archived/scriptw`. The harness uses the current build’s `wtime-aot` for all three variants. It prints raw samples and a summary as JSON.

The measurements rotated compiler order per app and round. Each run discarded one round, then measured nine CLI and direct Wasm builds, seven optimized native builds, eighteen process launches and nine warm samples per app and compiler. Pool the samples from all three runs before taking medians. Warm measurements use Linux kernel timestamps on a local datagram socket for the two output markers. The compiler alone took 3.85 ms on Goose, down from 5.28 ms. Its output matched the public CLI.

The compiler prunes unreachable builtin families and separates Unicode case conversion from normalization. Named reads validate cached property slots on each access. Direct array appends check the receiver and its prototypes. JSON serialization snapshots keys on ordinary records and reads each value when visited, so callbacks can still change later values.

#### String processing checks

At `ccf48a46f`, type checking and both builds passed. All 284 suite checks passed, including 201 differential cases on native and portable WASI. All 15 CLI, embedding and linker tests passed. On 2026-12-15, Linux x64 `wtime-aot` from checkout `6946bfe6` with `--baseline` passed 1,036/1,036 JSON, split, join and URI codec executions across 518 files and 681/681 string, RegExp, proxy and array executions across 342 files. Both pinned Test262 subsets ran at `6a4268a93` in both applicable modes. Each reported zero failures, unsupported cases or timeouts.

```sh
mkdir -p build/perf9
cases=built-ins/JSON,built-ins/String/prototype/split,built-ins/Array/prototype/join
cases="$cases,built-ins/encodeURI,built-ins/encodeURIComponent,built-ins/decodeURI,built-ins/decodeURIComponent"
cases="$cases,annexB/built-ins/escape,annexB/built-ins/unescape"
python3 scripts/run_test262.py --paths "$cases" --both-modes --jobs 6 --timeout 30 --json build/perf9/strings.json
cases=built-ins/String/prototype/slice,built-ins/String/prototype/match,built-ins/String/prototype/search
cases="$cases,built-ins/String/prototype/replace,built-ins/String/prototype/replaceAll,built-ins/RegExp/prototype/Symbol.split"
cases="$cases,built-ins/Proxy/get,built-ins/Proxy/revocable,built-ins/Array/isArray"
python3 scripts/run_test262.py --paths "$cases" --both-modes --jobs 6 --timeout 30 --json build/perf9/services.json
```

#### JSON streaming checks

At `1f9f70c1a`, type checking and both builds passed. All 280 suite checks passed, including 197 differential cases on native and portable WASI. All 15 CLI, embedding and linker tests passed. On 2026-12-14, Linux x64 `wtime-aot` v0.15.0 with `--baseline` passed 463/463 JSON, Array.isArray and proxy executions across 232 files and 1,756/1,756 runtime-service executions across 881 files. Both pinned Test262 subsets ran at `6a4268a93` in both applicable modes. Each reported zero failures, unsupported cases or timeouts.

```sh
mkdir -p build/perf8
cases=built-ins/JSON,built-ins/Array/isArray,built-ins/Proxy/get,built-ins/Proxy/revocable
python3 scripts/run_test262.py --paths "$cases" --both-modes --jobs 6 --timeout 30 --json build/perf8/json.json
cases=intl402/Number/prototype/toLocaleString,intl402/String/prototype/localeCompare,intl402/String/prototype/toLocaleLowerCase
cases="$cases,built-ins/String/prototype/match,built-ins/String/prototype/search,built-ins/String/prototype/split"
cases="$cases,built-ins/String/prototype/normalize,built-ins/String/prototype/toUpperCase"
cases="$cases,built-ins/Array/prototype/map,built-ins/Array/prototype/reduce,built-ins/Array/prototype/join"
cases="$cases,intl402/Intl/supportedValuesOf,built-ins/Function/prototype/toString"
python3 scripts/run_test262.py --paths "$cases" --both-modes --jobs 6 --timeout 30 --json build/perf8/services.json
```

#### Record and runtime checks

At `10ad12f26`, type checking and both builds passed. All 277 suite checks passed, including 194 differential cases on native and portable WASI. All 15 CLI, embedding and linker tests passed. On 2026-12-14, Linux x64 `wtime-aot` v0.15.0 with `--baseline` passed 6,206/6,206 object and property executions across 3,155 files and 1,890/1,890 runtime-service executions across 948 files. Both pinned Test262 subsets ran at `6a4268a93` in both applicable modes. Each reported zero failures, unsupported cases or timeouts.

```sh
mkdir -p build/perf7
cases=built-ins/Object/defineProperty,built-ins/Object/defineProperties,built-ins/Object/freeze,built-ins/Object/seal
cases="$cases,built-ins/Reflect/set,built-ins/Reflect/deleteProperty,built-ins/Proxy/get,built-ins/Proxy/set,language/expressions/object"
python3 scripts/run_test262.py --paths "$cases" --both-modes --jobs 6 --timeout 30 --json build/perf7/records.json
cases=intl402/Number/prototype/toLocaleString,intl402/String/prototype/localeCompare,intl402/String/prototype/toLocaleLowerCase
cases="$cases,built-ins/String/prototype/match,built-ins/String/prototype/search,built-ins/String/prototype/split"
cases="$cases,built-ins/String/prototype/normalize,built-ins/String/prototype/toUpperCase"
cases="$cases,built-ins/Array/prototype/map,built-ins/Array/prototype/reduce,built-ins/Array/prototype/join"
cases="$cases,built-ins/JSON/stringify,intl402/Intl/supportedValuesOf,built-ins/Function/prototype/toString"
python3 scripts/run_test262.py --paths "$cases" --both-modes --jobs 6 --timeout 30 --json build/perf7/services.json
```

#### String and runtime checks

At `0e28306b1`, type checking and both builds passed. All 275 suite checks passed, including 192 differential cases on native and portable WASI. All 15 CLI, embedding and linker tests passed. On 2026-12-14, Linux x64 `wtime-aot` v0.15.0 with `--baseline` passed 1,890/1,890 runtime-service executions across 948 files and 532/532 string and Array.fromAsync executions across 268 files. Both pinned Test262 subsets ran at `6a4268a93` in both applicable modes. Each reported zero failures, unsupported cases or timeouts.

```sh
mkdir -p build/perf6
cases=intl402/Number/prototype/toLocaleString,intl402/String/prototype/localeCompare,intl402/String/prototype/toLocaleLowerCase
cases="$cases,built-ins/String/prototype/match,built-ins/String/prototype/search,built-ins/String/prototype/split"
cases="$cases,built-ins/String/prototype/normalize,built-ins/String/prototype/toUpperCase"
cases="$cases,built-ins/Array/prototype/map,built-ins/Array/prototype/reduce,built-ins/Array/prototype/join"
cases="$cases,built-ins/JSON/stringify,intl402/Intl/supportedValuesOf,built-ins/Function/prototype/toString"
python3 scripts/run_test262.py --paths "$cases" --both-modes --jobs 6 --timeout 30 --json build/perf6/services.json
python3 scripts/run_test262.py --paths built-ins/String/prototype/indexOf,built-ins/String/prototype/includes,built-ins/String/prototype/slice,built-ins/String/prototype/substring,annexB/built-ins/String/prototype/substr,built-ins/Array/fromAsync --both-modes --jobs 6 --timeout 30 --json build/perf6/strings.json
```

#### Iterator and runtime checks

At `209f3031b`, type checking and both builds passed. All 271 suite checks passed, including 188 differential cases on native and portable WASI. All 15 CLI, embedding and linker tests passed. On 2026-12-14, Linux x64 `wtime-aot` v0.15.0 with `--baseline` passed 1,890/1,890 runtime-service executions across 948 files and 1,664/1,664 iterator and array executions across 866 files. Both pinned Test262 subsets ran at `6a4268a93` in both applicable modes. Each reported zero failures, unsupported cases or timeouts. Run the service subset first and the iterator subset second.

```sh
mkdir -p build/perf5
cases=intl402/Number/prototype/toLocaleString,intl402/String/prototype/localeCompare,intl402/String/prototype/toLocaleLowerCase
cases="$cases,built-ins/String/prototype/match,built-ins/String/prototype/search,built-ins/String/prototype/split"
cases="$cases,built-ins/String/prototype/normalize,built-ins/String/prototype/toUpperCase"
cases="$cases,built-ins/Array/prototype/map,built-ins/Array/prototype/reduce,built-ins/Array/prototype/join"
cases="$cases,built-ins/JSON/stringify,intl402/Intl/supportedValuesOf,built-ins/Function/prototype/toString"
python3 scripts/run_test262.py --paths "$cases" --both-modes --jobs 6 --timeout 30 --json build/perf5/services.json
python3 scripts/run_test262.py --paths language/statements/for-of,built-ins/ArrayIteratorPrototype,built-ins/Array/prototype/values,built-ins/Array/prototype/entries,built-ins/Array/prototype/keys,language/expressions/array --both-modes --jobs 6 --timeout 30 --json build/perf5/iterators.json
```

#### Object and runtime checks

At `259812e07`, both builds and type checking passed. All 267 suite checks passed, including 184 differential cases on native and portable WASI. All 15 CLI, embedding and linker tests passed. On 2026-12-14 the two pinned Test262 subsets passed 1,890/1,890 runtime-service executions across 948 files and 2,660/2,660 object and function executions across 1,374 files. Both used Linux x64 `wtime-aot` v0.15.0 with `--baseline` and both applicable modes at `6a4268a93`. Each reported zero failures, unsupported cases or timeouts. Run the service subset first and the object and function subset second.

```sh
mkdir -p build/perf4
cases=intl402/Number/prototype/toLocaleString,intl402/String/prototype/localeCompare,intl402/String/prototype/toLocaleLowerCase
cases="$cases,built-ins/String/prototype/match,built-ins/String/prototype/search,built-ins/String/prototype/split"
cases="$cases,built-ins/String/prototype/normalize,built-ins/String/prototype/toUpperCase"
cases="$cases,built-ins/Array/prototype/map,built-ins/Array/prototype/reduce,built-ins/Array/prototype/join"
cases="$cases,built-ins/JSON/stringify,intl402/Intl/supportedValuesOf,built-ins/Function/prototype/toString"
python3 scripts/run_test262.py --paths "$cases" --both-modes --jobs 6 --timeout 30 --json build/perf4/services.json
python3 scripts/run_test262.py --paths language/expressions/object,built-ins/Object/keys,built-ins/Object/getOwnPropertyNames,built-ins/Function/prototype/bind --both-modes --jobs 6 --timeout 30 --json build/perf4/objects.json
```

### Embedded workers and memory

On 2026-12-14 at `646e0b6c3` I ran `python3 tests/bench_embedding.py --workers 4 --batches 48 --repeats 5` on Linux x64. This requires local Git history containing `f5d970a78`. The benchmark reads its six portable edge fixtures, exposes their serialized results as a function and checks every output against the archived manifest. Both modes start each input from the same snapshot. The first creates a new native instance per input. The second keeps one instance per worker and restores its memory and globals for each input. A restore clears any memory beyond the image. The table reports median process CPU time per batch over five alternating runs, including thread pool creation. These numbers measure total CPU consumption across threads. They do not measure elapsed latency per request.

| Workload | Requests per batch | Fresh instance (µs) | Reused instance (µs) |
| --- | ---: | ---: | ---: |
| JSON orders | 64 | 2,321.94 | 756.71 |
| Routing | 64 | 1,923.51 | 622.08 |
| Query normalization | 64 | 2,877.75 | 1,210.66 |
| Middleware | 64 | 1,807.73 | 591.16 |
| HTML | 32 | 4,312.74 | 2,290.74 |
| Nested results | 48 | 3,088.14 | 1,042.03 |

A separate synchronous test allocated 96 successive 1 MiB Uint8Arrays, read the first and last byte of each before writing them and kept the third array alive. At return, linear memory measured 102,694,912 bytes on the development build before loop collection and 12,713,984 bytes at both `9614c55c9` and `edd912f7d`. All returned zero for the sum of initial bytes, 2 for the retained byte and 95 for the last byte. The permanent test also checks an outer frame, a weak reference and retention through a snapshot.

The compiler checks allocation pressure at statement loop headers in synchronous functions containing a call, constructor or object or array allocation and at most 1,024 local slots. The current invocation must have grown the heap by at least 8 MiB. The allocation budget between partial collections is the larger of 8 MiB and half the previously used span of linear memory. Reused blocks count toward the budget. A partial collection traces the current receiver, locals, globals and all allocations older than the current invocation. This protects callers' Wasm operands at the cost of retaining some dead objects. Weak edges stay strong until a full job checkpoint. Collection reuses blocks and cannot shrink the Wasm memory.

At `646e0b6c3` the Fibonacci and sum programs above compiled to 474,925 and 471,852 bytes. The compiler can omit Unicode, RegExp, time zone and locale services for a restricted instruction set across every linked function. The embedded module `let n=0;export function count(s){return (++n)+":"+s}` decreased from 1,926,684 bytes on the initial embedding build to 480,859 bytes. A module using Intl.NumberFormat retained its tables and changed from 1,927,080 to 1,927,209 bytes. Scripts that expose global properties to the embedding host retain all services.

### Scalar code size and comparison branches

On 2026-12-14 I compared Linux x64 release builds at `61fb2cd89` and `0783c126f` on the two scripts above. The compiler scans every body and omits the Intl services for scalar code without property reads or indirect source access. It keeps the shared runtime ABI. The two build columns give median process CPU time in milliseconds across seven `build/scriptw-compiler build wasi -` runs and three `wtime-aot --backend x64` runs per revision. I alternated the order and checked each Wasm file for determinism. The hello example remained 141 bytes. A nested call to `new Intl.NumberFormat("de-DE").format(12345)` produced identical 1,920,554-byte modules and printed `12.345` on both revisions.

| Program | Wasm bytes before / after | ELF bytes before / after | JS to Wasm (ms) | Wasm to x64 (ms) |
| --- | ---: | ---: | ---: | ---: |
| Fibonacci | 1,920,587 / 817,794 | 2,473,992 / 1,273,736 | 14.45 / 10.89 | 330.36 / 293.56 |
| Sum | 1,917,561 / 814,728 | 2,468,064 / 1,263,640 | 15.14 / 11.12 | 333.29 / 300.05 |

An intermediate build omitting Intl alone slowed the sum loop by 21% in a paired comparison. The loop still called the Boolean conversion helper twice per iteration. The final change negates the comparison result directly, preserving the behavior of comparisons with NaN. Across 24 fresh process pairs, median CPU time including launch fell from 71.41 to 38.61 ms for the sum and 23.87 to 22.88 ms for Fibonacci. Each pair used the same logical CPU, rotating over 16 CPUs with alternating launch order. Every run printed `49999995000000` or `832040` respectively.

### Dispatch across prepared alternatives

On 2026-12-14, Linux x64 release builds at `bd63fabba` and `7f36a3229` compiled one function with three indexed reads from a literal array of decimal strings from zero through N−1. It passed the text `return A+B+C` to `Function`, using the three selected values for A, B and C. Three nested loops visited every triple once. Each native executable printed the expected sum of 3 × N³ × (N−1) / 2. Compilation used `build/scriptw-compiler build wasi -` and `wtime-aot --backend x64 --baseline`. Each time below is the median CPU time in milliseconds of 11 fresh launches including startup.

| Combinations | Linear search | Hash groups | Wasm bytes before | Wasm bytes after |
| ---: | ---: | ---: | ---: | ---: |
| 216 | 2.09 | 1.76 | 2,008,935 | 2,009,212 |
| 1,728 | 20.10 | 3.99 | 2,611,097 | 2,612,207 |

At sites with at least 24 guarded, single-string alternatives, the compiler groups candidates using the same hash as Map and Set. Exact equality checks still decide which body can execute. A separate attempt to raise the combination limit alone exceeded the native compiler's value pool on the three-property object test. Sharing temporary locals across mutually exclusive alternatives and reserving saved stack pointers only for active try blocks let it compile.

### Archived edge examples

On 2026-12-13 (commit `cd82ae20f`) and 2026-12-14 (commit `90b3a4b67`) the six execution fixtures from `crates/scriptw-cli/tests/fixtures/edge_rendering/portable-manifest.json` at `f5d970a78` produced byte-identical expected stdout under both native Wasm and Node.js v24.19.0. Compilation used `build/scriptw-compiler build wasi -` followed by `wtime-aot --backend x64`. Each value is the median CPU time in milliseconds of seven fresh launches per engine, alternating execution order. These timings include startup. The machine was under load, so wall time and the retired embedding benchmarks are not directly comparable.

| Example | `cd82ae20f` | `90b3a4b67` | Node.js alongside `90b3a4b67` | Wasm bytes at `90b3a4b67` |
| --- | ---: | ---: | ---: | ---: |
| JSON API | 2.70 | 2.54 | 33.35 | 1,933,770 |
| Router | 2.36 | 2.28 | 33.58 | 1,931,705 |
| Query | 3.22 | 3.17 | 33.23 | 1,933,336 |
| Middleware | 2.20 | 2.22 | 31.21 | 1,931,241 |
| HTML | 4.36 | 4.52 | 34.11 | 1,931,987 |
| Nested result | 3.26 | 3.20 | 32.97 | 1,934,695 |

On 2026-12-14 at `63a77cf02` all six fixtures again matched the archived stdout on both engines. In the same order, median CPU times were 2.49, 2.16, 3.13, 2.19, 4.25 and 3.25 ms for precompiled commands and 33.34, 31.83, 31.98, 31.47, 32.10 and 31.83 ms for Node.js. The Wasm modules ranged from 1,931,642 to 1,935,096 bytes. These measurements cover fresh launches, excluding compilation and linking.

At `0783c126f` on 2026-12-14, all six archived outputs matched again. Under the same seven-launch protocol, precompiled commands used 2.46, 2.20, 3.20, 2.16, 4.34 and 3.07 ms of median CPU time. Node.js used 33.13, 30.91, 31.66, 31.62, 32.84 and 31.25 ms. All six exercise object properties and retained the locale tables.

### Heap and collection measurements

A local Node.js v24.19.0 WASI run on Linux x64 compared `458754fce` with `c503b79e6`. Twelve successive jobs each allocated 6,000 objects, kept one object through a closure in a Map, and requested a host collection when available. The final exported memory size fell from 31,260,672 to 6,094,848 bytes. Both runs printed `72078 3000 3011`. This measures the size of Wasm memory at exit. Process RSS and peak live data were not measured.

On 2026-12-13, twelve Promise jobs each allocated a 9 MiB Uint8Array, checked its first and last bytes for zero, wrote sentinels and retained a separate 512-byte view. The sum of the initial bytes was zero and the retained values summed to 78. On Node.js v24.19.0 WASI the final memory size fell from 115,212,288 bytes at `beb277273` to 11,665,408 bytes at `cafa41640`. Both release builds used automatic collection. The collector now preserves large blocks and counts reuse toward the next job's allocation threshold. Long synchronous calls still have no collection point.

On a chain of 16,000 object keys, the median CPU time of three interleaved launches of precompiled x64 programs fell from 2,290.90 ms at `7c05fed33` to 10.22 ms at `88fa13416`. Node.js v24.19.0 took 48.83 ms including startup. Elapsed medians on the shared machine were 6,744.32, 73.30 and 206.76 ms respectively. The loop inserted a new object for each key in a WeakMap, retrieved the next key, then walked from the head to the first missing key. Each run counted 16,001 objects. This workload stresses identity lookup. Small collections still use linear search.

### Replaying previously unsupported source

On 2026-12-14 each revision ran the 2,394 files that had at least one unsupported execution in the full `5dbf00885` report. The native x64 baseline runner executed both applicable modes, for 3,779 executions per revision. Starting with `4b96b564b`, the harness runs as a separate script. The table measures the same file selection each time.

| Revision | Output | Passed | Failed | Unsupported |
| --- | --- | ---: | ---: | ---: |
| `57507be4c` | `us232` | 3,280 | 121 | 378 |
| `8b448eed3` | `us243` | 3,514 | 3 | 262 |
| `4b6bc6b92` | `us250` | 3,608 | 3 | 168 |
| `90b3a4b67` | `us253` | 3,656 | 1 | 122 |

Run from the frozen build directory with the earlier full report in its parent. Replace `us250` with the corresponding output name. Passing the file list inside Python avoids the shell argument length limit.

```sh
python3 - <<'PY'
import json,sys,runpy
data=json.load(open('../test262-5dbf00885.json'))
files=sorted({x.rsplit(" [",1)[0] for x in data["unsupported_cases"]})
assert all("," not in name for name in files)
sys.argv=["scripts/run_test262.py","--paths",",".join(files),"--both-modes","--jobs","4","--timeout","15","--json","../us250.json"]
runpy.run_path(sys.argv[0],run_name="__main__")
PY
```

### Replaying the full run at `e0fc24513`

Each row covers all files with at least one failure or at least one unsupported case in the specified input report. Both applicable modes are included even when only one failed. Selections overlap. Runs used the native x64 baseline runner and the same pinned revision as the full runs.

| Revision | Date | Input | Selection | Output | Files | Executions | Passed | Failed | Unsupported |
| --- | --- | --- | --- | --- | ---: | ---: | ---: | ---: | ---: |
| `8dadbb91b` | 2026-12-14 | `test262-e0fc24513` | failures | `fail257` | 240 | 457 | 450 | 7 | 0 |
| `0b82a0783` | 2026-12-14 | `test262-e0fc24513` | failures | `fail258` | 240 | 457 | 454 | 3 | 0 |
| `8dadbb91b` | 2026-12-14 | `test262-e0fc24513` | unsupported | `us257` | 2,499 | 3,922 | 3,813 | 1 | 108 |
| `fb0829421` | 2026-12-14 | `us257` | unsupported | `smallus260` | 55 | 108 | 0 | 0 | 108 |
| `81dd4c6f5` | 2026-12-14 | `test262-e0fc24513` | unsupported | `us259` | 2,499 | 3,922 | 3,813 | 1 | 108 |
| `784caa0f8` | 2026-12-14 | `us257` | unsupported | `smallus261` | 55 | 108 | 11 | 0 | 97 |
| `66fe7c40e` | 2026-12-14 | `smallus261` | unsupported | `smallus264` | 49 | 97 | 6 | 0 | 91 |
| `5fe16e60b` | 2026-12-14 | `smallus264` | unsupported | `smallus265` | 46 | 91 | 8 | 0 | 83 |
| `059b9355d` | 2026-12-14 | `smallus265` | unsupported | `smallus267` | 42 | 83 | 8 | 0 | 75 |
| `021570857` | 2026-12-14 | `test262-e0fc24513` | unsupported | `us268` | 2,499 | 3,922 | 3,847 | 1 | 74 |
| `8ade9e7bc` | 2026-12-14 | `smallus267` | unsupported | `smallus270` | 38 | 75 | 3 | 0 | 72 |
| `746420422` | 2026-12-14 | `smallus270` | unsupported | `smallus273` | 36 | 72 | 6 | 0 | 66 |
| `7f36a3229` | 2026-12-14 | `smallus273` | unsupported | `smallus279` | 33 | 66 | 10 | 0 | 56 |
| `0f0675c38` | 2026-12-14 | `test262-e0fc24513` | failures | `fail280` | 240 | 457 | 454 | 3 | 0 |
| `45d32ec5f` | 2026-12-14 | `smallus279` | unsupported | `smallus281` | 28 | 56 | 2 | 0 | 54 |
| `bd65b92eb` | 2026-12-14 | `smallus281` | unsupported | `smallus286` | 27 | 54 | 0 | 0 | 54 |
| `3ffd3f3dc` | 2026-12-14 | `test262-e0fc24513` | unsupported | `us285` | 2,499 | 3,922 | 3,867 | 1 | 54 |
| `63a77cf02` | 2026-12-14 | `smallus281` | unsupported | `smallus287` | 27 | 54 | 0 | 0 | 54 |
| `61fb2cd89` | 2026-12-14 | `smallus281` | unsupported | `smallus289` | 27 | 54 | 0 | 0 | 54 |
| `0783c126f` | 2026-12-14 | `smallus281` | unsupported | `smallus291` | 27 | 54 | 0 | 0 | 54 |

Use the earlier replay command with the input and output filenames from each row, adding the `.json` extension. For failures, replace the `files` line with the following expression.

```python
files=sorted({x["test"].rsplit(" [",1)[0] for x in data["failures"]})
```

### Full run at `e0fc24513`

The full pinned Test262 run at `e0fc24513` finished on 2026-12-14. The frozen compiler ran 53,616 files in 8,980 seconds with a 10-second timeout per stage. Of 102,994 executions, **98,624 passed, 448 failed and 3,922 explicitly reported unsupported dynamic evaluation**. That is 3,315 more passes than at `5dbf00885`. Failures included 218 Atomics executions, 41 missing early errors and one runtime timeout. The unsupported count grew by 143 as more cases reached dynamic source evaluation, including 72 ShadowRealm executions and 64 eval-code executions. This run predates prepared strings, cooperative agents and subsequent class, parser and runtime changes.

```sh
ulimit -c 0
mkdir -p "$TMPDIR/test262-e0fc24513"
export TMPDIR="$TMPDIR/test262-e0fc24513"
python3 scripts/run_test262.py --paths . --both-modes --jobs 8 --timeout 10 --json results.json >report 2>progress
```

### Full run at `5dbf00885`

The frozen compiler ran 53,616 files in 6,207 seconds. Of 102,994 executions, **95,309 passed, 3,906 failed and 3,779 explicitly reported unsupported dynamic evaluation**. That is 4,616 more passes than at `75e76701c`. Failures included 41 runtime timeouts, 438 missing early errors and no Wasm validation failures. The largest groups were `intl402/DateTimeFormat` (482 failures), `language/expressions` (405) and `staging/sm` (273). This run predates subsequent locale, Math, syntax, reflection, collection, tail-call and source compilation changes.

```sh
ulimit -c 0
export TMPDIR="$PWD/tmp"
python3 scripts/run_test262.py --paths . --both-modes --jobs 8 --timeout 3 --json results.json >report 2>progress
```

### Full run at `75e76701c`

The frozen compiler ran 53,616 files in 4,768 seconds. Of 102,994 executions, **90,693 passed, 8,534 failed and 3,767 explicitly reported unsupported dynamic evaluation**. That is 3,573 more passes than at `1f6fe7cfb`. Failures included 17 runtime timeouts, 438 missing early errors and no Wasm validation failures. The largest groups were `intl402/Temporal` (2,788 failures), `intl402/NumberFormat` (500) and `intl402/DateTimeFormat` (488). This run predates the later class, Uint8Array, calendar, named time zone and locale changes.

```sh
ulimit -c 0
export TMPDIR="$PWD/tmp"
python3 scripts/run_test262.py --paths . --both-modes --jobs 8 --timeout 3 --json results.json >report 2>progress
```

### Full run at `1f6fe7cfb`

The frozen compiler ran 53,616 files in 3,734 seconds. Of 102,994 executions, **87,120 passed, 12,182 failed and 3,692 explicitly reported unsupported dynamic evaluation**. That is 6,703 more passes than at `b98e7057e`. Failures included 16 runtime timeouts, 615 missing early errors and no Wasm validation failures. The largest groups were `intl402/Temporal` (2,788 failures) and `language/expressions/dynamic-import` (1,181). This run predates the template, string, error, resource and module changes below.

```sh
ulimit -c 0
export TMPDIR="$PWD/tmp"
python3 scripts/run_test262.py --paths . --both-modes --jobs 8 --timeout 3 --json results.json >report 2>progress
```

### Full run at `b98e7057e`

The frozen compiler ran 53,616 files in 2,696 seconds. Of 102,994 executions, **80,417 passed, 18,904 failed and 3,673 explicitly reported unsupported dynamic evaluation**. That is 11,721 more passes than at `6fabed4fd`. The failures include 23 runtime timeouts, 1,383 missing early errors and 0 Wasm validation failures. The largest groups were `intl402/Temporal` (3,922 failures) and `built-ins/RegExp` (3,198). This run includes the ISO Temporal, Date and Promise changes and predates the RegExp and identifier work.

```sh
ulimit -c 0
export TMPDIR="$PWD/tmp"
python3 scripts/run_test262.py --paths . --both-modes --jobs 8 --timeout 3 --json results.json >report 2>progress
```

### Full run at `6fabed4fd`

The frozen compiler ran 53,616 files in 1,681 seconds. Of 102,994 executions, **68,696 passed, 30,627 failed and 3,671 explicitly reported unsupported dynamic evaluation**. That is 17,525 more passes than at `f854dd815`. There were 42 runtime timeouts, 1,383 missing early errors and no Wasm validation failures. The largest failure groups were Temporal (13,268 across `built-ins` and `intl402`) and `built-ins/RegExp` (3,198). The run predates the Date and Temporal implementations below.

```sh
ulimit -c 0
export TMPDIR="$PWD/tmp"
python3 scripts/run_test262.py --paths . --both-modes --jobs 8 --timeout 3 --json results.json >report 2>progress
```

### Full run at `f854dd815`

The frozen compiler ran 53,616 files in 2,463 seconds. Of 102,994 executions, **51,171 passed, 48,182 failed and 3,641 explicitly reported unsupported dynamic evaluation**. That is 9,355 more passes than at `5948b5da9`. The failures include 81 runtime timeouts, eight Wasm validation failures and 1,412 missing early errors. Temporal accounts for 13,268 failures across `built-ins` and `intl402`.

```sh
ulimit -c 0
export TMPDIR="$PWD/tmp"
python3 scripts/run_test262.py --paths . --both-modes --jobs 8 --timeout 3 --json results.json >report 2>progress
```

### Targeted runs after `f854dd815`

These results cover later commits. The eight validation failures all came from `yield` in computed class field names. The replay used the full report saved as `build/test262-f854dd815.json`. The `Reflect.set` tests follow the pinned receiver rules, including a case where Node.js v24.19.0 coerces a value that the pinned tests require leaving untouched. For Date setters whose arguments mutate the receiver, the compiler follows the pinned order of coercion and field access, which also differs from that Node.js version.

| Revision | Completed | Selection | Files | Executions | Passed | Failed | Unsupported |
| --- | --- | --- | ---: | ---: | ---: | ---: | ---: |
| `aedf1ade2` | 2026-12-13 | Synchronous generators and yield | 703 | 1,347 | 1,301 | 0 | 46 |
| `19d77bd12` | 2026-12-13 | Async generators | 995 | 1,944 | 1,909 | 0 | 35 |
| `19d77bd12` | 2026-12-13 | Async functions and await | 207 | 374 | 359 | 0 | 15 |
| `85c3b467d` | 2026-12-13 | for…of | 751 | 1,442 | 1,412 | 7 | 23 |
| `2ac082fb5` | 2026-12-13 | for await…of | 1,234 | 2,431 | 2,431 | 0 | 0 |
| `cc353f62f` | 2026-12-13 | Arguments and with | 444 | 642 | 618 | 2 | 22 |
| `2bfff781c` | 2026-12-13 | Map, Set, WeakMap and WeakSet | 813 | 1,620 | 1,608 | 0 | 12 |
| `8a684e619` | 2026-12-13 | Object and Reflect defineProperty | 1,143 | 2,274 | 2,214 | 54 | 6 |
| `ad06dc645` | 2026-12-13 | Class element syntax | 502 | 1,004 | 1,004 | 0 | 0 |
| `ad06dc645` | 2026-12-13 | All AOT errors at f854dd815 | 4 | 8 | 8 | 0 | 0 |
| `a2bfc025f` | 2026-12-13 | WeakRef, BigInt views and typed array internals | 406 | 786 | 770 | 2 | 14 |
| `a2bfc025f` | 2026-12-13 | Typed array slice and subarray | 159 | 318 | 304 | 0 | 14 |
| `cc353f62f` | 2026-12-13 | TypedArray | 1,453 | 2,890 | 886 | 1,806 | 198 |
| `e616987bb` | 2026-12-13 | TypedArray | 1,453 | 2,890 | 2,282 | 410 | 198 |
| `93e937cce` | 2026-12-13 | TypedArray | 1,453 | 2,890 | 2,686 | 6 | 198 |
| `e42baeeb7` | 2026-12-13 | TypedArray | 1,453 | 2,890 | 2,692 | 0 | 198 |
| `e42baeeb7` | 2026-12-13 | Array.prototype | 2,812 | 5,585 | 2,365 | 3,078 | 142 |
| `ee89643f0` | 2026-12-13 | Array.prototype | 2,812 | 5,585 | 4,706 | 737 | 142 |
| `503c3ab8c` | 2026-12-13 | Array copying and unscopables | 274 | 547 | 521 | 14 | 12 |
| `229ee18a6` | 2026-12-13 | Array copies, callbacks and propertyIsEnumerable | 1,056 | 2,097 | 2,055 | 0 | 42 |
| `dc8df8818` | 2026-12-13 | Array and TypedArray sorting | 123 | 245 | 229 | 0 | 16 |
| `dc8df8818` | 2026-12-13 | Array length, indexOf and lastIndexOf | 430 | 858 | 814 | 30 | 14 |
| `a1869ef1a` | 2026-12-13 | Array.prototype | 2,812 | 5,585 | 5,411 | 32 | 142 |
| `a1869ef1a` | 2026-12-13 | Array length, indexOf and lastIndexOf | 430 | 858 | 844 | 0 | 14 |
| `a1869ef1a` | 2026-12-13 | TypedArray | 1,453 | 2,890 | 2,692 | 0 | 198 |
| `76b9a5fc8` | 2026-12-13 | Array.prototype.flat and flatMap | 43 | 85 | 85 | 0 | 0 |
| `76b9a5fc8` | 2026-12-13 | Object and Array string tags, unbound array methods | 53 | 106 | 76 | 28 | 2 |
| `a960591a3` | 2026-12-13 | Object and Array string tags, unbound array methods | 53 | 106 | 104 | 0 | 2 |
| `a960591a3` | 2026-12-13 | Array.prototype | 2,812 | 5,585 | 5,443 | 0 | 142 |
| `a960591a3` | 2026-12-13 | Iterator | 654 | 1,308 | 36 | 1,266 | 6 |
| `4da76260a` | 2026-12-13 | Iterator.from, constructor and prototype | 37 | 74 | 74 | 0 | 0 |
| `4da76260a` | 2026-12-13 | Iterator.from and eager consumers | 254 | 508 | 508 | 0 | 0 |
| `db1a16928` | 2026-12-13 | Lazy Iterator helpers and concat | 294 | 588 | 588 | 0 | 0 |
| `6fabed4fd` | 2026-12-13 | Iterator | 654 | 1,308 | 1,302 | 0 | 6 |
| `6fabed4fd` | 2026-12-13 | Date, including Annex B | 618 | 1,236 | 154 | 1,076 | 6 |
| `7dddafd54` | 2026-12-13 | Date, including Annex B | 618 | 1,236 | 1,206 | 24 | 6 |
| `b24c2d78a` | 2026-12-13 | Instant construction and conversion | 47 | 94 | 94 | 0 | 0 |
| `b24c2d78a` | 2026-12-13 | Instant rounding, comparison, parsing and formatting | 198 | 396 | 384 | 12 | 0 |
| `beae8011a` | 2026-12-13 | ISO zoned getters and Instant conversions | 127 | 254 | 240 | 14 | 0 |
| `beae8011a` | 2026-12-13 | Instant rounding, comparison, parsing and formatting | 198 | 396 | 390 | 6 | 0 |
| `beae8011a` | 2026-12-13 | Duration and Instant addition and subtraction | 595 | 1,190 | 16 | 1,174 | 0 |
| `ef13e80e3` | 2026-12-13 | Duration and Instant addition and subtraction | 595 | 1,190 | 422 | 768 | 0 |
| `ef13e80e3` | 2026-12-13 | Instant rounding, comparison, parsing and formatting | 198 | 396 | 394 | 2 | 0 |
| `7ba013da0` | 2026-12-13 | Duration and Instant addition and subtraction | 595 | 1,190 | 632 | 558 | 0 |
| `9762c8745` | 2026-12-13 | Duration and Instant addition and subtraction | 595 | 1,190 | 762 | 428 | 0 |
| `53dfb45ab` | 2026-12-13 | Duration and Instant addition and subtraction | 595 | 1,190 | 922 | 268 | 0 |
| `53dfb45ab` | 2026-12-13 | PlainDate, PlainDateTime and PlainTime | 1,918 | 3,836 | 36 | 3,800 | 0 |
| `4824886b7` | 2026-12-13 | PlainDate, PlainDateTime and PlainTime | 1,918 | 3,836 | 1,544 | 2,292 | 0 |
| `4824886b7` | 2026-12-13 | ISO zoned getters and Instant conversions | 127 | 254 | 252 | 2 | 0 |
| `4824886b7` | 2026-12-13 | Instant rounding, comparison, parsing and formatting | 198 | 396 | 396 | 0 | 0 |
| `4824886b7` | 2026-12-13 | Duration and Instant addition and subtraction | 595 | 1,190 | 948 | 242 | 0 |
| `4824886b7` | 2026-12-13 | Date, including Annex B | 618 | 1,236 | 1,222 | 8 | 6 |
| `4824886b7` | 2026-12-13 | PlainDate, PlainDateTime and PlainTime addition and subtraction | 225 | 450 | 36 | 414 | 0 |
| `c6dd9738a` | 2026-12-13 | PlainDate, PlainDateTime and PlainTime addition and subtraction | 225 | 450 | 450 | 0 | 0 |
| `c6dd9738a` | 2026-12-13 | ISO zoned getters and Instant conversions | 127 | 254 | 254 | 0 | 0 |
| `a436da51d` | 2026-12-13 | Plain conversions and comparisons | 420 | 840 | 772 | 68 | 0 |
| `a436da51d` | 2026-12-13 | Temporal since and until across five types | 857 | 1,714 | 52 | 1,662 | 0 |
| `45563d122` | 2026-12-13 | Temporal since and until across five types | 857 | 1,714 | 1,324 | 390 | 0 |
| `45563d122` | 2026-12-13 | Duration and Instant addition and subtraction | 595 | 1,190 | 948 | 242 | 0 |
| `1f2748208` | 2026-12-13 | Plain conversions and comparisons | 420 | 840 | 828 | 12 | 0 |
| `1f2748208` | 2026-12-13 | Instant rounding, comparison, parsing and formatting | 198 | 396 | 396 | 0 | 0 |
| `fe5fd3064` | 2026-12-13 | Plain rounding and formatting | 194 | 388 | 388 | 0 | 0 |
| `05b977066` | 2026-12-13 | Plain conversions and comparisons | 420 | 840 | 840 | 0 | 0 |
| `05b977066` | 2026-12-13 | PlainMonthDay and PlainYearMonth | 708 | 1,416 | 902 | 514 | 0 |
| `05b977066` | 2026-12-13 | Plain rounding and formatting | 194 | 388 | 388 | 0 | 0 |
| `05b977066` | 2026-12-13 | PlainDate, PlainDateTime and PlainTime addition and subtraction | 225 | 450 | 450 | 0 | 0 |
| `05b977066` | 2026-12-13 | ISO zoned getters and Instant conversions | 127 | 254 | 254 | 0 | 0 |
| `7174e43f2` | 2026-12-13 | PlainMonthDay and PlainYearMonth | 708 | 1,416 | 1,312 | 104 | 0 |
| `8c67ae0e6` | 2026-12-13 | Plain field, calendar and clock updates | 226 | 452 | 448 | 4 | 0 |
| `8c67ae0e6` | 2026-12-13 | Plain conversions and comparisons | 420 | 840 | 840 | 0 | 0 |
| `32c2e9ab1` | 2026-12-13 | Temporal.Now | 66 | 132 | 132 | 0 | 0 |
| `32c2e9ab1` | 2026-12-13 | Plain field, calendar and clock updates | 226 | 452 | 452 | 0 | 0 |
| `03c1b5eed` | 2026-12-13 | PlainMonthDay and PlainYearMonth | 708 | 1,416 | 1,412 | 4 | 0 |
| `e07361cb4` | 2026-12-13 | PlainMonthDay and PlainYearMonth | 708 | 1,416 | 1,416 | 0 | 0 |
| `e07361cb4` | 2026-12-13 | Duration and Instant addition and subtraction | 595 | 1,190 | 1,008 | 182 | 0 |
| `3ba522680` | 2026-12-13 | Duration rounding | 126 | 252 | 224 | 28 | 0 |
| `bb7e779e4` | 2026-12-13 | Number decimal formatting | 48 | 96 | 30 | 66 | 0 |
| `b391e9aac` | 2026-12-13 | Number decimal formatting | 48 | 96 | 96 | 0 | 0 |
| `b391e9aac` | 2026-12-13 | Duration and Instant addition and subtraction | 595 | 1,190 | 1,190 | 0 | 0 |
| `b256cf602` | 2026-12-13 | Temporal differences across five types | 857 | 1,714 | 1,672 | 42 | 0 |
| `b256cf602` | 2026-12-13 | ZonedDateTime | 901 | 1,802 | 872 | 930 | 0 |
| `f778ac1ff` | 2026-12-13 | ZonedDateTime | 901 | 1,802 | 1,618 | 184 | 0 |
| `69660847c` | 2026-12-13 | ZonedDateTime | 901 | 1,802 | 1,744 | 58 | 0 |
| `69660847c` | 2026-12-13 | Temporal differences across five types | 857 | 1,714 | 1,714 | 0 | 0 |
| `a86e0c14f` | 2026-12-13 | All built-ins/Temporal | 4,605 | 9,210 | 9,144 | 66 | 0 |
| `d45318381` | 2026-12-13 | Promise and AggregateError | 757 | 1,508 | 1,414 | 88 | 6 |
| `0d17edf67` | 2026-12-13 | PlainDate and PlainDateTime toZonedDateTime | 75 | 150 | 150 | 0 | 0 |
| `0d17edf67` | 2026-12-13 | All built-ins/Temporal | 4,605 | 9,210 | 9,210 | 0 | 0 |
| `b98e7057e` | 2026-12-13 | Promise and AggregateError | 757 | 1,508 | 1,502 | 0 | 6 |
| `e11707259` | 2026-12-13 | RegExp metadata, test and escaping | 202 | 404 | 304 | 90 | 10 |
| `8f30eb105` | 2026-12-13 | RegExp and String matching and search | 451 | 902 | 752 | 138 | 12 |
| `6d13ac8fa` | 2026-12-13 | RegExp and String matching and search | 451 | 902 | 882 | 8 | 12 |
| `6d13ac8fa` | 2026-12-13 | Date, including Annex B | 618 | 1,236 | 1,230 | 0 | 6 |
| `963abb7d4` | 2026-12-13 | Seven Unicode property files | 7 | 14 | 0 | 14 | 0 |
| `012e99542` | 2026-12-13 | Seven Unicode property files | 7 | 14 | 14 | 0 | 0 |
| `012e99542` | 2026-12-13 | Function apply, bind and Reflect calls | 167 | 326 | 217 | 46 | 63 |
| `86fa76b13` | 2026-12-13 | RegExp Unicode property escapes | 613 | 1,226 | 1,178 | 48 | 0 |
| `098d70192` | 2026-12-13 | Function apply, bind and Reflect calls | 167 | 326 | 263 | 0 | 63 |
| `098d70192` | 2026-12-13 | RegExp and String matching and search | 451 | 902 | 890 | 0 | 12 |
| `ec2a57049` | 2026-12-13 | String and RegExp split and matchAll | 232 | 464 | 456 | 3 | 5 |
| `524615852` | 2026-12-13 | String and RegExp split and matchAll | 232 | 464 | 458 | 0 | 6 |
| `b9059151f` | 2026-12-13 | String and RegExp replacements | 170 | 336 | 81 | 251 | 4 |
| `f16e9385a` | 2026-12-13 | RegExp Unicode property escapes | 613 | 1,226 | 1,226 | 0 | 0 |
| `0c4ba6f56` | 2026-12-13 | String and RegExp replacements | 170 | 336 | 332 | 0 | 4 |
| `0c4ba6f56` | 2026-12-13 | JavaScript identifiers | 268 | 535 | 521 | 14 | 0 |
| `0c4ba6f56` | 2026-12-13 | RegExp literals, names, modifiers and Unicode sets | 460 | 920 | 442 | 432 | 46 |
| `5af0d5c15` | 2026-12-13 | JavaScript identifiers | 268 | 535 | 535 | 0 | 0 |
| `351741290` | 2026-12-13 | RegExp literals, names, modifiers and Unicode sets | 460 | 920 | 774 | 100 | 46 |
| `8a6514faa` | 2026-12-13 | RegExp literals, names, modifiers and Unicode sets | 460 | 920 | 802 | 72 | 46 |
| `ba0cdd158` | 2026-12-13 | RegExp literals, names, modifiers and Unicode sets | 460 | 920 | 806 | 68 | 46 |
| `985166757` | 2026-12-13 | RegExp literals, names, modifiers and Unicode sets | 460 | 920 | 872 | 2 | 46 |
| `985166757` | 2026-12-13 | Lookbehind and named captures | 18 | 36 | 0 | 36 | 0 |
| `a763fa324` | 2026-12-13 | RegExp literals, names, modifiers and Unicode sets | 460 | 920 | 874 | 0 | 46 |
| `a763fa324` | 2026-12-13 | Lookbehind and named captures | 18 | 36 | 36 | 0 | 0 |
| `a763fa324` | 2026-12-13 | RegExp built-ins and literals | 2,119 | 4,236 | 4,106 | 66 | 64 |
| `a763fa324` | 2026-12-13 | Top-level RegExp files | 488 | 976 | 904 | 66 | 6 |
| `7c86c697d` | 2026-12-13 | Top-level RegExp files | 488 | 976 | 970 | 0 | 6 |
| `6b37e4626` | 2026-12-13 | RegExp built-ins and literals | 2,119 | 4,236 | 4,172 | 0 | 64 |
| `6b37e4626` | 2026-12-13 | Temporal Gregorian, Buddhist, Japanese and ROC filenames | 448 | 896 | 0 | 896 | 0 |
| `3e6180f3c` | 2026-12-13 | Temporal Gregorian, Buddhist, Japanese and ROC filenames | 448 | 896 | 670 | 226 | 0 |
| `056f6a84d` | 2026-12-13 | Temporal Gregorian, Buddhist, Japanese and ROC filenames | 448 | 896 | 846 | 50 | 0 |
| `cadcd0ac1` | 2026-12-13 | Temporal Gregorian, Buddhist, Japanese and ROC filenames | 448 | 896 | 894 | 2 | 0 |
| `264a2e831` | 2026-12-13 | Temporal Gregorian, Buddhist, Japanese and ROC filenames | 448 | 896 | 894 | 2 | 0 |
| `264a2e831` | 2026-12-13 | All built-ins/Temporal | 4,605 | 9,210 | 9,200 | 10 | 0 |
| `264a2e831` | 2026-12-13 | All Atomics | 389 | 778 | 0 | 778 | 0 |
| `c415d457d` | 2026-12-13 | All Atomics | 389 | 778 | 370 | 408 | 0 |
| `cc75b5125` | 2026-12-13 | All Atomics | 389 | 778 | 554 | 224 | 0 |
| `cc75b5125` | 2026-12-13 | Function.prototype.toString | 80 | 160 | 14 | 136 | 10 |
| `74ddf3693` | 2026-12-13 | All built-ins/Temporal | 4,605 | 9,210 | 9,210 | 0 | 0 |
| `74ddf3693` | 2026-12-13 | Temporal Gregorian, Buddhist, Japanese and ROC filenames | 448 | 896 | 894 | 2 | 0 |
| `bf43aee7e` | 2026-12-13 | Function.prototype.toString | 80 | 160 | 146 | 4 | 10 |
| `2b01c6b66` | 2026-12-13 | Function.prototype.toString | 80 | 160 | 148 | 2 | 10 |
| `2b01c6b66` | 2026-12-13 | Annex B String, escapes and URI codecs | 319 | 638 | 170 | 468 | 0 |
| `406d16f69` | 2026-12-13 | Function.prototype.toString | 80 | 160 | 150 | 0 | 10 |
| `9b757c76d` | 2026-12-13 | Annex B String, escapes and URI codecs | 319 | 638 | 416 | 222 | 0 |
| `9b757c76d` | 2026-12-13 | String and Annex B String | 1,334 | 2,665 | 2,055 | 576 | 34 |
| `3359da21e` | 2026-12-13 | Annex B String, escapes and URI codecs | 319 | 638 | 626 | 12 | 0 |
| `3359da21e` | 2026-12-13 | IsHTMLDDA files | 42 | 84 | 28 | 56 | 0 |
| `7cef0fe9d` | 2026-12-13 | IsHTMLDDA files | 42 | 84 | 76 | 6 | 2 |
| `7cef0fe9d` | 2026-12-13 | Annex B String, escapes and URI codecs | 319 | 638 | 638 | 0 | 0 |
| `1f6fe7cfb` | 2026-12-13 | Replay template lexer failures | 90 | 167 | 0 | 167 | 0 |
| `d422385ad` | 2026-12-13 | Replay template lexer failures | 90 | 167 | 99 | 49 | 19 |
| `d422385ad` | 2026-12-13 | Template literals, tagged templates and String.raw | 114 | 222 | 110 | 98 | 14 |
| `a24e87bfb` | 2026-12-13 | Template literals, tagged templates and String.raw | 114 | 222 | 206 | 2 | 14 |
| `2092ce81a` | 2026-12-13 | String and Annex B String | 1,334 | 2,665 | 2,465 | 166 | 34 |
| `7c607a4e4` | 2026-12-13 | Default and localized string casing | 119 | 238 | 230 | 0 | 8 |
| `bb1142ef5` | 2026-12-13 | For-in, Object.create, defineProperties and boxed strings | 1,073 | 2,114 | 2,041 | 44 | 29 |
| `2fe061818` | 2026-12-13 | For-in, Object.create, defineProperties and boxed strings | 1,073 | 2,114 | 2,085 | 0 | 29 |
| `624e14500` | 2026-12-13 | String and Annex B String | 1,334 | 2,665 | 2,631 | 0 | 34 |
| `60d2f578d` | 2026-12-13 | Error, NativeErrors, SuppressedError and AggregateError | 234 | 468 | 438 | 6 | 24 |
| `b20c37e36` | 2026-12-13 | Resource stacks, AsyncIteratorPrototype, SuppressedError and using declarations | 410 | 806 | 564 | 228 | 14 |
| `a863afcac` | 2026-12-13 | Error, NativeErrors, SuppressedError and AggregateError | 234 | 468 | 444 | 0 | 24 |
| `a863afcac` | 2026-12-13 | Resource stacks, AsyncIteratorPrototype, SuppressedError and using declarations | 410 | 806 | 787 | 5 | 14 |
| `862fb43c4` | 2026-12-13 | Dynamic import, module code and imports | 1,733 | 2,637 | 1,033 | 1,586 | 18 |
| `93a154540` | 2026-12-13 | Resource stacks, AsyncIteratorPrototype, SuppressedError and using declarations | 410 | 806 | 792 | 0 | 14 |
| `16fbf1b49` | 2026-12-13 | Dynamic import, module code and imports | 1,733 | 2,637 | 2,496 | 75 | 66 |
| `16fbf1b49` | 2026-12-13 | Deferred imports and module namespaces | 146 | 152 | 134 | 18 | 0 |
| `025e577fc` | 2026-12-13 | Import attributes, bytes and deferred namespace objects | 50 | 71 | 71 | 0 | 0 |
| `a13c56dc8` | 2026-12-13 | Deferred imports and module namespaces | 146 | 152 | 145 | 7 | 0 |
| `ce83c7332` | 2026-12-13 | Top-level await, deferred imports and module namespaces | 397 | 405 | 399 | 6 | 0 |
| `ede9de387` | 2026-12-13 | Dynamic import, module code and imports | 1,733 | 2,637 | 2,554 | 17 | 66 |
| `0c855cb18` | 2026-12-13 | Top-level await, deferred imports and module namespaces | 397 | 405 | 405 | 0 | 0 |
| `0c855cb18` | 2026-12-13 | Dynamic import, module code and imports | 1,733 | 2,637 | 2,559 | 12 | 66 |
| `522de7a4e` | 2026-12-13 | Source-phase imports, source objects and ambiguous exports | 23 | 26 | 26 | 0 | 0 |
| `522de7a4e` | 2026-12-13 | Dynamic import, module code and imports | 1,733 | 2,637 | 2,539 | 32 | 66 |
| `00cb54a0a` | 2026-12-13 | Dynamic import, module code and imports | 1,733 | 2,637 | 2,571 | 0 | 66 |
| `522de7a4e` | 2026-12-13 | Array.from, Array.of and Array.fromAsync | 158 | 308 | 53 | 251 | 4 |
| `aefed37d1` | 2026-12-13 | Array.from, Array.of and Array.fromAsync | 158 | 308 | 304 | 0 | 4 |
| `75e76701c` | 2026-12-13 | Array.from, Array.of and Array.fromAsync | 158 | 308 | 304 | 0 | 4 |
| `75e76701c` | 2026-12-13 | Array.fromAsync | 95 | 186 | 186 | 0 | 0 |
| `75e76701c` | 2026-12-13 | Seven non-ISO calendars | 605 | 1,210 | 0 | 1,210 | 0 |
| `fd6ced6c3` | 2026-12-13 | Seven non-ISO calendars | 605 | 1,210 | 1,210 | 0 | 0 |
| `25962e5da` | 2026-12-13 | Previous seven calendars and Umm al-Qura | 686 | 1,372 | 1,372 | 0 | 0 |
| `656209fb5` | 2026-12-13 | Hebrew, Chinese and Dangi | 279 | 558 | 404 | 154 | 0 |
| `c3b9d6baa` | 2026-12-13 | Hebrew, Chinese and Dangi | 279 | 558 | 536 | 22 | 0 |
| `cd64a63ab` | 2026-12-13 | Intl Temporal month-day | 90 | 180 | 86 | 94 | 0 |
| `f2d7ebfdd` | 2026-12-13 | Intl Temporal month-day | 90 | 180 | 140 | 40 | 0 |
| `f2d7ebfdd` | 2026-12-13 | Hebrew, Chinese and Dangi | 279 | 558 | 558 | 0 | 0 |
| `d4622abcb` | 2026-12-13 | Intl Temporal | 2,029 | 4,058 | 3,566 | 492 | 0 |
| `d83378a7b` | 2026-12-13 | Hebrew, Chinese and Dangi | 279 | 558 | 558 | 0 | 0 |
| `d83378a7b` | 2026-12-13 | Intl Temporal month-day | 90 | 180 | 152 | 28 | 0 |
| `78c0171d9` | 2026-12-13 | Class definitions and subclasses | 246 | 491 | 463 | 6 | 22 |
| `7a295139c` | 2026-12-13 | Class definitions and subclasses | 246 | 491 | 469 | 0 | 22 |
| `18ed33113` | 2026-12-13 | Class declarations and expressions before derived constructor work | 8,426 | 16,689 | 16,007 | 257 | 425 |
| `6357cdfdf` | 2026-12-13 | Uint8Array | 70 | 140 | 140 | 0 | 0 |
| `f5dd24a94` | 2026-12-13 | Replay of international Temporal failures at d4622abcb | 246 | 492 | 222 | 270 | 0 |
| `8fe96c3c9` | 2026-12-13 | Intl namespace and international ZonedDateTime | 649 | 1,298 | 1,138 | 160 | 0 |
| `f23db3b90` | 2026-12-13 | Non-formatting failures from the f5dd24a94 replay | 49 | 98 | 98 | 0 | 0 |
| `f23db3b90` | 2026-12-13 | Named time zone and era CI selection | 8 | 16 | 16 | 0 | 0 |
| `f5dd24a94` | 2026-12-13 | Built-in Temporal | 4,605 | 9,210 | 9,210 | 0 | 0 |
| `f23db3b90` | 2026-12-13 | International Temporal | 2,029 | 4,058 | 3,882 | 176 | 0 |
| `a432e7588` | 2026-12-13 | Locale construction and canonical tag lists | 228 | 456 | 292 | 162 | 2 |
| `e975eeec4` | 2026-12-13 | Built-in and international Temporal | 6,634 | 13,268 | 13,096 | 172 | 0 |
| `0e7afba99` | 2026-12-13 | Locale data and canonical tag lists | 228 | 456 | 448 | 6 | 2 |
| `07fe61a11` | 2026-12-13 | Collator and locale-aware string methods | 151 | 302 | 294 | 2 | 6 |
| `167ae3687` | 2026-12-13 | Locale, Collator, String, NumberFormat, Number and BigInt | 581 | 1,162 | 1,152 | 4 | 6 |
| `5dbf00885` | 2026-12-13 | Same Intl selection with compressed locale data | 581 | 1,162 | 1,152 | 4 | 6 |
| `eddb9c1b7` | 2026-12-13 | DateTimeFormat, Date and seven Temporal locale methods | 352 | 704 | 700 | 2 | 2 |
| `6ce6cf8df` | 2026-12-13 | Date and Temporal locale selection above with ListFormat | 433 | 866 | 862 | 0 | 4 |
| `0e2c2a2cb` | 2026-12-13 | Intl constructors, number, date, time, duration and locale methods | 1,259 | 2,518 | 2,504 | 0 | 14 |
| `069fb555e` | 2026-12-13 | DisplayNames | 57 | 114 | 108 | 0 | 6 |
| `3da77db8b` | 2026-12-13 | Complete intl402 subtree with Temporal and segmentation | 3,382 | 6,764 | 6,728 | 6 | 30 |
| `23d764fe2` | 2026-12-13 | Math including exact summation and Float16 rounding | 327 | 654 | 654 | 0 | 0 |
| `23d764fe2` | 2026-12-13 | Literals, assignments, arrows, objects, remainder and super references | 3,506 | 6,572 | 6,430 | 0 | 142 |
| `3c411d4db` | 2026-12-13 | Complete intl402 subtree after forwarding array locale arguments | 3,382 | 6,764 | 6,734 | 0 | 30 |
| `fd973eae6` | 2026-12-13 | Object, Proxy, Reflect, instanceof and legacy Object and Proxy cases | 4,019 | 7,992 | 7,899 | 6 | 87 |
| `e38053bcd` | 2026-12-13 | Annex B language, assignment targets, if, switch and comments | 1,401 | 1,944 | 1,351 | 22 | 571 |
| `fc67ce55f` | 2026-12-13 | Legacy RegExp, optional chains, operators, block scopes, whitespace, comments and Annex B statements | 462 | 893 | 839 | 2 | 52 |
| `458754fce` | 2026-12-13 | Function, ThrowTypeError, arguments objects and optional chaining | 824 | 1,457 | 1,138 | 2 | 317 |
| `c503b79e6` | 2026-12-13 | FinalizationRegistry, WeakRef, host GC, object sealing, revoked prototypes, optional chains and legacy RegExp | 201 | 400 | 382 | 3 | 15 |
| `7c05fed33` | 2026-12-13 | WeakMap, WeakSet, WeakRef and FinalizationRegistry | 302 | 603 | 593 | 0 | 10 |
| `6ae09386c` | 2026-12-13 | Tail-call optimization and catchable recursion limits | 36 | 36 | 33 | 0 | 3 |
| `6ae09386c` | 2026-12-13 | Map, Set, WeakMap, WeakSet and the deep weak chain | 814 | 1,622 | 1,610 | 0 | 12 |
| `b3f616148` | 2026-12-13 | Number, parseFloat, parseInt and legacy conversion cases | 470 | 940 | 934 | 0 | 6 |
| `b3f616148` | 2026-12-13 | Complete Atomics subtree with host clock and agent API | 389 | 778 | 560 | 218 | 0 |
| `e0fc24513` | 2026-12-13 | ShadowRealm, top-level await, namespaces, attributes and deferred, byte and source imports | 450 | 515 | 443 | 0 | 72 |
| `227b07a54` | 2026-12-13 | Direct and indirect non-string eval arguments | 4 | 8 | 8 | 0 | 0 |
| `227b07a54` | 2026-12-13 | Delete, property access, labels, shifts and relational comparisons | 647 | 1,235 | 1,198 | 0 | 37 |
| `83485cc93` | 2026-12-13 | Identifiers, function source text, array expressions and staging strings | 447 | 893 | 873 | 2 | 18 |
| `beb277273` | 2026-12-13 | Complete Atomics subtree with cooperative agents | 389 | 778 | 778 | 0 | 0 |
| `cafa41640` | 2026-12-13 | Global declarations, identifier resolution and new.target | 70 | 125 | 100 | 0 | 25 |
| `cafa41640` | 2026-12-13 | Async-from-sync iterator protocol and cleanup | 38 | 76 | 76 | 0 | 0 |
| `42c355cef` | 2026-12-13 | Class declarations and expressions, staging decorators and prototype retrieval | 8,572 | 16,980 | 16,489 | 2 | 489 |
| `beb277273` | 2026-12-13 | Replacement templates, callbacks and staging strings | 217 | 430 | 418 | 0 | 12 |
| `cafa41640` | 2026-12-13 | Weak collections, weak references and finalization | 302 | 603 | 593 | 0 | 10 |
| `6505c1759` | 2026-12-13 | Function reflection, arrows, RegExp execution and staging RegExp | 1,075 | 1,963 | 1,583 | 0 | 380 |
| `83dc9ef2b` | 2026-12-13 | Math builtins and staging precision checks | 357 | 714 | 714 | 0 | 0 |
| `774ab5799` | 2026-12-13 | Literal source in direct and indirect eval, including Annex B | 816 | 924 | 610 | 301 | 13 |
| `cd82ae20f` | 2026-12-13 | Selected staging, lexical declaration and loop suites | 822 | 1,606 | 1,510 | 2 | 94 |
| `cd82ae20f` | 2026-12-13 | Typed array construction and integrity checks | 405 | 804 | 774 | 0 | 30 |
| `774ab5799` | 2026-12-13 | Function and Annex B Function with literal source | 515 | 905 | 759 | 0 | 146 |
| `774ab5799` | 2026-12-13 | Annex B block declarations, statements and staging lexical environments | 215 | 239 | 232 | 4 | 3 |
| `f751403a5` | 2026-12-13 | Direct and indirect eval with caller-scope declaration instantiation | 816 | 924 | 896 | 15 | 13 |
| `306377625` | 2026-12-13 | Selected TypedArray iterators, Array searches and out-of-bounds views | 291 | 581 | 581 | 0 | 0 |
| `bcf83e478` | 2026-12-13 | ShadowRealm evaluation and async and generator constructors | 101 | 202 | 168 | 2 | 32 |
| `bcf83e478` | 2026-12-13 | Direct and indirect eval after global declaration preflight | 816 | 924 | 922 | 2 | 0 |
| `bcf83e478` | 2026-12-14 | Function and Annex B Function with cross-realm constructors | 515 | 905 | 783 | 2 | 120 |
| `57507be4c` | 2026-12-14 | Complete language and Annex B eval-code directories | 816 | 924 | 924 | 0 | 0 |
| `57507be4c` | 2026-12-14 | ShadowRealm evaluation and async and generator constructors | 101 | 202 | 170 | 0 | 32 |
| `57507be4c` | 2026-12-14 | Annex B block declarations, statements and staging lexical environments | 215 | 239 | 235 | 1 | 3 |
| `57507be4c` | 2026-12-14 | Function and Annex B Function after source coercion changes | 515 | 905 | 855 | 2 | 48 |
| `9b5adac87` | 2026-12-14 | Staging decorators and lexical environments | 37 | 45 | 44 | 1 | 0 |
| `9b5adac87` | 2026-12-14 | Function, async and generator constructors, ShadowRealm.evaluate and Date new target realm | 619 | 1,113 | 1,057 | 2 | 54 |
| `9b5adac87` | 2026-12-14 | Direct and indirect eval including all of Annex B eval-code | 816 | 924 | 924 | 0 | 0 |
| `695b77a8f` | 2026-12-14 | Complete ShadowRealm.prototype.evaluate | 37 | 74 | 74 | 0 | 0 |
| `695b77a8f` | 2026-12-14 | Direct and indirect eval after correcting nested scope lookup | 816 | 924 | 924 | 0 | 0 |
| `695b77a8f` | 2026-12-14 | Constructor and reflection selection with guarded literal argument lists | 619 | 1,113 | 1,097 | 2 | 14 |
| `8b448eed3` | 2026-12-14 | Cross-realm prototype defaults and bound new targets | 78 | 156 | 156 | 0 | 0 |
| `8b448eed3` | 2026-12-14 | All failures from the previously unsupported source replay at 57507be4c | 71 | 121 | 120 | 1 | 0 |
| `4b96b564b` | 2026-12-14 | Strict-mode staging tests after separating the host script | 51 | 95 | 81 | 0 | 14 |
| `4b96b564b` | 2026-12-14 | Complete ShadowRealm.prototype.evaluate | 37 | 74 | 74 | 0 | 0 |
| `4b96b564b` | 2026-12-14 | Direct and indirect eval including Annex B after separating the host script | 816 | 924 | 924 | 0 | 0 |
| `4b96b564b` | 2026-12-14 | Typed array change by copy, slice and subarray | 207 | 414 | 414 | 0 | 0 |
| `4b96b564b` | 2026-12-14 | Function and generator constructors, ShadowRealm.evaluate and Date new target realm | 619 | 1,113 | 1,099 | 0 | 14 |
| `87697be19` | 2026-12-14 | Strict-mode staging after tracing helper arguments | 51 | 95 | 95 | 0 | 0 |
| `87697be19` | 2026-12-14 | All staging/sm directories | 1,406 | 2,631 | 2,513 | 7 | 111 |
| `4b6bc6b92` | 2026-12-14 | Calls, tagged templates, ShadowRealm.evaluate and strict staging | 207 | 388 | 388 | 0 | 0 |
| `4b6bc6b92` | 2026-12-14 | Cross-realm prototype defaults and bound new targets | 78 | 156 | 156 | 0 | 0 |
| `897fe4fb8` | 2026-12-14 | Selected generator and expression syntax through literal loops | 5 | 8 | 8 | 0 | 0 |
| `897fe4fb8` | 2026-12-14 | Eval including Annex B, call expressions, tagged templates, ShadowRealm.evaluate and strict staging | 1,023 | 1,312 | 1,312 | 0 | 0 |
| `897fe4fb8` | 2026-12-14 | RegExp.source and expression statements before tracing assignment and pattern text | 15 | 30 | 18 | 0 | 12 |
| `897fe4fb8` | 2026-12-14 | Function and GeneratorFunction subclasses before forwarding | 9 | 18 | 4 | 0 | 14 |
| `c125e1534` | 2026-12-14 | RegExp.source and expression statements after tracing assignment and pattern text | 15 | 30 | 30 | 0 | 0 |
| `c125e1534` | 2026-12-14 | Optional chaining including the staging script | 39 | 77 | 77 | 0 | 0 |
| `c125e1534` | 2026-12-14 | Function and GeneratorFunction subclasses after forwarding | 9 | 18 | 18 | 0 | 0 |
| `90b3a4b67` | 2026-12-14 | Staging Function and global eval plus foreign bare eval | 70 | 112 | 104 | 2 | 6 |
| `a5faee8c9` | 2026-12-14 | Staging global eval and foreign eval after native callback registration | 17 | 25 | 25 | 0 | 0 |
| `a5faee8c9` | 2026-12-14 | Prepared calls, strict staging, ShadowRealm.evaluate and eval after callback registration | 1,023 | 1,312 | 1,312 | 0 | 0 |
| `99cbc8416` | 2026-12-14 | Hashbang, async and generator constructors, Function and GeneratorFunction subclasses | 102 | 181 | 181 | 0 | 0 |
| `99cbc8416` | 2026-12-14 | Calls, tagged templates, ShadowRealm.evaluate and strict staging after constructor changes | 207 | 388 | 388 | 0 | 0 |
| `99cbc8416` | 2026-12-14 | Selected staging closures and indexed strings before preparation | 9 | 14 | 0 | 0 | 14 |
| `8dadbb91b` | 2026-12-14 | Selected staging closures and indexed strings after preparation | 9 | 14 | 14 | 0 | 0 |
| `0b82a0783` | 2026-12-14 | Binding destructuring, variable statements and with | 378 | 528 | 528 | 0 | 0 |
| `0b82a0783` | 2026-12-14 | Function caller and arguments, property invariants, seal and freeze | 156 | 308 | 308 | 0 | 0 |
| `81dd4c6f5` | 2026-12-14 | Eval, call expressions, tagged templates, ShadowRealm.evaluate and strict staging after source indexing | 1,023 | 1,312 | 1,312 | 0 | 0 |
| `81dd4c6f5` | 2026-12-14 | Selected staging closures and indexed strings after indexing | 9 | 14 | 14 | 0 | 0 |
| `fb0829421` | 2026-12-14 | Eval, call expressions, tagged templates, ShadowRealm.evaluate and strict staging after joining literals | 1,023 | 1,312 | 1,312 | 0 | 0 |
| `fb0829421` | 2026-12-14 | RegExp, raw templates, function text and constructor names before guarded conversions | 6 | 11 | 0 | 0 | 11 |
| `784caa0f8` | 2026-12-14 | RegExp, raw templates, function text and constructor names with guarded conversions | 6 | 11 | 11 | 0 | 0 |
| `784caa0f8` | 2026-12-14 | Selected generator and expression syntax through loops after tracing members | 5 | 8 | 8 | 0 | 0 |
| `784caa0f8` | 2026-12-14 | Selected staging closures and indexed strings after tracing members | 9 | 14 | 14 | 0 | 0 |
| `3401c4567` | 2026-12-14 | Prepared source, calls, tagged templates, ShadowRealm.evaluate and strict staging after alias changes | 1,023 | 1,312 | 1,312 | 0 | 0 |
| `4d04cdc2c` | 2026-12-14 | Intl fallback symbols across realms | 2 | 4 | 4 | 0 | 0 |
| `4d04cdc2c` | 2026-12-14 | Constructor prototype selection and bound function realms after lexical changes | 78 | 156 | 156 | 0 | 0 |
| `66fe7c40e` | 2026-12-14 | Stored array entries used in RegExp and accessor syntax | 2 | 4 | 4 | 0 | 0 |
| `66fe7c40e` | 2026-12-14 | Staging closures and indexed strings after adding table combinations | 9 | 14 | 14 | 0 | 0 |
| `66fe7c40e` | 2026-12-14 | Selected generator and expression syntax through loops after table combinations | 5 | 8 | 8 | 0 | 0 |
| `66fe7c40e` | 2026-12-14 | Captured parameters, default arguments and replacements before call tracing | 4 | 8 | 0 | 0 | 8 |
| `0e75010c4` | 2026-12-14 | Wrapped function names, typed array constructors and spread helper syntax before list tracing | 4 | 8 | 0 | 0 | 8 |
| `4d04cdc2c` | 2026-12-14 | Prepared source, calls, tagged templates, ShadowRealm.evaluate and strict staging after realm changes | 1,023 | 1,312 | 1,312 | 0 | 0 |
| `5fe16e60b` | 2026-12-14 | Captured parameters, default arguments and replacements after call tracing | 4 | 8 | 8 | 0 | 0 |
| `059b9355d` | 2026-12-14 | Reserved words forwarded from array callbacks before indexing | 1 | 1 | 0 | 0 | 1 |
| `5fe16e60b` | 2026-12-14 | Prepared calls, tagged templates, ShadowRealm.evaluate and strict staging after call tracing | 1,023 | 1,312 | 1,312 | 0 | 0 |
| `5fe16e60b` | 2026-12-14 | RegExp, raw templates, function text and constructor names after call tracing | 6 | 11 | 11 | 0 | 0 |
| `059b9355d` | 2026-12-14 | Wrapped function names, typed array constructors and spread helper syntax after list tracing | 4 | 8 | 8 | 0 | 0 |
| `059b9355d` | 2026-12-14 | Captured parameters and fixed replacements after list tracing | 4 | 8 | 8 | 0 | 0 |
| `059b9355d` | 2026-12-14 | Selected generator and expression syntax through loops after list tracing | 5 | 8 | 8 | 0 | 0 |
| `059b9355d` | 2026-12-14 | Prepared calls, tagged templates, ShadowRealm.evaluate and strict staging after list tracing | 1,023 | 1,312 | 1,312 | 0 | 0 |
| `021570857` | 2026-12-14 | Reserved words forwarded from array callbacks after indexing | 1 | 1 | 1 | 0 | 0 |
| `021570857` | 2026-12-14 | Wrapped function names and typed array constructors after callback indexing | 4 | 8 | 8 | 0 | 0 |
| `021570857` | 2026-12-14 | Captured parameters and replacements after callback indexing | 4 | 8 | 8 | 0 | 0 |
| `021570857` | 2026-12-14 | Intl fallback symbols across realms after callback indexing | 2 | 4 | 4 | 0 | 0 |
| `021570857` | 2026-12-14 | Prepared calls, tagged templates, ShadowRealm.evaluate and strict staging after callback indexing | 1,023 | 1,312 | 1,312 | 0 | 0 |
| `b6757f1fc` | 2026-12-14 | Wrapped functions, templates and addition with numeric source hints | 110 | 219 | 219 | 0 | 0 |
| `b6757f1fc` | 2026-12-14 | Wrapped function names and typed array constructors after numeric hints | 4 | 8 | 8 | 0 | 0 |
| `b6757f1fc` | 2026-12-14 | Prepared calls, tagged templates, ShadowRealm.evaluate and strict staging after numeric hints | 1,023 | 1,312 | 1,312 | 0 | 0 |
| `b6757f1fc` | 2026-12-14 | Async and generator constructors, including staging runtime before prototype aliases | 65 | 130 | 128 | 0 | 2 |
| `8ade9e7bc` | 2026-12-14 | Async and generator constructors, including staging runtime after prototype aliases | 65 | 130 | 130 | 0 | 0 |
| `8ade9e7bc` | 2026-12-14 | Captured parameters, defaults and replacements after prototype aliases | 4 | 8 | 8 | 0 | 0 |
| `8ade9e7bc` | 2026-12-14 | Prepared calls, tagged templates, ShadowRealm.evaluate and strict staging after prototype aliases | 1,023 | 1,312 | 1,312 | 0 | 0 |
| `18f930453` | 2026-12-14 | Array and object binding and assignment destructuring | 651 | 1,206 | 1,206 | 0 | 0 |
| `18f930453` | 2026-12-14 | Prepared calls, tagged templates, ShadowRealm.evaluate and strict staging after destructuring | 1,023 | 1,312 | 1,312 | 0 | 0 |
| `18f930453` | 2026-12-14 | Staging DataView, string boundaries and sparse array join before slice support | 3 | 6 | 0 | 0 | 6 |
| `746420422` | 2026-12-14 | Staging DataView, string boundaries and sparse array join after slice support | 3 | 6 | 6 | 0 | 0 |
| `746420422` | 2026-12-14 | Wrapped function names and spread helpers after slice support | 4 | 8 | 8 | 0 | 0 |
| `746420422` | 2026-12-14 | Prepared calls and strict staging after slice support | 1,023 | 1,312 | 1,312 | 0 | 0 |
| `0361a83eb` | 2026-12-14 | Function.apply and call, Reflect.apply and construct | 116 | 216 | 208 | 0 | 8 |
| `0361a83eb` | 2026-12-14 | Generator and async constructors after apply list handling | 65 | 130 | 130 | 0 | 0 |
| `0361a83eb` | 2026-12-14 | Prepared calls and strict staging after stored argument lists | 1,023 | 1,312 | 1,312 | 0 | 0 |
| `9ae4b847c` | 2026-12-14 | Function.prototype.bind with guarded bound constructor calls | 100 | 200 | 200 | 0 | 0 |
| `9ae4b847c` | 2026-12-14 | Prepared calls and strict staging after bound constructor support | 1,023 | 1,312 | 1,312 | 0 | 0 |
| `e0bd181c6` | 2026-12-14 | String and RegExp braced escapes with long repeated prefixes | 3 | 6 | 6 | 0 | 0 |
| `3e92a2816` | 2026-12-14 | Ordinary and async constructor grammars from indexed records | 1 | 2 | 2 | 0 | 0 |
| `e0bd181c6` | 2026-12-14 | Prepared calls and strict staging with repeated source text | 1,023 | 1,312 | 1,312 | 0 | 0 |
| `3e92a2816` | 2026-12-14 | Binding and assignment destructuring after indexed record support | 651 | 1,206 | 1,206 | 0 | 0 |
| `3e92a2816` | 2026-12-14 | Prepared calls and strict staging after indexed records | 1,023 | 1,312 | 1,312 | 0 | 0 |
| `bd63fabba` | 2026-12-14 | Three-property object combinations after sharing realm temporaries | 1 | 2 | 2 | 0 | 0 |
| `bd63fabba` | 2026-12-14 | Try, throw and ShadowRealm.evaluate after sharing saved stack pointers | 252 | 490 | 490 | 0 | 0 |
| `7f36a3229` | 2026-12-14 | Constructor grammars, repeated source and combinations after hash dispatch | 5 | 10 | 10 | 0 | 0 |
| `0f0675c38` | 2026-12-14 | Constructor grammars, repeated source and combinations with late initializers | 5 | 10 | 10 | 0 | 0 |
| `e0bd181c6` | 2026-12-14 | RegExp builtins, RegExp literals and Annex B RegExp after compacting Unicode escapes | 2,181 | 4,360 | 4,348 | 0 | 12 |
| `7f36a3229` | 2026-12-14 | Prepared calls and strict staging after hash grouping | 1,023 | 1,312 | 1,312 | 0 | 0 |
| `7f36a3229` | 2026-12-14 | Async and generator constructors after hash grouping | 65 | 130 | 130 | 0 | 0 |
| `0f0675c38` | 2026-12-14 | Prepared calls after late initializer support | 1,023 | 1,312 | 1,312 | 0 | 0 |
| `45d32ec5f` | 2026-12-14 | Function parameter boundary checks using rest arguments | 1 | 2 | 2 | 0 | 0 |
| `45d32ec5f` | 2026-12-14 | Constructor grammars, repeated source and combinations after rest arguments | 5 | 10 | 10 | 0 | 0 |
| `45d32ec5f` | 2026-12-14 | Prepared calls and strict staging with rest arguments | 1,023 | 1,312 | 1,312 | 0 | 0 |
| `0e3b7d671` | 2026-12-14 | CI selection of large literals, constructor grammars and combinations | 6 | 12 | 12 | 0 | 0 |
| `0e3b7d671` | 2026-12-14 | Array.from, Array.fromAsync and Function.prototype.bind | 242 | 476 | 476 | 0 | 0 |
| `0e3b7d671` | 2026-12-14 | Prepared calls and strict staging after bound eval and array factories | 1,023 | 1,312 | 1,312 | 0 | 0 |
| `3ffd3f3dc` | 2026-12-14 | Constructor grammars, repeated source and combinations after chained binding support | 6 | 12 | 12 | 0 | 0 |
| `63a77cf02` | 2026-12-14 | All eight files with failures or crashes in the retired compiler report, both applicable modes | 8 | 13 | 13 | 0 | 0 |
| `3ffd3f3dc` | 2026-12-14 | Array factories, Reflect.apply and construct, call, apply and bind after chained binding support | 358 | 692 | 684 | 0 | 8 |
| `bd65b92eb` | 2026-12-14 | Large literals, constructor grammars and combinations after host diagnostic change | 6 | 12 | 12 | 0 | 0 |
| `63a77cf02` | 2026-12-14 | CI selection of prepared source after forwarded constructor conversions | 6 | 12 | 12 | 0 | 0 |
| `3ffd3f3dc` | 2026-12-14 | Prepared calls and strict staging with nested and bound adapters | 1,023 | 1,312 | 1,312 | 0 | 0 |
| `63a77cf02` | 2026-12-14 | Prepared calls and strict staging after forwarded coercions | 1,023 | 1,312 | 1,312 | 0 | 0 |
| `63a77cf02` | 2026-12-14 | Array factories, Reflect, bind, call and apply after forwarded coercions | 358 | 692 | 684 | 0 | 8 |
| `61fb2cd89` | 2026-12-14 | Constructor grammars, large literals and combinations after numeric and Unicode text changes | 6 | 12 | 12 | 0 | 0 |
| `61fb2cd89` | 2026-12-14 | Prepared calls and strict staging after numeric and Unicode text changes | 1,023 | 1,312 | 1,312 | 0 | 0 |
| `0783c126f` | 2026-12-14 | All eight comparison directories and logical negation after branch fusion | 348 | 688 | 688 | 0 | 0 |
| `0783c126f` | 2026-12-14 | CI selection of prepared source after branch fusion | 6 | 12 | 12 | 0 | 0 |
| `0783c126f` | 2026-12-14 | Prepared calls, tagged templates and strict staging with fused comparisons | 1,023 | 1,312 | 1,312 | 0 | 0 |
| `1d45dc251` | 2026-12-14 | Large Unicode arrays, constructor grammars and repeated source after metadata compaction | 7 | 14 | 14 | 0 | 0 |
| `1d45dc251` | 2026-12-14 | Prepared calls, tagged templates and strict staging with compact source metadata | 1,023 | 1,312 | 1,312 | 0 | 0 |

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
python3 scripts/run_test262.py --paths built-ins/TypedArray --both-modes --jobs 5 --json ../tp25.json
python3 scripts/run_test262.py --paths built-ins/TypedArray --both-modes --jobs 5 --json ../tp26.json
python3 scripts/run_test262.py --paths built-ins/Array/prototype --both-modes --jobs 5 --json ../arr26.json
python3 scripts/run_test262.py --paths built-ins/Array/prototype --both-modes --jobs 5 --json ../arr27.json
python3 scripts/run_test262.py --paths built-ins/Array/prototype/Symbol.unscopables,built-ins/Array/prototype/copyWithin,built-ins/Array/prototype/fill,built-ins/Array/prototype/toSpliced,built-ins/Array/prototype/toReversed,built-ins/Array/prototype/with,built-ins/Array/prototype/concat,built-ins/Array/prototype/slice --both-modes --jobs 4 --json ../copy28.json
python3 scripts/run_test262.py --paths built-ins/Array/prototype/Symbol.unscopables,built-ins/Array/prototype/copyWithin,built-ins/Array/prototype/fill,built-ins/Array/prototype/toSpliced,built-ins/Array/prototype/toReversed,built-ins/Array/prototype/with,built-ins/Array/prototype/concat,built-ins/Array/prototype/slice,built-ins/Object/prototype/propertyIsEnumerable,built-ins/Array/prototype/map,built-ins/Array/prototype/filter,built-ins/Array/prototype/reduceRight,built-ins/Array/prototype/findLast,built-ins/Array/prototype/findLastIndex --both-modes --jobs 4 --json ../wide29.json
python3 scripts/run_test262.py --paths built-ins/Array/prototype/sort,built-ins/Array/prototype/toSorted,built-ins/TypedArray/prototype/sort,built-ins/TypedArray/prototype/toSorted --both-modes --jobs 3 --json ../sort30b.json
python3 scripts/run_test262.py --paths built-ins/Array/length,built-ins/Array/length.js,built-ins/Array/prototype/indexOf,built-ins/Array/prototype/lastIndexOf --both-modes --jobs 4 --json ../len30.json
python3 scripts/run_test262.py --paths built-ins/Array/prototype --both-modes --jobs 5 --json ../arr32.json
python3 scripts/run_test262.py --paths built-ins/Array/length,built-ins/Array/length.js,built-ins/Array/prototype/indexOf,built-ins/Array/prototype/lastIndexOf --both-modes --jobs 4 --json ../len32b.json
python3 scripts/run_test262.py --paths built-ins/TypedArray --both-modes --jobs 5 --json ../tp32.json
python3 scripts/run_test262.py --paths built-ins/Array/prototype/flat,built-ins/Array/prototype/flatMap --both-modes --jobs 4 --json ../flat33b.json
python3 scripts/run_test262.py --paths built-ins/Object/prototype/toString,built-ins/Array/prototype/toString,built-ins/Array/prototype/methods-called-as-functions.js --both-modes --jobs 4 --json ../tag33.json
python3 scripts/run_test262.py --paths built-ins/Object/prototype/toString,built-ins/Array/prototype/toString,built-ins/Array/prototype/methods-called-as-functions.js --both-modes --jobs 4 --json ../tag34b.json
python3 scripts/run_test262.py --paths built-ins/Array/prototype --both-modes --jobs 5 --json ../arr34.json
python3 scripts/run_test262.py --paths built-ins/Iterator --both-modes --jobs 5 --json ../it34.json
python3 scripts/run_test262.py --paths built-ins/Iterator/from,built-ins/Iterator/prototype/constructor,built-ins/Iterator/prototype/Symbol.toStringTag,built-ins/Iterator/prototype/Symbol.dispose,built-ins/Iterator/prototype/Symbol.iterator,built-ins/Iterator/subclassable.js,built-ins/Iterator/constructor.js,built-ins/Iterator/newtarget-or-active-function-object.js --both-modes --jobs 4 --json ../base35b.json
python3 scripts/run_test262.py --paths built-ins/Iterator/prototype/includes,built-ins/Iterator/prototype/some,built-ins/Iterator/prototype/every,built-ins/Iterator/prototype/find,built-ins/Iterator/prototype/reduce,built-ins/Iterator/prototype/forEach,built-ins/Iterator/prototype/toArray,built-ins/Iterator/prototype/join,built-ins/Iterator/from --both-modes --jobs 4 --json ../eager35b.json
python3 scripts/run_test262.py --paths built-ins/Iterator/prototype/map,built-ins/Iterator/prototype/flatMap,built-ins/Iterator/prototype/filter,built-ins/Iterator/prototype/take,built-ins/Iterator/prototype/drop,built-ins/Iterator/prototype/windows,built-ins/Iterator/prototype/chunks,built-ins/Iterator/concat --both-modes --jobs 4 --json ../lazy36c.json
python3 scripts/run_test262.py --paths built-ins/Iterator --both-modes --jobs 5 --json ../it37.json
python3 scripts/run_test262.py --paths built-ins/Date,annexB/built-ins/Date --both-modes --jobs 3 --json ../dt37.json
python3 scripts/run_test262.py --paths built-ins/Date,annexB/built-ins/Date --both-modes --jobs 3 --json ../dt38b.json
python3 scripts/run_test262.py --paths built-ins/Date/prototype/toTemporalInstant,built-ins/Temporal/Instant/fromEpochMilliseconds,built-ins/Temporal/Instant/fromEpochNanoseconds,built-ins/Temporal/Instant/prototype/epochMilliseconds,built-ins/Temporal/Instant/prototype/epochNanoseconds,built-ins/Temporal/Instant/prototype/valueOf,built-ins/Temporal/Instant/argument.js,built-ins/Temporal/Instant/basic.js,built-ins/Temporal/Instant/constructor.js,built-ins/Temporal/Instant/large-bigint.js,built-ins/Temporal/Instant/limits.js,built-ins/Temporal/Instant/subclass.js,built-ins/Temporal/Instant/get-prototype-from-constructor-throws.js --both-modes --jobs 2 --json ../ie39b.json
python3 scripts/run_test262.py --paths built-ins/Temporal/Instant/prototype/toString,built-ins/Temporal/Instant/prototype/toJSON,built-ins/Temporal/Instant/prototype/round,built-ins/Temporal/Instant/from,built-ins/Temporal/Instant/compare,built-ins/Temporal/Instant/prototype/equals --both-modes --jobs 3 --json ../ifmt39b.json
python3 scripts/run_test262.py --paths built-ins/Temporal/Instant/prototype/toZonedDateTimeISO,built-ins/Temporal/ZonedDateTime/prototype/year,built-ins/Temporal/ZonedDateTime/prototype/month,built-ins/Temporal/ZonedDateTime/prototype/day,built-ins/Temporal/ZonedDateTime/prototype/hour,built-ins/Temporal/ZonedDateTime/prototype/minute,built-ins/Temporal/ZonedDateTime/prototype/second,built-ins/Temporal/ZonedDateTime/prototype/millisecond,built-ins/Temporal/ZonedDateTime/prototype/microsecond,built-ins/Temporal/ZonedDateTime/prototype/nanosecond,built-ins/Temporal/ZonedDateTime/prototype/monthCode,built-ins/Temporal/ZonedDateTime/prototype/dayOfWeek,built-ins/Temporal/ZonedDateTime/prototype/dayOfYear,built-ins/Temporal/ZonedDateTime/prototype/weekOfYear,built-ins/Temporal/ZonedDateTime/prototype/yearOfWeek,built-ins/Temporal/ZonedDateTime/prototype/inLeapYear,built-ins/Temporal/ZonedDateTime/prototype/daysInMonth,built-ins/Temporal/ZonedDateTime/prototype/monthsInYear,built-ins/Temporal/ZonedDateTime/prototype/daysInWeek,built-ins/Temporal/ZonedDateTime/prototype/daysInYear,built-ins/Temporal/ZonedDateTime/prototype/hoursInDay,built-ins/Temporal/ZonedDateTime/prototype/era,built-ins/Temporal/ZonedDateTime/prototype/eraYear,built-ins/Temporal/ZonedDateTime/prototype/calendarId,built-ins/Temporal/ZonedDateTime/prototype/timeZoneId,built-ins/Temporal/ZonedDateTime/prototype/offset,built-ins/Temporal/ZonedDateTime/prototype/offsetNanoseconds,built-ins/Temporal/ZonedDateTime/prototype/epochNanoseconds,built-ins/Temporal/ZonedDateTime/prototype/epochMilliseconds,built-ins/Temporal/ZonedDateTime/prototype/toInstant,built-ins/Temporal/ZonedDateTime/construction-and-properties.js,built-ins/Temporal/ZonedDateTime/limits.js --both-modes --jobs 3 --json ../zdt40b.json
python3 scripts/run_test262.py --paths built-ins/Temporal/Instant/prototype/toString,built-ins/Temporal/Instant/prototype/toJSON,built-ins/Temporal/Instant/prototype/round,built-ins/Temporal/Instant/from,built-ins/Temporal/Instant/compare,built-ins/Temporal/Instant/prototype/equals --both-modes --jobs 3 --json ../ifmt40b.json
python3 scripts/run_test262.py --paths built-ins/Temporal/Duration,built-ins/Temporal/Instant/prototype/add,built-ins/Temporal/Instant/prototype/subtract --both-modes --jobs 3 --json ../dur40.json
python3 scripts/run_test262.py --paths built-ins/Temporal/Duration,built-ins/Temporal/Instant/prototype/add,built-ins/Temporal/Instant/prototype/subtract --both-modes --jobs 3 --json ../dur41.json
python3 scripts/run_test262.py --paths built-ins/Temporal/Instant/prototype/toString,built-ins/Temporal/Instant/prototype/toJSON,built-ins/Temporal/Instant/prototype/round,built-ins/Temporal/Instant/from,built-ins/Temporal/Instant/compare,built-ins/Temporal/Instant/prototype/equals --both-modes --jobs 3 --json ../ifmt41.json
python3 scripts/run_test262.py --paths built-ins/Temporal/Duration,built-ins/Temporal/Instant/prototype/add,built-ins/Temporal/Instant/prototype/subtract --both-modes --jobs 3 --json ../dur42.json
python3 scripts/run_test262.py --paths built-ins/Temporal/Duration,built-ins/Temporal/Instant/prototype/add,built-ins/Temporal/Instant/prototype/subtract --both-modes --jobs 3 --json ../dur43.json
python3 scripts/run_test262.py --paths built-ins/Temporal/Duration,built-ins/Temporal/Instant/prototype/add,built-ins/Temporal/Instant/prototype/subtract --both-modes --jobs 3 --json ../dur45.json
python3 scripts/run_test262.py --paths built-ins/Temporal/PlainDate,built-ins/Temporal/PlainDateTime,built-ins/Temporal/PlainTime --both-modes --jobs 5 --json ../plain45.json
python3 scripts/run_test262.py --paths built-ins/Temporal/PlainDate,built-ins/Temporal/PlainDateTime,built-ins/Temporal/PlainTime --both-modes --jobs 5 --json ../plain46.json
python3 scripts/run_test262.py --paths built-ins/Temporal/Instant/prototype/toZonedDateTimeISO,built-ins/Temporal/ZonedDateTime/prototype/year,built-ins/Temporal/ZonedDateTime/prototype/month,built-ins/Temporal/ZonedDateTime/prototype/day,built-ins/Temporal/ZonedDateTime/prototype/hour,built-ins/Temporal/ZonedDateTime/prototype/minute,built-ins/Temporal/ZonedDateTime/prototype/second,built-ins/Temporal/ZonedDateTime/prototype/millisecond,built-ins/Temporal/ZonedDateTime/prototype/microsecond,built-ins/Temporal/ZonedDateTime/prototype/nanosecond,built-ins/Temporal/ZonedDateTime/prototype/monthCode,built-ins/Temporal/ZonedDateTime/prototype/dayOfWeek,built-ins/Temporal/ZonedDateTime/prototype/dayOfYear,built-ins/Temporal/ZonedDateTime/prototype/weekOfYear,built-ins/Temporal/ZonedDateTime/prototype/yearOfWeek,built-ins/Temporal/ZonedDateTime/prototype/inLeapYear,built-ins/Temporal/ZonedDateTime/prototype/daysInMonth,built-ins/Temporal/ZonedDateTime/prototype/monthsInYear,built-ins/Temporal/ZonedDateTime/prototype/daysInWeek,built-ins/Temporal/ZonedDateTime/prototype/daysInYear,built-ins/Temporal/ZonedDateTime/prototype/hoursInDay,built-ins/Temporal/ZonedDateTime/prototype/era,built-ins/Temporal/ZonedDateTime/prototype/eraYear,built-ins/Temporal/ZonedDateTime/prototype/calendarId,built-ins/Temporal/ZonedDateTime/prototype/timeZoneId,built-ins/Temporal/ZonedDateTime/prototype/offset,built-ins/Temporal/ZonedDateTime/prototype/offsetNanoseconds,built-ins/Temporal/ZonedDateTime/prototype/epochNanoseconds,built-ins/Temporal/ZonedDateTime/prototype/epochMilliseconds,built-ins/Temporal/ZonedDateTime/prototype/toInstant,built-ins/Temporal/ZonedDateTime/construction-and-properties.js,built-ins/Temporal/ZonedDateTime/limits.js --both-modes --jobs 3 --json ../zdt46.json
python3 scripts/run_test262.py --paths built-ins/Temporal/Instant/prototype/toString,built-ins/Temporal/Instant/prototype/toJSON,built-ins/Temporal/Instant/prototype/round,built-ins/Temporal/Instant/from,built-ins/Temporal/Instant/compare,built-ins/Temporal/Instant/prototype/equals --both-modes --jobs 3 --json ../ifmt46.json
python3 scripts/run_test262.py --paths built-ins/Temporal/Duration,built-ins/Temporal/Instant/prototype/add,built-ins/Temporal/Instant/prototype/subtract --both-modes --jobs 3 --json ../dur46.json
python3 scripts/run_test262.py --paths built-ins/Date,annexB/built-ins/Date --both-modes --jobs 3 --json ../date46.json
python3 scripts/run_test262.py --paths built-ins/Temporal/PlainDate/prototype/add,built-ins/Temporal/PlainDate/prototype/subtract,built-ins/Temporal/PlainDateTime/prototype/add,built-ins/Temporal/PlainDateTime/prototype/subtract,built-ins/Temporal/PlainTime/prototype/add,built-ins/Temporal/PlainTime/prototype/subtract --both-modes --jobs 4 --json ../padd46.json
python3 scripts/run_test262.py --paths built-ins/Temporal/PlainDate/prototype/add,built-ins/Temporal/PlainDate/prototype/subtract,built-ins/Temporal/PlainDateTime/prototype/add,built-ins/Temporal/PlainDateTime/prototype/subtract,built-ins/Temporal/PlainTime/prototype/add,built-ins/Temporal/PlainTime/prototype/subtract --both-modes --jobs 4 --json ../padd47.json
python3 scripts/run_test262.py --paths built-ins/Temporal/Instant/prototype/toZonedDateTimeISO,built-ins/Temporal/ZonedDateTime/prototype/year,built-ins/Temporal/ZonedDateTime/prototype/month,built-ins/Temporal/ZonedDateTime/prototype/day,built-ins/Temporal/ZonedDateTime/prototype/hour,built-ins/Temporal/ZonedDateTime/prototype/minute,built-ins/Temporal/ZonedDateTime/prototype/second,built-ins/Temporal/ZonedDateTime/prototype/millisecond,built-ins/Temporal/ZonedDateTime/prototype/microsecond,built-ins/Temporal/ZonedDateTime/prototype/nanosecond,built-ins/Temporal/ZonedDateTime/prototype/monthCode,built-ins/Temporal/ZonedDateTime/prototype/dayOfWeek,built-ins/Temporal/ZonedDateTime/prototype/dayOfYear,built-ins/Temporal/ZonedDateTime/prototype/weekOfYear,built-ins/Temporal/ZonedDateTime/prototype/yearOfWeek,built-ins/Temporal/ZonedDateTime/prototype/inLeapYear,built-ins/Temporal/ZonedDateTime/prototype/daysInMonth,built-ins/Temporal/ZonedDateTime/prototype/monthsInYear,built-ins/Temporal/ZonedDateTime/prototype/daysInWeek,built-ins/Temporal/ZonedDateTime/prototype/daysInYear,built-ins/Temporal/ZonedDateTime/prototype/hoursInDay,built-ins/Temporal/ZonedDateTime/prototype/era,built-ins/Temporal/ZonedDateTime/prototype/eraYear,built-ins/Temporal/ZonedDateTime/prototype/calendarId,built-ins/Temporal/ZonedDateTime/prototype/timeZoneId,built-ins/Temporal/ZonedDateTime/prototype/offset,built-ins/Temporal/ZonedDateTime/prototype/offsetNanoseconds,built-ins/Temporal/ZonedDateTime/prototype/epochNanoseconds,built-ins/Temporal/ZonedDateTime/prototype/epochMilliseconds,built-ins/Temporal/ZonedDateTime/prototype/toInstant,built-ins/Temporal/ZonedDateTime/construction-and-properties.js,built-ins/Temporal/ZonedDateTime/limits.js --both-modes --jobs 3 --json ../zdt47.json
python3 scripts/run_test262.py --paths built-ins/Temporal/PlainDate/from,built-ins/Temporal/PlainDate/compare,built-ins/Temporal/PlainDateTime/from,built-ins/Temporal/PlainDateTime/compare,built-ins/Temporal/PlainTime/from,built-ins/Temporal/PlainTime/compare,built-ins/Temporal/PlainTime/prototype/equals,built-ins/Temporal/PlainDateTime/prototype/equals,built-ins/Temporal/PlainDate/prototype/equals --both-modes --jobs 4 --json ../pfrom48.json
python3 scripts/run_test262.py --paths built-ins/Temporal/Instant/prototype/since,built-ins/Temporal/Instant/prototype/until,built-ins/Temporal/PlainDate/prototype/since,built-ins/Temporal/PlainDate/prototype/until,built-ins/Temporal/PlainDateTime/prototype/since,built-ins/Temporal/PlainDateTime/prototype/until,built-ins/Temporal/PlainTime/prototype/since,built-ins/Temporal/PlainTime/prototype/until,built-ins/Temporal/ZonedDateTime/prototype/since,built-ins/Temporal/ZonedDateTime/prototype/until --both-modes --jobs 4 --json ../tdiff48.json
python3 scripts/run_test262.py --paths built-ins/Temporal/Instant/prototype/since,built-ins/Temporal/Instant/prototype/until,built-ins/Temporal/PlainDate/prototype/since,built-ins/Temporal/PlainDate/prototype/until,built-ins/Temporal/PlainDateTime/prototype/since,built-ins/Temporal/PlainDateTime/prototype/until,built-ins/Temporal/PlainTime/prototype/since,built-ins/Temporal/PlainTime/prototype/until,built-ins/Temporal/ZonedDateTime/prototype/since,built-ins/Temporal/ZonedDateTime/prototype/until --both-modes --jobs 4 --json ../tdiff49.json
python3 scripts/run_test262.py --paths built-ins/Temporal/Duration,built-ins/Temporal/Instant/prototype/add,built-ins/Temporal/Instant/prototype/subtract --both-modes --jobs 3 --json ../dur49.json
python3 scripts/run_test262.py --paths built-ins/Temporal/PlainDate/from,built-ins/Temporal/PlainDate/compare,built-ins/Temporal/PlainDateTime/from,built-ins/Temporal/PlainDateTime/compare,built-ins/Temporal/PlainTime/from,built-ins/Temporal/PlainTime/compare,built-ins/Temporal/PlainTime/prototype/equals,built-ins/Temporal/PlainDateTime/prototype/equals,built-ins/Temporal/PlainDate/prototype/equals --both-modes --jobs 4 --json ../pfrom50.json
python3 scripts/run_test262.py --paths built-ins/Temporal/Instant/prototype/toString,built-ins/Temporal/Instant/prototype/toJSON,built-ins/Temporal/Instant/prototype/round,built-ins/Temporal/Instant/from,built-ins/Temporal/Instant/compare,built-ins/Temporal/Instant/prototype/equals --both-modes --jobs 3 --json ../ifmt50.json
python3 scripts/run_test262.py --paths built-ins/Temporal/PlainDate/prototype/toString,built-ins/Temporal/PlainDateTime/prototype/toString,built-ins/Temporal/PlainTime/prototype/toString,built-ins/Temporal/PlainDateTime/prototype/round,built-ins/Temporal/PlainTime/prototype/round --both-modes --jobs 4 --json ../pclock51b.json
python3 scripts/run_test262.py --paths built-ins/Temporal/PlainDate/from,built-ins/Temporal/PlainDate/compare,built-ins/Temporal/PlainDateTime/from,built-ins/Temporal/PlainDateTime/compare,built-ins/Temporal/PlainTime/from,built-ins/Temporal/PlainTime/compare,built-ins/Temporal/PlainTime/prototype/equals,built-ins/Temporal/PlainDateTime/prototype/equals,built-ins/Temporal/PlainDate/prototype/equals --both-modes --jobs 4 --json ../pfrom52.json
python3 scripts/run_test262.py --paths built-ins/Temporal/PlainMonthDay,built-ins/Temporal/PlainYearMonth --both-modes --jobs 4 --json ../pm52.json
python3 scripts/run_test262.py --paths built-ins/Temporal/PlainDate/prototype/toString,built-ins/Temporal/PlainDateTime/prototype/toString,built-ins/Temporal/PlainTime/prototype/toString,built-ins/Temporal/PlainDateTime/prototype/round,built-ins/Temporal/PlainTime/prototype/round --both-modes --jobs 4 --json ../pclock52.json
python3 scripts/run_test262.py --paths built-ins/Temporal/PlainDate/prototype/add,built-ins/Temporal/PlainDate/prototype/subtract,built-ins/Temporal/PlainDateTime/prototype/add,built-ins/Temporal/PlainDateTime/prototype/subtract,built-ins/Temporal/PlainTime/prototype/add,built-ins/Temporal/PlainTime/prototype/subtract --both-modes --jobs 4 --json ../padd52.json
python3 scripts/run_test262.py --paths built-ins/Temporal/Instant/prototype/toZonedDateTimeISO,built-ins/Temporal/ZonedDateTime/prototype/year,built-ins/Temporal/ZonedDateTime/prototype/month,built-ins/Temporal/ZonedDateTime/prototype/day,built-ins/Temporal/ZonedDateTime/prototype/hour,built-ins/Temporal/ZonedDateTime/prototype/minute,built-ins/Temporal/ZonedDateTime/prototype/second,built-ins/Temporal/ZonedDateTime/prototype/millisecond,built-ins/Temporal/ZonedDateTime/prototype/microsecond,built-ins/Temporal/ZonedDateTime/prototype/nanosecond,built-ins/Temporal/ZonedDateTime/prototype/monthCode,built-ins/Temporal/ZonedDateTime/prototype/dayOfWeek,built-ins/Temporal/ZonedDateTime/prototype/dayOfYear,built-ins/Temporal/ZonedDateTime/prototype/weekOfYear,built-ins/Temporal/ZonedDateTime/prototype/yearOfWeek,built-ins/Temporal/ZonedDateTime/prototype/inLeapYear,built-ins/Temporal/ZonedDateTime/prototype/daysInMonth,built-ins/Temporal/ZonedDateTime/prototype/monthsInYear,built-ins/Temporal/ZonedDateTime/prototype/daysInWeek,built-ins/Temporal/ZonedDateTime/prototype/daysInYear,built-ins/Temporal/ZonedDateTime/prototype/hoursInDay,built-ins/Temporal/ZonedDateTime/prototype/era,built-ins/Temporal/ZonedDateTime/prototype/eraYear,built-ins/Temporal/ZonedDateTime/prototype/calendarId,built-ins/Temporal/ZonedDateTime/prototype/timeZoneId,built-ins/Temporal/ZonedDateTime/prototype/offset,built-ins/Temporal/ZonedDateTime/prototype/offsetNanoseconds,built-ins/Temporal/ZonedDateTime/prototype/epochNanoseconds,built-ins/Temporal/ZonedDateTime/prototype/epochMilliseconds,built-ins/Temporal/ZonedDateTime/prototype/toInstant,built-ins/Temporal/ZonedDateTime/construction-and-properties.js,built-ins/Temporal/ZonedDateTime/limits.js --both-modes --jobs 3 --json ../zdt52.json
python3 scripts/run_test262.py --paths built-ins/Temporal/PlainMonthDay,built-ins/Temporal/PlainYearMonth --both-modes --jobs 4 --json ../pm53.json
python3 scripts/run_test262.py --paths built-ins/Temporal/PlainDate/prototype/with,built-ins/Temporal/PlainDateTime/prototype/with,built-ins/Temporal/PlainTime/prototype/with,built-ins/Temporal/PlainMonthDay/prototype/with,built-ins/Temporal/PlainYearMonth/prototype/with,built-ins/Temporal/PlainDate/prototype/withCalendar,built-ins/Temporal/PlainDateTime/prototype/withCalendar,built-ins/Temporal/PlainDateTime/prototype/withPlainTime,built-ins/Temporal/PlainDate/prototype/toPlainDateTime --both-modes --jobs 3 --json ../pwith54.json
python3 scripts/run_test262.py --paths built-ins/Temporal/PlainDate/from,built-ins/Temporal/PlainDate/compare,built-ins/Temporal/PlainDateTime/from,built-ins/Temporal/PlainDateTime/compare,built-ins/Temporal/PlainTime/from,built-ins/Temporal/PlainTime/compare,built-ins/Temporal/PlainTime/prototype/equals,built-ins/Temporal/PlainDateTime/prototype/equals,built-ins/Temporal/PlainDate/prototype/equals --both-modes --jobs 4 --json ../pfrom54.json
python3 scripts/run_test262.py --paths built-ins/Temporal/Now --both-modes --jobs 3 --json ../now55.json
python3 scripts/run_test262.py --paths built-ins/Temporal/PlainDate/prototype/with,built-ins/Temporal/PlainDateTime/prototype/with,built-ins/Temporal/PlainTime/prototype/with,built-ins/Temporal/PlainMonthDay/prototype/with,built-ins/Temporal/PlainYearMonth/prototype/with,built-ins/Temporal/PlainDate/prototype/withCalendar,built-ins/Temporal/PlainDateTime/prototype/withCalendar,built-ins/Temporal/PlainDateTime/prototype/withPlainTime,built-ins/Temporal/PlainDate/prototype/toPlainDateTime --both-modes --jobs 3 --json ../pwith55.json
python3 scripts/run_test262.py --paths built-ins/Temporal/PlainMonthDay,built-ins/Temporal/PlainYearMonth --both-modes --jobs 4 --json ../pm56.json
python3 scripts/run_test262.py --paths built-ins/Temporal/PlainMonthDay,built-ins/Temporal/PlainYearMonth --both-modes --jobs 4 --json ../pm57.json
python3 scripts/run_test262.py --paths built-ins/Temporal/Duration,built-ins/Temporal/Instant/prototype/add,built-ins/Temporal/Instant/prototype/subtract --both-modes --jobs 3 --json ../dur57.json
python3 scripts/run_test262.py --paths built-ins/Temporal/Duration/prototype/round --both-modes --jobs 3 --json ../rr58.json
python3 scripts/run_test262.py --paths built-ins/Number/prototype/toPrecision,built-ins/Number/prototype/toFixed,built-ins/Number/prototype/toExponential --both-modes --jobs 3 --json ../nums61.json
python3 scripts/run_test262.py --paths built-ins/Number/prototype/toPrecision,built-ins/Number/prototype/toFixed,built-ins/Number/prototype/toExponential --both-modes --jobs 3 --json ../nums62.json
python3 scripts/run_test262.py --paths built-ins/Temporal/Duration,built-ins/Temporal/Instant/prototype/add,built-ins/Temporal/Instant/prototype/subtract --both-modes --jobs 3 --json ../dur62.json
python3 scripts/run_test262.py --paths built-ins/Temporal/Instant/prototype/since,built-ins/Temporal/Instant/prototype/until,built-ins/Temporal/PlainDate/prototype/since,built-ins/Temporal/PlainDate/prototype/until,built-ins/Temporal/PlainDateTime/prototype/since,built-ins/Temporal/PlainDateTime/prototype/until,built-ins/Temporal/PlainTime/prototype/since,built-ins/Temporal/PlainTime/prototype/until,built-ins/Temporal/ZonedDateTime/prototype/since,built-ins/Temporal/ZonedDateTime/prototype/until --both-modes --jobs 4 --json ../tdiff63.json
python3 scripts/run_test262.py --paths built-ins/Temporal/ZonedDateTime --both-modes --jobs 4 --json ../zp63.json
python3 scripts/run_test262.py --paths built-ins/Temporal/ZonedDateTime --both-modes --jobs 4 --json ../zp64.json
python3 scripts/run_test262.py --paths built-ins/Temporal/ZonedDateTime --both-modes --jobs 4 --json ../zp65.json
python3 scripts/run_test262.py --paths built-ins/Temporal/Instant/prototype/since,built-ins/Temporal/Instant/prototype/until,built-ins/Temporal/PlainDate/prototype/since,built-ins/Temporal/PlainDate/prototype/until,built-ins/Temporal/PlainDateTime/prototype/since,built-ins/Temporal/PlainDateTime/prototype/until,built-ins/Temporal/PlainTime/prototype/since,built-ins/Temporal/PlainTime/prototype/until,built-ins/Temporal/ZonedDateTime/prototype/since,built-ins/Temporal/ZonedDateTime/prototype/until --both-modes --jobs 4 --json ../tdiff65.json
python3 scripts/run_test262.py --paths built-ins/Temporal --both-modes --jobs 6 --json ../temp67.json
python3 scripts/run_test262.py --paths built-ins/Promise,built-ins/AggregateError --both-modes --jobs 4 --json ../prom68.json
python3 scripts/run_test262.py --paths built-ins/Temporal/PlainDate/prototype/toZonedDateTime,built-ins/Temporal/PlainDateTime/prototype/toZonedDateTime --both-modes --jobs 4 --json ../tozone69.json
python3 scripts/run_test262.py --paths built-ins/Temporal --both-modes --jobs 6 --json ../temp69.json
python3 scripts/run_test262.py --paths built-ins/Promise,built-ins/AggregateError --both-modes --jobs 4 --json ../prom71.json
python3 scripts/run_test262.py --paths built-ins/RegExp/prototype/dotAll,built-ins/RegExp/prototype/flags,built-ins/RegExp/prototype/global,built-ins/RegExp/prototype/hasIndices,built-ins/RegExp/prototype/ignoreCase,built-ins/RegExp/prototype/multiline,built-ins/RegExp/prototype/source,built-ins/RegExp/prototype/sticky,built-ins/RegExp/prototype/unicode,built-ins/RegExp/prototype/unicodeSets,built-ins/RegExp/prototype/test,built-ins/RegExp/prototype/toString,built-ins/RegExp/escape --both-modes --jobs 3 --json ../rmeta72.json
python3 scripts/run_test262.py --paths built-ins/RegExp/prototype/dotAll,built-ins/RegExp/prototype/flags,built-ins/RegExp/prototype/global,built-ins/RegExp/prototype/hasIndices,built-ins/RegExp/prototype/ignoreCase,built-ins/RegExp/prototype/multiline,built-ins/RegExp/prototype/source,built-ins/RegExp/prototype/sticky,built-ins/RegExp/prototype/unicode,built-ins/RegExp/prototype/unicodeSets,built-ins/RegExp/prototype/test,built-ins/RegExp/prototype/toString,built-ins/RegExp/escape,built-ins/RegExp/prototype/exec,built-ins/RegExp/prototype/Symbol.match,built-ins/RegExp/prototype/Symbol.search,built-ins/String/prototype/match,built-ins/String/prototype/search --both-modes --jobs 3 --json ../rmatch73.json
python3 scripts/run_test262.py --paths built-ins/RegExp/prototype/dotAll,built-ins/RegExp/prototype/flags,built-ins/RegExp/prototype/global,built-ins/RegExp/prototype/hasIndices,built-ins/RegExp/prototype/ignoreCase,built-ins/RegExp/prototype/multiline,built-ins/RegExp/prototype/source,built-ins/RegExp/prototype/sticky,built-ins/RegExp/prototype/unicode,built-ins/RegExp/prototype/unicodeSets,built-ins/RegExp/prototype/test,built-ins/RegExp/prototype/toString,built-ins/RegExp/escape,built-ins/RegExp/prototype/exec,built-ins/RegExp/prototype/Symbol.match,built-ins/RegExp/prototype/Symbol.search,built-ins/String/prototype/match,built-ins/String/prototype/search --both-modes --jobs 3 --json ../rmatch74.json
python3 scripts/run_test262.py --paths built-ins/Date,annexB/built-ins/Date --both-modes --jobs 3 --json ../date74.json
python3 scripts/run_test262.py --paths built-ins/RegExp/property-escapes/generated/Script_-_Han.js,built-ins/RegExp/property-escapes/generated/General_Category_-_Letter.js,built-ins/RegExp/property-escapes/generated/ASCII.js,built-ins/RegExp/property-escapes/generated/Emoji.js,built-ins/RegExp/property-escapes/generated/Script_-_Latin.js,built-ins/RegExp/property-escapes/generated/Script_Extensions_-_Greek.js,built-ins/RegExp/property-escapes/generated/Script_-_Unknown.js --both-modes --jobs 2 --timeout 15 --json ../usmall75.json
python3 scripts/run_test262.py --paths built-ins/RegExp/property-escapes/generated/Script_-_Han.js,built-ins/RegExp/property-escapes/generated/General_Category_-_Letter.js,built-ins/RegExp/property-escapes/generated/ASCII.js,built-ins/RegExp/property-escapes/generated/Emoji.js,built-ins/RegExp/property-escapes/generated/Script_-_Latin.js,built-ins/RegExp/property-escapes/generated/Script_Extensions_-_Greek.js,built-ins/RegExp/property-escapes/generated/Script_-_Unknown.js --both-modes --jobs 2 --timeout 15 --json ../usmall76.json
python3 scripts/run_test262.py --paths built-ins/Function/prototype/apply,built-ins/Reflect/apply,built-ins/Reflect/construct,built-ins/Function/prototype/bind --both-modes --jobs 3 --json ../apply76.json
python3 scripts/run_test262.py --paths built-ins/RegExp/property-escapes --both-modes --jobs 3 --timeout 15 --json ../unicode77.json
python3 scripts/run_test262.py --paths built-ins/Function/prototype/apply,built-ins/Reflect/apply,built-ins/Reflect/construct,built-ins/Function/prototype/bind --both-modes --jobs 3 --json ../apply78.json
python3 scripts/run_test262.py --paths built-ins/RegExp/prototype/dotAll,built-ins/RegExp/prototype/flags,built-ins/RegExp/prototype/global,built-ins/RegExp/prototype/hasIndices,built-ins/RegExp/prototype/ignoreCase,built-ins/RegExp/prototype/multiline,built-ins/RegExp/prototype/source,built-ins/RegExp/prototype/sticky,built-ins/RegExp/prototype/unicode,built-ins/RegExp/prototype/unicodeSets,built-ins/RegExp/prototype/test,built-ins/RegExp/prototype/toString,built-ins/RegExp/escape,built-ins/RegExp/prototype/exec,built-ins/RegExp/prototype/Symbol.match,built-ins/RegExp/prototype/Symbol.search,built-ins/String/prototype/match,built-ins/String/prototype/search --both-modes --jobs 3 --json ../rmatch78.json
python3 scripts/run_test262.py --paths built-ins/String/prototype/split,built-ins/String/prototype/matchAll,built-ins/RegExp/prototype/Symbol.split,built-ins/RegExp/prototype/Symbol.matchAll,built-ins/RegExpStringIteratorPrototype --both-modes --jobs 3 --json ../rsplit79.json
python3 scripts/run_test262.py --paths built-ins/String/prototype/split,built-ins/String/prototype/matchAll,built-ins/RegExp/prototype/Symbol.split,built-ins/RegExp/prototype/Symbol.matchAll,built-ins/RegExpStringIteratorPrototype --both-modes --jobs 3 --json ../rsplit80.json
python3 scripts/run_test262.py --paths built-ins/String/prototype/replace,built-ins/String/prototype/replaceAll,built-ins/RegExp/prototype/Symbol.replace --both-modes --jobs 3 --json ../replace80.json
python3 scripts/run_test262.py --paths built-ins/RegExp/property-escapes --both-modes --jobs 3 --timeout 15 --json ../unicode81.json
python3 scripts/run_test262.py --paths built-ins/String/prototype/replace,built-ins/String/prototype/replaceAll,built-ins/RegExp/prototype/Symbol.replace --both-modes --jobs 3 --json ../replace82.json
python3 scripts/run_test262.py --paths language/identifiers --both-modes --jobs 2 --json ../ident82.json
python3 scripts/run_test262.py --paths language/literals/regexp,built-ins/RegExp/named-groups,built-ins/RegExp/regexp-modifiers,built-ins/RegExp/unicodeSets --both-modes --jobs 3 --json ../rparse82.json
python3 scripts/run_test262.py --paths language/identifiers --both-modes --jobs 2 --json ../ident83.json
python3 scripts/run_test262.py --paths language/literals/regexp,built-ins/RegExp/named-groups,built-ins/RegExp/regexp-modifiers,built-ins/RegExp/unicodeSets --both-modes --jobs 3 --json ../rparse84.json
python3 scripts/run_test262.py --paths language/literals/regexp,built-ins/RegExp/named-groups,built-ins/RegExp/regexp-modifiers,built-ins/RegExp/unicodeSets --both-modes --jobs 3 --json ../rparse86.json
python3 scripts/run_test262.py --paths language/literals/regexp,built-ins/RegExp/named-groups,built-ins/RegExp/regexp-modifiers,built-ins/RegExp/unicodeSets --both-modes --jobs 3 --json ../rparse87.json
python3 scripts/run_test262.py --paths language/literals/regexp,built-ins/RegExp/named-groups,built-ins/RegExp/regexp-modifiers,built-ins/RegExp/unicodeSets --both-modes --jobs 3 --json ../rparse88.json
python3 scripts/run_test262.py --paths built-ins/RegExp/lookBehind,built-ins/RegExp/named-groups/lookbehind.js --both-modes --jobs 3 --json ../rbehind88.json
python3 scripts/run_test262.py --paths language/literals/regexp,built-ins/RegExp/named-groups,built-ins/RegExp/regexp-modifiers,built-ins/RegExp/unicodeSets --both-modes --jobs 3 --json ../rparse89.json
python3 scripts/run_test262.py --paths built-ins/RegExp/lookBehind,built-ins/RegExp/named-groups/lookbehind.js --both-modes --jobs 3 --json ../rbehind89.json
python3 scripts/run_test262.py --paths built-ins/RegExp,language/literals/regexp --both-modes --jobs 6 --timeout 15 --json ../rall89.json
python3 scripts/run_test262.py --paths "$(cd test262/vendor/test262/test && printf '%s,' built-ins/RegExp/*.js)" --both-modes --jobs 3 --json ../rroot89.json
python3 scripts/run_test262.py --paths "$(cd test262/vendor/test262/test && printf '%s,' built-ins/RegExp/*.js)" --both-modes --jobs 3 --json ../rroot90.json
python3 scripts/run_test262.py --paths built-ins/RegExp,language/literals/regexp --both-modes --jobs 6 --timeout 15 --json ../rall91.json
python3 scripts/run_test262.py --paths "$(cd test262/vendor/test262/test && find intl402/Temporal -type f -name '*.js' | grep -E '(gregory|japanese|buddhist|roc)\.js$' | LC_ALL=C sort | paste -sd,)" --both-modes --jobs 3 --json ../cal491.json
python3 scripts/run_test262.py --paths "$(cd test262/vendor/test262/test && find intl402/Temporal -type f -name '*.js' | grep -E '(gregory|japanese|buddhist|roc)\.js$' | LC_ALL=C sort | paste -sd,)" --both-modes --jobs 3 --json ../cal492.json
python3 scripts/run_test262.py --paths "$(cd test262/vendor/test262/test && find intl402/Temporal -type f -name '*.js' | grep -E '(gregory|japanese|buddhist|roc)\.js$' | LC_ALL=C sort | paste -sd,)" --both-modes --jobs 3 --json ../cal493.json
python3 scripts/run_test262.py --paths "$(cd test262/vendor/test262/test && find intl402/Temporal -type f -name '*.js' | grep -E '(gregory|japanese|buddhist|roc)\.js$' | LC_ALL=C sort | paste -sd,)" --both-modes --jobs 3 --json ../cal494.json
python3 scripts/run_test262.py --paths "$(cd test262/vendor/test262/test && find intl402/Temporal -type f -name '*.js' | grep -E '(gregory|japanese|buddhist|roc)\.js$' | LC_ALL=C sort | paste -sd,)" --both-modes --jobs 3 --json ../cal495.json
python3 scripts/run_test262.py --paths built-ins/Temporal --both-modes --jobs 6 --json ../temp95.json
python3 scripts/run_test262.py --paths built-ins/Atomics --both-modes --jobs 3 --timeout 5 --json ../atom95.json
python3 scripts/run_test262.py --paths built-ins/Atomics --both-modes --jobs 3 --timeout 5 --json ../atom96.json
python3 scripts/run_test262.py --paths built-ins/Atomics --both-modes --jobs 3 --timeout 5 --json ../atom97.json
python3 scripts/run_test262.py --paths built-ins/Function/prototype/toString --both-modes --jobs 3 --json ../fstr97.json
python3 scripts/run_test262.py --paths built-ins/Temporal --both-modes --jobs 6 --json ../temp98.json
python3 scripts/run_test262.py --paths "$(cd test262/vendor/test262/test && find intl402/Temporal -type f -name '*.js' | grep -E '(gregory|japanese|buddhist|roc)\.js$' | LC_ALL=C sort | paste -sd,)" --both-modes --jobs 3 --json ../cal498.json
python3 scripts/run_test262.py --paths built-ins/Function/prototype/toString --both-modes --jobs 3 --json ../fstr99.json
python3 scripts/run_test262.py --paths built-ins/Function/prototype/toString --both-modes --jobs 3 --json ../fstr100.json
python3 scripts/run_test262.py --paths annexB/built-ins/String,annexB/built-ins/escape,annexB/built-ins/unescape,built-ins/encodeURI,built-ins/encodeURIComponent,built-ins/decodeURI,built-ins/decodeURIComponent --both-modes --jobs 3 --json ../strann100.json
python3 scripts/run_test262.py --paths built-ins/Function/prototype/toString --both-modes --jobs 3 --json ../fstr101.json
python3 scripts/run_test262.py --paths annexB/built-ins/String,annexB/built-ins/escape,annexB/built-ins/unescape,built-ins/encodeURI,built-ins/encodeURIComponent,built-ins/decodeURI,built-ins/decodeURIComponent --both-modes --jobs 3 --json ../strann102.json
python3 scripts/run_test262.py --paths built-ins/String,annexB/built-ins/String --both-modes --jobs 4 --timeout 8 --json ../strall102.json
python3 scripts/run_test262.py --paths annexB/built-ins/String,annexB/built-ins/escape,annexB/built-ins/unescape,built-ins/encodeURI,built-ins/encodeURIComponent,built-ins/decodeURI,built-ins/decodeURIComponent --both-modes --jobs 3 --json ../strann103.json
python3 scripts/run_test262.py --paths "$(cd test262/vendor/test262/test && git grep -l IsHTMLDDA -- '*.js' | LC_ALL=C sort | paste -sd,)" --both-modes --jobs 2 --json ../dda103.json
python3 scripts/run_test262.py --paths "$(cd test262/vendor/test262/test && git grep -l IsHTMLDDA -- '*.js' | LC_ALL=C sort | paste -sd,)" --both-modes --jobs 2 --json ../dda104.json
python3 scripts/run_test262.py --paths annexB/built-ins/String,annexB/built-ins/escape,annexB/built-ins/unescape,built-ins/encodeURI,built-ins/encodeURIComponent,built-ins/decodeURI,built-ins/decodeURIComponent --both-modes --jobs 3 --json ../strann104.json
python3 scripts/run_test262.py --paths "$(python3 -c 'import json; print(",".join(sorted(set(x["test"].split(" ")[0] for x in json.load(open("../test262-b98e7057e.json"))["failures"] if "unterminated template" in x["detail"]))))')" --both-modes --jobs 2 --json ../tpl104.json
python3 scripts/run_test262.py --paths "$(python3 -c 'import json; print(",".join(sorted(set(x["test"].split(" ")[0] for x in json.load(open("../test262-b98e7057e.json"))["failures"] if "unterminated template" in x["detail"]))))')" --both-modes --jobs 2 --json ../tpl105.json
python3 scripts/run_test262.py --paths built-ins/String/raw,language/expressions/template-literal,language/expressions/tagged-template --both-modes --jobs 3 --json ../template105.json
python3 scripts/run_test262.py --paths built-ins/String/raw,language/expressions/template-literal,language/expressions/tagged-template --both-modes --jobs 3 --json ../template106.json
python3 scripts/run_test262.py --paths built-ins/String,annexB/built-ins/String --both-modes --jobs 4 --timeout 8 --json ../strall107.json
python3 scripts/run_test262.py --paths built-ins/String/prototype/toLowerCase,built-ins/String/prototype/toUpperCase,built-ins/String/prototype/toLocaleLowerCase,built-ins/String/prototype/toLocaleUpperCase,intl402/String/prototype/toLocaleLowerCase,intl402/String/prototype/toLocaleUpperCase --both-modes --jobs 3 --timeout 12 --json ../casing108.json
python3 scripts/run_test262.py --paths language/statements/for-in,built-ins/Object/defineProperties,built-ins/Object/create,built-ins/String/numeric-properties.js,built-ins/String/symbol-wrapping.js --both-modes --jobs 3 --timeout 12 --json ../enum109.json
python3 scripts/run_test262.py --paths language/statements/for-in,built-ins/Object/defineProperties,built-ins/Object/create,built-ins/String/numeric-properties.js,built-ins/String/symbol-wrapping.js --both-modes --jobs 3 --timeout 12 --json ../enum110.json
python3 scripts/run_test262.py --paths built-ins/String,annexB/built-ins/String --both-modes --jobs 4 --timeout 8 --json ../strall110.json
python3 scripts/run_test262.py --paths built-ins/Error,built-ins/NativeErrors,built-ins/SuppressedError,built-ins/AggregateError --both-modes --jobs 3 --timeout 12 --json ../err111.json
python3 scripts/run_test262.py --paths built-ins/DisposableStack,built-ins/AsyncDisposableStack,built-ins/SuppressedError,built-ins/AsyncIteratorPrototype,language/statements/using,language/statements/await-using --both-modes --jobs 3 --timeout 12 --json ../resource112.json
python3 scripts/run_test262.py --paths built-ins/Error,built-ins/NativeErrors,built-ins/SuppressedError,built-ins/AggregateError --both-modes --jobs 3 --timeout 12 --json ../err113.json
python3 scripts/run_test262.py --paths built-ins/DisposableStack,built-ins/AsyncDisposableStack,built-ins/SuppressedError,built-ins/AsyncIteratorPrototype,language/statements/using,language/statements/await-using --both-modes --jobs 3 --timeout 12 --json ../resource113.json
python3 scripts/run_test262.py --paths language/expressions/dynamic-import,language/module-code,language/import --both-modes --jobs 3 --timeout 12 --json ../modules114.json
python3 scripts/run_test262.py --paths built-ins/DisposableStack,built-ins/AsyncDisposableStack,built-ins/SuppressedError,built-ins/AsyncIteratorPrototype,language/statements/using,language/statements/await-using --both-modes --jobs 3 --timeout 12 --json ../resource116.json
python3 scripts/run_test262.py --paths language/expressions/dynamic-import,language/module-code,language/import --both-modes --jobs 3 --timeout 12 --json ../modules119.json
python3 scripts/run_test262.py --paths language/import/import-defer,language/expressions/dynamic-import/import-defer,language/module-code/namespace --both-modes --jobs 3 --timeout 12 --json ../defer119.json
python3 scripts/run_test262.py --paths language/import/import-attributes,language/import/import-bytes,language/expressions/dynamic-import/import-attributes,language/import/import-defer/deferred-namespace-object --both-modes --jobs 3 --timeout 12 --json ../dataimp120.json
python3 scripts/run_test262.py --paths language/import/import-defer,language/expressions/dynamic-import/import-defer,language/module-code/namespace --both-modes --jobs 3 --timeout 12 --json ../defer121.json
python3 scripts/run_test262.py --paths language/module-code/top-level-await,language/import/import-defer,language/expressions/dynamic-import/import-defer,language/module-code/namespace --both-modes --jobs 3 --timeout 12 --json ../tla124.json
python3 scripts/run_test262.py --paths language/expressions/dynamic-import,language/module-code,language/import --both-modes --jobs 3 --timeout 12 --json ../modules125.json
python3 scripts/run_test262.py --paths language/module-code/top-level-await,language/import/import-defer,language/expressions/dynamic-import/import-defer,language/module-code/namespace --both-modes --jobs 3 --timeout 12 --json ../tla126.json
python3 scripts/run_test262.py --paths language/expressions/dynamic-import,language/module-code,language/import --both-modes --jobs 3 --timeout 12 --json ../modules126.json
python3 scripts/run_test262.py --paths built-ins/AbstractModuleSource,language/module-code/source-phase-import,language/module-code/ambiguous-export-bindings,staging/source-phase-imports --both-modes --jobs 3 --timeout 12 --json ../sources127.json
python3 scripts/run_test262.py --paths language/expressions/dynamic-import,language/module-code,language/import --both-modes --jobs 3 --timeout 12 --json ../modules127.json
python3 scripts/run_test262.py --paths language/expressions/dynamic-import,language/module-code,language/import --both-modes --jobs 3 --timeout 12 --json ../modules128.json
python3 scripts/run_test262.py --paths built-ins/Array/from,built-ins/Array/of,built-ins/Array/fromAsync --both-modes --jobs 3 --timeout 12 --json ../arrfrom127.json
python3 scripts/run_test262.py --paths built-ins/Array/from,built-ins/Array/of,built-ins/Array/fromAsync --both-modes --jobs 3 --timeout 12 --json ../arrfrom129.json
python3 scripts/run_test262.py --paths built-ins/Array/from,built-ins/Array/of,built-ins/Array/fromAsync --both-modes --jobs 3 --timeout 12 --json ../arrfrom130.json
python3 scripts/run_test262.py --paths built-ins/Array/fromAsync --both-modes --jobs 3 --timeout 12 --json ../afa130.json
python3 scripts/run_test262.py --paths "$(cd test262/vendor/test262/test && find intl402/Temporal -type f -name '*.js' | grep -E '(coptic|ethiopic|ethioaa|islamic-civil|islamic-tbla|indian|persian)\.js$' | LC_ALL=C sort | paste -sd,)" --both-modes --jobs 3 --timeout 12 --json ../cal7130.json
python3 scripts/run_test262.py --paths "$(cd test262/vendor/test262/test && find intl402/Temporal -type f -name '*.js' | grep -E '(coptic|ethiopic|ethioaa|islamic-civil|islamic-tbla|indian|persian)\.js$' | LC_ALL=C sort | paste -sd,)" --both-modes --jobs 3 --timeout 12 --json ../cal7131.json
python3 scripts/run_test262.py --paths "$(cd test262/vendor/test262/test && find intl402/Temporal -type f -name '*.js' | grep -E '(coptic|ethiopic|ethioaa|islamic-civil|islamic-tbla|indian|persian|islamic-umalqura)\.js$' | LC_ALL=C sort | paste -sd,)" --both-modes --jobs 3 --timeout 12 --json ../cal8132.json
python3 scripts/run_test262.py --paths "$(cd test262/vendor/test262/test && find intl402/Temporal -type f -name '*.js' | grep -E '(chinese|dangi|hebrew)\.js$' | LC_ALL=C sort | paste -sd,)" --both-modes --jobs 3 --timeout 12 --json ../cal3133.json
python3 scripts/run_test262.py --paths "$(cd test262/vendor/test262/test && find intl402/Temporal -type f -name '*.js' | grep -E '(chinese|dangi|hebrew)\.js$' | LC_ALL=C sort | paste -sd,)" --both-modes --jobs 3 --timeout 12 --json ../cal3134.json
python3 scripts/run_test262.py --paths intl402/Temporal/PlainMonthDay --both-modes --jobs 3 --timeout 12 --json ../md135.json
python3 scripts/run_test262.py --paths intl402/Temporal/PlainMonthDay --both-modes --jobs 3 --timeout 12 --json ../md136.json
python3 scripts/run_test262.py --paths "$(cd test262/vendor/test262/test && find intl402/Temporal -type f -name '*.js' | grep -E '(chinese|dangi|hebrew)\.js$' | LC_ALL=C sort | paste -sd,)" --both-modes --jobs 3 --timeout 12 --json ../cal3136.json
python3 scripts/run_test262.py --paths intl402/Temporal --both-modes --jobs 4 --timeout 12 --json ../itcal137.json
python3 scripts/run_test262.py --paths "$(cd test262/vendor/test262/test && find intl402/Temporal -type f -name '*.js' | grep -E '(chinese|dangi|hebrew)\.js$' | LC_ALL=C sort | paste -sd,)" --both-modes --jobs 3 --timeout 12 --json ../cal3138.json
python3 scripts/run_test262.py --paths intl402/Temporal/PlainMonthDay --both-modes --jobs 3 --timeout 12 --json ../md138.json
python3 scripts/run_test262.py --paths language/statements/class/subclass,language/statements/class/subclass-builtins,language/expressions/class/subclass-builtins,language/statements/class/definition --both-modes --jobs 3 --timeout 12 --json ../subclass143.json
python3 scripts/run_test262.py --paths language/statements/class/subclass,language/statements/class/subclass-builtins,language/expressions/class/subclass-builtins,language/statements/class/definition --both-modes --jobs 3 --timeout 12 --json ../subclass144.json
python3 scripts/run_test262.py --paths language/statements/class,language/expressions/class --both-modes --jobs 5 --timeout 12 --json ../clboth139.json
python3 scripts/run_test262.py --paths built-ins/Uint8Array --both-modes --jobs 3 --timeout 12 --json ../u8145.json
python3 scripts/run_test262.py --paths "$(python3 -c 'import json; print(",".join(sorted(set(x["test"].split(" ")[0] for x in json.load(open("../itcal137.json"))["failures"]))))')" --both-modes --jobs 4 --timeout 12 --json ../tzq147.json
python3 scripts/run_test262.py --paths intl402/Intl,intl402/Temporal/ZonedDateTime --both-modes --jobs 3 --timeout 12 --json ../intl148.json
python3 scripts/run_test262.py --paths "$(python3 -c 'import json; print(",".join(sorted(set(x["test"].split(" ")[0] for x in json.load(open("../tzq147.json"))["failures"] if "LocaleString" not in x["test"]))))')" --both-modes --jobs 4 --timeout 12 --json ../tzdr150.json
python3 scripts/run_test262.py --paths intl402/Intl/supportedValuesOf/timeZones-include-non-continental.js,intl402/Temporal/ZonedDateTime/prototype/getTimeZoneTransition/transition-at-instant-boundaries.js,intl402/Temporal/ZonedDateTime/prototype/round/round-dst-boundaries.js,intl402/Temporal/ZonedDateTime/prototype/until/same-date-reverse-wallclock.js,intl402/Temporal/ZonedDateTime/from/zoneddatetime-sub-minute-offset.js,intl402/Temporal/Duration/prototype/total/dst-day-length.js,intl402/Temporal/Duration/prototype/round/dst-rounding-result.js,intl402/Temporal/PlainDate/from/canonicalize-era-codes.js --both-modes --jobs 2 --timeout 12 --json ../zci150.json
python3 scripts/run_test262.py --paths built-ins/Temporal --both-modes --jobs 5 --timeout 12 --json ../temp147.json
python3 scripts/run_test262.py --paths intl402/Temporal --both-modes --jobs 4 --timeout 12 --json ../itcal150.json
python3 scripts/run_test262.py --paths intl402/Intl/getCanonicalLocales,intl402/Locale --both-modes --jobs 4 --timeout 12 --json ../locale152.json
python3 scripts/run_test262.py --paths built-ins/Temporal,intl402/Temporal --both-modes --jobs 7 --timeout 12 --json ../tall153.json
python3 scripts/run_test262.py --paths intl402/Intl/getCanonicalLocales,intl402/Locale --both-modes --jobs 4 --timeout 12 --json ../locale155.json
python3 scripts/run_test262.py --paths intl402/Collator,intl402/String,built-ins/String/prototype/localeCompare,built-ins/String/prototype/toLocaleLowerCase,built-ins/String/prototype/toLocaleUpperCase --both-modes --jobs 5 --timeout 12 --json ../collstr157.json
python3 scripts/run_test262.py --paths intl402/Intl/getCanonicalLocales,intl402/Locale,intl402/Collator,intl402/String,intl402/NumberFormat,intl402/Number,intl402/BigInt --both-modes --jobs 6 --timeout 12 --json ../intl161.json
python3 scripts/run_test262.py --paths intl402/Intl/getCanonicalLocales,intl402/Locale,intl402/Collator,intl402/String,intl402/NumberFormat,intl402/Number,intl402/BigInt --both-modes --jobs 6 --timeout 12 --json ../intl162.json
python3 scripts/run_test262.py --paths intl402/DateTimeFormat,intl402/Date,intl402/Temporal/Instant/prototype/toLocaleString,intl402/Temporal/ZonedDateTime/prototype/toLocaleString,intl402/Temporal/PlainDateTime/prototype/toLocaleString,intl402/Temporal/PlainDate/prototype/toLocaleString,intl402/Temporal/PlainMonthDay/prototype/toLocaleString,intl402/Temporal/PlainYearMonth/prototype/toLocaleString,intl402/Temporal/PlainTime/prototype/toLocaleString --both-modes --jobs 5 --timeout 12 --json ../dt164.json
python3 scripts/run_test262.py --paths intl402/DateTimeFormat,intl402/Date,intl402/Temporal/Instant/prototype/toLocaleString,intl402/Temporal/ZonedDateTime/prototype/toLocaleString,intl402/Temporal/PlainDateTime/prototype/toLocaleString,intl402/Temporal/PlainDate/prototype/toLocaleString,intl402/Temporal/PlainMonthDay/prototype/toLocaleString,intl402/Temporal/PlainYearMonth/prototype/toLocaleString,intl402/Temporal/PlainTime/prototype/toLocaleString,intl402/ListFormat --both-modes --jobs 5 --timeout 12 --json ../dt166.json
python3 scripts/run_test262.py --paths intl402/Intl/getCanonicalLocales,intl402/Locale,intl402/Collator,intl402/String,intl402/NumberFormat,intl402/Number,intl402/BigInt,intl402/DateTimeFormat,intl402/Date,intl402/Temporal/Instant/prototype/toLocaleString,intl402/Temporal/ZonedDateTime/prototype/toLocaleString,intl402/Temporal/PlainDateTime/prototype/toLocaleString,intl402/Temporal/PlainDate/prototype/toLocaleString,intl402/Temporal/PlainMonthDay/prototype/toLocaleString,intl402/Temporal/PlainYearMonth/prototype/toLocaleString,intl402/Temporal/PlainTime/prototype/toLocaleString,intl402/ListFormat,intl402/PluralRules,intl402/RelativeTimeFormat,intl402/DurationFormat,intl402/Temporal/Duration/prototype/toLocaleString --both-modes --jobs 5 --timeout 12 --json ../intl171.json
python3 scripts/run_test262.py --paths intl402/DisplayNames --both-modes --jobs 4 --timeout 12 --json build/dn173.json
python3 scripts/run_test262.py --paths intl402 --both-modes --jobs 5 --timeout 12 --json ../allintl175.json
python3 scripts/run_test262.py --paths built-ins/Math --both-modes --jobs 4 --timeout 12 --json ../math184.json
python3 scripts/run_test262.py --paths language/literals,language/expressions/assignment,language/expressions/assignmenttargettype,language/expressions/arrow-function,language/expressions/object,language/expressions/async-arrow-function,language/expressions/compound-assignment,language/expressions/modulus,language/expressions/super --both-modes --jobs 5 --timeout 12 --json ../syntax184.json
python3 scripts/run_test262.py --paths intl402 --both-modes --jobs 5 --timeout 12 --json ../allintl185.json
python3 scripts/run_test262.py --paths built-ins/Object,built-ins/Proxy,built-ins/Reflect,built-ins/Function/prototype/Symbol.hasInstance,language/expressions/instanceof,annexB/built-ins/Object,staging/sm/object,staging/sm/Proxy --both-modes --jobs 5 --timeout 12 --json ../obj191.json
python3 scripts/run_test262.py --paths annexB/language,language/expressions/assignmenttargettype,language/statements/if,language/statements/switch,language/comments --both-modes --jobs 3 --timeout 12 --json ../annex193.json
python3 scripts/run_test262.py --paths annexB/built-ins/RegExp,annexB/language/literals/regexp,language/expressions/optional-chaining,language/expressions/coalesce,language/expressions/exponentiation,language/block-scope,language/white-space,language/comments,annexB/language/statements --both-modes --jobs 3 --timeout 12 --json ../rx199.json
python3 scripts/run_test262.py --paths built-ins/Function,built-ins/ThrowTypeError,language/arguments-object,language/expressions/optional-chaining --both-modes --jobs 3 --timeout 12 --json ../func202.json
python3 scripts/run_test262.py --paths built-ins/FinalizationRegistry,built-ins/WeakRef,built-ins/Object/seal/seal-finalizationregistry.js,language/expressions/optional-chaining,annexB/built-ins/RegExp,annexB/language/literals/regexp,staging/sm/Proxy/revoked-get-function-realm-typeerror.js,staging/sm/extensions/ArrayBuffer-slice-arguments-detaching.js,staging/sm/extensions/DataView-construct-arguments-detaching.js,staging/sm/extensions/DataView-set-arguments-detaching.js,staging/sm/extensions/dataview.js,staging/sm/extensions/recursion.js,staging/sm/extensions/regress-650753.js,staging/sm/extensions/typedarray-set-detach.js,staging/sm/extensions/weakmap.js,staging/sm/generators/gen-with-call-obj.js,staging/sm/generators/iteration.js,staging/sm/object/clear-dictionary-accessor-getset.js,staging/sm/regress/regress-1507322-deep-weakmap.js,staging/sm/regress/regress-592556-c35.js,staging/sm/regress/regress-596103.js,staging/sm/statements/for-in-with-gc-and-unvisited-deletion.js --both-modes --jobs 3 --timeout 15 --json ../combined204.json
python3 scripts/run_test262.py --paths built-ins/WeakMap,built-ins/WeakSet,built-ins/WeakRef,built-ins/FinalizationRegistry --both-modes --jobs 3 --timeout 15 --json ../weak205.json
python3 scripts/run_test262.py --paths built-ins/Proxy/revocable/tco-fn-realm.js,language/expressions/call/tco-call-args.js,language/expressions/call/tco-member-args.js,language/expressions/call/tco-non-eval-function-dynamic.js,language/expressions/call/tco-non-eval-function.js,language/expressions/call/tco-non-eval-global.js,language/expressions/call/tco-non-eval-with.js,language/expressions/coalesce/tco-pos-null.js,language/expressions/coalesce/tco-pos-undefined.js,language/expressions/comma/tco-final.js,language/expressions/conditional/tco-cond.js,language/expressions/conditional/tco-pos.js,language/expressions/logical-and/tco-right.js,language/expressions/logical-or/tco-right.js,language/expressions/tagged-template/tco-call.js,language/expressions/tagged-template/tco-member.js,language/expressions/tco-pos.js,language/statements/block/tco-stmt-list.js,language/statements/block/tco-stmt.js,language/statements/do-while/tco-body.js,language/statements/for/tco-const-body.js,language/statements/for/tco-let-body.js,language/statements/for/tco-lhs-body.js,language/statements/for/tco-var-body.js,language/statements/if/tco-else-body.js,language/statements/if/tco-if-body.js,language/statements/labeled/tco.js,language/statements/return/tco.js,language/statements/switch/tco-case-body-dflt.js,language/statements/switch/tco-case-body.js,language/statements/switch/tco-dftl-body.js,language/statements/try/tco-catch-finally.js,language/statements/try/tco-catch.js,language/statements/try/tco-finally.js,language/statements/while/tco-body.js,staging/sm/extensions/recursion.js --both-modes --jobs 3 --timeout 15 --json ../tco209.json
python3 scripts/run_test262.py --paths built-ins/WeakMap,built-ins/WeakSet,built-ins/Map,built-ins/Set,staging/sm/regress/regress-1507322-deep-weakmap.js --both-modes --jobs 4 --timeout 15 --json ../col209.json
python3 scripts/run_test262.py --paths built-ins/parseFloat,built-ins/parseInt,built-ins/Number,staging/sm/Number,staging/sm/global/parseInt-01.js --both-modes --jobs 3 --timeout 12 --json ../nums211.json
python3 scripts/run_test262.py --paths built-ins/Atomics --both-modes --jobs 3 --timeout 12 --json ../atom211.json
python3 scripts/run_test262.py --paths built-ins/ShadowRealm,language/module-code/top-level-await,language/module-code/namespace,language/import/import-attributes,language/import/import-bytes,language/import/import-defer/evaluation-triggers,language/module-code/source-phase-import,staging/source-phase-imports --both-modes --jobs 4 --timeout 12 --json ../realm213.json
python3 scripts/run_test262.py --paths language/eval-code/indirect/non-string-primitive.js,language/eval-code/indirect/non-string-object.js,language/eval-code/direct/non-string-object.js,language/eval-code/direct/non-string-primitive.js --both-modes --jobs 2 --timeout 12 --json ../nonstring217.json
python3 scripts/run_test262.py --paths language/expressions/delete,language/expressions/in,language/expressions/optional-chaining,language/expressions/new.target,language/expressions/property-accessors,language/statements/continue,language/statements/break,language/statements/labeled,language/expressions/less-than,language/expressions/greater-than,language/expressions/less-than-or-equal,language/expressions/greater-than-or-equal,language/expressions/bitwise-and,language/expressions/bitwise-or,language/expressions/bitwise-xor,language/expressions/left-shift,language/expressions/right-shift,language/expressions/unsigned-right-shift --both-modes --jobs 3 --timeout 12 --json ../ops217.json
python3 scripts/run_test262.py --paths language/identifiers,staging/sm/String,built-ins/Function/prototype/toString,language/expressions/array --both-modes --jobs 3 --timeout 20 --json ../big219.json
python3 scripts/run_test262.py --paths built-ins/Atomics --both-modes --jobs 3 --timeout 12 --json ../atom221.json
python3 scripts/run_test262.py --paths language/global-code,language/identifier-resolution,language/expressions/new.target --both-modes --jobs 3 --timeout 15 --json ../global222.json
python3 scripts/run_test262.py --paths built-ins/AsyncFromSyncIteratorPrototype --both-modes --jobs 3 --timeout 15 --json ../async222.json
python3 scripts/run_test262.py --paths language/statements/class,language/expressions/class,staging/sm/class,staging/decorators,built-ins/Object/getPrototypeOf,built-ins/Reflect/getPrototypeOf --both-modes --jobs 4 --timeout 12 --json ../cl218.json
python3 scripts/run_test262.py --paths staging/sm/String,built-ins/String/prototype/replace,built-ins/String/prototype/replaceAll,built-ins/RegExp/prototype/Symbol.replace --both-modes --jobs 3 --timeout 15 --json ../repl221.json
python3 scripts/run_test262.py --paths built-ins/WeakRef,built-ins/WeakMap,built-ins/WeakSet,built-ins/FinalizationRegistry --both-modes --jobs 3 --timeout 15 --json ../gc222.json
python3 scripts/run_test262.py --paths staging/sm/Function,built-ins/Function,language/expressions/arrow-function,staging/sm/RegExp,built-ins/RegExp/prototype/exec --both-modes --jobs 3 --timeout 15 --json ../fun223all.json
python3 scripts/run_test262.py --paths built-ins/Math,staging/sm/Math --both-modes --jobs 3 --timeout 15 --json ../math224.json
python3 scripts/run_test262.py --paths language/eval-code,annexB/language/eval-code --both-modes --jobs 3 --timeout 15 --json ../eval226.json
python3 scripts/run_test262.py --paths staging/sm/Array,staging/sm/Date,staging/sm/TypedArray,staging/sm/Reflect,staging/sm/expressions,staging/decorators,staging/Temporal,language/statements/let,language/statements/for,staging/sm/async-functions --both-modes --jobs 3 --timeout 15 --json ../focus225.json
python3 scripts/run_test262.py --paths built-ins/TypedArrayConstructors/ctors,built-ins/Object/seal,built-ins/Object/isSealed,built-ins/Object/preventExtensions,built-ins/Object/freeze,built-ins/Object/isFrozen,built-ins/Reflect/preventExtensions --both-modes --jobs 3 --timeout 15 --json ../tarr225.json
python3 scripts/run_test262.py --paths built-ins/Function,annexB/built-ins/Function --both-modes --jobs 3 --timeout 15 --json ../func226.json
python3 scripts/run_test262.py --paths annexB/language/function-code,annexB/language/statements,staging/sm/lexical-environment --both-modes --jobs 3 --timeout 15 --json ../ann226.json
python3 scripts/run_test262.py --paths language/eval-code,annexB/language/eval-code --both-modes --jobs 3 --timeout 15 --json ../eval227.json
python3 scripts/run_test262.py --paths built-ins/TypedArray/prototype/keys,built-ins/TypedArray/prototype/values,built-ins/TypedArray/prototype/entries,built-ins/Array/prototype/indexOf,built-ins/Array/prototype/includes,built-ins/TypedArray/out-of-bounds-behaves-like-detached.js --both-modes --jobs 3 --timeout 15 --json ../array228.json
python3 scripts/run_test262.py --paths built-ins/ShadowRealm/prototype/evaluate,built-ins/AsyncGeneratorFunction,built-ins/AsyncFunction,built-ins/GeneratorFunction --both-modes --jobs 3 --timeout 15 --json ../realms230.json
python3 scripts/run_test262.py --paths language/eval-code,annexB/language/eval-code --both-modes --jobs 3 --timeout 15 --json ../eval230.json
python3 scripts/run_test262.py --paths built-ins/Function,annexB/built-ins/Function --both-modes --jobs 3 --timeout 15 --json ../ct230.json
python3 scripts/run_test262.py --paths language/eval-code,annexB/language/eval-code --both-modes --jobs 3 --timeout 15 --json ../eval232.json
python3 scripts/run_test262.py --paths built-ins/ShadowRealm/prototype/evaluate,built-ins/AsyncGeneratorFunction,built-ins/AsyncFunction,built-ins/GeneratorFunction --both-modes --jobs 3 --timeout 15 --json ../realms232.json
python3 scripts/run_test262.py --paths annexB/language/function-code,annexB/language/statements,staging/sm/lexical-environment --both-modes --jobs 3 --timeout 15 --json ../ann232.json
python3 scripts/run_test262.py --paths built-ins/Function,annexB/built-ins/Function --both-modes --jobs 3 --timeout 15 --json ../func232.json
python3 scripts/run_test262.py --paths staging/decorators,staging/sm/lexical-environment --both-modes --jobs 3 --timeout 15 --json ../staging234.json
python3 scripts/run_test262.py --paths built-ins/Function,annexB/built-ins/Function,built-ins/ShadowRealm/prototype/evaluate,built-ins/AsyncGeneratorFunction,built-ins/AsyncFunction,built-ins/GeneratorFunction,built-ins/Date/proto-from-ctor-realm-zero.js,built-ins/Date/proto-from-ctor-realm-one.js,built-ins/Date/proto-from-ctor-realm-two.js --both-modes --jobs 3 --timeout 15 --json ../construct234.json
python3 scripts/run_test262.py --paths language/eval-code,annexB/language/eval-code --both-modes --jobs 3 --timeout 15 --json ../eval234.json
python3 scripts/run_test262.py --paths built-ins/ShadowRealm/prototype/evaluate --both-modes --jobs 3 --timeout 15 --json ../shadow239.json
python3 scripts/run_test262.py --paths language/eval-code,annexB/language/eval-code --both-modes --jobs 3 --timeout 15 --json ../eval239.json
python3 scripts/run_test262.py --paths built-ins/Function,annexB/built-ins/Function,built-ins/ShadowRealm/prototype/evaluate,built-ins/AsyncGeneratorFunction,built-ins/AsyncFunction,built-ins/GeneratorFunction,built-ins/Date/proto-from-ctor-realm-zero.js,built-ins/Date/proto-from-ctor-realm-one.js,built-ins/Date/proto-from-ctor-realm-two.js --both-modes --jobs 3 --timeout 15 --json ../construct239.json
python3 scripts/run_test262.py --paths built-ins/AggregateError/proto-from-ctor-realm.js,built-ins/Array/from/proto-from-ctor-realm.js,built-ins/Array/of/proto-from-ctor-realm.js,built-ins/Array/proto-from-ctor-realm-one.js,built-ins/Array/proto-from-ctor-realm-two.js,built-ins/Array/proto-from-ctor-realm-zero.js,built-ins/Array/prototype/concat/create-proto-from-ctor-realm-array.js,built-ins/Array/prototype/concat/create-proto-from-ctor-realm-non-array.js,built-ins/Array/prototype/filter/create-proto-from-ctor-realm-array.js,built-ins/Array/prototype/filter/create-proto-from-ctor-realm-non-array.js,built-ins/Array/prototype/map/create-proto-from-ctor-realm-array.js,built-ins/Array/prototype/map/create-proto-from-ctor-realm-non-array.js,built-ins/Array/prototype/slice/create-proto-from-ctor-realm-array.js,built-ins/Array/prototype/slice/create-proto-from-ctor-realm-non-array.js,built-ins/Array/prototype/splice/create-proto-from-ctor-realm-array.js,built-ins/Array/prototype/splice/create-proto-from-ctor-realm-non-array.js,built-ins/ArrayBuffer/proto-from-ctor-realm.js,built-ins/AsyncDisposableStack/proto-from-ctor-realm.js,built-ins/AsyncFunction/proto-from-ctor-realm.js,built-ins/AsyncGeneratorFunction/proto-from-ctor-realm-prototype.js,built-ins/AsyncGeneratorFunction/proto-from-ctor-realm.js,built-ins/Boolean/proto-from-ctor-realm.js,built-ins/DataView/proto-from-ctor-realm-sab.js,built-ins/DataView/proto-from-ctor-realm.js,built-ins/Date/proto-from-ctor-realm-one.js,built-ins/Date/proto-from-ctor-realm-two.js,built-ins/Date/proto-from-ctor-realm-zero.js,built-ins/DisposableStack/proto-from-ctor-realm.js,built-ins/Error/proto-from-ctor-realm.js,built-ins/FinalizationRegistry/proto-from-ctor-realm.js,built-ins/Function/proto-from-ctor-realm-prototype.js,built-ins/Function/proto-from-ctor-realm.js,built-ins/Function/prototype/bind/proto-from-ctor-realm.js,built-ins/GeneratorFunction/proto-from-ctor-realm-prototype.js,built-ins/GeneratorFunction/proto-from-ctor-realm.js,built-ins/Iterator/proto-from-ctor-realm.js,built-ins/Map/proto-from-ctor-realm.js,built-ins/NativeErrors/EvalError/proto-from-ctor-realm.js,built-ins/NativeErrors/RangeError/proto-from-ctor-realm.js,built-ins/NativeErrors/ReferenceError/proto-from-ctor-realm.js,built-ins/NativeErrors/SyntaxError/proto-from-ctor-realm.js,built-ins/NativeErrors/TypeError/proto-from-ctor-realm.js,built-ins/NativeErrors/URIError/proto-from-ctor-realm.js,built-ins/Number/proto-from-ctor-realm.js,built-ins/Object/proto-from-ctor-realm.js,built-ins/Promise/proto-from-ctor-realm.js,built-ins/RegExp/proto-from-ctor-realm.js,built-ins/RegExp/prototype/Symbol.split/splitter-proto-from-ctor-realm.js,built-ins/Set/proto-from-ctor-realm.js,built-ins/SharedArrayBuffer/proto-from-ctor-realm.js,built-ins/String/proto-from-ctor-realm.js,built-ins/SuppressedError/proto-from-ctor-realm.js,built-ins/TypedArrayConstructors/ctors-bigint/buffer-arg/proto-from-ctor-realm-sab.js,built-ins/TypedArrayConstructors/ctors-bigint/buffer-arg/proto-from-ctor-realm.js,built-ins/TypedArrayConstructors/ctors-bigint/length-arg/proto-from-ctor-realm.js,built-ins/TypedArrayConstructors/ctors-bigint/no-args/proto-from-ctor-realm.js,built-ins/TypedArrayConstructors/ctors-bigint/object-arg/proto-from-ctor-realm.js,built-ins/TypedArrayConstructors/ctors-bigint/typedarray-arg/proto-from-ctor-realm.js,built-ins/TypedArrayConstructors/ctors/buffer-arg/proto-from-ctor-realm-sab.js,built-ins/TypedArrayConstructors/ctors/buffer-arg/proto-from-ctor-realm.js,built-ins/TypedArrayConstructors/ctors/length-arg/proto-from-ctor-realm.js,built-ins/TypedArrayConstructors/ctors/no-args/proto-from-ctor-realm.js,built-ins/TypedArrayConstructors/ctors/object-arg/proto-from-ctor-realm.js,built-ins/TypedArrayConstructors/ctors/typedarray-arg/proto-from-ctor-realm.js,built-ins/WeakMap/proto-from-ctor-realm.js,built-ins/WeakRef/proto-from-ctor-realm.js,built-ins/WeakSet/proto-from-ctor-realm.js,intl402/Collator/proto-from-ctor-realm.js,intl402/DateTimeFormat/proto-from-ctor-realm.js,intl402/DisplayNames/proto-from-ctor-realm.js,intl402/ListFormat/constructor/constructor/proto-from-ctor-realm.js,intl402/Locale/proto-from-ctor-realm.js,intl402/NumberFormat/proto-from-ctor-realm.js,intl402/PluralRules/proto-from-ctor-realm.js,intl402/RelativeTimeFormat/constructor/constructor/proto-from-ctor-realm.js,intl402/Segmenter/constructor/constructor/proto-from-ctor-realm.js,intl402/Segmenter/proto-from-ctor-realm.js,built-ins/Function/prototype/bind/get-fn-realm.js --both-modes --jobs 3 --timeout 15 --json ../realm243.json
python3 scripts/run_test262.py --paths annexB/language/global-code/block-decl-global-existing-global-init.js,annexB/language/global-code/if-decl-else-decl-a-global-existing-global-init.js,annexB/language/global-code/if-decl-else-decl-b-global-existing-global-init.js,annexB/language/global-code/if-decl-else-stmt-global-existing-global-init.js,annexB/language/global-code/if-decl-no-else-global-existing-global-init.js,annexB/language/global-code/if-stmt-else-decl-global-existing-global-init.js,built-ins/AggregateError/proto-from-ctor-realm.js,built-ins/ArrayBuffer/proto-from-ctor-realm.js,built-ins/DataView/proto-from-ctor-realm-sab.js,built-ins/DataView/proto-from-ctor-realm.js,built-ins/Date/proto-from-ctor-realm-one.js,built-ins/Date/proto-from-ctor-realm-two.js,built-ins/Date/proto-from-ctor-realm-zero.js,built-ins/Error/proto-from-ctor-realm.js,built-ins/Function/prototype/bind/get-fn-realm.js,built-ins/Iterator/proto-from-ctor-realm.js,built-ins/Map/proto-from-ctor-realm.js,built-ins/NativeErrors/EvalError/proto-from-ctor-realm.js,built-ins/NativeErrors/RangeError/proto-from-ctor-realm.js,built-ins/NativeErrors/ReferenceError/proto-from-ctor-realm.js,built-ins/NativeErrors/SyntaxError/proto-from-ctor-realm.js,built-ins/NativeErrors/TypeError/proto-from-ctor-realm.js,built-ins/NativeErrors/URIError/proto-from-ctor-realm.js,built-ins/Promise/proto-from-ctor-realm.js,built-ins/Set/proto-from-ctor-realm.js,built-ins/SharedArrayBuffer/proto-from-ctor-realm.js,built-ins/SuppressedError/proto-from-ctor-realm.js,built-ins/TypedArrayConstructors/ctors-bigint/buffer-arg/proto-from-ctor-realm-sab.js,built-ins/TypedArrayConstructors/ctors-bigint/buffer-arg/proto-from-ctor-realm.js,built-ins/TypedArrayConstructors/ctors-bigint/length-arg/proto-from-ctor-realm.js,built-ins/TypedArrayConstructors/ctors-bigint/no-args/proto-from-ctor-realm.js,built-ins/TypedArrayConstructors/ctors-bigint/object-arg/proto-from-ctor-realm.js,built-ins/TypedArrayConstructors/ctors-bigint/typedarray-arg/proto-from-ctor-realm.js,built-ins/TypedArrayConstructors/ctors/buffer-arg/proto-from-ctor-realm-sab.js,built-ins/TypedArrayConstructors/ctors/buffer-arg/proto-from-ctor-realm.js,built-ins/TypedArrayConstructors/ctors/length-arg/proto-from-ctor-realm.js,built-ins/TypedArrayConstructors/ctors/no-args/proto-from-ctor-realm.js,built-ins/TypedArrayConstructors/ctors/object-arg/proto-from-ctor-realm.js,built-ins/TypedArrayConstructors/ctors/typedarray-arg/proto-from-ctor-realm.js,built-ins/WeakMap/proto-from-ctor-realm.js,built-ins/WeakSet/proto-from-ctor-realm.js,intl402/Collator/proto-from-ctor-realm.js,intl402/DateTimeFormat/proto-from-ctor-realm.js,intl402/DisplayNames/proto-from-ctor-realm.js,intl402/ListFormat/constructor/constructor/proto-from-ctor-realm.js,intl402/Locale/proto-from-ctor-realm.js,intl402/NumberFormat/proto-from-ctor-realm.js,intl402/PluralRules/proto-from-ctor-realm.js,intl402/RelativeTimeFormat/constructor/constructor/proto-from-ctor-realm.js,intl402/Segmenter/constructor/constructor/proto-from-ctor-realm.js,intl402/Segmenter/proto-from-ctor-realm.js,language/expressions/assignment/S11.13.1_A6_T1.js,language/expressions/assignment/S11.13.1_A6_T2.js,language/expressions/compound-assignment/S11.13.2_A6.10_T1.js,language/expressions/compound-assignment/S11.13.2_A6.11_T1.js,language/expressions/compound-assignment/S11.13.2_A6.1_T1.js,language/expressions/compound-assignment/S11.13.2_A6.2_T1.js,language/expressions/compound-assignment/S11.13.2_A6.3_T1.js,language/expressions/compound-assignment/S11.13.2_A6.4_T1.js,language/expressions/compound-assignment/S11.13.2_A6.5_T1.js,language/expressions/compound-assignment/S11.13.2_A6.6_T1.js,language/expressions/compound-assignment/S11.13.2_A6.7_T1.js,language/expressions/compound-assignment/S11.13.2_A6.8_T1.js,language/expressions/compound-assignment/S11.13.2_A6.9_T1.js,language/expressions/tagged-template/cache-eval-inner-function.js,language/statements/try/completion-values.js,staging/sm/Array/species.js,staging/sm/extensions/function-caller-skips-eval-frames.js,staging/sm/regress/regress-602621.js,staging/sm/statements/arrow-function-in-for-statement-head.js,staging/sm/statements/try-completion.js --both-modes --jobs 3 --timeout 15 --json ../replay243.json
python3 scripts/run_test262.py --paths staging/sm/strict --both-modes --jobs 3 --timeout 15 --json ../strict246.json
python3 scripts/run_test262.py --paths built-ins/ShadowRealm/prototype/evaluate --both-modes --jobs 3 --timeout 15 --json ../shadow246.json
python3 scripts/run_test262.py --paths language/eval-code,annexB/language/eval-code --both-modes --jobs 3 --timeout 15 --json ../eval246.json
python3 scripts/run_test262.py --paths built-ins/TypedArray/prototype/toSorted,built-ins/TypedArray/prototype/with,built-ins/TypedArray/prototype/toReversed,built-ins/TypedArray/prototype/slice,built-ins/TypedArray/prototype/subarray --both-modes --jobs 3 --timeout 15 --json ../typed246.json
python3 scripts/run_test262.py --paths built-ins/Function,annexB/built-ins/Function,built-ins/ShadowRealm/prototype/evaluate,built-ins/AsyncGeneratorFunction,built-ins/AsyncFunction,built-ins/GeneratorFunction,built-ins/Date/proto-from-ctor-realm-zero.js,built-ins/Date/proto-from-ctor-realm-one.js,built-ins/Date/proto-from-ctor-realm-two.js --both-modes --jobs 3 --timeout 15 --json ../construct246.json
python3 scripts/run_test262.py --paths staging/sm/strict --both-modes --jobs 3 --timeout 15 --json ../strict248.json
python3 scripts/run_test262.py --paths staging/sm --both-modes --jobs 3 --timeout 15 --json ../stages248.json
python3 scripts/run_test262.py --paths language/expressions/call,language/expressions/tagged-template,built-ins/ShadowRealm/prototype/evaluate,staging/sm/strict --both-modes --jobs 3 --timeout 15 --json ../source250.json
python3 scripts/run_test262.py --paths built-ins/AggregateError/proto-from-ctor-realm.js,built-ins/Array/from/proto-from-ctor-realm.js,built-ins/Array/of/proto-from-ctor-realm.js,built-ins/Array/proto-from-ctor-realm-one.js,built-ins/Array/proto-from-ctor-realm-two.js,built-ins/Array/proto-from-ctor-realm-zero.js,built-ins/Array/prototype/concat/create-proto-from-ctor-realm-array.js,built-ins/Array/prototype/concat/create-proto-from-ctor-realm-non-array.js,built-ins/Array/prototype/filter/create-proto-from-ctor-realm-array.js,built-ins/Array/prototype/filter/create-proto-from-ctor-realm-non-array.js,built-ins/Array/prototype/map/create-proto-from-ctor-realm-array.js,built-ins/Array/prototype/map/create-proto-from-ctor-realm-non-array.js,built-ins/Array/prototype/slice/create-proto-from-ctor-realm-array.js,built-ins/Array/prototype/slice/create-proto-from-ctor-realm-non-array.js,built-ins/Array/prototype/splice/create-proto-from-ctor-realm-array.js,built-ins/Array/prototype/splice/create-proto-from-ctor-realm-non-array.js,built-ins/ArrayBuffer/proto-from-ctor-realm.js,built-ins/AsyncDisposableStack/proto-from-ctor-realm.js,built-ins/AsyncFunction/proto-from-ctor-realm.js,built-ins/AsyncGeneratorFunction/proto-from-ctor-realm-prototype.js,built-ins/AsyncGeneratorFunction/proto-from-ctor-realm.js,built-ins/Boolean/proto-from-ctor-realm.js,built-ins/DataView/proto-from-ctor-realm-sab.js,built-ins/DataView/proto-from-ctor-realm.js,built-ins/Date/proto-from-ctor-realm-one.js,built-ins/Date/proto-from-ctor-realm-two.js,built-ins/Date/proto-from-ctor-realm-zero.js,built-ins/DisposableStack/proto-from-ctor-realm.js,built-ins/Error/proto-from-ctor-realm.js,built-ins/FinalizationRegistry/proto-from-ctor-realm.js,built-ins/Function/proto-from-ctor-realm-prototype.js,built-ins/Function/proto-from-ctor-realm.js,built-ins/Function/prototype/bind/proto-from-ctor-realm.js,built-ins/GeneratorFunction/proto-from-ctor-realm-prototype.js,built-ins/GeneratorFunction/proto-from-ctor-realm.js,built-ins/Iterator/proto-from-ctor-realm.js,built-ins/Map/proto-from-ctor-realm.js,built-ins/NativeErrors/EvalError/proto-from-ctor-realm.js,built-ins/NativeErrors/RangeError/proto-from-ctor-realm.js,built-ins/NativeErrors/ReferenceError/proto-from-ctor-realm.js,built-ins/NativeErrors/SyntaxError/proto-from-ctor-realm.js,built-ins/NativeErrors/TypeError/proto-from-ctor-realm.js,built-ins/NativeErrors/URIError/proto-from-ctor-realm.js,built-ins/Number/proto-from-ctor-realm.js,built-ins/Object/proto-from-ctor-realm.js,built-ins/Promise/proto-from-ctor-realm.js,built-ins/RegExp/proto-from-ctor-realm.js,built-ins/RegExp/prototype/Symbol.split/splitter-proto-from-ctor-realm.js,built-ins/Set/proto-from-ctor-realm.js,built-ins/SharedArrayBuffer/proto-from-ctor-realm.js,built-ins/String/proto-from-ctor-realm.js,built-ins/SuppressedError/proto-from-ctor-realm.js,built-ins/TypedArrayConstructors/ctors-bigint/buffer-arg/proto-from-ctor-realm-sab.js,built-ins/TypedArrayConstructors/ctors-bigint/buffer-arg/proto-from-ctor-realm.js,built-ins/TypedArrayConstructors/ctors-bigint/length-arg/proto-from-ctor-realm.js,built-ins/TypedArrayConstructors/ctors-bigint/no-args/proto-from-ctor-realm.js,built-ins/TypedArrayConstructors/ctors-bigint/object-arg/proto-from-ctor-realm.js,built-ins/TypedArrayConstructors/ctors-bigint/typedarray-arg/proto-from-ctor-realm.js,built-ins/TypedArrayConstructors/ctors/buffer-arg/proto-from-ctor-realm-sab.js,built-ins/TypedArrayConstructors/ctors/buffer-arg/proto-from-ctor-realm.js,built-ins/TypedArrayConstructors/ctors/length-arg/proto-from-ctor-realm.js,built-ins/TypedArrayConstructors/ctors/no-args/proto-from-ctor-realm.js,built-ins/TypedArrayConstructors/ctors/object-arg/proto-from-ctor-realm.js,built-ins/TypedArrayConstructors/ctors/typedarray-arg/proto-from-ctor-realm.js,built-ins/WeakMap/proto-from-ctor-realm.js,built-ins/WeakRef/proto-from-ctor-realm.js,built-ins/WeakSet/proto-from-ctor-realm.js,intl402/Collator/proto-from-ctor-realm.js,intl402/DateTimeFormat/proto-from-ctor-realm.js,intl402/DisplayNames/proto-from-ctor-realm.js,intl402/ListFormat/constructor/constructor/proto-from-ctor-realm.js,intl402/Locale/proto-from-ctor-realm.js,intl402/NumberFormat/proto-from-ctor-realm.js,intl402/PluralRules/proto-from-ctor-realm.js,intl402/RelativeTimeFormat/constructor/constructor/proto-from-ctor-realm.js,intl402/Segmenter/constructor/constructor/proto-from-ctor-realm.js,intl402/Segmenter/proto-from-ctor-realm.js,built-ins/Function/prototype/bind/get-fn-realm.js --both-modes --jobs 3 --timeout 15 --json ../realm250.json
python3 scripts/run_test262.py --paths staging/sm/AsyncGenerators/for-await-bad-syntax.js,staging/sm/generators/syntax.js,staging/sm/async-functions/async-property-name-error.js,staging/sm/destructuring/constant-folding.js,staging/sm/expressions/exponentiation-unparenthesised-unary.js --both-modes --jobs 3 --timeout 15 --json ../loops251.json
python3 scripts/run_test262.py --paths language/eval-code,annexB/language/eval-code,language/expressions/call,language/expressions/tagged-template,built-ins/ShadowRealm/prototype/evaluate,staging/sm/strict --both-modes --jobs 3 --timeout 15 --json ../combo251.json
python3 scripts/run_test262.py --paths built-ins/RegExp/prototype/source,language/statements/expression --both-modes --jobs 3 --timeout 15 --json ../regexp251.json
python3 scripts/run_test262.py --paths language/statements/class/subclass/builtin-objects/Function,language/statements/class/subclass/builtin-objects/GeneratorFunction --both-modes --jobs 3 --timeout 15 --json ../sub251.json
python3 scripts/run_test262.py --paths built-ins/RegExp/prototype/source,language/statements/expression --both-modes --jobs 3 --timeout 15 --json ../regexp252.json
python3 scripts/run_test262.py --paths language/expressions/optional-chaining,staging/sm/expressions/optional-chain.js --both-modes --jobs 3 --timeout 15 --json ../opt252.json
python3 scripts/run_test262.py --paths language/statements/class/subclass/builtin-objects/Function,language/statements/class/subclass/builtin-objects/GeneratorFunction --both-modes --jobs 3 --timeout 15 --json ../sub252.json
python3 scripts/run_test262.py --paths staging/sm/Function,staging/sm/global,staging/sm/extensions/cross-global-eval-is-indirect.js --both-modes --jobs 3 --timeout 15 --json ../pat253.json
python3 scripts/run_test262.py --paths staging/sm/global,staging/sm/extensions/cross-global-eval-is-indirect.js --both-modes --jobs 3 --timeout 15 --json ../callbacks254.json
python3 scripts/run_test262.py --paths language/eval-code,annexB/language/eval-code,language/expressions/call,language/expressions/tagged-template,built-ins/ShadowRealm/prototype/evaluate,staging/sm/strict --both-modes --jobs 3 --timeout 15 --json ../combo254.json
python3 scripts/run_test262.py --paths language/comments/hashbang,built-ins/AsyncGeneratorFunction,built-ins/AsyncFunction,built-ins/GeneratorFunction,language/statements/class/subclass/builtin-objects/Function,language/statements/class/subclass/builtin-objects/GeneratorFunction --both-modes --jobs 3 --timeout 15 --json ../ctors256.json
python3 scripts/run_test262.py --paths language/expressions/call,language/expressions/tagged-template,built-ins/ShadowRealm/prototype/evaluate,staging/sm/strict --both-modes --jobs 3 --timeout 15 --json ../source256.json
python3 scripts/run_test262.py --paths staging/sm/regress/regress-554955-2.js,staging/sm/regress/regress-554955-3.js,staging/sm/regress/regress-554955-4.js,staging/sm/regress/regress-554955-5.js,staging/sm/regress/regress-699682.js,staging/sm/String/split-xregexp.js,staging/sm/statements/property-reference-self-assignment.js,staging/sm/expressions/optional-chain-first-expression.js,staging/sm/misc/unicode-escaped-keyword.js --both-modes --jobs 3 --timeout 15 --json ../factory256.json
python3 scripts/run_test262.py --paths staging/sm/regress/regress-554955-2.js,staging/sm/regress/regress-554955-3.js,staging/sm/regress/regress-554955-4.js,staging/sm/regress/regress-554955-5.js,staging/sm/regress/regress-699682.js,staging/sm/String/split-xregexp.js,staging/sm/statements/property-reference-self-assignment.js,staging/sm/expressions/optional-chain-first-expression.js,staging/sm/misc/unicode-escaped-keyword.js --both-modes --jobs 3 --timeout 15 --json ../factory257.json
python3 scripts/run_test262.py --paths language/destructuring/binding,language/statements/variable,language/statements/with --both-modes --jobs 3 --timeout 15 --json ../with258.json
python3 scripts/run_test262.py --paths built-ins/Object/internals/DefineOwnProperty,built-ins/Function/prototype/caller,built-ins/Function/prototype/arguments,built-ins/Function/prototype/caller-arguments,built-ins/Object/seal,built-ins/Object/freeze --both-modes --jobs 3 --timeout 15 --json ../obj258.json
python3 scripts/run_test262.py --paths language/eval-code,annexB/language/eval-code,language/expressions/call,language/expressions/tagged-template,built-ins/ShadowRealm/prototype/evaluate,staging/sm/strict --both-modes --jobs 3 --timeout 15 --json ../combo259.json
python3 scripts/run_test262.py --paths staging/sm/regress/regress-554955-2.js,staging/sm/regress/regress-554955-3.js,staging/sm/regress/regress-554955-4.js,staging/sm/regress/regress-554955-5.js,staging/sm/regress/regress-699682.js,staging/sm/String/split-xregexp.js,staging/sm/statements/property-reference-self-assignment.js,staging/sm/expressions/optional-chain-first-expression.js,staging/sm/misc/unicode-escaped-keyword.js --both-modes --jobs 3 --timeout 15 --json ../factory259.json
python3 scripts/run_test262.py --paths language/eval-code,annexB/language/eval-code,language/expressions/call,language/expressions/tagged-template,built-ins/ShadowRealm/prototype/evaluate,staging/sm/strict --both-modes --jobs 3 --timeout 15 --json ../combo260.json
python3 scripts/run_test262.py --paths staging/sm/PrivateName/illegal-in-identifier-context.js,staging/sm/PrivateName/lexical-presence.js,staging/sm/RegExp/escape.js,staging/sm/class/newTargetDefaults.js,staging/sm/regress/regress-559438.js,staging/sm/ArrayBuffer/slice-species.js --both-modes --jobs 3 --timeout 15 --json ../projection260.json
python3 scripts/run_test262.py --paths staging/sm/PrivateName/illegal-in-identifier-context.js,staging/sm/PrivateName/lexical-presence.js,staging/sm/RegExp/escape.js,staging/sm/class/newTargetDefaults.js,staging/sm/regress/regress-559438.js,staging/sm/ArrayBuffer/slice-species.js --both-modes --jobs 3 --timeout 15 --json ../projection261.json
python3 scripts/run_test262.py --paths staging/sm/AsyncGenerators/for-await-bad-syntax.js,staging/sm/generators/syntax.js,staging/sm/async-functions/async-property-name-error.js,staging/sm/destructuring/constant-folding.js,staging/sm/expressions/exponentiation-unparenthesised-unary.js --both-modes --jobs 3 --timeout 15 --json ../loops261.json
python3 scripts/run_test262.py --paths staging/sm/regress/regress-554955-2.js,staging/sm/regress/regress-554955-3.js,staging/sm/regress/regress-554955-4.js,staging/sm/regress/regress-554955-5.js,staging/sm/regress/regress-699682.js,staging/sm/String/split-xregexp.js,staging/sm/statements/property-reference-self-assignment.js,staging/sm/expressions/optional-chain-first-expression.js,staging/sm/misc/unicode-escaped-keyword.js --both-modes --jobs 3 --timeout 15 --json ../factory261.json
python3 scripts/run_test262.py --paths language/eval-code,annexB/language/eval-code,language/expressions/call,language/expressions/tagged-template,built-ins/ShadowRealm/prototype/evaluate,staging/sm/strict --both-modes --jobs 3 --timeout 15 --json ../combo262.json
python3 scripts/run_test262.py --paths intl402/FallbackSymbol --both-modes --jobs 3 --timeout 15 --json ../intl263.json
python3 scripts/run_test262.py --paths built-ins/AggregateError/proto-from-ctor-realm.js,built-ins/Array/from/proto-from-ctor-realm.js,built-ins/Array/of/proto-from-ctor-realm.js,built-ins/Array/proto-from-ctor-realm-one.js,built-ins/Array/proto-from-ctor-realm-two.js,built-ins/Array/proto-from-ctor-realm-zero.js,built-ins/Array/prototype/concat/create-proto-from-ctor-realm-array.js,built-ins/Array/prototype/concat/create-proto-from-ctor-realm-non-array.js,built-ins/Array/prototype/filter/create-proto-from-ctor-realm-array.js,built-ins/Array/prototype/filter/create-proto-from-ctor-realm-non-array.js,built-ins/Array/prototype/map/create-proto-from-ctor-realm-array.js,built-ins/Array/prototype/map/create-proto-from-ctor-realm-non-array.js,built-ins/Array/prototype/slice/create-proto-from-ctor-realm-array.js,built-ins/Array/prototype/slice/create-proto-from-ctor-realm-non-array.js,built-ins/Array/prototype/splice/create-proto-from-ctor-realm-array.js,built-ins/Array/prototype/splice/create-proto-from-ctor-realm-non-array.js,built-ins/ArrayBuffer/proto-from-ctor-realm.js,built-ins/AsyncDisposableStack/proto-from-ctor-realm.js,built-ins/AsyncFunction/proto-from-ctor-realm.js,built-ins/AsyncGeneratorFunction/proto-from-ctor-realm-prototype.js,built-ins/AsyncGeneratorFunction/proto-from-ctor-realm.js,built-ins/Boolean/proto-from-ctor-realm.js,built-ins/DataView/proto-from-ctor-realm-sab.js,built-ins/DataView/proto-from-ctor-realm.js,built-ins/Date/proto-from-ctor-realm-one.js,built-ins/Date/proto-from-ctor-realm-two.js,built-ins/Date/proto-from-ctor-realm-zero.js,built-ins/DisposableStack/proto-from-ctor-realm.js,built-ins/Error/proto-from-ctor-realm.js,built-ins/FinalizationRegistry/proto-from-ctor-realm.js,built-ins/Function/proto-from-ctor-realm-prototype.js,built-ins/Function/proto-from-ctor-realm.js,built-ins/Function/prototype/bind/proto-from-ctor-realm.js,built-ins/GeneratorFunction/proto-from-ctor-realm-prototype.js,built-ins/GeneratorFunction/proto-from-ctor-realm.js,built-ins/Iterator/proto-from-ctor-realm.js,built-ins/Map/proto-from-ctor-realm.js,built-ins/NativeErrors/EvalError/proto-from-ctor-realm.js,built-ins/NativeErrors/RangeError/proto-from-ctor-realm.js,built-ins/NativeErrors/ReferenceError/proto-from-ctor-realm.js,built-ins/NativeErrors/SyntaxError/proto-from-ctor-realm.js,built-ins/NativeErrors/TypeError/proto-from-ctor-realm.js,built-ins/NativeErrors/URIError/proto-from-ctor-realm.js,built-ins/Number/proto-from-ctor-realm.js,built-ins/Object/proto-from-ctor-realm.js,built-ins/Promise/proto-from-ctor-realm.js,built-ins/RegExp/proto-from-ctor-realm.js,built-ins/RegExp/prototype/Symbol.split/splitter-proto-from-ctor-realm.js,built-ins/Set/proto-from-ctor-realm.js,built-ins/SharedArrayBuffer/proto-from-ctor-realm.js,built-ins/String/proto-from-ctor-realm.js,built-ins/SuppressedError/proto-from-ctor-realm.js,built-ins/TypedArrayConstructors/ctors-bigint/buffer-arg/proto-from-ctor-realm-sab.js,built-ins/TypedArrayConstructors/ctors-bigint/buffer-arg/proto-from-ctor-realm.js,built-ins/TypedArrayConstructors/ctors-bigint/length-arg/proto-from-ctor-realm.js,built-ins/TypedArrayConstructors/ctors-bigint/no-args/proto-from-ctor-realm.js,built-ins/TypedArrayConstructors/ctors-bigint/object-arg/proto-from-ctor-realm.js,built-ins/TypedArrayConstructors/ctors-bigint/typedarray-arg/proto-from-ctor-realm.js,built-ins/TypedArrayConstructors/ctors/buffer-arg/proto-from-ctor-realm-sab.js,built-ins/TypedArrayConstructors/ctors/buffer-arg/proto-from-ctor-realm.js,built-ins/TypedArrayConstructors/ctors/length-arg/proto-from-ctor-realm.js,built-ins/TypedArrayConstructors/ctors/no-args/proto-from-ctor-realm.js,built-ins/TypedArrayConstructors/ctors/object-arg/proto-from-ctor-realm.js,built-ins/TypedArrayConstructors/ctors/typedarray-arg/proto-from-ctor-realm.js,built-ins/WeakMap/proto-from-ctor-realm.js,built-ins/WeakRef/proto-from-ctor-realm.js,built-ins/WeakSet/proto-from-ctor-realm.js,intl402/Collator/proto-from-ctor-realm.js,intl402/DateTimeFormat/proto-from-ctor-realm.js,intl402/DisplayNames/proto-from-ctor-realm.js,intl402/ListFormat/constructor/constructor/proto-from-ctor-realm.js,intl402/Locale/proto-from-ctor-realm.js,intl402/NumberFormat/proto-from-ctor-realm.js,intl402/PluralRules/proto-from-ctor-realm.js,intl402/RelativeTimeFormat/constructor/constructor/proto-from-ctor-realm.js,intl402/Segmenter/constructor/constructor/proto-from-ctor-realm.js,intl402/Segmenter/proto-from-ctor-realm.js,built-ins/Function/prototype/bind/get-fn-realm.js --both-modes --jobs 3 --timeout 15 --json ../realm263.json
python3 scripts/run_test262.py --paths staging/sm/RegExp/7.8.5-01.js,staging/sm/expressions/named-accessor-function.js --both-modes --jobs 3 --timeout 15 --json ../index264.json
python3 scripts/run_test262.py --paths staging/sm/regress/regress-554955-2.js,staging/sm/regress/regress-554955-3.js,staging/sm/regress/regress-554955-4.js,staging/sm/regress/regress-554955-5.js,staging/sm/regress/regress-699682.js,staging/sm/String/split-xregexp.js,staging/sm/statements/property-reference-self-assignment.js,staging/sm/expressions/optional-chain-first-expression.js,staging/sm/misc/unicode-escaped-keyword.js --both-modes --jobs 3 --timeout 15 --json ../factory264.json
python3 scripts/run_test262.py --paths staging/sm/AsyncGenerators/for-await-bad-syntax.js,staging/sm/generators/syntax.js,staging/sm/async-functions/async-property-name-error.js,staging/sm/destructuring/constant-folding.js,staging/sm/expressions/exponentiation-unparenthesised-unary.js --both-modes --jobs 3 --timeout 15 --json ../loops264.json
python3 scripts/run_test262.py --paths staging/sm/Function/function-name-method.js,staging/sm/async-functions/async-contains-unicode-escape.js,staging/sm/extensions/expression-closure-syntax.js,staging/sm/expressions/destructuring-pattern-parenthesized.js --both-modes --jobs 3 --timeout 15 --json ../param264.json
python3 scripts/run_test262.py --paths built-ins/ShadowRealm/WrappedFunction/name.js,staging/sm/TypedArray/Tconstructor-fromTypedArray-byteLength.js,staging/sm/TypedArray/constructor-ArrayBuffer-species-wrap.js,staging/sm/syntax/keyword-unescaped-requirement.js --both-modes --jobs 3 --timeout 15 --json ../list266.json
python3 scripts/run_test262.py --paths language/eval-code,annexB/language/eval-code,language/expressions/call,language/expressions/tagged-template,built-ins/ShadowRealm/prototype/evaluate,staging/sm/strict --both-modes --jobs 3 --timeout 15 --json ../combo263.json
python3 scripts/run_test262.py --paths staging/sm/Function/function-name-method.js,staging/sm/async-functions/async-contains-unicode-escape.js,staging/sm/extensions/expression-closure-syntax.js,staging/sm/expressions/destructuring-pattern-parenthesized.js --both-modes --jobs 3 --timeout 15 --json ../param265.json
python3 scripts/run_test262.py --paths staging/sm/misc/future-reserved-words.js --both-modes --jobs 3 --timeout 15 --json ../cb267.json
python3 scripts/run_test262.py --paths language/eval-code,annexB/language/eval-code,language/expressions/call,language/expressions/tagged-template,built-ins/ShadowRealm/prototype/evaluate,staging/sm/strict --both-modes --jobs 3 --timeout 15 --json ../combo265.json
python3 scripts/run_test262.py --paths staging/sm/PrivateName/illegal-in-identifier-context.js,staging/sm/PrivateName/lexical-presence.js,staging/sm/RegExp/escape.js,staging/sm/class/newTargetDefaults.js,staging/sm/regress/regress-559438.js,staging/sm/ArrayBuffer/slice-species.js --both-modes --jobs 3 --timeout 15 --json ../projection265.json
python3 scripts/run_test262.py --paths built-ins/ShadowRealm/WrappedFunction/name.js,staging/sm/TypedArray/Tconstructor-fromTypedArray-byteLength.js,staging/sm/TypedArray/constructor-ArrayBuffer-species-wrap.js,staging/sm/syntax/keyword-unescaped-requirement.js --both-modes --jobs 3 --timeout 15 --json ../list267.json
python3 scripts/run_test262.py --paths staging/sm/Function/function-name-method.js,staging/sm/async-functions/async-contains-unicode-escape.js,staging/sm/extensions/expression-closure-syntax.js,staging/sm/expressions/destructuring-pattern-parenthesized.js --both-modes --jobs 3 --timeout 15 --json ../param267.json
python3 scripts/run_test262.py --paths staging/sm/AsyncGenerators/for-await-bad-syntax.js,staging/sm/generators/syntax.js,staging/sm/async-functions/async-property-name-error.js,staging/sm/destructuring/constant-folding.js,staging/sm/expressions/exponentiation-unparenthesised-unary.js --both-modes --jobs 3 --timeout 15 --json ../loops267.json
python3 scripts/run_test262.py --paths language/eval-code,annexB/language/eval-code,language/expressions/call,language/expressions/tagged-template,built-ins/ShadowRealm/prototype/evaluate,staging/sm/strict --both-modes --jobs 3 --timeout 15 --json ../combo267.json
python3 scripts/run_test262.py --paths staging/sm/misc/future-reserved-words.js --both-modes --jobs 3 --timeout 15 --json ../cb268.json
python3 scripts/run_test262.py --paths built-ins/ShadowRealm/WrappedFunction/name.js,staging/sm/TypedArray/Tconstructor-fromTypedArray-byteLength.js,staging/sm/TypedArray/constructor-ArrayBuffer-species-wrap.js,staging/sm/syntax/keyword-unescaped-requirement.js --both-modes --jobs 3 --timeout 15 --json ../list268.json
python3 scripts/run_test262.py --paths staging/sm/Function/function-name-method.js,staging/sm/async-functions/async-contains-unicode-escape.js,staging/sm/extensions/expression-closure-syntax.js,staging/sm/expressions/destructuring-pattern-parenthesized.js --both-modes --jobs 3 --timeout 15 --json ../param268.json
python3 scripts/run_test262.py --paths intl402/FallbackSymbol --both-modes --jobs 3 --timeout 15 --json ../intl268.json
python3 scripts/run_test262.py --paths language/eval-code,annexB/language/eval-code,language/expressions/call,language/expressions/tagged-template,built-ins/ShadowRealm/prototype/evaluate,staging/sm/strict --both-modes --jobs 3 --timeout 15 --json ../combo268.json
python3 scripts/run_test262.py --paths built-ins/ShadowRealm/WrappedFunction,language/expressions/template-literal,language/expressions/addition --both-modes --jobs 3 --timeout 15 --json ../prim269.json
python3 scripts/run_test262.py --paths built-ins/ShadowRealm/WrappedFunction/name.js,staging/sm/TypedArray/Tconstructor-fromTypedArray-byteLength.js,staging/sm/TypedArray/constructor-ArrayBuffer-species-wrap.js,staging/sm/syntax/keyword-unescaped-requirement.js --both-modes --jobs 3 --timeout 15 --json ../list269.json
python3 scripts/run_test262.py --paths language/eval-code,annexB/language/eval-code,language/expressions/call,language/expressions/tagged-template,built-ins/ShadowRealm/prototype/evaluate,staging/sm/strict --both-modes --jobs 3 --timeout 15 --json ../combo269.json
python3 scripts/run_test262.py --paths staging/sm/generators/runtime.js,built-ins/GeneratorFunction,built-ins/AsyncGeneratorFunction,built-ins/AsyncFunction --both-modes --jobs 3 --timeout 15 --json ../gen269.json
python3 scripts/run_test262.py --paths staging/sm/generators/runtime.js,built-ins/GeneratorFunction,built-ins/AsyncGeneratorFunction,built-ins/AsyncFunction --both-modes --jobs 3 --timeout 15 --json ../gen270.json
python3 scripts/run_test262.py --paths staging/sm/Function/function-name-method.js,staging/sm/async-functions/async-contains-unicode-escape.js,staging/sm/extensions/expression-closure-syntax.js,staging/sm/expressions/destructuring-pattern-parenthesized.js --both-modes --jobs 3 --timeout 15 --json ../param270.json
python3 scripts/run_test262.py --paths language/eval-code,annexB/language/eval-code,language/expressions/call,language/expressions/tagged-template,built-ins/ShadowRealm/prototype/evaluate,staging/sm/strict --both-modes --jobs 3 --timeout 15 --json ../combo270.json
python3 scripts/run_test262.py --paths language/expressions/assignment/dstr,language/statements/variable/dstr,language/statements/const/dstr,language/statements/let/dstr --both-modes --jobs 3 --timeout 15 --json ../des271.json
python3 scripts/run_test262.py --paths language/eval-code,annexB/language/eval-code,language/expressions/call,language/expressions/tagged-template,built-ins/ShadowRealm/prototype/evaluate,staging/sm/strict --both-modes --jobs 3 --timeout 15 --json ../combo271.json
python3 scripts/run_test262.py --paths staging/sm/extensions/dataview.js,staging/sm/syntax/linefeed-at-eof-in-unterminated-string-or-template.js,staging/sm/regress/regress-563221.js --both-modes --jobs 3 --timeout 15 --json ../slice271.json
python3 scripts/run_test262.py --paths staging/sm/extensions/dataview.js,staging/sm/syntax/linefeed-at-eof-in-unterminated-string-or-template.js,staging/sm/regress/regress-563221.js --both-modes --jobs 3 --timeout 15 --json ../slice273.json
python3 scripts/run_test262.py --paths built-ins/ShadowRealm/WrappedFunction/name.js,staging/sm/TypedArray/Tconstructor-fromTypedArray-byteLength.js,staging/sm/TypedArray/constructor-ArrayBuffer-species-wrap.js,staging/sm/syntax/keyword-unescaped-requirement.js --both-modes --jobs 3 --timeout 15 --json ../list273.json
python3 scripts/run_test262.py --paths language/eval-code,annexB/language/eval-code,language/expressions/call,language/expressions/tagged-template,built-ins/ShadowRealm/prototype/evaluate,staging/sm/strict --both-modes --jobs 3 --timeout 15 --json ../combo273.json
python3 scripts/run_test262.py --paths built-ins/Function/prototype/apply,built-ins/Reflect/apply,built-ins/Reflect/construct,built-ins/Function/prototype/call --both-modes --jobs 3 --timeout 15 --json ../apply274.json
python3 scripts/run_test262.py --paths staging/sm/generators/runtime.js,built-ins/GeneratorFunction,built-ins/AsyncGeneratorFunction,built-ins/AsyncFunction --both-modes --jobs 3 --timeout 15 --json ../gen274.json
python3 scripts/run_test262.py --paths language/eval-code,annexB/language/eval-code,language/expressions/call,language/expressions/tagged-template,built-ins/ShadowRealm/prototype/evaluate,staging/sm/strict --both-modes --jobs 3 --timeout 15 --json ../combo274.json
python3 scripts/run_test262.py --paths built-ins/Function/prototype/bind --both-modes --jobs 3 --timeout 15 --json ../bind275.json
python3 scripts/run_test262.py --paths language/eval-code,annexB/language/eval-code,language/expressions/call,language/expressions/tagged-template,built-ins/ShadowRealm/prototype/evaluate,staging/sm/strict --both-modes --jobs 3 --timeout 15 --json ../combo275.json
python3 scripts/run_test262.py --paths staging/sm/String/unicode-braced.js,staging/sm/RegExp/unicode-braced.js,staging/sm/RegExp/unicode-class-braced.js --both-modes --jobs 2 --timeout 45 --json ../long276.json
python3 scripts/run_test262.py --paths staging/sm/async-functions/await-in-arrow-parameters.js --both-modes --jobs 2 --timeout 15 --json ../context277.json
python3 scripts/run_test262.py --paths language/eval-code,annexB/language/eval-code,language/expressions/call,language/expressions/tagged-template,built-ins/ShadowRealm/prototype/evaluate,staging/sm/strict --both-modes --jobs 3 --timeout 15 --json ../combo276.json
python3 scripts/run_test262.py --paths language/expressions/assignment/dstr,language/statements/variable/dstr,language/statements/const/dstr,language/statements/let/dstr --both-modes --jobs 3 --timeout 15 --json ../des277.json
python3 scripts/run_test262.py --paths language/eval-code,annexB/language/eval-code,language/expressions/call,language/expressions/tagged-template,built-ins/ShadowRealm/prototype/evaluate,staging/sm/strict --both-modes --jobs 3 --timeout 15 --json ../combo277.json
python3 scripts/run_test262.py --paths staging/sm/expressions/object-literal-__proto__.js --both-modes --jobs 2 --timeout 45 --json ../obj278.json
python3 scripts/run_test262.py --paths language/statements/try,language/statements/throw,built-ins/ShadowRealm/prototype/evaluate --both-modes --jobs 3 --timeout 15 --json ../try278.json
python3 scripts/run_test262.py --paths staging/sm/expressions/object-literal-__proto__.js,staging/sm/async-functions/await-in-arrow-parameters.js,staging/sm/String/unicode-braced.js,staging/sm/RegExp/unicode-braced.js,staging/sm/RegExp/unicode-class-braced.js --both-modes --jobs 2 --timeout 45 --json ../v279.json
python3 scripts/run_test262.py --paths staging/sm/expressions/object-literal-__proto__.js,staging/sm/async-functions/await-in-arrow-parameters.js,staging/sm/String/unicode-braced.js,staging/sm/RegExp/unicode-braced.js,staging/sm/RegExp/unicode-class-braced.js --both-modes --jobs 2 --timeout 45 --json ../v280.json
python3 scripts/run_test262.py --paths built-ins/RegExp,language/literals/regexp,annexB/built-ins/RegExp --both-modes --jobs 4 --timeout 30 --json ../rx276.json
python3 scripts/run_test262.py --paths language/eval-code,annexB/language/eval-code,language/expressions/call,language/expressions/tagged-template,built-ins/ShadowRealm/prototype/evaluate,staging/sm/strict --both-modes --jobs 3 --timeout 15 --json ../combo279.json
python3 scripts/run_test262.py --paths staging/sm/generators/runtime.js,built-ins/GeneratorFunction,built-ins/AsyncGeneratorFunction,built-ins/AsyncFunction --both-modes --jobs 3 --timeout 15 --json ../gen279.json
python3 scripts/run_test262.py --paths language/eval-code,annexB/language/eval-code,language/expressions/call,language/expressions/tagged-template,built-ins/ShadowRealm/prototype/evaluate,staging/sm/strict --both-modes --jobs 3 --timeout 15 --json ../combo280.json
python3 scripts/run_test262.py --paths staging/sm/Function/invalid-parameter-list.js --both-modes --jobs 2 --timeout 15 --json ../rest281.json
python3 scripts/run_test262.py --paths staging/sm/expressions/object-literal-__proto__.js,staging/sm/async-functions/await-in-arrow-parameters.js,staging/sm/String/unicode-braced.js,staging/sm/RegExp/unicode-braced.js,staging/sm/RegExp/unicode-class-braced.js --both-modes --jobs 2 --timeout 45 --json ../v281.json
python3 scripts/run_test262.py --paths language/eval-code,annexB/language/eval-code,language/expressions/call,language/expressions/tagged-template,built-ins/ShadowRealm/prototype/evaluate,staging/sm/strict --both-modes --jobs 3 --timeout 15 --json ../combo281.json
python3 scripts/run_test262.py --paths staging/sm/expressions/object-literal-__proto__.js,staging/sm/async-functions/await-in-arrow-parameters.js,staging/sm/String/unicode-braced.js,staging/sm/RegExp/unicode-braced.js,staging/sm/RegExp/unicode-class-braced.js,staging/sm/Function/invalid-parameter-list.js --both-modes --jobs 2 --timeout 45 --json ../ci282.json
python3 scripts/run_test262.py --paths built-ins/Array/from,built-ins/Array/fromAsync,built-ins/Function/prototype/bind --both-modes --jobs 3 --timeout 15 --json ../array282.json
python3 scripts/run_test262.py --paths language/eval-code,annexB/language/eval-code,language/expressions/call,language/expressions/tagged-template,built-ins/ShadowRealm/prototype/evaluate,staging/sm/strict --both-modes --jobs 3 --timeout 15 --json ../combo282.json
python3 scripts/run_test262.py --paths staging/sm/expressions/object-literal-__proto__.js,staging/sm/async-functions/await-in-arrow-parameters.js,staging/sm/String/unicode-braced.js,staging/sm/RegExp/unicode-braced.js,staging/sm/RegExp/unicode-class-braced.js,staging/sm/Function/invalid-parameter-list.js --both-modes --jobs 2 --timeout 45 --json ../ci285.json
python3 scripts/run_test262.py --paths annexB/language/function-code/block-decl-func-skip-arguments.js,intl402/Temporal/ZonedDateTime/links.js,staging/sm/lexical-environment/block-scoped-functions-annex-b-label.js,built-ins/ArrayBuffer/prototype/transferToFixedLength/from-resizable-to-larger.js,staging/sm/Function/function-name-assignment.js,staging/sm/regress/regress-1507322-deep-weakmap.js,built-ins/Array/prototype/reduceRight/15.4.4.22-9-c-i-4.js,built-ins/ArrayBuffer/prototype/transferToFixedLength/from-fixed-to-zero.js --both-modes --jobs 2 --timeout 60 --json ../rust287.json
python3 scripts/run_test262.py --paths built-ins/Function/prototype/bind,built-ins/Function/prototype/call,built-ins/Function/prototype/apply,built-ins/Reflect/apply,built-ins/Reflect/construct,built-ins/Array/from,built-ins/Array/fromAsync --both-modes --jobs 3 --timeout 15 --json ../focus285.json
python3 scripts/run_test262.py --paths staging/sm/expressions/object-literal-__proto__.js,staging/sm/async-functions/await-in-arrow-parameters.js,staging/sm/String/unicode-braced.js,staging/sm/RegExp/unicode-braced.js,staging/sm/RegExp/unicode-class-braced.js,staging/sm/Function/invalid-parameter-list.js --both-modes --jobs 2 --timeout 45 --json ../ci286.json
python3 scripts/run_test262.py --paths staging/sm/expressions/object-literal-__proto__.js,staging/sm/async-functions/await-in-arrow-parameters.js,staging/sm/String/unicode-braced.js,staging/sm/RegExp/unicode-braced.js,staging/sm/RegExp/unicode-class-braced.js,staging/sm/Function/invalid-parameter-list.js --both-modes --jobs 2 --timeout 45 --json ../ci287.json
python3 scripts/run_test262.py --paths language/eval-code,annexB/language/eval-code,language/expressions/call,language/expressions/tagged-template,built-ins/ShadowRealm/prototype/evaluate,staging/sm/strict --both-modes --jobs 3 --timeout 15 --json ../combo285.json
python3 scripts/run_test262.py --paths language/eval-code,annexB/language/eval-code,language/expressions/call,language/expressions/tagged-template,built-ins/ShadowRealm/prototype/evaluate,staging/sm/strict --both-modes --jobs 3 --timeout 15 --json ../combo287.json
python3 scripts/run_test262.py --paths built-ins/Function/prototype/bind,built-ins/Function/prototype/call,built-ins/Function/prototype/apply,built-ins/Reflect/apply,built-ins/Reflect/construct,built-ins/Array/from,built-ins/Array/fromAsync --both-modes --jobs 3 --timeout 15 --json ../focus287.json
python3 scripts/run_test262.py --paths staging/sm/expressions/object-literal-__proto__.js,staging/sm/async-functions/await-in-arrow-parameters.js,staging/sm/String/unicode-braced.js,staging/sm/RegExp/unicode-braced.js,staging/sm/RegExp/unicode-class-braced.js,staging/sm/Function/invalid-parameter-list.js --both-modes --jobs 2 --timeout 45 --json ../ci289.json
python3 scripts/run_test262.py --paths language/eval-code,annexB/language/eval-code,language/expressions/call,language/expressions/tagged-template,built-ins/ShadowRealm/prototype/evaluate,staging/sm/strict --both-modes --jobs 3 --timeout 15 --json ../combo289.json
python3 scripts/run_test262.py --paths language/expressions/does-not-equals,language/expressions/equals,language/expressions/greater-than,language/expressions/greater-than-or-equal,language/expressions/less-than,language/expressions/less-than-or-equal,language/expressions/logical-not,language/expressions/strict-does-not-equals,language/expressions/strict-equals --both-modes --jobs 4 --timeout 15 --json ../comp291.json
python3 scripts/run_test262.py --paths staging/sm/expressions/object-literal-__proto__.js,staging/sm/async-functions/await-in-arrow-parameters.js,staging/sm/String/unicode-braced.js,staging/sm/RegExp/unicode-braced.js,staging/sm/RegExp/unicode-class-braced.js,staging/sm/Function/invalid-parameter-list.js --both-modes --jobs 2 --timeout 45 --json ../ci291.json
python3 scripts/run_test262.py --paths language/eval-code,annexB/language/eval-code,language/expressions/call,language/expressions/tagged-template,built-ins/ShadowRealm/prototype/evaluate,staging/sm/strict --both-modes --jobs 3 --timeout 15 --json ../combo291.json
python3 scripts/run_test262.py --paths staging/sm/String/string-upper-lower-mapping.js,staging/sm/expressions/object-literal-__proto__.js,staging/sm/async-functions/await-in-arrow-parameters.js,staging/sm/String/unicode-braced.js,staging/sm/RegExp/unicode-braced.js,staging/sm/RegExp/unicode-class-braced.js,staging/sm/Function/invalid-parameter-list.js --both-modes --jobs 2 --timeout 45 --json ../ci294.json
python3 scripts/run_test262.py --paths language/eval-code,annexB/language/eval-code,language/expressions/call,language/expressions/tagged-template,built-ins/ShadowRealm/prototype/evaluate,staging/sm/strict --both-modes --jobs 3 --timeout 15 --json ../combo294.json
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

## Implementation limits

- Generators, async iteration, explicit resource management, modules, Unicode, RegExp, Proxy, decorators, private field branding and typed arrays have gaps. Intl includes Locale, Collator, NumberFormat, DateTimeFormat, RelativeTimeFormat, DurationFormat, ListFormat, PluralRules, DisplayNames, Segmenter and supported value lists. Segmenter uses 49,266 bytes of Unicode 17 root break tables. Dictionary segmentation and locale-specific break rules are missing. Locale tables add 972,831 bytes to modules that can reach locale services and expand by group on first use. DisplayNames includes Arabic, Chinese, English, French, German, Hindi, Italian, Japanese, Korean, Portuguese, Russian and Spanish. Formatting has gaps in large-number plurals, compound units, range patterns, currency names and calendar and time zone labels. Date local time uses UTC. Temporal implements parts of Instant, Duration, ZonedDateTime, Now and the ISO plain date and time types. Zoned calculations use IANA 2026a data for 598 identifiers, including historical offsets, recurring rules and daylight-saving transitions. Temporal recognizes 16 calendar identifiers and their aliases. Calendar support is partial. Chinese and Dangi use astronomical data for 1601–2598 and a mean solar term model outside that range. Umm al-Qura uses tabular civil rules outside 1300–1600 AH. Calendar tables add 18,920 bytes to non-minimal modules. Modules that can reach time zone services include 106,289 bytes of zone tables that expand on first use.
- RegExp has gaps in empty class strings and multi-code-point lookbehind. Nested classes are limited to 256 levels. Backtracking is capped at 64 MiB of choices and 20 million steps per match. Modules retaining the full runtime include 99,321 bytes of RegExp and identifier tables, 20,920 bytes of casing data and 85,160 bytes of normalization data. String comparison handles canonical equivalents, case, accents, numeric runs and German phonebook order. Other locale-specific tailoring is incomplete.
- The CLI links relative imports from files under the entry directory and provides `scriptw:utf8` on both targets. Embedded builds can also import declared host modules. Computed specifiers must match a request discovered at compile time. Deferred evaluation and asynchronous cycles have limited coverage. Source-phase imports of `.bin` files expose opaque binary sources. JavaScript files have no source object. ShadowRealm.importValue uses separate instances of linked modules and transfers primitives and callable wrappers. Resolution uses the entry directory.
- Error.stack and legacy function introspection cover the first 64 synchronous frames. Stack traces omit line numbers and async parents. Ordinary recursion raises RangeError at 1,024 active JS frames. Strict tail transfers use Wasm tail calls and allocate argument snapshots.
- Standalone programs contain no interpreter or parser. The compiler prepares known strings for `eval`, function constructors, `ShadowRealm.evaluate` and host scripts. It checks the builtin identity and guards alternatives with exact string comparisons. It can trace assignments, aliases, captured arguments, bound constructors, bounded counters and finite alternatives from literal records and arrays. Runtime-generated and unmatched source raises `EvalError`. The Test262 host also reports caught unsupported calls.
- A non-moving collector runs between jobs after 8 MiB of allocation, including reused blocks. Conservative scanning can retain dead objects and weak symbol targets. Selected synchronous loops also collect newer allocations. Resumable frames, other loops and long stretches without checkpoints can still accumulate garbage. The allocator reuses small blocks and large buffers. Wasm memory cannot shrink. BigInt caps a single magnitude allocation at 16 MiB. Buffers reserve their maximum capacity up front, capped at 256 MiB. Guest-created shared buffers are local to one instance. Finite waits poll the monotonic clock and can use a full CPU core. The Test262 host schedules linked worker callbacks cooperatively. It shares bytes within one Wasm instance. It cannot run workers in parallel, propagate buffer growth across agents or suspend an arbitrary call stack.
- The embedded host accepts zero or one string argument per exported call and supports trusted, in-process snapshots. The [linker](docs/embedding.md#host-modules) connects typed functions and fixed-size shared buffers to independent heaps running in parallel. Native buffer sharing requires Linux x86-64.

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
| `src/rt_core.goose` | Raw allocation, WASI I/O, `ToPrimitive`/`ToNumber`/`ToString`, IEEE-754 math, operators |
| `src/rt_obj.goose` | Strings, objects, prototypes, arrays, iterators, closures, calls, classes |
| `src/rt_bigint.goose` | Variable-width BigInt arithmetic, binary64 conversion and decimal formatting |
| `src/rt_buffer.goose` | ArrayBuffer, single-instance SharedArrayBuffer and DataView operations |
| `src/generator.goose` | Suspension points, resume blocks and operand stack preservation |
| `src/rt_collection.goose` | Collection storage, iterators, grouping and Set operations |
| `src/rt_iterator.goose` | Iterator records, consumption, lazy helpers and closing multiple sources |
| `src/rt_array.goose` | Generic array operations, species construction, copying, mutation and flattening |
| `src/rt_sort.goose` | Stable sorting for arrays and typed arrays |
| `src/rt_typed.goose` | Typed array view creation, element algorithms and species checks |
| `src/rt_date.goose` | Date construction, UTC formatting and Gregorian calendar arithmetic |
| `src/rt_instant.goose` | Nanosecond timestamps, ISO parsing and rounding |
| `src/rt_zoned.goose` | UTC and fixed offsets, calendar fields and ISO weeks |
| `src/rt_duration.goose` | Duration fields, ISO format and exact time arithmetic |
| `src/rt_plain.goose` | Civil dates and times, ISO field conversion and duration arithmetic |
| `src/rt_promise.goose` | Promise capabilities, combinators, species and cleanup reactions |
| `src/rt_pattern.goose` | RegExp groups, alternatives, quantifiers and Unicode property matching |
| `src/rt_regex.goose` | RegExp objects, flags, match results and symbol methods |
| `src/rt_replace.goose` | Replacement templates, symbol dispatch and callback ordering |
| `src/rt_string.goose` | UTF-16 string operations and legacy HTML methods |
| `src/rt_utf8.goose` | Built-in UTF-8 conversion for standalone and embedded modules |
| `src/rt_uri.goose` | URI codecs, UTF-8 validation and legacy escapes |
| `src/rt_atomics.goose` | Atomic Wasm instructions, waiter queues and deadline handling |
| `src/rt_embed.goose` | Embedding calls, job checkpoints and snapshots |
| `src/rt_foreign.goose` | Typed host imports, shared buffers and asynchronous responses |
| `scripts/scriptw_embed.py` | Native linker, worker instances and shared wait queues |
| `src/rt_agents.goose` | Linked test worker realms, scheduling, broadcast and FIFO reports |
| `src/rt_decorators.goose` | Class and element decorators, replacement values and initializer callbacks |
| `src/rt_calendar.goose` | Temporal calendar identifiers, year conversion and eras |
| `src/rt_dispose.goose` | Resource capabilities, stack operations and async cleanup |
| `src/rt_error.goose` | Error objects, stack accessors and causes |
| `src/rt_unicode.goose` | Unicode mappings, contextual casing and normalization |
| `src/modules.goose` | Compile-time dependency discovery and live binding resolution |
| `src/rt_module.goose` | Linked module registration, evaluation and import jobs |
| `src/rt_from.goose` | Array construction from sync and async sources |
| `src/rt_locale.goose` | Unicode locale identifiers, canonicalization, likely subtags and regional preferences |
| `src/rt_intl.goose` | Intl dispatch and supported identifiers |
| `src/rt_numberformat.goose` | Intl.NumberFormat options, decimal rounding, localized parts and ranges |
| `src/rt_collator.goose` | Intl.Collator comparison keys and bound comparison functions |
| `src/rt_plural.goose` | Cardinal, ordinal and range categories over rounded decimal operands |
| `src/rt_listformat.goose` | List patterns and iterable validation |
| `src/rt_relative.goose` | Relative time phrases and numeric parts |
| `src/rt_durationformat.goose` | Unit widths, digital times and exact subsecond values |
| `src/rt_displaynames.goose` | Language, region, script, calendar, field and currency names |
| `src/rt_datetimeformat.goose` | Calendar and time zone projection, component styles and interval parts |
| `src/rt_shadow.goose` | ShadowRealm callable wrappers, primitive transfer and exception boundaries |
| `src/rt_gc.goose` | Conservative marking between jobs, weak processing, finalization and free lists |
| `src/rt_segmenter.goose` | Grapheme, word and sentence boundaries using Unicode root rules |
| `src/rt_prototype.goose` | Prototype and extensibility operations with proxy invariants |
| `src/rt_math.goose` | Binary summation, trig reduction and hyperbolic functions |
| `src/rt_extra.goose` | `JSON.stringify`/`parse` and microtask queue |
| `src/rt_builtins.goose` | Realm initialization (`rt_init_realm`) and builtin method dispatch |
| `src/codegen.goose` | IR → Wasm function emission, minimal WASI fast path, `_start` entry point |
| `src/main.goose` | `scriptw-compiler` CLI entrypoint (`build`, `check`, `dump-ir`, `version`) |
