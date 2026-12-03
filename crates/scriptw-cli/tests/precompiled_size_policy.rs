//! The inspectable Wasm and the optimizer's native compiler input have separate owners.
#![cfg(unix)]

use scriptw_engine::PrecompiledEmbeddedProgram;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::process::{Command, Output};

struct Directory(PathBuf);

impl Drop for Directory {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn succeeded(output: Output) -> Vec<u8> {
    assert!(
        output.status.success(),
        "{}: {}",
        output.status,
        String::from_utf8_lossy(&output.stderr)
    );
    output.stdout
}

#[cfg(feature = "profile-experiments")]
#[test]
fn profiled_cold_reads_preserve_receivers_and_throws() {
    use scriptw_engine::{
        configure_wasm_runtime, CompilationJobs, CompileOptions, EmbeddedEvaluation,
        EmbeddedRuntime, Engine, ExecutionProfileUse, JsCompletion, NativeCompilationPolicy,
        RealmBuilder,
    };
    use std::{num::NonZeroU32, sync::Arc};

    let source = r#"
        let calls = 0;
        const first = {
            get __coldReadKey() {
                if (calls === 4) throw 'getter throw';
                return this.name;
            },
            name: 'receiver'
        };
        const second = new Proxy({__coldReadKey: 'data', name: 'target'}, {
            get(target, key, receiver) {
                return key === 'name' ? 'proxy' : Reflect.get(target, key, receiver);
            }
        });
        function read(receiver) { return receiver.__coldReadKey + '|' + receiver.name; }
        export function render() {
            ++calls;
            if (calls === 1) return 'train';
            try { return read(calls === 3 ? second : calls === 5 ? null : first); }
            catch (error) { return error instanceof TypeError ? 'TypeError' : error; }
        }
    "#;
    let compiler = Engine::new(RealmBuilder::new().build());
    let mut config = wasmtime::Config::new();
    configure_wasm_runtime(
        &mut config,
        NativeCompilationPolicy::Speed,
        CompilationJobs::current(),
    );
    let engine = wasmtime::Engine::new(&config).unwrap();
    let run = |execution_profile, expected: &[&str], collect: bool| {
        let unit = compiler
            .compile_module(
                source,
                CompileOptions {
                    execution_profile,
                    ..CompileOptions::default()
                },
            )
            .unwrap();
        let artifact = compiler.emit_wasm_compact(&unit).unwrap();
        let runtime = EmbeddedRuntime::compile(&engine, &artifact).unwrap();
        let state = runtime.new_state(RealmBuilder::new().build(), ()).unwrap();
        let mut store = wasmtime::Store::new(&engine, state);
        store.limiter(|state| state.limits_mut());
        let mut linker = wasmtime::Linker::new(&engine);
        runtime.register(&mut store, &mut linker).unwrap();
        let mut instance = runtime.instantiate(&mut store, &mut linker).unwrap();
        assert!(matches!(
            instance.initialize(&mut store).unwrap(),
            EmbeddedEvaluation::Settled(JsCompletion::Normal(_))
        ));
        let JsCompletion::Normal(render) = instance.get_export(&mut store, "render").unwrap()
        else {
            panic!("render export must exist");
        };
        for &expected in expected {
            let JsCompletion::Normal(output) =
                instance.call(&mut store, &render, None, &[]).unwrap()
            else {
                panic!("render must return normally");
            };
            assert_eq!(
                String::from_utf16(&output.to_utf16(&mut store).unwrap()).unwrap(),
                expected
            );
        }
        collect.then(|| {
            instance
                .collect_profile(&mut store, NonZeroU32::MIN)
                .unwrap()
        })
    };
    let profile = run(ExecutionProfileUse::Collect, &["train"], true).unwrap();
    assert!(
        profile
            .reads()
            .filter(|(_, row)| row.executions == 0)
            .count()
            >= 2
    );
    run(
        ExecutionProfileUse::Apply(Arc::new(profile)),
        &[
            "train",
            "receiver|receiver",
            "data|proxy",
            "getter throw",
            "TypeError",
            "receiver|receiver",
        ],
        false,
    );
}

#[cfg(target_arch = "x86_64")]
#[test]
fn profiled_layout_reorders_native_functions_and_checks_the_optimized_wasm() {
    let dir = Directory(
        std::env::temp_dir().join(format!("scriptw-native-layout-{}", std::process::id())),
    );
    fs::create_dir(&dir.0).unwrap();
    fs::write(
        dir.0.join("app.js"),
        "function double(x) { return 2 * x; } print(double(21));",
    )
    .unwrap();
    let optimizer = dir.0.join("wasm-opt");
    fs::write(&optimizer, "#!/bin/sh\ncat\n").unwrap();
    fs::set_permissions(&optimizer, fs::Permissions::from_mode(0o700)).unwrap();
    let cli = || {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_scriptw"));
        cmd.current_dir(&dir.0)
            .env("SCRIPTW_CACHE_DIR", dir.0.join("cache"))
            .args(["--jobs", "1"]);
        cmd
    };
    let build = |extra: &[&str]| {
        cli()
            .args([
                "precompile",
                "--native-only",
                "--policy",
                "size",
                "--size-optimizer",
                "./wasm-opt",
                "app.js",
            ])
            .args(extra)
            .output()
            .unwrap()
    };
    succeeded(build(&[
        "-o",
        "stock.swep",
        "--native-layout-map",
        "stock.json",
    ]));
    let load_map = |name| {
        serde_json::from_slice::<serde_json::Value>(&fs::read(dir.0.join(name)).unwrap()).unwrap()
    };
    let stock = load_map("stock.json");
    let write_profile = |digest: &str, order: &[u32]| {
        let profile = serde_json::json!({
            "format": "scriptw-native-layout-v1",
            "wasm_sha256": digest,
            "defined_order": order,
        });
        fs::write(dir.0.join("profile.json"), profile.to_string()).unwrap();
    };
    let digest = stock["wasm_sha256"].as_str().unwrap();
    let offset = |map: &serde_json::Value, ordinal: usize| {
        let row = &map["functions"][ordinal];
        assert_eq!(row["defined_ordinal"], ordinal as u64);
        row["file_offset"].as_u64().unwrap()
    };
    assert!(offset(&stock, 0) < offset(&stock, 1));
    write_profile(digest, &[1, 0]);
    succeeded(build(&[
        "-o",
        "packed.swep",
        "--native-layout",
        "profile.json",
        "--native-layout-map",
        "packed.json",
    ]));
    let packed = load_map("packed.json");
    assert_eq!(packed["wasm_sha256"], stock["wasm_sha256"]);
    assert_ne!(packed["image_sha256"], stock["image_sha256"]);
    assert!(offset(&packed, 1) < offset(&packed, 0));
    let run = |name| succeeded(cli().args(["run", name]).output().unwrap());
    let expected = run("stock.swep");
    assert!(expected.starts_with(b"42\n"));
    assert_eq!(run("packed.swep"), expected);

    let prior = fs::read(dir.0.join("packed.swep")).unwrap();
    let write_outline = |digest| {
        let profile = serde_json::json!({
            "format": "scriptw-native-outline-v1",
            "wasm_sha256": digest,
            "functions": [],
        });
        fs::write(dir.0.join("outline.json"), profile.to_string()).unwrap();
    };
    write_outline(digest);
    succeeded(build(&[
        "-o",
        "packed.swep",
        "--native-layout",
        "profile.json",
        "--native-outline",
        "outline.json",
    ]));
    assert_eq!(fs::read(dir.0.join("packed.swep")).unwrap(), prior);

    #[cfg(target_os = "linux")]
    {
        succeeded(build(&[
            "-o",
            "startup-baseline.swep",
            "--native-layout",
            "profile.json",
            "--native-startup-map",
            "startup-baseline.json",
        ]));
        assert_eq!(
            fs::read(dir.0.join("startup-baseline.swep")).unwrap(),
            prior
        );
        let baseline = load_map("startup-baseline.json");
        assert_eq!(baseline["format"], "scriptw-native-startup-map-v1");
        assert_eq!(baseline["wasm_sha256"], digest);
        let function = baseline["functions"]
            .as_array()
            .unwrap()
            .iter()
            .find(|function| function["blocks"].as_array().unwrap().len() > 1)
            .expect("a function with a reachable branch");
        let ordinal = function["defined_ordinal"].as_u64().unwrap() as usize;
        let count = function["blocks"].as_array().unwrap().len();
        let write_startup = |block_count| {
            let profile = serde_json::json!({
                "format": "scriptw-native-startup-v1",
                "wasm_sha256": digest,
                "metadata_adjacent": true,
                "functions": [{
                    "defined_ordinal": ordinal,
                    "block_count": block_count,
                    "hot_blocks": [0],
                }],
            });
            fs::write(dir.0.join("startup.json"), profile.to_string()).unwrap();
        };
        write_startup(count);
        let startup_build = || {
            build(&[
                "-o",
                "startup.swep",
                "--native-layout",
                "profile.json",
                "--native-startup",
                "startup.json",
                "--native-startup-map",
                "startup-map.json",
            ])
        };
        succeeded(startup_build());
        let linked = load_map("startup-map.json");
        assert_ne!(linked["image_sha256"], baseline["image_sha256"]);
        let detached = &linked["functions"][ordinal]["cold"];
        assert!(detached["start"].as_u64().unwrap() < detached["end"].as_u64().unwrap());
        assert_eq!(run("startup.swep"), expected);

        let stable = fs::read(dir.0.join("startup.swep")).unwrap();
        write_startup(count + 1);
        let result = startup_build();
        assert!(!result.status.success());
        assert!(String::from_utf8_lossy(&result.stderr).contains("block count"));
        assert_eq!(fs::read(dir.0.join("startup.swep")).unwrap(), stable);
    }

    let stale = "0".repeat(64);
    write_outline(&stale);
    let result = build(&[
        "-o",
        "packed.swep",
        "--native-layout",
        "profile.json",
        "--native-outline",
        "outline.json",
    ]);
    assert!(!result.status.success());
    assert!(String::from_utf8_lossy(&result.stderr).contains("different compiler input Wasm"));
    assert_eq!(fs::read(dir.0.join("packed.swep")).unwrap(), prior);

    for (digest, order, error) in [
        (stale.as_str(), &[1, 0][..], "does not match"),
        (digest, &[1, 1][..], "duplicate native layout ordinal"),
        (digest, &[u32::MAX][..], "exceeds defined function count"),
    ] {
        write_profile(digest, order);
        let result = build(&["-o", "packed.swep", "--native-layout", "profile.json"]);
        assert!(!result.status.success());
        assert!(
            String::from_utf8_lossy(&result.stderr).contains(error),
            "{result:?}"
        );
        assert_eq!(fs::read(dir.0.join("packed.swep")).unwrap(), prior);
    }
}

#[cfg(target_arch = "x86_64")]
#[test]
fn size_policy_shrinks_a_native_image_and_preserves_execution() {
    let dir = Directory(
        std::env::temp_dir().join(format!("scriptw-size-native-image-{}", std::process::id())),
    );
    fs::create_dir(&dir.0).unwrap();
    // Use the ordinary routing workload and exercise linked Minimal Intl in
    // the same native-only image.
    let source = concat!(
        "print(Intl.getCanonicalLocales('EN-us')[0]);\n",
        include_str!("fixtures/edge_rendering/edge-router.js"),
    );
    fs::write(dir.0.join("app.js"), source).unwrap();
    let cli = || {
        let mut command = Command::new(env!("CARGO_BIN_EXE_scriptw"));
        command
            .current_dir(&dir.0)
            .env("SCRIPTW_CACHE_DIR", dir.0.join("cache"))
            .args(["--jobs", "1"]);
        command
    };
    let build = |policy, output| {
        succeeded(
            cli()
                .args([
                    "precompile",
                    "--policy",
                    policy,
                    "--native-only",
                    "app.js",
                    "-o",
                    output,
                ])
                .output()
                .unwrap(),
        );
        fs::read(dir.0.join(output)).unwrap()
    };
    let speed = build("speed", "speed.swep");
    let size = build("size", "size.swep");
    assert!(
        size.len() < speed.len(),
        "size image ({} bytes) should be smaller than speed ({} bytes)",
        size.len(),
        speed.len(),
    );
    // SAFETY: the test just produced the image with the same compiler.
    let image = unsafe { PrecompiledEmbeddedProgram::from_bytes(&size) }.unwrap();
    assert!(image.program_wasm().is_empty());
    // SCRWEN01 records the compiler mode 53 bytes from the end of the image.
    // The compact Wasm emitter can also shrink an image, so check the native
    // mode independently of the size comparison.
    assert_eq!(
        size[size.len() - 53],
        1,
        "expected SizeOptimized image mode"
    );
    assert_eq!(speed[speed.len() - 53], 2, "expected Speed image mode");

    let manifest: serde_json::Value = serde_json::from_str(include_str!(
        "fixtures/edge_rendering/portable-manifest.json"
    ))
    .unwrap();
    let router = manifest["execution"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["file"] == "edge-router.js")
        .unwrap();
    let expected = format!(
        "en-US\n{}run outcome: RunOutcome {{ backend_used: WasmAot, note: \"wasm-aot completion: undefined(undefined)\" }}\n",
        router["stdout"].as_str().unwrap(),
    );
    for output in ["speed.swep", "size.swep"] {
        assert_eq!(
            succeeded(cli().args(["run", output]).output().unwrap()),
            expected.as_bytes(),
        );
        // Cargo does not build binaries from sibling packages for this test.
        // Set SCRIPTW_RUN_BIN to exercise a separately built standalone runner.
        if let Some(runner) = std::env::var_os("SCRIPTW_RUN_BIN") {
            assert_eq!(
                succeeded(
                    Command::new(runner)
                        .arg(dir.0.join(output))
                        .output()
                        .unwrap()
                ),
                expected.as_bytes(),
            );
        }
    }
}

#[test]
fn size_policy_preserves_static_property_effects_and_strict_assignment_errors() {
    let dir = Directory(
        std::env::temp_dir().join(format!("scriptw-size-properties-{}", std::process::id())),
    );
    fs::create_dir(&dir.0).unwrap();
    fs::write(
        dir.0.join("app.js"),
        r#"
'use strict';
const events = [];
let value = 5;
const proto = {
  get value() { events.push('get'); return value; },
  set value(next) { events.push('set:' + next); value = next; }
};
function rhs() { events.push('rhs'); return 42; }
function exercise(receiver) {
  const before = receiver.value;
  receiver.value = rhs();
  return before + ':' + receiver.value;
}
const proxy = new Proxy(Object.create(proto), {
  get(target, key, receiver) {
    events.push('proxy:get');
    return Reflect.get(target, key, receiver);
  },
  set(target, key, next, receiver) {
    events.push('proxy:set');
    return Reflect.set(target, key, next, receiver);
  }
});
print(exercise(proxy));
print(exercise({ value: 11 }));
try {
  exercise(Object.defineProperty({}, 'value', {value: 9}));
} catch (error) {
  print(error.name);
}
print(events.join(','));
"#,
    )
    .unwrap();
    let cli = || {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_scriptw"));
        cmd.current_dir(&dir.0)
            .env("SCRIPTW_CACHE_DIR", dir.0.join("cache"))
            .args(["--jobs", "1"]);
        cmd
    };
    succeeded(
        cli()
            .args([
                "precompile",
                "--policy",
                "size",
                "--native-only",
                "app.js",
                "-o",
                "app.swep",
            ])
            .output()
            .unwrap(),
    );
    let output = succeeded(cli().args(["run", "app.swep"]).output().unwrap());
    let expected = concat!(
        "5:42\n11:42\nTypeError\nproxy:get,get,rhs,proxy:set,set:42,proxy:get,get,rhs,rhs\n",
        "run outcome: RunOutcome { backend_used: WasmAot, note: \"wasm-aot completion: undefined(undefined)\" }\n",
    );
    assert_eq!(String::from_utf8(output).unwrap(), expected);
}

#[test]
fn size_policy_preserves_dynamic_call_receivers_and_argument_order() {
    let dir =
        Directory(std::env::temp_dir().join(format!("scriptw-size-calls-{}", std::process::id())));
    fs::create_dir(&dir.0).unwrap();
    fs::write(
        dir.0.join("app.js"),
        r#"
'use strict';
const events = [];
const sentinel = {};
function fixed(a, b) {
  events.push('fixed');
  return this.label + ':' + a + ':' + b;
}
const proxy = new Proxy(function () {
  events.push('argv');
  return this.label + ':' + arguments[0] + ':' + arguments[1] + ':' + arguments.length;
}, {
  apply(target, receiver, list) {
    events.push('proxy');
    return Reflect.apply(target, receiver, list);
  }
});
let active = fixed;
const receiver = { label: 'r', get method() { events.push('get'); return active; } };
function replace() { events.push('replace'); active = proxy; return 4; }
function arg(n) { events.push('arg:' + n); return n; }
function fail() { events.push('fail'); throw sentinel; }
print(receiver.method());
print(receiver.method(replace()));
print(receiver.method(arg(5), arg(6)));
try { receiver.method(fail(), arg(7)); }
catch (thrown) { print(thrown === sentinel); }
print(events.join(','));
"#,
    )
    .unwrap();
    let cli = || {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_scriptw"));
        cmd.current_dir(&dir.0)
            .env("SCRIPTW_CACHE_DIR", dir.0.join("cache"))
            .args(["--jobs", "1"]);
        cmd
    };
    succeeded(
        cli()
            .args([
                "precompile",
                "--policy",
                "size",
                "--native-only",
                "app.js",
                "-o",
                "app.swep",
            ])
            .output()
            .unwrap(),
    );
    let output = succeeded(cli().args(["run", "app.swep"]).output().unwrap());
    let expected = concat!(
        "r:undefined:undefined\nr:4:undefined\nr:5:6:2\ntrue\n",
        "get,fixed,get,replace,fixed,get,arg:5,arg:6,proxy,argv,get,fail\n",
        "run outcome: RunOutcome { backend_used: WasmAot, note: \"wasm-aot completion: undefined(undefined)\" }\n",
    );
    assert_eq!(String::from_utf8(output).unwrap(), expected);
}

#[test]
fn size_optimizer_keeps_the_portable_program_and_rejects_invalid_native_input_before_publication() {
    let dir =
        Directory(std::env::temp_dir().join(format!("scriptw-size-policy-{}", std::process::id())));
    fs::create_dir(&dir.0).unwrap();
    fs::write(
        dir.0.join("app.js"),
        "const words = ['left', 'right']; print(words.join(':'));",
    )
    .unwrap();
    let tool = dir.0.join("wasm-opt");
    fs::write(
        &tool,
        r#"#!/bin/sh
set -eu
folder=$(dirname "$0")
cat > "$folder/seen.wasm"
case "$(cat "$folder/mode")" in
    copy) cat "$folder/seen.wasm" ;;
    bad) printf 'invalid Wasm' ;;
    abi) printf '\000asm\001\000\000\000' ;;
