use super::*;
use crate::gc_types::{
    pack_value_to_eqref, ArrayCompactDataStorage, ArrayCompactDataStorageSchema,
    ArrayIndexedStorageMode, ArrayObject, ArrayObjectSchema, CompactDataShapeSchema,
    CompactDataStorageSchema, CompactReferenceArray, CompactScalarArray, CompactShapeKeys,
    CompactTagArray, GcLocal, GcOperand, I32Local, InlineCompactDataStorage,
    InlineCompactDataStorageSchema, NonNullable, Nullable, NumberBitsI64Array,
    NumberPresenceU64Array, OrdinaryObject, OrdinaryObjectSchema, PackedValueTable,
    PooledStringTable, ScalarValue, SplitJoinPlanTable, StringValue, StringValueSchema,
    ValueLocals,
};
use crate::heap::DescriptorMask;
use crate::operations::PropertyKeyLocals;
use scriptw_ir::{NativeErrorKind, StaticRegExpCompilation};

mod environment_identifier;
mod foreign_call;
#[path = "functions/guarded_uri_call.rs"]
mod guarded_uri_call;
mod optional_chain;
mod regexp_program;
pub(crate) use regexp_program::ConstantRegExpConstructionSite;
mod super_property_mutation;

#[must_use = "raw Reference operands must enter their checked transition"]
struct EvaluatedRawOrdinaryPropertyReferenceLocals {
    base_and_receiver: ValueLocals,
    referenced_name: ValueLocals,
}

#[must_use = "assignment operands must enter PutValue"]
struct EvaluatedRawOrdinaryPropertyAssignmentLocals {
    reference: EvaluatedRawOrdinaryPropertyReferenceLocals,
    rhs: ValueLocals,
}

#[must_use = "a canonical Reference must be consumed and released"]
struct CanonicalOrdinaryPropertyReferenceLocals {
    base_and_receiver: ValueLocals,
    target_object: ValueLocals,
    property_key: PropertyKeyLocals,
}
impl CanonicalOrdinaryPropertyReferenceLocals {
    fn clear(self, function: &mut Function) {
        self.property_key.clear(function);
        self.target_object.clear(function);
        self.base_and_receiver.clear(function);
    }
}

#[must_use = "a canonical assignment must publish only after normal Set"]
struct ReadyToWriteOrdinaryPropertyAssignmentLocals {
    reference: CanonicalOrdinaryPropertyReferenceLocals,
    rhs: ValueLocals,
}

#[must_use = "a read Reference retains its old value across RHS evaluation"]
struct ReadOrdinaryPropertyReferenceLocals {
    reference: CanonicalOrdinaryPropertyReferenceLocals,
    old_value: ValueLocals,
}

#[must_use = "an eager result must enter PutValue before publication"]
struct ReadyToWriteOrdinaryPropertyReferenceLocals {
    reference: CanonicalOrdinaryPropertyReferenceLocals,
    old_value: ValueLocals,
    result: ValueLocals,
}

#[must_use = "a numeric Reference must advance before it can be written"]
struct ReadOrdinaryPropertyNumericUpdateLocals {
    reference: CanonicalOrdinaryPropertyReferenceLocals,
    old_value: ValueLocals,
}

#[must_use = "a numeric update must enter PutValue before publication"]
struct ReadyToWriteOrdinaryPropertyNumericUpdateLocals {
    reference: CanonicalOrdinaryPropertyReferenceLocals,
    old_value: ValueLocals,
    new_value: ValueLocals,
}

/// The sealed input required by the shared ordinary Reference evaluator.
///
/// The fused IR carriers and retained Get capture own the same base/raw-key
/// pair. Keeping this trait private makes that pair the only reusable part of their
/// distinct plain-assignment, logical-assignment, compound-assignment and
/// numeric-update lifecycles.
trait OrdinaryPropertyReferenceSource {
    fn base_and_receiver(&self) -> &TypedExpr;
    fn referenced_name(&self) -> &PropertyKeyIr;
}

impl OrdinaryPropertyReferenceSource for OrdinaryPropertyAssignmentIr {
    fn base_and_receiver(&self) -> &TypedExpr {
        self.base_and_receiver()
    }

    fn referenced_name(&self) -> &PropertyKeyIr {
        self.referenced_name()
    }
}

impl OrdinaryPropertyReferenceSource for OrdinaryPropertyLogicalAssignmentIr {
    fn base_and_receiver(&self) -> &TypedExpr {
        self.base_and_receiver()
    }

    fn referenced_name(&self) -> &PropertyKeyIr {
        self.referenced_name()
    }
}

impl OrdinaryPropertyReferenceSource for OrdinaryPropertyGetCaptureIr {
    fn base_and_receiver(&self) -> &TypedExpr {
        self.base_and_receiver()
    }
    fn referenced_name(&self) -> &PropertyKeyIr {
        self.referenced_name()
    }
}

impl OrdinaryPropertyReferenceSource for OrdinaryPropertyEagerCompoundAssignmentIr {
    fn base_and_receiver(&self) -> &TypedExpr {
        self.base_and_receiver()
    }

    fn referenced_name(&self) -> &PropertyKeyIr {
        self.referenced_name()
    }
}

impl OrdinaryPropertyReferenceSource for OrdinaryPropertyNumericUpdateIr {
    fn base_and_receiver(&self) -> &TypedExpr {
        self.base_and_receiver()
    }

    fn referenced_name(&self) -> &PropertyKeyIr {
        self.referenced_name()
    }
}

impl<'a> FunctionBuilder<'a> {
    pub(crate) fn with_reference_strictness(
        &mut self,
        strictness: Strictness,
        function: &mut Function,
        body: impl FnOnce(&mut Self, &mut Function) -> Result<(), EmitError>,
    ) -> Result<(), EmitError> {
        let schema = self.runtime_schema();
        let strict = schema.reserve_i32_local(function);
        function.instruction(&Instruction::I32Const(i32::from(
            strictness.throws_on_failed_set(),
        )));
        strict.store(function);
        let previous = self.object_write_strict_flag_local.replace(strict);
        let result = body(self, function);
        self.object_write_strict_flag_local = previous;
        schema.release_i32_local(strict, function);
        result
    }

    fn emit_expression_native_error(
        &mut self,
        kind: NativeErrorKind,
        message: RuntimeErrorMessage,
        function: &mut Function,
    ) -> Result<(), EmitError> {
        let pending = self.runtime_schema().reserve_completion(function);
        pending.initialize(function);
        self.emit_throw_runtime_error_to_active_handler(kind, message, &pending, function)?;
        pending.clear(function);
        Ok(())
    }

    fn compile_raw_property_key_expression_to_value(
        &mut self,
        key: &PropertyKeyIr,
        output: &ValueLocals,
        function: &mut Function,
    ) -> Result<(), EmitError> {
        match key {
            PropertyKeyIr::StaticString(value) => {
                let schema = self.runtime_schema();
                let text = schema
                    .reserve_gc_local::<StringValue, NonNullable>(function)
                    .initialize(
                        self.emit_interned_string_reference(value, function)?,
                        function,
                    );
                output.set_reference(&text, schema, function);
                text.clear(function);
            }
            PropertyKeyIr::StringExpr(expr) | PropertyKeyIr::ArrayIndex(expr) => {
                self.compile_expr_to_value(expr, output, function)?
            }
            PropertyKeyIr::ArrayLength => {
                let schema = self.runtime_schema();
                let text = schema
                    .reserve_gc_local::<StringValue, NonNullable>(function)
                    .initialize(
                        self.emit_interned_string_reference("length", function)?,
                        function,
                    );
                output.set_reference(&text, schema, function);
                text.clear(function);
            }
        }
        Ok(())
    }

    fn evaluate_raw_ordinary_property_reference(
        &mut self,
        reference: &impl OrdinaryPropertyReferenceSource,
        function: &mut Function,
    ) -> Result<EvaluatedRawOrdinaryPropertyReferenceLocals, EmitError> {
        let schema = self.runtime_schema();
        let base_and_receiver = schema.reserve_value_local(function);
        let referenced_name = schema.reserve_value_local(function);
        self.compile_expr_to_value(reference.base_and_receiver(), &base_and_receiver, function)?;
        self.compile_raw_property_key_expression_to_value(
            reference.referenced_name(),
            &referenced_name,
            function,
        )?;
        Ok(EvaluatedRawOrdinaryPropertyReferenceLocals {
            base_and_receiver,
            referenced_name,
        })
    }

    fn canonicalize_ordinary_property_reference(
        &mut self,
        reference: EvaluatedRawOrdinaryPropertyReferenceLocals,
        nullish_message: RuntimeErrorMessage,
        function: &mut Function,
    ) -> Result<CanonicalOrdinaryPropertyReferenceLocals, EmitError> {
        let EvaluatedRawOrdinaryPropertyReferenceLocals {
            base_and_receiver,
            referenced_name,
        } = reference;
        // Nullish rejection precedes observable ToPropertyKey in this transition.
        let target_object =
            self.emit_coercible_target_object(&base_and_receiver, nullish_message, function)?;
        let property_key = self.emit_value_to_property_key_locals(&referenced_name, function)?;
        referenced_name.clear(function);
        Ok(CanonicalOrdinaryPropertyReferenceLocals {
            base_and_receiver,
            target_object,
            property_key,
        })
    }

    /// A reference's base after its nullish check and ToObject. The boxed
    /// target and the original primitive receiver remain distinct.
    fn emit_coercible_target_object(
        &mut self,
        base_and_receiver: &ValueLocals,
        nullish_message: RuntimeErrorMessage,
        function: &mut Function,
    ) -> Result<ValueLocals, EmitError> {
        let schema = self.runtime_schema();
        self.compile_nullish_tagged_i32(base_and_receiver.tag(), function)?;
        self.open_frame(ControlFrameKind::If, function);
        self.emit_expression_native_error(NativeErrorKind::TypeError, nullish_message, function)?;
        self.pop_control(ControlFrameKind::If);
        function.instruction(&Instruction::End);
        let target_object = schema.reserve_value_local(function);
        let pending = schema.reserve_completion(function);
        pending.initialize(function);
        self.emit_value_to_object_locals(base_and_receiver, &pending, function)?;
        self.completion().copy_from(&pending, function);
        self.emit_propagate_current_throw_if_needed(function);
        target_object.copy_from(pending.value(), function);
        pending.clear(function);
        Ok(target_object)
    }

