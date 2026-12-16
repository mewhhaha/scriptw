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
