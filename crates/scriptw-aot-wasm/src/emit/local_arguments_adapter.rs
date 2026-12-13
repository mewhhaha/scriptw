//! The vector ABI only unpacks arguments and tail-enters one canonical body.
use super::*;

pub(super) fn compile(
    source: &crate::function_entry::PlannedFunctionEntry,
    schema: &RuntimeSchema,
    pack_helper_base: Option<crate::runtime_helpers::RuntimeHelperFunctionBase>,
) -> Result<EmittedFunction, EmitError> {
    let entry = source.local_arguments().ok_or_else(|| {
        EmitError::unsupported("local argument adapter requires its owner-bound entry")
    })?;
    let mut function = Function::with_parameters(
        LocalDeclarations::from_types([]),
        schema.signature(source.signature()).parameters().to_vec(),
    );
    let count = schema.parameter_i64(3, &function);
    let vector = schema.parameter_gc::<ValueArray, Nullable>(4, &mut function);
    let caller_realm = schema.parameter_gc::<RealmRecord, NonNullable>(5, &mut function);
    let program = schema.parameter_gc::<ProgramInstance, NonNullable>(6, &mut function);

    // Validate the full i64 count against the vector length before any lane
    // read, i32 projection, or counted-narrow vector handoff.
    emit_validate_argument_count(count, &vector, schema, &mut function);

    if entry.counted_narrow_formals().is_some() {
        function.instruction(&Instruction::LocalGet(0));
        function.instruction(&Instruction::LocalGet(1));
        function.instruction(&Instruction::I32Const(
            crate::function_entry::PlannedLocalArgumentsEntry::COUNTED_NARROW_VECTOR,
        ));
        vector.load(schema, &mut function);
        function.instruction(&Instruction::LocalGet(2));
        let _ = schema.packed_undefined(&mut function);
    } else {
        // Both signatures start with callable, this and new.target. The
        // adapter never modifies them, so forward the parameters in place.
        let prefix = 0..3;
        assert_eq!(
            schema.signature(source.signature()).parameters()[prefix.clone()],
            schema.signature(entry.signature()).parameters()[prefix.clone()]
        );
        let slots = pack_adapter_arguments(
            entry.slot_count(),
            count,
            &vector,
            schema,
            pack_helper_base,
            &mut function,
        );
        for parameter in prefix {
            function.instruction(&Instruction::LocalGet(parameter as u32));
        }
        for slot in &slots {
            slot.load(&mut function);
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

fn emit_validate_argument_count(
    count: I64Local,
    vector: &GcLocal<ValueArray, Nullable>,
    schema: &RuntimeSchema,
    function: &mut Function,
) {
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
}

/// Packs up to `slot_count` present elements from `vector` into `EqRefLocal`s
/// with a single loop copy of `pack_stored_value_to_eqref`. Absent lanes retain
/// the immutable `packed_undefined` singleton.
fn pack_adapter_arguments(
    slot_count: usize,
    count: I64Local,
    vector: &GcLocal<ValueArray, Nullable>,
    schema: &RuntimeSchema,
    pack_helper_base: Option<crate::runtime_helpers::RuntimeHelperFunctionBase>,
    function: &mut Function,
) -> Vec<EqRefLocal> {
    let slots: Vec<EqRefLocal> = (0..slot_count)
        .map(|_| {
            let slot = schema.reserve_eqref_local(function);
            slot.set_undefined(schema, function);
            slot
        })
        .collect();
    let limit = schema.reserve_i32_local(function);
    count.load(function);
    function.instruction(&Instruction::I64Const(slot_count as i64));
    function.instruction(&Instruction::I64LtU);
    function.instruction(&Instruction::If(BlockType::Result(ValType::I32)));
    count.load(function);
    function.instruction(&Instruction::I32WrapI64);
    function.instruction(&Instruction::Else);
    function.instruction(&Instruction::I32Const(slot_count as i32));
    function.instruction(&Instruction::End);
    limit.store(function);

    let index = schema.reserve_i32_local(function);
    index.set_constant(0, function);
    let packed = schema.reserve_eqref_local(function);
    let array = schema.array_type::<ValueArray>();

    function.instruction(&Instruction::Block(BlockType::Empty));
    let loop_done = function.label_depth();
    function.instruction(&Instruction::Loop(BlockType::Empty));
    let loop_next = function.label_depth();
    index.load(function);
    limit.load(function);
    function.instruction(&Instruction::I32GeU);
    function.branch_if_to_label(loop_done);

    let stored = schema
        .reserve_gc_local::<StoredValue, NonNullable>(function)
        .initialize(
            array.read(vector, index, schema, function).reference(),
            function,
        );
    if let Some(base) = pack_helper_base {
        let temp = schema.reserve_value_local(function);
        schema
            .struct_type::<StoredValue>()
            .read_into(&stored, &temp, schema, function);
        schema
            .call_pack_helper(&temp, base, function)
            .store(&packed, function);
        temp.clear(function);
    } else {
        crate::gc_types::pack_stored_value_to_eqref(&stored, &packed, schema, function);
    }
    stored.clear(function);

    function.instruction(&Instruction::Block(BlockType::Empty));
    let stored_slot = function.label_depth();
    let mut targets = Vec::with_capacity(slot_count);
    for _ in 0..slot_count {
        function.instruction(&Instruction::Block(BlockType::Empty));
        targets.push(function.label_depth());
    }
    index.load(function);
    function.branch_table_to_labels(targets.into_iter().rev(), stored_slot);
    for slot in &slots {
        function.instruction(&Instruction::End);
        slot.copy_from(&packed, function);
        function.branch_to_label(stored_slot);
    }
    function.instruction(&Instruction::End);

    index.load(function);
    function.instruction(&Instruction::I32Const(1));
    function.instruction(&Instruction::I32Add);
    index.store(function);
    function.branch_to_label(loop_next);
    function.instruction(&Instruction::End);
    function.instruction(&Instruction::End);

    packed.release(function);
    schema.release_i32_local(index, function);
    schema.release_i32_local(limit, function);
    slots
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
        assert!(adapter.body_bytes.bytes() <= 450, "{adapter:?}");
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
                    Operator::LocalGet { local_index: 4 },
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
                    Operator::LocalGet { local_index: 3 },
                    Operator::I64Ne,
                    Operator::If { .. },
                    Operator::Unreachable
                ]
            )),
            "compare the full count before truncating it for the wide entry"
        );
        assert_eq!(
            ops.iter()
                .filter(|op| matches!(op, Operator::ArrayGet { .. }))
                .count(),
            1,
            "the adapter packs present lanes through one shared loop"
        );
        assert!(
            ops.iter()
                .any(|op| matches!(op, Operator::BrTable { targets } if targets.len() == 6)),
            "the loop dispatches all six wide lanes"
        );
        assert!(
            matches!(
                ops.as_slice(),
                [
                    ..,
                    Operator::LocalGet { local_index: 3 },
                    Operator::I32WrapI64,
                    Operator::LocalGet { local_index: 4 },
                    Operator::LocalGet { local_index: 5 },
                    Operator::LocalGet { local_index: 6 },
                    Operator::ReturnCall { .. },
                    Operator::End
                ]
            ),
            "late reflection receives the original count and argv, including a seventh actual"
        );
    }
}
