use crate::linked_bodies::{module_bodies, EncodedBody};
use scriptw_aot_wasm::{emit, WasmArtifact};
use scriptw_front::{parse, ParseOptions};
use wasmparser::{BinaryReader, Parser, Payload, Validator, WasmFeatures};

fn compile(source: &'static str) -> WasmArtifact {
    std::thread::Builder::new()
        .stack_size(64 * 1024 * 1024)
        .spawn(move || {
            let script = parse(source, ParseOptions::script()).unwrap();
            emit(&scriptw_ir::lower(&script)).unwrap()
        })
        .unwrap()
        .join()
        .unwrap()
}

fn cold_indices(bytes: &[u8]) -> Option<Vec<u32>> {
    Validator::new_with_features(WasmFeatures::all())
        .validate_all(bytes)
        .expect("module with layout metadata validates");
    let mut result = None;
    for payload in Parser::new(0).parse_all(bytes) {
        if let Payload::CustomSection(section) = payload.unwrap() {
            if section.name() == "squid:cold" {
                assert!(result.is_none(), "multiple cold sections");
                let mut reader = BinaryReader::new(section.data(), section.data_offset());
                assert_eq!(reader.read_u8().unwrap(), 1);
                let count = reader.read_var_u32().unwrap();
                assert_ne!(count, 0, "empty cold section");
                let indices: Vec<_> = (0..count).map(|_| reader.read_var_u32().unwrap()).collect();
                assert!(reader.eof(), "trailing bytes in cold section");
                assert!(indices.windows(2).all(|pair| pair[0] < pair[1]));
                result = Some(indices);
            }
        }
    }
    result
}

fn assert_defined_indices(indices: &[u32], bodies: &[EncodedBody<'_>]) {
    // module_bodies counts only function imports, then indexes the code section.
    let defined = bodies.first().unwrap().index..=bodies.last().unwrap().index;
    for index in indices {
        assert!(
            defined.contains(index),
            "cold index {index} outside {defined:?}"
        );
    }
}

#[test]
fn cold_indices_resolve_to_errors_reflection_and_guard_misses() {
    let artifact = compile("function run() { return Math.imul(2, 3) + 1; } run();");
    let runtime = artifact.runtime().unwrap().bytes();
    let cold = cold_indices(runtime).expect("R has strictly cold definitions");
    let bodies = module_bodies(runtime);
    assert_defined_indices(&cold, &bodies);
    for (name, expected) in [
        // Existing cold and hot invariants.
        ("helper::runtime_error_for_throw", true),
        ("helper::legacy_reflection_resolve", true),
        ("helper::legacy_parameter_environment_allocate", true),
        ("helper::object_read", false),
        ("helper::object_write", false),
        ("helper::map_get_guarded", false),
        ("helper::map_set_guarded", false),
        ("builtin::Array.prototype.push", false),
        ("builtin::JSON.stringify", false),
        // Cold standard builtin families.
        ("builtin::Temporal.PlainDate", true),
        ("builtin::Intl.DateTimeFormat", true),
        ("builtin::Date.prototype.toISOString", true),
        ("builtin::DataView.prototype.getFloat16", true),
        ("builtin::DataView.prototype.getUint32", false),
        ("builtin::DataView.prototype.getFloat64", false),
        ("builtin::BigInt", true),
        ("builtin::Atomics.load", true),
        ("builtin::Reflect.apply", true),
        ("builtin::DisposableStack", true),
        ("builtin::ShadowRealm", true),
        ("builtin::WeakRef", true),
        ("builtin::Generator.prototype.next", true),
        ("builtin::Iterator.prototype.map", true),
        ("builtin::Int32Array", true),
        ("builtin::Uint8Array.fromBase64", true),
        ("builtin::String.prototype.anchor", true),
        ("builtin::Error.prototype.toString", true),
        // Cold runtime helpers.
        ("helper::temporal_calendar_identifier", true),
        ("helper::bigint_arithmetic", true),
        ("helper::realm_ensure_temporal", true),
        ("helper::with_environment_has_binding", true),
        ("helper::async_generator_start_body", true),
        ("helper::decimal_to_binary64", true),
        ("helper::program_checkpoint_run", true),
        ("helper::global_lexical_declaration_check", true),
        // Hot edge/RSC builtins and helpers must remain hot.
        ("builtin::Array.prototype.map", false),
        ("builtin::String.prototype.split", false),
        ("builtin::Map.prototype.get", false),
        ("builtin::WeakMap.prototype.get", false),
        ("builtin::JSON.parse", false),
        ("builtin::Promise.prototype.then", false),
        ("builtin::Array Iterator.prototype.next", false),
        ("builtin::String Iterator.prototype.next", false),
        ("builtin::Map Iterator.prototype.next", false),
        ("builtin::Set Iterator.prototype.next", false),
        ("builtin::Uint8Array", false),
        ("builtin::ArrayBuffer.isView", false),
        ("builtin::ReadableStream", false),
        ("builtin::TextEncoderPrototypeEncode", false),
        ("helper::string_concat", false),
        ("helper::cached_property_read", false),
        ("helper::cached_property_add", false),
        ("helper::string_guarded_split1", false),
    ] {
        let body = bodies.iter().find(|f| f.name == name).expect(name);
        assert_eq!(cold.contains(&body.index), expected, "{name}");
    }

    let cold = cold_indices(&artifact.bytes).expect("guarded P has a cold twin");
    let bodies = module_bodies(&artifact.bytes);
    assert_defined_indices(&cold, &bodies);
    let fallback = bodies
        .iter()
        .find(|f| f.name.starts_with("js::run#") && f.name.ends_with("$builtin-fallback"))
        .expect("run fallback");
    assert!(cold.contains(&fallback.index));
    let run = bodies
        .iter()
        .find(|f| f.name.starts_with("js::run#") && !f.name.ends_with("$builtin-fallback"))
        .expect("guarded run");
    let main = bodies.iter().find(|f| f.name == "scriptw::main").unwrap();
    assert!(!cold.contains(&run.index));
    assert!(!cold.contains(&main.index));
}

#[test]
fn empty_standalone_has_no_cold_section() {
    let artifact = compile("");
    assert!(artifact.runtime().is_none());
    assert_eq!(cold_indices(&artifact.bytes), None);
    assert_eq!(artifact.bytes.len(), 125);
}
