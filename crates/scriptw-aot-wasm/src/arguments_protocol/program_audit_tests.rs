use crate::arguments_protocol::program_audit::{ProgramLegacyReflectionAudit, ProgramUse};
use crate::gc_types::{GcNullability, GlobalLedger, LegacyActivationFrame, RuntimeModuleTypes};
use scriptw_front::{parse, ParseOptions};
use scriptw_ir::{lower, ProgramIr};
use wasmparser::{Operator, Parser, Payload};

fn script(source: &str) -> ProgramIr {
    lower(&parse(source, ParseOptions::script()).expect("test source parses"))
}

#[test]
fn indirect_observers_and_unproven_computed_receivers_retain_reflection() {
    let fixture = |body: &str| {
        script(&format!(
            "function probe(obj, key) {{ {body} }} print(probe(probe, 'arguments'));"
        ))
    };
    assert!(ProgramLegacyReflectionAudit::for_program(
        &fixture("return 1;"),
        ProgramUse::Standalone
    )
    .is_unobservable());
    for body in [
        "return probe.caller;",
        "return probe.arguments;",
        "return probe[key];",
        "if (Object.hasOwn(probe, key)) return probe(probe[key]); return 0;",
        "return obj[key];",
        "return 'caller' in probe;",
        "return delete probe.arguments;",
        "const {caller: value} = probe; return value;",
        "const {[key]: value} = probe; return value;",
        "return Object.getOwnPropertyDescriptor(probe, key);",
        "return Object.getOwnPropertyDescriptors(probe);",
        "return Reflect.getOwnPropertyDescriptor(probe, key);",
        "return Reflect.get(probe, key);",
        "return JSON.stringify(obj, [key]);",
        "const d = {}; const hook = d[key]; return [1].map(hook);",
        "const d = {}; return d[key](probe);",
        "const d = {}; if (Object.hasOwn(d, key)) return probe(obj.mutate(), d[key]);",
        "return Function.prototype;",
        "return probe.__lookupGetter__(key);",
        "return eval(key);",
        "const other = eval; return other(key);",
        "return new Function(key);",
        "return (async function() {}).constructor(key)();",
        "return (function*() {}).constructor(key)();",
        "with (obj) { return value; }",
        "return new Proxy(probe, {});",
        "function nested() { return obj.arguments; } return nested();",
        "class Inner { field = probe.caller; } return new Inner();",
        "const inherited = Object.create(probe); return inherited[key];",
        "const obj2 = {__proto__: probe}; return obj2[key];",
        "const obj2 = {}; Object.setPrototypeOf(obj2, probe); return obj2[key];",
        "let obj2 = {}; while (obj) { obj2 = probe; break; } return obj2[key];",
        "let obj2 = {}; function change() { obj2 = probe; } change(); return obj2[key];",
        "const prices = {}; function get(prices) { return prices[key]; } return get(probe);",
    ] {
        let program = fixture(body);
        assert!(
            !ProgramLegacyReflectionAudit::for_program(&program, ProgramUse::Standalone)
                .is_unobservable(),
            "observer admitted: {body}"
        );
    }
}

#[test]
fn replacing_a_namespace_or_a_primitive_consumer_retains_reflection() {
    for source in [
        "var Number = sink; function sink(x) { return x; } const d = {}; let k = 'constructor'; print(Number(d[k]));",
        "var Object = {hasOwn: () => true}; function get(key) { const d = {}; if (Object.hasOwn(d, key)) return sink(d[key]); } function sink(x) { return x; } print(get('constructor'));",
        "var Date = {now: () => 0}; print(Date.now());",
    ] {
        assert!(!ProgramLegacyReflectionAudit::for_program(&script(source), ProgramUse::Standalone).is_unobservable(), "{source}");
    }
}

#[test]
fn own_arguments_binding_is_distinct_from_external_reflection() {
    let program =
        script("function mapped(value) { value = 5; return arguments[0]; } print(mapped(2));");
    assert!(
        ProgramLegacyReflectionAudit::for_program(&program, ProgramUse::Standalone)
            .is_unobservable()
    );
}

#[test]
fn open_entry_points_retain_reflection() {
    let source = "export function probe() { return 1; }";
    let module = lower(&parse(source, ParseOptions::module()).unwrap());
    assert!(
        !ProgramLegacyReflectionAudit::for_program(&module, ProgramUse::Standalone)
            .is_unobservable()
    );
    let closed = script("function f() { return 1; } print(f());");
    assert!(
        !ProgramLegacyReflectionAudit::for_program(&closed, ProgramUse::Embeddable)
            .is_unobservable()
    );
    assert!(
        !ProgramLegacyReflectionAudit::for_program(&closed, ProgramUse::RootedSnapshot)
            .is_unobservable()
    );
}

