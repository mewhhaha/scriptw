use scriptw_engine::{
    EmbeddedEvaluation, EmbeddedInstance, EmbeddedRuntime, EmbeddedSnapshot, ForeignModuleRegistry,
    JsCompletion, JsPromiseState, JsValue, PrecompiledDynamicFunction, RealmBuilder,
    WasmStoreState,
};
use std::path::Path;
use wasmtime::{Engine, Linker, Store};

const TEMPLATE_FILE: &str = "dynamic-worker-function.bin";
const PROGRAM_FILE: &str = "dynamic-worker-native.bin";
const SNAPSHOT_FILE: &str = "dynamic-worker-bootstrap.bin";
const KEY_BODY: &str = "/*dd:deadbeefdeadbeefdeadbeefdeadbeefdeadbeefdeadbeefdeadbeefdeadbeef*/";

#[cfg(feature = "native-source-compiler")]
const PARAMETERS: [&str; 5] = [
    "__dd_imp",
    "__dd_exp",
    "__dd_exp_star",
    "__dd_meta",
    "__dd_dyn_import",
];

#[cfg(feature = "native-source-compiler")]
const BOOTSTRAP: &str = r#"
    let seed = 0;
    const AsyncFunction = (async function () {}).constructor;
    export function seedForSnapshot() { seed = 40; }
    export function run(body) {
        return AsyncFunction(
            "__dd_imp", "__dd_exp", "__dd_exp_star", "__dd_meta", "__dd_dyn_import", body
        )(
            async name => name === "dep" ? seed : 0,
            value => value + 1,
            null,
            { url: "worker" },
            null
        );
    }
    export function unseeded(body) { return new Function(body)(); }
"#;

fn native_runtime(engine: &Engine, program: &[u8]) -> EmbeddedRuntime {
    // SAFETY: all callers pass unchanged native artifacts produced by this fixture
    // using the same build, target architecture and Engine configuration.
    unsafe {
        EmbeddedRuntime::from_precompiled_native_host_program(
            engine,
            program,
            ForeignModuleRegistry::default(),
        )
    }
    .unwrap()
}

fn initialize(
    engine: &Engine,
    runtime: &EmbeddedRuntime,
) -> (Store<WasmStoreState>, EmbeddedInstance) {
    let state = runtime.new_state(RealmBuilder::new().build(), ()).unwrap();
    let mut store = Store::new(engine, state);
    let mut linker = Linker::new(engine);
    runtime.register(&mut store, &mut linker).unwrap();
    let mut instance = runtime.instantiate(&mut store, &mut linker).unwrap();
    assert!(matches!(
        instance.initialize(&mut store).unwrap(),
        EmbeddedEvaluation::Settled(JsCompletion::Normal(_)),
    ));
    (store, instance)
}

fn export(instance: &EmbeddedInstance, store: &mut Store<WasmStoreState>, name: &str) -> JsValue {
    let JsCompletion::Normal(value) = instance.get_export(store, name).unwrap() else {
        panic!("getting export {name} threw");
    };
    value
}

fn prepare_snapshot(
    instance: &EmbeddedInstance,
    store: &mut Store<WasmStoreState>,
) -> [JsValue; 2] {
    let seed = export(instance, store, "seedForSnapshot");
    assert!(matches!(
        instance.call(store, &seed, None, &[]).unwrap(),
        JsCompletion::Normal(_)
    ));
    [
        export(instance, store, "run"),
        export(instance, store, "unseeded"),
    ]
}

fn admit_template(engine: &Engine, bytes: &[u8]) -> PrecompiledDynamicFunction {
    assert!(bytes.starts_with(b"SCRWDF01"));
    assert!(
        EmbeddedRuntime::precompile_dynamic_function_wasm(engine, &bytes[..bytes.len() - 1])
            .is_err()
    );

    // Recompute the envelope checksum to exercise the runtime identity check.
    use sha2::{Digest, Sha256};
    for (offset, reason) in [(8, "runtime key"), (40, "different Scriptw build")] {
        let mut stale = bytes.to_vec();
        stale[offset] ^= 1;
        let checksum_offset = stale.len() - 32;
        let checksum = Sha256::digest(&stale[..checksum_offset]);
        stale[checksum_offset..].copy_from_slice(&checksum);
        let error = EmbeddedRuntime::precompile_dynamic_function_wasm(engine, &stale)
            .err()
            .unwrap();
        assert!(error.message().contains(reason), "{error}");
    }

    EmbeddedRuntime::precompile_dynamic_function_wasm(engine, bytes).unwrap()
}

