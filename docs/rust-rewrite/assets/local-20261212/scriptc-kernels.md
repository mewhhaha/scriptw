# Scriptw and Scriptc on wtime AOT

12 December 2026 · AMD Ryzen 7 7800X3D · CPU 3 · wtime `dd42e745` · Speed compilation

Scriptc 0.5.2 targeted WASI Preview 1 with `@scriptc/runtime-wasm32-wasi` 0.5.2. Scriptw used its release build and native-only precompiled embedding images. Both ran in the same Rust process harness with precompiled modules. Node.js v26.15.0 checked the JavaScript outputs. The Scriptc source supplied `print` via `console.log(String(value))`.

[Raw nanosecond samples, hashes, source, diagnostics and harness](scriptc-kernels.json.xz)

**Use the variable cases to compare runtime work.** Scriptw folded every fixed kernel into a single call that prints the precomputed result. All 17 fixed Wasm modules were 198–207 bytes, with no loop or shared runtime. Their execution timings measure the cost of returning that result. Compilation time is outside all three timing boundaries.

![Scriptc time divided by Scriptw time, by kernel and measurement boundary](scriptc-kernels.svg)

Each timing cell reports how many cases Scriptw won and the geometric mean of Scriptc time divided by Scriptw time. Ratios above 1× favor Scriptw. A win counts any lower median, with no significance threshold.

| Group | Paired | Fresh process | Fresh tenant | Execution |
| --- | ---: | ---: | ---: | ---: |
| Fixed trip counts | 17/17 | 14 wins · 1.19× | 17 wins · 11.5× | 17 wins · 449× |
| Variable trip counts | 17/17 | 1 win · 0.68× | 11 wins · 1.16× | 12 wins · 2.03× |
| Edge workloads | 5/6 | 0 wins · 0.68× | 5 wins · 1.78× | 5 wins · 2.58× |
| Startup | 1/1 | 0 wins · 0.98× | 1 win · 3.22× | 1 win · 96.1× |

Scriptc reported SC2020 for `visible.slice(0, query.limit)` in `edge-nested-result` because the end argument had an unknown type. Its module failed during execution. This case has no timing ratio.

## Timing boundaries

The fresh process measurement spans launch through exit and output capture with a warm filesystem cache. It uses the median of 30 launches after four warmups. A fresh tenant starts with loaded code and includes state creation, a new Store, import binding, instantiation and execution. Execution starts at guest entry. Each loaded result is the median of eight process medians, with 21 fresh instances after ten warmups per process. Cases and actors rotated across rounds. Every timed call and warmup checked stdout. Loaded timers exclude the final output comparison.

Variable cases add `Date.now() % 16` to a loop bound and print that increment. Node supplied exact outputs for all 16 alternatives. The actors sampled the clock independently. Their inputs can differ by up to 15 iterations. Fixed and variable cases are reported separately.

## Fixed trip counts

| Case | Process Scriptw (ms) | Scriptc (ms) | Tenant Scriptw (µs) | Scriptc (µs) | Entry Scriptw (µs) | Scriptc (µs) |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| dynamic-string-4096 | 3.146 | 2.947 | 23.770 | 212.934 | 0.455 | 179.529 |
| folded-string-4096 | 2.712 | 3.238 | 24.820 | 369.628 | 0.455 | 336.523 |
| integer | 2.863 | 2.971 | 25.549 | 84.780 | 0.475 | 53.490 |
| join-1024 | 2.862 | 3.334 | 25.605 | 350.138 | 0.510 | 311.928 |
| join-4096 | 3.098 | 4.246 | 24.134 | 1139.199 | 0.475 | 1096.935 |
| join-empty-1024 | 2.847 | 2.928 | 25.380 | 223.539 | 0.535 | 179.784 |
| join-mixed-1024 | 2.950 | 3.219 | 25.770 | 258.854 | 0.560 | 218.619 |
| join-singleton-1024 | 3.091 | 2.905 | 23.015 | 119.694 | 0.490 | 85.720 |
| join-small-1024 | 2.839 | 2.945 | 23.840 | 129.130 | 0.560 | 98.960 |
| numeric-loop-10000 | 3.021 | 2.906 | 24.795 | 90.825 | 0.570 | 59.150 |
| numeric-loop-50000 | 2.837 | 2.893 | 25.725 | 133.815 | 0.550 | 100.965 |
| objects | 2.744 | 3.258 | 24.029 | 378.048 | 0.560 | 336.118 |
| retained-objects | 3.335 | 19.115 | 24.155 | 19572.453 | 0.500 | 19485.184 |
| sort-reverse-128 | 3.088 | 3.334 | 25.235 | 141.364 | 0.525 | 103.044 |
| sort-reverse-512 | 3.091 | 3.358 | 24.744 | 230.094 | 0.495 | 192.379 |
| sort-sorted-512 | 2.881 | 3.175 | 24.410 | 268.358 | 0.550 | 227.594 |
| to-sorted-512 | 2.926 | 3.250 | 24.100 | 256.553 | 0.465 | 212.844 |

