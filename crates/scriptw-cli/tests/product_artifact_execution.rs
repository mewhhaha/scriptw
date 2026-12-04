//! Execute the same ordinary JavaScript inputs used by the artifact validator.
//! Decodable/valid Wasm, a successful process, or an expected literal appearing
//! somewhere in output are not substitutes for an exact execution transcript.

use std::collections::BTreeSet;
use std::fs;
use std::path::PathBuf;
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

#[path = "../../scriptw-aot-wasm/tests/fixtures/product_programs.rs"]
mod product_programs;

const CASE_TIMEOUT: Duration = Duration::from_secs(180);
const WASM_COMPLETION: &str = "run outcome: RunOutcome { backend_used: WasmAot, note: \"wasm-aot completion: undefined(undefined)\" }\n";

struct Directory(PathBuf);

impl Directory {
    fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let path = std::env::temp_dir().join(format!(
            "scriptw-product-execution-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&path).expect("product execution fixture directory should be created");
        Self(path)
    }
}

impl Drop for Directory {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn wait_bounded(child: &mut Child, name: &str) -> ExitStatus {
    let started = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(status)) => return status,
            Ok(None) if started.elapsed() < CASE_TIMEOUT => {
                std::thread::sleep(Duration::from_millis(25));
            }
            result => {
                let _ = child.kill();
                let _ = child.wait();
                panic!("{name}: CLI did not finish within {CASE_TIMEOUT:?}: {result:?}");
            }
        }
    }
}

fn execution_matches(success: bool, stdout: &str, expected_stdout: &str) -> bool {
    success
        && !expected_stdout.is_empty()
        && stdout == format!("{expected_stdout}{WASM_COMPLETION}")
}

#[test]
fn representative_artifacts_execute_with_the_expected_transcripts() {
    assert!(
        !product_programs::CASES.is_empty(),
        "fixture inventory must not be empty"
    );
    let directory = Directory::new();
    let mut names = BTreeSet::new();
    for fixture in product_programs::CASES {
        assert!(
            names.insert(fixture.name),
            "duplicate fixture {}",
            fixture.name
        );
        assert!(
            !fixture.source.is_empty(),
            "{}: source is empty",
            fixture.name
        );
        let source = directory.0.join(format!("{}.js", fixture.name));
        let stdout_path = directory.0.join(format!("{}.stdout", fixture.name));
        let stderr_path = directory.0.join(format!("{}.stderr", fixture.name));
        fs::write(&source, fixture.source).expect("fixture source should be written");
        let mut child = Command::new(env!("CARGO_BIN_EXE_scriptw"))
            .args([
                "run",
                "--execution-backend",
                "wasm",
                "--host-surface",
                "product",
                "--jobs",
                "1",
            ])
            .arg(&source)
            .env("SCRIPTW_CACHE_DIR", directory.0.join("cache"))
            .env("SCRIPTW_MODULE_MEMORY_CACHE_ENTRIES", "2")
            .stdin(Stdio::null())
            .stdout(fs::File::create(&stdout_path).expect("stdout file should be created"))
            .stderr(fs::File::create(&stderr_path).expect("stderr file should be created"))
            .spawn()
            .expect("the compiled product CLI should start");
        let status = wait_bounded(&mut child, fixture.name);
        let stdout = fs::read_to_string(stdout_path).expect("CLI stdout should be readable UTF-8");
        let stderr = fs::read_to_string(stderr_path).expect("CLI stderr should be readable UTF-8");
        assert!(
            execution_matches(status.success(), &stdout, fixture.expected_stdout),
            "{}: unexpected execution\nstatus: {status}\nexpected program output: {:?}\nactual stdout: {stdout:?}\nstderr: {stderr}",
            fixture.name,
            fixture.expected_stdout
        );
    }
    assert_eq!(names.len(), product_programs::CASES.len());
}

#[test]
fn execution_gate_rejects_wrong_results_extra_output_and_oracle_fallback() {
    let expected = "9\n";
    let valid = format!("{expected}{WASM_COMPLETION}");
    assert!(execution_matches(true, &valid, expected));
    for invalid in [
        format!("8\n{WASM_COMPLETION}"),
        format!("extra\n{valid}"),
        format!("{valid}extra\n"),
        expected.to_owned(),
        valid.replace("WasmAot", "SpecExec"),
        valid.replace("undefined(undefined)", "number(9)"),
    ] {
        assert!(
            !execution_matches(true, &invalid, expected),
            "accepted {invalid:?}"
        );
    }
    assert!(!execution_matches(false, &valid, expected));
    assert!(!execution_matches(true, WASM_COMPLETION, ""));
}

