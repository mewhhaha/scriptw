# Array fast paths and private request records

Compared with v0.2.0-preview.2, router used **8.6% less CPU** per 64-request batch and middleware used **8.8% less**. Both avoided 128 generic calls and about 66 allocations per batch. A [follow-up profile](request-batches.md) measures the effect of eliminating the private request array.

## Where the time went

We sampled native code on CPU 3 of a shared Linux x64 Ryzen 7 7800X3D on December 17, 2026. Each handler ran 240,000 timed batches per process with sampling periods of 1,000,003, 1,470,019 and 2,038,043 user cycles. The table shows exclusive shares of pooled samples for selected functions. Router had 73,326 samples before and 70,142 after. Middleware had 50,720 and 44,803.

| Function | Router before → after | Middleware before → after |
| --- | ---: | ---: |
| Generic call dispatcher | 8.01% → 4.14% | 9.47% → 5.97% |
| Guarded push lookup | 0% → 1.01% | 0% → 1.60% |
| Guarded push call | 0% → 2.21% | 0% → 3.55% |
| Cached property read | 3.98% → 2.78% | 5.76% → 3.26% |
| Iterator step | 1.01% → 0.63% | 1.51% → 0.62% |
| Allocator | 4.53% → 4.13% | 4.97% → 3.55% |
| Collector | 9.14% → 7.43% | 11.27% → 8.50% |

- **Single-element push.** The compiler looks up the method before evaluating the argument. It checks the callee and the receiver again at the point of append. A replaced method, inherited setter or unusual length can require ordinary dispatch. Instrumented Wasm showed 128 guarded pushes in each batch. Generic calls fell from 289 to 161 for router and from 250 to 122 for middleware. Some of the dispatcher's former work moved into the two push helpers.
- **Array iteration.** One check identifies the ordinary iterator and its saved `next` method. All 65 steps still observe changes to the cursor, length and elements, including holes and property descriptors.
- **Private batches.** The optimizer follows a local array from a single push site through the consuming loop to a callback that only reads known fields. After a successful guarded call, the same site can reuse the previous request and header records in a fresh array. The collector clears this opportunity. Reentry, observable identities and replaced operations can also prevent reuse.
- **Direct callbacks.** When a callback simply returns a known own field, possibly one level deep, the compiler can keep the initializer values in Wasm locals. If the callee changes, it builds fresh objects from those values and calls the replacement. Initializers still run once in order. This optimization left all six warm handler Wasm binaries byte-identical to the batch build.

## CPU time per batch

We alternated native executables on CPU 6 for 41 pairs after discarding two. Each sample divides process CPU time by 2,050 batches, including startup, 50 warmup batches and output. Both versions matched Node on every complete response for eight input orders, the checksum and the final response.

| Handler | Preview 2 µs | Current µs | Paired 95% ratio interval |
| --- | ---: | ---: | ---: |
| JSON API | 37.01 | 34.54 | 0.921–0.944 |
| Router | 18.62 | 17.03 | 0.903–0.926 |
| Query | 65.65 | 63.42 | 0.951–0.975 |
| Middleware | 12.17 | 11.09 | 0.910–0.914 |
| HTML | 75.26 | 73.48 | 0.974–0.979 |
| Nested result | 59.63 | 56.11 | 0.861–1.032 |

The focused probes below rotated three native builds on CPU 6, discarding two rounds and checking every result against Node. These are medians of 25 process CPU times in milliseconds. The [archive](arrays.json.xz) includes the probe sources and samples. In a separate allocation trace the direct callback went from one 64-byte literal allocation per call to zero.

| Probe | Preview 2 | Array and batch changes | With direct callbacks |
| --- | ---: | ---: | ---: |
| Build 13,000 arrays of 256 elements | 39.35 | 28.55 | 28.22 |
| Read 256 elements with `for…of` 24,000 times | 34.21 | 31.59 | 31.48 |
| Read a nested field through 800,000 callbacks | 19.25 | 19.30 | 6.91 |

## Allocations

We subtracted eight batches from 1,008 in instrumented portable Wasm on Node. Calls and requested bytes are rounded per batch. Collections cover the 1,000-batch difference.

| Handler | Calls before → after | Requested bytes before → after | Collections before → after |
| --- | ---: | ---: | ---: |
| JSON API | 485 → 419 | 47,853 → 38,340 | 24 → 19 |
| Router | 322 → 256 | 29,407 → 19,818 | 16 → 11 |
| Query | 837 → 772 | 50,507 → 41,034 | 28 → 23 |
| Middleware | 216 → 150 | 25,181 → 14,545 | 13 → 8 |
| HTML | 1,868 → 1,868 | 112,312 → 112,312 | 59 → 59 |
| Nested result | 679 → 679 | 72,658 → 72,658 | 37 → 37 |

## Wall time against V8 and Porffor

