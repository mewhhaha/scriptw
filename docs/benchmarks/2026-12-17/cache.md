# Caching inherited methods and compact fields

**The shared cache saved 1.37% of CPU across a 320-response React Router session and beat preview 5 in all 12 trials.** The [implementation](https://github.com/mewhhaha/scriptw/commit/a23c0d36231f6ea119efec6ce61d7fd0731196e1) includes the WeakMap optimization. It uses the same four-byte field index at each named read site for both compact records and ordinary descriptors. The split React Router Worker grew by 210 Wasm bytes, from 5,152,687 to 5,152,897.

![React Router process CPU for the three builds](cache.svg)

## Full sessions

In the [three-way comparison](cache-session.json.xz), the shared cache used 1.24% less CPU than WeakMap alone [0.74, 1.48]. Against preview 5, the WeakMap-only change was too small to distinguish from noise. All 11,520 responses matched the reference.

| CPU window | Preview 5, ms | WeakMap only, ms | Shared, ms | WeakMap vs preview 5 | Shared vs preview 5 |
|---|---:|---:|---:|---:|---:|
| All 320 responses | 3,342.03 | 3,323.39 | 3,301.99 | −0.46% [−0.63, +0.27] | −1.37% [−1.78, −0.73] |
| First 10 responses | 424.36 | 426.78 | 420.93 | +1.40% [−1.54, +2.79] | +1.95% [−1.99, +4.92] |
| Warm Flight, 100 responses | 483.91 | 479.73 | 465.73 | −1.23% [−3.02, +0.41] | −2.92% [−3.62, −1.88] |
| Warm HTML, 100 responses | 1,254.20 | 1,241.30 | 1,233.28 | −0.73% [−0.99, +0.30] | −1.55% [−2.32, −0.93] |

The shared cache reduced full-session main-thread CPU by 1.57% [1.26, 1.94]. Neither the first ten responses nor full-session wall time (−0.88% [−3.64, +0.58]) showed a clear change. The chart uses median totals and the table compares paired trials.

Each of the 12 trials ran three local workerd processes. The harness rotated the starting order and interleaved Workers after every pair of requests. Each process served 160 Flight and HTML pairs. Full sessions include launch and background threads. Warm route totals discard 60 pairs. Changes are medians of paired ratios with 95% bootstrap intervals over 5,000 resamples. Medians of the raw times can give different ratios. The machine was busy, so compare builds within trials.

The [first WeakMap experiment](cache-weak.json.xz) cut CPU by 0.13% [0.02, 0.77] in 12 trials. The [first shared cache comparison](cache-comparison.json.xz) saved 1.25% [0.63, 1.84] and won all 12 trials against preview 5. Its intermediate build handled collections and compact fields but lacked the extra paths for functions and empty ordinary objects. The full cache's incremental change against that intermediate build was −0.61% [−1.00, +0.44]. Those specific additions have a clearer effect in isolation than across a session. Both earlier runs omitted per-thread clocks.

## Why the broader change helped

The [baseline profile](preview5.md) found the same 1,416 WeakMap method lookups in both routes. The [narrow experiment](cache-weak.patch) guards against shadowing and checks the original prototype. It removed all 1,416 fallbacks on both routes, but still left 12,357 generic fallbacks from the named read cache per HTML response.

The shared path checks the current prototype on eligible objects with zero own properties. Functions often have own properties such as `name`, so they need a shadow check first. A cached index can only read a matching key and current data descriptor. Accessors go through the generic getter with the original receiver. Changed prototypes, proxies, deleted properties and reordered fields are covered by the [differential fixture](../../../tests/run_tests.py).

| Average per response | Preview 5 | WeakMap only | Shared cache |
|---|---:|---:|---:|
| Flight cache fallbacks | 4,708 | 3,292 | 2,275 |
| HTML cache fallbacks | 13,773 | 12,357 | 7,776 |
| Flight generic reads | 18,646 | 17,230 | 16,213 |
| HTML generic reads | 44,172 | 42,756 | 38,175 |
| Flight allocations | 8,206 | 8,206 | 8,206 |
| HTML allocations | 25,751 | 25,751 | 25,751 |

The [preview 5](preview5-render.json.xz), [WeakMap](cache-weak-counts.json.xz) and [shared](cache-render.json.xz) counters ran on separate instrumented copies over 20 pairs. The uninstrumented module hashes matched the timed builds. Only the counters are used from the short WeakMap profile.

For compact records the runtime checks the initialized field count and key before loading a value. The first prototype still scanned 432 of the original 433 record reads per JSON API batch. Parsed strings had different addresses from the compiled field names. After an exact string comparison, the runtime can replace a matching heap key with the immutable compiled name. This keeps heap pointers out of the site cache and avoids repeat string comparisons. Record scans fell to 144 on the API and from 439 to 138 on nested results. Edge HTML still required 448 of its original 481 scans.

## Native x64

The [focused benchmark](../../../tests/bench_property_cache.py) checks stdout against Node. It alternates process order and measures child CPU including startup after two discarded rounds. [Individual timings](cache-native.json.xz) cover 16 rounds. Each focused case runs 200,000 iterations. Each handler runs 1,024 batches after 50 warmups. The table uses the same paired estimator as the Worker measurements.

| Workload | CPU change | 95% interval |
|---|---:|---:|
| WeakMap get and has | −21.9% | −23.7 to −19.6% |
| Map get and has | −28.6% | −30.2 to −24.5% |
| Alternating Map and WeakMap | −10.2% | −13.3 to −8.6% |
| Literal with fixed offsets | −1.2% | −4.1 to +0.6% |
| Reading Function.prototype.call | −40.0% | −43.0 to −38.5% |
| Inherited fields | −77.2% | −77.5 to −76.9% |
| Four-field parsed record | −65.4% | −66.3 to −63.3% |
| Six-field parsed object after expansion | +0.9% | −1.4 to +4.3% |
| Reordered record fields | −1.9% | −6.3 to +1.3% |
| JSON API | −3.5% | −10.7 to −0.3% |
| Router | −6.7% | −20.3 to +3.2% |
| Query | −2.2% | −6.3 to +0.6% |
| Middleware | −6.9% | −11.5 to −4.8% |
| Edge HTML | +0.9% | −4.6 to +5.0% |
| Nested results | −3.6% | −6.3 to −2.4% |

## Remaining costs

![Median shares of Wasm leaf samples across six native handlers and two React routes](cache-hotspots.svg)

The [same profiling method](preview5.md#reproduction) puts lookup at 22.9% of Flight and 18.7% of HTML Wasm samples with the new cache. Collection takes 17.6% and 16.0% respectively. These shares describe the new build. The paired session timings above measure the gain.

Expanded objects and frequently reordered keys are limits of this optimization. A low-effort follow-up would measure whether typed array method reads justify another prototype guard. The HTML counter still sees 1,208 typed array `set` fallbacks. Longer term, a two-slot cache could help alternating layouts, at the cost of more static memory and a second check. Test it against stable sites as well. Neither follow-up has a measured CPU benefit yet.

## Reproduction

Measured December 17, 2026 on a shared Ryzen 7 7800X3D, Linux x64, goosew v2026.6-2, wtime-aot v0.14.0, Node 26.15.0 and workerd 2026-12-16. Follow the [storefront setup](split.md#reproduction). Build three separate checkouts with the same pinned tools. Set `prev` to the preview 5 compiler, `weak` to preview 5 with [this patch](cache-weak.patch), and `cur` to the shared cache compiler. Each path ends in `build/bin/scriptw`. Run the following from the shared checkout.

```bash
./build.sh --check && ./build.sh --jobs 1
common=(--dd ../dd --workerd "$w/node_modules/.bin/workerd")
taskset -c 3 python3 -Bu tests/bench_worker_tiers.py "${common[@]}" --default-only --interleave \
  --previous "$prev" --intermediate "$weak" --compiler "$cur" --pairs 160 --trials 12 --json build/session.json
python3 -Bu tests/bench_property_cache.py --cpu 4 --previous "$prev" --current "$cur" --rounds 16 --json build/native.json
taskset -c 4 python3 -Bu tests/profile_handlers.py --all-handlers --node "$(command -v node)" --cli "$cur" --batches 4096 --out build/handlers.json
taskset -c 5 python3 -Bu tests/profile_render.py "${common[@]}" --compiler "$cur" --json build/render.json
```

Regenerate the chart from the [session samples](cache-session.json.xz) and inspect the [six native profiles](cache-handlers.json.xz) alongside the React profiles.

```bash
d=docs/benchmarks/2026-12-17
python3 scripts/report_worker_tiers.py "$d/cache-session.json.xz" --reference previous/default --at 10 320 \
  --label previous/default "Preview 5" --label intermediate/default "WeakMap only" \
  --label split/default "Shared cache" --svg "$d/cache.svg"
python3 scripts/report_hotspots.py --native "$d/cache-handlers.json.xz" --worker "$d/cache-render.json.xz" --svg "$d/cache-hotspots.svg"
```

All 356 differential and related checks, 16 embedding tests and three Wasm effect checks passed. On December 17, 2026 the following [pinned Test262 subset](https://github.com/tc39/test262/tree/61dc4de40b466df629a796773055b825e7a9e8fe) ran under wtime-aot x64 baseline in both applicable modes. Across 322 files, 635 executions passed, 0 failed and 0 were unsupported.

```bash
mkdir -p build/opt/prop-cache
paths=built-ins/WeakMap,built-ins/Map/prototype/get,built-ins/Function/prototype/call,built-ins/JSON/parse,built-ins/Reflect/get,language/expressions/property-accessors,built-ins/Object/setPrototypeOf
taskset -c 4,5,6,7 python3 -Bu scripts/run_test262.py --paths "$paths" --both-modes --runner wtime-aot --jobs 4 --timeout 60 --json build/opt/prop-cache/262.json
```