    /// The base and static key of a reference whose GetValue takes a static
    /// read site.
    fn static_read_site_name<'k>(
        &self,
        base: &'k TypedExpr,
        key: &'k PropertyKeyIr,
    ) -> Option<(&'k TypedExpr, &'k str)> {
        match key {
            PropertyKeyIr::StaticString(name) if self.plans_static_read(base, key) => {
                Some((base, name))
            }
            _ => None,
        }
    }

    /// GetValue of a reference that a later PutValue updates. A static read
    /// site reads the raw base, throwing for a nullish one exactly as the
    /// canonical read would; ToObject and ToPropertyKey of its String key,
    /// which observe nothing for a base that did not throw, then canonicalize
    /// the reference for the write.
    fn emit_get_value_from_raw_ordinary_property_reference(
        &mut self,
        reference: EvaluatedRawOrdinaryPropertyReferenceLocals,
        read_site: Option<(&TypedExpr, &str)>,
        may_be_numeric_array: bool,
        function: &mut Function,
    ) -> Result<ReadOrdinaryPropertyReferenceLocals, EmitError> {
        let schema = self.runtime_schema();
        let old_value = schema.reserve_value_local(function);
        if let Some((base, name)) = read_site {
            self.emit_planned_property_read(
                base,
                name,
                &reference.base_and_receiver,
                &old_value,
                function,
            )?;
            let reference = self.canonicalize_ordinary_property_reference(
                reference,
                RuntimeErrorMessage::CANNOT_READ_PROPERTIES_OF_NULL_OR_UNDEFINED,
                function,
            )?;
            return Ok(ReadOrdinaryPropertyReferenceLocals {
                reference,
                old_value,
            });
        }
        let numeric_array_probe = if may_be_numeric_array {
            let pending = schema.reserve_completion(function);
            let found = self.emit_raw_numeric_array_own_data_read(
                &reference.base_and_receiver,
                &reference.referenced_name,
                &pending,
                function,
            );
            Some((pending, found))
        } else {
            None
        };
        let reference = self.canonicalize_ordinary_property_reference(
            reference,
            RuntimeErrorMessage::CANNOT_READ_PROPERTIES_OF_NULL_OR_UNDEFINED,
            function,
        )?;
        let (done, pending) = if let Some((pending, found)) = numeric_array_probe {
            let done = self.open_frame(ControlFrameKind::Block, function);
            found.load(function);
            schema.release_i32_local(found, function);
            self.open_frame(ControlFrameKind::If, function);
            old_value.copy_from(pending.value(), function);
            self.emit_branch_to_target(done, function);
            self.pop_control(ControlFrameKind::If);
            function.instruction(&Instruction::End);
            (Some(done), Some(pending))
        } else {
            (None, None)
        };
        schema
            .call_helper(
                crate::runtime_helpers::ObjectReadArguments::new(
                    &reference.target_object,
                    &reference.base_and_receiver,
                    &reference.property_key,
                    self.current_environment(),
                    self.current_program(),
                ),
                self.runtime_helper_base()?,
                function,
            )
            .store(self.completion(), function);
        self.emit_propagate_current_throw_if_needed(function);
        old_value.copy_from(self.completion().value(), function);
        if done.is_some() {
            self.pop_control(ControlFrameKind::Block);
            function.instruction(&Instruction::End);
        }
        if let Some(pending) = pending {
            pending.clear(function);
        }
        Ok(ReadOrdinaryPropertyReferenceLocals {
            reference,
            old_value,
        })
    }

    fn evaluate_rhs_for_raw_ordinary_property_assignment(
        &mut self,
        reference: EvaluatedRawOrdinaryPropertyReferenceLocals,
        assignment: &OrdinaryPropertyAssignmentIr,
        function: &mut Function,
    ) -> Result<EvaluatedRawOrdinaryPropertyAssignmentLocals, EmitError> {
        let rhs = self.runtime_schema().reserve_value_local(function);
        self.compile_expr_to_value(assignment.rhs(), &rhs, function)?;
        Ok(EvaluatedRawOrdinaryPropertyAssignmentLocals { reference, rhs })
    }

    fn canonicalize_raw_ordinary_property_assignment(
        &mut self,
        assignment: EvaluatedRawOrdinaryPropertyAssignmentLocals,
        function: &mut Function,
    ) -> Result<ReadyToWriteOrdinaryPropertyAssignmentLocals, EmitError> {
        let EvaluatedRawOrdinaryPropertyAssignmentLocals { reference, rhs } = assignment;
        // Plain assignment evaluates the complete RHS before ToObject/key coercion.
        let reference = self.canonicalize_ordinary_property_reference(
            reference,
            RuntimeErrorMessage::CANNOT_CONVERT_UNDEFINED_OR_NULL_TO_OBJECT,
            function,
        )?;
        Ok(ReadyToWriteOrdinaryPropertyAssignmentLocals { reference, rhs })
    }

    /// PutValue's [[Set]]. A static String site first tries its write record
    /// and otherwise runs this same OrdinarySet.
    fn emit_ordinary_reference_set(
        &mut self,
        reference: &CanonicalOrdinaryPropertyReferenceLocals,
        rhs: &ValueLocals,
        site: Option<crate::gc_types::SiteRecordGlobal>,
        strictness: Strictness,
        message: RuntimeErrorMessage,
        function: &mut Function,
    ) -> Result<(), EmitError> {
        let schema = self.runtime_schema();
        let succeeded = schema.reserve_value_local(function);
        if let Some(site) = site {
            self.emit_static_write_site(
                site,
                &reference.target_object,
                &reference.base_and_receiver,
                &reference.property_key,
                rhs,
                &succeeded,
                function,
            )?;
        } else {
            let result = schema.reserve_completion(function);
            schema
                .call_helper(
                    crate::runtime_helpers::OrdinarySetArguments::new(
                        &reference.target_object,
                        &reference.base_and_receiver,
                        &reference.property_key,
                        rhs,
                        self.current_environment(),
                        self.current_program(),
                    ),
                    self.runtime_helper_base()?,
                    function,
                )
                .store(&result, function);
            self.emit_propagate_pending_throw(&result, &[result.value()], function);
            succeeded.copy_from(result.value(), function);
            result.clear(function);
        }
        self.emit_failed_set_check(&succeeded, strictness, message, function)?;
        succeeded.clear(function);
        Ok(())
    }

    /// After a [[Set]] that did not throw, whose Boolean is `succeeded`: a
    /// strict assignment's TypeError for false.
    fn emit_failed_set_check(
        &mut self,
        succeeded: &ValueLocals,
        strictness: Strictness,
        message: RuntimeErrorMessage,
        function: &mut Function,
    ) -> Result<(), EmitError> {
        if strictness.throws_on_failed_set() {
            succeeded.scalar().load(function);
            function.instruction(&Instruction::I64Eqz);
            self.open_frame(ControlFrameKind::If, function);
            self.emit_expression_native_error(NativeErrorKind::TypeError, message, function)?;
            self.pop_control(ControlFrameKind::If);
            function.instruction(&Instruction::End);
        }
        Ok(())
    }

    fn emit_put_value_from_ready_ordinary_property_assignment(
        &mut self,
        assignment: ReadyToWriteOrdinaryPropertyAssignmentLocals,
        site: Option<crate::gc_types::SiteRecordGlobal>,
        strictness: Strictness,
        output: &ValueLocals,
        function: &mut Function,
    ) -> Result<(), EmitError> {
        let ReadyToWriteOrdinaryPropertyAssignmentLocals { reference, rhs } = assignment;
        self.emit_ordinary_reference_set(
            &reference,
            &rhs,
            site,
            strictness,
            RuntimeErrorMessage::CANNOT_ASSIGN_TO_PROPERTY,
            function,
        )?;
        output.copy_from(&rhs, function);
        reference.clear(function);
        rhs.clear(function);
        Ok(())
    }

    fn compile_ordinary_property_assignment_to_value(
        &mut self,
        assignment: &OrdinaryPropertyAssignmentIr,
        output: &ValueLocals,
        function: &mut Function,
    ) -> Result<(), EmitError> {
        let site = self.planned_property_write_site(
            assignment.base_and_receiver(),
            assignment.referenced_name(),
        )?;
        if let (Some(site), PropertyKeyIr::StaticString(name)) =
            (site, assignment.referenced_name())
        {
            return self.compile_static_property_assignment_to_value(
                assignment, site, name, output, function,
            );
        }
        let raw = self.evaluate_raw_ordinary_property_reference(assignment, function)?;
        let evaluated =
            self.evaluate_rhs_for_raw_ordinary_property_assignment(raw, assignment, function)?;
        if site.is_none()
            && matches!(
                assignment.referenced_name(),
                PropertyKeyIr::StringExpr(_) | PropertyKeyIr::ArrayIndex(_)
            )
        {
            return self.emit_computed_put_value(
                evaluated,
                assignment.base_and_receiver(),
                assignment.referenced_name(),
                assignment.strictness(),
                output,
                function,
            );
        }
        let ready = self.canonicalize_raw_ordinary_property_assignment(evaluated, function)?;
        self.emit_put_value_from_ready_ordinary_property_assignment(
            ready,
            site,
            assignment.strictness(),
            output,
            function,
        )
    }

    /// `base.name = rhs` at a static write site. The base, then the RHS; the
    /// site's record then answers the [[Set]] of an existing writable own
    /// data property, and otherwise the complete PutValue checks and boxes the
    /// base. The site's String key, whose evaluation and ToPropertyKey observe
    /// nothing, is the record's.
    fn compile_static_property_assignment_to_value(
        &mut self,
        assignment: &OrdinaryPropertyAssignmentIr,
        site: crate::gc_types::SiteRecordGlobal,
        name: &str,
        output: &ValueLocals,
        function: &mut Function,
    ) -> Result<(), EmitError> {
        let schema = self.runtime_schema();
        let base_and_receiver = schema.reserve_value_local(function);
        self.compile_expr_to_value(assignment.base_and_receiver(), &base_and_receiver, function)?;
        let rhs = schema.reserve_value_local(function);
        self.compile_expr_to_value(assignment.rhs(), &rhs, function)?;
        let done = self
            .inline_static_property_probe()
            .then(|| self.open_frame(ControlFrameKind::Block, function));
        let record = self.emit_static_assignment_record(
            site,
            name,
            &base_and_receiver,
            &rhs,
            done,
            function,
        )?;
        let target_object = self.emit_coercible_target_object(
            &base_and_receiver,
            RuntimeErrorMessage::CANNOT_CONVERT_UNDEFINED_OR_NULL_TO_OBJECT,
            function,
        )?;
        let succeeded = schema.reserve_value_local(function);
        self.emit_static_write_call(
            &record,
            &target_object,
            &base_and_receiver,
            &rhs,
            &succeeded,
            function,
        )?;
        self.emit_failed_set_check(
            &succeeded,
            assignment.strictness(),
            RuntimeErrorMessage::CANNOT_ASSIGN_TO_PROPERTY,
            function,
        )?;
        succeeded.clear(function);
        if done.is_some() {
            self.pop_control(ControlFrameKind::Block);
            function.instruction(&Instruction::End);
        }
        // Both the inline store and the complete PutValue retire the record.
        record.clear(function);
        output.copy_from(&rhs, function);
        target_object.clear(function);
        rhs.clear(function);
        base_and_receiver.clear(function);
        Ok(())
    }

    /// PutValue of a computed key after its RHS. Inline fast paths answer
    /// dense packed Array element overwrites / within-capacity appends and
    /// hinted writable compact OrdinaryObject overwrites without entering R;
    /// every other case calls R's computed write kernel in PutValue order.
    fn emit_computed_put_value(
        &mut self,
        assignment: EvaluatedRawOrdinaryPropertyAssignmentLocals,
        base_expr: &TypedExpr,
        key: &PropertyKeyIr,
        strictness: Strictness,
        output: &ValueLocals,
        function: &mut Function,
    ) -> Result<(), EmitError> {
        let EvaluatedRawOrdinaryPropertyAssignmentLocals { reference, rhs } = assignment;
        let EvaluatedRawOrdinaryPropertyReferenceLocals {
            base_and_receiver,
            referenced_name,
        } = reference;
        let schema = self.runtime_schema();
        let key_expr = match key {
            PropertyKeyIr::StringExpr(expr) | PropertyKeyIr::ArrayIndex(expr) => Some(expr),
            PropertyKeyIr::StaticString(_) | PropertyKeyIr::ArrayLength => None,
        };
        let try_array = base_expr.possible_kinds.contains(ValueKind::Array)
            && key_expr.is_some_and(|expr| expr.possible_kinds.contains(ValueKind::Number));
        let try_compact = base_expr.possible_kinds.contains(ValueKind::Object)
            && key_expr.is_some_and(|expr| expr.possible_kinds.contains(ValueKind::String));
        let done =
            (try_array || try_compact).then(|| self.open_frame(ControlFrameKind::Block, function));
        if let Some(done) = done {
            if try_array {
                self.emit_inline_computed_array_write(
                    &base_and_receiver,
                    &referenced_name,
                    &rhs,
                    done,
                    function,
                );
            }
            if try_compact {
                self.emit_inline_computed_compact_write(
                    &base_and_receiver,
                    &referenced_name,
                    &rhs,
                    done,
                    function,
                );
            }
        }
        schema
            .call_helper(
                crate::runtime_helpers::ComputedPropertyWriteArguments::new(
                    &base_and_receiver,
                    &referenced_name,
                    &rhs,
                    self.current_environment(),
                    self.current_program(),
                ),
                self.runtime_helper_base()?,
                function,
            )
            .store(self.completion(), function);
        self.emit_propagate_current_throw_if_needed(function);
        if strictness.throws_on_failed_set() {
            self.completion().value().scalar().load(function);
            function.instruction(&Instruction::I64Eqz);
            self.open_frame(ControlFrameKind::If, function);
            self.emit_expression_native_error(
                NativeErrorKind::TypeError,
                RuntimeErrorMessage::CANNOT_ASSIGN_TO_PROPERTY,
                function,
            )?;
            self.pop_control(ControlFrameKind::If);
            function.instruction(&Instruction::End);
        }
        if done.is_some() {
            self.pop_control(ControlFrameKind::Block);
            function.instruction(&Instruction::End);
        }
        output.copy_from(&rhs, function);
        rhs.clear(function);
        referenced_name.clear(function);
        base_and_receiver.clear(function);
        Ok(())
    }

    fn may_be_numeric_array_reference(base: &TypedExpr, key: &PropertyKeyIr) -> bool {
        base.possible_kinds.contains(ValueKind::Array)
            && matches!(
                key,
                PropertyKeyIr::ArrayIndex(expr) | PropertyKeyIr::StringExpr(expr)
                    if expr.possible_kinds.contains(ValueKind::Number)
            )
    }

    /// Inline PutValue fast path for a concrete packed `ArrayObject` with a
    /// numeric array-index key: handles present in-bounds overwrites (no hole)
    /// and within-capacity dense appends (`slot == length && count == length`
    /// with writable length, extensible array, and protected prototype chain).
    /// Branches to `done` on hit (succeeded = true) or falls through on miss
    /// before any mutation.
    fn emit_inline_computed_array_write(
        &mut self,
        base: &ValueLocals,
        key: &ValueLocals,
        rhs: &ValueLocals,
        done: crate::emit::ControlTarget,
        f: &mut Function,
    ) {
        let s = self.runtime_schema();
        let miss = self.open_frame(ControlFrameKind::Block, f);
        key.tag().load(f);
        f.instruction(&Instruction::I32Const(WasmRuntimeValueTag::Number as i32));
        f.instruction(&Instruction::I32Ne);
        self.emit_branch_if_to_target(miss, f);
        let array = s.reserve_non_null_gc_local(f).initialize(
            base.sealed_reference_or_branch::<ArrayObject>(s, self.local_branch_label(miss), f),
            f,
        );
        // Unsigned range and round-trip admit exactly array indices < 2^32 - 1.
        // NaN, infinities, negatives and fractions miss; numeric -0 is index 0.
        let index = s.reserve_i64_local(f);
        key.scalar().load(f);
        f.instruction(&Instruction::F64ReinterpretI64);
        f.instruction(&Instruction::I64TruncSatF64S);
        index.store(f);
        index.load(f);
        f.instruction(&Instruction::I64Const(i64::from(u32::MAX)));
        f.instruction(&Instruction::I64LtU);
        key.scalar().load(f);
        f.instruction(&Instruction::F64ReinterpretI64);
        index.load(f);
        f.instruction(&Instruction::F64ConvertI64S);
        f.instruction(&Instruction::F64Eq);
        f.instruction(&Instruction::I32And);
        f.instruction(&Instruction::I32Eqz);
        self.emit_branch_if_to_target(miss, f);
        let length = s.reserve_i64_local(f);
        s.field(ArrayObjectSchema::LENGTH)
            .read(&array, s, f)
            .store_i64(length, f);
        let slot = s.reserve_i32_local(f);
        index.load(f);
        f.instruction(&Instruction::I32WrapI64);
        slot.store(f);
        index.load(f);
        length.load(f);
        f.instruction(&Instruction::I64LtU);
        self.open_frame(ControlFrameKind::If, f);
        // In-bounds overwrite of a present own packed slot: writable data
        // property already owned by `array`, so no prototype check is needed.
        s.array_storage_mode_is(&array, ArrayIndexedStorageMode::PackedValues, f);
        self.open_frame(ControlFrameKind::If, f);
        let values = s.reserve_gc_local(f).initialize(
            s.field(ArrayObjectSchema::VALUES)
                .read(&array, s, f)
                .reference()
                .require_non_null(f),
            f,
        );
        slot.load(f);
        s.array_type::<PackedValueTable>().length(&values, s, f);
        f.instruction(&Instruction::I32GeU);
        self.emit_branch_if_to_target(miss, f);
        let packed = s.reserve_eqref_local(f);
        s.array_type::<PackedValueTable>()
            .read(&values, slot, s, f)
            .store_eq(&packed, f);
        packed.is_null(f);
        self.emit_branch_if_to_target(miss, f);
        self.emit_pack_value_to_eqref(rhs, &packed, f);
        s.array_type::<PackedValueTable>().write(
            &values,
            slot,
            GcOperand::eq_reference(&packed),
            s,
            f,
        );
        packed.release(f);
        values.clear(f);
        self.emit_branch_to_target(done, f);
        f.instruction(&Instruction::Else);
        s.array_storage_mode_is(&array, ArrayIndexedStorageMode::PackedNumbers, f);
        rhs.tag().load(f);
        f.instruction(&Instruction::I32Const(ValueKind::Number.tag() as i32));
        f.instruction(&Instruction::I32Eq);
        f.instruction(&Instruction::I32And);
        f.instruction(&Instruction::I32Eqz);
        self.emit_branch_if_to_target(miss, f);
        let numbers = s.reserve_gc_local(f).initialize(
            s.field(ArrayObjectSchema::NUMBERS)
                .read(&array, s, f)
                .reference(),
            f,
        );
        slot.load(f);
        s.array_type::<NumberBitsI64Array>().length(&numbers, s, f);
        f.instruction(&Instruction::I32GeU);
        self.emit_branch_if_to_target(miss, f);
        let presence = s.reserve_gc_local(f).initialize(
            s.field(ArrayObjectSchema::NUMBER_PRESENT)
                .read(&array, s, f)
                .reference(),
            f,
        );
        let word = s.reserve_i32_local(f);
        let bits = s.reserve_i64_local(f);
        slot.load(f);
        f.instruction(&Instruction::I32Const(6));
        f.instruction(&Instruction::I32ShrU);
        word.store(f);
        s.array_type::<NumberPresenceU64Array>()
            .read(&presence, word, s, f)
            .store_i64(bits, f);
        s.release_i32_local(word, f);
        presence.clear(f);
        bits.load(f);
        s.release_i64_local(bits, f);
        f.instruction(&Instruction::I64Const(1));
        slot.load(f);
        f.instruction(&Instruction::I64ExtendI32U);
        f.instruction(&Instruction::I64Shl);
        f.instruction(&Instruction::I64And);
        f.instruction(&Instruction::I64Eqz);
        self.emit_branch_if_to_target(miss, f);
        s.array_type::<NumberBitsI64Array>().write(
            &numbers,
            slot,
            GcOperand::i64_local(rhs.scalar()),
            s,
            f,
        );
        numbers.clear(f);
        self.emit_branch_to_target(done, f);
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);
        f.instruction(&Instruction::Else);
        // Within-capacity dense append: index == length (already < u32::MAX),
        // COUNT == LENGTH, LENGTH_WRITABLE != 0, EXTENSIBLE != 0, and
        // protected prototype chain without indexed properties.
        index.load(f);
        length.load(f);
        f.instruction(&Instruction::I64Ne);
        s.field(ArrayObjectSchema::COUNT).read(&array, s, f);
        length.load(f);
        f.instruction(&Instruction::I64Ne);
        f.instruction(&Instruction::I32Or);
        s.field(ArrayObjectSchema::LENGTH_WRITABLE)
            .read(&array, s, f);
        f.instruction(&Instruction::I32Eqz);
        f.instruction(&Instruction::I32Or);
        self.emit_branch_if_to_target(miss, f);
        let header = s.reserve_gc_local(f).initialize(
            s.field(ArrayObjectSchema::OBJECT)
                .read(&array, s, f)
                .reference(),
            f,
        );
        s.field(OrdinaryObjectSchema::EXTENSIBLE)
            .read(&header, s, f);
        f.instruction(&Instruction::I32Eqz);
        self.emit_branch_if_to_target(miss, f);
        let prototype = s.reserve_gc_local(f).initialize(
            s.field(OrdinaryObjectSchema::PROTOTYPE)
                .read(&header, s, f)
                .reference(),
            f,
        );
        header.clear(f);
        self.emit_array_prototype_chain_without_indices_or_branch(&prototype, miss, f);
        prototype.clear(f);
        let new_length = s.reserve_i64_local(f);
        length.load(f);
        f.instruction(&Instruction::I64Const(1));
        f.instruction(&Instruction::I64Add);
        new_length.store(f);
        s.array_storage_mode_is(&array, ArrayIndexedStorageMode::PackedValues, f);
        self.open_frame(ControlFrameKind::If, f);
        let values = s.reserve_gc_local(f).initialize(
            s.field(ArrayObjectSchema::VALUES)
                .read(&array, s, f)
                .reference()
                .require_non_null(f),
            f,
        );
        slot.load(f);
        s.array_type::<PackedValueTable>().length(&values, s, f);
        f.instruction(&Instruction::I32GeU);
        self.emit_branch_if_to_target(miss, f);
        let packed = s.reserve_eqref_local(f);
        self.emit_pack_value_to_eqref(rhs, &packed, f);
        s.array_type::<PackedValueTable>().write(
            &values,
            slot,
            GcOperand::eq_reference(&packed),
            s,
            f,
        );
        packed.release(f);
        values.clear(f);
        f.instruction(&Instruction::Else);
        s.array_storage_mode_is(&array, ArrayIndexedStorageMode::PackedNumbers, f);
        rhs.tag().load(f);
        f.instruction(&Instruction::I32Const(ValueKind::Number.tag() as i32));
        f.instruction(&Instruction::I32Eq);
        f.instruction(&Instruction::I32And);
        f.instruction(&Instruction::I32Eqz);
        self.emit_branch_if_to_target(miss, f);
        let numbers = s.reserve_gc_local(f).initialize(
            s.field(ArrayObjectSchema::NUMBERS)
                .read(&array, s, f)
                .reference(),
            f,
        );
        slot.load(f);
        s.array_type::<NumberBitsI64Array>().length(&numbers, s, f);
        f.instruction(&Instruction::I32GeU);
        self.emit_branch_if_to_target(miss, f);
        let presence = s.reserve_gc_local(f).initialize(
            s.field(ArrayObjectSchema::NUMBER_PRESENT)
                .read(&array, s, f)
                .reference(),
            f,
        );
        s.array_type::<NumberBitsI64Array>().write(
            &numbers,
            slot,
            GcOperand::i64_local(rhs.scalar()),
            s,
            f,
        );
        let word = s.reserve_i32_local(f);
        let bits = s.reserve_i64_local(f);
        slot.load(f);
        f.instruction(&Instruction::I32Const(6));
        f.instruction(&Instruction::I32ShrU);
        word.store(f);
        s.array_type::<NumberPresenceU64Array>()
            .read(&presence, word, s, f)
            .store_i64(bits, f);
        bits.load(f);
        f.instruction(&Instruction::I64Const(1));
        slot.load(f);
        f.instruction(&Instruction::I64ExtendI32U);
        f.instruction(&Instruction::I64Shl);
        f.instruction(&Instruction::I64Or);
        bits.store(f);
        s.array_type::<NumberPresenceU64Array>().write(
            &presence,
            word,
            GcOperand::i64_local(bits),
            s,
            f,
        );
        s.release_i64_local(bits, f);
        s.release_i32_local(word, f);
        presence.clear(f);
        numbers.clear(f);
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);
        s.field(ArrayObjectSchema::COUNT)
            .write(&array, GcOperand::i64_local(new_length), s, f);
        s.field(ArrayObjectSchema::LENGTH)
            .write(&array, GcOperand::i64_local(new_length), s, f);
        s.release_i64_local(new_length, f);
        self.emit_branch_to_target(done, f);
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);
        s.release_i32_local(slot, f);
        s.release_i64_local(length, f);
        s.release_i64_local(index, f);
        array.clear(f);
        self.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);
    }

    /// Inline PutValue fast path for a hinted existing writable own data
    /// property on a sealed `OrdinaryObject` with `CompactDataStorage`.
    /// Branches to `done` on hit (succeeded = true) or falls through on miss
    /// (stale hint, absent key, non-writable shape, or unallocated lazy
    /// backing array) before any mutation.
    fn emit_inline_computed_compact_write(
        &mut self,
        base: &ValueLocals,
        key: &ValueLocals,
        rhs: &ValueLocals,
        done: crate::emit::ControlTarget,
        f: &mut Function,
    ) {
        let s = self.runtime_schema();
        let miss = self.open_frame(ControlFrameKind::Block, f);
        key.tag().load(f);
        f.instruction(&Instruction::I32Const(WasmRuntimeValueTag::String as i32));
        f.instruction(&Instruction::I32Ne);
        self.emit_branch_if_to_target(miss, f);
        let object = s.reserve_non_null_gc_local(f).initialize(
            base.sealed_reference_or_branch::<OrdinaryObject>(s, self.local_branch_label(miss), f),
            f,
        );
        let properties = s.reserve_non_null_gc_local(f).initialize(
            s.field(OrdinaryObjectSchema::PROPERTIES)
                .read(&object, s, f)
                .reference(),
            f,
        );
        object.clear(f);
        let storage = s.reserve_non_null_gc_local(f).initialize(
            s.emit_compact_storage_or_branch(&properties, self.local_branch_label(miss), f),
            f,
        );
        properties.clear(f);
        let shape = s.reserve_non_null_gc_local(f).initialize(
            s.field(CompactDataStorageSchema::SHAPE)
                .read(&storage, s, f)
                .reference(),
            f,
        );
        s.field(CompactDataShapeSchema::ATTRIBUTES)
            .read(&shape, s, f);
        f.instruction(&Instruction::I32Const(DescriptorMask::WRITABLE.as_i32()));
        f.instruction(&Instruction::I32And);
        f.instruction(&Instruction::I32Eqz);
        self.emit_branch_if_to_target(miss, f);
        let name = s
            .reserve_non_null_gc_local(f)
            .initialize(key.cast_reference::<StringValue>(s, f), f);
        let slot = s.reserve_i32_local(f);
        s.field(StringValueSchema::ENTRY_HINT)
            .read(&name, s, f)
            .store(slot, f);
        slot.load(f);
        f.instruction(&Instruction::I32Const(0));
        f.instruction(&Instruction::I32LtS);
        self.emit_branch_if_to_target(miss, f);
        let keys = s.reserve_non_null_gc_local(f).initialize(
            s.field(CompactDataShapeSchema::KEYS)
                .read(&shape, s, f)
                .reference(),
            f,
        );
        shape.clear(f);
        slot.load(f);
        s.array_type::<CompactShapeKeys>().length(&keys, s, f);
        f.instruction(&Instruction::I32GeU);
        self.emit_branch_if_to_target(miss, f);
        let _ = s
            .array_type::<CompactShapeKeys>()
            .read(&keys, slot, s, f)
            .reference();
        let _ = name.load(s, f);
        f.instruction(&Instruction::RefEq);
        keys.clear(f);
        name.clear(f);
        f.instruction(&Instruction::I32Eqz);
        self.emit_branch_if_to_target(miss, f);
        storage.is_subtype::<InlineCompactDataStorage>(s, f);
        self.open_frame(ControlFrameKind::If, f);
        let inline = s.reserve_non_null_gc_local(f).initialize(
            storage
                .load(s, f)
                .cast_subtype::<InlineCompactDataStorage>(s, f),
            f,
        );
        let shift = s.reserve_i32_local(f);
        slot.load(f);
        f.instruction(&Instruction::I32Const(8));
        f.instruction(&Instruction::I32Mul);
        shift.store(f);
        let tags = s.reserve_i32_local(f);
        s.field(InlineCompactDataStorageSchema::PACKED_TAGS)
            .read(&inline, s, f)
            .store(tags, f);
        tags.load(f);
        f.instruction(&Instruction::I32Const(255));
        shift.load(f);
        f.instruction(&Instruction::I32Shl);
        f.instruction(&Instruction::I32Const(-1));
        f.instruction(&Instruction::I32Xor);
        f.instruction(&Instruction::I32And);
        rhs.tag().load(f);
        f.instruction(&Instruction::I32Const(255));
        f.instruction(&Instruction::I32And);
        shift.load(f);
        f.instruction(&Instruction::I32Shl);
        f.instruction(&Instruction::I32Or);
        tags.store(f);
        s.field(InlineCompactDataStorageSchema::PACKED_TAGS).write(
            &inline,
            GcOperand::i32_local(tags),
            s,
            f,
        );
        s.release_i32_local(tags, f);
        s.release_i32_local(shift, f);
        slot.load(f);
        f.instruction(&Instruction::I32Const(2));
        f.instruction(&Instruction::I32LtU);
        f.instruction(&Instruction::If(BlockType::Empty));
        slot.load(f);
        f.instruction(&Instruction::I32Eqz);
        f.instruction(&Instruction::If(BlockType::Empty));
        s.field(InlineCompactDataStorageSchema::SCALAR0).write(
            &inline,
            GcOperand::i64_local(rhs.scalar()),
            s,
            f,
        );
        s.field(InlineCompactDataStorageSchema::REFERENCE0).write(
            &inline,
            GcOperand::eq_reference(rhs.reference()),
            s,
            f,
        );
        f.instruction(&Instruction::Else);
        s.field(InlineCompactDataStorageSchema::SCALAR1).write(
            &inline,
            GcOperand::i64_local(rhs.scalar()),
            s,
            f,
        );
        s.field(InlineCompactDataStorageSchema::REFERENCE1).write(
            &inline,
            GcOperand::eq_reference(rhs.reference()),
            s,
            f,
        );
        f.instruction(&Instruction::End);
        f.instruction(&Instruction::Else);
        slot.load(f);
        f.instruction(&Instruction::I32Const(2));
        f.instruction(&Instruction::I32Eq);
        f.instruction(&Instruction::If(BlockType::Empty));
        s.field(InlineCompactDataStorageSchema::SCALAR2).write(
            &inline,
            GcOperand::i64_local(rhs.scalar()),
            s,
            f,
        );
        s.field(InlineCompactDataStorageSchema::REFERENCE2).write(
            &inline,
            GcOperand::eq_reference(rhs.reference()),
            s,
            f,
        );
        f.instruction(&Instruction::Else);
        s.field(InlineCompactDataStorageSchema::SCALAR3).write(
            &inline,
            GcOperand::i64_local(rhs.scalar()),
            s,
            f,
        );
        s.field(InlineCompactDataStorageSchema::REFERENCE3).write(
            &inline,
            GcOperand::eq_reference(rhs.reference()),
            s,
            f,
        );
        f.instruction(&Instruction::End);
        f.instruction(&Instruction::End);
        inline.clear(f);
        self.emit_branch_to_target(done, f);
        f.instruction(&Instruction::Else);
        let array = s.reserve_non_null_gc_local(f).initialize(
            storage
                .load(s, f)
                .cast_subtype::<ArrayCompactDataStorage>(s, f),
            f,
        );
        s.field(ArrayCompactDataStorageSchema::SCALARS)
            .read(&array, s, f)
            .reference()
            .is_null(f);
        rhs.scalar().load(f);
        f.instruction(&Instruction::I64Eqz);
        f.instruction(&Instruction::I32Eqz);
        f.instruction(&Instruction::I32And);
        s.field(ArrayCompactDataStorageSchema::REFERENCES)
            .read(&array, s, f)
            .reference()
            .is_null(f);
        rhs.reference().load(f);
        f.instruction(&Instruction::RefIsNull);
        f.instruction(&Instruction::I32Eqz);
        f.instruction(&Instruction::I32And);
        f.instruction(&Instruction::I32Or);
        self.emit_branch_if_to_target(miss, f);
        let tags = s
            .field(ArrayCompactDataStorageSchema::TAGS)
            .read(&array, s, f)
            .reference();
        s.array_type::<CompactTagArray>()
            .write_top(tags, slot, GcOperand::i32_local(rhs.tag()), f);
        f.instruction(&Instruction::Block(BlockType::Empty));
        let absent = f.label_depth();
        let scalars = s
            .field(ArrayCompactDataStorageSchema::SCALARS)
            .read(&array, s, f)
            .reference()
            .non_null_or_branch(absent, f);
        s.array_type::<CompactScalarArray>().write_top(
            scalars,
            slot,
            GcOperand::i64_local(rhs.scalar()),
            f,
        );
        f.instruction(&Instruction::End);
        f.instruction(&Instruction::Block(BlockType::Empty));
        let absent = f.label_depth();
        let references = s
            .field(ArrayCompactDataStorageSchema::REFERENCES)
            .read(&array, s, f)
            .reference()
            .non_null_or_branch(absent, f);
        s.array_type::<CompactReferenceArray>().write_top(
            references,
            slot,
            GcOperand::eq_reference(rhs.reference()),
            f,
        );
        f.instruction(&Instruction::End);
        array.clear(f);
        self.emit_branch_to_target(done, f);
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);
        s.release_i32_local(slot, f);
        storage.clear(f);
        self.pop_control(ControlFrameKind::Block);
        f.instruction(&Instruction::End);
    }

    fn compile_ordinary_property_logical_assignment_to_value(
        &mut self,
        assignment: &OrdinaryPropertyLogicalAssignmentIr,
        output: &ValueLocals,
        function: &mut Function,
    ) -> Result<(), EmitError> {
        let schema = self.runtime_schema();
        let raw = self.evaluate_raw_ordinary_property_reference(assignment, function)?;
        let read_site = self
            .static_read_site_name(assignment.base_and_receiver(), assignment.referenced_name());
        let may_be_numeric_array = Self::may_be_numeric_array_reference(
            assignment.base_and_receiver(),
            assignment.referenced_name(),
        );
        let ReadOrdinaryPropertyReferenceLocals {
            reference,
            old_value,
        } = self.emit_get_value_from_raw_ordinary_property_reference(
            raw,
            read_site,
            may_be_numeric_array,
            function,
        )?;
        let rhs = schema.reserve_value_local(function);
        match assignment.op() {
            LogicalBinaryOp::And | LogicalBinaryOp::Or => {
                self.compile_truthy_tagged_i32(&old_value, function)?;
                if assignment.op() == LogicalBinaryOp::Or {
                    function.instruction(&Instruction::I32Eqz);
                }
            }
            LogicalBinaryOp::Coalesce => {
                self.compile_nullish_tagged_i32(old_value.tag(), function)?
            }
        }
        self.open_frame(ControlFrameKind::If, function);
        self.compile_expr_to_value(assignment.rhs(), &rhs, function)?;
        let site = self.planned_property_write_site(
            assignment.base_and_receiver(),
            assignment.referenced_name(),
        )?;
        self.emit_ordinary_reference_set(
            &reference,
            &rhs,
            site,
            assignment.strictness(),
            RuntimeErrorMessage::CANNOT_ASSIGN_TO_PROPERTY,
            function,
        )?;
        output.copy_from(&rhs, function);
        function.instruction(&Instruction::Else);
        output.copy_from(&old_value, function);
        self.pop_control(ControlFrameKind::If);
        function.instruction(&Instruction::End);
        rhs.clear(function);
        reference.clear(function);
        old_value.clear(function);
        Ok(())
    }

    fn compile_ordinary_property_get_capture_to_value(
        &mut self,
        capture: &OrdinaryPropertyGetCaptureIr,
        output: &ValueLocals,
        function: &mut Function,
    ) -> Result<(), EmitError> {
        let raw = self.evaluate_raw_ordinary_property_reference(capture, function)?;
        let may_be_numeric_array = Self::may_be_numeric_array_reference(
            capture.base_and_receiver(),
            capture.referenced_name(),
        );
        let ReadOrdinaryPropertyReferenceLocals {
            reference,
            old_value,
        } = self.emit_get_value_from_raw_ordinary_property_reference(
            raw,
            None,
            may_be_numeric_array,
            function,
        )?;
        for (name, value) in [
            (
                capture.receiver_storage_name(),
                &reference.base_and_receiver,
            ),
            (capture.target_storage_name(), &reference.target_object),
            (capture.key_storage_name(), reference.property_key.value()),
        ] {
            let storage = self
                .lookup_binding(name)
                .expect("Get capture owns its activation slot");
            self.write_binding_from_locals(storage, value, function);
        }
        output.copy_from(&old_value, function);
        reference.clear(function);
        old_value.clear(function);
        Ok(())
    }

    fn compile_captured_ordinary_property_write_to_value(
        &mut self,
        write: &CapturedOrdinaryPropertyWriteIr,
        output: &ValueLocals,
        function: &mut Function,
    ) -> Result<(), EmitError> {
        let schema = self.runtime_schema();
        let receiver = schema.reserve_value_local(function);
        let target = schema.reserve_value_local(function);
        let key_value = schema.reserve_value_local(function);
        for (name, value) in [
            (write.receiver_storage_name(), &receiver),
            (write.target_storage_name(), &target),
            (write.key_storage_name(), &key_value),
        ] {
            let storage = self
                .lookup_binding(name)
                .expect("captured PutValue owns its activation slot");
            self.read_binding_to_locals(storage, value, function)?;
        }
        let rhs = schema.reserve_value_local(function);
        self.compile_expr_to_value(write.rhs(), &rhs, function)?;
        // Capture stored a completed String/Symbol key. Its checked fast path
        // restores the owner without repeating any user coercion.
        let key = self.emit_value_to_property_key_locals(&key_value, function)?;
        key_value.clear(function);
        let reference = CanonicalOrdinaryPropertyReferenceLocals {
            base_and_receiver: receiver,
            target_object: target,
            property_key: key,
        };
        self.emit_ordinary_reference_set(
            &reference,
            &rhs,
            None,
            write.strictness(),
            RuntimeErrorMessage::CANNOT_ASSIGN_TO_PROPERTY,
            function,
        )?;
        output.copy_from(&rhs, function);
        reference.clear(function);
        rhs.clear(function);
        Ok(())
    }

    fn emit_result_from_read_ordinary_property_reference(
        &mut self,
        read: ReadOrdinaryPropertyReferenceLocals,
        mutation: &OrdinaryPropertyEagerCompoundAssignmentIr,
        function: &mut Function,
    ) -> Result<ReadyToWriteOrdinaryPropertyReferenceLocals, EmitError> {
        let ReadOrdinaryPropertyReferenceLocals {
            reference,
            old_value,
        } = read;
        let result = self.runtime_schema().reserve_value_local(function);
        self.push_scope();
        let (_, id) =
            self.retain_expression_operand(mutation.old_value_binding(), &old_value, function);
        let compiled = self.compile_expr_to_value(mutation.result(), &result, function);
        self.pop_scope();
        self.release_local_binding(id, function);
        compiled?;
        Ok(ReadyToWriteOrdinaryPropertyReferenceLocals {
            reference,
            old_value,
            result,
        })
    }

    fn emit_put_value_from_ready_ordinary_property_reference(
        &mut self,
        ready: ReadyToWriteOrdinaryPropertyReferenceLocals,
        site: Option<crate::gc_types::SiteRecordGlobal>,
        strictness: Strictness,
        output: &ValueLocals,
        function: &mut Function,
    ) -> Result<(), EmitError> {
        let ReadyToWriteOrdinaryPropertyReferenceLocals {
            reference,
            old_value,
            result,
        } = ready;
        self.emit_ordinary_reference_set(
            &reference,
            &result,
            site,
            strictness,
            RuntimeErrorMessage::CANNOT_ASSIGN_TO_PROPERTY,
            function,
        )?;
        output.copy_from(&result, function);
        result.clear(function);
        reference.clear(function);
        old_value.clear(function);
        Ok(())
    }

    fn compile_ordinary_property_eager_compound_assignment_to_value(
        &mut self,
        mutation: &OrdinaryPropertyEagerCompoundAssignmentIr,
        output: &ValueLocals,
        function: &mut Function,
    ) -> Result<(), EmitError> {
        let site = self.planned_property_write_site(
            mutation.base_and_receiver(),
            mutation.referenced_name(),
        )?;
        let raw = self.evaluate_raw_ordinary_property_reference(mutation, function)?;
        let read_site =
            self.static_read_site_name(mutation.base_and_receiver(), mutation.referenced_name());
        let may_be_numeric_array = Self::may_be_numeric_array_reference(
            mutation.base_and_receiver(),
            mutation.referenced_name(),
        );
        let read = self.emit_get_value_from_raw_ordinary_property_reference(
            raw,
            read_site,
            may_be_numeric_array,
            function,
        )?;
        let ready =
            self.emit_result_from_read_ordinary_property_reference(read, mutation, function)?;
        self.emit_put_value_from_ready_ordinary_property_reference(
            ready,
            site,
            mutation.strictness(),
            output,
            function,
        )
    }

    fn emit_numeric_reference_old_value(
        &mut self,
        value_kind: NumericUpdateValueKind,
        old: &ValueLocals,
        function: &mut Function,
    ) -> Result<(), EmitError> {
        let schema = self.runtime_schema();
        match value_kind {
            NumericUpdateValueKind::BigInt => {}
            NumericUpdateValueKind::Dynamic | NumericUpdateValueKind::Number => {
                // The IR Number kind also admits primitives needing ToNumber.
                // Only the acquired runtime tag proves that the saved old value
                // is already numeric; retaining it also preserves postfix -0.
                old.tag().load(function);
                function.instruction(&Instruction::I32Const(WasmRuntimeValueTag::Number as i32));
                function.instruction(&Instruction::I32Ne);
                self.open_frame(ControlFrameKind::If, function);
                let pending = schema.reserve_completion(function);
                pending.initialize(function);
                match value_kind {
                    NumericUpdateValueKind::Dynamic => {
                        self.emit_value_to_numeric_locals(old, &pending, function)?
                    }
                    NumericUpdateValueKind::Number => {
                        self.emit_value_to_number_payload(old, &pending, function)?
                    }
                    NumericUpdateValueKind::BigInt => unreachable!("handled without conversion"),
                }
                self.completion().copy_from(&pending, function);
                self.emit_propagate_current_throw_if_needed(function);
                old.copy_from(pending.value(), function);
                pending.clear(function);
                self.pop_control(ControlFrameKind::If);
                function.instruction(&Instruction::End);
            }
        }
        Ok(())
    }

    fn emit_get_numeric_value_from_raw_ordinary_property_reference(
        &mut self,
        raw: EvaluatedRawOrdinaryPropertyReferenceLocals,
        read_site: Option<(&TypedExpr, &str)>,
        may_be_numeric_array: bool,
        value_kind: NumericUpdateValueKind,
        function: &mut Function,
    ) -> Result<ReadOrdinaryPropertyNumericUpdateLocals, EmitError> {
        let ReadOrdinaryPropertyReferenceLocals {
            reference,
            old_value,
        } = self.emit_get_value_from_raw_ordinary_property_reference(
            raw,
            read_site,
            may_be_numeric_array,
            function,
        )?;
        self.emit_numeric_reference_old_value(value_kind, &old_value, function)?;
        Ok(ReadOrdinaryPropertyNumericUpdateLocals {
            reference,
            old_value,
        })
    }

    fn emit_numeric_update_from_read_ordinary_property_reference(
        &mut self,
        read: ReadOrdinaryPropertyNumericUpdateLocals,
        update: &OrdinaryPropertyNumericUpdateIr,
        function: &mut Function,
    ) -> Result<ReadyToWriteOrdinaryPropertyNumericUpdateLocals, EmitError> {
        let ReadOrdinaryPropertyNumericUpdateLocals {
            reference,
            old_value,
        } = read;
        let new_value = self.runtime_schema().reserve_value_local(function);
        self.emit_numeric_update_to_locals(
            update.op(),
            update.value_kind(),
            &old_value,
            &new_value,
            function,
        )?;
        Ok(ReadyToWriteOrdinaryPropertyNumericUpdateLocals {
            reference,
            old_value,
            new_value,
        })
    }

    fn emit_put_value_from_ready_ordinary_property_numeric_update(
        &mut self,
        ready: ReadyToWriteOrdinaryPropertyNumericUpdateLocals,
        update: &OrdinaryPropertyNumericUpdateIr,
        output: &ValueLocals,
        function: &mut Function,
    ) -> Result<(), EmitError> {
        let ReadyToWriteOrdinaryPropertyNumericUpdateLocals {
            reference,
            old_value,
            new_value,
        } = ready;
        let site =
            self.planned_property_write_site(update.base_and_receiver(), update.referenced_name())?;
        self.emit_ordinary_reference_set(
            &reference,
            &new_value,
            site,
            update.strictness(),
            RuntimeErrorMessage::CANNOT_ASSIGN_TO_PROPERTY,
            function,
        )?;
        output.copy_from(
            match update.return_mode() {
                UpdateReturnMode::Prefix => &new_value,
                UpdateReturnMode::Postfix => &old_value,
            },
            function,
        );
        new_value.clear(function);
        reference.clear(function);
        old_value.clear(function);
        Ok(())
    }

    fn compile_ordinary_property_numeric_update_to_value(
        &mut self,
        update: &OrdinaryPropertyNumericUpdateIr,
        output: &ValueLocals,
        function: &mut Function,
    ) -> Result<(), EmitError> {
        let raw = self.evaluate_raw_ordinary_property_reference(update, function)?;
        let read_site =
            self.static_read_site_name(update.base_and_receiver(), update.referenced_name());
        let may_be_numeric_array = Self::may_be_numeric_array_reference(
            update.base_and_receiver(),
            update.referenced_name(),
        );
        let read = self.emit_get_numeric_value_from_raw_ordinary_property_reference(
            raw,
            read_site,
            may_be_numeric_array,
            update.value_kind(),
            function,
        )?;
        let ready =
            self.emit_numeric_update_from_read_ordinary_property_reference(read, update, function)?;
        self.emit_put_value_from_ready_ordinary_property_numeric_update(
            ready, update, output, function,
        )
    }

    /// The sole expression publisher carries all three value words. A static
    /// IR kind never replaces an acquired callback's actual reference or tag.
    pub(crate) fn compile_expr_to_value(
        &mut self,
        expr: &TypedExpr,
        output: &ValueLocals,
        function: &mut Function,
    ) -> Result<(), EmitError> {
        if self.compile_projected_arguments_read(expr, output, function)? {
            return Ok(());
        }
        let schema = self.runtime_schema();
        match &expr.expr {
            ExprIr::ForeignCall(call) => self.emit_foreign_call(call, output, function)?,
            ExprIr::DynamicImport {
                specifier,
                options,
                referrer,
                phase,
            } => self.emit_dynamic_import(
                *referrer,
                *phase,
                specifier,
                options.as_deref(),
                output,
                function,
            )?,
            ExprIr::ImportMeta { module } => self.emit_import_meta(*module, output, function)?,
            ExprIr::ModuleNamespace { mode, exports } => {
                self.emit_module_namespace(*mode, exports, output, function)?
            }
            ExprIr::ModuleEntryEvaluation(entry) => {
                self.emit_module_entry_evaluation(entry, output, function)?
            }
            ExprIr::ModuleExecutionGraph(graph) => {
                self.emit_module_execution_graph(graph, output, function)?
            }
            ExprIr::ModuleBindingRead(target) => {
                self.emit_module_binding_read(target, output, function)?
            }
            ExprIr::JsonModuleValue(plan) => self.emit_json_module_value(plan, output, function)?,
            ExprIr::BytesModuleValue(plan) => {
                self.emit_bytes_module_value(plan, output, function)?
            }
            ExprIr::ModuleEvaluate(plan) => self.emit_module_evaluate(plan, output, function)?,
            ExprIr::ModuleHasAsyncDependencies(plan) => {
                self.emit_module_has_async_dependencies(plan, output, function)?
            }
            ExprIr::ModuleDeferredImportEvaluate(plan) => {
                self.emit_module_deferred_import_evaluate(plan, output, function)?
            }
            ExprIr::DeferredModuleEvaluate(plan) => {
                self.emit_deferred_module_evaluate(plan, output, function)?
            }
            ExprIr::ModuleNamespacePublish {
                module,
                mode,
                namespace,
            } => {
                self.emit_module_namespace_publish(*module, *mode, namespace, function)?;
                output.set_undefined(function);
            }
            ExprIr::Undefined | ExprIr::ArrayHole => output.set_undefined(function),
            ExprIr::Null => output.set_scalar(ScalarValue::Null, function),
            ExprIr::Boolean(value) => output.set_scalar(ScalarValue::Boolean(*value), function),
            ExprIr::Number(bits) => {
                output.set_scalar(ScalarValue::NumberBits(*bits as i64), function)
            }
            ExprIr::BigInt(value) => self.compile_bigint_literal_to_value(value, output, function),
            ExprIr::WellKnownSymbol(symbol) => {
                let symbol = schema.reserve_gc_local(function).initialize(
                    self.emit_well_known_symbol_reference(*symbol, function)?,
                    function,
                );
                output.set_reference(&symbol, schema, function);
                symbol.clear(function);
            }
            ExprIr::Symbol { description } => {
                let description_slot = schema.reserve_gc_local::<StringValue, Nullable>(function);
                let description_root = match description {
                    None => description_slot.initialize_null(schema, function),
                    Some(description) => {
                        let value = schema.reserve_value_local(function);
                        self.compile_expr_to_value(description, &value, function)?;
                        let root = description_slot.initialize(
                            value
                                .cast_reference::<StringValue>(schema, function)
                                .nullable(),
                            function,
                        );
                        value.clear(function);
                        root
                    }
                };
                let symbol = schema
                    .reserve_gc_local::<crate::gc_types::SymbolValue, NonNullable>(function)
                    .initialize(
                        schema
                            .struct_type::<crate::gc_types::SymbolValue>()
                            .construct(
                                (
                                    GcOperand::reference(&description_root, schema),
                                    GcOperand::null(schema),
                                    GcOperand::i64(0),
                                ),
                                function,
                            ),
                        function,
                    );
                output.set_reference(&symbol, schema, function);
                symbol.clear(function);
                description_root.clear(function);
            }
            ExprIr::String(value) => {
                let text = schema
                    .reserve_gc_local::<StringValue, NonNullable>(function)
                    .initialize(
                        self.emit_interned_string_reference(value, function)?,
                        function,
                    );
                output.set_reference(&text, schema, function);
                text.clear(function);
            }
            ExprIr::TemplateObject(template) => {
                let array = schema
                    .reserve_gc_local::<crate::gc_types::ArrayObject, NonNullable>(function)
                    .initialize(self.emit_template_object(template, function)?, function);
                output.set_reference(&array, schema, function);
                array.clear(function);
            }
            ExprIr::RegExpLiteral {
                source,
                flags,
                static_compilation,
            } => match static_compilation {
                Some(StaticRegExpCompilation::Program(program)) => {
                    self.compile_regexp_literal_to_value(source, flags, program, output, function)?
                }
                Some(compilation @ StaticRegExpCompilation::InvalidSyntax { .. }) => self
                    .emit_expression_native_error(
                        NativeErrorKind::SyntaxError,
                        self.strings.source_runtime_error_message(
                            SourceRuntimeErrorMessage::RegExp(compilation),
                        )?,
                        function,
                    )?,
                None => {
                    self.emit_reject_runtime_semantics(
                        scriptw_ir::RuntimeSemanticRejection::Gap(
                            scriptw_ir::RuntimeSemanticGap::RegExpRuntimePatternCompilation,
                        ),
                        function,
                    );
                    output.set_undefined(function);
                }
            },
            ExprIr::FunctionValue(id)
            | ExprIr::ClassFieldNamedFunctionValue {
                function_id: id, ..
            } => {
                let meta = self.functions.get(id).cloned().ok_or_else(|| {
                    EmitError::unsupported(format!("unknown compiled function `{id}`"))
                })?;
                if let Some(slot) = meta.standard_builtin.and_then(|builtin| {
                    crate::module::standard_builtin_constructor_realm_slot(builtin).or_else(|| {
                        crate::heap::DemandCallable::from_builtin(builtin)
                            .map(crate::heap::DemandCallable::slot)
                    })
                }) {
                    // Trusted references to these native identities use the
                    // Realm's canonical slot independently of public properties.
                    let realm = self.load_current_realm(function);
                    self.emit_load_non_array_realm_intrinsic(&realm, slot, output, function);
                    realm.clear(function);
                } else {
                    let callable = schema
                        .reserve_gc_local::<crate::gc_types::FunctionObject, NonNullable>(function)
                        .initialize(self.emit_function_value_payload(&meta, function)?, function);
                    if let ExprIr::ClassFieldNamedFunctionValue { name, .. } = &expr.expr {
                        self.emit_class_field_function_name(&callable, name, function)?;
                    }
                    output.set_reference(&callable, schema, function);
                    callable.clear(function);
                }
            }
            ExprIr::This => self.compile_this_to_locals(output, function)?,
            ExprIr::ExecutionGlobalObject => {
                self.emit_execution_global_object_to_locals(output, function);
            }
            ExprIr::Arguments => {
                let storage = self
                    .lookup_binding(LEXICAL_ARGUMENTS_NAME)
                    .ok_or_else(|| EmitError::unsupported("missing arguments binding"))?;
                self.read_binding_to_locals(storage, output, function)?;
            }
            ExprIr::ObjectLiteral(properties) => {
                self.compile_object_literal_payload(properties, output, function)?
            }
            ExprIr::ObjectPropertyDefinition(definition) => {
                self.compile_object_property_definition_payload(definition, output, function)?
            }
            ExprIr::ArrayLiteral(elements) => {
                self.compile_array_literal_payload(elements, output, function)?
            }
            ExprIr::ArrayAccumulation(accumulation) => {
                self.compile_array_accumulation_payload(accumulation, output, function)?
            }
            ExprIr::Identifier(name) => self.compile_identifier_to_value(name, output, function)?,
            ExprIr::GlobalPropertyRead { name } => self.emit_global_property_read(
                name,
                crate::environments::environment_reference::EnvironmentIdentifierRead::Value,
                output,
                function,
            )?,
            ExprIr::GlobalIdentifierRead { name } => self.emit_global_identifier_read(
                name,
                crate::environments::environment_reference::EnvironmentIdentifierRead::Value,
                output,
                function,
            )?,
            ExprIr::AssignIdentifier { name, value } => {
                if self.is_script_global_binding(name) && self.lookup_binding(name).is_none() {
                    self.compile_global_identifier_assignment_to_value(
                        name,
                        value,
                        if self.is_current_function_strict() {
                            Strictness::Strict
                        } else {
                            Strictness::Sloppy
                        },
                        output,
                        function,
                    )?;
                } else {
                    let rhs = schema.reserve_value_local(function);
                    self.compile_expr_to_value(value, &rhs, function)?;
                    let storage = self.lookup_binding(name).ok_or_else(|| {
                        EmitError::unsupported(format!("unbound identifier `{name}`"))
                    })?;
                    self.write_binding_from_locals_checked(storage, &rhs, function)?;
                    self.mirror_binding_to_global_object(name, storage, function)?;
                    output.copy_from(&rhs, function);
                    rhs.clear(function);
                }
            }
            ExprIr::GlobalPropertyWrite {
                name,
                value,
                strictness,
                ..
            } => {
                self.compile_global_identifier_assignment_to_value(
                    name,
                    value,
                    *strictness,
                    output,
                    function,
                )?;
            }
            ExprIr::PropertyWrite {
                target,
                key,
                value,
                strictness,
            } => {
                self.with_reference_strictness(*strictness, function, |emitter, function| {
                    emitter.compile_property_write_to_locals(target, key, value, output, function)
                })?;
            }
            ExprIr::OrdinaryPropertyAssignment(assignment) => {
                self.compile_ordinary_property_assignment_to_value(assignment, output, function)?
            }
            ExprIr::OrdinaryPropertyLogicalAssignment(assignment) => self
                .compile_ordinary_property_logical_assignment_to_value(
                    assignment, output, function,
                )?,
            ExprIr::OrdinaryPropertyGetCapture(capture) => {
                self.compile_ordinary_property_get_capture_to_value(capture, output, function)?
            }
            ExprIr::CapturedOrdinaryPropertyWrite(write) => {
                self.compile_captured_ordinary_property_write_to_value(write, output, function)?
            }
            ExprIr::OrdinaryPropertyNumericUpdate(update) => {
                self.compile_ordinary_property_numeric_update_to_value(update, output, function)?
            }
            ExprIr::OrdinaryPropertyEagerCompoundAssignment(mutation) => self
                .compile_ordinary_property_eager_compound_assignment_to_value(
                    mutation, output, function,
                )?,
            ExprIr::UpdateIdentifier {
                name,
                op,
                return_mode,
                value_kind,
            } => {
                let storage = self.lookup_binding(name).ok_or_else(|| {
                    EmitError::unsupported(format!("unbound identifier `{name}`"))
                })?;
                let old = schema.reserve_value_local(function);
                let new = schema.reserve_value_local(function);
                match storage {
                    BindingStorage::EnvSlot { slot, hops } => {
                        let cell = self.emit_binding_cell_local(slot, hops, function);
                        self.read_resolved_env_cell_to_locals(&cell, slot, hops, &old, function)?;
                        self.emit_numeric_reference_old_value(*value_kind, &old, function)?;
                        self.emit_numeric_update_to_locals(*op, *value_kind, &old, &new, function)?;
                        self.write_resolved_env_cell_checked(
                            &cell, slot, hops, true, &new, function,
                        )?;
                        cell.clear(function);
                    }
                    BindingStorage::Local(_) => {
                        self.read_binding_to_locals(storage, &old, function)?;
                        self.emit_numeric_reference_old_value(*value_kind, &old, function)?;
                        self.emit_numeric_update_to_locals(*op, *value_kind, &old, &new, function)?;
                        self.write_binding_from_locals_checked(storage, &new, function)?;
                    }
                }
                self.mirror_binding_to_global_object(name, storage, function)?;
                output.copy_from(
                    match return_mode {
                        UpdateReturnMode::Prefix => &new,
                        UpdateReturnMode::Postfix => &old,
                    },
                    function,
                );
                new.clear(function);
                old.clear(function);
            }
            ExprIr::CompoundAssignIdentifier { name, op, value } => {
                let storage = self.lookup_binding(name).ok_or_else(|| {
                    EmitError::unsupported(format!("unbound identifier `{name}`"))
                })?;
                let old = schema.reserve_value_local(function);
                let result = schema.reserve_value_local(function);
                match storage {
                    BindingStorage::EnvSlot { slot, hops } => {
                        let cell = self.emit_binding_cell_local(slot, hops, function);
                        self.read_resolved_env_cell_to_locals(&cell, slot, hops, &old, function)?;
                        self.compile_retained_compound_result(*op, &old, value, &result, function)?;
                        self.write_resolved_env_cell_checked(
                            &cell, slot, hops, true, &result, function,
                        )?;
                        cell.clear(function);
                    }
                    BindingStorage::Local(_) => {
                        self.read_binding_to_locals(storage, &old, function)?;
                        self.compile_retained_compound_result(*op, &old, value, &result, function)?;
                        self.write_binding_from_locals_checked(storage, &result, function)?;
                    }
                }
                self.mirror_binding_to_global_object(name, storage, function)?;
                output.copy_from(&result, function);
                result.clear(function);
                old.clear(function);
            }
            ExprIr::EnvironmentIdentifier(identifier) => self
                .compile_environment_identifier_to_value(
                    identifier,
                    &crate::functions::CallContinuation::Continue,
                    output,
                    function,
                )?,
            ExprIr::UnaryPlus { expr } => {
                if expr.kind == ValueKind::Number {
                    self.compile_expr_to_value(expr, output, function)?;
                } else {
                    let value = schema.reserve_value_local(function);
                    let pending = schema.reserve_completion(function);
                    pending.initialize(function);
                    self.compile_expr_to_value(expr, &value, function)?;
                    self.emit_value_to_number_payload(&value, &pending, function)?;
                    self.completion().copy_from(&pending, function);
                    self.emit_propagate_current_throw_if_needed(function);
                    output.copy_from(pending.value(), function);
                    pending.clear(function);
                    value.clear(function);
                }
            }
            ExprIr::UnaryMinusNumeric { expr } => {
                self.compile_unary_minus_numeric_to_locals(expr, output, function)?
            }
            ExprIr::UnaryBitwiseNumeric { op, expr } => {
                self.compile_unary_bitwise_numeric_to_locals(*op, expr, output, function)?
            }
            ExprIr::Void { expr: operand } | ExprIr::DeleteValue { expr: operand } => {
                let value = schema.reserve_value_local(function);
                self.compile_expr_to_value(operand, &value, function)?;
                value.clear(function);
                output.set_scalar(
                    if matches!(&expr.expr, ExprIr::DeleteValue { .. }) {
                        ScalarValue::Boolean(true)
                    } else {
                        ScalarValue::Undefined
                    },
                    function,
                );
            }
            ExprIr::DeleteIdentifier { .. } => {
                output.set_scalar(ScalarValue::Boolean(false), function)
            }
            ExprIr::DeleteGlobalProperty { name, strictness } => {
                let deleted = schema.reserve_i32_local(function);
                self.emit_global_identifier_delete(name, deleted, *strictness, function)?;
                output.set_boolean(deleted, function);
                schema.release_i32_local(deleted, function);
            }
            ExprIr::DeleteOptionalPropertyChain(delete) => {
                self.compile_delete_optional_property_chain_to_value(delete, output, function)?;
            }
            ExprIr::DeleteProperty {
                target,
                key,
                strictness,
            } => {
                let deleted = schema.reserve_i32_local(function);
                self.compile_delete_property_i32(target, key, *strictness, function)?;
                deleted.store(function);
                output.set_boolean(deleted, function);
                schema.release_i32_local(deleted, function);
            }
            ExprIr::TypeOf { expr } => self.compile_typeof_payload(expr, output, function)?,
            ExprIr::TypeOfUnresolvedIdentifier { name } => {
                let value = schema.reserve_value_local(function);
                self.emit_global_identifier_read(
                    name,
                    crate::environments::environment_reference::EnvironmentIdentifierRead::Typeof,
                    &value,
                    function,
                )?;
                self.emit_typeof_value(&value, output, function)?;
                value.clear(function);
            }
            ExprIr::NewTarget => self.compile_new_target_to_locals(output, function)?,
            ExprIr::LogicalNot { expr } => {
                let result = schema.reserve_i32_local(function);
                self.compile_truthy_i32(expr, function)?;
                function.instruction(&Instruction::I32Eqz);
                result.store(function);
                output.set_boolean(result, function);
                schema.release_i32_local(result, function);
            }
            ExprIr::SpecOperation {
                operation,
                operands,
            } => {
                if let (SpecOperationIr::GetV, [target, key]) = (operation, operands.as_slice()) {
                    if is_zero_property_key(key) {
                        let key = PropertyKeyIr::StringExpr(Box::new(key.clone()));
                        if self.try_compile_split_prefix(target, &key, output, function)? {
                            return Ok(());
                        }
                    }
                }
                self.compile_spec_operation_to_locals(*operation, operands, output, function)?;
            }
            ExprIr::BinaryNumber { op, lhs, rhs } => {
                if expr.kind == ValueKind::BigInt {
                    self.compile_bigint_arithmetic_to_locals(
                        BigIntHelperOp::from_arithmetic(*op),
                        lhs,
                        rhs,
                        output,
                        function,
                    )?;
                } else {
                    self.compile_binary_number_to_value(*op, lhs, rhs, output, function)?;
                }
            }
            ExprIr::CoerciveBinaryNumber { op, lhs, rhs } => {
                self.compile_coercive_binary_number_to_locals(*op, lhs, rhs, output, function)?
            }
            ExprIr::BitwiseNumeric { op, lhs, rhs } => {
                self.compile_bitwise_numeric_to_locals(*op, lhs, rhs, output, function)?
            }
            ExprIr::StringFromCharCode { code } => {
                self.compile_string_from_char_code_to_value(code, output, function)?
            }
            ExprIr::CoerciveAdd { lhs, rhs } => {
                return self.compile_add_expression(lhs, rhs, output, function);
            }
            ExprIr::StringConcat { lhs, rhs } => {
                return self.compile_string_concat_payload(lhs, rhs, output, function);
            }
            ExprIr::CompareNumber { op, lhs, rhs } => {
                let result = schema.reserve_i32_local(function);
                self.compile_number_comparison_i32(*op, lhs, rhs, function)?;
                result.store(function);
                output.set_boolean(result, function);
                schema.release_i32_local(result, function);
            }
            ExprIr::CompareValue { op, lhs, rhs } => {
                let result = schema.reserve_i32_local(function);
                self.compile_compare_value_i32(*op, lhs, rhs, function)?;
                result.store(function);
                output.set_boolean(result, function);
                schema.release_i32_local(result, function);
            }
            ExprIr::StrictEquality { op, lhs, rhs } => {
                let result = schema.reserve_i32_local(function);
                self.compile_strict_equality_i32(lhs, rhs, function)?;
                if *op == EqualityBinaryOp::StrictNotEqual {
                    function.instruction(&Instruction::I32Eqz);
                }
                result.store(function);
                output.set_boolean(result, function);
                schema.release_i32_local(result, function);
            }
            ExprIr::LooseEquality { op, lhs, rhs } => {
                let result = schema.reserve_i32_local(function);
                self.compile_loose_equality_i32(lhs, rhs, function)?;
                if *op == EqualityBinaryOp::LooseNotEqual {
                    function.instruction(&Instruction::I32Eqz);
                }
                result.store(function);
                output.set_boolean(result, function);
                schema.release_i32_local(result, function);
            }
            ExprIr::LogicalShortCircuit { op, lhs, rhs } => {
                let left = schema.reserve_value_local(function);
                self.compile_expr_to_value(lhs, &left, function)?;
                match op {
                    LogicalBinaryOp::And | LogicalBinaryOp::Or => {
                        self.compile_truthy_tagged_i32(&left, function)?;
                        if *op == LogicalBinaryOp::Or {
                            function.instruction(&Instruction::I32Eqz);
                        }
                    }
                    LogicalBinaryOp::Coalesce => {
                        self.compile_nullish_tagged_i32(left.tag(), function)?
                    }
                }
                self.open_frame(ControlFrameKind::If, function);
                self.compile_expr_to_value(rhs, output, function)?;
                function.instruction(&Instruction::Else);
                output.copy_from(&left, function);
                self.pop_control(ControlFrameKind::If);
                function.instruction(&Instruction::End);
                left.clear(function);
            }
            ExprIr::Conditional {
                condition,
                then_expr,
                else_expr,
            } => {
                self.compile_truthy_i32(condition, function)?;
                self.open_frame(ControlFrameKind::If, function);
                self.compile_expr_to_value(then_expr, output, function)?;
                function.instruction(&Instruction::Else);
                self.compile_expr_to_value(else_expr, output, function)?;
                self.pop_control(ControlFrameKind::If);
                function.instruction(&Instruction::End);
            }
            ExprIr::Comma { lhs, rhs } => {
                let value = schema.reserve_value_local(function);
                self.compile_expr_to_value(lhs, &value, function)?;
                value.clear(function);
                self.compile_expr_to_value(rhs, output, function)?;
            }
            ExprIr::MaterializeBinding { name, value, body } => {
                self.compile_materialized_binding_to_value(name, value, body, output, function)?
            }
            ExprIr::ArrayDestructure {
                value,
                pattern,
                evaluation,
            } => self.compile_array_destructure_to_locals(
                value,
                pattern,
                *evaluation,
                output,
                function,
            )?,
            ExprIr::ObjectDestructure { value, pattern } => {
                self.compile_object_destructure_to_locals(value, pattern, output, function)?
            }
            ExprIr::ObjectDestructuringOperation(operation) => {
                self.compile_object_destructuring_operation_to_value(operation, output, function)?
            }
            ExprIr::CallNamed { name, args } => self.emit_call(
                name,
                args,
                &crate::functions::CallContinuation::Continue,
                output,
                function,
            )?,
            ExprIr::CaptureOptionalCallReference(capture) => {
                let ExprIr::OptionalPropertyChain { target, chain } =
                    &capture.chain_expression().expr
                else {
                    unreachable!("private optional Reference constructor owns the chain")
                };
                self.compile_optional_property_chain_to_value(
                    target,
                    chain,
                    Some(capture.receiver()),
                    &crate::functions::CallContinuation::Continue,
                    output,
                    function,
                )?;
            }
            ExprIr::CaptureArgumentList(_) => {
                return Err(EmitError::unsupported(
                    "compiler invariant: argument-list capture requires its paired lexical publication",
                ));
            }
            ExprIr::SpreadArgument(_) | ExprIr::CapturedArgumentList(_) => {
                return Err(EmitError::unsupported("spread argument outside call"));
            }
            ExprIr::AssertSameValue {
                actual, expected, ..
            } => {
                self.emit_assert_same_value(
                    actual,
                    expected,
                    self.strings.source_runtime_error_message(
                        SourceRuntimeErrorMessage::Expression(expr),
                    )?,
                    function,
                )?;
                output.set_undefined(function);
            }
            ExprIr::RuntimeThrow { name, .. } => {
                self.emit_expression_native_error(
                    *name,
                    self.strings.source_runtime_error_message(
                        SourceRuntimeErrorMessage::Expression(expr),
                    )?,
                    function,
                )?;
            }
            ExprIr::CallIndirect {
                direct_eval,
                callee,
                this_arg,
                args,
                static_regexp_compilation,
            } => self.emit_indirect_call(
                callee,
                this_arg.as_deref(),
                args,
                static_regexp_compilation.as_ref(),
                direct_eval.as_ref(),
                &crate::functions::CallContinuation::Continue,
                output,
                function,
            )?,
            ExprIr::GuardedInlineCall(inline) => self.emit_guarded_inline_call(
                inline,
                &crate::functions::CallContinuation::Continue,
                output,
                function,
            )?,
            ExprIr::JsonStringifyPlainObject(json) => self.emit_json_stringify_plain_object(
                json,
                &crate::functions::CallContinuation::Continue,
                output,
                function,
            )?,
            ExprIr::ConstantTableLookup(lookup) => self.emit_constant_table_lookup(
                lookup,
                &crate::functions::CallContinuation::Continue,
                output,
                function,
            )?,
            ExprIr::Construct {
                callee,
                args,
                static_regexp_compilation,
            } => self.emit_construct(
                callee,
                args,
                static_regexp_compilation.as_ref(),
                output,
                function,
            )?,
            ExprIr::ClassDefinition(class) => {
                self.compile_class_definition_payload(class, output, function)?
            }
            ExprIr::CallMethod {
                receiver,
                key,
                args,
            } => self.emit_method_call(
                receiver,
                key,
                args,
                &crate::functions::CallContinuation::Continue,
                output,
                function,
            )?,
            ExprIr::InstanceOf { lhs, rhs } | ExprIr::In { lhs, rhs } => {
                let result = schema.reserve_i32_local(function);
                if matches!(&expr.expr, ExprIr::InstanceOf { .. }) {
                    self.emit_instanceof_i32(lhs, rhs, function)?;
                } else {
                    self.emit_in_i32(lhs, rhs, function)?;
                }
                result.store(function);
                output.set_boolean(result, function);
                schema.release_i32_local(result, function);
            }
            ExprIr::PropertyRead { target, key } => {
                if !self.try_compile_split_prefix(target, key, output, function)? {
                    self.compile_property_read_to_locals(target, key, output, function)?;
                }
            }
            ExprIr::OptionalPropertyChain { target, chain } => self
                .compile_optional_property_chain_to_value(
                    target,
                    chain,
                    None,
                    &crate::functions::CallContinuation::Continue,
                    output,
                    function,
                )?,
            ExprIr::SuperConstruct { args } => {
                let constructor = schema.reserve_value_local(function);
                let new_target = schema.reserve_value_local(function);
                self.emit_prepare_super_construct_to_locals(&new_target, &constructor, function)?;
                let arguments = self.emit_call_args_vector(args, function)?;
                self.emit_super_construct_with_prepared_arg_vector(
                    &constructor,
                    &new_target,
                    &arguments,
                    output,
                    function,
                )?;
                arguments.clear(function);
                new_target.clear(function);
                constructor.clear(function);
            }
            ExprIr::SuperNewTarget => {
                self.emit_get_derived_new_target_to_locals(output, function)?;
            }
            ExprIr::SuperConstructor => {
                self.emit_get_super_constructor_to_locals(output, function)?;
            }
            ExprIr::PreparedSuperConstruct(prepared) => {
                let constructor = schema.reserve_value_local(function);
                let new_target = schema.reserve_value_local(function);
                self.compile_expr_to_value(prepared.constructor(), &constructor, function)?;
                self.compile_expr_to_value(prepared.new_target(), &new_target, function)?;
                let arguments = self.emit_call_args_vector(prepared.arguments(), function)?;
                self.emit_super_construct_with_prepared_arg_vector(
                    &constructor,
                    &new_target,
                    &arguments,
                    output,
                    function,
                )?;
                arguments.clear(function);
                new_target.clear(function);
                constructor.clear(function);
            }
            ExprIr::SuperPropertyRead { key, receiver } => {
                self.compile_super_property_read_to_value(key, receiver, output, function)?
            }
            ExprIr::SuperPropertyWrite {
                key,
                receiver,
                value,
                strictness,
            } => self.compile_super_property_write_to_value(
                key,
                receiver,
                value,
                *strictness,
                output,
                function,
            )?,
            ExprIr::SuperPropertyMutation(mutation) => {
                self.compile_super_property_mutation_to_value(mutation, output, function)?
            }
            ExprIr::PrivateRead {
                target,
                private_name_id,
            } => self.compile_private_read_to_locals(target, *private_name_id, output, function)?,
            ExprIr::PrivateWrite {
                target,
                private_name_id,
                value,
            } => self.compile_private_write_to_locals(
                target,
                *private_name_id,
                value,
                output,
                function,
            )?,
            ExprIr::PrivateIn {
                private_name_id,
                rhs,
            } => {
                let value = schema.reserve_value_local(function);
                let result = schema.reserve_i32_local(function);
                self.compile_expr_to_value(rhs, &value, function)?;
                self.emit_is_heap_object_like_tag_i32(value.tag(), function);
                self.open_frame(ControlFrameKind::If, function);
                let token = self.emit_private_name_token_to_local(*private_name_id, function)?;
                self.emit_private_brand_has_i32(&value, &token, result, function);
                token.clear(function);
                function.instruction(&Instruction::Else);
                self.emit_expression_native_error(
                    NativeErrorKind::TypeError,
                    RuntimeErrorMessage::RIGHT_HAND_SIDE_OF_PRIVATE_IN_IS_NOT_AN_OBJECT,
                    function,
                )?;
                self.pop_control(ControlFrameKind::If);
                function.instruction(&Instruction::End);
                output.set_boolean(result, function);
                schema.release_i32_local(result, function);
                value.clear(function);
            }
        }
        self.emit_propagate_current_throw_if_needed(function);
        Ok(())
    }

    fn compile_identifier_to_value(
        &mut self,
        name: &str,
        output: &ValueLocals,
        function: &mut Function,
    ) -> Result<(), EmitError> {
        if name == LEXICAL_THIS_NAME {
            return self.compile_this_to_locals(output, function);
        }
        // An Identifier carries an already resolved storage name. A source
        // parameter/capture named like a public global or host function wins;
        // compiler-owned global objects have their own expression variant.
        if let Some(storage) = self.lookup_binding(name) {
            return self.read_binding_to_locals(storage, output, function);
        }
        if self.should_read_script_global_property(name)
            || (self.is_script_global_binding(name) && self.lookup_binding(name).is_none())
        {
            return self.emit_global_property_read(
                name,
                crate::environments::environment_reference::EnvironmentIdentifierRead::Value,
                output,
                function,
            );
        }
        if let Some(host) = self.compiled_host_builtin_by_name(name) {
            let schema = self.runtime_schema();
            let meta = self
                .functions
                .get(&host.function_id())
                .cloned()
                .ok_or_else(|| {
                    EmitError::unsupported(format!("unknown host function `{}`", host.as_str()))
                })?;
            let callable = schema
                .reserve_gc_local::<crate::gc_types::FunctionObject, NonNullable>(function)
                .initialize(self.emit_function_value_payload(&meta, function)?, function);
            output.set_reference(&callable, schema, function);
            callable.clear(function);
            return Ok(());
        }
        Err(EmitError::unsupported(format!(
            "unbound identifier `{name}`"
        )))
    }

    fn compile_retained_compound_result(
        &mut self,
        op: ArithmeticBinaryOp,
        old: &ValueLocals,
        rhs: &TypedExpr,
        result: &ValueLocals,
        function: &mut Function,
    ) -> Result<(), EmitError> {
        self.push_scope();
        let (lhs, id) = self.retain_expression_operand("\0compound.old", old, function);
        let compiled = if op == ArithmeticBinaryOp::Add {
            self.compile_coercive_add_to_locals(&lhs, rhs, result, function)
        } else {
            self.compile_coercive_binary_number_to_locals(op, &lhs, rhs, result, function)
        };
        self.pop_scope();
        self.release_local_binding(id, function);
        compiled
    }

    fn compile_bigint_literal_to_value(
        &self,
        literal: &scriptw_ir::BigIntLiteralIr,
        output: &ValueLocals,
        function: &mut Function,
    ) {
        let schema = self.runtime_schema();
        let (sign, limbs) = literal.signed_magnitude_limbs();
        let length = schema.reserve_i32_local(function);
        function.instruction(&Instruction::I32Const(
            i32::try_from(limbs.len()).expect("validated BigInt literal array size"),
        ));
        length.store(function);
        let construction = crate::gc_types::BigIntConstruction::allocate(
            schema,
            schema.reserve_gc_local(function),
            length,
            function,
        );
        let index = schema.reserve_i32_local(function);
        let word = schema.reserve_i64_local(function);
        for (position, limb) in limbs.iter().enumerate() {
            function.instruction(&Instruction::I32Const(position as i32));
            index.store(function);
            function.instruction(&Instruction::I64Const(*limb as i64));
            word.store(function);
            construction.write(index, word, schema, function);
        }
        let negative = schema.reserve_i32_local(function);
        function.instruction(&Instruction::I32Const(i32::from(sign < 0)));
        negative.store(function);
        let value = schema
            .reserve_gc_local::<crate::gc_types::BigIntValue, NonNullable>(function)
            .initialize(construction.publish(negative, schema, function), function);
        output.set_reference(&value, schema, function);
        value.clear(function);
        schema.release_i32_local(negative, function);
        schema.release_i64_local(word, function);
        schema.release_i32_local(index, function);
        schema.release_i32_local(length, function);
    }

    fn compile_string_from_char_code_to_value(
        &mut self,
        code: &TypedExpr,
        output: &ValueLocals,
        function: &mut Function,
    ) -> Result<(), EmitError> {
        let schema = self.runtime_schema();
        let input = schema.reserve_value_local(function);
        let pending = schema.reserve_completion(function);
        pending.initialize(function);
        self.compile_expr_to_value(code, &input, function)?;
        self.emit_value_to_number_payload(&input, &pending, function)?;
        self.completion().copy_from(&pending, function);
        self.emit_propagate_current_throw_if_needed(function);
        let unit = schema.reserve_i64_local(function);
        self.emit_to_uint16_i64_from_number_payload(pending.value().scalar(), unit, function);
        let length = schema.reserve_i32_local(function);
        let index = schema.reserve_i32_local(function);
        let code_unit = schema.reserve_i32_local(function);
        function.instruction(&Instruction::I32Const(1));
        length.store(function);
        function.instruction(&Instruction::I32Const(0));
        index.store(function);
        unit.load(function);
        function.instruction(&Instruction::I32WrapI64);
        code_unit.store(function);
        let construction = crate::gc_types::StringConstruction::allocate(
            schema,
            schema.reserve_gc_local::<crate::gc_types::CodeUnitArray, NonNullable>(function),
            length,
            function,
        );
        construction.write(index, code_unit, schema, function);
        let text = schema
            .reserve_gc_local::<StringValue, NonNullable>(function)
            .initialize(construction.publish(schema, function), function);
        output.set_reference(&text, schema, function);
        text.clear(function);
        schema.release_i32_local(code_unit, function);
        schema.release_i32_local(index, function);
        schema.release_i32_local(length, function);
        schema.release_i64_local(unit, function);
        pending.clear(function);
        input.clear(function);
        Ok(())
    }

    pub(crate) fn compile_expr_to_binding(
        &mut self,
        expr: &TypedExpr,
        storage: BindingStorage,
        function: &mut Function,
    ) -> Result<(), EmitError> {
        let value = self.runtime_schema().reserve_value_local(function);
        self.compile_expr_to_value(expr, &value, function)?;
        self.write_binding_from_locals(storage, &value, function);
        value.clear(function);
        Ok(())
    }

    fn compile_materialized_binding_to_value(
        &mut self,
        name: &str,
        value: &TypedExpr,
        body: &TypedExpr,
        output: &ValueLocals,
        function: &mut Function,
    ) -> Result<(), EmitError> {
        if self.try_compile_split_join_materialized_binding(
            name,
            value,
            body,
            &crate::functions::CallContinuation::Continue,
            output,
            function,
        )? {
            return Ok(());
        }
        let initialized = self.runtime_schema().reserve_value_local(function);
        self.compile_expr_to_value(value, &initialized, function)?;
        self.push_scope();
        let (_, id) = self.retain_expression_operand(name, &initialized, function);
        let result = self.compile_expr_to_value(body, output, function);
        self.pop_scope();
        self.release_local_binding(id, function);
        initialized.clear(function);
        result
    }

    /// Guard once after the innermost receiver, keeping the original calls
    /// in evaluation order on a miss.
    pub(crate) fn try_compile_split_join_materialized_binding(
        &mut self,
        join_name: &str,
        split_expr: &TypedExpr,
        join_body: &TypedExpr,
        continuation: &crate::functions::CallContinuation,
        output: &ValueLocals,
        function: &mut Function,
    ) -> Result<bool, EmitError> {
        let Some(outer) = SplitJoinStage::of(join_name, split_expr, join_body) else {
            return Ok(false);
        };
        let mut receiver_expr = outer.split.receiver;
        let mut stages = vec![outer];
        // The helper uses one length delta. A shrinking stage can mask an
        // earlier stage's RangeError, so compile it as its own operation.
        while self.has_source_execution_environment()
            && !stages[0].replacement.is_empty()
            && stages.len() < crate::runtime_helpers::SPLIT_JOIN_CHAIN_LIMIT
        {
            let ExprIr::MaterializeBinding { name, value, body } = &receiver_expr.expr else {
                break;
            };
            let Some(inner) = SplitJoinStage::of(name, value, body) else {
                break;
            };
            let Some(unit) = one_code_unit(inner.split.separator) else {
                break;
            };
            let replacement = StringPool::runtime_code_units_for_string(inner.replacement);
            if replacement.is_empty()
                || stages.iter().any(|later| {
                    one_code_unit(later.split.separator).is_none_or(|later_unit| {
                        unit == later_unit || replacement.contains(&later_unit)
                    })
                })
            {
                break;
            }
            receiver_expr = inner.split.receiver;
            stages.push(inner);
        }
        stages.reverse();
        let schema = self.runtime_schema();
        let receiver = schema.reserve_value_local(function);
        self.compile_expr_to_value(receiver_expr, &receiver, function)?;
        self.emit_propagate_current_throw_if_needed(function);
        let done = self.open_frame(ControlFrameKind::Block, function);
        let fallback = self.open_frame(ControlFrameKind::Block, function);
        self.emit_primitive_split_guard(&receiver, fallback, function);
        let input = schema.reserve_gc_local(function).initialize(
            receiver.cast_reference::<StringValue>(schema, function),
            function,
        );
        let (plan, cache) = if stages.len() > 1 {
            let site = self.next_split_join_plan_site()?;
            let (page, slot, plan) = self
                .current_program()
                .split_join_plan(site, schema, function);
            plan.load(schema, function).is_null(function);
            self.open_frame(ControlFrameKind::If, function);
            function.rarely_reached();
            (plan, Some((page, slot)))
        } else {
            (
                schema
                    .reserve_gc_local::<PooledStringTable, Nullable>(function)
                    .initialize_null(schema, function),
                None,
            )
        };
        let mut literals = Vec::with_capacity(2 * stages.len());
        for stage in &stages {
            for literal in [stage.split.separator, stage.replacement] {
                literals.push(schema.reserve_gc_local(function).initialize(
                    self.emit_interned_string_reference(literal, function)?,
                    function,
                ));
            }
        }
        let (separator, replacement) = if let Some((page, slot)) = cache {
            let table = schema.array_type::<PooledStringTable>().fixed(
                literals
                    .iter()
                    .map(|lit| GcOperand::nullable_reference(lit, schema)),
                function,
            );
            plan.replace(table.nullable(), function);
            schema.array_type::<SplitJoinPlanTable>().write(
                &page,
                slot,
                GcOperand::reference(&plan, schema),
                schema,
                function,
            );
            self.pop_control(ControlFrameKind::If);
            function.instruction(&Instruction::End);
            page.clear(function);
            schema.release_i32_local(slot, function);
            // The helper exits its chain branch before reading either scalar operand.
            (&input, &input)
        } else {
            (&literals[0], &literals[1])
        };
        let fused = schema
            .call_helper(
                crate::runtime_helpers::StringSplitJoinArguments::new(
                    &input,
                    separator,
                    replacement,
                    &plan,
                ),
                self.runtime_helper_base()?,
                function,
            )
            .bind(schema, schema.reserve_gc_local(function), function);
        plan.clear(function);
        for literal in literals {
            literal.clear(function);
        }
        input.clear(function);
        if stages.len() > 1 {
            // The guard chose the current Realm's original join. No user
            // code runs during these stages, and null means one of their
            // results exceeded the implementation's String limit.
            fused.load(schema, function).is_null(function);
            self.open_frame(ControlFrameKind::If, function);
            receiver.reference().clear(function);
            let pending = schema.reserve_completion(function);
            let realm = self.load_current_realm(function);
            let prototype = schema.reserve_value_local(function);
            self.emit_load_non_array_realm_intrinsic(
                &realm,
                NonArrayRealmIntrinsicSlot::RangeErrorPrototype,
                &prototype,
                function,
            );
            realm.clear(function);
            self.emit_throw_runtime_error_with_prototype(
                NativeErrorKind::RangeError,
                RuntimeErrorMessage::STRING_LENGTH_EXCEEDS_IMPLEMENTATION_LIMIT,
                &prototype,
                &pending,
                function,
            )?;
            prototype.clear(function);
            self.completion().copy_from(&pending, function);
            pending.clear(function);
            self.emit_propagate_current_throw(function);
            self.pop_control(ControlFrameKind::If);
            function.instruction(&Instruction::End);
        }
        let present = schema.reserve_gc_local(function).initialize(
            fused.non_null_or_branch(self.local_branch_label(fallback), function),
            function,
        );
        fused.clear(function);
        if stages.len() == 1 {
            // Single-stage fusion shares the helper with literal replaceAll,
            // whose no-match branch returns the receiver unchanged. `join`
            // still enforces MAX_STRING_LENGTH even on a singleton array.
            let present_units = schema
                .field(crate::gc_types::StringValueSchema::CODE_UNITS)
                .read(&present, schema, function)
                .reference();
            schema
                .array_type::<crate::gc_types::CodeUnitArray>()
                .length_top(present_units, function);
            function.instruction(&Instruction::I64ExtendI32U);
            function.instruction(&Instruction::I64Const(crate::gc_types::MAX_STRING_LENGTH));
            function.instruction(&Instruction::I64GtU);
            self.emit_branch_if_to_target(fallback, function);
        }
        output.set_reference(&present, schema, function);
        present.clear(function);
        self.emit_branch_to_target(done, function);
        self.pop_control(ControlFrameKind::Block);
        function.instruction(&Instruction::End);

        let split_result = schema.reserve_value_local(function);
        let previous = self
            .builtin_entry_guard
            .replace(crate::emit::BuiltinGuardRegion::Miss);
        let emitted = (|| -> Result<(), EmitError> {
            for (index, stage) in stages.iter().enumerate() {
                self.emit_original_split(&stage.split, &receiver, &split_result, function)?;
                let last = index + 1 == stages.len();
                self.push_scope();
                let (_, join_id) =
                    self.retain_expression_operand(stage.binding, &split_result, function);
                let joined =
                    if last && matches!(continuation, crate::functions::CallContinuation::Return) {
                        self.emit_indirect_call(
                            stage.callee,
                            Some(stage.this_arg),
                            stage.args,
                            None,
                            None,
                            continuation,
                            output,
                            function,
                        )
                    } else {
                        self.compile_expr_to_value(
                            stage.body,
                            if last { output } else { &receiver },
                            function,
                        )
                    };
                self.pop_scope();
                self.release_local_binding(join_id, function);
                joined?;
            }
            Ok(())
        })();
        self.builtin_entry_guard = previous;
        emitted?;
        split_result.clear(function);
        self.pop_control(ControlFrameKind::Block);
        function.instruction(&Instruction::End);
        receiver.clear(function);
        Ok(true)
    }

    fn emit_primitive_string_split_protectors_or_branch(
        &mut self,
        fallback: crate::emit::ControlTarget,
        function: &mut Function,
    ) -> GcLocal<crate::gc_types::IntrinsicPropertyStorage> {
        use crate::gc_types::{PrimitiveBoxSchema, RealmProtectorsSchema, RealmRecordSchema};
        let s = self.runtime_schema();
        let label = self.local_branch_label(fallback);
        let realm = self.load_current_realm(function);
        let protectors = s.reserve_non_null_gc_local(function).initialize(
            s.field(RealmRecordSchema::PROTECTORS)
                .read(&realm, s, function)
                .reference()
                .non_null_or_branch(label, function),
            function,
        );
        realm.clear(function);
        // %Object.prototype% rows unchanged (immutable null [[Prototype]], no Symbol.split).
        let object_proto = s
            .field(RealmProtectorsSchema::OBJECT_PROTOTYPE)
            .read(&protectors, s, function)
            .reference();
        s.field(OrdinaryObjectSchema::PROPERTIES)
            .read_top(object_proto, function);
        s.field(RealmProtectorsSchema::OBJECT_PROTOTYPE_ROWS)
            .read(&protectors, s, function);
        function.instruction(&Instruction::RefEq);
        function.instruction(&Instruction::I32Eqz);
        self.emit_branch_if_to_target(fallback, function);
        // %String.prototype% rows unchanged and [[Prototype]] == %Object.prototype%
        // (proves untouched String.prototype.split and no String.prototype[Symbol.split]).
        let rows = s.reserve_non_null_gc_local(function).initialize(
            s.field(RealmProtectorsSchema::STRING_PROTOTYPE_ROWS)
                .read(&protectors, s, function)
                .reference()
                .non_null_or_branch(label, function),
            function,
        );
        let string_proto = s
            .field(RealmProtectorsSchema::STRING_PROTOTYPE)
            .read(&protectors, s, function)
            .reference();
        let string_header = s.reserve_non_null_gc_local(function).initialize(
            s.field(PrimitiveBoxSchema::OBJECT)
                .read_top(string_proto, function)
                .reference(),
            function,
        );
        s.field(OrdinaryObjectSchema::PROPERTIES)
            .read(&string_header, s, function);
        let _ = rows.load(s, function);
        function.instruction(&Instruction::RefEq);
        s.field(OrdinaryObjectSchema::PROTOTYPE)
            .read(&string_header, s, function);
        s.field(RealmProtectorsSchema::OBJECT_PROTOTYPE)
            .read(&protectors, s, function);
        function.instruction(&Instruction::RefEq);
        function.instruction(&Instruction::I32And);
        string_header.clear(function);
        protectors.clear(function);
        function.instruction(&Instruction::I32Eqz);
        self.emit_branch_if_to_target(fallback, function);
        rows
    }

    fn emit_primitive_split_guard(
        &mut self,
        receiver: &ValueLocals,
        fallback: crate::emit::ControlTarget,
        function: &mut Function,
    ) {
        receiver.tag().load(function);
        function.instruction(&Instruction::I32Const(WasmRuntimeValueTag::String as i32));
        function.instruction(&Instruction::I32Ne);
        self.emit_branch_if_to_target(fallback, function);
        self.emit_string_split_join_protectors_or_branch(fallback, function);
    }

    fn emit_original_split(
        &mut self,
        split: &LiteralSplit<'_>,
        receiver: &ValueLocals,
        output: &ValueLocals,
        function: &mut Function,
    ) -> Result<(), EmitError> {
        self.emit_original_split_parts(split.binding, split.body, receiver, output, function)
    }

    fn emit_original_split_parts(
        &mut self,
        binding: &str,
        body: &TypedExpr,
        receiver: &ValueLocals,
        output: &ValueLocals,
        function: &mut Function,
    ) -> Result<(), EmitError> {
        self.push_scope();
        let (_, id) = self.retain_expression_operand(binding, receiver, function);
        let result = self.compile_expr_to_value(body, output, function);
        self.pop_scope();
        self.release_local_binding(id, function);
        result
    }

    fn emit_dynamic_split_prefix_unit(
        &mut self,
        input: &GcLocal<StringValue>,
        unit: I32Local,
        output: &ValueLocals,
        f: &mut Function,
    ) -> Result<(), EmitError> {
        use crate::gc_types::{CodeUnitArray, StringConstruction};
        let s = self.runtime_schema();
        let units = s.reserve_non_null_gc_local(f).initialize(
            s.field(StringValueSchema::CODE_UNITS)
                .read(input, s, f)
                .reference(),
            f,
        );
        let length = s.reserve_i32_local(f);
        let end = s.reserve_i32_local(f);
        end.set_constant(0, f);
        s.array_type::<CodeUnitArray>().length(&units, s, f);
        length.store(f);
        crate::gc_types::emit_code_unit_find_kernel(&units, end, length, unit, s, f);
        end.store(f);
        end.load(f);
        length.load(f);
        f.instruction(&Instruction::I32Eq);
        self.open_frame(ControlFrameKind::If, f);
        output.set_reference(input, s, f);
        f.instruction(&Instruction::Else);
        end.load(f);
        f.instruction(&Instruction::I32Eqz);
        self.open_frame(ControlFrameKind::If, f);
        let empty = s
            .reserve_non_null_gc_local(f)
            .initialize(self.emit_interned_string_reference("", f)?, f);
        output.set_reference(&empty, s, f);
        empty.clear(f);
        f.instruction(&Instruction::Else);
        let zero = s.reserve_i32_local(f);
        zero.set_constant(0, f);
        let prefix = StringConstruction::allocate(s, s.reserve_gc_local(f), end, f);
        prefix.copy_units_from(zero, &units, end, s, f);
        s.release_i32_local(zero, f);
        let prefix = s
            .reserve_non_null_gc_local(f)
            .initialize(prefix.publish(s, f), f);
        output.set_reference(&prefix, s, f);
        prefix.clear(f);
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);
        self.pop_control(ControlFrameKind::If);
        f.instruction(&Instruction::End);
        s.release_i32_local(end, f);
        s.release_i32_local(length, f);
        units.clear(f);
        Ok(())
    }

    fn try_compile_split_prefix(
        &mut self,
        target: &TypedExpr,
        key: &PropertyKeyIr,
        output: &ValueLocals,
        function: &mut Function,
    ) -> Result<bool, EmitError> {
        let is_zero = match key {
            PropertyKeyIr::StaticString(key) => key == "0",
            PropertyKeyIr::ArrayIndex(key) | PropertyKeyIr::StringExpr(key) => {
                is_zero_property_key(key)
            }
            PropertyKeyIr::ArrayLength => false,
        };
        if !is_zero {
            return Ok(false);
        }
        if let Some(split) = LiteralSplit::of(target) {
            let Some(unit) = one_code_unit(split.separator) else {
                return Ok(false);
            };
            let schema = self.runtime_schema();
            let receiver = schema.reserve_value_local(function);
            self.compile_expr_to_value(split.receiver, &receiver, function)?;
            self.emit_propagate_current_throw_if_needed(function);
            let done = self.open_frame(ControlFrameKind::Block, function);
            let fallback = self.open_frame(ControlFrameKind::Block, function);
            self.rarely_taken(fallback, function);
            receiver.tag().load(function);
            function.instruction(&Instruction::I32Const(WasmRuntimeValueTag::String as i32));
            function.instruction(&Instruction::I32Ne);
            self.emit_branch_if_to_target(fallback, function);
            // A non-empty separator always produces an Array with own data
            // property "0" (via CreateArrayFromList), so reading [0] never
            // consults Array.prototype; only Object.prototype and
            // String.prototype protectors can observe or intercept split.
            let rows = self.emit_primitive_string_split_protectors_or_branch(fallback, function);
            rows.clear(function);
            // A primitive String is already coercible, and ToString is identity.
            // Object receivers can observe both method lookup and coercion.
            let input = schema.reserve_non_null_gc_local(function).initialize(
                receiver.cast_reference::<StringValue>(schema, function),
                function,
            );
            self.emit_split_prefix(&input, unit, output, function)?;
            input.clear(function);
            self.emit_branch_to_target(done, function);
            self.pop_control(ControlFrameKind::Block);
            function.instruction(&Instruction::End);
            function.rarely_reached();
            let array = schema.reserve_value_local(function);
            let previous = self
                .builtin_entry_guard
                .replace(crate::emit::BuiltinGuardRegion::Miss);
            let emitted = (|| -> Result<(), EmitError> {
                self.emit_original_split(&split, &receiver, &array, function)?;
                self.compile_property_read_from_locals(target, key, &array, output, function)
            })();
            self.builtin_entry_guard = previous;
            emitted?;
            array.clear(function);
            self.pop_control(ControlFrameKind::Block);
            function.instruction(&Instruction::End);
            receiver.clear(function);
            return Ok(true);
        }
        if self.compact_source_operations() {
            return Ok(false);
        }
        let Some(split) = DynamicSplit::of(target) else {
            return Ok(false);
        };
        if !split.separator.possible_kinds.contains(ValueKind::String)
            || matches!(split.separator.expr, ExprIr::String(_))
        {
            return Ok(false);
        }
        let Some(split_property) = self.strings.intrinsic_named_data_property(
            crate::intrinsics::IntrinsicPropertyLayoutId::StringPrototype,
            "split",
        ) else {
            return Ok(false);
        };
        use crate::gc_types::{
            CodeUnitArray, GcIndex, IntrinsicPropertyStorageSchema, IntrinsicPropertyValueCache,
            StoredValue,
        };
        let schema = self.runtime_schema();
        let receiver = schema.reserve_value_local(function);
        self.compile_expr_to_value(split.receiver, &receiver, function)?;
        self.emit_propagate_current_throw_if_needed(function);
        let saved_callee = schema.reserve_value_local(function);
        let sep_val = schema.reserve_value_local(function);
        let done = self.open_frame(ControlFrameKind::Block, function);
        let fallback_before_sep = self.open_frame(ControlFrameKind::Block, function);
        self.rarely_taken(fallback_before_sep, function);
        receiver.tag().load(function);
        function.instruction(&Instruction::I32Const(WasmRuntimeValueTag::String as i32));
        function.instruction(&Instruction::I32Ne);
        self.emit_branch_if_to_target(fallback_before_sep, function);
        let rows =
            self.emit_primitive_string_split_protectors_or_branch(fallback_before_sep, function);
        // Capture %String.prototype.split% before evaluating the separator so a
        // side-effectful separator that mutates String.prototype.split still
        // invokes the original callee on the post-separator fallback path.
        let before_label = self.local_branch_label(fallback_before_sep);
        let groups = schema.reserve_non_null_gc_local(function).initialize(
            schema
                .field(IntrinsicPropertyStorageSchema::CACHE)
                .read(&rows, schema, function)
                .reference()
                .non_null_or_branch(before_label, function),
            function,
        );
        rows.clear(function);
        let slot = schema.reserve_gc_local(function).initialize(
            schema
                .array_type::<IntrinsicPropertyValueCache>()
                .read(
                    &groups,
                    GcIndex::Constant(split_property.group().index()),
                    schema,
                    function,
                )
                .reference(),
            function,
        );
        groups.clear(function);
        let stored = schema.reserve_non_null_gc_local(function).initialize(
            slot.sealed_subtype_or_branch::<StoredValue>(schema, before_label, function),
            function,
        );
        slot.clear(function);
        schema
            .struct_type::<StoredValue>()
            .read_into(&stored, &saved_callee, schema, function);
        stored.clear(function);

        // Receiver is primitive String and %String.prototype.split% is captured:
        // evaluate separator once in exact JS evaluation order.
        self.compile_expr_to_value(split.separator, &sep_val, function)?;
        self.emit_propagate_current_throw_if_needed(function);

        let fallback_after_sep = self.open_frame(ControlFrameKind::Block, function);
        self.rarely_taken(fallback_after_sep, function);
        sep_val.tag().load(function);
        function.instruction(&Instruction::I32Const(WasmRuntimeValueTag::String as i32));
        function.instruction(&Instruction::I32Ne);
        self.emit_branch_if_to_target(fallback_after_sep, function);
        let sep_is_pure_local = matches!(
            &split.separator.expr,
            ExprIr::Identifier(name) if self.lookup_binding(name).is_some()
        );
        if !sep_is_pure_local {
            // Re-verify protectors in case separator evaluation installed
            // Symbol.split on String.prototype or Object.prototype.
            let rechecked =
                self.emit_primitive_string_split_protectors_or_branch(fallback_after_sep, function);
            rechecked.clear(function);
        }
        let sep_str = schema.reserve_non_null_gc_local(function).initialize(
            sep_val.cast_reference::<StringValue>(schema, function),
            function,
        );
        let sep_units = schema.reserve_non_null_gc_local(function).initialize(
            schema
                .field(StringValueSchema::CODE_UNITS)
                .read(&sep_str, schema, function)
                .reference(),
            function,
        );
        sep_str.clear(function);
        schema
            .array_type::<CodeUnitArray>()
            .length(&sep_units, schema, function);
        function.instruction(&Instruction::I32Const(1));
        function.instruction(&Instruction::I32Ne);
        self.emit_branch_if_to_target(fallback_after_sep, function);
        let unit = schema.reserve_i32_local(function);
        schema
            .array_type::<CodeUnitArray>()
            .read(&sep_units, GcIndex::Constant(0), schema, function)
            .store(unit, function);
        sep_units.clear(function);
        let input = schema.reserve_non_null_gc_local(function).initialize(
            receiver.cast_reference::<StringValue>(schema, function),
            function,
        );
        self.emit_dynamic_split_prefix_unit(&input, unit, output, function)?;
        input.clear(function);
        schema.release_i32_local(unit, function);
        self.emit_branch_to_target(done, function);
        self.pop_control(ControlFrameKind::Block);
        function.instruction(&Instruction::End);
        function.rarely_reached();
        // Separator was not a 1-unit String or mutated protectors: invoke the
        // already-captured callee with the already-evaluated separator, then [0].
        let array_after = schema.reserve_value_local(function);
        let previous = self
            .builtin_entry_guard
            .replace(crate::emit::BuiltinGuardRegion::Miss);
        let emitted = (|| -> Result<(), EmitError> {
            self.emit_pre_evaluated_fallback_call(
                &saved_callee,
                &receiver,
                &[&sep_val],
                &crate::functions::CallContinuation::Continue,
                &array_after,
                function,
            )?;
            self.compile_property_read_from_locals(target, key, &array_after, output, function)
        })();
        self.builtin_entry_guard = previous;
        emitted?;
        array_after.clear(function);
        self.emit_branch_to_target(done, function);
        self.pop_control(ControlFrameKind::Block);
        function.instruction(&Instruction::End);
        function.rarely_reached();
        let array = schema.reserve_value_local(function);
        let previous = self
            .builtin_entry_guard
            .replace(crate::emit::BuiltinGuardRegion::Miss);
        let emitted = (|| -> Result<(), EmitError> {
            self.emit_original_split_parts(split.binding, split.body, &receiver, &array, function)?;
            self.compile_property_read_from_locals(target, key, &array, output, function)
        })();
        self.builtin_entry_guard = previous;
        emitted?;
        array.clear(function);
        self.pop_control(ControlFrameKind::Block);
        function.instruction(&Instruction::End);
        sep_val.clear(function);
        saved_callee.clear(function);
        receiver.clear(function);
        Ok(true)
    }
}

