# Private record widths

With the [issue #72](https://github.com/mewhhaha/scriptw/issues/72) change, the compiler stamps each key once per literal to find duplicates. It reuses scratch arrays for field definitions and scalar locals. The projection budget allows 2,048 fields, 8,192 operations to walk initializers and 16,384 field comparisons per candidate. Introducing extra locals still has a 1,024-slot budget. Wider shapes can use the compact record representation without projection.

A standalone script consisting only of local scalar operations and literal records cannot install an inherited setter. In this narrow case the compiler can also project a discarded assignment immediately after initialization. This proof excludes modules, embedded programs, calls, escaping objects and computed assignments. The assignment must use a constant or local value and a new named field other than `__proto__`. Further work could use a runtime prototype guard for more general programs at the cost of a fallback and larger code.

## Results

[Raw samples](record-widths.json.xz) compare the indexed reader build (`combined`, ca7d28bc1) with the new optimizer (`wide`) on Linux x64 CPU 6. Each batch builds 60,000 records and sums the first and last fields. Width includes the final field, defined in the literal or assigned immediately afterward. All cases returned 3,599,940,000 per batch on native, portable WASI and Node.

Each cell shows before → after. Fresh timings are median native child CPU for seven launches after a warmup. Warm timings are median wall time per batch over four processes using kernel timestamped output markers around three batches after one warmup. Build time is median wall time for three CLI builds to Wasm. Separate counter-instrumented Wasm runs tracked allocator entries and collections. Times are milliseconds. Small timing differences on the shared machine are inconclusive.

| Width and form | Allocations | Wasm bytes | Build ms | Fresh ms | Warm ms |
| --- | ---: | ---: | ---: | ---: | ---: |
| 15 literal | 353 → 353 | 122,072 → 122,072 | 16.20 → 11.98 | 0.74 → 0.73 | 1.11 → 0.69 |
| 15 append | 120,353 → 353 | 129,943 → 122,072 | 20.56 → 14.03 | 12.13 → 0.77 | 17.67 → 0.55 |
| 16 literal | 353 → 353 | 122,090 → 122,090 | 20.36 → 11.42 | 0.74 → 0.75 | 0.56 → 0.76 |
| 16 append | 120,353 → 353 | 130,010 → 122,090 | 11.69 → 6.94 | 11.99 → 0.82 | 19.64 → 0.67 |
| 17 literal | 300,353 → 353 | 128,780 → 122,108 | 9.61 → 13.60 | 58.86 → 0.74 | 92.28 → 0.81 |
| 17 append | 120,353 → 353 | 130,077 → 122,108 | 6.26 → 6.60 | 11.86 → 0.80 | 13.11 → 0.61 |
| 31 literal | 300,353 → 353 | 129,551 → 122,360 | 13.43 → 7.89 | 90.14 → 0.93 | 137.85 → 1.07 |
| 31 append | 300,353 → 353 | 129,582 → 122,360 | 13.87 → 6.82 | 89.98 → 0.96 | 154.19 → 1.28 |
| 32 literal | 300,353 → 353 | 129,606 → 122,378 | 10.11 → 8.66 | 98.37 → 0.92 | 138.86 → 0.84 |
| 32 append | 300,353 → 353 | 129,637 → 122,378 | 6.97 → 8.91 | 97.84 → 0.92 | 146.32 → 1.05 |
| 33 literal | 360,353 → 353 | 129,661 → 122,396 | 9.33 → 10.93 | 111.70 → 0.91 | 215.51 → 0.83 |
| 33 append | 360,353 → 353 | 129,692 → 122,396 | 9.06 → 5.32 | 118.31 → 0.91 | 183.83 → 1.14 |
| 64 literal | 360,353 → 353 | 131,366 → 122,954 | 17.74 → 12.35 | 184.17 → 1.25 | 301.76 → 1.32 |
| 64 append | 360,353 → 353 | 131,397 → 122,954 | 12.13 → 6.09 | 183.82 → 1.23 | 279.09 → 1.76 |
| 128 literal | 420,353 → 353 | 134,886 → 124,106 | 16.08 → 6.34 | 344.62 → 1.79 | 582.11 → 2.78 |
| 128 append | 420,353 → 353 | 134,917 → 124,106 | 9.01 → 9.98 | 348.69 → 1.73 | 527.38 → 3.47 |

On December 17, 2026 the following pinned x64 wtime-aot subset ran 64 files with 128 passed, 0 failed and 0 unsupported executions.

```sh
python3 -Bu scripts/run_test262.py --paths language/expressions/object/__proto__-duplicate-computed.js,language/expressions/object/__proto__-duplicate.js,language/expressions/object/__proto__-poisoned-object-prototype.js,language/expressions/object/computed-property-evaluation-order.js,language/expressions/object/computed-property-name-topropertykey-before-value-evaluation.js,built-ins/Object/keys --both-modes --runner wtime-aot --jobs 1 --timeout 60 --json build/opt/peers/width262.json
```
