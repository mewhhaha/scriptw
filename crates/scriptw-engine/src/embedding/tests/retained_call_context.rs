//! The retained exported call enters through a bridge typed once at
//! first use and an entry Realm/Environment/program retained once at
//! initialize. These tests pin that the retained identities stay exactly the
//! live ones and that sharing one empty argument array is unobservable.
use super::*;

fn normal(completion: JsCompletion) -> JsValue {
    match completion {
        JsCompletion::Normal(value) => value,
        JsCompletion::Throw(value) => panic!("unexpected JavaScript throw: {value:?}"),
    }
}

fn export(
    instance: &EmbeddedInstance,
    store: &mut WasmtimeStore<WasmStoreState>,
    name: &str,
) -> JsValue {
    normal(instance.get_export(store, name).unwrap())
}

fn boolean(completion: JsCompletion) -> bool {
    normal(completion).as_boolean().expect("Boolean result")
}

#[test]
fn immediate_checkpoint_requires_no_rejection_or_weak_job() {
    let app = artifact(
        r#"
        let value = 0;
        const registry = new FinalizationRegistry((held) => { value = held; });
        export function idle() { Promise.resolve().then(() => { value = 7; }); }
        export function read() { return value; }
        export function reject() { Promise.resolve().then(() => { throw 19; }); }
        export function weak() { const target = {}; return new WeakRef(target).deref() === target; }
        export function register() { registry.register({}, 37); }
        "#,
        ForeignModuleRegistry::default(),
    );
    let runtime = EmbeddedRuntime::compile(&shared_wasm_engine().unwrap(), &app).unwrap();
    let mut store = store(&runtime, 0.0);
    let mut linker = linker(&runtime);
    runtime.register(&mut store, &mut linker).unwrap();
    let mut instance = runtime.instantiate(&mut store, &mut linker).unwrap();
    assert!(instance.checkpoint_has_no_work(&mut store).is_err());
    instance.initialize(&mut store).unwrap();
    let idle = export(&instance, &mut store, "idle");
    let read = export(&instance, &mut store, "read");
    let reject = export(&instance, &mut store, "reject");
    let weak = export(&instance, &mut store, "weak");
    let register = export(&instance, &mut store, "register");

    normal(instance.call(&mut store, &idle, None, &[]).unwrap());
    assert!(instance.checkpoint_has_no_work(&mut store).unwrap());
    assert_eq!(
        normal(instance.call(&mut store, &read, None, &[]).unwrap()).as_number(),
        Some(7.0)
    );

    normal(instance.call(&mut store, &reject, None, &[]).unwrap());
    assert!(!instance.checkpoint_has_no_work(&mut store).unwrap());
    assert!(
        matches!(instance.pump(&mut store).unwrap(), EmbeddedEvaluation::Settled(JsCompletion::Throw(error)) if error.as_number() == Some(19.0))
    );
    assert!(instance.checkpoint_has_no_work(&mut store).unwrap());

    assert!(boolean(
        instance.call(&mut store, &weak, None, &[]).unwrap()
    ));
    assert!(instance.checkpoint_has_no_work(&mut store).unwrap());

    normal(instance.call(&mut store, &register, None, &[]).unwrap());
    store.gc(None).unwrap();
    assert!(!instance.checkpoint_has_no_work(&mut store).unwrap());
    assert!(matches!(
        instance.pump(&mut store).unwrap(),
        EmbeddedEvaluation::Settled(JsCompletion::Normal(_))
    ));
    assert_eq!(
        normal(instance.call(&mut store, &read, None, &[]).unwrap()).as_number(),
        Some(37.0)
    );
}

#[test]
fn immediate_checkpoint_requires_normally_initialized_entry() {
    let app = artifact(
        "throw 27; export function value() { return 1; }",
        ForeignModuleRegistry::default(),
    );
    let runtime = EmbeddedRuntime::compile(&shared_wasm_engine().unwrap(), &app).unwrap();
    let mut store = store(&runtime, 0.0);
    let mut linker = linker(&runtime);
    runtime.register(&mut store, &mut linker).unwrap();
    let mut instance = runtime.instantiate(&mut store, &mut linker).unwrap();
    assert!(matches!(
        instance.initialize(&mut store).unwrap(),
        EmbeddedEvaluation::Settled(JsCompletion::Throw(error)) if error.as_number() == Some(27.0)
    ));
    assert!(!instance.checkpoint_has_no_work(&mut store).unwrap());
    assert!(matches!(
        instance.pump(&mut store).unwrap(),
        EmbeddedEvaluation::Settled(JsCompletion::Throw(error)) if error.as_number() == Some(27.0)
    ));
}

