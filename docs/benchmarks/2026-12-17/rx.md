# Reusing compiled RegExp programs

**The [64-entry hash cache](https://github.com/mewhhaha/scriptw/commit/a9c631c3689def2a83959ad8b15d98beaa43df21) cut full-session React Worker CPU by 2.59%.** It avoided 94.66% of RegExp compilations, saved 34.76 MB of allocation requests and reduced collections from 73 to 69. The split Worker grew by 120 Wasm bytes.

## Worker sessions

![Median CPU through 10, 80 and 320 responses in the three-way comparison](rx-worker.svg)

All comparisons used the same [uncached compiler](https://github.com/mewhhaha/scriptw/commit/4f616def2beeab5a5d26a4e3ca4474b01a6bc8b9) as the control. Each trial alternated 160 Flight and HTML pairs per process and rotated the starting order. The harness interleaved processes after every pair. All 35,840 responses in the three completed runs matched the Node reference.

| Full-session process CPU | Baseline median | Candidate median | Paired change and 95% interval |
|---|---:|---:|---:|
| [16-entry LRU](rx-lru.json.xz), 16 trials | 1,956 ms | 1,905 ms | −2.92% [−3.46, −2.41] |
| [Three-way](rx-compare.json.xz), LRU, 16 trials | 2,856 ms | 2,768 ms | −2.37% [−3.07, −1.29] |
| Three-way, hash, same trials | 2,856 ms | 2,770 ms | −2.45% [−3.19, −2.17] |
| [Hash repeat](rx-verify.json.xz), 16 trials | 3,133 ms | 3,041 ms | −2.64% [−2.93, −2.55] |

Both caches won every three-way trial against baseline. Hash versus LRU was −0.31% [−1.16, +0.24]. We chose hashing for its single candidate check, fewer compilations and lower cost on changing patterns. The LRU scans up to 16 entries and moves the match to the front. It needs 192 bytes of static storage versus 768 for hashing.

The hash cache used less full-session CPU in all 32 paired comparisons. The 95% interval for the paired change was −2.87% to −2.47%. Full sessions include launch and background compilation. The first 10 responses changed by −1.74% [−2.47, −0.31]. After discarding 60 warmup pairs, Flight changed by −9.67% [−10.73, −9.18] and HTML by −0.84% [−1.20, −0.07].

The separate heap traces show why the route mix matters. Of the last 100 pairs, Flight triggered 13 collections at baseline and four with hashing. HTML triggered 33 and 39 respectively. Work moved between routes. Flight's improvement on this alternating workload may differ on Flight-only traffic. The timed Workers carried no probes.

## Allocation and collection

| One 320-response session including initialization | [Baseline](heap-trace.json.xz) | [LRU](rx-lru-profile.json.xz) | [Hash](rx-hash-profile.json.xz) |
|---|---:|---:|---:|
| RegExp compilations | 38,594 | 3,671 | 2,059 |
| Direct compiler allocation requests, bytes | 34,455,128 | 3,291,040 | 1,887,744 |
| All allocation calls | 5,368,356 | 5,227,084 | 5,221,176 |
| All requested bytes | 574,058,537 | 540,829,387 | 539,302,860 |
| Full / minor collections | 10 / 63 | 9 / 60 | 9 / 60 |
| Blocks indexed | 6,303,700 | 6,028,650 | 6,001,236 |
| Blocks marked | 698,213 | 572,446 | 549,501 |
| Peak linear memory, bytes | 16,187,392 | 15,663,104 | 15,728,640 |
| Split Wasm bytes | 5,152,977 | 5,153,139 | 5,153,097 |

The [earlier simulation](heap.md) predicted 34,754 hits for the LRU. The prototype avoided 34,923 compilations. Collections clear the cache, and their timing changes as allocations fall. All three builds recorded 38,594 RegExp property storage allocations for `lastIndex`. The table uses actual `rx_compile` calls. Any simulated LRU counters in the cached profiles cover only calls that reached the compiler.

## Native x64

![Paired native CPU for repeated and changing patterns](rx.svg)

The [native harness](../../../tests/bench_regex_cache.py) checks stdout against Node. Each invocation runs 50,000 iterations. Paired timings include process startup, alternate process order and discard two warmup rounds. [LRU](rx-lru-native.json.xz) and [hash](rx-hash-native.json.xz) each ran 14 pairs. The [hash repeat](rx-hash-repeat.json.xz) ran 28 more pairs.

| Native workload | 16-entry LRU | 64-entry hash, pooled 42 pairs |
|---|---:|---:|
| Repeated literal and match | −32.54% | −31.47% [−32.59, −30.54] |
| Constructor and flag read | −46.04% | −44.35% [−45.78, −42.73] |
| Eight dynamic patterns | −15.31% | −20.12% [−22.23, −16.05] |
| 16 dynamic patterns | −23.50% | −12.78% [−16.85, −10.07] |
| 17 dynamic patterns | +4.87% | −16.98% [−20.22, −12.96] |
| Unique pattern every time | +16.41% | +2.39% [−5.08, +6.61] |
| Reuse one existing object | −6.79% | +1.65% [−1.48, +5.16] |

The initial hash run cost 6.43% more CPU on unique patterns [2.22, 10.63] and 4.34% more on the reuse control [0.91, 12.66]. The repeat measured −4.86% [−8.75, +5.20] and −0.38% [−5.93, +4.67]. A small regression on these workloads remains possible. Each unique source still incurs hashing.

## Correctness and tradeoffs

The runtime converts the source and validates flags on every construction. It uses the existing string hash and the flag mask to select a slot. Hits require exact string equality and the same flags. A collision replaces the entry only after successful compilation. GC clears all weak entries before recycling memory.

The [RegExp implementation](../../../src/rt_regex.goose) previously stored the latest input and its decoded view on the compiled program. Those pointers now live on each instance, adding eight bytes per RegExp. Instances retain independent `lastIndex` and input caches. The [fixture](../../../tests/run_tests.py) checks interleaved captures, recompilation, Unicode, coercion, errors and eviction under allocation pressure.

For now the bounded table captures most repeated compilation. Longer term, preparing constant literal programs at build time could avoid hashing and cold misses. That would add Wasm data and require preserving error timing. The remaining 1.89 MB of direct compiler requests is only 0.35% of this session's total, so the [collector's sweep work](heap.md#two-experiments-worth-pursuing) merits investigation first.

The [region sweep follow-up](regions.md) cut header reads by 53.66% and improved several native workloads. Full-session React Worker CPU was effectively unchanged.

## Reproduction

Measured December 17, 2026 on a shared Ryzen 7 7800X3D, Linux x64, goosew v2026.6-2, wtime-aot v0.14.0, Node 26.15.0 and workerd 2026-12-16. Follow the [storefront setup](split.md#reproduction). Build three separate checkouts with `./build.sh --check && ./build.sh --jobs 1`. Set `prev`, `lru` and `hashed` to absolute `build/bin/scriptw` paths for the baseline, the [LRU patch](rx-lru.patch.xz) applied to the baseline with `xz -dc FILE | git apply -`, and the retained build.

```bash
common=(--dd build/rsc/dd --workerd build/opt/worker/node_modules/.bin/workerd)
for name in lru hashed; do
  taskset -c 6 python3 -Bu tests/profile_render_gc.py "${common[@]}" --compiler "${!name}" --lifetimes --json "build/$name-profile.json"
  python3 -Bu tests/bench_regex_cache.py --previous "$prev" --current "${!name}" --cpu 4 --rounds 14 --json "build/$name-native.json"
done
python3 -Bu tests/bench_regex_cache.py --previous "$prev" --current "$hashed" --cpu 4 --rounds 28 --json build/hash-repeat.json
timing=("${common[@]}" --default-only --interleave --previous "$prev" --pairs 160 --trials 16)
taskset -c 3 python3 -Bu tests/bench_worker_tiers.py "${timing[@]}" --compiler "$lru" --json build/lru.json
taskset -c 3 python3 -Bu tests/bench_worker_tiers.py "${timing[@]}" --intermediate "$lru" --compiler "$hashed" --json build/compare.json
taskset -c 5 python3 -Bu tests/bench_worker_tiers.py "${timing[@]}" --compiler "$hashed" --json build/verify.json
d=docs/benchmarks/2026-12-17
python3 scripts/report_native.py --series "16-entry LRU" "$d/rx-lru-native.json.xz" --series "64-entry hash" "$d/rx-hash-native.json.xz" --series "Hash repeat" "$d/rx-hash-repeat.json.xz" --svg "$d/rx.svg"
python3 scripts/report_worker_tiers.py "$d/rx-compare.json.xz" --reference previous/default --label previous/default Baseline --label intermediate/default "16-entry LRU" --label split/default "64-entry hash" --at 10 80 320 --svg "$d/rx-worker.svg"
```

All percentage changes use medians of paired ratios with 95% bootstrap intervals over 5,000 resamples, seed 42. The host was busy and raw CPU times varied. Compare within each pair. The three-way run included concurrent checks. A duplicate repeat started on the same core during trial 12 and was interrupted. Only the complete repeat on core 5 is included. The final compiler produced byte-identical Wasm on all seven native cases and all Worker chunks.

The retained design passed 358 differential and related checks with Node 24.19.0, 16 embedding tests and three Wasm effect checks. On December 17, 2026 this [pinned Test262 subset](https://github.com/tc39/test262/tree/61dc4de40b466df629a796773055b825e7a9e8fe) ran under wtime-aot x64 baseline in both applicable modes. Across 271 files, 540 executions passed, 0 failed and 0 were unsupported.

```bash
mkdir -p build/opt/rx-cache
paths=built-ins/RegExp/prototype/exec,built-ins/RegExp/prototype/test,built-ins/RegExp/match-indices,built-ins/RegExp/named-groups,built-ins/RegExp/prototype/Symbol.replace,annexB/built-ins/RegExp/prototype/compile
taskset -c 8,9,10,13 python3 -Bu scripts/run_test262.py --paths "$paths" --both-modes --runner wtime-aot --jobs 4 --timeout 60 --json build/opt/rx-cache/subset.json
```
