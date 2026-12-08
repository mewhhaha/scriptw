use super::*;
use crate::gc_types::{
    ArrayObject, ArrayObjectSchema, EqRefLocal, GcIndex, GcLocal, GcNullability, GcOperand,
    I32Local, StoredValue, ValueArray, ValueLocals,
};

/// A private GC buffer snapshots each evaluated value once. Capacity is never
/// observable as argument count: finish alone publishes an exact-length List.
#[must_use]
pub(crate) struct ArgumentListConstruction {
    values: GcLocal<ValueArray>,
    length: I32Local,
    helper_base: crate::runtime_helpers::RuntimeHelperFunctionBase,
}

impl ArgumentListConstruction {
    pub(crate) fn new(builder: &FunctionBuilder<'_>, function: &mut Function) -> Self {
        let schema = builder.runtime_schema();
        let helper_base = builder
            .runtime_helper_base()
            .expect("argument construction requires runtime helpers");
        let values = schema
            .reserve_gc_local(function)
            .initialize(schema.empty_value_array(function), function);
        let length = schema.reserve_i32_local(function);
        function.instruction(&Instruction::I32Const(0));
        length.store(function);
        Self {
            values,
            length,
            helper_base,
        }
    }

    pub(crate) fn append(
        &self,
        value: &ValueLocals,
        schema: &crate::gc_types::RuntimeSchema,
        function: &mut Function,
    ) {
        let stored = schema.reserve_gc_local(function).initialize(
            schema
                .struct_type::<StoredValue>()
                .from_value(value, function),
            function,
        );
        self.append_snapshot(&stored, schema, function);
        stored.clear(function);
    }

    /// StoredValue is immutable. Captured Lists can share these snapshots
    /// without unpacking or allocating another wrapper around the same value.
    fn append_snapshot(
        &self,
        stored: &GcLocal<StoredValue>,
        schema: &crate::gc_types::RuntimeSchema,
        function: &mut Function,
    ) {
        let result = schema.helper_reference_on_stack(schema.call_helper(
            crate::runtime_helpers::ArgumentListAppendArguments::new(
                &self.values,
                self.length,
                stored,
            ),
            self.helper_base,
            function,
        ));
        self.values.replace(result, function);
        self.length.load(function);
        function.instruction(&Instruction::I32Const(1));
        function.instruction(&Instruction::I32Add);
        self.length.store(function);
    }

    fn append_snapshot_inline(
        &self,
        stored: &GcLocal<StoredValue>,
        schema: &crate::gc_types::RuntimeSchema,
        function: &mut Function,
    ) {
        let array = schema.array_type::<ValueArray>();
        let capacity = schema.reserve_i32_local(function);
        self.length.load(function);
        function.instruction(&Instruction::I32Const(-1));
        function.instruction(&Instruction::I32Eq);
        function.instruction(&Instruction::If(BlockType::Empty));
        function.instruction(&Instruction::Unreachable);
        function.instruction(&Instruction::End);
        array.length(&self.values, schema, function);
        capacity.store(function);
        self.length.load(function);
        capacity.load(function);
        function.instruction(&Instruction::I32Eq);
        function.instruction(&Instruction::If(BlockType::Empty));
        capacity.load(function);
        function.instruction(&Instruction::I32Const(1));
        function.instruction(&Instruction::I32Shl);
        capacity.store(function);
        capacity.load(function);
        function.instruction(&Instruction::I32Const(8));
        function.instruction(&Instruction::I32LtU);
        function.instruction(&Instruction::If(BlockType::Empty));
        function.instruction(&Instruction::I32Const(8));
        capacity.store(function);
        function.instruction(&Instruction::End);
        // If doubling overflowed, grow just enough; length+1 was checked above.
        capacity.load(function);
        self.length.load(function);
        function.instruction(&Instruction::I32LeU);
        function.instruction(&Instruction::If(BlockType::Empty));
        self.length.load(function);
        function.instruction(&Instruction::I32Const(1));
        function.instruction(&Instruction::I32Add);
        capacity.store(function);
        function.instruction(&Instruction::End);
        // Spare slots are private. Reusing this rooted snapshot as their fill
        // avoids a fresh Undefined wrapper for every buffer growth.
        let replacement = schema.reserve_gc_local(function).initialize(
            array.filled(GcOperand::reference(stored, schema), capacity, function),
            function,
        );
        array.copy_prefix_from(&replacement, &self.values, self.length, schema, function);
        self.values
            .replace(replacement.load(schema, function), function);
        replacement.clear(function);
        function.instruction(&Instruction::End);
        array.write(
            &self.values,
            self.length,
            GcOperand::reference(stored, schema),
            schema,
            function,
        );
        schema.release_i32_local(capacity, function);
    }

