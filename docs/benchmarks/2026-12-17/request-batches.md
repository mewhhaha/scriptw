# Eliminating private request arrays

Router used **7.1% less process CPU** per 64 requests and middleware used **4.0% less**. Each batch allocated about 1 KiB less. We compared 273ab210f and 49094a621 on December 17, 2026 on a shared Linux x64 Ryzen 7 7800X3D. The [raw measurements](request-batches.json.xz) include both compiler hashes and the source and output checksums. The measurements started before the compiler commit.

The [follow-up profile](callback-fields.md) separates callback dispatch from request field access.

## What the profile showed

Moving all request preparation outside the timed loop saved 24% of router CPU time and 20% of middleware CPU time on the original build. That control also eliminated input selection, record initialization and string construction. Interleaving handler calls with request construction was slower in both cases. It can also change the order of effects and exceptions.

The following controls used 31 rotated rounds on CPU 6 with the original build. The archive also includes 13 rounds on CPU 3 with the final compiler. Both runs found the same ordering. Times are median µs of process CPU per batch. Only the original source is suitable for the engine comparison.

| Handler | Original | Prebuilt requests | Interleaved callbacks |
| --- | ---: | ---: | ---: |
| Router | 30.90 | 23.50 | 32.73 |
| Middleware | 19.92 | 15.97 | 22.48 |

The compiler now links the request records in order using a spare word in each record. It keeps a count and a cursor in a reusable 48-byte header. All the initializers finish before the first callback runs. The request array and its element storage disappear from this path. The records, iterator and response array remain. When the loop appends each callback result to a fresh array, the count supplies a capacity hint capped at 256 elements.

This requires a private producer with one append site and a consumer that only reads the length and forwards each element to a callback reading known fields. The method lookup still precedes argument evaluation. A replaced method, inherited setter, unexpected consumer or observable iterator can require a real array. In that case the compiler publishes the completed prefix without replaying initializers. A legacy arguments read or iterator close during the loop preserves the current index.

## Verification on the original handlers

In instrumented Wasm, each router and middleware batch made 64 private appends. General push checks fell from 128 to 64 per batch. Ordinary array constructions fell from 19 to 18 on router and 11 to 10 on middleware. The consumer advanced directly through the records, avoiding all 65 calls to the iterator step helper. **Neither handler materialized the request array** in the steady-state counter runs.

Native profiling on CPU 3 covered 240,000 timed batches per process with periods of 1,000,003, 1,470,019 and 2,038,043 user cycles. Router yielded 42,577 samples before and 68,999 after. Middleware yielded 28,646 and 47,878. The collector's exclusive share fell from 8.95% to 6.93% on router and 10.03% to 7.29% on middleware. The new append helper accounted for 0.48% and 1.60% respectively. The paired run below measures the overall change.

We alternated native executables on CPU 6 for 41 pairs after two discarded pairs. CPU time includes startup, 50 warmup batches, 2,000 timed batches and output, divided by 2,050. We checked full responses for eight request orders, the varying checksum and the final response against Node. A separate allocator trace on Node WASI subtracts eight batches from 1,008. Calls and requested bytes are rounded per batch. Collections cover the 1,000-batch difference.

| Handler | Before µs | After µs | 95% CPU ratio interval | Calls | Requested bytes | Collections |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| JSON API | 63.43 | 63.39 | 0.981–1.018 | 419 → 414 | 38,340 → 37,292 | 19 → 19 |
| Router | 31.00 | 28.79 | 0.920–0.949 | 256 → 251 | 19,818 → 18,762 | 11 → 10 |
| Query | 117.77 | 116.10 | 0.975–0.999 | 772 → 767 | 41,034 → 39,984 | 23 → 23 |
| Middleware | 20.79 | 19.96 | 0.945–0.982 | 150 → 144 | 14,545 → 13,491 | 8 → 7 |
| HTML | 134.34 | 135.05 | 0.992–1.020 | 1,868 → 1,868 | 112,312 → 112,312 | 59 → 59 |
| Nested result | 91.34 | 91.48 | 0.981–1.016 | 679 → 679 | 72,658 → 72,658 | 37 → 37 |

