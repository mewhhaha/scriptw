# Allocation lifetimes and GC in the React Worker

**GC took 19.6% of sampled Wasm time on Flight and 16.1% on HTML.** The allocator itself took 3.6% and 3.7%. The [current compiler](https://github.com/mewhhaha/scriptw/commit/c8653ea08f508f2dc5421a0f0d5c770495de779b) already reused 97.36% of the bytes it reserved through `alloc`. Only 4.45% of newly traced bytes were marked live at their first collection. The best near-term experiment is to avoid repeated RegExp compilation. The larger opportunity is to reduce the number of short-lived blocks the collector visits.

![Profile across six native edge handlers and the React Router Worker](heap.svg)

The chart uses the median percentage across three runs per workload. The percentages below pool Wasm leaf samples across runs. Both exclude host work and background compilation. These profiles measure the build with the [typed array guard](set.md). The profiling changes leave production Wasm unchanged.

## Where the collector spends time

| Share of warm Wasm samples | Flight | HTML |
|---|---:|---:|
| [Original module](heap-plain.json.xz), GC | 19.57% | 16.07% |
| Original module, allocation | 3.61% | 3.67% |
| [Separate phase run](heap-phases.json.xz), index | 8.80% | 6.41% |
| Separate phase run, sweep | 6.75% | 4.63% |
| Separate phase run, rest of GC including marking | 6.57% | 5.51% |

The original run had 5,482 Flight and 21,987 HTML samples. The phase run moved indexing and sweeping into separate Wasm functions for attribution. It had 2,726 and 12,324 samples respectively. The two runs have different totals. Indexing and sweeping together accounted for 70% of sampled GC time on Flight and 67% on HTML in the phase run.

Across 160 alternating Flight and HTML pairs, 10 full and 63 minor collections indexed 6,303,700 blocks and swept 6,290,561. The collector marked 698,213 blocks, counting survivors again each time. Peak linear memory was 16,187,392 bytes. The [lifetime probe](heap-trace.json.xz) and the [original heap probe](heap-base.json.xz) agreed on collection positions, region bounds, mark counts and memory size on every response.

### Effect on request CPU

The [40 uninstrumented trials](set.md#react-router-on-local-workerd) used identical Wasm hashes. We grouped warm request positions by whether the separate probe collected there. The table shows the median across trials of mean process CPU per response in each group, after dropping the first 60 pairs.

| Route | Positions without GC in probe | CPU | Positions with GC in probe | CPU |
|---|---:|---:|---:|---:|
| Flight | 87 | 2.728 ms | 13 | 8.075 ms |
| HTML | 67 | 7.876 ms | 33 | 10.451 ms |

This association includes other work at the same positions. Timed runs had no GC events recorded, so the differences cannot be interpreted as measured pause durations. Alternating routes also let allocations on one route trigger collection on the next.

## What gets allocated

The session including initialization made 5,368,356 calls to `alloc`, requesting 574,058,537 bytes. Headers, alignment and size classes brought that to 623,819,304 reserved bytes, of which 607,376,944 came from free lists. These are cumulative bytes. Scratch space obtained directly from `alloc_raw` is outside these totals.

| Per response, excluding initialization | Flight | HTML |
|---|---:|---:|
| Allocation calls | 7,886 | 25,653 |
| Requested bytes | 857,599 | 2,728,195 |
| Reserved bytes | 932,863 | 2,963,821 |

The following columns show requested bytes per response for selected direct callers and the fraction of each caller's **reserved bytes** marked at the first collection covering them, pooled across the session. A collection can cover allocations from several requests.

| Direct caller | Flight | HTML | Live at first trace |
|---|---:|---:|---:|
| Initial arrays | 110,838 | 444,838 | 2.75% |
| Property storage | 151,968 | 376,030 | 6.47% |
| String concatenation | 75,406 | 224,266 | 2.40% |
| New objects | 45,571 | 190,905 | 4.67% |
| JSON buffer growth | 103,130 | 172,426 | 1.02% |
| RegExp compilation | 72,737 | 142,608 | 1.22% |
| Array growth | 4,087 | 45,308 | 2.09% |

The [probe](../../../tests/fixtures/edge/profile-lifetimes.mjs) tracks address ranges from allocator exit until the first trace covering them. It follows split reservations and checks mark words before sweep. Of 615,420,480 bytes traced for the first time, 27,377,248 were marked. Another 38,912 bytes were rewound before tracing and 8,359,912 remained unobserved at shutdown. These last two groups are excluded from the survival rate. A conservative mark can retain an otherwise dead object.

The profiler captured the nearest visible generated JavaScript caller for all requests of at least 4 KiB and sampled about one in 64 smaller requests. On HTML, `asciiBytesToString` (IR 146) accounted for six large array reservations averaging **135,197 bytes combined** per response. Across the session, 236,475 of 758,898 four-slot arrays had zero length at first trace. That snapshot cannot establish whether they were always empty. Shrinking every array could increase growth and copying.

## Two experiments worth pursuing

**Short term — reuse compiled RegExp programs.** The generated route matcher `bo` (IR 1815) repeatedly transforms route strings with regular expressions. Sampled stacks attribute about 47 KB of direct RegExp compilation requests per response to it on each route. The [RegExp constructor](../../../src/rt_regex.goose) creates a fresh object and invokes the compiler even for repeated sources and flags.

The diagnostic host simulated least-recently-used caches keyed by exact source bytes and flags, cleared at every GC. It never reused a real program.

| Entries | Hits out of 38,594 compilations | Direct requested bytes on hits | Share of all requested bytes |
|---|---:|---:|---:|
| 16 | 34,754 | 30,955,704 | 5.39% |
| 64 | 36,949 | 33,005,424 | 5.75% |

Start with 16 entries. The extra 48 buy only 0.36 percentage points of potential allocation savings. This is a bounded runtime change, but it requires checking program immutability, keeping object identity and `lastIndex` independent, preserving errors and clearing weak pointers before recycling. Compilation itself appeared on 1.04% of Flight and 0.55% of HTML Wasm stacks. Neither the hit rate nor those sample shares predict the net CPU gain. Measure full sessions with lookup overhead included.

**Longer term — skip per-block work in dead regions.** We checked each complete aligned region in the actual sweep range, excluding the suffix already returned to the bump allocator. A marked block pins every region it overlaps. The counts include repeated visits across collections.

| Region size | Regions with no marks | Swept block headers inside them |
|---|---:|---:|
| 4 KiB | 147,149 / 212,989 | 4,257,037 / 6,290,561 (67.67%) |
| 64 KiB | 5,935 / 13,240 | 2,816,560 / 6,290,561 (44.77%) |

Start with 4 KiB regions. A collector could track regions during marking and recycle runs of unmarked regions together. This is a substantial change to free lists and boundary metadata. Dead blocks can straddle a region boundary and live interior pointers must still resolve to their owning block. The coverage is an upper bound on headers potentially skipped. Sweep currently takes 6.75% of Flight and 4.63% of HTML Wasm samples. Indexing would still visit every block unless its design also changes.

## Native edge handlers

[Native x64 cycle samples](heap-handlers.json.xz) and [separate allocation counters](heap-alloc.json.xz) use the same six fixtures. CPU shares are medians across sampling periods. Requested bytes per batch use the difference between 4,096 and eight batches after the same startup and warmup.

| Handler | GC | Allocator | Requested bytes per batch | Largest direct site |
|---|---:|---:|---:|---|
| JSON API | 6.1% | 2.7% | 37,292 | JSON parsing, 30.9% |
| Router | 8.0% | 3.6% | 17,931 | `respond`, 47.5% |
| Query | 5.1% | 3.7% | 39,981 | `respond`, 24.3% |
| Middleware | 9.4% | 3.7% | 13,492 | `respond`, 72.1% |
| Edge HTML | 10.6% | 6.5% | 112,312 | JSON parsing, 17.1% |
| Nested results | 9.5% | 4.2% | 72,394 | JSON builtin, 20.1% |

The generated `respond` site reserves 152 bytes for a response record and its nested headers together. It runs 56 times per router batch and 64 times per middleware or query batch. The fixture retains the responses in an array. Any attempt to remove those allocations must preserve distinct observable objects.

## Reproduction

Measured December 17, 2026 on a shared Ryzen 7 7800X3D, Linux x64, goosew v2026.6-2, wtime-aot v0.14.0, Node 26.15.0, workerd 2026-12-16 and WABT. Follow the [storefront setup](split.md#reproduction). Use the release compiler from the linked revision with the profiling scripts from this report. Each Worker CPU run warms 80 pairs and samples four blocks of 300 requests at one of three intervals. All probes check outputs against Node. Probe timings are excluded.

```bash
d=docs/benchmarks/2026-12-17
common=(--dd build/rsc/dd --workerd build/opt/worker/node_modules/.bin/workerd)
taskset -c 5 python3 -Bu tests/profile_render.py "${common[@]}" --json build/plain.json
taskset -c 5 python3 -Bu tests/profile_render.py "${common[@]}" --gc-phases --json build/phases.json
taskset -c 7 python3 -Bu tests/profile_render_gc.py "${common[@]}" --json build/base.json
taskset -c 6 python3 -Bu tests/profile_render_gc.py "${common[@]}" --lifetimes --json build/trace.json
taskset -c 4 python3 -Bu tests/profile_handlers.py --all-handlers --node "$(command -v node)" --cli "$PWD/build/bin/scriptw" --batches 4096 --out build/handlers.json
taskset -c 6 python3 -Bu tests/profile_allocations.py --batches 4096 --out build/alloc.json
```

Read the archived reports or substitute the matching local JSON files. Omit `--sessions` for builds with different Wasm hashes. The [report tool](../../../scripts/report_lifetimes.py) also checks the independent allocation totals across initialization and the first 20 pairs.

```bash
d=docs/benchmarks/2026-12-17
python3 scripts/report_lifetimes.py "$d/heap-trace.json.xz" --control "$d/heap-base.json.xz" --worker "$d/heap-plain.json.xz" --sessions "$d"/set-{isolated,combined,compare}.json.xz
python3 scripts/report_render.py "$d/heap-phases.json.xz"
python3 scripts/report_hotspots.py --native "$d/heap-handlers.json.xz" --worker "$d/heap-plain.json.xz" --svg "$d/heap.svg"
```

## Verification

The build passed 357 differential and related checks with Node 24.19.0 and 16 embedding tests. On December 17, 2026 the following [pinned Test262 subset](https://github.com/tc39/test262/tree/61dc4de40b466df629a796773055b825e7a9e8fe) ran under wtime-aot x64 baseline in both applicable modes. Across 70 files, 140 executions passed, 0 failed and 0 were unsupported.

```bash
mkdir -p build/opt/current-gc
paths=built-ins/RegExp/prototype/test,built-ins/Array/prototype/push
taskset -c 4,5,6 python3 -Bu scripts/run_test262.py --paths "$paths" --both-modes --runner wtime-aot --jobs 3 --timeout 60 --json build/opt/current-gc/subset.json
```