    pub(super) fn append_list(
        &self,
        list: &GcLocal<ValueArray>,
        builder: &mut FunctionBuilder<'_>,
        function: &mut Function,
    ) {
        let schema = builder.runtime_schema();
        let array = schema.array_type::<ValueArray>();
        let index = schema.reserve_i32_local(function);
        let count = schema.reserve_i32_local(function);
        function.instruction(&Instruction::I32Const(0));
        index.store(function);
        array.length(list, schema, function);
        count.store(function);
        let done = builder.open_frame(ControlFrameKind::Block, function);
        let next = builder.open_frame(ControlFrameKind::Loop, function);
        index.load(function);
        count.load(function);
        function.instruction(&Instruction::I32GeU);
        builder.open_frame(ControlFrameKind::If, function);
        builder.emit_branch_to_target(done, function);
        builder.pop_control(ControlFrameKind::If);
        function.instruction(&Instruction::End);
        let stored = schema.reserve_gc_local(function).initialize(
            array.read(list, index, schema, function).reference(),
            function,
        );
        self.append_snapshot(&stored, schema, function);
        stored.clear(function);
        index.load(function);
        function.instruction(&Instruction::I32Const(1));
        function.instruction(&Instruction::I32Add);
        index.store(function);
        builder.emit_branch_to_target(next, function);
        builder.pop_control(ControlFrameKind::Loop);
        function.instruction(&Instruction::End);
        builder.pop_control(ControlFrameKind::Block);
        function.instruction(&Instruction::End);
        schema.release_i32_local(count, function);
        schema.release_i32_local(index, function);
    }

    pub(crate) fn finish(
        self,
        builder: &mut FunctionBuilder<'_>,
        function: &mut Function,
    ) -> GcLocal<ValueArray> {
        let schema = builder.runtime_schema();
        let array = schema.array_type::<ValueArray>();
        let capacity = schema.reserve_i32_local(function);
        array.length(&self.values, schema, function);
        capacity.store(function);
        self.length.load(function);
        capacity.load(function);
        function.instruction(&Instruction::I32Ne);
        function.instruction(&Instruction::If(BlockType::Empty));
        // Empty construction still owns the shared empty array. Any nonempty
        // buffer has a first snapshot available for allocation's fill operand.
        let zero = schema.reserve_i32_local(function);
        function.instruction(&Instruction::I32Const(0));
        zero.store(function);
        let initial = schema.reserve_gc_local(function).initialize(
            array.read(&self.values, zero, schema, function).reference(),
            function,
        );
        let exact = schema.reserve_gc_local(function).initialize(
            array.filled(
                GcOperand::reference(&initial, schema),
                self.length,
                function,
            ),
            function,
        );
        array.copy_prefix_from(&exact, &self.values, self.length, schema, function);
        self.values.replace(exact.load(schema, function), function);
        exact.clear(function);
        initial.clear(function);
        schema.release_i32_local(zero, function);
        function.instruction(&Instruction::End);
        schema.release_i32_local(capacity, function);
        schema.release_i32_local(self.length, function);
        self.values
    }
}

// The typed parameter and call rows agree on the source order of snapshots.
macro_rules! value_array_factories {
    ($(($len:literal, $id:ident, $args:ident, $params:ident, [$($field:ident),+])),+ $(,)?) => {
        impl FunctionBuilder<'_> {
            pub(crate) const VALUE_ARRAY_FACTORIES: [RuntimeHelperId; 6] = [$(RuntimeHelperId::$id),+];

            pub(crate) fn compile_value_array_factory(&mut self, helper: RuntimeHelperId) -> Function {
                use crate::runtime_helpers::HelperParameters;
                let mut function = self.begin_helper_body(helper);
                let schema = self.runtime_schema();
                match helper {
                    $(RuntimeHelperId::$id => {
                        let params = self.helper_parameters::<crate::runtime_helpers::$params>(&mut function);
                        schema.array_type::<ValueArray>().fixed(
                            [$(GcOperand::reference(&params.$field, schema)),+],
                            &mut function,
                        );
                        params.release(&mut function);
                    }),+
                    _ => unreachable!("expected a fixed argument vector factory"),
                }
                function.instruction(&Instruction::End);
                self.finish_function(function)
            }

            fn emit_value_array_factory<'a>(
                &self, mut stored: impl ExactSizeIterator<Item = &'a GcLocal<StoredValue>>,
                function: &mut Function,
            ) -> GcLocal<ValueArray> {
                let schema = self.runtime_schema();
                let base = self.runtime_helper_base().expect("compact source body has a helper plan");
                let result = match stored.len() {
                    $($len => {
                        $(let $field = stored.next().expect("fixed arity snapshot");)+
                        schema.call_helper(crate::runtime_helpers::$args::new($($field),+), base, function)
                    }),+,
                    _ => unreachable!("expected one to six argument snapshots"),
                };
                schema.reserve_gc_local(function).initialize(
                    schema.helper_reference_on_stack(result), function,
                )
            }
        }
    };
}

value_array_factories!(
    (
        1,
        ValueArray1,
        ValueArray1Arguments,
        ValueArray1Parameters,
        [first]
    ),
    (
        2,
        ValueArray2,
        ValueArray2Arguments,
        ValueArray2Parameters,
        [first, second]
    ),
    (
        3,
        ValueArray3,
        ValueArray3Arguments,
        ValueArray3Parameters,
        [first, second, third]
    ),
    (
        4,
        ValueArray4,
        ValueArray4Arguments,
        ValueArray4Parameters,
        [first, second, third, fourth]
    ),
    (
        5,
        ValueArray5,
        ValueArray5Arguments,
        ValueArray5Parameters,
        [first, second, third, fourth, fifth]
    ),
    (
        6,
        ValueArray6,
        ValueArray6Arguments,
        ValueArray6Parameters,
        [first, second, third, fourth, fifth, sixth]
    ),
);

