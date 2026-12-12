//! End-to-end WASI Preview 1 build and execution verification using Wasmtime 47.

use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use scriptw_cli::run_cli_capture;
use wasmtime_wasi::{
    p1,
    p1::WasiP1Ctx,
    p2::pipe::{MemoryInputPipe, MemoryOutputPipe},
    I32Exit, WasiCtxBuilder,
};
use wasmtime_wasi_engine::{Collector, Config, Engine, Linker, Module, Store};

static NEXT_TEMP_ID: AtomicU64 = AtomicU64::new(0);

fn temp_dir(label: &str) -> PathBuf {
    let id = NEXT_TEMP_ID.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!(
        "scriptw-wasi-output-{}-{label}-{id}",
        std::process::id()
    ));
    fs::create_dir_all(&dir).expect("create temp directory");
    dir
}

fn wasi_engine() -> Engine {
    let mut config = Config::new();
    config.wasm_gc(true);
    config.collector(Collector::Copying);
    config.wasm_function_references(true);
    config.wasm_exceptions(true);
    config.wasm_tail_call(true);
    Engine::new(&config).expect("construct Wasmtime WASI engine")
}

struct WasiRunResult {
    exit_code: i32,
    stdout: String,
    stderr: String,
}

/// Compile and execute one emitted WASI module in a fresh Wasmtime 47 Engine
/// (matching one `wasmtime run` invocation and avoiding the dev-dependency
/// `vendor/wasmtime-47.0.0` vs crates.io `wasmtime-internal-cranelift` type-id
/// mismatch across reused Engines).
fn run_wasi_module(wasm_bytes: &[u8], stdin_bytes: &[u8]) -> WasiRunResult {
    let engine = wasi_engine();
    let module = Module::new(&engine, wasm_bytes).expect("compile WASI module in Wasmtime");
    let stdout = MemoryOutputPipe::new(1024 * 1024);
    let stderr = MemoryOutputPipe::new(1024 * 1024);
    let mut builder = WasiCtxBuilder::new();
    builder
        .arg("program")
        .stdin(MemoryInputPipe::new(stdin_bytes.to_vec()))
        .stdout(stdout.clone())
        .stderr(stderr.clone());
    let wasi = builder.build_p1();
    let mut store = Store::new(&engine, wasi);
    let mut linker: Linker<WasiP1Ctx> = Linker::new(&engine);
    p1::add_to_linker_sync(&mut linker, |ctx| ctx).expect("link WASI p1");
    let instance = linker
        .instantiate(&mut store, &module)
        .expect("instantiate WASI module");
    let start = instance
        .get_typed_func::<(), ()>(&mut store, "_start")
        .expect("export _start: () -> ()");
    let exit_code = match start.call(&mut store, ()) {
        Ok(()) => 0,
        Err(err) => {
            if let Some(exit) = err.downcast_ref::<I32Exit>() {
                exit.0
            } else {
                panic!("WASI module trapped unexpectedly: {err:#}");
            }
        }
    };
    WasiRunResult {
        exit_code,
        stdout: String::from_utf8(stdout.contents().to_vec()).expect("UTF-8 stdout"),
        stderr: String::from_utf8(stderr.contents().to_vec()).expect("UTF-8 stderr"),
    }
}

fn build_wasi_cli(source: &str, filename: &str, extra_args: &[&str]) -> Vec<u8> {
    let dir = temp_dir(filename);
    let src_path = dir.join(filename);
    let out_path = dir.join("out.wasm");
    fs::write(&src_path, source).expect("write source");
    let mut args: Vec<String> = vec!["build".into(), "wasi".into()];
    args.extend(extra_args.iter().map(|s| (*s).to_owned()));
    args.push(src_path.to_string_lossy().into_owned());
    args.push("-o".into());
    args.push(out_path.to_string_lossy().into_owned());
    let capture = run_cli_capture(args);
    assert_eq!(
        capture.exit_code,
        0,
        "scriptw build wasi failed for {filename}: stderr={}",
        String::from_utf8_lossy(&capture.stderr)
    );
    let bytes = fs::read(&out_path).expect("read emitted WASI module");
    let _ = fs::remove_dir_all(&dir);
    bytes
}

