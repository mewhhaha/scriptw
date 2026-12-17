# Capturing stable bindings by value

**First Flight allocated 773 fewer cells (−33.1%) and made 4.8% fewer allocator calls overall.** The direct-call loop ran faster on both hosts. There was no clear change in total time for a ten-request React Router Worker session.

![Number of cells allocated during Flight and HTML](cells.svg)

A cell is a heap slot shared by closures that need to see the same variable change. The [previous compiler](escape.md) had eliminated many function objects while retaining cells for the associated environments.

- [Pointer captures](https://github.com/mewhhaha/scriptw/commit/c782a93b8) store an immutable function or environment pointer directly in the existing four-byte slot. The compiler checks for a single entry-block assignment before capture and looks for writes in every nested scope.
- [Full values](https://github.com/mewhhaha/scriptw/commit/5d0dd2d52) take eight bytes in the capture vector. The compiler limits copying to two static slots per binding and retains the cell when a single pointer can serve as the entire environment. Closures created repeatedly can still copy a value more than once at runtime.

Both passes preserve shared cells for forward references, mutable bindings, mapped arguments, loop rebinding and module exports. Capturing an object copies its reference and preserves identity.

## Allocation and compilation

| First Flight after health | Baseline | Pointers only | Both |
| --- | ---: | ---: | ---: |
| Ordinary binding cells allocated | 2,332 | 1,697 | 1,559 |
| All allocator calls | 15,945 | 15,310 | 15,172 |
| Bytes requested before rounding | 1,608,725 | 1,603,645 | 1,603,553 |
| Wasm body bytes compiled by Liftoff | 556,658 | 546,864 | 546,277 |
| Machine code bytes emitted | 2,504,156 | 2,448,212 | 2,443,096 |

The larger capture vectors offset much of the byte savings. First Flight requested 5,172 fewer bytes (0.32%). Total split Wasm fell from 5,346,029 to 5,330,809 bytes. The next Flight allocated 299 cells versus 401. Collection still occurred on the second and fourth HTML responses across five pairs.

We used the [same separate diagnostic runs](closures.md#reproduction) on Node 26.15.0, adding a counter to the one-cell helper identified by its Wasm body (entry function 275 in all three builds). We traced compilation on the untouched modules. An early prototype used a literal i64 zero for an empty environment. V8 Liftoff repeatedly wrote that constant to the stack at exception edges. Extending a 32-bit null pointer instead reduced machine code for the Worker initializer from 197,220 to 97,240 bytes, below the 114,648-byte baseline.

## Focused benchmarks

Each [loop](../../../tests/bench_closures.py) ran 10,000 warmups and 250,000 timed iterations. Results are medians in milliseconds across 24 trials per host. The direct loop invokes nested functions sharing mutable state. The values loop returns a closure over two unchanged parameters and a mutable counter.

| Workload | Baseline | Both | Paired time ratio (95% interval) |
| --- | ---: | ---: | ---: |
| Direct, native wall | 162.0 | 121.0 | 0.741 (0.626–0.844) |
| Direct, Node WASI wall | 144.5 | 91.0 | 0.641 (0.485–0.824) |
| Values, native wall | 123.5 | 137.0 | 0.903 (0.781–1.298) |
| Values, Node WASI wall | 105.5 | 110.0 | 1.072 (0.907–1.468) |
| Values, native process CPU | 66.41 | 54.58 | 0.821 (0.802–0.838) |
| Values, Node WASI process CPU | 109.50 | 105.10 | 0.939 (0.927–0.965) |

The host was busy. The values loop's wall times were inconclusive, so we separately timed whole-process CPU including startup and warmup. The two loops isolate different changes. The pointer build produced identical Wasm to the combined build for the direct loop, and identical Wasm to baseline for the values loop.

## Worker sessions

The [HTTP harness](../../../tests/bench_split_worker.py) ran the original split DD React Router Worker on local workerd 2026-12-16 on CPU 3 of a shared Linux x64 Ryzen 7 7800X3D. Each process served alternating Flight and HTML requests. The short comparison rotated four builds including the bundled control over 48 trials. Two longer comparisons alternated just baseline and the combined build over 12 trials each. All 6,720 responses passed status, MIME type, request count, normalized body and installed chunk checks.

For each measure we divided candidate time by baseline within each trial and took the median. The intervals bootstrap those ratios 5,000 times with replacement using Python seed 42. A ratio below one favors the candidate. Session totals include startup and all responses.

| Session | Baseline median | Both median | Paired ratio (95% interval) |
| --- | ---: | ---: | ---: |
| First Flight, wall | 321.64 ms | 316.93 ms | 0.993 (0.927–1.033) |
| Ten responses, wall | 858.57 ms | 835.74 ms | 0.991 (0.956–1.040) |
| Ten responses, CPU | 683.58 ms | 689.32 ms | 1.004 (0.992–1.024) |
| 80 responses, wall | 1,779.76 ms | 1,791.12 ms | 0.998 (0.957–1.044) |
| 80 responses, CPU | 1,532.65 ms | 1,533.18 ms | 0.999 (0.990–1.006) |
| 120 responses, wall | 2,886.60 ms | 2,923.32 ms | 1.015 (0.936–1.091) |
| 120 responses, CPU | 1,993.84 ms | 1,970.04 ms | 1.000 (0.962–1.019) |

**Early HTML CPU is a caveat.** Median CPU for HTML responses two through five rose 7.8% in the short test. The second response used less CPU and the third used more. Their timing varied enough that total CPU across all four HTML responses was inconclusive (1.012, 0.982–1.037). With 20 warmup pairs, median HTML CPU rose 4.4% over the next 20 pairs (1.044, 1.011–1.087). With the [longer warmup](split.md#reproduction) of 36 pairs, the next 24 showed no clear change (0.995, 0.955–1.007). These results support smaller programs and fewer allocations. They do not establish a general Worker speedup.

A small next experiment would trace the early HTML requests with V8 tiering disabled to separate compiler activity from rendering. A broader change could handle forward references by ordering independent initializers before their users. It would need to preserve observable execution order and keep shared cells for cycles. Neither gain has been measured.

## Reproduction and verification

Follow the [DD and workerd setup](split.md#reproduction), use Node 26.15.0 and run from Scriptw `5d0dd2d52`. The [raw data](cells.json.xz) includes trial order, input and Wasm hashes, counters, traces and the targeted Test262 report. The HTTP runner calls the split builds `previous`, `intermediate` and `split`. Its revision field records the checkout before the commits.

```sh
bench=$(mktemp -d)
for rev in 7e6db4690 c782a93b8; do
  mkdir "$bench/$rev"
  git archive "$rev" src scripts build.sh | tar -x -C "$bench/$rev"
  (cd "$bench/$rev" && ./build.sh --check && ./build.sh --jobs 1)
done
./build.sh --check && ./build.sh --jobs 1
previous="$bench/7e6db4690/build/bin/scriptw"
packed="$bench/c782a93b8/build/bin/scriptw"
for name in direct values; do
  taskset -c 4 python3 -Bu tests/bench_closures.py --previous "$previous" \
    --intermediate "$packed" --trials 24 --"$name" --json "$bench/$name.json"
done
taskset -c 4 python3 -Bu tests/bench_closures.py --previous "$previous" \
  --values --cpu --trials 24 --json "$bench/cpu.json"
taskset -c 3 python3 -Bu tests/bench_split_worker.py --dd ../dd \
  --workerd "$w/node_modules/.bin/workerd" --previous-split "$previous" \
  --intermediate-split "$packed" --keep-builds "$bench/builds" --json "$bench/worker.json" \
  --direct-only --warmups 1 --rounds 4 --trials 48
```

For the longer runs we reused the two saved split builds with the same runner's `trial` function and Node reference. Set `health=False`, use both routes and chunks 6 and 8, and generate 40 or 60 pairs with `node_requests`. Alternate baseline first and candidate first for 12 trials each. The `sustained` and `warm` arrays store every wall and process CPU delta in nanoseconds, including warmup.

On December 17, 2026 the combined compiler passed 348 differential and related checks with Node 24.19.0 and native wtime-aot, plus 12 GC tests. Separately, the function-related [Test262 subset at 61dc4de40](https://github.com/tc39/test262/tree/61dc4de40b466df629a796773055b825e7a9e8fe) ran on Linux x64 with `wtime-aot --baseline` in both applicable modes. Across 1,582 files, 2,831 executions passed, 0 failed and 0 were unsupported.

```sh
mkdir -p build/opt/cells
taskset -c 0,1 python3 -Bu tests/test_gc_loops.py
taskset -c 0,1 python3 -Bu tests/run_tests.py
taskset -c 2,5,6,7,10,13 python3 -Bu scripts/run_test262.py \
  --paths language/expressions/function,language/statements/function,language/expressions/arrow-function,built-ins/Function \
  --both-modes --runner wtime-aot --jobs 6 --timeout 60 --json build/opt/cells/262.json
```