impl FunctionBuilder<'_> {
    pub(crate) fn compile_argument_list_append_helper(&mut self) -> Result<Function, EmitError> {
        use crate::runtime_helpers::HelperParameters;
        let mut function = self.begin_helper_body(RuntimeHelperId::ArgumentListAppend);
        let parameters = self
            .helper_parameters::<crate::runtime_helpers::ArgumentListAppendParameters>(
                &mut function,
            );
        let schema = self.runtime_schema();
        let construction = ArgumentListConstruction {
            values: schema
                .reserve_gc_local(&mut function)
                .initialize(parameters.values.load(schema, &mut function), &mut function),
            length: parameters.length,
            helper_base: self.runtime_helper_base()?,
        };
        construction.append_snapshot_inline(&parameters.stored, schema, &mut function);
        construction.values.load(schema, &mut function);
        construction.values.clear(&mut function);
        parameters.release(&mut function);
        function.instruction(&Instruction::End);
        Ok(self.finish_function(function))
    }

    pub(crate) fn emit_argument_list_capture(
        &mut self,
        capture: &scriptw_ir::ArgumentListCaptureIr,
        function: &mut Function,
    ) -> Result<GcLocal<ValueArray>, EmitError> {
        self.emit_call_args_vector(capture.arguments(), function)
    }

    pub(super) fn emit_spread_argument_into_list(
        &mut self,
        source_expression: &TypedExpr,
        list: &ArgumentListConstruction,
        function: &mut Function,
    ) -> Result<(), EmitError> {
        use crate::emit::AccessorThrowRouting;
        let schema = self.runtime_schema();
        let source = schema.reserve_value_local(function);
        let method = schema.reserve_value_local(function);
        let iterator = schema.reserve_value_local(function);
        let next_method = schema.reserve_value_local(function);
        let step = schema.reserve_value_local(function);
        let pending = schema.reserve_completion(function);
        let empty = self.emit_pre_evaluated_arg_vector(&[], function);
        self.compile_expr_to_value(source_expression, &source, function)?;
        self.emit_propagate_current_throw_if_needed(function);
        let symbol = schema.reserve_gc_local(function).initialize(
            self.emit_well_known_symbol_reference(scriptw_ir::WellKnownSymbol::Iterator, function)?,
            function,
        );
        let iterator_key =
            crate::operations::PropertyKeyLocals::from_symbol(schema, &symbol, function);
        self.emit_object_read_with_throw_routing(
            &source,
            &source,
            &iterator_key,
            &pending,
            AccessorThrowRouting::LeaveInCompletion,
            function,
        )?;
        iterator_key.clear(function);
        symbol.clear(function);
        self.completion().copy_from(&pending, function);
        self.emit_propagate_current_throw_if_needed(function);
        method.copy_from(pending.value(), function);
        self.emit_is_callable_i32(&method, function)?;
        function.instruction(&Instruction::I32Eqz);
        self.open_frame(ControlFrameKind::If, function);
        self.emit_throw_runtime_error(
            NativeErrorKind::TypeError,
            RuntimeErrorMessage::SPREAD_ARGUMENT_IS_NOT_ITERABLE,
            &pending,
            function,
        )?;
        self.completion().copy_from(&pending, function);
        self.emit_propagate_current_throw(function);
        self.pop_control(ControlFrameKind::If);
        function.instruction(&Instruction::End);
        self.emit_function_or_proxy_call_with_argv(&method, &source, &empty, &pending, function)?;
        self.completion().copy_from(&pending, function);
        self.emit_propagate_current_throw_if_needed(function);
        iterator.copy_from(pending.value(), function);
        self.emit_object_value_i32(&iterator, function);
        function.instruction(&Instruction::I32Eqz);
        self.open_frame(ControlFrameKind::If, function);
        self.emit_throw_runtime_error(
            NativeErrorKind::TypeError,
            RuntimeErrorMessage::SPREAD_ITERATOR_METHOD_MUST_RETURN_OBJECT,
            &pending,
            function,
        )?;
        self.completion().copy_from(&pending, function);
        self.emit_propagate_current_throw(function);
        self.pop_control(ControlFrameKind::If);
        function.instruction(&Instruction::End);
        let next_key = self.emit_function_string_key("next", function)?;
        self.emit_object_read_with_throw_routing(
            &iterator,
            &iterator,
            &next_key,
            &pending,
            AccessorThrowRouting::LeaveInCompletion,
            function,
        )?;
        next_key.clear(function);
        self.completion().copy_from(&pending, function);
        self.emit_propagate_current_throw_if_needed(function);
        next_method.copy_from(pending.value(), function);
        let done = self.open_frame(ControlFrameKind::Block, function);
        let next = self.open_frame(ControlFrameKind::Loop, function);
        self.emit_function_or_proxy_call_with_argv(
            &next_method,
            &iterator,
            &empty,
            &pending,
            function,
        )?;
        self.completion().copy_from(&pending, function);
        self.emit_propagate_current_throw_if_needed(function);
        step.copy_from(pending.value(), function);
        self.emit_object_value_i32(&step, function);
        function.instruction(&Instruction::I32Eqz);
        self.open_frame(ControlFrameKind::If, function);
        self.emit_throw_runtime_error(
            NativeErrorKind::TypeError,
            RuntimeErrorMessage::SPREAD_ITERATOR_NEXT_RESULT_MUST_BE_OBJECT,
            &pending,
            function,
        )?;
        self.completion().copy_from(&pending, function);
        self.emit_propagate_current_throw(function);
        self.pop_control(ControlFrameKind::If);
        function.instruction(&Instruction::End);
        let done_key = self.emit_function_string_key("done", function)?;
        self.emit_object_read_with_throw_routing(
            &step,
            &step,
            &done_key,
            &pending,
            AccessorThrowRouting::LeaveInCompletion,
            function,
        )?;
        done_key.clear(function);
        self.completion().copy_from(&pending, function);
        self.emit_propagate_current_throw_if_needed(function);
        self.compile_truthy_tagged_i32(pending.value(), function)?;
        self.open_frame(ControlFrameKind::If, function);
        self.emit_branch_to_target(done, function);
        self.pop_control(ControlFrameKind::If);
        function.instruction(&Instruction::End);
        let value_key = self.emit_function_string_key("value", function)?;
        self.emit_object_read_with_throw_routing(
            &step,
            &step,
            &value_key,
            &pending,
            AccessorThrowRouting::LeaveInCompletion,
            function,
        )?;
        value_key.clear(function);
        self.completion().copy_from(&pending, function);
        self.emit_propagate_current_throw_if_needed(function);
        list.append(pending.value(), schema, function);
        self.emit_branch_to_target(next, function);
        self.pop_control(ControlFrameKind::Loop);
        function.instruction(&Instruction::End);
        self.pop_control(ControlFrameKind::Block);
        function.instruction(&Instruction::End);
        empty.clear(function);
        pending.clear(function);
        step.clear(function);
        next_method.clear(function);
        iterator.clear(function);
        method.clear(function);
        source.clear(function);
        Ok(())
    }

    /// The callback can only consume the completed internal argument List.
    /// Length coercion and every indexed Get finish before callable dispatch.
    pub(crate) fn emit_with_array_like_argument_vector(
        &mut self,
        input: &ValueLocals,
        not_object: RuntimeErrorMessage,
        result: &crate::gc_types::CompletionLocals,
        function: &mut Function,
        consume: impl FnOnce(
            &mut Self,
            &GcLocal<ValueArray>,
            &crate::gc_types::CompletionLocals,
            &mut Function,
        ) -> Result<(), EmitError>,
    ) -> Result<(), EmitError> {
        use crate::emit::AccessorThrowRouting;
        use crate::runtime_helpers::{NumberToStringArguments, ValueToNumberArguments};
        let schema = self.runtime_schema();
        let pending = schema.reserve_completion(function);
        let length_value = schema.reserve_value_local(function);
        let element = schema.reserve_value_local(function);
        let count = schema.reserve_i32_local(function);
        let index = schema.reserve_i32_local(function);
        let bits = schema.reserve_i64_local(function);
        let array_index = schema.reserve_i64_local(function);
        let found = schema.reserve_i32_local(function);
        let exit = self.open_frame(ControlFrameKind::Block, function);
        result.initialize(function);
        crate::gc_types::emit_tag_in(input.tag(), crate::gc_types::OBJECT_TAGS, function);
        function.instruction(&Instruction::I32Eqz);
        self.open_frame(ControlFrameKind::If, function);
        self.emit_throw_runtime_error(NativeErrorKind::TypeError, not_object, result, function)?;
        self.emit_branch_to_target(exit, function);
        self.pop_control(ControlFrameKind::If);
        function.instruction(&Instruction::End);
        let base = self.runtime_helper_base.ok_or_else(|| {
            EmitError::unsupported("compiler invariant: conversion helper catalog is absent")
        })?;
        // Concrete Arrays have an own nonconfigurable uint32 data length.
        // Capture it once, just as LengthOfArrayLike does; all later Gets still
        // see mutations performed by earlier indexed accessors.
        input.reference().load(function);
        function.instruction(&Instruction::RefTestNonNull(
            schema
                .reference_type::<ArrayObject>(GcNullability::NonNullable)
                .heap_type,
        ));
        self.open_frame(ControlFrameKind::If, function);
        let array = schema.reserve_gc_local(function).initialize(
            input.cast_reference::<ArrayObject>(schema, function),
            function,
        );
        schema
            .struct_type::<ArrayObject>()
            .field(ArrayObjectSchema::LENGTH)
            .read(&array, schema, function)
            .store_i64(bits, function);
        bits.load(function);
        function.instruction(&Instruction::I32WrapI64);
        count.store(function);
        array.clear(function);
        function.instruction(&Instruction::Else);
        let length_key = self.emit_function_string_key("length", function)?;
        self.emit_object_read_with_throw_routing(
            input,
            input,
            &length_key,
            &pending,
            AccessorThrowRouting::LeaveInCompletion,
            function,
        )?;
        length_key.clear(function);
        self.emit_bind_metadata_abrupt_exit(&pending, result, exit, function);
        length_value.copy_from(pending.value(), function);
        schema.call_value_helper_catching(
            ValueToNumberArguments::new(
                &length_value,
                self.current_environment(),
                self.current_program(),
            ),
            &pending,
            base,
            function,
        );
        self.emit_bind_metadata_abrupt_exit(&pending, result, exit, function);
        function.instruction(&Instruction::I32Const(0));
        count.store(function);
        pending.value().scalar().load(function);
        function.instruction(&Instruction::F64ReinterpretI64);
        function.instruction(&Instruction::F64Const(Ieee64::from(0.0)));
        function.instruction(&Instruction::F64Gt);
        self.open_frame(ControlFrameKind::If, function);
        // For a positive length the saturating i64 truncation converted back
        // is f64.trunc wherever the clamp below can tell them apart: both
        // exceed 2^53 - 1 from 2^63 on. It needs no rounding operator.
        pending.value().scalar().load(function);
        function.instruction(&Instruction::F64ReinterpretI64);
        function.instruction(&Instruction::I64TruncSatF64S);
        function.instruction(&Instruction::F64ConvertI64S);
        function.instruction(&Instruction::F64Const(Ieee64::from(
            9_007_199_254_740_991.0,
        )));
        function.instruction(&Instruction::F64Min);
        function.instruction(&Instruction::I64ReinterpretF64);
        bits.store(function);
        // A List larger than Wasm's actual array count cannot be allocated.
        // This is a runtime resource failure; it must not wrap or truncate into
        // a shorter list whose later indexed Gets would be silently omitted.
        bits.load(function);
        function.instruction(&Instruction::F64ReinterpretI64);
        function.instruction(&Instruction::F64Const(Ieee64::from(u32::MAX as f64)));
        function.instruction(&Instruction::F64Gt);
        self.open_frame(ControlFrameKind::If, function);
        function.instruction(&Instruction::Unreachable);
        self.pop_control(ControlFrameKind::If);
        function.instruction(&Instruction::End);
        bits.load(function);
        function.instruction(&Instruction::F64ReinterpretI64);
        function.instruction(&Instruction::I32TruncF64U);
        count.store(function);
        self.pop_control(ControlFrameKind::If);
        function.instruction(&Instruction::End);
        self.pop_control(ControlFrameKind::If);
        function.instruction(&Instruction::End);
        element.set_undefined(function);
        let empty = schema.reserve_gc_local(function).initialize(
            schema
                .struct_type::<StoredValue>()
                .from_value(&element, function),
            function,
        );
        let list = schema.reserve_gc_local(function).initialize(
            schema.array_type::<ValueArray>().filled(
                GcOperand::reference(&empty, schema),
                count,
                function,
            ),
            function,
        );
        empty.clear(function);
        function.instruction(&Instruction::I32Const(0));
        index.store(function);
        let done = self.open_frame(ControlFrameKind::Block, function);
        let next = self.open_frame(ControlFrameKind::Loop, function);
        index.load(function);
        count.load(function);
        function.instruction(&Instruction::I32GeU);
        self.open_frame(ControlFrameKind::If, function);
        self.emit_branch_to_target(done, function);
        self.pop_control(ControlFrameKind::If);
        function.instruction(&Instruction::End);
        // A packed Number can be copied as a whole Value without manufacturing
        // a descriptor or a temporary StoredValue. Snapshot boxing happens once
        // below, after this index's complete Get (including any fallback).
        found.set_constant(0, function);
        input.reference().load(function);
        function.instruction(&Instruction::RefTestNonNull(
            schema
                .reference_type::<ArrayObject>(GcNullability::NonNullable)
                .heap_type,
        ));
        self.open_frame(ControlFrameKind::If, function);
        let array = schema.reserve_gc_local(function).initialize(
            input.cast_reference::<ArrayObject>(schema, function),
            function,
        );
        index.load(function);
        function.instruction(&Instruction::I64ExtendI32U);
        array_index.store(function);
        self.emit_array_own_indexed_value(&array, array_index, &element, found, function);
        array.clear(function);
        self.pop_control(ControlFrameKind::If);
        function.instruction(&Instruction::End);
        found.load(function);
        function.instruction(&Instruction::I32Eqz);
        self.open_frame(ControlFrameKind::If, function);
        index.load(function);
        function.instruction(&Instruction::F64ConvertI32U);
        function.instruction(&Instruction::I64ReinterpretF64);
        bits.store(function);
        let text = schema
            .call_helper(NumberToStringArguments::new(bits), base, function)
            .bind(schema, schema.reserve_gc_local(function), function);
        let key = crate::operations::PropertyKeyLocals::from_string(schema, &text, function);
        text.clear(function);
        self.emit_object_read_with_throw_routing(
            input,
            input,
            &key,
            &pending,
            AccessorThrowRouting::LeaveInCompletion,
            function,
        )?;
        key.clear(function);
        self.emit_bind_metadata_abrupt_exit(&pending, result, exit, function);
        element.copy_from(pending.value(), function);
        self.pop_control(ControlFrameKind::If);
        function.instruction(&Instruction::End);
        let stored = schema.reserve_gc_local(function).initialize(
            schema
                .struct_type::<StoredValue>()
                .from_value(&element, function),
            function,
        );
        schema.array_type::<ValueArray>().write(
            &list,
            index,
            GcOperand::reference(&stored, schema),
            schema,
            function,
        );
        stored.clear(function);
        index.load(function);
        function.instruction(&Instruction::I32Const(1));
        function.instruction(&Instruction::I32Add);
        index.store(function);
        self.emit_branch_to_target(next, function);
        self.pop_control(ControlFrameKind::Loop);
        function.instruction(&Instruction::End);
        self.pop_control(ControlFrameKind::Block);
        function.instruction(&Instruction::End);
        consume(self, &list, result, function)?;
        list.clear(function);
        self.pop_control(ControlFrameKind::Block);
        function.instruction(&Instruction::End);
        schema.release_i64_local(bits, function);
        schema.release_i64_local(array_index, function);
        schema.release_i32_local(found, function);
        schema.release_i32_local(index, function);
        schema.release_i32_local(count, function);
        element.clear(function);
        length_value.clear(function);
        pending.clear(function);
        Ok(())
    }

    pub(crate) fn emit_builtin_arg_is_present_i32(&self, index: usize, function: &mut Function) {
        let index = i64::try_from(index).expect("builtin argument index fits its ABI");
        let entry = self
            .body_entry_locals()
            .expect("builtin owns its declared callable entry");
        entry.argument_count().load(function);
        function.instruction(&Instruction::I64Const(index));
        function.instruction(&Instruction::I64GtU);
    }

    pub(crate) fn emit_builtin_arg_to_value(
        &self,
        index: usize,
        destination: &ValueLocals,
        function: &mut Function,
    ) {
        let entry = self
            .body_entry_locals()
            .expect("callable owns its declared entry");
        if self.compares_string_lengths_inline && !self.is_builtin_guard_miss() {
            let packed = self.runtime_schema().reserve_eqref_local(function);
            let copied = entry.copy_local_argument_into_packed_eq(index, &packed, function);
            if copied {
                self.emit_unpack_eqref_fast_into_value(&packed, destination, function);
                packed.release(function);
                return;
            }
            packed.release(function);
        } else if entry.copy_local_argument(
            index,
            destination,
            self.runtime_schema(),
            self.runtime_helper_base,
            function,
        ) {
            return;
        }
        let schema = self.runtime_schema();
        let index = u32::try_from(index).expect("builtin argument index fits a GC array");
        let index_local = schema.reserve_i32_local(function);
        function.instruction(&Instruction::I32Const(index as i32));
        index_local.store(function);
        let entry = self
            .body_entry_locals()
            .expect("builtin owns its declared callable entry");
        self.emit_argument_vector_entry_to_value(
            entry.arguments(),
            index_local,
            destination,
            function,
        );
        schema.release_i32_local(index_local, function);
    }

    /// Reads formal/builtin argument `index` directly into a packed `EqRefLocal`
    /// without unpacking/repacking local-argument lanes.
    pub(crate) fn emit_builtin_arg_to_packed_eq(
        &self,
        index: usize,
        destination: &EqRefLocal,
        function: &mut Function,
    ) {
        let entry = self
            .body_entry_locals()
            .expect("callable owns its declared entry");
        if entry.copy_local_argument_into_packed_eq(index, destination, function) {
            return;
        }
        let schema = self.runtime_schema();
        let index = u32::try_from(index).expect("builtin argument index fits a GC array");
        let index_local = schema.reserve_i32_local(function);
        function.instruction(&Instruction::I32Const(index as i32));
        index_local.store(function);
        let entry = self
            .body_entry_locals()
            .expect("builtin owns its declared callable entry");
        self.emit_argument_vector_entry_to_packed_eq(
            entry.arguments(),
            index_local,
            destination,
            function,
        );
        schema.release_i32_local(index_local, function);
    }

    /// Reads an argument vector slot into a packed `EqRefLocal`, defaulting
    /// out-of-range indices to canonical packed `undefined`.
    pub(crate) fn emit_argument_vector_entry_to_packed_eq(
        &self,
        arguments: &GcLocal<ValueArray>,
        index: I32Local,
        destination: &EqRefLocal,
        function: &mut Function,
    ) {
        let schema = self.runtime_schema();
        let array = schema.array_type::<ValueArray>();
        index.load(function);
        array.length(arguments, schema, function);
        function.instruction(&Instruction::I32LtU);
        function.instruction(&Instruction::If(BlockType::Empty));
        let stored = schema.reserve_gc_local(function).initialize(
            array.read(arguments, index, schema, function).reference(),
            function,
        );
        self.emit_pack_stored_value_to_eqref(&stored, destination, function);
        stored.clear(function);
        function.instruction(&Instruction::Else);
        destination.set_undefined(schema, function);
        function.instruction(&Instruction::End);
    }

    /// An omitted argument is canonical Undefined. In-range entries copy all
    /// three parts together, including the original strong reference.
    pub(crate) fn emit_argument_vector_entry_to_value(
        &self,
        arguments: &GcLocal<ValueArray>,
        index: I32Local,
        destination: &ValueLocals,
        function: &mut Function,
    ) {
        let schema = self.runtime_schema();
        let array = schema.array_type::<ValueArray>();
        index.load(function);
        array.length(arguments, schema, function);
        function.instruction(&Instruction::I32LtU);
        function.instruction(&Instruction::If(BlockType::Empty));
        let stored = schema.reserve_gc_local(function).initialize(
            array.read(arguments, index, schema, function).reference(),
            function,
        );
        schema
            .struct_type::<StoredValue>()
            .read_into(&stored, destination, schema, function);
        stored.clear(function);
        function.instruction(&Instruction::Else);
        destination.set_undefined(function);
        function.instruction(&Instruction::End);
    }

    /// Read a proved own index from the invocation's original inputs. A
    /// direct call keeps all actuals in local lanes. Only an argv adapter
    /// can supply an index beyond those lanes.
    pub(crate) fn emit_projected_argument_at_index(
        &self,
        index: I32Local,
        destination: &ValueLocals,
        function: &mut Function,
    ) {
        let schema = self.runtime_schema();
        let entry = self
            .body_entry_locals()
            .expect("projected arguments belong to a callable");
        let Some(arguments) = entry.counted_local_arguments() else {
            self.emit_argument_vector_entry_to_value(
                entry.arguments(),
                index,
                destination,
                function,
            );
            return;
        };

        function.instruction(&Instruction::Block(BlockType::Empty));
        let done = function.label_depth();
        function.instruction(&Instruction::Block(BlockType::Empty));
        let overflow = function.label_depth();
        let cases: Vec<_> = arguments
            .lanes()
            .iter()
            .map(|_| {
                function.instruction(&Instruction::Block(BlockType::Empty));
                function.label_depth()
            })
            .collect();
        index.load(function);
        function.branch_table_to_labels(cases.into_iter().rev(), overflow);
        for lane in arguments.lanes() {
            function.instruction(&Instruction::End);
            self.emit_unpack_eqref_into_value(lane, destination, function);
            function.branch_to_label(done);
        }
        function.instruction(&Instruction::End);
        let vector = schema.reserve_gc_local(function).initialize(
            arguments
                .vector()
                .load(schema, function)
                .require_non_null(function),
            function,
        );
        self.emit_argument_vector_entry_to_value(&vector, index, destination, function);
        vector.clear(function);
        function.instruction(&Instruction::End);
    }

    /// Supply the canonical ArgumentsObject constructor with the original
    /// argv if present. Reconstruct it from the lanes only on a local miss
    /// that actually needs the object.
    pub(crate) fn emit_arguments_object_input_vector(
        &self,
        function: &mut Function,
    ) -> GcLocal<ValueArray> {
        let schema = self.runtime_schema();
        let entry = self
            .body_entry_locals()
            .expect("ArgumentsObject construction belongs to a callable");
        let vector = match entry.counted_local_arguments() {
            None => entry.arguments().load(schema, function),
            Some(arguments) => arguments
                .vector()
                .non_null_or_else(schema, function, |function| {
                    let count = arguments.count();
                    function.instruction(&Instruction::Block(BlockType::Result(ValType::Ref(
                        schema.reference_type::<ValueArray>(GcNullability::NonNullable),
                    ))));
                    let done = function.label_depth();
                    schema.empty_value_array(function);
                    count.load(function);
                    function.instruction(&Instruction::I32Eqz);
                    function.branch_if_to_label(done);
                    function.instruction(&Instruction::Drop);

                    let array = schema.array_type::<ValueArray>();
                    let first = schema.reserve_gc_local(function).initialize(
                        self.emit_unpack_eqref_to_stored_value(&arguments.lanes()[0], function),
                        function,
                    );
                    let list = schema.reserve_gc_local(function).initialize(
                        array.filled(GcOperand::reference(&first, schema), count, function),
                        function,
                    );
                    first.clear(function);
                    for (index, lane) in arguments.lanes().iter().enumerate().skip(1) {
                        count.load(function);
                        function.instruction(&Instruction::I32Const(index as i32));
                        function.instruction(&Instruction::I32GtU);
                        function.instruction(&Instruction::If(BlockType::Empty));
                        let value = schema.reserve_gc_local(function).initialize(
                            self.emit_unpack_eqref_to_stored_value(lane, function),
                            function,
                        );
                        array.write(
                            &list,
                            GcIndex::Constant(index as u32),
                            GcOperand::reference(&value, schema),
                            schema,
                            function,
                        );
                        value.clear(function);
                        function.instruction(&Instruction::End);
                    }
                    let result = list.load(schema, function);
                    list.clear(function);
                    function.instruction(&Instruction::End);
                    result
                }),
        };
        schema
            .reserve_gc_local(function)
            .initialize(vector, function)
    }

    /// Internal argument-list slicing allocates a ValueArray, independently of
    /// the Array exotic that implements an observable source rest parameter.
    pub(crate) fn emit_builtin_argument_vector_tail(
        &self,
        start: u32,
        function: &mut Function,
    ) -> GcLocal<ValueArray> {
        let schema = self.runtime_schema();
        let entry = self
            .body_entry_locals()
            .expect("builtin owns its declared callable entry");
        let source = entry.arguments();
        let array = schema.array_type::<ValueArray>();
        let length = schema.reserve_i32_local(function);
        let count = schema.reserve_i32_local(function);
        let destination_index = schema.reserve_i32_local(function);
        let source_index = schema.reserve_i32_local(function);
        array.length(source, schema, function);
        length.store(function);
        length.load(function);
        function.instruction(&Instruction::I32Const(start as i32));
        function.instruction(&Instruction::I32GtU);
        function.instruction(&Instruction::If(BlockType::Result(ValType::I32)));
        length.load(function);
        function.instruction(&Instruction::I32Const(start as i32));
        function.instruction(&Instruction::I32Sub);
        function.instruction(&Instruction::Else);
        function.instruction(&Instruction::I32Const(0));
        function.instruction(&Instruction::End);
        count.store(function);
        let initial = schema
            .reserve_gc_local(function)
            .initialize(schema.stored_undefined(function), function);
        let destination = schema.reserve_gc_local(function).initialize(
            array.filled(GcOperand::reference(&initial, schema), count, function),
            function,
        );
        initial.clear(function);
        function.instruction(&Instruction::I32Const(0));
        destination_index.store(function);
        function.instruction(&Instruction::Block(BlockType::Empty));
        function.instruction(&Instruction::Loop(BlockType::Empty));
        destination_index.load(function);
        count.load(function);
        function.instruction(&Instruction::I32GeU);
        function.instruction(&Instruction::BrIf(1));
        destination_index.load(function);
        function.instruction(&Instruction::I32Const(start as i32));
        function.instruction(&Instruction::I32Add);
        source_index.store(function);
        let element = schema.reserve_gc_local(function).initialize(
            array
                .read(source, source_index, schema, function)
                .reference(),
            function,
        );
        array.write(
            &destination,
            destination_index,
            GcOperand::reference(&element, schema),
            schema,
            function,
        );
        element.clear(function);
        destination_index.load(function);
        function.instruction(&Instruction::I32Const(1));
        function.instruction(&Instruction::I32Add);
        destination_index.store(function);
        function.instruction(&Instruction::Br(0));
        function.instruction(&Instruction::End);
        function.instruction(&Instruction::End);
        schema.release_i32_local(source_index, function);
        schema.release_i32_local(destination_index, function);
        schema.release_i32_local(count, function);
        schema.release_i32_local(length, function);
        destination
    }

    /// Internal lists are never exposed as JS objects. A nonempty suffix
    /// gets its own array and retains the original StoredValue references.
    pub(super) fn emit_argument_vector_suffix(
        &self,
        source: &GcLocal<ValueArray>,
        start: I32Local,
        function: &mut Function,
    ) -> GcLocal<ValueArray> {
        let schema = self.runtime_schema();
        let array = schema.array_type::<ValueArray>();
        let length = schema.reserve_i32_local(function);
        let count = schema.reserve_i32_local(function);
        let zero = schema.reserve_i32_local(function);
        let result = schema
            .reserve_gc_local(function)
            .initialize(schema.empty_value_array(function), function);
        array.length(source, schema, function);
        length.store(function);
        length.load(function);
        start.load(function);
        function.instruction(&Instruction::I32GtU);
        function.instruction(&Instruction::If(BlockType::Empty));
        length.load(function);
        start.load(function);
        function.instruction(&Instruction::I32Sub);
        count.store(function);
        let initial = schema
            .reserve_gc_local(function)
            .initialize(schema.stored_undefined(function), function);
        result.replace(
            array.filled(GcOperand::reference(&initial, schema), count, function),
            function,
        );
        initial.clear(function);
        zero.set_constant(0, function);
        array.copy_range_from(&result, zero, source, start, count, schema, function);
        function.instruction(&Instruction::End);
        schema.release_i32_local(zero, function);
        schema.release_i32_local(count, function);
        schema.release_i32_local(length, function);
        result
    }

    pub(crate) fn emit_pre_evaluated_eq_arg_vector(
        &self,
        arguments: &[&EqRefLocal],
        function: &mut Function,
    ) -> GcLocal<ValueArray> {
        let schema = self.runtime_schema();
        if arguments.is_empty() {
            return schema
                .reserve_gc_local(function)
                .initialize(schema.empty_value_array(function), function);
        }

        let stored: Vec<GcLocal<StoredValue>> = arguments
            .iter()
            .map(|value| {
                schema.reserve_gc_local(function).initialize(
                    self.emit_unpack_eqref_to_stored_value(value, function),
                    function,
                )
            })
            .collect();
        let vector = self.emit_argument_vector_from_snapshots(&stored, function);
        for value in stored.into_iter().rev() {
            value.clear(function);
        }
        vector
    }

    pub(crate) fn emit_pre_evaluated_arg_vector(
        &self,
        arguments: &[&ValueLocals],
        function: &mut Function,
    ) -> GcLocal<ValueArray> {
        let schema = self.runtime_schema();
        if arguments.is_empty() {
            return schema
                .reserve_gc_local(function)
                .initialize(schema.empty_value_array(function), function);
        }

        let stored: Vec<GcLocal<StoredValue>> = arguments
            .iter()
            .map(|value| {
                schema.reserve_gc_local(function).initialize(
                    schema
                        .struct_type::<StoredValue>()
                        .from_value(value, function),
                    function,
                )
            })
            .collect();
        let vector = self.emit_argument_vector_from_snapshots(&stored, function);
        for value in stored.into_iter().rev() {
            value.clear(function);
        }
        vector
    }

    /// Publishes rooted immutable snapshots after argument evaluation finishes.
    pub(crate) fn emit_argument_vector_from_snapshots<'a, I>(
        &self,
        stored: I,
        function: &mut Function,
    ) -> GcLocal<ValueArray>
    where
        I: IntoIterator<Item = &'a GcLocal<StoredValue>>,
        I::IntoIter: ExactSizeIterator,
    {
        let schema = self.runtime_schema();
        let stored = stored.into_iter();
        if self.functions.property_access.is_compact()
            && self
                .planned_entry()
                .and_then(|entry| entry.source_body_owner())
                == Some(crate::function_layout::SourceBodyOwner::Program)
            && (1..=6).contains(&stored.len())
        {
            return self.emit_value_array_factory(stored, function);
        }
        schema.reserve_gc_local(function).initialize(
            schema.array_type::<ValueArray>().fixed(
                stored.map(|value| GcOperand::reference(value, schema)),
                function,
            ),
            function,
        )
    }
}
