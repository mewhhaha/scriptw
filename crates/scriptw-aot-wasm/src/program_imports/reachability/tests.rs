use super::super::*;
use crate::code_sink::{Function, LocalDeclarations};
use crate::emitted_function::{EmittedFunction, ModuleCode};
use std::borrow::Cow;
use wasm_encoder::{BlockType, ExportKind, Instruction};

/// Assemble a tiny producer P. A root calls through a ref.func, its callee
/// tail-calls another body, and a disconnected recursive pair has only a
/// declarative element list. Code and metadata must agree on the new indices.
#[test]
fn dead_recursive_pair_does_not_root_its_import_or_change_reachable_references() {
    let mut types = wasm_encoder::TypeSection::new();
    types.ty().function([], []);
    let mut imports = wasm_encoder::ImportSection::new();
    imports.import(
        crate::RUNTIME_IMPORT_NAMESPACE,
        "unused",
        wasm_encoder::EntityType::Function(0),
    );
    let mut emitted = ModuleCode::new(1);
    let mut declarations = wasm_encoder::FunctionSection::new();
    for ops in [
        vec![Instruction::RefFunc(4), Instruction::CallRef(0)],
        vec![
            Instruction::I32Const(1),
            Instruction::If(BlockType::Empty),
            Instruction::End,
            Instruction::Call(0),
            Instruction::ReturnCall(3),
        ],
        vec![Instruction::ReturnCall(2)],
        vec![Instruction::ReturnCall(5)],
        vec![
            Instruction::I32Const(1),
            Instruction::If(BlockType::Empty),
            Instruction::End,
        ],
    ] {
        declarations.function(0);
        let mut f = Function::new(LocalDeclarations::from_types([]));
        for op in ops {
            if matches!(op, Instruction::If(_)) {
                f.likely(&op);
            } else {
                f.instruction(&op);
            }
        }
        f.instruction(&Instruction::End);
        emitted.push(EmittedFunction::main(f));
    }
    let (_, code, mut table) = emitted.finish();
    let mut exports = wasm_encoder::ExportSection::new();
    exports.export("run", ExportKind::Func, 1);
    let mut elements = wasm_encoder::ElementSection::new();
    elements.declared(wasm_encoder::Elements::Functions(Cow::Borrowed(&[
        1, 2, 3, 4, 5,
    ])));
    let mut names = wasm_encoder::NameMap::new();
    for (index, name) in [
        (1, "root"),
        (2, "dead"),
        (3, "dead-fallback"),
        (4, "live$exact_helper_context$0"),
        (5, "live$exact_helper_context$0$builtin-fallback"),
    ] {
        names.append(index, name);
    }
    let mut name_section = wasm_encoder::NameSection::new();
    name_section.functions(&names);
    let mut module = Module::new();
    module
        .section(&types)
        .section(&imports)
        .section(&declarations)
        .section(&exports)
        .section(&elements)
        .section(&code)
        .section(&name_section);
    let schema = crate::native_program_contexts::Schema {
        program_type: 0,
        payload_type: 0,
        payload_field: 0,
    };
    let contexts = [1, 4].map(|body| crate::native_program_contexts::ModuleContext {
        body,
        context: crate::native_program_contexts::FunctionContext::Program {
            schema,
            local: 0,
            ready: 1,
        },
    });
    module.section(&crate::native_program_contexts::section(&contexts).unwrap());
    let count = crate::gc_types::ProgramLiteralCount::for_test(1);
    let literal = crate::program_literal_operands::FunctionSite::count(0, count);
    module.section(
        &crate::program_literal_operands::section(
            &[1, 4].map(|body| crate::program_literal_operands::ModuleSite::new(body, literal)),
        )
        .unwrap(),
    );
    let output = compact(module.finish(), &mut table).unwrap();
    let mut bodies = Vec::new();
    let mut metadata = BTreeSet::new();
    for payload in parser().parse_all(&output) {
        match payload.unwrap() {
            Payload::CodeSectionEntry(body) => {
                let ops = body
                    .get_operators_reader()
                    .unwrap()
                    .into_iter()
                    .collect::<Result<Vec<_>, _>>()
                    .unwrap();
                bodies.push(ops);
            }
            Payload::ImportSection(reader) => assert_eq!(reader.count(), 0),
            Payload::CustomSection(section)
                if section.name() == crate::branch_hints::SECTION_NAME =>
            {
                // One hint on the final surviving body (old function 5, now 2).
                assert_eq!(&section.data()[..3], &[1, 2, 1]);
                metadata.insert(section.name());
            }
            Payload::CustomSection(section)
                if section.name() == crate::native_program_contexts::SECTION_NAME =>
            {
                let rows = crate::native_program_contexts::read(section.data()).unwrap();
                assert_eq!(rows.iter().map(|r| r.body).collect::<Vec<_>>(), vec![2]);
                metadata.insert(section.name());
            }
            Payload::CustomSection(section)
                if section.name() == crate::program_literal_operands::SECTION_NAME =>
            {
                let rows = crate::program_literal_operands::read(section.data()).unwrap();
                assert_eq!(
                    rows.iter()
                        .map(|r| (r.body, r.operator))
                        .collect::<Vec<_>>(),
                    vec![(2, 0)]
                );
                metadata.insert(section.name());
            }
            Payload::CustomSection(section) if section.name() == "name" => {
                let reader = wasmparser::BinaryReader::new(section.data(), section.data_offset());
                for subsection in wasmparser::NameSectionReader::new(reader) {
                    if let wasmparser::Name::Function(names) = subsection.unwrap() {
                        let names = names
                            .into_iter()
                            .map(|row| {
                                let row = row.unwrap();
                                (row.index, row.name)
                            })
                            .collect::<Vec<_>>();
                        assert_eq!(
                            names,
                            vec![
                                (0, "root"),
                                (1, "live$exact_helper_context$0"),
                                (2, "live$exact_helper_context$0$builtin-fallback")
                            ]
                        );
                        metadata.insert(section.name());
                    }
                }
            }
            _ => {}
        }
    }
    assert_eq!(metadata.len(), 4);
    assert_eq!(bodies.len(), 3);
    assert!(matches!(
        bodies[0][0],
        wasmparser::Operator::RefFunc { function_index: 1 }
    ));
    assert!(matches!(
        bodies[1][0],
        wasmparser::Operator::ReturnCall { function_index: 2 }
    ));
    assert_eq!(
        table
            .records()
            .iter()
            .map(|r| r.wasm_index)
            .collect::<Vec<_>>(),
        vec![0, 1, 2]
    );
}

