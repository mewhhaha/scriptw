# GC roots in smaller React Worker functions

**58 of 60 smaller functions shrank, saving 14,736 Wasm bytes.** The 16 affected functions that workerd optimized produced 7.8% less machine code. End-to-end CPU and wall time were inconclusive.

![GC root saves, optimized machine code and optimization duration](loop-roots.svg)

## Where the savings came from

The [earlier change for `Qa`](qa.md) scanned ordinary functions of at least 16 KiB. That cutoff came from the cost of splitting large functions into helpers. Even a small function can repeat a long sequence of local saves at multiple loop heads. The [compiler](https://github.com/mewhhaha/scriptw/commit/87d2b841d) now considers any ordinary function with at least two checkpoints. It keeps the original code unless the replacement is smaller. It still skips resumable bodies, functions with certified scalar regions and functions changed by outlining.

We found 60 ordinary Wasm bodies below 16 KiB containing 158 checkpoints. The baseline had 9,232 static JavaScript local saves, excluding receivers. Pruning left 3,995, a 56.7% reduction. The split package went from 5,165,773 to 5,151,037 bytes. Functions with at least three checkpoints accounted for 10,036 bytes of savings. Including two-checkpoint functions saved another 4,700 bytes.

| Function | Module and index | Checkpoints | Local saves before → after | Wasm bytes saved | Checks executed |
| --- | --- | ---: | ---: | ---: | ---: |
| `link` | app#794 | 4 | 372 → 115 | 899 | 0 |
| `Nt` | 8#2735 | 4 | 240 → 43 | 692 | 1,480 |
| `decodeStructured` | app#663 | 6 | 588 → 363 | 583 | 0 |
| `Sa` | 8#1499 | 2 | 254 → 103 | 387 | 0 |
| `Y` | 8#2679 | 2 | 144 → 24 | 347 | 51,080 |
| `utf8Decode` | app#519 | 2 | 124 → 51 | 293 | 343,188 |
| `asciiBytesToString` | app#510 | 2 | 34 → 34 | 0 | 343,508 |

During initialization and 20 alternating Flight and HTML pairs, 22 functions ran. Only 34 of the 158 sites executed, with **zero entries into the collection path across 827,086 checks**. The host still compiles that code. For example, `Sa` ran 5,700 times without reaching its two checkpoints. Functions reached on this route accounted for 5,067 of the saved bytes.

Two functions stayed unchanged. `rr` had already been split into six helpers, invalidating the original byte offsets. In `asciiBytesToString`, removing a few locals left more individual stores after the eight-value batches. Rebuilding the checkpoints did not reduce the body.

## Cost on the storefront

Across 12 paired traces through 150 responses, the same 16 changed functions reached workerd’s optimizing tier in every trace. Their combined machine code fell from 235,320 to 216,928 bytes. The median sum of optimization durations per trace fell from 166.26 to 148.65 ms, a paired change of −14.37% (95% interval −23.26 to −0.49%). These durations include scheduling delays and may overlap. They cannot be treated as elapsed request time or process CPU.

Uninstrumented runs alternated two local workerd processes after each request pair, each with its own heap and connection. All 12,720 timed responses matched Node. Each experiment used one logical CPU on a shared Linux x64 Ryzen 7 7800X3D on December 17, 2026. Values are medians. Changes are medians of within-trial ratios with 95% bootstrap intervals from 5,000 resamples using seed 42.

| CPU window | Before | After | Paired change (95% interval) |
| --- | ---: | ---: | ---: |
| [JavaScript to split Wasm, 32 alternating builds](loop-roots-profiles.json.xz) | 273.56 ms | 277.12 ms | +1.06% (−0.86 to +3.10%) |
| [First 180 responses, 12 trials](loop-roots-normal.json.xz) | 1,861.20 ms | 1,858.41 ms | −1.27% (−2.35 to +0.74%) |
| [Responses 241–420, 10 trials](loop-roots-sustained.json.xz) | 1,352.63 ms | 1,352.48 ms | +0.02% (−0.76 to +1.72%) |
| [All 420 responses, same trials](loop-roots-sustained.json.xz) | 3,714.31 ms | 3,706.68 ms | +0.11% (−1.27 to +0.86%) |

Through 420 responses the paired wall-time change was −0.70% (−2.97 to +1.46%). Seven alternating bundled builds showed higher median compiler CPU, from 217.64 to 228.41 ms. The focused split-build experiment timed just the compiler command with the same source inputs, two warmup pairs and alternating order. A small build cost remains plausible. The native shared library shrank from 10,363,544 to 10,285,720 bytes. All 480 native embedded responses matched Node.

## Safety and next steps

The [profiler](../../../tests/profile_worker_roots.py) operates on temporary WABT copies. It counts calls per response, guard visits per site and how often the guard took the collection path. In a separate four-pair run, forcing each reached site on its first visit exercised all 34 sites reached by this route on both builds. Outputs matched Node. The other 124 sites remain unexercised here. The [archive](loop-roots-profiles.json.xz) includes counts, pre-instrumentation hashes, split build samples in seconds, native measurements and the Test262 report.

A smaller [nested loop test](../../../tests/test_gc_loops.py) retained objects across backedges, catch and finally on both WASI hosts. With eight temporary buffers, portable linear memory fell from 9,175,040 to 2,949,120 bytes. All 350 differential checks passed with the Node 24.19.0 oracle, along with GC, CLI, embedding, linker, UTF-8, runtime library and Wasm effects checks.

**Next, measure the guard itself.** Two byte conversion functions account for 83% of visits. A low-effort experiment could measure the CPU ceiling for checking less often in those loops. Fewer checks can increase peak memory, so compare under allocation pressure. A larger compiler project could share liveness analysis across outlining and GC, enabling pruning in `rr` and `ya`. That requires tracking rewritten local indices and exception edges. Neither follow-up has measured gains yet.

## Reproduction

Use the [storefront setup](split.md#reproduction), Node 26.15.0, workerd 2026-12-16 and WABT. Set `prev` to a separate release build of `0ced19c50`. The timing archives record this baseline revision with the compiler change applied locally. The profile hashes match the timed modules.

```bash
./build.sh --check && ./build.sh --jobs 1
common=(--dd ../dd --workerd "$w/node_modules/.bin/workerd")
roots=(python3 -Bu tests/profile_worker_roots.py "${common[@]}")
for label in previous split; do
  args=()
  if [ "$label" = previous ]; then args=(--compiler "$prev"); fi
  taskset -c 3 "${roots[@]}" "${args[@]}" --json "build/$label.json"
  taskset -c 3 "${roots[@]}" "${args[@]}" --force-once --pairs 4 --json "build/stress-$label.json"
done
bench=(python3 -Bu tests/bench_worker_tiers.py "${common[@]}" --previous "$prev" --default-only --interleave --no-threads)
taskset -c 3 "${bench[@]}" --trials 12 --pairs 90 --compile-trials 12 --trace-pairs 75 --json build/normal.json
taskset -c 6 "${bench[@]}" --trials 10 --pairs 210 --json build/sustained.json
taskset -c 8 python3 -Bu tests/test_react.py --dd ../dd --previous "$prev" --rounds 120 --build-rounds 7
python3 scripts/report_worker_tiers.py docs/benchmarks/2026-12-17/loop-roots-normal.json.xz --reference previous/default --function '8#2735'
```

On December 17, 2026 the following [pinned Test262 subset](https://github.com/tc39/test262/tree/61dc4de40b466df629a796773055b825e7a9e8fe) ran under wtime-aot x64 baseline in both applicable modes. All 2,977 executions across 1,556 files passed, with zero failures and zero unsupported cases.

```bash
mkdir -p build/opt/prune
paths=language/statements/for,language/statements/for-in,language/statements/for-of,language/statements/while,language/statements/do-while,language/statements/try,language/statements/labeled
taskset -c 2,4,5,7,10,12 python3 -Bu scripts/run_test262.py --paths "$paths" --both-modes --runner wtime-aot --jobs 6 --timeout 60 --json build/opt/prune/262.json
```
