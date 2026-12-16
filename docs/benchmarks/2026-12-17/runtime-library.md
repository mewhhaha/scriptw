# Offline runtime linking

The [first slice of #64](https://github.com/mewhhaha/scriptw/issues/64) reduces delivered code size. The extra build time and memory make it an opt-in tool. It runs after ordinary emission, so a warm library still pays for helper generation, validation and disassembly.

## Usage

Use a release build, Python 3 and WABT with exception handling and tail calls. Omitting `--library` keeps the compiler's ordinary binary. Both modes validate the module. Use `--target embedded` for worker builds.

```sh
python3 scripts/link_runtime.py app.js --library build/runtime -o build/app.wasm >build/retention.json
python3 tests/test_runtime_library.py
taskset -c 7 python3 tests/bench_runtime_library.py --node /path/to/node --out build/library.json
```

The version key includes the target and a digest of the complete compiler, including the value layout, runtime ABI and enabled features. String and JSON helpers have immutable instruction templates with relocation slots for direct calls, globals, indirect call signatures and integer constants. A hit must match the complete expected template. The application supplies the bindings. Indices use the current module's signatures and compact live function order. Every exported function, import and table slot is a root, including callbacks. The graph follows ordinary and tail calls, including generic guard misses. Unknown dynamic references fail linking. Each retained function reports a shortest path using its original function indices.

The current ABI embeds absolute data addresses in constants and in memory. All active segments therefore remain initialization roots at their original offsets. Payloads of 128 bytes or more use immutable library entries. Small constants stay inline. Instances receive independent memories, globals and tables. Neither the library nor a download is required at execution time. Minimal WASI bypasses relocation entirely. A longer-term implementation could emit symbolic address dependencies in Goose and resolve them before serializing code. That would permit data pruning and remove the WABT round trip at the cost of changing helper emission throughout the runtime.

## Measurements

[Raw samples](runtime-library.json.xz) from 645404bc8, Linux x64 CPU 7, Ryzen 7 7800X3D, optimized wtime-aot v0.14.0, Node 26.15.0. All 18 JSON programs, 20 string programs and six standalone handlers produced matching output on native and portable WASI with and without linking. The embedded run checked six worker libraries. Separate integration tests compared serial and concurrent builds in different orders, checked reflection, exceptions and callbacks, and exercised two live instances of a stateful module.

Median sizes in bytes show ordinary → linked. Code and data columns exclude section headers.

| Group | Code | Data | Wasm | Native |
| --- | ---: | ---: | ---: | ---: |
| Standalone edge | 129,483 → 122,926 | 22,676 → 22,676 | 153,736 → 146,994 | 312,544 → 300,896 |
| Embedded edge | 457,852 → 452,022 | 1,407,052 → 1,407,052 | 1,867,186 → 1,861,187 | 2,452,120 → 2,439,832 |
| JSON | 121,918 → 114,703 | 23,191 → 23,191 | 146,782 → 139,534 | 291,392 → 278,256 |
| Strings | 121,980 → 114,833 | 18,545 → 18,545 | 142,414 → 135,086 | 287,088 → 272,560 |

Median JS-to-Wasm build wall times include process launch. Each input has one ordinary build, an initial shared-library build, a repeat with all its units present and a separate build with an empty library. All three library builds had to emit identical bytes. Peak RSS is Linux child high water in KiB for the ordinary and shared builds. The extra AOT step produces the native sizes above.

| Group | Ordinary ms | Empty ms | Reused ms | Peak RSS KiB | AOT ms |
| --- | ---: | ---: | ---: | ---: | ---: |
| Standalone edge | 7.87 | 393.70 | 387.30 | 27,940 → 67,344 | 66 → 66 |
| Embedded edge | 23.26 | 1280.33 | 1167.87 | 44,406 → 106,364 | 225 → 216 |
| JSON | 8.79 | 434.73 | 382.36 | 28,742 → 66,204 | 83 → 74 |
| Strings | 12.20 | 463.63 | 533.73 | 27,966 → 66,228 | 105 → 95 |

Cache footprint is separate from delivered bytes. The two target directories held 280,900 standalone and 1,451,606 embedded payload bytes, excluding filesystem metadata.

Each embedded worker ran seven instances with one first call and 48 repeated calls apiece. The table gives median process CPU µs across these instances. Small differences on the shared machine are inconclusive.

| Build | Initialize | First call | Repeated call |
| --- | ---: | ---: | ---: |
| stock | 943.05 | 289.00 | 185.85 |
| library | 940.65 | 283.55 | 180.83 |
