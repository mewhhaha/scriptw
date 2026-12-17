# Native profiles of router and middleware

Preparing request records was the largest shared cost we could isolate. For routing, normalizing the path and splitting it into segments together cost about as much as preparing the requests. Both Node and Scriptw benefited when we moved that work outside the loop. Middleware showed no clear improvement from replacing the Map with two counters after precomputing the keys.

These are diagnostics for [#73](https://github.com/mewhhaha/scriptw/issues/73). The [six-handler comparison](preview-2.md) remains the reference for competitive timings. The controls below rely on these specific inputs and would change the behavior of arbitrary JavaScript.

## Native samples

[Raw samples by function, call counts and paired timings](handler-profile.json.xz) come from Linux x64 on a shared Ryzen 7 7800X3D, CPU 3, on December 17, 2026. Scriptw b6b0f448f emitted byte-identical Wasm to 9c2a2f6f1 for both profiles. Only compiler diagnostics changed.

We collected 118,680 router and 72,870 middleware samples. Each column gives the mean share and range across six processes. Each of two runs used three sampling periods of 1,000,003, 1,470,019 and 2,038,043 user cycles.

| Selected code | Router | Middleware |
| --- | ---: | ---: |
| Property and indexed reads | 14.9% (14.3–15.4) | 14.4% (13.7–15.3) |
| Generic call dispatcher | 8.7% (8.1–10.0) | 14.0% (12.6–15.1) |
| Collection | 10.3% (8.7–11.1) | 12.3% (11.6–12.9) |
| Number formatting | 8.9% (5.0–11.3) | 5.1% (4.5–5.7) |
| Allocation | 4.2% (3.1–5.9) | 5.4% (4.7–6.2) |
| Literal construction | 4.8% (4.3–5.7) | 9.2% (8.5–9.6) |
| Plain JSON walk and string writer | 6.5% (5.3–7.4) | 1.1% (1.0–1.2) |
| Compiled handle function | 5.7% (5.4–6.4) | 7.0% (6.5–7.5) |
| UTF-16 access | 3.3% (2.8–3.9) | 0.2% (0.2–0.3) |
| Regex methods including split | 2.9% (2.5–3.2) | 0.0% |
| Outside Wasm function ranges | 3.7% (3.3–4.5) | 5.4% (5.1–5.7) |

These are exclusive shares of sampled user-mode CPU cycles. A sample is assigned to the function containing its instruction pointer, including any code inlined there. The table shows selected functions and does not sum to 100%. In particular, the call dispatcher includes builtin fast paths such as dense appends and short Map reads. Its share includes useful work. Allocation and collection are separate from the record constructors that call them.

- Property reads group `get_receiver`, `prop_get`, `cached_get`, `index_read`, `record_slot` and `prop_find_own`. The latter two serve several operations. Number formatting groups `num_to_str` and `short_decimal`.
- Literal construction groups `new_literal`, `borrow_literal` and `literal_field`. Allocation groups `alloc` and `alloc_raw`. Collection groups `gc_collect` and `gc_mark`. The two JSON helpers are `json_plain` and `json_write_str`.
- In separate instrumented Wasm runs, router made 385 generic calls per batch and middleware made 314. Both made 128 pushes and 64 calls to the JS handler. Router also dispatched 64 suffix checks, 56 JSON serializations and 40 splits. Middleware dispatched 64 JSON serializations, 24 floor calls, 24 Map reads and four Map writes. Only about four middleware serializations per batch still entered `json_plain`.

## Controlled experiments

The wall columns give median µs per warm batch over 21 rounds. The CPU columns give median µs per batch and paired 95% bootstrap intervals for the Scriptw CPU ratio to the indicated reference. A ratio below one favors the control. The CPU run used 41 rounds. Each script handled 64 requests per batch. Absolute times differed substantially under shared machine load.

### Router

| Control | Scriptw wall | Node wall | Scriptw CPU | CPU reference | Ratio interval |
| --- | ---: | ---: | ---: | --- | ---: |
| Original | 34.00 | 25.33 | 28.13 | — | — |
| Prepared index strings | 31.00 | 24.00 | 30.62 | Original | 0.946–1.212 |
| Prepared bodies | 31.67 | 21.67 | 28.91 | Original | 0.859–1.127 |
| Omit root length check | 31.33 | 26.67 | 28.84 | Original | 0.863–1.150 |
| Prepared requests | 25.00 | 20.33 | 21.64 | Original | 0.672–0.869 |
| Normalized paths | 19.00 | 15.67 | 18.53 | Prepared requests | 0.729–0.922 |
| Prepared segments | 16.33 | 13.00 | 14.79 | Normalized paths | 0.756–0.929 |

### Middleware

| Control | Scriptw wall | Node wall | Scriptw CPU | CPU reference | Ratio interval |
| --- | ---: | ---: | ---: | --- | ---: |
| Original | 26.33 | 19.67 | 19.07 | — | — |
| Prepared requests | 22.00 | 17.33 | 12.33 | Original | 0.566–0.819 |
| Prepared minute string | 25.33 | 18.67 | 16.08 | Original | 0.696–1.136 |
| Prepared keys | 24.00 | 17.33 | 17.32 | Original | 0.755–1.079 |
| Two counters | 22.00 | 18.33 | 17.50 | Prepared keys | 0.822–1.253 |

### What changed

- Reusing all eight rotating request sets reduced router allocator calls from approximately 482 to 257 per batch and middleware from 344 to 202. Middleware performed 320 fewer literal field writes and 256 fewer indexed reads. This control also removes input-array creation, string work and 64 pushes. It cannot isolate the cost of the allocator alone.
- With requests already prepared, normalizing router paths ahead of time removed 72 generic calls and 64 UTF-16 helper calls. Preparing the path segments too removed 40 more generic calls, 40 array constructions and 128 string slices. The handler still read the segments and produced fresh responses.
- Formatting the router indices in advance removed all 64 number conversions but added 64 indexed reads. Preparing whole bodies also removed 64 concatenations. Neither change produced a clear CPU gain. The sampled formatting share alone overstates what a lookup table can recover.
- Preparing middleware keys cut Map key construction work and reduced allocator calls from 344 to 301. Replacing the Map with two counters removed just one more allocation. Neither CPU interval establishes a speedup. Changing source can also affect record shapes, JSON cache hits, and collection frequency.

### What to try next

A focused router experiment could keep a private split result as source offsets until code reads a segment. Preserve observable hooks and fall back when the array escapes. The segment control saved about 3.74 µs against the normalized CPU control. A guarded implementation would still need to scan the path, check assumptions and materialize used strings, so expect a smaller saving.

The larger shared project is escape analysis across callbacks. Avoid constructing records whose identity cannot be observed, starting with request headers. Hoisting request preparation saved about 6.5 µs on router and 6.7 µs on middleware in the CPU study. Those are estimates of the opportunity across the entire setup loop. Proving when callbacks can retain or mutate individual records requires more compiler work. The controls do not establish that either change would beat Node.

## Reproduction

Use a release build, Node 26.15.0, WABT, GNU readelf, a C compiler and optimized x64 wtime-aot v0.14.0. Native sampling requires permission to count user-mode hardware cycles for a child on Linux. Set `NODE` to the Node executable.

```sh
taskset -c 3 python3 -Bu tests/profile_handlers.py --node "$NODE" --out build/native.json
taskset -c 3 python3 -Bu tests/bench_handler_controls.py --node "$NODE" --rounds 21 --out build/wall.json
taskset -c 3 python3 -Bu tests/bench_handler_controls.py --node "$NODE" --native-cpu --rounds 41 --batches 1200 --out build/cpu.json
```

The native run uses optimized binaries with DWARF line tables. The sampler counts the whole process including 50 warmup batches, 240,000 timed batches and final output. It cross-checks every native frame range against Wasm body offsets and keeps samples outside these ranges separate. A second run reproduced the Wasm and output hashes and the exact call deltas. The entry counters use separate WABT-instrumented builds on Node WASI and subtract eight batches from 1,008 to remove startup and final output. Both counter builds print a constant timer line so a zero-millisecond run takes the same formatting path as a longer run.

The controls rotate order and discard two rounds. Warm wall time covers 3,000 batches after 50 warmups in a fresh process. CPU time includes startup, warmup and output divided by 1,250 batches. Every variant matched the original Node output for all eight input orders. Each timed invocation also checked the checksum and complete final response. The intervals use the [same paired bootstrap](../../../tests/report_peers.py) as the peer study.