esac
"#,
    )
    .unwrap();
    fs::set_permissions(&tool, fs::Permissions::from_mode(0o700)).unwrap();

    let cli = || {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_scriptw"));
        cmd.current_dir(&dir.0)
            .env("SCRIPTW_CACHE_DIR", dir.0.join("cache"))
            .args(["--jobs", "1"]);
        cmd
    };
    let precompile = |dest: &str| {
        cli()
            .args(["precompile", "--size-optimizer"])
            .arg(&tool)
            .args(["app.js", "-o", dest])
            .output()
            .unwrap()
    };

    let raw_path = dir.0.join("canonical.wasm");
    succeeded(
        cli()
            .env("SCRIPTW_WASM_DUMP", &raw_path)
            .args(["build", "wasm", "app.js"])
            .output()
            .unwrap(),
    );
    let canonical = fs::read(raw_path).unwrap();
    let relocations = b"scriptw.native_program.literal_operands";
    assert!(canonical
        .windows(relocations.len())
        .any(|s| s == relocations));

    fs::write(dir.0.join("mode"), "copy").unwrap();
    succeeded(precompile("app.swep"));
    let seen = fs::read(dir.0.join("seen.wasm")).unwrap();
    assert!(seen.starts_with(b"\0asm"));
    assert!(!seen.windows(relocations.len()).any(|s| s == relocations));
    assert_ne!(seen, canonical);
    let path = dir.0.join("app.swep");
    let published = fs::read(&path).unwrap();
    // SAFETY: the test owns the producer and optimizer, whose successful mode
    // copies the native compiler input unchanged.
    let image = unsafe { PrecompiledEmbeddedProgram::from_bytes(&published) }.unwrap();
    assert_eq!(image.program_wasm(), canonical);
    let executed = succeeded(cli().args(["run", "app.swep"]).output().unwrap());
    assert_eq!(executed, b"left:right\nrun outcome: RunOutcome { backend_used: WasmAot, note: \"wasm-aot completion: undefined(undefined)\" }\n");

    // The second output is a valid empty Wasm module with a different interface.
    for (mode, dest, reason) in [
        ("bad", "new.swep", "invalid optimized Wasm"),
        (
            "abi",
            "app.swep",
            "changed the public Wasm export interface",
        ),
    ] {
        fs::write(dir.0.join("mode"), mode).unwrap();
        let rejected = precompile(dest);
        assert!(
            !rejected.status.success(),
            "accepted optimizer result: {mode}"
        );
        let stderr = String::from_utf8_lossy(&rejected.stderr);
        assert!(stderr.contains(reason), "{mode}: {stderr}");
    }
    assert!(!dir.0.join("new.swep").exists());
    assert_eq!(fs::read(&path).unwrap(), published);
}
