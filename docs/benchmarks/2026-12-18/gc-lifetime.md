# Flight tail CPU and allocation lifetimes

**Background compilation coincided with the most expensive warm Flight responses.** None of 3,600 warm Flight responses started a Scriptw collection or resumed marking. The compiler prototype removed 6.73% of the remaining marking decisions. Its workerd session CPU change against the [fixed-range build](gc-ranges.md) was −0.50% with a 95% interval of −1.86% to +3.27%.

## Which work fell on Flight?

The [response probe](../../../tests/profile_gc_tail.py) compared static frames and fixed ranges. Each build ran six trials in each of three modes, alternating Flight and HTML for 160 pairs. The probe counts starts through the guest GC counter and increments a diagnostic global on every entry to the marking resume function. It records process CPU, main-thread CPU and wall time at each response. Separate traced runs collect line-buffered Wasm compilation events.

The [raw diagnostics](gc-lifetime-tail.json.xz) include 100 warm Flight responses per trial after discarding 60 pairs. We took the five highest process CPU samples in each trial. The table shows medians across those 30 responses per row. Each column has its own median. Other CPU is process minus main-thread CPU per response.

| Build and host mode | Process CPU | Main thread | Other CPU | Optimizing compilation observed |
|---|---:|---:|---:|---:|
| Frames, default | 6.40 ms | 3.23 ms | 3.17 ms | Trace off |
| Fixed ranges, default | 7.24 ms | 3.35 ms | 3.57 ms | Trace off |
| Frames, traced | 6.91 ms | 3.21 ms | 3.32 ms | 22/30 |
| Fixed ranges, traced | 7.60 ms | 3.29 ms | 3.94 ms | 24/30 |
| Frames, baseline compilation only | 5.95 ms | 5.90 ms | 0.00 ms | 0/30 |
| Fixed ranges, baseline compilation only | 5.86 ms | 5.81 ms | 0.00 ms | 0/30 |

Optimizing compilation completions appeared during 120 of 600 warm Flight intervals for fixed ranges, including 24 of the 30 most expensive. For frames the corresponding counts were 114 of 600 and 22 of 30. Both builds recorded Scriptw GC work on 258 of 600 warm HTML responses in each mode. The same probe found no warm Flight starts or resumes. It does not measure host GC or time spent on store checks.

CPU and trace events cover the interval since the Worker's previous response. Background work can begin earlier or run while another Worker serves a pair. This association cannot assign every CPU cycle to compilation or explain why one build crossed a tiering threshold earlier. Disabling optimizing compilation increased median warm Flight CPU for fixed ranges from 2.98 to 5.04 ms. Keep the default host settings.

## Compiler experiments

The [initial call profile](gc-lifetime-ranges-calls.json.xz) recorded 5,199,329 scalar or bulk store helper calls in the runtime and 531,240 in generated JavaScript functions over 40 warm pairs. The call site determines attribution. A generated function that invokes a runtime helper can cause further writes counted in the runtime.

* **Array initialization.** The lowering IR optimizer tracks the capacity and initialized length of unaliased array literals on the operand stack. Nested literal writes and holes advance the known length. Calls, spreads, aliases, control flow and unknown effects end the proof. Initializers store into the allocated backing buffer and publish the new length before any generic push. The [inline build](gc-lifetime-ir-calls.json.xz) replaced 54,520 of 102,520 calls to the array push helper from generated functions. It added 21,462 bytes across the three split modules. A second version shares a small helper.
* **Runtime allocations.** Before forming ranges, the Wasm lowering pass checks direct call chains for collector transitions. It retains a fresh local across calls proven unable to collect, tracks known allocating constructors through unboxing and discards local definitions made inside a branch at its join. Loops, exceptions and unknown calls discard facts. Import, indirect and recursive calls cannot establish the proof. Borrowed objects do not count as new allocations. The [combined call profile](gc-lifetime-wide-calls.json.xz) shows most eliminated checks were in runtime code.

| Build, 256 warm pairs | Marking decisions | Reduction | Active barrier calls | Split Wasm bytes |
|---|---:|---:|---:|---:|
| [Fixed ranges](gc-ranges-fixed-counts.json.xz) | 38,397,392 | — | 63,586 | 5,204,793 |
| [Inline arrays](gc-lifetime-ir-counts.json.xz) | 38,048,464 | 0.91% | 63,220 | 5,226,255 |
| [Runtime lifetimes](gc-lifetime-proof-counts.json.xz) | 36,161,732 | 5.82% | 56,285 | 5,203,033 |
| [Lifetimes and inline arrays](gc-lifetime-wide-counts.json.xz) | 35,812,804 | 6.73% | 55,919 | 5,224,495 |
| [Lifetimes and shared array helper](gc-lifetime-packed-counts.json.xz) | 35,812,804 | 6.73% | 55,919 | 5,203,100 |

## End-to-end CPU

Each row shows the median paired change over eight rotating trials with 95% bootstrap intervals. Negative values mean lower CPU. Workerd covers launch through all 320 responses. Native x64 covers 512 responses after 24 warmup pairs. Host load varied between batches. Compare each change with its own paired reference.

