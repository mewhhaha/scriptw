# Callback dispatch and request fields

Router used **2.8% less process CPU** and middleware used **4.3% less** in a 101-round comparison of 2feb1b158 and 402ea35e9. Node still led both handlers on wall time. These measurements cover the 64-request fixtures from [the private array experiment](request-batches.md) on a shared Linux x64 Ryzen 7 7800X3D on December 17, 2026. The [raw measurements](callback-fields.json.xz) include the intermediate build, compiler hashes, profiles, checksums and timing samples.

## Where the work went

The consumer already made 64 direct handler calls per batch. It rechecked the function type, identity and realm on every iteration. The general dispatcher mostly handled builtins. For example, 64 of its 161 router calls were for `endsWith` and 56 were for `JSON.stringify`.

The compiler chose field offsets across all object literals sharing a property name. The request and response layouts disagreed about the offsets of `headers` and `body`. Each affected read called the property cache and searched the record slots. Middleware read `request.headers` 56 times. Router read `request.body` eight times.

To separate the costs, we edited disposable copies of the baseline Wasm, recompiled them with wtime-aot x64 and compared the varying checksum and final response with Node. The field probe replaced the handler's request reads, including nested reads, with fixed-offset loads. The dispatch probes kept the direct handler call. These shortcuts assume the fixture's exact inputs and would break general JavaScript.

| User instructions saved per batch | Router | Middleware |
| --- | ---: | ---: |
| Omit the callback target check | 2,568 | 2,568 |
| Omit that check and legacy frame bookkeeping | 3,336 | 3,336 |
| Bypass all request field guards and lookups | 2,536 | 6,876 |

Each row compares a separate probe with the original. The first two overlap. On CPU 6 we counted retired user instructions via Linux `perf_event_open` over three runs of each executable, including startup and output, divided by 3,050 batches. The 33-round CPU timing intervals overlapped parity, so we used instruction counts to rank the work.

## What changed

The optimizer carries the verified producer layout to each field read, including the nested record. The emitted code checks the current receiver tag, flags and shape immediately before loading the slot. An unexpected layout, a getter or a proxy takes the ordinary property path. A second producer can use the same callback with a different layout.

The consumer checks the callback once during iterator setup when the parameter has one assignment and cannot be aliased. The check only selects a call path. Calling a non-function still throws at the first invocation, and an empty iterable still completes normally. Every invocation uses the actual closure environment and preserves observable arguments.

| Per batch | Router | Middleware |
| --- | ---: | ---: |
| Cached property reads | 170 → 162 | 178 → 122 |
| Record slot searches | 49 → 41 | 65 → 9 |
| Instructions saved by guarded field reads | 1,504 | 4,956 |
| Additional instructions saved by moving the callback check | 2,341 | 2,341 |
| Combined instruction reduction | 1.4% | 3.6% |

Instrumented Wasm counts subtract eight batches from 1,008. Native profiles used three runs of 240,000 timed batches with sampling periods of 1,000,003, 1,470,019 and 2,038,043 user cycles. The consumer's exclusive sample share fell from 2.46% to 2.00% on router and 3.62% to 3.03% on middleware. The consumer also includes iteration and response collection.

## Process CPU

The first two short runs left the timing effect uncertain. We rotated the baseline, field-only and combined builds on CPU 2 for 101 rounds after two discarded rounds. Each value is median µs of process CPU per batch including startup, 50 warmup batches, 3,000 timed batches and output. All intervals below use 3,000 paired bootstrap resamples of the ratio of medians.

| Handler | Before | Field reads | Combined | 95% combined / before | 95% combined / field reads |
| --- | ---: | ---: | ---: | ---: | ---: |
| Router | 28.19 | 27.65 | 27.40 | 0.959–0.991 | 0.980–1.003 |
| Middleware | 19.40 | 19.01 | 18.57 | 0.949–0.980 | 0.965–1.000 |

The timing evidence is strongest for the combined change. The incremental effect of the callback check alone is less certain.

