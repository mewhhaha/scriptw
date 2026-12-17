# Strict function initialization in the React Router Worker

**First Flight made 21.6% fewer allocator calls and requested 13.0% fewer bytes.** Creating and using closures also got faster in isolation. Across 48 paired local workerd starts, the change in HTTP latency was inconclusive.

## What changed

The [first Flight profile](flight-functions.md) pointed to large module initializers. A separate counter build recorded 1,721 closure creations in the first Flight request after health. Strict ordinary functions accounted for 1,174 of them, including 1,063 with statically known names. The next Flight created only 29 strict ordinary functions.

The old path allocated a function, a property table, a prototype and its table, then grew the function table for the third property. It also replaced the initially empty name when a name was known. The [new initializer](../../../src/rt_builtins.goose) reserves the function, prototype and both inline tables in one allocator call. Each object has its own GC header so either can survive if the links are broken. The compiler supplies known names directly and skips a temporary local for empty environments. Arrow functions, methods, constructors declared by classes, generators, async functions and sloppy functions retain their existing creation paths.

| First Flight after health, Node diagnostic | Baseline | Prototype | Change |
| --- | ---: | ---: | ---: |
| Allocator calls | 21,772 | 17,078 | −21.6% |
| Bytes requested | 2,027,613 | 1,764,877 | −13.0% |
| Calls to the general property definition helper | 9,079 | 3,320 | −63.4% |
| Wasm body bytes compiled by Liftoff | 644,279 | 617,851 | −4.1% |
| Machine code bytes emitted by Liftoff | 2,750,488 | 2,657,620 | −3.4% |

Counters measure allocator inputs before rounding. Both builds collected once in three Flight/HTML pairs and neither collected during first Flight. The trace used separate uninstrumented builds with `--liftoff-only --trace-wasm-compilation-times`. Both compiled 676 functions during first Flight.

The complete split Worker shrank from 5,510,196 to 5,480,089 Wasm bytes. Small programs can pay for the helper before enough call sites share it. A strict one-function WASI example grew from 122,022 to 122,336 bytes. The first property added to an initially full inline table also requires growth.

## Focused loop

![Median time to create and use 250,000 strict closures](closures.svg)

The [loop](../../../tests/bench_closures.py) captures a fresh value, checks the prototype link, calls the function, reads its name and arity, and retains the last closure. Each fresh process runs 10,000 warmup iterations and times 250,000 more with `Date.now()`. Both checksums matched the JavaScript reference. Build order alternated over 24 pairs per host on CPU 4. Median paired time ratios were 0.678 (95% interval 0.614–0.955) with native wtime-aot and 0.575 (0.536–0.656) with Node WASI. This includes property reads, dispatch and collection.

## Worker latency

We compared the same original split [DD storefront](split.md#reproduction) on both compilers, without the [SSR routing or lazy renderer patches](worker-e2e.md). The baseline was `dfd9d95f2`. Local workerd 2026-12-16 on CPU 3 served five consecutive Flight and HTML pairs per process. The host was a shared Linux x64 Ryzen 7 7800X3D. All six orders of baseline, prototype and a bundled control ran eight times. All 1,440 responses passed checks for status, content type, request count, normalized body and installed chunks against the expected results.

| From process launch | Baseline median | Prototype median | Paired ratio (95% interval) |
| --- | ---: | ---: | ---: |
| First Flight, wall | 276.47 ms | 283.28 ms | 1.061 (0.940–1.165) |
| First pair, wall | 443.56 ms | 447.52 ms | 1.043 (0.965–1.076) |
| All ten responses, wall | 778.83 ms | 774.78 ms | 0.979 (0.919–1.027) |
| First Flight, CPU | 219.86 ms | 212.82 ms | 0.994 (0.945–1.029) |
| First pair, CPU | 350.97 ms | 347.56 ms | 1.004 (0.963–1.049) |
| All ten responses, CPU | 626.76 ms | 617.44 ms | 0.979 (0.951–1.009) |

For each row, sum consecutive times within a process, divide prototype by baseline within each trial, then take the median ratio. The intervals bootstrap the paired ratios 5,000 times with replacement using Python seed 42. A ratio below one favors the prototype. The shared host had variable load, so the median ratio can differ from the ratio of medians.

## Next experiment

Keep the shared initializer for the allocation and code size savings. For a small follow-up, profile capture setup in the four largest initializers. The strict sites emitted 30,933 bytes of environment setup in the baseline, an upper bound of about 5% of first Flight body bytes. Sharing repeated capture sequences could reduce code size at the cost of extra calls.

Longer term, use escape analysis to identify functions that only need direct calls and can omit the function and prototype objects. Of 1,159 strict targets created on first Flight, 765 were never entered during the three request pairs. That observation alone cannot justify removal. Proving that identity, reflection, construction, mutation and captures remain correct requires substantially more compiler work. The latency impact is unmeasured.

## Reproduction

Use Node 26.15.0 and the [DD and workerd setup](split.md#reproduction). The [raw data](closures.json.xz) contains all trials, phase counters, site counts, Liftoff traces and source hashes. The HTTP runner labels the two split builds `previous` and `split`. Its revision field records the checkout before the prototype was committed.

```sh
bench=$(mktemp -d)
mkdir "$bench/base"
git archive dfd9d95f2 src scripts build.sh | tar -x -C "$bench/base"
(cd "$bench/base" && ./build.sh --check && ./build.sh --jobs 1)
./build.sh --check && ./build.sh --jobs 1
previous="$bench/base/build/bin/scriptw"
taskset -c 4 python3 -B tests/bench_closures.py --previous "$previous" \
  --trials 24 --json "$bench/loop.json"
taskset -c 3 python3 -Bu tests/bench_split_worker.py --dd ../dd \
  --workerd "$w/node_modules/.bin/workerd" --previous-split "$previous" \
  --keep-builds "$bench/builds" --json "$bench/worker.json" \
  --direct-only --warmups 1 --rounds 4 --trials 48
```

The diagnostic builds used the [chunk driver](../../../tests/fixtures/edge/profile-chunks.cjs) with three pairs. We added counters to copies of the entry modules using WABT 1.0.42 and the function indices from `--explain`. Each counter increments on helper entry. The requested-byte counter sums the allocator's first argument. A separate baseline compiler recorded how often each closure site and function body ran. The archive includes the site key format. These counters were absent from the timed processes.

## Verification

On December 17, 2026 the function-related subset of [Test262 at 61dc4de40](https://github.com/tc39/test262/tree/61dc4de40b466df629a796773055b825e7a9e8fe) ran on Linux x64 with `wtime-aot --baseline` in both applicable modes. Across 1,582 files, 2,831 executions passed, 0 failed and 0 were unsupported.

```sh
mkdir -p build/opt/closures
taskset -c 2,5,6,7,10,13 python3 -Bu scripts/run_test262.py \
  --paths language/expressions/function,language/statements/function,language/expressions/arrow-function,built-ins/Function \
  --both-modes --runner wtime-aot --jobs 6 --timeout 60 --json build/opt/closures/final-262.json
```

The [follow-up benchmark](escape.md) measures shared capture setup and cross-scope escape analysis separately and together.