## Variable trip counts

| Case | Process Scriptw (ms) | Scriptc (ms) | Tenant Scriptw (µs) | Scriptc (µs) | Entry Scriptw (µs) | Scriptc (µs) |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| dynamic-string-4096 | 5.247 | 3.036 | 263.858 | 223.454 | 153.059 | 188.574 |
| folded-string-4096 | 4.908 | 3.342 | 184.164 | 381.308 | 70.055 | 345.448 |
| integer | 5.490 | 2.855 | 555.887 | 97.504 | 441.652 | 66.675 |
| join-1024 | 4.836 | 3.033 | 180.559 | 387.333 | 67.414 | 338.148 |
| join-4096 | 5.365 | 4.184 | 261.104 | 1166.174 | 155.260 | 1106.049 |
| join-empty-1024 | 4.881 | 3.137 | 211.289 | 227.763 | 93.200 | 176.924 |
| join-mixed-1024 | 5.356 | 3.242 | 196.399 | 282.049 | 86.219 | 234.339 |
| join-singleton-1024 | 5.216 | 3.065 | 210.578 | 125.559 | 95.615 | 90.989 |
| join-small-1024 | 5.098 | 3.049 | 222.388 | 130.994 | 104.855 | 92.975 |
| numeric-loop-10000 | 5.114 | 2.985 | 227.969 | 106.734 | 111.609 | 74.764 |
| numeric-loop-50000 | 5.290 | 3.048 | 590.157 | 140.519 | 465.838 | 109.899 |
| objects | 5.048 | 3.316 | 182.499 | 429.783 | 69.570 | 378.673 |
| retained-objects | 7.457 | 20.025 | 2548.241 | 19089.496 | 2422.747 | 19011.466 |
| sort-reverse-128 | 5.220 | 3.259 | 148.424 | 162.689 | 36.480 | 110.370 |
| sort-reverse-512 | 4.833 | 3.489 | 168.184 | 277.203 | 51.370 | 226.229 |
| sort-sorted-512 | 4.725 | 3.088 | 162.914 | 249.184 | 51.215 | 195.064 |
| to-sorted-512 | 4.845 | 3.244 | 182.259 | 274.058 | 67.325 | 224.143 |

## Edge workloads

| Case | Process Scriptw (ms) | Scriptc (ms) | Tenant Scriptw (µs) | Scriptc (µs) | Entry Scriptw (µs) | Scriptc (µs) |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| edge-html | 5.491 | 3.815 | 594.762 | 847.535 | 470.772 | 797.800 |
| edge-json-api | 5.339 | 3.605 | 348.723 | 605.611 | 226.534 | 560.192 |
| edge-middleware | 5.517 | 3.827 | 256.679 | 377.018 | 138.664 | 341.843 |
| edge-query | 5.391 | 3.672 | 408.523 | 957.654 | 293.018 | 895.480 |
| edge-router | 4.934 | 3.175 | 244.569 | 510.233 | 128.405 | 464.678 |

## Startup

