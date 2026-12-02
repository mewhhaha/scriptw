//! Equal ordered data layouts share metadata across source bodies.
use crate::{linked_bodies::module_bodies, property_read_plans::Module};
use scriptw_front::{parse, ParseOptions};
use scriptw_ir::lower;
use wasmparser::{HeapType, Operator, UnpackedIndex, ValType, Validator, WasmFeatures};

fn shape_slot(body: &[Operator<'_>], resolve_index: u32) -> i32 {
    let mut sites = Vec::new();
    for (index, op) in body.iter().enumerate() {
        let Operator::Call { function_index } = op else {
            continue;
        };
        if *function_index != resolve_index {
            continue;
        }
        // CompactDataShapeResolve(program, site, ordinals, ordered, lacks_to_json)
        // emits `I32Const(site)` followed by `LocalGet(ordinals)`, two flag `I32Const`s, and `Call`.
        let site = body[..index]
            .iter()
            .rev()
            .filter_map(|op| match op {
                Operator::I32Const { value } => Some(*value),
                _ => None,
            })
            .nth(2)
            .expect("the real shape-resolve call receives a constant site id");
        sites.push(site);
    }
    assert_eq!(sites.len(), 1, "one actual birth-layout resolve call");
    sites[0]
}

fn assert_layout_slots() {
    let source = r#"
function one(value) { return {x:value,y:2}; }
function two(value) { return {x:value,y:3}; }
function reversed(value) { return {y:4,x:value}; }
function changed(value) { return {x:value,z:5}; }
function wide(value) { return {x:value,y:6,z:7}; }
globalThis.layouts=[one,two,reversed,changed,wide];
"#;
    let parsed = parse(source, ParseOptions::script()).unwrap();
    let artifact = scriptw_aot_wasm::emit(&lower(&parsed)).unwrap();
    for bytes in [
        artifact.bytes.as_slice(),
        artifact.runtime().unwrap().bytes(),
    ] {
        Validator::new_with_features(WasmFeatures::all())
            .validate_all(bytes)
            .unwrap();
    }
    let program = Module::read(&artifact.bytes, true);
    let runtime = Module::read(artifact.runtime().unwrap().bytes(), false);
    let (allocate, _) = runtime.named("helper::compact_literal_allocate");
    let ValType::Ref(shape_parameter) = runtime.function_type(allocate).params()[3] else {
        panic!("the actual allocator accepts a typed shape");
    };
    let HeapType::Concrete(UnpackedIndex::Module(shape)) = shape_parameter.heap_type() else {
        panic!("shape parameter retains its concrete R/P prefix type");
    };
    assert_eq!(
        program.types[shape as usize], runtime.types[shape as usize],
        "P and R share the canonical CompactDataShape type index"
    );
    let (resolve_runtime_index, _) = runtime.named("helper::compact_data_shape_resolve");
    let resolve_import = program.imported_runtime_function(&runtime, resolve_runtime_index);
    let bodies = module_bodies(&artifact.bytes);
    let slots = |name: &str| {
        let entries = bodies
            .iter()
            .filter(|body| body.name.starts_with(&format!("js::{name}#")))
            .map(|body| {
                let (_, code) = program.named(&body.name);
                let births = code
                    .iter()
                    .filter(|op| {
                        matches!(op,
                    Operator::StructNew { struct_type_index } if *struct_type_index == shape)
                    })
                    .count();
                assert_eq!(births, 0, "P delegates shape miss construction to shared R");
                shape_slot(code, resolve_import)
            })
            .collect::<Vec<_>>();
        assert!(
            !entries.is_empty(),
            "all actual source variants are checked"
        );
        assert!(entries.iter().all(|slot| *slot == entries[0]));
        entries[0]
    };
    let first = slots("one");
    assert_eq!(
        first,
        slots("two"),
        "values and sites do not fragment identity"
    );
    let mut distinct = vec![first, slots("reversed"), slots("changed"), slots("wide")];
    distinct.sort();
    distinct.dedup();
    assert_eq!(
        distinct.len(),
        4,
        "order, key names and width remain distinct"
    );
}

#[test]
fn equal_ordered_literal_keys_share_the_actual_program_shape_table_slot() {
    std::thread::Builder::new()
        .name("compact-birth-layouts".into())
        .stack_size(64 * 1024 * 1024)
        .spawn(assert_layout_slots)
        .unwrap()
        .join()
        .unwrap();
}
