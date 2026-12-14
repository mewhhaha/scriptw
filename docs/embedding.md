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

### Additional Wasm imports

[The portable linker test](../tests/test_linker.py) implements a numeric callback in Node. Each extra import uses the declared module name and a field of the form `name|signature`, with type codes `n`, `s`, `b`, `v`, a `>` before the result and an optional leading `!` for async. Each takes and returns an i64. Its input packs an operation in the upper 32 bits and a memory offset in the lower 32 bits. All fields are little-endian.

- Operation 0 submits a request. At offset +32 each argument occupies eight bytes, either an f64 or a pointer and byte count as two u32s. Copy inputs before returning. For async requests, operation 2 polls the same request offset. Return 1 while pending and 0 when ready.
- On completion write a numeric result at +24, or a u32 byte count at +20 for string and byte results. To report an error set the u32 at +16 to 1 and return the message as a string. Operation 1 supplies the destination offset for copying response bytes. The guest owns allocation. Strings use UTF-8 with surrogate pass-through.
- Fields such as `counter|#4` reserve shared memory from byte 65536 in import order, rounded up individually to 64 KiB pages with a 256 MiB total limit. Exclude that entire range when copying or restoring snapshots. Other agents may view these bytes through the exported shared Wasm memory. The host must coordinate waits across all views. Operations 3, 4 and 5 request wait, notify and waitAsync. The record holds address (u32), width or notify count (u32), expected bits (u64) and timeout in milliseconds (f64). Operation 6 polls a queued wait by the same record offset. Return the number woken for notify. For waits return 0 for success, 1 for mismatch, 2 for timeout or 3 for queued.

The protocol is specific to this compiler and uses trusted in-process images. Known source is compiled ahead of time. Unmatched runtime-generated code raises `EvalError` in both modes.
