//! Batch inert field initializers on fresh ordinary construction receivers.
use super::*;
use crate::environments::ImmutableGlobalValue;
use crate::gc_types::*;
use scriptw_ir::{EnvironmentIdentifierOperationIr, EnvironmentIdentifierResolutionStart};

struct RecordField<'ir> {
    name: &'ir str,
    value: RecordValue<'ir>,
}

enum RecordValue<'ir> {
    Source(&'ir TypedExpr),
    ImmutableGlobal(ImmutableGlobalValue),
}

// The whole source body is accounted for before emission. Numeric leaf
// guards precede all evaluation and publication, so a miss can start at the
// original first statement even when an operand's coercion calls JavaScript.
struct RecordInitializer<'ir> {
    fields: Vec<RecordField<'ir>>,
    numbers: BTreeMap<&'ir str, &'ir TypedExpr>,
}

impl<'ir> RecordInitializer<'ir> {
    fn new(block: &'ir BlockIr, builder: &FunctionBuilder<'_>) -> Option<Self> {
        let count = block.statements.len();
        // Constructor records already guard the receiver and its prototype before
        // writing array-backed storage. Use the same key bound as a grown shape.
        if !(6..=super::MAX_COMPACT_SHAPE_KEYS as usize).contains(&count)
            || block.lexical_environment.is_some()
            || builder.params.iter().any(|param| {
                param.is_rest
                    || param.default_init.is_some()
                    || param.bound_names() != [param.name.as_str()]
            })
        {
            return None;
        }
        let mut names = BTreeSet::new();
        let mut numbers = BTreeMap::new();
        let mut fields = Vec::with_capacity(count);
        for statement in &block.statements {
            let StatementIr::Expression(expression) = statement else {
                return None;
            };
            let (base, key, value) = match &expression.expr {
                ExprIr::OrdinaryPropertyAssignment(assignment) => (
                    assignment.base_and_receiver(),
                    assignment.referenced_name(),
                    assignment.rhs(),
                ),
                ExprIr::PropertyWrite {
                    target, key, value, ..
                } => (target.as_ref(), key, value.as_ref()),
                _ => return None,
            };
            if !matches!(base.expr, ExprIr::This) {
                return None;
            }
            let PropertyKeyIr::StaticString(name) = key else {
                return None;
            };
            if !names.insert(name) {
                return None;
            }
            let value = match &value.expr {
                ExprIr::EnvironmentIdentifier(read)
                    if matches!(read.operation, EnvironmentIdentifierOperationIr::Read)
                        && matches!(
                            read.resolution_start(),
                            EnvironmentIdentifierResolutionStart::GlobalEnvironment
                        ) =>
                {
                    // Linked modules own an explicit GlobalEnvironment
                    // Reference. Only the same canonical bootstrap proof as
                    // a Script's resolved global qualifies.
                    RecordValue::ImmutableGlobal(builder.immutable_global_value(&read.name)?)
                }
                _ if Self::inert(value, builder, &mut numbers) => RecordValue::Source(value),
                _ => return None,
            };
            fields.push(RecordField { name, value });
        }
        Some(Self { fields, numbers })
    }

    fn inert(
        value: &'ir TypedExpr,
        builder: &FunctionBuilder<'_>,
        numbers: &mut BTreeMap<&'ir str, &'ir TypedExpr>,
    ) -> bool {
        match &value.expr {
            ExprIr::This
            | ExprIr::Number(_)
            | ExprIr::Null
            | ExprIr::Undefined
            | ExprIr::Boolean(_)
            | ExprIr::String(_) => true,
            ExprIr::Identifier(name) => builder
                .params
                .iter()
                .any(|parameter| parameter.name == *name),
            ExprIr::GlobalPropertyRead { name } => builder.immutable_global_value(name).is_some(),
            ExprIr::ArrayLiteral(elements) => elements.is_empty(),
            ExprIr::CoerciveAdd { lhs, rhs }
            | ExprIr::BinaryNumber { lhs, rhs, .. }
            | ExprIr::BitwiseNumeric { lhs, rhs, .. } => {
                Self::number(lhs, builder.params, numbers)
                    && Self::number(rhs, builder.params, numbers)
            }
            ExprIr::LogicalNot { expr } => Self::inert(expr, builder, numbers),
            ExprIr::SpecOperation {
                operation: SpecOperationIr::StrictEqualityComparison,
                operands,
            } if operands.len() == 2 => operands
                .iter()
                .all(|operand| Self::inert(operand, builder, numbers)),
            _ => false,
        }
    }