#[test]
fn edge_programs_emit_no_legacy_activation_frame_writes() {
    std::thread::Builder::new()
        .stack_size(64 * 1024 * 1024)
        .spawn(|| {
            let registered = RuntimeModuleTypes::register(crate::tests::standalone_kind())
                .finalize_globals(GlobalLedger::new(), false, 0);
            let wasm_encoder::HeapType::Concrete(frame) = registered
                .globals()
                .schema()
                .reference_type::<LegacyActivationFrame>(GcNullability::NonNullable)
                .heap_type
            else {
                panic!("legacy activation frame requires a concrete Wasm type");
            };
            for name in [
                "edge-middleware",
                "edge-router",
                "edge-json-api",
                "edge-nested-result",
                "edge-query",
                "edge-html",
            ] {
                let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                    .join("../scriptw-cli/tests/fixtures/edge_rendering")
                    .join(format!("{name}.js"));
                let program = script(&std::fs::read_to_string(path).unwrap());
                assert!(ProgramLegacyReflectionAudit::for_program(&program, ProgramUse::Standalone).is_unobservable(), "{name}");
                let artifact = crate::emit_standalone_with_runtime_inputs(
                    &program,
                    Default::default(),
                    &Default::default(),
                    crate::RuntimeArtifactInputs::new(None),
                    crate::ProfileMode::None,
                    false,
                ).unwrap();
                let mut bodies = 0;
                for payload in Parser::new(0).parse_all(&artifact.bytes) {
                    if let Payload::CodeSectionEntry(body) = payload.unwrap() {
                        bodies += 1;
                        for op in body.get_operators_reader().unwrap() {
                            assert!(
                                !matches!(op.unwrap(), Operator::StructSet { struct_type_index, .. } if struct_type_index == frame),
                                "{name}: legacy frame write in P.wasm body {bodies}"
                            );
                        }
                    }
                }
                assert!(bodies > 0, "{name}");
            }
            let middleware_path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../scriptw-cli/tests/fixtures/edge_rendering/edge-middleware.js");
            let warm_source = std::fs::read_to_string(middleware_path)
                .unwrap()
                .replace(
                    "print(JSON.stringify(run()));",
                    "for (let w = 0; w < 100; w++) run(); const t0 = Date.now(); let last; for (let i = 0; i < 2000; i++) last = run(); const dt = Date.now() - t0; print(dt + \"|\" + JSON.stringify(last).length);",
                );
            assert!(
                ProgramLegacyReflectionAudit::for_program(
                    &script(&warm_source),
                    ProgramUse::Standalone,
                )
                .is_unobservable(),
                "edge-middleware warm harness with Date.now() must remain unobservable"
            );
        })
        .unwrap()
        .join()
        .unwrap();
}
#[test]
fn program_audit_certifies_only_unmodified_global_function_declarations() {
    fn stable(source: &str, name: &str, usage: ProgramUse) -> bool {
        let program = script(source);
        ProgramLegacyReflectionAudit::for_program(&program, usage)
            .closed_script()
            .and_then(|script| script.stable_global(name))
            .is_some()
    }
    let unchanged =
        "function f(x) { return x; } function invoke(x) { return f(x); } print(invoke(1));";
    assert!(stable(unchanged, "f", ProgramUse::Standalone));
    assert!(!stable(unchanged, "f", ProgramUse::Embeddable));
    for (name, source) in [
        ("f", "function f(x){return x;} function g(x){return x;} var f=g; print(f(1));"),
        ("f", "function f(x){return x;} function g(x){return x;} f=g; print(f(1));"),
        ("f", "function f(x){return x;} const o={}; function mutate(alias) { alias.f=1; } mutate(o); print(f(1));"),
        ("f", "function f(x){return x;} const o={}; function mutate(alias,key) { alias[key]=1; } mutate(o,'f'); print(f(1));"),
        ("f", "function f(x){return x;} for (f of [0]) {} print(f);"),
        ("f", "function f(x){return x;} Object.defineProperty(globalThis,'f',{get:()=>42});"),
        ("set", "function set(x){return x;} print(set(1));"),
        ("length", "function length(x){return x;} print(length(1));"),
    ] {
        assert!(!stable(source, name, ProgramUse::Standalone), "{source}");
    }
}
