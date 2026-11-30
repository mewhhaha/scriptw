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

### Wasm comparison

Scriptw v0.1.0-preview.1 (`8b6920a85`) and Porffor 0.61.13 both targeted Wasm and ran in one Rust harness on wtime AOT `0ba716ae` with Speed compilation. The harness admitted Scriptw's precompiled Wasm runtime and program through its standard `.swep` embedding path, and admitted Porffor's precompiled Wasm program and output adapter as wtime modules. Independently emitted Scriptw Wasm matched the program bytes embedded in every measured `.swep`. Porffor used its default `-O1` and a `print` adapter based on `console.log(String(value))`. Node 24.19.0 supplied the JavaScript output reference. [Samples, artifact hashes and harness source](assets/local-20261129/wasm-kernels.json.xz)

![Latency ratios for 13 matching Wasm kernels on wtime AOT](assets/local-20261129/wasm-kernels.svg)

| Timing boundary | Scriptw wins | Geometric mean across 13 kernels |
| --- | ---: | --- |
| Fresh process, launch to exit | 3 / 13 | Porffor 1.32× faster |
| Loaded code, fresh tenant through execution | 9 / 13 | Scriptw 2.78× faster |
| Execution in a ready instance | 10 / 13 | Scriptw 11.26× faster |

Both sides precompiled before timing. The parent measured launch through exit and output capture. With code loaded, the harness timed fresh state, Store setup, import binding, and instantiation through evaluation. The execution column starts at the entry call. The harness checked every warmup and sample against the reference bytes outside the guest-entry timer. Fresh-process results are medians of 30 launches after four warmups. Loaded results are medians of eight process medians, each with 21 observations after 10 warmups. Actors alternated order and used CPU 3 on an AMD Ryzen 7 7800X3D with a warm filesystem cache.

| Kernel | Fresh process Scriptw · ms | Porffor · ms | Fresh tenant Scriptw · µs | Porffor · µs | Execution Scriptw · µs | Porffor · µs |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| dynamic-string-4096 | 4.011 | 2.785 | 126.210 | 460.774 | 37.035 | 442.519 |
| folded-string-4096 | 3.970 | 2.985 | 130.494 | 663.947 | 38.950 | 642.293 |
| join-empty-1024 | 3.954 | 2.959 | 112.010 | 587.543 | 14.750 | 567.538 |
| join-mixed-1024 | 4.047 | 2.333 | 134.195 | 47.140 | 42.735 | 29.745 |
| join-singleton-1024 | 3.960 | 4.267 | 103.969 | 1625.415 | 14.560 | 1601.005 |
| join-small-1024 | 4.020 | 4.339 | 102.100 | 1684.854 | 14.205 | 1656.005 |
| numeric-loop-10000 | 4.005 | 2.326 | 101.645 | 28.740 | 13.225 | 12.329 |
| numeric-loop-50000 | 3.966 | 2.390 | 100.469 | 56.970 | 13.220 | 39.710 |
| objects | 4.023 | 3.280 | 134.109 | 804.907 | 46.085 | 781.562 |
| sort-reverse-128 | 4.044 | 2.437 | 109.120 | 130.294 | 19.420 | 112.565 |
| sort-reverse-512 | 4.000 | 4.071 | 120.029 | 1632.970 | 25.245 | 1604.690 |
| sort-sorted-512 | 3.992 | 2.397 | 116.924 | 36.139 | 24.530 | 19.220 |
| to-sorted-512 | 4.069 | 4.005 | 125.159 | 1699.289 | 33.235 | 1676.134 |
| Print-only control | 2.363 | 2.377 | 12.285 | 20.865 | 0.285 | 3.554 |

Scriptw matched the reference on all 17 kernels and six edge apps. Porffor emitted Wasm for all 23. Three kernels produced different output (`join-1024`, `join-4096`, `integer`) and `retained-objects` threw. On the edge fixtures, wtime rejected three of Porffor's Wasm modules (`json-api`, `nested-result`, `query`), two produced different output (`html`, `router`), and `middleware` threw. None of those six fixtures matched the reference when running Porffor's Wasm on Node's Wasm engine either. The print-only control is outside the 17-kernel denominator.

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

