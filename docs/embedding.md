# Embedding Scriptw

Build one portable module or precompile it to a shared library. Both use the same compiled functions, heap, exception handling and Promise queue as the standalone WASI command. The embedded module imports a small host interface and exposes reusable entry points. The examples below run from the repository root on Linux after `./build.sh`.

```sh
cat > build/counter.mjs <<'JS'
let n = 0;
export function count(s) { return (++n) + ":" + s }
JS
build/bin/scriptw build embedded build/counter.mjs -o build/counter.wasm
build/bin/scriptw precompile --embedded build/counter.mjs -o build/counter.so
```

## Native host

The [Python binding](../scripts/scriptw_embed.py) uses the standard library and the shared library produced by `wtime-aot`. Use trusted artifacts and snapshots only. Loading a native library runs code in the host process. Memory limits apply to guest linear memory and provide no CPU deadline or process isolation.

```python
from scripts.scriptw_embed import Program

program = Program("build/counter.so")
with program.instantiate() as app:
    assert app.call("count", "alpha") == "1:alpha"
    image = app.snapshot()
    assert app.call("count", "beta") == "2:beta"
    app.restore(image)
    assert app.call("count", "gamma") == "2:gamma"

with program.instantiate(image) as clone:
    assert clone.call("count", "delta") == "2:delta"

assert program.map(image, "count", ["x", "y"], workers=2) == ["2:x", "2:y"]
```

- A `Program` owns the native code. An `Instance` owns one heap. A fresh instance runs the entry script once. Restoring an image skips that initialization and keeps the receiving instance's host bindings.
- A `.mjs` entry or `--module` exposes the entry module's live exports. A script uses properties of the global object, including top-level function declarations. Call a handler by name. Omitting the argument passes zero arguments. Passing `""` passes one empty string. Results use JavaScript string conversion. For structured data, encode and decode JSON in the caller and handler.
- Each call drains the job queue. A thrown value or rejected Promise raises `GuestError`. A Promise still unsettled at the checkpoint raises `PendingError`. Both allow further calls. A native trap or failed output callback closes the affected instance. Concurrent and reentrant access to an instance raises `RuntimeError`.
- `instantiate(write=callback, max_pages=limit)` accepts a callback taking a file descriptor (1 or 2) and a chunk of bytes. A single line can span multiple callbacks. The default writes to standard output and standard error. Each page is 65,536 bytes. Zero selects the runtime default.
- `app.collect()` requests a collection while idle. `app.memory_bytes` includes reusable space. Wasm memory can grow and retain pages after collection. A snapshot copies the private portion of the used address range, including static data, free blocks and mutable globals. It can contain prior request data. Treat it as private to its owning program. Capture a clean image before accepting requests. Outstanding atomic waits prevent capture.
- `map` runs native calls on worker threads and returns results in input order. Each worker restores the same image before processing the next input. Workers share compiled code and have independent JavaScript heaps. To share data across workers, link the same `SharedBuffer` into their program. The Test262 agent scheduler remains cooperative.

### Automatic collection

The embedded collector keeps objects at stable addresses. After a full collection it keeps the dense start of the heap as the old generation, unless that holds less than half of the live data. Holes in that region, up to an eighth of the live range, can stay unavailable for allocation. The next collections between jobs scan the region for references to younger objects and reclaim space only in the younger generation. Objects reachable solely from dead older objects can survive until the next full collection. That one follows after 15 such collections, or once the live data has grown by half.

Creating a `WeakRef` or `FinalizationRegistry` calls for a full trace at the next job-boundary collection. Live weak references and registries keep full tracing enabled. Minor collections retain weak map and weak set entries until a full trace can check their keys. Explicit `app.collect()` and successful idle maintenance always trace both generations. Snapshots preserve the generation boundary and collection counters.

### Optional idle maintenance

After copying a response, a serial host can call `app.maintain()` when its queue is empty and it expects enough idle time for a full collection. It returns `True` if it collected. The host owns the scheduling decision. Leave this off while requests are queued or when a pause would delay the next arrival. The usual collection checks at reservations, job boundaries and loop checkpoints still run.

```python
response = app.call("render", path)
send_response(response)
if not pending_requests and expected_idle_ms > pause_budget_ms:
    app.maintain()
```

