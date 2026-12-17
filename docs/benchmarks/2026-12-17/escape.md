# Sharing capture setup and eliminating private function objects

**The combined compiler created 530 fewer strict functions during first Flight, compiled 9.9% fewer Wasm body bytes and cut total split Wasm by 134,060 bytes.** The focused loop got faster on both hosts. The end-to-end Worker results remain inconclusive.

![First Flight function creation, allocator calls and Wasm body bytes](escape.svg)

## Where the savings came from

We matched the [closure profile](closures.md) to the lowered IR of the DD React Router storefront. Of 1,159 strict ordinary function creation sites reached during first Flight, 933 stored the function in a cell shared across scopes. Across all closure kinds, 588 sites captured two to ten bindings without extra metadata.

1. [Shared capture setup](https://github.com/mewhhaha/scriptw/commit/1d57b8a42) moves repeated cell initialization and capture vector stores into Wasm helpers. A helper takes cell addresses and returns a fresh vector, so independent invocations still see different bindings. The compiler shares vector setup for widths two through twelve used at least four times. Larger and uncommon layouts stay inline.
2. [Escape analysis](https://github.com/mewhhaha/scriptw/commit/ce6802975) tracks a strict declaration through forwarded captures by binding identity. It checks that initialization precedes observable work, every read is a direct call with a supported argument list, and no scope replaces the binding. Eligible calls pass only the environment. Returning the function, reading its properties, constructing it, or encountering an unproven use preserves the ordinary object. This analysis is independent of which code happened to run in the profile.

| Measure | Baseline | Shared captures | Both changes |
| --- | ---: | ---: | ---: |
| Total split Wasm bytes | 5,480,089 | 5,413,069 | 5,346,029 |
| First Flight strict ordinary function creations | 1,174 | 1,174 | 644 |
| Allocator calls | 17,078 | 17,078 | 15,945 |
| Requested bytes before rounding | 1,764,877 | 1,764,877 | 1,608,725 |
| Functions compiled by Liftoff | 676 | 679 | 590 |
| Wasm body bytes compiled | 617,851 | 572,171 | 556,658 |
| Machine code bytes emitted | 2,657,620 | 2,599,960 | 2,504,156 |

The last six rows cover the first Flight request after health in a Node embedded host. As in the [previous study](closures.md#reproduction), counters ran on separate copies of the entry modules. V8 traces used uninstrumented builds. Each build collected once across three Flight/HTML pairs. All three still created 29 strict functions on the next Flight.

## Timings

All values are median milliseconds. Ratios divide candidate time by baseline time within each trial, then take the median. The 95% intervals resample paired ratios 5,000 times with replacement using Python seed 42. A ratio below one favors the candidate.

| Workload | Baseline | Shared captures | Both | Both / baseline (95% interval) |
| --- | ---: | ---: | ---: | ---: |
| Direct loop, native wtime-aot | 98.50 | 101.00 | 66.00 | 0.680 (0.637–0.695) |
| Direct loop, Node WASI | 95.00 | 94.00 | 85.00 | 0.885 (0.830–0.950) |
| workerd through first Flight, wall | 220.89 | 221.46 | 218.20 | 1.011 (0.925–1.068) |
| workerd through first pair, wall | 345.77 | 329.89 | 350.60 | 1.004 (0.926–1.066) |
| workerd through ten responses, wall | 644.91 | 621.66 | 630.27 | 0.977 (0.939–1.032) |
| workerd through first Flight, CPU | 200.32 | 202.89 | 199.10 | 1.001 (0.969–1.034) |
| workerd through ten responses, CPU | 591.55 | 572.94 | 584.51 | 0.986 (0.965–1.036) |

The [focused loop](../../../tests/bench_closures.py) creates four nested declarations per iteration, mutates shared state and invokes siblings. Each of 24 trials per host used 10,000 warmups and 250,000 timed iterations. Checksums matched Node JavaScript. Compared directly with shared setup alone, escape analysis reduced paired time by 34.8% natively and 10.4% on Node WASI. Shared setup alone gave no clear loop speedup.

The [Worker benchmark](../../../tests/bench_split_worker.py) used the original split storefront without SSR patches. Each trial rotated four builds, including a bundled control. All 1,920 HTTP responses across 48 trials passed status, MIME type, request count, normalized body and installed chunk checks. Each process served five consecutive Flight and HTML pairs. Cumulative measurements include startup and the first pair. Workerd 2026-12-16 and the client shared CPU 3 on a shared Linux x64 Ryzen 7 7800X3D. Node 26.15.0 provided the reference. All runs were local on December 17, 2026.

## Does less code translate into faster cold loads?

The [cold harness](../../../tests/bench_cold.py) measured CPU on the same artifacts, separately from workerd. With default V8 settings, median CPU from module construction through first Flight fell from 186.14 to 180.06 ms over 24 trials. The paired ratio of 0.977 (0.834–1.040) was inconclusive.

With Liftoff compiling eagerly before the request, median first Flight CPU fell from 9.29 to 8.38 ms, a paired ratio of 0.931 (0.874–0.977). With lazy compilation, the first run gave a paired ratio of 1.036 (1.004–1.082). We repeated only the lazy control in 48 fresh trials, balancing all six build orders. The result reversed, with 43.65 versus 41.22 ms and a ratio of 0.955 (0.931–0.980). The two runs disagree on the direction, so the lazy result is unstable.

Keep both changes for the smaller program, lower allocation demand and faster direct calls. For a low-effort follow-up, profile the remaining argument expressions that prevent direct calls. A broader compiler change could avoid forwarding cells that never change after initialization. This would require proving initialization order and preserving shared state across recursive and escaping closures. The additional savings are unknown.

## Reproduction and verification

Follow the [DD and workerd setup](split.md#reproduction). Start with Scriptw at `ce6802975`. The [raw data](escape.json.xz) includes input and binary hashes, all trials, phase counters, compilation traces and the targeted Test262 report. The HTTP runner uses `previous`, `intermediate` and `split` for the three split builds. Its revision field records the checkout before the two changes were committed.

```sh
bench=$(mktemp -d)
for rev in 1514f0997 1d57b8a42; do
  mkdir "$bench/$rev"
  git archive "$rev" src scripts build.sh | tar -x -C "$bench/$rev"
  (cd "$bench/$rev" && ./build.sh --check && ./build.sh --jobs 1)
done
./build.sh --check && ./build.sh --jobs 1
previous="$bench/1514f0997/build/bin/scriptw"
capture="$bench/1d57b8a42/build/bin/scriptw"
taskset -c 4 python3 -Bu tests/bench_closures.py --previous "$previous" \
  --intermediate "$capture" --trials 24 --direct --json "$bench/loop.json"
art="$bench/builds"
taskset -c 3 python3 -Bu tests/bench_split_worker.py --dd ../dd \
  --workerd "$w/node_modules/.bin/workerd" --previous-split "$previous" \
  --intermediate-split "$capture" --keep-builds "$art" --json "$bench/worker.json" \
  --direct-only --warmups 1 --rounds 4 --trials 48
taskset -c 4 python3 -Bu tests/bench_cold.py --trials 24 --json "$bench/cold.json" \
  base="$art/previous/app.wasm" capture="$art/intermediate/app.wasm" current="$art/split/app.wasm"
```

On December 17, 2026 the combined compiler passed 347 differential and related checks with Node 24.19.0 and native wtime-aot. Separately, the function-related [Test262 subset at 61dc4de40](https://github.com/tc39/test262/tree/61dc4de40b466df629a796773055b825e7a9e8fe) ran on Linux x64 with `wtime-aot --baseline` in both applicable modes. Across 1,582 files, 2,831 executions passed, 0 failed and 0 were unsupported.

```sh
mkdir -p build/opt/escape
taskset -c 0,1 python3 -Bu tests/run_tests.py
taskset -c 2,5,6,7,10,13 python3 -Bu scripts/run_test262.py \
  --paths language/expressions/function,language/statements/function,language/expressions/arrow-function,built-ins/Function \
  --both-modes --runner wtime-aot --jobs 6 --timeout 60 --json build/opt/escape/262.json
```

The [capture-by-value benchmark](cells.md) measures removing cells for bindings that remain stable after initialization.
