# Indexed reads inside loops

One Wasm function checks the current array or typed view on every read. Holes, out-of-bounds indices, conversions, proxies, detached or variable buffers, shared buffers and other unsupported fast paths go through ordinary lookup. Both paths use the same code generator for numeric typed loads and NaN canonicalization.

## Focused measurements

The [issue #71](https://github.com/mewhhaha/scriptw/issues/71) experiment varied the receiver, filled 1,024 entries with `i % 97`, then summed the entries with 1,024 passes of a sequential loop. Each run checked the resulting sum including the initial value 7. We pinned CPU 4 on Linux x64 and compared the fe47adc46 compiler with an isolated build adding just this reader. Medians are native child CPU including startup across 24 alternating pairs after two warmup pairs.

| Receiver | Before ms | After ms |
| --- | ---: | ---: |
| Dense array | 16.589 | 10.426 |
| Float64Array | 30.234 | 11.415 |
| Uint32Array | 30.951 | 11.712 |
| Int16Array | 31.123 | 11.614 |
| Uint8Array | 12.802 | 11.324 |

[Control samples](../2026-12-16/control.json.xz) compare the inline bitwise build with the combined build. Each case had one warmup, five fresh or three warm measurements and checked stdout. Of 76 programs, 20 gained the reader. Wasm size grew by up to 339 bytes. The median whole-process CPU ratio across cases was 0.994. The six edge programs each grew by 335–338 bytes. The results support an improvement on indexed loads. They do not establish an overall application speedup.

## Correctness

The differential case exercises 480 combinations plus mutation, resizing and detachment across reads. Both execution paths matched Node. On December 17, 2026 the following pinned x64 wtime-aot subset ran 50 files with 100 passed, 0 failed and 0 unsupported executions.

```sh
python3 -Bu scripts/run_test262.py --paths built-ins/TypedArrayConstructors/internals/Get,built-ins/TypedArray/out-of-bounds-get-and-set.js,language/expressions/property-accessors --both-modes --runner wtime-aot --jobs 1 --timeout 60 --json build/opt/peers/reads262.json
```