fn run(
    instance: &mut EmbeddedInstance,
    store: &mut Store<WasmStoreState>,
    handles: &[JsValue],
    template: PrecompiledDynamicFunction,
) {
    instance
        .install_precompiled_dynamic_function(store, template)
        .unwrap();
    let stub = instance.value_str(store, KEY_BODY).unwrap();
    let JsCompletion::Normal(promise) = instance.call(store, &handles[0], None, &[stub]).unwrap()
    else {
        panic!("seeded AsyncFunction threw");
    };
    instance.pump(store).unwrap();
    let JsPromiseState::Fulfilled(value) = instance.promise_state(store, &promise).unwrap() else {
        panic!("seeded AsyncFunction did not fulfill");
    };
    assert_eq!(value.as_number(), Some(42.0));

    // Supply the body at runtime so bootstrap emission cannot prepare this call.
    let unseeded_body = instance.value_str(store, "return 1").unwrap();
    let unseeded = instance.call(store, &handles[1], None, &[unseeded_body]);
    if cfg!(feature = "native-source-compiler") {
        let JsCompletion::Normal(value) = unseeded.unwrap() else {
            panic!("default compiler fallback threw");
        };
        assert_eq!(value.as_number(), Some(1.0));
    } else {
        assert!(unseeded
            .unwrap_err()
            .message()
            .contains("JavaScript source compilation is disabled in this runtime-only build"));
    }
}

fn run_from_snapshot(
    engine: &Engine,
    runtime: &EmbeddedRuntime,
    snapshot: &[u8],
    template: PrecompiledDynamicFunction,
) {
    // SAFETY: the snapshot is the unchanged capture made by this fixture with
    // the same build, target architecture and Engine configuration.
    let snapshot = unsafe { EmbeddedSnapshot::from_bytes(engine, snapshot) }.unwrap();
    assert_eq!(snapshot.dynamic_module_count(), 0);
    let (mut store, mut instance, handles) = runtime
        .instantiate_from_snapshot(RealmBuilder::new().build(), (), &snapshot)
        .unwrap();
    run(&mut instance, &mut store, &handles, template);
}

#[cfg(feature = "native-source-compiler")]
pub(super) fn produce_and_verify(engine: &Engine, directory: Option<&Path>) {
    use scriptw_engine::{
        compile_precompiled_dynamic_function_wasm, CompileOptions, DynamicFunctionKind,
    };

    let mut arguments = PARAMETERS.to_vec();
    arguments.push(
        r#"const ns = await __dd_imp("dep"); return __dd_exp(ns + (__dd_meta.url === "worker" ? 1 : 0));"#,
    );
    let mut keys = PARAMETERS.to_vec();
    keys.push(KEY_BODY);
    let envelope = compile_precompiled_dynamic_function_wasm(
        DynamicFunctionKind::Async,
        &arguments,
        Some(&keys),
    )
    .unwrap();
    let template = admit_template(engine, &envelope);
    let compiler = scriptw_engine::Engine::new(RealmBuilder::new().build());
    let unit = compiler
        .compile_module(BOOTSTRAP, CompileOptions::default())
        .unwrap();
    let artifact = compiler.emit_wasm_native_host(&unit).unwrap();
    let program = EmbeddedRuntime::precompile_native_host_program(engine, &artifact).unwrap();
    let runtime = native_runtime(engine, &program);
    let (mut store, mut instance) = initialize(engine, &runtime);
    let handles = prepare_snapshot(&instance, &mut store);
    // Capture before the Store sees any installed template or dynamic module.
    let snapshot = instance
        .capture_snapshot(&mut store, &[&handles[0], &handles[1]])
        .unwrap();
    assert_eq!(snapshot.dynamic_module_count(), 0);
    let snapshot = snapshot.to_bytes().unwrap();
    run(&mut instance, &mut store, &handles, template.clone());
    drop(store);
    run_from_snapshot(engine, &runtime, &snapshot, template);

    if let Some(directory) = directory {
        std::fs::write(directory.join(TEMPLATE_FILE), envelope).unwrap();
        std::fs::write(directory.join(PROGRAM_FILE), program).unwrap();
        std::fs::write(directory.join(SNAPSHOT_FILE), snapshot).unwrap();
    }
}

#[cfg(not(feature = "compiler"))]
pub(super) fn verify_deployment(engine: &Engine, directory: &Path) {
    let bytes = std::fs::read(directory.join(TEMPLATE_FILE)).unwrap();
    let template = admit_template(engine, &bytes);
    let program = std::fs::read(directory.join(PROGRAM_FILE)).unwrap();
    let runtime = native_runtime(engine, &program);
    let (mut store, mut instance) = initialize(engine, &runtime);
    let handles = prepare_snapshot(&instance, &mut store);
    run(&mut instance, &mut store, &handles, template.clone());
    drop(store);

    let snapshot = std::fs::read(directory.join(SNAPSHOT_FILE)).unwrap();
    run_from_snapshot(engine, &runtime, &snapshot, template);
}
