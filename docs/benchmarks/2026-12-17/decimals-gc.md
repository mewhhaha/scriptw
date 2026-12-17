# Decimal conversion and garbage collection

Over 81 rotated rounds, the combined change reduced median process CPU per 64 requests by **4.9% on router** and **3.1% on middleware** against 2693caf70. We used the same shared Ryzen 7 7800X3D Linux x64 host on December 17, 2026. The [measurements](decimals-gc.json.xz) include compiler hashes, all six handlers, diagnostic probes and sample counts.

| Handler | Before | GC only | Decimal cache only | Combined | 95% combined / before |
| --- | ---: | ---: | ---: | ---: | ---: |
| Router | 26.29 | 27.72 | 26.04 | 25.01 | 0.922–0.985 |
| Middleware | 18.55 | 18.62 | 18.04 | 17.97 | 0.954–0.987 |

Values are µs per batch, including startup, output, 50 warmup batches and 3,000 timed batches. We rotated the four executables on CPU 6 after two discarded rounds and reversed order every four rounds. The archive labels them cb2, nggc, ngnum and ng5 respectively. Retired user instructions fell from 279,487 to 264,651 on router and 194,415 to 186,393 on middleware. The isolated GC build was slower on router. The estimates for the two changes do not add up independently.

## Profile

The [callback study](callback-fields.md) measured number conversion at 7.49% of router samples and GC at 6.43%. Middleware spent 3.48% and 7.37% respectively. Disassembly showed the number helper included the short string pool lookup. A separate decimal helper also serves JSON. In disposable builds, pre-rendering repeated integers saved about 2.4% on both workloads. Deferring loop collection grew the heap and cost about 47% more CPU. The first implementation kept a second pool of decimal bytes and regressed router by 3% in a short comparison. We dropped it.

The final 2 KiB cache checks the full binary64 key and reuses strings from the immutable pool. Heap strings bypass insertion. Short decimal calls per batch fell from 63 to 7 on router and 30 to 4 on middleware. The collector reads mark, size and flags together to detect runs of dead small blocks. Large buffers retain their separate reuse policy. The collection rate held at 10 and 7 per thousand batches. Number conversion and GC respectively accounted for 1.84% and 6.16% of router samples after the change, and 0.96% and 6.94% on middleware.

## Controls

We repeated the [profile, six-handler and peer commands](callback-fields.md#reproducing-the-comparisons) using the new compiler and baseline 2693caf70, with the six-handler run on CPU 0. There, router fell from 27.96 to 26.56 µs (95% ratio interval 0.932–0.971). Middleware rose from 17.52 to 18.13 µs (0.982–1.075), so its gain did not replicate conclusively. All six handlers matched Node on eight seeds and the timed outputs. Intervals use 3,000 paired bootstrap resamples.

| Median warm wall µs | Before | After | Node 26.15.0 | Porffor Alpha 28 | vs before | vs Node | vs Porffor |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Router | 32.4 | 29.8 | 32.2 | 45.0 | 0.854–1.053 | 0.860–1.128 | 0.604–0.749 |
| Middleware | 21.4 | 20.8 | 15.0 | 38.4 | 0.885–1.263 | 1.165–1.718 | 0.488–0.672 |

Only the Porffor comparisons established a lead. Router's interval against Node includes parity.

All 345 differential checks and nine GC loop tests passed, including repeated decimal collisions across collections on native and portable hosts. The embedding, linker, CLI, runtime library, Wasm effects and UTF-8 suites passed. On December 17, 2026 the following pinned Test262 subset on wtime-aot x64 passed 843 executions across 422 files with 0 failures and 0 unsupported.

```sh
python3 -Bu scripts/run_test262.py --paths built-ins/Number/prototype/toString,built-ins/Number/prototype/toFixed,built-ins/Number/prototype/toExponential,built-ins/Number/prototype/toPrecision,built-ins/JSON/stringify,built-ins/WeakMap,built-ins/WeakRef,built-ins/FinalizationRegistry --both-modes --runner wtime-aot --jobs 4 --timeout 60 --json build/opt/peers/ng262.json
```
