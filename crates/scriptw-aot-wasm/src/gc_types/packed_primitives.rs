//! Declaration-owned immutable singleton payloads for packed `eqref` primitives
//! (`undefined`, `null`, `false`, `true`). Every instance is immutable and
//! shared across R and P via exported/imported immutable Wasm globals.
use super::*;

#[derive(Debug, PartialEq, Eq)]
pub(super) struct PackedPrimitiveGlobals {
    undefined: u32,
    null: u32,
    false_value: u32,
    true_value: u32,
}

impl PackedPrimitiveGlobals {
    fn declare_one(
        layouts: &GcLayoutRegistry,
        globals: &mut GlobalLedger,
        tag: crate::WasmRuntimeValueTag,
        scalar: i32,
    ) -> u32 {
        let index = globals.len();
        globals.global(
            GlobalType {
                val_type: ValType::Ref(
                    layouts.reference(PackedPrimitive::LAYOUT, GcNullability::NonNullable),
                ),
                mutable: false,
                shared: false,
            },
            &ConstExpr::extended([
                Instruction::I32Const(tag as i32),
                Instruction::I32Const(scalar),
                Instruction::StructNew(
                    layouts.struct_type::<PackedPrimitive>().type_index().raw(),
                ),
            ]),
        );
        index
    }

    pub(super) fn declare(layouts: &GcLayoutRegistry, globals: &mut GlobalLedger) -> Self {
        Self {
            undefined: Self::declare_one(
                layouts,
                globals,
                crate::WasmRuntimeValueTag::Undefined,
                0,
            ),
            null: Self::declare_one(layouts, globals, crate::WasmRuntimeValueTag::Null, 0),
            false_value: Self::declare_one(
                layouts,
                globals,
                crate::WasmRuntimeValueTag::Boolean,
                0,
            ),
            true_value: Self::declare_one(layouts, globals, crate::WasmRuntimeValueTag::Boolean, 1),
        }
    }

    pub(super) fn undefined_index(&self) -> u32 {
        self.undefined
    }

    pub(super) fn null_index(&self) -> u32 {
        self.null
    }

    pub(super) fn false_index(&self) -> u32 {
        self.false_value
    }

    pub(super) fn true_index(&self) -> u32 {
        self.true_value
    }
}