A collection runs synchronously and may run cleanup callbacks and their jobs. Measure pauses with your own heap and allow headroom. Once started, collection cannot be interrupted. A later call can still trigger automatic collection, especially when several requests arrive in a burst.

The hook considers bytes allocated since collection, including reused blocks. The limit follows the live heap: four times the bytes that survived the last collection, but at least 2 MiB and at most 8 MiB. A large heap waits for its own size up to 8 MiB. The hook collects at that limit, or at three quarters of it when the last request added at least a quarter without an intervening collection. It skips outstanding atomic waits. Use `app.gc_count` to count full and partial collections, including forced collections. Restoring a snapshot also restores the counter. Rebuild older embedded modules before using either new operation.

## Dynamic imports and code splitting

Scriptw compiles all candidate modules ahead of time. A normal build produces one Wasm file. A dynamic import evaluates its module on demand and returns a promise. Static imports, re-exports and dynamic imports of the same linked module share live bindings and evaluation state.

The compiler can discover relative string literals, variable initializers, string concatenation, untagged templates and conditional alternatives. For example, both languages below are linked, and only the selected module runs. The condition, specifier and import options still execute in JavaScript order.

```js
export async function greet(locale) {
  const language = locale === "sv" ? "sv" : "en";
  const messages = await import(`./lang/${language}.mjs`);
  return messages.hello;
}
```

Discovery is conservative. Same-name bindings and relative literals in a file with computed imports can add candidates. Expansion is bounded to 128 alternatives per expression with nesting and work limits. For runtime values such as a request parameter, use a repeatable, quoted `--additional-module` pattern to select JavaScript files under the entry directory. This also works for imports from nested modules. Files outside that directory and unmatched patterns are rejected. Only a linked request can resolve. Other specifiers reject with a `TypeError`, even if matching source files exist at runtime.

```sh
# One native artifact with lazy evaluation
build/bin/scriptw precompile --embedded --additional-module 'lang/**/*.mjs' worker.mjs

# Portable worker with lazy code loading
build/bin/scriptw build embedded --split --additional-module 'lang/**/*.mjs' worker.mjs -o dist/worker.wasm

# Standalone example using the bundled Node host for split files
build/bin/scriptw build wasi --split app.mjs -o dist/app.wasm
build/bin/scriptw run --split dist/app.wasm
```

