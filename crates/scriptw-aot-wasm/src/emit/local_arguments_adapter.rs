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
    let arguments = match source.source_body_owner() {
        Some(crate::function_layout::SourceBodyOwner::Program) => {
            let arguments =
                unpack_program_arguments(entry.slot_count(), count, &vector, schema, &mut function);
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
            arguments
        }
        Some(crate::function_layout::SourceBodyOwner::Runtime) | None => {
            let callable = schema.parameter_gc::<FunctionObject, NonNullable>(0, &mut function);
            let this_value = schema.parameter_value(1, &mut function);
            let new_target = schema.parameter_value(4, &mut function);
            let arguments =
                unpack_runtime_arguments(entry.slot_count(), count, &vector, schema, &mut function);
            callable.load(schema, &mut function);
            this_value.emit(&mut function);
            new_target.emit(&mut function);
            arguments
        }
    };
    for argument in &arguments {
        argument.emit(&mut function);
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

fn unpack_program_arguments(
    slot_count: usize,
    count: I64Local,
    vector: &GcLocal<ValueArray, Nullable>,
    schema: &RuntimeSchema,
    function: &mut Function,
) -> Vec<ValueLocals> {
    let arguments: Vec<_> = (0..slot_count)
        .map(|_| schema.reserve_value_local(function))
        .collect();
    for argument in &arguments {
        argument.set_undefined(function);
    }
    function.instruction(&Instruction::Block(BlockType::Empty));
    let done = function.label_depth();
    vector.load(schema, function);
    function.instruction(&Instruction::RefIsNull);
    function.instruction(&Instruction::If(BlockType::Empty));
    count.load(function);
    function.instruction(&Instruction::I64Eqz);
    function.branch_if_to_label(done);
    function.instruction(&Instruction::Unreachable);
    function.instruction(&Instruction::End);

    let array = schema.array_type::<ValueArray>();
    array.length(vector, schema, function);
    function.instruction(&Instruction::I64ExtendI32U);
    count.load(function);
    function.instruction(&Instruction::I64Ne);
    function.instruction(&Instruction::If(BlockType::Empty));
    function.instruction(&Instruction::Unreachable);
    function.instruction(&Instruction::End);

    // Every actual before this lane has already been unpacked. When the
    // validated length equals its index, the whole suffix is undefined.
    for (index, argument) in arguments.iter().enumerate() {
        count.load(function);
        if index == 0 {
            function.instruction(&Instruction::I64Eqz);
        } else {
            function.instruction(&Instruction::I64Const(index as i64));
            function.instruction(&Instruction::I64Eq);
        }
        function.branch_if_to_label(done);
        let value = schema.reserve_non_null_gc_local(function).initialize(
            array
                .read(vector, GcIndex::Constant(index as u32), schema, function)
                .reference(),
            function,
        );
        schema
            .struct_type::<StoredValue>()
            .read_into(&value, argument, schema, function);
        value.clear(function);
    }
    function.instruction(&Instruction::End);
    arguments
}

#[cfg(test)]
mod tests {
    use scriptw_front::{parse, ParseOptions};
    use wasmparser::{Operator, Parser, Payload, Validator};

    #[test]
    fn deferred_legacy_adapter_reads_only_present_lanes_and_forwards_the_original_vector() {
        let parsed = parse(
            "function make(next, row) { return next(row); } globalThis.make = make;",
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
        assert!(adapter.body_bytes.bytes() < 400, "{adapter:?}");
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
            ops.windows(6).any(|window| matches!(
                window,
                [
                    Operator::RefIsNull,
                    Operator::If { .. },
                    Operator::LocalGet { local_index: 7 },
                    Operator::I64Eqz,
                    Operator::BrIf { relative_depth: 1 },
                    Operator::Unreachable
                ]
            )),
            "a null vector requires a zero count"
        );
        assert!(
            ops.windows(6).any(|window| matches!(
                window,
                [
                    Operator::ArrayLen,
                    Operator::I64ExtendI32U,
                    Operator::LocalGet { local_index: 7 },
                    Operator::I64Ne,
                    Operator::If { .. },
                    Operator::Unreachable
                ]
            )),
            "compare the full count before truncating it for the wide entry"
        );
        // Recover the length at which each read branches to the common end,
        // along with the actual slot read on its fall-through.
        let mut lanes = Vec::new();
        for (i, op) in ops.iter().enumerate() {
            if matches!(op, Operator::ArrayGet { .. }) {
                let [Operator::BrIf { relative_depth: 0 }, Operator::LocalGet { local_index: 8 }, Operator::I32Const { value: slot }] =
                    &ops[i - 3..i]
                else {
                    panic!("lane read lacks its count guard");
                };
                let limit = match &ops[..i - 3] {
                    [.., Operator::LocalGet { local_index: 7 }, Operator::I64Eqz] => 0,
                    [.., Operator::LocalGet { local_index: 7 }, Operator::I64Const { value }, Operator::I64Eq] => {
                        *value
                    }
                    _ => panic!("guard must compare the original length"),
                };
                lanes.push((limit, *slot));
            }
        }
        for argc in 0..=7 {
            let reads: Vec<_> = lanes
                .iter()
                .take_while(|(limit, _)| *limit != argc)
                .map(|(_, slot)| *slot)
                .collect();
            assert_eq!(reads, (0..argc.min(6) as i32).collect::<Vec<_>>());
        }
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
