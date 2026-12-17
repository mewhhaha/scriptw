# Which iterator results can the compiler eliminate?

**The compiler now skips temporary iterator results in the rest loop of array destructuring.** In `const [first, ...tail] = values`, the loop needs only the completion flag and each yielded value. With an ordinary dense array and its original values iterator, the compiler can prove the result object stays private. The [runtime guard](../../../src/rt_obj.goose) checks the cached method and receiver and rechecks the live storage on each step. Custom methods and holes retain ordinary dispatch.

Compared with [51912b59c](https://github.com/mewhhaha/scriptw/commit/51912b59c27776b0660238aaffd6595aebd058aa), the [retained change](../../../src/lower.goose) cut focused rest CPU by **57.73%**. The production DD React Router storefront rarely uses this pattern. Its 512-response native CPU change was inconclusive at +0.39% [−0.83, +1.72]. Its 320-response workerd CPU fell 0.30% [0.03, 0.78]. The split package shrank by 257 bytes to 5,186,049 bytes.

The [20 paired trials](iterators-rest-focused.json.xz) put the 95% interval at 56.49–58.86% lower CPU. The loop [avoided 60,000 allocations](iterators-rest-counts.json.xz) and collected once instead of five times. Ordinary pairs and custom iterators showed no clear CPU change. The [native repeat](iterators-repeat.json.xz) and [workerd report](iterators-worker.json.xz) label the retained version intermediate. The two broader experiments below remain outside the compiler.

## Where the records came from

The [profiler](../../../tests/profile_render_allocations.py) tags calls to `new_record` in the iterator and generator dispatchers with the active builtin ID. The [host](../../../tests/fixtures/edge/profile-allocations.cjs) attributes the next allocation to that method and the nearest visible JS frame. These counts cover the fourth Flight and HTML pair after three warmups. All eight responses matched the Node reference after normalizing loader times. Each result requested 128 bytes before alignment and headers. The counts cover these builtin result records only. A custom method can return any object.

| Producer | [Original Flight](iterators-base.json.xz) | [Rest Flight](iterators-rest.json.xz) | [Loops Flight](iterators-loops.json.xz) | Original HTML | Rest HTML | Loops HTML |
|---|---:|---:|---:|---:|---:|---:|
| Array iterator next (322) | 141 | 139 | 139 | 314 | 312 | 312 |
| Map iterator next (332) | 14 | 14 | 0 | 35 | 35 | 1 |
| Set iterator next (333) | 3 | 3 | 3 | 4 | 4 | 3 |
| Generator next (328) | 13 | 13 | 13 | 33 | 33 | 33 |
| Total result records | 171 | 169 | 155 | 386 | 384 | 349 |
| All allocation requests | 7,467 | 7,465 | 7,451 | 24,549 | 24,547 | 24,512 |
| All requested bytes | 774,852 | 774,596 | 772,804 | 2,556,930 | 2,556,674 | 2,552,194 |

Rest denotes the shipped version. Loops adds the experimental Map and Set optimization. Only the completion flag and the yielded value reach the body. The [rest binding](../../../src/lower.goose) now uses the same operation as a synchronous `for…of` loop and spread. It uses the original cached method after earlier bindings have run. If stepping throws, the iterator is left alone. If appending a yielded value throws, the enclosing handler closes the iterator.

The [Map and Set prototype](iterators-loops.patch.xz) verifies both the receiver brand and the cached method, including its realm and binding. In this prototype a matching Map or Set iterator can return the value directly. A private sentinel distinguishes completion from a yielded `undefined`. The cursor reads live storage on every step, preserving deletion, insertion and exhaustion. Entry arrays can escape and remain fresh. [Public calls](../../../src/rt_builtins.goose) wrap values in fresh result records, including after exhaustion. Replaced methods, proxies and mismatched receivers take ordinary dispatch. Delegating generators can expose the original result through `yield*`.

## Why the broader change stayed out

In the baseline, 108 Flight and 214 HTML array results went through a zero-argument call adapter for destructuring. A further 33 and 100 came from Promise and collection consumers. Together these accounted for about 82% of the profiled records. Removing every one could save at most 18,048 and 40,192 requested bytes respectively.

A [prototype patch](iterators-broad.patch.xz) against the baseline applied the guarded step to non-elided destructuring elements and internal consumers as well as Map and Set loops. It [removed](iterators-broad.json.xz) 155 of 171 Flight records and 349 of 386 HTML records. Its [custom iterator control](iterators-broad-focused.json.xz) cost 19.98% more CPU [14.82, 21.65]. The generic step used ordinary property lookup where individual binding sites had cached reads.

In [12 native trials](iterators-broad-native.json.xz) over 128 alternating requests, both versions collected 27 times. Seven pauses moved from HTML to Flight. Flight CPU rose 15.58% [13.51, 18.62] and combined CPU changed by −0.32% [−2.16, +1.44]. In [workerd](iterators-broad-worker.json.xz), after discarding 60 pairs, Flight CPU rose 13.5% and HTML fell 4.8%. Separate nine-trial runs measured [Flight alone](iterators-flight.json.xz) at −2.76% and [HTML alone](iterators-html.json.xz) at +5.52%. Route mix affects both which request pays for collection and which objects are live at the checkpoint. These reports label the broad prototype current or split. Intermediate applies the array changes alone.

## Why the Map and Set prototype stayed out

The [focused benchmark](../../../tests/bench_iterator_results.py) compares 24 alternating native process pairs after two warmups. Each output was checked against Node. [Allocator probes](iterators-counts.json.xz) ran separately in portable Wasm.

| [Case](iterators-focused.json.xz) | Requests to the allocator removed | Paired CPU change and 95% interval |
|---|---:|---:|
| Array rest, 10,000 loops | 60,000 | −59.38% [−59.57, −59.21] |
| Map values, 20,000 loops | 80,000 | −63.67% [−64.27, −58.70] |
| Set values, 20,000 loops | 80,000 | −70.53% [−71.99, −69.89] |
| Observable next results | 0 | +1.82% [−0.64, +3.67] |
| Custom iterator pair | 0 | −0.63% [−2.20, +1.99] |

The [first Map and Set version](iterators-map-set.json.xz) raised CPU by 1.22% [0.43, 1.75] over 128 native responses. The second prototype also optimizes rest bindings and reserves its helper after the JS functions. In [12 trials over 256 warm responses](iterators-native.json.xz), total thread CPU changed by −0.67% [−1.90, +1.18]. Both versions charged all 55 collections to HTML. Intermediate is the earlier Map and Set build.

A [two-way run over 512 responses](iterators-extended.json.xz) measured +1.01% [+0.60, +1.37] total native CPU. Flight changed by −3.75% [−4.32, −3.16] and HTML by +2.38% [+1.71, +2.56]. Five of 110 collections moved from Flight to HTML.

A [12-trial repeat](iterators-repeat.json.xz) measured −0.17% [−1.03, +1.22] for that prototype. Pooling both 512-response runs gave +0.77% [+0.18, +1.19] CPU. The rest-only build kept the original distribution of five Flight and 105 HTML collections.

Across [12 workerd trials](iterators-worker.json.xz) serving 320 alternating requests each, including launch, paired process CPU changed by +0.04% [−0.82, +0.50]. After 60 warmup pairs the changes were +1.54% [−1.11, +2.91] on Flight and −0.93% [−1.59, +1.41] on HTML. Intermediate uses only the rest binding change. The prototype helps iterator-heavy code. The storefront results do not establish an overall workerd speedup.

## Next experiment

Ordinary destructuring produced most of the array results. A larger compiler change could preserve the existing cached property reads on the custom path and specialize only the confirmed builtin path. This adds code at each binding site. The potential savings are bounded by the 108 Flight and 214 HTML records above, so measure code size and mixed-route CPU together before enabling it.

## Reproduction

Measured December 17, 2026 on Linux x64, Ryzen 7 7800X3D, goosew v2026.6-2, wtime-aot v0.14.0, Node 26.15.0 and workerd 2026-12-16. Follow the [storefront setup](split.md#reproduction). Build each checkout with `./build.sh --check && ./build.sh --jobs 1`. Set `prev` to the baseline's absolute `build/bin/scriptw` path and `workerd` to the local executable. The reports include artifact hashes. Use WABT for the probes. Instrumented runs contributed no timings.

```sh
python3 tests/profile_render_allocations.py --dd ../dd --compiler "$prev" --json build/base.json
python3 tests/profile_render_allocations.py --dd ../dd --json build/current.json
python3 tests/bench_iterator_results.py --previous "$prev" --cpu 7 --rounds 20 --json build/loops.json
taskset -c 1 python3 tests/bench_react_pairs.py --dd ../dd --previous "$prev" --pairs 128 --trials 12 --json build/native.json
taskset -c 1 python3 tests/bench_react_pairs.py --dd ../dd --previous "$prev" --pairs 256 --trials 12 --json build/extended.json
taskset -c 3 python3 tests/bench_worker_tiers.py --dd ../dd --workerd "$workerd" --previous "$prev" --interleave --default-only --pairs 160 --trials 12 --json build/worker.json
```

Use the current checkout for the rest-only build. To reproduce the three-way reports set `rest` to its absolute CLI path. Apply the archived loops patch to the baseline and pass its CLI as `--compiler` to the native and workerd commands. The focused loops comparison used 24 rounds. For the 128-pair comparison pass `--intermediate "$maps"`. For `maps`, apply the same patch except `src/lower.goose`, moving the collection capability check and helper reservation immediately before the reservation of `rt.fn_iter_step` as in the prototype. For the three-way workerd run add `--intermediate "$rest"`. For the broad run use the archived patch on the baseline and repeat with 64 native pairs, 160 workerd pairs and 18 focused runs. Its array-only intermediate uses the patch's lowering and internal consumer changes without the shared Map and Set helper. For the extended three-way run, add `--intermediate "$rest"` to the 256-pair native command. For single-route controls use `--mix flight` or `--mix html` with 64 pairs and nine trials on CPU 5.

The native harness discards 24 warmup pairs per instance. It reads collection counts outside the timed interval. Each harness checks responses against Node after normalizing loader times. For focused counts, run [measure](../../../tests/profile_allocations.py) on each program with `print(0);` prepended for the timing line. [Paired changes](../../../scripts/report_worker_tiers.py) use median trial ratios with 95% bootstrap intervals, 5,000 resamples and seed 42. The shared machine's load varied across runs.

## Correctness

Both the retained build and the loops prototype passed 363 differential checks with Node 24.19.0, including retained result identity, exhausted iterators, observable getters, mismatched brands, bound methods, collection mutation and abrupt completion. All 16 embedding, 16 loop GC and three Wasm effects tests passed.

On December 17, 2026 the retained build passed all 223 executions across 112 files in the [destructuring subset](iterators-rest-262.json). Zero failed and zero were unsupported. The runner used wtime-aot x64 baseline in both applicable modes at [pin 61dc4de40](https://github.com/tc39/test262/tree/61dc4de40b466df629a796773055b825e7a9e8fe).

```sh
python3 scripts/run_test262.py --paths language/destructuring,language/statements/let/dstr --both-modes --runner wtime-aot --jobs 3 --timeout 60 --json build/iterators-rest-262.json
```

On December 17, 2026 the loops prototype ran the following [Test262 subset](iterators-262.json) at [pin 61dc4de40](https://github.com/tc39/test262/tree/61dc4de40b466df629a796773055b825e7a9e8fe) under wtime-aot x64 baseline in both applicable modes. Across 1,280 files, 2,403 executions passed, zero failed and zero were unsupported.

```sh
python3 scripts/run_test262.py --paths language/destructuring,language/statements/let/dstr,language/expressions/assignment/dstr,built-ins/MapIteratorPrototype,built-ins/SetIteratorPrototype,built-ins/Map/prototype/entries,built-ins/Set/prototype/entries,language/statements/for-of --both-modes --runner wtime-aot --jobs 6 --timeout 60 --json build/iterators-262.json
```
