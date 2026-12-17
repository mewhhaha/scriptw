# First Flight compilation by JavaScript function

**A Flight request loads both React DOM HTML renderers.** In preview 3, the legacy browser initializer, the React Router response handler and the edge renderer initializer together account for 364,096 bytes of Liftoff machine code (12.7% of first Flight). All six highest-ranked functions appeared in the top 20 in every fresh process.

The generated RSC entry (`8#3464`) imports the SSR bundle (`ka`, `8#2321`) before calling `generateHTML`. The SSR bundle requires `react-dom/server.edge` at module scope. Its production wrapper initializes both the edge renderer (`hi`) and the legacy browser renderer (`gi`). Only afterwards does `routeRSCServerRequest` (`Kr`) recognize the `.rsc` suffix and return the Flight response. Those initializer times cover compiling the wrappers themselves. Nested functions compile separately.

## Top 20 by median compilation time

The [cold loading study](cold.md) used the DD React Router storefront. On 2026-12-17 we replayed its preview 3 split binaries in 25 fresh Node 26.15.0 processes on CPU 4 of the same shared Linux x64 host. Each process served health, then `/projects/runtime.rsc`. V8 compiled the same 676 functions during first Flight in all 25 runs. These are elapsed times reported by Liftoff with `--no-wasm-tier-up`. This [still allows some background optimization](html-chunk.md#host-behavior) on this Node build. They include scheduling noise and do not measure JavaScript execution or workerd request latency.

`8#` means a local index in `8.wasm` from the generated `worker.js`, copied as `worker.mjs`. For `app#`, the URL classes come from DD's [dd_url.js](https://github.com/mewhhaha/dd/blob/e211adcd6cc96781ac50a3e5d03aaf938c4733b6/src/dd_url.js) and the other JavaScript functions from [dd_web_runtime.js](https://github.com/mewhhaha/dd/blob/e211adcd6cc96781ac50a3e5d03aaf938c4733b6/src/dd_web_runtime.js). Locations use one-based lines and UTF-16 columns. Class constructors point to the class declaration. The project route is [ServerComponent](https://github.com/mewhhaha/dd/blob/e211adcd6cc96781ac50a3e5d03aaf938c4733b6/examples/vite-react-router-rsc/app/routes/project.tsx#L45).

| Rank | Wasm | Median µs | Native bytes | JS line:column | Generated JS | Source |
| ---: | --- | ---: | ---: | --- | --- | --- |
| 1 | 8#2291 | 6,796 | 106,800 | 43:2575 | `gi` | React DOM legacy browser renderer initializer |
| 2 | 8#1233 | 4,819 | 116,264 | 7:2270 | `Kr` | React Router routeRSCServerRequest |
| 3 | 8#1957 | 4,014 | 141,032 | 7:49834 | `hi` | React DOM edge renderer initializer |
| 4 | 8#3470 | 2,281 | 171,096 | 1:1 | `module` | Worker module initializer |
| 5 | 8#3045 | 1,800 | 65,148 | 90:36 | `ft` | React Flight renderModelDestructive |
| 6 | 8#3223 | 568 | 72,628 | 78:76407 | `nl` | React Flight server.edge initializer |
| 7 | app#507 | 510 | 36,436 | 453:3 | `utf8Decode` | DD UTF-8 decoder |
| 8 | 8#2595 | 508 | 49,152 | 78:39726 | `cs` | React Router callLoaderOrAction |
| 9 | 8#681 | 366 | 38,756 | 1:19043 | `fe` | Project route ServerComponent |
| 10 | 8#1556 | 338 | 31,644 | 7:21347 | `pi` | Flight client.edge initializer in the SSR bundle |
| 11 | 8#2673 | 329 | 35,972 | 78:47914 | `Hs` | React Router matchRSCServerRequest |
| 12 | 8#2717 | 308 | 31,544 | 78:55404 | `$s` | React Router getRSCRouteMatch |
| 13 | app#373 | 294 | 31,144 | 17:3 | `URLSearchParams` | DD URLSearchParams constructor |
| 14 | app#627 | 280 | 23,644 | 1028:3 | `initBody` | DD request and response body initialization |
| 15 | 8#2719 | 260 | 28,080 | 78:57220 | `tc` | React Router explodeLazyRoute |
| 16 | 8#2514 | 259 | 33,252 | 78:27765 | `l` | React Router static handler query |
| 17 | app#403 | 247 | 29,860 | 127:3 | `URL` | DD URL constructor |
| 18 | 8#3467 | 239 | 30,096 | 78:67307 | `ku` | RSC bundle initializer |
| 19 | 8#2321 | 237 | 28,416 | 7:8638 | `ka` | SSR bundle initializer |
| 20 | 8#1338 | 234 | 25,688 | 7:9698 | `ci` | React production initializer in the SSR bundle |
These 20 functions generated 1,126,652 of 2,876,104 machine-code bytes (39.2%). Their individual medians sum to 24,687 µs of 38,702 µs across all 676 functions (63.8%). A sum of medians is useful for ranking groups only. It cannot predict end-to-end time saved.

## Checking the original ranking

The original single trace had **two different top 20s**. Sorting by time captured 79.9% of reported compilation time and 30.5% of machine code. Sorting by machine code captured 39.6% of machine code and 45.6% of time. For example, the original slowest function, `8#2737`, took 19,228 µs in that trace and a median of 200 µs across the 25 repeats.

<details>
<summary>Original top 20 by elapsed time, with repeat medians</summary>

| Rank | Wasm | Median µs | Native bytes | JS line:column | Generated JS | Source |
| ---: | --- | ---: | ---: | --- | --- | --- |
| 1 | 8#2737 | 200 | 24,284 | 78:58412 | `lc callback` | React Router frameworkRoute lazy callback |
| 2 | 8#1957 | 4,014 | 141,032 | 7:49834 | `hi` | React DOM edge renderer initializer |
| 3 | 8#2291 | 6,796 | 106,800 | 43:2575 | `gi` | React DOM legacy browser renderer initializer |
| 4 | 8#1233 | 4,819 | 116,264 | 7:2270 | `Kr` | React Router routeRSCServerRequest |
| 5 | 8#2404 | 55 | 6,232 | 78:18719 | `forEach callback` | React Router flattenRoutes iterator |
| 6 | 8#1928 | 18 | 1,736 | 40:37758 | `lo` | React DOM ensureCorrectIsomorphicReactVersion |
| 7 | 8#3470 | 2,281 | 171,096 | 1:1 | `module` | Worker module initializer |
| 8 | 8#3045 | 1,800 | 65,148 | 90:36 | `ft` | React Flight renderModelDestructive |
| 9 | 8#2595 | 508 | 49,152 | 78:39726 | `cs` | React Router callLoaderOrAction |
| 10 | 8#2646 | 57 | 9,768 | 78:45669 | `reduce callback` | React Router getDocumentHeadersImpl reducer |
| 11 | 8#2527 | 161 | 18,572 | 78:32747 | `p` | React Router loadRouteData |
| 12 | 8#3467 | 239 | 30,096 | 78:67307 | `ku` | RSC bundle initializer |
| 13 | 8#2397 | 55 | 6,372 | 78:17455 | `co` | React Router matchRoutesImpl |
| 14 | app#536 | 20 | 2,276 | 648:5 | `_trigger` | DD AbortSignal._trigger |
| 15 | 8#3223 | 568 | 72,628 | 78:76407 | `nl` | React Flight server.edge initializer |
| 16 | 8#2514 | 259 | 33,252 | 78:27765 | `l` | React Router static handler query |
| 17 | 8#2727 | 128 | 14,676 | 78:57713 | `rc` | React Router getAdditionalRoutePatches |
| 18 | app#195 | 10 | 1,084 | — | — | [emit_join_fragments](../../../src/rt_replace.goose#L25) |
| 19 | 8#2816 | 16 | 1,800 | 78:65799 | `atomic callback` | DD incrementStmRequestCount transaction |
| 20 | 8#3464 | 36 | 6,296 | 96:56276 | `fetch` | React Router RSC entry fetch |

</details>

<details>
<summary>Top 20 by native code size, with repeat medians</summary>

| Rank | Wasm | Median µs | Native bytes | JS line:column | Generated JS | Source |
| ---: | --- | ---: | ---: | --- | --- | --- |
| 1 | 8#3470 | 2,281 | 171,096 | 1:1 | `module` | Worker module initializer |
| 2 | 8#1957 | 4,014 | 141,032 | 7:49834 | `hi` | React DOM edge renderer initializer |
| 3 | 8#1233 | 4,819 | 116,264 | 7:2270 | `Kr` | React Router routeRSCServerRequest |
| 4 | 8#2291 | 6,796 | 106,800 | 43:2575 | `gi` | React DOM legacy browser renderer initializer |
| 5 | 8#3223 | 568 | 72,628 | 78:76407 | `nl` | React Flight server.edge initializer |
| 6 | 8#3045 | 1,800 | 65,148 | 90:36 | `ft` | React Flight renderModelDestructive |
| 7 | 8#2595 | 508 | 49,152 | 78:39726 | `cs` | React Router callLoaderOrAction |
| 8 | 8#681 | 366 | 38,756 | 1:19043 | `fe` | Project route ServerComponent |
| 9 | app#507 | 510 | 36,436 | 453:3 | `utf8Decode` | DD UTF-8 decoder |
| 10 | 8#2673 | 329 | 35,972 | 78:47914 | `Hs` | React Router matchRSCServerRequest |
| 11 | 8#2514 | 259 | 33,252 | 78:27765 | `l` | React Router static handler query |
| 12 | 8#3420 | 192 | 31,644 | 96:23585 | `ll` | Flight client.edge initializer in the RSC bundle |
| 13 | 8#1556 | 338 | 31,644 | 7:21347 | `pi` | Flight client.edge initializer in the SSR bundle |
| 14 | 8#2717 | 308 | 31,544 | 78:55404 | `$s` | React Router getRSCRouteMatch |
| 15 | app#373 | 294 | 31,144 | 17:3 | `URLSearchParams` | DD URLSearchParams constructor |
| 16 | 8#3467 | 239 | 30,096 | 78:67307 | `ku` | RSC bundle initializer |
| 17 | app#403 | 247 | 29,860 | 127:3 | `URL` | DD URL constructor |
| 18 | app#186 | 203 | 29,568 | — | — | [emit_rx_compile](../../../src/rt_pattern.goose#L696) |
| 19 | 8#2321 | 237 | 28,416 | 7:8638 | `ka` | SSR bundle initializer |
| 20 | 8#2719 | 260 | 28,080 | 78:57220 | `tc` | React Router explodeLazyRoute |

</details>

## Follow-up

* **Worker prototype.** [Deferring SSR for Flight](defer-ssr.md) reduced launch through Flight by 10.3% in paired local trials. It moved work to the first HTML request.
* **Compiler experiment, higher effort.** Profile the instructions that create closures and initialize captured values in these wrappers. Try eliminating redundant stores where data flow proves the values cannot be observed. This could help both routes without changing import order, but needs checks for cycles, exceptions and escaping closures. The benefit is unmeasured.

## Verifying the map

The [data](flight-functions.json.xz) include artifact hashes, all 25 samples per function in microseconds, original timings and three rankings. The union of the three lists has 33 functions. There are 31 JavaScript spans and two native Wasm helpers emitted by Scriptw. The original measurements are in [cold.json.xz](cold.json.xz) under `profiles.candidate.builds.split.trace`.

1. Use the [cold benchmark setup](cold.md#reproduction) with preview 3. For each run, capture the output below. Keep the Liftoff events inside `cold.Flight` and exclude the nested installation phases. Match function index and body size against `wasm-objdump -x -j code` on all three binaries. Every pair identified one module here. We also checked that the three V8 module addresses agreed with this assignment in each process.
2. Inspect `wasm-objdump -x -j elem`. The generic functions use the entry's table slots, also present in [the second element segment of each chunk](../../../src/chunks.goose#L202). Fast entries immediately follow their generic entries when reserved. We checked these against a preview 3 `--explain` build. In chunk 8 the first local definition is 592 and the corresponding entry stub is 845. The entry and chunk indices differ by 253. The [runtime reservations](../../../src/codegen.goose#L3315) identify the two helpers.
3. In the archived build, instantiate the entry and both chunks in shared memory. Read the [function source table](../../../src/codegen.goose#L2704) at byte 17,984 plus eight times the slot. The two little-endian 32-bit words give the address and byte count. Subtract the source base (153,805 for the Worker, 40,818 for DD URL, 51,715 for DD web runtime). These addresses depend on the exact build. We checked each resulting range against a complete Babel syntax node.
4. To recover readable names, rebuild [DD](split.md#reproduction) with hidden source maps in both the Vite example's build config and the final Worker build in `packages/dd-vite/src/vite.js`. The resulting Worker matched the original SHA-256. Trace the minified positions through `worker.js.map` to the server build. In the data, `RSC` means `dist/react-router-rsc/server/index.js` and `SSR` means its sibling `__ssr_build/index.js`. Wrapper names come from the surrounding declarations in those files.

```sh
for i in $(seq 1 25); do
  TRACE_PHASE=1 taskset -c 4 node --no-wasm-tier-up --trace-wasm-compilation-times \
    tests/fixtures/edge/profile-cold.cjs "$bench/artifacts/split/app.wasm" > "$bench/$i.trace"
done
```

To print one exact JavaScript span from a matching DD checkout, run this from the Scriptw root. The stored offsets and lengths count UTF-8 bytes.

```sh
python3 - ../dd 8 1233 <<'PYTHON'
import hashlib, json, lzma, sys
from pathlib import Path

dd, module, index = sys.argv[1:]
with lzma.open("docs/benchmarks/2026-12-17/flight-functions.json.xz") as f:
    data = json.load(f)
r = next(row for row in data["functions"] if row["module"] == module and row["index"] == int(index))
if "file" not in r:
    sys.exit(r.get("origin", "Outside the mapped rankings"))
source = Path(dd) / ("examples/vite-react-router-rsc/dist/vite-react-router-rsc/worker.js"
                     if r["file"] == "worker.mjs" else "src/" + r["file"])
raw = source.read_bytes()
assert hashlib.sha256(raw).hexdigest() == data["sources"][r["file"]]
span = raw[r["offset"]:r["offset"] + r["length"]]
assert hashlib.sha256(span).hexdigest() == r["sha256"]
print(span.decode())
PYTHON
```

See the [closure initialization benchmark](closures.md) for a compiler change targeting the cost of creating functions in these initializers.
