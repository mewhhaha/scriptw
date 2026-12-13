use scriptw_engine::{
    configure_compilation_jobs, configure_wasm_runtime, CompileOptions, EmbeddedRuntime, Engine,
    NativeCompilationPolicy, RealmBuilder,
};
use std::ffi::OsStr;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::atomic::{AtomicU64, Ordering};

struct Fixtures(PathBuf);

impl Fixtures {
    fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let path = std::env::temp_dir().join(format!(
            "scriptw-run-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed),
        ));
        fs::create_dir(&path).unwrap();
        Self(path)
    }

    fn precompile(&self, engine: &wasmtime::Engine, name: &str, source: &str) -> PathBuf {
        let compiler = Engine::new(RealmBuilder::new().build());
        let artifact = compiler
            .compile_script_to_wasm(source.to_owned(), CompileOptions::default())
            .unwrap();
        let image = EmbeddedRuntime::precompile_native_only(engine, &artifact).unwrap();
        let path = self.0.join(name);
        fs::write(&path, image.as_bytes()).unwrap();
        path
    }
}

impl Drop for Fixtures {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn run(args: &[&OsStr]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_scriptw-run"))
        .args(args)
        .output()
        .unwrap()
}

fn run_image(path: &Path) -> Output {
    run(&[path.as_os_str()])
}

fn compiler_engine() -> wasmtime::Engine {
    let jobs = configure_compilation_jobs(1).unwrap();
    let mut config = wasmtime::Config::new();
    configure_wasm_runtime(&mut config, NativeCompilationPolicy::Fast, jobs);
    wasmtime::Engine::new(&config).unwrap()
}

#[test]
fn runs_trusted_images_and_preserves_output_on_uncaught_throw() {
    let fixtures = Fixtures::new();
    let engine = compiler_engine();

    let path = fixtures.precompile(&engine, "empty.swep", "");
    let output = run_image(&path);
    assert_eq!(output.status.code(), Some(0), "{output:?}");
    assert_eq!(
        output.stdout,
        b"run outcome: RunOutcome { backend_used: WasmAot, note: \"wasm-aot completion: undefined(undefined)\" }\n"
    );
    assert!(output.stderr.is_empty(), "{output:?}");

    let path = fixtures.precompile(
        &engine,
        "output.swep",
        "print('caf\u{e9}'); print(JSON.stringify({ value: 42 })); 42;",
    );
    let output = run_image(&path);
    assert_eq!(output.status.code(), Some(0), "{output:?}");
    assert_eq!(
        output.stdout,
        "caf\u{e9}\n{\"value\":42}\nrun outcome: RunOutcome { backend_used: WasmAot, note: \"wasm-aot completion: number(42)\" }\n".as_bytes()
    );
    assert!(output.stderr.is_empty(), "{output:?}");

    let path = fixtures.precompile(
        &engine,
        "throw.swep",
        "print('before throw'); throw 'test failure';",
    );
    let output = run_image(&path);
    assert_eq!(output.status.code(), Some(1), "{output:?}");
    assert_eq!(output.stdout, b"before throw\n");
    assert_eq!(
        output.stderr,
        b"uncaught throw: wasm-aot completion: string(test failure)\n"
    );
}

#[test]
fn runs_linked_intl_with_the_admitted_provider() {
    let fixtures = Fixtures::new();
    let image = fixtures.precompile(
        &compiler_engine(),
        "intl.swep",
        "print(Intl.getCanonicalLocales('EN-us')[0]); 42;",
    );
    let output = run_image(&image);
    assert_eq!(output.status.code(), Some(0), "{output:?}");
    assert_eq!(
        output.stdout,
        b"en-US\nrun outcome: RunOutcome { backend_used: WasmAot, note: \"wasm-aot completion: number(42)\" }\n"
    );

    // In debug builds ICU4X logs the full provider's two optional segmenter
    // probes. A build with raw packages can use its dedicated locale provider.
    let optional_segmenter_probes = concat!(
        "ICU4X data error: Missing data for identifier (marker: SegmenterBreakWordOverrideV1, request: fi)\n",
        "ICU4X data error: Missing data for identifier (marker: SegmenterBreakWordOverrideV1, request: sv)\n",
    );
    assert!(
        output.stderr.is_empty()
            || (cfg!(debug_assertions) && output.stderr == optional_segmenter_probes.as_bytes()),
        "{output:?}"
    );
}

#[test]
fn reports_help_and_version() {
    let help = run(&[OsStr::new("--help")]);
    assert!(help.status.success(), "{help:?}");
    assert!(help
        .stdout
        .starts_with(b"Usage: scriptw-run <image.swep>\n"));
    let version = run(&[OsStr::new("--version")]);
    assert!(version.status.success(), "{version:?}");
    assert_eq!(
        version.stdout,
        concat!("scriptw-run ", env!("CARGO_PKG_VERSION"), "\n").as_bytes()
    );
}

#[test]
#[cfg(target_os = "linux")]
fn fails_when_stdout_cannot_accept_output() {
    let full = fs::OpenOptions::new()
        .write(true)
        .open("/dev/full")
        .unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_scriptw-run"))
        .arg("--version")
        .stdout(full)
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(1), "{output:?}");
    assert!(
        output.stderr.starts_with(b"cannot write to stdout:"),
        "{output:?}"
    );
}

#[test]
fn rejects_missing_and_invalid_inputs() {
    let missing = run(&[]);
    let wrong_suffix = run(&[OsStr::new("program.js")]);
    let too_many = run(&[OsStr::new("one.swep"), OsStr::new("two.swep")]);
    let fixtures = Fixtures::new();
    let nonexistent = run_image(&fixtures.0.join("missing.swep"));
    let corrupt_path = fixtures.0.join("corrupt.swep");
    fs::write(&corrupt_path, [0; 256]).unwrap();
    let corrupt = run_image(&corrupt_path);
    for (output, message) in [
        (missing, "missing image path"),
        (wrong_suffix, "expected a .swep image"),
        (too_many, "expected exactly one image path"),
        (nonexistent, "missing.swep"),
        (corrupt, "precompiled image failed"),
    ] {
        assert_eq!(output.status.code(), Some(1), "{output:?}");
        assert!(output.stdout.is_empty(), "{output:?}");
        assert!(
            String::from_utf8_lossy(&output.stderr).contains(message),
            "{output:?}"
        );
    }
}
