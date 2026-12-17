# Typed array `set` and two-slot property caches

**The [shared guard](https://github.com/mewhhaha/scriptw/commit/2f8fe9048e528f69eb962f36a318cc4875a1bc2b) cut native CPU by 54.6% in a four-byte copy loop.** It added 80 bytes to the split Worker. Across 40 paired React Router sessions the median CPU change was −0.25% [−0.90, +0.14]. This leaves the end-to-end benefit uncertain.

We kept one cache slot per named read. Two slots helped when a site alternated between layouts, but slowed stable parsed records and saved few searches on real routes.

![Native CPU relative to paired controls for four cache variants](set.svg)

## What changed

The [baseline](cache.md) took the generic path to find `set` 1,208 times per HTML response and 38 times per Flight response. That accounted for 3.2% and 0.23% of generic reads respectively. Even eliminating every one leaves most of the lookup work in place.

The shared guard reuses the checks for `byteLength` on a `Uint8Array`. It verifies the receiver has no own descriptors and checks both prototype links and the intermediate prototype's property count. The existing cache reads the current data descriptor on the shared typed array prototype. Accessors fall back with the original receiver. The copy implementation is unchanged.

| Mean per response | Baseline | Shared guard | Two slots alone |
|---|---:|---:|---:|
| HTML generic reads | 38,175 | 36,967 | 38,175 |
| HTML own-property searches | 67,959 | 64,335 | 67,938 |
| Flight generic reads | 16,213 | 16,175 | 16,213 |
| Flight own-property searches | 29,849 | 29,736 | 29,845 |

Separate instrumented runs covered 20 Flight and HTML pairs. Both guard designs removed every typed array `set` fallback. Allocation counts were unchanged. The uninstrumented Wasm hashes match the timed builds. See the [baseline](cache-render.json.xz), [shared](set-shared-profile.json.xz), [two-slot](set-dual-profile.json.xz), [combined](set-both-profile.json.xz) and [dedicated](set-direct-profile.json.xz) profiles.

## Native x64

Each column has its own paired baseline. Negative changes mean less CPU. The [report tool](../../../scripts/report_native.py) prints all 19 workloads and their 95% intervals.

| Workload | [Shared guard](set-shared-native.json.xz) | [Two slots](set-dual-native.json.xz) | [Both](set-both-native.json.xz) | [Dedicated helper](set-direct-native.json.xz) |
|---|---:|---:|---:|---:|
| Read `Uint8Array.prototype.set` | −75.1% | −1.8% | −76.2% | −77.3% |
| Copy four bytes and read back | −54.6% | +5.0% | −54.9% | −54.8% |
| Alternate Map and Uint8Array | −15.5% | +1.2% | −50.0% | −52.2% |
| Own `set` shadows prototype | +0.6% | +8.3% | +3.6% | +6.1% |
| Alternate record field order | −0.03% | −40.7% | −38.9% | −3.5% |
| Stable parsed record | +1.0% | +4.0% | +5.4% | −0.1% |
| Worker Wasm bytes added | 80 | 128 | 208 | 243 |

The shared guard reduced median child CPU from 15.37 to 6.88 ms for 200,000 copies with varying offsets. The paired change was −54.56% [−56.42, −47.98]. A dedicated helper with its own descriptor offset avoided competition for the same slot on mixed receivers. It cost more code and slowed own-property reads by 6.1% [4.1, 11.3]. None of the six native handler intervals for the shared guard excluded zero.

The two-slot experiment packed two checked 16-bit indices into the existing four bytes per site. In a separate [1,000-iteration probe](set-probes.json.xz), record scans fell from 1,999 to 3 across 2,000 alternating reads. CPU fell 40.75% [37.72, 44.23] in the timed loop. Stable parsed records used 3.99% more CPU [2.95, 5.72]. No native edge handler avoided any record scans. For example, JSON API batches still needed 144 and edge HTML needed 448.

A longer-term option is to collect field indices by read site and emit a second probe only where two indices repeatedly replace each other. That requires matching profiles to generated code and can mispredict when layouts change. With only 22 fewer searches out of 67,959 per HTML response from blanket two-slot caching, the likely return on this Worker is small.

## React Router on local workerd

Each trial interleaved three processes, rotated their starting order and served 160 Flight and HTML pairs per process. All 38,400 responses matched the reference. Full sessions include launch and background CPU. We compare process CPU within trials because host load varied across runs.

| Run | Trials | Shared vs baseline | Other vs baseline | Other vs shared |
|---|---:|---:|---:|---:|
| [Two slots](set-isolated.json.xz) | 12 | −0.07% [−1.06, +0.55] | −0.26% [−1.07, +0.81] | +0.31% [−0.94, +1.08] |
| [Both](set-combined.json.xz) | 12 | −1.22% [−2.21, −0.17] | −1.00% [−2.23, +0.75] | +0.18% [−0.32, +0.89] |
| [Dedicated helper](set-compare.json.xz) | 16 | +0.01% [−0.71, +1.19] | +0.70% [−0.34, +1.42] | −0.08% [−0.60, +1.00] |

The shared guard used less CPU in 24 of 40 trials. Pooling matched pairs across all three runs gives −0.25% for full sessions, +0.30% [−1.07, +2.41] for the first 10 responses, +0.05% [−1.24, +0.32] for warm Flight and −0.43% [−1.20, +0.25] for warm HTML. Warm totals exclude the first 60 pairs. Estimates use the median of paired ratios and 95% bootstrap intervals over 5,000 resamples. These are exploratory comparisons on a shared machine.

The [allocation and GC profile](heap.md) uses these same trials to compare warm request positions with and without a collection in a separate probe.

## Reproduction

Measured December 17, 2026 on a Ryzen 7 7800X3D, Linux x64, goosew v2026.6-2, wtime-aot v0.14.0, Node 26.15.0 and workerd 2026-12-16. Follow the [storefront setup](split.md#reproduction). Build each revision separately with `./build.sh --check && ./build.sh --jobs 1`. Set `base` to the [baseline](https://github.com/mewhhaha/scriptw/commit/ae3878a4bfac3b94848e29b81dc4041489ea3145) compiler and `shared` to the retained build above. Set `dual`, `both` and `direct` to compilers built by applying the [two-slot](set-dual.patch.xz), [combined](set-both.patch.xz) and [dedicated](set-direct.patch.xz) patches separately on the baseline with `xz -dc FILE | git apply -`. Each variable points to the respective absolute `build/bin/scriptw` path.

The [native harness](../../../tests/bench_property_cache.py) checks stdout against Node and alternates build order. Child CPU includes startup. It discards two rounds and retains 14. Handler processes run 50 warmup batches and 1,024 measured batches.

```bash
common=(--dd build/rsc/dd --workerd build/opt/worker/node_modules/.bin/workerd)
for name in shared dual both direct; do
  python3 -Bu tests/bench_property_cache.py --cpu 4 --previous "$base" --current "${!name}" --rounds 14 --json "build/$name-native.json"
  taskset -c 5 python3 -Bu tests/profile_render.py "${common[@]}" --compiler "${!name}" --intervals 137 --requests 10 --warmups 3 --json "build/$name-profile.json"
done
session() {
  taskset -c 3 python3 -Bu tests/bench_worker_tiers.py "${common[@]}" --default-only --interleave --previous "$base" --pairs 160 --intermediate "$1" --compiler "$2" --trials "$3" --json "build/$4.json"
}
session "$dual" "$shared" 12 isolated
session "$shared" "$both" 12 combined
session "$shared" "$direct" 16 compare
```

Regenerate the chart from the archived samples. Omit the case filters to see all workloads.

```bash
d=docs/benchmarks/2026-12-17
python3 scripts/report_native.py \
  --series "Shared set" "$d/set-shared-native.json.xz" --series "Two slots" "$d/set-dual-native.json.xz" \
  --series "Both" "$d/set-both-native.json.xz" --series "Dedicated set" "$d/set-direct-native.json.xz" \
  --case typed-set-copy --case mixed-set --case reordered --case parsed-record --svg "$d/set.svg"
```

## Verification

The retained compiler passed 357 differential and related checks with Node 24.19.0, 16 embedding tests and three Wasm effect checks. Node 26.15.0 threw in the unrelated `sloppy_caller_and_arguments_lifetime` reference fixture during the dedicated helper experiment. Both builds passed the complete differential suite with Node 24.19.0.

On December 17, 2026 the following [pinned Test262 subset](https://github.com/tc39/test262/tree/61dc4de40b466df629a796773055b825e7a9e8fe) ran under wtime-aot x64 baseline in both applicable modes. Each guard design passed 444 executions across 222 files with 0 failed and 0 unsupported.

```bash
mkdir -p build/opt/cache2
paths=built-ins/TypedArray/prototype/set,built-ins/TypedArray/prototype/byteLength,built-ins/TypedArray/prototype/byteOffset,built-ins/Map/prototype/set,built-ins/WeakMap/prototype/set,built-ins/Reflect/get,built-ins/Object/setPrototypeOf,language/expressions/property-accessors
taskset -c 5,6,7 python3 -Bu scripts/run_test262.py --paths "$paths" --both-modes --runner wtime-aot --jobs 3 --timeout 60 --json build/opt/cache2/262.json
```
