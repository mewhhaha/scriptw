# Offline runtime linking

The [first slice of #64](https://github.com/mewhhaha/scriptw/issues/64) reduces delivered code size. The extra build time and memory make it an opt-in tool. It runs after ordinary emission, so a warm library still pays for helper generation, relocation and validation.

## Usage

Use a release build, Python 3 and WABT with exception handling and tail calls. Omitting `--library` keeps the compiler's ordinary binary. Both modes validate the module. Use `--target embedded` for worker builds.

```sh
python3 scripts/link_runtime.py app.js --library build/runtime -o build/app.wasm >build/retention.json
python3 tests/test_runtime_library.py
taskset -c 7 python3 tests/bench_runtime_library.py --node /path/to/node --out build/library.json
```

The version key includes the target, the graph and linker implementations and a digest of the complete compiler, including the value layout, runtime ABI and enabled features. String and JSON helpers have immutable instruction templates with relocation slots for direct calls, globals, indirect call signatures and integer constants. A hit must match the complete expected template. The application supplies the bindings. Indices use the current module's signatures and compact live function order. Every exported function, import and table slot is a root, including callbacks. The graph follows ordinary and tail calls, including generic guard misses. Unknown dynamic references fail linking. Each retained function reports a shortest path using its original function indices.

The current ABI embeds absolute data addresses in constants and in memory. All active segments therefore remain initialization roots at their original offsets. Payloads of 128 bytes or more use immutable library entries. Small constants stay inline. Instances receive independent memories, globals and tables. Neither the library nor a download is required at execution time. Minimal WASI bypasses relocation entirely. A longer-term implementation could emit symbolic address dependencies in Goose and resolve them before serializing code. That would permit data pruning and remove the WABT round trip at the cost of changing helper emission throughout the runtime.

### Repeated builds

An exact input match reuses the checked dependency paths and relocation positions. The compressed plan contains no executable bodies. Every build binds the templates to the current module, checks the output digest on a plan hit and validates the emitted Wasm. Plan corruption fails the build. Use a private local cache as with other compiler artifacts. A new input requires fresh disassembly and graph analysis. The [earlier measurements](runtime-library.json.xz) include the original version without plans on a different compiler build.

## Measurements

[Raw samples](runtime-plans.json.xz) from a90ec85e0, Linux x64 CPU 7, Ryzen 7 7800X3D, optimized wtime-aot v0.14.0, Node 26.15.0. All 18 JSON programs, 20 string programs and six standalone handlers produced matching output on native and portable WASI with and without linking. The embedded run checked six worker libraries. Separate integration tests compared serial and concurrent builds in different orders, checked reflection, exceptions and callbacks, and exercised two live instances of a stateful module.

Median sizes in bytes show ordinary → linked. Code and data columns exclude section headers.

| Group | Code | Data | Wasm | Native |
| --- | ---: | ---: | ---: | ---: |
| Standalone edge | 129,702 → 123,144 | 22,676 → 22,676 | 153,954 → 147,212 | 312,992 → 301,376 |
| Embedded edge | 458,224 → 452,394 | 1,407,052 → 1,407,052 | 1,867,558 → 1,861,559 | 2,454,168 → 2,439,832 |
| JSON | 122,137 → 114,922 | 23,191 → 23,191 | 147,001 → 139,752 | 291,840 → 278,736 |
| Strings | 122,199 → 115,052 | 18,545 → 18,545 | 142,632 → 135,304 | 287,536 → 273,040 |

Median JS-to-Wasm build wall times include process launch. Each input has one ordinary build, an initial shared-library build, a repeat with all its units present and a separate build with an empty library. All three library builds had to emit identical bytes. Peak RSS is Linux child high water in KiB for the ordinary and shared builds. The extra AOT step produces the native sizes above.

| Group | Ordinary ms | Empty ms | Reused ms | Peak RSS KiB | AOT ms |
| --- | ---: | ---: | ---: | ---: | ---: |
| Standalone edge | 5.94 | 238.02 | 99.27 | 37,360 → 53,654 | 61 → 49 |
| Embedded edge | 16.97 | 653.11 | 148.97 | 48,388 → 100,186 | 166 → 164 |
| JSON | 6.11 | 253.43 | 107.38 | 36,290 → 53,560 | 54 → 53 |
| Strings | 7.45 | 295.21 | 118.16 | 36,264 → 53,564 | 62 → 58 |

Cache footprint is separate from delivered bytes. The two target directories held 1,024,526 standalone and 1,719,367 embedded bytes, including plans and excluding filesystem metadata.

Each embedded worker ran seven instances with one first call and 48 repeated calls apiece. The table gives median process CPU µs across these instances. Small differences on the shared machine are inconclusive.

| Build | Initialize | First call | Repeated call |
| --- | ---: | ---: | ---: |
| stock | 761.27 | 192.31 | 114.92 |
| library | 786.72 | 200.23 | 124.89 |
