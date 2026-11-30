#![cfg(test)]

use super::*;
use wasm_encoder::{
    ArrayType, BlockType, CompositeInnerType, CompositeType, FieldType, FunctionSection,
    StorageType, StructType, SubType, TypeSection,
};

fn member(inner: CompositeInnerType) -> SubType {
    SubType {
        is_final: true,
        supertype_idx: None,
        composite_type: CompositeType {
            inner,
            shared: false,
            descriptor: None,
            describes: None,
        },
    }
}

fn fixture(count: usize) -> Vec<u8> {
    let mut types = TypeSection::new();
    let field = |element_type| FieldType {
        element_type,
        mutable: true,
    };
    let link = ValType::Ref(RefType {
        nullable: true,
        heap_type: HeapType::Concrete(1),
    });
    // The struct is the second member of a group. The following function
    // type's module index is two even though it is only the second group.
    types.ty().rec([
        member(CompositeInnerType::Array(ArrayType(field(
            StorageType::Val(link),
        )))),
        member(CompositeInnerType::Struct(StructType {
            fields: vec![
                field(StorageType::I8),
                field(StorageType::Val(ValType::I32)),
                field(StorageType::Val(link)),
                field(StorageType::Val(ValType::I64)),
            ]
            .into(),
        })),
    ]);
    types.ty().function([ValType::I32, link], []);
    let mut body = Function::new([]);
    for _ in 0..count {
        body.instruction(&Instruction::I32Const(1));
        // End yields one i32. Neither the constant before the block nor the
        // effectful set inside it can be relocated across this boundary.
        body.instruction(&Instruction::Block(BlockType::Result(ValType::I32)));
        body.instruction(&Instruction::I32Const(42));
        body.instruction(&Instruction::LocalTee(0));
        body.instruction(&Instruction::End);
        body.instruction(&Instruction::LocalGet(1));
        body.instruction(&Instruction::I64Const(-1));
        body.instruction(&Instruction::StructNew(1));
        body.instruction(&Instruction::Drop);
    }
    body.instruction(&Instruction::End);
    let mut module = Module::new();
    module.section(&types);
    module.section(FunctionSection::new().function(2));
    module.section(CodeSection::new().function(&body));
    module.finish()
}

#[test]
fn keeps_recursive_group_indices_and_operand_order_across_control_flow() {
    let bytes = fixture(MIN_SITES);
    wasmparser::Validator::new().validate_all(&bytes).unwrap();
    let outlined = outline(&bytes).unwrap().expect("qualified repeated sites");
    wasmparser::Validator::new()
        .validate_all(&outlined)
        .unwrap();
    let plan = Plan::read(&outlined).unwrap();
    assert_eq!(plan.bodies.len(), 2);
    let ops = |i: usize| {
        plan.bodies[i]
            .get_operators_reader()
            .unwrap()
            .into_iter()
            .collect::<Result<Vec<_>, _>>()
            .unwrap()
    };
    assert!(matches!(
        ops(0).as_slice(),
        [
            Operator::I32Const { value: 1 },
            Operator::Block { .. },
            Operator::I32Const { value: 42 },
            Operator::LocalTee { local_index: 0 },
            Operator::End,
            Operator::LocalGet { local_index: 1 },
            Operator::Call { function_index: 1 },
            Operator::Drop,
            ..
        ]
    ));
    assert!(matches!(
        ops(1).as_slice(),
        [
            Operator::LocalGet { local_index: 0 },
            Operator::LocalGet { local_index: 1 },
            Operator::LocalGet { local_index: 2 },
            Operator::I64Const { value: -1 },
            Operator::StructNew {
                struct_type_index: 1
            },
            Operator::End,
        ]
    ));
    assert!(outline(&fixture(MIN_SITES - 1)).unwrap().is_none());
}
