#![cfg(any(
    all(feature = "compiler", not(feature = "external-native-image")),
    all(
        not(feature = "compiler"),
        feature = "external-native-image",
        target_os = "linux"
    )
))]

use scriptw_engine::{
    configure_wasm_runtime, CompilationJobs, EmbeddedEvaluation, EmbeddedRuntime, JsCompletion,
    NativeCompilationPolicy, RealmBuilder,
};

#[cfg(any(feature = "native-source-compiler", not(feature = "compiler")))]
#[path = "embedded_wasm_program/dynamic_function.rs"]
mod dynamic_function;

fn engine() -> wasmtime::Engine {
    let mut config = wasmtime::Config::new();
    configure_wasm_runtime(
        &mut config,
        NativeCompilationPolicy::default(),
        CompilationJobs::current(),
    );
    wasmtime::Engine::new(&config).unwrap()
}

fn run_worker(engine: &wasmtime::Engine, runtime: &EmbeddedRuntime) {
    for (name, expected) in [
        ("answer", 42.0),
        ("intl", 1.0),
        ("evalSource", 42.0),
        ("newFunction", 42.0),
    ] {
        // A host trap fails the current instance, so each export gets a fresh Store.
        let state = runtime.new_state(RealmBuilder::new().build(), ()).unwrap();
        let mut store = wasmtime::Store::new(engine, state);
        let mut linker = wasmtime::Linker::new(engine);
        linker
            .func_wrap("fixture", "add", |a: f64, b: f64| a + b)
            .unwrap();
        runtime.register(&mut store, &mut linker).unwrap();
        let mut instance = runtime.instantiate(&mut store, &mut linker).unwrap();
        assert!(matches!(
            instance.initialize(&mut store).unwrap(),
            EmbeddedEvaluation::Settled(JsCompletion::Normal(_)),
        ));
        let JsCompletion::Normal(function) = instance.get_export(&mut store, name).unwrap() else {
            panic!("missing export {name}");
        };
        let result = instance.call(&mut store, &function, None, &[]);
        if !cfg!(feature = "native-source-compiler") && matches!(name, "evalSource" | "newFunction")
        {
            let message = if cfg!(feature = "compiler") {
                "native source compilation is unavailable in this build"
            } else {
                "JavaScript source compilation is disabled in this runtime-only build"
            };
            assert!(result.unwrap_err().message().contains(message));
        } else {
            let JsCompletion::Normal(value) = result.unwrap() else {
                panic!("{name} threw");
            };
            assert_eq!(value.as_number(), Some(expected), "{name}");
        }
    }
}

#[cfg(feature = "compiler")]
#[test]
fn compiler_produces_versioned_wasm_and_executes_it() {
    use scriptw_engine::{foreign::*, CompileOptions, Engine};

    let foreign = ForeignModuleRegistry::new(vec![ForeignModuleDeclaration::new(
        "fixture:host",
        vec![ForeignFunctionDeclaration::new(
            "add",
            "fixture",
            "add",
            vec![ForeignValueType::Number; 2],
            ForeignResultType::Number,
        )
        .unwrap()],
    )
    .unwrap()])
    .unwrap();
    let source = r#"
        import {add} from 'fixture:host';
        export function answer() { return add(20, 22); }
        export function intl() {
            return Intl.getCanonicalLocales('EN-us')[0] === 'en-US' ? 1 : 0;
        }
        export function evalSource() { const n = 20; return eval('n + ' + add(10, 12)); }
        export function newFunction() { return new Function('return ' + add(20, 22))(); }
    "#;
    let compiler = Engine::new(RealmBuilder::new().build());
    let options = CompileOptions {
        foreign_modules: foreign,
        ..CompileOptions::default()
    };
    let bytes = compiler
        .compile_embedded_wasm_program(source, options.clone())
        .unwrap();
    assert!(bytes.starts_with(b"\0asm"));
    let native = engine();
    let runtime = EmbeddedRuntime::from_embedded_wasm_program(&native, &bytes).unwrap();
    run_worker(&native, &runtime);

    let mut wrong_key = bytes.clone();
    *wrong_key.last_mut().unwrap() ^= 1;
    let err = EmbeddedRuntime::from_embedded_wasm_program(&native, &wrong_key)
        .err()
        .unwrap();
    assert!(err.message().contains("different Cargo runtime key"));

    let metadata = wasmparser::Parser::new(0)
        .parse_all(&bytes)
        .find_map(|payload| match payload.unwrap() {
            wasmparser::Payload::CustomSection(section)
                if section.name() == "scriptw.embedding.program" =>
            {
                Some(section.data_offset())
            }
            _ => None,
        })
        .unwrap();
    let mut wrong_version = bytes.clone();
    wrong_version[metadata] += 1;
    let err = EmbeddedRuntime::from_embedded_wasm_program(&native, &wrong_version)
        .err()
        .unwrap();
    assert!(err
        .message()
        .contains("unsupported embedded Wasm metadata version"));

    let assets = std::env::var_os("SCRIPTW_RUNTIME_ONLY_TEST_ASSETS").map(std::path::PathBuf::from);
    #[cfg(feature = "native-source-compiler")]
    dynamic_function::produce_and_verify(&native, assets.as_deref());
    if let Some(directory) = assets {
        std::fs::write(directory.join("worker.wasm"), &bytes).unwrap();
        #[cfg(feature = "native-source-compiler")]
        {
            let unit = compiler.compile_module(source, options).unwrap();
            let artifact = compiler.emit_wasm_native_host(&unit).unwrap();
            let precompiled =
                EmbeddedRuntime::precompile_native_host_program(&native, &artifact).unwrap();
            std::fs::write(directory.join("worker-native.bin"), precompiled).unwrap();
        }
    }
}