/// Precompile-first deployment: `scriptw precompile` writes the image, and the
/// embedding API's compiler-disabled precompiled path loads and runs it.
#[test]
fn a_cli_precompiled_image_runs_through_the_embedding_precompiled_path() {
    use scriptw_engine::{
        configure_precompiled_wasm_runtime, EmbeddedEvaluation, EmbeddedRuntime, HostOutputEvent,
        JsCompletion, PrecompiledEmbeddedProgram, RealmBuilder,
    };
    let directory = Directory::new();
    let source = directory.0.join("app.mjs");
    fs::write(
        &source,
        "const parts = ['precompiled', 'image'];\n\
         export const label = parts.join(' ');\n\
         export function area(width, height) { return width * height; }\n\
         print(`${label}: ${area(6, 7)}`);\n",
    )
    .expect("fixture source should be written");
    let image = directory.0.join("app.swep");
    let mut published = None;
    // A second run replaces the first image atomically, under umask 077: the
    // image it publishes must not be readable by anyone else.
    for restrictive_umask in [false, true] {
        let mut command = if restrictive_umask {
            let mut command = Command::new("sh");
            command
                .arg("-c")
                .arg("umask 077 && exec \"$0\" \"$@\"")
                .arg(env!("CARGO_BIN_EXE_scriptw"));
            command
        } else {
            Command::new(env!("CARGO_BIN_EXE_scriptw"))
        };
        let output = command
            .args(["--jobs", "1", "precompile", "--policy", "fast"])
            .arg(&source)
            .arg("-o")
            .arg(&image)
            .env("SCRIPTW_CACHE_DIR", directory.0.join("cache"))
            .stdin(Stdio::null())
            .output()
            .expect("the CLI starts");
        let stdout = String::from_utf8_lossy(&output.stdout);
        assert!(
            output.status.success() && stdout.contains("precompiled image:"),
            "status {}\nstdout: {stdout}\nstderr: {}",
            output.status,
            String::from_utf8_lossy(&output.stderr)
        );
        let bytes = fs::read(&image).expect("the image is published");
        assert_eq!(published.get_or_insert_with(|| bytes.clone()), &bytes);
    }
    let permissions = fs::metadata(&image).unwrap().permissions();
    assert!(permissions.readonly());
    #[cfg(unix)]
    assert_eq!(
        std::os::unix::fs::PermissionsExt::mode(&permissions) & 0o777,
        0o400,
        "read-only, and only as readable as umask 077 allows"
    );
    let mut names: Vec<_> = fs::read_dir(&directory.0)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .collect();
    names.sort();
    assert_eq!(
        names,
        ["app.mjs", "app.swep", "cache"],
        "no transaction remains"
    );

    drop(published);
    // SAFETY: the test owns the image produced by its CLI and keeps it immutable.
    let program = unsafe { PrecompiledEmbeddedProgram::from_file(&image) }
        .expect("the same build admits its image");
    let mut config = wasmtime::Config::new();
    configure_precompiled_wasm_runtime(&mut config);
    let engine = wasmtime::Engine::new(&config).unwrap();
    let runtime = EmbeddedRuntime::from_precompiled(&engine, &program).unwrap();
    let mut store = wasmtime::Store::new(
        &engine,
        runtime.new_state(RealmBuilder::new().build(), ()).unwrap(),
    );
    store.limiter(|state| state.limits_mut());
    let mut linker = wasmtime::Linker::new(&engine);
    runtime.register(&mut store, &mut linker).unwrap();
    let mut instance = runtime.instantiate(&mut store, &mut linker).unwrap();
    match instance.initialize(&mut store).unwrap() {
        EmbeddedEvaluation::Settled(JsCompletion::Normal(_)) => {}
        EmbeddedEvaluation::Settled(JsCompletion::Throw(value)) => {
            panic!("entry threw: {value:?}")
        }
        EmbeddedEvaluation::Pending => panic!("a synchronous module settles at entry"),
    }
    assert_eq!(
        instance.take_output(&mut store).unwrap(),
        [HostOutputEvent::PrintLine("precompiled image: 42".into())]
    );
    let label = match instance.get_export(&mut store, "label").unwrap() {
        JsCompletion::Normal(value) => value,
        JsCompletion::Throw(value) => panic!("label threw: {value:?}"),
    };
    assert_eq!(
        String::from_utf16(&label.to_utf16(&mut store).unwrap()).unwrap(),
        "precompiled image"
    );
}

fn run_scriptw_cli(args: &[&str], cache_dir: &std::path::Path) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_scriptw"))
        .args(args)
        .env("SCRIPTW_CACHE_DIR", cache_dir)
        .stdin(Stdio::null())
        .output()
        .expect("the CLI starts")
}

