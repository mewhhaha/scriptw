# Collection after scalar replacement

The two [issue #61](https://github.com/mewhhaha/scriptw/issues/61) programs kept allocating after the optimizer removed the record or left just a property lookup. The compiler now checks for possible allocation in each optimized loop, including coercions, calls and getter fallbacks. It spills the receiver and locals at empty statement boundaries and preserves the caller watermark. Resumable functions also spill their frame at the empty dispatch target. The largest participating frame determines spill capacity.

## Memory

Final exported Wasm memory in 64 KiB pages under Node 24.19.0 WASI on Linux x64. These are retained capacities, including reusable pages. Each row used a fresh instance, with matching stdout before and after the change from d795e1354.

| Iterations | Record before | Record after | Getter before | Getter after |
| ---: | ---: | ---: | ---: | ---: |
| 10,000 | 16 | 16 | 29 | 29 |
| 100,000 | 104 | 36 | 149 | 45 |
| 1,000,000 | 980 | 36 | 1,357 | 45 |

At one million iterations the record program gained 251 bytes of code and data and the getter program gained 239 bytes. A separate local numeric sum of `i * 2` with a literal trip count produced byte-identical Wasm at one million iterations and stayed at four pages. Unknown inputs can invoke conversions and still require a checkpoint. Run `python3 tests/test_gc_loops.py` to check growth, native and portable outputs, live roots and loop selection.

## React control

We compared the same [production worker](write-barriers.md#measurement) on one CPU, with 24 warmup pairs followed by 352 Flight and HTML pairs, rotating the two builds and validating normalized responses. Mean pair CPU was 15.526 ms before and 15.427 ms after. Median pair CPU was 14.946 and 15.157 ms. Both builds collected 176 times. The timings give no clear speed advantage. Wasm grew from 5,762,103 to 5,776,472 bytes and final memory rose from 239 to 243 pages.

## Pinned subset

On December 16, 2026 the following subset ran 113 files on x64 wtime-aot, with 222 passed, 0 failed and 0 unsupported executions.

```sh
python3 -Bu scripts/run_test262.py --paths language/expressions/addition,language/expressions/yield,language/statements/for/head-let-fresh-binding-per-iteration.js,language/statements/for/head-let-destructuring.js --both-modes --runner wtime-aot --jobs 1 --timeout 60 --json build/opt/loops/loops262.json
```

## Private dense arrays

For [issue #63](https://github.com/mewhhaha/scriptw/issues/63) the compiler can now keep up to four dense array elements in locals when all reads use in-range literal indices in the same straight-line region. It evaluates even discarded initializers in order. Captures, writes, holes, spreads, aliases, method receivers and unknown indices keep ordinary array semantics.

The numeric pair probe printed `62500000000` after 250,000 iterations. On December 16, 2026 we compared 376620f6f with the new optimizer on the same x64 CPU. The median native child CPU includes startup and printing over 32 alternating pairs after four warmup pairs. Separate Node WASI runs measured exported memory and counted entries to the generated allocator and collector with added Wasm counters.

| Measure | Previous | Projected |
| --- | ---: | ---: |
| Native CPU | 13.805 ms | 2.546 ms |
| Wasm bytes | 128,640 | 122,810 |
| Native bytes | 259,584 | 247,616 |
| Allocation calls, whole program | 250,359 | 359 |
| Requested payload bytes | 20,067,695 | 67,695 |
| Collections | 10 | 0 |
| Final pages | 36 | 4 |

At 100,000 iterations, actual calls fell from 100,359 to 359 and collections from four to zero. Startup and output still allocate. The loop retains a pressure check because the limit is a parameter whose comparison may invoke JavaScript.

The pinned array subset on December 16, 2026 ran 52 files with x64 wtime-aot. It recorded 104 passed, 0 failed and 0 unsupported executions.

```sh
python3 -Bu scripts/run_test262.py --paths language/expressions/array --both-modes --runner wtime-aot --jobs 1 --timeout 60 --json build/opt/loops/pairs262.json
```

## Strict recursive calls

With [issue #69](https://github.com/mewhhaha/scriptw/issues/69), a recursive strict call with up to four arguments can tail-transfer the evaluated receiver, environment and arguments in Wasm locals. The guard checks the actual function object, table slot, flags, builtin state and realm. A miss reconstructs the inputs to the normal snapshot path. Spread calls, active handlers, extra arguments and functions that can observe their arguments keep that path.

The same counting method on 48045452b and the new build gave these results for the strict sum example under Node WASI. Both returned 31,250,125,000 at 250,000 transfers and 500,000,500,000 at one million. Neither ran a collection.

| Transfers | Allocations before | After | Final pages before | After |
| --- | ---: | ---: | ---: | ---: |
| 250,000 | 250,358 | 358 | 96 | 4 |
| 1,000,000 | 1,000,358 | 358 | 372 | 4 |

The guard added 102 Wasm bytes, from 121,807 to 121,909. Median child CPU for the 250,000-transfer program fell from 8.071 to 2.636 ms across 32 alternating pairs after four warmups on one x64 CPU. The measurement includes startup and printing.

On December 16, 2026 this pinned subset ran 19 files on x64 wtime-aot, with 34 passed, 0 failed and 0 unsupported executions.

```sh
python3 -Bu scripts/run_test262.py --paths language/statements/return,language/expressions/call/tco-call-args.js,language/expressions/call/tco-member-args.js,language/expressions/call/tco-non-eval-function.js --both-modes --runner wtime-aot --jobs 1 --timeout 60 --json build/opt/loops/tail262.json
```
