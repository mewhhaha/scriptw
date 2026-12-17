# Warm handlers in Scriptw preview 2

Router used 10.3% less process CPU per batch and middleware used 7.8% less. The [native profiles](handler-profile.md) identified path splitting and record construction as candidates. Both still have work left on [#73](https://github.com/mewhhaha/scriptw/issues/73).

## CPU time per batch

The [raw results](preview-2.json.xz) compare Scriptw 2917124ee with 6c8eab741 on December 17, 2026. The four-way and React runs started before the compiler commit. A fresh build of that commit reproduced the measured compiler SHA-256 `6f76928adcb17d731727b312256fd0e6b2d80e054c9933cf183a9034c8994877`.

On CPU 6 of a shared Linux x64 Ryzen 7 7800X3D, we alternated the two native executables for 21 pairs after discarding two. We divided user plus system CPU time by 2,050 batches per process, including startup, 50 warmup batches and output. Both compilers matched Node on every complete response for the eight request orders, the varying checksum and the final response.

| Handler | Before µs | Preview 2 µs | Paired 95% ratio interval |
| --- | ---: | ---: | ---: |
| JSON API | 69.67 | 67.10 | 0.929–0.975 |
| Router | 36.43 | 32.69 | 0.875–0.932 |
| Query | 120.05 | 118.02 | 0.964–1.005 |
| Middleware | 25.00 | 23.06 | 0.897–0.938 |
| HTML | 138.48 | 135.35 | 0.964–0.998 |
| Nested result | 94.35 | 92.38 | 0.958–1.003 |

## Wall time against V8 and Porffor

The same machine was heavily loaded. Compare engines within each row. Changes in scheduling made several intervals wide, so a lower median alone does not establish a win. We rotated four processes on CPU 3 for 13 rounds after two discarded rounds. Each warmed up for 50 batches and timed 5,000 more. Each process had to match the checksum and full final response. The engines were Node 26.15.0, Porffor Alpha 28 and both Scriptw builds.

Times are median µs per warm batch. Ratios divide preview 2 by the indicated comparator. Both tables use 3,000 paired bootstrap resamples and the central 95% interval. A lead needs an upper bound below 0.98. A loss needs a lower bound above 1.02.

| Handler | Before | Preview 2 | Node | Porffor | vs before | vs Node | vs Porffor |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| JSON API | 105.8 | 109.0 | 167.0 | 146.8 | 0.826–1.348 | 0.588–1.040 | 0.625–0.879 |
| Router | 63.6 | 61.6 | 73.2 | 86.2 | 0.798–1.485 | 0.746–1.452 | 0.578–1.027 |
| Query | 223.0 | 264.8 | 269.8 | 246.8 | 0.642–1.635 | 0.761–1.279 | 0.727–1.417 |
| Middleware | 34.4 | 35.8 | 23.6 | 57.0 | 0.760–1.358 | 1.155–1.906 | 0.543–0.838 |
| HTML | 309.4 | 270.4 | 954.2 | 825.2 | 0.737–1.101 | 0.229–0.345 | 0.265–0.385 |
| Nested result | 160.0 | 133.4 | 151.2 | 235.4 | 0.695–1.189 | 0.692–1.179 | 0.466–0.717 |

Scriptw led both peers on HTML. It also led Porffor on JSON API, middleware and the nested result. Node led on middleware. The remaining comparisons were inconclusive, including routing against both peers. None of the six wall-time intervals established a change against the previous compiler.

## Allocator calls and bytes

The portable Wasm instrumentation subtracts an eight-batch run from a 1,008-batch run on Node. Calls and requested bytes are rounded per batch. Collections cover the 1,000-batch difference.

| Handler | Calls before → after | Requested bytes before → after | Collections before → after |
| --- | ---: | ---: | ---: |
| JSON API | 613 → 485 | 46,829 → 47,853 | 24 → 24 |
| Router | 482 → 322 | 30,945 → 29,407 | 17 → 16 |
| Query | 965 → 837 | 49,483 → 50,507 | 28 → 28 |
| Middleware | 344 → 216 | 24,157 → 25,181 | 13 → 13 |
| HTML | 1,900 → 1,868 | 112,056 → 112,312 | 59 → 59 |
| Nested result | 805 → 679 | 71,650 → 72,658 | 37 → 37 |

- Private results of a split on one ASCII byte can keep the string and three field ends in locals. Only a read creates a slice. Replaced methods, long inputs, escaping results and missing indices use the original operations. This removed 32 of 40 route segment arrays per batch. A separate three-build CPU rotation on CPU 3 measured 37.15 µs before, 35.29 µs with just split offsets and 33.81 µs with the combined changes. Eight short paths still need the fallback because the code can read a missing index.
- Named callbacks supply a target for guarded calls. For direct literal arguments, the optimizer can prove reads of own fields across branches and reuse the record after a successful call. A different target gets the actual argument through ordinary dispatch.
- The handlers store requests in arrays before calling the callback. That makes the objects observable to a replaced push method or iterator. For these records the compiler reserves space together and writes fields at fixed offsets. Each object still has its own GC header and can survive independently. The 64 request pairs and 64 response pairs save 128 allocator calls per router or middleware batch. Each reservation now includes the second eight-byte header in its requested payload. This accounts for the 1,024 extra requested bytes in middleware. Total header space is unchanged.

## React Server Components

We used the [production React Router storefront and DD setup](../../../CONTRIBUTING.md#react-server-components-2026-12-16) on CPU 6. Both WASI hosts passed the route checks. Each of three trials matched all 176 normalized responses per host. Each trial discarded 24 warmup pairs and measured 64 pairs. Times include rendering and materializing responses in memory. Node led on both routes.

| Route | Scriptw median / p95 ms | Node median / p95 ms |
| --- | ---: | ---: |
| Flight | 3.303 / 25.694 | 0.860 / 7.094 |
| HTML | 17.090 / 58.525 | 3.826 / 21.929 |

The median of three builds was 340.468 ms for 5,833,054 Wasm bytes and 2,716.494 ms for the 11,719,320-byte native library including Wasm compilation.

## Reproduction

Build both revisions with `./build.sh`. Set `BEFORE` to the baseline CLI and `NODE` and `PORF` to the engine executables. Put Node 26.15.0 on PATH for the React runner.

```sh
taskset -c 6 python3 -Bu tests/bench_handler_controls.py --node "$NODE" --native-cpu --baseline-cli "$BEFORE" --rounds 21 --batches 2000 --out build/cpu.json
taskset -c 3 python3 -Bu tests/bench_peers.py --node "$NODE" --porf "$PORF" --baseline-cli "$BEFORE" --filter '^warm-edge-' --rounds 13 --batches 5000 --out build/handlers.json
python3 -B tests/profile_allocations.py --node "$NODE" --batches 1008 --cli "$BEFORE" --out build/before.json
python3 -B tests/profile_allocations.py --node "$NODE" --batches 1008 --cli build/bin/scriptw --out build/after.json
taskset -c 6 python3 -Bu tests/bench_react.py --dd build/rsc/dd --warmups 24 --rounds 64 --repeat 3 --json build/react.json
```