A separate run on CPU 6 alternated both compilers for 41 pairs after two discarded pairs with 50 warmup and 2,000 timed batches. All six handlers matched Node on full responses for eight seeds, the varying checksum and the final response. Wasm sizes use the 5,000-batch sources. The two unchanged modules were byte-identical.

| Handler | Before µs | After µs | 95% after / before | Added Wasm bytes |
| --- | ---: | ---: | ---: | ---: |
| JSON API | 60.66 | 60.45 | 0.956–1.061 | 56 |
| Router | 27.64 | 26.75 | 0.943–1.005 | 30 |
| Query | 113.90 | 114.85 | 0.975–1.042 | 9 |
| Middleware | 20.00 | 19.09 | 0.932–0.985 | 4 |
| HTML | 130.39 | 133.38 | 0.974–1.045 | 0 |
| Nested result | 88.32 | 88.65 | 0.987–1.025 | 0 |

## Wall time against Node and Porffor

On CPU 2 we rotated all four processes for 17 rounds after two discarded rounds. Each process warmed up for 50 batches and timed 5,000. Values are median µs per warm batch. Ratios divide the current build by each comparator.

| Handler | Before | After | Node 26.15.0 | Porffor Alpha 28 | vs before | vs Node | vs Porffor |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Router | 27.6 | 27.0 | 22.4 | 38.2 | 0.902–1.046 | 1.094–1.384 | 0.640–0.770 |
| Middleware | 27.4 | 23.8 | 15.6 | 42.0 | 0.757–1.090 | 1.333–1.705 | 0.498–0.661 |

Host load varied enough that neither wall-time interval established a change against the previous build. Both comparisons favored Scriptw over Porffor and Node over Scriptw. [Issue #73](https://github.com/mewhhaha/scriptw/issues/73) remains open.

## Reproducing the comparisons

Build both revisions with `./build.sh`. Set `BEFORE` to the earlier CLI, `NODE` to Node 26.15.0 and `PORF` to Porffor Alpha 28. The following commands reproduce the profiles, six-handler check and peer comparison from the new checkout.

```sh
for variant in before after; do
  cli="$BEFORE"
  if [ "$variant" = after ]; then cli=build/bin/scriptw; fi
  taskset -c 3 python3 -Bu tests/profile_handlers.py --node "$NODE" --cli "$cli" --out "build/profile-$variant.json"
done
taskset -c 6 python3 -Bu tests/bench_handler_controls.py --node "$NODE" --native-cpu --baseline-cli "$BEFORE" --rounds 41 --batches 2000 --out build/cpu.json
taskset -c 2 python3 -Bu tests/bench_peers.py --node "$NODE" --porf "$PORF" --baseline-cli "$BEFORE" --filter '^warm-edge-(router|middleware)$' --rounds 17 --batches 5000 --out build/handlers.json
```

For the focused run, the field-only build omits the two assignments to `ir.ops[consumer.iter_guard]` in `opt_batch`. Precompile router and middleware from `tests/bench_peers.py` using `cases(3000)`. Rotate the three executables each round and reverse the order every three rounds. Measure child user plus system CPU with `getrusage` and divide by 3,050. The archive labels the builds `cbbase`, `cb1` and `cb2` in that order.

## Correctness

All 345 differential checks passed. The batch fixture now changes a record layout during iteration, replaces a field with a getter between reads and exercises proxy and non-callable callbacks. The GC loop, embedding, linker, runtime library, Wasm effects, UTF-8 and CLI suites passed separately.

On December 17, 2026 the following pinned Test262 subset on wtime-aot x64 passed 1,747 executions across 914 files with 0 failures and 0 unsupported.

```sh
python3 -Bu scripts/run_test262.py --paths built-ins/Array/prototype/push,built-ins/ArrayIteratorPrototype/next,language/statements/for-of,language/expressions/call,language/expressions/property-accessors --both-modes --runner wtime-aot --jobs 4 --timeout 60 --json build/opt/peers/cb262.json
```