#[test]
fn wasi_builds_and_executes_minimal_and_heap_scripts() {
    // Pure constant expression: minimal 36 B WASI module.
    let add_wasm = build_wasi_cli("1 + 1;\n", "add.js", &[]);
    assert!(
        add_wasm.len() <= 64,
        "expected minimal WASI constant module <= 64 B, got {}",
        add_wasm.len()
    );
    let add_run = run_wasi_module(&add_wasm, b"");
    assert_eq!(add_run.exit_code, 0);
    assert_eq!(add_run.stdout, "");

    // Standalone print fast path: <= 256 B.
    let hello_wasm = build_wasi_cli("print(\"hello\");\n", "hello.js", &[]);
    assert!(
        hello_wasm.len() <= 256,
        "expected minimal WASI print module <= 256 B, got {}",
        hello_wasm.len()
    );
    let hello_run = run_wasi_module(&hello_wasm, b"");
    assert_eq!(hello_run.exit_code, 0);
    assert_eq!(hello_run.stdout, "hello\n");

    // Heap-backed object/array/string + array destructuring execution.
    let heap_wasm = build_wasi_cli(
        "const pairs = Object.entries({ a: 2, b: 3 }).map(([k, v]) => k + '=' + (v * 10));\nprint(pairs.join(','));\n",
        "heap_print.js",
        &[],
    );
    let heap_run = run_wasi_module(&heap_wasm, b"");
    assert_eq!(heap_run.exit_code, 0, "stderr={}", heap_run.stderr);
    assert_eq!(heap_run.stdout, "a=20,b=30\n");
    assert!(heap_run.stderr.is_empty());

    // Recursive Fibonacci.
    let fib_wasm = build_wasi_cli(
        "function fib(n) { return n <= 1 ? n : fib(n - 1) + fib(n - 2); }\nprint(fib(20));\n",
        "fib.js",
        &[],
    );
    let fib_run = run_wasi_module(&fib_wasm, b"");
    assert_eq!(fib_run.exit_code, 0);
    assert_eq!(fib_run.stdout, "6765\n");

    // Uncaught exception exits with non-zero status via proc_exit(1).
    let throw_wasm = build_wasi_cli("throw new Error(\"boom\");\n", "throw.js", &[]);
    let throw_run = run_wasi_module(&throw_wasm, b"");
    assert_eq!(throw_run.exit_code, 1);
}

#[test]
fn wasi_catches_malformed_uri_without_an_explicit_error_constructor() {
    let wasm = build_wasi_cli(
        r#"try { decodeURIComponent("%E0%A4%A"); } catch (e) { print(e.name); }
           try { encodeURI("\uD800"); } catch (e) { print(e.name); }"#,
        "malformed-uri.js",
        &[],
    );
    let result = run_wasi_module(&wasm, b"");
    assert_eq!(result.exit_code, 0);
    assert_eq!(result.stdout, "URIError\nURIError\n");
    assert!(result.stderr.is_empty());
}

#[test]
fn wasi_top_three_product_module_executes_with_stdin_and_beats_scriptc_size() {
    let source = r#"import { readByte } from "stdin";

function readInput() {
  const bytes = [];
  for (let byte = readByte(); byte !== -1; byte = readByte()) {
    bytes.push(byte);
  }
  return new TextDecoder().decode(new Uint8Array(bytes));
}

export function topThreeProduct(input) {
  const arr = Object.entries(
    input
      .split("\n")
      .map(Number)
      .reduce((acc, e) => {
        acc[e] ? (acc[e] = acc[e] + 1) : (acc[e] = 1);
        return acc;
      }, {}),
  ).sort((a, b) => b[1] - a[1]);

  return arr[0][0] * arr[1][0] * arr[2][0];
}

print(topThreeProduct(readInput()));
"#;
    let wasm = build_wasi_cli(source, "top_three_product.mjs", &["--module"]);
    eprintln!("top_three_product.mjs WASI size = {} bytes", wasm.len());
    assert!(
        wasm.len() < 451_157,
        "expected top-three-product.mjs WASI output ({} B) to be smaller than scriptc (451,157 B)",
        wasm.len()
    );

    // Input frequencies: 3 appears 3x, 2 appears 3x, 1 appears 3x, 4 appears 1x -> 3 * 2 * 1 = 6.
    // Use distinct counts so tie-breaking is unambiguous: 5 (4x), 3 (3x), 2 (2x), 9 (1x) -> 5*3*2 = 30.
    let run = run_wasi_module(&wasm, b"5\n3\n5\n2\n3\n5\n9\n2\n3\n5");
    assert_eq!(run.exit_code, 0, "stderr={}", run.stderr);
    assert_eq!(run.stdout, "30\n");
    assert!(run.stderr.is_empty());
}

#[test]
fn wasi_edge_router_matches_scriptw_run_stdout() {
    let fixture = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/edge_rendering/edge-router.js");
    let source = fs::read_to_string(&fixture).expect("read edge-router fixture");

    let run_capture = run_cli_capture(vec!["run".into(), fixture.to_string_lossy().into_owned()]);
    assert_eq!(
        run_capture.exit_code,
        0,
        "scriptw run failed: {}",
        String::from_utf8_lossy(&run_capture.stderr)
    );

    let wasm = build_wasi_cli(&source, "edge_router.js", &[]);
    let wasi_run = run_wasi_module(&wasm, b"");
    assert_eq!(wasi_run.exit_code, 0, "stderr={}", wasi_run.stderr);
    let cli_stdout = String::from_utf8(run_capture.stdout).expect("UTF-8 CLI stdout");
    let expected_js_stdout = cli_stdout
        .strip_suffix(
            cli_stdout
                .rsplit_once("run outcome: ")
                .expect("scriptw run emits outcome footer")
                .1,
        )
        .unwrap()
        .strip_suffix("run outcome: ")
        .unwrap();
    assert_eq!(wasi_run.stdout, expected_js_stdout);
}