At 5,000 timed batches, the four eligible Wasm modules grew by 661–680 bytes. HTML and nested result emitted byte-identical Wasm. One experiment cached the intrinsic push function in an extra realm slot. That changed allocation counts in the JSON serializer, whose result cache hashes addresses. We removed the experiment and kept the existing intrinsic guard.

## Wall time against Node and Porffor

On CPU 2 we rotated all four processes for 17 rounds after two discarded rounds. Each warmed up for 50 batches and timed another 5,000. These are median µs per warm batch. Ratios divide the current median by the comparator. All intervals use 3,000 paired bootstrap resamples.

| Handler | Before | After | Node 26.15.0 | Porffor Alpha 28 | vs before | vs Node | vs Porffor |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Router | 52.6 | 57.6 | 39.6 | 61.4 | 0.777–1.308 | 1.005–2.024 | 0.694–1.092 |
| Middleware | 34.6 | 38.2 | 33.4 | 72.0 | 0.775–1.663 | 0.903–1.761 | 0.411–0.834 |

Host load varied substantially. Both wall-time medians increased, and neither interval established a change against the previous compiler. Using the [two-percent comparison rule](arrays.md#wall-time-against-v8-and-porffor), only middleware against Porffor established a lead. The V8 performance goal in [#73](https://github.com/mewhhaha/scriptw/issues/73) remains open.

## Reproduction

Build both revisions with `./build.sh`. Set `BEFORE` to the earlier CLI, `NODE` to Node 26.15.0 and `PORF` to Porffor Alpha 28. Run these commands from the new checkout.

```sh
taskset -c 6 python3 -Bu tests/bench_handler_controls.py --node "$NODE" --native-cpu --cli "$BEFORE" --request-path --rounds 31 --batches 2000 --out build/controls-before.json
taskset -c 3 python3 -Bu tests/bench_handler_controls.py --node "$NODE" --native-cpu --request-path --rounds 13 --batches 2000 --out build/controls-after.json
taskset -c 6 python3 -Bu tests/bench_handler_controls.py --node "$NODE" --native-cpu --baseline-cli "$BEFORE" --rounds 41 --batches 2000 --out build/cpu.json
taskset -c 2 python3 -Bu tests/bench_peers.py --node "$NODE" --porf "$PORF" --baseline-cli "$BEFORE" --filter '^warm-edge-(router|middleware)$' --rounds 17 --batches 5000 --out build/handlers.json
for variant in before after; do
  cli="$BEFORE"
  if [ "$variant" = after ]; then cli=build/bin/scriptw; fi
  taskset -c 3 python3 -Bu tests/profile_handlers.py --node "$NODE" --cli "$cli" --out "build/profile-$variant.json"
  taskset -c 3 python3 -B tests/profile_allocations.py --node "$NODE" --batches 1008 --cli "$cli" --out "build/alloc-$variant.json"
done
```

## Correctness checks

The differential suite passed 345 checks, including a new case that exposes the array partway through construction, mutates it during consumption and retains the iterator after a throw. The GC loop, embedding, linker, runtime library, Wasm effects, UTF-8 and CLI suites passed separately.

On December 17, 2026 the following pinned Test262 subset on wtime-aot x64 passed 1,747 executions across 914 files with 0 failures and 0 unsupported.

```sh
python3 -Bu scripts/run_test262.py --paths built-ins/Array/prototype/push,built-ins/ArrayIteratorPrototype/next,language/statements/for-of,language/expressions/call,language/expressions/property-accessors --both-modes --runner wtime-aot --jobs 2 --timeout 60 --json build/opt/peers/req262.json
```
