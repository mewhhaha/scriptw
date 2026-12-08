//! The cell owns its mutable single-word `PackedEqValue` (`eqref`). Immutable snapshots remain StoredValue.
use super::*;

impl GcStructType<BindingCell> {
    pub(crate) fn read_value<N: GcFieldNullability>(
        &self,
        cell: &GcLocal<BindingCell, N>,
        value: &ValueLocals,
        schema: &RuntimeSchema,
        helper_base: Option<crate::runtime_helpers::RuntimeHelperFunctionBase>,
        function: &mut Function,
    ) {
        let packed = schema.reserve_eqref_local(function);
        self.field(BindingCellSchema::VALUE)
            .read(cell, schema, function)
            .store_eq(&packed, function);
        if let Some(base) = helper_base {
            schema
                .call_helper(
                    crate::runtime_helpers::PackedEqUnpackArguments::new(&packed),
                    base,
                    function,
                )
                .store(value, function);
        } else {
            unpack_eqref_into_value(&packed, value, schema, function);
        }
        packed.release(function);
    }

    pub(crate) fn read_value_fast<N: GcFieldNullability>(
        &self,
        cell: &GcLocal<BindingCell, N>,
        value: &ValueLocals,
        schema: &RuntimeSchema,
        helper_base: Option<crate::runtime_helpers::RuntimeHelperFunctionBase>,
        function: &mut Function,
    ) {
        let packed = schema.reserve_eqref_local(function);
        self.field(BindingCellSchema::VALUE)
            .read(cell, schema, function)
            .store_eq(&packed, function);
        if let Some(base) = helper_base {
            function.instruction(&Instruction::Block(BlockType::Empty));
            let done = function.label_depth();
            function.instruction(&Instruction::Block(BlockType::Empty));
            let slow = function.label_depth();
            unpack_eqref_inline_fast_or_branch(&packed, value, slow, schema, function);
            function.branch_to_label(done);
            function.instruction(&Instruction::End);
            function.rarely_reached();
            schema
                .call_helper(
                    crate::runtime_helpers::PackedEqUnpackArguments::new(&packed),
                    base,
                    function,
                )
                .store(value, function);
            function.instruction(&Instruction::End);
        } else {
            unpack_eqref_into_value(&packed, value, schema, function);
        }
        packed.release(function);
    }

    pub(crate) fn write_value<N: GcFieldNullability>(
        &self,
        cell: &GcLocal<BindingCell, N>,
        value: &ValueLocals,
        schema: &RuntimeSchema,
        helper_base: Option<crate::runtime_helpers::RuntimeHelperFunctionBase>,
        function: &mut Function,
    ) {
        let packed = schema.reserve_eqref_local(function);
        if let Some(base) = helper_base {
            pack_value_ref_fast_or_call(value, &packed, schema, base, function);
        } else {
            pack_value_to_eqref(value, &packed, schema, function);
        }
        self.field(BindingCellSchema::VALUE).write(
            cell,
            GcOperand::eq_reference(&packed),
            schema,
            function,
        );
        packed.release(function);
    }

    pub(crate) fn emit_read_binding_cell_packed_eq<N: GcFieldNullability>(
        &self,
        cell: &GcLocal<BindingCell, N>,
        dest: &EqRefLocal,
        schema: &RuntimeSchema,
        function: &mut Function,
    ) {
        self.field(BindingCellSchema::VALUE)
            .read(cell, schema, function)
            .store_eq(dest, function);
    }

    pub(crate) fn emit_write_binding_cell_packed_eq<N: GcFieldNullability>(
        &self,
        cell: &GcLocal<BindingCell, N>,
        value: &EqRefLocal,
        schema: &RuntimeSchema,
        function: &mut Function,
    ) {
        self.field(BindingCellSchema::VALUE).write(
            cell,
            GcOperand::eq_reference(value),
            schema,
            function,
        );
    }
}
