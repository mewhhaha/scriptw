#![cfg(test)]

use super::*;
use wasm_encoder::{
    CompositeType, EntityType, FuncType, Function, FunctionSection, HeapType, ImportSection,
    Instruction, RefType, SubType, TypeSection, ValType,
};

fn reference(index: u32) -> ValType {
    ValType::Ref(RefType {
        nullable: true,
        heap_type: HeapType::Concrete(index),
    })
}

#[test]
fn standalone_scalar_scripts_need_only_main() {
    for source in [
        "",
        "1;",
        "1 + 2;",
        "true;",
        "false;",
        "null;",
        "undefined;",
        "void 0;",
    ] {
        let parsed = scriptw_front::parse(source, scriptw_front::ParseOptions::script()).unwrap();
        let artifact = crate::emit(&scriptw_ir::lower(&parsed)).unwrap();
        assert!(artifact.runtime().is_none(), "{source}");
        let mut sections = Vec::new();
        for payload in parser().parse_all(&artifact.bytes) {
            match payload.unwrap() {
                Payload::TypeSection(types) => {
                    assert_eq!(types.count(), 1);
                    assert_eq!(
                        types
                            .into_iter_err_on_gc_types()
                            .next()
                            .unwrap()
                            .unwrap()
                            .results()
                            .len(),
                        5
                    );
                    sections.push("types");
                }
                Payload::FunctionSection(functions) => {
                    assert_eq!(functions.count(), 1);
                    sections.push("functions");
                }
                Payload::ExportSection(exports) => {
                    assert_eq!(exports.count(), 1);
                    assert_eq!(exports.into_iter().next().unwrap().unwrap().name, "main");
                    sections.push("exports");
                }
                Payload::CodeSectionStart { count: 1, .. } => sections.push("code"),
                Payload::CustomSection(custom) => sections.push(custom.name()),
                Payload::Version { .. } | Payload::CodeSectionEntry(_) | Payload::End(_) => {}
                _ => panic!("unexpected standalone scalar module section for {source:?}"),
            }
        }
        assert_eq!(
            sections,
            [
                "types",
                "functions",
                "exports",
                "code",
                "name",
                crate::RUNTIME_SOURCE_COMPILATION_PROFILE_CUSTOM_SECTION
            ],
            "{source:?}"
        );
    }
}

#[test]
fn standalone_string_scripts_retire_unused_signatures() {
    for source in ["'hello';", "'a'; 'b';"] {
        let parsed = scriptw_front::parse(source, scriptw_front::ParseOptions::script()).unwrap();
        let artifact = crate::emit(&scriptw_ir::lower(&parsed)).unwrap();
        assert!(artifact.runtime().is_none());
        let types = parser()
            .parse_all(&artifact.bytes)
            .find_map(|payload| match payload.unwrap() {
                Payload::TypeSection(types) => Some(types),
                _ => None,
            })
            .unwrap();
        let (mut retired, mut signatures) = (0, 0);
        for group in types {
            let group = group.unwrap();
            if !group.is_explicit_rec_group() {
                for ty in group.into_types() {
                    match ty.composite_type.inner {
                        CompositeInnerType::Struct(s) if s.fields.is_empty() => retired += 1,
                        CompositeInnerType::Func(_) => signatures += 1,
                        _ => {}
                    }
                }
            }
        }
        assert!(
            retired > signatures,
            "{source:?} should retire the bulk of its standalone function signatures: {retired} retired, {signatures} retained"
        );
    }
}

#[test]
fn retire_unused_core_signatures_and_keep_live_type_dependencies() {
    let mut types = TypeSection::new();
    types.ty().function([], []); // 0, referenced only by dead slot 5.
    types.ty().function([ValType::I32], []); // 1, referenced by the rec group.
    types.ty().rec([SubType {
        is_final: true,
        supertype_idx: None,
        composite_type: CompositeType {
            inner: wasm_encoder::CompositeInnerType::Func(FuncType::new([reference(1)], [])),
            shared: false,
            descriptor: None,
            describes: None,
        },
    }]);
    types.ty().function([ValType::F32], []); // 3, unused core helper.
    types.ty().function([ValType::I64], []); // 4, used transitively by import 6.
    types.ty().function([reference(0)], []); // 5, dead.
    types.ty().function([reference(4)], []); // 6, imported core helper.
    types.ty().function([], [ValType::I32]); // 7, block signature only.
    let mut imports = ImportSection::new();
    imports.import("R", "helper", EntityType::Function(6));
    let mut functions = FunctionSection::new();
    functions.function(2);
    let mut body = Function::new([]);
    body.instruction(&Instruction::Block(wasm_encoder::BlockType::FunctionType(
        7,
    )));
    body.instruction(&Instruction::I32Const(1));
    body.instruction(&Instruction::End);
    body.instruction(&Instruction::Drop);
    body.instruction(&Instruction::End);
    let mut code = wasm_encoder::CodeSection::new();
    code.function(&body);
    let mut module = Module::new();
    module
        .section(&types)
        .section(&imports)
        .section(&functions)
        .section(&code);
    let before = module.finish();
    let after = compact(before.clone()).unwrap();
    let groups = |bytes: &[u8]| {
        for p in parser().parse_all(bytes) {
            if let Payload::TypeSection(types) = p.unwrap() {
                let end = types.range().end;
                let starts: Vec<_> = types
                    .into_iter_with_offsets()
                    .map(|g| g.unwrap().0)
                    .chain(std::iter::once(end))
                    .collect();
                return starts
                    .windows(2)
                    .map(|w| bytes[w[0]..w[1]].to_vec())
                    .collect::<Vec<_>>();
            }
        }
        panic!("test module has a type section")
    };
    let mut expected = groups(&before);
    for slot in [0, 3, 5] {
        expected[slot] = vec![0x5f, 0];
    }
    assert_eq!(groups(&after), expected);
    wasmparser::Validator::new_with_features(crate::runtime_artifact::program_validation_features())
        .validate_all(&after).unwrap();
    assert_eq!(compact(after.clone()).unwrap(), after);
}
