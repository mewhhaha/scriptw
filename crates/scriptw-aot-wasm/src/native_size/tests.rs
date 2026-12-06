use super::*;
use std::borrow::Cow;
use wasm_encoder::{
    CustomSection, EntityType, ExportKind, ExportSection, ImportSection, TypeSection, ValType,
};

fn module_with_sections(sections: &[(&str, &[u8])]) -> Vec<u8> {
    let mut wasm = Module::new();
    for &(name, data) in sections {
        wasm.section(&CustomSection {
            name: Cow::Borrowed(name),
            data: Cow::Borrowed(data),
        });
    }
    wasm.finish()
}

#[test]
fn projection_retains_deployment_authority_and_discards_body_coordinates() {
    let stable = [
        (
            crate::RUNTIME_SOURCE_COMPILATION_PROFILE_CUSTOM_SECTION,
            &[0][..],
        ),
        (crate::FOREIGN_MODULES_CUSTOM_SECTION, &[1, 2][..]),
        (
            scriptw_intl::INTL_ARTIFACT_IDENTITY_CUSTOM_SECTION,
            &[3, 4][..],
        ),
        (scriptw_intl::INTL_NUMBER_DATA_CUSTOM_SECTION, &[5, 6][..]),
    ];
    let mut sections = stable.to_vec();
    for name in [
        crate::program_literal_operands::SECTION_NAME,
        crate::native_program_contexts::SECTION_NAME,
        crate::branch_hints::SECTION_NAME,
        crate::cold_functions::SECTION_NAME,
        "name",
    ] {
        sections.push((name, &[9]));
    }
    let canonical = module_with_sections(&sections);
    let (input, metadata, preserve_factories) = native_input(&canonical).unwrap();
    assert_eq!(input, module_with_sections(&stable));
    assert!(!preserve_factories);
    assert_eq!(metadata, stable.into_iter().collect());
    assert!(native_input_sections(&canonical, None).is_err());
    assert_eq!(native_input_sections(&input, None).unwrap().0, metadata);
}

#[test]
fn optimizer_input_retains_only_outlined_helper_names() {
    let mut names = NameSection::new();
    let mut functions = NameMap::new();
    functions.append(0, "helper::value_array_1");
    functions.append(1, "js::consumer");
    functions.append(2, "helper::value_array_7");
    functions.append(3, "helper::literal_access_runtime");
    functions.append(4, "helper::literal_access_program");
    functions.append(5, "helper::literal_access_unknown");
    names.functions(&functions);
    let mut canonical = Module::new();
    canonical.section(&names);
    let canonical = canonical.finish();

    let (input, metadata, preserve_factories) = native_input(&canonical).unwrap();
    assert!(preserve_factories && metadata.is_empty());
    let mut names = NameSection::new();
    let mut functions = NameMap::new();
    functions.append(0, "helper::value_array_1");
    functions.append(3, "helper::literal_access_runtime");
    functions.append(4, "helper::literal_access_program");
    names.functions(&functions);
    let mut expected = Module::new();
    expected.section(&names);
    assert_eq!(input, expected.finish());
    assert_eq!(
        native_input_sections(&input, None).unwrap(),
        (metadata, false)
    );
}