The four engines rotated on CPU 6 for 13 rounds after two discarded rounds. Each process warmed up for 50 batches, timed 5,000 more and had to match the checksum and full final response. The table shows median µs per warm batch. We used Node 26.15.0, Porffor Alpha 28 and both Scriptw builds.

Each ratio divides the current median by the comparator. Both CPU and wall intervals use 3,000 paired bootstrap resamples and the central 95% interval. A lead needs an upper bound below 0.98. A loss needs a lower bound above 1.02.

| Handler | Preview 2 | Current | Node | Porffor | vs preview 2 | vs Node | vs Porffor |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| JSON API | 35.8 | 33.4 | 46.0 | 45.6 | 0.928–0.939 | 0.711–0.736 | 0.723–0.737 |
| Router | 18.2 | 16.4 | 13.2 | 22.4 | 0.891–0.922 | 1.038–1.273 | 0.719–0.741 |
| Query | 64.2 | 62.4 | 81.6 | 76.2 | 0.960–0.984 | 0.757–0.776 | 0.810–0.831 |
| Middleware | 12.0 | 10.8 | 8.4 | 18.4 | 0.900–0.915 | 1.227–1.317 | 0.587–0.593 |
| HTML | 75.2 | 75.0 | 250.8 | 239.4 | 0.966–1.108 | 0.285–0.333 | 0.298–0.347 |
| Nested result | 51.2 | 51.0 | 52.2 | 82.8 | 0.938–1.027 | 0.856–1.027 | 0.570–0.633 |

Scriptw led Porffor on all six handlers. Against Node it led on JSON API, query and HTML, trailed on router and middleware, and had no clear lead on the nested result. A separate run on CPU 3 had much wider intervals as machine load changed. It also put Node ahead on router and middleware. The [full comparison goal](https://github.com/mewhhaha/scriptw/issues/73) remains open.

To match Node's medians here, Scriptw would need to remove another 3.2 µs from router and 2.4 µs from middleware per batch. The remaining push helpers account for about 3% and 5% of sampled cycles respectively. Optimizing them alone is unlikely to close either gap.

## React Server Components

We ran the [production React Router storefront and DD setup](../../../CONTRIBUTING.md#react-server-components-2026-12-16) on CPU 6. Both WASI hosts passed the route checks. All three trials matched 176 normalized responses per host. Each trial discarded 24 warmup pairs and measured 64 pairs. Times include rendering and materializing responses in memory.

| Route | Scriptw median / p95 ms | Node median / p95 ms |
| --- | ---: | ---: |
| Flight | 1.487 / 3.218 | 0.478 / 1.404 |
| HTML | 5.875 / 8.515 | 1.824 / 5.590 |

Across three builds, the median was 154.052 ms for 5,800,505 Wasm bytes and 964.450 ms for an 11,666,072-byte native library including Wasm compilation. We did not run a paired React comparison against preview 2.

## Reproduction

The [raw results](arrays.json.xz) include the initial runs under varying host load. Build each revision with `./build.sh`. Use 1238f96f6 for `BEFORE`, 76541d8d1 for `BATCH` and 40cd2ec68 for the final compiler. Early measurements captured the preceding Git revision while changes were uncommitted. The batch compiler SHA-256 starts with `6510b446d934` and the final compiler with `9385ee005842`. Set `NODE` and `PORF` to the engine executables and put Node 26.15.0 on PATH.

```sh
taskset -c 6 python3 -Bu tests/bench_handler_controls.py --cli "$BATCH" --node "$NODE" --native-cpu --baseline-cli "$BEFORE" --rounds 41 --batches 2000 --out build/cpu.json
taskset -c 6 python3 -Bu tests/bench_peers.py --node "$NODE" --porf "$PORF" --baseline-cli "$BEFORE" --filter '^warm-edge-' --rounds 13 --batches 5000 --out build/handlers.json
for variant in BEFORE BATCH; do
  cli="$BEFORE"
  if [ "$variant" = BATCH ]; then cli="$BATCH"; fi
  taskset -c 3 python3 -Bu tests/profile_handlers.py --node "$NODE" --cli "$cli" --out "build/profile-$variant.json"
  python3 -B tests/profile_allocations.py --node "$NODE" --batches 1008 --cli "$cli" --out "build/alloc-$variant.json"
done
taskset -c 6 python3 -Bu tests/bench_react.py --dd build/rsc/dd --warmups 24 --rounds 64 --repeat 3 --json build/react.json
```

On December 17, 2026 the following pinned Test262 subset on wtime-aot x64 passed 1,747 executions across 914 files with 0 failures and 0 unsupported. The differential suite separately passed 344 checks.

```sh
python3 -Bu scripts/run_test262.py --paths built-ins/Array/prototype/push,built-ins/ArrayIteratorPrototype/next,language/statements/for-of,language/expressions/call,language/expressions/property-accessors --both-modes --runner wtime-aot --jobs 4 --timeout 60 --json build/opt/peers/proj262.json
```
