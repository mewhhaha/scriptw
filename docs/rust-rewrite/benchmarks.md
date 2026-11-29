# Benchmark details

This page reports the November 29 measurements for Scriptw `3602c7fdbf51` with wtime `0ba716aef330` on Linux. Each table compares engines measured together on the same workload. The compressed data includes source and executable identities, output checks and individual timings. [Measurement data](assets/local-20261129/measurements.json.xz) · [Reproduction commands](../../CONTRIBUTING.md#benchmark-charts) · [Earlier benchmark campaigns](benchmark-archive.md)

## Native cold start and edge (2026-11-29)

Precompiled Scriptw completed all six edge workloads faster than Node 24 from process launch, with a **4.67× geometric mean speedup**. Once code was loaded, Scriptw had lower latency on **five of six** workloads including fresh tenant creation, and on **one of six** for execution alone.

![Process launch, fresh tenant and execution medians on six edge workloads](assets/local-20261129/edge-latency.svg)

### Process launch and loaded code

Each fresh-process measurement ran from launch through exit and included stdout capture. Scriptw used a Speed image compiled before timing. Node 24.19.0 (V8 13.6.233.17-node.51) ran the same JavaScript with its disk compilation cache disabled. Porffor 0.61.13 produced native executables for the three smaller workloads. Its compiler failed on all six edge programs.

| Workload · ms | Scriptw | Node 24 | Porffor native |
| --- | ---: | ---: | ---: |
| startup | 5.428 | 75.276 | 1.911 |
| numeric-loop-50000 | 8.799 | 54.408 | 2.277 |
| dynamic-string-4096 | 6.089 | 41.056 | 1.841 |
| html | 8.739 | 41.411 | compile failed |
| json-api | 7.322 | 34.738 | compile failed |
| middleware | 7.007 | 32.822 | compile failed |
| nested-result | 7.829 | 34.429 | compile failed |
| query | 7.059 | 34.847 | compile failed |
| router | 10.933 | 49.675 | compile failed |

Each cell is the median of 27 fresh processes after four warmups per engine. The harness rotated and reversed engine order and checked the output bytes. The AMD Ryzen 7 7800X3D was under heavy load, the OS file cache was warm, and the processes shared CPU 6 under a 4 GiB limit with swap disabled. A separate print-only check on CPU 4 used 240 launches per engine and measured **4.257 ms for Scriptw** and **1.611 ms for Porffor**.

The loaded-code table starts with the same program already attached to Scriptw’s Engine or compiled in V8. The fresh-tenant columns include creation of a Scriptw Store or V8 context through evaluation. The execution columns start at evaluation. Each cell is the median of seven process medians. Each process measured 21 fresh tenants after five Scriptw or 80 V8 warmups, and the harness checked output outside the clock.

| Edge workload · µs | Scriptw fresh Store | V8 fresh context | Scriptw execution | V8 execution |
| --- | ---: | ---: | ---: | ---: |
| html | 1,200.75 | 1,411.04 | 788.67 | 1,017.80 |
| json-api | 584.63 | 1,249.57 | 413.21 | 388.47 |
| middleware | 394.42 | 610.88 | 231.76 | 157.51 |
| nested-result | 1,502.31 | 799.05 | 1,191.41 | 409.08 |
| query | 979.87 | 1,111.45 | 775.26 | 671.49 |
| router | 412.78 | 680.60 | 257.10 | 215.02 |

### Porffor native kernels

Scriptw matched Node’s output and had lower fresh-process latency on all 17 kernels. Porffor’s native output matched on seven. **Porffor was faster on six of those seven**, and Scriptw was faster on `join-empty-1024`. Porffor produced different output on eight kernels and exited with an error on two. Each timing is the median of 30 launches on CPU 7 after four warmups, with the launch order rotated. The table reports times for executions that matched the reference output.

| Kernel · ms | Scriptw | Node 24 | Porffor native |
| --- | ---: | ---: | ---: |
| sort-reverse-128 | 11.115 | 68.713 | output differed |
| sort-reverse-512 | 11.315 | 67.112 | output differed |
| sort-sorted-512 | 12.325 | 66.925 | 3.798 |
| to-sorted-512 | 10.969 | 71.365 | output differed |
| join-1024 | 11.332 | 68.057 | output differed |
| join-4096 | 10.829 | 71.926 | runtime error |
| join-mixed-1024 | 11.139 | 65.030 | 4.034 |
| numeric-loop-10000 | 11.473 | 67.624 | 3.298 |
| numeric-loop-50000 | 11.053 | 76.250 | 3.765 |
| folded-string-4096 | 10.448 | 69.934 | 3.353 |
| dynamic-string-4096 | 10.815 | 65.766 | 3.784 |
| integer | 10.013 | 64.344 | output differed |
| objects | 11.022 | 64.639 | output differed |
| retained-objects | 20.806 | 80.608 | runtime error |
| join-empty-1024 | 10.660 | 63.863 | 20.281 |
| join-singleton-1024 | 10.661 | 63.937 | output differed |
| join-small-1024 | 11.065 | 70.047 | output differed |

![Fresh-process latency on the seven kernels with matching output from all three engines](assets/local-20261129/native-kernels.svg)

### React server rendering

The production React bundle rendered 1,703 bytes of HTML. From process launch to the first complete response, restoring a saved Scriptw snapshot took **35.360 ms** and Node 26.13.1 with a persisted V8 code cache took **70.755 ms**. With code resident, making a fresh tenant and rendering took **4.394 ms** and **2.577 ms**, respectively.

| React SSR · ms | Scriptw initialization | Scriptw instantiate then restore | Scriptw direct restore | Node 26 |
| --- | ---: | ---: | ---: | ---: |
| Process launch to first complete HTML | 43.458 | 33.394 | 35.360 | 70.755 |
| Persisted asset handling and render | 18.330 | 10.920 | 12.380 | 6.735 |
| Resident code, fresh tenant to HTML | 14.861 | 4.725 | 4.394 | 2.577 |

The first row ends when the parent receives the complete HTML line. The second starts after Scriptw has admitted its image, and includes reading and decoding the snapshot when used. Node starts that clock before reading its source and cached code. The resident row starts with the Scriptw snapshot or V8 script already in memory. The snapshot occupies 1,094,615 bytes.

The Scriptw modes ran in two Rust embedding hosts linked against the same release libraries. Each mode used 12 processes on CPU 7. Each resident process measured 24 fresh tenants after three warmups. Every HTML response was checked byte for byte. The evidence identifies the producer CLI, library paths, native archive and generated assets. Executable hashes for the embedding hosts are unavailable.

### Retained React Flight requests

| Flight handler · µs | Scriptw median | Node 24 median | Scriptw p99 | Node 24 p99 |
| --- | ---: | ---: | ---: | ---: |
| sync | 405.1 | 282.5 | 3,699.5 | 8,169.9 |
| async | 441.1 | 303.4 | 3,757.6 | 9,417.2 |

Each engine processed 125 warmups and 151 timed requests in each of 16 processes per handler on CPU 6. The median and p99 are the medians of the corresponding within-process statistics. Both engines produced the expected complete sync and async Flight streams. V8’s helper threads shared the same core, and the tail latencies reflect the load on this machine.

### Native loading and package size

For `numeric-loop-50000`, attaching the runtime and program to a new Engine took **1.65 ms** using an immutable file or **2.23 ms** using a caller-owned byte buffer. Both are medians from seven processes. The Linux release CLI was 216,998,824 bytes (56,789,112 bytes after gzip -6). Its linked runtime archive was 118,033,126 bytes.

| Process | Peak RSS · KiB | Minor faults | Major faults |
| --- | ---: | ---: | ---: |
| startup | 12,482 | 192 | 0 |
| nested-result | 21,994 | 1,180 | 0 |

RSS and fault counts are medians from 16 fresh processes per workload.
