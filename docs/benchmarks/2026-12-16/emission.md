# Embedded worker emission

On December 16, 2026, writing active data segments directly into the Wasm output reduced peak resident memory by 1.2 MiB for DD’s router and 1.3 MiB for its Hono cart. Both modules matched the previous encoder byte for byte.

## Compiler measurements

Medians of seven fresh processes per worker and encoder, alternating order on one Linux x64 CPU. Times are process CPU milliseconds. Peak RSS is the high-water mark reported by Linux at return. PSS is proportional set size at the same checkpoint.

| Worker | Encoder | Wasm bytes | Code generation ms | Total ms | Peak RSS MiB | Returned PSS MiB |
| --- | --- | ---: | ---: | ---: | ---: | ---: |
| Router | Previous | 2,096,765 | 9.03 | 12.67 | 31.30 | 28.29 |
| Router | Direct | 2,096,765 | 8.02 | 11.94 | 30.10 | 27.10 |
| Hono cart | Previous | 2,471,487 | 10.80 | 19.62 | 36.95 | 34.05 |
| Hono cart | Direct | 2,471,487 | 10.20 | 18.79 | 35.63 | 32.72 |

A separate run compiled each input eight times in one process, clearing and reusing the output array. PSS after return stayed at 26.98 MiB for the router and 33.07 MiB for the cart with the new encoder. These checkpoints include reusable capacity and shared code pages. They do not measure live allocation sizes.

## Method

We used the [compiler probe in issue #60](https://github.com/mewhhaha/scriptw/issues/60) with [DD d75a1a8](https://github.com/mewhhaha/dd/tree/d75a1a811b5e4e650b41cad950f91c8a6e73cb14), its patched Scriptw cb962733e, and Goosew v2026.6-2. Only the data section encoder changed between builds. The probe stopped after source assembly, after each compiler phase and on return so the parent could read the process CPU clock, smaps_rollup and VmHWM. Total time starts after source assembly. These figures exclude Wasm validation, native compilation of the worker and server startup.

For a separate functional check, we built DD with the new encoder, required native Scriptw execution and deployed the Hono worker with Memory and KV. All 25 consecutive cart requests returned HTTP 200 with the expected empty cart and a Memory counter that increased by exactly one.

## Direct clock calls and static Math access

The [issue #59 examples](https://github.com/mewhhaha/scriptw/issues/59) each export a default object with a `fetch()` method. We built each expression in a separate module with `build/bin/scriptw build embedded --module` and searched the output for the full 972,831-byte table from `src/locale_data.goose`.

| Return expression | Previous bytes | New bytes | Full table in new build |
| --- | ---: | ---: | --- |
| `42` | 217,591 | 217,591 | No |
| `Date.now()` | 1,857,183 | 218,447 | No |
| `globalThis.Math.abs(-42)` | 1,857,238 | 218,302 | No |
| `globalThis.Date.now()` | 1,857,210 | 218,473 | No |
| `globalThis[globalThis.key]` | 1,857,208 | 1,857,208 | Yes |
| `Date` | 1,856,673 | 1,856,673 | Yes |
| `(Date.now = () => 1, Date.now())` | 1,857,329 | 1,857,329 | Yes |
| `new Intl.DateTimeFormat("en").format(Date.now())` | 1,857,505 | 1,857,505 | Yes |

The compiler keeps the original global and method lookups. A direct zero-argument clock call can use the host clock without calendar and formatting services. A dynamic global read can still reach any constructor. DD's structured codec uses `globalThis[name]` and constructs dates. Rebuilding both DD workers with the change left the router at 2,096,765 bytes and the Hono cart at 2,471,487 bytes, both byte-identical to their previous builds.

On December 16, 2026 the following pinned Test262 subset ran 54 files on the x64 wtime-aot baseline runner. It recorded 108 passes, 0 failures and 0 unsupported executions.

```sh
python3 -Bu scripts/run_test262.py --paths built-ins/Date/now,built-ins/Math/abs,intl402/Intl/getCanonicalLocales,staging/sm/global/globalThis-enumeration.js,built-ins/ShadowRealm/prototype/evaluate/globalthis-available-properties.js --both-modes --runner wtime-aot --jobs 1 --timeout 60 --json build/opt/align/clock262.json
```

## Literal keys and known constructors

For [issue #65](https://github.com/mewhhaha/scriptw/issues/65), a literal string immediately consumed by a property read can use the same lookup as a named property. The optimization runs after constant folding and keeps the receiver and evaluation order. A global constructor read consumed by a proven `new` expression selects the installation family for native errors, collections or typed arrays. A branch join, an alias or an unknown conversion can prevent this proof.

Linux x64 release builds from 501a03352 and the change, each expression inside `print(...)`. The native figures include the standalone executable. Each output matched Node on both wtime-aot and portable WASI.

| Expression | Wasm before | Wasm after | Native before | Native after |
| --- | ---: | ---: | ---: | ---: |
| `[1]["length"]` | 759,264 | 126,686 | 974,208 | 255,424 |
| `"abc"["sli"+"ce"](1)` | 759,334 | 126,761 | 974,240 | 255,520 |
| `new Error("ok").message` | 1,849,975 | 126,878 | 2,323,504 | 255,776 |
| `new WeakMap().has({})` | 1,849,994 | 134,362 | 2,323,600 | 268,160 |
| `new Uint8Array(4).length` | 1,849,964 | 175,892 | 2,323,472 | 352,992 |

Both literal key examples produced Wasm byte-identical to their dot access equivalents. Passing the Error constructor as an argument retained the full realm and remained at 1,850,118 Wasm bytes.

On December 16, 2026 this pinned subset ran 36 files on x64 wtime-aot, with 72 passed, 0 failed and 0 unsupported executions.

```sh
python3 -Bu scripts/run_test262.py --paths language/expressions/property-accessors,built-ins/WeakMap/constructor.js,built-ins/WeakMap/get-set-method-failure.js,built-ins/Error/constructor.js,built-ins/TypedArrayConstructors/ctors/length-arg --both-modes --runner wtime-aot --jobs 1 --timeout 60 --json build/opt/loops/keys262.json
```
