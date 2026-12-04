//! The vector ABI only unpacks arguments and tail-enters one canonical body.
use super::*;

pub(super) fn compile(
    source: &crate::function_entry::PlannedFunctionEntry,
    schema: &RuntimeSchema,
) -> Result<EmittedFunction, EmitError> {
    let entry = source.local_arguments().ok_or_else(|| {
        EmitError::unsupported("local argument adapter requires its owner-bound entry")
    })?;
    let mut function = Function::with_parameters(
        LocalDeclarations::from_types([]),
        schema.signature(source.signature()).parameters().to_vec(),
    );
    let count = schema.parameter_i64(7, &function);
    let vector = schema.parameter_gc::<ValueArray, Nullable>(8, &mut function);
    let caller_realm = schema.parameter_gc::<RealmRecord, NonNullable>(9, &mut function);
    let program = schema.parameter_gc::<ProgramInstance, NonNullable>(10, &mut function);
    if entry.counted_narrow_formals().is_some() {
        for parameter in 0..4 {
            function.instruction(&Instruction::LocalGet(parameter));
        }
        function.instruction(&Instruction::I32Const(
            crate::function_entry::PlannedLocalArgumentsEntry::COUNTED_NARROW_VECTOR,
        ));
        count.load(&mut function);
        vector.load(schema, &mut function);
        for parameter in 4..7 {
            function.instruction(&Instruction::LocalGet(parameter));
        }
        function.instruction(&Instruction::I32Const(ValueKind::Undefined.tag()));
        function.instruction(&Instruction::I64Const(0));
        function.instruction(&Instruction::RefNull(wasm_encoder::HeapType::Abstract {
            shared: false,
            ty: wasm_encoder::AbstractHeapType::Eq,
        }));
    } else {
        match source.source_body_owner() {
            Some(crate::function_layout::SourceBodyOwner::Program) => {
                // Both signatures start with callable, this and new.target. The
                // adapter never modifies them, so forward the parameters in place.
                let prefix = 0..7;
                assert_eq!(
                    schema.signature(source.signature()).parameters()[prefix.clone()],
                    schema.signature(entry.signature()).parameters()[prefix.clone()]
                );
                for parameter in prefix {
                    function.instruction(&Instruction::LocalGet(parameter as u32));
                }
                emit_program_arguments(entry.slot_count(), count, &vector, schema, &mut function);
            }
            Some(crate::function_layout::SourceBodyOwner::Runtime) | None => {
                let callable = schema.parameter_gc::<FunctionObject, NonNullable>(0, &mut function);
                let this_value = schema.parameter_value(1, &mut function);
                let new_target = schema.parameter_value(4, &mut function);
                let arguments = unpack_runtime_arguments(
                    entry.slot_count(),
                    count,
                    &vector,
                    schema,
                    &mut function,
                );
                callable.load(schema, &mut function);
                this_value.emit(&mut function);
                new_target.emit(&mut function);
                for argument in &arguments {
                    argument.emit(&mut function);
                }
            }
        }
    }
    if entry.arity().projection_parameters().is_some() {
        // The validated count is an unsigned GC array length. Preserve the
        // original vector for reads beyond the local lanes or late construction.
        count.load(&mut function);
        function.instruction(&Instruction::I32WrapI64);
        vector.load(schema, &mut function);
    }
    caller_realm.load(schema, &mut function);
    program.load(schema, &mut function);
    entry.emit_return_call_instruction(&mut function);
    function.instruction(&Instruction::End);
    Ok(EmittedFunction::local_arguments_adapter(
        source.clone(),
        function,
    ))
}

fn unpack_runtime_arguments(
    slot_count: usize,
    count: I64Local,
    vector: &GcLocal<ValueArray, Nullable>,
    schema: &RuntimeSchema,
    function: &mut Function,
) -> Vec<ValueLocals> {
    // Validate the existing ABI without allocating an empty replacement vector.
    vector.load(schema, function);
    function.instruction(&Instruction::RefIsNull);
    function.instruction(&Instruction::If(BlockType::Empty));
    count.load(function);
    function.instruction(&Instruction::I64Eqz);
    function.instruction(&Instruction::I32Eqz);
    function.instruction(&Instruction::If(BlockType::Empty));
    function.instruction(&Instruction::Unreachable);
    function.instruction(&Instruction::End);
    function.instruction(&Instruction::Else);
    let values = schema.reserve_gc_local(function).initialize(
        vector.load(schema, function).require_non_null(function),
        function,
    );
    schema
        .array_type::<ValueArray>()
        .length(&values, schema, function);
    function.instruction(&Instruction::I64ExtendI32U);
    count.load(function);
    function.instruction(&Instruction::I64Ne);
    function.instruction(&Instruction::If(BlockType::Empty));
    function.instruction(&Instruction::Unreachable);
    function.instruction(&Instruction::End);
    values.clear(function);
    function.instruction(&Instruction::End);

    let arguments: Vec<_> = (0..slot_count)
        .map(|_| schema.reserve_value_local(function))
        .collect();
    for (index, argument) in arguments.iter().enumerate() {
        argument.set_undefined(function);
        count.load(function);
        function.instruction(&Instruction::I64Const(index as i64));
        function.instruction(&Instruction::I64GtU);
        function.instruction(&Instruction::If(BlockType::Empty));
        let values = schema.reserve_gc_local(function).initialize(
            vector.load(schema, function).require_non_null(function),
            function,
        );
        let slot = schema.reserve_i32_local(function);
        slot.set_constant(index as i32, function);
        let value = schema.reserve_gc_local(function).initialize(
            schema
                .array_type::<ValueArray>()
                .read(&values, slot, schema, function)
                .reference(),
            function,
        );
        schema
            .struct_type::<StoredValue>()
            .read_into(&value, argument, schema, function);
        value.clear(function);
        schema.release_i32_local(slot, function);
        values.clear(function);
        function.instruction(&Instruction::End);
    }
    arguments
}

