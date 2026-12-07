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
            schema
                .call_helper(
                    crate::runtime_helpers::PackedEqPackArguments::new(value),
                    base,
                    function,
                )
                .store(&packed, function);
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
}
