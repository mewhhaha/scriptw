# Preview 5 performance baseline

[Preview 5](https://github.com/mewhhaha/scriptw/releases/tag/v0.2.0-preview.5) used **13.1% less process CPU** than preview 4 over a 320-response React Router session. Property lookup, garbage collection and generic calls each took at least 3% of the Wasm samples in all eight workloads. The [follow-up experiment](cache.md) measured guarded WeakMap reads and a shared cache for inherited methods and compact records.

![Six native handlers and two React routes with shares for six groups of Wasm helpers](preview5.svg)

Each cell is the median of three process-level shares. Within each process we sum exclusive leaf samples for the group and divide by all samples attributed to Wasm. This gives each process an equal vote despite different sampling periods. The groups are disjoint and omit unrelated functions. The [reporter](../../../scripts/report_hotspots.py) lists the exact groups, ranks individual helpers by coverage and uses unrounded values to count workloads above the threshold. These percentages describe where to look. They cannot predict end-to-end speedups on their own.

## Where the time goes

* **Inherited methods.** Of 10,119 calls to the property cache per Flight response, 4,708 reached the generic getter. For HTML the counts were 32,403 and 13,773. The [receiver probe](../../../tests/profile_render_counts.py) records the object kind and key at that branch. The current [cache](../../../src/rt_obj.goose) handles plain objects, strings and some arrays. Other object kinds fall through before the slot check.
* **Record fields.** In the JSON API, edge HTML and nested-result fixtures, the cache took the record lookup path 433, 481 and 439 times per batch. This path scans field names. In the nested handler only **one** of 722 cached reads reached the generic getter. A prototype cache has little reach there. Track record lookups separately.
* **Generic calls.** Dispatch alone took 13.5% of query samples. String slice (408), URI component decoding (352) and string search (240) accounted for 1,000 of 1,561 calls per batch. The three counts identify a useful control for guarded builtin calls. They do not measure each call's cost.
* **JSON.** JSON helpers took 19.3% on the API, 23.9% on edge HTML and 26.5% on nested results. The parser alone took 9.0% on edge HTML. The plain serializer took 12.1% on nested results. The two React routes were below 3% for the whole group.
* **Heap pressure.** Flight requested 890 KB in 8,206 allocations per response. HTML requested 2.74 MB in 25,751. Array creation and property growth together requested 271 KB and 825 KB respectively. Track those bytes alongside the [GC phase measurements](render-gc.md) and full sessions. Collection timing can move between requests.

### Same key, different receiver

Average number of calls from the cache into the generic getter per response, across 20 pairs. These counts include attempts to read a method even when no call follows.

| Receiver and key | Flight | HTML |
|---|---:|---:|
| WeakMap get | 866 | 866 |
| WeakMap set | 438 | 438 |
| WeakMap has | 112 | 112 |
| Map get | 68 | 627 |
| Function call | 446 | 1,894 |
| Typed array set | 38 | 1,208 |
| Typed array buffer | 43 | 711 |

**Short term.** A small runtime experiment could reuse a checked prototype slot for WeakMap reads. At most 1,416 fallbacks per response qualify, 30.1% on Flight and 10.3% on HTML. Check shadowing, prototype identity and the live descriptor. Accessors, deletions and unusual receivers must preserve normal lookup. Added guards cost CPU and Wasm bytes, so measure both routes and reject the change if the complete session regresses.

**Longer term.** A shared cache for stable record layouts and inherited property locations would reach more sites. This needs compiler and runtime work to handle mutation, GC and code size. If it removed one fifth of lookup work at no other cost, the measured shares imply roughly 1.4–5.5% less Wasm execution work across the eight cases. That is a sensitivity estimate. No such gain has been measured. Check the narrow experiment first.

## Local workerd measurements

The [published source](https://github.com/mewhhaha/scriptw/tree/v0.2.0-preview.5) rebuilt byte-for-byte identically to the release compiler. The split Wasm files in the sampling run matched the timed build by hash. They totaled 5,152,687 bytes, down 3.34% from 5,330,809 in this harness.

| CPU window | Preview 4, ms | Preview 5, ms | Paired change, 95% interval |
|---|---:|---:|---:|
| First 10 mixed responses | 461.30 | 300.82 | −35.0% [−36.2, −33.5] |
| All 320 mixed | 2,464.74 | 2,164.02 | −13.1% [−13.8, −12.3] |
| Warm HTML, 100 in mixed | 839.71 | 773.29 | −8.3% [−9.3, −6.8] |
| Warm Flight, 100 in mixed | 274.00 | 294.02 | +6.1% [+5.1, +7.3] |
| All 320 Flight only | 1,182.38 | 1,072.08 | −9.0% [−10.1, −8.4] |
| Warm Flight, 200 in isolation | 507.79 | 505.18 | −0.5% [−0.9, +0.1] |

The warm Flight increase in the [mixed run](preview5-mixed.json.xz) coincided with more CPU outside the main thread (20.44 to 43.11 ms). Main-thread CPU fell from 253.94 to 250.87 ms. These are separate medians. Background CPU can overlap route boundaries. The [Flight-only control](preview5-flight.json.xz) could not resolve a warm process CPU difference. An [independent mixed run](preview5-repeat.json.xz) without thread clocks measured −13.3% over the full session and +5.8% on warm Flight.

Each comparison used 12 paired trials on CPU 3, interleaving two live Workers after every pair and rotating starting order. The first response includes launch. Warm windows discard 60 pairs. Columns show median process totals and the median paired ratio change with a 5,000-resample bootstrap interval. Each HTTP response was checked against the Node reference. These are loopback results on a shared machine.

## Reproduction

Read the archived reports with Python alone from the repository root.

```bash
d=docs/benchmarks/2026-12-17
python3 scripts/report_hotspots.py --native "$d/preview5-native5.json.xz" --worker "$d/preview5-render.json.xz" --svg "$d/preview5.svg"
python3 scripts/report_render.py "$d/preview5-render.json.xz" --top 10
python3 scripts/report_worker_tiers.py "$d/preview5-mixed.json.xz" --reference previous/default --at 10 320
python3 scripts/report_worker_tiers.py "$d/preview5-mixed.json.xz" --reference previous/default --skip-pairs 60 --route flight --at 100
python3 scripts/report_worker_tiers.py "$d/preview5-flight.json.xz" --reference previous/default --skip-pairs 60 --at 200
```

Measured December 17, 2026 on Linux x64, Ryzen 7 7800X3D, Node 26.15.0, workerd 2026-12-16, goosew v2026.6-2 and wtime-aot v0.14.0. Use the [storefront setup](split.md#reproduction), WABT, a C compiler and permission to sample user cycles with Linux perf. Build each tag in a separate directory with the pinned tools. Set `prev` and `cur` to the respective `build/bin/scriptw` paths. Run the measurement scripts from main.

```bash
for version in 4 5; do
  cli=$prev
  if [ "$version" = 5 ]; then cli=$cur; fi
  taskset -c 4 python3 -Bu tests/profile_handlers.py --all-handlers --node "$(command -v node)" --cli "$cli" --batches 4096 --out "build/native$version.json"
done
common=(--dd ../dd --workerd "$w/node_modules/.bin/workerd" --compiler "$cur")
taskset -c 5 python3 -Bu tests/profile_render.py "${common[@]}" --json build/render.json
timing=("${common[@]}" --previous "$prev" --default-only --interleave --pairs 160 --trials 12)
for mix in mixed flight; do
  taskset -c 3 python3 -Bu tests/bench_worker_tiers.py "${timing[@]}" --mix "$mix" --json "build/$mix.json"
done
taskset -c 3 python3 -Bu tests/bench_worker_tiers.py "${timing[@]}" --no-threads --json build/repeat.json
python3 scripts/report_hotspots.py --native build/native5.json --worker build/render.json
```

The [preview 4](preview5-native4.json.xz) and [preview 5](preview5-native5.json.xz) native profiles used identical sources and matched Node output for all six handlers. Each process includes startup, 50 warmup batches, 4,096 measured batches and output. Native samples use three periods of 200,003, 294,001 and 407,603 user cycles. Direct counts come from separate portable Wasm runs. Subtracting the eight-batch run from the 1,008-batch run removes startup and warmup. The [Worker profile](preview5-render.json.xz) uses the [warm sampling procedure](render.md#reproduction-and-limits) with separate counters. Hosts and sampling methods differ, so use the shares to rank candidates within workloads.

**Counter correction.** An optional GC helper shifted the allocator index on all six handlers. The old fixed offset counted argument reservations. The peer benchmark now uses compiler symbols and 64-bit totals. With identical timer output, allocation count, requested bytes and collections matched independent call-site probes on all six fixtures. Earlier fixed-offset heap counts on affected modules are unreliable.

**Long-run limit.** At 64,000 JSON API batches, both previews failed with `ResourceLimit: memory allocation failed` on native x64 in baseline and optimized modes. The preview 5 Wasm passed on Node WASI with 2.5 MiB of linear memory. Separate counters measured 2,388,763,589 cumulative requested bytes. The native cause remains unresolved. Use the checked 4,096-batch run for comparisons.