Like [Wrangler's partial bundling](https://developers.cloudflare.com/workers/wrangler/bundling/), the split build ships additional code beside an entry point. Scriptw uses its own Wasm format and CLI. `--split` keeps the transitive static dependencies of the entry together. Each JavaScript module reachable only through dynamic imports gets one file under `<output>.chunks/<id>.wasm`, including dependencies shared by several lazy modules. A script that imports the same module statically and dynamically keeps it in the entry. Data modules, shared literals, namespace records and the runtime stay in the entry. Small modules may cost more total bytes after splitting.

Deploy the entry and its chunks together from one build. The host can cache compiled Wasm modules across requests. Instantiate each chunk against the requesting instance, since memory, globals, exception tags and the function table belong to that instance. Only load trusted chunks from the matching deployment. The loader receives an integer from compiled code. Never use a request string as a filesystem path.

A split entry with lazy modules imports `scriptw:chunks.load(i32) -> i32`. The loader synchronously installs the requested module by instantiating it with the entry exports under `entry`. Its active segments populate reserved table slots, replace lazy closure targets at their existing indices and install source ranges for reflection. Calls to functions in the same chunk can use local Wasm indices. Calls into another unloaded chunk still go through lazy dispatch. The entry checks the slot before dispatch, so returning without installing the chunk produces a catchable load error. Return zero on failure instead of throwing a host exception. For example, a host with precompiled chunks can use the following adapter.

```js
function instantiateWorker(module, imports, chunks) {
  const app = new WebAssembly.Instance(module, {
    ...imports,
    "scriptw:chunks": {
      load(id) {
        const chunk = chunks.get(id);
        if (!chunk) return 0;
        try {
          new WebAssembly.Instance(chunk, { entry: app.exports });
          return 1;
        } catch {
          return 0;
        }
      }
    }
  });
  app.exports._initialize();
  return app;
}
```

The [portable worker test](../tests/test_embedding.py) demonstrates loading on the first request and isolation across instances. Native wtime-aot executables and shared libraries use the default single-file graph. A split WASI build requires a chunk-aware host such as `scriptw run --split`.

## Adding web and edge APIs

Use `--preload` to install APIs from ordinary JavaScript modules without editing the application bundle. Each initializer is a side-effect import before the entry's own imports. Scriptw compiles all of them to the same Wasm module. There is no runtime source loader. Preloads run once per instance, share the application's global object and keep their own lexical bindings. The entry retains its exports. Restoring a snapshot also restores the initialized globals.

Import `encode`, `decode`, `decodeStrict` and `decodeRange` from `scriptw:utf8` for one-shot UTF-8 conversion. These functions compile into the Wasm module on standalone and embedded targets. They require no host callbacks or `--link` declarations. Here is a preload that supplies the `encode` method of `TextEncoder`.

```sh
mkdir -p build/edge
cat > build/edge/install.mjs <<'JS'
import { encode } from "scriptw:utf8";
globalThis.TextEncoder = class TextEncoder {
  encode(text = "") { return encode(String(text)); }
};
JS
cat > build/edge/app.mjs <<'JS'
const encoder = new TextEncoder();
export function length(text) { return encoder.encode(text).length; }
JS
build/bin/scriptw precompile --embedded \
  --preload build/edge/install.mjs build/edge/app.mjs -o build/edge/app.so
PYTHONPATH=scripts python3 - <<'PYTHON'
from scriptw_embed import Program
with Program("build/edge/app.so").instantiate() as app:
    assert app.call("length", "café") == "5"
PYTHON
```

`encode` accepts a primitive string and returns a fresh `Uint8Array`. It replaces lone surrogates with U+FFFD. `decode` copies the visible bytes of an attached, in-bounds `Uint8Array`, preserves a leading BOM and replaces malformed sequences with U+FFFD. `decodeStrict` accepts the same views and preserves the BOM, but throws `TypeError` on malformed UTF-8, including encoded surrogates and incomplete sequences. Both decoders validate a private copy, including for shared buffers. Other inputs throw `TypeError`. Applications provide any streaming state, BOM removal or global API wrappers.

When a caller already supplies a backing buffer and byte bounds, `decodeRange(buffer, offset, length)` avoids creating a temporary view. It accepts an attached `ArrayBuffer` or `SharedArrayBuffer` and two required primitive numbers. It uses the current byte length, preserves a leading BOM and replaces malformed input just like `decode`. A wrong type or detached buffer throws `TypeError`. Fractional, negative, nonfinite or out-of-bounds indices throw `RangeError`. A zero-length range at the end is valid. The [DD preload](../tests/fixtures/edge/utf8-range.mjs) uses this function directly. If you already have a `Uint8Array`, pass it to `decode`.

Supply the APIs your application needs. A pure JavaScript preload without native imports also works for standalone WASI. For example, `build/bin/scriptw run --preload network.mjs --preload timers.mjs app.mjs` links two modules in order. Relative imports resolve from the importing file. Normal ES module rules apply to cycles, duplicate imports and top-level await. If one initializer depends on another asynchronous initializer, express that dependency with an import.

Use a file entry ending in `.mjs` or pass `--module`. The same option works for `check`, `dump-ir`, `build`, `precompile` and `run`. Paths on the command line resolve against the working directory. The compiler receives filesystem access to the entry and preload directories. Use dedicated directories containing only the sources you want to make available to the build. Preloads are trusted code in the same realm as the application.

### React Router integration check

[The optional test](../tests/test_react.py) takes a production Vite worker and the web API sources from a [DD Goose checkout](https://github.com/mewhhaha/dd/tree/e211adcd6cc96781ac50a3e5d03aaf938c4733b6). Build DD's `examples/vite-react-router-rsc` with its workspace dependencies installed, then run this from Scriptw.

```sh
python3 tests/test_react.py --dd ../dd --rounds 64
```

For a paired comparison, add `--previous /path/to/other/build/bin/scriptw --build-rounds 5`. Both compilers must support the same embedding interface and preload flags. Use `--codec host` if the other compiler lacks `scriptw:utf8`. The check alternates build and request order, validates each response against Node, and reports median wall and CPU times. Repeated builds discard one warmup and renders discard the first request per route. Build CPU sums all child threads, including native compilation. Render CPU includes any in-process host callbacks.

Pass `--worker /path/to/worker.js` for a bundle built elsewhere. The test compiles the entire worker, including React, React Router and the storefront, with DD's `src/dd_url.js` and `src/dd_web_runtime.js`. It checks Flight and HTML against Node with the same host, comparing status, content type, request counter and full body except displayed elapsed milliseconds. It runs native WASI, portable WASI and a reusable native instance, all with `scriptw:utf8`. The test and both React benchmarks accept `--codec host` to use Python callbacks in the embedded worker and DD’s JavaScript codecs on WASI. Timings cover embedded calls, including serialization, with the first call per route excluded.

This is a serial, in-process test. It uses a fixed session, in-memory KV and Memory fixtures, and a microtask scheduler for timers and async context. It does not exercise DD's HTTP server, persistent storage, concurrent requests, WebSockets or real timer delays.

The [queue benchmark](../tests/bench_react_gc.py) runs the same worker with maintenance disabled and enabled on fresh instances. It first keeps a fixed number of requests outstanding. It then admits batches of that size with a gap after the last response. It checks every response against Node outside the timed queue. Latency includes queueing and any overrun from the previous gap. CPU per request includes maintenance. Results cover a serial instance and exclude network time.

```sh
python3 tests/bench_react_gc.py --dd ../dd --rounds 128 --depth 4 --gap-ms 10 --min-idle-ms 5 --json build/react-gc.json
```

The benchmark groups each route’s render CPU times by whether a collection ran during the call. These are whole-call times. A request can trigger collection of garbage left by earlier requests, so check both routes and the combined throughput. Use `--routes rsc` or `--routes html` to isolate a route. The default alternates them.

The 5 ms minimum is an adjustable benchmark setting. Try `--gap-ms 0.25 --min-idle-ms 0` to measure the cost of offering insufficient idle time.

## Host modules

Declare imports in a JSON file such as `host.json`. Use the same `--link host.json` option for `check`, `dump-ir`, `build embedded` and `precompile --embedded`.

```json
{"demo:host":{"scale":"number,number->number","counter":"shared:4"}}
```

Save the following guest as `scale.mjs`.

```js
import { scale, counter } from "demo:host";
export function next(value) {
  const id = Atomics.add(new Int32Array(counter), 0, 1);
  return id + ":" + scale(Number(value), 2);
}
```

```sh
./build/bin/scriptw precompile --embedded --link host.json scale.mjs -o scale.so
PYTHONPATH=scripts python3 - <<'PY'
from scriptw_embed import Linker, SharedBuffer
linker = Linker()
linker.define("demo:host", "scale", lambda x, y: x * y)
linker.define("demo:host", "counter", SharedBuffer(4))
program = linker.link("scale.so")
with program.instantiate() as app:
    image = app.snapshot()
    assert app.call("next", "3") == "0:6"
# Worker scheduling determines which input receives each unique ID.
rows = program.map(image, "next", ["4", "5"], workers=2)
assert sorted(row.split(":")[0] for row in rows) == ["1", "2"]
PY
```

The registry admits up to 256 named bindings. Bind every declared export before loading the library. Function signatures list up to 64 arguments followed by `->` and the result type. Examples include `->void`, `bytes->bytes` and `async string->string`.

- `number` accepts a primitive Number, `string` a primitive string and `bytes` a live Uint8Array view. The host receives a float, str or copied bytes respectively. Strings preserve isolated surrogates. Byte results create fresh views. Return `None` for `void`. Invalid arguments throw TypeError before entering the host.
- A function declared `async` runs in a thread pool and returns a JavaScript Promise. Python coroutine functions are supported. The instance drains host requests at job checkpoints, so even a losing operation in `Promise.race` can delay the host call's return. Callbacks may run concurrently. Raise `HostError` to throw or reject with a guest Error. Unexpected Python exceptions or invalid results discard the instance.
- `shared:N` exposes a fixed-size SharedArrayBuffer of N bytes. Native sharing requires the Linux x86-64 wtime-aot library backend with stable, page-aligned linear memory. Each buffer uses a shared file mapping in the reserved guest range. Use Atomics to coordinate concurrent access. Blocking waits and asynchronous waits share a notification queue per backing address. Snapshots exclude these pages. Restoring any worker leaves the live data intact. Guest-created buffers stay local. The cooperative Test262 host is separate.

## Portable Wasm protocol

The [portable integration test](../tests/test_embedding.py) shows a Node.js host. The three base imports are in module `scriptw` and take and return one `i64` each. For byte ranges, the low 32 bits hold the pointer and the high 32 bits hold the byte count.

| Import | Argument | Returned value |
| --- | --- | --- |
| `stdout`, `stderr` | Packed byte range | Number of bytes written |
| `clock` | 0 for real time or 1 for monotonic time | Nanoseconds |

The host must serialize operations, avoid reentry from callbacks and refresh its view of exported `memory` after any call that may grow it. Discard a trapped instance.

1. Call `_initialize()` once on a fresh instance, or restore a snapshot.
2. Encode the name and optional argument as UTF-8. Call `scriptw_reserve(totalBytes: i32) -> i32` and write the concatenated bytes at the returned address. The maximum combined length is 1,073,741,823 bytes.
3. Call `scriptw_call(nameBytes: i32) -> i32`. Set bit 31 of the byte count when omitting the argument. Status 0 indicates success, 1 indicates an exception and 2 indicates a pending Promise.
4. Read `scriptw_result() -> i64` and copy the packed result or error bytes before reserving input, collecting or saving. The Python host preserves isolated UTF-16 surrogates through UTF-8 surrogate pass-through.
5. Between calls, `scriptw_collect()` runs a full collection. `scriptw_save() -> i64` packs mutable globals into memory and returns the length to copy from address zero. A zero length means the instance has outstanding waits.
6. Restore only trusted bytes from the same compiled module into a fresh or idle instance. Grow its memory if necessary, copy the saved bytes to address zero, zero the unused suffix and call `scriptw_restore()`. Host callbacks and clocks remain local to the destination. The snapshot format is internal and can change between builds.

Two optional exports support idle maintenance. After step 4, `scriptw_maintain() -> i32` returns 1 for a collection or 0 for a no-op. As with `scriptw_collect`, a collection releases the previous result. Calling it with input reserved traps. The read-only `scriptw_gc_count() -> i64` reports the snapshot's cumulative collection count.

### Additional Wasm imports

[The portable linker test](../tests/test_linker.py) implements a numeric callback in Node. Each extra import uses the declared module name and a field of the form `name|signature`, with type codes `n`, `s`, `b`, `v`, a `>` before the result and an optional leading `!` for async. Each takes and returns an i64. Its input packs an operation in the upper 32 bits and a memory offset in the lower 32 bits. All fields are little-endian.

- Operation 0 submits a request. At offset +32 each argument occupies eight bytes, either an f64 or a pointer and byte count as two u32s. Copy inputs before returning. For async requests, operation 2 polls the same request offset. Return 1 while pending and 0 when ready.
- On completion write a numeric result at +24, or a u32 byte count at +20 for string and byte results. To report an error set the u32 at +16 to 1 and return the message as a string. Operation 1 supplies the destination offset for copying response bytes. The guest owns allocation. Strings use UTF-8 with surrogate pass-through.
- For synchronous string and byte results, a u32 value of 64 at +24 offers 64 bytes of response space at +32. After copying the arguments, a host can write a successful result there, set the byte count at +20 and write 1 as a u32 at +28 to skip operation 1. Leave +28 zero for larger results, errors or a host that uses the separate copy operation.
- Fields such as `counter|#4` reserve shared memory from byte 65536 in import order, rounded up individually to 64 KiB pages with a 256 MiB total limit. Exclude that entire range when copying or restoring snapshots. Other agents may view these bytes through the exported shared Wasm memory. The host must coordinate waits across all views. Operations 3, 4 and 5 request wait, notify and waitAsync. The record holds address (u32), width or notify count (u32), expected bits (u64) and timeout in milliseconds (f64). Operation 6 polls a queued wait by the same record offset. Return the number woken for notify. For waits return 0 for success, 1 for mismatch, 2 for timeout or 3 for queued.

The protocol is specific to this compiler and uses trusted in-process images. Known source is compiled ahead of time. Unmatched runtime-generated code raises `EvalError` in both modes.