### DD React Flight deployment and first request

The bundled React 19.3.1 worker deployed in **2.71 s** with an empty native cache and served its first complete Flight response from a fresh Store in **7.78 ms** with deployment-owned code reuse. Both optimized clean deployments finished within DD’s default five-second deadline.

| Measure | Baseline | Faster lowering | Faster lowering and deployment reuse |
| --- | ---: | ---: | ---: |
| Deployment, empty Scriptw native disk cache | 14.38 s | 2.84 s | 2.71 s |
| Fresh Store through the first complete HTTP response | 13.99 s | 1.44 s | 7.78 ms |
| Warm `/sync` over loopback HTTP | 0.960 ms | 0.935 ms | 0.924 ms |
| Warm `/async` over loopback HTTP | 1.013 ms | 0.992 ms | 0.951 ms |

The direct replay of DD’s `AsyncFunction` body took 11.80 s before the lowering fix and 0.782 s after it across three paired runs. The final function pass fell from 11.45 s to 0.478 s, and the lowered IR was byte-identical. Candidate ordering now skips recursive comparisons of nodes that share the same allocation and still compares distinct nodes structurally.

During validation, the worker’s template was 4,821,338 bytes against a 2,097,152-byte admission limit. A fresh Store therefore lowered it again before reaching the native module cache. With the [deployment-owned artifact API](contracts/foreign-modules.md#reuse-compiled-functions-in-fresh-stores), a separate test forced three fresh Stores after evicting their modules from the process cache and removing the native disk cache. All three hit the deployment-owned module and performed zero source lowering. Each response matched the supplied Flight stream byte for byte, including the 2,508-byte sync and 2,604-byte async bodies.

The empty-cache deployment row uses two processes per configuration. The other rows use three fresh processes per configuration with a populated native disk cache. Warm rows report the median of each process’s median after 10 warmups and 25 timed requests per route. All runs used CPU 6 on an AMD Ryzen 7 7800X3D. The baseline used a 90-second deployment deadline to let the measurement finish. The optimized processes used the default deadline. [Raw timings, fixture digests, traces and exact source revisions](assets/local-20261130/dd-react-flight-startup.json.xz)

### Native loading and package size

For `numeric-loop-50000`, attaching the runtime and program to a new Engine took **1.65 ms** using an immutable file or **2.23 ms** using a caller-owned byte buffer. Both are medians from seven processes. The Linux release CLI was 216,998,824 bytes (56,789,112 bytes after gzip -6). Its linked runtime archive was 118,033,126 bytes.

| Process | Peak RSS · KiB | Minor faults | Major faults |
| --- | ---: | ---: | ---: |
| startup | 12,482 | 192 | 0 |
| nested-result | 21,994 | 1,180 | 0 |

RSS and fault counts are medians from 16 fresh processes per workload.

### Native layout profiles

On x86-64, profile an ordinary precompiled image of the same program and build settings. Add `--native-layout-map worker-map.json` to `scriptw precompile` to record the image SHA-256, the SHA-256 of the final Wasm native compiler input, and the file ranges of its defined functions.

Check the image digest against the file you profiled. Convert sampled instruction addresses to file offsets using the worker's executable mapping, then match them to ranges in `worker-map.json`. Each range starts at `file_offset` and extends for `span` bytes. Keep each `defined_ordinal` once, ordered by first use across the startup or request paths you want to prioritize.

Save the order as a JSON object with `format` set to `scriptw-native-layout-v1`, `wasm_sha256` copied from the map, and `defined_order` set to the array of ordinals. Rebuild with `--native-layout profile.json` and the same input, policy, and optional size optimizer. The compiler places the selected functions and their local read-only data early in their respective file sections. A changed compiler input requires a new profile. Capture a fresh snapshot from the resulting image when deploying it with saved state.

On the 7.87 MB React SSR worker, ordering 95 functions from startup and restored-request traces lowered median storage reads from 2.52 MB to 2.30 MB with the worker file evicted. Across 45 paired launches, time through the first checked HTML fell from 9.23 to 8.67 ms after snapshot restore and from 9.61 to 9.13 ms from fresh initialization. Warm render time was comparable across 40 pairs. All tested layouts had the same installed size and produced the same 1,703-byte HTML.

An embedding build with an applied execution profile reached 7.42 MB installed and 1.53 MB compressed for upload. The compact compiler routes static reads recorded with zero executions through the shared property lookup. Profiling this smaller image's native layout separately gave 8.86 ms to the first checked response after a cold snapshot restore in another 45-pair run. A separate fixture also verified getter side effects on requests that reached a site omitted from the training runs.

#### Packing code and data used by the first response

The first-use placement profile works at whole-function granularity. In the
React SSR worker, 92 functions with observed native blocks contained 3.52 MB
of code before branch relaxation. The blocks observed during startup and
the first response accounted for 805 KB. The largest function occupied 187
mapped pages and touched 13 in the cold-start traces.

An experimental x86-64 compiler placed observed basic blocks at the front of
their functions. It preserved the 1,703-byte React response from fresh
initialization, after snapshot restore, and across 25 retained renders. Across
60 paired launches from sealed, evicted Btrfs files using the actual prefetch
API, process reads fell from 1,220,608 to 1,134,592 bytes for fresh initialization
and from 987,136 to 901,120 bytes after restore. The median paired restored
launch was 1.2% faster. The fresh launch and steady render confidence intervals
included parity. Branch distances increased the logical file size by 8 KiB.

An external page-layout experiment put the observed executable and read-only
pages together in the file while keeping their runtime addresses stable.
Across 30 paired launches through the prefetch and React execution path with
a mapping adapter, the exact page layout cut process reads to 667,648 bytes
from fresh initialization and 425,984 bytes after restore. The adapter issued
206 mapping runs, up from three. Launch-time intervals included parity and
every response matched. Grouping 16 KiB at a time reduced mapping runs to 79
and yielded 884,736 fresh and 634,880 restored bytes read.

Combining basic-block placement and exact page packing cut reads to **524,288
bytes fresh and 360,448 bytes restored**, down 57% and 63% from the original
function layout. The combined prototype needed 181 mapping runs and spent about
0.4–0.5 ms more attaching the module than the block-only build. Paired launch
intervals included parity. The results support moving hot block fragments and
referenced data at link time so the worker can keep contiguous runtime mappings.

A second compiler prototype linked the first-use fragments from different
functions into one executable region, along with their return paths and
context-restore stubs. It kept the existing mappings. With training from
startup, the first response, and 25 retained renders, fresh process reads fell
to **1,048,576 bytes** and restored process reads to **847,872 bytes**. In 30
pairs against placement within functions, fresh launch was 1.9% faster and
restored launch was within measurement noise. The 25-render process read 6.0%
more than placement within functions, down from the 31.0% increase with
first-response training alone. Steady render time was comparable. Every React
response matched. A separate property fixture exercised effects beyond its
training calls.

The prototype then moved the 94,547-byte Store metadata into the read-only
pages immediately before the executable region. In a final 30-pair comparison
against whole-function placement, the code-and-metadata layout reduced fresh
reads from 1,220,608 to **995,328 bytes** and restored reads from 987,136 to
**843,776 bytes**. Paired launch time fell 7.0% fresh and 5.9% restored. The
fresh prefetch list shrank from 99 file ranges to 62 and the restored list
from 70 to 45. The
25-render cold process read 2.8% more, finished 3.4% faster, and rendered each
steady request about 2.4% faster. All HTML matched. The prototype used the
ordinary native mappings and was 8 KiB larger than the whole-function image.

### Startup layout profiles

On Linux x86-64, add `--native-startup-map worker-map.json` to an ordinary
precompile to record native file offsets for each reachable block and the
Store metadata. Use the same compilation policy, Wasm optimizer, and optional
`--native-layout` order when training and rebuilding. Check the map's
`image_sha256` against the file you profiled.

Translate sampled native PCs to file offsets and look for the corresponding
range in each function's `blocks` array. Each range has an inclusive `start`
and exclusive `end`. Include startup, common first requests, and a sample of
retained requests. Save the result as JSON with `format` set to
`scriptw-native-startup-v1` and `wasm_sha256` copied from the map. Set
`metadata_adjacent` to `true` to place Store metadata next to executable code.
For every selected function, record its `defined_ordinal`, the length of its
`blocks` array as `block_count`, and ascending `hot_blocks` indices including
entry block `0`.
An empty `functions` array applies metadata placement on its own.

Rebuild with `--native-startup profile.json`. The optional
`--native-startup-map` from that build reports both the entry region and any
detached `cold` range. Capture a new snapshot and file-prefetch plan for the
resulting image. When combining startup placement and native outlining,
collect the outline sites and digests after applying the startup layout.

The release compiler at `8cf8d3136` replayed all four configurations on the
complete 113,442-byte React SSR bundle. Each configuration returned the same
1,703 bytes of HTML from fresh initialization, after snapshot restore, and
across 25 retained renders. The test evicted the sealed Btrfs worker file and
kept the shared runtime warm. Each row used 60 paired cold launches per mode.

| Native worker layout | Installed bytes | zstd -19 bytes | Fresh first HTML | Restored first HTML | Fresh reads | Restored reads |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Whole-function profile | 7,418,765 | 1,530,797 | 8.32 ms | 7.54 ms | 1,220,608 B | 987,136 B |
| With cold outlining | 6,873,997 | 1,645,040 | 8.33 ms | 7.51 ms | 1,294,336 B | 1,056,768 B |
| With startup packing | 7,426,957 | 1,548,318 | 8.00 ms | 7.31 ms | 995,328 B | 843,776 B |
| With startup packing and outlining | 6,886,285 | 1,658,425 | 8.02 ms | 7.34 ms | 1,064,960 B | 913,408 B |

The combined layout was 3.9% faster fresh and 2.5% faster after restore by
paired medians. Steady renders improved from 369 to 355 µs. A cold process
serving 25 renders read 9.0% more, with total wall time within measurement
noise. A separate late-property fixture preserved all 66 responses, including
both post-training getter cases, and fell from 304,013 to 295,821 bytes.

The checked direct-mapped builds reached about 6.9 MB installed, down 45%
from the 12.49 MB baseline, with compressed transfers around 1.55–1.66 MB.
The most aggressive experimental sharing cut the image further at the cost
of 22% more retained-render CPU. Register allocation changes saved 16–20 KiB
on the checked outlined image, and a packed GC table reduced the separate
backend prototype by 116 KiB.

### Profile-guided lowering

In a size build with an execution profile, Scriptw emits one shared-runtime
call for each static property read with a recorded count of zero. The shared
runtime creates the site's cache on first use. The cache belongs to one
program instance, and the call preserves getter, proxy and exception
behavior. The React training run recorded zero executions at 2,293 of 2,647
static reads.

Wtime's compact Store lowering can also reuse a nearby conditional branch
with the same condition and cold trap destination. A taken trap can execute
one extra branch. This runs after outline validation, so the same native
outlines work with either branch encoding. [Wtime lowering](https://github.com/mewhhaha/wtime/commit/9f065dc67d3c4b60b1af7e174cbbd4f284bb912b)

| React SSR with startup packing and outlining | Installed bytes |
| --- | ---: |
| Same-bundle control | 6,886,285 |
| Shared first-use property lowering | 6,615,949 |
| Shared property lowering and compact trap branches | **6,521,741** |

The two changes saved 364,544 installed bytes (5.3%). Binaryen 133's optimized
Wasm fell from 2,512,139 to 2,434,497 bytes. The worker used newly collected
execution, startup and outline profiles. Applying the trap change with the
same profiles saved a further 94,208 installed bytes. The shared ECMAScript
runtime and the optional snapshot are separate from these worker sizes.

The release compiler at `ee1f47081` rebuilt the worker from the exact
113,442-byte React SSR bundle. It returned the same 1,703 bytes of HTML
from fresh initialization, after snapshot restore and across retained
requests. Each measurement used 60 randomized pairs with the sealed Btrfs
worker file evicted. The shared runtime stayed warm. Transfer sizes use
Zstd 1.5.7 at level 19 with one compression thread in both arms.

| React SSR measurement | Same-bundle control | Both lowering changes |
| --- | ---: | ---: |
| Transfer with zstd -19 | 1,657,120 B | 1,570,593 B |
| Cold launch through fresh initialization | 8.06 ms | 7.93 ms |
| Cold launch through snapshot restore | 7.44 ms | 7.31 ms |
| Fresh storage reads | 1,064,960 B | 1,024,000 B |
| Restored storage reads | 913,408 B | 827,392 B |
| Retained render | 358 µs | 355 µs |

The paired timing ratios and 95% intervals were 0.981 (0.9759–1.0021)
for fresh launch, 0.980 (0.9687–1.0005) after restore, and
0.991 (0.9860–0.9947) for retained render. Both cold-launch
intervals included parity. The separate late-property worker shrank from
304,013 to 299,917 bytes and matched all 66 responses, including both
post-training getter calls.

### Typed values and native register allocation

Scriptw carries an exact i32 value along the Wasm branch that proved it.
A subsequent read can use that constant. The emitter drops the proof on
writes and at control-flow joins where the value can differ. On its own the
source change saved 20,031 optimized Wasm bytes and 20,480 installed bytes
in the packed worker.

Wtime assigns a shared register or stack location to values joined by a
branch when their live ranges are disjoint. It builds precise GC maps from
the final locations and retains the original allocation if the search or
stack frame reaches its limit. On the same React Wasm, allocation alone
saved 225,280 installed bytes and removed 150,882 bytes of stack moves.
The ten largest native bodies and their detached fragments fell from
2,262,703 to 2,163,565 bytes. Across 13 paired runs, the release native
compile-and-serialize step used 3.1% more CPU. Peak RSS rose about 1%.
[Wtime allocation](https://github.com/mewhhaha/wtime/commit/7bf3848927d409ac48d32e6e08cb878b35c51e8d)

Release compiler `9fe5cd173` saved 217,088 installed bytes (3.3%)
on the unchanged 113,442-byte React SSR bundle with startup packing and
outlining. Both builds returned the exact 1,703-byte HTML. Each cold mode
used 60 randomized pairs with the sealed Btrfs worker file evicted and the
shared runtime warm. Transfer uses Zstd 1.5.7 level 19 with one thread.

| React SSR | Same-bundle control | Both changes |
| --- | ---: | ---: |
| Installed worker | 6,521,741 B | 6,304,653 B |
| Transfer with zstd -19 | 1,570,593 B | 1,473,162 B |
| Cold launch from fresh initialization | 8.16 ms | 8.02 ms |
| Cold launch after snapshot restore | 7.26 ms | 7.17 ms |
| Fresh storage reads | 1,024,000 B | 1,044,480 B |
| Restored storage reads | 827,392 B | 925,696 B |
| Storage reads through 25 renders | 2,039,808 B | 2,179,072 B |
| Retained render | 357 µs | 349 µs |

The paired ratios and 95% intervals were 0.987 (0.9758–0.9949) for
fresh launch, 0.987 (0.9789–0.9964) after restore, and
0.977 (0.9734–0.9800) for retained render. All 66 responses
from the separate late-property worker matched, including the getters
first reached after training. The first late getter used 7.47 → 8.22 µs of
CPU. The late-property worker fell from 299,917 to 295,821 bytes.

In a separate 60-pair replay, the allocator alone produced a 6,296,461-byte
worker. Adding the Wasm change increased installed size by 8,192 bytes and
first-response storage reads by 4.9% fresh and 5.6% restored. Reads through
25 renders fell by 5.8%. All paired timing intervals included parity in
that comparison.

A four-lane expression ABI reduced optimized Wasm by 21,206 bytes and kept
the installed worker at 6,521,741 bytes. Encoding a throw in the value tag
increased the installed worker by 98,304 bytes. Both ABI trials stayed in
the experiment. The measured release uses the existing runtime ABI.

### Worker admission and repeated JSON keys (2026-11-30)

Reusing the admitted, shared Portable ECMAScript runtime on the same
compiler-disabled Engine reduced worker admission time by 34.6–35.8%.
Across all six edge fixtures, time from opening the worker through its first
checked output fell 20.2–26.7%. For example, the JSON API fixture went from
968 to 730 µs. The worker image, fresh Store and output checks were the same
in both arms. Thirty randomized pairs used one CPU and warm filesystem pages.
Each process observed each fixture 21 times after the first pass. One arm
used a byte budget too small to retain the shared runtime. The first runtime
attachment in a new process still pays the full load cost.

In the same-Wtime Wasm comparison with Porffor 0.61.13, the size policy with
Binaryen 133 and native-only images reduced installed size by 48–57% across
the six fixtures compared with the native-only Speed builds. On 30 randomized
process pairs, five size builds launched 2–3% faster and the JSON API interval
included parity. The size build won 4 of 13 matching kernels from launch,
9 of 13 with code loaded and a fresh tenant, and 11 of 13 on execution alone.
Scriptw matched the oracle on all six edge apps. Three Porffor edge modules
were rejected by Wtime, two had different output and one threw.

In a host-only experiment on frozen preview 2 Wasm and native images, Wtime
canonicalized type groups without deep-copying their keys and shared the
published type records with new Stores. Fresh-process attachment dropped
from 968 to 821 µs across the matching linked kernels. The median of the
13 process medians moved from 2.658 to 2.511 ms, with the median paired
improvement bounded at 145–159 µs. There were still four process-launch
wins against Porffor. The two host binaries shared the frontend, native
artifacts and compiler flags, and each case had 40 interleaved launches
per actor. The print-only control's interval included parity.

On the DD JSON kernel, each parse builds 128 two-property records. Scriptw
compares incoming UTF-16 text with the preceding compact shape's key before
allocating or hashing it. A match reuses the canonical key. When all key
references still match in order, the parser also reuses the known shape
without walking its transitions again. Escapes, changed keys, duplicate keys
and malformed text retain the ordinary parser and definition path. The parser
also carries the token already read by whitespace scanning into dispatch.

| Repeated-key parse kernel · µs per parse | Control | Raw key matching | Keys and token reuse |
| --- | ---: | ---: | ---: |
| DD's prior Wtime `fbf56fc` | 17.95 | 13.20 | 12.13 |
| DD's current Wtime `576f13a` | 18.05 | 13.19 | 12.11 |
| Node 24.12.0 / V8 | 11.32 | | |

Each Wtime revision compiled and ran byte-identical program and runtime
Wasm within a column. The program Wasm was also identical across columns.
Only the shared runtime Wasm changed with the parser. The measurement timed
seven checked batches of 5,000 parses per process, with eight randomized
process blocks. On `576f13a` the
paired ratio for key matching was 0.736 (95% bootstrap interval
0.724–0.748). Reusing tokens lowered this a further 8.3%. The identical-Wasm
backend comparison was at parity. Node ran the same JavaScript kernel
through its retained function entry.

On the six complete edge fixtures with the size policy, both parser changes
together improved process launch by 0.7–1.1% on five fixtures. The router's
interval included parity. Loaded HTML improved 2.1%. Loaded nested-result
and query took 0.4% and 0.9% longer respectively. All checked bytes matched.

### JSON parsing and materialization (2026-11-30)

On an AMD Ryzen 7 7800X3D, Scriptw parsed the DD repeated-key workload in
**77.5 ns per record**, compared with **88.5 ns** in Node 24.12.0. The
original fixture creates 128 two-property objects per parse. Scriptw reuses
the completed container's stored value and advances directly from the
object's opening brace or comma to its next key. The heterogeneous nested
fixture was at parity with Node.

| Input · median µs per parse | Baseline | Scriptw | Scriptw with Wtime SIMD load | Node |
| --- | ---: | ---: | ---: | ---: |
| 19-byte object | 0.212 | 0.186 | 0.194 | 0.144 |
| 128 repeated records | 11.534 | 9.924 | 10.044 | 11.331 |
| Heterogeneous nested records | 25.809 | 23.831 | 24.078 | 23.862 |
| Long unescaped UTF-16 strings | 6.674 | 5.292 | 3.694 | 2.235 |
| Dense escapes | 35.213 | 34.361 | 34.316 | 6.163 |
| 2,048 small integers | 38.246 | 35.974 | 37.632 | 16.685 |
| 1,024 mixed numbers | 151.525 | 25.062 | 26.103 | 19.223 |
| 1,024 unique decimals | 1,153.840 | 50.936 | 52.663 | 25.543 |
| CLDR time zone data, 160,640 bytes | 1,586.011 | 1,587.981 | 1,567.960 | 503.688 |
| One early escape in a long string | 24.874 | 23.156 | 21.419 | 3.579 |
| Sparse escapes in long strings | 20.014 | 18.271 | 16.410 | 4.225 |

Each cell is the median of eight process medians. Actor and fixture order
were shuffled on one CPU, with two warmups and five checked samples per
process. Timing covers JavaScript parsing, allocation, field reads and the
batch checksum, with compilation, process launch and Store setup outside
the clock. The Wasm program bytes were identical between Scriptw arms.
The default native runtime image grew by 12 KiB. [Inputs, identities and raw measurements](assets/local-20261130/json-materialization.json.xz)

The integer rounding interval improved the held-out unique decimal
workload by **22.7×** against the baseline. The precise decimal converter
still handles ambiguous rounding and tokens outside the interval's domain.
All 2,183 binary64 reference cases matched Node and Python. The parser
scans unescaped UTF-16 in eight-unit vectors and copies long runs between
sparse escapes. The separate Wtime change at `7d883230` fuses the eight
packed array reads into a checked native load for the same Wasm. It helped
the long-string cases most. Its short-request and mixed-number results
were about 4% slower than the default compiler in this campaign.

For a Wasm-to-Wasm comparison on the same release Wtime host, two
closure-free fixtures produced identical checked output on Scriptw and
Porffor 0.61.13. The 19-byte object took 266 ns per parse in Scriptw and
4,919 ns in Porffor. The 128-record array took 18.58 µs and 600.18 µs,
respectively. These runs used a different loop, with 8,000 and 32 parses
per sample. Each actor had 16 paired processes, two warmups and five
samples per process. Porffor threw on the unique-decimal fixture and
returned a different result on dense escapes.

Dense escapes, sparse escapes and the larger CLDR document leave the most
room for improvement against V8. The larger parser change is to classify
structural UTF-16 in blocks and feed validated spans to object and string
construction. That could reduce repeated input walks and parser dispatch.
It requires preserving reviver source ranges, exact conversion and
observable property order throughout materialization.

### Packed literals and GC safepoint metadata (2026-11-30)

The React SSR replay used the complete 113,442-byte bundle, its profiled
startup layout and native outlining. Latin-1 source literals use fewer
bytes in the program's passive segment and widen when first read. Wtime's
direct page index narrows the GC safepoint rows while keeping the same
27,193 return PCs and 362,662 root slots.

| React SSR image | Installed bytes | Zstd -19 bytes |
| --- | ---: | ---: |
| Preview 2 | 6,304,653 | 1,473,162 |
| Compiler-emitted Latin-1 literals | 6,206,349 | 1,476,643 |
| Direct GC safepoint index | 6,128,525 | 1,449,198 |
| Both | 6,034,317 | 1,452,221 |

Both changes together returned the exact 1,703-byte HTML from fresh
initialization, snapshot restore and each of 25 retained renders. The
separate direct-index A/B used 60 launch pairs with the Btrfs worker file
evicted, fs-verity enabled, the shared runtime warm and profile-based
prefetch. Fresh storage reads fell from 1,044,480 to 897,024 bytes and
restored reads fell from 925,696 to 860,160 bytes. Both first-response timing
intervals included parity. Retained render medians were 350 and 349 µs.
In a separate replay of a Latin-1 prototype, adding the same index increased
fresh reads from 909,312 to 974,848 bytes and restored reads from 860,160 to
888,832 bytes. The profile and layout therefore matter for deployment reads.
The new index uses a descriptor version that requires a matching Wtime
loader for those workers.

Preview 2's executable text alone occupies 5.50 MB. Reaching 2 MB as a
directly mapped image would require removing at least 3.50 MB of text even
if all other sections were empty. The next scope that could reach that
target is typed lowering and shared cold code across large function bodies,
or an installed representation that can page compressed cold code.

### Native outlining profiles

On Linux x86-64, pass `--native-outline outline.json` to share repeated
instruction sequences at selected native sites. Builds can apply both an
outline profile and a first-use layout. Benchmark both with representative
requests, since sharing code can cause more pages to be read during startup.

The JSON uses `format: "scriptw-native-outline-v1"`, `wasm_sha256` from
the layout map, and a `functions` array. Each function has `defined_ordinal`,
`body_sha256` for its assembler output before branch relaxation, and `sites`
as ascending `[start, end, group]` triples with exclusive end offsets.
Use offline compiler instrumentation to collect native instruction spans and
body digests. The native compiler validates each span and emits one shared
sequence for sites in the same group. Use the layout map from the build before
outlining for profiling. The last physical function range in an outlined image
extends through the shared helper code. Keep the compiler, target features, and
optimization settings identical when building from a profile. Capture a new
snapshot and prefetch plan for the resulting image.

On the complete React SSR bundle, the release CLI produced a **6,873,997-byte**
native worker, down 7.3% from 7,418,765 bytes with first-use function placement
alone. Across 60 pairs with the worker evicted and the shared runtime warm,
first checked HTML after restore took 7.24 → 7.27 ms and fresh initialization
took 8.33 → 8.38 ms. First-response storage reads rose 6–7%. Steady render
time stayed within 1.1% at the upper end of the paired confidence interval.
The separate late-property worker shrank from 304,013 to 295,821 bytes and
preserved all 66 expected responses. Both post-training calls had comparable
CPU time across 60 paired launches.

### Btrfs compression for the mapped worker

The same 7,418,765-byte profiled native image can be mapped directly from Btrfs
with transparent compression. A full cold read of the sealed file at zstd
level 15 read **1,990,656 bytes** of file data from storage. The worker still
has the same logical file size, and the storage count excludes filesystem and
fs-verity metadata.

| Btrfs storage for the same React worker | Full cold file data read | Cold process to HTML after snapshot restore | Cold process to HTML from fresh initialization |
| --- | ---: | ---: | ---: |
| Uncompressed extents | 7.42 MB | 10.25 ms | 9.77 ms |
| zstd level 3 | 2.31 MB | 10.04 ms | 10.38 ms |
| zstd level 9 | 2.11 MB | 9.97 ms | 10.36 ms |
| zstd level 15 | 1.99 MB | 10.12 ms | 10.51 ms |

The launch runs used 40 randomized pairs per comparison on the same x86-64
host. Each worker file was evicted and verified nonresident. The shared runtime,
snapshot and host executable were warm. Every response matched the complete
1,703-byte HTML. At level 15 the snapshot-restore ratio was 0.987 with a 95%
paired interval of 0.963–1.023. Fresh initialization was slower with a paired
interval of 1.044–1.094. With the worker file warm, fresh process timings were
comparable for both paths. The embedding host used the same fs-verity
admission and native mappings in all four cases.
[Deployment steps](contracts/foreign-modules.md#precompiled-execution)

### Prefetch from the first-request profile

`from_fs_verity_with_prefetch` starts reading measured file ranges during
admission. A second paired run used the same profiled React image and the
same host for both arms. Separate 4 KiB traces supplied ranges for a restored
request and for fresh initialization followed by a request.

| Cold worker to exact HTML | Demand paging | Profiled prefetch | Process storage reads before → after |
| --- | ---: | ---: | ---: |
| Uncompressed, snapshot restore | 10.43 ms | 7.01 ms | 7.22 → 1.45 MB |
| Uncompressed, fresh initialization | 11.38 ms | 7.85 ms | 7.22 → 2.26 MB |
| Btrfs zstd level 15, snapshot restore | 9.38 ms | 7.32 ms | 2.02 → 0.99 MB |
| Btrfs zstd level 15, fresh initialization | 10.36 ms | 8.54 ms | 2.02 → 1.22 MB |

Each row covers 40 randomized pairs across three verified inodes per filesystem
mode. The worker began with zero pages resident. The shared runtime and snapshot
were warm. Prefetch cut restored and fresh Btrfs launch latency by 20.9% and
18.1% by paired medians. With an already-resident Btrfs worker file, each launch
took about 0.8% longer. In the 25-response run, Btrfs reads rose to 1.90 MB as
later requests reached pages outside the first-response trace. Steady renders
remained around 375 µs. The full HTML and both late getter results matched.
[Use a prefetch profile](contracts/foreign-modules.md#prefetch-a-sealed-native-image)