#[test]
fn compact_literal_access_relocates_only_the_program_ordinal_at_the_call() {
    use wasmparser::{Operator, TypeRef};

    let parsed = scriptw_front::parse(
        "function pick(flag) { return flag ? 'length' : 'own-literal-\u{2603}'; }
         globalThis.result = pick(globalThis.flag);",
        scriptw_front::ParseOptions::script(),
    )
    .unwrap();
    let artifact = crate::emit_compact_program_with_runtime_inputs(
        &scriptw_ir::lower(&parsed),
        crate::PromiseRejectionPolicy::default(),
        &scriptw_intl::IntlCompilationProfile::default(),
        crate::RuntimeArtifactInputs::new(None),
        crate::ProfileMode::None,
    )
    .unwrap();
    let mut imports = 0;
    let mut bodies = Vec::new();
    let mut names = BTreeMap::new();
    let mut sites = None;
    for payload in (|mut p: wasmparser::Parser| {
        p.set_features(crate::runtime_identity::required_wasm_features());
        p
    })(Parser::new(0))
    .parse_all(&artifact.bytes)
    {
        match payload.unwrap() {
            Payload::ImportSection(section) => {
                for entry in section.into_imports() {
                    if matches!(entry.unwrap().ty, TypeRef::Func(_) | TypeRef::FuncExact(_)) {
                        imports += 1;
                    }
                }
            }
            Payload::CodeSectionEntry(body) => {
                bodies.push(
                    body.get_operators_reader()
                        .unwrap()
                        .into_iter()
                        .collect::<Result<Vec<_>, _>>()
                        .unwrap(),
                );
            }
            Payload::CustomSection(section)
                if section.name() == crate::program_literal_operands::SECTION_NAME =>
            {
                sites = Some(crate::program_literal_operands::read(section.data()).unwrap());
            }
            Payload::CustomSection(section) => {
                if let KnownCustom::Name(subsections) = section.as_known() {
                    for subsection in subsections {
                        if let Name::Function(functions) = subsection.unwrap() {
                            for row in functions {
                                let row = row.unwrap();
                                names.insert(row.name, row.index);
                            }
                        }
                    }
                }
            }
            _ => {}
        }
    }
    let sites = sites.unwrap();
    let (body, operators) = names
        .iter()
        .find_map(|(name, &function)| {
            name.starts_with("js::pick#").then(|| {
                let body = function - imports;
                (body, &bodies[body as usize])
            })
        })
        .expect("the source function is emitted");
    for (name, should_relocate) in [
        ("helper::literal_access_runtime", false),
        ("helper::literal_access_program", true),
    ] {
        let helper = names[name];
        assert!(helper >= imports);
        let call = operators
            .iter()
            .position(
                |op| matches!(op, Operator::Call { function_index } if *function_index == helper),
            )
            .expect("source calls the local helper");
        let Operator::I32Const { value } = operators[call - 1] else {
            panic!("literal read must pass its ordinal");
        };
        assert_eq!(
            sites.iter().any(|site| {
                site.body == body
                    && site.operator == (call - 1) as u32
                    && site.kind == crate::program_literal_operands::Kind::Index
                    && site.expected == value
            }),
            should_relocate
        );
    }
}

fn interface(module_name: &str, param: ValType, unused: bool) -> Vec<u8> {
    let mut module = Module::new();
    let mut signatures = TypeSection::new();
    signatures.ty().function([param], []);
    module.section(&signatures);
    let mut imports = ImportSection::new();
    imports.import(module_name, "public", EntityType::Function(0));
    if unused {
        imports.import(module_name, "unused", EntityType::Function(0));
    }
    module.section(&imports);
    let mut exports = ExportSection::new();
    exports.export("api", ExportKind::Func, 0);
    module.section(&exports);
    module.finish()
}

#[test]
fn abi_allows_unused_import_removal_but_checks_names_and_signatures() {
    let mut validator = Validator::new();
    let canonical = validator
        .validate_all(&interface("original", ValType::I32, true))
        .unwrap();
    validator.reset();
    let compact = validator
        .validate_all(&interface("original", ValType::I32, false))
        .unwrap();
    check_interface(&canonical, &compact).unwrap();
    validator.reset();
    let changed = validator
        .validate_all(&interface("original", ValType::F32, false))
        .unwrap();
    assert!(check_interface(&canonical, &changed)
        .unwrap_err()
        .contains("export interface"));
    validator.reset();
    let changed = validator
        .validate_all(&interface("other", ValType::I32, false))
        .unwrap();
    assert!(check_interface(&canonical, &changed)
        .unwrap_err()
        .contains("import other.public"));
}