#[cfg(all(
    not(feature = "compiler"),
    feature = "external-native-image",
    target_os = "linux"
))]
#[test]
#[ignore = "takes worker fixtures from the compiler test via SCRIPTW_RUNTIME_ONLY_TEST_ASSETS"]
fn runtime_only_executes_wasm_and_precompiled_native_from_external_runtime() {
    let directory =
        std::path::PathBuf::from(std::env::var_os("SCRIPTW_RUNTIME_ONLY_TEST_ASSETS").unwrap());
    let path = directory.join("scriptw-runtime.so").canonicalize().unwrap();
    assert!(scriptw_runtime_image::package().is_empty());
    assert!(scriptw_runtime_image::portable_package().is_empty());

    let native = engine();
    let bytes = std::fs::read(directory.join("worker.wasm")).unwrap();
    let tampered = directory.join(format!("runtime-tampered-{}.so", std::process::id()));
    scriptw_engine::configure_external_native_path(&tampered).unwrap();
    let missing = EmbeddedRuntime::from_embedded_wasm_program(&native, &bytes)
        .err()
        .unwrap();
    assert!(missing
        .message()
        .contains("cannot read Scriptw external native image"));
    std::fs::copy(&path, &tampered).unwrap();
    {
        use std::io::Write;
        std::fs::OpenOptions::new()
            .write(true)
            .open(&tampered)
            .unwrap()
            .write_all(&[0])
            .unwrap();
    }
    let rejected = EmbeddedRuntime::from_embedded_wasm_program(&native, &bytes);
    std::fs::remove_file(&tampered).unwrap();
    assert!(rejected
        .err()
        .unwrap()
        .message()
        .contains("failed SHA-256 verification"));

    scriptw_engine::configure_external_native_path(&path).unwrap();
    let runtime = EmbeddedRuntime::from_embedded_wasm_program(&native, &bytes).unwrap();
    let maps = std::fs::read_to_string("/proc/self/maps").unwrap();
    assert!(maps.lines().any(|line| {
        line.split_ascii_whitespace()
            .nth(1)
            .is_some_and(|mode| mode.contains('x'))
            && line.ends_with(path.to_str().unwrap())
    }));
    run_worker(&native, &runtime);

    let program = std::fs::read(directory.join("worker-native.bin")).unwrap();
    let foreign = scriptw_aot_wasm::foreign_registry_from_module(&bytes).unwrap();
    // SAFETY: this fixture was produced unchanged by the compiler test with the
    // same Engine configuration, source revision and target architecture.
    let runtime = unsafe {
        EmbeddedRuntime::from_precompiled_native_host_program(&native, &program, foreign)
    }
    .unwrap();
    run_worker(&native, &runtime);
    dynamic_function::verify_deployment(&native, &directory);
}
