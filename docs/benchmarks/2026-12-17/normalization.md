# TextDecoder normalization and byte order marks

**Keep the BOM check.** Repeating input normalization and checking for a byte order mark (BOM) each cost about 6 µs per 142 decodes in workerd. Avoiding both saved 11.8 µs in a controlled replay, about 0.17% of the storefront’s 7.15 ms warm HTML CPU. The prototype that removed only the repeated normalization increased full-session CPU by about 1%.

![Paired CPU reduction when skipping checks in one Wasm instance](normalization.svg)

The [whole-Worker profile](render.md) ranks the remaining CPU and allocation costs and measures a faster byte search in the Flight row parser.

## What ran

The [branch profiler](../../../tests/profile_decoder_inputs.py) instruments a temporary copy of DD’s web runtime. It counts calls in generated Wasm during a separate, untimed run. Three initialization calls verify that it can detect a stripped BOM, an ignored BOM and conversion from a backing buffer. The [profile](normalization-profile.json.xz) stores initialization separately. Counts were identical across 20 Flight and HTML pairs.

| Operation per response | Flight | HTML |
| --- | ---: | ---: |
| All calls to `toUint8Array` | 7 | 308 |
| `TextDecoder.decode` calls | 0 | 147 |
| First normalization returned the original value | 0 | 147 |
| Repeated normalizations inside `utf8Decode` from `TextDecoder` | 0 | 147 |
| Other calls to `utf8Decode` | 1 | 2 |
| BOM checks that reached the first byte | 0 | 142 |
| First byte matched `EF` | 0 | 0 |
| BOMs removed | 0 | 0 |

All 149 HTML calls to `utf8Decode` got their input back unchanged from `toUint8Array`. The repeated checks cost dispatch and a type test. They allocated no replacement views on this path. All 147 outer calls had BOM handling enabled. Five inputs were shorter than three bytes. The other 142 failed the first byte comparison, so no second or third byte was read. The [earlier replay](views.md) covers 142 ordinary nonfatal decodes. It does not represent every call to the outer decoder.

## Isolating the costs

The [replay](../../../tests/bench_utf8_views.py) uses the recorded lengths and address residues with synthetic, BOM-free payloads. Four modes rotate in a single Wasm instance, using equal-length paths to set the switches once per render. This keeps the code, heap and host constant. Each mode checks the full concatenated result before timing. Each of 96 measured batches contains 12 HTTP requests or 32 native calls per mode. Eight warmup batches precede measurement.

The table shows paired changes in process CPU relative to both checks enabled. Negative means faster. Intervals use 5,000 bootstrap resamples of batch ratios with seed 42. The switch overhead is present in the reference too. Omission estimates the cost on known inputs, without establishing that removal would be correct generally.

| Host and adapter | Repeat normalization off | BOM detection off | Both off |
| --- | ---: | ---: | ---: |
| workerd, original | −3.32% (−4.17 to −2.35%) | −3.81% (−5.15 to −3.14%) | −7.03% (−7.85 to −6.49%) |
| workerd, existing view | −3.94% | −4.05% | −8.06% |
| workerd, buffer range | −3.76% | −3.95% | −7.25% |
| Native x64, original | −7.08% (−8.95 to −2.31%) | −6.06% (−7.28 to −5.31%) | −15.08% (−23.02 to −12.96%) |
| Native x64, existing view | −10.16% | −9.02% | −16.97% |
| Native x64, buffer range | −7.46% | −8.22% | −16.87% |

For the original adapter, workerd used 172.3 µs per replay with both checks on. The paired median CPU savings were 5.84 µs for normalization and 6.49 µs for BOM detection. A separate 72-batch run prefixed all 142 inputs with `EF BB BF` while keeping the decoded payload constant. Actual BOM removal, including subview creation, cost 10.71% more workerd CPU and 25.23% more native CPU than the BOM-free case. The storefront never paid this removal cost.

## React Worker results

