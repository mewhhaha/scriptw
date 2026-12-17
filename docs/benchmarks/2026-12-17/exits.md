# Outlining the Suspense case in `ya`

**workerd spent 51.0% less time optimizing `ya` in the first ten storefront responses.** This is a compilation result. We could not establish a general improvement in request latency.

![Median traced optimization duration of the renderer and its helpers](exits.svg)

## Which exits are real?

The [first outlining pass](outlined-worker.md) left one large React Suspense case in `ya` because its generated Wasm could jump out of the surrounding switch. Each of three `finally` blocks checked both the switch and a local label. The source only has one labeled break and it stays inside the case. The compiler had generated five impossible jumps.

We counted transfers on temporary instrumented copies of the DD Worker. Each run served 12 Flight and 12 HTML responses checked against Node. The two modified workloads exercise code the normal route never reaches.

| HTML workload | Case entries | Jumps outside case | Local labeled breaks | Returns from case |
| --- | ---: | ---: | ---: | ---: |
| Original product page | 0 | 0 | 0 | 0 |
| Page wrapped in Suspense | 12 | 0 | 0 | 12 |
| 32 resolved Suspense boundaries alongside the page | 384 | 0 | 384 | 384 |

The [lowering change](https://github.com/mewhhaha/scriptw/commit/ebf8ccb75) records the actual break and continue targets crossing each cleanup, including jumps forwarded from inner cleanups. This proof applies even on paths absent from the profile. The existing outliner can then move the whole case. Genuine jumps outside an arm still prevent extraction. There is no new runtime protocol for passing modified locals back to a caller.

## Compilation cost

The original page's `ya` body fell from 24,920 to 16,503 Wasm bytes. Its new helper occupies 7,982 bytes. Total split Wasm fell from 5,274,017 to 5,258,264 bytes across the application. The compiler also outlined the corresponding case in `rr`, which was never called here.

We compared the preceding build (`previous`), a control with the redundant jumps removed and the two new cases kept inline (`intermediate`), and the final compiler (`split`). The control's `ya` body was 24,595 bytes. Separating this change from outlining matters because lowering affects other functions too.

| Matched compilation traces | Before | Prune only | Prune and outline | Paired change vs before (95% interval) |
| --- | ---: | ---: | ---: | ---: |
| [Storefront, 10 responses](exits-normal.json.xz), 18 trials | 60.71 ms | 55.69 ms | 28.11 ms | −51.0% (−61.0 to −33.8%) |
| [32 boundaries, 10 responses](exits-resolved.json.xz), 12 trials | 92.24 ms | 81.63 ms | 50.05 ms | −40.6% (−57.0 to −32.7%) |
| [32 boundaries, 120 responses](exits-long.json.xz), 12 trials | 63.77 ms | — | 40.07 ms | −41.4% (−43.5 to −34.3%) |

Against pruning alone, outlining reduced the first row's duration by 48.1% (−53.8 to −41.9%). The helper never reached the optimizing tier in the ten-response traces. It did in all 12 longer stress traces. Including it reduced optimized machine code from 72,100 to 68,892 bytes in that run.

The table reports the median of summed TurboFan compilation durations for `ya` and all its helpers per process. These workerd events can overlap and include scheduling delays. They measure host optimization of emitted Wasm. They cannot be treated as process CPU or time saved on the critical path. Compare builds within each row because processor load varied between experiments.

## Runtime checks

The initial uninstrumented comparison rotated fresh processes through each position. On the original route, process CPU changed by −6.3% over ten responses (−13.5 to +4.1%) and +2.5% over 120 (−4.8 to +7.4%). The final 24 HTML responses showed a possible regression of 7.3% (+0.1 to +16.7%). Flight was also up 6.5% despite never entering `ya`.

We repeated the comparison by rotating live Workers after every Flight/HTML pair. Each had its own heap and connection. The warm window below excludes 36 pairs and covers the next 54. Each row has 12 trials. The process CPU clock includes background work between requests.

| Warm CPU | vs before (95% interval) | vs pruning alone (95% interval) |
| --- | ---: | ---: |
| [Storefront on CPU 3](exits-warm-normal.json.xz) | +0.16% (−0.56 to +2.44%) | +0.59% (+0.09 to +1.68%) |
| [Storefront on CPU 6](exits-repeat-normal.json.xz) | −0.02% (−2.07 to +0.88%) | +0.93% (−0.35 to +2.35%) |
| [32 boundaries on CPU 3](exits-warm-resolved.json.xz) | −0.21% (−2.13 to +0.47%) | −0.66% (−2.17 to +0.85%) |

The larger regression did not repeat. A small warm cost relative to the inline control remains possible. All 33,120 timed HTTP responses passed the Node reference checks. The change is worth keeping for lower compilation cost. The [next profile](resume.md) identified the async React Router handler as the largest remaining early compilation cost. A general mechanism for outlining genuine outward branches would require identifying and restoring live locals on each exit. These results provide no estimate of the benefit of that larger change.

The [profiles and native summary](exits-profiles.json.xz) include the independent wtime-aot check. All 960 embedded responses matched. On the original route, median warm HTML CPU went from 9.311 to 9.180 ms and Flight from 2.534 to 2.575 ms. Median CPU over three builds went from 212.8 to 212.4 ms for JavaScript to Wasm and from 1,104.8 to 1,103.5 ms including native precompilation. These are cross-checks on one host.

## Reproduction

Use the [storefront setup](split.md#reproduction), Node 26.15.0, workerd 2026-12-16 and WABT. The measurements used a shared Linux x64 Ryzen 7 7800X3D on December 17, 2026. Changes are medians of within-trial ratios with 5,000 bootstrap resamples and seed 42. Each archive identifies the build by module hashes. The recorded checkout was `6f103c486` with the candidate changes applied. All builds report preview 4.

Build `6f103c486` and `ebf8ccb75` with `./build.sh --jobs 1` in separate checkouts. Set `prev` to the former CLI and run the measurements from the latter. For `control`, use a third copy of the candidate. Add `&& at-scope.start < 7800` to the branch size check in `src/outline.goose` before building it. This temporary upper bound held just the two additional arms inline in the original workload. The control had 42 helpers and the candidate had 44.

For the stress variants, use separate copies of the DD build. In each copy's `examples/vite-react-router-rsc/dist/vite-react-router-rsc/worker.js`, replace the single `(0,Oa.jsx)(qr,{getPayload:t})` passed to the HTML renderer. For the wrapped page use the first expression below. For the 32-boundary workload use the second. Both Node and Scriptw consume the same modified source.

```js
(0,Oa.jsx)(Symbol.for(`react.suspense`),{fallback:null,children:(0,Oa.jsx)(qr,{getPayload:t})})
[(0,Oa.jsx)(qr,{getPayload:t}),...Array.from({length:32},(_,i)=>(0,Oa.jsx)(Symbol.for(`react.suspense`),{fallback:null,children:"ok"},i))]
```

```bash
common=(--dd ../dd --workerd "$w/node_modules/.bin/workerd")
bench=("${common[@]}" --previous "$prev" --default-only --no-threads)
tiers=(python3 -Bu tests/bench_worker_tiers.py "${bench[@]}" --intermediate "$control")
taskset -c 3 "${tiers[@]}" --trials 18 --compile-trials 18 --pairs 60 --json build/normal.json
taskset -c 3 "${tiers[@]}" --trials 12 --interleave --pairs 90 --json build/warm.json
taskset -c 3 python3 -Bu tests/profile_worker_functions.py "${common[@]}" --compiler "$prev" \
  --pairs 12 --trials 1 --exits '8#1494' --json build/branches.json
taskset -c 6 python3 -Bu tests/test_react.py --dd ../dd --previous "$prev" --rounds 120 --build-rounds 3
reports=docs/benchmarks/2026-12-17
python3 scripts/report_worker_tiers.py "$reports/exits-normal.json.xz" --reference previous/default --function '8#1494'
python3 scripts/report_worker_tiers.py "$reports/exits-warm-normal.json.xz" --reference previous/default --skip-pairs 36 --at 108
```

Repeat the warm comparison on CPU 6. For 32 boundaries, switch the DD path, use 12 trials for both commands and profile `8#1495`. For the long trace on CPU 6, omit `--intermediate` and use `--trials 12 --compile-trials 12 --trace-pairs 60 --pairs 60 --interleave`. Sum durations for `8#1495` and the candidate's `8#3147` before pairing. The other helpers had no optimization events. Check the symbol mapping before comparing indices across builds.

The profiler identifies sites by line number in the function body of the original flat WABT disassembly. On the original page, the case begins at line 5652. The three outward branches target line 5320. In the 32-boundary variant those numbers are 5721 and 5389. Profile the new helper with `--exits '8#3146'` on the original or wrapped page and `--exits '8#3147'` on the resolved variant.

All 349 differential and related checks passed with the Node 24.19.0 oracle, including nested labeled jumps through iterator cleanup and finally blocks. The CLI, embedding, GC, linker, UTF-8, runtime library and Wasm effects checks passed. On December 17, 2026 the following [pinned Test262 subset](https://github.com/tc39/test262/tree/61dc4de40b466df629a796773055b825e7a9e8fe) passed 4,979 executions across 2,561 files in both applicable modes under wtime-aot x64 baseline, with zero failures and zero unsupported cases.

```bash
mkdir -p build/opt/exits
paths=language/statements/try,language/statements/switch,language/statements/break,language/statements/continue,language/statements/labeled,language/statements/return,language/statements/for-of,language/statements/for-await-of,language/statements/using,language/statements/await-using
taskset -c 2,4,5,7 python3 -Bu scripts/run_test262.py --paths "$paths" --both-modes --runner wtime-aot --jobs 4 --timeout 60 --json build/opt/exits/262.json
```
