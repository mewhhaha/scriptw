# Guarded numeric loops

[Samples, source and controls](numeric.json.xz) compare the release build at 51c475fec (`wide`) with typed loops (`unboxed`). Linux x64, Ryzen 7 7800X3D, CPU 6, wtime-aot v0.14.0, Node 26.15.0 with disk compile cache off, Porffor alpha 28 native with Clang 23.1.5 and `-j1 -O3`. All results matched Node. The machine was shared. Close results need a dedicated rerun.

| Case | Before ms | After ms | Node ms | Porffor ms | Wasm bytes added |
| --- | ---: | ---: | ---: | ---: | ---: |
| Sum 10M, fresh | 38.822 | 8.642 | 63.351 | 8.309 | 217 |
| Logistic 2.5M, fresh | 19.413 | 4.985 | 43.155 | 5.542 | 268 |
| Xorshift 1M, fresh | 35.537 | 3.128 | 40.140 | 7.733 | 257 |
| Sum 10M, warm | 35.042 | 6.958 | 34.292 | 6.417 | 217 |
| Logistic 2.5M, warm | 14.075 | 3.300 | 3.275 | 3.225 | 268 |
| Xorshift 1M, warm | 31.962 | 1.337 | 1.337 | 4.088 | 257 |

Each fresh median covers 15 process launches including output. Warm medians cover eight processes, each with eight warmup calls, varying seeds and a checked aggregate outside the timed span. The three kernels measured 12, 20 and 40 calls respectively per process with Date.now. Both tests rotated engines and discarded the first round. Warm sum still trails Porffor. Logistic and xorshift are close to Node.

## Scope of the proof

Run `build/bin/scriptw build wasi --explain program.js -o program.wasm` to get JSON lines on stderr. Source ranges are half-open byte offsets for lowered classic for loops. Function indices include imports. Offsets start at the first instruction after the local declarations. A successful entry describes only the guarded path. A miss goes through the original JS operations, including coercion, exceptions and any GC checkpoint.

Planning inspects at most 96 IR operations per loop, with the first 16 local slots eligible. Only a side-effect-free comparison, one exit and straight-line updates qualify. Guards check every read before its first definition. All writes reach the latch. A zero-trip exit bypasses writeback. Bitwise bodies require signed inputs that roundtrip exactly. Unsigned shifts can feed another bitwise operation. All other arithmetic uses f64 with canonical NaNs on writeback. Emission checks a scalar instruction allowlist and caps cloned code at 512 bytes per loop and 2,048 per function.

The private pair and all three kernels held steady at 358 allocator entries and zero collections for one and 100,000 trips with a fixed output string. Printing the numerical result can add one allocation. Startup and output remain part of the artifact. The six edge fixtures emitted byte-identical Wasm in both fresh and warm forms.

Across the controls and kernels the pooled median CLI build time rose from 6.92 to 7.57 ms over seven alternating samples per input after one discard on CPU 7. This includes process launch and the larger compiler. It does not isolate planner time. A future pass could remove guards for statically numeric inputs or specialize mixed bitwise and floating-point expressions. Both require more dataflow analysis and tighter growth accounting.

The differential suite passed 332 fixtures. On December 17, 2026 this separate pinned subset ran 387 files on x64 wtime-aot with 762 passed, 0 failed and 0 unsupported executions.

```sh
python3 -Bu scripts/run_test262.py --paths language/statements/for --both-modes --runner wtime-aot --jobs 1 --timeout 60 --json build/opt/peers/number262.json
```