#[test]
fn cli_run_executes_precompiled_script_and_module_swep_images() {
    let directory = Directory::new();
    let cache = directory.0.join("cache");

    // 1. Precompiled Script (.js -> .swep -> `scriptw run`)
    let script_src = directory.0.join("script.js");
    let script_img = directory.0.join("script.swep");
    fs::write(
        &script_src,
        "let sum = 0;\nfor (let i = 1; i <= 6; i++) sum += i;\nprint(`script:${sum}`);\nsum;\n",
    )
    .expect("script fixture should be written");
    let precompiled = run_scriptw_cli(
        &[
            "--jobs",
            "1",
            "precompile",
            "--policy",
            "fast",
            script_src.to_str().unwrap(),
            "-o",
            script_img.to_str().unwrap(),
        ],
        &cache,
    );
    assert!(
        precompiled.status.success(),
        "precompile script failed: {}",
        String::from_utf8_lossy(&precompiled.stderr)
    );
    let executed = run_scriptw_cli(&["run", script_img.to_str().unwrap()], &cache);
    let stdout = String::from_utf8_lossy(&executed.stdout);
    let stderr = String::from_utf8_lossy(&executed.stderr);
    assert!(
        executed.status.success(),
        "scriptw run script.swep failed\nstdout: {stdout}\nstderr: {stderr}"
    );
    assert_eq!(
        stdout,
        "script:21\nrun outcome: RunOutcome { backend_used: WasmAot, note: \"wasm-aot completion: number(21)\" }\n"
    );

    // 2. Precompiled ES Module (--module on .js -> .swep -> `scriptw run`)
    let module_src = directory.0.join("mod_goal.js");
    let module_img = directory.0.join("mod_goal.swep");
    fs::write(
        &module_src,
        "export const answer = 6 * 7;\nprint(`module:${answer}`);\n",
    )
    .expect("module fixture should be written");
    let [full_size, native_size] = [false, true].map(|native_only| {
        let mut args = vec!["--jobs", "1", "precompile", "--policy", "fast", "--module"];
        if native_only {
            args.push("--native-only");
        }
        args.extend([
            module_src.to_str().unwrap(),
            "-o",
            module_img.to_str().unwrap(),
        ]);
        let precompiled = run_scriptw_cli(&args, &cache);
        assert!(
            precompiled.status.success(),
            "precompile {args:?} failed: {}",
            String::from_utf8_lossy(&precompiled.stderr)
        );
        let executed = run_scriptw_cli(&["run", module_img.to_str().unwrap()], &cache);
        let stdout = String::from_utf8_lossy(&executed.stdout);
        let stderr = String::from_utf8_lossy(&executed.stderr);
        assert!(
            executed.status.success(),
            "scriptw run mod_goal.swep failed\nstdout: {stdout}\nstderr: {stderr}"
        );
        assert_eq!(stdout, format!("module:42\n{WASM_COMPLETION}"));
        fs::metadata(&module_img).unwrap().len()
    });
    assert!(native_size < full_size, "{native_size} >= {full_size}");

    // 3. Incompatible options are rejected clearly on .swep without running
    for (args, expected_fragment) in [
        (
            vec!["run", "--module", module_img.to_str().unwrap()],
            "--module",
        ),
        (
            vec![
                "run",
                "--execution-backend",
                "spec",
                module_img.to_str().unwrap(),
            ],
            "--execution-backend",
        ),
        (
            vec![
                "--intl-profile",
                "minimal",
                "run",
                module_img.to_str().unwrap(),
            ],
            "--intl-*",
        ),
        (
            vec![
                "--host-surface",
                "test262",
                "run",
                module_img.to_str().unwrap(),
            ],
            "--host-surface",
        ),
    ] {
        let output = run_scriptw_cli(&args, &cache);
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(
            !output.status.success() && stderr.contains(expected_fragment),
            "args {args:?}: expected failure mentioning {expected_fragment}, got status {} stderr={stderr:?}",
            output.status
        );
    }

    // 4. Truncated/corrupted .swep fails admission cleanly
    let corrupt_img = directory.0.join("corrupt.swep");
    let valid_bytes = fs::read(&module_img).expect("valid image should be readable");
    fs::write(&corrupt_img, &valid_bytes[..valid_bytes.len().min(64)])
        .expect("corrupt fixture should be written");
    let corrupt = run_scriptw_cli(&["run", corrupt_img.to_str().unwrap()], &cache);
    assert!(
        !corrupt.status.success(),
        "truncated .swep must fail admission; stdout={:?}",
        String::from_utf8_lossy(&corrupt.stdout)
    );
    assert!(
        !corrupt.stderr.is_empty(),
        "truncated .swep should report an admission error on stderr"
    );
}