#[test]
fn direct_snapshot_restore_rebinds_weak_entries_roots_and_host_hooks_per_store() {
    struct PrintLog(Arc<Mutex<Vec<String>>>);
    impl HostHooks for PrintLog {
        fn print_line(&self, line: &str) {
            self.0.lock().unwrap().push(line.to_owned());
        }
    }
    fn realm(log: &Arc<Mutex<Vec<String>>>) -> Realm {
        RealmBuilder::new()
            .with_host_hooks(Box::new(PrintLog(Arc::clone(log))))
            .build()
    }
    let app = artifact(
        r#"
        print("initialize");
        const key = {};
        const counts = new WeakMap();
        counts.set(key, 40);
        export function render() {
            print("render");
            const next = counts.get(key) + 1;
            counts.set(key, next);
            return next;
        }
        "#,
        ForeignModuleRegistry::default(),
    );
    let runtime = EmbeddedRuntime::compile(&shared_wasm_engine().unwrap(), &app).unwrap();
    let init_log = Arc::new(Mutex::new(Vec::new()));
    let snapshot = {
        let state = runtime.new_state(realm(&init_log), ()).unwrap();
        let mut store = WasmtimeStore::new(&runtime.engine, state);
        let mut linker = WasmtimeLinker::new(&runtime.engine);
        runtime.register(&mut store, &mut linker).unwrap();
        let mut instance = runtime.instantiate(&mut store, &mut linker).unwrap();
        assert!(matches!(
            instance.initialize(&mut store).unwrap(),
            EmbeddedEvaluation::Settled(JsCompletion::Normal(_))
        ));
        let render = export(&instance, &mut store, "render");
        instance.capture_snapshot(&mut store, &[&render]).unwrap()
    };
    let log_a = Arc::new(Mutex::new(Vec::new()));
    let log_b = Arc::new(Mutex::new(Vec::new()));
    let (mut a, app_a, roots_a) = runtime
        .instantiate_from_snapshot(realm(&log_a), 1u8, &snapshot)
        .unwrap();
    let (mut b, app_b, roots_b) = runtime
        .instantiate_from_snapshot(realm(&log_b), 2u8, &snapshot)
        .unwrap();
    assert!(app_a.checkpoint_has_no_work(&mut a).unwrap());
    assert!(app_b.checkpoint_has_no_work(&mut b).unwrap());
    let bytes = snapshot.to_bytes().unwrap();
    // SAFETY: this test generated the snapshot for the same runtime above.
    let snapshot = unsafe { EmbeddedSnapshot::from_bytes(&runtime.engine, &bytes) }.unwrap();
    let (mut restored, app, _) = runtime
        .instantiate_from_snapshot(realm(&Arc::new(Mutex::new(Vec::new()))), 3u8, &snapshot)
        .unwrap();
    assert!(!app.checkpoint_has_no_work(&mut restored).unwrap());
    assert_eq!(a.data().user_data::<u8>(), Some(&1));
    assert_eq!(b.data().user_data::<u8>(), Some(&2));
    assert!(app_b.call(&mut b, &roots_a[0], None, &[]).is_err());
    for expected in [41.0, 42.0] {
        a.gc(None).unwrap();
        let result = normal(app_a.call(&mut a, &roots_a[0], None, &[]).unwrap());
        assert_eq!(result.as_number(), Some(expected));
    }
    drop(a);
    b.gc(None).unwrap();
    let result = normal(app_b.call(&mut b, &roots_b[0], None, &[]).unwrap());
    assert_eq!(result.as_number(), Some(41.0));
    assert_eq!(&*init_log.lock().unwrap(), &["initialize"]);
    assert_eq!(&*log_a.lock().unwrap(), &["render", "render"]);
    assert_eq!(&*log_b.lock().unwrap(), &["render"]);
}

