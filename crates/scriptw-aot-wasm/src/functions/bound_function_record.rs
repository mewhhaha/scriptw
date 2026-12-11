use super::*;
use crate::gc_types::{
    BoundFunction, BoundFunctionSchema, EqRefLocal, GcLocal, GcOperand, I32Local, RuntimeSchema,
    StoredValue, ValueArray, ValueLocals,
};

/// A rooted view of the actual bound exotic. Its identity remains the original
/// BoundFunction reference; no invoker FunctionObject or environment is made.
pub(crate) struct BoundFunctionRecordLocals {
    target: ValueLocals,
    this_value: EqRefLocal,
    arguments: GcLocal<ValueArray>,
    constructable: I32Local,
}

impl BoundFunctionRecordLocals {
    pub(crate) fn target(&self) -> &ValueLocals {
        &self.target
    }
    pub(crate) fn this_value(&self) -> &EqRefLocal {
        &self.this_value
    }
    pub(crate) fn arguments(&self) -> &GcLocal<ValueArray> {
        &self.arguments
    }
    pub(crate) fn clear(self, schema: &RuntimeSchema, function: &mut Function) {
        schema.release_i32_local(self.constructable, function);
        self.arguments.clear(function);
        self.this_value.release(function);
        self.target.clear(function);
    }
}

fn stored_value(
    stored: GcLocal<StoredValue>,
    schema: &RuntimeSchema,
    function: &mut Function,
) -> ValueLocals {
    let value = schema.reserve_value_local(function);
    schema
        .struct_type::<StoredValue>()
        .read_into(&stored, &value, schema, function);
    stored.clear(function);
    value
}

impl FunctionBuilder<'_> {
    pub(crate) fn emit_load_bound_function_record(
        &self,
        bound: &GcLocal<BoundFunction>,
        function: &mut Function,
    ) -> BoundFunctionRecordLocals {
        let schema = self.runtime_schema();
        let record = schema.struct_type::<BoundFunction>();
        let target = schema.reserve_gc_local(function).initialize(
            record
                .field(BoundFunctionSchema::TARGET)
                .read(bound, schema, function)
                .reference(),
            function,
        );
        let target = stored_value(target, schema, function);
        let this_value = schema.reserve_eqref_local(function);
        record
            .field(BoundFunctionSchema::THIS_VALUE)
            .read(bound, schema, function)
            .store_eq(&this_value, function);
        let arguments = schema.reserve_gc_local(function).initialize(
            record
                .field(BoundFunctionSchema::ARGUMENTS)
                .read(bound, schema, function)
                .reference(),
            function,
        );
        let constructable = schema.reserve_i32_local(function);
        record
            .field(BoundFunctionSchema::CONSTRUCTABLE)
            .read(bound, schema, function)
            .store(constructable, function);
        BoundFunctionRecordLocals {
            target,
            this_value,
            arguments,
            constructable,
        }
    }

    /// Concatenate argument lists by copying StoredValue references. Object,
    /// Symbol and primitive reference identity is preserved for every element.
    pub(crate) fn emit_concat_argument_vectors(
        &self,
        lhs: &GcLocal<ValueArray>,
        rhs: &GcLocal<ValueArray>,
        function: &mut Function,
    ) -> GcLocal<ValueArray> {
        let schema = self.runtime_schema();
        let array = schema.array_type::<ValueArray>();
        let lhs_length = schema.reserve_i32_local(function);
        let rhs_length = schema.reserve_i32_local(function);
        let total_length = schema.reserve_i32_local(function);
        // Published argument Lists are immutable. If either side is empty,
        // the other already contains the complete argument sequence. Rest
        // arrays and arguments objects still own fresh, writable storage.
        let destination = schema
            .reserve_gc_local(function)
            .initialize(rhs.load(schema, function), function);
        array.length(lhs, schema, function);
        lhs_length.store(function);
        lhs_length.load(function);
        function.instruction(&Instruction::If(BlockType::Empty));
        array.length(rhs, schema, function);
        rhs_length.store(function);
        rhs_length.load(function);
        function.instruction(&Instruction::If(BlockType::Empty));
        lhs_length.load(function);
        rhs_length.load(function);
        function.instruction(&Instruction::I32Add);
        total_length.store(function);
        total_length.load(function);
        lhs_length.load(function);
        function.instruction(&Instruction::I32LtU);
        function.instruction(&Instruction::If(BlockType::Empty));
        function.instruction(&Instruction::Unreachable);
        function.instruction(&Instruction::End);

        let empty_element = schema
            .reserve_gc_local(function)
            .initialize(schema.stored_undefined(function), function);
        destination.replace(
            array.filled(
                GcOperand::reference(&empty_element, schema),
                total_length,
                function,
            ),
            function,
        );
        empty_element.clear(function);
        array.copy_prefix_from(&destination, lhs, lhs_length, schema, function);
        let zero = schema.reserve_i32_local(function);
        zero.set_constant(0, function);
        array.copy_range_from(
            &destination,
            lhs_length,
            rhs,
            zero,
            rhs_length,
            schema,
            function,
        );
        schema.release_i32_local(zero, function);
        function.instruction(&Instruction::Else);
        destination.replace(lhs.load(schema, function), function);
        function.instruction(&Instruction::End);
        function.instruction(&Instruction::End);
        schema.release_i32_local(total_length, function);
        schema.release_i32_local(rhs_length, function);
        schema.release_i32_local(lhs_length, function);
        destination
    }
}
