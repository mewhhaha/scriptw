//! Shared by the library and emission tests that use R's type indices in P.
use super::RUNTIME_IMPORT_NAMESPACE;
use std::collections::{BTreeMap, BTreeSet};
use wasmparser::{ExternalKind, GlobalType, Parser, Payload, TagType, TypeRef};

#[derive(Default)]
struct Module<'a> {
    groups: Vec<&'a [u8]>,
    functions: Vec<u32>,
    globals: Vec<GlobalType>,
    tags: Vec<TagType>,
    imports: BTreeMap<&'a str, TypeRef>,
    exports: BTreeMap<&'a str, (ExternalKind, u32)>,
    group_for_type: Vec<usize>,
}

fn read(bytes: &[u8]) -> Module<'_> {
    let mut module = Module::default();
    let mut parser = Parser::new(0);
    parser.set_features(
        wasmparser::WasmFeatures::default() | wasmparser::WasmFeatures::COMPACT_IMPORTS,
    );
    for payload in parser.parse_all(bytes) {
        match payload.unwrap() {
            Payload::TypeSection(types) => {
                let mut groups = types.into_iter();
                let mut start = groups.original_position();
                while let Some(group) = groups.next() {
                    let end = groups.original_position();
                    let size = group.unwrap().types().len();
                    module
                        .group_for_type
                        .extend(std::iter::repeat_n(module.groups.len(), size));
                    module.groups.push(&bytes[start..end]);
                    start = end;
                }
            }
            Payload::ImportSection(imports) => {
                for import in imports.into_imports() {
                    let import = import.unwrap();
                    match import.ty {
                        TypeRef::Func(ty) | TypeRef::FuncExact(ty) => module.functions.push(ty),
                        TypeRef::Global(ty) => module.globals.push(ty),
                        TypeRef::Tag(ty) => module.tags.push(ty),
                        _ => {}
                    }
                    if import.module == RUNTIME_IMPORT_NAMESPACE {
                        assert!(module.imports.insert(import.name, import.ty).is_none());
                    }
                }
            }
            Payload::FunctionSection(types) => module
                .functions
                .extend(types.into_iter().map(Result::unwrap)),
            Payload::GlobalSection(globals) => module
                .globals
                .extend(globals.into_iter().map(|g| g.unwrap().ty)),
            Payload::TagSection(tags) => module.tags.extend(tags.into_iter().map(Result::unwrap)),
            Payload::ExportSection(exports) => {
                for export in exports {
                    let export = export.unwrap();
                    module
                        .exports
                        .insert(export.name, (export.kind, export.index));
                }
            }
            _ => {}
        }
    }
    module
}

pub(crate) fn assert_linked_core_types(program: &[u8], runtime: &[u8]) {
    let p = read(program);
    let r = read(runtime);
    assert_eq!(
        r.groups.iter().filter(|g| g.first() == Some(&0x4e)).count(),
        1,
        "one canonical GC recursion group"
    );
    let mut retired = BTreeSet::new();
    for (ordinal, &runtime_group) in r.groups.iter().enumerate() {
        let program_group = p.groups[ordinal];
        if program_group != runtime_group {
            assert_eq!(
                runtime_group.first(),
                Some(&0x60),
                "only a standalone function type may retire at group {ordinal}"
            );
            assert_eq!(program_group, [0x5f, 0], "retired type at group {ordinal}");
            retired.insert(ordinal);
        }
    }
    assert!(
        !retired.is_empty(),
        "P retires unused standalone core signatures"
    );
    assert!(!p.imports.is_empty());
    for (name, import) in p.imports {
        let (kind, index) = r.exports[name];
        match import {
            TypeRef::Func(ty) | TypeRef::FuncExact(ty) => {
                assert_eq!(kind, ExternalKind::Func, "{name}");
                assert_eq!(ty, r.functions[index as usize], "{name} type index");
                assert!(
                    !retired.contains(&r.group_for_type[ty as usize]),
                    "{name} signature retired"
                );
            }
            TypeRef::Global(ty) => {
                assert_eq!(kind, ExternalKind::Global, "{name}");
                assert_eq!(ty, r.globals[index as usize], "{name} global type");
            }
            TypeRef::Tag(ty) => {
                assert_eq!(kind, ExternalKind::Tag, "{name}");
                assert_eq!(ty, r.tags[index as usize], "{name} tag type");
                assert!(
                    !retired.contains(&r.group_for_type[ty.func_type_idx as usize]),
                    "{name} tag signature retired"
                );
            }
            _ => panic!("unexpected runtime import {name}"),
        }
    }
}