fn one_code_unit(text: &str) -> Option<u16> {
    match StringPool::runtime_code_units_for_string(text).as_slice() {
        [unit] => Some(*unit),
        _ => None,
    }
}

fn is_zero_property_key(key: &TypedExpr) -> bool {
    match &key.expr {
        ExprIr::Number(bits) => f64::from_bits(*bits) == 0.0,
        ExprIr::String(text) => text == "0",
        _ => false,
    }
}

struct LiteralSplit<'a> {
    receiver: &'a TypedExpr,
    binding: &'a str,
    body: &'a TypedExpr,
    separator: &'a str,
}

impl<'a> LiteralSplit<'a> {
    fn of(expr: &'a TypedExpr) -> Option<Self> {
        let ExprIr::MaterializeBinding { name, value, body } = &expr.expr else {
            return None;
        };
        let (_, _, _, separator) = literal_method_call(body, name, "split")?;
        (!separator.is_empty()).then_some(Self {
            receiver: value,
            binding: name,
            body,
            separator,
        })
    }
}

struct DynamicSplit<'a> {
    receiver: &'a TypedExpr,
    binding: &'a str,
    body: &'a TypedExpr,
    separator: &'a TypedExpr,
}

impl<'a> DynamicSplit<'a> {
    fn of(expr: &'a TypedExpr) -> Option<Self> {
        let ExprIr::MaterializeBinding { name, value, body } = &expr.expr else {
            return None;
        };
        let (_, _, arg) = single_arg_method_call(body, name, "split")?;
        if matches!(
            arg.expr,
            ExprIr::SpreadArgument(_) | ExprIr::CapturedArgumentList(_)
        ) {
            return None;
        }
        Some(Self {
            receiver: value,
            binding: name,
            body,
            separator: arg,
        })
    }
}