fn emit_program_arguments(
    slot_count: usize,
    count: I64Local,
    vector: &GcLocal<ValueArray, Nullable>,
    schema: &RuntimeSchema,
    function: &mut Function,
) {
    // Validate the full i64 count before a lane read or the i32 projection.
    let array = schema.array_type::<ValueArray>();
    vector.load(schema, function);
    function.instruction(&Instruction::RefIsNull);
    function.instruction(&Instruction::If(BlockType::Result(ValType::I32)));
    function.instruction(&Instruction::I32Const(0));
    function.instruction(&Instruction::Else);
    array.length(vector, schema, function);
    function.instruction(&Instruction::End);
    function.instruction(&Instruction::I64ExtendI32U);
    count.load(function);
    function.instruction(&Instruction::I64Ne);
    function.instruction(&Instruction::If(BlockType::Empty));
    function.instruction(&Instruction::Unreachable);
    function.instruction(&Instruction::End);

    // Keep completed triples on the operand stack through the tail call.
    // Present and absent lanes share one field projection and one scratch
    // local. The immutable undefined root is initialized with the runtime.
    let record = schema.reference_type::<StoredValue>(GcNullability::NonNullable);
    for index in 0..slot_count {
        count.load(function);
        function.instruction(&Instruction::I64Const(index as i64));
        function.instruction(&Instruction::I64GtU);
        function.instruction(&Instruction::If(BlockType::Result(ValType::Ref(record))));
        array.read(vector, GcIndex::Constant(index as u32), schema, function);
        function.instruction(&Instruction::Else);
        let undefined = schema.stored_undefined(function);
        function.instruction(&Instruction::End);
        let value = schema
            .reserve_non_null_gc_local(function)
            .initialize(undefined, function);
        schema
            .field(StoredValueSchema::TAG)
            .read(&value, schema, function);
        schema
            .field(StoredValueSchema::SCALAR)
            .read(&value, schema, function);
        schema
            .field(StoredValueSchema::REFERENCE)
            .read(&value, schema, function);
        value.clear(function);
    }
}

#[cfg(test)]
mod tests {
    use scriptw_front::{parse, ParseOptions};
    use wasmparser::{Operator, Parser, Payload, Validator};

    #[test]
    fn deferred_legacy_adapter_reads_only_present_lanes_and_forwards_the_original_vector() {
        let parsed = parse(
            "function make(next, row, third) { return next(row); } globalThis.make = make;",
            ParseOptions::script(),
        )
        .unwrap();
        let artifact = crate::emit(&scriptw_ir::lower(&parsed)).unwrap();
        Validator::new_with_features(crate::runtime_artifact::program_validation_features())
            .validate_all(&artifact.bytes)
            .expect("the adapter tail and canonical entry agree");
        let (position, adapter) = artifact
            .function_sizes
            .iter()
            .enumerate()
            .find(|(_, row)| row.name.starts_with("js-arguments-adapter::make#"))
            .expect("the sloppy callback retains a vector entry for deferred reflection");
        assert!(adapter.body_bytes.bytes() <= 280, "{adapter:?}");
        let body = Parser::new(0)
            .parse_all(&artifact.bytes)
            .filter_map(|payload| match payload.unwrap() {
                Payload::CodeSectionEntry(body) => Some(body),
                _ => None,
            })
            .nth(position)
            .unwrap();
        let ops = crate::tests::emitted_operators(&body);
        assert!(
            ops.windows(7).any(|window| matches!(
                window,
                [
                    Operator::RefIsNull,
                    Operator::If { .. },
                    Operator::I32Const { value: 0 },
                    Operator::Else,
                    Operator::LocalGet { local_index: 8 },
                    Operator::ArrayLen,
                    Operator::End
                ]
            )),
            "a null vector has length zero"
        );
        assert!(
            ops.windows(6).any(|window| matches!(
                window,
                [
                    Operator::End,
                    Operator::I64ExtendI32U,
                    Operator::LocalGet { local_index: 7 },
                    Operator::I64Ne,
                    Operator::If { .. },
                    Operator::Unreachable
                ]
            )),
            "compare the full count before truncating it for the wide entry"
        );
        let mut lanes = Vec::new();
        for (i, op) in ops.iter().enumerate() {
            if matches!(op, Operator::ArrayGet { .. }) {
                let [Operator::LocalGet { local_index: 7 }, Operator::I64Const { value: limit }, Operator::I64GtU, Operator::If { .. }, Operator::LocalGet { local_index: 8 }, Operator::I32Const { value: slot }] =
                    &ops[i - 6..i]
                else {
                    panic!("lane read lacks its count guard");
                };
                assert!(
                    matches!(
                        &ops[i + 1..i + 4],
                        [Operator::Else, Operator::GlobalGet { .. }, Operator::End]
                    ),
                    "absent lanes use the immutable undefined record"
                );
                lanes.push((*limit, *slot));
            }
        }
        assert_eq!(lanes, (0..6).map(|i| (i, i as i32)).collect::<Vec<_>>());
        assert!(
            matches!(
                ops.as_slice(),
                [
                    ..,
                    Operator::LocalGet { local_index: 7 },
                    Operator::I32WrapI64,
                    Operator::LocalGet { local_index: 8 },
                    Operator::LocalGet { local_index: 9 },
                    Operator::LocalGet { local_index: 10 },
                    Operator::ReturnCall { .. },
                    Operator::End
                ]
            ),
            "late reflection receives the original count and argv, including a seventh actual"
        );
    }
}
