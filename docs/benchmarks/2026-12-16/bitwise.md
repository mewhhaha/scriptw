# Guarded bitwise operations

The [six probes](bitwise.json) compared fe47adc46 with two isolated builds using the same x64 wtime-aot backend. One added checks inside the shared helpers. The second inlined a magnitude check at bitwise sites and omitted the right-hand check for known in-range constants and unsigned shift results. The ordered comparison rejects NaNs and every tagged value. The generic path handles exceptions, BigInts and coercion in operand order.

We kept the inline version. It had the lowest median of the three Scriptw builds in all six rows. The programs still trail Porffor and all three warm loops trail Node.

| Kernel | Stock | Shared | Inline | Node | Porffor | Inline Wasm change |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Mask, fresh | 71.50 | 47.83 | 40.54 | 52.55 | 19.35 | +24 |
| Mask, warm | 63.50 | 47.65 | 31.85 | 1.60 | 13.00 | +24 |
| String hash, fresh | 206.88 | 168.65 | 155.88 | 63.49 | 20.73 | +63 |
| String hash, warm | 179.60 | 147.60 | 137.00 | 6.90 | 12.25 | +63 |
| Uint32 XOR, fresh | 102.86 | 69.61 | 60.78 | 60.16 | 9.71 | +78 |
| Uint32 XOR, warm | 77.75 | 54.15 | 50.65 | 0.90 | 6.30 | +78 |

Medians in milliseconds on CPU 6 of a shared Linux x64 host under heavy load. Fresh results cover 15 rotated launches including output. Warm results cover eight rotated processes with eight warmup invocations and ten timed invocations per process. We discarded one initial round and checked every output against Node 26.15.0 outside the timer. Porffor alpha 28 used native `-j1 -O3` with Clang 23.1.5. Treat small differences as inconclusive. The raw samples include code size and single-build wall times in milliseconds. The isolated compilers used dev builds, so those build times cannot establish a release compiler speedup.

[Separate control runs](control.json.xz) compare the base, inline and combined bitwise plus indexed-read builds on all 76 cases. Median whole-process CPU across five fresh or three warm runs includes startup and printing in both sets. The median inline to base ratio across cases was 0.997. Each module shrank by 15 bytes from simpler shared helpers. None of these 76 inputs exercises the new inline instructions.

The differential matrix checks all six binary operators over 35 values in each argument position, including conversion order and exceptions. All 7,350 outcomes matched Node on both runtimes.

The pinned subset started on December 16 and completed at midnight in Warsaw on December 17, 2026. The x64 wtime-aot runner recorded 217 files, 428 passed, 0 failed and 0 unsupported executions.

```sh
python3 -Bu scripts/run_test262.py --paths language/expressions/bitwise-and,language/expressions/bitwise-or,language/expressions/bitwise-xor,language/expressions/left-shift,language/expressions/right-shift,language/expressions/unsigned-right-shift --both-modes --runner wtime-aot --jobs 1 --timeout 60 --json build/opt/peers/bit262.json
```