struct SplitJoinStage<'a> {
    split: LiteralSplit<'a>,
    binding: &'a str,
    body: &'a TypedExpr,
    callee: &'a TypedExpr,
    this_arg: &'a TypedExpr,
    args: &'a [TypedExpr],
    replacement: &'a str,
}

impl<'a> SplitJoinStage<'a> {
    fn of(binding: &'a str, split: &'a TypedExpr, body: &'a TypedExpr) -> Option<Self> {
        let (callee, this_arg, args, replacement) = literal_method_call(body, binding, "join")?;
        Some(Self {
            split: LiteralSplit::of(split)?,
            binding,
            body,
            callee,
            this_arg,
            args,
            replacement,
        })
    }
}

fn single_arg_method_call<'a>(
    body: &'a TypedExpr,
    binding: &str,
    method: &str,
) -> Option<(&'a TypedExpr, &'a TypedExpr, &'a TypedExpr)> {
    let ExprIr::CallIndirect {
        direct_eval: None,
        static_regexp_compilation: None,
        callee,
        this_arg: Some(this_arg),
        args,
    } = &body.expr
    else {
        return None;
    };
    let is_receiver =
        |expr: &TypedExpr| matches!(&expr.expr, ExprIr::Identifier(id) if id == binding);
    let is_method = match &callee.expr {
        ExprIr::PropertyRead {
            target,
            key: PropertyKeyIr::StaticString(key),
        } => key == method && is_receiver(target),
        ExprIr::SpecOperation {
            operation: SpecOperationIr::GetV,
            operands,
        } => {
            matches!(operands.as_slice(), [target, key] if is_receiver(target)
                && matches!(&key.expr, ExprIr::String(key) if key == method))
        }
        _ => false,
    };
    let [arg] = args.as_slice() else {
        return None;
    };
    (is_receiver(this_arg) && is_method).then_some((callee, this_arg, arg))
}

fn literal_method_call<'a>(
    body: &'a TypedExpr,
    binding: &str,
    method: &str,
) -> Option<(&'a TypedExpr, &'a TypedExpr, &'a [TypedExpr], &'a str)> {
    let (callee, this_arg, arg) = single_arg_method_call(body, binding, method)?;
    let ExprIr::String(literal) = &arg.expr else {
        return None;
    };
    let ExprIr::CallIndirect { args, .. } = &body.expr else {
        unreachable!();
    };
    Some((callee, this_arg, args, literal))
}