| Case | Process Scriptw (ms) | Scriptc (ms) | Tenant Scriptw (µs) | Scriptc (µs) | Entry Scriptw (µs) | Scriptc (µs) |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| startup | 2.844 | 2.788 | 24.950 | 80.439 | 0.505 | 48.529 |

## Portable Wasm bytes

Scriptw emits a program and, when needed, a shared runtime of 11,725,666 bytes. All sidecars had the same SHA-256 digest. The single-program total charges the full runtime once. Each Scriptc module includes its linked runtime and needs a WASI host. Both sides exclude host binaries. Portable Wasm was emitted separately from the native-only Scriptw images used for timing.

| Case | Scriptw program | Scriptw with runtime | Scriptc WASI |
| --- | ---: | ---: | ---: |
| dynamic-string-4096 | 202 | 202 | 318,641 |
| folded-string-4096 | 202 | 202 | 319,862 |
| integer | 206 | 206 | 318,415 |
| join-1024 | 202 | 202 | 497,248 |
| join-4096 | 202 | 202 | 497,248 |
| join-empty-1024 | 198 | 198 | 506,093 |
| join-mixed-1024 | 201 | 201 | 506,828 |
| join-singleton-1024 | 201 | 201 | 320,530 |
| join-small-1024 | 201 | 201 | 321,886 |
| numeric-loop-10000 | 206 | 206 | 318,391 |
| numeric-loop-50000 | 207 | 207 | 318,391 |
| objects | 203 | 203 | 515,027 |
| retained-objects | 206 | 206 | 530,102 |
| sort-reverse-128 | 203 | 203 | 526,120 |
| sort-reverse-512 | 205 | 205 | 526,116 |
| sort-sorted-512 | 205 | 205 | 526,123 |
| to-sorted-512 | 205 | 205 | 526,607 |
| **Fixed trip counts total** | **3,455** | **3,455** | **7,393,628** |
| vary-dynamic-string-4096 | 19,294 | 11,744,960 | 319,618 |
| vary-folded-string-4096 | 17,565 | 11,743,231 | 320,348 |
| vary-integer | 19,164 | 11,744,830 | 318,864 |
| vary-join-1024 | 23,244 | 11,748,910 | 556,224 |
| vary-join-4096 | 23,244 | 11,748,910 | 556,224 |
| vary-join-empty-1024 | 22,158 | 11,747,824 | 565,118 |
| vary-join-mixed-1024 | 24,437 | 11,750,103 | 566,644 |
| vary-join-singleton-1024 | 22,250 | 11,747,916 | 320,993 |
| vary-join-small-1024 | 22,389 | 11,748,055 | 322,363 |
| vary-numeric-loop-10000 | 16,935 | 11,742,601 | 318,987 |
| vary-numeric-loop-50000 | 16,935 | 11,742,601 | 318,987 |
| vary-objects | 27,306 | 11,752,972 | 575,113 |
| vary-retained-objects | 27,288 | 11,752,954 | 589,053 |
| vary-sort-reverse-128 | 24,681 | 11,750,347 | 585,082 |
| vary-sort-reverse-512 | 24,681 | 11,750,347 | 585,082 |
| vary-sort-sorted-512 | 24,425 | 11,750,091 | 585,114 |
| vary-to-sorted-512 | 26,181 | 11,751,847 | 585,567 |
| **Variable trip counts total** | **382,177** | **12,107,843** | **7,989,381** |
| edge-html | 52,778 | 11,778,444 | 587,231 |
| edge-json-api | 68,276 | 11,793,942 | 605,493 |
| edge-middleware | 53,237 | 11,778,903 | 630,598 |
| edge-query | 62,083 | 11,787,749 | 706,575 |
| edge-router | 56,963 | 11,782,629 | 587,867 |
| **Edge workloads total** | **293,337** | **12,019,003** | **3,117,764** |
| startup | 215 | 215 | 304,825 |

Size totals include only cases with matching outputs and count a shared runtime once per group. Scriptc totals sum the separate WASI modules. The Scriptw totals reflect the default `build wasm` output. Scriptw also offers a self-contained `build wasi` mode outside this comparison. Individual artifacts and hashes for every attempted case are in the raw data.
