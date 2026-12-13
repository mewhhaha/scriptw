# Faster launches and smaller standalone programs

## Where the December 13 results leave us

The [wtime v0.15.0 comparison](benchmarks.md#wtime-v0150-2026-12-13) puts the five files at 1,581,440 bytes, 24,752 bytes below stripped Porffor. The default runner won 15/17 live starts and 0/5 edge starts. The table keeps the earlier timing baseline because the new run shared a heavily loaded host.

The [edge-only comparison](benchmarks.md#edge-deployment-size) cleared the original five-file target against Alpha 27. The earlier build totaled 1.579 MB, 56% smaller than the previous 3.606 MB. It beat stripped Porffor by 26,912 bytes combined, with 3/5 individual wins. Extra Binaryen passes already showed diminishing returns. The new size build also took 50% longer to launch than the larger previous commands on this panel. Maintain separate speed and size measurements.

| Area | Measured gap | Next experiment and estimated effort |
| --- | --- | --- |
| Small launches | 14/17 combined for the default runner. A link-only trial saved no time. | Spend a day measuring the first page faults and runtime attachment with a cold process. Saving 50 µs would cover two of the three median gaps under the measured load. Keep static PIE and stack checks. |
| Edge launches | Pruning cut 3.001 ms to 1.727 ms but added 3.40 MB across five images. Porffor took 1.286 ms. | Over several weeks, prototype reusable validated import and type plans in the pinned host. A 0.22 ms saving like the earlier snapshot prototype would cover about half the remaining gap if it transfers to pruned images. Invalidate plans with the producer and host identity. |
| Edge size | On v0.15.0 JSON API and nested result exceed stripped Porffor by 360 and 2,280 bytes. | Profile shared serialization helpers and allocation paths on both apps and an unseen fixture. Budget a few days. Another 1% reduction would cover both gaps if spread evenly. Recover speed by retaining hot paths only where measurements justify their bytes. |
| Computed names | Automatic mode emits 1,726,525 bytes for the stdin sorting fixture versus 245,849 with an explicit static-name guarantee. | Track numeric key proofs through callbacks, including guarded builtin replacement. This needs cross-function analysis and may take weeks. Keep the conservative fallback for unknown names. |

The targets of 0.189 ms for a live call, 0.435 ms for a linked app and 381,626 bytes for five executables remain open. The time targets predate the change to blocking waits. Establish a fresh baseline with the same timing harness before claiming a 10× gain.

## Decisions after the first experiments

The [three-pass comparison and profiles](benchmarks.md#three-launch-passes-and-edge-size) support two priorities. Reduce the cost of attaching the shared runtime on linked launches. Reduce generated code for common operations in standalone apps. Keep the goals and original baseline below for comparison.

| Work | Evidence | Next decision |
| --- | --- | --- |
| Small launches | Both static runners won 13/17 by the combined medians. Linking took less than 5 µs on the numeric loops. | Defer a new image format for the import list. Even removing the whole link step misses the 100 µs goal. Profile the roughly 185 µs before image admission, including static startup and page faults. |
| Linked apps | Sharing wtime type snapshots in a prototype saved 0.22 ms per launch. The ordinary runner still lost all five. | Spend a few days checking the host patch under concurrent registration, old stores and deep subtyping before proposing it upstream. Copy-on-write makes a writer pay when a store still holds a snapshot. |
| Standalone size | Whole-file savings were 393,240 bytes with wtime and 210,624 bytes with Binaryen too. Every optimized file remains larger. | Try sharing cold JSON and descriptor code across callers. The value and primitive formatters together cost about 84 KB on router before Binaryen. Even removing that amount on five apps would cover only 22% of the remaining gap. |
| Records | Conditional reads of two proven fields now avoid a dynamic lookup. A record passed to a callback or returned to the caller still escapes. | Budget several weeks for escape analysis across function boundaries. Start with router and JSON API. Compare the final linked bytes and warm execution with the existing object model. |

For the larger host experiment, precompute canonical type groups and dependencies alongside the current runtime requirement and foreign import facts. Check references against the loaded engine before reusing a group, including dependencies across a gap in type numbering. Bind the plan to the image and reject mismatches. Reuse must save most of the roughly 1.1 ms attachment time to approach edge parity. Allow several weeks for a producer and consumer prototype and compatibility checks. Keep this separate from shipping images until the measured savings justify rebuilding them.

The 10× goals against the first static-runner comparison are 0.189 ms for a live call, 0.435 ms for a linked app and 381,626 bytes for five optimized executables combined. The original timing procedure measured 1.403 ms for an empty child on the later run. A speed claim at those targets requires a separately baselined measurement with less overhead. The 3.61 MB size result leaves 3.22 MB to remove for the size goal.

## What counts as success

The [12 December 2026 comparison](benchmarks.md#porffor-alpha-27-2026-12-12) is the baseline. Keep Porffor Alpha 27 as a fixed reference for regressions and repeat release comparisons against the latest stable or prerelease version published as npm `latest`. Record the exact version, compiler hash and flags.

| Workload | Measured baseline | Release goal |
| --- | --- | --- |
| One live call in a fresh default `scriptw-run` process | 2/17 wins, then 5/17 | All 17 faster on repeated runs, including both numeric loops |
| 64 calls in the default runner | 17/17 twice | Keep all 17 wins |
| Five matched edge apps in the default runner | 0/5 twice, 4.353 vs 2.363 ms on the first pass | Close half the gap first, then win all five |
| Five complete standalone edge executables | 4.609 MB with wtime's size setting, 3.816 MB with Binaryen too, 1.708 MB for Porffor | Beat the peer total and each corresponding file. Reach parity first with Binaryen, then without it |
| Standalone WASI launch | 17/17 single calls, 17/17 batches and 5/5 edge apps twice | Preserve all three results |

Use the ordinary release build, fresh processes, live inputs and checked output. Keep the runner's completion line, linked images and host behavior intact. Report shared runner bytes separately from image bytes. Count the entire executable for standalone comparisons. Keep a separate 10× goal against a named Scriptw baseline for each metric. Measure the process and output floor before committing to a 10× end-to-end target.

## Where the effort can pay off

On the first pass the runner averaged 1.892 ms against 1.908 ms for Porffor. Removing `retained-objects` reverses that result. A separate trial changed the unchanged runner's win count to 12/17 and 11/17. Use the individual gaps to choose work.

| Hypothetical saving on every launch | First pass wins | Repeat wins |
| --- | ---: | ---: |
| 50 µs | 7/17 | 7/17 |
| 100 µs | 12/17 | 11/17 |
| 150 µs | 16/17 | 13/17 |
| 200 µs | 17/17 | 16/17 |

These are arithmetic scenarios using the [recorded medians](assets/local-20261212/porffor-startup.csv), with Porffor held fixed. The repeat's largest gap was 413 µs on `numeric-loop-50000`, versus 117 µs on the first pass. Measure child CPU and scheduling variation before attributing the difference to code generation.

The best standalone build needs to lose **2,107,776 bytes** to tie the peer total, or **55.2%**. Each app is 373–460 KB over its own target. Saving 100 KB per app would close only 24% of the gap. Prioritize a dependency shared by several apps over a smaller encoding of one builtin.

## Weeks 1–2 · Establish the cost of each operation

**Runner and engine.** Profile the [runner](../../crates/scriptw-run/src/main.rs) on the print control, both numeric loops, empty join, reverse sort, retained objects, router and JSON API. Separate process startup, image checks, engine setup, module attachment, linking, instantiation, evaluation and shutdown. Pair each phase with child CPU, page faults and allocations. Compare against an empty child with the same output capture to quantify harness overhead. Keep the original launch boundary for published results.

**Compiler and wtime.** Add a diagnostic build that maps live Wasm functions, types, data, native instructions and GC metadata back to their owners. Capture the map before [WASI compaction](../../crates/scriptw-aot-wasm/src/wasi/compact.rs) discards names. Trace the first caller that retains each large helper. Compare a print control, a record, a property update, JSON output and all [six edge apps](../../crates/scriptw-cli/tests/fixtures/edge_rendering). Reconcile totals with actual file sizes and show unassigned bytes. Keep diagnostics out of measured files.

**First decision.** Identify work worth at least 100 µs on small launches and retained code worth at least 100 KB per app on three apps. These are proposed screening thresholds. If attachment alone cannot cover the launch budget, include process startup and teardown in the next prototype. If the Wasm is already compact but native code expands sharply, start with wtime's lowering.

## Weeks 3–6 · Remove repeated work

| Owner | First change to test | Proposed milestone and tradeoff |
| --- | --- | --- |
| Engine and wtime host | Trace [image admission](../../crates/scriptw-engine/src/embedding/precompiled.rs) through the host loader. Reuse an admitted file range and decoded metadata where the same information is read twice. Defer unused import setup. | Save 50 µs on small cases or 0.5 ms on linked apps. Keep file ownership, compatibility checks, stack guards and the copy fallback on `noexec` mounts. |
| AOT compiler | Fix the [full-pruning layout failure](current-inventory.md#next-work) to restore a comparison path. Derive builtin dependencies from actual operations, including implicit arguments iterators, error construction and callbacks. Remove the largest proven-dead dependency first. | Get the five optimized files below 3.3 MB. More precise analysis costs compilation time. Unknown uses keep the complete behavior. |

Test each change alone and together. Revert changes that improve a microbenchmark while regressing the full workload. Revisit linker ordering only if a new profile shows more opportunity than the previous 23–28 µs CPU saving.

## Weeks 7–12 · Change what the compiler prepares

**Precompute a launch plan.** Have the existing Wasm producer record the imports, entry signature, runtime dependencies and initialization needs of each program. Bind those facts to the image and verify them against the loaded module. Let the same engine instantiate a fresh store and realm with only the required services. Measure standalone scalar images and linked edge images separately. If shared runtime attachment dominates edge launches, prototype demand loading of its immutable sections with wtime. Budget for an image format revision, compatibility rejection tests and regeneration of all benchmark images.

**Specialize common records.** Begin with request and response objects in the router and JSON API. Prove which fields are ordinary own data properties, which values escape and where mutation can occur. Keep unobservable values in Wasm locals. Materialize the existing GC object before identity, aliasing or callbacks become observable. Preserve key order, getters, exceptions and `toJSON`. If proof fails, use the general operation. Count bytes removed after linking, since a single remaining caller can retain an entire helper.

**Control native expansion.** When the size map shows repeated cold sequences, compare sharing them in the Wasm emitter with sharing them in wtime. Measure call overhead, stack maps and final executable bytes. Preserve GC roots and barriers across calls. Keep one object model and one Wasm backend.

Aim for **150–200 µs** less launch time on small inputs, **half the linked edge launch gap** closed and **under 2.5 MB** for five optimized files. These are engineering targets. At 2.5 MB, another 0.79 MB would still be needed to reach the original peer total.

## Week 13 onward · Qualify the remaining cases

1. Rank losses by repeatable child CPU cost and per-file excess bytes. Reproduce the largest shared cause on a previously unseen program before extending an optimization. Include mixed record shapes, escaped values, Unicode, exceptions and allocation pressure.
2. Measure allocations, collections and peak live bytes. Allow allocation-free execution only with a proof. Force collections during correctness runs to exercise roots, callbacks and fallback paths. Track compile time, peak RSS, runner size and warm throughput alongside launch performance.
3. Use the [existing comparison procedure](../../CONTRIBUTING.md#comparison-with-porffor). Freeze inputs and actor order policy before timing. Run three independent interleaved passes on a quiet host, then repeat on a second machine. Report medians, tails, paired uncertainty and every case. Treat results that overlap a tie as inconclusive. Keep the original eight-way panel separate from any smaller diagnostic panels.
4. Verify all 544 clock combinations and every edge output against Node. Keep query visible until the peer produces the right Unicode result. Run affected compiler and engine suites, then the full pinned Test262 campaign before release. Follow the [verification limits](../../CONTRIBUTING.md) and publish benchmark charts, raw results, identities and any remaining losses together.

At each milestone, compare the measured savings with the remaining gap. If a change misses its budget, use the new cost breakdown to choose the next layer. Keep the first two weeks bounded and re-estimate the later work from those results.
