# Write barriers in the React worker

**Keep the current collector.** In the December 16, 2026 experiment, a write barrier reduced the old memory examined during minor collections by 83.8%. Mean CPU per Flight and HTML pair rose 0.8%. Flight used 4.6% more CPU. HTML changed by less than 0.1%.

## Results

Times are process CPU milliseconds. Flight and HTML columns show means. The Wasm column gives the size of the embedded worker in bytes.

| Build | Flight | HTML | Pair mean | Pair p95 | Wasm bytes |
| --- | ---: | ---: | ---: | ---: | ---: |
| Current build | 2.856 | 12.085 | 14.941 | 18.250 | 5,762,103 |
| Reserved space only | 2.856 | 11.875 | 14.731 | 17.914 | 5,762,885 |
| Write checks with full old scan | 2.953 | 12.088 | 15.040 | 18.308 | 6,355,979 |
| Write checks with selective scan | 2.988 | 12.074 | 15.062 | 18.209 | 6,356,066 |

The version that only reserved space was fastest. Compared with that layout, adding write checks cost 0.31 ms per pair. Enabling selective scanning changed the mean by another 0.02 ms, too little to establish a benefit. The apparent gain in an earlier, shorter comparison disappeared once we controlled for heap placement. The selective build also added 594 kB to the worker.

Flight paid for the checks on every request and triggered no collections. HTML calls with collection improved from 13.712 to 13.564 ms median CPU compared with the current build. HTML calls without collection rose from 10.199 to 10.403 ms. These are whole calls, including the render.

## What the barrier tracked

A full collection can keep up to 2 MiB of old objects at the beginning of the heap. The existing collector scans that region for references to younger objects at every minor collection. The prototype divided the region into 256-byte cards and reserved 8,208 bytes for a byte per card and padding. It initially marked all cards dirty so the first minor collection would discover existing references. Stores marked the destination and an adjacent card for writes that could cross a boundary. Bulk copies marked the affected range. A scanned card stayed dirty if either half of a 64-bit word could point into the young heap. Otherwise the collector could skip it until a write.

An instrumented build checked every skipped card for potential young references and found none on this workload. Across 28 minor collections in 64 measured pairs, the collector examined 1,001 cards on average, down from 6,179. The first minor collection after promotion still scanned the full region. The other 24 minor collections averaged 138 cards. The audit ran separately from timing.

## Measurement

The [React Router workload](../../../CONTRIBUTING.md#react-server-components-2026-12-16) used DD's production worker on Linux x64. Each variant ran on one warm, serial instance pinned to CPU 3 on a shared machine. After 24 warmup pairs, the harness measured 416 Flight and HTML pairs per build, rotating and reversing the build order. It timed each render with the process CPU clock and checked normalized responses outside the timer. Each build collected 208 times, all on HTML. Pair p95 uses the nearest rank of the sums of consecutive Flight and HTML times.

The current build came from the working tree based on `cb962733e` with the dense byte array optimization and nonmoving young generation. The experiment used isolated copies of the Goose compiler and instrumented the emitted Wasm. Early versions checked almost every scalar store and bulk write. The final prototype skipped selected argument spills, initialization of fresh allocations, numeric writes and scratch writes. It also combined checks for adjacent descriptor fields.

The two controls separated the effects of reserving memory, checking writes and skipping scans. The first shifted the heap by the same amount as the prototype. The second kept the write checks but used the first control's collection function. Small differences in generated code and memory placement can affect these timings.

The [compressed measurements](write-barriers.json.xz) include input and Wasm hashes, per-call CPU, collection counts, guest memory and the separate card audit. The variants used the same compiler toolchain and x64 native execution. A separate correctness run checked 192 responses each from the current, selective and audited builds against Node 26.15.0, then replayed 120 responses per build after snapshot restore. The instrumentation depends on this worker's compiled layout. This test does not establish coverage of every JavaScript mutation path.

## Where to invest next

For a small follow-up, measure the effect of heap alignment independently across several workers. The space-only control saved 1.4% on this worker. Changing addresses can also change which numbers a conservative collector mistakes for pointers, so the result may depend on the input.

A longer-term option is to teach the compiler which stores can publish heap references and which target fresh objects. That could eliminate checks before Wasm emission. It would require coverage of runtime helpers, bulk copies and calls that can collect during initialization. In this experiment a Flight and HTML pair still executed about 128,000 checks. Any further design should beat the same-layout control and recover the Flight regression.

## Heap placement follow-up

**Keep the existing 16-byte alignment.** We moved only the heap start in the [same worker](heap-alignment.json.xz), leaving the static data and argument stack base fixed. The original heap began at 0x236c00, already a multiple of 64. Each run used 24 warmup pairs and the same rotating order and response checks as above. Compare each variant with the current build in the same column because CPU load changed between runs.

| Extra bytes before heap | Mean CPU per pair, 208 pairs | Mean CPU per pair, 352 pairs |
| --- | ---: | ---: |
| 0 | 9.499 ms | 10.631 ms |
| 16 | 9.568 ms | — |
| 32 | 9.587 ms | — |
| 48 | 9.442 ms | — |
| 64 | 9.429 ms | — |
| 1,024 | 9.312 ms | 10.641 ms |
| 5,120 | — | 10.572 ms |
| 8,192 | — | 10.558 ms |
| 8,208 | 9.186 ms | 10.437 ms |
| 9,216 | — | 10.619 ms |

The 8,208-byte shift saved 3.3% and 1.8% in these runs. A 16-byte shift gives the same offset within both a 64-byte cache line and a 4 KiB page, yet it lost 0.7% in the first run. Moving the heap to three different 4 KiB boundaries changed mean CPU by less than 0.6% in the repeat. These results support a placement effect in this bundle. They give no reliable alignment rule for the compiler.
