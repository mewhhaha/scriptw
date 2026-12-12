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

/// Ordered names are shared with read planning. Only construction needs
/// the additional checks on evaluation and the fresh receiver.
pub(super) fn record_assignment(statement: &StatementIr) -> Option<(&str, &TypedExpr)> {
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
    Some((name, value))
}

impl<'ir> RecordInitializer<'ir> {
    fn new(block: &'ir BlockIr, builder: &FunctionBuilder<'_>) -> Option<Self> {
        let count = block.statements.len();
        // Constructor records already guard the receiver and its prototype before
        // writing array-backed storage. Use the same key bound as a grown shape.
        if !(6..=super::MAX_COMPACT_SHAPE_KEYS as usize).contains(&count)
            || block.lexical_environment.is_some()
            || !crate::function_entry::plain_parameters_with_literal_defaults(builder.params)
        {
            return None;
        }
        let mut names = BTreeSet::new();
        let mut numbers = BTreeMap::new();
        let mut fields = Vec::with_capacity(count);
        for statement in &block.statements {
            let (name, value) = record_assignment(statement)?;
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
        inputs
            .new_target_eq()
            .expect("ordinary constructor uses EqRef entry")
            .is_undefined(schema, f);
        self.emit_branch_if_to_target(fallback, f);
        let this = inputs
            .this_value_eq()
            .expect("ordinary constructor uses EqRef entry");
        let receiver = schema.reserve_non_null_gc_local(f).initialize(
            this.sealed_reference_or_branch::<OrdinaryObject>(
                schema,
                self.local_branch_label(fallback),
                f,
            ),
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
        // Keep parameters and constants in the table's packed representation.
        let mut packed = Vec::with_capacity(plan.fields.len());
        for field in plan.fields {
            let slot = schema.reserve_eqref_local(f);
            match field.value {
                RecordValue::Source(source) => {
                    self.emit_compile_expr_to_packed_eq(source, &slot, f)?;
                    self.emit_propagate_current_throw_if_needed(f);
                }
                RecordValue::ImmutableGlobal(immutable) => {
                    immutable.emit_packed_eq(&slot, schema, f)
                }
            }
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
        // The empty inline shape proves that none of the four slots
        // has ever been populated on this fresh construction receiver.
        schema.field(OrdinaryObjectSchema::INLINE_SHAPE).write(
            &receiver,
            GcOperand::null(schema),
            schema,
            f,
        );
        schema.field(OrdinaryObjectSchema::PROPERTIES).write(
            &receiver,
            GcOperand::nullable_reference(&storage, schema),
            schema,
            f,
        );
        storage.clear(f);
        shape.clear(f);
        receiver.clear(f);
        self.emit_branch_to_target(done, f);
        self.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);
        if !self.observes_statement_completion_value() {
            self.compile_constructor_record_fallback(body, done, f)?;
        } else {
            self.compile_block_contents(body, f)?;
        }
        self.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);
        Ok(true)
    }

    /// Keep the slow path ordered. A setter can observe every earlier write,
    /// replace the prototype, mutate an argument, or interrupt this sequence.
    /// Only the ordinary function's stable `this` and the error exit are shared.
    fn compile_constructor_record_fallback(
        &mut self,
        body: &BlockIr,
        done: ControlTarget,
        f: &mut Function,
    ) -> Result<(), EmitError> {
        let schema = self.runtime_schema();
        let receiver = schema.reserve_eqref_local(f);
        self.compile_this_to_packed_eq(&receiver, f)?;
        let mut target = None;
        let mut failed = None;
        for statement in &body.statements {
            let StatementIr::Expression(TypedExpr {
                expr: ExprIr::OrdinaryPropertyAssignment(assignment),
                ..
            }) = statement
            else {
                self.compile_statement(statement, f)?;
                continue;
            };
            let (PropertyKeyIr::StaticString(name), Some(site)) = (
                assignment.referenced_name(),
                self.planned_property_write_site(
                    assignment.base_and_receiver(),
                    assignment.referenced_name(),
                )?,
            ) else {
                self.compile_statement(statement, f)?;
                continue;
            };
            let rhs = schema.reserve_eqref_local(f);
            self.emit_compile_expr_to_packed_eq(assignment.rhs(), &rhs, f)?;
            let record =
                self.emit_static_assignment_record_packed(site, name, &receiver, &rhs, None, f)?;
            // ToObject follows evaluation of the first RHS, including any
            // numeric coercion. An object is its own target. A primitive's
            // temporary wrapper cannot escape because [[Set]] receives the
            // original primitive as Receiver, including at Proxy traps.
            if target.is_none() {
                let value = schema.reserve_value_local(f);
                self.emit_unpack_eqref_into_value(&receiver, &value, f);
                let boxed = schema.reserve_completion(f);
                boxed.initialize(f);
                self.emit_value_to_object_locals(&value, &boxed, f)?;
                self.emit_propagate_pending_throw(&boxed, &[&value], f);
                value.clear(f);
                let object = schema.reserve_eqref_local(f);
                object.copy_from(boxed.value().reference(), f);
                boxed.clear(f);
                target = Some(object);
            }
            let target = target
                .as_ref()
                .expect("checked receiver for the first write");
            let succeeded = schema.reserve_value_local(f);
            self.emit_static_write_call_packed(&record, target, &receiver, &rhs, &succeeded, f)?;
            if assignment.strictness().throws_on_failed_set() {
                let exit =
                    failed.get_or_insert_with(|| self.open_frame(ControlFrameKind::Block, f));
                succeeded.scalar().load(f);
                f.instruction(&Instruction::I64Eqz);
                self.emit_branch_if_to_target(*exit, f);
            }
            succeeded.clear(f);
            record.clear(f);
            rhs.release(f);
        }
        if let Some(target) = target {
            target.release(f);
        }
        receiver.release(f);
        if failed.is_some() {
            self.emit_branch_to_target(done, f);
            self.pop_control(ControlFrameKind::Block);
            f.instruction(&Instruction::End);
            let error = schema.reserve_completion(f);
            error.initialize(f);
            self.emit_throw_runtime_error_to_active_handler(
                NativeErrorKind::TypeError,
                RuntimeErrorMessage::CANNOT_ASSIGN_TO_PROPERTY,
                &error,
                f,
            )?;
            error.clear(f);
        }
        Ok(())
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
        let prototype = s.reserve_non_null_gc_local(f).initialize(
            parent.subtype_or_branch::<OrdinaryObject>(s, self.local_branch_label(fallback), f),
            f,
        );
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
        let dictionary = s.reserve_non_null_gc_local(f).initialize(
            properties.subtype_or_branch::<OrdinaryPropertyStorage>(
                s,
                self.local_branch_label(fallback),
                f,
            ),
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