    fn number(
        value: &'ir TypedExpr,
        params: &[FunctionParamIr],
        numbers: &mut BTreeMap<&'ir str, &'ir TypedExpr>,
    ) -> bool {
        match &value.expr {
            ExprIr::Number(_) => true,
            ExprIr::Identifier(name) if params.iter().any(|parameter| parameter.name == *name) => {
                numbers.insert(name, value);
                true
            }
            _ => false,
        }
    }
}

impl FunctionBuilder<'_> {
    pub(crate) fn try_compile_constructor_record_body(
        &mut self,
        body: &BlockIr,
        f: &mut Function,
    ) -> Result<bool, EmitError> {
        if !self
            .current_function_meta()
            .is_some_and(|meta| meta.protocol() == FunctionProtocolIr::OrdinaryCallAndConstruct)
        {
            return Ok(false);
        }
        let Some(plan) = RecordInitializer::new(body, self) else {
            return Ok(false);
        };
        let done = self.open_frame(ControlFrameKind::Block, f);
        let fallback = self.open_frame(ControlFrameKind::Block, f);
        let schema = self.runtime_schema();
        let inputs = self
            .body_entry_locals()
            .expect("constructor body owns its inputs");
        inputs.new_target().tag().load(f);
        f.instruction(&Instruction::I32Const(WasmRuntimeValueTag::Undefined.tag()));
        f.instruction(&Instruction::I32Eq);
        self.emit_branch_if_to_target(fallback, f);
        inputs.this_value().reference().load(f);
        f.instruction(&Instruction::RefTestNonNull(
            schema
                .reference_type::<OrdinaryObject>(GcNullability::NonNullable)
                .heap_type,
        ));
        f.instruction(&Instruction::I32Eqz);
        self.emit_branch_if_to_target(fallback, f);
        let receiver = schema.reserve_gc_local(f).initialize(
            inputs
                .this_value()
                .cast_reference::<OrdinaryObject>(schema, f),
            f,
        );
        self.emit_constructor_record_receiver_guard(&receiver, fallback, f);
        let operand = schema.reserve_value_local(f);
        for expression in plan.numbers.values() {
            self.compile_expr_to_value(expression, &operand, f)?;
            operand.tag().load(f);
            f.instruction(&Instruction::I32Const(WasmRuntimeValueTag::Number.tag()));
            f.instruction(&Instruction::I32Ne);
            self.emit_branch_if_to_target(fallback, f);
        }
        operand.clear(f);
        // None of the admitted initializer values exposes the private
        // receiver or can call user code. Publish its complete storage once.
        let names = plan
            .fields
            .iter()
            .map(|field| field.name)
            .collect::<Vec<_>>();
        let shape = self.emit_compact_literal_shape(&names, f)?;
        let mut values = Vec::with_capacity(plan.fields.len());
        for field in plan.fields {
            let value = schema.reserve_value_local(f);
            match field.value {
                RecordValue::Source(source) => {
                    self.compile_expr_to_value(source, &value, f)?;
                    self.emit_propagate_current_throw_if_needed(f);
                }
                RecordValue::ImmutableGlobal(immutable) => immutable.emit(&value, f),
            }
            values.push(value);
        }
        let mut packed = Vec::with_capacity(values.len());
        for value in &values {
            let slot = schema.reserve_eqref_local(f);
            self.emit_pack_value_to_eqref(value, &slot, f);
            packed.push(slot);
        }
        let table = schema.reserve_non_null_gc_local(f).initialize(
            schema
                .array_type::<PackedValueTable>()
                .fixed(packed.iter().map(GcOperand::eq_reference), f),
            f,
        );
        for slot in packed.into_iter().rev() {
            slot.release(f);
        }
        let storage = schema.reserve_non_null_gc_local(f).initialize(
            schema
                .struct_type::<ArrayCompactDataStorage>()
                .construct(
                    (
                        GcOperand::reference(&shape, schema),
                        GcOperand::reference(&table, schema),
                    ),
                    f,
                )
                .upcast::<ObjectPropertyStorage>(),
            f,
        );
        table.clear(f);
        schema.emit_clear_ordinary_inline_slots(&receiver, f);
        schema.field(OrdinaryObjectSchema::PROPERTIES).write(
            &receiver,
            GcOperand::nullable_reference(&storage, schema),
            schema,
            f,
        );
        storage.clear(f);
        shape.clear(f);
        receiver.clear(f);
        for value in values.into_iter().rev() {
            value.clear(f);
        }
        self.emit_branch_to_target(done, f);
        self.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);
        self.compile_block_contents(body, f)?;
        self.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);
        Ok(true)
    }

    fn emit_constructor_record_receiver_guard(
        &mut self,
        receiver: &GcLocal<OrdinaryObject>,
        fallback: ControlTarget,
        f: &mut Function,
    ) {
        let s = self.runtime_schema();
        let _ = s
            .field(OrdinaryObjectSchema::INLINE_SHAPE)
            .read(receiver, s, f)
            .reference();
        let _ = s.empty_compact_shape(f);
        f.instruction(&Instruction::RefEq);
        f.instruction(&Instruction::I32Eqz);
        self.emit_branch_if_to_target(fallback, f);
        s.field(OrdinaryObjectSchema::EXTENSIBLE)
            .read(receiver, s, f);
        f.instruction(&Instruction::I32Eqz);
        self.emit_branch_if_to_target(fallback, f);
        // OrdinarySet only skips prototype lookup for a null chain or
        // a nonextensible ordinary prototype with no keys and no parent.
        let parent = s.reserve_gc_local(f).initialize(
            s.field(OrdinaryObjectSchema::PROTOTYPE)
                .read(receiver, s, f)
                .reference(),
            f,
        );
        let safe_proto = self.open_frame(ControlFrameKind::Block, f);
        parent.load(s, f).is_null(f);
        self.emit_branch_if_to_target(safe_proto, f);
        parent.load(s, f);
        f.instruction(&Instruction::RefTestNonNull(
            s.reference_type::<OrdinaryObject>(GcNullability::NonNullable)
                .heap_type,
        ));
        f.instruction(&Instruction::I32Eqz);
        self.emit_branch_if_to_target(fallback, f);
        let prototype = s
            .reserve_gc_local(f)
            .initialize(parent.load(s, f).cast_subtype::<OrdinaryObject>(s, f), f);
        s.field(OrdinaryObjectSchema::EXTENSIBLE)
            .read(&prototype, s, f);
        self.emit_branch_if_to_target(fallback, f);
        s.field(OrdinaryObjectSchema::PROTOTYPE)
            .read(&prototype, s, f)
            .reference()
            .is_null(f);
        f.instruction(&Instruction::I32Eqz);
        self.emit_branch_if_to_target(fallback, f);
        let _ = s
            .field(OrdinaryObjectSchema::INLINE_SHAPE)
            .read(&prototype, s, f)
            .reference();
        let _ = s.empty_compact_shape(f);
        f.instruction(&Instruction::RefEq);
        self.emit_branch_if_to_target(safe_proto, f);
        let properties = s
            .reserve_gc_local::<ObjectPropertyStorage, Nullable>(f)
            .initialize(
                s.field(OrdinaryObjectSchema::PROPERTIES)
                    .read(&prototype, s, f)
                    .reference(),
                f,
            );
        properties.load(s, f);
        f.instruction(&Instruction::RefTestNonNull(
            s.reference_type::<OrdinaryPropertyStorage>(GcNullability::NonNullable)
                .heap_type,
        ));
        f.instruction(&Instruction::I32Eqz);
        self.emit_branch_if_to_target(fallback, f);
        let dictionary = s.reserve_gc_local(f).initialize(
            properties
                .load(s, f)
                .cast_subtype::<OrdinaryPropertyStorage>(s, f),
            f,
        );
        s.field(OrdinaryPropertyStorageSchema::LENGTH)
            .read(&dictionary, s, f);
        self.emit_branch_if_to_target(fallback, f);
        dictionary.clear(f);
        properties.clear(f);
        prototype.clear(f);
        self.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);
        parent.clear(f);
    }
}
