# Dynamic import verification

On December 17, 2026 the pinned Test262 **module subset** passed 2,529 executions across 1,626 files with 0 failures and 0 unsupported on wtime-aot x64 (baseline). This checks the single-artifact build. To reproduce from the repository root after a release build, run

```sh
mkdir -p build/opt/peers
python3 -Bu scripts/run_test262.py --paths language/expressions/dynamic-import,language/expressions/import.meta,language/module-code --both-modes --runner wtime-aot --jobs 4 --timeout 60 --json build/opt/peers/mod262.json
```

The [CLI](../../../tests/test_cli.py) and [embedding](../../../tests/test_embedding.py) tests separately exercise [split loading](../../embedding.md#dynamic-imports-and-code-splitting) on the portable host. They cover concurrent and nested imports, missing chunks, live bindings, top-level await, exceptions and independent worker instances.

## Entry and deployment sizes

For a synthetic handler with 500 branches the entry shrank **27.4%**, from 214,218 to 155,469 bytes. The separate module added 59,493 bytes, so deploying both files cost 744 bytes extra. These are uncompressed Wasm sizes. This example imports the handler on every run and measures no startup or latency benefit.

```sh
dir=$(mktemp -d)
printf '%s\n%s' 'const path = "./handler" + ".mjs";' 'print("before");const m = await import(path);print(m.test(2));' > "$dir/app.mjs"
python3 - <<'PY' > "$dir/handler.mjs"
print("export function test(n) {")
for i in range(500):
    print(f' if (n === {i}) return "response-{i}";')
print("}")
PY
build/bin/scriptw build wasi "$dir/app.mjs" -o "$dir/bundle.wasm"
build/bin/scriptw build wasi --split "$dir/app.mjs" -o "$dir/entry.wasm"
wc -c "$dir/bundle.wasm" "$dir/entry.wasm" "$dir/entry.wasm.chunks/"*.wasm
build/bin/scriptw run --split "$dir/entry.wasm"
```
