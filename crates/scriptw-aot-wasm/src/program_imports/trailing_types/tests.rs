#![cfg(test)]

use super::*;
use wasm_encoder::{
    CompositeType, FuncType, Function, FunctionSection, Instruction, SubType, TypeSection, ValType,
};

#[test]
fn only_dead_suffix_signatures_change_and_block_only_uses_remain_live() {
    let mut types = TypeSection::new();
    types.ty().function([ValType::I32], []);
    types.ty().rec([SubType {
        is_final: true,
        supertype_idx: None,
        composite_type: CompositeType {
            inner: wasm_encoder::CompositeInnerType::Func(FuncType::new([], [])),
            shared: false,
            descriptor: None,
            describes: None,
        },
    }]);
    types.ty().function([ValType::F32], []); // Unused standalone R signature.
    types.ty().function([ValType::I64], []); // Retired.
    types.ty().function([], [ValType::I32]); // Block type only.
    let mut functions = FunctionSection::new();
    functions.function(1);
    let mut body = Function::new([]);
    body.instruction(&Instruction::Block(wasm_encoder::BlockType::FunctionType(
        4,
    )));
    body.instruction(&Instruction::I32Const(1));
    body.instruction(&Instruction::End);
    body.instruction(&Instruction::Drop);
    body.instruction(&Instruction::End);
    let mut code = wasm_encoder::CodeSection::new();
    code.function(&body);
    let mut module = Module::new();
    module.section(&types).section(&functions).section(&code);
    let before = module.finish();
    let after = compact_after(before.clone(), 3).unwrap();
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
    expected[3] = vec![0x5f, 0];
    assert_eq!(groups(&after), expected);
    wasmparser::Validator::new_with_features(crate::runtime_artifact::program_validation_features())
        .validate_all(&after).unwrap();
}
