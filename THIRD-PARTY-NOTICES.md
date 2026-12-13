# Third-party notices

Scriptw's own source code is licensed under the MIT license in [LICENSE](LICENSE). This file enumerates third-party content retained in this repository and pinned build toolchains fetched by `./build.sh`.

## Pinned Test262 conformance suite

The conformance test corpus in `test262/vendor/test262/` is the ECMAScript Test262 suite (pinned revision `6a4268a9354a545d41c3b62efebc478ed8c521f4`), governed by its BSD license in `test262/vendor/test262/LICENSE`:

```text
Copyright (C) 2012 Ecma International
All rights reserved.

Redistribution and use in source and binary forms, with or without modification,
are permitted provided that the following conditions are met:
1. Redistributions of source code must retain the above copyright notice, this
   list of conditions and the following disclaimer.
2. Redistributions in binary form must reproduce the above copyright notice,
   this list of conditions and the following disclaimer in the documentation
   and/or other materials provided with the distribution.
3. Neither the name of the authors nor Ecma International may be used to endorse
   or promote products derived from this software without specific prior written
   permission.

THIS SOFTWARE IS PROVIDED BY THE ECMA INTERNATIONAL "AS IS" AND ANY EXPRESS OR
IMPLIED WARRANTIES, INCLUDING, BUT NOT LIMITED TO, THE IMPLIED WARRANTIES OF
MERCHANTABILITY AND FITNESS FOR A PARTICULAR PURPOSE ARE DISCLAIMED. IN NO EVENT
SHALL ECMA INTERNATIONAL BE LIABLE FOR ANY DIRECT, INDIRECT, INCIDENTAL, SPECIAL,
EXEMPLARY, OR CONSEQUENTIAL DAMAGES (INCLUDING, BUT NOT LIMITED TO, PROCUREMENT
OF SUBSTITUTE GOODS OR SERVICES; LOSS OF USE, DATA, OR PROFITS; OR BUSINESS
INTERRUPTION) HOWEVER CAUSED AND ON ANY THEORY OF LIABILITY, WHETHER IN CONTRACT,
STRICT LIABILITY, OR TORT (INCLUDING NEGLIGENCE OR OTHERWISE) ARISING IN ANY WAY
OUT OF THE USE OF THIS SOFTWARE, EVEN IF ADVISED OF THE POSSIBILITY OF SUCH
DAMAGE.
```

## Build toolchains (not vendored in Git)

`./build.sh` uses prebuilt release binaries (or local sibling checkouts) of:

- **`goosew` (`mewhhaha/goose-to-wasm`, pinned `v2026.6-2`)** — Goose language compiler and standard library used to compile `src/*.goose` to WebAssembly.
- **`wtime-aot` (`mewhhaha/wtime`, pinned `v0.14.0`)** — Ahead-of-time WebAssembly compiler used to compile `build/scriptw-compiler.wasm` and Scriptw's emitted WASI `.wasm` modules to native executables.