#[test]
fn helper_liveness_follows_exports_and_callback_references() {
    use crate::emitted_function::FunctionIdentity;
    use crate::runtime_helpers::RuntimeHelperId::{
        CompactArrayLiteral, EmbeddingCheckpoint, ProgramLiteralResolve,
    };

    let mut types = wasm_encoder::TypeSection::new();
    types.ty().function([], []);
    let mut declarations = wasm_encoder::FunctionSection::new();
    let mut emitted = ModuleCode::new(0);
    for helper in [
        CompactArrayLiteral,
        EmbeddingCheckpoint,
        ProgramLiteralResolve,
    ] {
        declarations.function(0);
        let mut f = Function::new(LocalDeclarations::from_types([]));
        if helper == EmbeddingCheckpoint {
            f.instruction(&Instruction::RefFunc(2));
            f.instruction(&Instruction::CallRef(0));
        }
        f.instruction(&Instruction::End);
        emitted.push(EmittedFunction::runtime_helper(helper, f));
    }
    let (_, code, mut table) = emitted.finish();
    let mut exports = wasm_encoder::ExportSection::new();
    exports.export("checkpoint", ExportKind::Func, 1);
    let mut elements = wasm_encoder::ElementSection::new();
    elements.declared(wasm_encoder::Elements::Functions(Cow::Borrowed(&[0, 1, 2])));
    let mut module = Module::new();
    module
        .section(&types)
        .section(&declarations)
        .section(&exports)
        .section(&elements)
        .section(&code);

    let bytes = compact(module.finish(), &mut table).unwrap();
    let export = parser()
        .parse_all(&bytes)
        .find_map(|payload| match payload.unwrap() {
            Payload::ExportSection(exports) => Some(exports.into_iter().next().unwrap().unwrap()),
            _ => None,
        })
        .unwrap();
    assert_eq!((export.name, export.index), ("checkpoint", 0));
    let records = table.records();
    assert_eq!(records.len(), 2);
    for (record, (index, helper)) in records
        .iter()
        .zip([(0, EmbeddingCheckpoint), (1, ProgramLiteralResolve)])
    {
        assert_eq!(record.wasm_index, index);
        assert_eq!(record.identity, FunctionIdentity::RuntimeHelper(helper));
    }
}