#[test]
fn cli_run_precompiled_swep_exits_nonzero_on_uncaught_throw() {
    let directory = Directory::new();
    let cache = directory.0.join("cache");
    let source = directory.0.join("thrower.js");
    let image = directory.0.join("thrower.swep");
    fs::write(&source, "print('before-throw');\nthrow 'swep-boom';\n")
        .expect("throw fixture should be written");
    let precompiled = run_scriptw_cli(
        &[
            "--jobs",
            "1",
            "precompile",
            "--policy",
            "fast",
            source.to_str().unwrap(),
            "-o",
            image.to_str().unwrap(),
        ],
        &cache,
    );
    assert!(
        precompiled.status.success(),
        "precompile thrower failed: {}",
        String::from_utf8_lossy(&precompiled.stderr)
    );
    let executed = run_scriptw_cli(&["run", image.to_str().unwrap()], &cache);
    let stdout = String::from_utf8_lossy(&executed.stdout);
    let stderr = String::from_utf8_lossy(&executed.stderr);
    assert!(
        !executed.status.success(),
        "uncaught throw in .swep must exit non-zero; stdout={stdout:?} stderr={stderr:?}"
    );
    assert_eq!(stdout, "before-throw\n");
    assert!(
        stderr.contains("uncaught throw:") && stderr.contains("swep-boom"),
        "expected uncaught throw diagnostic on stderr, got: {stderr:?}"
    );
}

#[test]
fn cli_build_wasm_supports_module_flag_and_mjs_extension() {
    let directory = Directory::new();
    let cache = directory.0.join("cache");
    let js_module = directory.0.join("entry.js");
    let mjs_module = directory.0.join("entry.mjs");
    let module_source = "export const value = 20 + 22;\nprint(value);\n";
    fs::write(&js_module, module_source).expect("js module fixture should be written");
    fs::write(&mjs_module, module_source).expect("mjs module fixture should be written");

    for (label, args) in [
        (
            "--module flag",
            vec![
                "--jobs",
                "1",
                "build",
                "wasm",
                "--module",
                js_module.to_str().unwrap(),
            ],
        ),
        (
            ".mjs extension",
            vec!["--jobs", "1", "build", "wasm", mjs_module.to_str().unwrap()],
        ),
    ] {
        let dump = directory
            .0
            .join(format!("{}.wasm", label.replace([' ', '.'], "_")));
        let output = Command::new(env!("CARGO_BIN_EXE_scriptw"))
            .args(&args)
            .env("SCRIPTW_CACHE_DIR", &cache)
            .env("SCRIPTW_WASM_DUMP", &dump)
            .stdin(Stdio::null())
            .output()
            .expect("the CLI starts");
        let stdout = String::from_utf8_lossy(&output.stdout);
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(
            output.status.success() && stdout.contains("built Wasm artifact:"),
            "{label}: expected successful build wasm\nstatus: {}\nstdout: {stdout}\nstderr: {stderr}",
            output.status
        );
        let bytes = fs::read(&dump).expect("dumped module Wasm should exist");
        assert!(
            bytes.starts_with(b"\0asm"),
            "{label}: dumped output must be a Wasm binary"
        );
    }

    // Without `--module` on a `.js` file, top-level `export` fails Script parsing.
    let as_script = run_scriptw_cli(
        &["--jobs", "1", "build", "wasm", js_module.to_str().unwrap()],
        &cache,
    );
    assert!(
        !as_script.status.success(),
        "building a `.js` file containing `export` without `--module` must fail"
    );
}

#[test]
fn standalone_cli_artifacts_use_the_one_shot_entry() {
    let directory = Directory::new();
    let cache = directory.0.join("cache");
    let source = directory.0.join("closed.js");
    fs::write(&source, "function f(x) { return x + 1; } print(f(41));").unwrap();
    let path = source.to_str().unwrap();
    let marker = b"scriptw.standalone.main";
    for standalone in [false, true] {
        let dump = directory.0.join("program.wasm");
        let mut command = Command::new(env!("CARGO_BIN_EXE_scriptw"));
        command.args(["--jobs", "1", "build", "wasm"]);
        if standalone {
            command.arg("--standalone");
        }
        let output = command
            .arg(path)
            .env("SCRIPTW_CACHE_DIR", &cache)
            .env("SCRIPTW_WASM_DUMP", &dump)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        let bytes = fs::read(dump).unwrap();
        assert_eq!(
            bytes.windows(marker.len()).any(|window| window == marker),
            standalone
        );
    }

    let image = directory.0.join("closed.swep");
    let output = run_scriptw_cli(
        &[
            "--jobs",
            "1",
            "precompile",
            "--standalone",
            "--native-only",
            path,
            "-o",
            image.to_str().unwrap(),
        ],
        &cache,
    );
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let executed = run_scriptw_cli(&["run", image.to_str().unwrap()], &cache);
    assert!(
        execution_matches(
            executed.status.success(),
            &String::from_utf8_lossy(&executed.stdout),
            "42\n"
        ),
        "{}",
        String::from_utf8_lossy(&executed.stderr)
    );
}