| Experiment | Reference | Split workerd | Native x64 |
|---|---|---:|---:|
| [Inline arrays](gc-lifetime-direct.patch.xz) | Main | +0.17% [−1.40, +1.74] | +0.27% [−1.04, +1.30] |
| [Inline arrays](gc-lifetime-ir.patch.xz) | Fixed ranges | +0.17% [−1.25, +0.48] | −0.08% [−1.67, +1.01] |
| [Runtime lifetimes](gc-lifetime-proof.patch.xz) | Fixed ranges | +0.67% [−0.72, +1.21] | +0.44% [−2.22, +2.20] |
| [Lifetimes and inline arrays](gc-lifetime-wide.patch.xz) | Fixed ranges | −0.50% [−1.86, +3.27] | −1.38% [−2.81, +0.57] |
| [Shared array helper](gc-lifetime-compact.patch.xz) | Main | −1.24% [−2.07, −0.69] | +0.26% [−1.97, +0.98] |
| [Lifetimes and shared array helper](gc-lifetime-packed.patch.xz) | Runtime lifetimes | +1.14% [−0.18, +2.78] | +0.03% [−1.81, +1.82] |

The combined inline build still used 2.62% more workerd session CPU than main [1.15, 4.89]. Against fixed ranges its Flight p95 process CPU fell 13.95% [−21.86, −2.65], while p95 main-thread CPU changed by +0.47% [−3.78, +2.34]. Native Flight p95 CPU remained 49.12% above main. The tail diagnostic concerns the earlier frame and fixed-range builds. It cannot establish the cause of the combined build's timing changes.

The shared helper added 103 bytes on main. The initial 1.24% saving did not repeat in the two-build comparison, which measured +0.15% [−2.07, +0.97]. Across the 16 paired trials the change was −0.73% [−1.64, +0.17]. Keep the compiler changes experimental.

## What to try next

**Short term.** Rank the Wasm functions whose optimizing compilations finish in high-CPU Flight intervals. The existing per-function trace reader makes this a small profiling change. It can identify repeated compilation costs but cannot recover exact start times from completion events.

**Longer term.** Use those measurements to test splitting cold branches out of frequently optimized functions. That requires more compiler work and can add call overhead. The 3.57 ms median off-thread CPU during the highest-cost Flight intervals can include work unrelated to Wasm compilation. The saving over a whole session remains unknown.

## Verification

All six builds passed typechecking and 16 embedding tests apiece. All four incremental variants matched the fixed-range reference on every one of 560 responses for ordered barrier additions, scanned words, allocation bytes, linear memory and collection counts. Each inspected 14,702 words and queued 561 blocks over the warm interval. The [handoff probe](../../../tests/probe_gc_handoff.py) retained a child across object replacement, array truncation, snapshot restore and forced collection. Disabling barriers in temporary modules lost the child.

The combined inline build and the shared helper on main each passed 365 differential checks on native and portable hosts. Separately, on December 18, 2026 the combined inline build passed 77 pinned Test262 cases with 0 failures and 0 unsupported on wtime-aot x64 baseline. The command ran in the wide checkout.

```sh
taskset -c 4 python3 scripts/run_test262.py --paths language/expressions/array,built-ins/Array/prototype/push --runner wtime-aot --jobs 1 --json ../test262.json
```

## Reproduction

Use the [December 18 environment and storefront](gc-elision.md#reproduction) at [b56d92c7d](https://github.com/mewhhaha/scriptw/commit/b56d92c7d5d2ba423a2bd8bf5653e6531e042b4d). The direct and compact patches apply independently to main. Build the [frame and fixed-range references](gc-ranges.md#reproduction) as before. Each incremental patch in the table applies independently on top of fixed ranges, including the combined variants. Run `./build.sh --check && ./build.sh --jobs 1` and `python3 tests/test_embedding.py` in each checkout. Use the probes from this checkout.

```sh
taskset -c 3 python3 tests/profile_gc_tail.py --dd ../dd --workerd "$workerd" --previous "$builds/frame/build/bin/scriptw" --compiler "$builds/ranges/build/bin/scriptw" --pairs 160 --trials 6 --json build/tail.json
python3 scripts/report_gc_slices.py build/tail.json
for k in ranges ir wide
do
  taskset -c 5 python3 tests/profile_gc_calls.py --dd ../dd --compiler "$builds/$k/build/bin/scriptw" --pairs 64 --json "build/$k-calls.json"
done
for k in ranges ir proof wide packed
do
  cli="$builds/$k/build/bin/scriptw"
  python3 tests/probe_gc_handoff.py --compiler "$cli"
  python3 tests/profile_gc_refills.py --compiler "$cli" --dd ../dd --pairs 280 --json "build/$k-counts.json"
done
python3 scripts/report_gc_slices.py --check-queue build/{ranges,ir,proof,wide,packed}-counts.json
```

Use the [timing commands](gc-resume.md#correctness-and-reproduction) with main as previous. All timing batches use uninstrumented Wasm, real clocks and eight trials. Each response is checked against Node after normalizing loader times. Counter runs use a fixed guest clock. The tail probe uses real clocks, two interleaved Workers and GNU `stdbuf` for line-buffered compilation traces.

| Raw timings | Intermediate | Control | Candidate | workerd CPU core | Native CPU core |
|---|---|---|---|---:|---:|
| Arrays [workerd](gc-lifetime-worker-array.json.xz), [native](gc-lifetime-native-array.json.xz) | ranges | ir | direct | 3 | 1 |
| Lifetimes [workerd](gc-lifetime-worker.json.xz), [native](gc-lifetime-native.json.xz) | ranges | proof | wide | 3 | 1 |
| Shared helper [workerd](gc-lifetime-worker-compact.json.xz), [native](gc-lifetime-native-compact.json.xz) | proof | compact | packed | 4 | 6 |
| [Shared helper repeat](gc-lifetime-worker-repeat.json.xz) | omitted | omitted | compact | 4 | — |

Run `python3 scripts/report_gc_slices.py` on each timing file using `--reference intermediate` or `--reference previous`. Pass both shared-helper workerd files with `--pool` to match their identical builds by Wasm hash.