#[test]
fn retained_entry_context_and_typed_call_stay_exact_across_calls_and_gc() {
    let artifact = artifact(
        r#"
let kept = [];
let firstGlobal;
export function empty() {}
export function count() { return arguments.length; }
export function keep() {
  arguments[0] = kept.length;
  kept.push(arguments);
  const first = kept[0];
  return arguments.length === 0 && first[0] === 0 &&
    (kept.length === 1 || first !== arguments);
}
export function receiver() { return this === undefined; }
export function identity() { return this; }
export function global() {
  if (firstGlobal === undefined) firstGlobal = globalThis;
  return firstGlobal === globalThis;
}
export function boom() { throw 7; }
export function hello() { print('hello'); }
"#,
        ForeignModuleRegistry::default(),
    );
    let runtime = EmbeddedRuntime::compile(&shared_wasm_engine().unwrap(), &artifact).unwrap();
    let mut store = store(&runtime, 0.0);
    let mut linker = WasmtimeLinker::new(&runtime.engine);
    runtime.register(&mut store, &mut linker).unwrap();
    let mut instance = runtime.instantiate(&mut store, &mut linker).unwrap();
    assert!(
        !instance.bridges.has_typed_call(),
        "instantiation leaves the call bridge untyped"
    );
    assert!(
        instance.entry.is_none(),
        "main has not created the entry Realm"
    );
    assert!(matches!(
        instance.initialize(&mut store).unwrap(),
        EmbeddedEvaluation::Settled(JsCompletion::Normal(_))
    ));
    assert_eq!(
        instance.entry_context_is_current(&mut store).unwrap(),
        Some(true),
        "initialize retains the live entry context"
    );

    let empty = export(&instance, &mut store, "empty");
    let count = export(&instance, &mut store, "count");
    let keep = export(&instance, &mut store, "keep");
    let receiver = export(&instance, &mut store, "receiver");
    let identity = export(&instance, &mut store, "identity");
    let global = export(&instance, &mut store, "global");
    let boom = export(&instance, &mut store, "boom");
    let hello = export(&instance, &mut store, "hello");
    let one = instance
        .value(&mut store, ForeignValue::Number(1.0))
        .unwrap();
    let two = instance
        .value(&mut store, ForeignValue::Number(2.0))
        .unwrap();
    assert!(
        !instance.bridges.has_typed_call(),
        "initialization and export reads leave the call bridge untyped"
    );

    for round in 0..2 {
        assert!(normal(instance.call(&mut store, &empty, None, &[]).unwrap()).is_undefined());
        assert!(
            instance.bridges.has_typed_call(),
            "the first call retains the typed bridge"
        );
        // Zero-argument calls share one empty argument array; arity and
        // each call's own arguments object stay exact around non-empty calls.
        for (arguments, expected) in [
            (&[][..], 0.0),
            (&[one.clone(), two.clone()][..], 2.0),
            (&[][..], 0.0),
        ] {
            assert_eq!(
                normal(instance.call(&mut store, &count, None, arguments).unwrap()).as_number(),
                Some(expected)
            );
        }
        for _ in 0..3 {
            assert!(boolean(
                instance.call(&mut store, &keep, None, &[]).unwrap()
            ));
        }
        // An absent receiver is undefined; an explicit one is passed as is.
        assert!(boolean(
            instance.call(&mut store, &receiver, None, &[]).unwrap()
        ));
        assert_eq!(
            normal(
                instance
                    .call(&mut store, &identity, Some(&two), &[])
                    .unwrap()
            )
            .as_number(),
            Some(2.0)
        );
        assert!(boolean(
            instance.call(&mut store, &global, None, &[]).unwrap()
        ));
        let JsCompletion::Throw(thrown) = instance.call(&mut store, &boom, None, &[]).unwrap()
        else {
            panic!("boom throws");
        };
        assert_eq!(thrown.as_number(), Some(7.0));
        assert!(normal(instance.call(&mut store, &hello, None, &[]).unwrap()).is_undefined());
        assert_eq!(
            instance.take_output(&mut store).unwrap(),
            [HostOutputEvent::PrintLine("hello".into())]
        );
        // A moving collection relocates the retained roots, never replaces
        // what they name.
        store.gc(None).unwrap();
        assert_eq!(
            instance.entry_context_is_current(&mut store).unwrap(),
            Some(true),
            "round {round}: the retained entry context went stale"
        );
    }
}

#[test]
fn capture_snapshot_clears_cached_js_throw_signal_and_rethrows_after_restore() {
    let app = artifact(
        r#"
        function fail(v) {
            throw v;
        }
        let caughtBeforeSnapshot = 0;
        try {
            fail(19);
        } catch (e) {
            caughtBeforeSnapshot = e;
        }
        export function run(x) {
            try {
                fail(x + caughtBeforeSnapshot);
            } catch (e) {
                return e;
            }
        }
        export function escape(x) {
            fail(x);
        }
        "#,
        ForeignModuleRegistry::default(),
    );
    let runtime = EmbeddedRuntime::compile(&shared_wasm_engine().unwrap(), &app).unwrap();
    let snapshot = {
        let state = runtime.new_state(RealmBuilder::new().build(), ()).unwrap();
        let mut store = WasmtimeStore::new(&runtime.engine, state);
        let mut linker = WasmtimeLinker::new(&runtime.engine);
        runtime.register(&mut store, &mut linker).unwrap();
        let mut instance = runtime.instantiate(&mut store, &mut linker).unwrap();
        assert!(matches!(
            instance.initialize(&mut store).unwrap(),
            EmbeddedEvaluation::Settled(JsCompletion::Normal(_))
        ));
        let run = export(&instance, &mut store, "run");
        let escape = export(&instance, &mut store, "escape");
        // Populate the cached singleton `exnref` global before snapshotting.
        let five = instance
            .value(&mut store, ForeignValue::Number(5.0))
            .unwrap();
        assert_eq!(
            normal(instance.call(&mut store, &run, None, &[five]).unwrap()).as_number(),
            Some(24.0)
        );
        instance
            .capture_snapshot(&mut store, &[&run, &escape])
            .expect("capture_snapshot must clear cached js_throw_signal_exn")
    };
    let (mut store, app, roots) = runtime
        .instantiate_from_snapshot(RealmBuilder::new().build(), (), &snapshot)
        .unwrap();
    let arg = app.value(&mut store, ForeignValue::Number(23.0)).unwrap();
    assert_eq!(
        normal(app.call(&mut store, &roots[0], None, &[arg]).unwrap()).as_number(),
        Some(42.0)
    );
    let boom_arg = app.value(&mut store, ForeignValue::Number(99.0)).unwrap();
    let JsCompletion::Throw(thrown) = app.call(&mut store, &roots[1], None, &[boom_arg]).unwrap()
    else {
        panic!("escape must throw after snapshot restore");
    };
    assert_eq!(thrown.as_number(), Some(99.0));
}
