# Current Test262 baseline — 2026-12-13

The full pinned Wasm AOT campaign recorded **102,983 passes in 102,994 executions**. The report retains 5 bug outcomes and 6 crashes, including deadline interrupts. Each strict and non-strict execution counts separately. None of the follow-up runs replaced the original results.

The local Linux x86-64 run used one reusable case worker, one compiler job, a 4 GiB memory limit with no swap, one retained module capped at 64 MiB and the standard 60-second deadline. It used the release profile with the Rust Wasm emitter at opt-level 0 and wtime at `dd42e74`. The [published status](../../test262/snapshots/published-status-wasm-aot-ff745d0defff76116c29ab6de0b62a1a75eda9ec57bbd8aee4a1aacfd076156e.json) identifies the measured executable and its [aggregate](../../test262/snapshots/barrier-aggregate-13327628081868727304.json). The [portable chart evidence](test262-chart-full-20261022.json) includes the complete set of per-node results and the audited [standalone scope](runtime-requirements.md#out-of-scope-tests).

- Source fingerprint `9f029ef3b26de6e73578b3f3020d20c281262d70e93179d0991afbe874a936b5`
- Executable SHA-256 `839d55c338b55d76712e2e8becff49d3526c55cd13eff0365625ce6851a113cb`
- Test262 pin `6a4268a9354a545d41c3b62efebc478ed8c521f4`
- ECMA-262 pin `5345883164f463e87f8b40aca4956157ecba8783`

The two strict-caller tests `15.3.5.4_2-42gs.js` and `15.3.5.4_2-43gs.js` exposed a missing caller barrier during the initial run. Both passed in the full rerun after the compiler preserved this boundary for inlined closures.

## Remaining failures

| Original execution ID | Outcome | Explanation / tracking |
| --- | --- | --- |
| `sloppy-script:annexB/language/function-code/block-decl-func-skip-arguments.js` | Bug | Implicit arguments binding conflict; Test262 #5113 / PR #5112 |
| `sloppy-script:intl402/Temporal/ZonedDateTime/links.js` | Bug | Johnston/Honolulu identity conflict; related ECMA-402 #806 |
| `strict-script:intl402/Temporal/ZonedDateTime/links.js` | Bug | Same timezone conflict in strict mode |
| `sloppy-script:staging/sm/lexical-environment/block-scoped-functions-annex-b-label.js` | Bug | Labelled function visibility; related ECMA-262 #1595, no exact issue found |
| `sloppy-script:built-ins/ArrayBuffer/prototype/transferToFixedLength/from-resizable-to-larger.js` | Crash | A reused worker exited without reporting a result. The fresh-process replay passed. |
| `sloppy-script:staging/sm/Function/function-name-assignment.js` | Bug | The wtime x64 compiler rejected function 101 above the 262,144 basic-block limit. |
| `sloppy-script:staging/sm/regress/regress-1507322-deep-weakmap.js` | Crash | The 99,999-entry WeakMap chain exceeded the deadline. |
| `strict-script:built-ins/Array/prototype/reduceRight/15.4.4.22-9-c-i-4.js` | Crash | A reused worker exited without reporting a result. The fresh-process replay passed. |
| `strict-script:built-ins/ArrayBuffer/prototype/transferToFixedLength/from-fixed-to-zero.js` | Crash | A reused worker exited without reporting a result. The fresh-process replay passed. |
| `strict-script:built-ins/ArrayBuffer/prototype/transferToFixedLength/from-resizable-to-larger.js` | Crash | A reused worker exited without reporting a result. The fresh-process replay passed. |
| `strict-script:staging/sm/regress/regress-1507322-deep-weakmap.js` | Crash | The 99,999-entry WeakMap chain exceeded the deadline. |

The four earlier disagreements remain counted. [Reasons and upstream links](../../test262/errata/proposals/upstream-status-20261021.md) describe their original review.

The [diagnostic replays](assets/local-20261213/test262-replays.json) used fresh workers on both the previous static runner build's compiler and this one. Both reached the same block limit and timed out in both WeakMap modes. All worker-exit cases passed in fresh processes on both builds. That leaves the reason for the original exits unresolved.

## Historical evidence

### 2026-11-29 full run

The complete pinned suite ran through the optimized default-feature Wasm-AOT
compiler: **102,990 Success / 4 Bug / 0 Crash / 0 NotImplemented**, covering
**all 748 matrix nodes and 102,994 mode-specific executions**. The four failures
are the same four tracked upstream disagreements as the 2026-10-23 and
2026-11-18 runs; no new failure appeared. This is not a green suite.

No filters, skips, fixture patches or timeout extensions were used. Four
reusable case workers (`THREADS=4 JOBS=1 REUSE_CASE_WORKERS=1 MAX_MATRIX_NODES=25`)
kept fresh per-case state, one compiler job each, a `128`-entry / `1 GiB`
in-process module memory cache, and the normal 60-second deadline on a local
AMD Ryzen 7 7800X3D host pinned to CPUs 0–3 under an 8 GiB / 0 swap systemd
cgroup cap. Publication exited zero on 2026-11-29.

Measured product: **`bac35c4b8b959da47a5ef5df80ced159d65b8d78`** (Runtime ABI 99,
`CONFIGURATION_SCHEMA = 12`, vendored Wasmtime 47 backend).

- Compiler fingerprint scheme: `scriptw-program-cache-compiler-v3`.
- Compiler fingerprint: `2abffb5596dcd119067a2005e8e590b84d7d4e7a876cde6e2a6dbaf34b092413`.
- Executing image SHA-256: `200c49561643b134b9f973019590e6b682ce4d8ad36bc998780313b97f116a35`.
- Test262 pin: `6a4268a9354a545d41c3b62efebc478ed8c521f4`.
- ECMA-262 pin: `5345883164f463e87f8b40aca4956157ecba8783`.

The subsequent merge combining ABI 99 with `wtime-aot-host` (`d8083e4c9`) is
not covered by this full Wasmtime-47 run; it ran affected Rust suites and
`ci-fast.sh`.

The [published result](../../test262/snapshots/published-status-wasm-aot-39ffd14a736f24012b3dfd55b78a01b3a3282b13127cc33f06b82579d7159c54.json) records the historical counts and compiler identity.

### 2026-11-18 full run

The complete pinned suite ran through the optimized default-feature Wasm-AOT
compiler at **`41983e248feab2f731d7ac54cfa66a4c41032c9f`** (compiler fingerprint
`9c84626c7197122eb63b94f1a4f15e465337e2534cdf5445a6a4e45ac8db9129`, executing
image SHA-256 `c9abd4d4d8bafc77c94c3856d849d19eba07699ce0814a01cb2bed9bae41f50c`):
**102,990 Success / 4 Bug / 0 Crash / 0 NotImplemented** across all 748 matrix
nodes and 102,994 executions on a four-vCPU / 13.4 GiB cloud machine (three
reusable case workers, one matrix node per invocation). Its immutable native
[JSON](../../test262/snapshots/published-status-wasm-aot-3416bca62d18a38665345d3dcfb41da025087a4df11e5361b3df5e12f4e11902.json),
[text](../../test262/snapshots/published-status-wasm-aot-3416bca62d18a38665345d3dcfb41da025087a4df11e5361b3df5e12f4e11902.txt),
and [aggregate snapshot](../../test262/snapshots/cloud-41983e248-reuse-20261117-aggregate-13327628081868727304.json)
remain preserved in the repository.

### 2026-10-23 full run

The complete pinned suite ran through the optimized default-feature Wasm-AOT
compiler: **102,990 Success / 4 Bug / 0 Crash / 0 NotImplemented**, covering
**all 748 matrix nodes and 102,994 mode-specific executions**. The four failures
are exactly the previously tracked upstream disagreements; the twelve repaired
failures stay fixed and no new failures appeared. This is not a green suite.

No filters, skips, fixture patches or timeout extensions were used. Four reusable
case workers kept fresh per-case state, one compiler job each and the normal
60-second deadline within the cloud machine's four-CPU/32-GiB budget. The same
family resumed at a read-only barrier with 16 sequential nodes per invocation,
preserving each checkpoint and all worker/case settings. Native publication
exited zero; the intentional first-segment pause (exit130) remains in the record.

Measured product: **`b9ecfe64bdac63e0553b8c38a178229056e38f73`**.

- Compiler fingerprint scheme: `scriptw-program-cache-compiler-v3`.
- Compiler fingerprint: `7337ccbc2834d0d17902382431789227b6dddf8fda40842bf19c4243161d56f9`.
- Executing image SHA-256: `32ee09a9a33daaf7d27fcb1b649db7223fcbd3ce00f0943cf19cce5ef886101b`.
- Frozen checkout: `4aac260e76f88a503e39479df661856f448bcf64`, with subsequent test/doc/tool changes separated from the compiled product identity.
- Test262 pin: `6a4268a9354a545d41c3b62efebc478ed8c521f4`.
- ECMA-262 pin: `5345883164f463e87f8b40aca4956157ecba8783`.

The [canonical manifest](../../test262/snapshots/published-status-wasm-aot.manifest.json)
selects immutable native [JSON](../../test262/snapshots/published-status-wasm-aot-857165c90f0fb4ac3ec0493a3b4470977007808c5b1c10ecf5512840edc80f46.json)
and [text](../../test262/snapshots/published-status-wasm-aot-857165c90f0fb4ac3ec0493a3b4470977007808c5b1c10ecf5512840edc80f46.txt)
members, imported byte-for-byte from the frozen checkout. Their original absolute
snapshot paths remain provenance locators. The [lossless archive](../../test262/snapshots/full-test262-20261023.tar.gz)
retains native aggregate/leaf snapshots, text reports, provenance, raw logs,
memory samples, commands and an inventory. The [verification receipt](test262-full-20261023.json)
records its SHA-256 and exact census/failure checks.

Its portable chart record (`test262-chart-full-20261022.json` as committed at `183953284`; the file now holds the latest full run) independently embeds
the aggregate and all 748 leaves, verifies identities and disjoint execution IDs,
and applies the unchanged 429-execution scope audit. The filename identifies the
campaign start; its measurement date is **2026-10-23**. The README bars contain
**102,561 in-scope passes / 4 failures / 0 unimplemented / 429 out of standalone
Wasm scope**. All 429 scoped-out cases passed through the native host in this run;
the partition neither hides failures nor establishes standalone dynamic eval.
No historical failure replay is mixed into these fresh full-run counts.
[Scope policy](runtime-requirements.md#out-of-scope-tests).

The sampled whole-cgroup maximum was **34,264,653,824 bytes**, with zero OOM or
OOM-kill events. This includes shared files and tmpfs; it is neither process RSS
nor JavaScript heap usage. Broader native/default/all-feature, release and
performance acceptance remain open in the [inventory](current-inventory.md).

The original **2026-10-20** full run measured compiler `c5053c9d4` at
**102,978 Success / 16 Bug / 0 Crash / 0 NotImplemented**. Its byte-identical
[JSON](../../test262/snapshots/published-status-wasm-aot.json),
[text](../../test262/snapshots/published-status-wasm-aot.txt),
[archive](../../test262/snapshots/current-test262-20261020.tar.gz) and
[16-failure backlog](../../test262/backlog/6a4268a9354a545d41c3b62efebc478ed8c521f4/wasm-aot.json)
remain historical. The [failure replay](failed-case-replay-20261021.md) repaired
12 original IDs; the [old chart reconciliation](test262-chart-reconciliation-20261021.json)
retains that distinct baseline-plus-replay calculation. Neither is relabelled
as the current full run. Older charts on different pins/path accounting are not
directly comparable. See the [publication contract](reproducible-publication-driver.md).

## Reproduce

Use the [local limits and Test262 workflow](../../CONTRIBUTING.md#test262) and a fresh snapshot name. Keep the same compiler, suite pin, worker count and execution settings when resuming.

```sh
python3 -B scripts/limited_verification.py -- cargo build --locked --release --config 'profile.release.package.scriptw-aot-wasm.opt-level=0' -p scriptw-cli --bin scriptw
set -e
for action in report-all publish-status
do
  python3 -B scripts/limited_verification.py -- target/release/scriptw --jobs 1 test262 "$action" --execution-backend wasm-aot --suite-root test262/vendor/test262 --snapshot-dir test262/snapshots --snapshot-name fresh-current-family --threads 1 --reuse-case-workers --timeout-ms 60000
done
python3 -B scripts/limited_verification.py -- python3 -B scripts/generate-test-graph.py --refresh-evidence --full-evidence
python3 -B scripts/limited_verification.py -- python3 -B scripts/generate-test-graph.py --check
```
