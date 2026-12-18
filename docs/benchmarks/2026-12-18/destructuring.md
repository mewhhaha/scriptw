# Ordinary array destructuring on the RSC storefront

**Keep the compiler at [ec81ede3f](https://github.com/mewhhaha/scriptw/commit/ec81ede3fddc7b4c74f9764275d5ad676b03d9b3) for this optimization.** The best prototype cut dense pair CPU by 73.66% and preserved the custom iterator caches. In the actual split Worker, full-session CPU rose 1.69% [1.04, 2.07]. All experimental compiler changes are archived below.

## Where the allocations came from

The [baseline allocation trace](destructuring-base.json.xz) counted 106 Flight and 212 HTML array iterator results behind the zero-argument call adapter. Each requested 128 bytes. Removing them could save at most 1.75% of Flight bytes and 1.06% of HTML bytes. The earlier [rest binding change](../2026-12-17/iterators.md) is already in this baseline.

The largest sites in the fourth checked pair were as follows. The names come from the compiler IR for the embedded storefront. Counts are result objects, usually two per binding pair.

| Generated function | Source of pair | Flight | HTML |
|---|---|---:|---:|
| `tc` (2037) | Item yielded by synchronous iteration | 56 | 56 |
| `constructor` (190) | Item yielded by synchronous iteration | 12 | 32 |
| `get` (1757) | String split on `#` | 24 | 24 |
| Anonymous (1791) | Direct call to function 1812 | 10 | 10 |
| `dr` (840) | Two `useState` calls | 0 | 40 |
| Other sites | | 4 | 50 |

## What preserved the caches

The [focused benchmark](../../../tests/bench_destructuring.py) runs 60,000 destructurings. The custom case creates fresh records. The ordered case reuses two records with opposite property order, so each binding has a stable slot but the two bindings need different caches. The mixed case alternates the ordered iterator with a dense array at the same site.

| Paired native CPU change | Dense | Custom | Ordered | Mixed |
|---|---:|---:|---:|---:|
| [Branch at each binding](destructuring-branch-control.json.xz) | −40.35% | +3.50% | +5.28% | −20.14% |
| [Shared step with separate slots](destructuring-shared-control.json.xz) | −43.86% | +13.27% | +0.24% | −23.99% |
| [Guard the whole pair](destructuring-pair-control.json.xz) | −73.66% | −0.48% | +1.25% | −44.98% |

* The [branch prototype](destructuring-branch.patch.xz) checks the cached method and iterator brand once, then branches at each non-elided binding. It retains the original generic call, object check and property reads. It [removed](destructuring-branch.json.xz) all 106 and 212 candidates, but each binding gained more code.
* The [shared prototype](destructuring-shared.patch.xz) passes a distinct pair of cache slots to the existing step helper. It [removed the same objects](destructuring-shared.json.xz). The helper bypassed the compiler's inline record reads. On fresh custom results, cached getter calls rose from 120,001 to 360,001. Retaining separate slots alone did not preserve the old cost.
* The [pair prototype](destructuring-pair.patch.xz) accepts two local identifier initializations with no intervening user code. It checks dense storage, both elements, the original array prototype, unbound same-realm data methods and the absence of `return` along the intact iterator prototype chain. A miss takes the entire original binding path before any observable operation. The fast path skips the iterator and both results. It [saved](destructuring-pair.json.xz) 153 allocations (15,504 bytes) on Flight and 267 (27,056 bytes) on HTML. Four and 34 candidate results remained respectively.

The [probe](../../../tests/profile_destructuring.py) counts direct Wasm calls in a separate run. For both custom controls the [pair counts](destructuring-pair-counts.json.xz) matched the [baseline](destructuring-base-counts.json.xz) exactly. The ordered case needed two record slot lookups across all 60,000 iterations. The [branch](destructuring-branch-counts.json.xz) also preserved those custom counts apart from the new guard. The [shared helper](destructuring-shared-counts.json.xz) added step calls as well. Fallback counters inside the cached getter overlap. Dense pair requests to the allocator fell from 180,353 to 353 including startup, and collections fell from nine to zero.

For the pair prototype, the 95% CPU intervals were [−73.81, −73.36]% dense, [−5.19, +1.68]% custom, [−3.53, +6.76]% ordered and [−47.85, −44.07]% mixed.

## Where the storefront paid for collection

| Prototype | Native Flight | Native HTML | Native combined | Full workerd CPU | Split Wasm bytes |
|---|---:|---:|---:|---:|---:|
| Baseline | — | — | — | — | 5,186,049 |
| Branch | +16.73% | −4.46% | +0.32% | +3.74% | 5,192,697 |
| Shared | +16.48% | −4.92% | −0.22% | −0.25% | 5,181,588 |
| Pair | +21.78% | −4.56% | +0.86% | +1.69% | 5,188,019 |

In the [three-way native trials](destructuring-shared-native.json.xz) and [pair trials](destructuring-pair-native.json.xz), every prototype changed the 512-response collection counts from 5 Flight and 105 HTML to 38 Flight and 71 HTML. Flight calls without a collection showed little change for the pair guard, −0.45% [−0.99, +0.86] using each trial's mean CPU for those calls. The subset is descriptive because different requests collected. Combined CPU intervals included zero for all three builds.

In [workerd](destructuring-shared-worker.json.xz) the shared helper's full-session change was inconclusive [−0.96, +1.20]%, while warm Flight CPU rose 15.56%. The [pair guard](destructuring-pair-worker.json.xz) raised warm Flight CPU by 18.72% [12.52, 21.80] and reduced warm HTML CPU by 2.42% [0.24, 3.96]. These route windows exclude 60 warmup pairs. Full-session measurements include launch and all 320 responses.

Three controls tested the explanation.

1. In ten native trials over 128 responses, [Flight alone](destructuring-pair-flight.json.xz) changed by −0.55% [−1.48, +0.29] and [HTML alone](destructuring-pair-html.json.xz) by +2.05% [+0.75, +3.57]. Collection counts matched within each comparison, 13 and 42 respectively.
2. [Offering idle maintenance](destructuring-pair-native-idle.json.xz) after each render charged all 64 collections to HTML on both builds over 256 alternating responses. Flight changed by −1.50%, HTML by +2.57% and combined CPU by +1.71% [+0.75, +2.91]. The timing includes maintenance.
3. [Restricting the guard to loops](destructuring-loop.patch.xz) [saved](destructuring-loop.json.xz) only 102 and 138 allocations. A [single checked native run](destructuring-loop-native.json.xz) still found 36 Flight and 74 HTML collections over 512 responses after 24 warmup pairs. This control measured where collections occurred. One trial cannot establish a CPU change.

The cheapest next experiment is to count descriptor probes per pair and test one guarded read of each live method slot. Even a large local win has limited reach at 51 and 89 eligible pairs per response. A larger project would bound GC work per request. It could reduce sensitivity to route order across multiple allocation optimizations, but requires tracking mutations during incremental marking and measuring memory retention.

## Reproduction and correctness

Measured December 18, 2026 on Linux x64, Ryzen 7 7800X3D, goosew v2026.6-2, wtime-aot v0.14.0, Node 26.15.0 and workerd 2026-12-16. Follow the [storefront setup](../2026-12-17/split.md#reproduction). Apply each decompressed patch separately to the baseline. Build each checkout with `./build.sh --check && ./build.sh --jobs 1`. Set `prev`, `branch`, `shared` and `pair` to the corresponding absolute CLI paths. Use the benchmark scripts from this report's checkout, WABT for probes and the local workerd executable for `workerd`.

```sh
python3 tests/bench_destructuring.py --previous "$prev" --current "$pair" --cpu 7 --rounds 32 --json build/control.json
python3 tests/profile_destructuring.py --compiler "$pair" --json build/counts.json
python3 tests/profile_render_allocations.py --dd ../dd --compiler "$pair" --json build/allocations.json
taskset -c 1 python3 tests/bench_react_pairs.py --dd ../dd --previous "$prev" --compiler "$pair" --trials 12 --pairs 256 --json build/native.json
taskset -c 3 python3 tests/bench_worker_tiers.py --dd ../dd --workerd "$workerd" --previous "$prev" --compiler "$pair" --trials 12 --interleave --default-only --pairs 160 --json build/worker.json
```

Repeat the focused comparison and probes for each build. For the three-way storefront runs use `--compiler "$shared" --intermediate "$branch"`. The candidate is called current in native data and split in workerd. For the loop control use the loop compiler and `--trials 1`. For idle maintenance use `--maintain --pairs 128 --trials 10`. For single routes use `--pairs 64 --trials 10` with `--mix flight` on CPU 5 or `--mix html` on CPU 7. Native trials discard 48 warmup responses. The harnesses check results against Node, normalizing loader times in the storefront. Machine load varied, so compare within each run. Percentages use [paired median ratios](../../../scripts/report_worker_tiers.py) with 95% bootstrap intervals, 5,000 resamples and seed 42.

The pair prototype and unchanged compiler each passed 365 differential checks with Node 24.19.0. The prototype also passed 16 embedding tests, 16 loop GC tests and three Wasm effects tests. The [new cases](../../../tests/run_tests.py) cover inherited close hooks, accessor and bound method replacements, holes, mutation and cache invalidation.

On December 18, 2026 the pair prototype passed all 1,504 executions across 774 files in this [Test262 subset](destructuring-pair-262.json) at [pin 61dc4de40](https://github.com/tc39/test262/tree/61dc4de40b466df629a796773055b825e7a9e8fe). Zero failed and zero were unsupported. The runner used wtime-aot x64 baseline in both applicable modes.

```sh
taskset -c 4,6,8,10 python3 -Bu scripts/run_test262.py --paths language/destructuring,language/statements/let/dstr,language/statements/const/dstr,language/statements/for-of/dstr --both-modes --runner wtime-aot --jobs 4 --timeout 60 --json build/pair-262.json
```