The single-normalization experiment calls a helper that accepts the normalized view. Other callers still normalize. A detected BOM takes the original path because a custom `subarray` can return a different type. The second experiment omits BOM handling only in a diagnostic copy. The compiler and production runtime remain unchanged.

Each comparison rotated three processes after each Flight and HTML pair for 12 trials of 120 pairs on a single logical CPU. Warm HTML excludes the first 60 pairs. All 17,280 timed responses matched the Node reference. Percentages use median paired trial ratios.

| Diagnostic vs its unmodified adapter | Warm HTML CPU | Full session CPU |
| --- | ---: | ---: |
| [Original, normalize once](normalization-original.json.xz) | +0.87% (−0.03 to +2.15%) | +1.14% (+0.93 to +1.58%) |
| [Original, omit BOM detection](normalization-original.json.xz) | +0.63% (−0.33 to +2.16%) | −0.01% (−0.28 to +0.34%) |
| [Existing view, normalize once](normalization-view.json.xz) | +1.41% (−0.17 to +1.89%) | +1.08% (+0.68 to +1.52%) |
| [Existing view, omit BOM detection](normalization-view.json.xz) | +0.09% (−0.37 to +1.39%) | +0.34% (−0.29 to +1.33%) |

The extra helper added 481 bytes to the original split package. Flight CPU also moved despite zero outer decoder calls. The experiment changes generated code and the path other callers take, so the session regression cannot be assigned to a single type test. No production fast path was enabled.

**Near term**, keep the existing normalization and BOM policy. The measured savings are small and the helper adds code. **Longer term**, if a workload spends more time decoding, test a Wasm entry point that checks the BOM on the private snapshot during ordinary decoding. It would have to preserve `ignoreBOM`, fatal errors, validation and observable JavaScript behavior. That is a larger integration change with unmeasured benefits. For this storefront the BOM-only saving is likely below 0.1% of warm HTML CPU.

## Reproduction

Measured on December 17, 2026 on a shared Linux x64 Ryzen 7 7800X3D. Use the [storefront setup](split.md#reproduction), Node 26.15.0, workerd 2026-12-16 and WABT. The compiler is `6f5a6d84e`. The [profile archive](normalization-profile.json.xz) contains branch counts, single-instance runs under `control` and separate builds under `final`. Keys `previous`, `intermediate`, `split` and `both` mean baseline, single normalization, omitted BOM detection and both changes. Separate builds include a direct decoder loop and a BOM on every input.

```bash
./build.sh --jobs 1
source build/toolchain.env
common=(--dd ../dd --workerd "$w/node_modules/.bin/workerd")
taskset -c 4 python3 -Bu tests/profile_decoder_inputs.py "${common[@]}" --pairs 20 --json build/counts.json
focus=(python3 -Bu tests/bench_utf8_views.py --dd ../dd --profile docs/benchmarks/2026-12-17/views-original-profile.json.xz)
for mode in view original range; do
  for run in control final; do
    opts=(--trials 72)
    if [[ "$run" == control ]]; then opts=(--trials 96 --same-module); fi
    taskset -c 6 "${focus[@]}" --decoder-inputs "$mode" "${opts[@]}" --workerd "$w/node_modules/.bin/workerd" --json "build/$run-worker-$mode.json"
    taskset -c 6 "${focus[@]}" --decoder-inputs "$mode" "${opts[@]}" --aot "$WTIME_AOT_BIN" --json "build/$run-native-$mode.json"
  done
done
bench=(python3 -Bu tests/bench_worker_tiers.py "${common[@]}" --default-only --interleave --no-threads --trials 12 --pairs 120)
taskset -c 3 "${bench[@]}" --decoder-inputs view --json build/view.json
taskset -c 5 "${bench[@]}" --decoder-inputs original --json build/original.json
```

On both native and portable WASI, the original and single-normalization versions passed spot checks with BOMs, `ignoreBOM`, malformed input, non-byte views and a custom `subarray`. Skipping BOM detection retained an unwanted U+FEFF on prefixed inputs. That diagnostic is unsuitable for normal decoding.
